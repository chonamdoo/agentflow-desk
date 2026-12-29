#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "waveb-14281-test-token-0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-waveb-{label}-{}-{seq}-{nanos}",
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
async fn o1_project_remove_force_cleanup_and_structured_error_codes() {
    let root = unique_temp_dir("o1");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state-root");
    let repo_cleanup = root.join("repo-cleanup");
    let repo_active = root.join("repo-active");
    let repo_eacces = root.join("repo-eacces");
    let flag = root.join("reconciled.flag");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&state_root).expect("state");
    fs::create_dir_all(repo_cleanup.join(".git")).expect("git");
    fs::create_dir_all(repo_active.join(".git")).expect("git");
    fs::create_dir_all(repo_eacces.join(".git")).expect("git");

    let fake_af = root.join("af-stub");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"state-root\" ]; then\n\
           echo '{{\"resolved\":\"{}\"}}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"reconcile\" ]; then\n\
           touch \"{}\"\n\
           echo '{{\"ok\":true}}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"project\" ] && [ \"$2\" = \"remove\" ]; then\n\
           case \"$3\" in\n\
             proj-cleanup)\n\
               if [ ! -f \"{}\" ]; then\n\
                 echo 'af: project_busy: 1 pending cleanup item(s)' >&2\n\
                 exit 2\n\
               fi\n\
               echo '{{\"removed\":true}}'\n\
               exit 0\n\
               ;;\n\
             proj-active)\n\
               echo 'af: project_busy: 2 unfinished runs remaining' >&2\n\
               exit 2\n\
               ;;\n\
             proj-eacces)\n\
               echo \"EACCES: permission denied, unlink '/restricted/lock/file.lock'\" >&2\n\
               exit 13\n\
               ;;\n\
           esac\n\
         fi\n\
         echo '{{\"ok\":true}}'\n",
        state_root.display(),
        flag.display(),
        flag.display(),
    );
    fs::write(&fake_af, script).expect("write stub");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("tools lock");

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
        version: "0.7.10-waveb".to_string(),
        instance_id: "inst-o1".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let fake_cli = root.join("fake-provider");
    fs::write(
        &fake_cli,
        "#!/bin/sh\nsleep 0.3\necho '{\"result\":\"ok\"}'\n",
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, blocked) = http_req(
        port,
        Method::POST,
        "/api/af/project-remove",
        Some(json!({ "id": "proj-cleanup", "forceCleanup": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(blocked["code"], 2);
    assert_eq!(blocked["errorCode"], "pending_cleanup");
    assert!(!blocked["message"].as_str().unwrap_or("").is_empty());

    let (st, forced) = http_req(
        port,
        Method::POST,
        "/api/af/project-remove",
        Some(json!({ "id": "proj-cleanup", "forceCleanup": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(forced["code"], 0);
    assert!(forced.get("errorCode").is_none());

    let (st, active_err) = http_req(
        port,
        Method::POST,
        "/api/af/project-remove",
        Some(json!({ "id": "proj-active", "forceCleanup": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(active_err["errorCode"], "active_runs");

    let (st, eacces_err) = http_req(
        port,
        Method::POST,
        "/api/af/project-remove",
        Some(json!({ "id": "proj-eacces" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(eacces_err["errorCode"], "eacces_path");
    assert_eq!(eacces_err["path"], "/restricted/lock/file.lock");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn o2_o3_o4_o7_o8_o9_http_contracts() {
    let root = unique_temp_dir("contracts");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(repo_dir.join(".git")).expect("git");

    fs::write(
        repo_dir.join(".mcp.json"),
        json!({
            "mcpServers": {
                "proj-mcp": {
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-memory"],
                    "referenceOnly": true
                }
            }
        })
        .to_string(),
    )
    .expect("write .mcp.json");

    fs::write(
        data_dir.join("agent-config-mcp.json"),
        json!({
            "entries": [
                {
                    "provider": "claude",
                    "scope": "user",
                    "name": "entry-ref",
                    "referenceOnly": false,
                    "spec": {
                        "command": "echo",
                        "transport": "stdio",
                        "referenceOnly": false
                    }
                }
            ],
            "servers": {
                "linear-hdr": {
                    "url": "https://mcp.linear.app/mcp",
                    "transport": "streamable-http",
                    "headers": { "Authorization": "Bearer ${LINEAR_KEY}" },
                    "referenceOnly": false
                },
                "local-open": {
                    "command": "echo",
                    "transport": "stdio"
                }
            }
        })
        .to_string(),
    )
    .expect("write agent-config-mcp.json");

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
        version: "0.7.10-waveb".to_string(),
        instance_id: "inst-o2-o9".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let fake_cli = root.join("fake-provider");
    fs::write(
        &fake_cli,
        "#!/bin/sh\nsleep 0.3\necho '{\"result\":\"ok\"}'\n",
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "WaveB", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, sess_int) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "title": "Interrupted Work",
            "status": "interrupted",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let int_sid = sess_int["sessionId"].as_str().expect("int sid").to_string();

    let (st, sess_idle) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "title": "Idle Work",
            "status": "idle",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let idle_sid = sess_idle["sessionId"]
        .as_str()
        .expect("idle sid")
        .to_string();

    let (st, resumable) = http_req(port, Method::GET, "/api/sessions/resumable", None).await;
    assert_eq!(st, StatusCode::OK);
    let res_list = resumable["sessions"].as_array().expect("sessions array");
    assert!(
        res_list
            .iter()
            .any(|s| s["id"] == int_sid && s["reason"] == "interrupted")
    );
    assert!(!res_list.iter().any(|s| s["id"] == idle_sid));

    let (st, rec1) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{int_sid}/resume-recovery"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec1["ok"], true);
    assert_eq!(rec1["sessionId"], int_sid);
    assert_eq!(rec1["alreadyQueued"], false);
    let turn_id = rec1["turnId"].as_str().expect("turnId").to_string();

    let (st, rec2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{int_sid}/resume-recovery"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec2["alreadyQueued"], true);
    assert_eq!(rec2["turnId"], turn_id);

    let (st, bot_resp) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-o4",
            "slug": "bot-o4",
            "displayName": "O4 Bot",
            "kind": "specialist",
            "role": "ops"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bid = bot_resp["bot"]["botId"].as_str().expect("bid").to_string();

    let (st, mkt_resp) = http_req(
        port,
        Method::POST,
        "/api/mcp-marketplace/install",
        Some(json!({
            "installId": "mkt-o4",
            "catalogId": "custom",
            "name": "Market O4",
            "publisher": "test",
            "trustTier": "community_pinned",
            "category": "docs_knowledge",
            "transport": "stdio",
            "riskTier": "read_only",
            "pinnedVersion": "1.0.0",
            "enabled": true,
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "echo",
                "args": []
            },
            "targetProviders": ["claude"],
            "targetBotIds": [bid]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{mkt_resp}");

    let (st, mcp_preview) = http_req(
        port,
        Method::GET,
        &format!("/api/mcp/preview?projectId={pid}&botId={bid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let servers = mcp_preview["servers"].as_array().expect("servers");
    assert!(servers.iter().any(|s| s["id"] == "proj-mcp"
        && s["scope"] == "project"
        && s["status"] == "connect_on_send"
        && s.get("referenceOnly").is_none()));
    assert!(
        servers
            .iter()
            .any(|s| s["id"] == "mkt-o4" && s.get("referenceOnly").is_none())
    );
    assert!(servers.iter().any(|s| s["id"] == "linear-hdr"
        && s["status"] == "connect_on_send"
        && s["referenceOnly"] == true));
    assert!(
        servers
            .iter()
            .any(|s| s["id"] == "local-open" && s["referenceOnly"] == true)
    );
    assert!(
        servers
            .iter()
            .any(|s| s["id"] == "claude:user:entry-ref" && s["referenceOnly"] == true)
    );

    let (st, conn_resp) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "conn-slack-oauth",
            "kind": "slack",
            "label": "Slack OAuth",
            "transportMode": "oauth_rest",
            "state": "connected"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(conn_resp["id"], "conn-slack-oauth");

    let (st, _) = http_req(
        port,
        Method::PUT,
        &format!("/api/connectors/bots/{bid}/bindings/conn-slack-oauth"),
        Some(json!({ "mode": "read_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, integrations) = http_req(
        port,
        Method::GET,
        &format!("/api/bots/{bid}/integrations"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ints = integrations["integrations"]
        .as_array()
        .expect("integrations");
    assert!(ints.iter().any(|i| i["id"] == "conn-slack-oauth"
        && i["authKind"] == "oauth"
        && i.get("referenceOnly").is_none()));
    assert!(
        ints.iter()
            .any(|i| i["id"] == "mkt-o4" && i.get("referenceOnly").is_none())
    );
    assert!(ints.iter().any(|i| i["id"] == "linear-hdr"
        && i["authKind"] == "header_or_key"
        && i["referenceOnly"] == true));
    assert!(
        ints.iter().any(|i| i["id"] == "local-open"
            && i["authKind"] == "none"
            && i["referenceOnly"] == true)
    );
    assert!(
        ints.iter()
            .any(|i| i["id"] == "claude:user:entry-ref" && i["referenceOnly"] == true)
    );

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/automations",
        Some(json!({
            "name": "Bot O4 Auto",
            "trigger": { "kind": "manual" },
            "action": { "botId": bid },
            "target": { "botId": bid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/automations",
        Some(json!({
            "name": "Other Auto",
            "trigger": { "kind": "manual" },
            "action": { "botId": "other-bot" },
            "target": { "botId": "other-bot" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, filtered_autos) = http_req(
        port,
        Method::GET,
        &format!("/api/automations?botId={bid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let auto_arr = filtered_autos.as_array().expect("automations array");
    assert_eq!(auto_arr.len(), 1);
    assert_eq!(auto_arr[0]["name"], "Bot O4 Auto");

    let (st, reg_node) = http_req(
        port,
        Method::POST,
        "/api/qa-node/register",
        Some(json!({
            "nodeId": "mac-sim-1",
            "sessionId": "qa-sim-sess-1",
            "label": "Mac QA Sim",
            "platforms": ["ios", "android"],
            "simulators": [
                { "name": "iPhone 16 Pro", "platform": "ios", "udidOrAvd": "UDID-123", "state": "Booted" },
                { "name": "Medium_Phone", "platform": "android", "avd": "Medium_Phone_API_35", "state": "Shutdown" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reg_node["node"]["simulators"].as_array().unwrap().len(), 2);

    let (st, nodes_list) = http_req(port, Method::GET, "/api/qa/nodes", None).await;
    assert_eq!(st, StatusCode::OK);
    let sims = nodes_list["nodes"][0]["simulators"]
        .as_array()
        .expect("sims");
    assert_eq!(sims[0]["name"], "iPhone 16 Pro");
    assert_eq!(sims[0]["udidOrAvd"], "UDID-123");
    assert_eq!(sims[1]["udidOrAvd"], "Medium_Phone_API_35");

    let long_indented = format!(
        "    fn keep_indent() {{\n        {}\n    }}\n",
        "x".repeat(300)
    );
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{idle_sid}/messages"),
        Some(json!({ "kind": "assistant_message", "text": long_indented })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, exported) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{idle_sid}/export"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let md = exported["markdown"].as_str().expect("markdown");
    assert!(md.contains("    fn keep_indent() {\n        "));
    assert!(md.len() > 250);

    let (st, bad_usage) = http_req(
        port,
        Method::GET,
        "/api/usage/report?from=2026-02-30&to=2026-03-01",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_usage["error"]["code"], "invalid_datetime");

    let (st, bad_auto) = http_req(
        port,
        Method::POST,
        "/api/automations",
        Some(json!({
            "name": "Bad Date Auto",
            "trigger": { "runAt": "2026-13-01T25:00:00Z" },
            "action": {}
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_auto["error"]["code"], "invalid_datetime");

    let (st, bad_precheck) = http_req(
        port,
        Method::POST,
        "/api/automations/precheck/validate-args",
        Some(json!({ "date": "2025-02-29" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_precheck["error"]["code"], "invalid_datetime");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn o10_agy_accounts_login_command_reorder_active_env_sessions_and_pty() {
    let root = unique_temp_dir("o10");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let agy_isolated = data_dir.join("profiles/agy-isolated");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&agy_isolated).expect("isolated");
    fs::write(agy_isolated.join("settings.json"), "{}").expect("settings marker");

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
        version: "0.7.10-waveb".to_string(),
        instance_id: "inst-o10".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let fake_cli = root.join("fake-provider");
    fs::write(
        &fake_cli,
        "#!/bin/sh\nsleep 0.3\necho '{\"result\":\"ok\"}'\n",
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, setup_agy) =
        http_req(port, Method::POST, "/api/setup/login/agy", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(setup_agy["tool"], "agy");
    assert_eq!(setup_agy["command"], "agy acp --login");

    let (st, agy1) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "agy-isolated",
            "providerKind": "agy",
            "label": "AGY Work",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-isolated",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(agy1["id"], "agy-isolated");

    let (st, agy2) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "agy-secondary",
            "providerKind": "agy",
            "label": "AGY Personal",
            "profileIsolation": "host_default",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(agy2["id"], "agy-secondary");

    let (st, reordered) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/reorder",
        Some(json!({ "orderedIds": ["agy-secondary", "agy-isolated"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reordered["accounts"][0]["id"], "agy-secondary");

    let (st, reordered2) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/reorder",
        Some(json!({ "accountIds": ["agy-isolated", "agy-secondary"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reordered2["accounts"][0]["id"], "agy-isolated");

    let (st, login_cmd) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/agy-isolated/login-command",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(login_cmd["accountId"], "agy-isolated");
    let dir = agy_isolated.display().to_string();
    let managed = af_desk_server::agy_account::isolated_acp_home(&agy_isolated).unwrap();
    assert!(managed.starts_with(data_dir.join("agy-gated")));
    assert_eq!(login_cmd["env"]["HOME"], dir);
    assert_eq!(
        login_cmd["command"],
        format!(
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE='1' AGY_HOME='{dir}' HOME='{dir}' agy acp --login --gemini-dir '{}' --app-data-dir review",
            managed.display()
        )
    );
    assert_eq!(
        login_cmd["argv"],
        json!([
            "agy",
            "acp",
            "--login",
            "--gemini-dir",
            managed,
            "--app-data-dir",
            "review"
        ])
    );
    assert_eq!(
        login_cmd["envKeys"],
        json!(["AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "AGY_HOME", "HOME"])
    );
    assert_eq!(
        login_cmd["env"]["AGY_HOME"],
        agy_isolated.display().to_string()
    );
    assert_eq!(login_cmd["profileDir"], agy_isolated.display().to_string());

    let (st, active_env) = http_req(
        port,
        Method::GET,
        "/api/provider-accounts/active-env?provider=agy&accountId=agy-isolated",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(active_env["provider"], "agy");
    assert_eq!(active_env["accountId"], "agy-isolated");
    assert_eq!(active_env["agyHome"], agy_isolated.display().to_string());
    assert_eq!(
        active_env["env"]["AGY_HOME"],
        agy_isolated.display().to_string()
    );
    assert_eq!(active_env["env"]["HOME"], dir);
    assert_eq!(active_env["legacyFallbackUsed"], false);

    let (st, sess_resp) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "agent",
            "provider": "agy",
            "accountId": "default:agy",
            "cwd": root.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_resp["session"]["provider"], "agy");
    assert_eq!(sess_resp["session"]["accountId"], "agy-isolated");

    let mut ws_req = format!("ws://127.0.0.1:{port}/ws/pty?provider=agy&accountId=agy-isolated")
        .into_client_request()
        .expect("ws req");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut pty_ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("connect pty");
    let frame = pty_ws.next().await.expect("frame").expect("ok");
    let ready_payload = frame
        .to_text()
        .expect("txt")
        .strip_prefix('\u{0000}')
        .expect("ready control prefix");
    let ready: Value = serde_json::from_str(ready_payload).expect("json");
    assert_eq!(ready["type"], "pty.ready");
    assert_eq!(ready["accountId"], "agy-isolated");
    assert_eq!(ready["env"]["AGY_HOME"], agy_isolated.display().to_string());
    assert_eq!(ready["env"]["HOME"], dir);
    let _ = pty_ws.close(None).await;

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g17_isolated_cli_accounts_create_profile_dir_and_login_command_for_all_providers() {
    let root = unique_temp_dir("g17-isolated-cli");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");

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
        version: "0.7.14-g17".to_string(),
        instance_id: "inst-g17".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn");
    let port = srv.port();

    for (provider, env_key, expected_cmd) in [
        ("claude", "CLAUDE_CONFIG_DIR", "claude auth login"),
        ("codex", "CODEX_HOME", "codex login"),
        ("agy", "AGY_HOME", "agy acp --login"),
    ] {
        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "providerKind": provider,
                "label": format!("Isolated {provider}"),
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let id = created["account"]["id"].as_str().expect("id");
        let expected_rel = format!("profiles/{id}");
        let expected_abs = data_dir.join(&expected_rel);
        let expected_abs_str = expected_abs.display().to_string();

        assert_eq!(created["account"]["profileIsolation"], "isolated_dir");
        assert_eq!(created["account"]["profileDir"], expected_rel);
        assert!(expected_abs.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&expected_abs)
                .expect("isolated dir metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        let (st, login_cmd) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{id}/login-command"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(login_cmd["accountId"], id);
        if provider == "agy" {
            assert_eq!(login_cmd["env"]["HOME"], expected_abs_str);
            assert_eq!(
                login_cmd["argv"][4],
                af_desk_server::agy_account::isolated_acp_home(&expected_abs)
                    .unwrap()
                    .display()
                    .to_string()
            );
            assert!(
                login_cmd["command"]
                    .as_str()
                    .unwrap()
                    .contains("agy acp --login --gemini-dir")
            );
        } else if provider == "codex" {
            assert_eq!(
                login_cmd["command"],
                format!("CODEX_HOME='{expected_abs_str}' {expected_cmd}")
            );
        } else {
            assert_eq!(login_cmd["command"], expected_cmd);
        }
        if provider == "agy" {
            assert_eq!(
                login_cmd["envKeys"],
                json!(["AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "AGY_HOME", "HOME"])
            );
        } else {
            assert_eq!(login_cmd["envKeys"], json!([env_key]));
        }
        assert_eq!(login_cmd["env"][env_key], expected_abs_str);
        assert_eq!(login_cmd["cwd"], expected_abs_str);
        assert_eq!(login_cmd["profileDir"], expected_abs_str);
        if provider == "agy" {
            assert_eq!(login_cmd["env"]["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"], "1");
        }
    }

    let (st, api_created) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "claude",
            "label": "API Key Claude",
            "authMode": "api_key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let api_id = api_created["account"]["id"].as_str().expect("api id");
    assert_eq!(api_created["account"]["profileIsolation"], "host_default");
    assert!(api_created["account"]["profileDir"].is_null());
    assert!(!data_dir.join("profiles").join(api_id).exists());

    let (st, local_created) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "ollama",
            "label": "Local Ollama",
            "authMode": "local_none"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let local_id = local_created["account"]["id"].as_str().expect("local id");
    assert_eq!(local_created["account"]["profileIsolation"], "host_default");
    assert!(local_created["account"]["profileDir"].is_null());
    assert!(!data_dir.join("profiles").join(local_id).exists());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g17_isolated_cli_rejects_traversal_symlink_mkdir_fail_and_recovers_on_login_command() {
    let root = unique_temp_dir("g17-isolated-security");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let outside_dir = root.join("outside-target");
    fs::create_dir_all(data_dir.join("profiles")).expect("data profiles");
    fs::create_dir_all(&outside_dir).expect("outside");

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
        version: "0.7.14-g17-sec".to_string(),
        instance_id: "inst-g17-sec".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn");
    let port = srv.port();

    let abs_traversal = format!("{}/../../outside-target", data_dir.display());
    let data_self = data_dir.display().to_string();
    let outside_str = outside_dir.display().to_string();
    for bad_dir in [
        "",
        "   ",
        ".",
        "../../outside-target",
        &abs_traversal,
        &data_self,
        &outside_str,
    ] {
        let (st, err_body) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "providerKind": "claude",
                "label": "Bad Traversal",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": bad_dir
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for profileDir={bad_dir:?}, got {err_body}"
        );
        assert_eq!(err_body["error"]["code"], "invalid_profile_dir");
    }

    let (st, bad_id_err) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "../escape-id",
            "providerKind": "claude",
            "label": "Bad Id",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_id_err["error"]["code"], "invalid_profile_dir");

    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let sym_profile = data_dir.join("profiles").join("sym-escape");
        symlink(&outside_dir, &sym_profile).expect("symlink");
        let (st, err_body) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "sym-escape",
                "providerKind": "claude",
                "label": "Symlink Escape",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "symlink err: {err_body}");
        assert_eq!(err_body["error"]["code"], "invalid_profile_dir");

        let (st, err_body) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "providerKind": "claude",
                "label": "Symlink Nested",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/sym-escape/nested"
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "nested symlink err: {err_body}"
        );
        assert_eq!(err_body["error"]["code"], "invalid_profile_dir");
        fs::remove_file(&sym_profile).expect("remove symlink");

        let profiles_dir = data_dir.join("profiles");
        fs::set_permissions(&profiles_dir, fs::Permissions::from_mode(0o500)).expect("chmod 0500");
        let (st, rollback_err) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "mkdir-fail-acc",
                "providerKind": "claude",
                "label": "Mkdir Fail",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir"
            })),
        )
        .await;
        fs::set_permissions(&profiles_dir, fs::Permissions::from_mode(0o700))
            .expect("restore 0700");
        assert_eq!(
            st,
            StatusCode::INTERNAL_SERVER_ERROR,
            "mkdir fail err: {rollback_err}"
        );
        assert_eq!(rollback_err["error"]["code"], "profile_dir_io_error");

        let (st, login_after_rollback) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts/mkdir-fail-acc/login-command",
            Some(json!({})),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "rollback body: {login_after_rollback}"
        );
    }

    let (st, list_after_rejects) =
        http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        list_after_rejects["accounts"]
            .as_array()
            .expect("accounts array")
            .len(),
        0
    );

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "recover-acc",
            "providerKind": "claude",
            "label": "Recoverable Claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["account"]["id"], "recover-acc");
    let iso_dir = data_dir.join("profiles").join("recover-acc");
    assert!(iso_dir.is_dir());

    fs::remove_dir_all(&iso_dir).expect("remove isolated dir");
    assert!(!iso_dir.exists());

    let (st, recovered_cmd) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/recover-acc/login-command",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(recovered_cmd["profileDir"], iso_dir.display().to_string());
    assert_eq!(
        recovered_cmd["env"]["CLAUDE_CONFIG_DIR"],
        iso_dir.display().to_string()
    );
    assert!(iso_dir.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&iso_dir)
            .expect("recovered meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    let (st, patched) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/recover-acc",
        Some(json!({
            "label": "Renamed Recoverable",
            "enabled": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched["account"]["label"], "Renamed Recoverable");
    assert_eq!(patched["account"]["enabled"], false);
    assert_eq!(patched["account"]["profileIsolation"], "isolated_dir");
    assert_eq!(patched["account"]["profileDir"], "profiles/recover-acc");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        fs::remove_dir_all(&iso_dir).expect("remove dir before symlink");
        symlink(&outside_dir, &iso_dir).expect("replace with symlink");
        let (st, sym_login_err) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts/recover-acc/login-command",
            Some(json!({})),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "login-command must fail closed on symlink: {sym_login_err}"
        );
        assert_eq!(sym_login_err["error"]["code"], "invalid_profile_dir");
        fs::remove_file(&iso_dir).expect("remove symlink");
    }

    let (st, deleted) = http_req(
        port,
        Method::DELETE,
        "/api/provider-accounts/recover-acc",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(deleted["ok"], true);

    let (st, list_after_delete) = http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        list_after_delete["accounts"]
            .as_array()
            .expect("accounts array")
            .len(),
        0
    );

    let (st, missing_login) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/recover-acc/login-command",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "missing login: {missing_login}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn provider_account_create_and_patch_validate_host_fields_before_mutation() {
    let root = unique_temp_dir("account-create-host-validation");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(data_dir.join("profiles")).expect("data profiles");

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
        version: "0.7.14-host-val".to_string(),
        instance_id: "inst-host-val".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
        .await
        .expect("spawn");
    let port = srv.port();

    let (st_rt, rt_body) =
        http_req(port, Method::GET, "/api/providers/runtime-settings", None).await;
    assert_eq!(st_rt, StatusCode::OK, "{rt_body}");
    let host_kind = rt_body["host"]["hostKind"]
        .as_str()
        .expect("hostKind")
        .to_string();
    let host_id = rt_body["host"]["hostId"]
        .as_str()
        .expect("hostId")
        .to_string();
    let other_host_kind = if host_kind == "cloud_vm" {
        "local_mac"
    } else {
        "cloud_vm"
    };

    let bad_cases = [
        (
            "bad-host-kind",
            json!({
                "id": "acc-bad-host-kind",
                "providerKind": "claude",
                "label": "Bad Host Kind",
                "authMode": "api_key",
                "apiKey": "sk-test-must-not-persist",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/acc-bad-host-kind",
                "hostKind": other_host_kind,
                "hostId": host_id,
            }),
            StatusCode::CONFLICT,
            "host_mismatch",
            Some("profiles/acc-bad-host-kind"),
        ),
        (
            "bad-host-id",
            json!({
                "id": "acc-bad-host-id",
                "providerKind": "claude",
                "label": "Bad Host Id",
                "authMode": "api_key",
                "apiKey": "sk-test-must-not-persist",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/acc-bad-host-id",
                "hostKind": host_kind,
                "hostId": "wrong-host-id",
            }),
            StatusCode::CONFLICT,
            "host_mismatch",
            Some("profiles/acc-bad-host-id"),
        ),
        (
            "unknown-host-kind",
            json!({
                "id": "acc-unknown-host-kind",
                "providerKind": "claude",
                "label": "Unknown Host Kind",
                "authMode": "api_key",
                "apiKey": "sk-test-must-not-persist",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/acc-unknown-host-kind",
                "hostKind": "unknown_host",
            }),
            StatusCode::BAD_REQUEST,
            "invalid_host_kind",
            Some("profiles/acc-unknown-host-kind"),
        ),
        (
            "non-string-host-kind",
            json!({
                "id": "acc-non-string-host-kind",
                "providerKind": "claude",
                "label": "Non String Host Kind",
                "authMode": "api_key",
                "apiKey": "sk-test-must-not-persist",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/acc-non-string-host-kind",
                "hostKind": 123,
            }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
            Some("profiles/acc-non-string-host-kind"),
        ),
        (
            "non-string-host-id",
            json!({
                "id": "acc-non-string-host-id",
                "providerKind": "claude",
                "label": "Non String Host Id",
                "authMode": "api_key",
                "apiKey": "sk-test-must-not-persist",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/acc-non-string-host-id",
                "hostId": 456,
            }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
            Some("profiles/acc-non-string-host-id"),
        ),
        (
            "default-dir-wrong-host",
            json!({
                "id": "acc-default-dir-wrong-host",
                "providerKind": "claude",
                "label": "Default Dir Wrong Host",
                "authMode": "api_key",
                "apiKey": "sk-test-must-not-persist",
                "profileIsolation": "isolated_dir",
                "hostId": "wrong-host-id",
            }),
            StatusCode::CONFLICT,
            "host_mismatch",
            Some("profiles/acc-default-dir-wrong-host"),
        ),
        (
            "host-default-wrong-host",
            json!({
                "id": "acc-host-default-wrong-host",
                "providerKind": "claude",
                "label": "Host Default Wrong Host",
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "hostId": "wrong-host-id",
            }),
            StatusCode::CONFLICT,
            "host_mismatch",
            None,
        ),
    ];

    for (name, payload, expected_status, expected_code, profile_rel) in bad_cases {
        let (st, err_body) =
            http_req(port, Method::POST, "/api/provider-accounts", Some(payload)).await;
        assert_eq!(st, expected_status, "{name}: {err_body}");
        assert_eq!(
            err_body["error"]["code"], expected_code,
            "{name}: {err_body}"
        );
        if let Some(rel) = profile_rel {
            assert!(
                !data_dir.join(rel).exists(),
                "{name}: dir must not be created"
            );
        }
        assert!(
            !data_dir.join("secrets.json").exists(),
            "{name}: secrets.json must not be created"
        );
    }

    let (st_list_empty, list_empty) =
        http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list_empty, StatusCode::OK);
    assert_eq!(
        list_empty["accounts"].as_array().expect("accounts").len(),
        0,
        "{list_empty}"
    );

    let (st_ok_host, created_host) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-host-ok",
            "providerKind": "claude",
            "label": "Valid Host",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-host-ok",
            "hostKind": host_kind,
            "hostId": host_id,
        })),
    )
    .await;
    assert_eq!(st_ok_host, StatusCode::CREATED, "{created_host}");
    assert_eq!(created_host["account"]["id"], "acc-host-ok");
    assert!(data_dir.join("profiles/acc-host-ok").is_dir());

    let (st_ok_omit, created_omit) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-host-omit",
            "providerKind": "codex",
            "label": "Omitted Host",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-host-omit",
        })),
    )
    .await;
    assert_eq!(st_ok_omit, StatusCode::CREATED, "{created_omit}");
    assert_eq!(created_omit["account"]["id"], "acc-host-omit");
    assert!(data_dir.join("profiles/acc-host-omit").is_dir());

    let (st_conflict, conflict_body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-host-conflict",
            "providerKind": "codex",
            "label": "Conflict Host",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-host-ok",
            "hostKind": host_kind,
            "hostId": host_id,
        })),
    )
    .await;
    assert_eq!(st_conflict, StatusCode::CONFLICT, "{conflict_body}");
    assert_eq!(conflict_body["error"]["code"], "profile_dir_conflict");

    for (name, payload, expected_status, expected_code) in [
        (
            "patch-bad-host-id",
            json!({
                "profileDir": "profiles/acc-host-moved",
                "hostKind": host_kind,
                "hostId": "wrong-host-id",
            }),
            StatusCode::CONFLICT,
            "host_mismatch",
        ),
        (
            "patch-unknown-host-kind",
            json!({
                "profileDir": "profiles/acc-host-moved",
                "hostKind": "unknown_host",
            }),
            StatusCode::BAD_REQUEST,
            "invalid_host_kind",
        ),
        (
            "patch-non-string-host-kind",
            json!({
                "profileDir": "profiles/acc-host-moved",
                "hostKind": 123,
            }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            "patch-conflict",
            json!({
                "profileDir": "profiles/acc-host-ok",
                "hostKind": host_kind,
                "hostId": host_id,
            }),
            StatusCode::CONFLICT,
            "profile_dir_conflict",
        ),
    ] {
        let (st, err_body) = http_req(
            port,
            Method::PATCH,
            "/api/provider-accounts/acc-host-omit",
            Some(payload),
        )
        .await;
        assert_eq!(st, expected_status, "{name}: {err_body}");
        assert_eq!(
            err_body["error"]["code"], expected_code,
            "{name}: {err_body}"
        );
    }

    let (st_after_bad_patch, after_bad_patch) =
        http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_after_bad_patch, StatusCode::OK);
    let acc_omit = after_bad_patch["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|entry| entry["account"]["id"] == "acc-host-omit")
        .expect("acc-host-omit");
    assert_eq!(acc_omit["account"]["profileDir"], "profiles/acc-host-omit");

    let (st_patch_ok, patch_ok) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/acc-host-omit",
        Some(json!({
            "profileDir": "profiles/acc-host-moved",
            "hostKind": host_kind,
            "hostId": host_id,
        })),
    )
    .await;
    assert_eq!(st_patch_ok, StatusCode::OK, "{patch_ok}");
    assert_eq!(patch_ok["account"]["profileDir"], "profiles/acc-host-moved");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
