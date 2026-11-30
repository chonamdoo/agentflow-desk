#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::extract_cli_usage_snapshot;
use bytes::Bytes;
use chrono::Utc;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "usage-ledger-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start(future_reset: &str) -> Self {
        let root = std::env::temp_dir().join(format!("usage-ledger-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(root.join("data")),
                web_dir: None,
                migrations_dir: Some(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../../../app/apps/server/drizzle"),
                ),
                version: "usage-ledger-e2e".to_string(),
                instance_id: "usage-ledger-e2e".to_string(),
                headless_host: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-cli.sh");
        write_fake_cli(&cli, future_reset);
        server.set_test_provider_bin(Some(cli));
        Self { server, root }
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(conn);
        let bytes = body
            .map(|v| serde_json::to_vec(&v).expect("serialize"))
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
            .body(Full::new(Bytes::from(bytes)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, value)
    }

    async fn wait_session_idle(&self, session_id: &str, min_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (status, snap) = self
                    .request(
                        Method::GET,
                        &format!("/api/sessions/{session_id}/snapshot"),
                        None,
                    )
                    .await;
                assert_eq!(status, StatusCode::OK);
                let done_turns = snap["turns"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|t| {
                                t["status"] != "running"
                                    && t["status"] != "starting"
                                    && t["status"] != "queued"
                            })
                            .count()
                    })
                    .unwrap_or(0);
                if snap["session"]["status"] == "idle" && done_turns >= min_turns {
                    return snap;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("wait session idle")
    }

    async fn wait_bot_done(&self, bot_id: &str) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (status, chat) = self
                    .request(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(status, StatusCode::OK);
                if let Some(messages) = chat["messages"].as_array()
                    && messages
                        .iter()
                        .any(|m| m["role"] == "assistant" && m["content"] == "bot usage ok")
                {
                    return chat;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("wait bot done")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_fake_cli(path: &Path, future_reset: &str) {
    let future_unix = chrono::DateTime::parse_from_rfc3339(future_reset)
        .expect("valid reset timestamp")
        .timestamp();
    let script = format!(
        r#"#!/bin/sh
set -eu
case "$*" in
  *--output-format\ json*)
    case "$*" in
      *"claude-rate-limited"*)
        printf '%s\n' '{{"type":"rate_limit_event","rate_limit_info":{{"rateLimitType":"five_hour","status":"rejected","resetsAt":"{future_reset}"}}}}'
        printf '%s\n' '{{"type":"result","subtype":"error","is_error":true,"result":"API rate limit reached"}}'
        exit 1
        ;;
      *)
        printf '%s\n' '{{"type":"rate_limit_event","rate_limit_info":{{"rateLimitType":"five_hour","status":"allowed_warning","resetsAt":"{future_reset}","utilization":0.42}}}}'
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"claude-usage-s1","result":"claude usage ok","total_cost_usd":0.1234,"usage":{{"input_tokens":1000,"output_tokens":200,"cache_read_input_tokens":500,"cache_creation_input_tokens":100}},"modelUsage":{{"claude-sonnet-5-5":{{"inputTokens":1000,"outputTokens":200,"cacheReadInputTokens":500,"cacheCreationInputTokens":100}}}}}}'
        ;;
    esac
    ;;
  *exec*)
    case "$*" in
      *"bot-usage-turn"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-bot-t1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"bot-m1","type":"agent_message","text":"bot usage ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":600,"cached_input_tokens":100,"output_tokens":100,"reasoning_output_tokens":0}}}}'
        ;;
      *)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-sess-t1"}}'
        printf '%s\n' '{{"type":"token_count","rate_limits":{{"primary":{{"used_percent":35.5,"window_minutes":300,"resets_at":{future_unix}}},"secondary":{{"used_percent":12.0,"window_minutes":10080,"resets_at":{future_unix}}}}}}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"sess-m1","type":"agent_message","text":"codex usage ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":2000,"cached_input_tokens":1000,"output_tokens":500,"reasoning_output_tokens":100}}}}'
        ;;
    esac
    ;;
esac
"#
    );
    fs::write(path, script).expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

#[test]
fn parses_claude_codex_and_agy_cli_usage_snapshots() {
    let claude = concat!(
        r#"{"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"five_hour","status":"allowed_warning","resetsAt":"2026-11-30T18:00:00Z","utilization":0.64}}"#,
        "\n",
        r#"{"type":"result","subtype":"success","total_cost_usd":0.045,"usage":{"input_tokens":120,"output_tokens":30,"cache_read_input_tokens":40,"cache_creation_input_tokens":10},"modelUsage":{"claude-opus-5-5":{"inputTokens":120,"outputTokens":30}}}"#
    );
    let claude_snap = extract_cli_usage_snapshot("claude", claude).expect("claude snapshot");
    assert_eq!(claude_snap.input_tokens, 120);
    assert_eq!(claude_snap.output_tokens, 30);
    assert_eq!(claude_snap.cache_read_tokens, 40);
    assert_eq!(claude_snap.cache_write_tokens, 10);
    assert_eq!(claude_snap.reported_cost_usd, Some(0.045));
    assert_eq!(claude_snap.model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(claude_snap.rate_limits.len(), 1);
    assert_eq!(claude_snap.rate_limits[0].window_id, "5h");
    assert_eq!(claude_snap.rate_limits[0].status, "warning");
    assert_eq!(claude_snap.rate_limits[0].used_percent, Some(64.0));

    let codex = concat!(
        r#"{"type":"thread.started","thread_id":"t1"}"#,
        "\n",
        r#"{"type":"token_count","rate_limits":{"primary":{"used_percent":85.0,"window_minutes":300,"resets_at":1796061600},"secondary":{"used_percent":10.0,"window_minutes":10080,"resets_at":1796580000}}}"#,
        "\n",
        r#"{"type":"turn.completed","usage":{"input_tokens":1500,"cached_input_tokens":500,"output_tokens":300,"reasoning_output_tokens":50}}"#
    );
    let codex_snap = extract_cli_usage_snapshot("codex", codex).expect("codex snapshot");
    assert_eq!(codex_snap.input_tokens, 1000);
    assert_eq!(codex_snap.cache_read_tokens, 500);
    assert_eq!(codex_snap.output_tokens, 300);
    assert_eq!(codex_snap.reasoning_tokens, 50);
    assert_eq!(codex_snap.reported_cost_usd, None);
    assert_eq!(codex_snap.rate_limits.len(), 2);
    assert_eq!(codex_snap.rate_limits[0].window_id, "5h");
    assert_eq!(codex_snap.rate_limits[0].status, "warning");
    assert_eq!(codex_snap.rate_limits[1].window_id, "weekly");
    assert_eq!(codex_snap.rate_limits[1].status, "ok");

    let agy = r#"{"model":"gemini-4-neon","response":{"usageMetadata":{"promptTokenCount":900,"candidatesTokenCount":150,"cachedContentTokenCount":300,"thoughtsTokenCount":40}}}"#;
    let agy_snap = extract_cli_usage_snapshot("agy", agy).expect("agy snapshot");
    assert_eq!(agy_snap.model.as_deref(), Some("gemini-4-neon"));
    assert_eq!(agy_snap.input_tokens, 600);
    assert_eq!(agy_snap.output_tokens, 150);
    assert_eq!(agy_snap.cache_read_tokens, 300);
    assert_eq!(agy_snap.reasoning_tokens, 40);
}

#[tokio::test]
async fn live_session_and_bot_turns_record_usage_ledger_and_rate_limits_automatically() {
    let future_reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&future_reset).await;
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let (status, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "UsageProj", "path": repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"].as_str().expect("project id").to_string();

    let (status, claude_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "claude-ok" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{claude_sess}");
    let claude_sid = claude_sess["sessionId"].as_str().expect("claude sid").to_string();
    let claude_snap = fx.wait_session_idle(&claude_sid, 1).await;
    assert_eq!(claude_snap["turns"][0]["status"], "completed");

    let (status, rl_turn) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{claude_sid}/messages"),
            Some(json!({ "text": "claude-rate-limited" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rl_turn}");
    let claude_snap_after = fx.wait_session_idle(&claude_sid, 2).await;
    assert_eq!(claude_snap_after["turns"][1]["status"], "failed");

    let (status, codex_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "codex",
                "model": "gpt-5.4",
                "input": { "text": "codex-ok" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{codex_sess}");
    let codex_sid = codex_sess["sessionId"].as_str().expect("codex sid").to_string();
    let codex_snap = fx.wait_session_idle(&codex_sid, 1).await;
    assert_eq!(codex_snap["turns"][0]["status"], "completed");

    let (status, created_bot) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "usage-bot",
                "slug": "usage-bot",
                "displayName": "Usage Bot",
                "agentHarness": "codex",
                "model": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created_bot}");

    let (status, bot_msg) = fx
        .request(
            Method::POST,
            "/api/bots/usage-bot/messages",
            Some(json!({ "content": "bot-usage-turn" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{bot_msg}");
    fx.wait_bot_done("usage-bot").await;

    let (status, report) = fx
        .request(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["totals"]["turns"], 3, "{report}");
    assert_eq!(report["totals"]["inputTokens"], 2500, "{report}");
    assert_eq!(report["totals"]["outputTokens"], 800, "{report}");
    assert_eq!(report["totals"]["cacheReadTokens"], 1600, "{report}");
    assert_eq!(report["totals"]["cacheWriteTokens"], 100, "{report}");
    assert_eq!(report["totals"]["reasoningTokens"], 100, "{report}");
    assert_eq!(report["totals"]["totalTokens"], 5100, "{report}");
    let total_cost = report["totals"]["costUsd"].as_f64().expect("costUsd");
    assert!(
        (total_cost - 0.136425).abs() < 1e-6,
        "expected reported+estimated cost 0.136425, got {total_cost}"
    );

    let (status, breakdown) = fx
        .request(
            Method::POST,
            "/api/usage/breakdown",
            Some(json!({ "groupBy": "provider", "from": today, "to": today })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{breakdown}");
    assert_eq!(breakdown["totals"]["turns"], 3, "{breakdown}");
    let buckets = breakdown["buckets"].as_array().expect("buckets");
    assert_eq!(buckets.len(), 2, "{breakdown}");
    assert!(buckets.iter().any(|b| b["key"] == "claude" && b["totals"]["turns"] == 1));
    assert!(buckets.iter().any(|b| {
        b["key"] == "codex"
            && b["totals"]["turns"] == 2
            && b["totals"]["costUsd"].as_f64().unwrap_or(0.0) > 0.01
    }));

    let (status, limits) = fx.request(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(status, StatusCode::OK, "{limits}");
    let windows = limits["windows"].as_array().expect("windows");
    let claude_5h = windows
        .iter()
        .find(|w| w["provider"] == "claude" && w["windowId"] == "5h")
        .expect("claude 5h window");
    assert_eq!(claude_5h["status"], "limited", "{claude_5h}");
    assert_eq!(claude_5h["usedPercent"], 42.0, "{claude_5h}");
    assert_eq!(claude_5h["accountId"], "default:claude");

    let codex_5h = windows
        .iter()
        .find(|w| w["provider"] == "codex" && w["windowId"] == "5h")
        .expect("codex 5h window");
    assert_eq!(codex_5h["status"], "ok", "{codex_5h}");
    assert_eq!(codex_5h["usedPercent"], 35.5, "{codex_5h}");
    assert_eq!(codex_5h["accountId"], "default:codex");

    let codex_weekly = windows
        .iter()
        .find(|w| w["provider"] == "codex" && w["windowId"] == "weekly")
        .expect("codex weekly window");
    assert_eq!(codex_weekly["status"], "ok", "{codex_weekly}");
    assert_eq!(codex_weekly["usedPercent"], 12.0, "{codex_weekly}");

    let (status, claude_sess_usage) = fx
        .request(Method::GET, &format!("/api/usage/sessions/{claude_sid}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{claude_sess_usage}");
    assert_eq!(claude_sess_usage["turns"], 1);
    assert_eq!(claude_sess_usage["totals"]["totalTokens"], 1800);
    assert_eq!(claude_sess_usage["totals"]["costUsd"], 0.1234);

    let (status, codex_sess_usage) = fx
        .request(Method::GET, &format!("/api/usage/sessions/{codex_sid}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{codex_sess_usage}");
    assert_eq!(codex_sess_usage["turns"], 1);
    assert_eq!(codex_sess_usage["totals"]["totalTokens"], 2600);
    let codex_cost = codex_sess_usage["totals"]["costUsd"].as_f64().expect("codex cost");
    assert!(
        (codex_cost - 0.01025).abs() < 1e-6,
        "expected estimated codex cost 0.01025, got {codex_cost}"
    );

    let (status, bot_sess_usage) = fx
        .request(Method::GET, "/api/usage/sessions/bot:usage-bot", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{bot_sess_usage}");
    assert_eq!(bot_sess_usage["turns"], 1);
    assert_eq!(bot_sess_usage["totals"]["totalTokens"], 700);
    let bot_cost = bot_sess_usage["totals"]["costUsd"].as_f64().expect("bot cost");
    assert!(
        (bot_cost - 0.002775).abs() < 1e-6,
        "expected estimated bot cost 0.002775, got {bot_cost}"
    );

    fx.finish().await;
}
