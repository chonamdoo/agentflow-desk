#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "g30-g61-probe-e2e-token-0123456789abcdef";

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create bin parent");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn resolve_server_binary() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        return PathBuf::from(bin);
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(target_dir).join("debug/af-desk-server");
        if candidate.is_file() {
            return candidate;
        }
    }
    let fallback = manifest_dir.join("../../target/debug/af-desk-server");
    if fallback.is_file() {
        return fallback;
    }
    let cargo_bin = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../target"));
    let status = Command::new(cargo_bin)
        .args(["build", "--locked", "--manifest-path"])
        .arg(manifest_dir.join("../../Cargo.toml"))
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    target_dir.join("debug/af-desk-server")
}

fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    bin_dir: &Path,
    fake_home: &Path,
) -> (u16, ChildGuard) {
    let server_bin = resolve_server_binary();
    let lock_home = root.join("lock");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let child = af_desk_server::git_env::command_std_without_git_env(server_bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
        ])
        .env("AFDESK_TOKEN", TOKEN)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", bin_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("HOME", fake_home)
        .env("PATH", bin_dir)
        .env_remove("AGY_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let url = ready["url"].as_str().expect("url");
    let parsed = url::Url::parse(url).expect("parse url");
    let port = parsed.port().expect("port");
    (port, guard)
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
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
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

async fn spawn_fake_ollama() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        io,
                        service_fn(|req: Request<Incoming>| async move {
                            let status = if req.uri().path() == "/api/tags" {
                                StatusCode::OK
                            } else {
                                StatusCode::NOT_FOUND
                            };
                            Ok::<_, hyper::Error>(
                                Response::builder()
                                    .status(status)
                                    .body(Full::new(bytes::Bytes::from_static(b"{\"models\":[]}")))
                                    .unwrap(),
                            )
                        }),
                    )
                    .await;
            });
        }
    });
    (port, task)
}

#[tokio::test]
async fn isolated_multi_provider_probe_transitions_missing_needs_login_and_ready_with_restart() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g30-g61-srv-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let fake_home = root.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    let _guard = TempDirGuard(root.clone());

    let (port, mut server) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);

    let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind unused port");
    let closed_port = closed_listener.local_addr().expect("addr").port();
    drop(closed_listener);

    for payload in [
        json!({
            "id": "acc-claude",
            "providerKind": "claude",
            "label": "Claude Isolated",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-claude",
            "enabled": true
        }),
        json!({
            "id": "acc-codex",
            "providerKind": "codex",
            "label": "Codex Isolated",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-codex",
            "enabled": true
        }),
        json!({
            "id": "acc-agy",
            "providerKind": "agy",
            "label": "AGY Isolated",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-agy",
            "enabled": true
        }),
        json!({
            "id": "acc-ollama",
            "providerKind": "ollama",
            "label": "Ollama Local",
            "authMode": "local_none",
            "endpointUrl": format!("http://127.0.0.1:{closed_port}"),
            "enabled": true
        }),
    ] {
        let (st, _) = http_req(port, Method::POST, "/api/provider-accounts", Some(payload)).await;
        assert_eq!(st, StatusCode::CREATED);
    }

    let (st_missing, claude_missing) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-claude/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_missing, StatusCode::OK);
    assert_eq!(claude_missing["status"]["authState"], "not_connected");
    assert_eq!(claude_missing["ok"], false);
    assert!(claude_missing["status"]["errorMessage"].as_str().is_some());

    let (st_ollama_closed, ollama_closed) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-ollama/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_ollama_closed, StatusCode::OK);
    assert_eq!(ollama_closed["status"]["authState"], "error");
    assert_eq!(ollama_closed["ok"], false);
    assert!(ollama_closed["status"]["errorMessage"].as_str().is_some());

    let agy_marker = root.join("agy-spawned.marker");
    write_executable(
        &bin_dir.join("agy"),
        &format!("#!/bin/sh\ntouch \"{}\"\nexit 99\n", agy_marker.display()),
    );
    write_executable(
        &bin_dir.join("claude"),
        r#"#!/bin/sh
set -eu
[ "$1" = "auth" ] && [ "$2" = "status" ]
if [ -f "$CLAUDE_CONFIG_DIR/authenticated" ]; then
  echo '{"loggedIn":true,"authMethod":"oauth","email":"isolated@example.com"}'
  exit 0
fi
echo '{"loggedIn":false,"authMethod":"oauth"}'
exit 1
"#,
    );
    write_executable(
        &bin_dir.join("codex"),
        r#"#!/bin/sh
set -eu
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ -f "$CODEX_HOME/authenticated" ]; then
    echo "Logged in using ChatGPT"
    exit 0
  fi
  echo "Not logged in"
  exit 1
fi
exit 1
"#,
    );

    let (st_c_need, claude_need) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-claude/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_c_need, StatusCode::OK);
    assert_eq!(claude_need["status"]["authState"], "needs_login");
    assert_eq!(claude_need["ok"], false);

    let (st_x_need, codex_need) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-codex/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_x_need, StatusCode::OK);
    assert_eq!(codex_need["status"]["authState"], "needs_login");
    assert_eq!(codex_need["ok"], false);

    let (st_a_auto, _) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy/probe",
        None,
    )
    .await;
    assert_eq!(st_a_auto, StatusCode::BAD_REQUEST);

    let (st_a_need, agy_need) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_a_need, StatusCode::OK);
    assert_eq!(agy_need["status"]["authState"], "needs_login");
    assert_eq!(agy_need["status"]["quotaSnapshot"]["status"], "manual_only");
    assert!(!agy_marker.exists());

    let (st_list1, list1) = http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list1, StatusCode::OK);
    let accts1 = list1["accounts"].as_array().expect("accounts");
    assert_eq!(
        accts1.iter().find(|a| a["id"] == "acc-claude").unwrap()["status"]["authState"],
        "needs_login"
    );
    assert_eq!(
        accts1.iter().find(|a| a["id"] == "acc-codex").unwrap()["status"]["authState"],
        "needs_login"
    );
    assert_eq!(
        accts1.iter().find(|a| a["id"] == "acc-agy").unwrap()["status"]["authState"],
        "needs_login"
    );
    assert_eq!(
        accts1.iter().find(|a| a["id"] == "acc-ollama").unwrap()["status"]["authState"],
        "error"
    );

    fs::write(data_dir.join("profiles/acc-claude/authenticated"), "1").expect("mark claude");
    fs::write(data_dir.join("profiles/acc-codex/authenticated"), "1").expect("mark codex");
    let agy_state =
        af_desk_server::agy_account::isolated_acp_home(&data_dir.join("profiles/acc-agy"))
            .unwrap()
            .join("review");
    fs::create_dir_all(&agy_state).unwrap();
    fs::write(agy_state.join("installation_id"), "managed").expect("mark agy");

    let (live_ollama_port, ollama_task) = spawn_fake_ollama().await;
    let (st_patch, patched_ollama) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/acc-ollama",
        Some(json!({ "endpointUrl": format!("http://127.0.0.1:{live_ollama_port}") })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK);
    assert_eq!(patched_ollama["status"]["errorMessage"], Value::Null);

    let (st_all, probe_all) =
        http_req(port, Method::POST, "/api/provider-accounts/probe-all", None).await;
    assert_eq!(st_all, StatusCode::OK);
    let all_accts = probe_all["accounts"].as_array().expect("accounts");
    assert_eq!(
        all_accts.iter().find(|a| a["id"] == "acc-claude").unwrap()["status"]["authState"],
        "ready"
    );
    assert_eq!(
        all_accts.iter().find(|a| a["id"] == "acc-claude").unwrap()["status"]["accountEmail"],
        "isolated@example.com"
    );
    assert_eq!(
        all_accts.iter().find(|a| a["id"] == "acc-codex").unwrap()["status"]["authState"],
        "ready"
    );
    assert_eq!(
        all_accts.iter().find(|a| a["id"] == "acc-ollama").unwrap()["status"]["authState"],
        "ready"
    );
    assert_eq!(
        all_accts.iter().find(|a| a["id"] == "acc-agy").unwrap()["status"]["authState"],
        "needs_login"
    );
    assert!(!agy_marker.exists());

    let (st_a_ok, agy_ok) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_a_ok, StatusCode::OK);
    assert_eq!(agy_ok["status"]["authState"], "unknown");
    assert_eq!(agy_ok["status"]["quotaSnapshot"]["status"], "manual_only");
    assert!(!agy_marker.exists());

    server.shutdown();
    let (port_2, mut server_2) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);
    let (st_list2, list2) = http_req(port_2, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list2, StatusCode::OK);
    let accts2 = list2["accounts"]
        .as_array()
        .expect("accounts after restart");
    assert_eq!(
        accts2.iter().find(|a| a["id"] == "acc-claude").unwrap()["status"]["authState"],
        "ready"
    );
    assert_eq!(
        accts2.iter().find(|a| a["id"] == "acc-ollama").unwrap()["status"]["authState"],
        "ready"
    );
    assert_eq!(
        accts2.iter().find(|a| a["id"] == "acc-agy").unwrap()["status"]["authState"],
        "unknown"
    );

    let (st_copy, copy_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_copy, StatusCode::OK);
    assert!(copy_body.get("argv").is_some());
    assert!(copy_body.get("command").is_some());

    let (st_start, start_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({ "action": "start", "requestId": "req-e2e-1" })),
    )
    .await;
    assert_eq!(st_start, StatusCode::CONFLICT);
    assert_eq!(start_body["error"]["code"], "login_unsupported");

    let (st_bad, bad_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({
            "action": "start",
            "requestId": "req-e2e-2",
            "oauthCode": "secret-do-not-echo"
        })),
    )
    .await;
    assert_eq!(st_bad, StatusCode::BAD_REQUEST);
    assert!(!bad_body.to_string().contains("secret-do-not-echo"));

    let (st_status, status_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({ "action": "status", "attemptId": "att-missing-e2e" })),
    )
    .await;
    assert_eq!(st_status, StatusCode::NOT_FOUND);
    assert_eq!(status_body["error"]["code"], "login_attempt_not_found");

    let (st_cancel, cancel_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({ "action": "cancel", "attemptId": "att-missing-e2e" })),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::NOT_FOUND);
    assert_eq!(cancel_body["error"]["code"], "login_attempt_not_found");

    server_2.shutdown();
    ollama_task.abort();
}
