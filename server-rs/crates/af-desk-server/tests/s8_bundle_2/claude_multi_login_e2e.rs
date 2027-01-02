#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::providers::claude::ClaudeAdapter;
use af_desk_server::providers::claude_auth::{
    CLAUDE_OFFICIAL_LOGIN_COMMAND, ClaudeAuthFailureClass, ClaudeIsolationStatus,
    ClaudeLogoutError, ClaudeStaleErrorDisposition, ClaudeVerificationState,
    build_claude_login_command_payload, claude_auth_telemetry_snapshot,
    current_claude_auth_generation, get_claude_account_auth_record, logout_claude_isolated_account,
    preflight_claude_subscription_turn, probe_claude_subscription_account,
    record_claude_turn_auth_failure, shell_single_quote,
};
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, TurnInstructions, TurnRequest,
};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_desk_server::setup_status::SetupProbeEnv;
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "claude-multi-login-e2e-token-0123456789abcdef";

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

fn unique_root(tag: &str) -> TempDirGuard {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("af-claude-ml-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir root");
    TempDirGuard(dir)
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create bin parent");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[path = "../support/server_bin.rs"]
mod server_bin;

fn resolve_server_binary() -> PathBuf {
    server_bin::resolve_server_binary()
}

fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    bin_dir: &Path,
    fake_home: &Path,
    extra_env: &[(&str, &str)],
) -> (u16, ChildGuard) {
    let server_bin = resolve_server_binary();
    let lock_home = root.join("lock");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(server_bin);
    cmd.args([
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
    .env_remove("ANTHROPIC_AUTH_TOKEN")
    .env_remove("ANTHROPIC_BASE_URL")
    .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
    .env_remove("CLAUDE_CODE_USE_BEDROCK")
    .env_remove("CLAUDE_CODE_USE_VERTEX")
    .env_remove("CLAUDE_CODE_USE_FOUNDRY")
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().expect("spawn af-desk-server");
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

async fn wait_for_session_turn_done(port: u16, session_id: &str, expected_turns: usize) -> Value {
    for _ in 0..160 {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        if let Some(turns) = snap["turns"].as_array()
            && turns.len() >= expected_turns
            && let Some(last) = turns.last()
            && matches!(
                last["status"].as_str(),
                Some("completed" | "failed" | "cancelled")
            )
        {
            return snap;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("session {session_id} turn #{expected_turns} did not finish in time");
}

fn synthetic_claude_multi_login_script(status_counter: &Path, turn_counter: &Path) -> String {
    format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
CFG="${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}"
if [ "${{1:-}}" = "--version" ]; then
  echo "2.1.353 (Claude Code)"
  exit 0
fi
if [ "${{1:-}}" = "auth" ] && [ "${{2:-}}" = "status" ]; then
  echo "$CFG" >> "{status_counter}"
  if [ -f "$CFG/sleep_ms" ]; then
    /bin/sleep 0.2
  fi
  if [ -f "$CFG/status_mode" ]; then
    MODE=""
    IFS= read -r MODE < "$CFG/status_mode" || true
    case "$MODE" in
      shared_keychain)
        echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"shared@example.test","orgId":"org-shared","configDirectory":"'"$CFG"'"}}'
        exit 0
        ;;
      wrong_dir)
        echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"wrong@example.test","orgId":"org-a","configDirectory":"/nonexistent/host/claude"}}'
        exit 0
        ;;
      api_key_fallback)
        echo '{{"loggedIn":true,"authMethod":"api_key","apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
        exit 0
        ;;
      console_fallback)
        echo '{{"loggedIn":true,"authMethod":"console","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
        exit 0
        ;;
      empty_exit_1)
        exit 1
        ;;
      offline)
        echo "Error: ECONNREFUSED network offline" >&2
        exit 1
        ;;
      keychain_locked)
        echo "Error: OS keychain locked (User interaction is not allowed)" >&2
        exit 1
        ;;
    esac
  fi
  if [ -f "$CFG/state.json" ]; then
    /bin/cat "$CFG/state.json"
    exit 0
  fi
  if [ -f "$HOME/shared_keychain_flag" ]; then
    echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"shared-host@example.test","orgId":"org-shared","configDirectory":"'"$CFG"'"}}'
    exit 0
  fi
  echo '{{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
  exit 0
fi
if [ "${{1:-}}" = "auth" ] && [ "${{2:-}}" = "logout" ]; then
  /bin/rm -f "$CFG/state.json"
  echo "Logged out"
  exit 0
fi
printf '%s\n' "$@" > "$CFG/turn_argv"
echo "$CFG|KEY=${{ANTHROPIC_API_KEY:-UNSET}}|BEDROCK=${{CLAUDE_CODE_USE_BEDROCK:-UNSET}}|OAUTH=${{CLAUDE_CODE_OAUTH_TOKEN:-UNSET}}" >> "{turn_counter}"
if [ -f "$CFG/turn_delay" ]; then
  /bin/sleep 0.25
fi
TAG="unknown"
if [ -f "$CFG/account_tag" ]; then
  IFS= read -r TAG < "$CFG/account_tag" || true
fi
printf '{{"type":"result","subtype":"success","is_error":false,"result":"reply-from-%s","session_id":"sess-%s"}}\n' "$TAG" "$TAG"
exit 0
"#,
        status_counter = status_counter.display(),
        turn_counter = turn_counter.display(),
    )
}

#[tokio::test]
async fn claude_unified_official_login_command_and_spaced_paths() {
    let root = unique_root("login-cmd");
    let data_dir = root.0.join("data dir with spaces");
    let bin_dir = root.0.join("bin");
    let fake_home = root.0.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");

    let status_counter = root.0.join("status.log");
    let turn_counter = root.0.join("turns.log");
    write_executable(
        &bin_dir.join("claude"),
        &synthetic_claude_multi_login_script(&status_counter, &turn_counter),
    );

    let (port, mut server) = spawn_isolated_server(&root.0, &data_dir, &bin_dir, &fake_home, &[]);

    let (st_snap, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap, StatusCode::OK);
    let claude_desc = snap["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .find(|p| p["id"] == "claude")
        .expect("claude desc");
    assert_eq!(claude_desc["loginCommand"], CLAUDE_OFFICIAL_LOGIN_COMMAND);

    let (st_setup, setup_login) = http_req(
        port,
        Method::POST,
        "/api/setup/login/claude",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_setup, StatusCode::OK);
    assert_eq!(setup_login["command"], CLAUDE_OFFICIAL_LOGIN_COMMAND);
    assert_eq!(setup_login["args"], json!(["auth", "login"]));

    let (st_acc, created) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "claude-spaced-1",
            "providerKind": "claude",
            "label": "Account 1",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/claude spaced dir",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(st_acc, StatusCode::CREATED, "create failed: {created}");

    let (st_cmd, login_cmd) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/claude-spaced-1/login-command",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_cmd, StatusCode::OK);
    assert_eq!(login_cmd["command"], CLAUDE_OFFICIAL_LOGIN_COMMAND);
    assert_eq!(login_cmd["argv"], json!(["claude", "auth", "login"]));
    let expected_dir = data_dir.join("profiles/claude spaced dir");
    let expected_dir_str = expected_dir.display().to_string();
    assert_eq!(login_cmd["env"]["CLAUDE_CONFIG_DIR"], expected_dir_str);
    let shell_cmd = login_cmd["shellCommand"].as_str().expect("shellCommand");
    assert!(shell_cmd.contains("-u ANTHROPIC_API_KEY"));
    assert!(shell_cmd.contains(&format!(
        "CLAUDE_CONFIG_DIR={} claude auth login",
        shell_single_quote(&expected_dir_str)
    )));
    assert!(
        login_cmd["envRemove"]
            .as_array()
            .expect("envRemove")
            .iter()
            .any(|v| v == "ANTHROPIC_API_KEY")
    );

    let quoted_payload = build_claude_login_command_payload(
        "quote-check",
        Some(&data_dir.join("profiles/owner's claude dir")),
        &fake_home,
    )
    .expect("quoted payload");
    assert_eq!(quoted_payload["command"], CLAUDE_OFFICIAL_LOGIN_COMMAND);
    assert!(
        quoted_payload["shellCommand"]
            .as_str()
            .expect("shellCommand")
            .contains("'\\''")
    );

    server.shutdown();
}

#[tokio::test]
async fn claude_multi_account_a_b_restart_concurrent_and_individual_logout() {
    let root = unique_root("lifecycle");
    let data_dir = root.0.join("data");
    let bin_dir = root.0.join("bin");
    let fake_home = root.0.join("home");
    let proj_a = root.0.join("proj-a");
    let proj_b = root.0.join("proj-b");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&proj_a).expect("mkdir proj a");
    fs::create_dir_all(&proj_b).expect("mkdir proj b");

    let status_counter = root.0.join("status.log");
    let turn_counter = root.0.join("turns.log");
    write_executable(
        &bin_dir.join("claude"),
        &synthetic_claude_multi_login_script(&status_counter, &turn_counter),
    );

    let (port, mut server) = spawn_isolated_server(
        &root.0,
        &data_dir,
        &bin_dir,
        &fake_home,
        &[
            ("ANTHROPIC_API_KEY", "shell-canary-billing-key"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "shell-canary-oauth"),
        ],
    );

    for (id, label, dir_rel) in [
        ("acc-a", "Account 1", "profiles/acc-a"),
        ("acc-b", "Account 2", "profiles/acc-b"),
    ] {
        let (st, _) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "claude",
                "label": label,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": dir_rel,
                "enabled": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
    }

    let dir_a = data_dir.join("profiles/acc-a");
    let dir_b = data_dir.join("profiles/acc-b");
    fs::write(
        dir_a.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "subscriptionType": "pro",
            "accountUuid": "uuid-a",
            "email": "alpha@example.test",
            "orgId": "org-alpha",
            "configDirectory": dir_a.display().to_string(),
            "loginExpiresAt": "2099-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .expect("write state a");
    fs::write(dir_a.join("account_tag"), "acctA").expect("tag a");

    fs::write(
        dir_b.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "subscriptionType": "max",
            "accountUuid": "uuid-b",
            "email": "beta@example.test",
            "orgId": "org-beta",
            "configDirectory": dir_b.display().to_string(),
            "loginExpiresAt": "2099-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .expect("write state b");
    fs::write(dir_b.join("account_tag"), "acctB").expect("tag b");

    let (st_pa, probe_a) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-a/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_pa, StatusCode::OK);
    assert_eq!(probe_a["ok"], true);
    assert_eq!(probe_a["status"]["authState"], "ready");

    let (st_pb, probe_b) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-b/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_pb, StatusCode::OK);
    assert_eq!(probe_b["ok"], true);
    assert_eq!(probe_b["status"]["authState"], "ready");

    let rec_a = get_claude_account_auth_record(&data_dir, "acc-a").expect("rec a");
    let rec_b = get_claude_account_auth_record(&data_dir, "acc-b").expect("rec b");
    assert_eq!(rec_a.verification_state, ClaudeVerificationState::Verified);
    assert_eq!(
        rec_a.isolation_status,
        ClaudeIsolationStatus::IsolatedVerified
    );
    assert_eq!(rec_b.verification_state, ClaudeVerificationState::Verified);
    assert_eq!(
        rec_b.isolation_status,
        ClaudeIsolationStatus::IsolatedVerified
    );
    assert_ne!(rec_a.identity_subject_hash, rec_b.identity_subject_hash);
    assert_eq!(rec_a.identity_org_id.as_deref(), Some("org-alpha"));
    assert_eq!(rec_b.identity_org_id.as_deref(), Some("org-beta"));

    fs::write(dir_a.join("turn_delay"), "1").expect("delay a");
    fs::write(dir_b.join("turn_delay"), "1").expect("delay b");

    let (st_sa, sess_a) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "accountId": "acc-a",
            "cwd": proj_a.display().to_string(),
            "title": "Session A"
        })),
    )
    .await;
    assert_eq!(st_sa, StatusCode::CREATED);
    let sid_a = sess_a["session"]["id"].as_str().expect("sid a").to_string();

    let (st_sb, sess_b) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "accountId": "acc-b",
            "cwd": proj_b.display().to_string(),
            "title": "Session B"
        })),
    )
    .await;
    assert_eq!(st_sb, StatusCode::CREATED);
    let sid_b = sess_b["session"]["id"].as_str().expect("sid b").to_string();

    let path_a = format!("/api/sessions/{sid_a}/messages");
    let path_b = format!("/api/sessions/{sid_b}/messages");
    let (send_a, send_b) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &path_a,
            Some(json!({ "text": "hello from A" })),
        ),
        http_req(
            port,
            Method::POST,
            &path_b,
            Some(json!({ "text": "hello from B" })),
        ),
    );
    assert_eq!(send_a.0, StatusCode::OK);
    assert_eq!(send_b.0, StatusCode::OK);

    let (done_a, done_b) = tokio::join!(
        wait_for_session_turn_done(port, &sid_a, 1),
        wait_for_session_turn_done(port, &sid_b, 1),
    );
    assert_eq!(done_a["turns"][0]["status"], "completed");
    assert_eq!(done_b["turns"][0]["status"], "completed");
    let items_a = serde_json::to_string(&done_a["items"]).expect("json a");
    let items_b = serde_json::to_string(&done_b["items"]).expect("json b");
    assert!(items_a.contains("reply-from-acctA"), "items_a={items_a}");
    assert!(!items_a.contains("reply-from-acctB"));
    assert!(items_b.contains("reply-from-acctB"), "items_b={items_b}");
    assert!(!items_b.contains("reply-from-acctA"));

    let turn_log = fs::read_to_string(&turn_counter).expect("turn log");
    assert!(turn_log.contains("KEY=UNSET|BEDROCK=UNSET|OAUTH=UNSET"));
    assert!(!turn_log.contains("shell-canary-billing-key"));
    assert!(!turn_log.contains("shell-canary-oauth"));
    let vault = fs::canonicalize(&data_dir)
        .expect("canonical data")
        .join("vault");
    for (own, other) in [(&dir_a, &dir_b), (&dir_b, &dir_a)] {
        let argv = fs::read_to_string(own.join("turn_argv")).expect("turn argv");
        let settings = argv
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|value| value.get("sandbox").is_some())
            .expect("settings json");
        let own = fs::canonicalize(own).expect("canonical own");
        let other = fs::canonicalize(other).expect("canonical other");
        let denied = &settings["permissions"]["deny"].to_string();
        for closed in [&vault, &other] {
            assert!(
                denied.contains(&format!("Read(/{}/**)", closed.display())),
                "{settings}"
            );
        }
        assert!(
            !denied.contains(&format!("Read(/{}/**)", own.display())),
            "{settings}"
        );
        let filesystem = &settings["sandbox"]["filesystem"];
        let os_denied = filesystem["denyRead"].as_array().expect("denyRead");
        for (path, closed) in [
            (vault.clone(), true),
            (other, true),
            (own.join(".credentials.json"), true),
            (own, false),
        ] {
            assert_eq!(
                os_denied.contains(&json!(path.display().to_string())),
                closed,
                "{}: {settings}",
                path.display()
            );
        }
        assert!(filesystem.get("allowRead").is_none(), "{settings}");
    }

    server.shutdown();

    let (port2, mut server2) = spawn_isolated_server(
        &root.0,
        &data_dir,
        &bin_dir,
        &fake_home,
        &[("ANTHROPIC_API_KEY", "shell-canary-after-restart")],
    );

    let (st_ra, send_ra) = http_req(
        port2,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({ "text": "after restart A" })),
    )
    .await;
    assert_eq!(st_ra, StatusCode::OK, "restart A failed: {send_ra}");
    let done_ra = wait_for_session_turn_done(port2, &sid_a, 2).await;
    assert_eq!(
        done_ra["turns"].as_array().unwrap().last().unwrap()["status"],
        "completed"
    );

    let (st_logout, logout_body) = http_req(
        port2,
        Method::POST,
        "/api/provider-accounts/acc-a/logout",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_logout, StatusCode::OK, "logout failed: {logout_body}");
    assert_eq!(logout_body["ok"], true);
    assert_eq!(logout_body["verificationState"], "needs_login");
    assert!(logout_body["authGeneration"].as_u64().unwrap_or(0) > rec_a.auth_generation);

    let rec_b_after = get_claude_account_auth_record(&data_dir, "acc-b").expect("rec b intact");
    assert_eq!(
        rec_b_after.verification_state,
        ClaudeVerificationState::Verified
    );
    assert_eq!(rec_b_after.auth_generation, rec_b.auth_generation);

    let (st_rb, send_rb) = http_req(
        port2,
        Method::POST,
        &format!("/api/sessions/{sid_b}/messages"),
        Some(json!({ "text": "after logout A, B still works" })),
    )
    .await;
    assert_eq!(st_rb, StatusCode::OK, "B after A logout failed: {send_rb}");
    let done_rb = wait_for_session_turn_done(port2, &sid_b, 2).await;
    assert_eq!(
        done_rb["turns"].as_array().unwrap().last().unwrap()["status"],
        "completed"
    );

    let (_, before_a_fail) =
        http_req(port2, Method::GET, &format!("/api/sessions/{sid_a}"), None).await;
    let turns_before_a_fail = before_a_fail["turns"].as_array().unwrap().len();
    assert_eq!(turns_before_a_fail, 2);
    let turn_log_before_a_fail = fs::read_to_string(&turn_counter)
        .expect("turn log before logout reject")
        .lines()
        .count();

    for attempt in 0..2 {
        let (st_a_after_logout, body_a_after_logout) = http_req(
            port2,
            Method::POST,
            &format!("/api/sessions/{sid_a}/messages"),
            Some(json!({ "text": "A should fail after logout" })),
        )
        .await;
        assert_eq!(
            st_a_after_logout,
            StatusCode::CONFLICT,
            "attempt {attempt}: {body_a_after_logout}"
        );
        assert_eq!(
            body_a_after_logout["error"]["code"], "account_login_required",
            "attempt {attempt}: {body_a_after_logout}"
        );
    }
    let (_, after_a_reject) =
        http_req(port2, Method::GET, &format!("/api/sessions/{sid_a}"), None).await;
    assert_eq!(
        after_a_reject["turns"].as_array().unwrap().len(),
        turns_before_a_fail,
        "rejected sends must create 0 turns"
    );
    assert_eq!(
        fs::read_to_string(&turn_counter)
            .expect("turn log after logout reject")
            .lines()
            .count(),
        turn_log_before_a_fail,
        "rejected sends must invoke 0 CLI turns"
    );

    fs::write(
        dir_a.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "subscriptionType": "pro",
            "accountUuid": "uuid-a",
            "email": "alpha@example.test",
            "orgId": "org-alpha",
            "configDirectory": dir_a.display().to_string(),
            "loginExpiresAt": "2099-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .expect("rewrite state a for reauth");
    let (st_reprobe_a, reprobe_a) = http_req(
        port2,
        Method::POST,
        "/api/provider-accounts/acc-a/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_reprobe_a, StatusCode::OK, "reprobe A: {reprobe_a}");
    assert_eq!(reprobe_a["ok"], true, "{reprobe_a}");
    assert_eq!(reprobe_a["status"]["verificationState"], "verified");
    let (_, after_reauth_a) =
        http_req(port2, Method::GET, &format!("/api/sessions/{sid_a}"), None).await;
    assert_eq!(
        after_reauth_a["turns"].as_array().unwrap().len(),
        turns_before_a_fail,
        "reauth must not auto-create or auto-send rejected turns"
    );
    assert_eq!(
        fs::read_to_string(&turn_counter)
            .expect("turn log after reauth")
            .lines()
            .count(),
        turn_log_before_a_fail,
        "reauth must trigger 0 auto-resent CLI turns"
    );

    let (st_a_reauth, send_a_reauth) = http_req(
        port2,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({ "text": "after reauth A" })),
    )
    .await;
    assert_eq!(
        st_a_reauth,
        StatusCode::OK,
        "A after reauth failed: {send_a_reauth}"
    );
    let done_a_reauth = wait_for_session_turn_done(port2, &sid_a, 3).await;
    assert_eq!(
        done_a_reauth["turns"].as_array().unwrap().last().unwrap()["status"],
        "completed"
    );
    let items_a_reauth = serde_json::to_string(&done_a_reauth["items"]).expect("json a reauth");
    assert!(
        items_a_reauth.contains("reply-from-acctA"),
        "items_a_reauth={items_a_reauth}"
    );
    assert_eq!(
        fs::read_to_string(&turn_counter)
            .expect("turn log after reauth send")
            .lines()
            .count(),
        turn_log_before_a_fail + 1,
        "reauth send must run exactly 1 CLI turn without duplicates"
    );

    server2.shutdown();
}

#[tokio::test]
async fn claude_blocks_shared_os_store_billing_collision_and_identity_org_mismatch() {
    let root = unique_root("guards");
    let data_dir = root.0.join("data");
    let bin_dir = root.0.join("bin");
    let fake_home = root.0.join("home");
    let proj = root.0.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&proj).expect("mkdir proj");

    let status_counter = root.0.join("status.log");
    let turn_counter = root.0.join("turns.log");
    write_executable(
        &bin_dir.join("claude"),
        &synthetic_claude_multi_login_script(&status_counter, &turn_counter),
    );
    let probe_env = SetupProbeEnv::for_isolated_path(
        bin_dir.clone(),
        fake_home.clone(),
        Duration::from_secs(5),
    );

    let (port, mut server) = spawn_isolated_server(&root.0, &data_dir, &bin_dir, &fake_home, &[]);
    let (st_c, _) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-guarded",
            "providerKind": "claude",
            "label": "Guarded Claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-guarded",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(st_c, StatusCode::CREATED);
    let cfg_dir = data_dir.join("profiles/acc-guarded");
    fs::write(cfg_dir.join("account_tag"), "guarded").expect("tag");

    fs::write(fake_home.join("shared_keychain_flag"), "1").expect("shared flag");
    fs::write(
        cfg_dir.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "email": "shared-host@example.test",
            "orgId": "org-shared",
            "configDirectory": cfg_dir.display().to_string()
        })
        .to_string(),
    )
    .expect("state");

    let (st_p_shared, body_shared) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_p_shared, StatusCode::OK);
    assert_eq!(body_shared["ok"], false);
    let rec_shared = get_claude_account_auth_record(&data_dir, "acc-guarded").expect("rec");
    assert_eq!(
        rec_shared.isolation_status,
        ClaudeIsolationStatus::Unsupported
    );
    assert_eq!(
        rec_shared.verification_state,
        ClaudeVerificationState::Unsupported
    );

    let (st_logout_blocked, logout_blocked_body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/logout",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_logout_blocked, StatusCode::CONFLICT);
    assert_eq!(
        logout_blocked_body["error"]["code"],
        "account_logout_unsupported"
    );
    let acc_val = json!({
        "id": "acc-guarded",
        "providerKind": "claude",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/acc-guarded",
        "enabled": true
    });
    let logout_blocked = logout_claude_isolated_account(&acc_val, &data_dir, &probe_env)
        .await
        .expect_err("shared store must refuse isolated logout");
    assert!(matches!(logout_blocked, ClaudeLogoutError::Unsupported(_)));

    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "accountId": "acc-guarded",
            "cwd": proj.display().to_string(),
            "title": "Guarded Session"
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = sess["session"]["id"].as_str().expect("sid").to_string();

    let (st_m1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "must not send on shared store" })),
    )
    .await;
    assert_eq!(st_m1, StatusCode::OK);
    let done_shared = wait_for_session_turn_done(port, &sid, 1).await;
    assert_eq!(done_shared["turns"][0]["status"], "failed");
    assert_eq!(
        done_shared["turns"][0]["error"]["code"],
        "account_multi_login_unsupported"
    );
    assert!(
        !turn_counter.exists(),
        "0 model turns must run on shared store"
    );

    fs::remove_file(fake_home.join("shared_keychain_flag")).expect("rm shared");
    fs::write(
        cfg_dir.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "accountUuid": "uuid-real-owner",
            "email": "real-owner@example.test",
            "orgId": "org-primary",
            "configDirectory": cfg_dir.display().to_string(),
            "loginExpiresAt": "2099-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .expect("real state");
    let (st_p_ok, body_ok) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_p_ok, StatusCode::OK);
    assert_eq!(body_ok["ok"], true);

    let state_path = cfg_dir.join("state.json");
    let signed_in = fs::read(&state_path).unwrap();
    fs::write(
        &state_path,
        json!({
            "loggedIn": false,
            "authMethod": "none",
            "email": "real-owner@example.test",
            "configDirectory": cfg_dir.display().to_string()
        })
        .to_string(),
    )
    .unwrap();
    let (_, signed_out) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/probe?refresh=manual",
        None,
    )
    .await;
    assert_eq!(
        signed_out["status"]["verificationState"], "needs_login",
        "{signed_out}"
    );
    assert_eq!(
        signed_out["status"]["failureClass"], "cli_auth_expired",
        "{signed_out}"
    );
    fs::write(state_path, signed_in).unwrap();
    let (_, recovered) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/probe?refresh=manual",
        None,
    )
    .await;
    assert_eq!(recovered["ok"], true, "{recovered}");

    fs::write(cfg_dir.join("status_mode"), "api_key_fallback").expect("api_key fallback");
    let (st_m2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "must block api key billing fallback" })),
    )
    .await;
    assert_eq!(st_m2, StatusCode::OK);
    let done_api = wait_for_session_turn_done(port, &sid, 2).await;
    let last_api = done_api["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(last_api["status"], "failed");
    assert_eq!(last_api["error"]["code"], "account_identity_unverified");
    assert!(
        !turn_counter.exists(),
        "0 model turns must run on api_key billing collision"
    );

    fs::remove_file(cfg_dir.join("status_mode")).expect("rm status_mode");
    fs::write(
        cfg_dir.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "accountUuid": "uuid-real-owner",
            "email": "real-owner@example.test",
            "orgId": "org-different",
            "configDirectory": cfg_dir.display().to_string(),
            "loginExpiresAt": "2099-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .expect("org mismatch state");
    let (st_m3, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "must block org mismatch" })),
    )
    .await;
    assert_eq!(st_m3, StatusCode::OK);
    let done_org = wait_for_session_turn_done(port, &sid, 3).await;
    let last_org = done_org["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(last_org["status"], "failed");
    assert_eq!(last_org["error"]["code"], "account_identity_unverified");
    let err_msg = last_org["error"]["message"].as_str().unwrap_or("");
    assert!(!err_msg.contains("real-owner@example.test"));
    assert!(
        !turn_counter.exists(),
        "0 model turns must run on org mismatch"
    );

    let (st_rebind, _) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/login-command",
        Some(json!({ "rebind": true })),
    )
    .await;
    assert_eq!(st_rebind, StatusCode::OK);
    let (st_p_rebound, body_rebound) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-guarded/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_p_rebound, StatusCode::OK);
    assert_eq!(body_rebound["ok"], true);
    let rec_rebound = get_claude_account_auth_record(&data_dir, "acc-guarded").expect("rebound");
    assert_eq!(
        rec_rebound.identity_org_id.as_deref(),
        Some("org-different")
    );

    fs::create_dir_all(proj.join(".claude")).expect("mkdir proj .claude");
    fs::write(
        proj.join(".claude/settings.json"),
        r#"{"env":{"ANTHROPIC_API_KEY":"project-injected-key"}}"#,
    )
    .expect("proj settings");
    let mut env_proj_map = BTreeMap::new();
    env_proj_map.insert(
        "CLAUDE_CONFIG_DIR".to_string(),
        cfg_dir.display().to_string(),
    );
    let rt_proj_env = AccountRuntimeEnv {
        env: env_proj_map,
        env_remove: Vec::new(),
    };
    let perm_proj = ResolvedPermission::from_parts(
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
        false,
    );
    let instructions_proj = TurnInstructions::empty();
    let proj_launch_err = ClaudeAdapter
        .try_launch(&TurnRequest {
            prompt: "test project settings billing guard",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions_proj,
            handoff_context: None,
            permission: perm_proj,
            isolation: IsolationScope::Session,
            account_env: &rt_proj_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&proj),
        })
        .expect_err("project .claude/settings.json ANTHROPIC_API_KEY must fail closed");
    assert_eq!(proj_launch_err.code(), "account_identity_unverified");
    fs::remove_file(proj.join(".claude/settings.json")).expect("rm proj settings");

    fs::write(
        cfg_dir.join("settings.json"),
        r#"{"apiKeyHelper":"/usr/local/bin/helper"}"#,
    )
    .expect("settings helper");
    let mut env_map = BTreeMap::new();
    env_map.insert(
        "CLAUDE_CONFIG_DIR".to_string(),
        cfg_dir.display().to_string(),
    );
    let rt_env = AccountRuntimeEnv {
        env: env_map,
        env_remove: Vec::new(),
    };
    let perm = ResolvedPermission::from_parts(
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
        false,
    );
    let instructions = TurnInstructions::empty();
    let launch_err = ClaudeAdapter
        .try_launch(&TurnRequest {
            prompt: "test billing settings guard",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &rt_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&proj),
        })
        .expect_err("apiKeyHelper in CLAUDE_CONFIG_DIR settings must fail closed");
    assert_eq!(launch_err.code(), "account_identity_unverified");

    server.shutdown();
}

#[tokio::test]
async fn claude_coalesces_concurrent_probes_preserves_auto_refresh_and_ignores_stale_errors() {
    let root = unique_root("coalesce-refresh");
    let data_dir = root.0.join("data");
    let bin_dir = root.0.join("bin");
    let fake_home = root.0.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");

    let status_counter = root.0.join("status.log");
    let turn_counter = root.0.join("turns.log");
    write_executable(
        &bin_dir.join("claude"),
        &synthetic_claude_multi_login_script(&status_counter, &turn_counter),
    );
    let probe_env = SetupProbeEnv::for_isolated_path(
        bin_dir.clone(),
        fake_home.clone(),
        Duration::from_secs(5),
    );

    let cfg_dir = data_dir.join("profiles/acc-coal");
    fs::create_dir_all(&cfg_dir).expect("mkdir cfg");
    let soon = (chrono::Utc::now() + chrono::Duration::hours(12)).to_rfc3339();
    fs::write(
        cfg_dir.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "accountUuid": "uuid-coal",
            "email": "coal@example.test",
            "orgId": "org-coal",
            "configDirectory": cfg_dir.display().to_string(),
            "loginExpiresAt": soon
        })
        .to_string(),
    )
    .expect("state");
    fs::write(cfg_dir.join("sleep_ms"), "200").expect("sleep");

    let acc = json!({
        "id": "acc-coal",
        "providerKind": "claude",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/acc-coal",
        "enabled": true
    });

    let before_tel = claude_auth_telemetry_snapshot();
    let (r1, r2, r3, r4) = tokio::join!(
        probe_claude_subscription_account(&acc, &data_dir, &probe_env),
        probe_claude_subscription_account(&acc, &data_dir, &probe_env),
        probe_claude_subscription_account(&acc, &data_dir, &probe_env),
        probe_claude_subscription_account(&acc, &data_dir, &probe_env),
    );
    for r in [&r1, &r2, &r3, &r4] {
        assert_eq!(
            r.record.verification_state,
            ClaudeVerificationState::Verified
        );
        assert_eq!(r.legacy_auth_state(), "expiring");
        assert!(r.record.expiring_soon);
    }
    let after_tel = claude_auth_telemetry_snapshot();
    assert_eq!(after_tel.auto_send_count, 0);
    assert!(
        after_tel.status_coalesced_count > before_tel.status_coalesced_count,
        "concurrent probes must coalesce"
    );
    let target_hits = fs::read_to_string(&status_counter)
        .expect("status log")
        .lines()
        .filter(|line| *line == cfg_dir.display().to_string())
        .count();
    assert_eq!(
        target_hits, 1,
        "expected 1 coalesced status check for acc-coal"
    );

    fs::remove_file(cfg_dir.join("sleep_ms")).expect("rm sleep");
    fs::write(cfg_dir.join("status_mode"), "empty_exit_1").expect("empty exit 1");
    let empty_res = probe_claude_subscription_account(&acc, &data_dir, &probe_env).await;
    assert_eq!(
        empty_res.record.verification_state,
        ClaudeVerificationState::Unverified
    );
    assert_eq!(
        empty_res.record.failure_class,
        Some(ClaudeAuthFailureClass::UnknownTransient)
    );
    assert_ne!(empty_res.legacy_auth_state(), "needs_login");
    assert!(empty_res.record.identity_subject_hash.is_some());

    fs::write(cfg_dir.join("status_mode"), "offline").expect("offline");
    let offline_res = probe_claude_subscription_account(&acc, &data_dir, &probe_env).await;
    assert_eq!(
        offline_res.record.failure_class,
        Some(ClaudeAuthFailureClass::NetworkError)
    );
    assert!(offline_res.record.identity_subject_hash.is_some());

    fs::write(cfg_dir.join("status_mode"), "keychain_locked").expect("keychain");
    let kc_res = probe_claude_subscription_account(&acc, &data_dir, &probe_env).await;
    assert_eq!(
        kc_res.record.failure_class,
        Some(ClaudeAuthFailureClass::OsKeychainLocked)
    );
    assert!(kc_res.record.identity_subject_hash.is_some());

    fs::remove_file(cfg_dir.join("status_mode")).expect("rm status_mode");
    fs::write(
        cfg_dir.join("state.json"),
        json!({
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "accountUuid": "uuid-coal",
            "email": "coal@example.test",
            "orgId": "org-coal",
            "configDirectory": cfg_dir.display().to_string(),
            "loginExpiresAt": "2099-06-01T00:00:00Z"
        })
        .to_string(),
    )
    .expect("refreshed state");

    let wake_res = preflight_claude_subscription_turn(&acc, &data_dir, &probe_env)
        .await
        .expect("wake recovery with CLI auto-refreshed token must succeed");
    assert_eq!(
        wake_res.verification_state,
        ClaudeVerificationState::Verified
    );
    let current_gen = current_claude_auth_generation(&data_dir, "acc-coal");
    assert_eq!(wake_res.auth_generation, current_gen);
    assert!(current_gen >= 2);

    let stale = record_claude_turn_auth_failure(
        &data_dir,
        "acc-coal",
        current_gen - 1,
        ClaudeAuthFailureClass::CliAuthExpired,
    );
    assert_eq!(stale, ClaudeStaleErrorDisposition::IgnoredStaleGeneration);
    let still_verified = get_claude_account_auth_record(&data_dir, "acc-coal").expect("rec");
    assert_eq!(
        still_verified.verification_state,
        ClaudeVerificationState::Verified
    );
    assert_eq!(still_verified.auth_generation, current_gen);
}

#[tokio::test]
async fn claude_live_preflight_blocks_never_probed_and_host_default_on_billing_collision() {
    let root = unique_root("live-preflight");
    let data_dir = root.0.join("data");
    let bin_dir = root.0.join("bin");
    let fake_home = root.0.join("home");
    let proj = root.0.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&proj).expect("mkdir proj");

    let status_counter = root.0.join("status.log");
    let turn_counter = root.0.join("turns.log");
    write_executable(
        &bin_dir.join("claude"),
        &synthetic_claude_multi_login_script(&status_counter, &turn_counter),
    );

    let (port, mut server) = spawn_isolated_server(
        &root.0,
        &data_dir,
        &bin_dir,
        &fake_home,
        &[("AFDESK_CLAUDE_LIVE_PREFLIGHT", "1")],
    );

    let (st_c, _) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-unprobed",
            "providerKind": "claude",
            "label": "Never Probed",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-unprobed",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(st_c, StatusCode::CREATED);
    let cfg_dir = data_dir.join("profiles/acc-unprobed");
    fs::write(cfg_dir.join("status_mode"), "api_key_fallback").expect("api_key fallback");

    let (st_s1, sess1) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "accountId": "acc-unprobed",
            "cwd": proj.display().to_string(),
            "title": "Unprobed Account Session"
        })),
    )
    .await;
    assert_eq!(st_s1, StatusCode::CREATED);
    let sid1 = sess1["session"]["id"].as_str().expect("sid1").to_string();
    let (st_m1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid1}/messages"),
        Some(json!({ "text": "must fail preflight even without prior probe" })),
    )
    .await;
    assert_eq!(st_m1, StatusCode::OK);
    let done1 = wait_for_session_turn_done(port, &sid1, 1).await;
    assert_eq!(done1["turns"][0]["status"], "failed");
    assert_eq!(
        done1["turns"][0]["error"]["code"],
        "account_identity_unverified"
    );

    let host_claude_dir = fake_home.join(".claude");
    fs::create_dir_all(&host_claude_dir).expect("mkdir host .claude");
    fs::write(host_claude_dir.join("status_mode"), "console_fallback").expect("console fallback");
    let (st_s2, sess2) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": proj.display().to_string(),
            "title": "Host Default Session"
        })),
    )
    .await;
    assert_eq!(st_s2, StatusCode::CREATED);
    let sid2 = sess2["session"]["id"].as_str().expect("sid2").to_string();
    let (st_m2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid2}/messages"),
        Some(json!({ "text": "must fail host default on console billing fallback" })),
    )
    .await;
    assert_eq!(st_m2, StatusCode::OK);
    let done2 = wait_for_session_turn_done(port, &sid2, 1).await;
    assert_eq!(done2["turns"][0]["status"], "failed");
    assert_eq!(
        done2["turns"][0]["error"]["code"],
        "account_identity_unverified"
    );
    assert!(
        !turn_counter.exists(),
        "0 model turns must run for never-probed or host-default billing collisions"
    );

    server.shutdown();
}
