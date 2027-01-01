#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server, spawn_server_with_isolated_discovery};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "turn-error-retryable-token-0123456789";
const SHORT_RETRY_DELAY: Duration = Duration::from_millis(10);
const HELD_RETRY_DELAY: Duration = Duration::from_secs(120);
const SETTLE_DEADLINE: Duration = Duration::from_secs(20);

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-retryable-{label}-{}-{seq}-{nanos}",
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

async fn failed_turn_error(label: &str, provider: &str, cli_stdout: &[&str]) -> Value {
    let root = unique_temp_dir(label);
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    for dir in [&lock_dir, &data_dir, &repo_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    fs::write(
        data_dir.join("settings.json"),
        json!({ "sessions": { "autoRetry": false } }).to_string(),
    )
    .expect("settings");
    let fake_cli = root.join(format!("fake-{provider}"));
    let lines: String = cli_stdout
        .iter()
        .map(|line| format!("printf '%s\\n' '{line}'\n"))
        .collect();
    write_executable(&fake_cli, &format!("#!/bin/sh\n{lines}exit 1\n"));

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
        instance_id: format!("turn-error-retryable-{label}"),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": provider,
            "text": "질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{label}: {created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_idle(port, &sid, 1).await;
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(snap["turns"][0]["status"], "failed", "{label}: {snap}");
    let errors: Vec<&Value> = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|row| row["item"]["kind"] == "error")
        .collect();
    assert_eq!(errors.len(), 1, "{label}: {snap}");
    errors[0]["item"]["error"].clone()
}

#[tokio::test]
async fn failed_turn_error_items_carry_retryable_by_whether_resending_can_succeed() {
    let auth = failed_turn_error(
        "auth",
        "claude",
        &[r#"{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired, please log in","session_id":"cl-auth-1","api_error_status":401}"#],
    )
    .await;
    assert_eq!(auth["code"], "auth_required", "{auth}");
    assert_eq!(
        auth["retryable"],
        json!(false),
        "an expired login fails again on resend, so the card must not offer retry: {auth}"
    );

    let limit = failed_turn_error(
        "limit",
        "codex",
        &[
            r#"{"type":"thread.started","thread_id":"cx-limit-1"}"#,
            r#"{"type":"turn.failed","error":{"message":"Rate limit reached for requests"}}"#,
        ],
    )
    .await;
    assert_eq!(limit["code"], "usage_limit_reached", "{limit}");
    assert_eq!(limit["retryable"], json!(false), "{limit}");

    let transient = failed_turn_error(
        "transient",
        "codex",
        &[
            r#"{"type":"thread.started","thread_id":"cx-transient-1"}"#,
            r#"{"type":"turn.failed","error":{"message":"Service temporarily unavailable"}}"#,
        ],
    )
    .await;
    assert_eq!(transient["code"], "network_error", "{transient}");
    assert!(
        transient["message"]
            .as_str()
            .is_some_and(|m| m.contains("Service temporarily unavailable")),
        "{transient}"
    );
    assert_eq!(
        transient["retryable"],
        json!(true),
        "a temporary outage may succeed on resend, so the card must offer retry: {transient}"
    );
    assert_eq!(transient["recoverable"], json!(true), "{transient}");
    assert_eq!(auth["recoverable"], json!(true), "{auth}");
}

struct Turn {
    status: String,
    error_code: String,
    retryable: Option<bool>,
}

struct Harness {
    root: PathBuf,
    srv: RunningServer,
}

impl Harness {
    async fn start(label: &str, retry_delay: Duration) -> Self {
        let root = unique_temp_dir(label);
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let empty_bin = root.join("empty-bin");
        for dir in [&lock_home, &data_dir, &home_dir, &empty_bin] {
            fs::create_dir_all(dir).expect("dir");
        }
        fs::write(
            data_dir.join("settings.json"),
            json!({ "sessions": { "autoRetry": true } }).to_string(),
        )
        .expect("settings");
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.2.0-test".to_string(),
            instance_id: format!("transient-retry-{label}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home_dir, empty_bin, true)
            .await
            .expect("spawn server");
        srv.set_test_session_auto_retry_delays(Some(vec![retry_delay]));
        Self { root, srv }
    }

    async fn run_turn(&self, provider: SupportedProvider, bin: PathBuf) -> Turn {
        self.srv.set_test_provider_bin(Some(bin));
        let repo_dir = self
            .root
            .join(format!("repo-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&repo_dir).expect("repo");
        let port = self.srv.port();
        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "질문",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let session_id = created["sessionId"].as_str().expect("sid").to_string();
        let deadline = tokio::time::Instant::now() + SETTLE_DEADLINE;
        loop {
            let (st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{session_id}/snapshot"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            let status = snap["turns"][0]["status"].as_str().unwrap_or("");
            let settled = !matches!(status, "" | "running" | "starting" | "queued")
                && snap["session"]["status"] == "idle";
            if settled || tokio::time::Instant::now() >= deadline {
                let error = snap["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|row| row["item"]["kind"] == "error")
                    .map(|row| row["item"]["error"].clone())
                    .unwrap_or_default();
                if !settled {
                    http_req(
                        port,
                        Method::POST,
                        &format!("/api/sessions/{session_id}/interrupt"),
                        Some(json!({})),
                    )
                    .await;
                }
                return Turn {
                    status: if settled { status } else { "still-running" }.to_string(),
                    error_code: error["code"].as_str().unwrap_or("").to_string(),
                    retryable: error["retryable"].as_bool(),
                };
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn finish(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct FailOnceCli {
    bin: PathBuf,
    calls: PathBuf,
}

impl FailOnceCli {
    fn write(dir: &Path, message: &str) -> Self {
        fs::create_dir_all(dir).expect("cli dir");
        let bin = dir.join("fake-provider");
        let calls = dir.join("calls");
        let failed = dir.join("failed-once");
        let error_text = dir.join("error.txt");
        let error_json = dir.join("error.json");
        fs::write(&error_text, format!("{message}\n")).expect("error text");
        fs::write(&error_json, Value::from(message).to_string()).expect("error json");
        let script = format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
if [ "${{1:-}}" = "acp" ] || [ "${{1:-}}" = "--no-memory" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id" ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"result":{{"hooks":[{{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false}},{{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}}]}}}}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/resume"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-s-1"}}}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
        echo 1 >> '{calls}'
        if [ ! -f '{failed}' ]; then
          : > '{failed}'
          printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32000,"message":%s}}}}\n' "$id" "$(cat '{error_json}')"
        else
          printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-s-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"recovered"}}}}}}}}\n'
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        fi ;;
      *'"method":"session/close"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        exit 0 ;;
    esac
  done
  exit 0
fi
echo 1 >> '{calls}'
if [ ! -f '{failed}' ]; then
  : > '{failed}'
  cat '{error_text}' >&2
  exit 1
fi
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
  printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"recovered"}}}}'
  exit 0
fi
printf '%s\n' '{{"type":"result","result":"recovered","session_id":"claude-s-1"}}'
"#,
            calls = calls.display(),
            failed = failed.display(),
            error_text = error_text.display(),
            error_json = error_json.display(),
        );
        fs::write(&bin, script).expect("write script");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        Self { bin, calls }
    }

    fn launches(&self) -> usize {
        fs::read_to_string(&self.calls)
            .map(|raw| raw.lines().count())
            .unwrap_or(0)
    }
}

#[tokio::test]
async fn real_overload_status_codes_are_retried_for_every_provider() {
    let harness = Harness::start("real", SHORT_RETRY_DELAY).await;
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for provider in SupportedProvider::ALL {
        for code in ["529", "503"] {
            let cli = FailOnceCli::write(
                &harness.root.join(format!("{}-{code}", provider.id())),
                &format!("API Error: {code} upstream error"),
            );
            let turn = harness.run_turn(provider, cli.bin.clone()).await;
            observed.push((provider.id(), code, turn.status, cli.launches()));
            expected.push((provider.id(), code, "completed".to_string(), 2));
        }
    }
    harness.finish().await;
    assert_eq!(observed, expected);
}

#[tokio::test]
async fn status_digits_inside_a_path_are_not_retried_for_any_provider() {
    let harness = Harness::start("path", HELD_RETRY_DELAY).await;
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for provider in SupportedProvider::ALL {
        let cli = FailOnceCli::write(
            &harness.root.join(provider.id()),
            "cannot open /srv/run-529/503 directory",
        );
        let turn = harness.run_turn(provider, cli.bin.clone()).await;
        observed.push((provider.id(), turn.status, cli.launches()));
        expected.push((provider.id(), "failed".to_string(), 1));
    }
    harness.finish().await;
    assert_eq!(observed, expected);
}

#[tokio::test]
async fn spawn_failure_is_not_retried_for_any_provider() {
    let harness = Harness::start("spawn", HELD_RETRY_DELAY).await;
    let missing = harness
        .root
        .join("tools 529 503 build")
        .join("missing-provider");
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for provider in SupportedProvider::ALL {
        let turn = harness.run_turn(provider, missing.clone()).await;
        observed.push((provider.id(), turn.status, turn.error_code, turn.retryable));
        expected.push((
            provider.id(),
            "failed".to_string(),
            "cli_spawn_failed".to_string(),
            Some(true),
        ));
    }
    harness.finish().await;
    assert_eq!(observed, expected);
}

fn write_codex_item_fail_once_cli(dir: &Path, item_line: &str) -> FailOnceCli {
    fs::create_dir_all(dir).expect("cli dir");
    let bin = dir.join("fake-codex");
    let calls = dir.join("calls");
    let failed = dir.join("failed-once");
    let item_file = dir.join("item.jsonl");
    fs::write(&item_file, format!("{item_line}\n")).expect("item jsonl");
    let script = format!(
        r#"#!/bin/sh
case " $* " in *" exec "*" - ") afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi ;; esac
echo 1 >> '{calls}'
if [ ! -f '{failed}' ]; then
  : > '{failed}'
  printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
  cat '{item_file}'
  printf '%s\n' '{{"type":"turn.failed","error":{{"message":"503 Service Unavailable"}}}}'
  exit 1
fi
printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"recovered"}}}}'
exit 0
"#,
        calls = calls.display(),
        failed = failed.display(),
        item_file = item_file.display(),
    );
    write_executable(&bin, &script);
    FailOnceCli { bin, calls }
}

#[tokio::test]
async fn codex_non_fatal_error_item_allows_transient_auto_retry() {
    let harness = Harness::start("codex-error-item", SHORT_RETRY_DELAY).await;
    let cli = write_codex_item_fail_once_cli(
        &harness.root.join("codex-warning"),
        r#"{"type":"item.completed","item":{"id":"e1","type":"error","message":"Falling back from WebSockets to HTTPS transport"}}"#,
    );
    let turn = harness
        .run_turn(SupportedProvider::Codex, cli.bin.clone())
        .await;
    let launches = cli.launches();
    harness.finish().await;
    assert_eq!(turn.status, "completed");
    assert_eq!(launches, 2);
}

#[tokio::test]
async fn codex_unknown_item_type_blocks_transient_auto_retry() {
    let harness = Harness::start("codex-unknown-item", SHORT_RETRY_DELAY).await;
    let cli = write_codex_item_fail_once_cli(
        &harness.root.join("codex-unknown"),
        r#"{"type":"item.completed","item":{"id":"u1","type":"future_tool_call"}}"#,
    );
    let turn = harness
        .run_turn(SupportedProvider::Codex, cli.bin.clone())
        .await;
    let launches = cli.launches();
    harness.finish().await;
    assert_eq!(turn.status, "failed");
    assert_eq!(launches, 1);
}
