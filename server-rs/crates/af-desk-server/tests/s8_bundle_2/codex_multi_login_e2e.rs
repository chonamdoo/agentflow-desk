#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::Duration;

use af_desk_server::providers::codex_auth::{
    CodexAccountCoordinator, CodexAccountIdentity, CodexAuthFailureClass, CodexBoundIdentity,
    CodexCredentialsStoreMode, CodexIsolationStatus, CodexProbeRequest, CodexReauthRecoveryOutcome,
    CodexRuntimeAuthDecision, classify_codex_runtime_auth_error,
};
use af_desk_server::setup_status::SetupProbeEnv;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "codex-multi-login-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(20);

struct ServerHandle {
    child: Option<Child>,
    port: u16,
}

impl ServerHandle {
    fn shutdown(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WorkspaceGuard(PathBuf);

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_exec(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir bin");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

async fn spawn_server(root: &Path, extra_env: &[(&str, &str)]) -> ServerHandle {
    for d in ["bin", "home", "lock", "data", "proj-a", "proj-b"] {
        fs::create_dir_all(root.join(d)).expect("mkdir");
    }
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");
    let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env(
        "AFDESK_MIGRATIONS_DIR",
        af_desk_db::test_support::migrations_dir(),
    )
    .env("AFDESK_TEST", "1")
    .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
    .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
    .env("HOME", root.join("home"))
    .env(
        "PATH",
        format!("{}:/usr/bin:/bin", root.join("bin").display()),
    )
    .env_remove("CODEX_HOME")
    .env_remove("CLAUDE_CONFIG_DIR")
    .env_remove("AGY_HOME")
    .env_remove("OPENAI_API_KEY")
    .env_remove("CODEX_API_KEY")
    .env_remove("ANTHROPIC_API_KEY");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .args(["--host", "127.0.0.1", "--port", "0"])
        .args(["--token-file", token_path.to_str().unwrap()])
        .args(["--lock-home", root.join("lock").to_str().unwrap()])
        .args(["--data-dir", root.join("data").to_str().unwrap()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn server");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    assert!(reader.read_line(&mut line).expect("ready line") > 0);
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let port = ready["port"].as_u64().expect("port") as u16;
    std::thread::spawn(move || {
        let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
    });
    let handle = ServerHandle {
        child: Some(child),
        port,
    };
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        if try_api(handle.port, Method::GET, "/api/health", None)
            .await
            .is_some_and(|(s, _)| s == StatusCode::OK)
        {
            return handle;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    panic!("server did not become healthy");
}

async fn try_api(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Option<(StatusCode, Value)> {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).unwrap())
        .unwrap_or_default();
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        req = req.header("content-type", "application/json");
    }
    let resp = tx
        .send_request(req.body(Full::new(Bytes::from(bytes))).unwrap())
        .await
        .ok()?;
    let st = resp.status();
    let raw = resp.into_body().collect().await.ok()?.to_bytes();
    Some((st, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
}

async fn api(port: u16, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    try_api(port, method, path, body).await.expect("http")
}

async fn wait_session_idle_after(port: u16, sid: &str, min_turns: usize) -> Value {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, data) = api(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
            if st == StatusCode::OK {
                let status = data["session"]["status"].as_str().unwrap_or("");
                let turns = data["turns"].as_array().map_or(0, Vec::len);
                if turns >= min_turns && status != "running" {
                    return data;
                }
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("session did not finish in time")
}

fn write_stateful_fake_codex(
    bin_path: &Path,
    status_log: &Path,
    exec_log: &Path,
    logout_log: &Path,
) {
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
HOME_DIR="${{CODEX_HOME:-$HOME/.codex}}"
case "${{1:-}}" in
  --version)
    echo "codex-cli 0.179.0"
    exit 0
    ;;
  login)
    if [ "${{2:-}}" = "status" ]; then
      printf '%s\n' "$HOME_DIR" >> "{status_log}"
      case "$HOME_DIR" in
        */.codex-isolation-canary-*)
          if [ -f "{status_log}.locked" ]; then
            echo "macOS keychain is locked (errSecInteractionNotAllowed)" >&2
            exit 1
          fi ;;
      esac
      if [ -f "$HOME_DIR/mode_keychain_locked" ]; then
        echo "macOS keychain is locked (errSecInteractionNotAllowed)" >&2
        exit 1
      fi
      if [ -f "$HOME_DIR/mode_network_error" ]; then
        echo "connection reset by peer while checking auth" >&2
        exit 1
      fi
      if [ -f "$HOME_DIR/authenticated" ]; then
        echo "Logged in using ChatGPT"
        exit 0
      fi
      echo "Not logged in"
      exit 1
    fi
    exit 1
    ;;
  logout)
    printf '%s\n' "$HOME_DIR" >> "{logout_log}"
    /bin/rm -f "$HOME_DIR/authenticated" "$HOME_DIR/identity.env"
    echo "Logged out"
    exit 0
    ;;
  app-server)
    while IFS= read -r line; do
      case "$line" in
        *'"method":"initialize"'*)
          printf '{{"jsonrpc":"2.0","id":1,"result":{{"codexHome":"%s"}}}}\n' "$HOME_DIR"
          ;;
        *'"method":"initialized"'*)
          ;;
        *'"method":"config/read"'*)
          STORE="file"
          if [ -f "$HOME_DIR/store_mode" ]; then
            STORE=$(/bin/cat "$HOME_DIR/store_mode")
          fi
          printf '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"%s"}}}}}}\n' "$STORE"
          ;;
        *'"method":"account/read"'*)
          RID="3"
          case "$line" in
            *'"id":42'*) RID="42" ;;
          esac
          if [ -f "$HOME_DIR/authenticated" ] && [ -f "$HOME_DIR/identity.env" ]; then
            . "$HOME_DIR/identity.env"
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"userId":"%s","workspaceRouting":{{"chatgptAccountId":"%s"}},"account":{{"type":"chatgpt","email":"%s","planType":"%s","workspaceName":"%s"}}}}}}\n' "$RID" "$UID_VAL" "$ORG_VAL" "$EMAIL_VAL" "$PLAN_VAL" "$WS_VAL"
          else
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"account":null}}}}\n' "$RID"
          fi
          if [ "$RID" = "3" ]; then
            break
          fi
          ;;
        *'"method":"account/rateLimits/read"'*)
          if [ -f "$HOME_DIR/quota_hold_gate" ]; then
            printf 'started\n' > "$HOME_DIR/quota_started"
            i=0
            while [ -f "$HOME_DIR/quota_hold_gate" ] && [ "$i" -lt 400 ]; do
              /bin/sleep 0.02
              i=$((i + 1))
            done
          fi
          USED="0"
          if [ -f "$HOME_DIR/identity.env" ]; then
            . "$HOME_DIR/identity.env"
            USED="$USED_PCT"
          fi
          printf '{{"jsonrpc":"2.0","id":43,"result":{{"ordinaryUsageAllowed":true,"rateLimits":{{"limitId":"codex","primary":{{"usedPercent":%s,"windowDurationMins":300,"resetsAt":4102444800}}}}}}}}\n' "$USED"
          break
          ;;
      esac
    done
    exit 0
    ;;
  exec|--search)
    if [ -f "$HOME_DIR/mode_auth_expired_turn" ]; then
      printf '%s|auth_expired_turn\n' "$HOME_DIR" >> "{exec_log}"
      echo "invalid_grant: token_revoked, please re-authenticate" >&2
      exit 1
    fi
    if [ -f "$HOME_DIR/mode_late_stale_auth_turn" ]; then
      printf 'running\n' > "$HOME_DIR/turn_started"
      i=0
      while [ -f "$HOME_DIR/hold_gate" ] && [ "$i" -lt 400 ]; do
        /bin/sleep 0.02
        i=$((i + 1))
      done
      printf '%s|stale_auth_turn\n' "$HOME_DIR" >> "{exec_log}"
      echo "Not logged in" >&2
      exit 1
    fi
    if [ -f "$HOME_DIR/hold_gate" ]; then
      printf 'running\n' > "$HOME_DIR/turn_started"
      i=0
      while [ -f "$HOME_DIR/hold_gate" ] && [ "$i" -lt 400 ]; do
        /bin/sleep 0.02
        i=$((i + 1))
      done
    fi
    API_STATE="absent"
    if [ -n "${{OPENAI_API_KEY:-}}" ] || [ -n "${{CODEX_API_KEY:-}}" ]; then
      API_STATE="leaked"
    fi
    ACCT_TAG="unknown"
    if [ -f "$HOME_DIR/identity.env" ]; then
      . "$HOME_DIR/identity.env"
      ACCT_TAG="$UID_VAL"
    fi
    PROMPT=""
    for arg in "$@"; do
      PROMPT="$arg"
    done
    TAG="other"
    case "$PROMPT" in
      *TASK_FOR_ALPHA*) TAG="TASK_FOR_ALPHA" ;;
      *TASK_FOR_BETA*) TAG="TASK_FOR_BETA" ;;
      *POST_RESTART_BETA*) TAG="POST_RESTART_BETA" ;;
      *LONG_TASK_B*) TAG="LONG_TASK_B" ;;
    esac
    printf '%s\n' "$@" > "$HOME_DIR/turn_argv"
    printf '%s|api=%s|acct=%s|tag=%s\n' "$HOME_DIR" "$API_STATE" "$ACCT_TAG" "$TAG" >> "{exec_log}"
    printf '{{"type":"thread.started","thread_id":"th-%s"}}\n' "$ACCT_TAG"
    printf '{{"type":"item.completed","item":{{"id":"msg-1","type":"agent_message","text":"reply-from-%s-api-%s"}}}}\n' "$ACCT_TAG" "$API_STATE"
    printf '{{"type":"turn.completed","usage":{{"input_tokens":100,"cached_input_tokens":20,"output_tokens":30}}}}\n'
    exit 0
    ;;
esac
exit 1
"#,
        status_log = status_log.display(),
        logout_log = logout_log.display(),
        exec_log = exec_log.display(),
    );
    write_exec(bin_path, &script);
}

fn seed_profile_login(
    profile_dir: &Path,
    uid: &str,
    email: &str,
    org: &str,
    ws: &str,
    plan: &str,
    used_pct: u32,
) {
    fs::create_dir_all(profile_dir).expect("mkdir profile");
    fs::write(profile_dir.join("authenticated"), "1").expect("auth marker");
    fs::write(
        profile_dir.join("identity.env"),
        format!(
            "UID_VAL='{uid}'\nEMAIL_VAL='{email}'\nORG_VAL='{org}'\nWS_VAL='{ws}'\nPLAN_VAL='{plan}'\nUSED_PCT='{used_pct}'\n"
        ),
    )
    .expect("identity marker");
}

#[tokio::test]
async fn codex_multi_login_full_lifecycle_a_b_restart_and_concurrent_execution() {
    let root = std::env::temp_dir().join(format!("af-codex-ml-life-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let status_log = root.join("status.log");
    let exec_log = root.join("exec.log");
    let logout_log = root.join("logout.log");
    write_stateful_fake_codex(&root.join("bin/codex"), &status_log, &exec_log, &logout_log);

    let mut srv = spawn_server(&root, &[("OPENAI_API_KEY", "sk-host-must-not-leak")]).await;

    for (id, label) in [("acc-codex-a", "계정 1"), ("acc-codex-b", "계정 2")] {
        let (st, created) = api(
            srv.port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "codex",
                "label": label,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}"),
                "enabled": true,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st_lc, lc_a) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/login-command",
        None,
    )
    .await;
    assert_eq!(st_lc, StatusCode::OK, "{lc_a}");
    let expected_a_dir = root.join("data/profiles/acc-codex-a");
    assert_eq!(
        lc_a["env"]["CODEX_HOME"].as_str(),
        Some(expected_a_dir.to_str().unwrap())
    );
    assert!(
        lc_a["command"].as_str().unwrap().contains("CODEX_HOME=")
            && lc_a["command"].as_str().unwrap().ends_with("codex login")
    );

    let (st_a0, a0) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/probe",
        None,
    )
    .await;
    assert_eq!(st_a0, StatusCode::OK, "{a0}");
    assert_eq!(a0["status"]["verificationState"], "needs_login");
    assert_eq!(a0["status"]["authState"], "needs_login");
    assert!(
        !exec_log.exists(),
        "status probe must execute 0 model calls"
    );

    seed_profile_login(
        &expected_a_dir,
        "user-alpha",
        "alpha@example.com",
        "org-alpha",
        "Alpha Workspace",
        "pro",
        12,
    );
    let (st_a1, a1) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/probe",
        None,
    )
    .await;
    assert_eq!(st_a1, StatusCode::OK, "{a1}");
    assert_eq!(a1["ok"], true);
    assert_eq!(a1["status"]["authState"], "ready");
    assert_eq!(a1["status"]["verificationState"], "verified");
    assert_eq!(a1["status"]["isolationStatus"], "isolated_verified");
    assert_eq!(a1["status"]["identitySource"], "cli_status");
    assert_eq!(a1["status"]["accountEmail"], "alpha@example.com");
    assert_eq!(a1["status"]["identitySubject"], "user-alpha");
    assert_eq!(a1["status"]["identityOrg"], "org-alpha");
    assert_eq!(a1["status"]["quotaSnapshot"]["worstRemainingPercent"], 88.0);

    let (st_b0, b0) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/probe",
        None,
    )
    .await;
    assert_eq!(st_b0, StatusCode::OK, "{b0}");
    assert_eq!(b0["status"]["verificationState"], "needs_login");

    let expected_b_dir = root.join("data/profiles/acc-codex-b");
    seed_profile_login(
        &expected_b_dir,
        "user-beta",
        "beta@example.com",
        "org-beta",
        "Beta Workspace",
        "plus",
        68,
    );
    let (st_b1, b1) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/probe",
        None,
    )
    .await;
    assert_eq!(st_b1, StatusCode::OK, "{b1}");
    assert_eq!(b1["ok"], true);
    assert_eq!(b1["status"]["verificationState"], "verified");
    assert_eq!(b1["status"]["isolationStatus"], "isolated_verified");
    assert_eq!(b1["status"]["accountEmail"], "beta@example.com");
    assert_eq!(b1["status"]["identitySubject"], "user-beta");
    assert_eq!(b1["status"]["identityOrg"], "org-beta");
    assert_eq!(b1["status"]["quotaSnapshot"]["worstRemainingPercent"], 32.0);
    assert!(!exec_log.exists(), "A+B probes must execute 0 model calls");

    let (st_p1, p1) = api(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Proj A", "path": root.join("proj-a").display().to_string() })),
    )
    .await;
    assert_eq!(st_p1, StatusCode::CREATED, "{p1}");
    let proj_a_id = p1["project"]["id"].as_str().unwrap().to_string();

    let (st_p2, p2) = api(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Proj B", "path": root.join("proj-b").display().to_string() })),
    )
    .await;
    assert_eq!(st_p2, StatusCode::CREATED, "{p2}");
    let proj_b_id = p2["project"]["id"].as_str().unwrap().to_string();

    let (st_sa, sa) = api(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "codex",
            "accountId": "acc-codex-a",
            "purpose": "codex multi-account A"
        })),
    )
    .await;
    assert_eq!(st_sa, StatusCode::CREATED, "{sa}");
    let sess_a = sa["sessionId"].as_str().unwrap().to_string();

    let (st_sb, sb) = api(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_b_id,
            "role": "agent",
            "provider": "codex",
            "accountId": "acc-codex-b",
            "purpose": "codex multi-account B"
        })),
    )
    .await;
    assert_eq!(st_sb, StatusCode::CREATED, "{sb}");
    let sess_b = sb["sessionId"].as_str().unwrap().to_string();

    let port = srv.port;
    let sa_ref = sess_a.clone();
    let sb_ref = sess_b.clone();
    let (res_a, res_b) = tokio::join!(
        async move {
            let (st, out) = api(
                port,
                Method::POST,
                &format!("/api/sessions/{sa_ref}/messages"),
                Some(json!({ "text": "TASK_FOR_ALPHA" })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{out}");
            wait_session_idle_after(port, &sa_ref, 1).await
        },
        async move {
            let (st, out) = api(
                port,
                Method::POST,
                &format!("/api/sessions/{sb_ref}/messages"),
                Some(json!({ "text": "TASK_FOR_BETA" })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{out}");
            wait_session_idle_after(port, &sb_ref, 1).await
        }
    );

    let reply_a = serde_json::to_string(&res_a).unwrap();
    let reply_b = serde_json::to_string(&res_b).unwrap();
    assert!(
        reply_a.contains("reply-from-user-alpha-api-absent"),
        "{reply_a}"
    );
    assert!(
        !reply_a.contains("user-beta"),
        "cross contamination in session A"
    );
    assert!(
        reply_b.contains("reply-from-user-beta-api-absent"),
        "{reply_b}"
    );
    assert!(
        !reply_b.contains("user-alpha"),
        "cross contamination in session B"
    );

    let exec_records = fs::read_to_string(&exec_log).expect("exec log");
    assert!(
        exec_records.lines().any(|l| l.contains("acc-codex-a")
            && l.contains("api=absent")
            && l.contains("TASK_FOR_ALPHA")),
        "{exec_records}"
    );
    assert!(
        exec_records.lines().any(|l| l.contains("acc-codex-b")
            && l.contains("api=absent")
            && l.contains("TASK_FOR_BETA")),
        "{exec_records}"
    );
    let vault = fs::canonicalize(root.join("data"))
        .expect("canonical data")
        .join("vault");
    for (own, other) in [
        (&expected_a_dir, &expected_b_dir),
        (&expected_b_dir, &expected_a_dir),
    ] {
        let argv = fs::read_to_string(own.join("turn_argv")).expect("turn argv");
        let own = fs::canonicalize(own).expect("canonical own");
        let other = fs::canonicalize(other).expect("canonical other");
        let profiles = own.parent().expect("profiles");
        for rule in [
            format!("\"{}\"=\"deny\"", vault.display()),
            format!("\"{}\"=\"deny\"", profiles.display()),
            format!("\"{}\"=\"read\"", own.display()),
        ] {
            assert!(argv.contains(&rule), "{rule}: {argv}");
        }
        assert!(!argv.contains(&other.display().to_string()), "{argv}");
    }

    seed_profile_login(
        &root.join("home/.codex"),
        "user-global-other",
        "global@example.com",
        "org-global",
        "Global",
        "pro",
        99,
    );

    srv.shutdown();
    let mut srv2 = spawn_server(&root, &[("OPENAI_API_KEY", "sk-host-must-not-leak")]).await;

    let (st_list, list_after) = api(srv2.port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list, StatusCode::OK, "{list_after}");
    let accounts = list_after["accounts"].as_array().expect("accounts");
    let after_a = accounts.iter().find(|a| a["id"] == "acc-codex-a").unwrap();
    let after_b = accounts.iter().find(|a| a["id"] == "acc-codex-b").unwrap();
    assert_eq!(after_a["status"]["identitySubject"], "user-alpha");
    assert_eq!(
        after_a["status"]["quotaSnapshot"]["worstRemainingPercent"],
        88.0
    );
    assert_eq!(after_b["status"]["identitySubject"], "user-beta");
    assert_eq!(
        after_b["status"]["quotaSnapshot"]["worstRemainingPercent"],
        32.0
    );

    let (st_reprobe_b, reprobe_b) = api(
        srv2.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/probe",
        None,
    )
    .await;
    assert_eq!(st_reprobe_b, StatusCode::OK, "{reprobe_b}");
    assert_eq!(reprobe_b["status"]["verificationState"], "verified");
    assert_eq!(reprobe_b["status"]["identitySubject"], "user-beta");

    let (st_msg2, msg2) = api(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sess_b}/messages"),
        Some(json!({ "text": "POST_RESTART_BETA" })),
    )
    .await;
    assert_eq!(st_msg2, StatusCode::OK, "{msg2}");
    let res_b2 = wait_session_idle_after(srv2.port, &sess_b, 2).await;
    assert!(
        serde_json::to_string(&res_b2)
            .unwrap()
            .contains("reply-from-user-beta-api-absent")
    );

    seed_profile_login(
        &expected_b_dir,
        "user-intruder",
        "intruder@example.com",
        "org-intruder",
        "Intruder",
        "pro",
        5,
    );
    let (st_mis, mis_b) = api(
        srv2.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/probe",
        None,
    )
    .await;
    assert_eq!(st_mis, StatusCode::OK, "{mis_b}");
    assert_eq!(mis_b["status"]["verificationState"], "unverified");
    assert_eq!(mis_b["status"]["failureClass"], "account_org_mismatch");
    assert_eq!(mis_b["ok"], false);

    let (st_a_ok, a_still_ok) = api(
        srv2.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/probe",
        None,
    )
    .await;
    assert_eq!(st_a_ok, StatusCode::OK, "{a_still_ok}");
    assert_eq!(a_still_ok["status"]["verificationState"], "verified");
    assert_eq!(a_still_ok["status"]["identitySubject"], "user-alpha");

    srv2.shutdown();
}

#[tokio::test]
async fn codex_isolation_matrix_file_keyring_shared_keychain_and_boundary_checks() {
    let root = std::env::temp_dir().join(format!("af-codex-ml-iso-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let logout_log = root.join("logout.log");

    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
HOME_DIR="${{CODEX_HOME:-$HOME/.codex}}"
MODE_FILE="{mode_file}"
MODE=$(/bin/cat "$MODE_FILE" 2>/dev/null || echo "shared_keyring")
case "${{1:-}}" in
  login)
    if [ "${{2:-}}" = "status" ]; then
      case "$MODE" in
        shared_keyring)
          CFG_STORE="file"
          if [ -f "$HOME_DIR/config.toml" ]; then
            case "$(/bin/cat "$HOME_DIR/config.toml")" in
              *keyring*) CFG_STORE="keyring" ;;
            esac
          fi
          if [ "$CFG_STORE" = "keyring" ]; then
            echo "Logged in using ChatGPT"
            exit 0
          fi
          echo "Not logged in"
          exit 1
          ;;
        isolated_keyring)
          if [ -f "$HOME_DIR/keyring_slot" ]; then
            echo "Logged in using ChatGPT"
            exit 0
          fi
          echo "Not logged in"
          exit 1
          ;;
        ignored_codex_home|ephemeral_store|no_identity)
          if [ -f "$HOME_DIR/authenticated" ]; then
            echo "Logged in using ChatGPT"
            exit 0
          fi
          echo "Not logged in"
          exit 1
          ;;
        api_key_auth)
          if [ -f "$HOME_DIR/authenticated" ]; then
            echo "Logged in using an API key"
            exit 0
          fi
          echo "Not logged in"
          exit 1
          ;;
      esac
    fi
    exit 1
    ;;
  logout)
    echo "$HOME_DIR" >> "{logout_log}"
    exit 0
    ;;
  app-server)
    while IFS= read -r line; do
      case "$line" in
        *'"method":"initialize"'*)
          if [ "$MODE" = "ignored_codex_home" ]; then
            printf '{{"jsonrpc":"2.0","id":1,"result":{{"codexHome":"%s/.codex"}}}}\n' "$HOME"
          else
            printf '{{"jsonrpc":"2.0","id":1,"result":{{"codexHome":"%s"}}}}\n' "$HOME_DIR"
          fi
          ;;
        *'"method":"config/read"'*)
          case "$MODE" in
            shared_keyring|isolated_keyring)
              echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"keyring"}}}}}}'
              ;;
            ephemeral_store)
              echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"ephemeral"}}}}}}'
              ;;
            *)
              echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"file"}}}}}}'
              ;;
          esac
          ;;
        *'"method":"account/read"'*)
          RID="3"
          case "$line" in *'"id":42'*) RID="42" ;; esac
          case "$MODE" in
            shared_keyring)
              CFG_STORE="file"
              if [ -f "$HOME_DIR/config.toml" ]; then
                case "$(/bin/cat "$HOME_DIR/config.toml")" in
                  *keyring*) CFG_STORE="keyring" ;;
                esac
              fi
              if [ "$CFG_STORE" = "keyring" ]; then
                printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"userId":"shared-u","account":{{"type":"chatgpt","email":"shared@example.com","planType":"pro"}}}}}}\n' "$RID"
              else
                printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"account":null}}}}\n' "$RID"
              fi
              ;;
            isolated_keyring)
              if [ -f "$HOME_DIR/keyring_slot" ]; then
                SLOT=$(/bin/cat "$HOME_DIR/keyring_slot")
                printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"userId":"%s","workspaceRouting":{{"chatgptAccountId":"org-%s"}},"account":{{"type":"chatgpt","email":"%s@example.com","planType":"pro"}}}}}}\n' "$RID" "$SLOT" "$SLOT" "$SLOT"
              else
                printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"account":null}}}}\n' "$RID"
              fi
              ;;
            no_identity)
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"userId":null,"account":{{"type":"chatgpt","email":null,"planType":"pro"}}}}}}\n' "$RID"
              ;;
            api_key_auth)
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"account":{{"type":"apiKey"}}}}}}\n' "$RID"
              ;;
            *)
              if [ -f "$HOME_DIR/authenticated" ]; then
                printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"userId":"u-other","account":{{"type":"chatgpt","email":"other@example.com","planType":"pro"}}}}}}\n' "$RID"
              else
                printf '{{"jsonrpc":"2.0","id":%s,"result":{{"requiresOpenaiAuth":true,"account":null}}}}\n' "$RID"
              fi
              ;;
          esac
          if [ "$RID" = "3" ]; then break; fi
          ;;
        *'"method":"account/rateLimits/read"'*)
          echo '{{"jsonrpc":"2.0","id":43,"result":{{"ordinaryUsageAllowed":true,"rateLimits":{{"limitId":"codex","primary":{{"usedPercent":10,"windowDurationMins":300,"resetsAt":4102444800}}}}}}}}'
          break
          ;;
      esac
    done
    exit 0
    ;;
esac
exit 1
"#,
        mode_file = root.join("mode.txt").display(),
        logout_log = logout_log.display(),
    );
    write_exec(&root.join("bin/codex"), &script);
    let mut srv = spawn_server(&root, &[]).await;

    for id in [
        "acc-shared",
        "acc-kr-a",
        "acc-kr-b",
        "acc-ignored",
        "acc-ephemeral",
        "acc-noid",
        "acc-apikey",
    ] {
        let (st, created) = api(
            srv.port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "codex",
                "label": id,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}"),
                "enabled": true,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    fs::write(root.join("mode.txt"), "shared_keyring").unwrap();
    fs::write(
        root.join("data/profiles/acc-shared/config.toml"),
        "cli_auth_credentials_store = \"keyring\"\n",
    )
    .unwrap();
    let (st, shared) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-shared/probe",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{shared}");
    assert_eq!(shared["status"]["verificationState"], "unsupported");
    assert_eq!(shared["status"]["isolationStatus"], "host_shared");
    assert_eq!(shared["ok"], false);

    let (st_lo, lo_body) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-shared/logout",
        None,
    )
    .await;
    assert_eq!(st_lo, StatusCode::CONFLICT, "{lo_body}");
    assert_eq!(lo_body["error"]["code"], "account_logout_unsupported");
    assert!(!logout_log.exists(), "shared store must execute 0 logouts");

    fs::write(root.join("mode.txt"), "isolated_keyring").unwrap();
    fs::write(root.join("data/profiles/acc-kr-a/keyring_slot"), "kr-alpha").unwrap();
    fs::write(root.join("data/profiles/acc-kr-b/keyring_slot"), "kr-beta").unwrap();
    let (_, kr_a) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-kr-a/probe",
        None,
    )
    .await;
    let (_, kr_b) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-kr-b/probe",
        None,
    )
    .await;
    assert_eq!(kr_a["status"]["isolationStatus"], "isolated_verified");
    assert_eq!(kr_a["status"]["verificationState"], "verified");
    assert_eq!(kr_a["status"]["identitySubject"], "kr-alpha");
    assert_eq!(kr_b["status"]["isolationStatus"], "isolated_verified");
    assert_eq!(kr_b["status"]["verificationState"], "verified");
    assert_eq!(kr_b["status"]["identitySubject"], "kr-beta");

    fs::write(root.join("mode.txt"), "ignored_codex_home").unwrap();
    fs::write(root.join("data/profiles/acc-ignored/authenticated"), "1").unwrap();
    let (_, ign) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-ignored/probe",
        None,
    )
    .await;
    assert_eq!(ign["status"]["verificationState"], "unsupported");
    assert_eq!(ign["status"]["isolationStatus"], "host_shared");

    fs::write(root.join("mode.txt"), "ephemeral_store").unwrap();
    fs::write(root.join("data/profiles/acc-ephemeral/authenticated"), "1").unwrap();
    let (_, eph) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-ephemeral/probe",
        None,
    )
    .await;
    assert_eq!(eph["status"]["verificationState"], "unsupported");
    assert_eq!(eph["status"]["isolationStatus"], "unsupported");

    fs::write(root.join("mode.txt"), "no_identity").unwrap();
    fs::write(root.join("data/profiles/acc-noid/authenticated"), "1").unwrap();
    let (_, noid) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-noid/probe",
        None,
    )
    .await;
    assert_eq!(noid["status"]["verificationState"], "unverified");
    assert_eq!(noid["status"]["identitySource"], "none");

    fs::write(root.join("mode.txt"), "api_key_auth").unwrap();
    fs::write(root.join("data/profiles/acc-apikey/authenticated"), "1").unwrap();
    let (_, apk) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-apikey/probe",
        None,
    )
    .await;
    assert_eq!(apk["status"]["verificationState"], "unverified");
    assert_eq!(apk["status"]["failureClass"], "account_org_mismatch");
    assert_eq!(apk["ok"], false);

    srv.shutdown();
}

#[tokio::test]
async fn codex_per_account_logout_while_other_account_runs_keeps_b_intact() {
    let root = std::env::temp_dir().join(format!("af-codex-ml-logout-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let status_log = root.join("status.log");
    let exec_log = root.join("exec.log");
    let logout_log = root.join("logout.log");
    write_stateful_fake_codex(&root.join("bin/codex"), &status_log, &exec_log, &logout_log);

    let mut srv = spawn_server(&root, &[]).await;

    for (id, iso) in [
        ("acc-codex-a", "isolated_dir"),
        ("acc-codex-b", "isolated_dir"),
        ("acc-codex-host", "host_default"),
    ] {
        let mut payload = json!({
            "id": id,
            "providerKind": "codex",
            "label": id,
            "authMode": "subscription_cli",
            "profileIsolation": iso,
            "enabled": true,
        });
        if iso == "isolated_dir" {
            payload["profileDir"] = json!(format!("profiles/{id}"));
        }
        let (st, created) = api(
            srv.port,
            Method::POST,
            "/api/provider-accounts",
            Some(payload),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let dir_a = root.join("data/profiles/acc-codex-a");
    let dir_b = root.join("data/profiles/acc-codex-b");
    seed_profile_login(&dir_a, "user-a", "a@example.com", "org-a", "A", "pro", 15);
    seed_profile_login(&dir_b, "user-b", "b@example.com", "org-b", "B", "plus", 45);

    let (_, pa) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/probe",
        None,
    )
    .await;
    let (_, pb) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/probe",
        None,
    )
    .await;
    assert_eq!(pa["status"]["verificationState"], "verified");
    assert_eq!(pb["status"]["verificationState"], "verified");

    let (st_host_lo, host_lo) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-host/logout",
        None,
    )
    .await;
    assert_eq!(st_host_lo, StatusCode::CONFLICT, "{host_lo}");
    assert_eq!(host_lo["error"]["code"], "account_logout_unsupported");
    assert!(!logout_log.exists());

    let (_, proj_b) = api(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Proj B", "path": root.join("proj-b").display().to_string() })),
    )
    .await;
    let proj_b_id = proj_b["project"]["id"].as_str().unwrap().to_string();
    let (_, sb) = api(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_b_id,
            "role": "agent",
            "provider": "codex",
            "accountId": "acc-codex-b",
            "purpose": "running while A logs out"
        })),
    )
    .await;
    let sess_b = sb["sessionId"].as_str().unwrap().to_string();

    fs::write(dir_b.join("hold_gate"), "hold").unwrap();
    let (st_send_b, _) = api(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sess_b}/messages"),
        Some(json!({ "text": "LONG_TASK_B" })),
    )
    .await;
    assert_eq!(st_send_b, StatusCode::OK);

    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < deadline && !dir_b.join("turn_started").exists() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        dir_b.join("turn_started").exists(),
        "B turn must be actively running"
    );

    let (st_b_blocked, b_blocked) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/logout",
        None,
    )
    .await;
    assert_eq!(st_b_blocked, StatusCode::CONFLICT, "{b_blocked}");
    assert_eq!(b_blocked["error"]["code"], "account_switch_blocked");
    assert_eq!(b_blocked["error"]["blockReason"], "turn_running");

    let (st_a_lo, a_lo) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/logout",
        None,
    )
    .await;
    assert_eq!(st_a_lo, StatusCode::OK, "{a_lo}");
    assert_eq!(a_lo["ok"], true);
    assert_eq!(a_lo["accountId"], "acc-codex-a");
    assert_eq!(a_lo["verificationState"], "needs_login");

    let _ = fs::remove_file(dir_b.join("hold_gate"));
    let b_done = wait_session_idle_after(srv.port, &sess_b, 1).await;
    assert!(
        serde_json::to_string(&b_done)
            .unwrap()
            .contains("reply-from-user-b-api-absent")
    );

    assert!(
        !dir_a.join("authenticated").exists(),
        "A must be logged out"
    );
    assert!(
        dir_b.join("authenticated").exists(),
        "B must remain logged in"
    );

    let (_, pa_after) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-a/probe",
        None,
    )
    .await;
    let (_, pb_after) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-b/probe",
        None,
    )
    .await;
    assert_eq!(pa_after["status"]["verificationState"], "needs_login");
    assert_eq!(pb_after["status"]["verificationState"], "verified");
    assert_eq!(pb_after["status"]["identitySubject"], "user-b");
    assert_eq!(
        pb_after["status"]["quotaSnapshot"]["worstRemainingPercent"],
        55.0
    );

    let logged_out_paths = fs::read_to_string(&logout_log).expect("logout log");
    assert_eq!(logged_out_paths.lines().count(), 1);
    assert!(logged_out_paths.contains("acc-codex-a"));
    assert!(!logged_out_paths.contains("acc-codex-b"));

    srv.shutdown();
}

#[tokio::test]
async fn codex_transient_errors_keychain_lock_and_reauth_recovery() {
    let root = std::env::temp_dir().join(format!("af-codex-ml-rec-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let status_log = root.join("status.log");
    let exec_log = root.join("exec.log");
    let logout_log = root.join("logout.log");
    let bin = root.join("bin/codex");
    write_stateful_fake_codex(&bin, &status_log, &exec_log, &logout_log);

    let mut srv = spawn_server(&root, &[]).await;
    let (st, _) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-codex-rec",
            "providerKind": "codex",
            "label": "계정 1",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-codex-rec",
            "enabled": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let dir_rec = root.join("data/profiles/acc-codex-rec");
    seed_profile_login(
        &dir_rec,
        "user-rec",
        "rec@example.com",
        "org-rec",
        "Rec",
        "pro",
        20,
    );
    let (_, initial) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(initial["status"]["verificationState"], "verified");

    let canary_lock = status_log.with_extension("log.locked");
    fs::write(&canary_lock, "1").unwrap();
    seed_profile_login(&dir_rec, "user-rec", "rec@example.com", "", "", "pro", 20);
    let (_, canary) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe?refresh=manual",
        None,
    )
    .await;
    assert_eq!(
        canary["status"]["failureClass"], "os_keychain_locked",
        "{canary}"
    );
    assert_eq!(canary["status"]["identitySubject"], "user-rec", "{canary}");
    assert!(canary["status"]["identityOrg"].is_null(), "{canary}");
    fs::remove_file(canary_lock).unwrap();
    seed_profile_login(
        &dir_rec,
        "user-rec",
        "rec@example.com",
        "org-rec",
        "Rec",
        "pro",
        20,
    );

    fs::write(dir_rec.join("mode_keychain_locked"), "1").unwrap();
    let (_, locked) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(locked["status"]["verificationState"], "unverified");
    assert_eq!(locked["status"]["failureClass"], "os_keychain_locked");
    assert_ne!(locked["status"]["authState"], "needs_login");
    let _ = fs::remove_file(dir_rec.join("mode_keychain_locked"));

    srv.shutdown();
    let mut srv = spawn_server(&root, &[]).await;

    seed_profile_login(
        &dir_rec,
        "user-intruder-after-restart",
        "intruder@example.com",
        "org-intruder",
        "Intruder",
        "pro",
        10,
    );
    let (_, mismatch_after_lock_and_restart) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(
        mismatch_after_lock_and_restart["status"]["verificationState"],
        "unverified"
    );
    assert_eq!(
        mismatch_after_lock_and_restart["status"]["failureClass"],
        "account_org_mismatch"
    );

    let (_, proj_rec) = api(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Proj Rec", "path": root.join("proj-a").display().to_string() })),
    )
    .await;
    let proj_rec_id = proj_rec["project"]["id"].as_str().unwrap().to_string();
    let (_, sess_rec_resp) = api(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_rec_id,
            "role": "agent",
            "provider": "codex",
            "accountId": "acc-codex-rec",
            "purpose": "codex runtime preflight and recovery"
        })),
    )
    .await;
    let sess_rec = sess_rec_resp["sessionId"].as_str().unwrap().to_string();

    for attempt in 0..2 {
        let (st_blocked_msg, blocked_body) = api(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sess_rec}/messages"),
            Some(json!({ "text": "BLOCKED_ON_MISMATCH" })),
        )
        .await;
        assert_eq!(
            st_blocked_msg,
            StatusCode::CONFLICT,
            "attempt {attempt}: {blocked_body}"
        );
        assert_eq!(
            blocked_body["error"]["code"], "account_identity_unverified",
            "attempt {attempt}: {blocked_body}"
        );
    }
    let (_, after_mismatch_sess) = api(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sess_rec}"),
        None,
    )
    .await;
    assert_eq!(
        after_mismatch_sess["turns"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        0,
        "rejected mismatch sends must create 0 turns"
    );
    assert!(
        !exec_log.exists(),
        "mismatched account must fail preflight with 0 CLI exec calls"
    );

    seed_profile_login(
        &dir_rec,
        "user-rec",
        "rec@example.com",
        "org-rec",
        "Rec",
        "pro",
        20,
    );

    fs::write(dir_rec.join("mode_network_error"), "1").unwrap();
    let (_, net_err) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(net_err["status"]["verificationState"], "unverified");
    assert_eq!(net_err["status"]["failureClass"], "network_error");
    assert_ne!(net_err["status"]["authState"], "needs_login");
    let _ = fs::remove_file(dir_rec.join("mode_network_error"));

    let (_, recovered_probe) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        Some(json!({ "refreshToken": true })),
    )
    .await;
    assert_eq!(recovered_probe["status"]["verificationState"], "verified");
    assert_eq!(recovered_probe["status"]["identitySubject"], "user-rec");
    let gen_after_refresh = recovered_probe["status"]["authGeneration"]
        .as_i64()
        .expect("authGeneration after refresh");
    assert_eq!(
        Some(gen_after_refresh),
        recovered_probe["account"]["authGeneration"].as_i64(),
        "status.authGeneration must match authoritative DB account.authGeneration"
    );
    assert!(gen_after_refresh >= 2);
    let refresh_windows = recovered_probe["status"]["quotaSnapshot"]["windows"]
        .as_array()
        .expect("windows after refresh");
    assert!(
        refresh_windows.iter().any(|w| {
            w["authGeneration"].as_i64() == Some(gen_after_refresh)
                && w["status"].as_str() != Some("stale")
        }),
        "freshly fetched quota windows must not be retired by refresh authGeneration bump: {recovered_probe}"
    );

    fs::write(dir_rec.join("mode_auth_expired_turn"), "1").unwrap();
    let (st_exp_msg, _) = api(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sess_rec}/messages"),
        Some(json!({ "text": "EXPIRED_TURN" })),
    )
    .await;
    assert_eq!(st_exp_msg, StatusCode::OK);
    let exp_turn = wait_session_idle_after(srv.port, &sess_rec, 1).await;
    assert_eq!(exp_turn["turns"][0]["error"]["code"], "auth_required");
    let _ = fs::remove_file(dir_rec.join("mode_auth_expired_turn"));
    let exec_count_before_reauth = fs::read_to_string(&exec_log)
        .expect("exec log")
        .lines()
        .count();

    for attempt in 0..2 {
        let (st_login_req, body_login_req) = api(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sess_rec}/messages"),
            Some(json!({ "text": "BLOCKED_AFTER_EXPIRED_TURN" })),
        )
        .await;
        assert_eq!(
            st_login_req,
            StatusCode::CONFLICT,
            "attempt {attempt}: {body_login_req}"
        );
        assert_eq!(
            body_login_req["error"]["code"], "account_login_required",
            "attempt {attempt}: {body_login_req}"
        );
    }
    let (_, after_exp_reject) = api(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sess_rec}"),
        None,
    )
    .await;
    assert_eq!(
        after_exp_reject["turns"].as_array().unwrap().len(),
        1,
        "expired login rejects must create 0 turns"
    );
    assert_eq!(
        fs::read_to_string(&exec_log)
            .expect("exec log")
            .lines()
            .count(),
        exec_count_before_reauth,
        "expired login rejects must run 0 CLI exec calls"
    );

    seed_profile_login(
        &dir_rec,
        "user-wrong-reauth",
        "wrong@example.com",
        "org-wrong",
        "Wrong",
        "pro",
        10,
    );
    let (_, wrong_reauth) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(wrong_reauth["status"]["verificationState"], "unverified");
    assert_eq!(
        wrong_reauth["status"]["failureClass"],
        "account_org_mismatch"
    );
    assert_eq!(
        fs::read_to_string(&exec_log)
            .expect("exec log")
            .lines()
            .count(),
        exec_count_before_reauth,
        "wrong reauth must trigger 0 auto-resent turns"
    );

    seed_profile_login(
        &dir_rec,
        "user-rec",
        "rec@example.com",
        "org-rec",
        "Rec",
        "pro",
        20,
    );
    let (_, right_reauth) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(right_reauth["status"]["verificationState"], "verified");
    assert_eq!(right_reauth["status"]["identitySubject"], "user-rec");
    let gen_after_unverified_recovery = right_reauth["status"]["authGeneration"]
        .as_i64()
        .expect("authGeneration after unverified recovery");
    assert_eq!(
        Some(gen_after_unverified_recovery),
        right_reauth["account"]["authGeneration"].as_i64(),
        "probe reauth must keep status and DB authGeneration synced"
    );
    assert!(
        gen_after_unverified_recovery >= gen_after_refresh,
        "authGeneration must not regress below {gen_after_refresh}, got {gen_after_unverified_recovery}"
    );
    assert_eq!(
        fs::read_to_string(&exec_log)
            .expect("exec log")
            .lines()
            .count(),
        exec_count_before_reauth,
        "reauth recovery must trigger 0 auto-resent turns until user retries"
    );
    let (_, after_reauth_sess) = api(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sess_rec}"),
        None,
    )
    .await;
    assert_eq!(
        after_reauth_sess["turns"].as_array().unwrap().len(),
        1,
        "reauth recovery must not create duplicate turns"
    );

    let (st_after_reauth, after_reauth_body) = api(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sess_rec}/messages"),
        Some(json!({ "text": "AFTER_REAUTH_OK" })),
    )
    .await;
    assert_eq!(
        st_after_reauth,
        StatusCode::OK,
        "send after reauth failed: {after_reauth_body}"
    );
    let reauth_turn = wait_session_idle_after(srv.port, &sess_rec, 2).await;
    assert_eq!(
        reauth_turn["turns"][1]["status"], "completed",
        "{reauth_turn}"
    );
    let reauth_items = serde_json::to_string(&reauth_turn["items"]).expect("reauth items");
    assert!(
        reauth_items.contains("reply-from-user-rec-api-absent"),
        "reauth_items={reauth_items}"
    );
    assert_eq!(
        fs::read_to_string(&exec_log)
            .expect("exec log")
            .lines()
            .count(),
        exec_count_before_reauth + 1,
        "post-reauth send must run exactly 1 CLI exec without duplicates"
    );

    fs::write(dir_rec.join("mode_auth_expired_turn"), "1").unwrap();
    let (st_reexp, _) = api(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sess_rec}/messages"),
        Some(json!({ "text": "EXPIRED_TURN_2" })),
    )
    .await;
    assert_eq!(st_reexp, StatusCode::OK);
    let reexp_turn = wait_session_idle_after(srv.port, &sess_rec, 3).await;
    assert_eq!(reexp_turn["turns"][2]["error"]["code"], "auth_required");
    let _ = fs::remove_file(dir_rec.join("mode_auth_expired_turn"));
    let exec_count_after_reexp = fs::read_to_string(&exec_log)
        .expect("exec log after reexp")
        .lines()
        .count();

    for attempt in 0..2 {
        let (st_reexp_block, body_reexp_block) = api(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sess_rec}/messages"),
            Some(json!({ "text": "BLOCKED_AFTER_REEXPIRE" })),
        )
        .await;
        assert_eq!(
            st_reexp_block,
            StatusCode::CONFLICT,
            "attempt {attempt}: {body_reexp_block}"
        );
        assert_eq!(
            body_reexp_block["error"]["code"], "account_login_required",
            "attempt {attempt}: {body_reexp_block}"
        );
    }
    let (_, after_reexp_reject) = api(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sess_rec}"),
        None,
    )
    .await;
    assert_eq!(
        after_reexp_reject["turns"].as_array().unwrap().len(),
        3,
        "re-expired login rejects must create 0 turns"
    );
    assert_eq!(
        fs::read_to_string(&exec_log)
            .expect("exec log after reexp reject")
            .lines()
            .count(),
        exec_count_after_reexp,
        "re-expired login rejects must run 0 CLI exec calls"
    );

    let (_, right_reauth_2) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(right_reauth_2["status"]["verificationState"], "verified");
    let gen_after_bodyless_reauth = right_reauth_2["status"]["authGeneration"]
        .as_i64()
        .expect("authGeneration after bodyless reauth from needs_login");
    assert_eq!(
        Some(gen_after_bodyless_reauth),
        right_reauth_2["account"]["authGeneration"].as_i64(),
        "bodyless probe reauth from needs_login must sync DB authGeneration"
    );
    assert!(
        gen_after_bodyless_reauth > gen_after_unverified_recovery,
        "bodyless probe reauth from needs_login must advance DB authGeneration beyond {gen_after_unverified_recovery}, got {gen_after_bodyless_reauth}"
    );

    fs::write(dir_rec.join("mode_auth_expired_turn"), "1").unwrap();
    let (st_reexp_2, _) = api(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sess_rec}/messages"),
        Some(json!({ "text": "EXPIRED_TURN_3" })),
    )
    .await;
    assert_eq!(st_reexp_2, StatusCode::OK);
    let reexp_turn_2 = wait_session_idle_after(srv.port, &sess_rec, 4).await;
    assert_eq!(reexp_turn_2["turns"][3]["error"]["code"], "auth_required");
    let _ = fs::remove_file(dir_rec.join("mode_auth_expired_turn"));
    let exec_count_after_reexp_2 = fs::read_to_string(&exec_log)
        .expect("exec log after reexp 2")
        .lines()
        .count();

    for attempt in 0..2 {
        let (st_reexp_block_2, body_reexp_block_2) = api(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sess_rec}/messages"),
            Some(json!({ "text": "BLOCKED_AFTER_BODYLESS_REAUTH_REEXPIRE" })),
        )
        .await;
        assert_eq!(
            st_reexp_block_2,
            StatusCode::CONFLICT,
            "attempt {attempt}: {body_reexp_block_2}"
        );
        assert_eq!(
            body_reexp_block_2["error"]["code"], "account_login_required",
            "attempt {attempt}: {body_reexp_block_2}"
        );
    }
    let (_, after_reexp_reject_2) = api(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sess_rec}"),
        None,
    )
    .await;
    assert_eq!(
        after_reexp_reject_2["turns"].as_array().unwrap().len(),
        4,
        "re-expired login after bodyless reauth must create 0 turns"
    );
    assert_eq!(
        fs::read_to_string(&exec_log)
            .expect("exec log after reexp 2 reject")
            .lines()
            .count(),
        exec_count_after_reexp_2,
        "re-expired login after bodyless reauth must run 0 CLI exec calls"
    );

    let (_, right_reauth_3) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        None,
    )
    .await;
    assert_eq!(right_reauth_3["status"]["verificationState"], "verified");
    assert_eq!(
        right_reauth_3["status"]["authGeneration"].as_i64(),
        right_reauth_3["account"]["authGeneration"].as_i64()
    );
    assert!(
        right_reauth_3["status"]["authGeneration"]
            .as_i64()
            .unwrap_or(0)
            > gen_after_bodyless_reauth
    );

    fs::write(dir_rec.join("mode_late_stale_auth_turn"), "1").unwrap();
    fs::write(dir_rec.join("hold_gate"), "1").unwrap();
    let (st_stale_msg, _) = api(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sess_rec}/messages"),
        Some(json!({ "text": "STALE_AUTH_TURN" })),
    )
    .await;
    assert_eq!(st_stale_msg, StatusCode::OK);
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < deadline && !dir_rec.join("turn_started").exists() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(dir_rec.join("turn_started").exists());

    let (_, mid_refresh) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/acc-codex-rec/probe",
        Some(json!({ "refreshToken": true })),
    )
    .await;
    assert_eq!(mid_refresh["status"]["verificationState"], "verified");
    let _ = fs::remove_file(dir_rec.join("hold_gate"));
    let stale_turn = wait_session_idle_after(srv.port, &sess_rec, 5).await;
    assert_eq!(
        stale_turn["turns"][4]["error"]["code"],
        "auth_generation_stale"
    );
    let _ = fs::remove_file(dir_rec.join("mode_late_stale_auth_turn"));

    let (_, after_stale_list) = api(srv.port, Method::GET, "/api/provider-accounts", None).await;
    let rec_entry = after_stale_list["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "acc-codex-rec")
        .unwrap();
    assert_eq!(
        rec_entry["status"]["verificationState"], "verified",
        "stale pre-refresh auth error must not expire refreshed account"
    );

    srv.shutdown();

    let probe_env = SetupProbeEnv::for_isolated_path(
        root.join("bin"),
        root.join("home"),
        Duration::from_secs(5),
    );
    let coord = Arc::new(CodexAccountCoordinator::default());
    let data_dir = root.join("data");
    let expected_bound = CodexBoundIdentity {
        subject: Some("user-rec".to_string()),
        email: Some("rec@example.com".to_string()),
        org: Some("org-rec".to_string()),
        auth_generation: 1,
    };

    seed_profile_login(
        &dir_rec,
        "user-wrong",
        "wrong@example.com",
        "org-wrong",
        "Wrong",
        "pro",
        10,
    );
    let req = CodexProbeRequest {
        bin: &bin,
        data_dir: &data_dir,
        account_id: "acc-codex-rec",
        isolated: true,
        profile_dir: Some(&dir_rec),
        probe_env: &probe_env,
        previous_bound: None,
    };
    let wrong_outcome = coord.verify_reauth_recovery(&req, &expected_bound).await;
    assert!(matches!(
        wrong_outcome,
        CodexReauthRecoveryOutcome::IdentityMismatch { .. }
    ));

    seed_profile_login(
        &dir_rec,
        "user-rec",
        "rec@example.com",
        "org-rec",
        "Rec",
        "pro",
        20,
    );
    let ok_outcome = coord.verify_reauth_recovery(&req, &expected_bound).await;
    match ok_outcome {
        CodexReauthRecoveryOutcome::Recovered {
            auth_generation,
            identity,
            ..
        } => {
            assert!(auth_generation >= 2);
            assert_eq!(identity.subject().as_deref(), Some("user-rec"));
            assert_eq!(
                classify_codex_runtime_auth_error("Not logged in", 1, auth_generation),
                CodexRuntimeAuthDecision::IgnoreStaleGeneration
            );
            assert_eq!(
                classify_codex_runtime_auth_error(
                    "token_revoked",
                    auth_generation,
                    auth_generation
                ),
                CodexRuntimeAuthDecision::RequiresReauth
            );
            assert_eq!(
                classify_codex_runtime_auth_error(
                    "keychain is locked",
                    auth_generation,
                    auth_generation
                ),
                CodexRuntimeAuthDecision::TransientPreserveLogin(
                    CodexAuthFailureClass::OsKeychainLocked
                )
            );
        }
        other => panic!("expected Recovered, got {other:?}"),
    }

    let prev_gen = coord.current_generation(&data_dir, "acc-codex-rec");
    let next_gen = coord.set_verified_state_for_generation(
        &data_dir,
        "acc-codex-rec",
        CodexAccountIdentity {
            account_type: "chatgpt".to_string(),
            email: Some("rec@example.com".to_string()),
            user_id: Some("user-rec".to_string()),
            workspace_id: Some("org-rec".to_string()),
            workspace_name: Some("Rec".to_string()),
            plan_type: Some("pro".to_string()),
        },
        CodexIsolationStatus::IsolatedVerified,
        CodexCredentialsStoreMode::File,
    );
    assert!(next_gen > prev_gen);
    assert!(
        coord
            .verify_reauth_recovery(&req, &expected_bound)
            .await
            .is_recovered_gen_above(next_gen)
    );
}

trait RecoveryTestExt {
    fn is_recovered_gen_above(&self, min_gen: i64) -> bool;
}

impl RecoveryTestExt for CodexReauthRecoveryOutcome {
    fn is_recovered_gen_above(&self, min_gen: i64) -> bool {
        matches!(
            self,
            CodexReauthRecoveryOutcome::Recovered {
                auth_generation,
                ..
            } if *auth_generation > min_gen
        )
    }
}

#[tokio::test]
async fn codex_failed_probe_marks_quota_stale_and_invalidates_usage_cache_for_recovery() {
    let root = std::env::temp_dir().join(format!("af-codex-stale-e2e-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let status_log = root.join("status.log");
    let exec_log = root.join("exec.log");
    let logout_log = root.join("logout.log");
    let fake_codex = root.join("bin/codex");
    write_stateful_fake_codex(&fake_codex, &status_log, &exec_log, &logout_log);

    let srv = spawn_server(
        &root,
        &[(
            "AFDESK_TEST_DISCOVERY_BIN_CODEX",
            fake_codex.to_str().unwrap(),
        )],
    )
    .await;

    let (created_status, _) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "codex-stale-e2e",
            "label": "Codex Stale E2E",
            "providerKind": "codex",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/codex-stale-e2e"
        })),
    )
    .await;
    assert_eq!(created_status, StatusCode::CREATED);

    let profile_dir = root.join("data/profiles/codex-stale-e2e");
    fs::create_dir_all(&profile_dir).expect("mkdir profile");
    fs::write(profile_dir.join("authenticated"), "1\n").expect("write auth");
    fs::write(
        profile_dir.join("identity.env"),
        "UID_VAL=uid-stale\nORG_VAL=org-stale\nEMAIL_VAL=stale@example.com\nPLAN_VAL=plus\nWS_VAL=Stale\nUSED_PCT=42\n",
    )
    .expect("write identity");

    let (probe1_status, probe1) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/codex-stale-e2e/probe",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(probe1_status, StatusCode::OK);
    assert_eq!(probe1["ok"], true);

    let (limits1_status, limits1) = api(srv.port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits1_status, StatusCode::OK);
    let w1 = limits1["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["accountId"] == "codex-stale-e2e" && w["windowId"] == "5h")
        .expect("5h window after initial probe");
    assert_eq!(w1["usedPercent"].as_f64(), Some(42.0));
    assert_ne!(w1["status"], "stale");

    fs::remove_file(profile_dir.join("authenticated")).expect("remove auth");
    let (probe2_status, probe2) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/codex-stale-e2e/probe",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(probe2_status, StatusCode::OK);
    assert_eq!(probe2["ok"], false);

    let (limits2_status, limits2) = api(srv.port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits2_status, StatusCode::OK);
    assert!(
        limits2["windows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["accountId"] != "codex-stale-e2e")
    );
    let signed_out = limits2["summary"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["accountId"] == "codex-stale-e2e")
        .unwrap();
    assert!(signed_out["remainingPercent"].is_null());
    assert_eq!(signed_out["unavailableReason"], "auth_failed");

    fs::write(profile_dir.join("authenticated"), "1\n").expect("restore auth");
    fs::write(
        profile_dir.join("identity.env"),
        "UID_VAL=uid-stale\nORG_VAL=org-stale\nEMAIL_VAL=stale@example.com\nPLAN_VAL=plus\nWS_VAL=Stale\nUSED_PCT=67\n",
    )
    .expect("update identity");

    let (probe3_status, probe3) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/codex-stale-e2e/probe",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(probe3_status, StatusCode::OK);
    assert_eq!(probe3["ok"], true);

    let (limits3_status, limits3) = api(srv.port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits3_status, StatusCode::OK);
    let w3 = limits3["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["accountId"] == "codex-stale-e2e" && w["windowId"] == "5h")
        .expect("5h window after recovery probe");
    assert_ne!(w3["status"], "stale");
    assert_eq!(w3["usedPercent"].as_f64(), Some(67.0));
}

#[tokio::test]
async fn delayed_codex_quota_probe_is_rejected_after_logout_and_never_touches_account_b() {
    let root = std::env::temp_dir().join(format!("af-codex-gen-race-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let status_log = root.join("status.log");
    let exec_log = root.join("exec.log");
    let logout_log = root.join("logout.log");
    let fake_codex = root.join("bin/codex");
    write_stateful_fake_codex(&fake_codex, &status_log, &exec_log, &logout_log);

    let srv = spawn_server(
        &root,
        &[(
            "AFDESK_TEST_DISCOVERY_BIN_CODEX",
            fake_codex.to_str().unwrap(),
        )],
    )
    .await;

    for (id, label, used_pct) in [
        ("codex-race-a", "RaceA", "91"),
        ("codex-race-b", "RaceB", "17"),
    ] {
        let (st, created) = api(
            srv.port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "label": label,
                "providerKind": "codex",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}"),
                "enabled": true,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let profile_dir = root.join("data/profiles").join(id);
        fs::create_dir_all(&profile_dir).expect("mkdir profile");
        fs::write(profile_dir.join("authenticated"), "1\n").expect("auth");
        fs::write(
            profile_dir.join("identity.env"),
            format!(
                "UID_VAL=uid-{id}\nORG_VAL=org-{id}\nEMAIL_VAL={id}@example.com\nPLAN_VAL=plus\nWS_VAL={label}\nUSED_PCT={used_pct}\n"
            ),
        )
        .expect("identity");
        if id == "codex-race-b" {
            let (pst, probe) = api(
                srv.port,
                Method::POST,
                &format!("/api/provider-accounts/{id}/probe"),
                Some(json!({ "refresh": "manual" })),
            )
            .await;
            assert_eq!(pst, StatusCode::OK, "{probe}");
            assert_eq!(probe["ok"], true, "{probe}");
        }
    }

    let profile_a = root.join("data/profiles/codex-race-a");
    fs::write(profile_a.join("quota_hold_gate"), "1\n").expect("hold gate");

    let port = srv.port;
    let delayed_probe = tokio::spawn(async move {
        api(
            port,
            Method::POST,
            "/api/provider-accounts/codex-race-a/probe",
            Some(json!({ "refresh": "manual" })),
        )
        .await
    });

    let started_path = profile_a.join("quota_started");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !started_path.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "quota probe did not reach gate in time"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (logout_st, logout_body) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/codex-race-a/logout",
        None,
    )
    .await;
    assert_eq!(logout_st, StatusCode::OK, "{logout_body}");
    let bumped_gen = logout_body["authGeneration"]
        .as_i64()
        .expect("authGeneration after logout");
    assert!(bumped_gen >= 2, "{logout_body}");

    let _ = fs::remove_file(profile_a.join("quota_hold_gate"));
    let (late_st, late_body) = delayed_probe.await.expect("join delayed probe");
    assert_eq!(late_st, StatusCode::OK, "{late_body}");
    assert_eq!(late_body["ok"], false, "{late_body}");

    let (accts_st, accts_body) = api(srv.port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(accts_st, StatusCode::OK, "{accts_body}");
    let acct_a = accts_body["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "codex-race-a")
        .expect("account a card");
    assert_eq!(
        acct_a["status"]["authGeneration"].as_i64(),
        Some(bumped_gen)
    );
    assert_ne!(acct_a["status"]["verificationState"], "verified");

    let (limits_st, limits_body) = api(srv.port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits_st, StatusCode::OK, "{limits_body}");
    let windows = limits_body["windows"].as_array().unwrap();
    assert!(
        !windows.iter().any(|w| w["accountId"] == "codex-race-a"),
        "delayed gen-1 probe must not write window after logout: {limits_body}"
    );
    let wb = windows
        .iter()
        .find(|w| w["accountId"] == "codex-race-b" && w["windowId"] == "5h")
        .expect("window b");
    assert_eq!(wb["usedPercent"].as_f64(), Some(17.0), "{limits_body}");

    fs::write(profile_a.join("authenticated"), "1\n").expect("re-auth a");
    fs::write(
        profile_a.join("identity.env"),
        "UID_VAL=uid-codex-race-a-new\nORG_VAL=org-codex-race-a\nEMAIL_VAL=codex-race-a@example.com\nPLAN_VAL=plus\nWS_VAL=RaceA\nUSED_PCT=23\n",
    )
    .expect("new identity a");
    let (reprobe_st, reprobe_body) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts/codex-race-a/probe",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(reprobe_st, StatusCode::OK, "{reprobe_body}");
    assert_eq!(reprobe_body["ok"], true, "{reprobe_body}");

    let (limits2_st, limits2_body) = api(srv.port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits2_st, StatusCode::OK, "{limits2_body}");
    let wa2 = limits2_body["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["accountId"] == "codex-race-a" && w["windowId"] == "5h")
        .expect("window a after recovery");
    assert_eq!(wa2["usedPercent"].as_f64(), Some(23.0), "{limits2_body}");
}

#[tokio::test]
async fn delayed_codex_quota_probe_is_rejected_after_delete() {
    let root = std::env::temp_dir().join(format!("af-codex-del-race-{}", uuid::Uuid::new_v4()));
    let _guard = WorkspaceGuard(root.clone());
    let status_log = root.join("status.log");
    let exec_log = root.join("exec.log");
    let logout_log = root.join("logout.log");
    let fake_codex = root.join("bin/codex");
    write_stateful_fake_codex(&fake_codex, &status_log, &exec_log, &logout_log);

    let srv = spawn_server(
        &root,
        &[(
            "AFDESK_TEST_DISCOVERY_BIN_CODEX",
            fake_codex.to_str().unwrap(),
        )],
    )
    .await;

    let (st, created) = api(
        srv.port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "codex-del-race",
            "label": "Delete Race",
            "providerKind": "codex",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/codex-del-race",
            "enabled": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let profile_dir = root.join("data/profiles/codex-del-race");
    fs::create_dir_all(&profile_dir).expect("mkdir profile");
    fs::write(profile_dir.join("authenticated"), "1\n").expect("auth");
    fs::write(
        profile_dir.join("identity.env"),
        "UID_VAL=uid-del\nORG_VAL=org-del\nEMAIL_VAL=del@example.com\nPLAN_VAL=plus\nWS_VAL=Del\nUSED_PCT=84\n",
    )
    .expect("identity");
    fs::write(profile_dir.join("quota_hold_gate"), "1\n").expect("hold gate");

    let port = srv.port;
    let delayed_probe = tokio::spawn(async move {
        api(
            port,
            Method::POST,
            "/api/provider-accounts/codex-del-race/probe",
            Some(json!({ "refresh": "manual" })),
        )
        .await
    });

    let started_path = profile_dir.join("quota_started");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !started_path.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "quota probe did not reach gate in time"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (del_st, del_body) = api(
        srv.port,
        Method::DELETE,
        "/api/provider-accounts/codex-del-race",
        None,
    )
    .await;
    assert_eq!(del_st, StatusCode::OK, "{del_body}");

    let _ = fs::remove_file(profile_dir.join("quota_hold_gate"));
    let (late_st, late_body) = delayed_probe.await.expect("join delayed probe");
    assert_eq!(late_st, StatusCode::OK, "{late_body}");
    assert_eq!(late_body["ok"], false, "{late_body}");

    let (limits_st, limits_body) = api(srv.port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits_st, StatusCode::OK, "{limits_body}");
    let has_deleted_window = limits_body["windows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["accountId"] == "codex-del-race");
    assert!(!has_deleted_window, "{limits_body}");
}
