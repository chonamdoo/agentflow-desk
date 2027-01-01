use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write_bots::{AppendMemoryNoteInput, PinBotSkillInput};
use af_desk_server::body_limit::MCP_BODY_LIMIT_BYTES;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "mcp-sec-p0-install-token-0123456789abcdef";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-mcp-sec-p0-{label}-{}-{nanos}",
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
        version: "0.0.0-mcp-sec-p0".to_string(),
        instance_id: "inst-mcp-sec-p0".to_string(),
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

async fn send_bytes(
    port: u16,
    path: &str,
    bearer: Option<&str>,
    body: Bytes,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(CONTENT_TYPE, "application/json");
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = builder.body(Full::new(body)).expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes).expect("json body");
    (status, parsed)
}

async fn send_json(
    port: u16,
    path: &str,
    bearer: Option<&str>,
    payload: &Value,
) -> (StatusCode, Value) {
    let bytes = Bytes::from(serde_json::to_vec(payload).expect("serialize"));
    send_bytes(port, path, bearer, bytes).await
}

async fn send_raw_chunked_unauth(port: u16, path: &str, total_bytes: usize) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw");
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.expect("write head");

    let chunk_size = 64 * 1024;
    let chunk_buf = vec![b'a'; chunk_size];
    let mut remaining = total_bytes;
    while remaining > 0 {
        let take = remaining.min(chunk_size);
        let prefix = format!("{take:x}\r\n");
        if stream.write_all(prefix.as_bytes()).await.is_err() {
            break;
        }
        if stream.write_all(&chunk_buf[..take]).await.is_err() {
            break;
        }
        if stream.write_all(b"\r\n").await.is_err() {
            break;
        }
        remaining -= take;
    }
    let _ = stream.write_all(b"0\r\n\r\n").await;
    let _ = stream.flush().await;

    let mut resp = Vec::new();
    let _ = stream.read_to_end(&mut resp).await;
    String::from_utf8_lossy(&resp).into_owned()
}

fn build_exact_ping_body(target_len: usize) -> Bytes {
    let prefix = br#"{"jsonrpc":"2.0","id":77,"method":"ping"}"#;
    assert!(target_len >= prefix.len());
    let mut out = Vec::with_capacity(target_len);
    out.extend_from_slice(&prefix[..prefix.len() - 1]);
    out.resize(target_len - 1, b' ');
    out.push(b'}');
    assert_eq!(out.len(), target_len);
    Bytes::from(out)
}

#[tokio::test]
async fn mcp_caps_oversized_body_before_auth_over_real_loopback_http() {
    let root = unique_temp_dir("body-cap");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let oversized = Bytes::from(vec![b'a'; MCP_BODY_LIMIT_BYTES + 1]);

    let (st_unauth_big, body_unauth_big) = send_bytes(port, "/mcp", None, oversized.clone()).await;
    assert_eq!(st_unauth_big, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body_unauth_big["error"]["code"], "payload_too_large");
    assert!(
        body_unauth_big["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains(&MCP_BODY_LIMIT_BYTES.to_string())
    );

    let (st_bad_tok_big, body_bad_tok_big) =
        send_bytes(port, "/mcp", Some("wrong-token"), oversized.clone()).await;
    assert_eq!(st_bad_tok_big, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body_bad_tok_big["error"]["code"], "payload_too_large");

    for path in ["/%6dcp", "/x/../mcp"] {
        let (st_alias, body_alias) = send_bytes(port, path, None, oversized.clone()).await;
        assert_eq!(
            st_alias,
            StatusCode::PAYLOAD_TOO_LARGE,
            "path={path} body={body_alias}"
        );
        assert_eq!(body_alias["error"]["code"], "payload_too_large");
    }

    let raw_chunked = send_raw_chunked_unauth(port, "/mcp", MCP_BODY_LIMIT_BYTES + 1).await;
    assert!(
        raw_chunked.starts_with("HTTP/1.1 413"),
        "expected 413 for chunked unauth /mcp body, got: {raw_chunked}"
    );
    assert!(raw_chunked.contains("payload_too_large"));

    let (st_unauth_small, body_unauth_small) = send_json(
        port,
        "/mcp",
        None,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .await;
    assert_eq!(st_unauth_small, StatusCode::UNAUTHORIZED);
    assert_eq!(body_unauth_small["error"]["code"], -32001);

    let (st_auth_exact, body_auth_exact) = send_bytes(
        port,
        "/mcp",
        Some(TEST_TOKEN),
        build_exact_ping_body(MCP_BODY_LIMIT_BYTES),
    )
    .await;
    assert_eq!(
        st_auth_exact,
        StatusCode::OK,
        "exact cap ping failed: {body_auth_exact}"
    );
    assert_eq!(body_auth_exact["id"], 77);
    assert_eq!(body_auth_exact["result"], json!({}));

    let (st_auth_big, body_auth_big) = send_bytes(port, "/mcp", Some(TEST_TOKEN), oversized).await;
    assert_eq!(st_auth_big, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body_auth_big["error"]["code"], "payload_too_large");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_enforces_cross_bot_idor_and_global_tool_scopes_over_real_loopback_http() {
    let root = unique_temp_dir("idor-http");
    let server = spawn_server(test_config(&root), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");

    let bot_a = db
        .create_bot(&json!({
            "botId": "http-bot-a",
            "slug": "http-bot-a-slug",
            "name": "HTTP Bot A",
            "kind": "specialist",
            "autonomyLevel": 1
        }))
        .expect("create bot a")["botId"]
        .as_str()
        .expect("bot a id")
        .to_string();
    let bot_b = db
        .create_bot(&json!({
            "botId": "http-bot-b",
            "slug": "http-bot-b-slug",
            "name": "HTTP Bot B",
            "kind": "specialist",
            "autonomyLevel": 1
        }))
        .expect("create bot b")["botId"]
        .as_str()
        .expect("bot b id")
        .to_string();

    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: &bot_a,
        note_id: "note-http-a",
        title: "HTTP Bot A Note",
        body: "Visible to Bot A",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("seed bot a note");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: &bot_b,
        note_id: "note-http-b",
        title: "HTTP Bot B Secret",
        body: "Top secret Bot B payload",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("seed bot b note");

    let commit_hex = "0123456789abcdef0123456789abcdef01234567";
    let sha_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222222222222222222222222222";
    db.pin_bot_skill(PinBotSkillInput {
        bot_id: &bot_a,
        skill_id: "http-skill-a",
        git_commit: commit_hex,
        tree_sha256: sha_a,
        name: "Skill A",
        description: "Bot A skill",
        triggers: &["a".to_string()],
        allowed_tools: &[],
        version: Some("1.0.0"),
        manifest: &json!({ "name": "http-skill-a" }),
        instructions_bytes: 32,
        origin: "owner",
    })
    .expect("pin a");
    db.pin_bot_skill(PinBotSkillInput {
        bot_id: &bot_b,
        skill_id: "http-skill-b-private",
        git_commit: commit_hex,
        tree_sha256: sha_b,
        name: "Skill B",
        description: "Bot B skill",
        triggers: &["b".to_string()],
        allowed_tools: &[],
        version: Some("1.0.0"),
        manifest: &json!({ "name": "http-skill-b-private" }),
        instructions_bytes: 32,
        origin: "owner",
    })
    .expect("pin b");

    let (sess, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create sess");
    db.issue_mcp_token("http-bot-a-tok", "bot", &bot_a, None)
        .expect("issue bot a tok");
    db.issue_mcp_token("http-sess-tok", "session", &sess.id, None)
        .expect("issue sess tok");
    db.issue_mcp_token("http-admin-tok", "admin", "admin-owner", None)
        .expect("issue admin tok");
    db.issue_mcp_token("http-host-tok", "host", "host-owner", None)
        .expect("issue host tok");

    for (req_id, tool_name, target_bot) in [
        (1, "desk_bots_memory_pack", bot_b.as_str()),
        (2, "desk_bots_memory_pack", "http-bot-b-slug"),
        (3, "desk_bots_memory_pack", "nonexistent-bot"),
        (4, "desk_bots_skills_list", bot_b.as_str()),
        (5, "desk_bots_skills_list", "http-bot-b-slug"),
        (6, "desk_bots_skills_list", "nonexistent-bot"),
    ] {
        let (st_idor, resp_idor) = send_json(
            port,
            "/mcp",
            Some("http-bot-a-tok"),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {
                    "name": tool_name,
                    "arguments": { "botId": target_bot }
                }
            }),
        )
        .await;
        assert_eq!(
            st_idor,
            StatusCode::OK,
            "tool={tool_name} target={target_bot} resp={resp_idor}"
        );
        assert!(
            resp_idor.get("result").is_none(),
            "tool={tool_name} target={target_bot} resp={resp_idor}"
        );
        assert_eq!(
            resp_idor["error"]["code"], -32003,
            "tool={tool_name} target={target_bot} resp={resp_idor}"
        );
        assert_eq!(resp_idor["error"]["data"]["code"], "mcp_bot_scope_mismatch");
        let raw = resp_idor.to_string();
        assert!(!raw.contains("Top secret Bot B payload"));
        assert!(!raw.contains("http-skill-b-private"));
    }

    for (req_id, arguments) in [
        (7, json!({ "botId": bot_a })),
        (8, json!({ "botId": "http-bot-a-slug" })),
        (9, json!({})),
    ] {
        let (st_own_mem, own_mem) = send_json(
            port,
            "/mcp",
            Some("http-bot-a-tok"),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": { "name": "desk_bots_memory_pack", "arguments": arguments }
            }),
        )
        .await;
        assert_eq!(st_own_mem, StatusCode::OK, "req={req_id} resp={own_mem}");
        assert_eq!(own_mem["result"]["structuredContent"]["botId"], bot_a);
        assert!(
            own_mem["result"]["structuredContent"]["renderedText"]
                .as_str()
                .unwrap_or_default()
                .contains("Visible to Bot A")
        );

        let (st_own_sk, own_sk) = send_json(
            port,
            "/mcp",
            Some("http-bot-a-tok"),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id + 10,
                "method": "tools/call",
                "params": { "name": "desk_bots_skills_list", "arguments": arguments }
            }),
        )
        .await;
        assert_eq!(st_own_sk, StatusCode::OK, "req={req_id} resp={own_sk}");
        assert_eq!(own_sk["result"]["structuredContent"]["botId"], bot_a);
        assert_eq!(
            own_sk["result"]["structuredContent"]["skills"][0]["skillId"],
            "http-skill-a"
        );
    }

    for (req_id, tool_name, arguments) in [
        (20, "desk_bots_memory_pack", json!({ "botId": bot_a })),
        (21, "desk_bots_skills_list", json!({ "botId": bot_a })),
        (22, "qa_mobile_devices", json!({})),
    ] {
        let (st_sess_bot, resp_sess_bot) = send_json(
            port,
            "/mcp",
            Some("http-sess-tok"),
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": { "name": tool_name, "arguments": arguments }
            }),
        )
        .await;
        assert_eq!(
            st_sess_bot,
            StatusCode::OK,
            "tool={tool_name} resp={resp_sess_bot}"
        );
        assert!(
            resp_sess_bot.get("result").is_none(),
            "tool={tool_name} resp={resp_sess_bot}"
        );
        assert_eq!(
            resp_sess_bot["error"]["code"], -32003,
            "tool={tool_name} resp={resp_sess_bot}"
        );
        assert_eq!(
            resp_sess_bot["error"]["data"]["code"],
            "mcp_bot_scope_required"
        );
    }

    let global_tools = [
        "desk_snapshot",
        "desk_projects_list",
        "desk_sessions_list",
        "desk_bots_list",
        "desk_inbox_list",
    ];
    let legacy_global_tools = [
        "desk.snapshot",
        "desk.projects.list",
        "desk.sessions.list",
        "desk.bots.list",
        "desk.inbox.list",
    ];

    for tok in ["http-bot-a-tok", "http-sess-tok"] {
        let (st_list, list_resp) = send_json(
            port,
            "/mcp",
            Some(tok),
            &json!({ "jsonrpc": "2.0", "id": 30, "method": "tools/list", "params": {} }),
        )
        .await;
        assert_eq!(st_list, StatusCode::OK, "tok={tok} resp={list_resp}");
        let advertised: Vec<&str> = list_resp["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for tool_name in global_tools.into_iter().chain(legacy_global_tools) {
            assert!(
                !advertised.contains(&tool_name),
                "tok={tok} must not advertise {tool_name}"
            );
            let (st_deny, resp_deny) = send_json(
                port,
                "/mcp",
                Some(tok),
                &json!({
                    "jsonrpc": "2.0",
                    "id": 31,
                    "method": "tools/call",
                    "params": { "name": tool_name, "arguments": {} }
                }),
            )
            .await;
            assert_eq!(
                st_deny,
                StatusCode::OK,
                "tok={tok} tool={tool_name} resp={resp_deny}"
            );
            assert!(
                resp_deny.get("result").is_none(),
                "tok={tok} tool={tool_name} resp={resp_deny}"
            );
            assert_eq!(
                resp_deny["error"]["code"], -32003,
                "tok={tok} tool={tool_name} resp={resp_deny}"
            );
            assert_eq!(
                resp_deny["error"]["data"]["code"],
                "mcp_tool_not_allowed_for_scope"
            );
        }
    }

    for full_tok in [TEST_TOKEN, "http-admin-tok", "http-host-tok"] {
        let (st_list, list_resp) = send_json(
            port,
            "/mcp",
            Some(full_tok),
            &json!({ "jsonrpc": "2.0", "id": 40, "method": "tools/list", "params": {} }),
        )
        .await;
        assert_eq!(st_list, StatusCode::OK, "tok={full_tok} resp={list_resp}");
        let advertised: Vec<&str> = list_resp["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for tool_name in global_tools {
            assert!(
                advertised.contains(&tool_name),
                "tok={full_tok} must advertise {tool_name}"
            );
            let (st_owner, resp_owner) = send_json(
                port,
                "/mcp",
                Some(full_tok),
                &json!({
                    "jsonrpc": "2.0",
                    "id": 41,
                    "method": "tools/call",
                    "params": { "name": tool_name, "arguments": {} }
                }),
            )
            .await;
            assert_eq!(
                st_owner,
                StatusCode::OK,
                "tok={full_tok} tool={tool_name} resp={resp_owner}"
            );
        }

        let (st_mem, mem_resp) = send_json(
            port,
            "/mcp",
            Some(full_tok),
            &json!({
                "jsonrpc": "2.0",
                "id": 42,
                "method": "tools/call",
                "params": {
                    "name": "desk_bots_memory_pack",
                    "arguments": { "botId": bot_b }
                }
            }),
        )
        .await;
        assert_eq!(st_mem, StatusCode::OK, "tok={full_tok} resp={mem_resp}");
        assert!(
            mem_resp["result"]["structuredContent"]["renderedText"]
                .as_str()
                .unwrap_or_default()
                .contains("Top secret Bot B payload")
        );

        let (st_sk, sk_resp) = send_json(
            port,
            "/mcp",
            Some(full_tok),
            &json!({
                "jsonrpc": "2.0",
                "id": 43,
                "method": "tools/call",
                "params": {
                    "name": "desk_bots_skills_list",
                    "arguments": { "botId": bot_b }
                }
            }),
        )
        .await;
        assert_eq!(st_sk, StatusCode::OK, "tok={full_tok} resp={sk_resp}");
        assert_eq!(
            sk_resp["result"]["structuredContent"]["skills"][0]["skillId"],
            "http-skill-b-private"
        );
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
