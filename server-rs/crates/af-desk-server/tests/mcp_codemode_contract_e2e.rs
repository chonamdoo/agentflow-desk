#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "codemode-contract-e2e-token-0123456789ab";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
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
    let mut cmd = Command::new(bin);
    cmd.env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .env_remove("AFDESK_CODEX_CODE_MODE")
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

fn write_recording_fake_codex(root: &Path) -> (PathBuf, PathBuf) {
    let args_file = root.join("codex-argv.txt");
    let script_path = root.join("bin/codex");
    let script = format!(
        r#"#!/bin/sh
set -eu
ARGS_FILE="{args_file}"
: > "$ARGS_FILE.tmp"
for arg in "$@"; do
  printf '%s\n' "$arg" >> "$ARGS_FILE.tmp"
done
mv "$ARGS_FILE.tmp" "$ARGS_FILE"
printf '{{"type":"thread.started","thread_id":"fake-codex-thread-1"}}\n'
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"ok-from-fake-codex"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":120,"cached_input_tokens":0,"output_tokens":12}}}}\n'
"#,
        args_file = args_file.display()
    );
    write_executable(&script_path, &script);
    (script_path, args_file)
}

async fn wait_for_args_file(path: &Path) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if path.is_file() {
            let content = fs::read_to_string(path).expect("read argv file");
            return content.lines().map(ToString::to_string).collect();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for recorded argv file {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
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

mod codex_code_mode_class_b_tests {
    use std::fs;

    use af_desk_server::codex_code_mode::{
        CLASS_B_OFF_ENV, CODEX_CODE_MODE_ENV, CODEX_NO_DAEMON_ARG, UNSHIP_TRIGGER,
        apply_codex_code_mode_args_with_env, resolve_codex_code_mode_args_with_env,
    };
    use af_desk_server::providers::CodexCodeModeExperiment;
    use http::{Method, StatusCode};
    use serde_json::json;

    use super::{
        TEST_TOKEN, http_req_with_bearer, spawn_server_subprocess, unique_temp_dir,
        wait_for_args_file, write_recording_fake_codex,
    };

    #[tokio::test]
    async fn live_server_codex_code_mode_respects_opt_in_and_class_b_off_passthrough() {
        let root_on = unique_temp_dir("live-codex-on");
        let (fake_codex_on, args_file_on) = write_recording_fake_codex(&root_on);
        let srv_on = spawn_server_subprocess(
            &root_on,
            Some(&fake_codex_on),
            &[(CODEX_CODE_MODE_ENV, Some("code_mode"))],
        )
        .await;

        let (st_sess_on, sess_on) = http_req_with_bearer(
            srv_on.port,
            Method::POST,
            "/api/sessions",
            TEST_TOKEN,
            Some(json!({
                "provider": "codex",
                "role": "worker",
                "cwd": root_on.to_str().expect("utf8 root"),
            })),
        )
        .await
        .expect("create codex session on");
        assert_eq!(st_sess_on, StatusCode::CREATED, "sess_on={sess_on}");
        let sid_on = sess_on["sessionId"].as_str().expect("sid_on");

        let (st_msg_on, msg_on) = http_req_with_bearer(
            srv_on.port,
            Method::POST,
            &format!("/api/sessions/{sid_on}/messages"),
            TEST_TOKEN,
            Some(json!({ "text": "Check open work items" })),
        )
        .await
        .expect("send message on");
        assert!(
            st_msg_on.is_success(),
            "send message on failed: {st_msg_on} {msg_on}"
        );
        let argv_on = wait_for_args_file(&args_file_on).await;
        let exec_pos = argv_on
            .iter()
            .position(|a| a == "exec")
            .expect("exec subcommand");
        let no_daemon_pos = argv_on
            .iter()
            .position(|a| a == CODEX_NO_DAEMON_ARG)
            .expect("--no-daemon must be injected when code_mode is active");
        assert!(
            no_daemon_pos < exec_pos,
            "--no-daemon must precede exec: {argv_on:?}"
        );
        assert!(
            argv_on.windows(2).any(|w| w == ["--enable", "code_mode"]),
            "expected --enable code_mode in argv: {argv_on:?}"
        );
        assert!(
            argv_on
                .iter()
                .any(|a| a.starts_with("mcp_servers.afdesk_work_items.url=")),
            "expected afdesk_work_items MCP attachment: {argv_on:?}"
        );
        drop(srv_on);
        let _ = fs::remove_dir_all(&root_on);

        let root_off = unique_temp_dir("live-codex-off");
        let (fake_codex_off, args_file_off) = write_recording_fake_codex(&root_off);
        let srv_off = spawn_server_subprocess(
            &root_off,
            Some(&fake_codex_off),
            &[
                (CODEX_CODE_MODE_ENV, Some("code_mode")),
                (CLASS_B_OFF_ENV, Some("1")),
            ],
        )
        .await;

        let (st_sess_off, sess_off) = http_req_with_bearer(
            srv_off.port,
            Method::POST,
            "/api/sessions",
            TEST_TOKEN,
            Some(json!({
                "provider": "codex",
                "role": "worker",
                "cwd": root_off.to_str().expect("utf8 root"),
            })),
        )
        .await
        .expect("create codex session off");
        assert_eq!(st_sess_off, StatusCode::CREATED, "sess_off={sess_off}");
        let sid_off = sess_off["sessionId"].as_str().expect("sid_off");

        let (st_msg_off, msg_off) = http_req_with_bearer(
            srv_off.port,
            Method::POST,
            &format!("/api/sessions/{sid_off}/messages"),
            TEST_TOKEN,
            Some(json!({ "text": "Check open work items with B off" })),
        )
        .await
        .expect("send message off");
        assert!(
            st_msg_off.is_success(),
            "send message off failed: {st_msg_off} {msg_off}"
        );
        let argv_off = wait_for_args_file(&args_file_off).await;
        assert!(
            argv_off
                .iter()
                .any(|a| a.starts_with("mcp_servers.afdesk_work_items.url=")),
            "Class A afdesk_work_items MCP must stay attached under AFDESK_B_OFF=1: {argv_off:?}"
        );
        assert!(
            !argv_off.iter().any(|a| a == CODEX_NO_DAEMON_ARG),
            "AFDESK_B_OFF=1 must inject 0 --no-daemon flags: {argv_off:?}"
        );
        assert!(
            !argv_off
                .iter()
                .any(|a| a == "code_mode" || a == "code_mode_only"),
            "AFDESK_B_OFF=1 must inject 0 code_mode flags: {argv_off:?}"
        );
        drop(srv_off);
        let _ = fs::remove_dir_all(&root_off);
    }

    #[test]
    fn mutation_7_class_b_off_zero_arg_passthrough() {
        assert!(!UNSHIP_TRIGGER.is_empty());
        let m7_enabled = resolve_codex_code_mode_args_with_env(
            true,
            Some(CodexCodeModeExperiment::CodeMode),
            None,
            None,
            Some("code_mode"),
        );
        assert!(!m7_enabled.is_empty());
        assert_eq!(m7_enabled.pre_exec_args, vec![CODEX_NO_DAEMON_ARG]);
        assert_eq!(m7_enabled.exec_args, vec!["--enable", "code_mode"]);

        for (afdesk_off, legacy_off) in [(Some("1"), None), (None, Some("1"))] {
            let off = resolve_codex_code_mode_args_with_env(
                true,
                Some(CodexCodeModeExperiment::CodeModeOnly),
                afdesk_off,
                legacy_off,
                Some("code_mode"),
            );
            assert!(
                off.is_empty(),
                "Mutation 7 failed: Class B off must return 0 args (afdesk={afdesk_off:?}, legacy={legacy_off:?})"
            );
            let mut argv = vec!["exec".to_string(), "--json".to_string(), "--".to_string()];
            let unchanged = argv.clone();
            apply_codex_code_mode_args_with_env(
                &mut argv,
                true,
                Some(CodexCodeModeExperiment::CodeMode),
                afdesk_off,
                legacy_off,
                Some("code_mode"),
            );
            assert_eq!(argv, unchanged);
        }
    }
}

fn normalize_codex_turn_argv(argv: &[String], cwd: &Path) -> Vec<String> {
    let cwd_str = cwd.to_str().unwrap_or_default();
    argv.iter()
        .map(|arg| {
            let mut s = if cwd_str.is_empty() {
                arg.clone()
            } else {
                arg.replace(cwd_str, "<CWD>")
            };
            if let Some(prefix_idx) = s.find("http://127.0.0.1:")
                && let Some(slash_rel) = s[prefix_idx + "http://127.0.0.1:".len()..].find('/')
            {
                let start = prefix_idx + "http://127.0.0.1:".len();
                let end = start + slash_rel;
                s.replace_range(start..end, "<PORT>");
            }
            s
        })
        .collect()
}

#[tokio::test]
async fn codex_turn_argv_matches_baseline_regardless_of_removed_code_mode_env() {
    let env_key = ["AFDESK", "CODEX", "CODE", "MODE"].join("_");
    let mut captured: Vec<(Option<&str>, Vec<String>)> = Vec::new();
    for env_val in [None, Some("code_mode"), Some("code_mode_only")] {
        let tag = env_val.unwrap_or("unset");
        let root = unique_temp_dir(&format!("p5-unship-{tag}"));
        let (fake_codex, args_file) = write_recording_fake_codex(&root);
        let extra = [(env_key.as_str(), env_val)];
        let srv = spawn_server_subprocess(&root, Some(&fake_codex), &extra).await;

        let (st_sess, sess) = http_req_with_bearer(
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
        .expect("create codex session");
        assert_eq!(st_sess, StatusCode::CREATED, "sess={sess}");
        let sid = sess["sessionId"].as_str().expect("sid");

        let (st_msg, msg) = http_req_with_bearer(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            TEST_TOKEN,
            Some(json!({ "text": "Check open work items" })),
        )
        .await
        .expect("send message");
        assert!(st_msg.is_success(), "send message failed: {st_msg} {msg}");
        let argv = wait_for_args_file(&args_file).await;
        assert!(
            argv.iter()
                .any(|a| a.starts_with("mcp_servers.afdesk_work_items.url=")),
            "expected afdesk_work_items MCP attachment for {tag}: {argv:?}"
        );
        captured.push((env_val, normalize_codex_turn_argv(&argv, &root)));
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }

    let baseline = &captured[0].1;
    assert!(!baseline.iter().any(|a| a == "--no-daemon"), "{baseline:?}");
    assert!(
        !baseline
            .iter()
            .any(|a| a == "code_mode" || a == "code_mode_only"),
        "{baseline:?}"
    );
    for (env_val, argv) in &captured[1..] {
        assert_eq!(
            argv, baseline,
            "codex argv with {env_key}={env_val:?} must equal unset baseline"
        );
    }

    let root_off = unique_temp_dir("p5-class-b-off");
    let (fake_codex_off, args_file_off) = write_recording_fake_codex(&root_off);
    let srv_off = spawn_server_subprocess(
        &root_off,
        Some(&fake_codex_off),
        &[
            (env_key.as_str(), Some("code_mode")),
            (
                af_desk_server::mcp_schema_compat::CLASS_B_OFF_ENV,
                Some("1"),
            ),
        ],
    )
    .await;
    let (st_sess_off, sess_off) = http_req_with_bearer(
        srv_off.port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": root_off.to_str().expect("utf8 root"),
        })),
    )
    .await
    .expect("create codex session off");
    assert_eq!(st_sess_off, StatusCode::CREATED, "sess_off={sess_off}");
    let sid_off = sess_off["sessionId"].as_str().expect("sid_off");
    let (st_msg_off, msg_off) = http_req_with_bearer(
        srv_off.port,
        Method::POST,
        &format!("/api/sessions/{sid_off}/messages"),
        TEST_TOKEN,
        Some(json!({ "text": "Check open work items" })),
    )
    .await
    .expect("send message off");
    assert!(
        st_msg_off.is_success(),
        "send message off failed: {st_msg_off} {msg_off}"
    );
    let argv_off = wait_for_args_file(&args_file_off).await;
    assert_eq!(normalize_codex_turn_argv(&argv_off, &root_off), *baseline);
    drop(srv_off);
    let _ = fs::remove_dir_all(&root_off);
}
