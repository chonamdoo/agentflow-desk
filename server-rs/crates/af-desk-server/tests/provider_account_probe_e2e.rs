#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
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

#[path = "support/server_bin.rs"]
mod server_bin;

fn resolve_server_binary() -> PathBuf {
    server_bin::resolve_server_binary()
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
if [ "$1" = "auth" ] && [ "$2" = "login" ]; then
  exec /bin/sleep 30
fi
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
    assert_eq!(agy_need["status"]["isolationStatus"], "unsupported");
    assert_eq!(agy_need["status"]["verificationState"], "unsupported");
    assert_eq!(agy_need["status"]["identitySource"], "none");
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

    let hit = root.join("quota.hit");
    let who = root.join("who");
    let set_identity = |id: &str| {
        fs::write(&who, json!({"status":"authenticated","isAuthenticated":true,"userInfo":{"userId":id,"email":"same@example.test","orgId":"org-one"}}).to_string()).unwrap()
    };
    set_identity("first");
    write_executable(
        &bin_dir.join("grok"),
        &format!(
            r#"#!/bin/sh
case "$1" in
  whoami) /bin/cat '{}' ;;
  usage) [ "$2" = --json ] || exit 1
         echo usage >> '{}'
         echo '{{"usedPercent":12.25,"resetsAt":"2099-01-04T23:21:00Z","partialFailure":null}}' ;;
  models|acp|agent) echo unexpected >> '{}'; exit 1 ;;
  *) exit 1 ;;
esac
"#,
            who.display(),
            hit.display(),
            hit.display()
        ),
    );
    let (created, _) = http_req(port, Method::POST, "/api/provider-accounts", Some(json!({
        "id": "acc-grok", "providerKind": "grok", "label": "Grok", "authMode": "subscription_cli",
        "profileIsolation": "host_default", "enabled": true
    }))).await;
    assert_eq!(created, StatusCode::CREATED);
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
    assert_eq!(agy_ok["status"]["isolationStatus"], "unsupported");
    assert_eq!(agy_ok["status"]["verificationState"], "unsupported");
    assert_eq!(agy_ok["status"]["identitySource"], "none");
    assert_eq!(agy_ok["status"]["quotaSnapshot"]["status"], "manual_only");
    assert!(!agy_marker.exists());

    let grok = all_accts.iter().find(|a| a["id"] == "acc-grok").unwrap();
    assert_eq!(grok["status"]["verificationState"], "verified", "{grok}");
    for id in ["acc-grok", "default:grok"] {
        let (status, login) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{id}/probe"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        assert_eq!(login["status"]["verificationState"], "verified", "{login}");
    }
    let route = "/api/provider-accounts/default:grok/probe?refresh=manual";
    let (_, cold) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert!(
        cold["windows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["provider"] != "grok")
    );
    assert!(!hit.exists());
    for _ in 0..2 {
        let (code, manual) = http_req(port, Method::POST, route, Some(json!({}))).await;
        assert_eq!(code, StatusCode::OK, "{manual}");
        assert_eq!(
            manual["status"]["usage"]["limitingRemainingPercent"], 87.75,
            "{manual}"
        );
        let (_, limits) = http_req(port, Method::GET, "/api/usage/limits", None).await;
        let row = limits["summary"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["accountId"] == "default:grok")
            .unwrap();
        assert_eq!(row["limitingRemainingPercent"], 87.75);
        assert_eq!(row["observedAt"], manual["status"]["usage"]["observedAt"]);
        assert!(row["observedAt"].is_string());
    }
    assert_eq!(fs::read_to_string(&hit).unwrap(), "usage\n");
    server.shutdown();
    let (port, mut server) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);
    let (_, restored) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert!(
        restored["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["accountId"] == "default:grok")
    );
    for (id, error) in [
        ("first", r#"echo '{"error":{"status":402}}'"#),
        ("third", "echo 'HTTP 402 Payment Required' >&2"),
        ("fourth", r#"echo '{"status":402}'"#),
        ("message", r#"echo '{"error":"402 Payment Required"}'"#),
        (
            "nested",
            r#"echo '{"error":{"message":"HTTP 402 Payment Required"}}'"#,
        ),
        ("plain", "echo 'HTTP 402'"),
    ] {
        set_identity(id);
        let failed_hit = root.join(format!("{id}.hit"));
        write_executable(
            &bin_dir.join("grok"),
            &format!(
                r#"#!/bin/sh
case "$1" in
  whoami) /bin/cat '{}' ;;
  usage) echo usage >> '{}'; {error}; exit 1 ;;
  *) exit 1 ;;
esac
"#,
                who.display(),
                failed_hit.display()
            ),
        );
        let mut routes = vec![route];
        if id == "first" {
            routes.push("/api/provider-accounts/acc-grok/probe?refresh=manual");
        }
        for route in routes {
            let mut next = Vec::new();
            for _ in 0..2 {
                let (code, changed) = http_req(port, Method::POST, route, Some(json!({}))).await;
                assert_eq!(code, StatusCode::OK, "{changed}");
                let usage = &changed["status"]["usage"];
                assert!(usage["limitingRemainingPercent"].is_null(), "{changed}");
                assert!(usage["resetsAt"].is_null());
                assert_eq!(changed["status"]["quotaSnapshot"]["windows"], json!([]));
                next.push(usage["nextFetchAllowedAt"].clone());
                if next.len() == 1 {
                    fs::write(&who, "{}").unwrap();
                    let (_, failed) = http_req(port, Method::POST, route, None).await;
                    assert_eq!(failed["ok"], false, "{failed}");
                    set_identity(id);
                }
            }
            assert_eq!(fs::read_to_string(&failed_hit).unwrap(), "usage\n");
            assert!(next[0].is_string());
            assert_eq!(next[0], next[1]);
            fs::remove_file(&failed_hit).unwrap();
        }
        let (_, limits) = http_req(port, Method::GET, "/api/usage/limits", None).await;
        assert!(
            limits["windows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| w["provider"] != "grok"),
            "{limits}"
        );
    }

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
    let agy_after = accts2.iter().find(|a| a["id"] == "acc-agy").unwrap();
    assert_eq!(agy_after["status"]["authState"], "unknown");
    assert_eq!(agy_after["status"]["isolationStatus"], "unsupported");
    assert_eq!(agy_after["status"]["verificationState"], "unsupported");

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
    assert_eq!(st_start, StatusCode::OK, "{start_body}");
    let attempt_id = start_body["attemptId"]
        .as_str()
        .expect("attemptId")
        .to_string();
    assert_eq!(start_body["accountId"], "acc-claude");
    assert_eq!(start_body["state"], "awaiting_user");

    let (st_hit, hit_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({ "action": "status", "attemptId": attempt_id })),
    )
    .await;
    assert_eq!(st_hit, StatusCode::OK, "{hit_body}");
    assert_eq!(hit_body["attemptId"], attempt_id);

    let (st_cancel_ok, cancel_ok_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-claude/login-command",
        Some(json!({ "action": "cancel", "attemptId": attempt_id })),
    )
    .await;
    assert_eq!(st_cancel_ok, StatusCode::OK, "{cancel_ok_body}");
    assert_eq!(cancel_ok_body["state"], "cancelled");

    let (st_ollama_start, ollama_start_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-ollama/login-command",
        Some(json!({ "action": "start", "requestId": "req-ollama-1" })),
    )
    .await;
    assert_eq!(st_ollama_start, StatusCode::CONFLICT, "{ollama_start_body}");
    assert_eq!(ollama_start_body["error"]["code"], "login_unsupported");

    let (st_agy_iso_start, agy_iso_start_body) = http_req(
        port_2,
        Method::POST,
        "/api/provider-accounts/acc-agy/login-command",
        Some(json!({ "action": "start", "requestId": "req-agy-iso-1" })),
    )
    .await;
    assert_eq!(
        st_agy_iso_start,
        StatusCode::CONFLICT,
        "{agy_iso_start_body}"
    );
    assert_eq!(agy_iso_start_body["error"]["code"], "login_unsupported");

    let (st_prov, prov_body) = http_req(port_2, Method::GET, "/api/providers", None).await;
    assert_eq!(st_prov, StatusCode::OK);
    let providers = prov_body["providers"].as_array().expect("providers array");
    let find_prov_caps = |id: &str| {
        providers
            .iter()
            .find(|p| p["id"] == id)
            .unwrap_or_else(|| panic!("missing provider {id}"))["accountCapabilities"]
            .clone()
    };
    let claude_caps: af_protocol::ProviderAccountCapabilities =
        serde_json::from_value(find_prov_caps("claude")).expect("claude caps");
    let codex_caps: af_protocol::ProviderAccountCapabilities =
        serde_json::from_value(find_prov_caps("codex")).expect("codex caps");
    let agy_caps: af_protocol::ProviderAccountCapabilities =
        serde_json::from_value(find_prov_caps("agy")).expect("agy caps");
    let ollama_caps = af_protocol::ProviderAccountCapabilities::DEFAULT_DISABLED;
    assert!(claude_caps.supports_multi_account());
    assert!(claude_caps.supports_individual_logout());
    assert!(claude_caps.supports_concurrent_multi_account());
    assert!(claude_caps.per_account_usage_source);
    assert!(claude_caps.latest_version_check);
    assert!(!claude_caps.opt_in_auto_update);
    assert!(codex_caps.supports_multi_account());
    assert!(codex_caps.supports_individual_logout());
    assert!(codex_caps.supports_concurrent_multi_account());
    assert!(codex_caps.per_account_usage_source);
    assert!(codex_caps.latest_version_check);
    assert!(!codex_caps.opt_in_auto_update);
    assert!(agy_caps.official_login);
    assert!(!agy_caps.supports_multi_account());
    assert!(!agy_caps.supports_individual_logout());
    assert!(!agy_caps.supports_concurrent_multi_account());
    assert_eq!(
        ollama_caps,
        af_protocol::ProviderAccountCapabilities::DEFAULT_DISABLED
    );

    let (st_contracts, contracts_body) =
        http_req(port_2, Method::GET, "/api/providers/contracts", None).await;
    assert_eq!(st_contracts, StatusCode::OK);
    let contracts = contracts_body["contracts"]
        .as_array()
        .expect("contracts array");
    for (id, expected) in [
        ("claude", claude_caps),
        ("codex", codex_caps),
        ("agy", agy_caps),
        ("ollama", ollama_caps),
    ] {
        let entry = contracts
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("missing contract {id}"));
        let actual: af_protocol::ProviderAccountCapabilities =
            serde_json::from_value(entry["accountCapabilities"].clone()).expect("contract caps");
        assert_eq!(actual, expected, "contract caps for {id}");
    }

    for idx in 2..=3 {
        let (st_extra, _) = http_req(
            port_2,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": format!("acc-claude-{idx}"),
                "providerKind": "claude",
                "label": format!("Claude Isolated {idx}"),
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/acc-claude-{idx}"),
                "enabled": true
            })),
        )
        .await;
        assert_eq!(st_extra, StatusCode::CREATED);
    }
    let (st_list3, list3) = http_req(port_2, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list3, StatusCode::OK);
    let accts3 = list3["accounts"].as_array().expect("accounts");
    let claude_count = accts3
        .iter()
        .filter(|a| a["account"]["providerKind"] == "claude")
        .count();
    assert!(claude_count >= 3, "no 2-account ceiling: {claude_count}");
    let by_provider = list3["accountCapabilitiesByProvider"]
        .as_object()
        .expect("accountCapabilitiesByProvider");
    let list_claude_caps: af_protocol::ProviderAccountCapabilities =
        serde_json::from_value(by_provider["claude"].clone()).expect("list claude caps");
    assert_eq!(list_claude_caps, claude_caps);
    let list_agy_caps: af_protocol::ProviderAccountCapabilities =
        serde_json::from_value(by_provider["agy"].clone()).expect("list agy caps");
    assert_eq!(list_agy_caps, agy_caps);
    for row in accts3 {
        let kind = row["account"]["providerKind"].as_str().expect("kind");
        let row_caps: af_protocol::ProviderAccountCapabilities =
            serde_json::from_value(row["accountCapabilities"].clone()).expect("row caps");
        assert_eq!(
            row_caps,
            af_desk_server::providers::account_capabilities_for_provider_id(kind)
        );
        if kind == "ollama" {
            assert_eq!(row_caps, ollama_caps);
        }
    }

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
