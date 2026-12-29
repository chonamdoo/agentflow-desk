#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::KNOWN_PROVIDER_IDS;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-desk-679-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn assert_providers_response(
    list: &Value,
    expected_set: &BTreeSet<&str>,
    disabled_expected: &BTreeSet<&str>,
) {
    let providers = list["providers"].as_array().expect("providers array");
    let mut actual_set = BTreeSet::new();
    for provider in providers {
        let id = provider["id"].as_str().expect("provider id");
        assert!(actual_set.insert(id), "duplicate provider id: {id}");
        let expected_disabled = disabled_expected.contains(id);
        assert_eq!(
            provider["enabled"], !expected_disabled,
            "unexpected enabled flag for {id}: {provider}"
        );
        assert_eq!(
            provider["disabled"], expected_disabled,
            "unexpected disabled flag for {id}: {provider}"
        );
    }
    assert_eq!(providers.len(), KNOWN_PROVIDER_IDS.len());
    assert_eq!(actual_set, *expected_set);
    assert!(!actual_set.contains("opencode"));
    let reported_disabled: Vec<&str> = list["disabled"]
        .as_array()
        .expect("disabled array")
        .iter()
        .map(|entry| entry.as_str().expect("disabled provider id"))
        .collect();
    let reported_disabled_set: BTreeSet<&str> = reported_disabled.iter().copied().collect();
    assert_eq!(
        reported_disabled_set.len(),
        reported_disabled.len(),
        "duplicate disabled provider id: {reported_disabled:?}"
    );
    assert_eq!(reported_disabled_set, *disabled_expected);
}

#[tokio::test]
async fn provider_disable_routes_validation_and_session_enforcement() {
    let temp = unique_temp_dir("e2e");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let repo_dir = temp.join("repo");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let token = "679-provider-disable-test-token-0123456789";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "679-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let fake_cli = temp.join("fake-provider");
    fs::write(&fake_cli, "#!/bin/sh\necho '{\"result\":\"ok\"}'\n").expect("write fake cli");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    let srv = spawn_server(config, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let base = srv.port();

    let expected_set: BTreeSet<&str> = KNOWN_PROVIDER_IDS.iter().copied().collect();
    assert_eq!(expected_set.len(), KNOWN_PROVIDER_IDS.len());
    let empty_disabled = BTreeSet::new();

    let (st, list) = http_req(base, token, Method::GET, "/api/providers", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_providers_response(&list, &expected_set, &empty_disabled);

    let (st, single) = http_req(base, token, Method::GET, "/api/providers/claude", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        single,
        json!({ "id": "claude", "enabled": true, "disabled": false })
    );

    let (st, bad_get) = http_req(base, token, Method::GET, "/api/providers/unknown", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_get["error"]["code"], "unknown_provider");

    let (st, oc_get) = http_req(base, token, Method::GET, "/api/providers/opencode", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(oc_get["error"]["code"], "unknown_provider");

    let (st, bad_patch) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/providers/claude",
        Some(json!({ "enabled": "nope" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_patch["error"]["code"], "invalid_request");

    let (st, proj_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({
            "path": repo_dir.display().to_string(),
            "name": "Proj679"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, existing_sess) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let existing_sid = existing_sess["sessionId"]
        .as_str()
        .expect("existing sid")
        .to_string();
    assert_eq!(existing_sess["session"]["provider"], "claude");

    let (st, existing_orch) = http_req(
        base,
        token,
        Method::POST,
        "/api/orchestration/orchestrator",
        Some(json!({ "provider": "claude" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let existing_orch_id = existing_orch["session"]["id"]
        .as_str()
        .expect("orch id")
        .to_string();
    assert_eq!(existing_orch["session"]["provider"], "claude");

    let (st, patch_off) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/providers/claude",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        patch_off,
        json!({ "id": "claude", "enabled": false, "disabled": ["claude"] })
    );

    let (st, single_off) = http_req(base, token, Method::GET, "/api/providers/claude", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        single_off,
        json!({ "id": "claude", "enabled": false, "disabled": true })
    );

    let (st, blocked) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(blocked["error"]["code"], "provider_disabled");

    let (st, blocked_alias) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude-code",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(blocked_alias["error"]["code"], "provider_disabled");

    let (st, auto_sess) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "auto",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{auto_sess}");
    assert_eq!(auto_sess["error"]["code"], "provider_disabled");

    let (st, pm_auto) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/orchestration/projects/{project_id}/pm"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{pm_auto}");
    assert_eq!(pm_auto["error"]["code"], "provider_disabled");

    let (st, pm_fresh_blocked) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/orchestration/projects/{project_id}/pm/start-fresh"),
        Some(json!({ "provider": "claude" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(pm_fresh_blocked["error"]["code"], "provider_disabled");

    let (st, bad_settings) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": ["claude", "invalid_prov"] } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_settings["error"]["code"], "invalid_provider_id");

    let (st, all_off) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "disabled": KNOWN_PROVIDER_IDS
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(all_off["providers"]["disabled"], json!(KNOWN_PROVIDER_IDS));

    let (st, list_all_off) = http_req(base, token, Method::GET, "/api/providers", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_providers_response(&list_all_off, &expected_set, &expected_set);

    let (st, all_blocked) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "cwd": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(all_blocked["error"]["code"], "provider_disabled");

    let (st, orch_fresh_blocked) = http_req(
        base,
        token,
        Method::POST,
        "/api/orchestration/orchestrator/start-fresh",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(orch_fresh_blocked["error"]["code"], "provider_disabled");

    let (st, keep_orch) = http_req(
        base,
        token,
        Method::POST,
        "/api/orchestration/orchestrator",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(keep_orch["session"]["id"], existing_orch_id);

    let (st, keep_orch_msg) = http_req(
        base,
        token,
        Method::POST,
        "/api/orchestration/orchestrator/messages",
        Some(json!({ "text": "keep working" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{keep_orch_msg}");
    assert_eq!(keep_orch_msg["error"]["code"], "provider_disabled");

    let (st, keep_msg) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{existing_sid}/messages"),
        Some(json!({ "text": "still alive" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{keep_msg}");
    assert_eq!(keep_msg["error"]["code"], "provider_disabled");

    let (st, reenabled) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/providers/claude",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reenabled["enabled"], true);

    let mut disabled_except_claude = expected_set.clone();
    disabled_except_claude.remove("claude");
    let (st, list_claude_on) = http_req(base, token, Method::GET, "/api/providers", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_providers_response(&list_claude_on, &expected_set, &disabled_except_claude);
    let (st, claude_on) = http_req(base, token, Method::GET, "/api/providers/claude", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        claude_on,
        json!({ "id": "claude", "enabled": true, "disabled": false })
    );

    let (st, fresh_orch) = http_req(
        base,
        token,
        Method::POST,
        "/api/orchestration/orchestrator/start-fresh",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fresh_orch["session"]["provider"], "claude");

    let (st, _) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/providers/codex",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, fork_explicit_disabled) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{existing_sid}/fork"),
        Some(json!({ "provider": "codex" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(fork_explicit_disabled["error"]["code"], "provider_disabled");

    let (st, codex_src) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/providers/codex",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let _ = codex_src;

    let (st, forked_base) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(
            json!({ "role": "worker", "provider": "codex", "cwd": repo_dir.display().to_string() }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let codex_sid = forked_base["session"]["id"].as_str().expect("codex_sid");

    let (st, _) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/providers/codex",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, fork_fallback) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{codex_sid}/fork"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{fork_fallback}");
    assert_eq!(fork_fallback["error"]["code"], "provider_disabled");

    let (st, restored) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": [] } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(restored["providers"]["disabled"], json!([]));
    let (st, list_restored) = http_req(base, token, Method::GET, "/api/providers", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_providers_response(&list_restored, &expected_set, &empty_disabled);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
