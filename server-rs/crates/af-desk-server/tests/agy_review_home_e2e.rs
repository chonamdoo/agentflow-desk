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
        log_rpc({"method": method, "sessionId": session_id, "gemini": gemini_dir})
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
                        "rawInput": {"file_path": __MARKER__, "content": "ok"},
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
        .replace("__MARKER__", &py_str(&self.marker));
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
        let (st, created) = send_json(
            self.port,
            "POST",
            "/api/sessions",
            Some(&json!({
                "provider": "agy",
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
    assert_eq!(
        review_settings,
        json!({ "toolPermission": "request-review" })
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
