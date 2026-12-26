#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;

use af_desk_db::{DeskDb, KNOWN_PROVIDER_IDS};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Barrier;
use uuid::Uuid;

const TOKEN: &str = "bot-tool-approval-token-0123456789abcdef";
const IOS_UDID: &str = "8010C576-41B5-4C64-BA6C-8D3CE304109B";
const OTHER_UDID: &str = "9121D687-52C6-4D75-9B7D-9E4DF415210C";
const UNSEEN_PROVIDER: &str = "unseen-provider";

const FAKE_HELPER: &str = r#"#!/usr/bin/env python3
import json, os, socket, sys

LOG = "@LOG@"
args = sys.argv[1:]
if "--status" in args:
    print(json.dumps({"accessibility": True, "screenRecording": True, "sessionLocked": False, "platform": "macos"}))
    sys.exit(0)
if "--version" in args:
    print("0.1.0")
    sys.exit(0)
if "--agent" not in args or "--token-file" not in args:
    sys.exit(0)
sock_path = args[args.index("--agent") + 1]
with open(args[args.index("--token-file") + 1], encoding="utf-8") as f:
    token = f.read().strip()
if os.path.exists(sock_path):
    os.unlink(sock_path)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sock_path)
srv.listen(4)
while True:
    conn, _ = srv.accept()
    with conn:
        rfile = conn.makefile("r", encoding="utf-8")
        wfile = conn.makefile("w", encoding="utf-8")
        auth = rfile.readline()
        if not auth or json.loads(auth).get("auth") != token:
            continue
        wfile.write(json.dumps({"ok": True, "ready": True}) + "\n")
        wfile.flush()
        for line in rfile:
            req = json.loads(line)
            with open(LOG, "a", encoding="utf-8") as f:
                f.write(req["method"] + "\n")
            result = {"performed": True, "verified": True, "summary": "ok"}
            wfile.write(json.dumps({"id": req["id"], "ok": True, "result": result}) + "\n")
            wfile.flush()
"#;

const FAKE_AF: &str = r#"#!/bin/sh
case "${1:-}" in
  state-root) echo '{"resolved":"@ROOT@/state-root","source":"env"}' ;;
  host) echo 0190a1b2-c3d4-7e5f-8a9b-00000000f00d ;;
  start)
    echo start >> '@ROOT@/af-start.log'
    echo '{"requested":"req-fake","origin":"bot:s","run":"af-run-1"}'
    echo '{"run":"af-run-1","branch":"af/af-run-1","worktree":"@ROOT@/wt-1"}' ;;
  *) exit 1 ;;
esac
"#;

struct LiveServer {
    child: Child,
    port: u16,
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Fixture {
    root: PathBuf,
    server: Option<LiveServer>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server = None;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

async fn request(
    port: u16,
    bearer: Option<&str>,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(connection);
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let payload = body.map_or_else(Bytes::new, |v| v.to_string().into());
    let resp = sender
        .send_request(builder.body(Full::new(payload)).unwrap())
        .await
        .expect("send request");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[derive(Debug, Clone)]
struct ApprovalRow {
    status: String,
    run_id: String,
    action_id: String,
    action_class: String,
    payload_sha256: String,
    policy_epoch: i64,
}

impl Fixture {
    fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-bot-tool-appr-{}", Uuid::new_v4()));
        for dir in ["bin", "home", "lock", "data"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        write_executable(
            &root.join("bin/fake-af"),
            &FAKE_AF.replace("@ROOT@", &root.display().to_string()),
        );
        fs::write(
            root.join("data/tools.lock.json"),
            json!({ "schema": 1, "af": { "path": root.join("bin/fake-af") } }).to_string(),
        )
        .unwrap();
        fs::write(root.join("token"), TOKEN).unwrap();
        fs::set_permissions(root.join("token"), fs::Permissions::from_mode(0o600)).unwrap();
        for tool in ["xcrun", "emulator"] {
            let log = root.join(format!("{tool}.log"));
            write_executable(
                &root.join("bin").join(tool),
                &format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\n",
                    log.display()
                ),
            );
        }
        let helper_log = root.join("helper.log").display().to_string();
        write_executable(
            &root.join("bin/helper.py"),
            &FAKE_HELPER.replace("@LOG@", &helper_log),
        );
        let mut fixture = Self { root, server: None };
        fixture.boot_server();
        fixture
    }

    fn boot_server(&mut self) {
        let migrations = af_desk_db::test_support::migrations_dir();
        let path_of = |name: &str| self.root.join(name).display().to_string();
        let mut child = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ))
        .args(["--port", "0", "--token-file", &path_of("token")])
        .args(["--lock-home", &path_of("lock")])
        .args(["--data-dir", &path_of("data")])
        .args(["--migrations-dir", &migrations.display().to_string()])
        .env("PATH", format!("{}:/usr/bin:/bin", path_of("bin")))
        .env("HOME", path_of("home"))
        .env("AFDESK_HOME", path_of("home"))
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AF_COMPUTER_USE_HELPER_BIN", path_of("bin/helper.py"))
        .env("AF_COMPUTER_USE_ALLOW_UNSIGNED_PEER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("stdout");
        let mut stderr = child.stderr.take().expect("stderr");
        let mut server = LiveServer { child, port: 0 };
        let mut ready_line = String::new();
        BufReader::new(stdout)
            .read_line(&mut ready_line)
            .expect("read ready line");
        let ready: Value = serde_json::from_str(ready_line.trim()).unwrap_or_else(|err| {
            let _ = server.child.kill();
            let mut err_buf = String::new();
            let _ = stderr.read_to_string(&mut err_buf);
            panic!("invalid ready line '{ready_line}': {err}; stderr={err_buf}")
        });
        std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
        server.port = ready["port"].as_u64().expect("bound port") as u16;
        self.server = Some(server);
    }

    fn restart(&mut self) {
        self.server = None;
        self.boot_server();
    }

    fn port(&self) -> u16 {
        self.server.as_ref().expect("running server").port
    }

    async fn owner(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        request(self.port(), Some(TOKEN), method, path, body).await
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(
            &self.root.join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    fn sql(&self, statement: &str) {
        let changed = self
            .db()
            .with_conn(|conn| conn.execute(statement, []).map_err(Into::into))
            .expect("fixture sql");
        assert_eq!(changed, 1, "{statement}");
    }

    fn row(&self, approval_id: &str) -> ApprovalRow {
        self.db()
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, run_id, action_id, action_class, payload_sha256, policy_epoch \
                     FROM bot_approvals WHERE approval_id = ?1",
                    [approval_id],
                    |r| {
                        Ok(ApprovalRow {
                            status: r.get(0)?,
                            run_id: r.get(1)?,
                            action_id: r.get(2)?,
                            action_class: r.get(3)?,
                            payload_sha256: r.get(4)?,
                            policy_epoch: r.get(5)?,
                        })
                    },
                )
                .map_err(Into::into)
            })
            .expect("approval row")
    }

    async fn create_bot(&self, name: &str, provider: &str) -> String {
        let (status, body) = self
            .owner(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "displayName": name,
                    "role": "engineer",
                    "agentHarness": provider,
                    "model": "offline-model"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{provider}: {body}");
        body["bot"]["botId"].as_str().expect("botId").to_string()
    }

    async fn boot_ios(&self, bot_id: &str, udid: &str, approval_id: Option<&str>) -> Value {
        boot_device(self.port(), bot_id, "ios", udid, approval_id).await
    }

    async fn ask_boot(&self, bot_id: &str) -> String {
        let asked = self.boot_ios(bot_id, IOS_UDID, None).await;
        assert_eq!(asked["status"], "approval_required", "{asked}");
        asked["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string()
    }

    async fn computer(
        &self,
        bot_id: &str,
        method: &str,
        params: Value,
        approval_id: Option<&str>,
    ) -> Value {
        let mut body = json!({ "method": method, "params": params });
        if let Some(aid) = approval_id {
            body["approvalId"] = json!(aid);
        }
        let path = format!("/api/bots/{bot_id}/computer/action");
        let (status, body) = self.owner(Method::POST, &path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn screen_approve(&self, bot_id: &str, approval_id: &str) -> (StatusCode, Value) {
        screen_approve(
            self.port(),
            TOKEN,
            bot_id,
            approval_id,
            &self.row(approval_id),
        )
        .await
    }

    async fn issue_ticket(&self, bearer: &str, approval_id: &str) -> Value {
        let row = self.row(approval_id);
        let (status, issued) = request(
            self.port(),
            Some(bearer),
            Method::POST,
            "/api/bots/tickets/issue",
            Some(json!({
                "approvalId": approval_id,
                "action": "approve",
                "payloadSha256": row.payload_sha256,
                "policyEpoch": row.policy_epoch,
                "channel": "mobile"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{issued}");
        issued["ticket"].clone()
    }

    async fn pair(&self, scope: &str) -> String {
        let (status, issued) = self
            .owner(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": scope })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let (status, exchanged) = request(
            self.port(),
            None,
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": format!("dev-{}", Uuid::new_v4().simple()),
                "deviceName": "phone",
                "platform": "ios"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    }

    fn count(&self, log: &str, needle: &str) -> usize {
        fs::read_to_string(self.root.join(log))
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == needle)
            .count()
    }

    fn af_starts(&self) -> usize {
        self.count("af-start.log", "start")
    }

    async fn create_repo_project(&self) -> String {
        let repo = self.root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init", "-q"][..],
            &["commit", "-q", "--allow-empty", "-m", "base"][..],
        ] {
            let status = af_desk_server::git_env::git_std_command()
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        let (status, body) = self
            .owner(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": "repo", "path": repo, "defaultBranch": "main" })),
            )
            .await;
        assert!(status.is_success(), "{status} {body}");
        body["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string()
    }

    async fn ask_delegation(&self, bot_id: &str, project_id: &str) -> (String, Value) {
        let mut body = json!({
            "projectId": project_id,
            "task": format!("task {}", Uuid::new_v4()),
            "runId": format!("run-{}", Uuid::new_v4()),
            "stepId": format!("step-{}", Uuid::new_v4())
        });
        let (status, created) = self
            .owner(
                Method::POST,
                &format!("/api/bots/{bot_id}/approvals"),
                Some(json!({
                    "runId": body["runId"],
                    "stepId": body["stepId"],
                    "actionClass": "af_delegate",
                    "repoId": project_id,
                    "task": body["task"]
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let approval = created["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string();
        body["approvalId"] = json!(approval);
        body["policyEpoch"] = created["policyEpoch"].clone();
        (approval, body)
    }

    async fn assert_delegates_exactly_once(&self, path: &str, approval: &str, body: &Value) {
        let before = self.af_starts();
        let (status, first) = self.owner(Method::POST, path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{first}");
        assert_eq!(first["delegated"], true, "{first}");
        assert_eq!(self.row(approval).status, "consumed");
        let (status, second) = self.owner(Method::POST, path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_eq!(second["delegated"], false, "{second}");
        assert_eq!(
            second["fallbackReasonCode"], "approval_already_consumed_or_mismatched",
            "{second}"
        );
        assert_eq!(self.af_starts(), before + 1);
    }

    fn ios_boots(&self) -> usize {
        self.count("xcrun.log", &format!("simctl boot {IOS_UDID}"))
    }
}

async fn boot_device(
    port: u16,
    bot_id: &str,
    platform: &str,
    device: &str,
    approval_id: Option<&str>,
) -> Value {
    let mut arguments = json!({ "platform": platform, "id": device, "botId": bot_id });
    if let Some(aid) = approval_id {
        arguments["approvalId"] = json!(aid);
    }
    let (status, body) = request(
        port,
        Some(TOKEN),
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "qa_mobile_boot", "arguments": arguments }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["result"]["structuredContent"].clone()
}

async fn screen_approve(
    port: u16,
    bearer: &str,
    bot_id: &str,
    approval_id: &str,
    row: &ApprovalRow,
) -> (StatusCode, Value) {
    request(
        port,
        Some(bearer),
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals/{approval_id}/execute"),
        Some(json!({
            "expectedPayloadSha256": row.payload_sha256,
            "expectedPolicyEpoch": row.policy_epoch
        })),
    )
    .await
}

fn assert_denied(result: &Value, reason: &str) {
    assert_eq!(result["status"], "denied", "{result}");
    assert_eq!(result["reason"], reason, "{result}");
}

#[tokio::test]
async fn screen_approval_lets_the_bot_boot_a_device_exactly_once() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Boot Bot", "claude").await;
    let approval = fx.ask_boot(&bot).await;
    assert_denied(
        &fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await,
        "approval_not_approved",
    );
    assert_eq!(fx.ios_boots(), 0);

    let (status, approved) = fx.screen_approve(&bot, &approval).await;
    assert_eq!(status, StatusCode::OK, "{approved}");

    let retry = fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await;
    assert_eq!(retry["status"], "executed", "{retry}");
    assert_eq!(approved["status"], "approved", "{approved}");
    assert_eq!(fx.ios_boots(), 1);
    assert_eq!(fx.row(&approval).status, "consumed");

    assert_denied(
        &fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await,
        "approval_not_approved_or_consumed",
    );
    let (status, again) = fx.screen_approve(&bot, &approval).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    assert_eq!(fx.ios_boots(), 1);

    let asked = boot_device(fx.port(), &bot, "android", "avd:Pixel_Test", None).await;
    let android = asked["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    let (status, approved) = fx.screen_approve(&bot, &android).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let retry = boot_device(fx.port(), &bot, "android", "avd:Pixel_Test", Some(&android)).await;
    assert_eq!(retry["status"], "executed", "{retry}");
}

#[tokio::test]
async fn screen_approval_lets_the_bot_control_the_computer_exactly_once() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Computer Bot", "claude").await;
    let destructive = json!({
        "bundleId": "com.example.notes",
        "key": "k",
        "modifiers": ["cmd"],
        "allowSystemShortcut": true
    });
    for (method, params, class) in [
        (
            "activate_app",
            json!({ "bundleId": "com.example.notes" }),
            "write_external",
        ),
        ("press_key", destructive, "destructive"),
    ] {
        let asked = fx.computer(&bot, method, params.clone(), None).await;
        assert_eq!(asked["status"], "approval_required", "{asked}");
        let approval = asked["approvalId"].as_str().expect("approvalId");
        assert_eq!(fx.row(approval).action_class, class);
        let (status, approved) = fx.screen_approve(&bot, approval).await;
        assert_eq!(status, StatusCode::OK, "{approved}");

        let retry = fx
            .computer(&bot, method, params.clone(), Some(approval))
            .await;
        assert_eq!(retry["status"], "executed", "{method}: {retry}");
        assert_denied(
            &fx.computer(&bot, method, params, Some(approval)).await,
            "approval_not_approved_or_consumed",
        );
        assert_eq!(fx.count("helper.log", method), 1);
    }
}

#[tokio::test]
async fn every_registered_and_unseen_provider_gets_the_same_result() {
    let fx = Fixture::start();
    let mut bots = Vec::new();
    for provider in KNOWN_PROVIDER_IDS {
        bots.push((
            *provider,
            fx.create_bot(&format!("Bot {provider}"), provider).await,
        ));
    }
    let unseen = fx.create_bot("Bot unseen", "claude").await;
    fx.sql(&format!(
        "UPDATE desk_flags SET value = replace(value, '\"claude\"', '\"{UNSEEN_PROVIDER}\"') \
         WHERE key = 'bot_provider_pref:{unseen}' AND instr(value, '\"claude\"') > 0"
    ));
    bots.push((UNSEEN_PROVIDER, unseen));
    let project = fx.create_repo_project().await;

    for (index, (provider, bot)) in bots.iter().enumerate() {
        let approval = fx.ask_boot(bot).await;
        let (status, approved) = fx.screen_approve(bot, &approval).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {approved}");
        let retry = fx.boot_ios(bot, IOS_UDID, Some(&approval)).await;
        assert_eq!(retry["status"], "executed", "{provider}: {retry}");
        assert_denied(
            &fx.boot_ios(bot, IOS_UDID, Some(&approval)).await,
            "approval_not_approved_or_consumed",
        );
        assert_eq!(fx.ios_boots(), index + 1, "{provider}");

        let (approval, body) = fx.ask_delegation(bot, &project).await;
        let (status, approved) = fx.screen_approve(bot, &approval).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {approved}");
        assert_eq!(approved["status"], "approved", "{provider}: {approved}");
        let path = format!("/api/bots/{bot}/delegate-af");
        fx.assert_delegates_exactly_once(&path, &approval, &body)
            .await;
        assert_eq!(fx.af_starts(), index + 1, "{provider}");
    }
}

#[tokio::test]
async fn simultaneous_screens_and_retries_settle_on_one_result() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Race Bot", "claude").await;
    let approval = fx.ask_boot(&bot).await;
    let row = fx.row(&approval);
    let port = fx.port();

    let gate = Arc::new(Barrier::new(8));
    let screens: Vec<_> = (0..8)
        .map(|_| {
            let (gate, bot, approval, row) =
                (gate.clone(), bot.clone(), approval.clone(), row.clone());
            tokio::spawn(async move {
                gate.wait().await;
                screen_approve(port, TOKEN, &bot, &approval, &row).await.0
            })
        })
        .collect();
    let mut accepted = 0;
    for screen in screens {
        match screen.await.unwrap() {
            StatusCode::OK => accepted += 1,
            other => assert_eq!(other, StatusCode::CONFLICT),
        }
    }
    assert_eq!(accepted, 1);
    assert_eq!(fx.row(&approval).status, "approved");

    let gate = Arc::new(Barrier::new(8));
    let retries: Vec<_> = (0..8)
        .map(|_| {
            let (gate, bot, approval) = (gate.clone(), bot.clone(), approval.clone());
            tokio::spawn(async move {
                gate.wait().await;
                boot_device(port, &bot, "ios", IOS_UDID, Some(&approval)).await
            })
        })
        .collect();
    let mut executed = 0;
    for retry in retries {
        let result = retry.await.unwrap();
        if result["status"] == "executed" {
            executed += 1;
        } else {
            assert_eq!(result["status"], "denied", "{result}");
        }
    }
    assert_eq!(executed, 1);
    assert_eq!(fx.ios_boots(), 1);
}

#[tokio::test]
async fn late_screen_approval_does_not_burn_a_phone_approval() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Phone Bot", "claude").await;
    let approval = fx.ask_boot(&bot).await;
    let phone = fx.pair("mobile:standard").await;
    let ticket = fx.issue_ticket(&phone, &approval).await;
    let (status, dispatched) = request(
        fx.port(),
        Some(&phone),
        Method::POST,
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": ticket })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{dispatched}");

    let (status, late) = fx.screen_approve(&bot, &approval).await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
    assert_eq!(fx.row(&approval).status, "approved");
    let retry = fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await;
    assert_eq!(retry["status"], "executed", "{retry}");
    assert_eq!(fx.ios_boots(), 1);
}

#[tokio::test]
async fn denied_expired_and_changed_requests_stay_blocked() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Guard Bot", "claude").await;

    let denied = fx.ask_boot(&bot).await;
    let path = format!("/api/bots/{bot}/approvals/{denied}/execute");
    let (status, body) = fx
        .owner(Method::POST, &path, Some(json!({ "decision": "deny" })))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "denied");
    let (status, body) = fx.screen_approve(&bot, &denied).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_denied(
        &fx.boot_ios(&bot, IOS_UDID, Some(&denied)).await,
        "approval_not_approved_or_consumed",
    );

    let expired = fx.ask_boot(&bot).await;
    fx.sql(&format!(
        "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = '{expired}'"
    ));
    let (status, body) = fx.screen_approve(&bot, &expired).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(fx.row(&expired).status, "pending");

    let lapsed = fx.ask_boot(&bot).await;
    let (status, body) = fx.screen_approve(&bot, &lapsed).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fx.sql(&format!(
        "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = '{lapsed}'"
    ));
    assert_denied(
        &fx.boot_ios(&bot, IOS_UDID, Some(&lapsed)).await,
        "approval_not_approved_or_consumed",
    );

    let bound = fx.ask_boot(&bot).await;
    let row = fx.row(&bound);
    let path = format!("/api/bots/{bot}/approvals/{bound}/execute");
    for wrong in [
        json!({ "expectedPayloadSha256": "0".repeat(64) }),
        json!({ "expectedPolicyEpoch": row.policy_epoch + 1 }),
        json!({ "runId": "another-run" }),
        json!({ "stepId": "another-step" }),
        json!({ "actionId": "another-action" }),
    ] {
        let (status, body) = fx.owner(Method::POST, &path, Some(wrong.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{wrong}: {body}");
        assert_eq!(fx.row(&bound).status, "pending", "{wrong}");
    }
    let (status, body) = fx
        .owner(Method::POST, &path, Some(json!({ "channel": "email" })))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(fx.row(&bound).status, "pending");
    let (status, body) = fx
        .owner(
            Method::POST,
            &path,
            Some(json!({
                "runId": row.run_id,
                "stepId": row.action_id,
                "expectedPayloadSha256": row.payload_sha256,
                "expectedPolicyEpoch": row.policy_epoch
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_denied(
        &fx.boot_ios(&bot, OTHER_UDID, Some(&bound)).await,
        "approval_payload_mismatch",
    );
    assert_eq!(fx.row(&bound).status, "approved");
    assert_eq!(fx.ios_boots(), 0);

    let stale_pending = fx.ask_boot(&bot).await;
    fx.sql(&format!(
        "UPDATE bots SET policy_epoch = policy_epoch + 1 WHERE bot_id = '{bot}'"
    ));
    let (status, body) = fx.screen_approve(&bot, &stale_pending).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "approval_epoch_mismatch", "{body}");
    assert_eq!(fx.row(&stale_pending).status, "pending");
    assert_denied(
        &fx.boot_ios(&bot, IOS_UDID, Some(&bound)).await,
        "approval_epoch_mismatch",
    );
    assert_eq!(fx.ios_boots(), 0);
    assert_eq!(
        fx.count("xcrun.log", &format!("simctl boot {OTHER_UDID}")),
        0
    );
}

#[tokio::test]
async fn connections_without_authority_cannot_approve() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Scope Bot", "claude").await;
    let other = fx.create_bot("Other Bot", "claude").await;
    let approval = fx.ask_boot(&bot).await;
    let row = fx.row(&approval);
    let readonly = fx.pair("mobile:readonly").await;
    let standard = fx.pair("mobile:standard").await;

    let (status, body) = screen_approve(fx.port(), "wrong-token", &bot, &approval, &row).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let (status, body) = screen_approve(fx.port(), &readonly, &bot, &approval, &row).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = screen_approve(fx.port(), TOKEN, &other, &approval, &row).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(fx.row(&approval).status, "pending");

    let shortcut = json!({
        "bundleId": "com.example.notes",
        "key": "k",
        "modifiers": ["cmd"],
        "allowSystemShortcut": true
    });
    let asked = fx.computer(&bot, "press_key", shortcut.clone(), None).await;
    let risky = asked["approvalId"].as_str().expect("approvalId");
    let risky_row = fx.row(risky);
    let ticket = fx.issue_ticket(&standard, risky).await;
    let (status, by_ticket) = request(
        fx.port(),
        Some(&standard),
        Method::POST,
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": ticket })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{by_ticket}");
    let (status, by_execute) = screen_approve(fx.port(), &standard, &bot, risky, &risky_row).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{by_execute}");
    assert_eq!(by_execute["error"]["code"], "biometric_required");
    assert_eq!(fx.row(risky).status, "pending");
    assert_denied(
        &fx.computer(&bot, "press_key", shortcut, Some(risky)).await,
        "approval_not_approved",
    );
    assert_eq!(fx.count("helper.log", "press_key"), 0);

    let (status, body) = screen_approve(fx.port(), &standard, &bot, &approval, &row).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let retry = fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await;
    assert_eq!(retry["status"], "executed", "{retry}");
}

#[tokio::test]
async fn approval_survives_a_restart_and_still_runs_once() {
    let mut fx = Fixture::start();
    let bot = fx.create_bot("Restart Bot", "claude").await;
    let approval = fx.ask_boot(&bot).await;
    let (status, body) = fx.screen_approve(&bot, &approval).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    fx.restart();
    let retry = fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await;
    assert_eq!(retry["status"], "executed", "{retry}");

    fx.restart();
    assert_denied(
        &fx.boot_ios(&bot, IOS_UDID, Some(&approval)).await,
        "approval_not_approved_or_consumed",
    );
    assert_eq!(fx.ios_boots(), 1);
}

#[tokio::test]
async fn approvals_without_a_bot_retry_are_still_consumed_at_once() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Generic Bot", "claude").await;
    for channel in ["desktop", "computer_use", "qa_mobile"] {
        let (status, created) = fx
            .owner(
                Method::POST,
                &format!("/api/bots/{bot}/approvals"),
                Some(json!({
                    "runId": format!("run-{channel}"),
                    "stepId": format!("step-{channel}"),
                    "actionClass": "write_external",
                    "channel": channel
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{channel}: {created}");
        let approval = created["approvalId"].as_str().expect("approvalId");
        let (status, executed) = fx.screen_approve(&bot, approval).await;
        assert_eq!(status, StatusCode::OK, "{channel}: {executed}");
        assert_eq!(executed["status"], "consumed", "{channel}: {executed}");
        let (status, again) = fx.screen_approve(&bot, approval).await;
        assert_eq!(status, StatusCode::CONFLICT, "{channel}: {again}");
    }
}

#[tokio::test]
async fn screen_approval_lets_a_bot_and_a_room_delegate_exactly_once() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Delegate Bot", "claude").await;
    let project = fx.create_repo_project().await;
    let (status, room) = fx
        .owner(
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-delegate",
                "name": "room",
                "mode": "coordinator",
                "members": [bot],
                "autoRun": false
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");
    let phone = fx.pair("mobile:standard").await;

    for (who, bearer) in [("owner", TOKEN), ("phone", phone.as_str())] {
        for path in [
            format!("/api/bots/{bot}/delegate-af"),
            "/api/bots/rooms/room-delegate/delegate-af".to_string(),
        ] {
            let (approval, mut body) = fx.ask_delegation(&bot, &project).await;
            body["botId"] = json!(bot);
            let row = fx.row(&approval);
            let (status, approved) = screen_approve(fx.port(), bearer, &bot, &approval, &row).await;
            assert_eq!(status, StatusCode::OK, "{who} {path}: {approved}");
            assert_eq!(approved["status"], "approved", "{who} {path}: {approved}");
            assert_eq!(fx.row(&approval).status, "approved");
            fx.assert_delegates_exactly_once(&path, &approval, &body)
                .await;
        }
    }
}

#[tokio::test]
async fn simultaneous_screens_leave_one_usable_delegation_approval() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Two Screens Bot", "claude").await;
    let project = fx.create_repo_project().await;
    let (approval, body) = fx.ask_delegation(&bot, &project).await;
    let row = fx.row(&approval);
    let port = fx.port();

    let gate = Arc::new(Barrier::new(8));
    let screens: Vec<_> = (0..8)
        .map(|_| {
            let (gate, bot, approval, row) =
                (gate.clone(), bot.clone(), approval.clone(), row.clone());
            tokio::spawn(async move {
                gate.wait().await;
                screen_approve(port, TOKEN, &bot, &approval, &row).await
            })
        })
        .collect();
    let mut accepted = 0;
    for screen in screens {
        let (status, answer) = screen.await.unwrap();
        if status == StatusCode::OK {
            accepted += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "{answer}");
            assert_eq!(answer["error"]["code"], "approval_not_pending_or_expired");
        }
    }
    assert_eq!(accepted, 1);
    assert_eq!(fx.row(&approval).status, "approved");
    fx.assert_delegates_exactly_once(&format!("/api/bots/{bot}/delegate-af"), &approval, &body)
        .await;
}

#[tokio::test]
async fn late_decisions_do_not_burn_an_approved_delegation() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Late Bot", "claude").await;
    let project = fx.create_repo_project().await;
    let phone = fx.pair("mobile:standard").await;
    let (approval, body) = fx.ask_delegation(&bot, &project).await;
    let ticket = fx.issue_ticket(&phone, &approval).await;
    let (status, dispatched) = request(
        fx.port(),
        Some(&phone),
        Method::POST,
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": ticket })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{dispatched}");

    let late = [
        ("execute", json!({}), "approval_not_pending_or_expired"),
        (
            "execute",
            json!({ "decision": "deny" }),
            "approval_already_consumed",
        ),
        ("deny", json!({}), "approval_already_consumed"),
    ];
    for (route, payload, code) in &late {
        let path = format!("/api/bots/{bot}/approvals/{approval}/{route}");
        let (status, answer) = fx.owner(Method::POST, &path, Some(payload.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{route} {payload}: {answer}");
        assert_eq!(answer["error"]["code"], *code, "{route} {payload}");
        assert_eq!(fx.row(&approval).status, "approved", "{route} {payload}");
    }
    assert_eq!(fx.af_starts(), 0);
    fx.assert_delegates_exactly_once(&format!("/api/bots/{bot}/delegate-af"), &approval, &body)
        .await;
    for (route, payload, _) in &late {
        let path = format!("/api/bots/{bot}/approvals/{approval}/{route}");
        let (status, answer) = fx.owner(Method::POST, &path, Some(payload.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{route} {payload}: {answer}");
        assert_eq!(fx.row(&approval).status, "consumed", "{route} {payload}");
    }

    let (denied, body) = fx.ask_delegation(&bot, &project).await;
    let path = format!("/api/bots/{bot}/approvals/{denied}/execute");
    let (status, answer) = fx
        .owner(Method::POST, &path, Some(json!({ "decision": "deny" })))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, answer) = fx.screen_approve(&bot, &denied).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let (_, refused) = fx
        .owner(
            Method::POST,
            &format!("/api/bots/{bot}/delegate-af"),
            Some(body),
        )
        .await;
    assert_eq!(refused["delegated"], false, "{refused}");
    assert_eq!(fx.row(&denied).status, "denied");
    assert_eq!(fx.af_starts(), 1);
}

#[tokio::test]
async fn other_classes_are_still_consumed_after_they_were_approved() {
    let fx = Fixture::start();
    let bot = fx.create_bot("Other Bot", "claude").await;
    for class in ["write_external", "send"] {
        let (status, created) = fx
            .owner(
                Method::POST,
                &format!("/api/bots/{bot}/approvals"),
                Some(json!({
                    "runId": format!("run-{class}"),
                    "stepId": format!("step-{class}"),
                    "actionClass": class
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{class}: {created}");
        let approval = created["approvalId"].as_str().expect("approvalId");
        let path = format!("/api/bots/{bot}/approvals/{approval}/approve");
        let (status, approved) = fx.owner(Method::POST, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{class}: {approved}");
        let (status, executed) = fx.screen_approve(&bot, approval).await;
        assert_eq!(status, StatusCode::OK, "{class}: {executed}");
        assert_eq!(executed["status"], "consumed", "{class}: {executed}");
    }
}
