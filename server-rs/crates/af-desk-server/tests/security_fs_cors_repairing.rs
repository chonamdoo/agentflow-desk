#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::auth::{
    AuthConfig, AuthDecision, authorize_request, enforce_cors_credentials_guard,
    has_wildcard_cors_with_credentials, strip_invalid_cors_wildcard_credentials, with_csp_header,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_wave0::json_response_opts;
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN, AUTHORIZATION, CONTENT_TYPE,
    HOST, ORIGIN,
};
use http::{HeaderMap, HeaderValue, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-sec-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-sec".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-sec-test".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    }
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    origin: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, HeaderMap, Value) {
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
    let bytes = match json_body {
        Some(v) => Bytes::from(serde_json::to_vec(v).expect("encode json")),
        None => Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(orig) = origin {
        builder = builder.header(ORIGIN, orig);
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, headers, parsed)
}

fn encode_query_val(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

async fn issue_loopback_pair_code(port: u16) -> (String, String) {
    let (st, _, body) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        None,
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "issue pair code failed: {body}");
    let code = body["code"].as_str().expect("code").to_string();
    let env_id = body["environmentId"]
        .as_str()
        .expect("environmentId")
        .to_string();
    (code, env_id)
}

#[tokio::test]
async fn fs_list_blocks_and_hides_daemon_state_dirs_including_symlinks_and_dotdot() {
    let root = temp_dir("fs-list");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let agent_flow_dir = root.join(".agent-flow");
    let workspace = root.join("workspace");
    let visible_dir = workspace.join("visible_dir");
    let nested_dir = workspace.join("sub").join("nested");

    fs::create_dir_all(data_dir.join("nested")).expect("mkdir data/nested");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(agent_flow_dir.join("state")).expect("mkdir .agent-flow/state");
    fs::create_dir_all(&visible_dir).expect("mkdir visible_dir");
    fs::create_dir_all(&nested_dir).expect("mkdir nested");

    #[cfg(unix)]
    {
        symlink(&data_dir, workspace.join("link_to_data")).expect("symlink data");
        symlink(&agent_flow_dir, workspace.join("link_to_af")).expect("symlink .agent-flow");
        symlink(
            data_dir.join("nested"),
            workspace.join("link_to_data_nested"),
        )
        .expect("symlink data/nested");
    }

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let blocked_paths = vec![
        data_dir.display().to_string(),
        format!("{}/nested/..", data_dir.display()),
        format!("{}/nested", data_dir.display()),
        agent_flow_dir.display().to_string(),
        format!("{}/state/..", agent_flow_dir.display()),
        format!("{}/../.agent-flow", workspace.display()),
        format!("{}/../data", workspace.display()),
        #[cfg(unix)]
        workspace.join("link_to_data").display().to_string(),
        #[cfg(unix)]
        workspace.join("link_to_af").display().to_string(),
        #[cfg(unix)]
        format!("{}/missing_child", workspace.join("link_to_data").display()),
        #[cfg(unix)]
        format!(
            "{}/../missing_sibling",
            workspace.join("link_to_data_nested").display()
        ),
    ];

    for p in blocked_paths {
        let uri = format!("/api/fs/list?path={}&showHidden=true", encode_query_val(&p));
        let (st, _, body) = send_http(port, "GET", &uri, Some(TEST_TOKEN), None, None).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "expected 403 for {p}, got {st}: {body}"
        );
        assert_eq!(body["error"]["code"], "forbidden_path");
    }

    let root_uri = format!(
        "/api/fs/list?path={}&showHidden=true",
        encode_query_val(&root.display().to_string())
    );
    let (st, _, root_body) = send_http(port, "GET", &root_uri, Some(TEST_TOKEN), None, None).await;
    assert_eq!(st, StatusCode::OK);
    let root_names: Vec<&str> = root_body["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert!(root_names.contains(&"workspace"));
    assert!(!root_names.contains(&"data"));
    assert!(!root_names.contains(&".agent-flow"));

    let ws_uri = format!(
        "/api/fs/list?path={}&showHidden=true",
        encode_query_val(&workspace.display().to_string())
    );
    let (st, _, ws_body) = send_http(port, "GET", &ws_uri, Some(TEST_TOKEN), None, None).await;
    assert_eq!(st, StatusCode::OK);
    let ws_names: Vec<&str> = ws_body["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert!(ws_names.contains(&"visible_dir"));
    assert!(ws_names.contains(&"sub"));
    assert!(!ws_names.contains(&"link_to_data"));
    assert!(!ws_names.contains(&"link_to_af"));
    assert!(!ws_names.contains(&"link_to_data_nested"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn config_file_endpoints_block_credentials_env_and_agent_flow_in_project_root() {
    let root = temp_dir("config-files");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    let outside_dir = root.join("outside");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(proj_dir.join("src")).expect("mkdir src");
    fs::create_dir_all(proj_dir.join(".agent-flow/runtime")).expect("mkdir .agent-flow");
    fs::create_dir_all(proj_dir.join("sub")).expect("mkdir sub");
    fs::create_dir_all(proj_dir.join("certs")).expect("mkdir certs");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");

    fs::write(proj_dir.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");
    fs::write(proj_dir.join(".credentials.json"), r#"{"token":"secret"}"#).expect("write cred");
    fs::write(proj_dir.join("auth.json"), r#"{"token":"secret"}"#).expect("write auth");
    fs::write(proj_dir.join(".env"), "API_KEY=secret\n").expect("write .env");
    fs::write(proj_dir.join(".env.local"), "API_KEY=local\n").expect("write .env.local");
    fs::write(proj_dir.join(".env.production"), "API_KEY=prod\n").expect("write .env.prod");
    fs::write(proj_dir.join("sub/.env.staging"), "API_KEY=stg\n").expect("write sub/.env");
    fs::write(
        proj_dir.join(".agent-flow/runtime/state.json"),
        r#"{"daemon":"secret"}"#,
    )
    .expect("write .agent-flow state");
    fs::write(proj_dir.join("certs/server.key"), "PRIVATE KEY").expect("write key");
    fs::create_dir_all(proj_dir.join(".git")).expect("mkdir .git");
    fs::write(proj_dir.join(".git/config"), "[core]\n").expect("write .git/config");
    fs::write(outside_dir.join("keep.txt"), "KEEP\n").expect("write outside keep");
    fs::write(
        data_dir.join("remote-access.json"),
        r#"{"enabled":false,"devices":[]}"#,
    )
    .expect("write remote-access");

    #[cfg(unix)]
    {
        symlink(proj_dir.join(".env"), proj_dir.join("safe_alias.txt")).expect("symlink .env");
        symlink(
            proj_dir.join(".agent-flow/runtime/state.json"),
            proj_dir.join("af_alias.json"),
        )
        .expect("symlink .agent-flow");
        symlink(
            data_dir.join("remote-access.json"),
            proj_dir.join("daemon_escape.json"),
        )
        .expect("symlink data_dir");
        symlink(&outside_dir, proj_dir.join("outside_link")).expect("symlink outside_dir");
        symlink(proj_dir.join(".git"), proj_dir.join("git_link")).expect("symlink .git");
    }

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _, created) = send_http(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        None,
        Some(&json!({
            "name": "SecProj",
            "path": proj_dir.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create project: {created}");
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, _, ok_file) = send_http(
        port,
        "GET",
        &format!("/api/files?root=project&projectId={pid}&path=src/main.rs"),
        Some(TEST_TOKEN),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok_file["content"], "fn main() {}\n");

    let (st, _, ok_agent_cfg) = send_http(
        port,
        "GET",
        &format!("/api/agent-config/file?root=project&projectId={pid}&path=src/main.rs"),
        Some(TEST_TOKEN),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok_agent_cfg["content"], "fn main() {}\n");

    let mut blocked_rel_paths = vec![
        ".credentials.json",
        "auth.json",
        ".env",
        ".env.local",
        ".env.production",
        "sub/.env.staging",
        ".agent-flow/runtime/state.json",
        "certs/server.key",
    ];
    #[cfg(unix)]
    {
        blocked_rel_paths.push("safe_alias.txt");
        blocked_rel_paths.push("af_alias.json");
        blocked_rel_paths.push("daemon_escape.json");
    }

    for rel in &blocked_rel_paths {
        let enc = encode_query_val(rel);
        let (st1, _, body1) = send_http(
            port,
            "GET",
            &format!("/api/files?root=project&projectId={pid}&path={enc}"),
            Some(TEST_TOKEN),
            None,
            None,
        )
        .await;
        assert_eq!(
            st1,
            StatusCode::FORBIDDEN,
            "GET /api/files expected 403 for {rel}, got {st1}: {body1}"
        );
        assert_eq!(body1["error"]["code"], "forbidden_file");

        let (st2, _, body2) = send_http(
            port,
            "GET",
            &format!("/api/agent-config/file?root=project&projectId={pid}&path={enc}"),
            Some(TEST_TOKEN),
            None,
            None,
        )
        .await;
        assert_eq!(
            st2,
            StatusCode::FORBIDDEN,
            "GET /api/agent-config/file expected 403 for {rel}, got {st2}: {body2}"
        );
        assert_eq!(body2["error"]["code"], "forbidden_file");
    }

    let (st_put, _, body_put) = send_http(
        port,
        "PUT",
        &format!("/api/agent-config/file?projectId={pid}"),
        Some(TEST_TOKEN),
        None,
        Some(&json!({
            "root": "project",
            "path": ".env.local",
            "content": "OVERWRITTEN=1"
        })),
    )
    .await;
    assert_eq!(st_put, StatusCode::FORBIDDEN);
    assert_eq!(body_put["error"]["code"], "forbidden_file");
    assert_eq!(
        fs::read_to_string(proj_dir.join(".env.local")).expect("read .env.local"),
        "API_KEY=local\n"
    );

    let (st_del, _, body_del) = send_http(
        port,
        "DELETE",
        &format!("/api/agent-config/file?root=project&projectId={pid}&path=.agent-flow%2Fruntime%2Fstate.json"),
        Some(TEST_TOKEN),
        None,
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::FORBIDDEN);
    assert_eq!(body_del["error"]["code"], "forbidden_file");
    assert!(proj_dir.join(".agent-flow/runtime/state.json").exists());

    let mut protected_deletes = vec![
        (".git/config", StatusCode::FORBIDDEN, "forbidden_file"),
        (
            "../outside/keep.txt",
            StatusCode::FORBIDDEN,
            "forbidden_file",
        ),
    ];
    #[cfg(unix)]
    protected_deletes.push(("git_link/config", StatusCode::FORBIDDEN, "forbidden_file"));
    for (rel, want_status, want_code) in &protected_deletes {
        let enc = encode_query_val(rel);
        let (st, _, body) = send_http(
            port,
            "DELETE",
            &format!("/api/agent-config/file?root=project&projectId={pid}&path={enc}"),
            Some(TEST_TOKEN),
            None,
            None,
        )
        .await;
        assert_eq!(st, *want_status, "DELETE {rel}: {body}");
        assert_eq!(body["error"]["code"], *want_code, "DELETE {rel}: {body}");
    }
    assert_eq!(
        fs::read_to_string(proj_dir.join(".git/config")).expect("read .git/config"),
        "[core]\n"
    );
    assert_eq!(
        fs::read_to_string(outside_dir.join("keep.txt")).expect("read outside keep"),
        "KEEP\n"
    );

    #[cfg(unix)]
    {
        let (st_esc, _, body_esc) = send_http(
            port,
            "PUT",
            &format!("/api/agent-config/file?projectId={pid}"),
            Some(TEST_TOKEN),
            None,
            Some(&json!({
                "root": "project",
                "path": "outside_link/escaped.md",
                "content": "ESCAPED=1"
            })),
        )
        .await;
        assert_eq!(st_esc, StatusCode::BAD_REQUEST);
        assert_eq!(body_esc["error"]["code"], "invalid_path");
        assert!(!outside_dir.join("escaped.md").exists());
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn repairing_with_changed_public_key_revokes_previous_credentials_and_warns() {
    let root = temp_dir("repair-key");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (code_1, env_id) = issue_loopback_pair_code(port).await;
    let (st, _, ex_1) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_1,
            "deviceId": "dev-pixel-9",
            "deviceName": "Pixel 9",
            "platform": "android",
            "env": env_id,
            "biometricPublicKey": "PUBKEY_V1",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "first pair failed: {ex_1}");
    let session_1 = ex_1["sessionId"].as_str().expect("sessionId").to_string();
    let token_1 = ex_1["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string();

    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_1), None, None).await;
    assert_eq!(st, StatusCode::OK);

    let (code_other, _) = issue_loopback_pair_code(port).await;
    let (st, _, ex_other) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_other,
            "deviceId": "dev-iphone-16",
            "deviceName": "iPhone 16",
            "platform": "ios",
            "env": env_id,
            "biometricPublicKey": "IPHONE_KEY_1",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let token_other = ex_other["sessionToken"]
        .as_str()
        .expect("other token")
        .to_string();

    let (st, _, bogus) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": "afp_not_a_real_code_0000",
            "deviceId": "dev-pixel-9",
            "deviceName": "Pixel 9",
            "platform": "android",
            "env": env_id,
            "biometricPublicKey": "ATTACKER_KEY",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(bogus["error"]["code"], "invalid_pair_code");
    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_1), None, None).await;
    assert_eq!(st, StatusCode::OK);

    let (code_2, _) = issue_loopback_pair_code(port).await;
    let (st, _, conflict) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_2,
            "deviceId": "dev-pixel-9",
            "deviceName": "Pixel 9",
            "platform": "android",
            "env": env_id,
            "biometricPublicKey": "PUBKEY_V2",
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "expected 409 conflict: {conflict}"
    );
    assert_eq!(conflict["error"]["code"], "pairing_key_changed");
    assert_eq!(conflict["error"]["warning"], "host_key_changed");
    let revoked = conflict["error"]["revokedSessionIds"]
        .as_array()
        .expect("revokedSessionIds");
    assert!(
        revoked
            .iter()
            .any(|v| v.as_str() == Some(session_1.as_str()))
    );

    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_1), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let persisted =
        fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access.json");
    assert!(!persisted.contains(&session_1));

    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_other), None, None).await;
    assert_eq!(st, StatusCode::OK);

    let (code_3, _) = issue_loopback_pair_code(port).await;
    let (st, _, ex_3) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_3,
            "deviceId": "dev-pixel-9",
            "deviceName": "Pixel 9",
            "platform": "android",
            "env": env_id,
            "biometricPublicKey": "PUBKEY_V2",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let token_3 = ex_3["sessionToken"].as_str().expect("token_3").to_string();
    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_3), None, None).await;
    assert_eq!(st, StatusCode::OK);

    let (code_downgrade, _) = issue_loopback_pair_code(port).await;
    let (st, _, downgrade_resp) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_downgrade,
            "deviceId": "dev-pixel-9",
            "deviceName": "Pixel 9",
            "platform": "android",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(downgrade_resp["error"]["code"], "pairing_key_changed");
    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_3), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (code_tab_1, _) = issue_loopback_pair_code(port).await;
    let (st, _, ex_tab_1) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_tab_1,
            "deviceName": "Galaxy Tab",
            "platform": "android",
            "env": env_id,
            "biometricPublicKey": "TAB_KEY_1",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tab_token = ex_tab_1["sessionToken"]
        .as_str()
        .expect("tab_token")
        .to_string();

    let (code_tab_2, _) = issue_loopback_pair_code(port).await;
    let (st, _, tab_conflict) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_tab_2,
            "deviceName": "Galaxy Tab",
            "platform": "android",
            "env": env_id,
            "biometricPublicKey": "TAB_KEY_2",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(tab_conflict["error"]["code"], "pairing_key_changed");
    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&tab_token), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, _, bio_conflict) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        None,
        Some(&json!({
            "deviceId": "dev-iphone-16",
            "biometricPublicKey": "IPHONE_KEY_ROTATED",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(bio_conflict["error"]["code"], "pairing_key_changed");
    let (st, _, _) = send_http(port, "GET", "/api/snapshot", Some(&token_other), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn cors_wildcard_with_credentials_is_blocked_in_config_routes_and_proxy() {
    let cfg_auth = AuthConfig::new(
        TEST_TOKEN.to_string(),
        4327,
        &[
            "*".to_string(),
            "  *  ".to_string(),
            "https://allowed.example".to_string(),
        ],
    );
    assert!(!cfg_auth.allowed_origins.contains("*"));
    assert!(cfg_auth.allowed_origins.contains("https://allowed.example"));

    let mut mutated_auth = cfg_auth.clone();
    mutated_auth.allowed_origins.insert("*".to_string());
    let req_wildcard_origin = Request::builder()
        .method("GET")
        .uri("/api/health")
        .header(HOST, "127.0.0.1:4327")
        .header(ORIGIN, "*")
        .body(())
        .expect("req");
    let (parts, _) = req_wildcard_origin.into_parts();
    match authorize_request(
        &parts,
        "127.0.0.1".parse().expect("ip"),
        &mutated_auth,
        false,
    ) {
        AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        _ => panic!("Origin: * must always be rejected"),
    }

    let mut bad_headers = HeaderMap::new();
    bad_headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    bad_headers.insert(
        ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    assert!(has_wildcard_cors_with_credentials(&bad_headers));
    assert!(strip_invalid_cors_wildcard_credentials(&mut bad_headers));
    assert!(!has_wildcard_cors_with_credentials(&bad_headers));
    assert!(bad_headers.get(ACCESS_CONTROL_ALLOW_CREDENTIALS).is_none());
    assert!(bad_headers.get(ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    let mut ok_specific = HeaderMap::new();
    ok_specific.insert(
        ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("https://allowed.example"),
    );
    ok_specific.insert(
        ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    assert!(!has_wildcard_cors_with_credentials(&ok_specific));
    assert!(!strip_invalid_cors_wildcard_credentials(&mut ok_specific));
    assert_eq!(
        ok_specific
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("https://allowed.example")
    );
    assert_eq!(
        ok_specific
            .get(ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );

    let unsafe_resp = Response::builder()
        .status(StatusCode::OK)
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(ACCESS_CONTROL_ALLOW_CREDENTIALS, "TRUE")
        .body(Full::new(Bytes::from_static(b"ok")))
        .expect("resp");
    let guarded = with_csp_header(unsafe_resp, Some("127.0.0.1:4327"));
    assert!(!has_wildcard_cors_with_credentials(guarded.headers()));
    assert!(
        guarded
            .headers()
            .get(ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );

    let unsafe_resp_2 = Response::builder()
        .status(StatusCode::OK)
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, " * ")
        .header(ACCESS_CONTROL_ALLOW_CREDENTIALS, "true")
        .body(Full::new(Bytes::from_static(b"ok")))
        .expect("resp2");
    let guarded_2 = enforce_cors_credentials_guard(unsafe_resp_2);
    assert!(!has_wildcard_cors_with_credentials(guarded_2.headers()));

    let unsafe_resp_3 = Response::builder()
        .status(StatusCode::OK)
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "https://allowed.example, *")
        .header(ACCESS_CONTROL_ALLOW_CREDENTIALS, "true")
        .body(Full::new(Bytes::from_static(b"ok")))
        .expect("resp3");
    let guarded_3 = enforce_cors_credentials_guard(unsafe_resp_3);
    assert!(!has_wildcard_cors_with_credentials(guarded_3.headers()));
    assert!(
        guarded_3
            .headers()
            .get(ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );

    let wave0_resp = json_response_opts(StatusCode::OK, &json!({ "ok": true }), None, true);
    assert!(!has_wildcard_cors_with_credentials(wave0_resp.headers()));

    let upstream_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind upstream");
    let upstream_port = upstream_listener.local_addr().expect("addr").port();
    let upstream_task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = upstream_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let path = req_str
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("");
                let resp = match path {
                    "/api/bad-cors" => "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Credentials: true\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}".to_string(),
                    "/api/good-cors" => format!(
                        "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: http://127.0.0.1:{upstream_port}\r\nAccess-Control-Allow-Credentials: true\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{{\"ok\":true}}"
                    ),
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                };
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.flush().await;
            });
        }
    });

    let root = temp_dir("cors-proxy");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let mut proxy_cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-cors".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-cors-proxy".to_string(),
        legacy_upstream: Some(format!("http://127.0.0.1:{upstream_port}")),
        shadow_log: None,
        allowed_origins: vec!["*".to_string()],
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: None,
        web_dir: None,
        migrations_dir: None,
    };
    proxy_cfg.allowed_origins.push("*".to_string());
    let srv = spawn_server(proxy_cfg, None).await.expect("spawn proxy");
    let port = srv.port();

    let (st_origin_star, _, _) = send_http(
        port,
        "GET",
        "/api/health",
        Some(TEST_TOKEN),
        Some("*"),
        None,
    )
    .await;
    assert_eq!(st_origin_star, StatusCode::FORBIDDEN);

    let (st_bad, bad_hdrs, _) =
        send_http(port, "GET", "/api/bad-cors", Some(TEST_TOKEN), None, None).await;
    assert_eq!(st_bad, StatusCode::OK);
    assert!(!has_wildcard_cors_with_credentials(&bad_hdrs));
    assert!(bad_hdrs.get(ACCESS_CONTROL_ALLOW_CREDENTIALS).is_none());
    assert!(bad_hdrs.get(ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    let (st_good, good_hdrs, _) =
        send_http(port, "GET", "/api/good-cors", Some(TEST_TOKEN), None, None).await;
    assert_eq!(st_good, StatusCode::OK);
    assert_eq!(
        good_hdrs
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://127.0.0.1:{port}").as_str())
    );
    assert_eq!(
        good_hdrs
            .get(ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );

    srv.shutdown().await;
    upstream_task.abort();
    let _ = fs::remove_dir_all(&root);
}
