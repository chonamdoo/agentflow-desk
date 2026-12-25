#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "fix-server-regression-token-0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-fix-server-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

fn make_config(lock_home: PathBuf, data_dir: PathBuf) -> Config {
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "test-fix-server".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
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
    let payload = body.map(|v| v.to_string().into_bytes()).unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("request");
    let res = sender.send_request(req).await.expect("send");
    let status = res.status();
    let bytes = res.into_body().collect().await.expect("body").to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, json)
}

async fn connect_ws(
    port: u16,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("header"),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    ws
}

async fn wait_for_turn_count_idle(port: u16, sid: &str, expected_turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (status, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let turns = snap["turns"].as_array().cloned().unwrap_or_default();
        if snap["session"]["status"] == "idle"
            && turns.len() >= expected_turns
            && turns.iter().all(|t| {
                matches!(
                    t["status"].as_str(),
                    Some("completed" | "failed" | "interrupted")
                )
            })
        {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session {sid} did not reach {expected_turns} settled turns: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test]
async fn stale_codex_model_pin_is_kept_and_unsupported_model_fails_without_fallback_retry() {
    let root = unique_temp_dir("stale-and-unsupported-model");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let calls_log = root.join("cli-calls.log");
    let fake_cli = root.join("fake-cli.sh");
    write_executable(
        &fake_cli,
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "{log}"
case "$*" in
  *"-m gpt-6.2-astra"*)
    printf '%s\n' "The 'gpt-6.2-astra' model is not supported when using Codex with a ChatGPT account." >&2
    exit 1
    ;;
  *"-m unsupported-live-model"*)
    printf '%s\n' "The 'unsupported-live-model' model is not supported when using Codex with a ChatGPT account." >&2
    exit 1
    ;;
esac
printf '%s\n' '{{"type":"thread.started","thread_id":"codex-thread-1"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"item_1","type":"agent_message","text":"ok-from-default"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":5,"output_tokens":5}}}}'
"#,
            log = calls_log.display()
        ),
    );

    let fresh_ts = chrono::Utc::now().to_rfc3339();
    fs::write(
        data_dir.join("provider-models-cache.json"),
        serde_json::to_string_pretty(&json!({
            "version": 2,
            "providers": {
                "codex": {
                    "provider": "codex",
                    "fingerprint": { "binaryPath": fake_cli.display().to_string(), "fileSizeBytes": 1, "mtimeUnixSecs": 1 },
                    "status": "live",
                    "fetchedAt": fresh_ts,
                    "models": [
                        { "id": "gpt-6-luna", "label": "GPT-6 Luna", "isDefault": true },
                        { "id": "gpt-5.6-luna", "label": "GPT-5.6 Luna" },
                        { "id": "unsupported-live-model", "label": "Unsupported Live Model" }
                    ]
                }
            }
        }))
        .expect("cache json"),
    )
    .expect("write cache");

    let isolated_home = root.join("isolated-home");
    let isolated_bin = root.join("isolated-bin");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (status, bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "displayName": "UI 디자인",
            "slug": "ui-design",
            "role": "designer",
            "agentHarness": "codex",
            "model": "gpt-6.2-astra"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bot_id = bot["bot"]["botId"]
        .as_str()
        .or_else(|| bot["botId"].as_str())
        .expect("botId")
        .to_string();

    let (status, session) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-6.2-astra",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid = session["sessionId"]
        .as_str()
        .or_else(|| session["session"]["id"].as_str())
        .or_else(|| session["id"].as_str())
        .expect("sid")
        .to_string();

    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "@UI 디자인 stale model check" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap1 = wait_for_turn_count_idle(port, &sid, 1).await;
    assert_eq!(snap1["turns"][0]["status"], "failed");
    let logged1 = fs::read_to_string(&calls_log).expect("read log 1");
    assert!(
        logged1.contains("-m gpt-6.2-astra"),
        "pinned model must not be silently stripped before launch: {logged1}"
    );
    assert_eq!(logged1.lines().count(), 1, "{logged1}");

    let (status, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "allowlist": [
                    { "provider": "codex", "model": "gpt-6.2-astra", "account": "default" },
                    { "provider": "codex", "model": "unsupported-live-model", "account": "default" },
                    { "provider": "codex", "model": "gpt-6-luna", "account": "default" },
                    { "provider": "codex", "model": "gpt-5.4", "account": "default" }
                ]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "provider": "codex", "model": "unsupported-live-model" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let calls_before_retry = fs::read_to_string(&calls_log).expect("log").lines().count();
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "session runtime unsupported model recovery" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap2 = wait_for_turn_count_idle(port, &sid, 2).await;
    assert_eq!(snap2["turns"][1]["status"], "failed");
    let new_calls: Vec<String> = fs::read_to_string(&calls_log)
        .expect("log 2")
        .lines()
        .skip(calls_before_retry)
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        new_calls.len(),
        1,
        "unsupported model must fail without silent fallback retry: {new_calls:?}"
    );
    assert!(new_calls[0].contains("-m unsupported-live-model"));

    let (status, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/bots/{bot_id}"),
        Some(json!({ "agentHarness": "codex", "model": "unsupported-live-model" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, session_bot_retry) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-6-luna",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid_bot = session_bot_retry["sessionId"]
        .as_str()
        .or_else(|| session_bot_retry["session"]["id"].as_str())
        .or_else(|| session_bot_retry["id"].as_str())
        .expect("sid_bot")
        .to_string();
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_bot}/messages"),
        Some(json!({ "input": { "text": "prior context seed message" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let _ = wait_for_turn_count_idle(port, &sid_bot, 1).await;

    let calls_before_bot_retry = fs::read_to_string(&calls_log).expect("log").lines().count();
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_bot}/messages"),
        Some(json!({ "input": { "text": "@UI 디자인 retry without stale bot pin" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap_bot = wait_for_turn_count_idle(port, &sid_bot, 2).await;
    assert_eq!(snap_bot["turns"][1]["status"], "failed");
    let bot_calls: Vec<String> = fs::read_to_string(&calls_log)
        .expect("log 3")
        .lines()
        .skip(calls_before_bot_retry)
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        bot_calls.len(),
        1,
        "bot unsupported model must fail without silent fallback retry: {bot_calls:?}"
    );
    assert!(bot_calls[0].contains("-m unsupported-live-model"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mention_honors_model_selection_and_preserves_failed_turn_history_and_attachments() {
    let root = unique_temp_dir("mention-precedence-and-delta");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let args_log = root.join("args.log");
    let prompts_dir = root.join("prompts");
    fs::create_dir_all(&prompts_dir).expect("prompts");
    let fake_cli = root.join("fake-cli.sh");
    write_executable(
        &fake_cli,
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "{log}"
idx=$(wc -l < "{log}" | tr -d ' ')
{{
  printf '%s\n' "$*"
  cat
}} > "{prompts}/prompt-${{idx}}.txt"
if [ "$1" = "exec" ] || [ "$2" = "exec" ]; then
  printf '%s\n' "The 'force-fail' model is not supported when using Codex with a ChatGPT account." >&2
  exit 1
fi
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-resume-1"}}'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-resume-1","result":"claude-ok","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#,
            log = args_log.display(),
            prompts = prompts_dir.display()
        ),
    );

    let isolated_home = root.join("isolated-home");
    let isolated_bin = root.join("isolated-bin");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (status, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "allowlist": [
                    { "provider": "claude", "model": "default", "account": "default" },
                    { "provider": "claude", "model": "opus", "account": "default" },
                    { "provider": "codex", "model": "force-fail", "account": "default" }
                ]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "displayName": "UI 디자인",
            "slug": "ui-design",
            "role": "designer",
            "agentHarness": "codex",
            "model": "force-fail"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, session) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "model": "default",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid = session["sessionId"]
        .as_str()
        .or_else(|| session["session"]["id"].as_str())
        .or_else(|| session["id"].as_str())
        .expect("sid")
        .to_string();

    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "야" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap1 = wait_for_turn_count_idle(port, &sid, 1).await;
    assert_eq!(snap1["turns"][0]["status"], "completed");
    assert_eq!(snap1["session"]["resumeToken"], "claude-resume-1");

    let png_1x1_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "@UI 디자인 버튼 겹침 수정해줘",
                "attachments": [{
                    "name": "overlap.png",
                    "mimeType": "image/png",
                    "dataBase64": png_1x1_b64
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap2 = wait_for_turn_count_idle(port, &sid, 2).await;
    assert_eq!(snap2["turns"][1]["status"], "failed");
    assert_eq!(snap2["session"]["resumeToken"], "claude-resume-1");

    let (status, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "provider": "claude", "model": "opus", "effort": "medium" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let calls_before_t3 = fs::read_to_string(&args_log).expect("log").lines().count();
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "지시한거 다시 실행해줘" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap3 = wait_for_turn_count_idle(port, &sid, 3).await;
    assert_eq!(snap3["turns"][2]["status"], "completed");

    let t3_prompt_idx = calls_before_t3 + 1;
    let t3_prompt = fs::read_to_string(prompts_dir.join(format!("prompt-{t3_prompt_idx}.txt")))
        .expect("t3 prompt");
    assert!(
        t3_prompt.contains("[Recent Session Activity Since Last Turn]"),
        "expected unseen activity delta in resumed prompt: {t3_prompt}"
    );
    assert!(
        t3_prompt.contains("@UI 디자인 버튼 겹침 수정해줘"),
        "expected failed turn prompt in delta: {t3_prompt}"
    );
    assert!(
        t3_prompt.contains("overlap.png"),
        "expected attachment metadata in delta: {t3_prompt}"
    );
    assert!(
        t3_prompt.contains("[Previous attempt failed: unsupported_model]"),
        "expected failure marker in delta: {t3_prompt}"
    );

    let calls_before_t4 = fs::read_to_string(&args_log).expect("log").lines().count();
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": { "text": "@UI 디자인 이번엔 모델 선택으로 실행해줘" },
            "modelSelection": {
                "provider": "claude",
                "model": "opus",
                "effort": "medium",
                "accountId": Value::Null
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap4 = wait_for_turn_count_idle(port, &sid, 4).await;
    assert_eq!(snap4["turns"][3]["status"], "completed");
    let t4_args = fs::read_to_string(&args_log)
        .expect("log")
        .lines()
        .nth(calls_before_t4)
        .expect("t4 args")
        .to_string();
    assert!(
        t4_args.contains("--model opus") && t4_args.contains("--effort medium"),
        "@mention turn must honor body.modelSelection: {t4_args}"
    );

    let calls_before_t5 = fs::read_to_string(&args_log).expect("log").lines().count();
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "@UI 디자인 세션 패치 모델 유지 확인" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap5 = wait_for_turn_count_idle(port, &sid, 5).await;
    assert_eq!(snap5["turns"][4]["status"], "completed");
    let t5_args = fs::read_to_string(&args_log)
        .expect("log")
        .lines()
        .nth(calls_before_t5)
        .expect("t5 args")
        .to_string();
    assert!(
        t5_args.contains("--model opus") && t5_args.contains("--effort medium"),
        "@mention turn without body.modelSelection must honor explicit patched session model: {t5_args}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn realtime_events_for_session_archive_bot_archive_conv_delete_and_github_disconnect() {
    let root = unique_temp_dir("realtime-events");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let init = af_desk_server::git_env::git_std_command()
        .args(["init", "-q"])
        .current_dir(&repo_dir)
        .status()
        .expect("git init");
    assert!(init.success());
    let cfg_name = af_desk_server::git_env::git_std_command()
        .args(["config", "user.name", "Test"])
        .current_dir(&repo_dir)
        .status()
        .expect("git config name");
    assert!(cfg_name.success());
    let cfg_email = af_desk_server::git_env::git_std_command()
        .args(["config", "user.email", "test@example.com"])
        .current_dir(&repo_dir)
        .status()
        .expect("git config email");
    assert!(cfg_email.success());
    let commit = af_desk_server::git_env::git_std_command()
        .args(["commit", "--allow-empty", "-q", "-m", "init"])
        .current_dir(&repo_dir)
        .status()
        .expect("git commit");
    assert!(commit.success());
    let wt_dir = root.join("wt-session-1");
    let wt_add = af_desk_server::git_env::git_std_command()
        .args([
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-test-1",
            wt_dir.to_str().expect("wt"),
        ])
        .current_dir(&repo_dir)
        .status()
        .expect("git worktree add");
    assert!(wt_add.success());

    let isolated_home = root.join("isolated-home");
    let isolated_bin = root.join("isolated-bin");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_ws_reconcile_interval(Some(Duration::from_secs(30)));
    let port = srv.port();

    let (status_spa_settings, _) = http_req(port, Method::GET, "/settings", None).await;
    assert_eq!(status_spa_settings, StatusCode::NOT_FOUND);
    let (status_spa_session, _) = http_req(port, Method::GET, "/sessions/demo", None).await;
    assert_eq!(status_spa_session, StatusCode::NOT_FOUND);
    let (status_spa_project, _) = http_req(port, Method::GET, "/projects/demo", None).await;
    assert_eq!(status_spa_project, StatusCode::NOT_FOUND);
    let (status_api_settings, _) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(status_api_settings, StatusCode::OK);

    let mut ws = connect_ws(port).await;
    let _ = ws.next().await.expect("hello").expect("ok");
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe");

    let (status, project) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Realtime Test",
            "path": repo_dir.display().to_string(),
            "kind": "github",
            "github": { "owner": "acme", "repo": "demo" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .expect("pid")
        .to_string();

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("db");
    let wt_dir = fs::canonicalize(&wt_dir).expect("canonical worktree");
    let wt_meta = fs::symlink_metadata(&wt_dir).expect("worktree metadata");
    let sid = af_desk_db::write::new_uuid();
    let created = af_desk_db::worktree_claims::CreatedWorktree {
        session_id: sid.clone(),
        project_id: pid.clone(),
        path: wt_dir.display().to_string(),
        fingerprint: af_desk_db::worktree_claims::worktree_fingerprint(&wt_dir, &wt_meta)
            .expect("worktree fingerprint"),
    };
    db.create_derived_session_with_worktree(
        &json!({
            "id": sid,
            "projectId": pid,
            "provider": "claude",
            "role": "agent",
            "cwd": wt_dir.display().to_string(),
            "worktreePath": wt_dir.display().to_string()
        }),
        None,
        None,
        af_desk_db::UsageInitiatorKind::Unknown,
        &created,
    )
    .expect("create desk-created worktree session");
    let (status, snap_check) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snap_check["session"]["startedBy"]["kind"], "user");
    assert_eq!(snap_check["session"]["workKey"], format!("session:{sid}"));
    assert_eq!(snap_check["session"]["scope"]["projectId"], pid);

    assert_eq!(
        db.get_session(&sid)
            .expect("created session")
            .worktree_path
            .as_deref(),
        wt_dir.to_str()
    );

    let archive_started = tokio::time::Instant::now();
    let fast_deadline = archive_started + Duration::from_millis(600);
    let archive_path = format!("/api/sessions/{sid}/archive");
    let sid_ws = sid.clone();
    let ((status, archived_resp), seen_session_archived) = tokio::join!(
        http_req(port, Method::POST, &archive_path, Some(json!({}))),
        async {
            while tokio::time::Instant::now() < fast_deadline {
                let remaining =
                    fast_deadline.saturating_duration_since(tokio::time::Instant::now());
                let Ok(Some(Ok(frame))) =
                    tokio::time::timeout(remaining.min(Duration::from_millis(200)), ws.next())
                        .await
                else {
                    continue;
                };
                let Ok(txt) = frame.to_text() else { continue };
                let Ok(msg) = serde_json::from_str::<Value>(txt) else {
                    continue;
                };
                if msg["type"] != "events" {
                    continue;
                }
                for ev in msg["events"].as_array().into_iter().flatten() {
                    if ev["type"].as_str() == Some("session.archived")
                        && ev["payload"]["sessionId"] == sid_ws
                    {
                        return true;
                    }
                }
            }
            false
        }
    );
    assert_eq!(status, StatusCode::OK);
    assert_eq!(archived_resp["session"]["id"], sid);
    assert!(archived_resp["session"]["archivedAt"].is_string());
    assert_eq!(archived_resp["worktree"]["status"], "removed");
    assert!(
        archived_resp["worktree"].get("unpushed").is_none(),
        "unpushed must be omitted when none: {}",
        archived_resp["worktree"]
    );
    assert!(archived_resp["seq"].as_i64().unwrap_or(0) > 0);
    assert!(
        seen_session_archived,
        "session.archived must push over WS immediately before reconcile ticker"
    );

    let (status, pm_first) = http_req(
        port,
        Method::POST,
        &format!("/api/orchestration/projects/{pid}/pm"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let first_pm_id = pm_first["session"]["id"]
        .as_str()
        .expect("pm id")
        .to_string();
    let (status, pm_fresh) = http_req(
        port,
        Method::POST,
        &format!("/api/orchestration/projects/{pid}/pm/start-fresh"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pm_fresh["archivedSessionId"], first_pm_id);

    let (status, bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({ "displayName": "Sync Bot", "slug": "sync-bot", "role": "assistant" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bot_id = bot["bot"]["botId"]
        .as_str()
        .or_else(|| bot["botId"].as_str())
        .expect("bot_id")
        .to_string();

    let conv_id = "conv-delete-realtime-1";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES (?1, ?2, 'Test', 1, 1)",
            [conv_id, bot_id.as_str()],
        )?;
        Ok(())
    })
    .expect("seed bot conversation");

    let (status, del_conv) = http_req(
        port,
        Method::DELETE,
        &format!("/api/bots/{bot_id}/conversations/{conv_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(del_conv["ok"], true);

    let mut seen_conv_deleted = false;
    let conv_deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while tokio::time::Instant::now() < conv_deadline && !seen_conv_deleted {
        let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_millis(150), ws.next()).await
        else {
            continue;
        };
        let Ok(txt) = frame.to_text() else { continue };
        let Ok(msg) = serde_json::from_str::<Value>(txt) else {
            continue;
        };
        if msg["type"] != "events" {
            continue;
        }
        for ev in msg["events"].as_array().into_iter().flatten() {
            if ev["type"].as_str() == Some("bot.chat.conversation_deleted")
                && ev["payload"]["botId"] == bot_id
                && ev["payload"]["conversationId"] == conv_id
            {
                seen_conv_deleted = true;
            }
        }
    }
    assert!(
        seen_conv_deleted,
        "missing immediate bot.chat.conversation_deleted WS event with 30s reconcile interval"
    );

    let (status, _) = http_req(port, Method::DELETE, &format!("/api/bots/{bot_id}"), None).await;
    assert_eq!(status, StatusCode::OK);

    let mut seen_bot_archived_action = false;
    let bot_deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while tokio::time::Instant::now() < bot_deadline && !seen_bot_archived_action {
        let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_millis(150), ws.next()).await
        else {
            continue;
        };
        let Ok(txt) = frame.to_text() else { continue };
        let Ok(msg) = serde_json::from_str::<Value>(txt) else {
            continue;
        };
        if msg["type"] != "events" {
            continue;
        }
        for ev in msg["events"].as_array().into_iter().flatten() {
            if ev["type"].as_str() == Some("bot.updated")
                && ev["payload"]["botId"] == bot_id
                && ev["payload"]["state"] == "archived"
                && ev["payload"]["action"] == "archived"
            {
                seen_bot_archived_action = true;
            }
        }
    }
    assert!(
        seen_bot_archived_action,
        "missing immediate bot.updated action=archived WS event with 30s reconcile interval"
    );

    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/disconnect-github"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut seen_project_updated_local = false;
    let proj_deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while tokio::time::Instant::now() < proj_deadline && !seen_project_updated_local {
        let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_millis(150), ws.next()).await
        else {
            continue;
        };
        let Ok(txt) = frame.to_text() else { continue };
        let Ok(msg) = serde_json::from_str::<Value>(txt) else {
            continue;
        };
        if msg["type"] != "events" {
            continue;
        }
        for ev in msg["events"].as_array().into_iter().flatten() {
            if ev["type"].as_str() == Some("project.updated")
                && ev["payload"]["project"]["id"] == pid
                && ev["payload"]["project"]["kind"] == "local"
            {
                seen_project_updated_local = true;
            }
        }
    }
    assert!(
        seen_project_updated_local,
        "missing immediate project.updated kind=local WS event with 30s reconcile interval"
    );

    let _ = ws.close(None).await;
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

async fn http_req_raw(
    port: u16,
    method: Method,
    path: &str,
) -> (StatusCode, Option<String>, Vec<u8>) {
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
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("request");
    let res = sender.send_request(req).await.expect("send");
    let status = res.status();
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let bytes = res.into_body().collect().await.expect("body").to_bytes();
    (status, content_type, bytes.to_vec())
}

#[tokio::test]
async fn file_only_message_retries_publish_once_across_races_and_restart() {
    let root = unique_temp_dir("file-replay");
    let data = root.join("data");
    for dir in ["lock", "home", "bin", "data", "a", "b"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    let calls = root.join("calls");
    let cli = root.join("provider");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
printf 'call\n' >> "{}"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"file-replay"}}'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"file-replay","result":"ok"}}'
"#,
            calls.display()
        ),
    );
    let start = || async {
        let srv = spawn_server_with_isolated_discovery(
            make_config(root.join("lock"), data.clone()),
            root.join("home"),
            root.join("bin"),
            true,
        )
        .await
        .unwrap();
        srv.set_test_provider_bin(Some(cli.clone()));
        srv
    };
    let srv = start().await;
    let create = |dir: &str| {
        http_req(
            srv.port(),
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude", "cwd": root.join(dir)
            })),
        )
    };
    let (st, a) = create("a").await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, b) = create("b").await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = a["sessionId"].as_str().unwrap();
    let other = b["sessionId"].as_str().unwrap();
    let attachments = |session: &str| data.join("chat-attachments/sessions").join(session);
    let count = || fs::read_dir(attachments(sid)).unwrap().count();
    let endpoint = format!("/api/sessions/{sid}/messages");
    let body = |id: &str| {
        json!({"input":{"clientMessageId":id,"attachments":[{
            "name":"eight.txt","mimeType":"text/plain","dataBase64":"YWJjZGVmZ2g="
        }]}})
    };
    let send = |port, id: &str| http_req(port, Method::POST, &endpoint, Some(body(id)));
    let mut invalid = body("bad");
    invalid["input"]["clientMessageId"] = json!(13);
    for route in ["messages", "queue"] {
        let (status, _) = http_req(
            srv.port(),
            Method::POST,
            &format!("/api/sessions/{other}/{route}"),
            Some(invalid.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!attachments(other).exists());
        assert!(!calls.exists());
    }
    let (a, b) = tokio::join!(send(srv.port(), "same"), send(srv.port(), "same"));
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{a:?} {b:?}");
    assert!(a.1["turnId"].is_string());
    assert_eq!(a.1["turnId"], b.1["turnId"]);
    assert_ne!(a.1["duplicate"] == true, b.1["duplicate"] == true);
    let snap = wait_for_turn_count_idle(srv.port(), sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "completed");
    assert_eq!(send(srv.port(), "same").await.1["duplicate"], true);
    assert_eq!(count(), 1);
    let file = fs::read_dir(attachments(sid))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(fs::read(&file).unwrap(), b"abcdefgh");
    srv.shutdown().await;
    let srv = start().await;
    let retry = send(srv.port(), "same").await;
    assert_eq!(retry.1["turnId"], a.1["turnId"]);
    assert_eq!(retry.1["duplicate"], true);
    assert_eq!(count(), 1);
    let db = DeskDb::open(&data.join("agentflow.db"), Some(&migrations_dir())).unwrap();
    assert_eq!(
        db.list_items(sid)
            .unwrap()
            .iter()
            .filter(|r| r.item["kind"] == "user_message")
            .count(),
        1
    );
    assert_eq!(fs::read_to_string(&calls).unwrap(), "call\n");
    let (status, snap) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{other}/snapshot"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!snap.to_string().contains("eight.txt"));
    assert!(!attachments(other).exists());
    let (status, independent) = send(srv.port(), "different").await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(independent["turnId"], a.1["turnId"]);
    let snap = wait_for_turn_count_idle(srv.port(), sid, 2).await;
    assert_eq!(snap["turns"].as_array().unwrap().len(), 2);
    assert_eq!(count(), 2);
    assert_eq!(fs::read_to_string(&calls).unwrap(), "call\ncall\n");
    let (st, _) = http_req(srv.port(), Method::POST, &endpoint, Some(invalid)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(count(), 2);
    let queue = format!("/api/sessions/{sid}/queue");
    let submit = || http_req(srv.port(), Method::POST, &queue, Some(body("queued")));
    let (a, b) = tokio::join!(submit(), submit());
    assert_eq!((a.0, b.0), (StatusCode::CREATED, StatusCode::CREATED));
    assert_eq!(a.1["message"]["id"], b.1["message"]["id"]);
    assert_eq!(a.1["messages"].as_array().unwrap().len(), 1);
    assert_eq!(count(), 3);
    assert!(
        fs::read_dir(attachments(sid))
            .unwrap()
            .all(|f| { fs::read(f.unwrap().path()).unwrap() == b"abcdefgh" })
    );
    assert_eq!(fs::read_to_string(&calls).unwrap(), "call\ncall\n");
    srv.shutdown().await;
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn image_attachments_ingested_across_create_message_steer_and_bot_handoff() {
    let root = unique_temp_dir("img-att-e2e");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let isolated_home = root.join("isolated-home");
    let isolated_bin = root.join("isolated-bin");
    let work_dir = root.join("ws");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    fs::create_dir_all(&work_dir).expect("ws");

    let claude_log = root.join("claude.log");
    let codex_log = root.join("codex.log");
    let fake_cli = root.join("fake-cli.sh");
    write_executable(
        &fake_cli,
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
flat=$(printf '%s ' "$@" | tr '\n' ' ')
if [ "$1" = "exec" ] || [ "$2" = "exec" ]; then
  printf '%s\n' "$flat" >> "{codex}"
  printf '%s\n' '{{"type":"thread.started","thread_id":"codex-att-1"}}'
  printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"codex saw image"}}}}'
else
  printf '%s\n' "$flat" >> "{claude}"
  printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-att-1"}}'
  printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-att-1","result":"claude saw image","usage":{{"input_tokens":10,"output_tokens":5}}}}'
fi
"#,
            claude = claude_log.display(),
            codex = codex_log.display(),
        ),
    );

    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3, 4, 5, 6, 7,
    ];
    let png_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes);

    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": work_dir.display().to_string(),
            "input": {
                "text": "첫 턴 이미지 확인",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "스크린샷 2026-12-04.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap1 = wait_for_turn_count_idle(port, &sid, 1).await;
    assert_eq!(snap1["turns"][0]["status"], "completed");

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let items_t1 = db.list_items(&sid).expect("items");
    let user_t1 = &items_t1[0].item;
    assert!(!user_t1.to_string().contains(&png_b64));
    let att1 = &user_t1["input"]["attachments"][0];
    assert_eq!(att1["type"], "image");
    assert_eq!(att1["mediaType"], "image/png");
    assert_eq!(att1["source"]["type"], "artifact");
    let artifact_id1 = att1["source"]["artifactId"].as_str().expect("artifactId");
    let saved_path1 = PathBuf::from(att1["path"].as_str().expect("saved path"));
    assert!(saved_path1.exists());
    assert_eq!(fs::read(&saved_path1).expect("read saved png"), png_bytes);

    let (art_status, art_ct, art_body) =
        http_req_raw(port, Method::GET, &format!("/api/artifacts/{artifact_id1}")).await;
    assert_eq!(art_status, StatusCode::OK);
    assert_eq!(art_ct.as_deref(), Some("image/png"));
    assert_eq!(art_body, png_bytes);

    let events_t1 = db.list_events_after(0, 1000).expect("events");
    for ev in &events_t1 {
        assert!(
            !ev.payload.to_string().contains(&png_b64),
            "events must never persist raw base64"
        );
    }

    let claude_t1_args = fs::read_to_string(&claude_log).expect("claude log");
    let att_parent = saved_path1
        .parent()
        .expect("att parent")
        .display()
        .to_string();
    assert!(
        claude_t1_args.contains(&format!("--add-dir {att_parent}")),
        "claude first turn must pass --add-dir: {claude_t1_args}"
    );
    assert!(
        claude_t1_args.contains(&saved_path1.display().to_string()),
        "claude first turn prompt must include saved path: {claude_t1_args}"
    );

    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/steer"),
        Some(json!({
            "input": {
                "text": "스티어 이미지 확인",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "steer.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap2 = wait_for_turn_count_idle(port, &sid, 2).await;
    assert_eq!(snap2["turns"][1]["status"], "completed");

    let items_t2 = db.list_items(&sid).expect("items t2");
    let steer_user = items_t2
        .iter()
        .find(|rec| rec.item["input"]["text"].as_str() == Some("스티어 이미지 확인"))
        .expect("steer user item");
    assert!(!steer_user.item.to_string().contains(&png_b64));
    let steer_path = PathBuf::from(
        steer_user.item["input"]["attachments"][0]["path"]
            .as_str()
            .expect("steer path"),
    );
    assert!(steer_path.exists());

    let (status, created_bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "displayName": "UI 디자인",
            "slug": "ui-design",
            "role": "designer",
            "agentHarness": "codex",
            "model": "default",
            "executionMode": "single_pass",
            "toolProfile": "read_only_explorer"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bot_id = created_bot["bot"]["botId"]
        .as_str()
        .or_else(|| created_bot["botId"].as_str())
        .expect("botId")
        .to_string();

    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "@UI 디자인 이 화면 더 직관적으로 개선해줘",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "handoff.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap3 = wait_for_turn_count_idle(port, &sid, 3).await;
    assert_eq!(snap3["turns"][2]["status"], "completed");

    let items_t3 = db.list_items(&sid).expect("items t3");
    let handoff_user = items_t3
        .iter()
        .find(|rec| {
            rec.item["input"]["text"]
                .as_str()
                .is_some_and(|t| t.contains("@UI 디자인"))
        })
        .expect("handoff user item");
    let handoff_path = handoff_user.item["input"]["attachments"][0]["path"]
        .as_str()
        .expect("handoff path");
    assert!(!handoff_user.item.to_string().contains(&png_b64));

    let codex_args = fs::read_to_string(&codex_log).expect("codex log");
    assert!(
        codex_args.contains(&format!("-i {handoff_path}")),
        "codex @bot handoff must receive -i <saved_png_path>: {codex_args}"
    );

    let (bot_hist_status, bot_hist) = http_req(
        port,
        Method::GET,
        &format!("/api/bots/{bot_id}/messages"),
        None,
    )
    .await;
    assert_eq!(bot_hist_status, StatusCode::OK);
    let bot_msgs = bot_hist["messages"].as_array().expect("bot messages");
    let bot_user_msg = bot_msgs
        .iter()
        .find(|m| m["role"].as_str() == Some("user"))
        .expect("bot user msg");
    let bot_user_content = bot_user_msg["content"].as_str().expect("bot user content");
    assert!(
        !bot_user_content.contains("[Attached files"),
        "bot_chat_messages.content must not leak raw [Attached files] block: {bot_user_content}"
    );
    assert!(
        !bot_user_content.contains(handoff_path),
        "bot_chat_messages.content must not leak raw disk path: {bot_user_content}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn queue_attachments_send_now_untracked_diff_and_bot_stop_work_end_to_end() {
    let root = std::env::temp_dir().join(format!("af-bplus-e2e-{}", uuid::Uuid::new_v4()));
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    let isolated_home = root.join("isolated-home");
    let isolated_bin = root.join("isolated-bin");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let git_init = af_desk_server::git_env::git_std_command()
        .args(["init", "-q"])
        .current_dir(&repo_dir)
        .status()
        .expect("git init");
    assert!(git_init.success());
    fs::write(repo_dir.join("README.md"), "# initial\n").expect("write readme");
    assert!(
        af_desk_server::git_env::git_std_command()
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "add",
                "README.md",
            ])
            .current_dir(&repo_dir)
            .status()
            .expect("git add")
            .success()
    );
    assert!(
        af_desk_server::git_env::git_std_command()
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-q",
                "-m",
                "init",
            ])
            .current_dir(&repo_dir)
            .status()
            .expect("git commit")
            .success()
    );
    fs::write(
        repo_dir.join("brand_new.txt"),
        "hello line 1\nhello line 2\n",
    )
    .expect("write untracked file");

    let fake_cli = root.join("fake-claude.sh");
    write_executable(
        &fake_cli,
        r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"claude-q-1"}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"claude-q-1","result":"steer reply ok","usage":{"input_tokens":5,"output_tokens":5}}'
"#,
    );

    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (diff_status, diff_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/diff"),
        Some(json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(diff_status, StatusCode::OK);
    let diff_files = diff_resp["files"].as_array().expect("diff files");
    let added = diff_files
        .iter()
        .find(|f| f["path"].as_str() == Some("brand_new.txt"))
        .expect("untracked new file must appear in uncommitted diff");
    assert_eq!(added["change"], "add");
    assert_eq!(added["additions"], 2);
    assert!(
        added["patch"]
            .as_str()
            .unwrap_or_default()
            .contains("+hello line 1")
    );

    let png_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 9, 8, 7];
    let png_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes);
    let (q_status, q_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({
            "input": {
                "text": "queued prompt",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "queued.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(q_status, StatusCode::CREATED);
    let q_msg_id = q_resp["message"]["id"]
        .as_str()
        .expect("queued msg id")
        .to_string();
    assert!(!q_resp.to_string().contains(&png_b64));
    assert_eq!(
        q_resp["message"]["input"]["attachments"][0]["type"],
        "image"
    );

    let (patch_status, patch_resp) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/queue/{q_msg_id}"),
        Some(json!({ "input": { "text": "edited queued prompt" } })),
    )
    .await;
    assert_eq!(patch_status, StatusCode::OK);
    assert_eq!(
        patch_resp["messages"][0]["input"]["attachments"][0]["type"],
        "image"
    );

    let (send_now_status, send_now_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/queue/{q_msg_id}/send-now"),
        None,
    )
    .await;
    assert_eq!(send_now_status, StatusCode::OK);
    assert_eq!(send_now_resp["ok"], true);
    let snap = wait_for_turn_count_idle(port, &sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "completed");

    let (bot_status, created_bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "displayName": "Stop Owner Bot",
            "role": "assistant"
        })),
    )
    .await;
    assert_eq!(bot_status, StatusCode::CREATED);
    let stop_bot_id = created_bot["bot"]["botId"]
        .as_str()
        .or_else(|| created_bot["botId"].as_str())
        .expect("botId");
    let default_conv_id = format!("conv-{stop_bot_id}");

    let (stop_status, stop_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/{stop_bot_id}/conversations/{default_conv_id}/stop"),
        None,
    )
    .await;
    assert_eq!(stop_status, StatusCode::OK);
    assert_eq!(stop_resp["ok"], true);
    assert_eq!(stop_resp["botId"], stop_bot_id);
    assert_eq!(stop_resp["conversationId"], default_conv_id);

    let (bad_stop_status, bad_stop_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/{stop_bot_id}/conversations/conv-foreign-owner/stop"),
        None,
    )
    .await;
    assert_eq!(bad_stop_status, StatusCode::NOT_FOUND);
    assert_eq!(bad_stop_resp["error"]["code"], "conversation_not_found");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn codex_default_model_unsupported_error_fails_without_fallback_retry() {
    let root = std::env::temp_dir().join(format!("af-codex-fb-{}", uuid::Uuid::new_v4()));
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    let isolated_home = root.join("isolated-home");
    let isolated_bin = root.join("isolated-bin");
    let work_dir = root.join("work");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    fs::create_dir_all(&work_dir).expect("work dir");

    let args_log = root.join("codex-args.log");
    let fake_cli = root.join("fake-codex-fallback.sh");
    write_executable(
        &fake_cli,
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
flat=$(printf '%s ' "$@" | tr '\n' ' ')
printf '%s\n' "$flat" >> "{log}"
case "$flat" in
  *"-m gpt-5.4"*)
    printf '%s\n' '{{"type":"thread.started","thread_id":"codex-fb-1"}}'
    printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"fallback model ok"}}}}'
    exit 0
    ;;
  *)
    printf '%s\n' '{{"type":"error","message":"The '\''gpt-6.2-sol'\'' model is not supported when using Codex with a ChatGPT account."}}'
    exit 1
    ;;
esac
"#,
            log = args_log.display(),
        ),
    );

    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "cwd": work_dir.display().to_string(),
            "input": { "text": "hello codex default" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_turn_count_idle(port, &sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "failed");

    let recorded = fs::read_to_string(&args_log).expect("read args log");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "unsupported model must not retry with fallback model: {recorded}"
    );
    assert!(!lines[0].contains("-m "));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn session_artifacts_bind_thread_and_item_without_rewriting_legacy_rows() {
    let root = unique_temp_dir("artifact-thread-item");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let isolated_home = root.join("home");
    let isolated_bin = root.join("bin");
    let work_dir = root.join("ws");
    fs::create_dir_all(&isolated_home).expect("isolated home");
    fs::create_dir_all(&isolated_bin).expect("isolated bin");
    fs::create_dir_all(&work_dir).expect("ws");

    let fake_cli = root.join("fake-cli.sh");
    write_executable(
        &fake_cli,
        r#"#!/bin/sh
cat >/dev/null
printf '%s\n' '{"type":"system","subtype":"init","session_id":"claude-art-1"}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"claude-art-1","result":"ok","usage":{"input_tokens":1,"output_tokens":1}}'
"#,
    );

    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, data_dir.clone()),
        isolated_home,
        isolated_bin,
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3, 4, 5, 6, 7,
    ];
    let png_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes);

    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": work_dir.display().to_string(),
            "input": {
                "text": "initial artifact turn",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "initial.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap1 = wait_for_turn_count_idle(port, &sid, 1).await;
    assert_eq!(snap1["turns"][0]["status"], "completed");

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, session_id, thread_id, item_id, created_at)
             VALUES ('art-legacy-3224', 'file', 'legacy.txt', 'text/plain', 'artifacts/legacy.txt', 1, ?1, NULL, NULL, '2026-12-01T00:00:00Z')",
            [&sid],
        )?;
        Ok(())
    })
    .expect("seed legacy artifact");

    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/steer"),
        Some(json!({
            "input": {
                "text": "followup artifact turn",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "followup.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap2 = wait_for_turn_count_idle(port, &sid, 2).await;
    assert_eq!(snap2["turns"][1]["status"], "completed");

    let (status, queued) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({
            "input": {
                "text": "queued artifact message",
                "attachments": [{
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "queued.png",
                    "source": { "type": "base64", "data": png_b64 }
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let queued_art_id = queued["message"]["input"]["attachments"][0]["source"]["artifactId"]
        .as_str()
        .expect("queued artifactId")
        .to_string();

    let items = db.list_items(&sid).expect("items");
    let initial_item = items
        .iter()
        .find(|rec| rec.item["input"]["text"].as_str() == Some("initial artifact turn"))
        .expect("initial user item");
    let followup_item = items
        .iter()
        .find(|rec| rec.item["input"]["text"].as_str() == Some("followup artifact turn"))
        .expect("followup user item");
    let initial_art_id = initial_item.item["input"]["attachments"][0]["source"]["artifactId"]
        .as_str()
        .expect("initial artifactId");
    let followup_art_id = followup_item.item["input"]["attachments"][0]["source"]["artifactId"]
        .as_str()
        .expect("followup artifactId");
    let initial_item_id = initial_item.item["id"].as_str().expect("initial item id");
    let followup_item_id = followup_item.item["id"].as_str().expect("followup item id");

    let (status1, list1) = http_req(
        port,
        Method::GET,
        &format!("/api/artifacts?sessionId={sid}"),
        None,
    )
    .await;
    assert_eq!(status1, StatusCode::OK);
    let (status2, list2) = http_req(
        port,
        Method::GET,
        &format!("/api/artifacts?sessionId={sid}"),
        None,
    )
    .await;
    assert_eq!(status2, StatusCode::OK);
    assert_eq!(list1, list2);

    let entries = list1.as_array().expect("artifacts array");
    let find_art = |id: &str| {
        entries
            .iter()
            .find(|entry| entry["id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("missing artifact {id}: {list1}"))
    };

    let initial_art = find_art(initial_art_id);
    assert_eq!(
        initial_art["threadId"].as_str(),
        Some(initial_item.thread_id.as_str())
    );
    assert_eq!(initial_art["itemId"].as_str(), Some(initial_item_id));

    let followup_art = find_art(followup_art_id);
    assert_eq!(
        followup_art["threadId"].as_str(),
        Some(followup_item.thread_id.as_str())
    );
    assert_eq!(followup_art["itemId"].as_str(), Some(followup_item_id));

    let queued_art = find_art(&queued_art_id);
    assert!(queued_art["threadId"].is_null());
    assert!(queued_art["itemId"].is_null());

    let legacy_art = find_art("art-legacy-3224");
    assert!(legacy_art["threadId"].is_null());
    assert!(legacy_art["itemId"].is_null());

    let (meta_status, meta) = http_req(
        port,
        Method::GET,
        &format!("/api/artifacts/{initial_art_id}/meta"),
        None,
    )
    .await;
    assert_eq!(meta_status, StatusCode::OK);
    assert_eq!(
        meta["threadId"].as_str(),
        Some(initial_item.thread_id.as_str())
    );
    assert_eq!(meta["itemId"].as_str(), Some(initial_item_id));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
