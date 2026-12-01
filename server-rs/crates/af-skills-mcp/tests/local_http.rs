#![cfg(feature = "sep2640-beta")]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStderr, Command, Stdio};
use std::time::{Duration, Instant};

use af_skills_mcp::beta_sep2640::{BETA_PROTOCOL_VERSION, CACHE_TTL_MS, SKILLS_EXTENSION_KEY};
use common::{
    PROTOCOL_META_KEY, QA_LEGACY_URI, QA_NATIVE_URI, qa_summary_source, validate_cacheable,
    validate_native_skill, verify_read_bytes,
};
use serde_json::{Value, json};

const TOKEN: &str = "test-token-Zx81qLk";
const QA_NATIVE_URI_BASE64: &str =
    "=?base64?c2tpbGw6Ly9kZXNrL3JlbGVhc2VzLzEuMC4wL3FhLXN1bW1hcnkvU0tJTEwubWQ=?=";

struct Server {
    child: Child,
    stderr: BufReader<ChildStderr>,
    port: u16,
}

impl Server {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_desk-skills"))
            .args(["--listen-local", "127.0.0.1:0"])
            .env_clear()
            .env("DESK_SKILLS_TOKEN", TOKEN)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn desk-skills");
        let mut stderr = BufReader::new(child.stderr.take().expect("stderr"));
        let mut banner = String::new();
        stderr.read_line(&mut banner).expect("banner");
        let port = banner
            .trim()
            .strip_prefix("desk-skills listening on http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/mcp"))
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected banner: {banner}"));
        assert!(!banner.contains(TOKEN));
        Self {
            child,
            stderr,
            port,
        }
    }

    fn send(&self, request: &Request) -> Response {
        exchange(self.port, &request.encode())
    }

    fn rpc(&self, method: &str, params: Value) -> Response {
        self.send(&Request::rpc(method, params))
    }

    fn finish_and_collect_stderr(mut self) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let mut rest = String::new();
        let _ = self.stderr.read_to_string(&mut rest);
        rest
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone)]
struct Request {
    method: String,
    path: String,
    version: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Request {
    fn rpc(method: &str, params: Value) -> Self {
        let mut params = params;
        params["_meta"] = json!({ PROTOCOL_META_KEY: BETA_PROTOCOL_VERSION });
        let body = json!({"jsonrpc":"2.0","id":7,"method":method,"params":params}).to_string();
        let mut request = Self {
            method: "POST".to_string(),
            path: "/mcp".to_string(),
            version: "HTTP/1.1".to_string(),
            headers: Vec::new(),
            body,
        };
        request
            .set("Host", "127.0.0.1")
            .set("Authorization", &format!("Bearer {TOKEN}"))
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream")
            .set("MCP-Protocol-Version", BETA_PROTOCOL_VERSION)
            .set("Mcp-Method", method);
        if method == "resources/read" {
            let uri = request_uri(&request.body);
            request.set("Mcp-Name", &uri);
        }
        request
    }

    fn raw_body(mut self, body: &str) -> Self {
        self.body = body.to_string();
        self
    }

    fn with_method(mut self, method: &str) -> Self {
        self.method = method.to_string();
        self
    }

    fn with_version(mut self, version: &str) -> Self {
        self.version = version.to_string();
        self
    }

    fn adding(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    fn with_path(mut self, path: &str) -> Self {
        self.path = path.to_string();
        self
    }

    fn set(&mut self, name: &str, value: &str) -> &mut Self {
        self.remove(name);
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    fn with(mut self, name: &str, value: &str) -> Self {
        self.set(name, value);
        self
    }

    fn without(mut self, name: &str) -> Self {
        self.remove(name);
        self
    }

    fn remove(&mut self, name: &str) {
        self.headers
            .retain(|(key, _)| !key.eq_ignore_ascii_case(name));
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = format!("{} {} {}\r\n", self.method, self.path, self.version);
        for (name, value) in &self.headers {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
        let has_length = self
            .headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("content-length"));
        if !has_length {
            out.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        out.push_str("\r\n");
        out.push_str(&self.body);
        out.into_bytes()
    }
}

fn request_uri(body: &str) -> String {
    let parsed: Value = serde_json::from_str(body).expect("body json");
    parsed["params"]["uri"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|err| {
            panic!(
                "body is not json ({err}): {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn error_code(&self) -> i64 {
        self.json()["error"]["code"].as_i64().expect("error code")
    }

    fn result(&self) -> Value {
        assert_eq!(self.status, 200, "{}", String::from_utf8_lossy(&self.body));
        let body = self.json();
        assert!(body.get("error").is_none(), "{body}");
        body["result"].clone()
    }
}

fn exchange(port: u16, raw: &[u8]) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    stream.write_all(raw).expect("write");
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    parse_response(&bytes)
}

fn parse_response(bytes: &[u8]) -> Response {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no response head: {:?}", String::from_utf8_lossy(bytes)));
    let head = std::str::from_utf8(&bytes[..split]).expect("head utf8");
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .expect("status");
    let headers = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    Response {
        status,
        headers,
        body: bytes[split + 4..].to_vec(),
    }
}

fn run_failing(args: &[&str], token: Option<&str>) -> (std::process::ExitStatus, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_desk-skills"));
    command
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(token) = token {
        command.env("DESK_SKILLS_TOKEN", token);
    }
    let mut child = command.spawn().expect("spawn");
    let started = std::time::Instant::now();
    while child.try_wait().expect("try_wait").is_none() {
        if started.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("desk-skills kept running instead of refusing {args:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().expect("output");
    assert!(output.stdout.is_empty());
    (
        output.status,
        String::from_utf8_lossy(&output.stderr).to_string(),
    )
}

#[test]
fn happy_path_discover_list_get_read_with_matching_digest_and_size() {
    let server = Server::start();
    let source = qa_summary_source();

    let discover = server.rpc("server/discover", json!({})).result();
    validate_cacheable(&discover, CACHE_TTL_MS, "private").expect("discover cacheable");
    assert_eq!(
        discover["supportedVersions"],
        json!([BETA_PROTOCOL_VERSION])
    );
    assert_eq!(
        discover["capabilities"]["extensions"],
        json!({ SKILLS_EXTENSION_KEY: {} })
    );
    assert_eq!(discover["capabilities"]["resources"], json!({}));
    assert!(discover["capabilities"].get("tools").is_none());
    assert!(discover["capabilities"].get("prompts").is_none());

    let expected_total = af_skills_mcp::publish::load_embedded_publish_config()
        .expect("publish config")
        .len();
    let list_response = server.rpc("skills/list", json!({}));
    assert_eq!(
        list_response.header("Content-Type"),
        Some("application/json")
    );
    let list = list_response.result();
    validate_cacheable(&list, CACHE_TTL_MS, "private").expect("list cacheable");
    let skill = list["skills"][0].clone();
    let mut total_listed = list["skills"].as_array().expect("skills").len();
    let mut cursor = list
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    while let Some(c) = cursor {
        let next = server.rpc("skills/list", json!({"cursor": c})).result();
        validate_cacheable(&next, CACHE_TTL_MS, "private").expect("next page cacheable");
        total_listed += next["skills"].as_array().expect("skills").len();
        cursor = next
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(ToString::to_string);
    }
    assert_eq!(total_listed, expected_total);
    assert_eq!(skill["uri"], QA_NATIVE_URI);
    validate_native_skill(&skill, &source).expect("valid skill");

    let got = server
        .rpc("skills/get", json!({"uri": QA_NATIVE_URI}))
        .result();
    validate_cacheable(&got, CACHE_TTL_MS, "private").expect("get cacheable");
    assert_eq!(got["skill"], skill);

    let read = server
        .rpc("resources/read", json!({"uri": QA_NATIVE_URI}))
        .result();
    validate_cacheable(&read, CACHE_TTL_MS, "private").expect("read cacheable");
    let text = read["contents"][0]["text"].as_str().expect("text");
    assert_eq!(read["contents"][0]["uri"], QA_NATIVE_URI);
    assert_eq!(text, source);
    verify_read_bytes(&skill["resources"][0], text).expect("digest and size");

    let ping = server.rpc("ping", json!({})).result();
    assert_eq!(ping, json!({"resultType": "complete"}));
    let resources = server.rpc("resources/list", json!({})).result();
    validate_cacheable(&resources, CACHE_TTL_MS, "private").expect("resources/list cacheable");
    assert_eq!(resources["resources"][0]["uri"], QA_NATIVE_URI);
}

#[test]
fn bearer_token_is_required_and_compared_exactly() {
    let server = Server::start();
    let wrong = format!("{TOKEN}x");
    let truncated = &TOKEN[..TOKEN.len() - 1];
    let cases: Vec<(&str, Request)> = vec![
        (
            "wrong token",
            Request::rpc("ping", json!({})).with("Authorization", "Bearer nope"),
        ),
        (
            "longer token",
            Request::rpc("ping", json!({})).with("Authorization", &format!("Bearer {wrong}")),
        ),
        (
            "shorter token",
            Request::rpc("ping", json!({})).with("Authorization", &format!("Bearer {truncated}")),
        ),
        (
            "missing header",
            Request::rpc("ping", json!({})).without("Authorization"),
        ),
        (
            "empty bearer",
            Request::rpc("ping", json!({})).with("Authorization", "Bearer "),
        ),
        (
            "basic scheme",
            Request::rpc("ping", json!({})).with("Authorization", &format!("Basic {TOKEN}")),
        ),
        (
            "bare token",
            Request::rpc("ping", json!({})).with("Authorization", TOKEN),
        ),
    ];
    for (label, request) in cases {
        let response = server.send(&request);
        assert_eq!(response.status, 401, "{label}");
        assert_eq!(
            response.header("WWW-Authenticate"),
            Some("Bearer"),
            "{label}"
        );
        assert!(response.body.is_empty(), "{label}");
    }
    let lowercase_scheme =
        Request::rpc("ping", json!({})).with("authorization", &format!("bearer {TOKEN}"));
    assert_eq!(server.send(&lowercase_scheme).status, 200);

    let unauthenticated_before_body =
        server.send(&Request::rpc("tools/list", json!({})).without("Authorization"));
    assert_eq!(unauthenticated_before_body.status, 401);

    let stderr = server.finish_and_collect_stderr();
    for secret in [TOKEN, wrong.as_str(), truncated] {
        assert!(!stderr.contains(secret), "stderr leaked a token: {stderr}");
    }
}

#[test]
fn any_origin_header_is_forbidden_even_with_a_valid_token() {
    let server = Server::start();
    for origin in ["http://evil.example", "http://127.0.0.1", "null", ""] {
        let response = server.send(&Request::rpc("ping", json!({})).with("Origin", origin));
        assert_eq!(response.status, 403, "origin {origin:?}");
        assert_eq!(response.error_code(), -32600);
    }
    assert_eq!(server.rpc("ping", json!({})).status, 200);
}

#[test]
fn protocol_version_header_and_meta_must_agree_and_be_supported() {
    let server = Server::start();
    let mismatch = server
        .send(&Request::rpc("skills/list", json!({})).with("MCP-Protocol-Version", "2025-11-25"));
    assert_eq!(mismatch.status, 400);
    assert_eq!(mismatch.error_code(), -32022);
    assert_eq!(mismatch.json()["error"]["data"]["requested"], "2025-11-25");

    let header_only_unsupported =
        json!({"jsonrpc":"2.0","id":7,"method":"skills/list","params":{}});
    let unsupported_without_meta = server.send(
        &Request::rpc("skills/list", json!({}))
            .raw_body(&header_only_unsupported.to_string())
            .with("MCP-Protocol-Version", "2025-06-18"),
    );
    assert_eq!(unsupported_without_meta.status, 400);
    assert_eq!(unsupported_without_meta.error_code(), -32022);
    assert_eq!(
        unsupported_without_meta.json()["error"]["data"],
        json!({"supported": [BETA_PROTOCOL_VERSION], "requested": "2025-06-18"})
    );

    let stale_meta = json!({
        "jsonrpc":"2.0","id":7,"method":"skills/list",
        "params":{"_meta":{PROTOCOL_META_KEY:"2025-11-25"}}
    });
    let meta_disagrees =
        server.send(&Request::rpc("skills/list", json!({})).raw_body(&stale_meta.to_string()));
    assert_eq!(meta_disagrees.status, 400);
    assert_eq!(meta_disagrees.error_code(), -32020);

    let missing_header =
        server.send(&Request::rpc("skills/list", json!({})).without("MCP-Protocol-Version"));
    assert_eq!(missing_header.status, 400);
    assert_eq!(missing_header.error_code(), -32020);

    let body_without_meta =
        json!({"jsonrpc":"2.0","id":7,"method":"skills/list","params":{}}).to_string();
    let missing_meta =
        server.send(&Request::rpc("skills/list", json!({})).raw_body(&body_without_meta));
    assert_eq!(missing_meta.status, 400);
    assert_eq!(missing_meta.error_code(), -32020);

    let old_body = json!({
        "jsonrpc":"2.0","id":7,"method":"skills/list",
        "params":{"_meta":{PROTOCOL_META_KEY:"2025-11-25"}}
    })
    .to_string();
    let unsupported = server.send(
        &Request::rpc("skills/list", json!({}))
            .raw_body(&old_body)
            .with("MCP-Protocol-Version", "2025-11-25"),
    );
    assert_eq!(unsupported.status, 400);
    assert_eq!(unsupported.error_code(), -32022);
    assert_eq!(
        unsupported.json()["error"]["data"],
        json!({"supported": [BETA_PROTOCOL_VERSION], "requested": "2025-11-25"})
    );
}

#[test]
fn mcp_method_and_mcp_name_headers_must_match_the_body() {
    let server = Server::start();
    let wrong_method =
        server.send(&Request::rpc("skills/list", json!({})).with("Mcp-Method", "skills/get"));
    assert_eq!(wrong_method.status, 400);
    assert_eq!(wrong_method.error_code(), -32020);
    let missing_method = server.send(&Request::rpc("skills/list", json!({})).without("Mcp-Method"));
    assert_eq!(missing_method.status, 400);
    assert_eq!(missing_method.error_code(), -32020);

    let read = Request::rpc("resources/read", json!({"uri": QA_NATIVE_URI}));
    let wrong_name = server.send(
        &read
            .clone()
            .with("Mcp-Name", "skill://desk/releases/1.0.0/other/SKILL.md"),
    );
    assert_eq!(wrong_name.status, 400);
    assert_eq!(wrong_name.error_code(), -32020);
    let missing_name = server.send(&read.clone().without("Mcp-Name"));
    assert_eq!(missing_name.status, 400);
    assert_eq!(missing_name.error_code(), -32020);

    let encoded = server.send(&read.clone().with("Mcp-Name", QA_NATIVE_URI_BASE64));
    assert_eq!(encoded.status, 200);
    let bad_encoding = server.send(&read.clone().with("Mcp-Name", "=?base64?!!!!?="));
    assert_eq!(bad_encoding.status, 400);
    let wrong_encoded = server.send(&read.with("Mcp-Name", "=?base64?c2tpbGw6Ly94?="));
    assert_eq!(wrong_encoded.status, 400);
}

#[test]
fn internal_and_non_read_only_methods_are_not_found_over_http() {
    let server = Server::start();
    let methods = [
        ("tools/list", json!({})),
        ("tools/call", json!({"name":"skills_list","arguments":{}})),
        ("prompts/list", json!({})),
        ("prompts/get", json!({"name":"qa-summary"})),
        (
            "initialize",
            json!({"protocolVersion": BETA_PROTOCOL_VERSION}),
        ),
        ("resources/templates/list", json!({})),
        ("resources/subscribe", json!({"uri": QA_NATIVE_URI})),
        ("logging/setLevel", json!({"level":"debug"})),
        ("skills/publish", json!({})),
    ];
    for (method, params) in methods {
        let response = server.rpc(method, params);
        assert_eq!(response.status, 404, "{method}");
        assert_eq!(response.error_code(), -32601, "{method}");
        assert_eq!(response.json()["id"], 7);
    }
}

#[test]
fn only_post_to_the_single_endpoint_is_served() {
    let server = Server::start();
    for method in ["GET", "DELETE", "PUT", "HEAD", "OPTIONS"] {
        let response = server.send(&Request::rpc("ping", json!({})).with_method(method));
        assert_eq!(response.status, 405, "{method}");
        assert_eq!(response.header("Allow"), Some("POST"));
    }
    let bare_get = exchange(server.port, b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert_eq!(bare_get.status, 405);
    for path in ["/", "/mcp/", "/mcp?x=1", "/MCP", "/skills", "/../mcp"] {
        let response = server.send(&Request::rpc("ping", json!({})).with_path(path));
        assert_eq!(response.status, 404, "{path}");
    }
}

#[test]
fn content_type_accept_and_body_rules_are_enforced() {
    let server = Server::start();
    let base = Request::rpc("ping", json!({}));
    assert_eq!(
        server
            .send(&base.clone().with("Content-Type", "text/plain"))
            .status,
        415
    );
    assert_eq!(
        server.send(&base.clone().without("Content-Type")).status,
        415
    );
    assert_eq!(
        server
            .send(
                &base
                    .clone()
                    .with("Content-Type", "application/json; charset=utf-8")
            )
            .status,
        200
    );
    assert_eq!(
        server
            .send(&base.clone().with("Accept", "application/json"))
            .status,
        406
    );
    assert_eq!(
        server
            .send(&base.clone().with("Accept", "text/event-stream"))
            .status,
        406
    );
    assert_eq!(server.send(&base.clone().without("Accept")).status, 406);

    let invalid_json = server.send(&base.clone().raw_body("{not json"));
    assert_eq!(invalid_json.status, 400);
    assert_eq!(invalid_json.error_code(), -32700);
    let batch = server.send(
        &base
            .clone()
            .raw_body("[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}]"),
    );
    assert_eq!(batch.status, 400);
    assert_eq!(batch.error_code(), -32600);
    let response_message = server.send(
        &base
            .clone()
            .raw_body("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}"),
    );
    assert_eq!(response_message.status, 400);
    let null_id = server.send(
        &base
            .clone()
            .raw_body("{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"ping\"}"),
    );
    assert_eq!(null_id.status, 400);

    let oversized_claim = server.send(&base.clone().with("Content-Length", "2097152"));
    assert_eq!(oversized_claim.status, 413);
    let no_length = exchange(
        server.port,
        format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    assert_eq!(no_length.status, 411);
    let huge_header = server.send(&base.clone().with("X-Padding", &"a".repeat(20_000)));
    assert_eq!(huge_header.status, 431);
    let garbage = exchange(server.port, b"\x00\x01garbage\r\n\r\n");
    assert_eq!(garbage.status, 400);
    assert_eq!(server.send(&base).status, 200);
}

#[test]
fn notifications_are_accepted_with_an_empty_202() {
    let server = Server::start();
    let body = json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string();
    let response = server.send(&Request::rpc("ping", json!({})).raw_body(&body));
    assert_eq!(response.status, 202);
    assert!(response.body.is_empty());

    let unauthenticated = server.send(
        &Request::rpc("ping", json!({}))
            .raw_body(&body)
            .without("Authorization"),
    );
    assert_eq!(unauthenticated.status, 401);
}

#[test]
fn application_errors_are_json_rpc_errors_with_status_200() {
    let server = Server::start();
    let unknown = server.rpc(
        "resources/read",
        json!({"uri": "skill://desk/releases/9.9.9/qa-summary/SKILL.md"}),
    );
    assert_eq!(unknown.status, 200);
    assert_eq!(unknown.error_code(), -32602);
    let legacy = server
        .rpc("resources/read", json!({"uri": QA_LEGACY_URI}))
        .result();
    validate_cacheable(&legacy, CACHE_TTL_MS, "private").expect("legacy uri cacheable over http");
    assert_eq!(legacy["contents"][0]["text"], qa_summary_source());
    let unknown_get = server.rpc("skills/get", json!({"uri": "skill://nope/x/SKILL.md"}));
    assert_eq!(unknown_get.status, 200);
    assert_eq!(unknown_get.error_code(), -32602);
}

#[test]
fn a_stalled_connection_does_not_block_other_clients() {
    let server = Server::start();
    let mut stalled = TcpStream::connect(("127.0.0.1", server.port)).expect("connect");
    stalled
        .write_all(b"POST /mcp HTTP/1.1\r\nAuthorization: Bearer ")
        .expect("partial write");
    let started = Instant::now();
    assert_eq!(server.rpc("ping", json!({})).status, 200);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "ping waited {:?} behind a stalled connection",
        started.elapsed()
    );
    drop(stalled);
}

#[test]
fn startup_refuses_non_loopback_addresses() {
    for addr in [
        "0.0.0.0:0",
        "[::]:0",
        "192.168.1.10:8080",
        "10.0.0.1:1",
        "localhost:0",
        "127.0.0.1",
        "8080",
    ] {
        let (status, stderr) = run_failing(&["--listen-local", addr], Some(TOKEN));
        assert!(!status.success(), "{addr} must be refused");
        assert!(!stderr.contains(TOKEN));
        assert!(!stderr.contains("listening"), "{addr}: {stderr}");
    }
    let (_, stderr) = run_failing(&["--listen-local", "0.0.0.0:0"], Some(TOKEN));
    assert!(stderr.contains("non-loopback"), "{stderr}");
}

#[test]
fn startup_refuses_missing_or_unusable_tokens() {
    for token in [None, Some(""), Some("has space"), Some("tab\there")] {
        let (status, stderr) = run_failing(&["--listen-local", "127.0.0.1:0"], token);
        assert!(!status.success(), "token {token:?} must be refused");
        assert!(stderr.contains("DESK_SKILLS_TOKEN"), "{stderr}");
        assert!(!stderr.contains("listening"), "{stderr}");
    }
}

#[test]
fn startup_refuses_incompatible_flag_combinations() {
    for args in [
        vec!["--listen-local", "127.0.0.1:0", "--no-beta"],
        vec!["--listen-local", "127.0.0.1:0", "--mode", "standard"],
        vec!["--listen-local", "127.0.0.1:0", "--print-config", "claude"],
        vec![
            "--listen-local",
            "127.0.0.1:0",
            "--listen-local",
            "127.0.0.1:0",
        ],
    ] {
        let (status, stderr) = run_failing(&args, Some(TOKEN));
        assert!(!status.success(), "{args:?}");
        assert!(!stderr.contains("listening"), "{args:?}: {stderr}");
    }
}

#[test]
fn a_dripping_head_is_cut_off_by_the_head_deadline() {
    let server = Server::start();
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(12)))
        .expect("timeout");
    stream
        .write_all(b"POST /mcp HTTP/1.1\r\nX-Drip: ")
        .expect("partial head");
    let mut dripper = stream.try_clone().expect("clone");
    let drip = std::thread::spawn(move || {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if dripper.write_all(b"a").is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let elapsed = started.elapsed();
    assert_eq!(parse_response(&bytes).status, 408);
    assert!(
        elapsed < Duration::from_millis(4500),
        "head deadline took {elapsed:?}"
    );
    drip.join().expect("dripper");
}

#[test]
fn the_connection_cap_answers_503_immediately_and_recovers() {
    let server = Server::start();
    let held: Vec<TcpStream> = (0..32)
        .map(|_| TcpStream::connect(("127.0.0.1", server.port)).expect("connect"))
        .collect();
    let started = Instant::now();
    let busy = server.rpc("ping", json!({}));
    assert_eq!(busy.status, 503);
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(held);
    let deadline = Instant::now() + Duration::from_secs(3);
    let recovered = loop {
        let status = server.rpc("ping", json!({})).status;
        if status == 200 || Instant::now() > deadline {
            break status;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(recovered, 200);
}

#[test]
fn ambiguous_framing_and_duplicate_security_headers_are_rejected() {
    let server = Server::start();
    let base = Request::rpc("ping", json!({}));
    let length = base.body.len().to_string();
    assert_eq!(server.send(&base).status, 200);

    let chunked = server.send(&base.clone().adding("Transfer-Encoding", "chunked"));
    assert_eq!(chunked.status, 411);

    let twin_lengths = server.send(
        &base
            .clone()
            .adding("Content-Length", &length)
            .adding("Content-Length", &length),
    );
    assert_eq!(twin_lengths.status, 400);

    let twin_auth = server.send(
        &base
            .clone()
            .adding("Authorization", &format!("Bearer {TOKEN}")),
    );
    assert_eq!(twin_auth.status, 400);

    let twin_host = server.send(&base.clone().adding("Host", "127.0.0.1"));
    assert_eq!(twin_host.status, 400);

    let twin_content_type = server.send(&base.clone().adding("Content-Type", "application/json"));
    assert_eq!(twin_content_type.status, 400);

    let mut many = base.clone();
    for index in 0..70 {
        many = many.adding(&format!("X-Pad-{index}"), "1");
    }
    assert_eq!(server.send(&many).status, 431);
}

#[test]
fn only_http_1_0_and_1_1_request_lines_are_accepted() {
    let server = Server::start();
    let base = Request::rpc("ping", json!({}));
    assert_eq!(
        server.send(&base.clone().with_version("HTTP/1.0")).status,
        200
    );
    for version in ["HTTP/1.2", "HTTP/2.0", "HTTP/1.1x", "HTTP/1."] {
        let response = server.send(&base.clone().with_version(version));
        assert_eq!(response.status, 505, "{version}");
    }
    assert_eq!(server.send(&base.with_version("FOO/1.1")).status, 400);
}

#[test]
fn host_header_must_name_a_loopback_host() {
    let server = Server::start();
    let base = Request::rpc("ping", json!({}));
    for host in [
        "127.0.0.1",
        "127.0.0.1:8080",
        "127.5.5.5",
        "localhost",
        "LOCALHOST:65535",
        "[::1]",
        "[::1]:80",
    ] {
        assert_eq!(
            server.send(&base.clone().with("Host", host)).status,
            200,
            "{host}"
        );
    }
    for host in [
        "evil.example",
        "evil.example:80",
        "127.0.0.1.evil.example",
        "localhost.evil.example",
        "localhost:abc",
        "localhost:",
        "localhost:123456",
        "[::2]",
        "[::1",
        "::1",
        "0.0.0.0",
        "192.168.0.1",
        "",
    ] {
        let response = server.send(&base.clone().with("Host", host));
        assert_eq!(response.status, 403, "{host:?}");
        assert_eq!(response.error_code(), -32600);
    }
    let rebinding_without_token = server.send(
        &base
            .clone()
            .with("Host", "attacker.example")
            .without("Authorization"),
    );
    assert_eq!(rebinding_without_token.status, 403);
    assert_eq!(server.send(&base.without("Host")).status, 400);
}

#[test]
fn mcp_name_without_base64_sentinel_must_be_printable_ascii() {
    let server = Server::start();
    for uri in [
        "skill://desk/releases/1.0.0/qa-sumé/SKILL.md",
        "skill://desk/releases/1.0.0/qa\tsummary/SKILL.md",
    ] {
        let response = server.rpc("resources/read", json!({"uri": uri}));
        assert_eq!(response.status, 400, "{uri:?}");
        assert_eq!(response.error_code(), -32020, "{uri:?}");
    }
    let encoded = server.send(
        &Request::rpc(
            "resources/read",
            json!({"uri": "skill://desk/releases/1.0.0/qa-sumé/SKILL.md"}),
        )
        .with(
            "Mcp-Name",
            "=?base64?c2tpbGw6Ly9kZXNrL3JlbGVhc2VzLzEuMC4wL3FhLXN1bcOpL1NLSUxMLm1k?=",
        ),
    );
    assert_eq!(encoded.status, 200);
    assert_eq!(encoded.error_code(), -32602);
}

#[test]
fn a_silent_connection_is_cut_off_by_the_head_deadline() {
    let server = Server::start();
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(12)))
        .expect("timeout");
    let started = Instant::now();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let elapsed = started.elapsed();
    assert_eq!(parse_response(&bytes).status, 408);
    assert!(
        elapsed < Duration::from_millis(4500),
        "head deadline took {elapsed:?}"
    );
}
