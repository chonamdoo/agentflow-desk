#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::mcp_contract::{
    dual_payload_tool_result, envelope_output_schema, err_tool_call_result, ok_tool_call_result,
    validate_codemode_output_schema, validate_codemode_tool_descriptor,
    validate_dual_payload_tool_call_result, validate_tool_call_result_envelope,
    validate_value_against_schema,
};
use af_desk_server::work_items::{
    MCP_ROLE_SESSION_WORK_ITEMS, MCP_TOOL_WORK_ITEMS_LIST, MCP_TOOL_WORK_ITEMS_TRANSITION,
    MCP_TOOL_WORK_ITEMS_UPSERT, mcp_work_item_tool_descriptors,
};
use af_skill_bundle::tree::sha256_lower_hex;
use af_skills_mcp::wire::SkillsWireState;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "codemode-contract-e2e-token-0123456789ab";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[test]
fn published_skills_discovery_and_verified_read_satisfy_codemode_contract() {
    let wire = SkillsWireState::from_embedded(None)
        .expect("published skill catalog")
        .with_page_size(1);
    let request = |method, params| {
        let reply = wire
            .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .expect("JSON-RPC response");
        reply
            .get("result")
            .unwrap_or_else(|| panic!("{reply}"))
            .clone()
    };
    let listing = request("tools/list", json!({}));
    let tools = listing["tools"].as_array().expect("descriptors");
    assert_eq!(tools.len(), 3);
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        validate_codemode_tool_descriptor(tool, name).expect("valid skill tool");
        assert_eq!(
            tool["annotations"],
            af_desk_server::mcp_contract::ToolAnnotations::read_only().to_json()
        );
    }
    let call = |name: &str, arguments| {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect(name);
        let result = request("tools/call", json!({"name":name,"arguments":arguments}));
        assert_eq!(result["isError"], false, "{result}");
        validate_dual_payload_tool_call_result(&result, &tool["outputSchema"], name)
            .expect("live result matches descriptor");
        result["structuredContent"].clone()
    };
    let mut page = call("skills_list", json!({}));
    assert!(page["nextCursor"].is_string());
    let mut seen = std::collections::BTreeSet::new();
    while let Some(cursor) = page["nextCursor"].as_str() {
        assert!(seen.insert(cursor.to_owned()), "repeated cursor {cursor}");
        page = call("skills_list", json!({"cursor":cursor}));
    }
    assert_eq!(page.get("nextCursor"), Some(&Value::Null));
    let unfiltered = call("search_skills", json!({"stacks":["rust"],"limit":1}));
    assert_eq!(unfiltered.get("query"), Some(&Value::Null));
    let search = call("search_skills", json!({"query":"tdd","limit":1}));
    assert_eq!(search["query"], "tdd");
    let hit = &search["skills"][0];
    let result = call(
        "skills_get",
        json!({"uri":hit["uri"],"expectedDigest":hit["digest"]}),
    );
    let body = result["skill"]["files"][0]["text"]
        .as_str()
        .expect("SKILL.md");
    assert_eq!(
        hit["digest"],
        format!("sha256:{}", sha256_lower_hex(body.as_bytes()))
    );
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-cm1-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

struct ChildServer {
    child: Child,
    port: u16,
    data_dir: PathBuf,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn http_req_with_bearer(
    port: u16,
    method: Method,
    path: &str,
    bearer: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), String> {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let body_bytes = match body {
        Some(v) => serde_json::to_vec(&v).expect("encode json"),
        None => Vec::new(),
    };
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {bearer}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");

    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| format!("send: {e}"))?;
    let status = resp.status();
    let collected = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("collect: {e}"))?
        .to_bytes();
    let parsed = if collected.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&collected)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&collected).into_owned()))
    };
    Ok((status, parsed))
}

async fn spawn_server_subprocess(
    root: &Path,
    fake_provider_bin: Option<&Path>,
    extra_env: &[(&str, Option<&str>)],
) -> ChildServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    cmd.env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token path"),
            "--lock-home",
            lock_home.to_str().expect("utf8 lock path"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(provider_bin) = fake_provider_bin {
        cmd.env("AFDESK_TEST_PROVIDER_BIN", provider_bin);
    }
    for (k, v) in extra_env {
        match v {
            Some(val) => {
                cmd.env(k, val);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }

    let mut child = cmd.spawn().expect("spawn af-desk-server subprocess");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut srv = ChildServer {
        child,
        port: 0,
        data_dir,
    };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok((status, _)) =
            http_req_with_bearer(srv.port, Method::GET, "/api/health", TEST_TOKEN, None).await
            && status == StatusCode::OK
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy on port {}",
            srv.port
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

fn write_mcp_probe_provider(path: &Path, probe: &str) {
    fs::copy(env!("CARGO_BIN_EXE_fake_provider"), path).unwrap();
    fs::write(
        path.with_extension("json"),
        json!({
            "provider":"probe", "probe":probe, "testToken":TEST_TOKEN,
            "responses":agy_measured_acp_responses()
        })
        .to_string(),
    )
    .unwrap();
}

#[tokio::test]
async fn live_room_records_identical_native_routes_from_all_providers() {
    let root = unique_temp_dir("room-native-routing");
    let cli = root.join("room-provider");
    write_mcp_probe_provider(&cli, "afdesk");
    let srv =
        spawn_server_subprocess(&root, Some(&cli), &[("AFDESK_AGY_PM_SANDBOX", Some("1"))]).await;
    let request =
        |method, path, body| http_req_with_bearer(srv.port, method, path, TEST_TOKEN, body);
    let models = [
        ("claude", "claude-sonnet-5-5"),
        ("codex", "gpt-6.2"),
        ("agy", "gemini-4-neon"),
    ];
    let allowlist: Vec<_> = models
        .iter()
        .map(|(provider, model)| json!({"provider":provider,"account":"default","model":model}))
        .collect();
    let (status, settings) = request(
        Method::PATCH,
        "/api/settings",
        Some(json!({"providers":{"allowlist":allowlist}})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{settings}");
    for (provider, model) in models {
        let (status,bot) = request(Method::POST, "/api/bots", Some(json!({"botId":provider,"slug":provider,"displayName":provider,"agentHarness":provider,"model":model}))).await.unwrap();
        assert_eq!(status, StatusCode::CREATED, "{bot}");
    }
    for (provider, _) in models {
        let room_id = format!("room-{provider}");
        let partner = if provider == "codex" {
            "claude"
        } else {
            "codex"
        };
        let (status, room) = request(Method::POST, "/api/rooms", Some(json!({"roomId":room_id,"name":room_id,"mode":"coordinator","coordinatorBotId":provider,"memberBotIds":[provider,partner]}))).await.unwrap();
        assert_eq!(status, StatusCode::CREATED, "{room}");
        let (status, sent) = http_req_with_bearer(
            srv.port,
            Method::POST,
            &format!("/api/bots/rooms/{room_id}/messages"),
            TEST_TOKEN,
            Some(json!({"content":"Request owner review"})),
        )
        .await
        .unwrap();
        assert!(status.is_success(), "{provider} {status} {sent}");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let (status, room) = http_req_with_bearer(
                srv.port,
                Method::GET,
                &format!("/api/rooms/{room_id}"),
                TEST_TOKEN,
                None,
            )
            .await
            .unwrap();
            assert_eq!(status, StatusCode::OK, "{room}");
            if room["state"] == "AWAITING_OWNER" {
                let message = room["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|message| message["senderBotId"] == provider)
                    .unwrap();
                let recorded: Value =
                    serde_json::from_str(message["content"].as_str().unwrap()).unwrap();
                assert_eq!(recorded["provider"], provider);
                let guidance = recorded["proposalGuidance"].as_str().unwrap();
                assert!(guidance.contains("the host moves any claim without valid evidence there"));
                assert!(guidance.contains(
                    "`conversation_ref` (`quote`: the owner's exact words from this conversation"
                ));
                let descriptor = &recorded["descriptor"];
                validate_codemode_tool_descriptor(descriptor, "room_route").unwrap();
                assert_eq!(recorded["result"]["isError"], false);
                validate_dual_payload_tool_call_result(
                    &recorded["result"],
                    &descriptor["outputSchema"],
                    "room_route",
                )
                .unwrap();
                break;
            }
            assert!(
                room["state"] != "COMPLETED" && tokio::time::Instant::now() < deadline,
                "{provider} {room}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
    drop(srv);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn live_server_harness_issue_records_redacted_evidence_only_when_enabled() {
    for provider in ["claude", "codex", "agy"] {
        for off in [false, true] {
            check_unattended_harness_tool(provider, off, false).await;
        }
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn sandboxed_agy_can_report_a_harness_issue_while_desk_port_is_blocked() {
    check_unattended_harness_tool("agy", false, true).await;
}

async fn check_unattended_harness_tool(provider: &str, off: bool, sandboxed: bool) {
    let root = unique_temp_dir("harness-issue");
    let cli = root.join("unattended-provider");
    write_mcp_probe_provider(&cli, "afdesk_harness");
    let srv = spawn_server_subprocess(
        &root,
        Some(&cli),
        &[
            ("AFDESK_B_OFF", off.then_some("1")),
            ("AFDESK_AGY_PM_SANDBOX", Some("1")),
        ],
    )
    .await;
    if sandboxed {
        let (status, settings) = http_req_with_bearer(
            srv.port,
            Method::PATCH,
            "/api/settings",
            TEST_TOKEN,
            Some(json!({"autonomy":{"unattendedCap":"read_only"}})),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{settings}");
        let config_path = cli.with_extension("json");
        let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        config["deskPort"] = json!(srv.port);
        fs::write(config_path, config.to_string()).unwrap();
    }
    let db = DeskDb::open(&srv.data_dir.join("agentflow.db"), Some(&migrations_dir())).unwrap();
    let post =
        |path, body| http_req_with_bearer(srv.port, Method::POST, path, TEST_TOKEN, Some(body));
    let (status, project) = post("/api/projects", json!({"name":"Harness test","path":root}))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"].as_str().unwrap();
    let (status, automation) = post("/api/automations",json!({"name":"Harness probe","enabled":true,"trigger":{"type":"manual"},"action":{"provider":provider,"type":"start_session","prompt":"Check the provider environment"},"target":{"projectId":project_id}})).await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{automation}");
    let path = format!(
        "/api/automations/{}/run",
        automation["id"].as_str().unwrap()
    );
    let (status, run) = http_req_with_bearer(
        srv.port,
        Method::POST,
        &path,
        TEST_TOKEN,
        Some(json!({"projectId":project_id})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{run}");
    let session_id = run["sessionId"].as_str().expect("background session");
    let path = format!("/api/sessions/{session_id}/snapshot");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let observed: Value = loop {
        let (status, snap) = http_req_with_bearer(srv.port, Method::GET, &path, TEST_TOKEN, None)
            .await
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{snap}");
        if let Some(text) = snap["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| &row["item"])
            .find(|item| item["kind"] == "assistant_message")
            .and_then(|item| item["text"].as_str())
            && let Ok(observed) = serde_json::from_str(text)
        {
            break observed;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{provider} off={off} {snap}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(observed["provider"], provider);
    let request = |method, params| {
        http_req_with_bearer(
            srv.port,
            Method::POST,
            "/mcp",
            TEST_TOKEN,
            Some(json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})),
        )
    };
    let (_, listing) = request("tools/list", json!({})).await.unwrap();
    let descriptor = listing["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "report_harness_issue");
    if off {
        assert!(descriptor.is_none());
        assert_eq!(observed, json!({"provider":provider}));
        let (_, call) = request(
            "tools/call",
            json!({"name":"report_harness_issue","arguments":{"category":"environment","summary":"Probe","evidence":"Disabled probe","tool_name":"provider_probe"}}),
        )
        .await
        .unwrap();
        assert_eq!(call["error"]["code"], -32602, "{call}");
        assert_eq!(
            call["error"]["message"],
            "Unknown tool: report_harness_issue"
        );
    }
    let events = db.list_events_after(0, 1000).unwrap();
    let records: Vec<_> = events
        .iter()
        .filter(|e| e.event_type == "self_improvement.harness_issue")
        .collect();
    if off {
        assert!(records.is_empty());
    } else {
        let descriptor = descriptor.expect("report tool");
        let port = observed["reportPort"].as_u64().expect("report port");
        assert_ne!(port, u64::from(srv.port));
        if sandboxed {
            assert_eq!(observed["deskConnectDenied"], true, "{observed}");
        }
        assert_eq!(observed["tools"], json!([descriptor]));
        assert_eq!(observed["denied"], "mcp_tool_not_allowed_for_scope");
        let call = &observed["call"];
        validate_codemode_tool_descriptor(descriptor, "report_harness_issue").unwrap();
        validate_dual_payload_tool_call_result(
            &call["result"],
            &descriptor["outputSchema"],
            "report_harness_issue",
        )
        .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].session_id.as_deref(), Some(session_id));
        assert_eq!(call["result"]["structuredContent"]["seq"], records[0].seq);
        assert_eq!(
            records[0].payload,
            json!({"category":"environment","summary":"CLI unavailable","evidence":"missing binary [REDACTED] [REDACTED]","tool_name":"provider_probe"})
        );
    }
    drop(db);
    drop(srv);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn live_server_work_items_mcp_satisfies_triprovider_codemode_contract() {
    let root = unique_temp_dir("live-work-items");
    let srv = spawn_server_subprocess(&root, None, &[]).await;

    let (st_sess, sess_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": root.to_str().expect("utf8 root"),
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st_sess, StatusCode::CREATED, "sess_resp={sess_resp}");
    let session_id = sess_resp["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let scoped_token = "cm1-scoped-work-items-token-0123456789";
    let db = DeskDb::open(&srv.data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    db.issue_mcp_token(scoped_token, MCP_ROLE_SESSION_WORK_ITEMS, &session_id, None)
        .expect("issue scoped mcp token");
    drop(db);

    let (st_init, init_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        scoped_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-11-25" }
        })),
    )
    .await
    .expect("mcp initialize");
    assert_eq!(st_init, StatusCode::OK, "init={init_resp}");

    let (st_list, tools_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        scoped_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        })),
    )
    .await
    .expect("mcp tools/list");
    assert_eq!(st_list, StatusCode::OK, "tools_list={tools_resp}");

    let tools = tools_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(tools.len(), 3);

    let mut output_schemas: HashMap<String, Value> = HashMap::new();
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        validate_codemode_tool_descriptor(tool, name)
            .unwrap_or_else(|err| panic!("live tool descriptor {name} failed contract: {err}"));
        output_schemas.insert(name.to_string(), tool["outputSchema"].clone());
    }

    let list_desc = tools
        .iter()
        .find(|t| t["name"] == MCP_TOOL_WORK_ITEMS_LIST)
        .expect("list descriptor");
    assert_eq!(
        list_desc["annotations"],
        json!({
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        })
    );
    let upsert_desc = tools
        .iter()
        .find(|t| t["name"] == MCP_TOOL_WORK_ITEMS_UPSERT)
        .expect("upsert descriptor");
    assert_eq!(
        upsert_desc["annotations"],
        json!({
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false,
        })
    );
    let transition_desc = tools
        .iter()
        .find(|t| t["name"] == MCP_TOOL_WORK_ITEMS_TRANSITION)
        .expect("transition descriptor");
    assert_eq!(
        transition_desc["annotations"],
        json!({
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false,
        })
    );

    let (st_single, single_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        scoped_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": MCP_TOOL_WORK_ITEMS_UPSERT,
                "arguments": {
                    "id": "wi-single",
                    "originTurnSeq": 1,
                    "title": "Single strict item",
                    "verbatimConstraint": "Must pass dual payload check"
                }
            }
        })),
    )
    .await
    .expect("single upsert");
    assert_eq!(st_single, StatusCode::OK, "single_resp={single_resp}");
    validate_dual_payload_tool_call_result(
        &single_resp["result"],
        &output_schemas[MCP_TOOL_WORK_ITEMS_UPSERT],
        "live_upsert_single",
    )
    .expect("single upsert must match live outputSchema with dual payload");
    assert_eq!(single_resp["result"]["isError"], json!(false));

    let (st_batch, batch_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        scoped_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": MCP_TOOL_WORK_ITEMS_UPSERT,
                "arguments": {
                    "items": [
                        { "id": "wi-b1", "originTurnSeq": 1, "title": "Batch item 1" },
                        { "id": "wi-b2", "originTurnSeq": 2, "title": "Batch item 2", "status": "blocked" }
                    ]
                }
            }
        })),
    )
    .await
    .expect("batch upsert");
    assert_eq!(st_batch, StatusCode::OK, "batch_resp={batch_resp}");
    validate_dual_payload_tool_call_result(
        &batch_resp["result"],
        &output_schemas[MCP_TOOL_WORK_ITEMS_UPSERT],
        "live_upsert_batch",
    )
    .expect("batch upsert must match live outputSchema with dual payload");
    assert_eq!(
        batch_resp["result"]["structuredContent"]["createdCount"],
        json!(2)
    );

    let (st_trans, trans_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        scoped_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": MCP_TOOL_WORK_ITEMS_TRANSITION,
                "arguments": {
                    "itemId": "wi-b1",
                    "status": "in_progress"
                }
            }
        })),
    )
    .await
    .expect("transition work item");
    assert_eq!(st_trans, StatusCode::OK, "trans_resp={trans_resp}");
    validate_dual_payload_tool_call_result(
        &trans_resp["result"],
        &output_schemas[MCP_TOOL_WORK_ITEMS_TRANSITION],
        "live_transition",
    )
    .expect("transition must match live outputSchema with dual payload");

    let (st_done, done_resp) = http_req_with_bearer(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{session_id}/work-items/wi-single"),
        TEST_TOKEN,
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "user_confirmed"
        })),
    )
    .await
    .expect("human marks verified_done");
    assert_eq!(st_done, StatusCode::OK, "done_resp={done_resp}");

    let (st_list_call, list_call_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        scoped_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": MCP_TOOL_WORK_ITEMS_LIST,
                "arguments": {}
            }
        })),
    )
    .await
    .expect("list work items");
    assert_eq!(st_list_call, StatusCode::OK, "list_call={list_call_resp}");
    validate_dual_payload_tool_call_result(
        &list_call_resp["result"],
        &output_schemas[MCP_TOOL_WORK_ITEMS_LIST],
        "live_list",
    )
    .expect("list including verified_done must match live outputSchema with dual payload");

    let unknown_arg_cases = [
        (7, MCP_TOOL_WORK_ITEMS_LIST, json!({ "bogus": 1 })),
        (
            8,
            MCP_TOOL_WORK_ITEMS_UPSERT,
            json!({ "title": "Injected project", "projectId": "other-project" }),
        ),
        (
            9,
            MCP_TOOL_WORK_ITEMS_UPSERT,
            json!({
                "items": [
                    { "title": "Batch bogus", "bogus": true }
                ]
            }),
        ),
        (
            10,
            MCP_TOOL_WORK_ITEMS_UPSERT,
            json!({ "title": "Sneaky evidence", "status": "open", "evidenceRef": "injected" }),
        ),
        (
            11,
            MCP_TOOL_WORK_ITEMS_TRANSITION,
            json!({
                "itemId": "wi-b1",
                "status": "blocked",
                "verbatimConstraint": "undeclared"
            }),
        ),
    ];
    for (req_id, tool_name, arguments) in unknown_arg_cases {
        let (st_bad, bad_resp) = http_req_with_bearer(
            srv.port,
            Method::POST,
            "/mcp",
            scoped_token,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {
                    "name": tool_name,
                    "arguments": arguments
                }
            })),
        )
        .await
        .expect("unknown key mcp call");
        assert_eq!(
            st_bad,
            StatusCode::OK,
            "unknown key must return JSON-RPC error envelope for {tool_name}: {bad_resp}"
        );
        assert_eq!(
            bad_resp["error"]["code"],
            json!(-32602),
            "unknown key must use JSON-RPC invalid params (-32602) for {tool_name}: {bad_resp}"
        );
        assert_eq!(
            bad_resp["error"]["data"]["code"],
            json!("unknown_mcp_argument"),
            "unexpected error code for {tool_name}: {bad_resp}"
        );
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn class_a_six_disable_to_fail_mutation_proofs() {
    let descriptors = mcp_work_item_tool_descriptors();
    let list_desc = descriptors
        .iter()
        .find(|d| d["name"] == MCP_TOOL_WORK_ITEMS_LIST)
        .expect("list descriptor");
    validate_codemode_tool_descriptor(list_desc, "baseline_list")
        .expect("baseline work_items.list descriptor must pass");

    let mut m1_open_nested = list_desc["outputSchema"].clone();
    m1_open_nested
        .pointer_mut("/properties/workItems/items")
        .and_then(Value::as_object_mut)
        .expect("nested workItems.items object")
        .remove("additionalProperties");
    assert!(
        validate_codemode_output_schema(&m1_open_nested, "m1_open_nested").is_err(),
        "Mutation 1 failed: nested object without additionalProperties:false must be rejected"
    );

    let mut m2_missing_required = list_desc["outputSchema"].clone();
    m2_missing_required["required"]
        .as_array_mut()
        .expect("required array")
        .pop();
    assert!(
        validate_codemode_output_schema(&m2_missing_required, "m2_missing_required").is_err(),
        "Mutation 2a failed: outputSchema missing a property in required must be rejected"
    );
    let missing_runtime_key = json!({ "sessionId": "s-1" });
    assert!(
        validate_value_against_schema(
            &list_desc["outputSchema"],
            &missing_runtime_key,
            "m2_runtime_missing"
        )
        .is_err(),
        "Mutation 2b failed: runtime payload missing required key must be rejected"
    );

    let valid_list_result =
        dual_payload_tool_result(json!({ "sessionId": "s-1", "workItems": [] }), false);
    validate_dual_payload_tool_call_result(
        &valid_list_result,
        &list_desc["outputSchema"],
        "m3_baseline",
    )
    .expect("baseline list CallToolResult must pass");
    let m3_extra_key = dual_payload_tool_result(
        json!({
            "sessionId": "s-1",
            "workItems": [],
            "undeclaredSecretLeak": "should-fail"
        }),
        false,
    );
    assert!(
        validate_dual_payload_tool_call_result(
            &m3_extra_key,
            &list_desc["outputSchema"],
            "m3_extra_key"
        )
        .is_err(),
        "Mutation 3 failed: extra undeclared handler key must be rejected"
    );

    let envelope_schema = envelope_output_schema(
        "afdesk.cm1-proof/1",
        json!({
            "type": "object",
            "properties": {
                "status": { "type": "string", "minLength": 1 }
            },
            "required": ["status"],
            "additionalProperties": false
        }),
    );
    let baseline_ok = ok_tool_call_result("afdesk.cm1-proof/1", json!({ "status": "ready" }));
    let baseline_err = err_tool_call_result(
        "afdesk.cm1-proof/1",
        "scope_denied",
        "project is outside bot scope",
    );
    validate_tool_call_result_envelope(&baseline_ok, &envelope_schema, "m4_baseline_ok")
        .expect("baseline ok envelope must pass");
    validate_tool_call_result_envelope(&baseline_err, &envelope_schema, "m4_baseline_err")
        .expect("baseline error envelope must pass");

    let mut m4_missing_structured = baseline_err.clone();
    m4_missing_structured
        .as_object_mut()
        .expect("result object")
        .remove("structuredContent");
    assert!(
        validate_tool_call_result_envelope(
            &m4_missing_structured,
            &envelope_schema,
            "m4_missing_structured"
        )
        .is_err(),
        "Mutation 4 failed: isError=true without structuredContent must be rejected"
    );

    let mut m5_ok_with_is_error_true = baseline_ok.clone();
    m5_ok_with_is_error_true["isError"] = json!(true);
    assert!(
        validate_tool_call_result_envelope(
            &m5_ok_with_is_error_true,
            &envelope_schema,
            "m5_ok_err_true"
        )
        .is_err(),
        "Mutation 5a failed: ok=true with isError=true must be rejected"
    );
    let mut m5_err_with_is_error_false = baseline_err.clone();
    m5_err_with_is_error_false["isError"] = json!(false);
    assert!(
        validate_tool_call_result_envelope(
            &m5_err_with_is_error_false,
            &envelope_schema,
            "m5_err_err_false"
        )
        .is_err(),
        "Mutation 5b failed: ok=false with isError=false must be rejected"
    );
    let m5_ok_with_null_data = dual_payload_tool_result(
        json!({
            "schema": "afdesk.cm1-proof/1",
            "ok": true,
            "error": Value::Null,
            "data": Value::Null
        }),
        false,
    );
    assert!(
        validate_tool_call_result_envelope(
            &m5_ok_with_null_data,
            &envelope_schema,
            "m5_ok_null_data"
        )
        .is_err(),
        "Mutation 5c failed: ok=true with data=null must be rejected"
    );

    let mut m6_missing_annotations = list_desc.clone();
    m6_missing_annotations
        .as_object_mut()
        .expect("descriptor object")
        .remove("annotations");
    assert!(
        validate_codemode_tool_descriptor(&m6_missing_annotations, "m6_missing_annotations")
            .is_err(),
        "Mutation 6a failed: descriptor without annotations must be rejected"
    );
    let mut m6_missing_hint = list_desc.clone();
    m6_missing_hint["annotations"]
        .as_object_mut()
        .expect("annotations object")
        .remove("openWorldHint");
    assert!(
        validate_codemode_tool_descriptor(&m6_missing_hint, "m6_missing_hint").is_err(),
        "Mutation 6b failed: descriptor missing openWorldHint must be rejected"
    );
}

fn agy_probe_measurement() -> Value {
    let evidence_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/evidence/w7c-tier2-live/agy-probe-measurement.json");
    let raw = fs::read_to_string(&evidence_path).expect("read agy probe measurement");
    serde_json::from_str(&raw).expect("parse agy probe measurement")
}

fn agy_measured_acp_responses() -> Value {
    let evidence = agy_probe_measurement();
    let messages = evidence["acp_promptless"]["messages"]
        .as_array()
        .expect("measured acp messages");
    let initialize = messages[0]["result"].clone();
    assert_eq!(
        initialize["agentCapabilities"]["mcpCapabilities"]["http"],
        json!(true),
        "measured agy agentCapabilities must advertise http MCP: {initialize}"
    );
    json!({
        "initialize": initialize,
        "session/new": messages[1]["result"].clone(),
        "session/set_config_option": messages[2]["result"].clone(),
    })
}

fn write_recording_fake_provider(
    root: &Path,
    provider: &str,
    fetch_skill: bool,
) -> (PathBuf, PathBuf) {
    let record_path = root.join(format!("{provider}-record.json"));
    let responses = (provider == "agy").then(agy_measured_acp_responses);
    let path = root.join("bin").join(provider);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_fake_provider"), &path).unwrap();
    fs::write(
        path.with_extension("json"),
        json!({
            "provider":provider,"fetch":fetch_skill,"record":record_path,"responses":responses
        })
        .to_string(),
    )
    .unwrap();
    (path, record_path)
}

async fn wait_for_record_file(path: &Path) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if path.is_file() {
            let content = fs::read_to_string(path).expect("read provider record");
            let record: Value = serde_json::from_str(&content).expect("parse provider record");
            assert!(
                record.get("skillFetchError").is_none(),
                "skill fetch failed: {}",
                record["skillFetchError"]
            );
            return record;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for recorded provider payload {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

const WORK_ITEMS_MCP_SERVER: &str = "afdesk_work_items";
const CODE_MODE_ARGS: [&str; 3] = ["--no-daemon", "code_mode", "code_mode_only"];

#[derive(Debug, PartialEq, Eq)]
struct ProviderTurnPayload {
    argv: Vec<String>,
    stdin: Vec<String>,
    mcp_configs: Vec<String>,
}

fn work_item_tool_names() -> [&'static str; 3] {
    [
        MCP_TOOL_WORK_ITEMS_LIST,
        MCP_TOOL_WORK_ITEMS_UPSERT,
        MCP_TOOL_WORK_ITEMS_TRANSITION,
    ]
}

fn record_strings(record: &Value, key: &str) -> Vec<String> {
    record[key]
        .as_array()
        .unwrap_or_else(|| panic!("record {key} array: {record}"))
        .iter()
        .map(|v| v.as_str().expect("record string").to_string())
        .collect()
}

fn bearer_tokens(text: &str) -> Vec<String> {
    text.match_indices("Bearer ")
        .map(|(idx, marker)| {
            text[idx + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect::<String>()
        })
        .filter(|token| !token.is_empty())
        .collect()
}

fn normalize_provider_record(
    record: &Value,
    root: &Path,
    port: u16,
    session_id: &str,
) -> ProviderTurnPayload {
    let configs = record["mcpConfigs"].as_array().expect("record mcpConfigs");
    let mut replacements: Vec<(String, String)> = configs
        .iter()
        .enumerate()
        .map(|(idx, cfg)| {
            (
                cfg["path"].as_str().expect("mcp config path").to_string(),
                format!("<MCP_CONFIG_{idx}>"),
            )
        })
        .collect();
    let canonical_root = fs::canonicalize(root).expect("canonicalize root");
    replacements.push((canonical_root.display().to_string(), "<ROOT>".to_string()));
    replacements.push((root.display().to_string(), "<ROOT>".to_string()));
    replacements.push((format!("127.0.0.1:{port}"), "127.0.0.1:<PORT>".to_string()));
    replacements.push((session_id.to_string(), "<SESSION_ID>".to_string()));
    let raw = record.to_string();
    for token in bearer_tokens(&raw) {
        replacements.push((token, "<TOKEN>".to_string()));
    }
    let normalize = |text: &str| {
        replacements
            .iter()
            .fold(text.to_string(), |acc, (from, to)| acc.replace(from, to))
    };
    ProviderTurnPayload {
        argv: record_strings(record, "argv")
            .iter()
            .map(|a| normalize(a))
            .collect(),
        stdin: record_strings(record, "stdin")
            .iter()
            .map(|l| normalize(l))
            .collect(),
        mcp_configs: configs
            .iter()
            .map(|cfg| normalize(cfg["content"].as_str().expect("mcp config content")))
            .collect(),
    }
}

fn flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    argv.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn assert_claude_receives_work_items_mcp(tag: &str, record: &Value) {
    let argv = record_strings(record, "argv");
    assert!(
        argv.iter().any(|a| a == "--strict-mcp-config"),
        "{tag}: claude must run with --strict-mcp-config: {argv:?}"
    );
    let config_path = flag_value(&argv, "--mcp-config")
        .unwrap_or_else(|| panic!("{tag}: claude must receive --mcp-config: {argv:?}"));
    let config_entry = record["mcpConfigs"]
        .as_array()
        .expect("mcpConfigs")
        .iter()
        .find(|cfg| cfg["path"] == config_path)
        .unwrap_or_else(|| panic!("{tag}: recorded config for {config_path}: {record}"));
    let config: Value = serde_json::from_str(config_entry["content"].as_str().expect("content"))
        .expect("parse claude mcp config");
    let server = &config["mcpServers"][WORK_ITEMS_MCP_SERVER];
    assert_eq!(server["type"], json!("http"), "{tag}: {config}");
    assert!(
        server["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("http://127.0.0.1:") && url.ends_with("/mcp")),
        "{tag}: claude work items MCP url: {config}"
    );
    assert!(
        server["headers"]["Authorization"]
            .as_str()
            .is_some_and(|auth| auth.starts_with("Bearer ")),
        "{tag}: claude work items MCP bearer header: {config}"
    );
    let allowed = flag_value(&argv, "--allowedTools")
        .unwrap_or_else(|| panic!("{tag}: claude must receive --allowedTools: {argv:?}"));
    for tool in work_item_tool_names() {
        let qualified = format!("mcp__{WORK_ITEMS_MCP_SERVER}__{}", tool.replace('.', "_"));
        assert!(
            allowed.split(',').any(|entry| entry == qualified),
            "{tag}: claude --allowedTools must include {qualified}: {allowed}"
        );
    }
}

fn assert_codex_receives_work_items_mcp(tag: &str, record: &Value) {
    let argv = record_strings(record, "argv");
    let url_key = format!("mcp_servers.{WORK_ITEMS_MCP_SERVER}.url=");
    assert!(
        argv.iter().any(|a| a.starts_with(&url_key)),
        "{tag}: codex must receive {url_key}: {argv:?}"
    );
    let tools_key = format!("mcp_servers.{WORK_ITEMS_MCP_SERVER}.enabled_tools=");
    let enabled = argv
        .iter()
        .find(|a| a.starts_with(&tools_key))
        .unwrap_or_else(|| panic!("{tag}: codex must receive {tools_key}: {argv:?}"));
    for tool in work_item_tool_names() {
        assert!(
            enabled.contains(&format!("\"{tool}\"")),
            "{tag}: codex enabled_tools must include {tool}: {enabled}"
        );
    }
}

fn acp_requests(record: &Value) -> Vec<Value> {
    record_strings(record, "stdin")
        .iter()
        .map(|line| serde_json::from_str(line).expect("parse acp line"))
        .collect()
}

fn assert_agy_receives_work_items_mcp(tag: &str, record: &Value) {
    let requests = acp_requests(record);
    let session_new = requests
        .iter()
        .find(|msg| msg["method"] == "session/new")
        .unwrap_or_else(|| panic!("{tag}: agy must receive session/new: {record}"));
    let servers = session_new["params"]["mcpServers"]
        .as_array()
        .unwrap_or_else(|| panic!("{tag}: session/new mcpServers: {session_new}"));
    let server = servers
        .iter()
        .find(|s| s["name"] == WORK_ITEMS_MCP_SERVER)
        .unwrap_or_else(|| {
            panic!("{tag}: agy must receive {WORK_ITEMS_MCP_SERVER}: {session_new}")
        });
    assert_eq!(server["type"], json!("http"), "{tag}: {server}");
    assert!(
        server["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("http://127.0.0.1:") && url.ends_with("/mcp")),
        "{tag}: agy work items MCP url: {server}"
    );
    assert!(
        server["headers"]
            .as_array()
            .is_some_and(
                |headers| headers.iter().any(|h| h["name"] == "Authorization"
                    && h["value"]
                        .as_str()
                        .is_some_and(|v| v.starts_with("Bearer ")))
            ),
        "{tag}: agy work items MCP bearer header: {server}"
    );
    let eager = session_new["params"]["_meta"]["antigravity"]["eagerMcpServers"]
        .as_array()
        .unwrap_or_else(|| panic!("{tag}: eagerMcpServers: {session_new}"));
    assert!(
        eager.iter().any(|name| name == WORK_ITEMS_MCP_SERVER),
        "{tag}: agy eagerMcpServers must include {WORK_ITEMS_MCP_SERVER}: {session_new}"
    );
    assert!(
        requests.iter().any(|msg| msg["method"] == "session/prompt"),
        "{tag}: agy must receive session/prompt: {record}"
    );
}

fn assert_no_code_mode_args(tag: &str, payload: &ProviderTurnPayload) {
    for pair in payload.argv.windows(2) {
        assert!(
            !(pair[0] == "--enable" && pair[1].starts_with("code_mode")),
            "{tag}: --enable code mode must never be injected: {:?}",
            payload.argv
        );
    }
    for arg in &payload.argv {
        assert!(
            !CODE_MODE_ARGS.contains(&arg.as_str()),
            "{tag}: code mode argument {arg} must never be injected: {:?}",
            payload.argv
        );
    }
    for line in payload.stdin.iter().chain(&payload.mcp_configs) {
        assert!(
            !line.contains("code_mode") && !line.contains("--no-daemon"),
            "{tag}: code mode must never reach the provider payload: {line}"
        );
    }
}

async fn send_provider_task(root: &Path, srv: &ChildServer, provider: &str, task: &str) -> String {
    let (st_sess, sess) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "provider": provider,
            "role": "worker",
            "cwd": root.to_str().expect("utf8 root"),
        })),
    )
    .await
    .expect("create provider session");
    assert_eq!(st_sess, StatusCode::CREATED, "{provider}: sess={sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let (st_msg, msg) = http_req_with_bearer(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        TEST_TOKEN,
        Some(json!({ "text": task })),
    )
    .await
    .expect("send message");
    assert!(
        st_msg.is_success(),
        "{provider}: send message failed: {st_msg} {msg}"
    );
    sid
}

async fn capture_provider_turn(
    provider: &str,
    tag: &str,
    extra_env: &[(&str, Option<&str>)],
) -> ProviderTurnPayload {
    let root = unique_temp_dir(&format!("p2-{provider}-{tag}"));
    let (fake_provider, record_path) = write_recording_fake_provider(&root, provider, false);
    let srv = spawn_server_subprocess(&root, Some(&fake_provider), extra_env).await;

    let sid = send_provider_task(&root, &srv, provider, "Check open work items").await;
    let record = wait_for_record_file(&record_path).await;
    let label = format!("{provider} {tag}");
    match provider {
        "claude" => assert_claude_receives_work_items_mcp(&label, &record),
        "codex" => assert_codex_receives_work_items_mcp(&label, &record),
        "agy" => assert_agy_receives_work_items_mcp(&label, &record),
        other => panic!("unsupported provider {other}"),
    }
    let normalized = normalize_provider_record(&record, &root, srv.port, &sid);
    assert_no_code_mode_args(&label, &normalized);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
    normalized
}

#[tokio::test]
async fn delegated_read_only_bot_fetches_its_pinned_skill() {
    let root = unique_temp_dir("delegated-skill");
    let af_bin = Path::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
    let (planner, record_path) = write_recording_fake_provider(&root, "planner", true);
    let srv = spawn_server_subprocess(&root, Some(&planner), &[("AF_BIN", af_bin.to_str())]).await;
    let request =
        |method, path, body| http_req_with_bearer(srv.port, method, path, TEST_TOKEN, Some(body));
    let (status, result) = request(
        Method::PATCH,
        "/api/settings",
        json!({"providers":{"allowlist":[
            {"provider":"codex","account":"default","model":"gpt-6.2"},
            {"provider":"claude","account":"default","model":"claude-sonnet-5-5"}
        ]}}),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{result}");
    let (status, bot) = request(Method::POST, "/api/bots", json!({
        "botId":"review", "slug":"review", "displayName":"Review", "agentHarness":"codex", "model":"gpt-6.2", "toolProfile":"read_only_explorer",
        "subagentConfig":{"mode":"manual","subAgents":[{"harness":"claude","model":"claude-sonnet-5-5","role":"reviewer"}]}
    })).await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{bot}");
    let release = af_skill_bundle::registry::find_reviewed_release("tdd", "1.0.0")
        .unwrap()
        .unwrap();
    let (status, installed) = request(
        Method::POST,
        "/api/bots/review/skills/install-release",
        json!({"id":"tdd","version":"1.0.0","expectedTreeSha256":release.release.tree.sha256}),
    )
    .await
    .unwrap();
    assert!(status.is_success(), "{status} {installed}");
    let (status, sent) = request(
        Method::POST,
        "/api/bots/review/messages",
        json!({"content":"Delegate the review"}),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let record = wait_for_record_file(&record_path).await;
    let payload = record.to_string();
    assert!(payload.contains("Inspect the pinned release") && payload.contains("max_depth=1"));
    assert!(payload.contains("<<<skill-mcp tdd "));
    assert!(
        !payload.contains(
            release
                .parsed
                .instructions_md
                .trim_start()
                .lines()
                .next()
                .unwrap()
        )
    );
    assert_eq!(
        record["fetchedDigest"],
        sha256_lower_hex(release.raw_skill_md)
    );
    drop(srv);
    fs::remove_dir_all(root).expect("remove delegated test server directory");
}

#[tokio::test]
async fn provider_sessions_fetch_lazy_skill_and_omit_class_b_when_disabled() {
    use af_desk_server::agent_instructions::{
        AUTO_SKILLS_REMINDER_HEADER, AUTO_SKILLS_SECTION_HEADER,
    };
    let release = af_skill_bundle::registry::find_reviewed_release("tdd", "1.0.0")
        .unwrap()
        .unwrap();
    let digest = sha256_lower_hex(release.raw_skill_md);
    let body_heading = release
        .parsed
        .instructions_md
        .trim_start()
        .lines()
        .next()
        .unwrap();
    for provider in ["claude", "codex", "agy"] {
        for off in [false, true] {
            let root = unique_temp_dir(provider);
            let af_bin = Path::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
            fs::write(
                root.join("Cargo.toml"),
                "[package]\nname = \"example\"\nversion = \"1.0.0\"\n",
            )
            .unwrap();
            let (fake_provider, record_path) = write_recording_fake_provider(&root, provider, true);
            let env = [
                ("AF_BIN", af_bin.to_str()),
                ("AFDESK_B_OFF", off.then_some("1")),
            ];
            let srv = spawn_server_subprocess(&root, Some(&fake_provider), &env).await;
            let task = "Implement a Rust parser with tdd unit tests";
            send_provider_task(&root, &srv, provider, task).await;
            let record = wait_for_record_file(&record_path).await;
            let payload = record.to_string();
            assert!(payload.contains(task), "{provider}");
            assert!(!payload.contains(body_heading), "{provider} eager tdd body");
            if off {
                assert_eq!(record.get("skillServer"), Some(&Value::Null), "{provider}");
                assert!(record.get("fetchedDigest").is_none());
                for marker in [
                    "<<<skill-mcp ",
                    AUTO_SKILLS_SECTION_HEADER,
                    AUTO_SKILLS_REMINDER_HEADER,
                    "coding-and-review-principles@sha256:",
                ] {
                    assert!(!payload.contains(marker), "{provider} injected {marker}");
                }
            } else {
                assert!(
                    payload.contains("<<<skill-mcp tdd "),
                    "{provider} lazy index"
                );
                assert!(
                    payload.contains("coding-and-review-principles@sha256:"),
                    "{provider} mandatory skill"
                );
                assert_eq!(
                    record["fetchedDigest"], digest,
                    "{provider} verified MCP fetch"
                );
            }
            drop(srv);
            fs::remove_dir_all(root).expect("remove test server directory");
        }
    }
}

async fn assert_provider_payload_ignores_removed_code_mode_env(provider: &str) {
    let env_key = ["AFDESK", "CODEX", "CODE", "MODE"].join("_");
    let class_b_off_env = af_desk_server::mcp_schema_compat::CLASS_B_OFF_ENV;
    for class_b_off in [None, Some("1")] {
        let group = if class_b_off.is_some() {
            "b-off"
        } else {
            "b-on"
        };
        let baseline = capture_provider_turn(
            provider,
            &format!("{group}-unset"),
            &[(class_b_off_env, class_b_off), (env_key.as_str(), None)],
        )
        .await;
        for env_val in ["code_mode", "code_mode_only"] {
            let payload = capture_provider_turn(
                provider,
                &format!("{group}-{env_val}"),
                &[
                    (class_b_off_env, class_b_off),
                    (env_key.as_str(), Some(env_val)),
                ],
            )
            .await;
            assert_eq!(
                payload, baseline,
                "{provider} {group}: payload with {env_key}={env_val} must be byte-identical to the unset baseline"
            );
        }
    }
}

#[tokio::test]
async fn claude_turn_argv_matches_baseline_regardless_of_removed_code_mode_env() {
    assert_provider_payload_ignores_removed_code_mode_env("claude").await;
}

#[tokio::test]
async fn codex_turn_argv_matches_baseline_regardless_of_removed_code_mode_env() {
    assert_provider_payload_ignores_removed_code_mode_env("codex").await;
}

#[tokio::test]
async fn agy_acp_payload_matches_baseline_regardless_of_removed_code_mode_env() {
    assert_provider_payload_ignores_removed_code_mode_env("agy").await;
}

#[test]
fn agy_fake_replays_measured_agent_capabilities() {
    let evidence = agy_probe_measurement();
    let measured = &evidence["acp_promptless"]["messages"][0]["result"]["agentCapabilities"];
    let replayed = agy_measured_acp_responses();
    assert_eq!(
        &replayed["initialize"]["agentCapabilities"], measured,
        "fake agy must replay the measured agentCapabilities verbatim"
    );
    assert_eq!(evidence["version"]["stdout"], json!("1.5.26\n"));
    assert_eq!(measured["mcpCapabilities"]["http"], json!(true));
}
