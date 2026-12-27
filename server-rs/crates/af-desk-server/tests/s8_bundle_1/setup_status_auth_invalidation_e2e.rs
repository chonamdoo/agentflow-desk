#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "setup-status-auth-invalidation-token-0123";

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-setup-auth-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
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
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn wait_for_session_idle(port: u16, session_id: &str, min_turns_completed: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        let done_turns = snap["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter(|t| {
                        !matches!(
                            t["status"].as_str(),
                            Some("running" | "starting" | "queued")
                        )
                    })
                    .count()
            })
            .unwrap_or(0);
        if snap["session"]["status"] == "idle" && done_turns >= min_turns_completed {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id}: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn provider_check(status: &Value, id: &str) -> Value {
    status["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|check| check["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("{id} check missing: {status}"))
}

fn hit_count(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|raw| raw.lines().count())
        .unwrap_or(0)
}

#[tokio::test]
async fn auth_required_turn_refreshes_only_that_providers_cached_login_status() {
    let root = unique_temp_dir("claude");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    for dir in [&lock_dir, &data_dir, &repo_dir, &bin_dir, &home_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    fs::write(
        data_dir.join("settings.json"),
        json!({ "sessions": { "autoRetry": false } }).to_string(),
    )
    .expect("settings");
    let claude_state = root.join("claude.state");
    let claude_turn_mode = root.join("claude.turn_mode");
    let claude_hits = root.join("claude.hits");
    let codex_hits = root.join("codex.hits");
    fs::write(&claude_state, "in\n").expect("claude state");
    fs::write(&claude_turn_mode, "ambiguous\n").expect("claude turn mode");
    let fake_claude = bin_dir.join("claude");
    write_executable(
        &fake_claude,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\n\
             if [ \"$1\" = \"auth\" ]; then\n  echo hit >> '{hits}'\n  read -r state < '{state}'\n\
               if [ \"$state\" = \"in\" ]; then\n    echo '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"dev@example.com\"}}'\n\
               else\n    echo '{{\"loggedIn\":false}}'\n  fi\n  exit 0\nfi\n\
             read -r mode < '{mode}'\n\
             if [ \"$mode\" = \"ambiguous\" ]; then\n\
               echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Invalid API key · Please run /login\",\"session_id\":\"cl-auth-ambiguous-1\",\"api_error_status\":401}}'\n\
             else\n\
               echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"OAuth token has expired, please log in\",\"session_id\":\"cl-auth-1\",\"api_error_status\":401}}'\n\
             fi\n\
             exit 1\n",
            hits = claude_hits.display(),
            state = claude_state.display(),
            mode = claude_turn_mode.display(),
        ),
    );
    write_executable(
        &bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\n\
             echo hit >> '{hits}'\n\
             echo 'Logged in using ChatGPT'\n\
             exit 0\n",
            hits = codex_hits.display(),
        ),
    );

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "setup-status-auth-invalidation".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, home_dir.clone(), bin_dir.clone(), true)
        .await
        .expect("spawn server");
    srv.set_test_setup_probe_env(
        Some(SetupProbeEnv::for_isolated_path(
            bin_dir,
            home_dir,
            Duration::from_secs(2),
        )),
        Some(Duration::from_secs(600)),
    );
    srv.set_test_provider_bin(Some(fake_claude));
    let port = srv.port();

    let (st, first) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK, "{first}");
    assert_eq!(
        provider_check(&first, "claude")["loggedIn"],
        true,
        "{first}"
    );
    assert_eq!(provider_check(&first, "codex")["loggedIn"], true, "{first}");
    let codex_probes_before = hit_count(&codex_hits);
    assert!(
        codex_probes_before > 0,
        "codex status must have been probed once"
    );

    fs::write(&claude_state, "out\n").expect("claude logs out");
    let (_, cached) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(
        provider_check(&cached, "claude")["loggedIn"],
        true,
        "before any failed turn the 600 s cache still answers: {cached}"
    );
    let claude_probes_before_turn = hit_count(&claude_hits);

    let (st, ambiguous_created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "모호한 401 확인",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ambiguous_created}");
    let ambiguous_sid = ambiguous_created["sessionId"]
        .as_str()
        .expect("ambiguous sid")
        .to_string();
    let ambiguous_snap = wait_for_session_idle(port, &ambiguous_sid, 1).await;
    let ambiguous_error = ambiguous_snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|row| row["item"]["kind"] == "error")
        .map(|row| row["item"]["error"].clone())
        .unwrap_or_else(|| panic!("ambiguous error item missing: {ambiguous_snap}"));
    assert_eq!(
        ambiguous_error["code"], "auth_check_delayed",
        "{ambiguous_error}"
    );
    assert_eq!(
        ambiguous_error["retryable"],
        json!(true),
        "{ambiguous_error}"
    );

    let (st, after_ambiguous) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK, "{after_ambiguous}");
    assert_eq!(
        provider_check(&after_ambiguous, "claude")["loggedIn"],
        true,
        "an ambiguous 401 auth_check_delayed turn must not invalidate cached claude status: {after_ambiguous}"
    );
    assert_eq!(
        hit_count(&claude_hits),
        claude_probes_before_turn,
        "ambiguous 401 must not trigger an extra claude status probe"
    );
    assert_eq!(
        hit_count(&codex_hits),
        codex_probes_before,
        "ambiguous 401 must not trigger a codex status probe"
    );
    assert_eq!(
        provider_check(&after_ambiguous, "codex")["loggedIn"],
        true,
        "{after_ambiguous}"
    );

    fs::write(&claude_turn_mode, "expired\n").expect("claude expired turn mode");
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_idle(port, &sid, 1).await;
    let error = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|row| row["item"]["kind"] == "error")
        .map(|row| row["item"]["error"].clone())
        .unwrap_or_else(|| panic!("error item missing: {snap}"));
    assert_eq!(error["code"], "auth_required", "{error}");
    assert_eq!(error["retryable"], json!(false), "{error}");

    let (st, after) = http_req(port, Method::GET, "/api/setup/status", None).await;
    srv.shutdown().await;
    assert_eq!(st, StatusCode::OK, "{after}");
    assert_eq!(
        provider_check(&after, "claude")["loggedIn"],
        false,
        "an auth_required turn must make the next status read probe claude again: {after}"
    );
    assert!(
        hit_count(&claude_hits) > claude_probes_before_turn,
        "claude status was not probed again"
    );
    assert_eq!(
        hit_count(&codex_hits),
        codex_probes_before,
        "only the failing provider may be probed again"
    );
    assert_eq!(provider_check(&after, "codex")["loggedIn"], true, "{after}");
    let _ = fs::remove_dir_all(&root);
}
