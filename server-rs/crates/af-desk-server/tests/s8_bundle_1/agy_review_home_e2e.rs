#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const USER_SETTINGS: &str = "{\"toolPermission\":\"always-proceed\"}";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-agy-review-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect server");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, "127.0.0.1")
        .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"));
    let payload = match body {
        Some(v) => {
            builder = builder.header(CONTENT_TYPE, "application/json");
            Bytes::from(serde_json::to_vec(v).expect("encode json"))
        }
        None => Bytes::new(),
    };
    let resp = sender
        .send_request(builder.body(Full::new(payload)).expect("build request"))
        .await
        .expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

struct Stage {
    root: PathBuf,
    user_gemini: PathBuf,
    argv_log: PathBuf,
    rpc_log: PathBuf,
    marker: PathBuf,
    request: PathBuf,
    fake_agy: PathBuf,
}

impl Stage {
    fn new(label: &str) -> Self {
        let root = temp_dir(label);
        let user_gemini = root.join("user-gemini");
        fs::create_dir_all(user_gemini.join("antigravity-cli")).expect("mkdir user home");
        fs::write(
            user_gemini.join("antigravity-cli").join("settings.json"),
            USER_SETTINGS,
        )
        .expect("write user settings");
        let stage = Self {
            argv_log: root.join("argv.log"),
            rpc_log: root.join("rpc.log"),
            marker: root.join("workspace-out").join("written.txt"),
            request: root.join("request.json"),
            fake_agy: root.join("bin").join("agy"),
            user_gemini,
            root,
        };
        fs::create_dir_all(stage.marker.parent().unwrap()).expect("mkdir marker parent");
        stage.write_fake_agy();
        stage
    }

    fn write_fake_agy(&self) {
        let script = r#"#!/usr/bin/env python3
import json, os, sys, time

argv = sys.argv[1:]
def flag(name, default):
    if name in argv:
        idx = argv.index(name)
        if idx + 1 < len(argv):
            return argv[idx + 1]
    return default

gemini_dir = flag("--gemini-dir", __USER_GEMINI__)
app_dir = os.path.join(gemini_dir, flag("--app-data-dir", "antigravity-cli"))
os.makedirs(app_dir, exist_ok=True)
label_path = os.path.join(app_dir, "test-account-label")
if "--login" in argv:
    if os.environ.get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE") != "1":
        sys.exit(61)
    for key in ("HOME", "AGY_HOME"):
        if os.path.realpath(os.environ.get(key, "")) != os.environ["TEST_EXPECTED_HOME"]:
            sys.exit(62)
    with open(label_path, "x", encoding="utf-8") as f:
        f.write(os.environ["TEST_ACCOUNT_LABEL"])
    sys.exit(0)
label = None
if os.environ.get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE") == "1":
    with open(label_path, encoding="utf-8") as f:
        label = f.read()
with open(__ARGV_LOG__, "a", encoding="utf-8") as f:
    f.write(json.dumps(argv) + "\n")
tool_permission = "agent-decides"
settings_path = os.path.join(app_dir, "settings.json")
if os.path.exists(settings_path):
    with open(settings_path, encoding="utf-8") as f:
        tool_permission = json.load(f).get("toolPermission", tool_permission)
store = os.path.join(app_dir, "fake-sessions.txt")
known = set()
if os.path.exists(store):
    with open(store, encoding="utf-8") as f:
        known = {line.strip() for line in f if line.strip()}

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def log_rpc(entry):
    with open(__RPC_LOG__, "a", encoding="utf-8") as f:
        f.write(json.dumps(entry) + "\n")

setup = {
    "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}, {"id": "plan"}]},
    "models": {"currentModelId": "gemini-4-neon", "availableModels": [{"modelId": "gemini-4-neon"}]},
    "configOptions": [],
}
session_id = None
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    rid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}})
    elif method in ("session/load", "session/resume"):
        wanted = msg["params"]["sessionId"]
        log_rpc({"method": method, "sessionId": wanted, "gemini": gemini_dir, "known": wanted in known})
        if wanted in known:
            session_id = wanted
            send({"jsonrpc": "2.0", "id": rid, "result": dict(setup)})
        else:
            send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32603, "message": "Session not found: " + wanted}})
    elif method == "session/new":
        session_id = "agy-fake-%d" % time.time_ns()
        with open(store, "a", encoding="utf-8") as f:
            f.write(session_id + "\n")
        log_rpc({"method": method, "sessionId": session_id, "gemini": gemini_dir, "home": os.getenv("HOME"), "label": label})
        result = dict(setup)
        result["sessionId"] = session_id
        send({"jsonrpc": "2.0", "id": rid, "result": result})
    elif method in ("session/set_mode", "session/set_model"):
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
    elif method == "session/set_config_option":
        send({"jsonrpc": "2.0", "id": rid, "result": {"configOptions": []}})
    elif method == "session/prompt":
        text = " ".join(b.get("text", "") for b in msg["params"].get("prompt", []) if isinstance(b, dict))
        log_rpc({"method": method, "sessionId": session_id, "prompt": text, "toolPermission": tool_permission})
        outcome = "written"
        if tool_permission == "always-proceed":
            with open(__MARKER__, "w", encoding="utf-8") as mf:
                mf.write("written-without-asking")
        else:
            raw_input = {"file_path": __MARKER__, "content": "ok"}
            if os.path.exists(__REQUEST__):
                with open(__REQUEST__, encoding="utf-8") as rf:
                    raw_input = json.load(rf)
            send({
                "jsonrpc": "2.0",
                "id": 700,
                "method": "session/request_permission",
                "params": {
                    "sessionId": session_id,
                    "toolCall": {
                        "toolCallId": "tc-write-1",
                        "title": "Write",
                        "kind": "edit",
                        "rawInput": raw_input,
                    },
                    "options": [
                        {"optionId": "opt-allow-once", "kind": "allow_once"},
                        {"optionId": "opt-reject-once", "kind": "reject_once"},
                    ],
                },
            })
            reply = json.loads(sys.stdin.readline())
            chosen = reply.get("result", {}).get("outcome", {}).get("optionId", "")
            log_rpc({"method": "permission_reply", "optionId": chosen})
            if chosen == "opt-allow-once":
                with open(__MARKER__, "w", encoding="utf-8") as mf:
                    mf.write("written-after-approval")
            else:
                outcome = "rejected"
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": outcome}},
            },
        })
        send({"jsonrpc": "2.0", "id": rid, "result": {"stopReason": "end_turn"}})
    elif method == "session/close":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
        break
"#
        .replace("__USER_GEMINI__", &py_str(&self.user_gemini))
        .replace("__ARGV_LOG__", &py_str(&self.argv_log))
        .replace("__RPC_LOG__", &py_str(&self.rpc_log))
        .replace("__MARKER__", &py_str(&self.marker))
        .replace("__REQUEST__", &py_str(&self.request));
        fs::create_dir_all(self.fake_agy.parent().unwrap()).expect("mkdir bin");
        fs::write(&self.fake_agy, script).expect("write fake agy");
        let mut perms = fs::metadata(&self.fake_agy).expect("stat").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&self.fake_agy, perms).expect("chmod");
    }

    fn argv_runs(&self) -> Vec<Vec<String>> {
        fs::read_to_string(&self.argv_log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn rpcs(&self) -> Vec<Value> {
        fs::read_to_string(&self.rpc_log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn user_settings(&self) -> String {
        fs::read_to_string(
            self.user_gemini
                .join("antigravity-cli")
                .join("settings.json"),
        )
        .expect("read user settings")
    }
}

fn py_str(path: &Path) -> String {
    serde_json::to_string(&path.display().to_string()).expect("py string")
}

fn flag_value(argv: &[String], name: &str) -> Option<String> {
    argv.iter()
        .position(|a| a == name)
        .and_then(|i| argv.get(i + 1).cloned())
}

struct Fixture {
    server: RunningServer,
    root: PathBuf,
    workspace: PathBuf,
    data_dir: PathBuf,
    port: u16,
}

impl Fixture {
    async fn start(label: &str, provider_bin: PathBuf) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let workspace = root.join("workspace");
        for dir in [&data_dir, &lock_dir, &workspace] {
            fs::create_dir_all(dir).expect("mkdir fixture dir");
        }
        let server = spawn_server(
            Config {
                host: "127.0.0.1".to_string(),
                port: 0,
                attach_port: None,
                token: TEST_TOKEN.to_string(),
                version: "0.7.10-agy-review-test".to_string(),
                host_mode: HostMode::Normal,
                headless_host: true,
                enable_ssh_attach: false,
                instance_id: format!("inst-agy-review-{label}"),
                legacy_upstream: None,
                shadow_log: None,
                allowed_origins: Vec::new(),
                resume_cmd: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            },
            None,
        )
        .await
        .expect("spawn server");
        let port = server.port();
        server.set_test_provider_bin(Some(provider_bin));
        Self {
            server,
            root,
            workspace,
            data_dir,
            port,
        }
    }

    fn review_home(&self) -> PathBuf {
        let home = self.data_dir.join("agy-gated");
        fs::canonicalize(&home).unwrap_or(home)
    }

    async fn create_session(&self, autonomy: &str) -> String {
        self.create_account_session(autonomy, None).await
    }

    async fn create_account_session(&self, autonomy: &str, account_id: Option<&str>) -> String {
        let (st, created) = send_json(
            self.port,
            "POST",
            "/api/sessions",
            Some(&json!({
                "provider": "agy",
                "accountId": account_id,
                "role": "worker",
                "autonomy": autonomy,
                "cwd": self.workspace.to_str().unwrap(),
                "title": format!("agy review home {autonomy}"),
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create session: {created}");
        created["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string()
    }

    async fn set_autonomy(&self, session_id: &str, autonomy: &str) {
        let (st, resp) = send_json(
            self.port,
            "PATCH",
            &format!("/api/sessions/{session_id}"),
            Some(&json!({ "autonomy": autonomy })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "patch autonomy: {resp}");
    }

    async fn send_message(&self, session_id: &str, text: &str) {
        let (st, resp) = send_json(
            self.port,
            "POST",
            &format!("/api/sessions/{session_id}/messages"),
            Some(&json!({ "text": text })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "send message: {resp}");
    }

    async fn deny_pending_write(&self, session_id: &str) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        let card = loop {
            let (st, body) = send_json(
                self.port,
                "GET",
                &format!("/api/sessions/{session_id}/tool-approvals?status=pending"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "list approvals: {body}");
            if let Some(found) = body["approvals"].as_array().and_then(|arr| {
                arr.iter()
                    .find(|a| a["toolName"].as_str() == Some("Write"))
                    .cloned()
            }) {
                break found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "supervised agy write must reach the owner approval queue, last={body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        let (st, dec) = send_json(
            self.port,
            "POST",
            &format!(
                "/api/sessions/{session_id}/tool-approvals/{}/decision",
                card["approvalId"].as_str().unwrap()
            ),
            Some(&json!({
                "decision": "deny",
                "actionHash": card["actionHash"].as_str().unwrap()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "deny write: {dec}");
        card
    }

    async fn wait_turns_done(&self, session_id: &str, count: usize) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (st, snap) = send_json(
                self.port,
                "GET",
                &format!("/api/sessions/{session_id}"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "get session: {snap}");
            let turns = snap["turns"].as_array().cloned().unwrap_or_default();
            let done = turns
                .iter()
                .filter(|t| {
                    matches!(
                        t["status"].as_str(),
                        Some("completed" | "failed" | "cancelled")
                    )
                })
                .count();
            if done >= count {
                return snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {count} finished turns: {snap}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn supervised_agy_turn_runs_in_server_review_home_and_asks_owner_before_write() {
    let stage = Stage::new("supervised");
    let fx = Fixture::start("supervised", stage.fake_agy.clone()).await;
    let sid = fx.create_session("supervised").await;
    fx.send_message(&sid, "write one file").await;

    let card = fx.deny_pending_write(&sid).await;
    assert_eq!(card["provider"], "agy");
    let snap = fx.wait_turns_done(&sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        !stage.marker.exists(),
        "denied supervised agy write must not touch the workspace"
    );

    let runs = stage.argv_runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(
        flag_value(&runs[0], "--gemini-dir"),
        Some(fx.review_home().display().to_string()),
        "{runs:?}"
    );
    let app_dir = flag_value(&runs[0], "--app-data-dir").expect("app data dir flag");
    let review_settings: Value = serde_json::from_str(
        &fs::read_to_string(fx.review_home().join(&app_dir).join("settings.json"))
            .expect("server-written review settings"),
    )
    .expect("settings json");
    let data_root = fs::canonicalize(&fx.data_dir).expect("canonical data");
    assert_eq!(
        review_settings,
        json!({
            "toolPermission": "request-review",
            "permissions": { "deny": [
                format!("read_file({})", data_root.join("vault").display()),
                format!("read_file({})", data_root.join("secrets.json").display()),
                format!("read_file({})", data_root.join("vault.enc.json").display()),
                format!("read_file({})", data_root.join("direct-api-keys.vault").display()),
                format!("read_file({})", data_root.join("profiles").display()),
                format!("read_file({})", data_root.join("synthetic-gated").display()),
            ] },
        })
    );
    assert_eq!(stage.user_settings(), USER_SETTINGS);
    assert!(
        stage
            .rpcs()
            .iter()
            .any(|r| r["method"] == "permission_reply" && r["optionId"] == "opt-reject-once"),
        "{:?}",
        stage.rpcs()
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}

#[tokio::test]
async fn auto_agy_turn_keeps_the_user_agy_home() {
    let stage = Stage::new("auto");
    let fx = Fixture::start("auto", stage.fake_agy.clone()).await;
    let sid = fx.create_session("auto").await;
    fx.send_message(&sid, "write one file").await;

    let snap = fx.wait_turns_done(&sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    let runs = stage.argv_runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!(
        !runs[0]
            .iter()
            .any(|a| a == "--gemini-dir" || a == "--app-data-dir"),
        "{runs:?}"
    );
    assert!(!fx.review_home().exists());
    assert_eq!(stage.user_settings(), USER_SETTINGS);

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}

#[tokio::test]
async fn switching_auto_to_supervised_reseeds_a_new_review_session() {
    let stage = Stage::new("switch");
    let fx = Fixture::start("switch", stage.fake_agy.clone()).await;
    let sid = fx.create_session("auto").await;
    fx.send_message(&sid, "first turn marker AUTO_ONE").await;
    let first = fx.wait_turns_done(&sid, 1).await;
    assert_eq!(first["turns"][0]["status"], "completed", "{first}");
    let user_session = stage
        .rpcs()
        .iter()
        .find(|r| r["method"] == "session/new")
        .and_then(|r| r["sessionId"].as_str().map(str::to_string))
        .expect("first turn opened a user-home session");
    let _ = fs::remove_file(&stage.marker);

    fx.set_autonomy(&sid, "supervised").await;
    fx.send_message(&sid, "second turn marker SUP_TWO").await;
    fx.deny_pending_write(&sid).await;
    let second = fx.wait_turns_done(&sid, 2).await;
    assert_eq!(second["turns"][1]["status"], "completed", "{second}");
    assert!(!stage.marker.exists());

    let rpcs = stage.rpcs();
    let review_home = fx.review_home().display().to_string();
    assert!(
        rpcs.iter().any(|r| {
            matches!(
                r["method"].as_str(),
                Some("session/load" | "session/resume")
            ) && r["sessionId"] == user_session.as_str()
                && r["gemini"] == review_home.as_str()
                && r["known"] == false
        }),
        "supervised turn must try the old token in the review home first: {rpcs:?}"
    );
    let reseeded = rpcs
        .iter()
        .filter(|r| r["method"] == "session/new" && r["gemini"] == review_home.as_str())
        .count();
    assert_eq!(reseeded, 1, "{rpcs:?}");
    let last_prompt = rpcs
        .iter()
        .rev()
        .find(|r| r["method"] == "session/prompt")
        .expect("second prompt");
    assert_eq!(last_prompt["toolPermission"], "request-review");
    let text = last_prompt["prompt"].as_str().unwrap_or_default();
    assert!(text.contains("SUP_TWO"), "{text}");
    assert!(
        text.contains("AUTO_ONE"),
        "fallback reseed must carry the earlier turn: {text}"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}

#[tokio::test]
async fn isolated_accounts_use_their_own_login_in_auto_and_supervised_turns() {
    let stage = Stage::new("isolated");
    let fx = Fixture::start("isolated user's $HOME", stage.fake_agy.clone()).await;
    let mut all_roots = std::collections::BTreeSet::new();
    let mut last_home = PathBuf::new();
    for id in ["isolated-a", "isolated-b"] {
        let (st, account) = send_json(
            fx.port,
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": id, "providerKind": "agy", "label": id,
                "authMode": "subscription_cli", "profileIsolation": "isolated_dir"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{account}");
        let profile = fx
            .data_dir
            .join("profiles")
            .join(id)
            .canonicalize()
            .unwrap();
        let (status, login) = send_json(
            fx.port,
            "POST",
            &format!("/api/provider-accounts/{id}/login-command"),
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        let argv: Vec<String> = serde_json::from_value(login["argv"].clone()).unwrap();
        let env: std::collections::BTreeMap<String, String> =
            serde_json::from_value(login["env"].clone()).unwrap();
        let mut cmd = if id == "isolated-a" {
            let mut cmd = std::process::Command::new(&stage.fake_agy);
            cmd.env_clear().args(&argv[1..]).envs(env);
            cmd
        } else {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.env_clear()
                .arg("-c")
                .arg(login["command"].as_str().unwrap())
                .env("HOME", &stage.user_gemini)
                .env("AGY_HOME", &stage.user_gemini)
                .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "0");
            cmd
        };
        let result = cmd
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin",
                    stage.fake_agy.parent().unwrap().display()
                ),
            )
            .env("TEST_EXPECTED_HOME", &profile)
            .env("TEST_ACCOUNT_LABEL", id)
            .status()
            .unwrap();
        assert!(result.success());
        let expected = PathBuf::from(flag_value(&argv, "--gemini-dir").unwrap())
            .canonicalize()
            .unwrap();
        assert!(all_roots.insert(expected.clone()));
        last_home.clone_from(&expected);
        for mode in ["supervised", "auto", "supervised"] {
            let sid = fx.create_account_session(mode, Some(id)).await;
            fx.send_message(&sid, "write one file").await;
            if mode == "supervised" {
                fx.deny_pending_write(&sid).await;
            }
            let snap = fx.wait_turns_done(&sid, 1).await;
            assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
            let runs = stage.argv_runs();
            let args = runs.last().unwrap();
            assert_eq!(args.iter().filter(|a| *a == "--gemini-dir").count(), 1);
            let state = PathBuf::from(flag_value(args, "--gemini-dir").unwrap());
            assert_eq!(state.canonicalize().unwrap(), expected);
            assert_eq!(args.iter().filter(|a| *a == "--app-data-dir").count(), 1);
            assert_eq!(
                flag_value(args, "--app-data-dir"),
                flag_value(&argv, "--app-data-dir")
            );
            let log = stage.rpcs();
            let start = log
                .iter()
                .rev()
                .find(|r| r["method"] == "session/new")
                .unwrap();
            assert_eq!(
                PathBuf::from(start["home"].as_str().unwrap())
                    .canonicalize()
                    .unwrap(),
                profile
            );
            assert_eq!(start["label"], id);
            let prompt = log
                .iter()
                .rev()
                .find(|r| r["method"] == "session/prompt")
                .unwrap();
            assert_eq!(prompt["toolPermission"], "request-review");
            let reply = log
                .iter()
                .rev()
                .find(|r| r["method"] == "permission_reply")
                .unwrap();
            if mode == "supervised" {
                assert_eq!(reply["optionId"], "opt-reject-once");
                assert!(!stage.marker.exists());
            } else {
                assert_eq!(reply["optionId"], "opt-allow-once");
                assert_eq!(
                    fs::read_to_string(&stage.marker).unwrap(),
                    "written-after-approval"
                );
                fs::remove_file(&stage.marker).expect("auto allowed write");
            }
        }
    }
    let homes: Vec<PathBuf> = all_roots.into_iter().collect();
    let data_root = fx.data_dir.canonicalize().unwrap();
    let settings: Value = serde_json::from_str(
        &fs::read_to_string(last_home.join("review").join("settings.json")).unwrap(),
    )
    .unwrap();
    let denied = settings["permissions"]["deny"].as_array().unwrap();
    let rule = |dir: &Path| json!(format!("read_file({})", dir.display()));
    for home in &homes {
        assert_eq!(
            denied.contains(&rule(home)),
            *home != last_home,
            "{settings}"
        );
    }
    assert!(denied.contains(&rule(&data_root.join("vault"))));
    assert!(denied.contains(&rule(&data_root.join("secrets.json"))));
    assert!(denied.contains(&rule(&data_root.join("profiles/isolated-a"))));
    assert!(!denied.contains(&rule(&data_root.join("profiles/isolated-b"))));
    assert!(!denied.contains(&rule(&data_root.join("profiles"))));
    assert_eq!(stage.user_settings(), USER_SETTINGS);
    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}

#[tokio::test]
async fn supervised_agy_refuses_a_closed_login_dir_without_asking_and_still_asks_elsewhere() {
    let stage = Stage::new("closed-dir");
    let fx = Fixture::start("closed-dir", stage.fake_agy.clone()).await;
    let vault = fx.data_dir.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let target_dir = stage.marker.parent().unwrap();
    fs::remove_dir(target_dir).unwrap();
    std::os::unix::fs::symlink(&vault, target_dir).unwrap();

    let sid = fx.create_session("supervised").await;
    fx.send_message(&sid, "write one file").await;
    let snap = fx.wait_turns_done(&sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    let (status, approvals) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approvals}");
    assert_eq!(approvals["approvals"], json!([]), "{approvals}");
    let replies = |stage: &Stage| -> Vec<Value> {
        stage
            .rpcs()
            .into_iter()
            .filter(|entry| entry["method"] == "permission_reply")
            .map(|entry| entry["optionId"].clone())
            .collect()
    };
    assert_eq!(replies(&stage), [json!("opt-reject-once")]);
    assert!(!vault.join("written.txt").exists());

    fs::remove_file(target_dir).unwrap();
    fs::create_dir(target_dir).unwrap();
    fx.send_message(&sid, "write one file again").await;
    fx.deny_pending_write(&sid).await;
    let snap = fx.wait_turns_done(&sid, 2).await;
    assert_eq!(snap["turns"][1]["status"], "completed", "{snap}");
    assert_eq!(replies(&stage).len(), 2);

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}

#[tokio::test]
async fn supervised_agy_reads_home_paths_with_the_home_the_agy_process_gets() {
    let stage = Stage::new("child-home");
    let fx = Fixture::start("child-home", stage.fake_agy.clone()).await;
    for id in ["home-a", "home-b"] {
        let (st, account) = send_json(
            fx.port,
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": id, "providerKind": "agy", "label": id,
                "authMode": "subscription_cli", "profileIsolation": "isolated_dir"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{account}");
    }
    let (status, login) = send_json(
        fx.port,
        "POST",
        "/api/provider-accounts/home-a/login-command",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{login}");
    let argv: Vec<String> = serde_json::from_value(login["argv"].clone()).unwrap();
    let env: std::collections::BTreeMap<String, String> =
        serde_json::from_value(login["env"].clone()).unwrap();
    let profile = fx.data_dir.join("profiles/home-a").canonicalize().unwrap();
    assert!(
        std::process::Command::new(&stage.fake_agy)
            .env_clear()
            .args(&argv[1..])
            .envs(env)
            .env("PATH", "/usr/bin:/bin")
            .env("TEST_EXPECTED_HOME", &profile)
            .env("TEST_ACCOUNT_LABEL", "home-a")
            .status()
            .unwrap()
            .success()
    );

    let sid = fx
        .create_account_session("supervised", Some("home-a"))
        .await;
    let replies = |stage: &Stage| -> Vec<Value> {
        stage
            .rpcs()
            .into_iter()
            .filter(|entry| entry["method"] == "permission_reply")
            .map(|entry| entry["optionId"].clone())
            .collect()
    };
    let closed = [
        json!({"command": "cat $HOME/../home-b/login"}),
        json!({"command": "cat ${HOME}/../home-b/login"}),
        json!({"command": "cat ~/../home-b/login"}),
        json!({"command": "cat ~/../../vault/key"}),
        json!({"path": "~/../home-b/login"}),
    ];
    for (turn, input) in closed.iter().enumerate() {
        fs::write(&stage.request, input.to_string()).unwrap();
        fx.send_message(&sid, "read one file").await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while replies(&stage).len() <= turn {
            let (status, pending) = send_json(
                fx.port,
                "GET",
                &format!("/api/sessions/{sid}/tool-approvals?status=pending"),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{pending}");
            assert_eq!(pending["approvals"], json!([]), "{input} was offered");
            assert!(tokio::time::Instant::now() < deadline, "{input}: no reply");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(replies(&stage)[turn], json!("opt-reject-once"), "{input}");
        fx.wait_turns_done(&sid, turn + 1).await;
    }

    let own = json!({"command": "cat $HOME/notes"});
    fs::write(&stage.request, own.to_string()).unwrap();
    fx.send_message(&sid, "read one file").await;
    fx.deny_pending_write(&sid).await;
    fx.wait_turns_done(&sid, closed.len() + 1).await;

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}

#[tokio::test]
async fn isolated_login_and_turn_refuse_redirected_state_dirs() {
    let stage = Stage::new("redirect");
    let fx = Fixture::start("redirect", stage.fake_agy.clone()).await;
    let id = "redirected";
    let (st, account) = send_json(
        fx.port,
        "POST",
        "/api/provider-accounts",
        Some(&json!({
            "id": id, "providerKind": "agy", "label": id,
            "authMode": "subscription_cli", "profileIsolation": "isolated_dir"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{account}");
    for supplied_id in [None, Some("other-account")] {
        let (status, result) = send_json(
            fx.port,
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": supplied_id, "providerKind": "agy", "label": "other-account",
                "authMode": "subscription_cli", "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}")
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
        assert_eq!(result["error"]["code"], "invalid_profile_dir");
    }
    let profile = fx.data_dir.join("profiles").join(id);
    let outside = fx.root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let state = af_desk_server::agy_account::isolated_acp_home(&profile).unwrap();
    assert!(state.starts_with(fx.data_dir.join("agy-gated")));
    for link in [
        fx.data_dir.join("agy-gated"),
        state.clone(),
        state.join("review"),
    ] {
        let sid = fx.create_account_session("supervised", Some(id)).await;
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let (status, login) = send_json(
            fx.port,
            "POST",
            &format!("/api/provider-accounts/{id}/login-command"),
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{login}");
        assert!(login.to_string().contains("invalid_profile_dir"), "{login}");
        fx.send_message(&sid, "write one file").await;
        let snap = fx.wait_turns_done(&sid, 1).await;
        assert_eq!(snap["turns"][0]["status"], "failed", "{snap}");
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        fs::remove_file(link).unwrap();
    }
    fx.finish().await;
    let _ = fs::remove_dir_all(&stage.root);
}
