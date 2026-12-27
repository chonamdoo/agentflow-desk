#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::bot_chat_runner::resolve_bot_provider;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "p5-owner-only-test-token-0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-p5-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req(
    port: u16,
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
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn bot_channel_binding_enforces_owner_only_for_subscription_bots_and_defaults_true() {
    let root = unique_temp_dir("owner-only");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-p5".to_string(),
        instance_id: "inst-p5".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "conn-slack", "kind": "slack", "label": "Slack" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, sub_acc) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-sub-cli",
            "providerKind": "claude",
            "label": "Claude Sub",
            "authMode": "subscription_cli"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "sub_acc: {sub_acc}");

    let (st, api_acc) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-api-key",
            "providerKind": "codex",
            "label": "OpenAI API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:openai_api_key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "api_acc: {api_acc}");

    let (st, claude_api_acc) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-claude-api",
            "providerKind": "claude",
            "label": "Claude API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:claude_api_key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "claude_api_acc: {claude_api_acc}");

    for (binding_id, payload) in [
        (
            "bind-host-cli",
            json!({
                "harness": "agy",
                "model": "gemini-4-neon",
                "authMode": "host_cli_login"
            }),
        ),
        (
            "bind-sub-account",
            json!({
                "harness": "claude-code",
                "model": "claude-sonnet-5-5",
                "authMode": "vault_ref",
                "vaultRef": "vault:dummy_ref",
                "accountId": "acc-sub-cli"
            }),
        ),
        (
            "bind-api-key",
            json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:openai_api_key",
                "accountId": "acc-api-key"
            }),
        ),
    ] {
        let (st, body) = http_req(
            port,
            Method::PUT,
            &format!("/api/bots/provider-bindings/{binding_id}"),
            Some(payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "binding {binding_id}: {body}");
    }

    for payload in [
        json!({
            "botId": "bot-host-cli",
            "slug": "bot-host-cli",
            "displayName": "bot-host-cli",
            "bindingId": "bind-host-cli",
            "agentHarness": "agy",
            "subagentConfig": { "mode": "off" }
        }),
        json!({
            "botId": "bot-sub-acc",
            "slug": "bot-sub-acc",
            "displayName": "bot-sub-acc",
            "bindingId": "bind-sub-account",
            "agentHarness": "claude",
            "accountId": "acc-sub-cli",
            "subagentConfig": { "mode": "off" }
        }),
        json!({
            "botId": "bot-binding-only-no-pref",
            "slug": "bot-binding-only-no-pref",
            "displayName": "bot-binding-only-no-pref",
            "bindingId": "bind-api-key",
            "subagentConfig": { "mode": "off" }
        }),
        json!({
            "botId": "bot-auto-pool-sub",
            "slug": "bot-auto-pool-sub",
            "displayName": "bot-auto-pool-sub",
            "subagentConfig": { "mode": "auto" },
            "bindingId": "bind-api-key",
            "agentHarness": "codex",
            "accountId": "acc-api-key"
        }),
        json!({
            "botId": "bot-route-sub",
            "slug": "bot-route-sub",
            "displayName": "bot-route-sub",
            "bindingId": "bind-api-key",
            "agentHarness": "codex",
            "accountId": "acc-api-key",
            "subagentConfig": { "mode": "off" }
        }),
        json!({
            "botId": "bot-unbound",
            "slug": "bot-unbound",
            "displayName": "bot-unbound"
        }),
        json!({
            "botId": "bot-api-key",
            "slug": "bot-api-key",
            "displayName": "bot-api-key",
            "bindingId": "bind-api-key",
            "agentHarness": "codex",
            "accountId": "acc-api-key",
            "subagentConfig": { "mode": "off" }
        }),
        json!({
            "botId": "bot-api-manual",
            "slug": "bot-api-manual",
            "displayName": "bot-api-manual",
            "agentHarness": "claude",
            "accountId": "acc-claude-api",
            "subagentConfig": {
                "mode": "manual",
                "failoverOnLimit": false,
                "subAgents": [
                    { "harness": "codex", "accountId": "acc-api-key" }
                ]
            }
        }),
    ] {
        let (st, body) = http_req(port, Method::POST, "/api/bots", Some(payload.clone())).await;
        assert_eq!(st, StatusCode::CREATED, "bot {payload}: {body}");
    }

    let (st, route_body) = http_req(
        port,
        Method::PUT,
        "/api/bots/bot-route-sub/route-steps",
        Some(json!({
            "routineKey": "default",
            "steps": [
                {
                    "seq": 1,
                    "stepKey": "draft",
                    "slot": "bot_draft",
                    "bindingId": "bind-host-cli"
                }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "route steps: {route_body}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    assert_eq!(
        resolve_bot_provider(&db, "bot-binding-only-no-pref").expect("resolve binding-only"),
        (
            "codex".to_string(),
            Some("gpt-6.2".to_string()),
            Some("acc-api-key".to_string())
        )
    );
    assert_eq!(
        resolve_bot_provider(&db, "bot-api-key").expect("resolve api key"),
        ("codex".to_string(), None, Some("acc-api-key".to_string()))
    );
    assert_eq!(
        resolve_bot_provider(&db, "bot-api-manual").expect("resolve api manual"),
        (
            "claude".to_string(),
            None,
            Some("acc-claude-api".to_string())
        )
    );
    drop(db);

    for sub_bot in [
        "bot-host-cli",
        "bot-sub-acc",
        "bot-binding-only-no-pref",
        "bot-auto-pool-sub",
        "bot-route-sub",
        "bot-unbound",
    ] {
        let path = format!("/api/connectors/bots/{sub_bot}/bindings/conn-slack");

        let (st, err_body) = http_req(
            port,
            Method::PUT,
            &path,
            Some(json!({ "mode": "owner_chat", "ownerOnlyChat": false })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{sub_bot} ownerOnlyChat=false: {err_body}"
        );
        assert_eq!(
            err_body["error"]["code"],
            "subscription_owner_only_required"
        );

        let (st, err_body) = http_req(
            port,
            Method::PUT,
            &path,
            Some(json!({
                "mode": "owner_chat",
                "allowlist": { "ownerOnlyChat": false }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{sub_bot} allowlist=false: {err_body}"
        );
        assert_eq!(
            err_body["error"]["code"],
            "subscription_owner_only_required"
        );

        let (st, err_body) = http_req(
            port,
            Method::PUT,
            &path,
            Some(json!({
                "mode": "owner_chat",
                "ownerOnlyChat": true,
                "allowlist": { "ownerOnlyChat": false }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{sub_bot} mixed allowlist=false: {err_body}"
        );
        assert_eq!(
            err_body["error"]["code"],
            "subscription_owner_only_required"
        );

        let (st, ok_body) = http_req(
            port,
            Method::PUT,
            &path,
            Some(json!({ "mode": "read_only" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{sub_bot} omitted default: {ok_body}");
        assert_eq!(ok_body["ownerOnlyChat"], true);
        assert_eq!(ok_body["allowlist"]["ownerOnlyChat"], true);

        let (st, listed) = http_req(
            port,
            Method::GET,
            &format!("/api/connectors/bots/{sub_bot}/bindings"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(listed["bindings"][0]["ownerOnlyChat"], true);
        assert_eq!(listed["bindings"][0]["allowlist"]["ownerOnlyChat"], true);
    }

    for non_sub_bot in ["bot-api-key", "bot-api-manual"] {
        let path = format!("/api/connectors/bots/{non_sub_bot}/bindings/conn-slack");

        let (st, default_body) = http_req(
            port,
            Method::PUT,
            &path,
            Some(json!({ "mode": "read_only" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{non_sub_bot} default: {default_body}");
        assert_eq!(default_body["ownerOnlyChat"], true);
        assert_eq!(default_body["allowlist"]["ownerOnlyChat"], true);

        let (st, open_body) = http_req(
            port,
            Method::PUT,
            &path,
            Some(json!({ "mode": "owner_chat", "ownerOnlyChat": false })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "{non_sub_bot} explicit false: {open_body}"
        );
        assert_eq!(open_body["ownerOnlyChat"], false);
        assert_eq!(open_body["allowlist"]["ownerOnlyChat"], false);

        let (st, listed) = http_req(
            port,
            Method::GET,
            &format!("/api/connectors/bots/{non_sub_bot}/bindings"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(listed["bindings"][0]["ownerOnlyChat"], false);
        assert_eq!(listed["bindings"][0]["allowlist"]["ownerOnlyChat"], false);
    }

    let (st, rename_ok) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/acc-api-key",
        Some(json!({ "label": "OpenAI API Renamed" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "renaming api key account: {rename_ok}");

    let (st, new_api_ok) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-api-unreferenced",
            "providerKind": "codex",
            "label": "Unreferenced API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:unreferenced_api"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "creating unreferenced api key account: {new_api_ok}"
    );

    let (st, del_unref_ok) = http_req(
        port,
        Method::DELETE,
        "/api/provider-accounts/acc-api-unreferenced",
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "deleting unreferenced api key account: {del_unref_ok}"
    );

    let (st, disable_codex_err) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": ["codex"] } })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "disabling codex while open bot uses it: {disable_codex_err}"
    );
    assert_eq!(
        disable_codex_err["error"]["code"],
        "subscription_owner_only_required"
    );

    let (st, disable_agy_ok) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": ["agy"] } })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "disabling unrelated provider agy: {disable_agy_ok}"
    );

    let (st, disable_err) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/acc-api-key",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "disabling api key account backing open bot: {disable_err}"
    );
    assert_eq!(
        disable_err["error"]["code"],
        "subscription_owner_only_required"
    );

    let (st, delete_err) = http_req(
        port,
        Method::DELETE,
        "/api/provider-accounts/acc-claude-api",
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "deleting api key account backing open bot: {delete_err}"
    );
    assert_eq!(
        delete_err["error"]["code"],
        "subscription_owner_only_required"
    );

    let api_path = "/api/connectors/bots/bot-api-key/bindings/conn-slack";
    let (st, bad_type) = http_req(
        port,
        Method::PUT,
        api_path,
        Some(json!({ "mode": "read_only", "ownerOnlyChat": "false" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "bad ownerOnlyChat type: {bad_type}"
    );

    let (st, bad_allow) = http_req(
        port,
        Method::PUT,
        api_path,
        Some(json!({
            "mode": "read_only",
            "ownerOnlyChat": true,
            "allowlist": { "ownerOnlyChat": false }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "conflicting allowlist: {bad_allow}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn bot_channel_binding_rejects_open_chat_for_direct_api_bot_over_http() {
    let root = unique_temp_dir("direct-owner-only");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-p5".to_string(),
        instance_id: "inst-p5-direct".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "conn-slack", "kind": "slack", "label": "Slack" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    db.create_provider_account(&json!({
        "id": "acc-direct",
        "providerKind": "openai-responses",
        "label": "Direct",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-direct.apiKey"
    }))
    .expect("direct api account");
    drop(db);

    let (st, body) = http_req(
        port,
        Method::PUT,
        "/api/bots/provider-bindings/bind-direct",
        Some(json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:provider.acc-direct.apiKey",
            "accountId": "acc-direct"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "binding: {body}");

    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-direct",
            "slug": "bot-direct",
            "displayName": "bot-direct",
            "agentHarness": "codex",
            "bindingId": "bind-direct",
            "subagentConfig": { "mode": "off" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "bot: {body}");

    let path = "/api/connectors/bots/bot-direct/bindings/conn-slack";
    for payload in [
        json!({ "mode": "owner_chat", "ownerOnlyChat": false }),
        json!({ "mode": "owner_chat", "ownerOnlyChat": true, "allowlist": { "ownerOnlyChat": false } }),
    ] {
        let (st, err_body) = http_req(port, Method::PUT, path, Some(payload)).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "open direct api binding: {err_body}"
        );
        assert_eq!(
            err_body["error"]["code"],
            "direct_api_owner_only_chat_required"
        );
    }

    let (st, listed) = http_req(
        port,
        Method::GET,
        "/api/connectors/bots/bot-direct/bindings",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "list: {listed}");
    assert_eq!(listed["bindings"], json!([]));

    let (st, saved) = http_req(
        port,
        Method::PUT,
        path,
        Some(json!({ "mode": "owner_chat", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "owner-only binding: {saved}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn binding_a_missing_connector_or_bot_is_refused_with_a_reason_and_saves_nothing() {
    let root = unique_temp_dir("missing-connector");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-p5".to_string(),
        instance_id: "inst-p5-missing".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "conn-slack", "kind": "slack", "label": "Slack" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "connector: {body}");
    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-known",
            "slug": "bot-known-slug",
            "displayName": "bot-known",
            "subagentConfig": { "mode": "off" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "bot: {body}");

    for (path, code) in [
        (
            "/api/connectors/bots/bot-known/bindings/conn-missing",
            "connector_not_found",
        ),
        (
            "/api/connectors/bots/bot-known-slug/bindings/conn-missing",
            "connector_not_found",
        ),
        (
            "/api/connectors/bots/bot-missing/bindings/conn-slack",
            "bot_not_found",
        ),
        (
            "/api/connectors/bots/bot-missing/bindings/conn-missing",
            "bot_not_found",
        ),
    ] {
        let (st, refused) = http_req(
            port,
            Method::PUT,
            path,
            Some(json!({ "mode": "read_only" })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{path}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{path}: {refused}");
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("missing"), "{path}: {refused}");
        assert!(
            !refused.to_string().to_lowercase().contains("constraint"),
            "{path}: {refused}"
        );
    }

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    let saved: i64 = db
        .with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM bot_channel_bindings", [], |r| {
                r.get(0)
            })
            .map_err(Into::into)
        })
        .expect("count bindings");
    drop(db);
    assert_eq!(saved, 0);

    let (st, bound) = http_req(
        port,
        Method::PUT,
        "/api/connectors/bots/bot-known/bindings/conn-slack",
        Some(json!({ "mode": "draft_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "known connector: {bound}");
    assert_eq!(bound["binding"]["connectorId"], "conn-slack");
    let (st, listed) = http_req(
        port,
        Method::GET,
        "/api/connectors/bots/bot-known/bindings",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "list: {listed}");
    assert_eq!(listed["bindings"][0]["connectorId"], "conn-slack");
    assert_eq!(listed["bindings"][0]["mode"], "draft_only");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn owner_only_rejections_leave_bindings_untouched_over_http() {
    let root = unique_temp_dir("owner-only-atomic");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-p5".to_string(),
        instance_id: "inst-p5-atomic".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "conn-slack", "kind": "slack", "label": "Slack" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-api-key",
            "providerKind": "codex",
            "label": "OpenAI API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:openai_api_key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "api account: {body}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    db.create_provider_account(&json!({
        "id": "acc-direct",
        "providerKind": "openai-responses",
        "label": "Direct",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-direct.apiKey"
    }))
    .expect("direct api account");
    drop(db);

    let api_binding = json!({
        "harness": "codex",
        "model": "gpt-6.2",
        "authMode": "vault_ref",
        "vaultRef": "vault:openai_api_key",
        "accountId": "acc-api-key"
    });
    let direct_binding = json!({
        "harness": "codex",
        "model": "gpt-6.2",
        "authMode": "vault_ref",
        "vaultRef": "vault:provider.acc-direct.apiKey",
        "accountId": "acc-direct"
    });
    let api_binding_2 = json!({
        "harness": "codex",
        "model": "gpt-6.2",
        "authMode": "vault_ref",
        "vaultRef": "vault:openai_api_key",
        "accountId": "acc-api-key"
    });
    for (binding_id, payload) in [
        ("bind-api-key", api_binding),
        ("bind-api-2", api_binding_2),
        ("bind-direct", direct_binding.clone()),
    ] {
        let (st, body) = http_req(
            port,
            Method::PUT,
            &format!("/api/bots/provider-bindings/{binding_id}"),
            Some(payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "binding {binding_id}: {body}");
    }

    for (bot_id, binding_id) in [("bot-open", "bind-api-key"), ("bot-direct", "bind-direct")] {
        let (st, body) = http_req(
            port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "bindingId": binding_id,
                "agentHarness": "codex",
                "accountId": "acc-api-key",
                "subagentConfig": { "mode": "off" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "bot {bot_id}: {body}");
    }

    let (st, body) = http_req(
        port,
        Method::PUT,
        "/api/connectors/bots/bot-open/bindings/conn-slack",
        Some(json!({ "mode": "owner_chat", "ownerOnlyChat": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "open channel binding: {body}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_channel_bindings \
             (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-direct', 'conn-slack', 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed open channel binding on a direct api bot");
    drop(db);

    let (st, direct_before) = http_req(port, Method::GET, "/api/bots/bot-direct", None).await;
    assert_eq!(st, StatusCode::OK, "bot-direct before: {direct_before}");
    let (st, bindings_before) =
        http_req(port, Method::GET, "/api/bots/provider-bindings", None).await;
    assert_eq!(st, StatusCode::OK, "bindings before: {bindings_before}");

    let (st, err_body) = http_req(
        port,
        Method::PUT,
        "/api/bots/provider-bindings/bind-direct",
        Some(direct_binding),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "same value resave: {err_body}");
    assert_eq!(
        err_body["error"]["code"],
        "direct_api_owner_only_chat_required"
    );
    assert_eq!(err_body["error"]["botId"], "bot-direct");

    let (st, direct_after) = http_req(port, Method::GET, "/api/bots/bot-direct", None).await;
    assert_eq!(st, StatusCode::OK, "bot-direct after: {direct_after}");
    assert_eq!(direct_after["bot"]["bindingId"], "bind-direct");
    assert_eq!(
        direct_after["bot"]["bindingGeneration"],
        direct_before["bot"]["bindingGeneration"]
    );
    assert_eq!(
        direct_after["bot"]["policyEpoch"],
        direct_before["bot"]["policyEpoch"]
    );
    assert_eq!(
        direct_after["bot"]["updatedAt"],
        direct_before["bot"]["updatedAt"]
    );
    let (st, bindings_after) =
        http_req(port, Method::GET, "/api/bots/provider-bindings", None).await;
    assert_eq!(st, StatusCode::OK, "bindings after: {bindings_after}");
    assert_eq!(bindings_after, bindings_before);

    let (st, before) = http_req(port, Method::GET, "/api/bots/bot-open", None).await;
    assert_eq!(st, StatusCode::OK, "bot before: {before}");
    let generation = before["bot"]["bindingGeneration"]
        .as_i64()
        .expect("binding generation");

    let (st, err_body) = http_req(
        port,
        Method::PATCH,
        "/api/bots/bot-open",
        Some(json!({
            "bindingId": "bind-api-2",
            "expectedBindingGeneration": generation,
            "agentHarness": "openai-responses",
            "accountId": "acc-direct",
            "displayName": "Renamed"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "mixed patch with allowed switch: {err_body}"
    );
    assert_eq!(
        err_body["error"]["code"],
        "direct_api_owner_only_chat_required"
    );
    assert_eq!(err_body["error"]["botId"], "bot-open");

    let (st, after) = http_req(port, Method::GET, "/api/bots/bot-open", None).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "bot after allowed switch rollback: {after}"
    );
    assert_eq!(after["bot"]["bindingId"], "bind-api-key");
    assert_eq!(after["bot"]["bindingGeneration"], json!(generation));
    assert_eq!(after["bot"]["policyEpoch"], before["bot"]["policyEpoch"]);
    assert_eq!(after["bot"]["displayName"], "bot-open");
    assert_eq!(after["providerPreference"], before["providerPreference"]);

    let (st, err_body) = http_req(
        port,
        Method::PATCH,
        "/api/bots/bot-open",
        Some(json!({
            "bindingId": "bind-direct",
            "expectedBindingGeneration": generation,
            "displayName": "Renamed"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "mixed patch with direct switch: {err_body}"
    );
    assert_eq!(
        err_body["error"]["code"],
        "direct_api_owner_only_chat_required"
    );
    assert_eq!(err_body["error"]["botId"], "bot-open");

    let (st, after_direct) = http_req(port, Method::GET, "/api/bots/bot-open", None).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "bot after direct switch rollback: {after_direct}"
    );
    assert_eq!(after_direct["bot"]["bindingId"], "bind-api-key");
    assert_eq!(after_direct["bot"]["bindingGeneration"], json!(generation));
    assert_eq!(
        after_direct["bot"]["policyEpoch"],
        before["bot"]["policyEpoch"]
    );
    assert_eq!(after_direct["bot"]["displayName"], "bot-open");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn corrupt_subagent_and_legacy_bot_pref_report_bot_id_and_status_over_http() {
    let root = unique_temp_dir("corrupt-diagnostics");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-p5".to_string(),
        instance_id: "inst-p5-corrupt-diag".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "conn-slack", "kind": "slack", "label": "Slack" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-api-key",
            "providerKind": "codex",
            "label": "OpenAI API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:openai_api_key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "api account: {body}");

    let (st, body) = http_req(
        port,
        Method::PUT,
        "/api/bots/provider-bindings/bind-api-key",
        Some(json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:openai_api_key",
            "accountId": "acc-api-key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "binding: {body}");

    for bot_id in ["bot-corrupt-subagent", "bot-healthy"] {
        let (st, body) = http_req(
            port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "bindingId": "bind-api-key",
                "agentHarness": "codex",
                "accountId": "acc-api-key",
                "subagentConfig": { "mode": "off" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "bot {bot_id}: {body}");
    }

    let (st, body) = http_req(
        port,
        Method::PUT,
        "/api/connectors/bots/bot-corrupt-subagent/bindings/conn-slack",
        Some(json!({ "mode": "owner_chat", "ownerOnlyChat": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "open channel binding: {body}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE desk_flags SET value = '{not json' WHERE key = 'bot_subagent_config:bot-corrupt-subagent'",
            [],
        )?;
        Ok(())
    })
    .expect("corrupt subagent config");
    drop(db);

    let (st, detail) = http_req(port, Method::GET, "/api/bots/bot-corrupt-subagent", None).await;
    assert_eq!(st, StatusCode::OK, "corrupt detail: {detail}");
    assert_eq!(detail["subagentConfig"], Value::Null);
    assert_eq!(detail["subagentConfigStatus"], "corrupt");
    assert_eq!(detail["bot"]["subagentConfigStatus"], "corrupt");

    let (st, healthy_detail) = http_req(port, Method::GET, "/api/bots/bot-healthy", None).await;
    assert_eq!(st, StatusCode::OK, "healthy detail: {healthy_detail}");
    assert_eq!(healthy_detail["subagentConfigStatus"], "valid");

    let extract_accounts = |resp: &Value| -> Vec<Value> {
        resp["accounts"]
            .as_array()
            .expect("accounts array")
            .iter()
            .map(|entry| entry["account"].clone())
            .collect()
    };

    let (st, bots_list) = http_req(port, Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "bots list: {bots_list}");
    let listed_corrupt = bots_list["bots"]
        .as_array()
        .expect("bots array")
        .iter()
        .find(|b| b["botId"] == "bot-corrupt-subagent")
        .expect("corrupt bot in list");
    assert_eq!(listed_corrupt["subagentConfig"], Value::Null);
    assert_eq!(listed_corrupt["subagentConfigStatus"], "corrupt");

    let (st, accounts_before) = http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st, StatusCode::OK, "accounts before: {accounts_before}");

    let (st, err_body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-sub-blocked",
            "providerKind": "codex",
            "label": "Blocked Sub",
            "authMode": "subscription_cli"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "sub account blocked: {err_body}");
    assert_eq!(
        err_body["error"]["code"],
        "subscription_owner_only_required"
    );
    assert_eq!(err_body["error"]["botId"], "bot-corrupt-subagent");
    assert!(
        err_body["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("bot-corrupt-subagent")),
        "error message should name offending bot: {err_body}"
    );

    let (st, accounts_after) = http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st, StatusCode::OK, "accounts after: {accounts_after}");
    assert_eq!(
        extract_accounts(&accounts_after),
        extract_accounts(&accounts_before)
    );

    let (st, repaired) = http_req(
        port,
        Method::PATCH,
        "/api/bots/bot-corrupt-subagent",
        Some(json!({ "subagentConfig": { "mode": "off" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "repair subagent config: {repaired}");
    let (st, repaired_detail) =
        http_req(port, Method::GET, "/api/bots/bot-corrupt-subagent", None).await;
    assert_eq!(st, StatusCode::OK, "repaired detail: {repaired_detail}");
    assert_eq!(repaired_detail["subagentConfigStatus"], "valid");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM desk_flags WHERE key = 'bot_provider_pref:bot-corrupt-subagent'",
            [],
        )?;
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_pref:bot-corrupt-subagent', '{bad pref', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("corrupt legacy bot_pref");
    drop(db);

    let (st, err_body) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/acc-api-key",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "corrupt bot_pref blocked: {err_body}"
    );
    assert_eq!(
        err_body["error"]["code"],
        "subscription_owner_only_required"
    );
    assert_eq!(err_body["error"]["botId"], "bot-corrupt-subagent");

    let (st, accounts_after_pref) =
        http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "accounts after pref: {accounts_after_pref}"
    );
    assert_eq!(
        extract_accounts(&accounts_after_pref),
        extract_accounts(&accounts_before)
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
