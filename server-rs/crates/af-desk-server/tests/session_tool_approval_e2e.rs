#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::{ConsumeSessionToolApprovalInput, DeskDb};
use af_desk_server::agy_acp::permission_outcome_for_policy;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_without_af_projector};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TS_HOST: &str = "desk-mac.tailnet.ts.net";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-g1-approval-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_executable(path: &Path, script: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(path, script).expect("write script");
    let mut perms = fs::metadata(path).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

async fn send_json_with_headers(
    port: u16,
    method: &str,
    path: &str,
    host_header: Option<&str>,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, http::HeaderMap, Value) {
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
        .header(HOST, host_header.unwrap_or("127.0.0.1"));
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header(CONTENT_TYPE, "application/json");
            Bytes::from(serde_json::to_vec(v).expect("encode json"))
        }
        None => Bytes::new(),
    };
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, headers, parsed)
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    host_header: Option<&str>,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let (status, _, parsed) =
        send_json_with_headers(port, method, path, host_header, bearer, body).await;
    (status, parsed)
}

fn write_stateful_stub_tailscale(dir: &Path, state_file: &Path) -> PathBuf {
    let script_path = dir.join("tailscale-stub");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"{host}\"],\"Self\":{{\"DNSName\":\"{host}.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"{host}:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '{{}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
           sp=\"${{4#--https=}}\"\n\
           printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           for a in \"$@\"; do\n\
             if [ \"$a\" = \"off\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
           done\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        host = TS_HOST,
        state = state_file.display(),
    );
    write_executable(&script_path, &script);
    script_path
}

fn write_fake_claude_stdio_script(path: &Path, argv_log: &Path, steps: &Value) {
    let steps_json = serde_json::to_string(steps).expect("steps json");
    let script = r#"#!/usr/bin/env python3
import json, os, sys

argv = sys.argv[1:]
settings_val = None
if "--settings" in argv:
    idx = argv.index("--settings")
    if idx + 1 < len(argv):
        settings_val = json.loads(argv[idx + 1])

init_line = sys.stdin.readline().strip()
with open(__ARGV_LOG__, "w", encoding="utf-8") as f:
    json.dump({"argv": argv, "settings": settings_val, "init_line": init_line, "cwd": os.getcwd()}, f)

steps = json.loads(__STEPS__)
results = []

for step in steps:
    req_id = step["request_id"]
    tool_name = step["tool_name"]
    tool_input = step["input"]
    marker = step.get("marker_file")
    call_id = step.get("tool_use_id")
    if call_id:
        sys.stdout.write(json.dumps({
            "type": "assistant",
            "message": {"content": [{"type": "tool_use", "id": call_id, "name": tool_name, "input": tool_input}]},
        }) + "\n")
    req = {
        "type": "control_request",
        "request_id": req_id,
        "request": {
            "subtype": "can_use_tool",
            "tool_name": tool_name,
            "input": tool_input,
        },
    }
    sys.stdout.write(json.dumps(req) + "\n")
    sys.stdout.flush()

    resp_line = sys.stdin.readline()
    if not resp_line:
        results.append(f"{req_id}:eof")
        continue
    resp = json.loads(resp_line)
    inner = resp.get("response", {}).get("response", {})
    behavior = inner.get("behavior", "deny")
    if behavior == "allow":
        with open(__ARGV_LOG__ + ".updated", "a", encoding="utf-8") as uf:
            uf.write(json.dumps(inner.get("updatedInput")) + "\n")
        if marker:
            with open(marker, "w", encoding="utf-8") as mf:
                mf.write("executed:" + req_id)
        results.append(f"{req_id}:allow")
    else:
        results.append(f"{req_id}:deny")
    if call_id:
        sys.stdout.write(json.dumps({
            "type": "user",
            "message": {"content": [{
                "type": "tool_result",
                "tool_use_id": call_id,
                "content": "ok" if behavior == "allow" else "The user doesn't want to proceed with this tool use.",
                "is_error": behavior != "allow",
            }]},
        }) + "\n")

summary = ",".join(results)
sys.stdout.write(json.dumps({
    "type": "assistant",
    "message": {
        "id": "msg_1",
        "model": "claude-sonnet-4-5",
        "content": [{"type": "text", "text": summary}],
    },
}) + "\n")
sys.stdout.write(json.dumps({
    "type": "result",
    "subtype": "success",
    "result": summary,
    "session_id": "cl-g1-1",
}) + "\n")
sys.stdout.flush()
"#
    .replace(
        "__ARGV_LOG__",
        &serde_json::to_string(&argv_log.display().to_string()).unwrap(),
    )
    .replace("__STEPS__", &serde_json::to_string(&steps_json).unwrap());
    write_executable(path, &script);
}

fn write_fake_agy_acp_script(path: &Path, steps: &Value) {
    let steps_json = serde_json::to_string(steps).expect("steps json");
    let script = r#"#!/usr/bin/env python3
import json, sys

steps = json.loads(__STEPS__)

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    rid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        try:
            with open(sys.argv[0] + ".session-cwd", "w", encoding="utf-8") as receipt:
                receipt.write(msg["params"]["cwd"])
        except OSError:
            pass
        send({
            "jsonrpc": "2.0",
            "id": rid,
            "result": {
                "sessionId": "agy-g1-1",
                "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}]},
                "models": {
                    "currentModelId": "claude-sonnet-5-5-high",
                    "availableModels": [{"modelId": "claude-sonnet-5-5-high"}],
                },
                "configOptions": [],
            },
        })
    elif method == "session/set_mode":
        mode_id = msg.get("params", {}).get("modeId")
        if mode_id:
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "agy-g1-1",
                    "update": {"sessionUpdate": "current_mode_update", "currentModeId": mode_id},
                },
            })
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
    elif method == "session/set_model":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
    elif method == "session/set_config_option":
        send({"jsonrpc": "2.0", "id": rid, "result": {"configOptions": []}})
    elif method == "session/prompt":
        outcomes = []
        silent = False
        for idx, step in enumerate(steps, start=100):
            perm_req_id = idx
            options = step.get("options", [
                {"optionId": "opt-allow-once", "kind": "allow_once"},
                {"optionId": "opt-allow-always", "kind": "allow_always"},
                {"optionId": "opt-reject-once", "kind": "reject_once"},
            ])
            if "option_meta" in step and options:
                first = dict(options[0])
                first["_meta"] = step["option_meta"]
                options = [first] + list(options[1:])
            tool_call = {
                "toolCallId": step["tool_call_id"],
                "title": step["title"],
                "kind": step["kind"],
                "rawInput": step["input"],
            }
            if "tool_call_meta" in step:
                tool_call["_meta"] = step["tool_call_meta"]
            params = {
                "sessionId": "agy-g1-1",
                "toolCall": tool_call,
                "options": options,
            }
            if "params_meta" in step:
                params["_meta"] = step["params_meta"]
            send({
                "jsonrpc": "2.0",
                "id": perm_req_id,
                "method": "session/request_permission",
                "params": params,
            })
            reply_raw = sys.stdin.readline()
            if not reply_raw:
                outcomes.append(f"{step['tool_call_id']}:eof")
                continue
            reply = json.loads(reply_raw)
            outcome = reply.get("result", {}).get("outcome", {})
            opt_id = outcome.get("optionId", "") if isinstance(outcome.get("optionId"), str) else ""
            if outcome == {"outcome": "cancelled"}:
                outcomes.append(f"{step['tool_call_id']}:cancelled")
                continue
            chosen_kind = next(
                (o.get("kind") for o in options if o.get("optionId") == opt_id and opt_id),
                None,
            )
            silent = step.get("silent_on") == opt_id
            marker = step.get("marker_file")
            if outcome.get("outcome") == "selected" and chosen_kind == "allow_once":
                if marker:
                    with open(marker, "w", encoding="utf-8") as mf:
                        mf.write("executed:" + step["tool_call_id"])
                outcomes.append(f"{step['tool_call_id']}:allow_once")
            else:
                outcomes.append(f"{step['tool_call_id']}:{opt_id or 'rejected'}")
        if not silent:
            summary = ",".join(outcomes)
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "agy-g1-1",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": summary},
                    },
                },
            })
        send({"jsonrpc": "2.0", "id": rid, "result": {"stopReason": "end_turn"}})
    elif method == "session/close":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
        break
"#
    .replace("__STEPS__", &serde_json::to_string(&steps_json).unwrap());
    write_executable(path, &script);
}

struct ApprovalFixture {
    server: RunningServer,
    root: PathBuf,
    workspace: PathBuf,
    data_dir: PathBuf,
    port: u16,
}

impl ApprovalFixture {
    async fn start(label: &str, provider_bin: PathBuf, ttl: Option<Duration>) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let workspace = root.join("workspace");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&workspace).expect("mkdir workspace");

        let server = spawn_server_without_af_projector(
            Config {
                host: "127.0.0.1".to_string(),
                port: 0,
                attach_port: None,
                token: TEST_TOKEN.to_string(),
                version: "0.7.10-g1-test".to_string(),
                host_mode: HostMode::Normal,
                headless_host: true,
                enable_ssh_attach: false,
                instance_id: format!("inst-g1-{label}"),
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
        if let Some(d) = ttl {
            server.set_test_tool_approval_ttl(Some(d));
        }

        Self {
            server,
            root,
            workspace,
            data_dir,
            port,
        }
    }

    async fn create_supervised_session(&self, provider: &str) -> String {
        self.create_supervised_session_for_project(provider, None)
            .await
    }

    async fn create_supervised_session_for_project(
        &self,
        provider: &str,
        project_id: Option<&str>,
    ) -> String {
        self.create_session(provider, "supervised", project_id)
            .await
    }

    async fn create_session(
        &self,
        provider: &str,
        autonomy: &str,
        project_id: Option<&str>,
    ) -> String {
        let (st, created) = send_json(
            self.port,
            "POST",
            "/api/sessions",
            None,
            Some(TEST_TOKEN),
            Some(&json!({
                "provider": provider,
                "role": "worker",
                "autonomy": autonomy,
                "cwd": self.workspace.to_str().unwrap(),
                "title": format!("G1 {autonomy} {provider}"),
                "projectId": project_id,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create session: {created}");
        created["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string()
    }

    async fn send_message(&self, session_id: &str, text: &str) {
        let (st, resp) = send_json(
            self.port,
            "POST",
            &format!("/api/sessions/{session_id}/messages"),
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "text": text })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "send message: {resp}");
    }

    async fn wait_pending_approval(&self, session_id: &str, expected_tool: &str) -> Value {
        self.wait_matching_approval(session_id, |name| name == expected_tool)
            .await
    }

    async fn wait_matching_approval(
        &self,
        session_id: &str,
        matches: impl Fn(&str) -> bool,
    ) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            let (st, body) = send_json(
                self.port,
                "GET",
                &format!("/api/sessions/{session_id}/tool-approvals?status=pending"),
                None,
                Some(TEST_TOKEN),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "list approvals: {body}");
            if let Some(found) = body["approvals"]
                .as_array()
                .and_then(|arr| {
                    arr.iter()
                        .find(|a| a["toolName"].as_str().is_some_and(&matches))
                })
                .cloned()
            {
                return found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for matching tool approval, last={body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn wait_turn_done(&self, session_id: &str) -> Value {
        Self::wait_turn_done_at(self.port, session_id).await
    }

    async fn wait_turn_done_at(port: u16, session_id: &str) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (st, snap) = send_json(
                port,
                "GET",
                &format!("/api/sessions/{session_id}"),
                None,
                Some(TEST_TOKEN),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "get session: {snap}");
            let status = snap["turns"]
                .as_array()
                .and_then(|t| t.last())
                .and_then(|t| t["status"].as_str());
            if matches!(status, Some("completed" | "failed" | "cancelled")) {
                return snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for turn done: {snap}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn teammates(&self, session_id: &str) -> Vec<Value> {
        let (st, snap) = send_json(
            self.port,
            "GET",
            &format!("/api/sessions/{session_id}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "get session: {snap}");
        snap["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| row["item"].clone())
            .filter(|item| item["kind"] == "subagent")
            .collect()
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[path = "support/codex_app.rs"]
mod codex_app;

#[tokio::test]
async fn codex_app_two_processes_answer_zero_independently() {
    if std::env::var("AFDESK_INACTIVITY_TIMEOUT_SECS").as_deref() != Ok("1") {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("codex_app_two_processes_answer_zero_independently")
            .env("AFDESK_INACTIVITY_TIMEOUT_SECS", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let stage = temp_dir("dual-approvals");
    let cli = stage.join("bin/codex");
    write_executable(&cli, &codex_app::script(None));
    let fx = ApprovalFixture::start("dual-approvals", cli, None).await;
    let (status, body) = send_json(
        fx.port,
        "PATCH",
        "/api/settings",
        None,
        Some(TEST_TOKEN),
        Some(&json!({"sessions":{"pmWorkTasks":true}})),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let state = fx.server.state();
    let db = state.db.as_ref().unwrap();
    let mut sessions = Vec::new();
    for name in [
        "one",
        "two",
        "unanswered",
        "side-effect",
        "limit",
        "stderr",
        "archived",
        "stale",
    ] {
        let path = fx.workspace.join(name);
        fs::create_dir_all(&path).unwrap();
        let (status, body) = send_json(
            fx.port,
            "POST",
            "/api/sessions",
            None,
            Some(TEST_TOKEN),
            Some(&json!({"provider":"codex","role":"worker","cwd":path,"autonomy":"auto"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let sid = body["sessionId"].as_str().unwrap().to_owned();
        fx.send_message(&sid, "delegate").await;
        let ready = fx.wait_turn_done(&sid).await;
        assert!(ready.to_string().contains("team ready"), "{ready}");
        assert_eq!(
            db.get_session(&sid).unwrap().resume_token.as_deref(),
            Some("leader")
        );
        sessions.push(sid);
    }
    let [
        first,
        second,
        unanswered,
        side_effect,
        limit,
        stderr,
        archived,
        stale,
    ]: [String; 8] = sessions.try_into().unwrap();
    fx.send_message(&first, "review").await;
    fx.send_message(&second, "review").await;
    let a = fx.wait_pending_approval(&first, "Bash").await;
    let b = fx.wait_pending_approval(&second, "Bash").await;
    let record = |card: &Value| {
        db.get_session_tool_approval(card["approvalId"].as_str().unwrap())
            .unwrap()
            .unwrap()
    };
    let steer = |card: &Value| {
        let sender = state.batch3_state.session.steering.lock().unwrap()[&record(card).turn_id]
            .sender
            .clone();
        async move {
            let (reply, rx) = tokio::sync::oneshot::channel();
            sender
                .send(af_desk_server::providers::drivers::Steer {
                    text: "change course".into(),
                    reply,
                })
                .await
                .expect("send steer");
            assert!(
                tokio::time::timeout(Duration::from_secs(3), rx)
                    .await
                    .unwrap()
                    .unwrap()
            );
        }
    };
    steer(&a).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let keys = [record(&a).request_id, record(&b).request_id];
    assert_ne!(keys[0], keys[1], "two processes reused approval zero");
    assert!(keys.iter().all(|key| key.ends_with(":0")));
    assert_eq!(
        decide_card(&fx, &second, &b, "deny").await.0,
        StatusCode::OK
    );
    assert_eq!(
        decide_card(&fx, &first, &a, "approve").await.0,
        StatusCode::OK
    );
    for (sid, reply) in [(&first, "accept"), (&second, "decline")] {
        let snap = fx.wait_turn_done(sid).await;
        assert_eq!(
            snap["turns"].as_array().unwrap().last().unwrap()["status"],
            "completed",
            "{snap}"
        );
        assert!(
            snap["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["item"]["kind"] == "assistant_message"
                    && row["item"]["text"] == reply),
            "{snap}"
        );
    }
    let scenario = stage.join("bin/scenario");
    fs::write(&scenario, "unanswered").unwrap();
    fx.send_message(&unanswered, "review").await;
    let pending = fx.wait_pending_approval(&unanswered, "Bash").await;
    steer(&pending).await;
    let snap = fx.wait_turn_done(&unanswered).await;
    assert_eq!(
        snap["turns"][1]["error"]["code"], "steer_unanswered",
        "{snap}"
    );
    assert_eq!(record(&pending).status, "expired");
    assert_eq!(
        db.get_session(&unanswered).unwrap().resume_token.as_deref(),
        Some("leader")
    );
    for (sid, mode, expected) in [
        (&side_effect, "side-effect", "session_not_found"),
        (&stderr, "stderr", "usage_limit_reached"),
        (&limit, "limit", "usage_limit_reached"),
    ] {
        fs::write(&scenario, mode).unwrap();
        fx.send_message(sid, "review").await;
        let snap = fx.wait_turn_done(sid).await;
        assert_eq!(snap["turns"][1]["error"]["code"], expected, "{mode} {snap}");
    }
    fs::write(&scenario, "archived").unwrap();
    fx.send_message(&archived, "review").await;
    let snap = fx.wait_turn_done(&archived).await;
    assert_eq!(snap["turns"][1]["status"], "completed", "{snap}");
    assert!(snap.to_string().contains("restored thread"), "{snap}");
    fs::write(&scenario, "stale").unwrap();
    fx.send_message(&stale, "review").await;
    let snap = fx.wait_turn_done(&stale).await;
    assert_eq!(snap["turns"][1]["status"], "completed", "{snap}");
    assert!(snap.to_string().contains("fresh exec"), "{snap}");
    fx.finish().await;
    fs::remove_dir_all(stage).unwrap();
}

#[tokio::test]
async fn claude_supervised_stdio_approve_executes_and_deny_blocks_with_permissions_ask() {
    let stage = temp_dir("claude-approve-deny-stage");
    let ws_expected = stage.join("markers");
    fs::create_dir_all(&ws_expected).unwrap();
    let allowed_marker = ws_expected.join("allowed.marker");
    let denied_marker = ws_expected.join("denied.marker");
    let argv_log = stage.join("argv.json");
    let fake_claude = stage.join("bin/claude");

    write_fake_claude_stdio_script(
        &fake_claude,
        &argv_log,
        &json!([
            {
                "request_id": "req-edit-1",
                "tool_name": "Edit",
                "input": { "file_path": allowed_marker.to_str().unwrap(), "content": "ok" },
                "marker_file": allowed_marker.to_str().unwrap(),
            },
            {
                "request_id": "req-bash-2",
                "tool_name": "Bash",
                "input": { "command": "echo should-not-run" },
                "marker_file": denied_marker.to_str().unwrap(),
            }
        ]),
    );

    let fx = ApprovalFixture::start("claude-approve-deny", fake_claude, None).await;
    let (status, project) = send_json(
        fx.port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "source": { "type": "local", "path": fx.workspace } })),
    )
    .await;
    assert!(status.is_success(), "{project}");
    let project_id = project["project"]["id"].as_str().unwrap();
    let sid = fx
        .create_supervised_session_for_project("claude", Some(project_id))
        .await;
    let public_id = "approval-fixture-public";
    let stored_path = fx
        .server
        .state()
        .db
        .as_ref()
        .unwrap()
        .get_project(project_id)
        .unwrap()
        .path;
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&fx.data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1", "projects": [{"id": public_id, "path": stored_path, "board": {"runs": []}}]
        }))
        .unwrap();
    assert!(applied.is_complete());
    fx.send_message(&sid, "run two tools").await;

    let edit_card = fx.wait_pending_approval(&sid, "Edit").await;
    assert_eq!(edit_card["riskLevel"], "medium");
    assert_eq!(edit_card["mobileApprovable"], true);
    assert_ne!(project_id, public_id);
    assert_eq!(edit_card["projectId"], public_id);
    fs::rename(
        fx.data_dir.join("projection.db"),
        fx.root.join("saved-projection.db"),
    )
    .unwrap();
    let process: Value = serde_json::from_slice(&fs::read(&argv_log).unwrap()).unwrap();
    let effective_cwd = fs::canonicalize(edit_card["executionCwd"].as_str().unwrap()).unwrap();
    assert_eq!(effective_cwd, Path::new(process["cwd"].as_str().unwrap()));
    assert_eq!(effective_cwd, fs::canonicalize(&fx.workspace).unwrap());
    let edit_aid = edit_card["approvalId"].as_str().unwrap();
    let edit_hash = edit_card["actionHash"].as_str().unwrap();
    assert_eq!(edit_hash.len(), 64);

    let (st, dec) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{edit_aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "actionHash": edit_hash })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "approve edit: {dec}");

    let bash_card = fx.wait_pending_approval(&sid, "Bash").await;
    assert_eq!(
        bash_card["projectId"], public_id,
        "the public ID checked at turn start is kept without a registry read"
    );
    assert_eq!(bash_card["executionCwd"], edit_card["executionCwd"]);
    assert_eq!(bash_card["riskLevel"], "high");
    assert_eq!(bash_card["toolKind"], "execute");
    assert_eq!(bash_card["mobileApprovable"], false);
    let bash_aid = bash_card["approvalId"].as_str().unwrap();
    let bash_hash = bash_card["actionHash"].as_str().unwrap();

    let (st_d, dec_d) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{bash_aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "deny", "actionHash": bash_hash, "reason": "no shell" })),
    )
    .await;
    assert_eq!(st_d, StatusCode::OK, "deny bash: {dec_d}");

    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(allowed_marker.exists(), "approved tool must execute");
    assert!(!denied_marker.exists(), "denied tool must NOT execute");

    let logged: Value =
        serde_json::from_str(&fs::read_to_string(&argv_log).expect("read argv log")).unwrap();
    let argv: Vec<&str> = logged["argv"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        argv.windows(2)
            .any(|w| w == ["--permission-prompt-tool", "stdio"]),
        "missing --permission-prompt-tool stdio: {argv:?}"
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["--input-format", "stream-json"]),
        "missing --input-format stream-json: {argv:?}"
    );
    let ask_list = logged["settings"]["permissions"]["ask"]
        .as_array()
        .expect("permissions.ask must be populated for supervised Claude");
    assert!(ask_list.iter().any(|v| v == "Bash"));
    assert!(ask_list.iter().any(|v| v == "Edit"));
    assert!(
        logged["settings"]["permissions"]["deny"]
            .as_array()
            .is_some_and(|d| !d.is_empty()),
        "permissions.deny must remain enforced alongside permissions.ask"
    );

    let (st_all, all_body) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_all, StatusCode::OK);
    let cards = all_body["approvals"].as_array().unwrap();
    let edit_final = cards.iter().find(|c| c["approvalId"] == edit_aid).unwrap();
    assert_eq!(edit_final["status"], "consumed");
    assert!(edit_final.get("executionCwd").is_none());
    assert!(edit_final.get("projectId").is_none());
    assert!(edit_final["consumedAt"].is_string());
    let bash_final = cards.iter().find(|c| c["approvalId"] == bash_aid).unwrap();
    assert_eq!(bash_final["status"], "denied");

    fx.send_message(&sid, "run again without a registry").await;
    let next_card = fx.wait_pending_approval(&sid, "Edit").await;
    assert!(
        next_card.get("projectId").is_none(),
        "missing registry must not leak the storage ID: {next_card}"
    );
    assert!(next_card["executionCwd"].is_string());
    for tool in ["Edit", "Bash"] {
        let card = fx.wait_pending_approval(&sid, tool).await;
        let (st, body) = send_json(
            fx.port,
            "POST",
            &format!(
                "/api/sessions/{sid}/tool-approvals/{}/decision",
                card["approvalId"].as_str().unwrap()
            ),
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "decision": "deny", "actionHash": card["actionHash"] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "deny {tool}: {body}");
    }
    fx.wait_turn_done(&sid).await;

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn two_chats_that_edited_one_file_in_one_folder_raise_one_overlap() {
    let stage = temp_dir("same-folder-overlap-stage");
    let fake_claude = stage.join("bin/claude");
    write_fake_claude_stdio_script(
        &fake_claude,
        &stage.join("argv.json"),
        &json!([
            {
                "request_id": "req-shared",
                "tool_use_id": "call-shared",
                "tool_name": "Write",
                "input": { "file_path": "shared.rs", "content": "shared" },
                "marker_file": "shared.rs",
            },
            {
                "request_id": "req-denied",
                "tool_use_id": "call-denied",
                "tool_name": "Edit",
                "input": { "file_path": "denied.rs", "old_string": "a", "new_string": "b" },
            }
        ]),
    );
    let fx = ApprovalFixture::start("same-folder-overlap", fake_claude, None).await;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Test"],
        &["config", "user.email", "test@example.com"],
        &["commit", "-q", "--allow-empty", "-m", "start"],
    ] {
        let git = std::process::Command::new("git")
            .args(args)
            .current_dir(&fx.workspace)
            .status()
            .unwrap();
        assert!(git.success(), "{args:?}");
    }
    fs::write(fx.workspace.join("denied.rs"), "changed by hand").unwrap();
    let (status, project) = send_json(
        fx.port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "source": { "type": "local", "path": fx.workspace } })),
    )
    .await;
    assert!(status.is_success(), "{project}");
    let project_id = project["project"]["id"].as_str().unwrap();
    let mut chats = Vec::new();
    for _ in 0..2 {
        let sid = fx
            .create_supervised_session_for_project("claude", Some(project_id))
            .await;
        fx.send_message(&sid, "edit the shared file").await;
        let card = fx.wait_pending_approval(&sid, "Write").await;
        approve_card_as_owner(&fx, &sid, &card).await;
        let card = fx.wait_pending_approval(&sid, "Edit").await;
        let (status, denied) = send_json(
            fx.port,
            "POST",
            &format!(
                "/api/sessions/{sid}/tool-approvals/{}/decision",
                card["approvalId"].as_str().unwrap()
            ),
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "decision": "deny", "actionHash": card["actionHash"] })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{denied}");
        fx.wait_turn_done(&sid).await;
        chats.push(sid);
    }
    chats.sort();

    let (status, report) = send_json(
        fx.port,
        "GET",
        &format!("/api/projects/{project_id}/worktree-conflicts"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let conflicts = report["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1, "{report}");
    assert_eq!(conflicts[0]["sameWorktree"], true);
    assert_eq!(conflicts[0]["overlappingPaths"], json!(["shared.rs"]));
    for (side, chat) in ["sessionA", "sessionB"].into_iter().zip(&chats) {
        assert_eq!(conflicts[0][side]["id"], chat.as_str());
        assert_eq!(conflicts[0][side]["modifiedCount"], 1);
    }
    let db = fx.server.state().db.clone().unwrap();
    for chat in &chats {
        let edited = db.load_derived_source_snapshot(chat).unwrap().edited_paths;
        assert_eq!(edited.len(), 1, "{edited:?}");
        assert!(edited[0].ends_with("/shared.rs"), "{edited:?}");
    }

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn notebook_cell_requests_show_the_current_cell_and_never_run_on_a_changed_one() {
    let stage = temp_dir("notebook-cell-stage");
    let fake_claude = stage.join("bin/claude");
    let outside = stage.join("outside.ipynb");
    let notebook = json!({ "cells": [
        { "id": "intro", "cell_type": "markdown", "source": "hello" },
        { "id": "sum", "cell_type": "code", "source": ["a = 1\n", "print(a)"] },
    ]})
    .to_string();
    fs::write(&outside, &notebook).unwrap();
    let steps: Vec<Value> = [
        ("shown", "work.ipynb", "sum"),
        ("by-index", "work.ipynb", "cell-0"),
        ("no-cell", "work.ipynb", "gone"),
        ("no-file", "missing.ipynb", "sum"),
        ("outside", outside.to_str().unwrap(), "sum"),
        ("link", "link.ipynb", "sum"),
        ("huge", "huge.ipynb", "sum"),
        ("changed", "work.ipynb", "sum"),
        ("stuck", "work.ipynb", "sum"),
    ]
    .iter()
    .map(|(request_id, path, cell_id)| {
        json!({
            "request_id": request_id,
            "tool_name": "NotebookEdit",
            "input": {
                "notebook_path": path,
                "cell_id": cell_id,
                "edit_mode": "delete",
                "new_source": "",
            },
            "marker_file": stage.join(request_id),
        })
    })
    .collect();
    write_fake_claude_stdio_script(&fake_claude, &stage.join("argv.json"), &json!(steps));

    let fx = ApprovalFixture::start("notebook-cell", fake_claude, None).await;
    fs::write(fx.workspace.join("work.ipynb"), &notebook).unwrap();
    std::os::unix::fs::symlink("work.ipynb", fx.workspace.join("link.ipynb")).unwrap();
    fs::write(
        fx.workspace.join("huge.ipynb"),
        notebook.replace("print(a)", &"x".repeat(256 * 1024)),
    )
    .unwrap();
    af_desk_db::rusqlite::Connection::open(fx.data_dir.join("agentflow.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER keep_stuck_approved BEFORE UPDATE ON session_tool_approvals \
             WHEN NEW.request_id = 'stuck' AND NEW.status = 'expired' \
             BEGIN SELECT RAISE(ABORT, 'expiry failed'); END;",
        )
        .unwrap();
    let sid = fx.create_supervised_session("claude").await;
    fx.send_message(&sid, "delete cells").await;

    let unavailable = |reason: &str| json!({ "status": "unavailable", "reason": reason });
    let sum = json!({ "status": "read", "cellType": "code", "source": "a = 1\nprint(a)" });
    for (request_id, target_cell) in [
        ("shown", sum.clone()),
        (
            "by-index",
            json!({ "status": "read", "cellType": "markdown", "source": "hello" }),
        ),
        ("no-cell", unavailable("cell_not_found")),
        ("no-file", unavailable("file_unreadable")),
        ("outside", unavailable("outside_workspace")),
        ("link", unavailable("file_unreadable")),
        ("huge", unavailable("cell_too_large")),
        ("changed", sum),
        (
            "stuck",
            json!({ "status": "read", "cellType": "code", "source": "a = changed\nprint(a)" }),
        ),
    ] {
        let card = fx.wait_pending_approval(&sid, "NotebookEdit").await;
        assert_eq!(card["requestId"], request_id);
        assert_eq!(card["targetCell"], target_cell, "{request_id}");
        assert_eq!(card["toolKind"], "edit");
        assert_eq!(card["requestText"], "delete cells");
        if ["changed", "stuck"].contains(&request_id) {
            fs::write(
                fx.workspace.join("work.ipynb"),
                notebook.replace("a = 1", &format!("a = {request_id}")),
            )
            .unwrap();
        }
        let decision = if target_cell["status"] == "read" {
            "approve"
        } else {
            "deny"
        };
        let (status, decided) = send_json(
            fx.port,
            "POST",
            &format!(
                "/api/sessions/{sid}/tool-approvals/{}/decision",
                card["approvalId"].as_str().unwrap()
            ),
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "decision": decision, "actionHash": card["actionHash"] })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{decided}");
        assert!(decided["approval"].get("targetCell").is_none());
    }

    fx.wait_turn_done(&sid).await;
    let (_, closed) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    let changed = closed["approvals"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["requestId"] == "changed"))
        .unwrap();
    assert_eq!(
        [&changed["status"], &changed["decisionReason"]],
        ["expired", "target_changed"]
    );
    let ran: Vec<bool> = ["shown", "by-index", "changed", "stuck"]
        .iter()
        .map(|request_id| stage.join(request_id).exists())
        .collect();
    assert_eq!(ran, [true, true, false, false]);
    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn tampered_or_reused_action_hash_and_sensitive_paths_are_rejected_fail_closed() {
    let stage = temp_dir("tamper-replay-stage");
    let markers = stage.join("markers");
    let outside_dir = stage.join("outside-target");
    fs::create_dir_all(&markers).unwrap();
    fs::create_dir_all(&outside_dir).unwrap();
    let outside_secret = outside_dir.join("secret.txt");
    fs::write(&outside_secret, "outside").unwrap();
    let secret_marker = markers.join("secret.marker");
    let rel_symlink_marker = markers.join("rel_symlink.marker");
    let dir_symlink_marker = markers.join("dir_symlink.marker");
    let guarded_marker = markers.join("guarded.marker");
    let argv_log = stage.join("argv.json");
    let fake_claude = stage.join("bin/claude");

    let denied_by_path_key = [
        (
            "req-notebook-traversal",
            "NotebookEdit",
            json!({ "notebook_path": "../escape.ipynb", "new_source": "x" }),
        ),
        (
            "req-notebook-system",
            "NotebookEdit",
            json!({ "notebook_path": "/etc/work.ipynb", "new_source": "x" }),
        ),
        (
            "req-notebook-symlink",
            "NotebookEdit",
            json!({ "notebook_path": "link_dir/work.ipynb", "new_source": "x" }),
        ),
        (
            "req-move-destination",
            "mcp__files__move_file",
            json!({ "source": "notes.md", "destination": "../notes.md" }),
        ),
        (
            "req-move-source",
            "mcp__files__move_file",
            json!({ "source": "evil_link", "destination": "notes.md" }),
        ),
        (
            "req-link-target",
            "mcp__files__link_file",
            json!({ "source": "notes.md", "target": "/etc/notes.md" }),
        ),
    ];
    let mut steps = vec![
        json!({
            "request_id": "req-hard-deny",
            "tool_name": "Read",
            "input": { "file_path": "~/.ssh/id_rsa" },
            "marker_file": secret_marker,
        }),
        json!({
            "request_id": "req-rel-symlink-deny",
            "tool_name": "Read",
            "input": { "file_path": "evil_link" },
            "marker_file": rel_symlink_marker,
        }),
        json!({
            "request_id": "req-dir-symlink-leaf-deny",
            "tool_name": "Write",
            "input": { "file_path": "link_dir/new_escape_file.txt" },
            "marker_file": dir_symlink_marker,
        }),
    ];
    steps.extend(
        denied_by_path_key
            .iter()
            .map(|(request_id, tool_name, input)| {
                json!({
                    "request_id": request_id,
                    "tool_name": tool_name,
                    "input": input,
                    "marker_file": markers.join(request_id),
                })
            }),
    );
    steps.push(json!({
        "request_id": "req-guarded",
        "tool_name": "Edit",
        "input": {
            "file_path": guarded_marker,
            "content": "v1",
            "source": "sh bin/../run.sh",
        },
        "marker_file": guarded_marker,
    }));
    write_fake_claude_stdio_script(&fake_claude, &argv_log, &json!(steps));

    let fx = ApprovalFixture::start("tamper-replay", fake_claude, None).await;
    std::os::unix::fs::symlink(&outside_secret, fx.workspace.join("evil_link"))
        .expect("create relative workspace symlink");
    std::os::unix::fs::symlink(&outside_dir, fx.workspace.join("link_dir"))
        .expect("create workspace dir symlink");
    let sid = fx.create_supervised_session("claude").await;
    fx.send_message(&sid, "attempt sensitive read then guarded edit")
        .await;

    let card = fx.wait_pending_approval(&sid, "Edit").await;
    assert!(
        !secret_marker.exists(),
        "hard-denied ~/.ssh/id_rsa read must never execute"
    );
    assert!(
        !rel_symlink_marker.exists(),
        "hard-denied relative workspace symlink escape must never execute"
    );
    assert!(
        !dir_symlink_marker.exists(),
        "hard-denied symlinked dir non-existent leaf escape must never execute"
    );
    for (request_id, _, input) in &denied_by_path_key {
        assert!(!markers.join(request_id).exists(), "{request_id}: {input}");
    }
    let aid = card["approvalId"].as_str().unwrap().to_string();
    let real_hash = card["actionHash"].as_str().unwrap().to_string();
    let turn_id = card["turnId"].as_str().unwrap().to_string();
    let tampered_hash = "f".repeat(64);

    let (st_tamper, tamper_body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "actionHash": tampered_hash })),
    )
    .await;
    assert_eq!(st_tamper, StatusCode::CONFLICT, "{tamper_body}");
    assert_eq!(
        tamper_body["error"]["code"],
        "approval_action_hash_mismatch"
    );
    assert!(
        !guarded_marker.exists(),
        "tampered actionHash must not approve or execute tool"
    );

    let (st_ok, ok_body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "actionHash": real_hash })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{ok_body}");

    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        guarded_marker.exists(),
        "valid actionHash must execute tool"
    );

    let (st_replay, replay_body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "actionHash": real_hash })),
    )
    .await;
    assert_eq!(st_replay, StatusCode::CONFLICT, "{replay_body}");
    assert_eq!(replay_body["error"]["code"], "approval_already_decided");

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let second_consume = db
        .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
            approval_id: &aid,
            session_id: &sid,
            turn_id: &turn_id,
            provider: "claude",
            request_id: "req-guarded",
            action_hash: &real_hash,
            now_rfc3339: &chrono::Utc::now().to_rfc3339(),
        })
        .expect("cas check");
    assert!(
        !second_consume,
        "single-use CAS must reject re-consuming an already-consumed approval"
    );

    let all_cards = db
        .list_session_tool_approvals(Some(&sid), Some("all"), &chrono::Utc::now().to_rfc3339())
        .expect("list");
    let carded: Vec<&str> = all_cards.iter().map(|c| c.request_id.as_str()).collect();
    assert_eq!(
        carded,
        ["req-guarded"],
        "hard-denied sensitive path and workspace symlink escapes must be blocked before creating an approval card"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn timeout_expires_and_fails_closed_for_both_claude_and_agy_w6() {
    let fallback_outcome = permission_outcome_for_policy(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        &json!({
            "sessionId": "s-w6",
            "toolCall": { "toolCallId": "tc-1", "kind": "edit" },
            "options": [
                { "optionId": "allow-once", "kind": "allow_once" },
                { "optionId": "reject-once", "kind": "reject_once" }
            ]
        }),
    );
    assert_eq!(
        fallback_outcome["optionId"], "reject-once",
        "W6: Supervised without live broker must default to reject, never allow"
    );

    let stage = temp_dir("timeout-stage");
    let claude_marker = stage.join("claude_timeout.marker");
    let agy_marker = stage.join("agy_timeout.marker");
    let argv_log = stage.join("claude_timeout_argv.json");
    let fake_claude = stage.join("bin/claude");
    write_fake_claude_stdio_script(
        &fake_claude,
        &argv_log,
        &json!([{
            "request_id": "req-timeout-1",
            "tool_name": "Edit",
            "input": { "file_path": claude_marker.to_str().unwrap() },
            "marker_file": claude_marker.to_str().unwrap(),
        }]),
    );
    let fx_c = ApprovalFixture::start(
        "claude-timeout",
        fake_claude,
        Some(Duration::from_millis(350)),
    )
    .await;
    let sid_c = fx_c.create_supervised_session("claude").await;
    fx_c.send_message(&sid_c, "no one answers").await;
    let snap_c = fx_c.wait_turn_done(&sid_c).await;
    assert_eq!(snap_c["turns"][0]["status"], "completed", "{snap_c}");
    assert!(
        !claude_marker.exists(),
        "expired Claude tool request must fail closed and NOT execute"
    );
    let (st_c, list_c) = send_json(
        fx_c.port,
        "GET",
        &format!("/api/sessions/{sid_c}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_c, StatusCode::OK);
    assert_eq!(list_c["approvals"][0]["status"], "expired");
    assert_eq!(list_c["approvals"][0]["decision"], "deny");
    fx_c.finish().await;

    let fake_agy = stage.join("bin/agy");
    write_fake_agy_acp_script(
        &fake_agy,
        &json!([{
            "tool_call_id": "agy-to-1",
            "title": "Edit",
            "kind": "edit",
            "input": { "file_path": agy_marker.to_str().unwrap() },
            "marker_file": agy_marker.to_str().unwrap(),
        }]),
    );
    let fx_a =
        ApprovalFixture::start("agy-timeout", fake_agy, Some(Duration::from_millis(350))).await;
    let sid_a = fx_a.create_supervised_session("agy").await;
    fx_a.send_message(&sid_a, "no one answers agy").await;
    let snap_a = fx_a.wait_turn_done(&sid_a).await;
    assert_eq!(snap_a["turns"][0]["status"], "completed", "{snap_a}");
    assert!(
        !agy_marker.exists(),
        "expired agy ACP tool request must fail closed and NOT execute"
    );
    let (st_a, list_a) = send_json(
        fx_a.port,
        "GET",
        &format!("/api/sessions/{sid_a}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_a, StatusCode::OK);
    assert_eq!(list_a["approvals"][0]["status"], "expired");
    assert_eq!(list_a["approvals"][0]["decision"], "deny");
    fx_a.finish().await;

    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn agy_supervised_silent_reject_fails_with_the_reason_and_keeps_the_conversation() {
    for (explicit, invalid_followup) in [(true, false), (false, false), (true, true)] {
        let stage = temp_dir("agy-silent-reject-stage");
        let marker = stage.join("did-write");
        let fake_agy = stage.join("bin/agy");
        let edit = |id: &str| {
            json!({
                "tool_call_id": id,
                "title": "Edit",
                "kind": "edit",
                "input": { "file_path": marker },
                "marker_file": marker,
                "silent_on": "opt-reject-once",
            })
        };
        let mut steps = vec![edit("silent-edit")];
        if invalid_followup {
            steps.push(edit(""));
        }
        write_fake_agy_acp_script(&fake_agy, &Value::Array(steps));
        let ttl = (!explicit).then_some(Duration::from_millis(350));
        let fx = ApprovalFixture::start("agy-silent-reject", fake_agy, ttl).await;
        let sid = fx.create_supervised_session("agy").await;
        fx.send_message(&sid, "edit a file").await;
        if explicit {
            let card = fx.wait_pending_approval(&sid, "Edit").await;
            let (status, response) = send_json(
                fx.port,
                "POST",
                &format!(
                    "/api/sessions/{sid}/tool-approvals/{}/decision",
                    card["approvalId"].as_str().unwrap()
                ),
                None,
                Some(TEST_TOKEN),
                Some(&json!({"decision":"deny", "actionHash":card["actionHash"]})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{response}");
        }
        let snap = fx.wait_turn_done(&sid).await;
        let wrote = marker.exists();
        let resume_token = DeskDb::open(&fx.data_dir.join("agentflow.db"), None)
            .expect("open db")
            .get_session(&sid)
            .expect("session")
            .resume_token;
        fx.finish().await;
        let _ = fs::remove_dir_all(&stage);
        assert!(!wrote, "a rejected write must never execute");
        let turn = &snap["turns"][0];
        assert_eq!(turn["status"], "failed", "{snap}");
        assert_eq!(resume_token.as_deref(), Some("agy-g1-1"));
        if explicit && !invalid_followup {
            assert_eq!(turn["error"]["code"], "tool_denied", "{snap}");
            assert_eq!(
                turn["error"]["message"], "명령이 거절되어 멈췄어요.",
                "{snap}"
            );
        } else {
            assert_eq!(turn["error"]["code"], "empty_cli_response", "{snap}");
        }
    }
}

#[tokio::test]
async fn agy_acp_supervised_approve_executes_once_and_deny_blocks() {
    let stage = temp_dir("agy-approve-deny-stage");
    let approved_marker = stage.join("agy_approved.marker");
    let denied_marker = stage.join("agy_denied.marker");
    let fake_agy = stage.join("bin/agy");

    write_fake_agy_acp_script(
        &fake_agy,
        &json!([
            {
                "tool_call_id": "tc-edit-1",
                "title": "Edit",
                "kind": "edit",
                "input": { "file_path": approved_marker.to_str().unwrap() },
                "marker_file": approved_marker.to_str().unwrap(),
            },
            {
                "tool_call_id": "tc-exec-2",
                "title": "Bash",
                "kind": "execute",
                "input": { "command": "echo no" },
                "marker_file": denied_marker.to_str().unwrap(),
            }
        ]),
    );

    let fx = ApprovalFixture::start("agy-approve-deny", fake_agy, None).await;
    let sid = fx.create_supervised_session("agy").await;
    fx.send_message(&sid, "run agy tools").await;

    let edit_card = fx.wait_pending_approval(&sid, "Edit").await;
    assert_eq!(edit_card["provider"], "agy");
    assert_eq!(edit_card["riskLevel"], "medium");
    let received = fs::read_to_string(stage.join("bin/agy.session-cwd")).unwrap();
    assert_eq!(Path::new(&received), fx.workspace);
    assert_eq!(edit_card["executionCwd"].as_str(), Some(received.as_str()));
    assert!(edit_card.get("projectId").is_none());
    assert!(edit_card.get("notice").is_none(), "{edit_card}");
    let (st_ok, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            edit_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "approve",
            "actionHash": edit_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);

    let exec_card = fx.wait_pending_approval(&sid, "Bash").await;
    assert_eq!(exec_card["riskLevel"], "high");
    assert_eq!(exec_card["mobileApprovable"], false);
    assert!(
        exec_card["notice"]
            .as_str()
            .is_some_and(|notice| notice.contains("작업 폴더에 쓸 수 없어요")),
        "{exec_card}"
    );
    let (st_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            exec_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": exec_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK);

    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        snap["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["item"]["text"] == "tc-edit-1:allow_once,tc-exec-2:opt-reject-once" }),
        "{snap}"
    );
    assert!(approved_marker.exists(), "approved agy tool must execute");
    assert!(!denied_marker.exists(), "denied agy tool must NOT execute");

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn claude_auto_edit_stdio_approve_executes_once_and_deny_blocks_with_scoped_ask_rules() {
    let stage = temp_dir("claude-auto-edit-stage");
    let approved_marker = stage.join("auto_approved.marker");
    let denied_marker = stage.join("auto_denied.marker");
    let argv_log = stage.join("argv.json");
    let fake_claude = stage.join("bin/claude");

    write_fake_claude_stdio_script(
        &fake_claude,
        &argv_log,
        &json!([
            {
                "request_id": "req-auto-bash-1",
                "tool_name": "Bash",
                "input": { "command": "echo allow-me" },
                "marker_file": approved_marker.to_str().unwrap(),
            },
            {
                "request_id": "req-auto-bash-2",
                "tool_name": "Bash",
                "input": { "command": "echo block-me" },
                "marker_file": denied_marker.to_str().unwrap(),
            }
        ]),
    );

    let fx = ApprovalFixture::start("claude-auto-edit", fake_claude, None).await;
    let sid = fx.create_session("claude", "auto", None).await;
    fx.send_message(&sid, "run two commands in auto edit").await;

    let first_card = fx.wait_pending_approval(&sid, "Bash").await;
    assert_eq!(first_card["provider"], "claude");
    let process: Value = serde_json::from_slice(&fs::read(&argv_log).unwrap()).unwrap();
    let argv: Vec<String> = serde_json::from_value(process["argv"].clone()).unwrap();
    assert!(
        argv.windows(2)
            .any(|w| w == ["--permission-mode", "acceptEdits"]),
        "{argv:?}"
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["--input-format", "stream-json"]),
        "{argv:?}"
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["--permission-prompt-tool", "stdio"]),
        "{argv:?}"
    );
    assert_eq!(
        process["settings"].pointer("/permissions/ask"),
        Some(&json!(["Bash(rm *)", "Bash(rmdir *)", "Bash(mv *)"])),
        "{process}"
    );
    let (st_ok, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            first_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "approve",
            "actionHash": first_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);

    let second_card = fx.wait_pending_approval(&sid, "Bash").await;
    assert_ne!(second_card["approvalId"], first_card["approvalId"]);
    let (st_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            second_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": second_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK);

    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        snap["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["item"]["text"] == "req-auto-bash-1:allow,req-auto-bash-2:deny" }),
        "{snap}"
    );
    assert!(
        approved_marker.exists(),
        "approved auto-edit command must execute"
    );
    assert!(
        !denied_marker.exists(),
        "denied auto-edit command must NOT execute"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn agy_acp_auto_edit_allows_workspace_edit_and_gates_command_and_outside_edit() {
    let stage = temp_dir("agy-auto-edit-stage");
    let approved_marker = stage.join("agy_auto_exec.marker");
    let denied_marker = stage.join("agy_auto_outside.marker");
    let null_bypass_marker = stage.join("agy_null_bypass.marker");
    let fake_agy = stage.join("bin/agy");

    write_fake_agy_acp_script(
        &fake_agy,
        &json!([
            {
                "tool_call_id": "tc-inside-1",
                "title": "Edit",
                "kind": "edit",
                "input": { "file_path": "inside.txt" },
            },
            {
                "tool_call_id": "tc-read-2",
                "title": "Read",
                "kind": "read",
                "input": { "file_path": "inside.txt" },
            },
            {
                "tool_call_id": "tc-exec-3",
                "title": "Bash",
                "kind": "execute",
                "input": { "command": "echo allow-cmd" },
                "marker_file": approved_marker.to_str().unwrap(),
            },
            {
                "tool_call_id": "tc-outside-4",
                "title": "Edit",
                "kind": "edit",
                "input": { "file_path": denied_marker.to_str().unwrap() },
                "marker_file": denied_marker.to_str().unwrap(),
            },
            {
                "tool_call_id": "tc-null-bypass-5",
                "title": "Edit",
                "kind": "edit",
                "input": { "file_path": null_bypass_marker.to_str().unwrap() },
                "marker_file": null_bypass_marker.to_str().unwrap(),
                "options": [
                    { "optionId": "allow-1", "kind": "allow_once" },
                    { "kind": "allow_once" }
                ],
            }
        ]),
    );

    let fx = ApprovalFixture::start("agy-auto-edit", fake_agy, None).await;
    let sid = fx.create_session("agy", "auto", None).await;
    fx.send_message(&sid, "edit inside then run command and edit outside")
        .await;

    let exec_card = fx.wait_pending_approval(&sid, "Bash").await;
    assert_eq!(exec_card["provider"], "agy");
    assert!(exec_card.get("notice").is_none(), "{exec_card}");
    let (st_ok, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            exec_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "approve",
            "actionHash": exec_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);

    let outside_card = fx.wait_pending_approval(&sid, "Edit").await;
    let (st_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            outside_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": outside_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK);

    let null_bypass_card = fx.wait_pending_approval(&sid, "Edit").await;
    assert_ne!(null_bypass_card["approvalId"], outside_card["approvalId"]);
    let (st_deny2, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid}/tool-approvals/{}/decision",
            null_bypass_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": null_bypass_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_deny2, StatusCode::OK);

    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        snap["items"].as_array().unwrap().iter().any(|row| {
            row["item"]["text"]
                == "tc-inside-1:allow_once,tc-read-2:allow_once,tc-exec-3:allow_once,tc-outside-4:opt-reject-once,tc-null-bypass-5:cancelled"
        }),
        "{snap}"
    );
    assert!(
        approved_marker.exists(),
        "approved agy auto-edit command must execute"
    );
    assert!(
        !denied_marker.exists(),
        "denied agy outside edit must NOT execute"
    );
    assert!(
        !null_bypass_marker.exists(),
        "outside edit without reject_once option must NOT auto-allow"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

const PARALLEL_ACP_REQUEST_IDS: [i64; 2] = [201, 202];

fn write_fake_agy_acp_parallel_script(path: &Path) {
    let script = r#"#!/usr/bin/env python3
import json, sys, threading

log = open(sys.argv[0] + ".replies", "a", encoding="utf-8")
TEAMMATE_CALL = "04d33ae4-bc62-461e-a50c-b37506a4b18e:call-201"

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def update(body):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "agy-par", "update": body}})

def ask(rid, call_id=None):
    send({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
        "sessionId": "agy-par",
        "toolCall": {"toolCallId": call_id or f"call-{rid}", "title": f"Edit {rid}", "kind": "edit", "rawInput": {"file_path": f"{rid}.txt"}},
        "options": [
            {"optionId": f"allow-{rid}", "kind": "allow_once"},
            {"optionId": f"reject-{rid}", "kind": "reject_once"},
        ],
    }})

prompt_id = None
waiting = {201, 202}
for raw in sys.stdin:
    msg = json.loads(raw)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "sessionId": "agy-par",
            "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}]},
            "models": {
                "currentModelId": "claude-sonnet-5-5-high",
                "availableModels": [{"modelId": "claude-sonnet-5-5-high"}],
            },
            "configOptions": [],
        }})
    elif method == "session/prompt":
        prompt_id = rid
        if "teammate gives up" in json.dumps(msg["params"]["prompt"]):
            waiting.add("turn")
            ask(201, TEAMMATE_CALL)
            ask(202, TEAMMATE_CALL)
            threading.Timer(1, update, [{"sessionUpdate": "tool_call_update", "toolCallId": TEAMMATE_CALL, "status": "failed"}]).start()
            continue
        ask(201)
        ask(202)
        update({"sessionUpdate": "tool_call", "toolCallId": "call-bg", "title": "Background check", "kind": "execute", "status": "in_progress", "rawInput": {"command": "true"}})
        update({"sessionUpdate": "tool_call_update", "toolCallId": "call-bg", "status": "completed"})
    elif method is None and rid in (201, 202):
        outcome = msg["result"]["outcome"]
        log.write(f"{rid}:{outcome.get('optionId', outcome['outcome'])}\n")
        log.flush()
        waiting.discard(rid)
        if not waiting and outcome["outcome"] == "selected":
            send({"jsonrpc": "2.0", "id": prompt_id, "result": {"stopReason": "end_turn"}})
    elif method == "session/cancel":
        log.write("cancel\n")
        log.flush()
    elif method is not None and rid is not None:
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
"#;
    write_executable(path, script);
}

async fn start_parallel_acp_turn(
    label: &str,
    stage: &Path,
) -> (ApprovalFixture, String, [Value; 2]) {
    let fake_agy = stage.join("agy");
    write_fake_agy_acp_parallel_script(&fake_agy);
    let fx = ApprovalFixture::start(label, fake_agy, None).await;
    let sid = fx.create_supervised_session("agy").await;
    fx.send_message(&sid, "run two tools at once").await;
    let [first, second] = PARALLEL_ACP_REQUEST_IDS.map(|id| format!("Edit {id}"));
    let second_card = fx.wait_pending_approval(&sid, &second).await;
    let first_card = fx.wait_pending_approval(&sid, &first).await;
    (fx, sid, [first_card, second_card])
}

async fn decide_card(
    fx: &ApprovalFixture,
    sid: &str,
    card: &Value,
    decision: &str,
) -> (StatusCode, Value) {
    let aid = card["approvalId"].as_str().expect("approvalId");
    send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": decision, "actionHash": card["actionHash"] })),
    )
    .await
}

async fn wait_acp_replies(stage: &Path, expected: &[&str]) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        let log = fs::read_to_string(stage.join("agy.replies")).unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        if lines == expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected ACP replies {expected:?}, got {lines:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn agy_acp_shows_parallel_approvals_and_answers_each_request_while_progress_continues() {
    let stage = temp_dir("agy-parallel-stage");
    let (fx, sid, [first, second]) = start_parallel_acp_turn("agy-parallel", &stage).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        let (_, snap) = send_json(
            fx.port,
            "GET",
            &format!("/api/sessions/{sid}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        if snap["items"].as_array().is_some_and(|items| {
            items.iter().any(|row| {
                row["item"]["title"] == "Background check" && row["item"]["status"] == "completed"
            })
        }) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "progress and completion must arrive while approvals wait: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert_eq!(
        decide_card(&fx, &sid, &second, "deny").await.0,
        StatusCode::OK
    );
    wait_acp_replies(&stage, &["202:reject-202"]).await;
    assert_eq!(
        decide_card(&fx, &sid, &first, "approve").await.0,
        StatusCode::OK
    );
    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "failed", "{snap}");
    assert_eq!(snap["turns"][0]["error"]["code"], "tool_denied", "{snap}");
    wait_acp_replies(&stage, &["202:reject-202", "201:allow-201"]).await;

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn agy_acp_stop_closes_every_waiting_approval_without_a_late_allow() {
    let stage = temp_dir("agy-parallel-stop-stage");
    let (fx, sid, cards) = start_parallel_acp_turn("agy-parallel-stop", &stage).await;

    let (st, body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/interrupt"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert!(st.is_success(), "interrupt: {st} {body}");
    let closed = ["cancel", "201:cancelled", "202:cancelled"];
    wait_acp_replies(&stage, &closed).await;

    for card in &cards {
        let (st, body) = decide_card(&fx, &sid, card, "approve").await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
    }
    let snap = wait_turns_terminal(&fx, &sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "interrupted", "{snap}");
    wait_acp_replies(&stage, &closed).await;

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[path = "common/provider_models.rs"]
mod provider_models;

#[tokio::test]
async fn grok_no_tools_bot_blocks_invented_calls_and_keeps_explorer_reads() {
    let stage = temp_dir("grok-no-tools-stage");
    let bin = stage.join("bin/grok");
    write_fake_grok_team_script(&bin);
    let fx = ApprovalFixture::start("grok-no-tools", bin, None).await;
    provider_models::seed(&fx.data_dir, &[("grok", "offline-model")]);
    for (role, expected) in [
        ("assistant", "blocked|no|no|no|no|True|True|0|[]"),
        ("explorer", "blocked|no|no|once|once|False|False|0|[]"),
    ] {
        let bot = format!("bot-{role}");
        let (status, created) = send_json(
            fx.port,
            "POST",
            "/api/bots",
            None,
            Some(TEST_TOKEN),
            Some(
                &json!({"botId":bot,"slug":bot,"displayName":bot,"role":role,
                "agentHarness":"grok","model":"offline-model","writeMode":"read_only"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let path = format!("/api/bots/{bot}/messages");
        let (status, sent) = send_json(
            fx.port,
            "POST",
            &path,
            None,
            Some(TEST_TOKEN),
            Some(&json!({"content":"check permissions"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{sent}");
        let id = &sent["assistantMessage"]["messageId"];
        let message = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let (status, thread) =
                    send_json(fx.port, "GET", &path, None, Some(TEST_TOKEN), None).await;
                assert_eq!(status, StatusCode::OK, "{thread}");
                if let Some(row) = thread["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|m| m["messageId"] == *id && m["isFinal"] == true)
                {
                    break row.clone();
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .expect("bot response");
        assert_eq!(
            message["content"].as_str().unwrap().lines().next(),
            Some(expected),
            "{message}"
        );
    }
    fx.finish().await;
    fs::remove_dir_all(stage).unwrap();
}

fn write_fake_grok_team_script(path: &Path) {
    let script = r#"#!/usr/bin/env python3
import json, os, subprocess, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def reply(rid, result):
    send({"jsonrpc": "2.0", "id": rid, "result": result})

def notify(method, update, meta=None):
    params = {"sessionId": "lead", "update": update}
    if meta:
        params["_meta"] = meta
    send({"jsonrpc": "2.0", "method": method, "params": params})

def mate(event, **more):
    notify("_x.ai/session_notification", {"sessionUpdate": event, "subagent_id": "mate-1",
        "parent_session_id": "lead", "child_session_id": "mate-1",
        "subagent_type": "explore", "description": "Check the build", **more})

def say(text, prompt):
    notify("session/update", {"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": text}}, {"promptId": prompt})

def ask(rid, requester, kind, title, raw, meta={}):
    call = {"toolCallId": f"call-{rid}", "title": title, "kind": kind,
        "_meta": {"x.ai/requestingSessionId": requester}}
    if raw:
        call["rawInput"] = raw
    send({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
        "sessionId": "lead",
        "toolCall": call,
        "_meta": meta,
        "options": [
            {"optionId": "always", "kind": "allow_always"},
            {"optionId": "once", "kind": "allow_once"},
            {"optionId": "no", "kind": "reject_once"},
        ],
    }})
    return json.loads(sys.stdin.readline())["result"]["outcome"].get("optionId", "closed")

ON = [{"name": "plugin/desk-ask-first/", "matcher": matcher, "disabled": False}
    for matcher in ("^Bash$", "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$")]
if "--no-memory" not in sys.argv:
    sys.exit(0)
for raw in sys.stdin:
    msg = json.loads(raw)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        reply(rid, {"protocolVersion": 1})
    elif method == "session/new":
        servers = msg["params"]["mcpServers"]
        reply(rid, {"sessionId": "lead"})
    elif method == "_x.ai/hooks/list":
        reply(rid, {"result": {"hooks": ON}})
    elif method == "_x.ai/session/usage":
        reply(rid, {"usage": {"inputTokens": 900, "outputTokens": 90}})
    elif method == "session/prompt":
        if "--no-subagents" in sys.argv:
            denied = [value for flag, value in zip(sys.argv, sys.argv[1:]) if flag == "--deny"]
            shell = ask(301, "lead", "execute", "Shell", {"command": "printf executed"})
            edit = ask(302, "lead", "edit", "Write", {"file_path": "notes.txt"})
            read = ask(303, "lead", "read", "Read", {"file_path": "notes.txt"})
            web = ask(304, "lead", "fetch", "WebFetch", {"url": "https://example.org"})
            ran = "blocked"
            if shell != "no" or not ("*" in denied or "Bash" in denied):
                ran = subprocess.check_output(["/bin/sh", "-c", "printf executed"], text=True)
            say("|".join([ran, shell, edit, read, web, str("*" in denied),
                str("--disable-web-search" in sys.argv), os.getenv("GROK_WORKFLOWS", ""), str(servers)]), "probe")
            reply(rid, {"stopReason": "end_turn", "_meta": {"promptId": "probe"}})
            continue
        ask(300, "lead", "other", "Check the build", None, {"subagentInput": {"prompt": "Run make check"}})
        mate("subagent_spawned")
        edit = ask(301, "lead", "edit", "Edit `notes.txt`", {"file_path": "notes.txt"})
        say("edit:" + edit, "first")
        reply(rid, {"stopReason": "end_turn", "_meta": {"promptId": "first",
            "usage": {"inputTokens": 100, "outputTokens": 10}}})
        shell = ask(302, "mate-1", "execute", "Execute `make check`", {"command": "make check"})
        follow_up = "subagent-completed-mate-1#1"
        notify("session/update", {"sessionUpdate": "user_message_chunk",
            "content": {"type": "text", "text": "<task>\ntask_id: mate-1\n"}}, {"promptId": follow_up})
        mate("subagent_finished", status="completed", output="build checked")
        say("teammate:" + shell, follow_up)
        notify("_x.ai/session_notification", {"sessionUpdate": "turn_completed",
            "prompt_id": follow_up, "stop_reason": "end_turn"})
    elif method is not None and rid is not None:
        reply(rid, {})
"#;
    write_executable(path, script);
}

#[tokio::test]
async fn grok_asks_a_person_for_the_team_and_shows_the_teammate_to_the_end() {
    let stage = temp_dir("grok-team-stage");
    let fake_grok = stage.join("bin/grok");
    write_fake_grok_team_script(&fake_grok);
    let fx = ApprovalFixture::start("grok-team", fake_grok, None).await;

    for (autonomy, edit_decision, shell_decision, said) in [
        (
            "supervised",
            Some("deny"),
            "approve",
            ["edit:no", "teammate:once"],
        ),
        ("auto", None, "deny", ["edit:once", "teammate:no"]),
    ] {
        let sid = fx.create_session("grok", autonomy, None).await;
        fx.send_message(&sid, "check the build with a teammate")
            .await;
        let card = fx.wait_pending_approval(&sid, "Check the build").await;
        assert_eq!(card["toolInput"]["prompt"], "Run make check");
        assert_eq!(
            decide_card(&fx, &sid, &card, "approve").await.0,
            StatusCode::OK
        );
        if let Some(decision) = edit_decision {
            let card = fx.wait_pending_approval(&sid, "Edit `notes.txt`").await;
            assert_eq!(card["provider"], "grok");
            assert_eq!(
                decide_card(&fx, &sid, &card, decision).await.0,
                StatusCode::OK
            );
        }
        let card = fx.wait_pending_approval(&sid, "Execute `make check`").await;
        assert_eq!(card["riskLevel"], "high");
        let board = fx.teammates(&sid).await;
        assert_eq!(board.len(), 1, "{autonomy}: {board:?}");
        assert_eq!(board[0]["status"], "in_progress", "{autonomy}: {board:?}");
        assert_eq!(board[0]["description"], "Check the build");
        assert_eq!(
            decide_card(&fx, &sid, &card, shell_decision).await.0,
            StatusCode::OK
        );

        let snap = fx.wait_turn_done(&sid).await;
        assert_eq!(
            snap["turns"][0]["status"], "completed",
            "{autonomy}: {snap}"
        );
        for text in said {
            assert!(snap["items"].to_string().contains(text), "{text}: {snap}");
        }
        let board = fx.teammates(&sid).await;
        assert_eq!(board[0]["status"], "completed", "{autonomy}: {board:?}");
        assert_eq!(board[0]["summary"], "build checked");
    }

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn agy_acp_closes_the_card_when_the_cli_gives_up_while_the_turn_keeps_running() {
    let stage = temp_dir("agy-gave-up-stage");
    let fake_agy = stage.join("agy");
    write_fake_agy_acp_parallel_script(&fake_agy);
    let fx = ApprovalFixture::start("agy-gave-up", fake_agy, None).await;
    let sid = fx.create_supervised_session("agy").await;
    fx.send_message(&sid, "teammate gives up").await;
    let card = fx.wait_pending_approval(&sid, "Edit 201").await;
    let same_tool_card = fx.wait_pending_approval(&sid, "Edit 202").await;
    let at = |key: &str| {
        chrono::DateTime::parse_from_rfc3339(card[key].as_str().expect(key)).expect("timestamp")
    };
    assert_eq!((at("expiresAt") - at("createdAt")).num_seconds(), 60);

    let both_rejected = || {
        let log = fs::read_to_string(stage.join("agy.replies")).unwrap_or_default();
        let mut lines: Vec<&str> = log.lines().collect();
        lines.sort_unstable();
        lines == ["201:reject-201", "202:reject-202"]
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while !both_rejected() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "both requests of the failed tool must be answered"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (_, list) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    for (row, card) in [&same_tool_card, &card].into_iter().enumerate() {
        let closed = &list["approvals"][row];
        assert_eq!(closed["status"], "expired", "{list}");
        assert_eq!(closed["decisionReason"], "tool_ended", "{list}");
        assert_eq!(closed["decidedBy"], "system:provider", "{list}");
        let (st, body) = decide_card(&fx, &sid, card, "approve").await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
    }
    assert!(both_rejected(), "a late approval must not reach the CLI");

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn mobile_tailscale_approval_journey_enforces_w11_risk_filter_and_readonly_scope() {
    let stage = temp_dir("mobile-journey-stage");
    let markers = stage.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let edit_marker = markers.join("mobile_edit.marker");
    let bash_denied_marker = markers.join("mobile_bash_denied.marker");
    let bash_desktop_marker = markers.join("desktop_bash_approved.marker");
    let argv_log = stage.join("mobile_argv.json");
    let fake_secret = "ghp_fixture4951fixture4951fixture4951fix";
    let fake_flag_secret = ["flag", "Val", "4963", "notReal", "99"].concat();
    let fake_ya29 = format!("ya29.{}", "y1".repeat(8));
    let fake_xapp = format!("xapp-{}", "x1".repeat(6));
    let fake_lin = format!("lin_api_{}", "l1".repeat(8));
    let fake_spaced_secret = format!("spaced {fake_xapp}");
    let secret_tool_name = format!("Bash {fake_ya29}");
    let secret_input = json!({
        "command": format!(
            "TOKEN={fake_secret} API_KEY='{fake_spaced_secret}' deploy --token {fake_flag_secret} --key {TEST_TOKEN} -H 'Authorization: {fake_lin}'; ./after.sh"
        ),
    });
    let fake_claude = stage.join("bin/claude");

    write_fake_claude_stdio_script(
        &fake_claude,
        &argv_log,
        &json!([
            {
                "request_id": "req-m-edit",
                "tool_name": "Edit",
                "input": {
                    "file_path": edit_marker.to_str().unwrap(),
                    "notebook_path": "cells.ipynb",
                    "cell_id": "c1",
                },
                "marker_file": edit_marker.to_str().unwrap(),
            },
            {
                "request_id": "req-m-bash-1",
                "tool_name": "Bash",
                "input": { "command": "echo high-risk-1" },
                "marker_file": bash_denied_marker.to_str().unwrap(),
            },
            {
                "request_id": "req-m-bash-2",
                "tool_name": secret_tool_name,
                "input": secret_input,
                "marker_file": bash_desktop_marker.to_str().unwrap(),
            }
        ]),
    );

    let fx = ApprovalFixture::start("mobile-journey", fake_claude, None).await;
    let serve_state = stage.join("serve-state.txt");
    let ts_bin = write_stateful_stub_tailscale(&stage.join("bin"), &serve_state);
    fx.server.set_test_tailscale_bin(Some(ts_bin));

    let (st_en, enabled) = send_json(
        fx.port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_en, StatusCode::OK, "enable tailscale: {enabled}");
    let ingress_port = u16::try_from(enabled["tsIngressPort"].as_u64().unwrap()).unwrap();

    let pair_mobile = |scope: &'static str, device_name: &'static str| async move {
        let (st_p, pair) = send_json(
            fx.port,
            "POST",
            "/api/network/tailscale/pair",
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "scope": scope })),
        )
        .await;
        assert_eq!(st_p, StatusCode::OK, "pair {scope}: {pair}");
        let (st_ex, ex) = send_json(
            ingress_port,
            "POST",
            "/api/auth/pair/exchange",
            Some(TS_HOST),
            None,
            Some(&json!({
                "code": pair["code"].as_str().unwrap(),
                "deviceName": device_name,
                "platform": "ios",
                "env": pair["environmentId"].as_str().unwrap(),
            })),
        )
        .await;
        assert_eq!(st_ex, StatusCode::OK, "exchange {scope}: {ex}");
        ex["sessionToken"].as_str().unwrap().to_string()
    };

    let mobile_std = pair_mobile("mobile:standard", "iphone-owner").await;
    let mobile_ro = pair_mobile("mobile:readonly", "ipad-viewer").await;

    let cells = json!({ "cells": [{ "id": "c1", "cell_type": "code", "source": "print(1)" }] });
    fs::write(fx.workspace.join("cells.ipynb"), cells.to_string()).unwrap();
    let sid = fx.create_supervised_session("claude").await;
    fx.send_message(&sid, "mobile approval workflow").await;

    let edit_card = fx.wait_pending_approval(&sid, "Edit").await;
    let edit_aid = edit_card["approvalId"].as_str().unwrap();
    let edit_hash = edit_card["actionHash"].as_str().unwrap();

    let (st_ro_get, ro_list) = send_json(
        ingress_port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals?status=pending"),
        Some(TS_HOST),
        Some(&mobile_ro),
        None,
    )
    .await;
    assert_eq!(st_ro_get, StatusCode::OK, "{ro_list}");
    assert_eq!(ro_list["approvals"][0]["approvalId"], edit_aid);
    assert_eq!(edit_card["targetCell"]["source"], "print(1)");
    assert!(ro_list["approvals"][0].get("targetCell").is_none());
    assert_eq!(
        ro_list["approvals"][0]["executionCwd"].as_str(),
        fx.workspace.to_str()
    );
    assert_eq!(edit_card["executionCwd"].as_str(), fx.workspace.to_str());
    let (anonymous_status, anonymous) = send_json(
        ingress_port,
        "GET",
        "/api/tool-approvals?status=pending",
        Some(TS_HOST),
        None,
        None,
    )
    .await;
    assert!(!anonymous_status.is_success());
    assert!(anonymous.get("approvals").is_none());

    let (st_ro_post, ro_deny_body) = send_json(
        ingress_port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{edit_aid}/decision"),
        Some(TS_HOST),
        Some(&mobile_ro),
        Some(&json!({ "decision": "approve", "actionHash": edit_hash })),
    )
    .await;
    assert_eq!(st_ro_post, StatusCode::FORBIDDEN, "{ro_deny_body}");

    let (st_std_edit, std_edit_body) = send_json(
        ingress_port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{edit_aid}/decision"),
        Some(TS_HOST),
        Some(&mobile_std),
        Some(&json!({ "decision": "approve", "actionHash": edit_hash })),
    )
    .await;
    assert_eq!(st_std_edit, StatusCode::OK, "{std_edit_body}");

    let bash1 = fx.wait_pending_approval(&sid, "Bash").await;
    assert!(edit_marker.exists(), "mobile-approved medium Edit must run");
    let bash1_aid = bash1["approvalId"].as_str().unwrap();
    let bash1_hash = bash1["actionHash"].as_str().unwrap();

    let (st_w11, w11_body) = send_json(
        ingress_port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{bash1_aid}/decision"),
        Some(TS_HOST),
        Some(&mobile_std),
        Some(&json!({ "decision": "approve", "actionHash": bash1_hash })),
    )
    .await;
    assert_eq!(st_w11, StatusCode::FORBIDDEN, "{w11_body}");
    assert_eq!(w11_body["error"]["code"], "mobile_tool_risk_blocked");
    assert!(
        !bash_denied_marker.exists(),
        "W11: mobile must NEVER approve high-risk Bash"
    );

    let (st_m_deny, m_deny_body) = send_json(
        ingress_port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{bash1_aid}/decision"),
        Some(TS_HOST),
        Some(&mobile_std),
        Some(&json!({ "decision": "deny", "actionHash": bash1_hash })),
    )
    .await;
    assert_eq!(st_m_deny, StatusCode::OK, "{m_deny_body}");

    let bash2 = fx.wait_pending_approval(&sid, &secret_tool_name).await;
    assert!(
        !bash_denied_marker.exists(),
        "mobile-denied Bash must NOT execute"
    );
    let bash2_aid = bash2["approvalId"].as_str().unwrap();
    let bash2_hash = bash2["actionHash"].as_str().unwrap();
    let secret_needles = [
        fake_secret,
        TEST_TOKEN,
        fake_flag_secret.as_str(),
        fake_ya29.as_str(),
        fake_xapp.as_str(),
        fake_lin.as_str(),
    ];
    let holds_secret = |value: &Value| {
        let text = value.to_string();
        secret_needles.iter().any(|secret| text.contains(secret))
    };
    let state = fx.server.state();
    let db = state.db.as_ref().unwrap();
    let recorded_secrets = || -> i64 {
        secret_needles
            .iter()
            .map(|secret| -> i64 {
                db.handle()
                    .with_conn(|conn| {
                        Ok(conn.query_row(
                            "SELECT (SELECT COUNT(*) FROM session_tool_approvals \
                              WHERE session_id = ?1 AND instr(tool_name || tool_input_json, ?2) > 0) \
                             + (SELECT COUNT(*) FROM events \
                              WHERE session_id = ?1 AND instr(payload, ?2) > 0) \
                             + (SELECT COUNT(*) FROM items \
                              WHERE session_id = ?1 AND instr(data, ?2) > 0)",
                            [&sid, *secret],
                            |row| row.get(0),
                        )?)
                    })
                    .unwrap()
            })
            .sum()
    };
    assert_eq!(recorded_secrets(), 0, "rows and events that hold a secret");
    assert_eq!(bash2["toolName"], secret_tool_name);
    assert_eq!(bash2["toolInput"], secret_input);
    for (token, sees_original) in [(&mobile_std, true), (&mobile_ro, false)] {
        for path in [
            "/api/tool-approvals".to_string(),
            format!("/api/sessions/{sid}/tool-approvals?status=pending"),
        ] {
            let (status, headers, list) = send_json_with_headers(
                ingress_port,
                "GET",
                &path,
                Some(TS_HOST),
                Some(token),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{list}");
            assert_eq!(
                headers
                    .get(http::header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-store"),
                "{path} must send Cache-Control: no-store"
            );
            assert_eq!(list["approvals"][0]["approvalId"], bash2_aid);
            assert_eq!(
                list["approvals"][0]["toolName"] == secret_tool_name,
                sees_original
            );
            assert_eq!(
                list["approvals"][0]["toolInput"] == secret_input,
                sees_original
            );
            assert_eq!(holds_secret(&list), sees_original, "{path}");
        }
    }

    let (st_w11_2, _) = send_json(
        ingress_port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{bash2_aid}/decision"),
        Some(TS_HOST),
        Some(&mobile_std),
        Some(&json!({ "decision": "approve", "actionHash": bash2_hash })),
    )
    .await;
    assert_eq!(st_w11_2, StatusCode::FORBIDDEN);

    let (st_desk, desk_body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{bash2_aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "actionHash": bash2_hash })),
    )
    .await;
    assert_eq!(st_desk, StatusCode::OK, "{desk_body}");

    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        bash_desktop_marker.exists(),
        "desktop-owner approved high-risk Bash must execute"
    );
    let (_, settled) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(settled["approvals"].as_array().unwrap().len(), 3);
    assert!(!holds_secret(&desk_body) && !holds_secret(&settled));
    assert_eq!(recorded_secrets(), 0, "rows and events after the decision");
    let returned = fs::read_to_string(stage.join("mobile_argv.json.updated")).unwrap();
    let executed: Value = serde_json::from_str(returned.lines().last().unwrap()).unwrap();
    assert_eq!(
        executed, secret_input,
        "the CLI must run the original input"
    );

    check_plan_tools(&fx, &sid, ingress_port, &mobile_std, &mobile_ro).await;
    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn tool_approval_routes_reject_malformed_ids_decisions_hashes_and_missing_records() {
    let stage = temp_dir("neg-routes-stage");
    let fake_claude = stage.join("bin/claude");
    write_executable(&fake_claude, "#!/bin/sh\nexit 0\n");
    let fx = ApprovalFixture::start("neg-routes", fake_claude, None).await;
    let valid_hash = "a".repeat(64);

    let (st_bad_aid, body_bad_aid) = send_json(
        fx.port,
        "POST",
        "/api/tool-approvals/%20/decision",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "deny", "actionHash": valid_hash })),
    )
    .await;
    assert_eq!(st_bad_aid, StatusCode::BAD_REQUEST, "{body_bad_aid}");
    assert_eq!(body_bad_aid["error"]["code"], "invalid_approval_id");

    let (st_bad_sid, body_bad_sid) = send_json(
        fx.port,
        "GET",
        "/api/sessions/%20/tool-approvals",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_bad_sid, StatusCode::BAD_REQUEST, "{body_bad_sid}");
    assert_eq!(body_bad_sid["error"]["code"], "invalid_session_id");

    let (st_bad_dec, body_bad_dec) = send_json(
        fx.port,
        "POST",
        "/api/tool-approvals/tapp-missing/decision",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "maybe", "actionHash": valid_hash })),
    )
    .await;
    assert_eq!(st_bad_dec, StatusCode::BAD_REQUEST, "{body_bad_dec}");
    assert_eq!(body_bad_dec["error"]["code"], "invalid_decision");

    let (st_bad_hash, body_bad_hash) = send_json(
        fx.port,
        "POST",
        "/api/tool-approvals/tapp-missing/decision",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "deny", "actionHash": "short" })),
    )
    .await;
    assert_eq!(st_bad_hash, StatusCode::BAD_REQUEST, "{body_bad_hash}");
    assert_eq!(body_bad_hash["error"]["code"], "invalid_action_hash");

    let (st_missing, body_missing) = send_json(
        fx.port,
        "POST",
        "/api/sessions/s-none/tool-approvals/tapp-missing/decision",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "deny", "actionHash": valid_hash })),
    )
    .await;
    assert_eq!(st_missing, StatusCode::NOT_FOUND, "{body_missing}");
    assert_eq!(body_missing["error"]["code"], "tool_approval_not_found");

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

async fn setup_claude_failover_accounts(fx: &ApprovalFixture) {
    for id in ["acc-c1", "acc-c2"] {
        let (st, body) = send_json(
            fx.port,
            "POST",
            "/api/provider-accounts",
            None,
            Some(TEST_TOKEN),
            Some(&json!({
                "id": id,
                "providerKind": "claude",
                "label": id,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}")
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create account {id}: {body}");
    }
    let (st, body) = send_json(
        fx.port,
        "PATCH",
        "/api/settings",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["acc-c2"]
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "patch failover settings: {body}");
}

async fn create_registered_project_alias(fx: &ApprovalFixture, public_id: &str) -> String {
    let (st, body) = send_json(
        fx.port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "Failover Project",
            "path": fx.workspace.to_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create project: {body}");
    let stored_id = body["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let stored_path = fx
        .server
        .state()
        .db
        .as_ref()
        .unwrap()
        .get_project(&stored_id)
        .unwrap()
        .path;
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&fx.data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [{
                "id": public_id,
                "path": stored_path,
                "board": { "runs": [] }
            }]
        }))
        .unwrap();
    assert!(applied.is_complete());
    assert_ne!(stored_id, public_id);
    stored_id
}

async fn approve_card_as_owner(fx: &ApprovalFixture, sid: &str, card: &Value) {
    let aid = card["approvalId"].as_str().expect("approvalId");
    let hash = card["actionHash"].as_str().expect("actionHash");
    let (st, body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/{aid}/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "approve",
            "actionHash": hash
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "approve card: {body}");
}

async fn wait_turns_terminal(fx: &ApprovalFixture, sid: &str, expected_turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        let (st, detail) = send_json(
            fx.port,
            "GET",
            &format!("/api/sessions/{sid}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "get session: {detail}");
        let turns = detail["turns"].as_array().map_or(0, Vec::len);
        let status = detail["session"]["status"].as_str().unwrap_or("");
        if turns >= expected_turns && status != "running" {
            return detail;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session terminal state: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn claude_supervised_failover_preserves_turn_start_public_project_id_after_registry_removed()
{
    let stage = temp_dir("sup-fo-stage");
    let fake_claude = stage.join("bin/claude");
    let fx = ApprovalFixture::start("sup-fo", fake_claude.clone(), None).await;
    setup_claude_failover_accounts(&fx).await;
    let stored_id = create_registered_project_alias(&fx, "public-fo-preserved").await;
    let projection_path = fx.data_dir.join("projection.db");

    let script = r#"#!/usr/bin/env python3
import json, os, sys

acct = os.path.basename(os.environ.get("CLAUDE_CONFIG_DIR", "default"))
if "--permission-prompt-tool" in sys.argv:
    sys.stdin.readline()

if acct == "acc-c1":
    proj_db = __PROJ_DB__
    if os.path.exists(proj_db):
        os.remove(proj_db)
    sys.stdout.write(json.dumps({
        "type": "result",
        "is_error": True,
        "result": "You've hit your limit \u00b7 resets 2099-01-01T00:00:00Z",
    }) + "\n")
    sys.stdout.flush()
    sys.exit(0)

sys.stdout.write(json.dumps({
    "type": "control_request",
    "request_id": "req-fo-edit",
    "request": {
        "subtype": "can_use_tool",
        "tool_name": "Edit",
        "input": {"file_path": "README.md"},
    },
}) + "\n")
sys.stdout.flush()
resp_line = sys.stdin.readline()
resp = json.loads(resp_line) if resp_line else {}
behavior = resp.get("response", {}).get("response", {}).get("behavior", "deny")
sys.stdout.write(json.dumps({
    "type": "assistant",
    "message": {
        "id": "msg_fo_1",
        "model": "claude-sonnet-4-5",
        "content": [{"type": "text", "text": "backup:" + behavior}],
    },
}) + "\n")
sys.stdout.write(json.dumps({
    "type": "result",
    "subtype": "success",
    "result": "backup:" + behavior,
    "session_id": "cl-fo-backup-1",
}) + "\n")
sys.stdout.flush()
"#
    .replace(
        "__PROJ_DB__",
        &serde_json::to_string(&projection_path.display().to_string()).unwrap(),
    );
    write_executable(&fake_claude, &script);

    let (st, created) = send_json(
        fx.port,
        "POST",
        "/api/sessions",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "provider": "claude",
            "accountId": "acc-c1",
            "role": "worker",
            "autonomy": "supervised",
            "cwd": fx.workspace.to_str().unwrap(),
            "projectId": stored_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();

    fx.send_message(&sid, "run supervised limit").await;
    let detail_t1 = wait_turns_terminal(&fx, &sid, 1).await;
    assert_eq!(detail_t1["turns"][0]["status"], "failed", "{detail_t1}");
    assert_eq!(detail_t1["session"]["accountId"], "acc-c1");
    assert!(
        !projection_path.exists(),
        "attempt 1 must have removed projection.db"
    );

    let (sw_st, sw_body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/switch-account"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "accountId": "acc-c2" })),
    )
    .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");

    fx.send_message(&sid, "second turn without registry").await;
    let next_turn_card = fx.wait_pending_approval(&sid, "Edit").await;
    assert!(
        next_turn_card.get("projectId").is_none(),
        "next turn with missing registry must fail closed: {next_turn_card}"
    );
    approve_card_as_owner(&fx, &sid, &next_turn_card).await;
    let detail_t2 = wait_turns_terminal(&fx, &sid, 2).await;
    assert_eq!(detail_t2["turns"][1]["status"], "completed", "{detail_t2}");
    assert_eq!(detail_t2["session"]["accountId"], "acc-c2");

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn claude_supervised_turn_bounds_locked_projection_and_keeps_fail_closed_across_failover() {
    let stage = temp_dir("locked-fo-stage");
    let fake_claude = stage.join("bin/claude");
    let started_file = stage.join("attempt1-started");
    let release_file = stage.join("attempt1-release");
    let fx = ApprovalFixture::start("locked-fo", fake_claude.clone(), None).await;
    setup_claude_failover_accounts(&fx).await;
    let stored_id = create_registered_project_alias(&fx, "public-fo-locked").await;

    let script = r#"#!/usr/bin/env python3
import json, os, sys, time

acct = os.path.basename(os.environ.get("CLAUDE_CONFIG_DIR", "default"))
if "--permission-prompt-tool" in sys.argv:
    sys.stdin.readline()

if acct == "acc-c1":
    with open(__STARTED__, "w", encoding="utf-8") as f:
        f.write("started")
    deadline = time.time() + 10.0
    while not os.path.exists(__RELEASE__) and time.time() < deadline:
        time.sleep(0.02)
    sys.stdout.write(json.dumps({
        "type": "result",
        "is_error": True,
        "result": "You've hit your limit \u00b7 resets 2099-01-01T00:00:00Z",
    }) + "\n")
    sys.stdout.flush()
    sys.exit(0)

sys.stdout.write(json.dumps({
    "type": "control_request",
    "request_id": "req-locked-edit",
    "request": {
        "subtype": "can_use_tool",
        "tool_name": "Edit",
        "input": {"file_path": "README.md"},
    },
}) + "\n")
sys.stdout.flush()
resp_line = sys.stdin.readline()
resp = json.loads(resp_line) if resp_line else {}
behavior = resp.get("response", {}).get("response", {}).get("behavior", "deny")
sys.stdout.write(json.dumps({
    "type": "assistant",
    "message": {
        "id": "msg_locked_1",
        "model": "claude-sonnet-4-5",
        "content": [{"type": "text", "text": "locked:" + behavior}],
    },
}) + "\n")
sys.stdout.write(json.dumps({
    "type": "result",
    "subtype": "success",
    "result": "locked:" + behavior,
    "session_id": "cl-locked-backup-1",
}) + "\n")
sys.stdout.flush()
"#
    .replace(
        "__STARTED__",
        &serde_json::to_string(&started_file.display().to_string()).unwrap(),
    )
    .replace(
        "__RELEASE__",
        &serde_json::to_string(&release_file.display().to_string()).unwrap(),
    );
    write_executable(&fake_claude, &script);

    let (st, created) = send_json(
        fx.port,
        "POST",
        "/api/sessions",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "provider": "claude",
            "accountId": "acc-c1",
            "role": "worker",
            "autonomy": "supervised",
            "cwd": fx.workspace.to_str().unwrap(),
            "projectId": stored_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let lock_conn =
        af_desk_db::rusqlite::Connection::open(fx.data_dir.join("projection.db")).unwrap();
    lock_conn
        .execute_batch("PRAGMA journal_mode = DELETE; BEGIN EXCLUSIVE;")
        .unwrap();

    let started = tokio::time::Instant::now();
    fx.send_message(&sid, "run while projection is locked")
        .await;

    let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !started_file.exists() {
        assert!(
            tokio::time::Instant::now() < wait_deadline,
            "timed out waiting for attempt 1 to start while projection.db was locked"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "locked projection lookup should time out well before sqlite 5s busy_timeout, took {:?}",
        started.elapsed()
    );

    lock_conn.execute_batch("ROLLBACK;").unwrap();
    drop(lock_conn);
    fs::write(&release_file, "go").expect("release attempt 1");

    let detail_t1 = wait_turns_terminal(&fx, &sid, 1).await;
    assert_eq!(detail_t1["turns"][0]["status"], "failed", "{detail_t1}");
    assert_eq!(detail_t1["session"]["accountId"], "acc-c1");

    let (sw_st, sw_body) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/switch-account"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "accountId": "acc-c2" })),
    )
    .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");

    fx.send_message(&sid, "next turn after projection unlocked")
        .await;
    let next_card = fx.wait_pending_approval(&sid, "Edit").await;
    assert_eq!(next_card["projectId"], "public-fo-locked");
    approve_card_as_owner(&fx, &sid, &next_card).await;
    let detail_t2 = wait_turns_terminal(&fx, &sid, 2).await;
    assert_eq!(detail_t2["turns"][1]["status"], "completed", "{detail_t2}");
    assert_eq!(detail_t2["session"]["accountId"], "acc-c2");

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn codex_supervised_turn_skips_locked_projection_registry_lookup() {
    let stage = temp_dir("codex-skip-stage");
    let fake_codex = stage.join("bin/codex");
    write_executable(
        &fake_codex,
        "#!/bin/sh\n\
         printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-th-1\"}'\n\
         printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"codex ok\"}}'\n\
         printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":5,\"output_tokens\":2}}'\n",
    );

    let fx = ApprovalFixture::start("codex-skip", fake_codex, None).await;
    let stored_id = create_registered_project_alias(&fx, "public-codex-unused").await;
    let (st, created) = send_json(
        fx.port,
        "POST",
        "/api/sessions",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "provider": "codex",
            "role": "worker",
            "autonomy": "supervised",
            "cwd": fx.workspace.to_str().unwrap(),
            "projectId": stored_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let lock_conn =
        af_desk_db::rusqlite::Connection::open(fx.data_dir.join("projection.db")).unwrap();
    lock_conn
        .execute_batch("PRAGMA journal_mode = DELETE; BEGIN EXCLUSIVE;")
        .unwrap();

    let started = tokio::time::Instant::now();
    fx.send_message(&sid, "hello codex").await;
    let server_state = fx.server.state();
    let db = server_state.db.as_ref().unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let completed_status = loop {
        let session = db.get_session(&sid).unwrap();
        let turns = db.list_turns(&sid).unwrap();
        if !turns.is_empty() && session.status != "running" {
            break turns[0].status.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "codex supervised turn stalled while projection.db was locked"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let elapsed = started.elapsed();

    lock_conn.execute_batch("ROLLBACK;").unwrap();
    drop(lock_conn);

    assert_eq!(completed_status, "completed");
    assert!(
        elapsed < Duration::from_secs(3),
        "codex supervised turn should not wait on locked projection.db, took {elapsed:?}"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

fn write_question_cli(path: &Path) {
    write_executable(
        path,
        r#"#!/usr/bin/env python3
import json, sys, urllib.request, urllib.error

def emit(msg):
    print(json.dumps(msg), flush=True)

def ask(url, auth):
    def call(method, params, token=auth):
        body = json.dumps({"jsonrpc":"2.0","id":1,"method":method,"params":params}).encode()
        req = urllib.request.Request(url, body, {"Content-Type":"application/json","Authorization":token})
        with urllib.request.urlopen(req, timeout=20) as response:
            return json.load(response)["result"]
    tools = call("tools/list", {})["tools"]
    assert [tool["name"] for tool in tools] == ["request_user_question"]
    params = {"name":tools[0]["name"],"arguments":{"question":"Choose a color", "options":["Amber","Violet"]}}
    if "stop" in json.dumps(current_prompt):
        params["arguments"]["question"] += " Bearer ghp_fixture4951fixture4951fixture4951fix"
    try:
        call("tools/call", params, "Bearer wrong")
        raise AssertionError("accepted wrong token")
    except urllib.error.HTTPError as error:
        assert error.code in (401,403)
    forged = dict(params, arguments=dict(params["arguments"],sessionId="another"))
    assert call("tools/call", forged)["isError"] is True
    def permit(rid, tool, meta):
        emit({"jsonrpc":"2.0","id":rid,"method":"session/request_permission","params":{
            "sessionId":"lead","toolCall":dict(tool,toolCallId=f"question-{rid}"),"_meta":meta,
            "options":[{"optionId":"once","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}})
        reply = json.loads(sys.stdin.readline())
        assert reply["id"] == rid
        return reply["result"]["outcome"]["optionId"]
    args = params["arguments"]
    tool = {"kind":"other","rawInput":args}
    if "--no-memory" in sys.argv:
        tool.update(title=server["name"]+"__request_user_question", _meta={"x.ai/requestingSessionId":"lead"})
        if "check-boundaries" in json.dumps(current_prompt):
            task = {"subagentInput":{"description":tool["title"],"prompt":"Review the file"}}
            old = "afdesk_question__request_user_question"
            cases = [
                (tool, task),
                (dict(tool,rawInput={"prompt":"Review the file"}), {}),
                (dict(tool,rawInput=dict(args,command="pwd")), {}),
                (dict(tool,locations=[{"path":"notes.txt"}]), {}),
                (dict(tool,rawInput=dict(args,options=["Amber"])), {}),
                (dict(tool,rawInput=dict(args,options=list(map(str,range(25))))), {}),
                ({"kind":"other","title":tool["title"]}, {}),
                (dict(tool,title=old), {}),
                ({"kind":"other","title":old}, {"subagentInput":{"description":old,"prompt":"Review"}})
            ]
            for rid, (candidate, meta) in enumerate(cases, 501):
                assert permit(rid, candidate, meta) == "deny", rid
            return "boundaries-checked"
    else:
        tool.update(name="mcp_"+server["name"]+"_request_user_question")
    assert permit(401, tool, {}) == "once"
    result = call("tools/call", params)
    if "expire-question" in json.dumps(current_prompt):
        assert result["isError"] is True
        return "question-expired"
    assert result["isError"] is False
    return "chosen-" + result["content"][0]["text"]

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    result = {}
    if method == "initialize":
        result = {"protocolVersion":1, "agentCapabilities":{"mcpCapabilities":{"http":True}}}
    elif method == "session/new":
        server = next((s for s in msg["params"]["mcpServers"] if s["name"].startswith("afdesk_question_")), None)
        result = {"sessionId":"lead","modes":{"availableModes":[{"id":"default"},{"id":"plan"}]}}
    elif method == "session/set_mode":
        emit({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"lead",
            "update":{"sessionUpdate":"current_mode_update","currentModeId":msg["params"]["modeId"]}}})
    elif method == "_x.ai/hooks/list":
        result = {"result":{"hooks":[{"name":"plugin/desk-ask-first/", "matcher":m, "disabled":False}
            for m in ("^Bash$", "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$")]}}
    elif method == "session/prompt":
        current_prompt = msg["params"]
        answer = "no-question-tool"
        if server:
            auth = next(h["value"] for h in server["headers"] if h["name"].lower()=="authorization")
            answer = ask(server["url"],auth)
        emit({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"lead",
            "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":answer}}}})
        result = {"stopReason":"end_turn"}
    if "id" in msg:
        emit({"jsonrpc":"2.0","id":msg["id"],"result":result})
"#,
    );
}

#[tokio::test]
async fn question_mcp_spoofed_titles_require_user_approval() {
    let stage = temp_dir("question-boundary");
    let bin = stage.join("grok");
    write_question_cli(&bin);
    let fx = ApprovalFixture::start("question-boundary", bin, None).await;
    let sid = fx.create_supervised_session("grok").await;
    fx.send_message(&sid, "check-boundaries").await;
    for _ in 0..9 {
        let card = fx
            .wait_matching_approval(&sid, |name| name.ends_with("__request_user_question"))
            .await;
        let (status, body) = decide_card(&fx, &sid, &card, "deny").await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let snapshot = fx.wait_turn_done(&sid).await;
    assert!(
        snapshot["items"].to_string().contains("boundaries-checked"),
        "{snapshot}"
    );
    fx.finish().await;
    fs::remove_dir_all(stage).unwrap();
}

#[tokio::test]
async fn question_mcp_returns_the_choice_and_interrupt_closes_the_card() {
    use af_desk_server::providers::SupportedProvider;
    let stage = temp_dir("question-mcp");
    let providers: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| {
            provider.question_mcp().is_some()
                && provider.descriptor().capabilities.interactive_question
        })
        .collect();
    assert!(!providers.is_empty());
    for provider in providers {
        let bin = stage.join(provider.id());
        write_question_cli(&bin);
        let fx = ApprovalFixture::start(provider.id(), bin, None).await;
        for stop in [false, true] {
            let sid = fx.create_supervised_session(provider.id()).await;
            fx.send_message(
                &sid,
                if stop {
                    "Ask before stop"
                } else {
                    "Ask me to choose a color"
                },
            )
            .await;
            let path = format!("/api/inbox?status=open&sessionId={sid}");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            let card = loop {
                let (status, inbox) =
                    send_json(fx.port, "GET", &path, None, Some(TEST_TOKEN), None).await;
                assert_eq!(status, StatusCode::OK);
                if let Some(card) = inbox
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["kind"] == "question")
                {
                    break card.clone();
                }
                let db = fx.server.state().db.clone().unwrap();
                assert!(
                    tokio::time::Instant::now() < deadline
                        && db.get_session(&sid).unwrap().status == "running",
                    "{provider:?} missing question: {:?}",
                    db.list_turns(&sid).unwrap()
                );
                tokio::time::sleep(Duration::from_millis(30)).await;
            };
            let approvals = fx
                .server
                .state()
                .db
                .as_ref()
                .unwrap()
                .list_session_tool_approvals(
                    Some(&sid),
                    Some("all"),
                    &chrono::Utc::now().to_rfc3339(),
                )
                .unwrap();
            assert!(approvals.is_empty(), "{approvals:?}");
            assert!(!card.to_string().contains("ghp_fixture4951"));
            let options = &card["questions"][0]["options"];
            assert_eq!(options[1]["label"], "Violet");
            let answer = json!({"requestId":card["requestId"],"response":{"kind":"answer","answers":{"q0":[options[1]["id"]]}}});
            let respond = format!("/api/sessions/{sid}/respond");
            if stop {
                let (status, body) = send_json(
                    fx.port,
                    "POST",
                    &format!("/api/sessions/{sid}/interrupt"),
                    None,
                    Some(TEST_TOKEN),
                    Some(&json!({})),
                )
                .await;
                assert!(status.is_success(), "{body}");
                let snapshot = wait_turns_terminal(&fx, &sid, 1).await;
                assert_eq!(snapshot["turns"][0]["status"], "interrupted");
            }
            let (status, inbox) =
                send_json(fx.port, "GET", &path, None, Some(TEST_TOKEN), None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                inbox.as_array().unwrap().len(),
                usize::from(!stop),
                "{provider:?} {inbox}"
            );
            let (status, result) = send_json(
                fx.port,
                "POST",
                &respond,
                None,
                Some(TEST_TOKEN),
                Some(&answer),
            )
            .await;
            if stop {
                assert_eq!(status, StatusCode::CONFLICT, "{result}");
            } else {
                assert_eq!(status, StatusCode::OK, "{result}");
                let snapshot = fx.wait_turn_done(&sid).await;
                assert_eq!(snapshot["turns"].as_array().unwrap().len(), 1);
                assert_eq!(snapshot["turns"][0]["status"], "completed", "{snapshot}");
                assert!(
                    snapshot["items"].to_string().contains("chosen-Violet"),
                    "{snapshot}"
                );
            }
        }
        fx.server
            .set_test_tool_approval_ttl(Some(Duration::from_millis(250)));
        let sid = fx.create_supervised_session(provider.id()).await;
        fx.send_message(&sid, "expire-question").await;
        let snap = fx.wait_turn_done(&sid).await;
        assert!(
            snap["items"].to_string().contains("question-expired"),
            "{snap}"
        );
        let (status, inbox) = send_json(
            fx.port,
            "GET",
            &format!("/api/inbox?sessionId={sid}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(inbox[0]["status"], "dismissed", "{inbox}");
        assert_eq!(inbox[0]["resolution"]["reason"], "expired", "{inbox}");
        fx.finish().await;
    }
    fs::remove_dir_all(stage).unwrap();
}

async fn enable_read_only_sandbox(fx: &ApprovalFixture) {
    let (st_opt_in, opt_in_resp) = send_json(
        fx.port,
        "PATCH",
        "/api/settings",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "providers": { "agyReadOnlySandbox": true } })),
    )
    .await;
    assert_eq!(st_opt_in, StatusCode::OK, "{opt_in_resp}");
}

async fn question_post(port: u16, path: &str, body: Value) -> Value {
    let (status, result) = send_json(port, "POST", path, None, Some(TEST_TOKEN), Some(&body)).await;
    assert!(status.is_success(), "{path} {result}");
    result
}

async fn assert_no_question_tool(port: u16, session: &Value) {
    let sid = session["sessionId"].as_str().expect("sessionId");
    let snap = ApprovalFixture::wait_turn_done_at(port, sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        snap["items"].to_string().contains("no-question-tool"),
        "{snap}"
    );
}

#[tokio::test]
async fn question_mcp_stays_closed_for_read_only_automation_and_class_b_off() {
    use af_desk_server::providers::SupportedProvider;
    let stage = temp_dir("question-policy");
    let bin = stage.join("provider");
    write_question_cli(&bin);
    let off = IsolatedServerProcess::start("question-off", bin.clone(), true).await;
    let (status, snapshot) = send_json(
        off.port,
        "GET",
        "/api/snapshot",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let providers = snapshot["providers"].as_array().expect("providers");
    for provider in SupportedProvider::ALL {
        let row = providers.iter().find(|p| p["id"] == provider.id()).unwrap();
        let native = provider.descriptor().capabilities.interactive_question
            && provider.question_mcp().is_none();
        assert_eq!(row["capabilities"]["interactiveQuestion"], native, "{row}");
        if provider.question_mcp().is_none() {
            continue;
        }
        let fx = ApprovalFixture::start("question-policy", bin.clone(), None).await;
        enable_read_only_sandbox(&fx).await;
        for (port, cwd, autonomy) in [
            (off.port, &off.workspace, "supervised"),
            (fx.port, &fx.workspace, "read_only"),
        ] {
            let session = question_post(
                port,
                "/api/sessions",
                json!({"provider":provider.id(),"role":"worker","autonomy":autonomy,"cwd":cwd}),
            )
            .await;
            let sid = session["sessionId"].as_str().unwrap();
            question_post(
                port,
                &format!("/api/sessions/{sid}/messages"),
                json!({"text":"inspect available tools"}),
            )
            .await;
            assert_no_question_tool(port, &session).await;
        }
        let project = question_post(
            fx.port,
            "/api/projects",
            json!({"name":"Question policy","path":fx.workspace}),
        )
        .await;
        let project_id = &project["project"]["id"];
        let automation = question_post(fx.port, "/api/automations", json!({
            "name":"Question policy","enabled":true,"trigger":{"type":"manual"},
            "action":{"type":"start_session","provider":provider.id(),"prompt":"inspect available tools"},
            "target":{"projectId":project_id}
        })).await;
        let id = automation["id"].as_str().unwrap();
        let run = question_post(
            fx.port,
            &format!("/api/automations/{id}/run"),
            json!({"projectId":project_id}),
        )
        .await;
        assert_no_question_tool(fx.port, &run).await;
        fx.finish().await;
    }
    drop(off);
    fs::remove_dir_all(stage).unwrap();
}

fn write_fake_claude_ask_user_question_script(path: &Path, reply_log: &Path, steps: &Value) {
    let steps_json = serde_json::to_string(steps).expect("steps json");
    let script = r#"#!/usr/bin/env python3
import json, sys

_init_line = sys.stdin.readline()
steps = json.loads(__STEPS__)
recorded = []

for step in steps:
    req = {
        "type": "control_request",
        "request_id": step["request_id"],
        "request": {
            "subtype": "can_use_tool",
            "tool_name": step["tool_name"],
            "input": step["input"],
        },
    }
    sys.stdout.write(json.dumps(req) + "\n")
    sys.stdout.flush()

    resp_line = sys.stdin.readline()
    if not resp_line:
        recorded.append({"request_id": step["request_id"], "behavior": "eof"})
        continue
    resp = json.loads(resp_line)
    inner = resp.get("response", {}).get("response", {})
    recorded.append({
        "request_id": step["request_id"],
        "behavior": inner.get("behavior"),
        "message": inner.get("message"),
        "updatedInput": inner.get("updatedInput"),
    })

with open(__REPLY_LOG__, "w", encoding="utf-8") as f:
    json.dump(recorded, f, ensure_ascii=False)

summary = json.dumps(recorded, ensure_ascii=False)
sys.stdout.write(json.dumps({
    "type": "assistant",
    "message": {
        "id": "msg_uq_1",
        "model": "claude-sonnet-4-5",
        "content": [{"type": "text", "text": summary}],
    },
}) + "\n")
sys.stdout.write(json.dumps({
    "type": "result",
    "subtype": "success",
    "result": summary,
    "session_id": "cl-uq-1",
}) + "\n")
sys.stdout.flush()
"#
    .replace(
        "__REPLY_LOG__",
        &serde_json::to_string(&reply_log.display().to_string()).unwrap(),
    )
    .replace("__STEPS__", &serde_json::to_string(&steps_json).unwrap());
    write_executable(path, &script);
}

#[tokio::test]
async fn claude_supervised_ask_user_question_live_transport_e2e() {
    let stage = temp_dir("claude-ask-user-q-stage");
    let fake_claude = stage.join("bin/claude");
    let reply_log = stage.join("reply_log.json");

    let steps = json!([
        {
            "request_id": "req-uq-live-1",
            "tool_name": "AskUserQuestion",
            "input": {
                "questions": [
                    {
                        "header": "설정 변경",
                        "question": "기존 설정을 유지할까요?",
                        "options": [
                            { "label": "유지", "description": "현재 설정 유지" },
                            { "label": "변경", "description": "새 설정 적용" }
                        ],
                        "multiSelect": false,
                        "allowFreeText": false
                    },
                    {
                        "header": "추가 요청",
                        "question": "추가 요청을 적어주세요",
                        "options": [
                            { "label": "없음", "description": "추가 없음" }
                        ],
                        "multiSelect": false
                    }
                ]
            }
        }
    ]);
    write_fake_claude_ask_user_question_script(&fake_claude, &reply_log, &steps);

    let fx =
        ApprovalFixture::start("claude-uq-live", fake_claude, Some(Duration::from_secs(10))).await;
    let sid = fx.create_supervised_session("claude").await;
    let sid_other = fx.create_supervised_session("claude").await;

    fx.send_message(&sid, "설정 변경을 진행해줘").await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let inbox_item = loop {
        let (st, list) = send_json(
            fx.port,
            "GET",
            &format!("/api/inbox?status=open&sessionId={sid}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "get inbox: {list}");
        if let Some(found) = list
            .as_array()
            .and_then(|arr| {
                arr.iter()
                    .find(|it| it["requestId"].as_str() == Some("req-uq-live-1"))
            })
            .cloned()
        {
            break found;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for live user_question inbox item, last={list}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    assert_eq!(inbox_item["kind"], "question");
    assert_eq!(inbox_item["sessionId"], sid);
    let questions = inbox_item["questions"]
        .as_array()
        .expect("top-level questions on GET /api/inbox");
    assert_eq!(questions.len(), 2);
    assert_eq!(questions[0]["id"], "q0");
    assert_eq!(questions[0]["options"][0]["id"], "q0_o0");
    assert_eq!(questions[0]["options"][1]["id"], "q0_o1");
    assert_eq!(questions[0]["allowFreeText"], false);
    assert!(questions[0].get("allowCustom").is_none());
    assert_eq!(questions[1]["id"], "q1");
    assert_eq!(questions[1]["options"][0]["id"], "q1_o0");
    assert_eq!(questions[1]["allowFreeText"], true);

    let (st_other_inbox, other_inbox) = send_json(
        fx.port,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid_other}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_other_inbox, StatusCode::OK);
    assert!(
        other_inbox.as_array().is_some_and(Vec::is_empty),
        "other session inbox must not include questions from another session: {other_inbox}"
    );

    let (st_bad, bad_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-live-1",
            "response": {
                "kind": "answer",
                "answers": {
                    "q0": ["임의 텍스트"],
                    "q1": ["q1_o0"]
                }
            }
        })),
    )
    .await;
    assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{bad_resp}");
    assert_eq!(bad_resp["error"]["code"], "invalid_question_answer");

    let (st_cross, cross_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid_other}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-live-1",
            "response": {
                "kind": "answer",
                "answers": {
                    "q0": ["q0_o0"],
                    "q1": ["q1_o0"]
                }
            }
        })),
    )
    .await;
    assert_eq!(st_cross, StatusCode::NOT_FOUND, "{cross_resp}");
    assert_eq!(cross_resp["error"]["code"], "request_not_found");

    let custom_note = "포트만 8080\n로그 유지";
    let answer_payload = json!({
        "requestId": "req-uq-live-1",
        "response": {
            "kind": "answer",
            "answers": {
                "q0": ["q0_o0"],
                "q1": [custom_note]
            }
        }
    });
    let (st_ok, ok_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&answer_payload),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{ok_resp}");
    assert_eq!(ok_resp["ok"], true);
    assert_eq!(ok_resp["status"], "resolved");
    assert_eq!(ok_resp["settledInboxCount"], 1);
    assert_eq!(ok_resp["idempotentReplay"], false);
    assert_eq!(ok_resp["runtimeResumed"], false);

    let snap = fx.wait_turn_done(&sid).await;
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(
        turns.len(),
        1,
        "turn must continue without creating a new turn"
    );
    assert_eq!(turns[0]["status"], "completed");

    let recorded: Value =
        serde_json::from_str(&fs::read_to_string(&reply_log).expect("read reply log"))
            .expect("parse reply log");
    let entries = recorded.as_array().expect("recorded array");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["request_id"], "req-uq-live-1");
    assert_eq!(entries[0]["behavior"], "allow");
    assert_eq!(
        entries[0]["updatedInput"]["answers"]["기존 설정을 유지할까요?"],
        "유지"
    );
    assert_eq!(
        entries[0]["updatedInput"]["answers"]["추가 요청을 적어주세요"],
        custom_note
    );
    assert_eq!(
        entries[0]["updatedInput"]["questions"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    let (st_replay, replay_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&answer_payload),
    )
    .await;
    assert_eq!(st_replay, StatusCode::OK, "{replay_resp}");
    assert_eq!(replay_resp["idempotentReplay"], true);
    assert_eq!(replay_resp["settledInboxCount"], 0);

    let (st_conflict, conflict_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-live-1",
            "response": {
                "kind": "answer",
                "answers": {
                    "q0": ["q0_o1"],
                    "q1": ["q1_o0"]
                }
            }
        })),
    )
    .await;
    assert_eq!(st_conflict, StatusCode::CONFLICT, "{conflict_resp}");
    assert_eq!(conflict_resp["error"]["code"], "request_already_settled");

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn claude_supervised_ask_user_question_malformed_expiry_and_cancel_fail_closed_e2e() {
    let stage = temp_dir("claude-ask-user-q-fail-closed");
    let fake_claude = stage.join("bin/claude");
    let reply_log = stage.join("reply_log.json");

    let steps = json!([
        {
            "request_id": "req-uq-malformed",
            "tool_name": "AskUserQuestion",
            "input": {
                "secretField": "SUPER_SECRET_DO_NOT_ECHO",
                "questions": [
                    {
                        "question": "Bad schema?",
                        "options": [{ "label": "A" }],
                        "allowCustom": true
                    }
                ]
            }
        },
        {
            "request_id": "req-uq-expire",
            "tool_name": "AskUserQuestion",
            "input": {
                "questions": [
                    {
                        "question": "Will expire?",
                        "options": [{ "label": "Yes" }]
                    }
                ]
            }
        }
    ]);
    write_fake_claude_ask_user_question_script(&fake_claude, &reply_log, &steps);

    let fx = ApprovalFixture::start(
        "claude-uq-fail-closed",
        fake_claude,
        Some(Duration::from_millis(250)),
    )
    .await;
    let sid = fx.create_supervised_session("claude").await;

    fx.send_message(&sid, "run fail closed checks").await;
    let snap = fx.wait_turn_done(&sid).await;
    assert_eq!(snap["turns"][0]["status"], "completed");

    let recorded: Value =
        serde_json::from_str(&fs::read_to_string(&reply_log).expect("read reply log"))
            .expect("parse reply log");
    let entries = recorded.as_array().expect("recorded array");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["request_id"], "req-uq-malformed");
    assert_eq!(entries[0]["behavior"], "deny");
    let malformed_msg = entries[0]["message"].as_str().unwrap_or("");
    assert!(!malformed_msg.contains("SUPER_SECRET_DO_NOT_ECHO"));

    assert_eq!(entries[1]["request_id"], "req-uq-expire");
    assert_eq!(entries[1]["behavior"], "deny");
    let expire_msg = entries[1]["message"].as_str().unwrap_or("");
    assert_ne!(expire_msg, "User cancelled the question");

    let (st_late, late_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-expire",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["q0_o0"] }
            }
        })),
    )
    .await;
    assert_eq!(st_late, StatusCode::CONFLICT, "{late_resp}");
    assert_eq!(late_resp["error"]["code"], "request_already_settled");

    let (st_malformed_post, malformed_post_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-malformed",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["q0_o0"] }
            }
        })),
    )
    .await;
    assert_eq!(
        st_malformed_post,
        StatusCode::NOT_FOUND,
        "{malformed_post_resp}"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

struct IsolatedServerProcess {
    child: Option<Child>,
    root: PathBuf,
    home_dir: PathBuf,
    lock_dir: PathBuf,
    data_dir: PathBuf,
    workspace: PathBuf,
    token_path: PathBuf,
    provider_bin: PathBuf,
    port: u16,
}

impl Drop for IsolatedServerProcess {
    fn drop(&mut self) {
        self.terminate_server();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl IsolatedServerProcess {
    async fn start(label: &str, provider_bin: PathBuf, class_b_off: bool) -> Self {
        let root = temp_dir(label);
        let home_dir = root.join("home");
        let lock_dir = root.join("lock");
        let data_dir = root.join("data");
        let workspace = root.join("workspace");
        for dir in [&home_dir, &lock_dir, &data_dir, &workspace] {
            fs::create_dir_all(dir).expect("mkdir isolated dir");
        }
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token file");
        let mut perms = fs::metadata(&token_path).expect("stat token").permissions();
        perms.set_mode(0o600);
        fs::set_permissions(&token_path, perms).expect("chmod token");

        let mut fx = Self {
            child: None,
            root,
            home_dir,
            lock_dir,
            data_dir,
            workspace,
            token_path,
            provider_bin,
            port: 0,
        };
        fx.spawn_child(class_b_off);
        fx.wait_healthy().await;
        fx
    }

    fn spawn_child(&mut self, class_b_off: bool) {
        let stderr_file = fs::File::create(self.root.join("server.stderr")).expect("stderr log");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", &self.home_dir)
        .env("AFDESK_NO_PATH_REFRESH", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", &self.provider_bin)
        .env_remove("AF_BIN")
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .env_remove("AGY_HOME")
        .env("AFDESK_B_OFF", if class_b_off { "1" } else { "0" })
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            self.token_path.to_str().expect("token path"),
            "--lock-home",
            self.lock_dir.to_str().expect("lock dir"),
            "--data-dir",
            self.data_dir.to_str().expect("data dir"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr_file));
        let mut child = cmd.spawn().expect("spawn isolated server");
        let stdout = child.stdout.take().expect("server stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read ready line");
        assert!(read > 0, "isolated server exited before ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
        self.port = u16::try_from(ready["port"].as_u64().expect("ready port")).expect("port range");
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
        });
        self.child = Some(child);
    }

    fn terminate_server(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    async fn wait_healthy(&self) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            if TcpStream::connect(("127.0.0.1", self.port)).await.is_ok() {
                let (st, _) = send_json(
                    self.port,
                    "GET",
                    "/api/health",
                    None,
                    Some(TEST_TOKEN),
                    None,
                )
                .await;
                if st == StatusCode::OK {
                    return;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "isolated server did not become healthy"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn restart(&mut self) {
        self.terminate_server();
        self.spawn_child(false);
        self.wait_healthy().await;
    }
}

async fn fetch_ws_events(port: u16, from_seq: i64) -> Vec<Value> {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut req = url.into_client_request().expect("ws client request");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");

    let hello = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("ws hello timeout")
        .expect("ws hello stream")
        .expect("ws hello ok");
    let hello_json: Value =
        serde_json::from_str(hello.to_text().expect("hello text")).expect("parse hello");
    assert_eq!(hello_json["type"], "hello", "{hello_json}");

    ws.send(WsMessage::Text(
        json!({ "type": "subscribe", "fromSeq": from_seq })
            .to_string()
            .into(),
    ))
    .await
    .expect("send subscribe");
    ws.send(WsMessage::Text(
        json!({ "type": "ping", "id": "drain-end" })
            .to_string()
            .into(),
    ))
    .await
    .expect("send ping");

    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "timed out draining ws events");
        let frame = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("ws frame timeout")
            .expect("ws frame stream")
            .expect("ws frame ok");
        let Ok(txt) = frame.to_text() else {
            continue;
        };
        let parsed: Value = serde_json::from_str(txt).expect("parse ws frame");
        match parsed["type"].as_str() {
            Some("events") => {
                if let Some(arr) = parsed["events"].as_array() {
                    events.extend(arr.iter().cloned());
                }
            }
            Some("pong") if parsed["id"].as_str() == Some("drain-end") => break,
            _ => {}
        }
    }
    let _ = ws.close(None).await;
    events
}

fn relevant_question_events(
    events: &[Value],
    sid: &str,
    live_inbox_id: &str,
    request_id: &str,
) -> Vec<Value> {
    events
        .iter()
        .filter(|ev| {
            let ev_type = ev["type"].as_str().unwrap_or("");
            let payload = &ev["payload"];
            let matches_session =
                ev["sessionId"].as_str() == Some(sid) || payload["sessionId"].as_str() == Some(sid);
            let matches_inbox = payload["id"].as_str() == Some(live_inbox_id)
                || payload["item"]["id"].as_str() == Some(live_inbox_id);
            let matches_request = payload["requestId"].as_str() == Some(request_id)
                || payload["item"]["requestId"].as_str() == Some(request_id);
            matches_request
                || matches_inbox
                || (matches_session
                    && matches!(
                        ev_type,
                        "agent.item.completed"
                            | "session.request.responded"
                            | "inbox.created"
                            | "inbox.updated"
                    ))
        })
        .cloned()
        .collect()
}

#[tokio::test]
async fn claude_supervised_ask_user_question_restart_expires_orphaned_once_and_preserves_non_live_approvals_e2e()
 {
    let stage = temp_dir("claude-ask-user-q-restart-stage");
    let fake_claude = stage.join("bin/claude");
    let reply_log = stage.join("reply_log.json");

    let steps = json!([
        {
            "request_id": "req-uq-restart-1",
            "tool_name": "AskUserQuestion",
            "input": {
                "questions": [
                    {
                        "header": "설정 변경",
                        "question": "기존 설정을 유지할까요?",
                        "options": [
                            { "label": "유지", "description": "현재 설정 유지" },
                            { "label": "변경", "description": "새 설정 적용" }
                        ],
                        "multiSelect": false,
                        "allowFreeText": false
                    }
                ]
            }
        }
    ]);
    write_fake_claude_ask_user_question_script(&fake_claude, &reply_log, &steps);

    let mut fx = IsolatedServerProcess::start("claude-uq-restart", fake_claude, false).await;

    let (st_bot, bot_resp) = send_json(
        fx.port,
        "POST",
        "/api/bots",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "slug": "restart-check-bot",
            "displayName": "Restart Check Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 1
        })),
    )
    .await;
    assert_eq!(st_bot, StatusCode::CREATED, "create bot: {bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st_bot_appr_create, bot_appr_create) = send_json(
        fx.port,
        "POST",
        &format!("/api/bots/{bot_id}/approvals"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "runId": "run-restart-nonlive-1",
            "stepId": "step-restart-nonlive-1",
            "actionClass": "write_scoped",
            "tool": "notes.update",
            "target": "ops-checklist",
            "botExplanation": "Update local ops checklist pending approval"
        })),
    )
    .await;
    assert_eq!(
        st_bot_appr_create,
        StatusCode::CREATED,
        "create bot approval: {bot_appr_create}"
    );
    assert_eq!(bot_appr_create["status"], "pending");
    let bot_approval_id = bot_appr_create["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    let bot_approval_sha = bot_appr_create["payloadSha256"]
        .as_str()
        .expect("payloadSha256")
        .to_string();
    let bot_approval_epoch = bot_appr_create["policyEpoch"]
        .as_i64()
        .expect("policyEpoch");

    let (st_proj, proj_resp) = send_json(
        fx.port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "source": { "type": "local", "path": fx.workspace } })),
    )
    .await;
    assert!(st_proj.is_success(), "create project: {proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_triage, triage_resp) = send_json(
        fx.port,
        "POST",
        "/api/automations/triage/report",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "projectId": project_id,
            "issueNumber": 42,
            "title": "Non-live triage card",
            "decision": "ready"
        })),
    )
    .await;
    assert_eq!(st_triage, StatusCode::OK, "triage report: {triage_resp}");
    assert_eq!(triage_resp["status"], "inbox");
    let triage_inbox_id = triage_resp["item"]["id"]
        .as_str()
        .expect("triage inbox id")
        .to_string();

    let (st_sess, created) = send_json(
        fx.port,
        "POST",
        "/api/sessions",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "provider": "claude",
            "role": "worker",
            "autonomy": "supervised",
            "cwd": fx.workspace.to_str().unwrap(),
            "title": "Restart orphan live question"
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED, "create session: {created}");
    let sid = created["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (st_msg, msg_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "text": "설정 변경을 진행해줘" })),
    )
    .await;
    assert_eq!(st_msg, StatusCode::OK, "send message: {msg_resp}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let open_live_card = loop {
        let (st, list) = send_json(
            fx.port,
            "GET",
            &format!("/api/inbox?status=open&sessionId={sid}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "get open inbox: {list}");
        if let Some(found) = list
            .as_array()
            .and_then(|arr| {
                arr.iter()
                    .find(|it| it["requestId"].as_str() == Some("req-uq-restart-1"))
            })
            .cloned()
        {
            break found;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for live user_question inbox item, last={list}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(open_live_card["kind"], "question");
    assert_eq!(
        open_live_card["questions"].as_array().map(Vec::len),
        Some(1)
    );
    let live_inbox_id = open_live_card["id"]
        .as_str()
        .expect("live inbox id")
        .to_string();

    fx.restart().await;

    let (st_open_1, open_after_1) = send_json(
        fx.port,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_open_1, StatusCode::OK, "{open_after_1}");
    assert!(
        open_after_1.as_array().is_some_and(Vec::is_empty),
        "orphaned live question must be gone from open inbox after restart: {open_after_1}"
    );

    let (st_all_1, all_after_1) = send_json(
        fx.port,
        "GET",
        &format!("/api/inbox?sessionId={sid}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_all_1, StatusCode::OK, "{all_after_1}");
    let all_arr_1 = all_after_1.as_array().expect("inbox array");
    assert_eq!(all_arr_1.len(), 1, "{all_after_1}");
    assert_eq!(all_arr_1[0]["id"], live_inbox_id);
    assert_eq!(all_arr_1[0]["requestId"], "req-uq-restart-1");
    assert_eq!(all_arr_1[0]["status"], "dismissed");
    assert_eq!(all_arr_1[0]["resolution"]["kind"], "expired");
    assert_eq!(all_arr_1[0]["resolution"]["reason"], "server_restarted");
    let resolved_at_1 = all_arr_1[0]["resolvedAt"]
        .as_str()
        .expect("resolvedAt after restart")
        .to_string();
    let updated_at_1 = all_arr_1[0]["updatedAt"]
        .as_str()
        .expect("updatedAt after restart")
        .to_string();

    let (st_sess_1, sess_snap_1) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_sess_1, StatusCode::OK, "{sess_snap_1}");
    let turns_1 = sess_snap_1["turns"].as_array().expect("turns");
    assert_eq!(turns_1.len(), 1, "{sess_snap_1}");
    assert_eq!(turns_1[0]["status"], "interrupted", "{sess_snap_1}");
    let uq_items_1: Vec<&Value> = sess_snap_1["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|row| {
            row["item"]["kind"] == "user_question" && row["item"]["requestId"] == "req-uq-restart-1"
        })
        .collect();
    assert_eq!(uq_items_1.len(), 1, "{sess_snap_1}");
    assert_eq!(
        uq_items_1[0]["item"]["status"], "cancelled",
        "{sess_snap_1}"
    );

    let events_after_restart_1 = fetch_ws_events(fx.port, 0).await;
    let relevant_after_restart_1 = relevant_question_events(
        &events_after_restart_1,
        &sid,
        &live_inbox_id,
        "req-uq-restart-1",
    );
    assert!(
        !relevant_after_restart_1
            .iter()
            .any(|ev| ev["type"].as_str() == Some("session.request.responded")),
        "restart expiry must not emit session.request.responded: {relevant_after_restart_1:?}"
    );

    let (st_ans, ans_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-restart-1",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["q0_o0"] }
            }
        })),
    )
    .await;
    assert_eq!(st_ans, StatusCode::CONFLICT, "{ans_resp}");
    assert_eq!(ans_resp["error"]["code"], "request_already_settled");

    let (st_cancel, cancel_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-uq-restart-1",
            "response": { "kind": "cancel" }
        })),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::CONFLICT, "{cancel_resp}");
    assert_eq!(cancel_resp["error"]["code"], "request_already_settled");

    let events_after_respond = fetch_ws_events(fx.port, 0).await;
    let relevant_after_respond = relevant_question_events(
        &events_after_respond,
        &sid,
        &live_inbox_id,
        "req-uq-restart-1",
    );
    assert_eq!(
        relevant_after_respond, relevant_after_restart_1,
        "rejected post-restart answer/cancel must not append question or inbox events"
    );

    if reply_log.exists() {
        let recorded: Value =
            serde_json::from_str(&fs::read_to_string(&reply_log).expect("read reply log"))
                .expect("parse reply log");
        assert!(
            !recorded
                .as_array()
                .is_some_and(|arr| arr.iter().any(|e| e["behavior"] == "allow")),
            "post-restart answer must never reach provider: {recorded}"
        );
    }

    let (st_bot_appr_1, bot_appr_1) = send_json(
        fx.port,
        "GET",
        "/api/bots/approvals",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_bot_appr_1, StatusCode::OK, "{bot_appr_1}");
    let surviving_card_1 = bot_appr_1["cards"]
        .as_array()
        .and_then(|cards| cards.iter().find(|c| c["approvalId"] == bot_approval_id))
        .unwrap_or_else(|| {
            panic!("non-live bot approval must survive first restart: {bot_appr_1}")
        });
    assert_eq!(surviving_card_1["status"], "pending");
    assert_eq!(surviving_card_1["actionClass"], "write_scoped");

    let (st_global_open_1, global_open_1) = send_json(
        fx.port,
        "GET",
        "/api/inbox?status=open",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_global_open_1, StatusCode::OK, "{global_open_1}");
    let global_open_arr_1 = global_open_1.as_array().expect("global open inbox");
    assert!(
        global_open_arr_1
            .iter()
            .any(|it| it["id"] == triage_inbox_id),
        "non-live triage inbox item must survive first restart: {global_open_1}"
    );
    assert!(
        !global_open_arr_1.iter().any(|it| it["id"] == live_inbox_id),
        "stale live question must not appear in global open inbox: {global_open_1}"
    );

    fx.restart().await;

    let (st_open_2, open_after_2) = send_json(
        fx.port,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_open_2, StatusCode::OK, "{open_after_2}");
    assert!(
        open_after_2.as_array().is_some_and(Vec::is_empty),
        "open inbox must remain empty after second restart: {open_after_2}"
    );

    let (st_all_2, all_after_2) = send_json(
        fx.port,
        "GET",
        &format!("/api/inbox?sessionId={sid}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_all_2, StatusCode::OK, "{all_after_2}");
    let all_arr_2 = all_after_2.as_array().expect("inbox array");
    assert_eq!(
        all_arr_2.len(),
        1,
        "second restart must not duplicate inbox item: {all_after_2}"
    );
    assert_eq!(all_arr_2[0]["id"], live_inbox_id);
    assert_eq!(all_arr_2[0]["status"], "dismissed");
    assert_eq!(all_arr_2[0]["resolution"]["kind"], "expired");
    assert_eq!(all_arr_2[0]["resolution"]["reason"], "server_restarted");
    assert_eq!(all_arr_2[0]["resolvedAt"], resolved_at_1);
    assert_eq!(all_arr_2[0]["updatedAt"], updated_at_1);

    let (st_sess_2, sess_snap_2) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_sess_2, StatusCode::OK, "{sess_snap_2}");
    assert_eq!(
        sess_snap_2["turns"].as_array().map(Vec::len),
        Some(1),
        "{sess_snap_2}"
    );
    let uq_items_2: Vec<&Value> = sess_snap_2["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|row| {
            row["item"]["kind"] == "user_question" && row["item"]["requestId"] == "req-uq-restart-1"
        })
        .collect();
    assert_eq!(uq_items_2.len(), 1, "{sess_snap_2}");
    assert_eq!(
        uq_items_2[0]["item"]["status"], "cancelled",
        "{sess_snap_2}"
    );

    let events_after_restart_2 = fetch_ws_events(fx.port, 0).await;
    let relevant_after_restart_2 = relevant_question_events(
        &events_after_restart_2,
        &sid,
        &live_inbox_id,
        "req-uq-restart-1",
    );
    assert_eq!(
        relevant_after_restart_2, relevant_after_restart_1,
        "second restart must not emit duplicate expiry events"
    );

    let (st_bot_appr_2, bot_appr_2) = send_json(
        fx.port,
        "GET",
        "/api/bots/approvals",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_bot_appr_2, StatusCode::OK, "{bot_appr_2}");
    let surviving_card_2 = bot_appr_2["cards"]
        .as_array()
        .and_then(|cards| cards.iter().find(|c| c["approvalId"] == bot_approval_id))
        .unwrap_or_else(|| {
            panic!("non-live bot approval must survive second restart: {bot_appr_2}")
        });
    assert_eq!(surviving_card_2["status"], "pending");
    assert_eq!(surviving_card_2["actionClass"], "write_scoped");

    let (st_global_open_2, global_open_2) = send_json(
        fx.port,
        "GET",
        "/api/inbox?status=open",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_global_open_2, StatusCode::OK, "{global_open_2}");
    assert!(
        global_open_2
            .as_array()
            .is_some_and(|arr| arr.iter().any(|it| it["id"] == triage_inbox_id)),
        "non-live triage inbox item must survive second restart: {global_open_2}"
    );

    let (st_deny, deny_resp) = send_json(
        fx.port,
        "POST",
        &format!("/api/bots/{bot_id}/approvals/{bot_approval_id}/deny"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "expectedPayloadSha256": bot_approval_sha,
            "expectedPolicyEpoch": bot_approval_epoch,
            "reason": "verified_after_restart"
        })),
    )
    .await;
    assert_eq!(
        st_deny,
        StatusCode::OK,
        "deny non-live approval: {deny_resp}"
    );
    assert_eq!(deny_resp["status"], "denied");

    let (st_bot_appr_final, bot_appr_final) = send_json(
        fx.port,
        "GET",
        "/api/bots/approvals",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_bot_appr_final, StatusCode::OK, "{bot_appr_final}");
    assert!(
        !bot_appr_final["cards"]
            .as_array()
            .is_some_and(|cards| cards.iter().any(|c| c["approvalId"] == bot_approval_id)),
        "denied non-live approval must leave pending list: {bot_appr_final}"
    );

    drop(fx);
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn agy_security_warning_bypasses_auto_allow_sanitizes_and_persists_across_restart() {
    let stage = temp_dir("agy-sec-warn-full");
    let normal_marker = stage.join("normal_auto.marker");
    let params_warn_marker = stage.join("params_warn.marker");
    let tool_warn_marker = stage.join("tool_warn.marker");
    let opt_warn_marker = stage.join("opt_warn.marker");
    let blank_msg_marker = stage.join("blank_msg.marker");
    let osc_st_marker = stage.join("osc_st.marker");
    let osc_unterm_marker = stage.join("osc_unterm.marker");
    let osc_empty_marker = stage.join("osc_empty.marker");
    let long_secret_marker = stage.join("long_secret.marker");
    let split_secret_marker = stage.join("split_secret.marker");
    let osc_flood_marker = stage.join("osc_flood.marker");
    let empty_str_warn_marker = stage.join("empty_str_warn.marker");
    let blank_warn_marker = stage.join("blank_warn.marker");
    let empty_obj_warn_marker = stage.join("empty_obj_warn.marker");
    let empty_arr_warn_marker = stage.join("empty_arr_warn.marker");
    let number_warn_marker = stage.join("number_warn.marker");
    let null_warn_marker = stage.join("null_warn.marker");
    let false_warn_marker = stage.join("false_warn.marker");
    let fake_agy = stage.join("bin/agy");
    let secret_token = "sk-ant-api03-SecretValue1234567890abcdefghijklmnop";
    let far_secret = "ghp_1234567890abcdef1234567890abcdef1234";
    let long_warning = format!("{} {far_secret}", "W".repeat(1005));
    let osc_flood_warning = "\x1b]".repeat(10_000);

    write_fake_agy_acp_script(
        &fake_agy,
        &json!([
            {
                "tool_call_id": "tc-normal-1",
                "title": "NormalEdit",
                "kind": "edit",
                "input": { "file_path": normal_marker.to_str().unwrap() },
                "marker_file": normal_marker.to_str().unwrap(),
            },
            {
                "tool_call_id": "tc-params-warn-2",
                "title": "WarnParamsEdit",
                "kind": "edit",
                "input": { "file_path": params_warn_marker.to_str().unwrap() },
                "marker_file": params_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": format!("  \u{202e}\x1b[31mBlocked token {secret_token}\x1b[0m  ")
                },
            },
            {
                "tool_call_id": "tc-tool-warn-3",
                "title": "WarnToolBash",
                "kind": "execute",
                "input": { "command": "echo flagged" },
                "marker_file": tool_warn_marker.to_str().unwrap(),
                "tool_call_meta": {
                    "agy.security.warning": "\u{202e}\x1b[31mSuspicious shell escalation\x1b[0m"
                },
            },
            {
                "tool_call_id": "tc-opt-warn-4",
                "title": "WarnOptionEdit",
                "kind": "edit",
                "input": { "file_path": opt_warn_marker.to_str().unwrap() },
                "marker_file": opt_warn_marker.to_str().unwrap(),
                "option_meta": {
                    "agy.security.warning": { "message": null, "reason": "Option-level warning" }
                },
            },
            {
                "tool_call_id": "tc-blank-msg-4b",
                "title": "WarnBlankMsgEdit",
                "kind": "edit",
                "input": { "file_path": blank_msg_marker.to_str().unwrap() },
                "marker_file": blank_msg_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": { "message": "   ", "text": "Text fallback warning" }
                },
            },
            {
                "tool_call_id": "tc-osc-st-4c",
                "title": "WarnOscStEdit",
                "kind": "edit",
                "input": { "file_path": osc_st_marker.to_str().unwrap() },
                "marker_file": osc_st_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "\x1b]0;title\u{009c}Dangerous\nshell\tcommand"
                },
            },
            {
                "tool_call_id": "tc-osc-unterm-4d",
                "title": "WarnOscUnterminatedEdit",
                "kind": "edit",
                "input": { "file_path": osc_unterm_marker.to_str().unwrap() },
                "marker_file": osc_unterm_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "\x1b]Dangerous unterminated warning"
                },
            },
            {
                "tool_call_id": "tc-osc-empty-4e",
                "title": "WarnOscEmptyFallbackEdit",
                "kind": "edit",
                "input": { "file_path": osc_empty_marker.to_str().unwrap() },
                "marker_file": osc_empty_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "\x1b]0;only-title\u{0007}"
                },
            },
            {
                "tool_call_id": "tc-csi",
                "title": "WarnCsiEdit",
                "kind": "edit",
                "input": { "file_path": osc_unterm_marker.to_str().unwrap() },
                "marker_file": osc_unterm_marker.to_str().unwrap(),
                "params_meta": { "agy.security.warning": "\x1b[123\x1b[456" },
            },
            {
                "tool_call_id": "tc-long-secret-4f",
                "title": "WarnLongSecretEdit",
                "kind": "edit",
                "input": { "file_path": long_secret_marker.to_str().unwrap() },
                "marker_file": long_secret_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": long_warning
                },
            },
            {
                "tool_call_id": "tc-split-secret-4g",
                "title": "WarnSplitKnownSecretEdit",
                "kind": "edit",
                "input": { "file_path": split_secret_marker.to_str().unwrap() },
                "marker_file": split_secret_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "split violet-har\nbor-lantern secret"
                },
            },
            {
                "tool_call_id": "tc-ansi-split",
                "title": "WarnAnsiSplitEdit",
                "kind": "edit",
                "input": {"file_path": split_secret_marker},
                "params_meta": {"agy.security.warning": "\x1b[31mviolet-har\x1b[0m\n\x1b[31mbor-lantern\x1b[0m"}
            },
            {
                "tool_call_id": "tc-bidi-split",
                "title": "WarnBidiSplitEdit",
                "kind": "edit",
                "input": {"file_path": split_secret_marker},
                "params_meta": {"agy.security.warning": "violet-\u{202e}har\nbor-lantern"}
            },
            {
                "tool_call_id": "tc-osc-flood-4h",
                "title": "WarnOscFloodEdit",
                "kind": "edit",
                "input": { "file_path": osc_flood_marker.to_str().unwrap() },
                "marker_file": osc_flood_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": osc_flood_warning
                },
            },
            {
                "tool_call_id": "tc-empty-str-warn-5a",
                "title": "EmptyStrWarnEdit",
                "kind": "edit",
                "input": { "file_path": empty_str_warn_marker.to_str().unwrap() },
                "marker_file": empty_str_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": ""
                },
            },
            {
                "tool_call_id": "tc-blank-warn-5",
                "title": "BlankWarnEdit",
                "kind": "edit",
                "input": { "file_path": blank_warn_marker.to_str().unwrap() },
                "marker_file": blank_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "   "
                },
            },
            {
                "tool_call_id": "tc-empty-obj-warn-5b",
                "title": "EmptyObjWarnEdit",
                "kind": "edit",
                "input": { "file_path": empty_obj_warn_marker.to_str().unwrap() },
                "marker_file": empty_obj_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": {}
                },
            },
            {
                "tool_call_id": "tc-empty-arr-warn-5c",
                "title": "EmptyArrWarnEdit",
                "kind": "edit",
                "input": { "file_path": empty_arr_warn_marker.to_str().unwrap() },
                "marker_file": empty_arr_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": []
                },
            },
            {
                "tool_call_id": "tc-number-warn-5d",
                "title": "NumberWarnEdit",
                "kind": "edit",
                "input": { "file_path": number_warn_marker.to_str().unwrap() },
                "marker_file": number_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": 0
                },
            },
            {
                "tool_call_id": "tc-null-warn-5e",
                "title": "NullWarnEdit",
                "kind": "edit",
                "input": { "file_path": null_warn_marker.to_str().unwrap() },
                "marker_file": null_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": null
                },
            },
            {
                "tool_call_id": "tc-false-warn-5f",
                "title": "FalseWarnEdit",
                "kind": "edit",
                "input": { "file_path": false_warn_marker.to_str().unwrap() },
                "marker_file": false_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": false
                },
            },
        ]),
    );

    let fx = ApprovalFixture::start("agy-sec-warn-full", fake_agy.clone(), None).await;
    let secrets_path = fx
        .data_dir
        .join(af_desk_server::provider_secrets_store::SECRETS_FILE_NAME);
    fs::write(
        &secrets_path,
        r#"{"media_probe_secret":"violet-harbor-lantern"}"#,
    )
    .expect("write known secret fixture");
    fs::set_permissions(&secrets_path, fs::Permissions::from_mode(0o600))
        .expect("chmod known secret fixture");
    let sid_full = fx.create_session("agy", "full", None).await;
    fx.send_message(&sid_full, "run full mode checks").await;

    let card_params = fx.wait_pending_approval(&sid_full, "WarnParamsEdit").await;
    let warning_text = card_params["securityWarning"]
        .as_str()
        .expect("securityWarning on params._meta card");
    assert!(
        !warning_text.contains('\u{202e}') && !warning_text.contains('\x1b'),
        "control and bidi characters must be stripped: {warning_text:?}"
    );
    assert!(
        !warning_text.contains(secret_token),
        "secret token must be redacted: {warning_text:?}"
    );
    assert!(
        warning_text.contains("REDACTED"),
        "secret warning must be redacted: {warning_text:?}"
    );

    let (st_global, global_list) = send_json(
        fx.port,
        "GET",
        "/api/tool-approvals?status=pending",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_global, StatusCode::OK, "{global_list}");
    assert_eq!(
        global_list["approvals"]
            .as_array()
            .and_then(|arr| arr
                .iter()
                .find(|a| a["approvalId"] == card_params["approvalId"]))
            .and_then(|a| a["securityWarning"].as_str()),
        Some(warning_text),
    );

    let (st_ok, decide_ok) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_full}/tool-approvals/{}/decision",
            card_params["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "approve",
            "actionHash": card_params["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{decide_ok}");
    assert_eq!(decide_ok["approval"]["securityWarning"], warning_text);

    let card_tool = fx.wait_pending_approval(&sid_full, "WarnToolBash").await;
    assert_eq!(card_tool["securityWarning"], "Suspicious shell escalation");
    let (st_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_full}/tool-approvals/{}/decision",
            card_tool["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": card_tool["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK);

    let card_opt = fx.wait_pending_approval(&sid_full, "WarnOptionEdit").await;
    assert_eq!(card_opt["securityWarning"], "Option-level warning");
    let (st_opt_ok, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_full}/tool-approvals/{}/decision",
            card_opt["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "approve",
            "actionHash": card_opt["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_opt_ok, StatusCode::OK);

    for (title, expected_warning) in [
        ("WarnBlankMsgEdit", "Text fallback warning"),
        ("WarnOscStEdit", "Dangerous shell command"),
        ("WarnOscUnterminatedEdit", "Dangerous unterminated warning"),
        (
            "WarnOscEmptyFallbackEdit",
            "Security warning reported by provider",
        ),
        ("WarnCsiEdit", "123456"),
    ] {
        let card = fx.wait_pending_approval(&sid_full, title).await;
        assert_eq!(
            card["securityWarning"], expected_warning,
            "unexpected warning for {title}"
        );
        let (st, _) = send_json(
            fx.port,
            "POST",
            &format!(
                "/api/sessions/{sid_full}/tool-approvals/{}/decision",
                card["approvalId"].as_str().unwrap()
            ),
            None,
            Some(TEST_TOKEN),
            Some(&json!({
                "decision": "deny",
                "actionHash": card["actionHash"].as_str().unwrap()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{title}");
    }

    let card_long = fx
        .wait_pending_approval(&sid_full, "WarnLongSecretEdit")
        .await;
    let long_warn_text = card_long["securityWarning"]
        .as_str()
        .expect("long securityWarning");
    assert!(long_warn_text.chars().count() <= 1_024, "{long_warn_text}");
    assert!(
        !long_warn_text.contains("ghp_"),
        "secret straddling 1024-char boundary must be masked before truncation: {long_warn_text}"
    );
    assert!(
        long_warn_text.contains("REDACTED"),
        "secret straddling 1024-char boundary must show redaction marker: {long_warn_text}"
    );
    let (st_long_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_full}/tool-approvals/{}/decision",
            card_long["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": card_long["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_long_deny, StatusCode::OK);

    for title in [
        "WarnSplitKnownSecretEdit",
        "WarnAnsiSplitEdit",
        "WarnBidiSplitEdit",
    ] {
        let card = fx.wait_pending_approval(&sid_full, title).await;
        let warning = card["securityWarning"]
            .as_str()
            .expect("split secret warning");
        assert!(
            !warning.contains("violet")
                && !warning.contains("lantern")
                && warning.contains("REDACTED"),
            "{title}: split secret must be masked before whitespace normalization"
        );
        assert_eq!(
            decide_card(&fx, &sid_full, &card, "deny").await.0,
            StatusCode::OK
        );
    }

    let card_flood = fx
        .wait_pending_approval(&sid_full, "WarnOscFloodEdit")
        .await;
    assert_eq!(
        card_flood["securityWarning"],
        af_desk_server::tool_approvals::DEFAULT_SECURITY_WARNING_FALLBACK
    );
    let (st_flood_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_full}/tool-approvals/{}/decision",
            card_flood["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": card_flood["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_flood_deny, StatusCode::OK);

    for (title, decision) in [
        ("EmptyStrWarnEdit", "approve"),
        ("BlankWarnEdit", "deny"),
        ("EmptyObjWarnEdit", "deny"),
        ("EmptyArrWarnEdit", "deny"),
        ("NumberWarnEdit", "deny"),
    ] {
        let card = fx.wait_pending_approval(&sid_full, title).await;
        assert_eq!(
            card["securityWarning"],
            af_desk_server::tool_approvals::DEFAULT_SECURITY_WARNING_FALLBACK,
            "empty/non-false warning key must expose default fallback for {title}"
        );
        assert_eq!(
            decide_card(&fx, &sid_full, &card, decision).await.0,
            StatusCode::OK,
            "{title}"
        );
    }

    let snap_full = fx.wait_turn_done(&sid_full).await;
    assert_eq!(snap_full["turns"][0]["status"], "completed", "{snap_full}");
    assert!(!blank_msg_marker.exists());
    assert!(!osc_st_marker.exists());
    assert!(!osc_unterm_marker.exists());
    assert!(!osc_empty_marker.exists());
    assert!(!long_secret_marker.exists());
    assert!(!split_secret_marker.exists());
    assert!(!osc_flood_marker.exists());
    assert!(
        normal_marker.exists(),
        "normal full-mode request must auto-allow"
    );
    assert!(
        params_warn_marker.exists(),
        "approved params warning must execute"
    );
    assert!(
        !tool_warn_marker.exists(),
        "denied toolCall warning must block"
    );
    assert!(
        opt_warn_marker.exists(),
        "approved option warning must execute"
    );
    assert!(
        empty_str_warn_marker.exists(),
        "approved empty-string warning must execute via allow_once"
    );
    assert!(
        !blank_warn_marker.exists(),
        "denied whitespace-only warning must block"
    );
    assert!(
        !empty_obj_warn_marker.exists(),
        "denied empty-object warning must block"
    );
    assert!(
        !empty_arr_warn_marker.exists(),
        "denied empty-array warning must block"
    );
    assert!(
        !number_warn_marker.exists(),
        "denied numeric warning must block"
    );
    assert!(
        null_warn_marker.exists(),
        "null warning must still auto-allow"
    );
    assert!(
        false_warn_marker.exists(),
        "false warning must still auto-allow"
    );
    assert!(
        snap_full["items"].as_array().unwrap().iter().any(|row| {
            row["item"]["text"].as_str().is_some_and(|text| {
                text.contains("tc-empty-str-warn-5a:allow_once")
                    && text.contains("tc-blank-warn-5:opt-reject-once")
                    && text.contains("tc-empty-obj-warn-5b:opt-reject-once")
                    && text.contains("tc-empty-arr-warn-5c:opt-reject-once")
                    && text.contains("tc-number-warn-5d:opt-reject-once")
                    && text.contains("tc-null-warn-5e:allow_once")
                    && text.contains("tc-false-warn-5f:allow_once")
            })
        }),
        "{snap_full}"
    );

    let (st_all, all_approvals) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid_full}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_all, StatusCode::OK, "{all_approvals}");
    let tool_names: Vec<&str> = all_approvals["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["toolName"].as_str())
        .collect();
    assert!(!tool_names.contains(&"NormalEdit"), "{tool_names:?}");
    assert!(!tool_names.contains(&"NullWarnEdit"), "{tool_names:?}");
    assert!(!tool_names.contains(&"FalseWarnEdit"), "{tool_names:?}");
    for expected_card in [
        "EmptyStrWarnEdit",
        "BlankWarnEdit",
        "EmptyObjWarnEdit",
        "EmptyArrWarnEdit",
        "NumberWarnEdit",
    ] {
        assert!(tool_names.contains(&expected_card), "{tool_names:?}");
    }

    let events = fetch_ws_events(fx.port, 0).await;
    assert!(
        events.iter().any(|ev| {
            ev["type"] == "session.tool_approval.requested"
                && ev["payload"]["approvalId"] == card_params["approvalId"]
                && ev["payload"]["securityWarning"] == warning_text
        }),
        "requested event must carry sanitized securityWarning"
    );
    assert!(
        events.iter().any(|ev| {
            ev["type"] == "session.tool_approval.resolved"
                && ev["payload"]["approvalId"] == card_tool["approvalId"]
                && ev["payload"]["securityWarning"] == "Suspicious shell escalation"
        }),
        "resolved event must carry securityWarning"
    );
    let db_check = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let db_events = db_check
        .list_events_in_range(0, db_check.head_seq().expect("head"), 200)
        .expect("list db events");
    assert!(
        db_events.iter().any(|ev| {
            ev.event_type == "session.needs_input"
                && ev.payload["approvalId"] == card_opt["approvalId"]
                && ev.payload["securityWarning"] == "Option-level warning"
        }),
        "needs_input DB event must carry securityWarning"
    );
    drop(db_check);

    let auto_edit_normal_marker = fx.workspace.join("auto_edit_normal.marker");
    let auto_edit_warn_marker = fx.workspace.join("auto_edit_warn.marker");
    let fake_auto = stage.join("bin/agy-auto");
    write_fake_agy_acp_script(
        &fake_auto,
        &json!([
            {
                "tool_call_id": "tc-ae-normal",
                "title": "AutoNormalEdit",
                "kind": "edit",
                "input": { "file_path": auto_edit_normal_marker.to_str().unwrap() },
                "marker_file": auto_edit_normal_marker.to_str().unwrap(),
            },
            {
                "tool_call_id": "tc-standard",
                "title": "StandardEdit",
                "kind": "edit",
                "input": {"title":"Check ~/.ssh/id_rsa"},
                "params_meta": {"agy.security.warning": "standard warning"}
            },
            {
                "tool_call_id": "tc-desk",
                "title": "Desk request",
                "kind": "other",
                "input": {"title":"Check ~/.ssh/id_rsa"},
                "tool_call_meta": {"is_mcp_tool_call":true,"mcp":{"server":"afdesk_secret","tool":"request_secret"}},
                "params_meta": {"agy.security.warning": "desk warning"}
            },
            {
                "tool_call_id": "tc-shared-approve",
                "title": "SharedApprove",
                "kind": "execute",
                "input": {"command":"echo shared"},
                "params_meta": {"agy.security.warning": "shared approval"},
                "options": [{"optionId":"x","kind":"allow_once"},{"optionId":"x","kind":"reject_once"}]
            },
            {
                "tool_call_id": "tc-shared-deny",
                "title": "SharedDeny",
                "kind": "execute",
                "input": {"command":"echo shared"},
                "params_meta": {"agy.security.warning": "shared denial"},
                "options": [{"optionId":"x","kind":"allow_once"},{"optionId":"x","kind":"reject_once"}]
            },
            {
                "tool_call_id": "tc-ae-warn",
                "title": "AutoWarnEdit",
                "kind": "edit",
                "input": { "file_path": auto_edit_warn_marker.to_str().unwrap() },
                "marker_file": auto_edit_warn_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "Auto-edit escalation warning"
                },
            },
        ]),
    );
    fx.server.set_test_provider_bin(Some(fake_auto));
    let sid_auto = fx.create_session("agy", "auto", None).await;
    fx.send_message(&sid_auto, "run auto-edit checks").await;
    for (title, warning, decision) in [
        ("request_secret", "desk warning", "deny"),
        ("SharedApprove", "shared approval", "approve"),
        ("SharedDeny", "shared denial", "deny"),
    ] {
        let card = fx.wait_pending_approval(&sid_auto, title).await;
        assert_eq!(card["securityWarning"], warning);
        assert_eq!(
            decide_card(&fx, &sid_auto, &card, decision).await.0,
            StatusCode::OK
        );
    }
    let card_auto = fx.wait_pending_approval(&sid_auto, "AutoWarnEdit").await;
    assert_eq!(card_auto["securityWarning"], "Auto-edit escalation warning");
    let (st_auto_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_auto}/tool-approvals/{}/decision",
            card_auto["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": card_auto["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_auto_deny, StatusCode::OK);
    let snap_auto = fx.wait_turn_done(&sid_auto).await;
    assert_eq!(snap_auto["turns"][0]["status"], "completed", "{snap_auto}");
    assert!(snap_auto["items"].as_array().unwrap().iter().any(|row| {
        row["item"]["text"] == "tc-ae-normal:allow_once,tc-standard:opt-reject-once,tc-desk:opt-reject-once,tc-shared-approve:cancelled,tc-shared-deny:cancelled,tc-ae-warn:opt-reject-once"
    }), "{snap_auto}");
    assert!(
        auto_edit_normal_marker.exists(),
        "normal auto-edit must auto-allow"
    );
    assert!(
        !auto_edit_warn_marker.exists(),
        "warned auto-edit must block when denied"
    );

    let persisted_root = fx.root.clone();
    let persisted_data_dir = fx.data_dir.clone();
    let restarted_lock_dir = stage.join("restarted-lock");
    fs::create_dir_all(&restarted_lock_dir).expect("mkdir restarted lock");
    fx.server.shutdown().await;

    let restarted = spawn_server_without_af_projector(
        Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-g1-test".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: "inst-g1-agy-sec-warn-restart".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: restarted_lock_dir,
            data_dir: Some(persisted_data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        },
        None,
    )
    .await
    .expect("respawn server");
    let (st_after, after_list) = send_json(
        restarted.port(),
        "GET",
        &format!("/api/sessions/{sid_full}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_after, StatusCode::OK, "{after_list}");
    assert_eq!(
        after_list["approvals"]
            .as_array()
            .and_then(|arr| arr
                .iter()
                .find(|a| a["approvalId"] == card_tool["approvalId"]))
            .and_then(|a| a["securityWarning"].as_str()),
        Some("Suspicious shell escalation"),
    );
    restarted.shutdown().await;

    let scrub_db_path = persisted_data_dir.join("agentflow.db");
    let raw_scrub_secret = "sk-ant-api03-OfflineScrubSecret9876543210abcdef";
    {
        let conn = af_desk_db::rusqlite::Connection::open(&scrub_db_path).expect("open scrub db");
        conn.execute(
            "UPDATE session_tool_approvals SET security_warning = ?1 WHERE approval_id = ?2",
            af_desk_db::rusqlite::params![
                format!("leaked {raw_scrub_secret}"),
                card_tool["approvalId"].as_str().unwrap()
            ],
        )
        .expect("seed dirty security_warning");
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (?1, 'session.tool_approval.requested', ?2, '2027-01-02T00:00:00Z')",
            af_desk_db::rusqlite::params![
                &sid_full,
                json!({
                    "approvalId": "scrub-ev-1",
                    "toolName": "Read",
                    "securityWarning": format!("event leaked {raw_scrub_secret}")
                })
                .to_string()
            ],
        )
        .expect("seed dirty securityWarning event");
    }
    let scrub_lock_home = stage.join("scrub-lock");
    fs::create_dir_all(&scrub_lock_home).expect("mkdir scrub lock");
    let scrub_report = af_desk_server::scrub_approval_secrets::execute_scrub(
        &af_desk_server::scrub_approval_secrets::ScrubOptions {
            mode: af_desk_server::scrub_approval_secrets::ScrubMode::Apply {
                backup_path: Some(stage.join("scrub.bak")),
                lock_home: Some(scrub_lock_home),
            },
            db_path: scrub_db_path.clone(),
            json: false,
        },
    )
    .expect("scrub apply");
    assert!(scrub_report.approvals_changed >= 1, "{scrub_report:?}");
    assert!(scrub_report.events_changed >= 1, "{scrub_report:?}");
    {
        let conn = af_desk_db::rusqlite::Connection::open(&scrub_db_path).expect("reopen scrub db");
        let scrubbed_col: String = conn
            .query_row(
                "SELECT security_warning FROM session_tool_approvals WHERE approval_id = ?1",
                [card_tool["approvalId"].as_str().unwrap()],
                |r| r.get(0),
            )
            .expect("read scrubbed warning");
        assert!(
            !scrubbed_col.contains(raw_scrub_secret) && scrubbed_col.contains("REDACTED"),
            "{scrubbed_col}"
        );
        let scrubbed_ev: String = conn
            .query_row(
                "SELECT payload FROM events WHERE type = 'session.tool_approval.requested' AND payload LIKE '%scrub-ev-1%'",
                [],
                |r| r.get(0),
            )
            .expect("read scrubbed event");
        assert!(
            !scrubbed_ev.contains(raw_scrub_secret) && scrubbed_ev.contains("REDACTED"),
            "{scrubbed_ev}"
        );
    }

    let _ = fs::remove_dir_all(&persisted_root);
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test]
async fn agy_security_warning_rejects_immediately_in_unattended_and_non_interactive_policies() {
    let warned_params = json!({
        "sessionId": "s-unattended",
        "_meta": { "agy.security.warning": "Unattended escalation" },
        "toolCall": { "toolCallId": "tc-1", "kind": "edit" },
        "options": [
            { "optionId": "allow-once", "kind": "allow_once" },
            { "optionId": "allow-always", "kind": "allow_always" },
            { "optionId": "reject-once", "kind": "reject_once" }
        ]
    });
    let normal_params = json!({
        "sessionId": "s-unattended",
        "toolCall": { "toolCallId": "tc-2", "kind": "edit" },
        "options": [
            { "optionId": "allow-once", "kind": "allow_once" },
            { "optionId": "allow-always", "kind": "allow_always" },
            { "optionId": "reject-once", "kind": "reject_once" }
        ]
    });
    for (profile, policy, kind) in [
        (
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::FullBypass,
            "edit",
        ),
        (
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            "edit",
        ),
        (
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::BotWorkspaceWrite,
            "edit",
        ),
        (
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::ReadOnly,
            "edit",
        ),
        (
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::UnattendedReject,
            "edit",
        ),
        (
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            "edit",
        ),
        (
            ToolProfile::NoTools,
            TurnPermissionPolicy::UnattendedReject,
            "execute",
        ),
    ] {
        let mut p = warned_params.clone();
        p["toolCall"]["kind"] = json!(kind);
        let warned_outcome = permission_outcome_for_policy(profile, policy, &p);
        assert_eq!(
            warned_outcome["optionId"], "reject-once",
            "{profile:?}/{policy:?}/{kind} must reject security_warning"
        );
    }
    for empty_warning in [
        json!(""),
        json!("   "),
        json!({}),
        json!([]),
        json!(0),
        json!(true),
        json!([null, false]),
        json!({ "reason": "" }),
    ] {
        let mut p = warned_params.clone();
        p["_meta"] = json!({ "agy.security.warning": empty_warning });
        for policy in [
            TurnPermissionPolicy::FullBypass,
            TurnPermissionPolicy::WorkspaceAutoEdit,
        ] {
            assert_eq!(
                permission_outcome_for_policy(ToolProfile::WriteWorker, policy, &p)["optionId"],
                "reject-once",
                "{policy:?} must reject empty/non-false warning {empty_warning}"
            );
        }
        let mut opt_p = normal_params.clone();
        opt_p["options"][1]["_meta"] = json!({ "agy.security.warning": empty_warning });
        assert_eq!(
            permission_outcome_for_policy(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                &opt_p
            )["optionId"],
            "reject-once",
            "allow_always option with empty/non-false warning {empty_warning} must reject"
        );
    }
    for ignored_warning in [Value::Null, json!(false)] {
        let mut p = warned_params.clone();
        p["_meta"] = json!({ "agy.security.warning": ignored_warning });
        for policy in [
            TurnPermissionPolicy::FullBypass,
            TurnPermissionPolicy::WorkspaceAutoEdit,
        ] {
            assert_eq!(
                permission_outcome_for_policy(ToolProfile::WriteWorker, policy, &p)["optionId"],
                "allow-once",
                "{policy:?} must ignore {ignored_warning}"
            );
        }
    }
    assert_eq!(
        permission_outcome_for_policy(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::FullBypass,
            &normal_params
        )["optionId"],
        "allow-once"
    );
    assert_eq!(
        permission_outcome_for_policy(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            &normal_params
        )["optionId"],
        "allow-once"
    );

    let stage = temp_dir("agy-sec-warn-unattended");
    let ro_edit_marker = stage.join("ro_edit_warn.marker");
    let ro_exec_marker = stage.join("ro_exec_warn.marker");
    let ro_read_marker = stage.join("ro_read_warn.marker");
    let unattended_marker = stage.join("unattended_warn.marker");
    let attended_auto_marker = stage.join("attended_auto_warn.marker");
    let fake_ro_agy = stage.join("bin/agy-ro");
    let fx = ApprovalFixture::start("agy-sec-warn-unattended", fake_ro_agy.clone(), None).await;
    let ro_ws_file = fx.workspace.join("note.txt");
    fs::write(&ro_ws_file, "ok").expect("write workspace note");
    write_fake_agy_acp_script(
        &fake_ro_agy,
        &json!([
            {
                "tool_call_id": "tc-ro-edit",
                "title": "ReadOnlyWarnEdit",
                "options": [
                    {"optionId": "r", "kind": "reject_once"},
                    {"optionId": "r", "kind": "allow_always"}
                ],
                "kind": "edit",
                "input": { "file_path": ro_edit_marker.to_str().unwrap() },
                "marker_file": ro_edit_marker.to_str().unwrap(),
                "params_meta": { "agy.security.warning": "ReadOnly edit warning" },
            },
            {
                "tool_call_id": "tc-ro-exec",
                "title": "ReadOnlyWarnBash",
                "kind": "execute",
                "input": { "command": "echo nope" },
                "marker_file": ro_exec_marker.to_str().unwrap(),
                "params_meta": { "agy.security.warning": "ReadOnly exec warning" },
            },
            {
                "tool_call_id": "tc-ro-read",
                "title": "ReadOnlyWarnRead",
                "kind": "read",
                "input": { "file_path": ro_ws_file.to_str().unwrap() },
                "marker_file": ro_read_marker.to_str().unwrap(),
                "params_meta": { "agy.security.warning": "ReadOnly read warning" },
            },
        ]),
    );
    enable_read_only_sandbox(&fx).await;
    let sid_ro = fx.create_session("agy", "read_only", None).await;
    fx.send_message(&sid_ro, "run readonly warning check").await;
    let ro_read_card = fx.wait_pending_approval(&sid_ro, "ReadOnlyWarnRead").await;
    assert_eq!(ro_read_card["securityWarning"], "ReadOnly read warning");
    let (st_ro_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_ro}/tool-approvals/{}/decision",
            ro_read_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": ro_read_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_ro_deny, StatusCode::OK);
    let snap_ro = fx.wait_turn_done(&sid_ro).await;
    assert_eq!(snap_ro["turns"][0]["status"], "completed", "{snap_ro}");
    assert!(
        snap_ro["items"].as_array().unwrap().iter().any(|row| {
            row["item"]["text"]
                == "tc-ro-edit:cancelled,tc-ro-exec:opt-reject-once,tc-ro-read:opt-reject-once"
        }),
        "{snap_ro}"
    );
    assert!(
        !ro_edit_marker.exists(),
        "ReadOnly edit must reject before card"
    );
    assert!(
        !ro_exec_marker.exists(),
        "ReadOnly exec must reject before card"
    );
    assert!(!ro_read_marker.exists(), "denied ReadOnly read must block");
    let (st_ro_list, ro_listed) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid_ro}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_ro_list, StatusCode::OK, "{ro_listed}");
    let ro_titles: Vec<&str> = ro_listed["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["toolName"].as_str())
        .collect();
    assert_eq!(ro_titles, vec!["ReadOnlyWarnRead"], "{ro_titles:?}");

    let fake_turn_agy = stage.join("bin/agy-turn");
    write_fake_agy_acp_script(
        &fake_turn_agy,
        &json!([
            {
                "tool_call_id": "tc-turn-warn",
                "title": "TurnWarnEdit",
                "kind": "edit",
                "input": { "file_path": unattended_marker.to_str().unwrap() },
                "marker_file": unattended_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "Turn provenance warning"
                },
            },
        ]),
    );
    fx.server.set_test_provider_bin(Some(fake_turn_agy));
    let sid_human_full = fx.create_session("agy", "full", None).await;
    fx.send_message(&sid_human_full, "hold attended turn 1")
        .await;
    let held_card = fx
        .wait_pending_approval(&sid_human_full, "TurnWarnEdit")
        .await;
    assert_eq!(held_card["securityWarning"], "Turn provenance warning");
    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let queued = db
        .append_session_turn_message(
            &sid_human_full,
            "messages",
            &json!({ "text": "unattended turn 2" }),
            af_desk_db::write_sessions::TurnOrigin::Host,
        )
        .expect("enqueue unattended turn");
    let queued_tid = queued["turnId"].as_str().expect("queued turnId");
    af_desk_server::policy_shadow::park_queued_turn_provenance_db(
        &db,
        &sid_human_full,
        queued_tid,
        af_desk_server::policy_shadow::TurnProvenance::for_actor("bot:helper"),
    )
    .expect("park unattended provenance");
    drop(db);
    let (st_deny_t1, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_human_full}/tool-approvals/{}/decision",
            held_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": held_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_deny_t1, StatusCode::OK);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, snap) = send_json(
            fx.port,
            "GET",
            &format!("/api/sessions/{sid_human_full}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        let turns = snap["turns"].as_array().unwrap();
        if turns.len() >= 2
            && turns.iter().all(|t| {
                matches!(
                    t["status"].as_str(),
                    Some("completed" | "failed" | "cancelled" | "interrupted")
                )
            })
        {
            assert_eq!(turns[1]["status"], "completed", "{snap}");
            assert!(
                snap["items"].as_array().unwrap().iter().any(|row| {
                    row["turnId"] == turns[1]["id"]
                        && row["item"]["text"] == "tc-turn-warn:opt-reject-once"
                }),
                "{snap}"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "unattended turn 2 did not finish without card: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(
        !unattended_marker.exists(),
        "unattended turn on FullBypass session must reject security warning"
    );
    let (st_hf_list, hf_listed) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid_human_full}/tool-approvals?status=all"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_hf_list, StatusCode::OK, "{hf_listed}");
    assert_eq!(
        hf_listed["approvals"].as_array().unwrap().len(),
        1,
        "only attended turn 1 should open a card: {hf_listed}"
    );

    let fake_auto_owner = stage.join("bin/agy-auto-owner");
    write_fake_agy_acp_script(
        &fake_auto_owner,
        &json!([
            {
                "tool_call_id": "tc-auto-owner-warn",
                "title": "OwnerOnAutoWarnEdit",
                "kind": "edit",
                "input": { "file_path": attended_auto_marker.to_str().unwrap() },
                "marker_file": attended_auto_marker.to_str().unwrap(),
                "params_meta": {
                    "agy.security.warning": "Owner attended automation session"
                },
            },
        ]),
    );
    fx.server.set_test_provider_bin(Some(fake_auto_owner));
    let (st_created, created) = send_json(
        fx.port,
        "POST",
        "/api/sessions",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "provider": "agy",
            "role": "worker",
            "autonomy": "full",
            "cwd": fx.workspace.to_str().unwrap(),
            "title": "Automation agy",
            "startedBy": { "kind": "automation" },
        })),
    )
    .await;
    assert_eq!(st_created, StatusCode::CREATED, "{created}");
    let sid_auto_owner = created["sessionId"].as_str().unwrap().to_string();
    fx.send_message(&sid_auto_owner, "owner message on automation session")
        .await;
    let owner_card = fx
        .wait_pending_approval(&sid_auto_owner, "OwnerOnAutoWarnEdit")
        .await;
    assert_eq!(
        owner_card["securityWarning"],
        "Owner attended automation session"
    );
    let (st_owner_deny, _) = send_json(
        fx.port,
        "POST",
        &format!(
            "/api/sessions/{sid_auto_owner}/tool-approvals/{}/decision",
            owner_card["approvalId"].as_str().unwrap()
        ),
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": owner_card["actionHash"].as_str().unwrap()
        })),
    )
    .await;
    assert_eq!(st_owner_deny, StatusCode::OK);
    let snap_ao = fx.wait_turn_done(&sid_auto_owner).await;
    assert_eq!(snap_ao["turns"][0]["status"], "completed", "{snap_ao}");
    assert!(!attended_auto_marker.exists());

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

async fn check_plan_tools(
    fx: &ApprovalFixture,
    sid: &str,
    ingress_port: u16,
    mobile_std: &str,
    mobile_ro: &str,
) {
    use std::sync::Arc;

    use af_desk_db::test_support::migrations_dir;
    use af_desk_db::{
        CreateSessionToolApprovalInput, ToolApprovalRiskLevel, compute_tool_action_hash,
    };
    use af_desk_server::tool_approvals::{
        LiveToolApprovalInput, ToolApprovalBroker, ToolApprovalOrigin, ToolApprovalVerdict,
        TurnToolApprovalContext,
    };

    let db =
        DeskDb::open(&fx.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let live_db =
        DeskDb::open(&fx.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let now = chrono::Utc::now();
    let created_at = now.to_rfc3339();
    let expires_at = (now + chrono::Duration::minutes(10)).to_rfc3339();

    for (idx, bad_input) in [
        json!({"plan":"{\u{00A0}}"}),
        json!({"raw_input":"{\u{2003}\u{3000}}"}),
        json!({}),
        json!({ "plan": "   \n\t  " }),
        json!({ "plan": "```json\n{}\n```" }),
        json!({ "title": "no plan key" }),
        json!({ "plan": "[{},[]]" }),
        json!({ "plan": "[null]" }),
        json!({ "plan": "[\"\"]" }),
        json!({ "plan": "\u{2060}" }),
        json!({ "plan": "\u{FEFF}{}" }),
        json!("{\"title\":\"Exit\"}"),
        json!("{\"allowedPrompts\":[]}"),
        json!({ "rawInput": "{}" }),
        json!({ "rawInput": "\u{FEFF}{}" }),
        json!({ "plan": "{\u{2060}}" }),
        json!({ "plan": "[{\u{2060}},[\u{200B}]]" }),
        json!({ "plan": "\u{FEFF}{\u{2060}}" }),
    ]
    .iter()
    .enumerate()
    {
        let req_id = format!("req-create-empty-{idx}");
        let hash =
            compute_tool_action_hash(sid, "t-plan", "claude", &req_id, "ExitPlanMode", bad_input);
        let err = db
            .create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
                security_warning: None,
                approval_id: &format!("tapp-create-empty-{idx}"),
                session_id: sid,
                turn_id: "t-plan",
                provider: "claude",
                request_id: &req_id,
                tool_name: "ExitPlanMode",
                tool_input: bad_input,
                risk_level: ToolApprovalRiskLevel::High,
                action_hash: &hash,
                created_at: &created_at,
                expires_at: &expires_at,
            })
            .expect_err("empty plan create must fail");
        assert!(
            matches!(
                err,
                af_desk_db::DbError::InvalidInput {
                    code: "empty_plan_approval",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
    }

    let live_ctx = TurnToolApprovalContext {
        attempt: Arc::default(),
        broker: Arc::new(ToolApprovalBroker::new()),
        db: Arc::new(live_db),
        realtime: Arc::new(af_desk_server::event_hub::Batch4State::default()),
        session_id: sid.to_string(),
        turn_id: "t-live-plan".to_string(),
        provider: "claude".to_string(),
        public_project_id: None,
        cwd: Some(fx.workspace.clone()),
        execution_cwd: None,
        shell_sandboxed: true,
        redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
    };
    let live_verdict_tool = live_ctx
        .request_approval_while_cli_waits(
            LiveToolApprovalInput {
                origin: ToolApprovalOrigin::Standard,
                security_warning: None,
                request_id: "req-live-empty-1",
                tool_name: "ExitPlanMode",
                acp_kind: None,
                tool_input: &json!({}),
            },
            None,
            None,
        )
        .await;
    assert!(
        matches!(live_verdict_tool, ToolApprovalVerdict::Deny { .. }),
        "live empty ExitPlanMode must deny: {live_verdict_tool:?}"
    );
    let live_verdict_kind = live_ctx
        .request_approval_while_cli_waits(
            LiveToolApprovalInput {
                origin: ToolApprovalOrigin::Standard,
                security_warning: Some("Review this tool"),
                request_id: "req-live-empty-2",
                tool_name: "generic_exit",
                acp_kind: Some("plan"),
                tool_input: &json!({ "plan": "   " }),
            },
            None,
            None,
        )
        .await;
    assert!(
        matches!(live_verdict_kind, ToolApprovalVerdict::Deny { .. }),
        "live empty plan kind must deny: {live_verdict_kind:?}"
    );

    let raw_valid = json!({ "rawInput": "1. 파일 \u{202E}구조 정리" });
    let raw_valid_hash = compute_tool_action_hash(
        sid,
        "t-plan",
        "claude",
        "req-create-raw-valid",
        "ExitPlanMode",
        &raw_valid,
    );
    let (raw_valid_rec, _) = db
        .create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
            security_warning: None,
            approval_id: "tapp-create-raw-valid",
            session_id: sid,
            turn_id: "t-plan",
            provider: "claude",
            request_id: "req-create-raw-valid",
            tool_name: "ExitPlanMode",
            tool_input: &raw_valid,
            risk_level: ToolApprovalRiskLevel::High,
            action_hash: &raw_valid_hash,
            created_at: &created_at,
            expires_at: &expires_at,
        })
        .expect("valid ACP rawInput string plan must succeed");
    assert_eq!(raw_valid_rec.status, "pending");

    assert_eq!(raw_valid_rec.tool_input, raw_valid);
    for (call, expected) in [
        (
            json!({"name":"ExitPlanMode","title":"검토","rawInput":{}}),
            "reject-1",
        ),
        (
            json!({"_meta":{"mcp":{"tool":"ExitPlanMode"}},"name":"think","rawInput":{}}),
            "reject-1",
        ),
        (
            json!({"_meta":{"mcp":{"tool":"think"}},"name":"ExitPlanMode","rawInput":{}}),
            "reject-1",
        ),
        (
            json!({"name":"ExitPlanMode","title":"검토","rawInput":"1. 검증 실행"}),
            "allow-1",
        ),
        (
            json!({"name":"think","rawInput":{"thought":"checking"}}),
            "allow-1",
        ),
    ] {
        let mut tool_call = call;
        tool_call["toolCallId"] = json!("thinking");
        tool_call["kind"] = json!("think");
        let params = json!({
            "toolCall": tool_call,
            "options": [
                { "optionId": "allow-1", "kind": "allow_once" },
                { "optionId": "reject-1", "kind": "reject_once" }
            ]
        });
        let outcome = af_desk_server::agy_acp::permission_outcome_for_policy_with_context(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &params,
            Some(&fx.workspace),
            &[],
            false,
            false,
        );
        assert_eq!(outcome["optionId"], expected, "{params}: {outcome}");
    }

    let seed_row = |aid: &str, req_id: &str, risk: ToolApprovalRiskLevel, input: &Value| {
        let hash = compute_tool_action_hash(sid, "t-plan", "claude", req_id, "ExitPlanMode", input);
        db.create_session_tool_approval(&CreateSessionToolApprovalInput {
            security_warning: None,
            approval_id: aid,
            session_id: sid,
            turn_id: "t-plan",
            provider: "claude",
            request_id: req_id,
            tool_name: "ExitPlanMode",
            tool_input: input,
            risk_level: risk,
            action_hash: &hash,
            created_at: &created_at,
            expires_at: &expires_at,
        })
        .expect("seed pending row");
        hash
    };

    let hash_empty_high = seed_row(
        "tapp-plan-empty-high",
        "req-plan-empty-high",
        ToolApprovalRiskLevel::High,
        &json!({}),
    );
    let hash_empty_ws_low = seed_row(
        "tapp-plan-empty-ws-low",
        "req-plan-empty-ws-low",
        ToolApprovalRiskLevel::Low,
        &json!({ "plan": "  \n\t  " }),
    );
    let hash_valid = seed_row(
        "tapp-plan-valid",
        "req-plan-valid",
        ToolApprovalRiskLevel::High,
        &json!({ "plan": "1. Fix guard\n2. Run E2E" }),
    );

    for (path, hash) in [
        (
            format!("/api/sessions/{sid}/tool-approvals/tapp-plan-empty-high/decision"),
            &hash_empty_high,
        ),
        (
            "/api/tool-approvals/tapp-plan-empty-high/decision".to_string(),
            &hash_empty_high,
        ),
        (
            format!("/api/sessions/{sid}/tool-approvals/tapp-plan-empty-ws-low/decision"),
            &hash_empty_ws_low,
        ),
    ] {
        let (st, body) = send_json(
            fx.port,
            "POST",
            &path,
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "decision": "approve", "actionHash": hash })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{path}: {body}");
        assert_eq!(body["error"]["code"], "empty_plan_approval", "{body}");
    }

    let (st_std, body_std) = send_json(
        ingress_port,
        "POST",
        "/api/tool-approvals/tapp-plan-empty-ws-low/decision",
        Some(TS_HOST),
        Some(mobile_std),
        Some(&json!({ "decision": "approve", "actionHash": hash_empty_ws_low })),
    )
    .await;
    assert_eq!(st_std, StatusCode::BAD_REQUEST, "{body_std}");
    assert_eq!(
        body_std["error"]["code"], "empty_plan_approval",
        "{body_std}"
    );

    let (st_ro, body_ro) = send_json(
        ingress_port,
        "POST",
        "/api/tool-approvals/tapp-plan-empty-ws-low/decision",
        Some(TS_HOST),
        Some(mobile_ro),
        Some(&json!({ "decision": "approve", "actionHash": hash_empty_ws_low })),
    )
    .await;
    assert_eq!(st_ro, StatusCode::FORBIDDEN, "{body_ro}");
    assert_eq!(body_ro["error"]["code"], "forbidden", "{body_ro}");

    let pending_high = db
        .get_session_tool_approval("tapp-plan-empty-high")
        .unwrap()
        .unwrap();
    assert_eq!(pending_high.status, "pending");
    assert_eq!(pending_high.decision, None);

    let (st_deny, body_deny) = send_json(
        fx.port,
        "POST",
        "/api/tool-approvals/tapp-plan-empty-high/decision",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "decision": "deny",
            "actionHash": hash_empty_high,
            "reason": "empty plan",
        })),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK, "{body_deny}");
    assert_eq!(body_deny["approval"]["status"], "denied");
    assert_eq!(body_deny["approval"]["decision"], "deny");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE session_tool_approvals SET status = 'approved', decision = 'approve' \
             WHERE approval_id = 'tapp-plan-empty-ws-low'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let consumed_empty = db
        .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
            approval_id: "tapp-plan-empty-ws-low",
            session_id: sid,
            turn_id: "t-plan",
            provider: "claude",
            request_id: "req-plan-empty-ws-low",
            action_hash: &hash_empty_ws_low,
            now_rfc3339: &created_at,
        })
        .unwrap();
    assert!(!consumed_empty);

    let (st_ok, body_ok) = send_json(
        fx.port,
        "POST",
        &format!("/api/sessions/{sid}/tool-approvals/tapp-plan-valid/decision"),
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "actionHash": hash_valid })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{body_ok}");
    assert_eq!(body_ok["approval"]["status"], "approved");
    assert_eq!(body_ok["approval"]["decision"], "approve");
    let consumed_valid = db
        .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
            approval_id: "tapp-plan-valid",
            session_id: sid,
            turn_id: "t-plan",
            provider: "claude",
            request_id: "req-plan-valid",
            action_hash: &hash_valid,
            now_rfc3339: &created_at,
        })
        .unwrap();
    assert!(consumed_valid);
}

async fn wait_for_telemetry_event(db: &DeskDb, session_id: &str, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'provider.model_telemetry'",
                    [session_id],
                    |r| r.get(0),
                )
                .map_err(af_desk_db::DbError::from)
            })
            .expect("query telemetry");
        if count > 0 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for provider.model_telemetry for {session_id}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn spawn_db_write_lock_holder(
    db_path: PathBuf,
    hold: Duration,
) -> (
    std::sync::mpsc::Receiver<()>,
    std::thread::JoinHandle<tokio::time::Instant>,
) {
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open locker conn");
        conn.busy_timeout(Duration::from_secs(5))
            .expect("locker busy_timeout");
        conn.execute_batch("BEGIN IMMEDIATE;")
            .expect("locker begin immediate");
        let _ = locked_tx.send(());
        std::thread::sleep(hold);
        let _ = conn.execute_batch("ROLLBACK;");
        tokio::time::Instant::now()
    });
    (locked_rx, handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_db_stop_past_cancel_timeout_leaves_zero_pending_approvals() {
    let stage = temp_dir("slow-db-stop-stage");
    let (fx, sid, cards) = start_parallel_acp_turn("slow-db-stop", &stage).await;
    let db = fx.server.state().db.clone().expect("db");
    let db_path = fx.data_dir.join("agentflow.db");

    let (locked_rx, locker) = spawn_db_write_lock_holder(db_path, Duration::from_millis(5_400));
    let locker_task = tokio::task::spawn_blocking(move || locker.join().expect("locker join"));
    locked_rx.recv().expect("lock acquired");

    tokio::time::sleep(Duration::from_millis(50)).await;
    let stop_started = tokio::time::Instant::now();
    let cancelled =
        af_desk_server::session_runner::stop_active_turn(&fx.server.batch3_state().session, &sid)
            .expect("active turn must be running");

    let settled_ok = cancelled.cli_settled().await;
    let settled_at = tokio::time::Instant::now();
    let stop_elapsed = settled_at.duration_since(stop_started);
    assert!(
        settled_ok,
        "cli_settled must complete after slow DB lock releases"
    );
    assert!(
        stop_elapsed >= Duration::from_millis(600),
        "stop must have outlasted 600ms cancel timeout during slow DB hold, got {stop_elapsed:?}"
    );

    let (st, pending_http) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid}/tool-approvals?status=pending"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pending_http}");
    assert_eq!(
        pending_http["approvals"].as_array().map(Vec::len),
        Some(0),
        "pending approvals must be 0 immediately after cli_settled: {pending_http}"
    );

    let now = chrono::Utc::now().to_rfc3339();
    let pending_db = db
        .list_session_tool_approvals(Some(&sid), Some("pending"), &now)
        .expect("list pending db");
    assert!(
        pending_db.is_empty(),
        "expected 0 pending approvals in db immediately after cli_settled, got {pending_db:?}"
    );

    let lock_released_at = locker_task.await.expect("locker task join");
    assert!(
        settled_at >= lock_released_at,
        "cli_settled must not complete before DB lock release: settled_at={settled_at:?}, lock_released_at={lock_released_at:?}"
    );

    wait_for_telemetry_event(&db, &sid, Duration::from_secs(12)).await;

    let all_db = db
        .list_session_tool_approvals(Some(&sid), None, &now)
        .expect("list all db");
    assert_eq!(all_db.len(), cards.len(), "{all_db:?}");
    for rec in &all_db {
        assert_eq!(rec.status, "expired", "{rec:?}");
        assert_eq!(rec.decision_reason.as_deref(), Some("turn_cancelled"));
    }
    let resolved_events: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'session.tool_approval.resolved'",
                [&sid],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count resolved events");
    assert_eq!(resolved_events as usize, cards.len());

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outer_runner_sweeps_pending_approval_on_non_cancel_error_and_blocks_late_create() {
    let stage = temp_dir("late-create-sweep-stage");
    let trigger_err = stage.join("send-error");
    let trigger_perm = stage.join("send-perm");
    let ready_for_lock = stage.join("ready-for-lock");
    let ask_sent_marker = stage.join("ask-401-sent");
    let fake_agy = stage.join("agy-late");
    let script = r#"#!/usr/bin/env python3
import json, os, sys, threading, time

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def ask(rid):
    send({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
        "sessionId": "agy-late",
        "toolCall": {"toolCallId": f"call-{rid}", "title": f"Edit {rid}", "kind": "edit", "rawInput": {"file_path": f"{rid}.txt"}},
        "options": [
            {"optionId": f"allow-{rid}", "kind": "allow_once"},
            {"optionId": f"reject-{rid}", "kind": "reject_once"},
        ],
    }})

def wait_and_fail(prompt_id, flag_path):
    while not os.path.exists(flag_path):
        time.sleep(0.02)
    send({"jsonrpc": "2.0", "id": prompt_id, "error": {"code": -32000, "message": "boom"}})

def wait_and_ask(flag_path, sent_marker):
    while not os.path.exists(flag_path):
        time.sleep(0.02)
    ask(401)
    with open(sent_marker, "w", encoding="utf-8") as f:
        f.write("sent")

for raw in sys.stdin:
    msg = json.loads(raw)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "sessionId": "agy-late",
            "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}]},
            "models": {
                "currentModelId": "claude-sonnet-5-5-high",
                "availableModels": [{"modelId": "claude-sonnet-5-5-high"}],
            },
            "configOptions": [],
        }})
    elif method == "session/prompt":
        prompt_text = json.dumps(msg["params"]["prompt"])
        if "late-create-race" in prompt_text:
            with open(__READY_FOR_LOCK__, "w", encoding="utf-8") as f:
                f.write("ready")
            threading.Thread(target=wait_and_ask, args=(__TRIGGER_PERM__, __ASK_SENT__), daemon=True).start()
        else:
            ask(301)
            threading.Thread(target=wait_and_fail, args=(rid, __TRIGGER_ERR__), daemon=True).start()
    elif method is not None and rid is not None:
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
"#
    .replace(
        "__TRIGGER_ERR__",
        &serde_json::to_string(&trigger_err.display().to_string()).unwrap(),
    )
    .replace(
        "__TRIGGER_PERM__",
        &serde_json::to_string(&trigger_perm.display().to_string()).unwrap(),
    )
    .replace(
        "__READY_FOR_LOCK__",
        &serde_json::to_string(&ready_for_lock.display().to_string()).unwrap(),
    )
    .replace(
        "__ASK_SENT__",
        &serde_json::to_string(&ask_sent_marker.display().to_string()).unwrap(),
    );
    write_executable(&fake_agy, &script);

    let fx = ApprovalFixture::start("late-create-sweep", fake_agy, None).await;
    let db = fx.server.state().db.clone().expect("db");
    let db_path = fx.data_dir.join("agentflow.db");

    let sid_err = fx.create_supervised_session("agy").await;
    fx.send_message(&sid_err, "error-exit-sweep").await;
    let err_card = fx.wait_pending_approval(&sid_err, "Edit 301").await;
    let err_turn_id = err_card["turnId"]
        .as_str()
        .expect("err card turn id")
        .to_string();
    seed_attempt_approval(
        &db,
        &sid_err,
        &err_turn_id,
        "tapp-orphan-302",
        &chrono::Utc::now().to_rfc3339(),
        || false,
    )
    .expect("seed orphan");
    fs::write(&trigger_err, "go").expect("write trigger err");
    let snap = wait_turns_terminal(&fx, &sid_err, 1).await;
    assert_eq!(snap["turns"][0]["status"], "failed", "{snap}");
    let now = chrono::Utc::now().to_rfc3339();
    let pending_err = db
        .list_session_tool_approvals(Some(&sid_err), Some("pending"), &now)
        .expect("list pending err");
    assert!(
        pending_err.is_empty(),
        "non-cancel error exit must expire pending approvals: {pending_err:?}"
    );
    let rec_err = db
        .get_session_tool_approval(err_card["approvalId"].as_str().expect("id"))
        .expect("get err card")
        .expect("err card exists");
    assert_eq!(rec_err.status, "expired", "{rec_err:?}");
    let rec_orphan = db
        .get_session_tool_approval("tapp-orphan-302")
        .expect("get orphan card")
        .expect("orphan card exists");
    assert_eq!(rec_orphan.status, "expired", "{rec_orphan:?}");
    assert_eq!(
        rec_orphan.decision_reason.as_deref(),
        Some("process_exited")
    );

    let turn_err_id = snap["turns"][0]["id"].as_str().expect("turn id");
    for tid in [turn_err_id, "turn-missing-row"] {
        assert!(matches!(
            seed_attempt_approval(&db, &sid_err, tid, "late", &now, || false),
            Err(af_desk_db::DbError::Conflict {
                code: "turn_not_active",
                ..
            })
        ));
    }

    let sid_race = fx.create_supervised_session("agy").await;
    fx.send_message(&sid_race, "late-create-race").await;
    let ready_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !ready_for_lock.exists() {
        assert!(
            tokio::time::Instant::now() < ready_deadline,
            "timed out waiting for ready-for-lock marker"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let locker_db_path = db_path.clone();
    let locker = std::thread::spawn(move || {
        let conn =
            af_desk_db::rusqlite::Connection::open(&locker_db_path).expect("open locker conn");
        conn.busy_timeout(Duration::from_secs(5))
            .expect("locker busy_timeout");
        conn.execute_batch("BEGIN IMMEDIATE;")
            .expect("locker begin immediate");
        let _ = locked_tx.send(());
        let _ = release_rx.recv_timeout(Duration::from_secs(8));
        let _ = conn.execute_batch("ROLLBACK;");
        tokio::time::Instant::now()
    });
    let locker_task = tokio::task::spawn_blocking(move || locker.join().expect("race locker join"));
    locked_rx.recv().expect("race lock acquired");
    fs::write(&trigger_perm, "go").expect("write trigger perm");
    let marker_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !ask_sent_marker.exists() {
        assert!(
            tokio::time::Instant::now() < marker_deadline,
            "timed out waiting for ask-401-sent marker"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let stop_started = tokio::time::Instant::now();
    let cancelled = af_desk_server::session_runner::stop_active_turn(
        &fx.server.batch3_state().session,
        &sid_race,
    )
    .expect("race turn active");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(850));
        let _ = release_tx.send(());
    });

    let settled_ok = cancelled.cli_settled().await;
    let settled_at = tokio::time::Instant::now();
    assert!(settled_ok, "race cli_settled must complete");
    assert!(
        settled_at.duration_since(stop_started) >= Duration::from_millis(600),
        "race stop must wait past 600ms cancel timeout"
    );

    let (st, pending_http) = send_json(
        fx.port,
        "GET",
        &format!("/api/sessions/{sid_race}/tool-approvals?status=pending"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pending_http}");
    assert_eq!(
        pending_http["approvals"].as_array().map(Vec::len),
        Some(0),
        "{pending_http}"
    );

    let now_after = chrono::Utc::now().to_rfc3339();
    let pending_race = db
        .list_session_tool_approvals(Some(&sid_race), Some("pending"), &now_after)
        .expect("list pending race");
    assert!(
        pending_race.is_empty(),
        "late-persisted card after slow stop must not remain pending: {pending_race:?}"
    );
    let lock_released_at = locker_task.await.expect("race locker task join");
    assert!(
        settled_at >= lock_released_at,
        "race cli_settled must not complete before DB lock release"
    );
    wait_for_telemetry_event(&db, &sid_race, Duration::from_secs(10)).await;

    fx.finish().await;
    let _ = fs::remove_dir_all(&stage);
}

fn seed_attempt_approval(
    db: &DeskDb,
    sid: &str,
    tid: &str,
    id: &str,
    now: &str,
    is_closed: impl FnOnce() -> bool,
) -> Result<(), af_desk_db::DbError> {
    let input = json!({"command":"echo demo"});
    let hash = af_desk_db::compute_tool_action_hash(sid, tid, "agy", id, "Bash", &input);
    db.create_session_tool_approval_unless_closed(
        &af_desk_db::CreateSessionToolApprovalInput {
            approval_id: id,
            session_id: sid,
            turn_id: tid,
            provider: "agy",
            request_id: id,
            tool_name: "Bash",
            tool_input: &input,
            risk_level: af_desk_db::ToolApprovalRiskLevel::Low,
            security_warning: None,
            action_hash: &hash,
            created_at: now,
            expires_at: &(chrono::Utc::now() + chrono::Duration::minutes(15)).to_rfc3339(),
        },
        is_closed,
    )
    .map(|_| ())
}

fn stopped_fixture_turn(
    fx: &ApprovalFixture,
    sid: &str,
    tid: &str,
) -> (
    af_desk_server::session_runner::CancelledTurn,
    tokio::sync::oneshot::Sender<bool>,
) {
    let session = &fx.server.batch3_state().session;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (cancel_tx, _cancel_rx) = tokio::sync::oneshot::channel();
    assert!(
        session
            .active_turns
            .lock()
            .unwrap()
            .insert(
                sid.to_owned(),
                af_desk_server::routes_batch3::ActiveTurnHandle {
                    turn_id: tid.to_owned(),
                    cancel_tx,
                    done_rx: None,
                    cli_settled_rx: Some(rx),
                    af_bound: false,
                }
            )
            .is_none()
    );
    (
        af_desk_server::session_runner::stop_active_turn(session, sid).unwrap(),
        tx,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovery_preserves_same_time_and_backdated_retry_and_rejects_failed_commit() {
    let stage = temp_dir("attempt-isolation");
    let fx = ApprovalFixture::start("attempt-isolation", stage.join("unused"), None).await;
    let sid = fx.create_supervised_session("agy").await;
    let db = fx.server.state().db.clone().unwrap();
    let tid = "turn-attempt";
    let now = chrono::Utc::now();
    let stamp = now.to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES (?1, ?2, 'thread', 'running', ?3)",
            [&sid, tid, &stamp],
        )?;
        conn.busy_timeout(Duration::from_millis(10))?;
        Ok(())
    })
    .unwrap();
    let ctx = af_desk_server::tool_approvals::TurnToolApprovalContext {
        broker: fx.server.batch3_state().session.tool_approvals.clone(),
        db: db.clone(),
        realtime: fx.server.state().batch4_state.clone(),
        session_id: sid.clone(),
        turn_id: tid.into(),
        provider: "agy".into(),
        public_project_id: None,
        cwd: None,
        execution_cwd: None,
        shell_sandboxed: true,
        redact_for_record: std::sync::Arc::new(|name, input| (name.to_owned(), input.clone())),
        attempt: Default::default(),
    };
    let question = |id: &str, created: &str, closed: bool| -> Result<String, af_desk_db::DbError> {
        let (row, _) = db.create_live_session_user_question_unless_closed(
            &af_desk_db::CreateLiveSessionQuestionInput {
                session_id: &sid,
                turn_id: tid,
                request_id: id,
                title: "Question",
                body: "Pick one",
                questions: &[json!({
                    "id": "q1", "header": "Choice", "question": "Pick one?", "multiSelect": false,
                    "options": [{"label": "Yes", "description": "Continue"}]
                })],
                provider_asks_questions: |_| true,
            },
            || closed,
        )?;
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE inbox_items SET created_at = ?1 WHERE id = ?2",
                [created, &row.inbox_id],
            )?;
            Ok(())
        })?;
        Ok(row.inbox_id)
    };
    let locker = af_desk_db::rusqlite::Connection::open(fx.data_dir.join("agentflow.db")).unwrap();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    ctx.for_attempt(ctx.redact_for_record.clone())
        .close_and_expire("process_exited", Some(tx))
        .await
        .unwrap();
    assert!(
        rx.try_recv()
            .expect("empty snapshot must not wait for a writer")
    );
    locker.execute_batch("ROLLBACK").unwrap();

    let old_q = question("old-q", &stamp, false).unwrap();
    seed_attempt_approval(&db, &sid, tid, "old", &stamp, || {
        assert!(!ctx.attempt.is_closed());
        ctx.attempt.mark_closed();
        false
    })
    .unwrap();
    assert!(ctx.attempt.is_closed());
    assert_eq!(
        db.get_session_tool_approval("old").unwrap().unwrap().status,
        "pending"
    );
    ctx.attempt.close(&db, &sid, tid).unwrap();
    assert!(matches!(
        seed_attempt_approval(&db, &sid, tid, "late", &stamp, || ctx.attempt.is_closed()),
        Err(af_desk_db::DbError::Conflict {
            code: "turn_not_active",
            ..
        })
    ));
    assert!(matches!(
        question("late-q", &stamp, ctx.attempt.is_closed()),
        Err(af_desk_db::DbError::Conflict {
            code: "turn_not_active",
            ..
        })
    ));
    let mut retry_rows = Vec::new();
    for (id, ts) in [
        ("same", stamp.clone()),
        (
            "backdated",
            (now - chrono::Duration::minutes(1)).to_rfc3339(),
        ),
    ] {
        seed_attempt_approval(&db, &sid, tid, id, &ts, || false).unwrap();
        retry_rows.push((id, question(&format!("{id}-q"), &ts, false).unwrap()));
    }
    let (cancelled, tx) = stopped_fixture_turn(&fx, &sid, tid);
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    ctx.clone()
        .close_and_expire("turn_cancelled", Some(tx))
        .await
        .unwrap();
    let mut wait = std::pin::pin!(cancelled.cli_settled());
    assert!(
        tokio::time::timeout(Duration::from_millis(40), &mut wait)
            .await
            .is_err()
    );
    locker.execute_batch("ROLLBACK").unwrap();
    assert!(wait.await);
    assert_eq!(
        db.get_session_tool_approval("old").unwrap().unwrap().status,
        "expired"
    );
    assert_eq!(db.get_inbox_item(&old_q).unwrap().status, "dismissed");
    for (id, q) in &retry_rows {
        assert_eq!(
            db.get_session_tool_approval(id).unwrap().unwrap().status,
            "pending"
        );
        assert_eq!(db.get_inbox_item(q).unwrap().status, "open");
    }
    let retry = ctx.for_attempt(ctx.redact_for_record.clone());
    let (cancelled, tx) = stopped_fixture_turn(&fx, &sid, tid);
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    retry
        .close_and_expire("turn_cancelled", Some(tx))
        .await
        .unwrap();
    locker
        .execute_batch(
            "CREATE TRIGGER fail_resolution BEFORE INSERT ON events
        WHEN NEW.type = 'session.tool_approval.resolved'
        BEGIN SELECT RAISE(ABORT, 'resolution unavailable'); END; COMMIT",
        )
        .unwrap();
    assert!(
        !cancelled.cli_settled().await,
        "failed recovery must not confirm stop"
    );
    assert_eq!(
        db.get_session_tool_approval("same")
            .unwrap()
            .unwrap()
            .status,
        "pending"
    );
    let (cancelled, tx) = stopped_fixture_turn(&fx, &sid, tid);
    drop(tx);
    assert!(
        !cancelled.cli_settled().await,
        "a dropped sender must not confirm stop"
    );
    drop(locker);
    fx.finish().await;
    fs::remove_dir_all(stage).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_while_waiting_workspace_confirms_without_cli_attempt() {
    let stage = temp_dir("stop-wait-workspace-stage");
    let bin = stage.join("agy");
    write_fake_agy_acp_parallel_script(&bin);
    let fx = ApprovalFixture::start("stop-wait-workspace", bin, None).await;
    let lease =
        af_desk_server::workspace_isolation::acquire_workspace_write_lease(&fx.workspace).await;
    let mut events = fx.server.state().batch4_state.subscribe_ephemeral();
    for via_http in [false, true] {
        let sid = fx.create_supervised_session("agy").await;
        fx.send_message(&sid, "wait for workspace").await;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = events.recv().await.unwrap();
                if event.session_id.as_deref() == Some(sid.as_str())
                    && event.payload["phase"] == "waiting_workspace"
                {
                    break;
                }
            }
        })
        .await
        .expect("turn must reach workspace wait");
        if via_http {
            let (status, body) = send_json(
                fx.port,
                "POST",
                &format!("/api/sessions/{sid}/interrupt"),
                None,
                Some(TEST_TOKEN),
                Some(&json!({})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert!(body.get("stopping").is_none(), "{body}");
        } else {
            let cancelled = af_desk_server::session_runner::stop_active_turn(
                &fx.server.batch3_state().session,
                &sid,
            )
            .expect("registered workspace waiter");
            assert!(
                cancelled.cli_settled().await,
                "workspace wait cancelled before CLI start"
            );
        }
    }
    drop(lease);
    fx.finish().await;
    fs::remove_dir_all(stage).unwrap();
}
