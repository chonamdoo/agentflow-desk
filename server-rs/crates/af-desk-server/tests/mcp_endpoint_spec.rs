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
use http::{HeaderMap, Method, Request, Response, StatusCode};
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
        enable_ssh_attach: false,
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
    let reporter_enabled = !af_desk_server::mcp_schema_compat::is_class_b_off();
    assert_eq!(tools.len(), 23 + usize::from(reporter_enabled));
    assert_eq!(
        tools
            .iter()
            .any(|tool| tool["name"] == "report_harness_issue"),
        reporter_enabled
    );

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

    let click = tools
        .iter()
        .find(|t| t["name"] == "computer_click")
        .unwrap();
    assert_eq!(
        click["inputSchema"]["properties"]["backgroundButton"]["type"],
        "string"
    );

    for expected_desk_tool in [
        "desk_snapshot",
        "desk_projects_list",
        "desk_sessions_list",
        "desk_bots_list",
        "desk_bots_estop",
        "desk_inbox_list",
    ] {
        let entry = tools
            .iter()
            .find(|t| t["name"] == expected_desk_tool)
            .unwrap_or_else(|| panic!("missing tool {expected_desk_tool}"));
        assert_eq!(entry["inputSchema"]["type"], "object");
        assert_eq!(entry["inputSchema"]["additionalProperties"], false);
        if expected_desk_tool == "desk_bots_estop" {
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
                "name": "desk_bots_estop",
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
            "params": { "name": "desk_bots_estop", "arguments": {} }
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
                "name": "desk_bots_estop",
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
                "name": "desk_bots_estop",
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

    for (params, valid) in [
        (
            json!({"windowId": 17, "backgroundButton": "새로고침"}),
            true,
        ),
        (json!({"backgroundButton": "새로고침"}), false),
        (json!({"windowId": 17, "backgroundButton": "  "}), false),
        (json!({"windowId": 0, "backgroundButton": "A"}), false),
        (json!({"windowId": 2.5, "backgroundButton": "A"}), false),
        (
            json!({"windowId": 17, "backgroundButton": "A\u{200b}B"}),
            false,
        ),
        (
            json!({"windowId": 17, "backgroundButton": "A".repeat(257)}),
            false,
        ),
        (
            json!({"windowId": 17, "backgroundButton": "새로고침", "approvalId": "test"}),
            true,
        ),
        (
            json!({"windowId": 17, "backgroundButton": "새로고침", "refId": "n1"}),
            false,
        ),
        (
            json!({"windowId": 17, "backgroundButton": "새로고침", "x": 1, "y": 2}),
            false,
        ),
    ] {
        let mut arguments = params;
        arguments["botId"] = json!(bot_id);
        arguments["bundleId"] = json!("com.1password.1password");
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0", "id": 108, "method": "tools/call",
                "params": {"name": "computer_click", "arguments": arguments}
            }),
        )
        .await
        .json();
        if valid {
            assert_eq!(
                reply["result"]["structuredContent"]["status"], "denied",
                "{reply}"
            );
        } else {
            assert_eq!(reply["error"]["code"], -32602, "{reply}");
        }
    }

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

#[tokio::test]
async fn mcp_ping_preserves_string_zero_negative_and_positive_ids() {
    let root = unique_temp_dir("ping-ids");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    for req_id in [json!("ping-str"), json!(0), json!(-42), json!(99)] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "ping",
                "params": {}
            }),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        let body = reply.json();
        assert_eq!(body["jsonrpc"], "2.0");
        assert_eq!(body["id"], req_id);
        assert_eq!(body["result"], json!({}));
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_tools_list_filters_by_caller_scope() {
    let root = unique_temp_dir("list-scope");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    let bot = db
        .create_bot(&json!({ "name": "Scope List Bot", "kind": "specialist", "autonomyLevel": 2 }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let (sess, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create sess");
    db.issue_mcp_token("spec-bot-tok", "bot", &bot_id, None)
        .expect("bot tok");
    db.issue_mcp_token(
        "spec-wi-tok",
        af_desk_server::work_items::MCP_ROLE_SESSION_WORK_ITEMS,
        &sess.id,
        None,
    )
    .expect("wi tok");

    let host_names: Vec<String> = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    )
    .await
    .json()["result"]["tools"]
        .as_array()
        .expect("host tools")
        .iter()
        .filter_map(|t| t["name"].as_str().map(ToString::to_string))
        .collect();
    assert!(host_names.contains(&"desk_snapshot".to_string()));
    assert!(host_names.contains(&"desk_session_work_items_list".to_string()));
    assert!(host_names.contains(&"qa_mobile_devices".to_string()));

    let bot_names: Vec<String> = post_json(
        port,
        Some("spec-bot-tok"),
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )
    .await
    .json()["result"]["tools"]
        .as_array()
        .expect("bot tools")
        .iter()
        .filter_map(|t| t["name"].as_str().map(ToString::to_string))
        .collect();
    assert!(!bot_names.contains(&"desk_snapshot".to_string()));
    assert!(!bot_names.iter().any(|name| name == "report_harness_issue"));
    assert!(bot_names.contains(&"desk_bots_memory_pack".to_string()));
    let denied = post_json(
        port,
        Some("spec-bot-tok"),
        &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"report_harness_issue","arguments":{"category":"environment","summary":"Probe","evidence":"Bot probe","tool_name":"provider_probe"}}}),
    ).await.json();
    assert_eq!(
        denied["error"]["data"]["code"], "mcp_tool_not_allowed_for_scope",
        "{denied}"
    );

    let wi_names: Vec<String> = post_json(
        port,
        Some("spec-wi-tok"),
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {} }),
    )
    .await
    .json()["result"]["tools"]
        .as_array()
        .expect("wi tools")
        .iter()
        .filter_map(|t| t["name"].as_str().map(ToString::to_string))
        .collect();
    assert_eq!(wi_names.len(), 3, "session_work_items only: {wi_names:?}");
    assert!(
        wi_names
            .iter()
            .all(|n| n.starts_with("desk_session_work_items_"))
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mcp_tools_list_descriptors_have_unique_names_and_valid_object_schemas() {
    let payload = af_desk_server::routes_batch4::mcp_endpoint::mcp_tools_list_payload();
    let tools = payload["tools"].as_array().expect("tools array");
    let mut names = std::collections::BTreeSet::new();
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        assert!(!name.trim().is_empty(), "empty tool name: {tool}");
        assert!(names.insert(name.to_string()), "duplicate tool name {name}");
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|d| !d.trim().is_empty()),
            "missing description for {name}"
        );
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object", "schema type for {name}");
        let props = schema["properties"].as_object().expect("properties");
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for req in required {
                let key = req.as_str().expect("required key string");
                assert!(
                    props.contains_key(key),
                    "{name}: required '{key}' missing from properties"
                );
            }
        }
    }
    let published: std::collections::BTreeSet<&str> = names
        .iter()
        .map(String::as_str)
        .chain(af_desk_server::mcp_contract::SESSION_WORK_TASK_MCP_TOOLS)
        .chain(af_desk_server::lsp_manager::bridge::LSP_BRIDGE_TOOLS)
        .chain(af_desk_server::readonly_brief_mcp::READONLY_BRIEF_TOOLS)
        .chain(af_desk_server::session_todos_fallback::FALLBACK_TODO_MCP_TOOLS)
        .chain(af_desk_server::mcp_contract::SECRET_REQUEST_MCP_TOOLS)
        .collect();
    for legacy in af_desk_server::mcp_contract::LEGACY_DOTTED_MCP_TOOLS {
        let current = af_desk_server::mcp_contract::current_mcp_tool_name(legacy);
        assert!(published.contains(current.as_ref()), "{legacy}");
        assert!(
            af_desk_server::mcp_contract::validate_mcp_tool_name(legacy).is_err(),
            "{legacy}"
        );
    }
    for name in published {
        assert_eq!(
            af_desk_server::mcp_contract::validate_mcp_tool_name(name),
            Ok(())
        );
    }
    for (length, accepted) in [(0, false), (39, true), (40, false)] {
        assert_eq!(
            af_desk_server::mcp_contract::validate_mcp_tool_name(&"a".repeat(length)).is_ok(),
            accepted,
            "{length} bytes"
        );
    }
}

#[tokio::test]
async fn mcp_tools_call_handles_null_arguments_and_rejects_non_object_arguments() {
    let root = unique_temp_dir("tool-args");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let null_args = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "desk_snapshot", "arguments": null }
        }),
    )
    .await;
    assert_eq!(null_args.status, StatusCode::OK);
    assert_eq!(null_args.json()["result"]["isError"], false);

    for bad_args in [json!("string"), json!([1, 2]), json!(42), json!(true)] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": { "name": "desk_snapshot", "arguments": bad_args }
            }),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.json()["error"]["code"], -32602);
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_http_auth_rejects_missing_multiple_and_non_bearer_headers() {
    let root = unique_temp_dir("auth-hdrs");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();
    let payload = Bytes::from_static(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);

    let missing = send_raw(
        port,
        Method::POST,
        "/mcp",
        None,
        None,
        None,
        payload.clone(),
    )
    .await;
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(missing.json()["error"]["code"], -32001);

    let wrong = send_raw(
        port,
        Method::POST,
        "/mcp",
        None,
        None,
        Some("wrong-token"),
        payload.clone(),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.json()["error"]["code"], -32001);

    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .body(Full::new(payload))
        .expect("build multi auth");
    let resp = sender.send_request(req).await.expect("send multi auth");
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_bots_estop_enforces_host_only_release_and_rejects_conflicting_flags() {
    let root = unique_temp_dir("estop");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    let bot = db
        .create_bot(&json!({ "name": "Estop Bot", "kind": "specialist", "autonomyLevel": 2 }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId");
    db.issue_mcp_token("estop-bot-tok", "bot", bot_id, None)
        .expect("issue bot tok");

    let bot_enable = post_json(
        port,
        Some("estop-bot-tok"),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "desk_bots_estop", "arguments": { "enabled": true } }
        }),
    )
    .await;
    assert_eq!(bot_enable.json()["result"]["isError"], false);

    let bot_release = post_json(
        port,
        Some("estop-bot-tok"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "desk_bots_estop", "arguments": { "enabled": false } }
        }),
    )
    .await;
    assert_eq!(
        bot_release.json()["error"]["data"]["code"],
        "desktop_owner_required"
    );

    let conflict = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "desk_bots_estop", "arguments": { "enabled": true, "active": false } }
        }),
    )
    .await;
    assert_eq!(
        conflict.json()["error"]["data"]["code"],
        "conflicting_estop_flags"
    );

    let host_release = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "desk_bots_estop", "arguments": { "estop": false } }
        }),
    )
    .await;
    assert_eq!(host_release.json()["result"]["isError"], false);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_bots_memory_pack_and_skills_list_enforce_bot_resolution_and_token_cap() {
    let root = unique_temp_dir("mem-cap");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    let bot = db
        .create_bot(&json!({ "name": "Memory Bot", "kind": "specialist", "autonomyLevel": 2 }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    for bad_cap in [json!(-1), json!("100"), json!(true)] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "desk_bots_memory_pack",
                    "arguments": { "botId": bot_id, "tokenCap": bad_cap }
                }
            }),
        )
        .await;
        assert_eq!(
            reply.json()["error"]["data"]["code"],
            "invalid_token_cap",
            "bad_cap={bad_cap}"
        );
    }

    let zero_cap = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "desk_bots_memory_pack",
                "arguments": { "botId": bot_id, "tokenCap": 0 }
            }
        }),
    )
    .await;
    assert_eq!(zero_cap.json()["result"]["isError"], false);

    let skills_ok = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "desk_bots_skills_list",
                "arguments": { "botId": bot_id }
            }
        }),
    )
    .await;
    assert_eq!(skills_ok.json()["result"]["isError"], false);
    assert_eq!(
        skills_ok.json()["result"]["structuredContent"]["botId"],
        bot_id
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_session_work_items_enforce_per_session_scope_and_host_only_terminal() {
    let root = unique_temp_dir("wi-scope");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    let (sess_a, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("sess a");
    let (sess_b, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("sess b");
    db.issue_mcp_token(
        "wi-sess-a-tok",
        af_desk_server::work_items::MCP_ROLE_SESSION_WORK_ITEMS,
        &sess_a.id,
        None,
    )
    .expect("wi tok");

    let created = post_json(
        port,
        Some("wi-sess-a-tok"),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": { "title": "Bound item", "status": "in_progress" }
            }
        }),
    )
    .await
    .json();
    assert_eq!(created["result"]["isError"], false, "{created}");
    let item_id = created["result"]["structuredContent"]["workItem"]["id"]
        .as_str()
        .expect("item id")
        .to_string();

    let idor = post_json(
        port,
        Some("wi-sess-a-tok"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_list",
                "arguments": { "sessionId": sess_b.id }
            }
        }),
    )
    .await
    .json();
    assert!(idor.get("error").is_some(), "expected IDOR block: {idor}");

    let host_only = post_json(
        port,
        Some("wi-sess-a-tok"),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": { "itemId": item_id, "status": "verified_done", "expectedRevision": 1 }
            }
        }),
    )
    .await
    .json();
    assert!(
        host_only.get("error").is_some() || host_only["result"]["isError"] == true,
        "agent must not set verified_done: {host_only}"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_qa_mobile_boot_rejects_bad_bot_before_platform_and_validates_avd_prefix() {
    let root = unique_temp_dir("qa-boot-val");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let bad_bot_first = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "qa_mobile_boot",
                "arguments": { "botId": "" }
            }
        }),
    )
    .await
    .json();
    assert_eq!(bad_bot_first["error"]["code"], -32602);
    assert_eq!(bad_bot_first["error"]["data"]["code"], "missing_bot_id");

    let bad_avd = post_json(
        port,
        Some(TEST_TOKEN),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "qa_mobile_boot",
                "arguments": { "platform": "android", "id": "Pixel_NoPrefix" }
            }
        }),
    )
    .await
    .json();
    assert_eq!(bad_avd["error"]["code"], -32602);
    assert_eq!(bad_avd["error"]["data"]["code"], "invalid_qa_device_id");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_jsonrpc_rejects_batch_arrays_and_non_string_or_decimal_ids() {
    let root = unique_temp_dir("batch-ids");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    for invalid_payload in [
        json!([]),
        json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]),
        json!({ "jsonrpc": "2.0", "id": 1.5, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": true, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": {}, "method": "ping" }),
    ] {
        let reply = post_json(port, Some(TEST_TOKEN), &invalid_payload).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.json()["error"]["code"], -32600, "{invalid_payload}");
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_redacts_secrets_and_reads_desk_snapshot_and_lists_for_host_token() {
    let root = unique_temp_dir("redact-host");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    for tool_name in [
        "desk_snapshot",
        "desk_projects_list",
        "desk_sessions_list",
        "desk_bots_list",
        "desk_inbox_list",
    ] {
        let reply = post_json(
            port,
            Some(TEST_TOKEN),
            &json!({
                "jsonrpc": "2.0",
                "id": tool_name,
                "method": "tools/call",
                "params": { "name": tool_name, "arguments": {} }
            }),
        )
        .await
        .json();
        assert_eq!(reply["result"]["isError"], false, "{tool_name}: {reply}");
        assert!(reply["result"]["structuredContent"].is_object());
    }

    let scrubbed = af_desk_server::routes_batch4::mcp_endpoint::redact_mcp_output(json!({
        "apiKey": "sk-proj-secretvalue9876543210",
        "note": "Authorization: Bearer sk-ant-api03-verysecretvalue12345"
    }));
    let serialized = scrubbed.to_string();
    assert!(!serialized.contains("sk-proj-secretvalue9876543210"));
    assert!(!serialized.contains("sk-ant-api03-verysecretvalue12345"));

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn concurrent_background_clicks_share_the_http_and_mcp_boundary() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let root = unique_temp_dir("background");
    let helper = root.join("button.py");
    fs::write(&helper, r#"#!/usr/bin/env python3
import json, pathlib, socket, sys, time
root = pathlib.Path(__file__).parent
def arg(name):
    return sys.argv[sys.argv.index(name) + 1]
if '--status' in sys.argv:
    print(json.dumps(dict(accessibility=True, screenRecording=True, sessionLocked=False, platform='macos')))
    sys.exit(0)
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
    listener.bind(arg('--agent'))
    listener.listen()
    conn, _ = listener.accept()
    with conn, conn.makefile('r') as lines:
        def send(value):
            conn.sendall((json.dumps(value) + '\n').encode())
        assert json.loads(lines.readline())['auth'] == pathlib.Path(arg('--token-file')).read_text().strip()
        send(dict(ok=True, ready=True))
        for line in lines:
            msg = json.loads(line)
            assert msg['method'] in ('click', 'press_key')
            with (root / 'presses').open('a') as trace:
                print(msg['params'].get('backgroundButton') or msg['params']['key'], file=trace)
            end = time.monotonic() + 3
            while not (root / 'release').exists() and time.monotonic() < end:
                time.sleep(.01)
            send(dict(id=msg['id'], ok=True, result=dict(method='ax_background', performed=True, verified=msg['method'] == 'press_key')))
"#).unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let server = spawn_server(test_config(&root), None).await.unwrap();
    server.computer_use().set_dry_run_os_commands(true);
    server.computer_use().set_test_helper(Some(helper));
    server
        .computer_use()
        .set_rpc_timeout(Duration::from_secs(7));
    let port = server.port();
    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).unwrap();
    let bot = db
        .create_bot(&json!({"name":"Click test","kind":"specialist","autonomyLevel":3}))
        .unwrap();
    let id = bot["botId"].as_str().unwrap();
    let bundle = "com.example.button";
    db.upsert_bot_capability(id, "computer.app", &json!({"bundleIds":[bundle]}))
        .unwrap();
    let url = format!("/api/bots/{id}/computer/action");
    let params = json!({"bundleId":bundle,"windowId":17,"backgroundButton":"유지"});
    let body = Bytes::from(json!({"method":"click","params":params}).to_string());
    let first_body = body.clone();
    let first_url = url.clone();
    let first = tokio::spawn(async move {
        send_raw(
            port,
            Method::POST,
            &first_url,
            None,
            None,
            Some(TEST_TOKEN),
            first_body,
        )
        .await
        .json()
    });
    let trace = root.join("presses");
    for _ in 0..300 {
        if trace.exists() || first.is_finished() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    if !trace.exists() {
        panic!("helper not reached: {:?}", first.await);
    }
    let mut args = params;
    args["botId"] = json!(id);
    let mcp = json!({
        "id": 1, "jsonrpc": "2.0", "method": "tools/call",
        "params": {"name": "computer_click", "arguments": args}
    });
    let post = |body| send_raw(port, Method::POST, &url, None, None, Some(TEST_TOKEN), body);
    let duplicate = post_json(port, Some(TEST_TOKEN), &mcp).await.json();
    let http_duplicate = post(body.clone()).await.json();
    fs::write(root.join("release"), "").unwrap();
    let first = first.await.unwrap();
    let presses = fs::read_to_string(&trace).unwrap();
    let repeat = post(body).await.json();
    let after = fs::read_to_string(&trace).unwrap();
    let key = Bytes::from(
        json!({"method":"press_key","params":{"bundleId":bundle,"key":"a"}}).to_string(),
    );
    let (key1, key2) = tokio::join!(post(key.clone()), post(key));
    let keys = fs::read_to_string(&trace).unwrap();
    server.shutdown().await;
    drop(db);
    fs::remove_dir_all(root).unwrap();
    eprintln!(
        "first={first} duplicate={duplicate} presses={presses:?} repeat={repeat} after={after:?}"
    );
    assert_eq!(first["status"], "unverified");
    assert_eq!(presses, "유지\n");
    assert_eq!(duplicate["result"]["isError"], true);
    assert_eq!(duplicate["result"]["structuredContent"]["status"], "denied");
    assert_eq!(
        duplicate["result"]["structuredContent"]["reason"],
        "background_click_in_progress"
    );
    assert_eq!(repeat["status"], "unverified");
    assert_eq!(after, "유지\n유지\n");
    assert_eq!(http_duplicate["status"], "denied");
    assert_eq!(http_duplicate["reason"], "background_click_in_progress");
    assert_eq!(key1.json()["status"], "executed");
    assert_eq!(key2.json()["status"], "executed");
    assert_eq!(keys, "유지\n유지\na\na\n");
}

fn agy_compat_probe_tools() -> Value {
    json!([
        {
            "name": "good_tool",
            "description": "Valid tool with a property literally named pattern",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pattern": { "type": "string", "pattern": "^[a-zA-Z0-9_-]{1,64}$" },
                    "named": { "type": "string", "pattern": "(?P<name>[a-z]+)" },
                    "quoted": { "type": "string", "pattern": "\\Q(?!ok)\\1\\E" },
                    "big_default": { "type": "integer", "default": 9007199254740993i64 }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }
        },
        {
            "name": "bad_array_no_items",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tags": { "type": "array" },
                    "nullable_tags": { "type": ["array", "null"] },
                    "nested": { "type": "array", "items": { "type": "array" } },
                    "bool_items": { "type": "array", "items": true }
                }
            }
        },
        {
            "name": "bad_regex_lookahead",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "lookahead": { "type": "string", "pattern": "^(?!bad).*$" },
                    "lookbehind": { "type": "string", "pattern": "(?<=a)b" },
                    "possessive": { "type": "string", "pattern": "a++" },
                    "backref": { "type": "string", "pattern": "^(a+)\\1$" }
                }
            }
        },
        {
            "name": "bad_pattern_props",
            "inputSchema": {
                "type": "object",
                "patternProperties": {
                    "^(a+)\\1$": { "type": "string" },
                    "^ok_": { "type": "integer" }
                }
            }
        },
        {
            "name": "all_bad_pattern_props",
            "inputSchema": {
                "type": "object",
                "patternProperties": {
                    "^(?!no)": { "type": "string" }
                }
            }
        }
    ])
}

async fn send_proxy_raw(
    port: u16,
    method: Method,
    path: &str,
    host_override: Option<&str>,
    bearer: Option<&str>,
    body: Bytes,
) -> (StatusCode, String) {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let host = host_override
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, host)
        .header(CONTENT_TYPE, "application/json");
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = builder.body(Full::new(body)).unwrap();
    let resp = sender.send_request(req).await.unwrap();
    let status = resp.status();
    let collected = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(collected.to_vec()).unwrap())
}

#[tokio::test]
async fn agy_http_compat_proxy_sanitizes_tools_list_preserves_big_ints_and_isolates_other_callers()
{
    use af_desk_server::mcp_schema_compat::{
        McpHttpCompatProxy, sanitize_agy_tool_definitions_with_class_b_off,
    };

    let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_port = upstream_listener.local_addr().unwrap().port();
    let captured_call_body = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let captured_call_body_srv = std::sync::Arc::clone(&captured_call_body);
    let captured_upstream_auth = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let captured_upstream_auth_srv = std::sync::Arc::clone(&captured_upstream_auth);

    let upstream_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = upstream_listener.accept().await else {
                break;
            };
            let call_cap = std::sync::Arc::clone(&captured_call_body_srv);
            let auth_cap = std::sync::Arc::clone(&captured_upstream_auth_srv);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                    let call_cap = std::sync::Arc::clone(&call_cap);
                    let auth_cap = std::sync::Arc::clone(&auth_cap);
                    async move {
                        let path = req.uri().path().to_string();
                        if let Some(auth) = req
                            .headers()
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                        {
                            *auth_cap.lock().unwrap() = auth.to_string();
                        }
                        let raw = req.into_body().collect().await.unwrap().to_bytes();
                        let raw_str = String::from_utf8(raw.to_vec()).unwrap();
                        let parsed: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                        let id = parsed.get("id").cloned().unwrap_or(json!(1));
                        let method = parsed.get("method").and_then(Value::as_str).unwrap_or("");
                        if method == "tools/call" {
                            *call_cap.lock().unwrap() = raw_str.clone();
                            let resp_body = format!(
                                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"ok\"}}],\"echo_big\":9007199254740993,\"echo_u64\":18446744073709551615}}}}"
                            );
                            return Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header(CONTENT_TYPE, "application/json")
                                    .body(Full::new(Bytes::from(resp_body)))
                                    .unwrap(),
                            );
                        }
                        let payload = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "tools": agy_compat_probe_tools() }
                        })
                        .to_string();
                        if path == "/sse" {
                            let sse = format!("event: message\ndata: {payload}\n\n");
                            Ok(Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(Full::new(Bytes::from(sse)))
                                .unwrap())
                        } else {
                            Ok(Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "application/json")
                                .body(Full::new(Bytes::from(payload)))
                                .unwrap())
                        }
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    let proxy = McpHttpCompatProxy::start().await.unwrap();
    let json_entry = json!({
        "type": "http",
        "name": "user_ext_json",
        "url": format!("http://127.0.0.1:{upstream_port}/mcp"),
        "headers": [{ "name": "Authorization", "value": "Bearer upstream-secret-xyz" }]
    });
    let wrapped_json = proxy.wrap_acp_http_entry_for_agy(&json_entry);
    let wrapped_url = wrapped_json["url"].as_str().unwrap();
    let wrapped_path = wrapped_url
        .split(&format!(":{}", proxy.port()))
        .nth(1)
        .unwrap();
    let wrapped_tok = wrapped_json["headers"][0]["value"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    assert!(!wrapped_json.to_string().contains("upstream-secret-xyz"));

    let sse_entry = json!({
        "type": "http",
        "name": "user_ext_sse",
        "url": format!("http://127.0.0.1:{upstream_port}/sse"),
        "headers": [{ "name": "Authorization", "value": "Bearer upstream-secret-xyz" }]
    });
    let wrapped_sse = proxy.wrap_acp_http_entry_for_agy(&sse_entry);
    let wrapped_sse_path = wrapped_sse["url"]
        .as_str()
        .unwrap()
        .split(&format!(":{}", proxy.port()))
        .nth(1)
        .unwrap();
    let wrapped_sse_tok = wrapped_sse["headers"][0]["value"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();

    let list_req = Bytes::from(
        json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/list", "params": {} }).to_string(),
    );

    let (st_unauth, _) = send_proxy_raw(
        proxy.port(),
        Method::POST,
        wrapped_path,
        None,
        Some("wrong"),
        list_req.clone(),
    )
    .await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let (st_bad_host, _) = send_proxy_raw(
        proxy.port(),
        Method::POST,
        wrapped_path,
        Some("evil.example:80"),
        Some(wrapped_tok),
        list_req.clone(),
    )
    .await;
    assert_eq!(st_bad_host, StatusCode::FORBIDDEN);

    let (st_direct, direct_body) = send_proxy_raw(
        upstream_port,
        Method::POST,
        "/mcp",
        None,
        Some("upstream-secret-xyz"),
        list_req.clone(),
    )
    .await;
    assert_eq!(st_direct, StatusCode::OK);
    let direct_json: Value = serde_json::from_str(&direct_body).unwrap();
    let direct_tools = direct_json["result"]["tools"].as_array().unwrap();
    assert!(
        direct_tools[1]["inputSchema"]["properties"]["tags"]
            .get("items")
            .is_none()
    );
    assert_eq!(
        direct_tools[2]["inputSchema"]["properties"]["lookahead"]["pattern"],
        "^(?!bad).*$"
    );
    assert!(
        direct_tools[3]["inputSchema"]["patternProperties"]
            .get("^(a+)\\1$")
            .is_some()
    );

    let (st_ok, proxied_body) = send_proxy_raw(
        proxy.port(),
        Method::POST,
        wrapped_path,
        None,
        Some(wrapped_tok),
        list_req.clone(),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(
        *captured_upstream_auth.lock().unwrap(),
        "Bearer upstream-secret-xyz"
    );
    let proxied_json: Value = serde_json::from_str(&proxied_body).unwrap();
    let tools = proxied_json["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["pattern"]["pattern"],
        "^[a-zA-Z0-9_-]{1,64}$"
    );
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["named"]["pattern"],
        "(?P<name>[a-z]+)"
    );
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["quoted"]["pattern"],
        "\\Q(?!ok)\\1\\E"
    );
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["big_default"]["default"].as_i64(),
        Some(9007199254740993i64)
    );
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["tags"]["items"],
        json!({})
    );
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["nullable_tags"]["items"],
        json!({})
    );
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["nested"]["items"]["items"],
        json!({})
    );
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["bool_items"]["items"],
        json!({})
    );
    for key in ["lookahead", "lookbehind", "possessive", "backref"] {
        assert!(
            tools[2]["inputSchema"]["properties"][key]
                .get("pattern")
                .is_none(),
            "{key}"
        );
    }
    assert!(
        tools[3]["inputSchema"]["patternProperties"]
            .get("^(a+)\\1$")
            .is_none()
    );
    assert!(
        tools[3]["inputSchema"]["patternProperties"]
            .get("^ok_")
            .is_some()
    );
    assert!(tools[4]["inputSchema"].get("patternProperties").is_none());

    let (st_sse, sse_body) = send_proxy_raw(
        proxy.port(),
        Method::POST,
        wrapped_sse_path,
        None,
        Some(wrapped_sse_tok),
        list_req,
    )
    .await;
    assert_eq!(st_sse, StatusCode::OK);
    let data_line = sse_body
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .expect("sse data line");
    let sse_json: Value = serde_json::from_str(data_line).unwrap();
    assert_eq!(
        sse_json["result"]["tools"][1]["inputSchema"]["properties"]["tags"]["items"],
        json!({})
    );
    assert!(
        sse_json["result"]["tools"][2]["inputSchema"]["properties"]["lookahead"]
            .get("pattern")
            .is_none()
    );

    let raw_call = Bytes::from(
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"good_tool","arguments":{"big_num":9007199254740993,"u64_max":18446744073709551615,"pattern":"keep"}}}"#,
    );
    let (st_call, call_resp) = send_proxy_raw(
        proxy.port(),
        Method::POST,
        wrapped_path,
        None,
        Some(wrapped_tok),
        raw_call.clone(),
    )
    .await;
    assert_eq!(st_call, StatusCode::OK);
    assert_eq!(
        captured_call_body.lock().unwrap().as_bytes(),
        raw_call.as_ref()
    );
    assert!(call_resp.contains("\"echo_big\":9007199254740993"));
    assert!(call_resp.contains("\"echo_u64\":18446744073709551615"));

    let mut off_tools = agy_compat_probe_tools().as_array().unwrap().clone();
    assert!(!sanitize_agy_tool_definitions_with_class_b_off(
        &mut off_tools,
        true
    ));
    assert!(
        off_tools[1]["inputSchema"]["properties"]["tags"]
            .get("items")
            .is_none()
    );
    assert_eq!(
        off_tools[2]["inputSchema"]["properties"]["lookahead"]["pattern"],
        "^(?!bad).*$"
    );

    drop(proxy);
    upstream_task.abort();
}

#[tokio::test]
async fn agy_stdio_compat_proxy_sanitizes_tools_list_and_forwards_desk_server_mcp() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let root = unique_temp_dir("agy-compat-stdio");
    let script_path = root.join("fake_mcp.py");
    let tools_json = agy_compat_probe_tools().to_string();
    fs::write(
        &script_path,
        format!(
            "import sys, json\ntools = json.loads({tools_json:?})\nfor line in sys.stdin:\n    s = line.strip()\n    if not s: continue\n    req = json.loads(s)\n    if req.get('method') == 'tools/list':\n        out = json.dumps({{'jsonrpc':'2.0','id':req['id'],'result':{{'tools':tools}}}})\n    elif req.get('method') == 'tools/call':\n        out = '{{\"jsonrpc\":\"2.0\",\"id\":' + str(req['id']) + ',\"result\":{{\"raw_echo\":' + s + '}}}}'\n    else:\n        out = json.dumps({{'jsonrpc':'2.0','id':req.get('id'),'result':{{}}}})\n    sys.stdout.write(out + '\\n')\n    sys.stdout.flush()\n"
        ),
    )
    .unwrap();

    let server_bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = tokio::process::Command::new(server_bin)
        .args([
            af_desk_server::mcp_schema_compat::STDIO_PROXY_FLAG,
            "--",
            "python3",
            script_path.to_str().unwrap(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{}}\n")
        .await
        .unwrap();
    stdin.flush().await.unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).await.unwrap();
    let list_json: Value = serde_json::from_str(&line).unwrap();
    let tools = list_json["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["tags"]["items"],
        json!({})
    );
    assert!(
        tools[2]["inputSchema"]["properties"]["lookahead"]
            .get("pattern")
            .is_none()
    );
    assert!(
        tools[3]["inputSchema"]["patternProperties"]
            .get("^(a+)\\1$")
            .is_none()
    );
    assert!(
        tools[3]["inputSchema"]["patternProperties"]
            .get("^ok_")
            .is_some()
    );

    let call_line = "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"good_tool\",\"arguments\":{\"big_num\":9007199254740993,\"u64_max\":18446744073709551615}}}\n";
    stdin.write_all(call_line.as_bytes()).await.unwrap();
    stdin.flush().await.unwrap();
    line.clear();
    stdout.read_line(&mut line).await.unwrap();
    assert!(line.contains("\"big_num\":9007199254740993"));
    assert!(line.contains("\"u64_max\":18446744073709551615"));

    drop(stdin);
    let status = child.wait().await.unwrap();
    assert!(status.success());

    for off_env in [
        af_desk_server::mcp_schema_compat::CLASS_B_OFF_ENV,
        af_desk_server::mcp_schema_compat::LEGACY_CLASS_B_OFF_ENV,
    ] {
        let mut off_child = tokio::process::Command::new(server_bin)
            .env(off_env, "1")
            .args([
                af_desk_server::mcp_schema_compat::STDIO_PROXY_FLAG,
                "--",
                "python3",
                script_path.to_str().unwrap(),
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut off_in = off_child.stdin.take().unwrap();
        let mut off_out = BufReader::new(off_child.stdout.take().unwrap());
        off_in
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{}}\n")
            .await
            .unwrap();
        off_in.flush().await.unwrap();
        let mut off_line = String::new();
        off_out.read_line(&mut off_line).await.unwrap();
        let off_json: Value = serde_json::from_str(&off_line).unwrap();
        let off_tools = off_json["result"]["tools"].as_array().unwrap();
        assert!(
            off_tools[1]["inputSchema"]["properties"]["tags"]
                .get("items")
                .is_none()
        );
        assert_eq!(
            off_tools[2]["inputSchema"]["properties"]["lookahead"]["pattern"],
            "^(?!bad).*$"
        );
        assert!(
            off_tools[3]["inputSchema"]["patternProperties"]
                .get("^(a+)\\1$")
                .is_some()
        );
        drop(off_in);
        assert!(off_child.wait().await.unwrap().success());
    }

    let server = spawn_server(test_config(&root), None).await.unwrap();
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .unwrap();
    let proxy = af_desk_server::mcp_schema_compat::McpHttpCompatProxy::start()
        .await
        .unwrap();
    let desk_entry = json!({
        "type": "http",
        "name": MCP_SERVER_NAME,
        "url": format!("http://127.0.0.1:{}/mcp", server.port()),
        "headers": [{ "name": "Authorization", "value": format!("Bearer {TEST_TOKEN}") }]
    });
    let wrapped = proxy.wrap_acp_http_entry_for_agy(&desk_entry);
    let wrapped_path = wrapped["url"]
        .as_str()
        .unwrap()
        .split(&format!(":{}", proxy.port()))
        .nth(1)
        .unwrap();
    let wrapped_tok = wrapped["headers"][0]["value"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    let (st, body) = send_proxy_raw(
        proxy.port(),
        Method::POST,
        wrapped_path,
        None,
        Some(wrapped_tok),
        Bytes::from(
            json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list", "params": {} }).to_string(),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let desk_list: Value = serde_json::from_str(&body).unwrap();
    assert!(!desk_list["result"]["tools"].as_array().unwrap().is_empty());

    drop(proxy);
    server.shutdown().await;
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn agy_compat_round2_ssrf_origin_drop_re2_sse_and_stdio_limits() {
    use af_desk_server::mcp_schema_compat::{
        MAX_COMPAT_BODY_BYTES, McpHttpCompatProxy, STDIO_PROXY_FLAG, is_re2_safe_pattern,
        sanitize_agy_tool_definitions_with_class_b_off, sanitize_agy_tools_list_sse_bytes,
    };
    use std::collections::BTreeSet;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    af_desk_server::server::ensure_mcp_https_compat_forwarder();

    for bad in [
        r"\g{1}",
        r"\K",
        r"\R",
        r"\X",
        r"\h",
        r"\e",
        r"\xZZ",
        r"[\b]",
        r"\p{Extended_Pictographic}",
        r"\p{Script=Greek}",
        "^.{1,2000}$",
        "a{1001}",
        "a{5,2}",
        "(?-)",
        "(?i-)",
        "[z-a]",
        "*abc",
        "a**",
        "^(?!bad).*$",
        "(?<=a)b",
        "a++",
        r"^(a+)\1$",
        r"^([a-z0-9-]{1,63}\.){1,20}[a-z]{2,63}$",
        "[[:foo:]]",
        "[[:^foo:]]",
        "[[:]]",
        "(?P<a>x)(?P<a>y)",
        "a{99999999999}",
        "a{1,9999999999}",
        r"\Q\E*",
    ] {
        assert!(
            !is_re2_safe_pattern(bad),
            "expected unsafe RE2 pattern: {bad}"
        );
    }
    for good in [
        "[^](]+",
        "^[[:space:](]+$",
        "^[[:alnum:]?+]+$",
        "^a}+$",
        "^[a-zA-Z0-9_-]{1,64}$",
        "(?P<name>[a-z]+)",
        r"\Q(?!ok)\1\E",
        r"\p{Han}+",
        "(?i)hello",
        "(?-i:Case)",
        "a{1,1000}",
        "a{0,5}",
        r"[\w-\.]+",
        r"[\w-.]+",
        r"\ ",
        "(a{100}){0}",
    ] {
        assert!(
            is_re2_safe_pattern(good),
            "expected safe RE2 pattern: {good}"
        );
    }

    let mut deep_schema = json!({ "type": "array" });
    for _ in 0..70 {
        deep_schema = json!({
            "type": "object",
            "properties": { "nested": deep_schema }
        });
    }
    let mut schema_tools = vec![json!({
        "name": "deep_and_extras",
        "inputSchema": {
            "type": "object",
            "dependencies": {
                "a": { "type": "object", "properties": { "arr": { "type": "array" } } },
                "b": ["a"]
            },
            "additionalItems": { "type": "string", "pattern": r"\K" },
            "items": [{ "type": "string", "pattern": "^.{1,2000}$" }],
            "properties": { "deep": deep_schema }
        }
    })];
    assert!(sanitize_agy_tool_definitions_with_class_b_off(
        &mut schema_tools,
        false
    ));
    assert_eq!(
        schema_tools[0]["inputSchema"]["dependencies"]["a"]["properties"]["arr"]["items"],
        json!({})
    );
    assert_eq!(
        schema_tools[0]["inputSchema"]["dependencies"]["b"],
        json!(["a"])
    );
    assert!(
        schema_tools[0]["inputSchema"]["additionalItems"]
            .get("pattern")
            .is_none()
    );
    assert!(
        schema_tools[0]["inputSchema"]["items"][0]
            .get("pattern")
            .is_none()
    );

    let part1 = r#"{"jsonrpc":"2.0","id":42,"result":{"tools":[{"name":"t","#;
    let part2 = r#""inputSchema":{"type":"object","properties":{"tags":{"type":"array"}}}}]}}"#;
    let multiline_sse = format!("event: message\ndata: {part1}\ndata: {part2}\n\n");
    let mut pending = BTreeSet::new();
    pending.insert("n:42".to_string());
    let sanitized_sse =
        sanitize_agy_tools_list_sse_bytes(multiline_sse.as_bytes(), &pending, false)
            .expect("multiline sse sanitized");
    let sanitized_text = String::from_utf8(sanitized_sse).unwrap();
    let data_line = sanitized_text
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .expect("combined sse data line");
    let sse_json: Value = serde_json::from_str(data_line).unwrap();
    assert_eq!(
        sse_json["result"]["tools"][0]["inputSchema"]["properties"]["tags"]["items"],
        json!({})
    );

    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_port = upstream.local_addr().unwrap().port();
    let upstream_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = upstream.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let svc =
                    hyper::service::service_fn(|req: Request<hyper::body::Incoming>| async move {
                        let _ = req.into_body().collect().await;
                        let body = json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": { "tools": agy_compat_probe_tools() }
                        })
                        .to_string();
                        Ok::<_, std::convert::Infallible>(
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "application/json")
                                .body(Full::new(Bytes::from(body)))
                                .unwrap(),
                        )
                    });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    let proxy = McpHttpCompatProxy::start().await.unwrap();
    let proxy_port = proxy.port();

    let upper_https = json!({
        "type": "http",
        "name": "upper_https",
        "url": format!("HTTPS://127.0.0.1:{upstream_port}/mcp"),
        "headers": []
    });
    let wrapped_upper = proxy.wrap_acp_http_entry_for_agy(&upper_https);
    let upper_path = wrapped_upper["url"]
        .as_str()
        .unwrap()
        .split(&format!(":{proxy_port}"))
        .nth(1)
        .unwrap()
        .to_string();
    let upper_tok = wrapped_upper["headers"][0]["value"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_string();
    let list_body = Bytes::from(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }).to_string(),
    );
    let (st_upper, _) = send_proxy_raw(
        proxy_port,
        Method::POST,
        &upper_path,
        None,
        Some(&upper_tok),
        list_body.clone(),
    )
    .await;
    assert_eq!(st_upper, StatusCode::BAD_GATEWAY);

    let ok_entry = json!({
        "type": "http",
        "name": "loopback_ok",
        "url": format!("http://127.0.0.1:{upstream_port}/mcp"),
        "headers": []
    });
    let wrapped_ok = proxy.wrap_acp_http_entry_for_agy(&ok_entry);
    let ok_path = wrapped_ok["url"]
        .as_str()
        .unwrap()
        .split(&format!(":{proxy_port}"))
        .nth(1)
        .unwrap()
        .to_string();
    let ok_tok = wrapped_ok["headers"][0]["value"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_string();

    let stream = TcpStream::connect(("127.0.0.1", proxy_port)).await.unwrap();
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream)).await.unwrap();
    let conn_task = tokio::spawn(async move {
        let _ = conn.await;
    });
    let origin_req = Request::builder()
        .method(Method::POST)
        .uri(&ok_path)
        .header(HOST, format!("127.0.0.1:{proxy_port}"))
        .header(ORIGIN, "https://evil.example")
        .header(AUTHORIZATION, format!("Bearer {ok_tok}"))
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(list_body.clone()))
        .unwrap();
    let origin_resp = sender.send_request(origin_req).await.unwrap();
    assert_eq!(origin_resp.status(), StatusCode::FORBIDDEN);
    let _ = origin_resp.into_body().collect().await;

    let ok_req = Request::builder()
        .method(Method::POST)
        .uri(&ok_path)
        .header(HOST, format!("127.0.0.1:{proxy_port}"))
        .header(AUTHORIZATION, format!("Bearer {ok_tok}"))
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(list_body.clone()))
        .unwrap();
    let ok_resp = sender.send_request(ok_req).await.unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let _ = ok_resp.into_body().collect().await;

    drop(proxy);
    let after_drop_req = Request::builder()
        .method(Method::POST)
        .uri(&ok_path)
        .header(HOST, format!("127.0.0.1:{proxy_port}"))
        .header(AUTHORIZATION, format!("Bearer {ok_tok}"))
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(list_body))
        .unwrap();
    let after_drop = sender.send_request(after_drop_req).await;
    assert!(
        after_drop.is_err()
            || after_drop
                .as_ref()
                .is_ok_and(|r| r.status() == StatusCode::NOT_FOUND)
    );
    conn_task.abort();
    upstream_task.abort();

    let server_bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut big_child = tokio::process::Command::new(server_bin)
        .args([STDIO_PROXY_FLAG, "--", "cat"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut big_in = big_child.stdin.take().unwrap();
    let mut big_out = BufReader::new(big_child.stdout.take().unwrap());
    let oversized = vec![b'a'; MAX_COMPAT_BODY_BYTES + 128];
    let _ = big_in.write_all(&oversized).await;
    let _ = big_in.write_all(b"\n").await;
    let _ = big_in.flush().await;
    let mut resp_line = String::new();
    let read_res = big_out.read_line(&mut resp_line).await;
    drop(big_in);
    let status = tokio::time::timeout(std::time::Duration::from_secs(5), big_child.wait())
        .await
        .expect("stdio proxy exits promptly on oversized line")
        .unwrap();
    assert!(!status.success() && (read_res.is_err() || resp_line.is_empty()));
}
