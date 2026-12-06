use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::body_limit::MCP_BODY_LIMIT_BYTES;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch4::mcp_endpoint::{
    MCP_SERVER_NAME, McpToolOutput, build_qa_mobile_screenshot_output,
};
use af_desk_server::server::spawn_server;
use bytes::Bytes;
use http::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "mcp-endpoint-spec-install-token-0123456789";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-mcp-endpoint-spec-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(root: &std::path::Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.0.0-mcp-endpoint-spec".to_string(),
        instance_id: "inst-mcp-endpoint-spec".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home: root.join("lock"),
        data_dir: Some(root.join("data")),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        host_mode: HostMode::Normal,
        headless_host: false,
    }
}

struct RawHttpReply {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl RawHttpReply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|err| {
            panic!(
                "expected JSON body (status={}): {err}; raw={}",
                self.status,
                String::from_utf8_lossy(&self.body)
            )
        })
    }
}

async fn send_raw(
    port: u16,
    method: Method,
    path: &str,
    host: Option<&str>,
    origin: Option<&str>,
    bearer: Option<&str>,
    body: Bytes,
) -> RawHttpReply {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let default_host = format!("127.0.0.1:{port}");
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, host.unwrap_or(&default_host));
    if !body.is_empty() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    if let Some(orig) = origin {
        builder = builder.header(ORIGIN, orig);
    }
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = builder.body(Full::new(body)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    RawHttpReply {
        status,
        headers,
        body,
    }
}

async fn post_json(port: u16, bearer: Option<&str>, payload: &Value) -> RawHttpReply {
    let bytes = Bytes::from(serde_json::to_vec(payload).expect("encode json"));
    send_raw(port, Method::POST, "/mcp", None, None, bearer, bytes).await
}

#[tokio::test]
async fn mcp_tools_list_schemas_and_initialize_capabilities_conform() {
    let root = unique_temp_dir("schemas-caps");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    for (req_id, requested, expected) in [
        (1, "2024-11-05", "2024-11-05"),
        (2, "2025-03-26", "2025-03-26"),
        (3, "2025-06-18", "2025-06-18"),
        (4, "2025-11-25", "2025-11-25"),
        (5, "2026-07-28", "2026-07-28"),
        (6, "2099-01-01", "2025-11-25"),
    ] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "initialize",
                "params": { "protocolVersion": requested }
            }),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        let body = reply.json();
        assert_eq!(body["jsonrpc"], "2.0");
        assert_eq!(body["id"], req_id);
        assert_eq!(body["result"]["protocolVersion"], expected);
        assert_eq!(body["result"]["serverInfo"]["name"], MCP_SERVER_NAME);
        let caps = body["result"]["capabilities"]
            .as_object()
            .expect("capabilities object");
        assert!(caps.contains_key("tools"));
        assert!(
            !caps.contains_key("resources"),
            "unimplemented resources capability must not be advertised: {caps:?}"
        );
        assert!(!caps.contains_key("prompts"));
    }

    for (req_id, unimplemented_method) in [
        (10, "resources/list"),
        (11, "resources/read"),
        (12, "prompts/list"),
    ] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": unimplemented_method,
                "params": {}
            }),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        let body = reply.json();
        assert!(body.get("result").is_none());
        assert_eq!(body["id"], req_id);
        assert_eq!(body["error"]["code"], -32601);
    }

    let tools_reply = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/list",
            "params": null
        }),
    )
    .await;
    assert_eq!(tools_reply.status, StatusCode::OK);
    let tools_body = tools_reply.json();
    let tools = tools_body["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(tools.len(), 23, "expected all 23 desk MCP tools");

    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        assert!(!name.is_empty());
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|desc| !desc.is_empty()),
            "tool {name} must have description"
        );
        let schema = tool["inputSchema"]
            .as_object()
            .unwrap_or_else(|| panic!("tool {name} is missing inputSchema: {tool}"));
        assert_eq!(
            schema.get("type").and_then(Value::as_str),
            Some("object"),
            "tool {name} inputSchema.type must be 'object'"
        );
        assert!(
            schema.get("properties").is_some_and(Value::is_object),
            "tool {name} inputSchema.properties must be an object"
        );
    }

    for expected_desk_tool in [
        "desk.snapshot",
        "desk.projects.list",
        "desk.sessions.list",
        "desk.bots.list",
        "desk.bots.estop",
        "desk.inbox.list",
    ] {
        let entry = tools
            .iter()
            .find(|t| t["name"] == expected_desk_tool)
            .unwrap_or_else(|| panic!("missing tool {expected_desk_tool}"));
        assert_eq!(entry["inputSchema"]["type"], "object");
        assert_eq!(entry["inputSchema"]["additionalProperties"], false);
        if expected_desk_tool == "desk.bots.estop" {
            for prop in ["enabled", "active", "estop"] {
                assert_eq!(entry["inputSchema"]["properties"][prop]["type"], "boolean");
            }
        }
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_notifications_jsonrpc_validation_and_http_methods_conform() {
    let root = unique_temp_dir("protocol");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    for payload in [
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } }),
        json!({ "jsonrpc": "2.0", "id": 99, "result": {} }),
        json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": "client error" } }),
    ] {
        let reply = post_json(port, Some(TEST_TOKEN), &payload).await;
        assert_eq!(
            reply.status,
            StatusCode::ACCEPTED,
            "notification/response payload={payload} raw={}",
            String::from_utf8_lossy(&reply.body)
        );
        assert!(
            reply.body.is_empty(),
            "202 Accepted must have empty body for payload={payload}"
        );
    }

    let estop_notif = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": true }
            }
        }),
    )
    .await;
    assert_eq!(estop_notif.status, StatusCode::ACCEPTED);
    assert!(estop_notif.body.is_empty());

    let estop_check = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": "check-estop",
            "method": "tools/call",
            "params": { "name": "desk.bots.estop", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(estop_check.status, StatusCode::OK);
    let estop_json = estop_check.json();
    assert_eq!(estop_json["id"], "check-estop");
    assert_eq!(estop_json["result"]["structuredContent"]["estop"], false);

    for method in [Method::GET, Method::DELETE, Method::PUT] {
        let reply = send_raw(
            port,
            method.clone(),
            "/mcp",
            None,
            None,
            Some(TEST_TOKEN),
            Bytes::new(),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::METHOD_NOT_ALLOWED,
            "method={method} must return 405"
        );
        assert_eq!(
            reply.headers.get(ALLOW).and_then(|v| v.to_str().ok()),
            Some("POST"),
            "method={method} must advertise Allow: POST"
        );
        assert!(reply.body.is_empty(), "405 must have empty body");
    }

    for method in [Method::GET, Method::POST] {
        let unauth = send_raw(port, method.clone(), "/mcp", None, None, None, Bytes::new()).await;
        assert_eq!(
            unauth.status,
            StatusCode::UNAUTHORIZED,
            "unauth method={method} must return 401"
        );
    }

    let dup_auth_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect dup auth");
    let (mut dup_sender, dup_conn) = http1::handshake(TokioIo::new(dup_auth_stream))
        .await
        .expect("handshake dup auth");
    tokio::spawn(async move {
        let _ = dup_conn.await;
    });
    let dup_req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(CONTENT_TYPE, "application/json")
        .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
        .header(AUTHORIZATION, "Bearer second-token")
        .body(Full::new(Bytes::from_static(
            br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        )))
        .expect("build dup auth req");
    let dup_resp = dup_sender
        .send_request(dup_req)
        .await
        .expect("send dup auth req");
    assert_eq!(dup_resp.status(), StatusCode::UNAUTHORIZED);

    let bad_origin = send_raw(
        port,
        Method::POST,
        "/mcp",
        None,
        Some("https://evil.example"),
        Some(TEST_TOKEN),
        Bytes::from_static(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
    )
    .await;
    assert_eq!(bad_origin.status, StatusCode::FORBIDDEN);

    let bad_host = send_raw(
        port,
        Method::POST,
        "/mcp",
        Some("evil.example:4317"),
        None,
        Some(TEST_TOKEN),
        Bytes::from_static(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
    )
    .await;
    assert_eq!(bad_host.status, StatusCode::FORBIDDEN);

    let too_big = send_raw(
        port,
        Method::POST,
        "/mcp",
        None,
        None,
        None,
        Bytes::from(vec![b'x'; MCP_BODY_LIMIT_BYTES + 1]),
    )
    .await;
    assert_eq!(too_big.status, StatusCode::PAYLOAD_TOO_LARGE);

    let parse_err = send_raw(
        port,
        Method::POST,
        "/mcp",
        None,
        None,
        Some(TEST_TOKEN),
        Bytes::from_static(b"{not valid json"),
    )
    .await;
    assert_eq!(parse_err.status, StatusCode::OK);
    let parse_json = parse_err.json();
    assert!(parse_json.get("result").is_none());
    assert_eq!(parse_json["id"], Value::Null);
    assert_eq!(parse_json["error"]["code"], -32700);

    for invalid_req in [
        json!([]),
        json!(123),
        json!("string"),
        json!(null),
        json!(true),
        json!({ "id": 1, "method": "ping" }),
        json!({ "jsonrpc": "1.0", "id": 1, "method": "ping" }),
        json!({ "jsonrpc": 2.0, "id": 1, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 1 }),
        json!({ "jsonrpc": "2.0", "id": 1, "method": 42 }),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "" }),
        json!({ "jsonrpc": "2.0", "id": null, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": true, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": false, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 1.5, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": {}, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": [], "method": "ping" }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": 123 }),
        json!({ "jsonrpc": "2.0", "error": { "code": -32600, "message": "missing id" } }),
    ] {
        let reply = post_json(port, Some(TEST_TOKEN), &invalid_req).await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "invalid_req={invalid_req} must return HTTP 200 JSON-RPC error"
        );
        let body = reply.json();
        assert!(body.get("result").is_none(), "invalid_req={invalid_req}");
        assert_eq!(
            body["error"]["code"], -32600,
            "invalid_req={invalid_req} body={body}"
        );
    }

    for valid_id in [json!("req-str"), json!(0), json!(42), json!(-7)] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": valid_id,
                "method": "ping",
                "params": null
            }),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        let body = reply.json();
        assert_eq!(body["id"], valid_id);
        assert_eq!(body["result"], json!({}));
    }

    for bad_params in [json!([]), json!("bad"), json!(123), json!(true)] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": 77,
                "method": "ping",
                "params": bad_params
            }),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        let body = reply.json();
        assert!(body.get("result").is_none());
        assert_eq!(body["id"], 77);
        assert_eq!(body["error"]["code"], -32602);
    }

    let notif_with_id = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({ "jsonrpc": "2.0", "id": 78, "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(notif_with_id.status, StatusCode::OK);
    let notif_with_id_json = notif_with_id.json();
    assert!(notif_with_id_json.get("result").is_none());
    assert_eq!(notif_with_id_json["id"], 78);
    assert_eq!(notif_with_id_json["error"]["code"], -32601);

    let unknown_method = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({ "jsonrpc": "2.0", "id": 78, "method": "unknown/method", "params": {} }),
    )
    .await;
    assert_eq!(unknown_method.status, StatusCode::OK);
    let unknown_method_json = unknown_method.json();
    assert!(unknown_method_json.get("result").is_none());
    assert_eq!(unknown_method_json["error"]["code"], -32601);

    let unknown_tool = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 79,
            "method": "tools/call",
            "params": { "name": "desk.does_not_exist", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(unknown_tool.status, StatusCode::OK);
    let unknown_tool_json = unknown_tool.json();
    assert!(unknown_tool_json.get("result").is_none());
    assert_eq!(unknown_tool_json["error"]["code"], -32602);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_tool_failures_return_is_error_true_and_qa_mobile_rejects_bad_bot_id() {
    let root = unique_temp_dir("tool-errors");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    let bot_id = db
        .create_bot(&json!({
            "botId": "spec-bot-1",
            "name": "Spec Bot",
            "kind": "specialist",
            "autonomyLevel": 1
        }))
        .expect("create bot")["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    for (tool_name, device_id) in [
        (
            "qa_mobile_screenshot",
            "00000000-0000-4000-8000-000000000000",
        ),
        ("qa_mobile_boot", "00000000-0000-4000-8000-000000000000"),
    ] {
        for bad_bot_id in [json!(""), json!("   "), json!(123), json!(true), json!({})] {
            let reply = post_json(
                port,
                Some(TEST_TOKEN),
                &json!({
                    "jsonrpc": "2.0",
                    "id": 100,
                    "method": "tools/call",
                    "params": {
                        "name": tool_name,
                        "arguments": {
                            "platform": "ios",
                            "id": device_id,
                            "botId": bad_bot_id
                        }
                    }
                }),
            )
            .await;
            assert_eq!(reply.status, StatusCode::OK, "tool={tool_name}");
            let body = reply.json();
            assert!(
                body.get("result").is_none(),
                "tool={tool_name} bad_bot_id={bad_bot_id} body={body}"
            );
            assert_eq!(body["error"]["code"], -32602);
            assert_eq!(body["error"]["data"]["code"], "missing_bot_id");
        }
    }

    let null_bot_boot = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": {
                "name": "qa_mobile_boot",
                "arguments": {
                    "platform": "android",
                    "id": "avd:Pixel_Spec",
                    "botId": null
                }
            }
        }),
    )
    .await;
    assert_eq!(null_bot_boot.status, StatusCode::OK);
    let null_bot_json = null_bot_boot.json();
    assert_eq!(null_bot_json["result"]["isError"], false);
    assert_eq!(
        null_bot_json["result"]["structuredContent"]["status"],
        "approval_required"
    );

    let engage_estop = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 102,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": true }
            }
        }),
    )
    .await;
    assert_eq!(engage_estop.status, StatusCode::OK);

    let denied_screenshot = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 103,
            "method": "tools/call",
            "params": {
                "name": "qa_mobile_screenshot",
                "arguments": {
                    "platform": "ios",
                    "id": "00000000-0000-4000-8000-000000000000",
                    "botId": bot_id
                }
            }
        }),
    )
    .await;
    assert_eq!(denied_screenshot.status, StatusCode::OK);
    let denied_shot_json = denied_screenshot.json();
    assert!(denied_shot_json.get("error").is_none());
    assert_eq!(denied_shot_json["result"]["isError"], true);
    assert_eq!(
        denied_shot_json["result"]["structuredContent"]["status"],
        "denied"
    );

    let denied_boot = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 104,
            "method": "tools/call",
            "params": {
                "name": "qa_mobile_boot",
                "arguments": {
                    "platform": "android",
                    "id": "avd:Pixel_Spec",
                    "botId": bot_id
                }
            }
        }),
    )
    .await;
    assert_eq!(denied_boot.status, StatusCode::OK);
    let denied_boot_json = denied_boot.json();
    assert!(denied_boot_json.get("error").is_none());
    assert_eq!(denied_boot_json["result"]["isError"], true);
    assert_eq!(
        denied_boot_json["result"]["structuredContent"]["status"],
        "denied"
    );

    let release_estop = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 105,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": false }
            }
        }),
    )
    .await;
    assert_eq!(release_estop.status, StatusCode::OK);

    let runtime_shot_fail = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 106,
            "method": "tools/call",
            "params": {
                "name": "qa_mobile_screenshot",
                "arguments": {
                    "platform": "ios",
                    "id": "00000000-0000-4000-8000-000000000000"
                }
            }
        }),
    )
    .await;
    assert_eq!(runtime_shot_fail.status, StatusCode::OK);
    let runtime_shot_json = runtime_shot_fail.json();
    assert!(runtime_shot_json.get("error").is_none());
    assert_eq!(runtime_shot_json["result"]["isError"], true);
    assert_eq!(
        runtime_shot_json["result"]["structuredContent"]["status"],
        "error"
    );

    let blocked_computer = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 107,
            "method": "tools/call",
            "params": {
                "name": "computer_click",
                "arguments": {
                    "botId": bot_id,
                    "bundleId": "com.1password.1password",
                    "refId": "pw1"
                }
            }
        }),
    )
    .await;
    assert_eq!(blocked_computer.status, StatusCode::OK);
    let blocked_computer_json = blocked_computer.json();
    assert!(blocked_computer_json.get("error").is_none());
    assert_eq!(blocked_computer_json["result"]["isError"], true);
    assert_eq!(
        blocked_computer_json["result"]["structuredContent"]["status"],
        "denied"
    );

    let bad_png =
        build_qa_mobile_screenshot_output("ios", "SIM-1", b"not-a-png").into_tool_call_result();
    assert_eq!(bad_png["isError"], true);
    assert_eq!(bad_png["structuredContent"]["status"], "invalid_image");

    let explicit_err =
        McpToolOutput::tool_error(json!({ "status": "outcome_unknown" })).into_tool_call_result();
    assert_eq!(explicit_err["isError"], true);

    let ok_out = McpToolOutput::structured(json!({ "status": "executed" })).into_tool_call_result();
    assert_eq!(ok_out["isError"], false);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
