#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "pm-swarm-home-e2e-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const FAKE_CLAUDE: &str = r#"#!/usr/bin/env python3
import json, os, sys, urllib.request
log_dir = "__LOG_DIR__"
count_file = os.path.join(log_dir, "count")
idx = 1
if os.path.exists(count_file):
    idx = int(open(count_file).read().strip()) + 1
open(count_file, "w").write(str(idx))
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
argv = sys.argv[1:]
record = {"argv": argv, "mcp": None}
probe_file = os.path.join(log_dir, "probe")
probe = open(probe_file).read().strip() if os.path.exists(probe_file) else ""
configs = []
codex = {}
for i, arg in enumerate(argv):
    if arg.startswith("mcp_servers.") and "=" in arg:
        key, value = arg.split("=",1)
        _, name, prop = key.split(".",2)
        if prop == "url":
            codex.setdefault(name,{})["url"] = json.loads(value)
        if prop == "bearer_token_env_var":
            codex.setdefault(name,{})["headers"] = {"Authorization": "Bearer " + os.environ[json.loads(value)]}
    if arg == "--mcp-config" and i + 1 < len(argv):
        try:
            configs.append(json.load(open(argv[i+1])))
        except Exception:
            continue
if codex:
    configs.append({"mcpServers":codex})
record["servers"] = sorted(name for cfg in configs for name in cfg.get("mcpServers", {}))
for cfg in configs:
    pm = cfg.get("mcpServers",{}).get("afdesk_pm")
    if pm and os.path.exists(os.path.join(log_dir,"home-targets.json")):
        for name, args in (("start_session",{"requestId":"relay-start","provider":"claude","model":"default","ownedPaths":["a.rs"],"prompt":"work"}),("plan_slices",{"baseOid":"0"*40,"slices":[{"ref":"s","task":"Update the module","ownedPaths":["a.rs"],"acceptanceCommand":"test","provider":"claude","model":"default"}]})):
            data = json.dumps({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}).encode()
            req = urllib.request.Request(pm["url"],data=data,headers=dict(pm["headers"], **{"Content-Type":"application/json"}))
            record[name] = json.load(urllib.request.urlopen(req,timeout=5))["result"]["structuredContent"]["error"]["code"]
    home = cfg.get("mcpServers", {}).get("afdesk_home")
    targets = os.path.join(log_dir, "home-targets.json")
    if home and os.path.exists(targets):
        def home_rpc(method, params):
            data = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
            headers = dict(home["headers"], **{"Content-Type": "application/json"})
            req = urllib.request.Request(home["url"], data=data, headers=headers)
            return json.load(urllib.request.urlopen(req,timeout=10))["result"]
        record["tools"] = home_rpc("tools/list", {})["tools"]
        record["status"] = home_rpc("tools/call", {"name":"get_all_status","arguments":{}})
        for label, target in json.load(open(targets)).items():
            record[label] = home_rpc("tools/call", {"name":"message_pm","arguments":{"projectId":target, "message":"  Review the current status\n"}})
    server = cfg.get("mcpServers", {}).get("afdesk_ro")
    if not server:
        continue
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": {"name": "get_qa_status", "arguments": {"projectId": probe}}}).encode()
    req = urllib.request.Request(server["url"], data=body, method="POST",
                                 headers=dict(server.get("headers", {}), **{"Content-Type": "application/json"}))
    try:
        record["mcp"] = json.loads(urllib.request.urlopen(req, timeout=5).read().decode())
    except Exception as exc:
        record["mcp"] = {"error": str(exc)}
with open(os.path.join(log_dir, f"call-{idx}.json"), "w") as f:
    json.dump(record, f)
if idx == 1 and any("SLOW_TURN" in a for a in argv):
    import time
    time.sleep(30)
if idx == 1 and any("GATE_TURN" in a for a in argv):
    import time
    deadline = time.time() + 15
    while not os.path.exists(os.path.join(log_dir, "gate-release")) and time.time() < deadline:
        time.sleep(0.05)
if "exec" in argv:
    print(json.dumps({"type":"thread.started","thread_id":"home-codex"}))
    print(json.dumps({"type":"item.completed","item":{"type":"agent_message","text":"ok"}}))
    print(json.dumps({"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}))
    sys.exit(0)
print(json.dumps({"type": "system", "subtype": "init", "session_id": f"claude-home-{idx}"}))
print(json.dumps({"type": "assistant", "message": {"id": f"m{idx}", "content": [{"type": "text", "text": "pm ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "session_id": f"claude-home-{idx}", "result": "pm ok"}))
"#;

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-pm-swarm-home-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    log_dir: PathBuf,
    server: RunningServer,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let root = unique_temp_dir(label);
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let log_dir = root.join("logs");
        for dir in [&lock_home, &data_dir, &log_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let cli = root.join("fake-claude.py");
        write_executable(
            &cli,
            &FAKE_CLAUDE.replace("__LOG_DIR__", &log_dir.display().to_string()),
        );
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "0.0.0-pm-swarm-home-test".to_string(),
                instance_id: format!("pm-swarm-home-{label}"),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_bin(Some(cli));
        Self {
            root,
            data_dir,
            log_dir,
            server,
        }
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
        (status, value)
    }

    async fn project(&self, name: &str) -> (String, String) {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = self.root.join(format!("repo-{seq}"));
        fs::create_dir_all(&path).expect("repo dir");
        let (st, resp) = self
            .req(
                Method::POST,
                "/api/projects",
                Some(json!({ "id": format!("p-{seq}"), "name": name, "path": path.display().to_string() })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{resp}");
        (
            resp["project"]["id"].as_str().expect("id").to_string(),
            resp["project"]["createdAt"]
                .as_str()
                .expect("createdAt")
                .to_string(),
        )
    }

    fn call_count(&self) -> usize {
        fs::read_to_string(self.log_dir.join("count"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    }

    fn call(&self, idx: usize) -> Value {
        let raw =
            fs::read_to_string(self.log_dir.join(format!("call-{idx}.json"))).expect("call log");
        serde_json::from_str(&raw).expect("call json")
    }

    async fn wait_for_call(&self, idx: usize) -> Value {
        let path = self.log_dir.join(format!("call-{idx}.json"));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(call) = fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
            {
                return call;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "call {idx} was never logged"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn set_probe(&self, project_ref: &str) {
        fs::write(self.log_dir.join("probe"), project_ref).expect("probe");
    }

    async fn wait_idle_until(&self, sid: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let (st, detail) = self
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{detail}");
            if detail["session"]["status"] == "idle" && ready(&detail) {
                return detail;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {sid}: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn wait_idle(&self, sid: &str, turns: usize) -> Value {
        self.wait_idle_until(sid, |detail| {
            detail["turns"].as_array().map_or(0, Vec::len) >= turns
        })
        .await
    }

    async fn role_sessions(&self) -> Value {
        let (st, overview) = self
            .req(Method::GET, "/api/orchestration/overview", None)
            .await;
        assert_eq!(st, StatusCode::OK, "{overview}");
        overview
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(self.root.join("data-workspaces"));
    }
}

fn argv(call: &Value) -> Vec<String> {
    call["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect()
}

fn mcp_payload(call: &Value) -> Value {
    let text = call["mcp"]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("afdesk_ro tool result missing: {call}"));
    serde_json::from_str(text).unwrap_or_else(|_| json!({ "text": text }))
}

#[tokio::test]
async fn home_request_wakes_target_pm_directly_once_with_afdesk_ro_attached() {
    let h = Harness::start("direct").await;
    let (alpha, alpha_epoch) = h.project("Alpha").await;
    let (beta, _) = h.project("Beta").await;
    h.set_probe("Alpha");

    let request = json!({
        "content": "Ship the login fix",
        "targetProjectId": alpha,
        "homeMessageId": "hm-direct-1",
        "requestId": "rq-direct-1",
    });
    let mut invalid = request.clone();
    invalid["effort"] = json!("galaxy-brain");
    let (st, rejected) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(invalid),
        )
        .await;
    assert!(
        st.is_client_error() && st != StatusCode::CONFLICT,
        "{st}: {rejected}"
    );
    assert_eq!(h.call_count(), 0);
    let (st, resp) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(request.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    assert_eq!(resp["kind"], "delivered");
    assert_eq!(resp["projectId"], alpha);
    assert_eq!(resp["wake"]["provenance"], "user");
    assert_eq!(resp["wake"]["turnIndex"], 1);
    assert_eq!(resp["wake"]["mayStartSessions"], true);
    let sid = resp["sessionId"].as_str().expect("sid").to_string();
    let detail = h.wait_idle(&sid, 1).await;
    assert_eq!(detail["session"]["role"], "pm");
    assert_eq!(detail["session"]["projectId"], alpha);
    assert_eq!(h.call_count(), 1);

    let call = h.call(1);
    let joined = argv(&call).join("\n");
    assert!(joined.contains("Ship the login fix"), "{joined}");
    assert!(joined.contains("--mcp-config"), "{joined}");
    let qa = mcp_payload(&call);
    assert_eq!(qa["projectId"], alpha, "{call}");

    let overview = h.role_sessions().await;
    assert!(overview["orchestrator"].is_null(), "{overview}");
    assert!(overview["pms"].get(&beta).is_none(), "{overview}");

    let (st, replay) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(request),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replay}");
    assert_eq!(replay["error"]["code"], "binding_already_consumed");

    let (st, stale) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({
                "content": "Ship the login fix",
                "targetProjectId": alpha,
                "targetEpoch": format!("{alpha_epoch}-old"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "target_epoch_mismatch");

    let (st, missing) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({ "content": "hello" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(missing["error"]["code"], "target_required");
    assert_eq!(h.call_count(), 1);

    h.set_probe(&beta);
    let (st, orch) = h
        .req(
            Method::POST,
            "/api/orchestration/orchestrator/messages",
            Some(json!({ "content": "What is going on?" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{orch}");
    assert_eq!(orch["wake"]["role"], "orchestrator");
    let orch_sid = h.role_sessions().await["orchestrator"]
        .as_str()
        .expect("orchestrator sid")
        .to_string();
    h.wait_idle(&orch_sid, 1).await;
    assert_eq!(h.call_count(), 2);
    let orch_call = h.call(2);
    let orch_argv = argv(&orch_call).join("\n");
    let ctx_start = orch_argv.find("[Turn Context]").expect("turn context");
    let ctx_end = orch_argv[ctx_start..]
        .find("\n\n")
        .map_or(orch_argv.len(), |end| ctx_start + end);
    let turn_context = &orch_argv[ctx_start..ctx_end];
    assert!(turn_context.len() <= 256, "{turn_context}");
    assert!(
        turn_context.contains("Registered projects: 2 (Alpha, Beta)"),
        "{turn_context}"
    );
    assert!(
        !turn_context.contains(&h.root.display().to_string()),
        "{turn_context}"
    );
    assert_eq!(mcp_payload(&orch_call)["projectId"], beta, "{orch_call}");

    h.finish().await;
}

#[tokio::test]
async fn ambiguous_home_target_returns_card_without_wake_and_confirm_consumes_once() {
    let h = Harness::start("ambiguous").await;
    let (dup_a, dup_a_epoch) = h.project("Dup").await;
    let (dup_b, _) = h.project("Dup").await;
    let (other, other_epoch) = h.project("Other").await;
    let (gone, _) = h.project("Gone").await;
    let (st, archived) = h
        .req(Method::DELETE, &format!("/api/projects/{gone}"), None)
        .await;
    assert!(st.is_success(), "{archived}");

    let (st, card) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({ "content": "Fix the flaky test", "projectName": "dup" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{card}");
    assert_eq!(card["kind"], "ambiguous_project_target");
    assert_eq!(card["reason"], "multiple_matches");
    assert_eq!(card["wakes"], 0);
    let ids: Vec<&str> = card["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .filter_map(|c| c["projectId"].as_str())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&dup_a.as_str()) && ids.contains(&dup_b.as_str()));
    assert_eq!(h.call_count(), 0);
    assert!(
        h.role_sessions().await["pms"]
            .as_object()
            .is_none_or(|m| m.is_empty())
    );

    for (name, reason) in [("Nobody", "no_match"), ("Gone", "released_name")] {
        let (st, card) = h
            .req(
                Method::POST,
                "/api/orchestration/home/project-request",
                Some(json!({ "content": "anything", "projectName": name })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{card}");
        assert_eq!(card["reason"], reason, "{card}");
        assert_eq!(card["wakes"], 0);
    }

    let binding_id = card["bindingId"].as_str().expect("binding").to_string();
    let confirm_path = format!("/api/orchestration/home/project-request/{binding_id}/confirm");
    let (st, tampered) = h
        .req(
            Method::POST,
            &confirm_path,
            Some(json!({ "content": "Delete everything", "targetProjectId": dup_a, "targetEpoch": dup_a_epoch })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{tampered}");
    assert_eq!(tampered["error"]["code"], "raw_sha256_mismatch");
    let (st, outsider) = h
        .req(
            Method::POST,
            &confirm_path,
            Some(json!({ "content": "Fix the flaky test", "targetProjectId": other, "targetEpoch": other_epoch })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{outsider}");
    assert_eq!(outsider["error"]["code"], "target_not_candidate");
    assert_eq!(h.call_count(), 0);

    let (st, invalid) = h
        .req(
            Method::POST,
            &confirm_path,
            Some(json!({ "content": "Fix the flaky test", "targetProjectId": dup_a, "targetEpoch": dup_a_epoch, "effort": "galaxy-brain" })),
        )
        .await;
    assert!(
        st.is_client_error() && st != StatusCode::CONFLICT,
        "{st} {invalid}"
    );
    assert_eq!(h.call_count(), 0);

    let confirm = json!({ "content": "Fix the flaky test", "targetProjectId": dup_a, "targetEpoch": dup_a_epoch });
    let (st, delivered) = h
        .req(Method::POST, &confirm_path, Some(confirm.clone()))
        .await;
    assert_eq!(st, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["kind"], "delivered");
    assert_eq!(delivered["projectId"], dup_a);
    let sid = delivered["sessionId"].as_str().expect("sid").to_string();
    h.wait_idle(&sid, 1).await;
    assert_eq!(h.call_count(), 1);
    assert!(argv(&h.call(1)).join("\n").contains("Fix the flaky test"));

    let (st, again) = h.req(Method::POST, &confirm_path, Some(confirm)).await;
    assert_eq!(st, StatusCode::CONFLICT, "{again}");
    assert_eq!(again["error"]["code"], "binding_not_pending");
    assert_eq!(h.call_count(), 1);

    h.finish().await;
}

async fn set_estop_on(h: &Harness) -> i64 {
    let (st, on) = h
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{on}");
    assert_eq!(on["active"], true, "{on}");
    on["estopEpoch"].as_i64().expect("estopEpoch")
}

fn server_db_path(h: &Harness) -> std::path::PathBuf {
    ["agentflow.db", "desk.db"]
        .iter()
        .map(|name| h.data_dir.join(name))
        .find(|p| p.exists())
        .expect("server db file")
}

fn reopen_role_session_row(h: &Harness, sid: &str) {
    let conn =
        af_desk_db::rusqlite::Connection::open(server_db_path(h)).expect("open db connection");
    conn.busy_timeout(Duration::from_secs(5))
        .expect("busy timeout");
    let changed = conn
        .execute(
            "UPDATE sessions SET archived_at = NULL, status = 'idle' WHERE id = ?1",
            [sid],
        )
        .expect("reopen role session row");
    assert_eq!(changed, 1);
}

async fn release_estop(h: &Harness) -> i64 {
    let (st, off) = h
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{off}");
    assert_eq!(off["active"], false, "{off}");
    off["estopEpoch"].as_i64().expect("estopEpoch")
}

async fn queue_messages(h: &Harness, sid: &str) -> Vec<Value> {
    let (st, queue) = h
        .req(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{queue}");
    queue["messages"].as_array().expect("messages").clone()
}

fn turn_statuses(detail: &Value) -> Vec<&str> {
    detail["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .map(|t| t["status"].as_str().expect("turn status"))
        .collect()
}

fn user_texts(detail: &Value) -> Vec<&str> {
    detail["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|item| item["item"]["kind"].as_str().expect("item kind") == "user_message")
        .map(|item| {
            item["item"]
                .pointer("/input/text")
                .or_else(|| item["item"].get("text"))
                .and_then(Value::as_str)
                .expect("user message text")
        })
        .collect()
}

async fn pm_session(h: &Harness, project_id: &str) -> String {
    let (st, pm) = h
        .req(
            Method::GET,
            &format!("/api/orchestration/projects/{project_id}/pm"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pm}");
    pm["session"]["id"].as_str().expect("pm sid").to_string()
}

#[tokio::test]
async fn estop_refuses_every_role_turn_path_and_bindings_stay_retryable_after_release() {
    let h = Harness::start("estop").await;
    let (alpha, _) = h.project("Alpha").await;
    let (dup_a, dup_a_epoch) = h.project("Dup").await;
    let (dup_b, _) = h.project("Dup").await;
    let pm_sid = pm_session(&h, &alpha).await;
    let (st, queued) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/queue"),
            Some(json!({ "input": { "text": "queued step" }, "sender": "human" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{queued}");
    let qid = queued["message"]["id"].as_str().expect("qid").to_string();
    let (st, card) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({ "content": "Fix the dup", "projectName": "Dup" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{card}");
    let confirm_path = format!(
        "/api/orchestration/home/project-request/{}/confirm",
        card["bindingId"].as_str().expect("binding")
    );
    let confirm =
        json!({ "content": "Fix the dup", "targetProjectId": dup_a, "targetEpoch": dup_a_epoch });
    let request = json!({
        "content": "Start the refactor",
        "targetProjectId": alpha,
        "homeMessageId": "hm-estop-1",
        "requestId": "rq-estop-1",
    });

    let engaged_epoch = set_estop_on(&h).await;
    let attempts = [
        (
            "/api/orchestration/home/project-request".to_string(),
            Some(request.clone()),
        ),
        (confirm_path.clone(), Some(confirm.clone())),
        (
            "/api/orchestration/orchestrator/messages".to_string(),
            Some(json!({ "content": "status?" })),
        ),
        (
            format!("/api/orchestration/projects/{alpha}/pm/messages"),
            Some(json!({ "content": "status?" })),
        ),
        (
            format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "status?" })),
        ),
        (
            format!("/api/sessions/{pm_sid}/respond"),
            Some(json!({ "text": "yes" })),
        ),
        (format!("/api/sessions/{pm_sid}/queue/{qid}/send-now"), None),
        (
            format!("/api/sessions/{pm_sid}/resume-recovery"),
            Some(json!({})),
        ),
        (
            "/api/sessions".to_string(),
            Some(json!({ "projectId": alpha, "text": "new pm turn" })),
        ),
    ];
    for (path, body) in attempts {
        let (st, refused) = h.req(Method::POST, &path, body).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {refused}");
        assert_eq!(
            refused["error"]["code"], "estop_active",
            "{path}: {refused}"
        );
    }
    assert_eq!(h.call_count(), 0);
    let held_queue = queue_messages(&h, &pm_sid).await;
    assert_eq!(held_queue.len(), 1, "{held_queue:?}");
    assert_eq!(held_queue[0]["id"], qid);
    assert_eq!(held_queue[0]["input"]["text"], "queued step");
    let roles = h.role_sessions().await;
    assert!(roles["orchestrator"].is_null(), "{roles}");
    assert!(roles["pms"].get(&dup_a).is_none(), "{roles}");
    let (st, pm_list) = h
        .req(
            Method::GET,
            &format!("/api/sessions?projectId={alpha}&role=pm"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pm_list}");
    assert_eq!(pm_list.as_array().map(Vec::len), Some(1), "{pm_list}");

    let epoch = release_estop(&h).await;
    assert_eq!(
        epoch,
        engaged_epoch + 1,
        "engaged={engaged_epoch} released={epoch}"
    );
    assert_eq!(h.call_count(), 0);
    let released_queue = queue_messages(&h, &pm_sid).await;
    assert_eq!(released_queue.len(), 1, "{released_queue:?}");
    assert_eq!(released_queue[0]["id"], qid);
    assert_eq!(released_queue[0]["input"]["text"], "queued step");
    let (st, pm_before_request) = h
        .req(Method::GET, &format!("/api/sessions/{pm_sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{pm_before_request}");
    assert_eq!(pm_before_request["session"]["status"], "idle");
    assert!(turn_statuses(&pm_before_request).is_empty());

    let (st, delivered) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(request),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["projectId"], alpha);
    assert_eq!(delivered["sessionId"], pm_sid);
    assert_eq!(delivered["wake"]["estopEpoch"], epoch);
    let pm_detail = h
        .wait_idle_until(&pm_sid, |detail| {
            turn_statuses(detail) == ["completed", "completed"]
        })
        .await;
    assert_eq!(pm_detail["session"]["projectId"], alpha);
    assert_eq!(
        user_texts(&pm_detail),
        ["Start the refactor", "queued step"]
    );
    assert!(queue_messages(&h, &pm_sid).await.is_empty());
    assert_eq!(h.call_count(), 2);
    let call1 = argv(&h.call(1)).join("\n");
    assert!(call1.contains("Start the refactor"), "{call1}");
    assert!(!call1.contains("queued step"), "{call1}");
    assert!(!call1.contains("Fix the dup"), "{call1}");
    let call2 = argv(&h.call(2)).join("\n");
    assert!(call2.contains("queued step"), "{call2}");
    assert!(!call2.contains("Start the refactor"), "{call2}");
    assert!(!call2.contains("Fix the dup"), "{call2}");

    let (st, confirmed) = h.req(Method::POST, &confirm_path, Some(confirm)).await;
    assert_eq!(st, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["projectId"], dup_a);
    assert_eq!(confirmed["wake"]["estopEpoch"], epoch);
    let dup_sid = confirmed["sessionId"].as_str().expect("sid");
    assert_ne!(dup_sid, pm_sid);
    let dup_detail = h
        .wait_idle_until(dup_sid, |detail| turn_statuses(detail) == ["completed"])
        .await;
    assert_eq!(dup_detail["session"]["projectId"], dup_a);
    assert_eq!(user_texts(&dup_detail), ["Fix the dup"]);
    assert_eq!(h.call_count(), 3);
    let call3 = argv(&h.call(3)).join("\n");
    assert!(call3.contains("Fix the dup"), "{call3}");
    assert!(!call3.contains("Start the refactor"), "{call3}");
    assert!(!call3.contains("queued step"), "{call3}");
    assert!(h.role_sessions().await["pms"].get(&dup_b).is_none());
    let (st, pm_after) = h
        .req(Method::GET, &format!("/api/sessions/{pm_sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{pm_after}");
    assert_eq!(pm_after["session"]["status"], "idle");
    assert_eq!(turn_statuses(&pm_after), ["completed", "completed"]);
    assert_eq!(user_texts(&pm_after), ["Start the refactor", "queued step"]);

    h.finish().await;
}

#[tokio::test]
async fn estop_interrupts_running_role_turn_and_never_drains_its_queue() {
    halt_running_role_turn("drain", Halt::HttpEstop).await;
}

#[tokio::test]
async fn mcp_estop_interrupts_running_role_turn_like_http_estop() {
    halt_running_role_turn("mcp-drain", Halt::McpEstop).await;
}

#[tokio::test]
async fn interrupt_drops_the_wake_parked_for_a_queued_role_turn() {
    halt_running_role_turn("interrupt-drain", Halt::Interrupt).await;
}

#[tokio::test]
async fn compact_sends_the_queued_role_turn_with_its_wake() {
    let h = Harness::start("compact-drain").await;
    let pm_sid = queue_behind_slow_role_turn(&h).await;
    let first = h.wait_for_call(1).await;
    let lock = h.server.state().batch3_state.session_lock(&pm_sid);
    let held = lock.lock().await;
    let others = Arc::strong_count(&lock);
    let path = format!("/api/sessions/{pm_sid}/compact");
    let compact = || h.req(Method::POST, &path, Some(json!({})));
    let (once, again, ()) = tokio::join!(
        compact(),
        async {
            wait_in_line(&lock, others + 1).await;
            compact().await
        },
        async {
            wait_in_line(&lock, others + 2).await;
            drop(held);
        },
    );
    for (st, out) in [once, again] {
        assert_eq!(st, StatusCode::OK, "{out}");
    }
    let detail = h.wait_idle(&pm_sid, 2).await;
    let statuses: Vec<&str> = detail["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .filter_map(|t| t["status"].as_str())
        .collect();
    assert_eq!(statuses, ["interrupted", "completed"], "{detail}");
    assert_eq!(h.call_count(), 2, "{detail}");
    let sent = h.wait_for_call(2).await;
    let servers = &sent["servers"];
    assert_eq!(servers, &first["servers"]);
    assert!(
        servers
            .as_array()
            .expect("servers")
            .contains(&json!("afdesk_pm")),
        "{servers}"
    );
    assert_eq!(parked_wakes(&h, &pm_sid), 0);
    h.finish().await;
}

#[tokio::test]
async fn start_fresh_drops_the_wake_parked_for_the_archived_pm_session() {
    let h = Harness::start("start-fresh-wake").await;
    let (alpha, _) = h.project("Alpha").await;
    let pm_sid = pm_session(&h, &alpha).await;
    let (st, first) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "SLOW_TURN first" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while h.call_count() < 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "first turn never launched"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (st, second) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "second" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{second}");
    assert_eq!(parked_wakes(&h, &pm_sid), 1);

    let (st, fresh) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/projects/{alpha}/pm/start-fresh"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fresh}");
    assert_eq!(fresh["archivedSessionId"], pm_sid);
    assert_eq!(
        parked_wakes(&h, &pm_sid),
        0,
        "start-fresh must drop parked wakes for the archived PM session"
    );
    h.finish().await;
}

#[tokio::test]
async fn unarchived_pm_session_does_not_take_over_project_messages() {
    let h = Harness::start("unarchive-routing").await;
    let (alpha, _) = h.project("Alpha").await;
    let old_sid = pm_session(&h, &alpha).await;
    let (st, sent) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{old_sid}/messages"),
            Some(json!({ "text": "first conversation" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    h.wait_idle(&old_sid, 1).await;

    let (st, fresh) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/projects/{alpha}/pm/start-fresh"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fresh}");
    assert_eq!(fresh["archivedSessionId"], old_sid);
    let new_sid = h.role_sessions().await["pms"][&alpha]
        .as_str()
        .expect("fresh pm session")
        .to_string();
    assert_ne!(new_sid, old_sid);
    let (st, sent) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{new_sid}/messages"),
            Some(json!({ "text": "second conversation" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    h.wait_idle(&new_sid, 1).await;

    reopen_role_session_row(&h, &old_sid);
    assert_eq!(h.role_sessions().await["pms"][&alpha], new_sid);

    let (st, delivered) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/projects/{alpha}/pm/messages"),
            Some(json!({ "content": "status?" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["sessionId"], new_sid, "{delivered}");
    h.wait_idle(&new_sid, 2).await;
    let old = h.wait_idle(&old_sid, 1).await;
    assert_eq!(old["turns"].as_array().map(Vec::len), Some(1), "{old}");
    h.finish().await;
}

async fn say(h: &Harness, session_id: &str, turns: usize) {
    let (st, sent) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            Some(json!({ "text": "to this chat" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    h.wait_idle(session_id, turns).await;
}

async fn say_to_project(h: &Harness, project_id: &str, expected: &str, turns: usize) {
    let (st, delivered) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/projects/{project_id}/pm/messages"),
            Some(json!({ "content": "status?" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["sessionId"], expected, "{delivered}");
    h.wait_idle(expected, turns).await;
    assert_eq!(h.role_sessions().await["pms"][project_id], expected);
}

async fn session_action(h: &Harness, session_id: &str, action: &str) {
    let (st, body) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{session_id}/{action}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn project_messages_go_to_the_newest_created_pm_session() {
    let h = Harness::start("newest-routing").await;
    let (alpha, _) = h.project("Alpha").await;
    let old_sid = pm_session(&h, &alpha).await;
    say(&h, &old_sid, 1).await;
    let (st, fresh) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/projects/{alpha}/pm/start-fresh"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fresh}");
    let new_sid = fresh["session"]["id"]
        .as_str()
        .expect("fresh pm session")
        .to_string();
    say(&h, &new_sid, 1).await;

    reopen_role_session_row(&h, &old_sid);
    say(&h, &old_sid, 2).await;
    say_to_project(&h, &alpha, &new_sid, 2).await;

    session_action(&h, &old_sid, "archive").await;
    reopen_role_session_row(&h, &old_sid);
    say_to_project(&h, &alpha, &new_sid, 3).await;

    session_action(&h, &new_sid, "archive").await;
    say_to_project(&h, &alpha, &old_sid, 3).await;
    h.finish().await;
}

async fn start_fresh_stops_the_answering_older_chat(label: &str, role: &str) {
    let h = Harness::start(label).await;
    let (alpha, _) = h.project("Alpha").await;
    let (path, newer) = if role == "pm" {
        (
            format!("/api/orchestration/projects/{alpha}/pm"),
            json!({ "role": "pm", "projectId": alpha }),
        )
    } else {
        (
            "/api/orchestration/orchestrator".to_string(),
            json!({ "role": "orchestrator" }),
        )
    };
    let (st, first) = h.req(Method::GET, &path, None).await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let old_sid = first["session"]["id"]
        .as_str()
        .expect("old chat")
        .to_string();
    let (st, added) = h.req(Method::POST, "/api/sessions", Some(newer)).await;
    assert!(st.is_success(), "{added}");
    assert_ne!(added["session"]["id"], old_sid, "{added}");

    for text in ["SLOW_TURN first", "second"] {
        let (st, sent) = h
            .req(
                Method::POST,
                &format!("/api/sessions/{old_sid}/messages"),
                Some(json!({ "text": text })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{sent}");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while h.call_count() < 1 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "first turn never launched"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    assert_eq!(h.server.active_turn_count(), 1);
    assert_eq!(parked_wakes(&h, &old_sid), 1);

    let (st, fresh) = h
        .req(
            Method::POST,
            &format!("{path}/start-fresh"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fresh}");
    assert_eq!(h.server.active_turn_count(), 0, "{fresh}");
    assert_eq!(parked_wakes(&h, &old_sid), 0);
    h.finish().await;
}

#[tokio::test]
async fn pm_start_fresh_stops_the_answering_older_chat() {
    start_fresh_stops_the_answering_older_chat("fresh-stops-pm", "pm").await;
}

#[tokio::test]
async fn home_start_fresh_stops_the_answering_older_chat() {
    start_fresh_stops_the_answering_older_chat("fresh-stops-home", "orchestrator").await;
}

#[tokio::test]
async fn messages_when_busy_interrupt_drops_parked_wakes() {
    let h = Harness::start("when-busy-interrupt-wake").await;
    let (alpha, _) = h.project("Alpha").await;
    let pm_sid = pm_session(&h, &alpha).await;
    let (st, first) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "SLOW_TURN first" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while h.call_count() < 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "first turn never launched"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (st, queued) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "queued behind slow turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{queued}");
    assert_eq!(parked_wakes(&h, &pm_sid), 1);

    let (st, interrupting) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "interrupt now", "whenBusy": "interrupt" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{interrupting}");
    let detail = h.wait_idle(&pm_sid, 3).await;
    assert_eq!(
        parked_wakes(&h, &pm_sid),
        0,
        "whenBusy=interrupt must drop wakes of interrupted queued turns: {detail}"
    );
    h.finish().await;
}

#[derive(Clone, Copy)]
enum Halt {
    HttpEstop,
    McpEstop,
    Interrupt,
}

async fn wait_in_line(lock: &Arc<tokio::sync::Mutex<()>>, holders: usize) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while Arc::strong_count(lock) < holders {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a request waits for the session");
}

fn parked_wakes(h: &Harness, session_id: &str) -> usize {
    h.server
        .state()
        .batch3_state
        .parked_turn_wake_count(session_id)
}

async fn queue_behind_slow_role_turn(h: &Harness) -> String {
    let (alpha, _) = h.project("Alpha").await;
    let pm_sid = pm_session(h, &alpha).await;
    let (st, first) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "SLOW_TURN first" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while h.call_count() < 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "first turn never launched"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (st, second) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "second" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{second}");
    assert_eq!(
        parked_wakes(h, &pm_sid),
        1,
        "queued user turn parks its wake"
    );
    pm_sid
}

async fn halt_running_role_turn(label: &str, halt: Halt) {
    let h = Harness::start(label).await;
    let pm_sid = queue_behind_slow_role_turn(&h).await;

    match halt {
        Halt::McpEstop => {
            let (st, out) = h
                .req(
                    Method::POST,
                    "/mcp",
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "tools/call",
                        "params": { "name": "desk.bots.estop", "arguments": { "enabled": true } }
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{out}");
            assert!(out.get("error").is_none(), "{out}");
            assert_ne!(out["result"]["isError"], json!(true), "{out}");
        }
        Halt::HttpEstop => {
            set_estop_on(&h).await;
        }
        Halt::Interrupt => {
            let (st, out) = h
                .req(
                    Method::POST,
                    &format!("/api/sessions/{pm_sid}/interrupt"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{out}");
        }
    }
    let detail = h.wait_idle(&pm_sid, 2).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.call_count(), 1, "{detail}");
    assert_eq!(parked_wakes(&h, &pm_sid), 0, "halt drops parked wakes");
    let statuses: Vec<&str> = detail["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .filter_map(|t| t["status"].as_str())
        .collect();
    assert!(statuses.iter().all(|s| *s == "interrupted"), "{statuses:?}");

    h.finish().await;
}

async fn mcp_estop(h: &Harness, enabled: bool) {
    let (st, out) = h
        .req(
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "desk.bots.estop", "arguments": { "enabled": enabled } }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{out}");
    assert_ne!(out["result"]["isError"], json!(true), "{out}");
}

fn report_project_degraded(h: &Harness, project_id: &str) {
    let now = std::time::Instant::now();
    h.server.orchestration().fleet.with_projector(|p| {
        p.register_project(project_id, now);
        p.apply_poll_result(
            project_id,
            af_desk_server::orchestration::fleet_projector::ProjectPollResult::TimedOut,
            now,
        );
    });
}

#[tokio::test]
async fn estop_set_and_release_over_http_and_mcp_drive_the_pm_admission_hold() {
    let h = Harness::start("estop-hold").await;
    let (project_id, _) = h.project("Hold").await;
    let hold_active = || {
        h.server
            .orchestration()
            .fleet
            .with_projector(|p| p.hold_gate().is_active())
    };
    assert!(!hold_active());

    set_estop_on(&h).await;
    assert!(hold_active(), "HTTP engage must raise the hold gate");
    report_project_degraded(&h, &project_id);
    let (st, off) = h
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{off}");
    assert!(
        !hold_active(),
        "HTTP release must lift the pause hold without drain confirmation"
    );

    mcp_estop(&h, true).await;
    assert!(hold_active(), "MCP engage must raise the hold gate");
    report_project_degraded(&h, &project_id);
    mcp_estop(&h, false).await;
    assert!(
        !hold_active(),
        "MCP release must lift the pause hold without drain confirmation"
    );

    h.finish().await;
}

#[tokio::test]
async fn respond_drops_the_wake_parked_for_a_queued_role_turn() {
    let h = Harness::start("respond-drain").await;
    let (alpha, _) = h.project("Alpha").await;
    let pm_sid = pm_session(&h, &alpha).await;
    let (st, first) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "SLOW_TURN first" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while h.call_count() < 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "first turn never launched"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (st, queued) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "queued behind slow turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{queued}");
    assert_eq!(parked_wakes(&h, &pm_sid), 1);

    let (st, responded) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/respond"),
            Some(json!({ "input": { "text": "manual response" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{responded}");
    assert_eq!(
        parked_wakes(&h, &pm_sid),
        0,
        "respond must drop wakes parked for queued turns"
    );
    let (st, _) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    h.wait_idle(&pm_sid, 3).await;
    h.finish().await;
}

#[tokio::test]
async fn explicit_target_project_id_stays_direct_even_with_pm_directive_prefix_and_consumes_confirm_once()
 {
    let h = Harness::start("mobile-wire-precedence").await;
    let (alpha1_id, _) = h.project("Alpha").await;
    let (alpha2_id, _) = h.project("Alpha").await;

    let (st, direct) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({
                "content": "/pm Other keep raw content on explicit target",
                "targetProjectId": alpha2_id,
                "requestId": "req-mobile-explicit-1"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{direct}");
    assert_eq!(direct["kind"], "delivered");
    assert_eq!(direct["projectId"], alpha2_id);
    let direct_sid = direct["sessionId"].as_str().expect("sessionId");
    assert!(!direct_sid.is_empty());

    let (st, amb) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({
                "content": "모바일 1회 확정 검증",
                "projectName": "Alpha",
                "requestId": "req-mobile-ambig-1"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{amb}");
    assert_eq!(amb["kind"], "ambiguous_project_target");
    let binding_id = amb["bindingId"].as_str().expect("bindingId");
    let cand1 = amb["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["projectId"] == alpha1_id)
        .expect("alpha1 candidate");
    let target_epoch = cand1["targetEpoch"].as_str().expect("targetEpoch");

    let (st, confirmed) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/home/project-request/{binding_id}/confirm"),
            Some(json!({
                "content": "모바일 1회 확정 검증",
                "targetProjectId": alpha1_id,
                "targetEpoch": target_epoch
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["kind"], "delivered");
    assert_eq!(confirmed["projectId"], alpha1_id);

    let (st_dup, dup_err) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/home/project-request/{binding_id}/confirm"),
            Some(json!({
                "content": "모바일 1회 확정 검증",
                "targetProjectId": alpha1_id,
                "targetEpoch": target_epoch
            })),
        )
        .await;
    assert_eq!(st_dup, StatusCode::CONFLICT, "{dup_err}");
    assert_eq!(dup_err["error"]["code"], "binding_not_pending");

    h.wait_idle(direct_sid, 1).await;
    h.wait_idle(
        confirmed["sessionId"]
            .as_str()
            .expect("confirmed sessionId"),
        1,
    )
    .await;
    h.finish().await;
}

#[tokio::test]
async fn home_mcp_triages_and_relays_only_to_existing_pms() {
    check_home_contracts("claude").await;
}

#[tokio::test]
async fn codex_home_mcp_triages_and_relays_only_to_existing_pms() {
    check_home_contracts("codex").await;
}

async fn check_home_contracts(provider: &str) {
    use af_desk_server::mcp_contract::{
        validate_codemode_tool_descriptor, validate_dual_payload_tool_call_result,
    };
    let h = Harness::start("home-mcp").await;
    let (project, _) = h.project("Alpha").await;
    let (other, _) = h.project("Beta").await;
    let pm = pm_session(&h, &project).await;
    let (status, role) = h
        .req(
            Method::POST,
            "/api/orchestration/orchestrator",
            Some(json!({"provider":provider})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{role}");
    assert_eq!(role["session"]["provider"], provider);
    report_project_degraded(&h, &project);
    fs::write(
        h.log_dir.join("home-targets.json"),
        json!({"1missing":other,"2existing":project,"3again":project,"4limit":project}).to_string(),
    )
    .unwrap();
    let (status, home) = h
        .req(
            Method::POST,
            "/api/orchestration/orchestrator/messages",
            Some(json!({"text":"  Review the current status\n"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{home}");
    h.wait_idle(home["sessionId"].as_str().unwrap(), 1).await;
    let record = h.call(1);
    let tools = record["tools"].as_array().expect("Home MCP tools");
    assert_eq!(tools.len(), 2);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        validate_codemode_tool_descriptor(tool, name).unwrap();
        let read = name == "get_all_status";
        assert_eq!(
            tool["annotations"],
            json!({"readOnlyHint":read,"idempotentHint":read,"destructiveHint":false,"openWorldHint":false})
        );
        for label in if read {
            vec!["status"]
        } else {
            vec!["1missing", "2existing", "3again", "4limit"]
        } {
            validate_dual_payload_tool_call_result(&record[label], &tool["outputSchema"], name)
                .unwrap();
        }
    }
    assert_eq!(
        record["status"]["structuredContent"]["schema"],
        "afdesk.fleet-triage/1"
    );
    assert_eq!(
        record["2existing"]["structuredContent"]["data"]["sessionId"],
        pm
    );
    assert_eq!(
        record["1missing"]["structuredContent"]["error"]["code"],
        "pm_not_running"
    );
    let rows = record["status"]["structuredContent"]["data"]["rows"]
        .as_array()
        .unwrap();
    assert!(
        rows.iter().any(|row| row["project_id"] == project),
        "{rows:?}"
    );
    assert_eq!(record["3again"]["structuredContent"]["data"]["turnNo"], 3);
    assert_eq!(
        record["4limit"]["structuredContent"]["error"]["code"],
        "turn_budget_exhausted"
    );
    h.wait_idle(&pm, 2).await;
    for idx in [2, 3] {
        let calls = h.call(idx);
        assert_eq!(calls["start_session"], "provenance_not_user");
        assert_eq!(calls["plan_slices"], "provenance_not_user");
    }
    assert!(
        h.server
            .state()
            .db
            .as_ref()
            .unwrap()
            .active_role_session_id("pm", Some(&other))
            .unwrap()
            .is_none()
    );
    h.finish().await;
}

#[tokio::test]
async fn cancel_hold_blocks_home_relay_to_existing_pm() {
    use af_desk_server::orchestration::fleet_projector::HoldMode;
    let h = Harness::start("home-cancel-hold").await;
    let (project, _) = h.project("Alpha").await;
    let pm = pm_session(&h, &project).await;
    fs::write(
        h.log_dir.join("home-targets.json"),
        json!({"held": project}).to_string(),
    )
    .unwrap();
    h.server
        .orchestration()
        .fleet
        .with_projector(|p| p.activate_global_hold(1, HoldMode::Cancel))
        .unwrap();
    let (status, home) = h
        .req(
            Method::POST,
            "/api/orchestration/orchestrator/messages",
            Some(json!({"text":"  Review the current status\n"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{home}");
    h.wait_idle(home["sessionId"].as_str().unwrap(), 1).await;
    assert_eq!(
        h.call(1)["held"]["structuredContent"]["error"]["code"],
        "global_hold_active"
    );
    let (_, detail) = h
        .req(Method::GET, &format!("/api/sessions/{pm}"), None)
        .await;
    assert!(detail["turns"].as_array().unwrap().is_empty(), "{detail}");
    h.finish().await;
}

#[tokio::test]
async fn home_bound_queued_pm_turn_rejects_edit_and_preserves_bound_prompt_on_delivery() {
    let h = Harness::start("home-bound-queue-edit").await;
    let (project, _) = h.project("Alpha").await;
    let pm = pm_session(&h, &project).await;

    let (st, first) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{pm}/messages"),
            Some(json!({ "text": "GATE_TURN hold pm" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{first}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !h.log_dir.join("call-1.json").exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for held PM turn 1"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (st, queued_resp) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({ "content": "ORIGINAL_BOUND_PROMPT", "projectName": "Alpha" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{queued_resp}");
    assert_eq!(queued_resp["kind"], "delivered", "{queued_resp}");
    assert_eq!(queued_resp["turn"]["status"], "queued", "{queued_resp}");
    let bound_turn_id = queued_resp["turn"]["turnId"]
        .as_str()
        .expect("bound turnId")
        .to_string();

    let (st, queue_list) = h
        .req(Method::GET, &format!("/api/sessions/{pm}/queue"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{queue_list}");
    let queued_msgs = queue_list["messages"].as_array().expect("messages");
    assert_eq!(queued_msgs.len(), 1, "{queue_list}");
    assert_eq!(queued_msgs[0]["id"], format!("turn-{bound_turn_id}"));
    assert_eq!(queued_msgs[0]["input"]["text"], "ORIGINAL_BOUND_PROMPT");
    assert_eq!(queued_msgs[0]["editable"], false);

    let (st, edit_err) = h
        .req(
            Method::PATCH,
            &format!("/api/sessions/{pm}/queue/turn-{bound_turn_id}"),
            Some(json!({ "text": "REWRITTEN_UNBOUND_PROMPT" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{edit_err}");
    assert_eq!(edit_err["error"]["code"], "bound_turn_immutable");

    let (st, second_resp) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({ "content": "SECOND_BOUND_TO_DELETE", "projectName": "Alpha" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{second_resp}");
    let second_turn_id = second_resp["turn"]["turnId"]
        .as_str()
        .expect("second turnId")
        .to_string();
    let (st, del_ok) = h
        .req(
            Method::DELETE,
            &format!("/api/sessions/{pm}/queue/turn-{second_turn_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_ok}");

    fs::write(h.log_dir.join("gate-release"), "go").expect("release gate");
    h.wait_idle(&pm, 2).await;
    assert_eq!(h.call_count(), 2);
    let call2 = h.call(2);
    let argv2 = call2["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(argv2.contains("ORIGINAL_BOUND_PROMPT"), "{argv2}");
    assert!(!argv2.contains("REWRITTEN_UNBOUND_PROMPT"), "{argv2}");
    assert!(!argv2.contains("SECOND_BOUND_TO_DELETE"), "{argv2}");
    h.finish().await;
}

#[tokio::test]
async fn archived_and_recreated_dup_candidate_rejects_stale_and_replacement_confirm_without_wake() {
    let h = Harness::start("ambiguous-archived-dup").await;
    let (dup_a, dup_a_epoch) = h.project("Dup").await;
    let (dup_b, _) = h.project("Dup").await;
    let content = "Fix the recreated dup target";

    let (st, card) = h
        .req(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({ "content": content, "projectName": "Dup" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{card}");
    assert_eq!(card["kind"], "ambiguous_project_target");
    assert_eq!(card["reason"], "multiple_matches");
    assert_eq!(card["wakes"], 0);
    let binding_id = card["bindingId"].as_str().expect("bindingId").to_string();
    let cand_a = card["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["projectId"] == dup_a)
        .expect("dup_a candidate");
    assert_eq!(cand_a["targetEpoch"], dup_a_epoch);

    let (st, archived) = h
        .req(Method::DELETE, &format!("/api/projects/{dup_a}"), None)
        .await;
    assert!(st.is_success(), "{archived}");

    let (dup_replacement, dup_replacement_epoch) = h.project("Dup").await;
    assert_ne!(dup_replacement, dup_a);
    assert_ne!(dup_replacement, dup_b);

    let confirm_path = format!("/api/orchestration/home/project-request/{binding_id}/confirm");
    let (st, stale) = h
        .req(
            Method::POST,
            &confirm_path,
            Some(json!({
                "content": content,
                "targetProjectId": dup_a,
                "targetEpoch": dup_a_epoch,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "target_epoch_mismatch");
    assert_eq!(h.call_count(), 0);
    let overview = h.role_sessions().await;
    assert!(overview["orchestrator"].is_null(), "{overview}");
    assert!(overview["pms"].get(&dup_a).is_none(), "{overview}");
    assert!(
        overview["pms"].get(&dup_replacement).is_none(),
        "{overview}"
    );
    assert!(
        overview["pms"].as_object().is_none_or(|m| m.is_empty()),
        "{overview}"
    );

    let (st, outsider) = h
        .req(
            Method::POST,
            &confirm_path,
            Some(json!({
                "content": content,
                "targetProjectId": dup_replacement,
                "targetEpoch": dup_replacement_epoch,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{outsider}");
    assert_eq!(outsider["error"]["code"], "target_not_candidate");
    assert_eq!(h.call_count(), 0);
    let overview = h.role_sessions().await;
    assert!(overview["orchestrator"].is_null(), "{overview}");
    assert!(overview["pms"].get(&dup_a).is_none(), "{overview}");
    assert!(
        overview["pms"].get(&dup_replacement).is_none(),
        "{overview}"
    );
    assert!(
        overview["pms"].as_object().is_none_or(|m| m.is_empty()),
        "{overview}"
    );

    h.finish().await;
}
