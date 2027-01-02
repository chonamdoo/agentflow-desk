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
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "usage-ledger-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);
const SHOP_PHONE: &str = "cds_usage-ledger-shop-phone-0123456789abcdef";
const OPEN_PHONE: &str = "cds_usage-ledger-open-phone-0123456789abcdef";

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start(future_reset: &str) -> Self {
        let root = std::env::temp_dir().join(format!("usage-ledger-{}", uuid::Uuid::new_v4()));
        Self::launch(root, future_reset, 0).await
    }

    async fn restart(self, future_reset: &str) -> Self {
        self.server.shutdown().await;
        Self::launch(self.root, future_reset, 0).await
    }

    async fn restart_on_same_port(self, future_reset: &str) -> Self {
        let port = self.server.port();
        self.server.shutdown().await;
        Self::launch(self.root, future_reset, port).await
    }

    async fn launch(root: PathBuf, future_reset: &str, port: u16) -> Self {
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        let server = spawn_server(
            Config {
                port,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(root.join("data")),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "usage-ledger-e2e".to_string(),
                instance_id: "usage-ledger-e2e".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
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

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.request_as(TOKEN, method, path, body).await
    }

    async fn completed_room_usage(&self, room_id: &str, turns: i64) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, usage) = self
                    .request(
                        Method::GET,
                        &format!("/api/usage/sessions/room:{room_id}"),
                        None,
                    )
                    .await;
                if st == StatusCode::OK && usage["turns"].as_i64().unwrap_or(0) >= turns {
                    let (status, room) = self
                        .request(Method::GET, &format!("/api/rooms/{room_id}"), None)
                        .await;
                    assert_eq!(status, StatusCode::OK, "{room}");
                    if room["state"] == "COMPLETED" {
                        break usage;
                    }
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("room completion and usage")
    }

    async fn request_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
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
            .header("authorization", format!("Bearer {token}"));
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
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
case "$*" in
  *--output-format\ stream-json*|*--output-format\ json*)
    case "$*" in
      *"claude-model-usage-only"*)
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"claude-mu-1","result":"claude model usage ok","total_cost_usd":0.05,"usage":{{"input_tokens":0,"output_tokens":0}},"modelUsage":{{"claude-sonnet-5-5":{{"inputTokens":400,"outputTokens":100,"cacheReadInputTokens":50,"cacheCreationInputTokens":25}}}}}}'
        ;;
      *"claude-rate-limited"*)
        printf '%s\n' '{{"type":"rate_limit_event","rate_limit_info":{{"rateLimitType":"five_hour","status":"rejected","resetsAt":"{future_reset}"}}}}'
        printf '%s\n' '{{"type":"result","subtype":"error","is_error":true,"result":"API rate limit reached"}}'
        exit 1
        ;;
      *"agy-thinking-turn"*)
        printf '%s\n' '{{"model":"gemini-4-neon","response":{{"usageMetadata":{{"promptTokenCount":900,"candidatesTokenCount":150,"cachedContentTokenCount":300,"thoughtsTokenCount":40}}}},"result":"agy thinking ok"}}'
        ;;
      *)
        printf '%s\n' '{{"type":"rate_limit_event","rate_limit_info":{{"rateLimitType":"five_hour","status":"allowed_warning","resetsAt":"{future_reset}","utilization":0.42}}}}'
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"claude-usage-s1","result":"claude usage ok","total_cost_usd":0.1234,"usage":{{"input_tokens":1000,"output_tokens":200,"cache_read_input_tokens":500,"cache_creation_input_tokens":100}},"modelUsage":{{"claude-sonnet-5-5":{{"inputTokens":1000,"outputTokens":200,"cacheReadInputTokens":500,"cacheCreationInputTokens":100}}}}}}'
        ;;
    esac
    ;;
  *exec*)
    case "$*" in
      *"session-bot-mention"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-bot-sess"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"bot-m2","type":"agent_message","text":"session bot mention ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":450,"cached_input_tokens":50,"output_tokens":75,"reasoning_output_tokens":0}}}}'
        ;;
      *"codex-long-output"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-long-t1"}}'
        pad=$(printf '%01024d' 0)
        i=0
        while [ "$i" -lt 1200 ]; do
          printf '{{"type":"item.completed","item":{{"id":"pad-%s","type":"command_execution","command":"echo %s"}}}}\n' "$i" "$pad"
          i=$((i + 1))
        done
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"long-m1","type":"agent_message","text":"long output ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":300,"cached_input_tokens":0,"output_tokens":50,"reasoning_output_tokens":10}}}}'
        ;;
      *"codex-resume-turn-2"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-sess-t1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"sess-m2","type":"agent_message","text":"codex resume ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":2800,"cached_input_tokens":1200,"output_tokens":650,"reasoning_output_tokens":150}}}}'
        ;;
      *"codex-interrupt-t1"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-int-t1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"ci1","type":"agent_message","text":"part 1"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":80,"cached_input_tokens":0,"output_tokens":20}}}}'
        ;;
      *"codex-interrupt-t3"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-int-t1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"ci3","type":"agent_message","text":"resumed after cancel"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":120,"cached_input_tokens":0,"output_tokens":40}}}}'
        ;;
      *"codex-interrupt-t2"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-int-t1"}}'
        printf '%s\n' '{{"type":"token_count","info":{{"last_token_usage":{{"input_tokens":30,"cached_input_tokens":0,"output_tokens":10}}}}}}'
        /bin/sleep 5
        ;;
      *"queue-first-slow"*)
        /bin/sleep 0.15
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-q-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"q1","type":"agent_message","text":"first queued reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":50,"cached_input_tokens":0,"output_tokens":10}}}}'
        ;;
      *"queue-second-followup"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-q-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"q2","type":"agent_message","text":"second queued reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":90,"cached_input_tokens":0,"output_tokens":20}}}}'
        ;;
      *"agy-thinking-turn"*)
        printf '%s\n' '{{"model":"gemini-4-neon","response":{{"usageMetadata":{{"promptTokenCount":900,"candidatesTokenCount":150,"cachedContentTokenCount":300,"thoughtsTokenCount":40}}}},"result":"agy thinking ok"}}'
        ;;
      *"room-fail-pass"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-room-fail"}}'
        printf '%s\n' '{{"type":"token_count","rate_limits":{{"primary":{{"used_percent":91.0,"window_minutes":300,"resets_at":{future_unix}}}}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":250,"cached_input_tokens":50,"output_tokens":40,"reasoning_output_tokens":0}}}}'
        exit 1
        ;;
      *"room-drill-topic"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-room-drill"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"room-m1","type":"agent_message","text":"<rewritten_prompt>deep room task</rewritten_prompt>"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":400,"cached_input_tokens":100,"output_tokens":80,"reasoning_output_tokens":0}}}}'
        ;;
      *"deep room task"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-room-drill-p2"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"room-m2","type":"agent_message","text":"room deep drill ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":500,"cached_input_tokens":100,"output_tokens":90,"reasoning_output_tokens":0}}}}'
        ;;
      *"room-single-topic"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"codex-room-single"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"room-s1","type":"agent_message","text":"room single ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":350,"cached_input_tokens":50,"output_tokens":70,"reasoning_output_tokens":0}}}}'
        ;;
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
  acp\ --stdio\ --process-per-session*)
    while IFS= read -r line; do
      id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
      case "$line" in
        *'"method":"initialize"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}
' "$id" ;;
        *'"method":"session/new"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-usage-1","modes":{{"availableModes":[{{"id":"default"}},{{"id":"plan"}}]}},"models":{{"currentModelId":"gemini-4-neon"}}}}}}\n' "$id" ;;
        *'"method":"session/set_mode"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"modeId":"plan"}}}}
' "$id" ;;
        *'"method":"session/set_config_option"'*)
          case "$line" in
            *'"configId":"mode"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"mode","currentValue":"plan"}}]}}}}
' "$id" ;;
            *) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id" ;;
          esac ;;
        *'"method":"session/set_model"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id" ;;
        *'"method":"session/prompt"'*)
          printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-usage-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy thinking ok"}}}}}}}}
'
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":55940,"outputTokens":3745,"thoughtTokens":2699,"cachedReadTokens":100849,"cachedWriteTokens":0}}}}}}
' "$id" ;;
        *'"method":"session/close"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id"
          exit 0 ;;
      esac
    done
    ;;
esac
"#
    );
    fs::write(path, script).expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

#[test]
fn claude_optional_statusline_percentages_preserve_units_and_missing_observations() {
    let event = r#"{"rate_limits":{"five_hour":{"used_percentage":0.5,"resets_at":1893456000},"seven_day":{"used_percentage":100}}}"#;
    let snap = extract_cli_usage_snapshot("claude", event).expect("quota observation");
    assert_eq!(snap.rate_limits.len(), 2);
    let short = &snap.rate_limits[0];
    assert_eq!(short.window_id, "5h");
    assert_eq!(short.used_percent, Some(0.5));
    assert_eq!(short.resets_at.as_deref(), Some("2030-01-01T00:00:00Z"));
    assert_eq!(snap.rate_limits[1].window_id, "weekly");
    assert_eq!(snap.rate_limits[1].status, "limited");
    let partial = r#"{"rate_limits":{"five_hour":{"used_percentage":0},"seven_day":{"used_percentage":null}}}"#;
    let snap = extract_cli_usage_snapshot("claude", partial).expect("partial quota");
    assert_eq!(snap.rate_limits[0].used_percent, Some(0.0));
    assert_eq!(snap.rate_limits[1].used_percent, None);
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
        r#"{"type":"turn.completed","usage":{"input_tokens":1500,"cached_input_tokens":500,"cache_write_input_tokens":300,"output_tokens":300,"reasoning_output_tokens":50}}"#
    );
    let codex_snap = extract_cli_usage_snapshot("codex", codex).expect("codex snapshot");
    assert_eq!(codex_snap.input_tokens, 1000);
    assert_eq!(codex_snap.cache_write_tokens, 300);
    assert_eq!(codex_snap.cache_read_tokens, 500);
    assert_eq!(codex_snap.output_tokens, 300);
    assert_eq!(codex_snap.reasoning_tokens, 50);
    assert_eq!(codex_snap.reported_cost_usd, None);
    assert_eq!(codex_snap.rate_limits.len(), 2);
    assert_eq!(codex_snap.rate_limits[0].window_id, "5h");
    assert_eq!(codex_snap.rate_limits[0].status, "warning");
    assert_eq!(codex_snap.rate_limits[1].window_id, "weekly");
    assert_eq!(codex_snap.rate_limits[1].status, "ok");

    let codex = r#"{"method":"account/rateLimits/updated","params":{"rateLimits":{"rateLimitReachedType":"workspace_member_credits_depleted","primary":{"usedPercent":100,"windowDurationMins":300},"secondary":{"usedPercent":12,"windowDurationMins":10080}}}}"#;
    let codex = extract_cli_usage_snapshot("codex", codex).expect("account limit update");
    assert!(
        codex
            .rate_limits
            .iter()
            .any(|w| w.window_id == "account" && w.status == "restricted")
    );
    assert!(
        codex
            .rate_limits
            .iter()
            .any(|w| w.window_id == "weekly" && w.status == "ok" && w.used_percent == Some(12.0))
    );
    let sparse = r#"{"method":"account/rateLimits/updated","params":{"rateLimits":{"rateLimitReachedType":null,"secondary":{"usedPercent":38,"windowDurationMins":10080}}}}"#;
    let sparse = extract_cli_usage_snapshot("codex", sparse).expect("sparse weekly update");
    assert_eq!(sparse.rate_limits.len(), 1);
    assert_eq!(sparse.rate_limits[0].window_id, "weekly");
    let claude =
        r#"{"rate_limits_available":true,"rate_limits":{"seven_day":{"utilization":0.75}}}"#;
    let claude = extract_cli_usage_snapshot("claude", claude).expect("weekly plan observation");
    assert_eq!(claude.rate_limits[0].used_percent, Some(0.75));

    let agy = r#"{"model":"gemini-4-neon","response":{"usageMetadata":{"promptTokenCount":900,"candidatesTokenCount":150,"cachedContentTokenCount":300,"thoughtsTokenCount":40}}}"#;
    let agy_snap = extract_cli_usage_snapshot("agy", agy).expect("agy snapshot");
    assert_eq!(agy_snap.model.as_deref(), Some("gemini-4-neon"));
    assert_eq!(agy_snap.input_tokens, 600);
    assert_eq!(agy_snap.output_tokens, 150);
    assert_eq!(agy_snap.cache_read_tokens, 300);
    assert_eq!(agy_snap.reasoning_tokens, 40);

    let claude_mu = r#"{"type":"result","subtype":"success","total_cost_usd":0.05,"usage":{"input_tokens":0,"output_tokens":0},"modelUsage":{"claude-sonnet-5-5":{"inputTokens":400,"outputTokens":100,"cacheReadInputTokens":50,"cacheCreationInputTokens":25}}}"#;
    let claude_mu_snap =
        extract_cli_usage_snapshot("claude", claude_mu).expect("claude modelUsage");
    assert_eq!(claude_mu_snap.input_tokens, 400);
    assert_eq!(claude_mu_snap.output_tokens, 100);
    assert_eq!(claude_mu_snap.cache_read_tokens, 50);
    assert_eq!(claude_mu_snap.cache_write_tokens, 25);
    assert_eq!(claude_mu_snap.reported_cost_usd, Some(0.05));

    let agy_stream = concat!(
        r#"{"type":"step_update","usage":{"input_tokens":120,"output_tokens":30,"cache_read_tokens":20,"thinking_tokens":10}}"#,
        "\n",
        r#"{"type":"result","model":"gemini-4-neon","result":{"usage":{"input_tokens":200,"output_tokens":60,"cache_read_tokens":40,"thinking_tokens":15}}}"#
    );
    let agy_stream_snap =
        extract_cli_usage_snapshot("agy", agy_stream).expect("agy stream snapshot");
    assert_eq!(agy_stream_snap.input_tokens, 200);
    assert_eq!(agy_stream_snap.output_tokens, 60);
    assert_eq!(agy_stream_snap.cache_read_tokens, 40);
    assert_eq!(agy_stream_snap.reasoning_tokens, 15);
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
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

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
    let claude_sid = claude_sess["sessionId"]
        .as_str()
        .expect("claude sid")
        .to_string();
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
    let codex_sid = codex_sess["sessionId"]
        .as_str()
        .expect("codex sid")
        .to_string();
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
    assert_eq!(report["totals"]["totalTokens"], 5000, "{report}");
    assert_eq!(
        report["totals"]["displayOutputTokens"], report["totals"]["outputTokens"],
        "{report}"
    );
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
    assert!(
        buckets
            .iter()
            .any(|b| b["key"] == "claude" && b["totals"]["turns"] == 1)
    );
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
        .request(
            Method::GET,
            &format!("/api/usage/sessions/{claude_sid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{claude_sess_usage}");
    assert_eq!(claude_sess_usage["turns"], 1);
    assert_eq!(claude_sess_usage["totals"]["totalTokens"], 1800);
    assert_eq!(claude_sess_usage["totals"]["costUsd"], 0.1234);

    let (status, codex_sess_usage) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/{codex_sid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{codex_sess_usage}");
    assert_eq!(codex_sess_usage["turns"], 1);
    assert_eq!(codex_sess_usage["totals"]["totalTokens"], 2500);
    let codex_cost = codex_sess_usage["totals"]["costUsd"]
        .as_f64()
        .expect("codex cost");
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
    let bot_cost = bot_sess_usage["totals"]["costUsd"]
        .as_f64()
        .expect("bot cost");
    assert!(
        (bot_cost - 0.002775).abs() < 1e-6,
        "expected estimated bot cost 0.002775, got {bot_cost}"
    );

    assert!(
        report["byProject"].as_array().is_some_and(|arr| arr
            .iter()
            .any(|b| b["key"] == "unassigned" && b["label"] == "홈 · 봇")),
        "expected unassigned project bucket in {report}"
    );

    let (status, bad_tz) = fx
        .request(Method::GET, "/api/usage/report?tzOffsetMinutes=999", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_tz}");

    let (status, _) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{codex_sid}/messages"),
            Some(json!({ "text": "codex-resume-turn-2" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let codex_snap_2 = fx.wait_session_idle(&codex_sid, 2).await;
    assert_eq!(codex_snap_2["turns"][1]["status"], "completed");

    let (status, codex_after_resume) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/{codex_sid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{codex_after_resume}");
    assert_eq!(codex_after_resume["turns"], 2, "{codex_after_resume}");
    assert_eq!(
        codex_after_resume["totals"]["inputTokens"], 1600,
        "{codex_after_resume}"
    );
    assert_eq!(
        codex_after_resume["totals"]["cacheReadTokens"], 1200,
        "{codex_after_resume}"
    );
    assert_eq!(
        codex_after_resume["totals"]["outputTokens"], 650,
        "{codex_after_resume}"
    );
    assert_eq!(
        codex_after_resume["totals"]["reasoningTokens"], 150,
        "{codex_after_resume}"
    );
    assert_eq!(
        codex_after_resume["totals"]["totalTokens"], 3450,
        "{codex_after_resume}"
    );

    let (status, _) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{codex_sid}/messages"),
            Some(json!({ "text": "@usage-bot session-bot-mention" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let codex_snap_3 = fx.wait_session_idle(&codex_sid, 3).await;
    assert_eq!(codex_snap_3["turns"][2]["status"], "completed");

    let (status, codex_with_bot) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/{codex_sid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{codex_with_bot}");
    assert_eq!(codex_with_bot["turns"], 3, "{codex_with_bot}");
    assert_eq!(
        codex_with_bot["totals"]["totalTokens"], 3975,
        "{codex_with_bot}"
    );

    let (status, long_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "codex",
                "model": "gpt-5.4",
                "input": { "text": "codex-long-output" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{long_sess}");
    let long_sid = long_sess["sessionId"]
        .as_str()
        .expect("long sid")
        .to_string();
    let long_snap = fx.wait_session_idle(&long_sid, 1).await;
    assert_eq!(long_snap["turns"][0]["status"], "completed");
    let long_texts: Vec<&str> = long_snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|rec| rec["item"]["kind"] == "assistant_message")
        .filter_map(|rec| rec["item"]["text"].as_str())
        .collect();
    assert_eq!(long_texts, vec!["long output ok"], "{long_snap}");
    let (status, long_usage) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/{long_sid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{long_usage}");
    assert_eq!(long_usage["turns"], 1, "{long_usage}");
    assert_eq!(long_usage["totals"]["inputTokens"], 300, "{long_usage}");
    assert_eq!(long_usage["totals"]["outputTokens"], 50, "{long_usage}");

    let (status, drill_bot) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "room-drill-bot",
                "slug": "room-drill-bot",
                "displayName": "Room Drill Bot",
                "agentHarness": "codex",
                "model": "gpt-5.4",
                "executionMode": "rewrite_and_execute"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{drill_bot}");

    let (status, created_room) = fx
        .request(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-usage-1",
                "name": "Usage Room",
                "mode": "pipeline",
                "memberBotIds": ["usage-bot", "room-drill-bot"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created_room}");
    let room_id = created_room["roomId"].as_str().expect("roomId").to_string();

    let (status, _) = fx
        .request(
            Method::POST,
            &format!("/api/rooms/{room_id}/messages"),
            Some(json!({ "content": "@usage-bot room-single-topic" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    fx.completed_room_usage(&room_id, 1).await;

    let (status, _) = fx
        .request(
            Method::POST,
            &format!("/api/rooms/{room_id}/messages"),
            Some(json!({ "content": "@room-drill-bot room-drill-topic" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let room_usage_after_drill = fx.completed_room_usage(&room_id, 3).await;
    assert_eq!(
        room_usage_after_drill["turns"], 3,
        "{room_usage_after_drill}"
    );

    let (status, _) = fx
        .request(
            Method::POST,
            &format!("/api/rooms/{room_id}/messages"),
            Some(json!({ "content": "@usage-bot room-fail-pass" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let room_usage_after_fail = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, usage) = fx
                .request(
                    Method::GET,
                    &format!("/api/usage/sessions/room:{room_id}"),
                    None,
                )
                .await;
            if st == StatusCode::OK && usage["turns"].as_i64().unwrap_or(0) >= 4 {
                break usage;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("failed room pass usage");
    assert_eq!(room_usage_after_fail["turns"], 4, "{room_usage_after_fail}");

    let (status, settings_ok) = fx
        .request(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({
                "budgets": [
                    { "id": "b1", "projectId": project_id, "period": "daily", "limitUsd": 10.0, "warnAtPercent": 80, "enabled": true }
                ],
                "prices": [],
                "rateLimitWarnPercent": 80
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{settings_ok}");

    let (status, budgets) = fx
        .request(Method::GET, "/api/usage/budgets?tzOffsetMinutes=0", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{budgets}");
    assert!(
        budgets["budgets"][0]["spentUsd"].as_f64().unwrap_or(0.0) > 0.1,
        "{budgets}"
    );
    assert!(
        budgets["budgets"][0]["budget"]["spentUsd"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.1,
        "{budgets}"
    );

    let settings_path = fx.root.join("data").join("usage-settings.json");
    fs::remove_file(&settings_path).expect("remove settings file");
    fs::create_dir_all(&settings_path).expect("dir blocking settings file");
    let (status, settings_err) = fx
        .request(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({ "budgets": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{settings_err}");

    fx.finish().await;
}

#[tokio::test]
async fn when_busy_queue_runs_followup_after_first_turn_end_to_end() {
    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let (st, q_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4",
                "input": { "text": "queue-first-slow" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{q_sess}");
    let q_sid = q_sess["sessionId"].as_str().expect("q sid").to_string();

    let (st, q_follow) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{q_sid}/messages"),
            Some(json!({
                "input": { "text": "queue-second-followup" },
                "whenBusy": "queue"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{q_follow}");
    assert_eq!(q_follow["status"], "queued", "{q_follow}");

    let q_snap = fx.wait_session_idle(&q_sid, 2).await;
    assert_eq!(q_snap["turns"][0]["status"], "completed", "{q_snap}");
    assert_eq!(q_snap["turns"][1]["status"], "completed", "{q_snap}");
    let texts: Vec<&str> = q_snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|rec| rec["item"]["kind"] == "assistant_message")
        .filter_map(|rec| rec["item"]["text"].as_str())
        .collect();
    assert_eq!(texts, vec!["first queued reply", "second queued reply"]);

    fx.finish().await;
}

#[tokio::test]
async fn post_queue_message_auto_drains_after_first_turn_end_to_end() {
    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let db = af_desk_db::DeskDb::open(&fx.root.join("data/agentflow.db"), None).expect("open db");

    let (st, q_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4",
                "input": { "text": "queue-first-slow" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{q_sess}");
    let q_sid = q_sess["sessionId"].as_str().expect("q sid").to_string();
    let seq_before_queue = db.head_seq().expect("head seq");

    let (st, queued) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{q_sid}/queue"),
            Some(json!({
                "input": {
                    "text": "queue-second-followup",
                    "clientMessageId": "auto-drain-cmid-1"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{queued}");
    assert!(queued["message"]["id"].is_string(), "{queued}");

    let q_snap = fx.wait_session_idle(&q_sid, 2).await;
    assert_eq!(q_snap["turns"][0]["status"], "completed", "{q_snap}");
    assert_eq!(q_snap["turns"][1]["status"], "completed", "{q_snap}");
    let texts: Vec<&str> = q_snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|rec| rec["item"]["kind"] == "assistant_message")
        .filter_map(|rec| rec["item"]["text"].as_str())
        .collect();
    assert_eq!(texts, vec!["first queued reply", "second queued reply"]);

    let events = db
        .list_events_in_range(seq_before_queue, i64::MAX, 200)
        .expect("list events");
    let dequeued = events.iter().find(|e| {
        e.event_type == "message.dequeued"
            && e.session_id.as_deref() == Some(q_sid.as_str())
            && e.payload["reason"] == "sent"
            && e.payload["messageId"]
                .as_str()
                .is_some_and(|id| id.starts_with("turn-"))
    });
    assert!(dequeued.is_some(), "missing message.dequeued: {events:?}");
    let item_completed = events.iter().find(|e| {
        e.event_type == "agent.item.completed"
            && e.session_id.as_deref() == Some(q_sid.as_str())
            && e.payload["item"]["kind"] == "user_message"
            && e.payload["item"]["input"]["origin"] == "owner"
            && e.payload["item"]["clientMessageId"] == "auto-drain-cmid-1"
    });
    assert!(
        item_completed.is_some(),
        "missing agent.item.completed for promoted owner turn: {events:?}"
    );

    let (st, remaining) = fx
        .request(Method::GET, &format!("/api/sessions/{q_sid}/queue"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{remaining}");
    assert_eq!(remaining["messages"].as_array().map(Vec::len), Some(0));

    let (st, dup_queued) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{q_sid}/queue"),
            Some(json!({
                "input": {
                    "text": "queue-second-followup",
                    "clientMessageId": "auto-drain-cmid-1"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{dup_queued}");
    af_desk_server::session_runner::drain_next_queued_turn(
        fx.server.state().db.as_ref().expect("db"),
        &fx.server.state().batch3_state.session,
        &fx.server.state().batch4_state,
        &fx.root.join("data"),
        &q_sid,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    let after_dup = fx.wait_session_idle(&q_sid, 2).await;
    assert_eq!(
        after_dup["turns"].as_array().map(Vec::len),
        Some(2),
        "duplicate clientMessageId must not run a third turn: {after_dup}"
    );
    assert!(
        db.list_queued_messages(&q_sid)
            .expect("list queue")
            .is_empty(),
        "duplicate clientMessageId row must be cleared"
    );

    fx.finish().await;
}

#[tokio::test]
async fn queued_message_drain_preserves_visibility_archive_stop_fifo_toctou_and_effort() {
    use std::collections::HashSet;

    use af_desk_db::held_queue::VerifiedSenderDevice;
    use af_desk_db::write_sessions::{
        PeekQueuedMessageOutcome, PromoteQueuedMessageParams, PromoteQueuedOutcome, TurnEffortPatch,
    };

    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let data_dir = fx.root.join("data");
    let repo_dir = fx.root.join("repo-drain-r1");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let server_state = fx.server.state();
    let db = server_state.db.as_ref().expect("db");
    let session_state = &server_state.batch3_state.session;
    let realtime = &server_state.batch4_state;

    let (project, _) = db
        .create_project(&json!({ "name": "DrainGuard", "path": repo_dir }))
        .expect("create project");
    let cwd = repo_dir.display().to_string();

    let (s_hold, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_hold");
    let (qm_owner, _) = db
        .enqueue_session_message_with_sender(
            &s_hold.id,
            &json!({ "text": "hold-me-after-promote", "effort": "high" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue owner");
    let snap_owner = match db
        .peek_next_queued_message_for_drain(&s_hold.id)
        .expect("peek owner")
    {
        PeekQueuedMessageOutcome::Ready(snap) => snap,
        _ => panic!("expected ready owner snapshot"),
    };
    let promoted_turn_id = match db
        .promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_hold.id,
            snapshot: &snap_owner,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_hold.id),
            queued_prov_value: "owner:1",
            mark_owner_origin: true,
            effort_patch: &TurnEffortPatch::Set("high".to_string()),
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("promote owner")
    {
        PromoteQueuedOutcome::Promoted((_, tid, _, _)) => tid,
        _ => panic!("expected promoted owner turn"),
    };
    db.with_conn(|conn| {
        let patch: String = conn.query_row(
            "SELECT json_extract(data, '$.turnEffortPatch.value') FROM items WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message'",
            af_desk_db::rusqlite::params![&s_hold.id, &promoted_turn_id],
            |r| r.get(0),
        )?;
        assert_eq!(patch, "high");
        conn.execute(
            "UPDATE turns SET held_state = 'held', held_reason = 'phone_access_changed' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&s_hold.id, &promoted_turn_id],
        )?;
        Ok(())
    })
    .expect("mark held");
    let (st, q_vis) = fx
        .request(
            Method::GET,
            &format!("/api/sessions/{}/queue", s_hold.id),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{q_vis}");
    let expected_mid = format!("turn-{promoted_turn_id}");
    assert_eq!(q_vis["messages"][0]["id"], expected_mid, "{q_vis}");
    assert_eq!(q_vis["messages"][0]["state"], "held", "{q_vis}");
    let (st, del_held) = fx
        .request(
            Method::DELETE,
            &format!("/api/sessions/{}/queue/{expected_mid}", s_hold.id),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_held}");
    assert_eq!(qm_owner.session_id, s_hold.id);

    let (s_empty, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_empty");
    let (qm_blank, _) = db
        .enqueue_session_message_with_sender(
            &s_empty.id,
            &json!({ "text": "   " }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue blank");
    let snap_blank = match db
        .peek_next_queued_message_for_drain(&s_empty.id)
        .expect("peek blank")
    {
        PeekQueuedMessageOutcome::Ready(snap) => snap,
        _ => panic!("expected ready blank"),
    };
    let seq_blank = db.head_seq().expect("seq before blank");
    assert!(matches!(
        db.promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_empty.id,
            snapshot: &snap_blank,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_empty.id),
            queued_prov_value: "owner:1",
            mark_owner_origin: true,
            effort_patch: &TurnEffortPatch::Unchanged,
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("skip blank"),
        PromoteQueuedOutcome::SkippedAdvance
    ));
    let blank_events = db
        .list_events_in_range(seq_blank, i64::MAX, 20)
        .expect("blank events");
    assert!(blank_events.iter().any(|e| {
        e.event_type == "session.queue.deleted"
            && e.payload["messageId"] == qm_blank.id
            && e.payload["reason"] == "empty_message"
    }));

    let (s_toctou, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_toctou");
    let (qm_toc, _) = db
        .enqueue_session_message_with_sender(
            &s_toctou.id,
            &json!({ "text": "before-patch" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue toctou");
    let snap_stale = match db
        .peek_next_queued_message_for_drain(&s_toctou.id)
        .expect("peek stale")
    {
        PeekQueuedMessageOutcome::Ready(snap) => snap,
        _ => panic!("expected ready stale"),
    };
    db.update_queued_message_with_publish(
        &s_toctou.id,
        &qm_toc.id,
        &json!({ "text": "after-patch" }),
        &[],
        true,
        None,
    )
    .expect("patch queued");
    assert!(matches!(
        db.promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_toctou.id,
            snapshot: &snap_stale,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_toctou.id),
            queued_prov_value: "owner:1",
            mark_owner_origin: true,
            effort_patch: &TurnEffortPatch::Unchanged,
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("stale promote"),
        PromoteQueuedOutcome::Stale
    ));
    assert_eq!(
        db.list_queued_messages(&s_toctou.id).expect("keep patched")[0].input["text"],
        "after-patch"
    );

    let (s_mob, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_mob");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO mobile_device_state (device_id, state, revoked_at) VALUES ('dev-offline-r1', 'active', NULL) ON CONFLICT(device_id) DO NOTHING",
            [],
        )?;
        Ok(())
    })
    .expect("pair device");
    let (qm_mob, _) = db
        .enqueue_session_message_with_sender(
            &s_mob.id,
            &json!({ "text": "from-mobile" }),
            Some("user"),
            &[],
            Some(&VerifiedSenderDevice {
                device_id: "dev-offline-r1".to_string(),
                device_name: Some("Offline Phone".to_string()),
            }),
            None,
        )
        .expect("enqueue mobile");
    let snap_mob = match db
        .peek_next_queued_message_for_drain(&s_mob.id)
        .expect("peek mobile")
    {
        PeekQueuedMessageOutcome::Ready(snap) => snap,
        _ => panic!("expected ready mobile"),
    };
    assert!(matches!(
        db.promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_mob.id,
            snapshot: &snap_mob,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_mob.id),
            queued_prov_value: "mobile_standard:1",
            mark_owner_origin: true,
            effort_patch: &TurnEffortPatch::Unchanged,
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("hold disconnected mobile"),
        PromoteQueuedOutcome::Held
    ));
    assert_eq!(
        db.list_queued_messages(&s_mob.id).expect("held list")[0]
            .state
            .as_deref(),
        Some("held")
    );
    assert_eq!(qm_mob.session_id, s_mob.id);

    let (s_fifo, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_fifo");
    let (qm_bad_head, _) = db
        .enqueue_session_message_with_sender(
            &s_fifo.id,
            &json!({ "text": "blocked-head", "effort": "not-a-valid-effort!" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue bad head");
    tokio::time::sleep(Duration::from_millis(15)).await;
    let later_turn_id = uuid::Uuid::new_v4().to_string();
    let later_item_id = uuid::Uuid::new_v4().to_string();
    let later_ts = (Utc::now() + chrono::Duration::seconds(5)).to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages')",
            af_desk_db::rusqlite::params![&s_fifo.id, &later_turn_id, &s_fifo.id, &later_ts],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_fifo.id,
                &later_item_id,
                &s_fifo.id,
                &later_turn_id,
                json!({ "id": &later_item_id, "kind": "user_message", "status": "completed", "input": { "text": "later-normal-turn", "attachments": [], "origin": "owner" } }).to_string(),
                &later_ts
            ],
        )?;
        Ok(())
    })
    .expect("seed later queued turn");
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_fifo.id,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        db.list_queued_messages(&s_fifo.id).expect("head kept")[0].id,
        qm_bad_head.id
    );
    assert!(
        db.list_turns(&s_fifo.id)
            .expect("turns")
            .iter()
            .all(|t| t.status == "queued"),
        "later queued turn must not jump ahead of blocked head"
    );

    let (s_pause, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "provider": "codex",
                "model": "gpt-5.4",
                "cwd": cwd,
                "startedBy": { "kind": "automation", "automationId": "auto-r1-pause" }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_pause");
    let auto = db
        .create_automation(&json!({
            "name": "PauseAuto",
            "enabled": true,
            "trigger": { "type": "manual" },
            "action": { "type": "run_session", "provider": "codex", "prompt": "hi" },
            "target": { "type": "project", "projectId": project.id }
        }))
        .expect("create auto");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET started_by = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![
                &s_pause.id,
                json!({ "kind": "automation", "automationId": auto.id }).to_string()
            ],
        )?;
        Ok(())
    })
    .expect("link auto");
    let (st_gp, gp_resp) = fx
        .request(
            Method::POST,
            &format!("/api/automations/{}/pause", auto.id),
            Some(json!({ "projectId": project.id })),
        )
        .await;
    assert_eq!(st_gp, StatusCode::OK, "{gp_resp}");
    let (qm_paused, _) = db
        .enqueue_session_message_with_sender(
            &s_pause.id,
            &json!({ "text": "wait-while-paused" }),
            Some("automation"),
            &[],
            None,
            None,
        )
        .expect("enqueue paused");
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_pause.id,
    )
    .await;
    assert_eq!(
        db.list_queued_messages(&s_pause.id).expect("paused kept")[0].id,
        qm_paused.id
    );
    assert!(
        db.list_turns(&s_pause.id)
            .expect("no paused turn")
            .is_empty()
    );

    db.set_estop(true).expect("enable estop");
    let (s_estop, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_estop");
    let (qm_estop, _) = db
        .enqueue_session_message_with_sender(
            &s_estop.id,
            &json!({ "text": "keep-on-estop" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue estop");
    let snap_estop = match db
        .peek_next_queued_message_for_drain(&s_estop.id)
        .expect("peek estop")
    {
        PeekQueuedMessageOutcome::Ready(snap) => snap,
        _ => panic!("expected ready estop"),
    };
    assert!(matches!(
        db.promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_estop.id,
            snapshot: &snap_estop,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_estop.id),
            queued_prov_value: "owner:1",
            mark_owner_origin: true,
            effort_patch: &TurnEffortPatch::Unchanged,
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("estop promote"),
        PromoteQueuedOutcome::Blocked
    ));
    assert_eq!(
        db.list_queued_messages(&s_estop.id).expect("estop kept")[0].id,
        qm_estop.id
    );
    db.set_estop(false).expect("disable estop");

    let (s_arch, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_arch");
    let (qm_arch, _) = db
        .enqueue_session_message_with_sender(
            &s_arch.id,
            &json!({ "text": "keep-on-archived-project" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue archived proj");
    let arch_turn_id = uuid::Uuid::new_v4().to_string();
    let arch_item_id = uuid::Uuid::new_v4().to_string();
    let arch_ts = (Utc::now() + chrono::Duration::seconds(5)).to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages')",
            af_desk_db::rusqlite::params![&s_arch.id, &arch_turn_id, &s_arch.id, &arch_ts],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_arch.id,
                &arch_item_id,
                &s_arch.id,
                &arch_turn_id,
                json!({ "id": &arch_item_id, "kind": "user_message", "status": "completed", "input": { "text": "turn-on-archived-project", "attachments": [], "origin": "owner" } }).to_string(),
                &arch_ts
            ],
        )?;
        Ok(())
    })
    .expect("seed archived project queued turn");
    db.archive_project(&project.id).expect("archive project");
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&s_arch.id)
            .expect("peek archived proj"),
        PeekQueuedMessageOutcome::Blocked
    ));
    assert!(
        db.next_queued_session_turn_with_attachments(&s_arch.id)
            .expect("next turn archived proj")
            .is_none()
    );
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_arch.id,
    )
    .await;
    assert_eq!(
        db.list_queued_messages(&s_arch.id).expect("arch qm kept")[0].id,
        qm_arch.id
    );

    fx.finish().await;
}

#[tokio::test]
async fn queued_message_drain_r3_fifo_archive_effort_cmid_and_events() {
    use std::collections::HashSet;

    use af_desk_db::held_queue::PreStartTurnOutcome;
    use af_desk_db::write_sessions::{
        PeekQueuedMessageOutcome, PromoteQueuedMessageParams, PromoteQueuedOutcome, TurnEffortPatch,
    };

    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let data_dir = fx.root.join("data");
    let repo_dir = fx.root.join("repo-drain-r3");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let server_state = fx.server.state();
    let db = server_state.db.as_ref().expect("db");
    let session_state = &server_state.batch3_state.session;
    let realtime = &server_state.batch4_state;
    let (project, _) = db
        .create_project(&json!({ "name": "DrainR3", "path": repo_dir }))
        .expect("create project");
    let cwd = repo_dir.display().to_string();

    let (s_order, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_order");
    let t1_ts = "2026-12-01T10:00:00Z";
    let q1_ts = "2026-12-01T10:01:00Z";
    let t1_id = uuid::Uuid::new_v4().to_string();
    let t1_item_id = uuid::Uuid::new_v4().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages')",
            af_desk_db::rusqlite::params![&s_order.id, &t1_id, &s_order.id, t1_ts],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_order.id,
                &t1_item_id,
                &s_order.id,
                &t1_id,
                json!({ "id": &t1_item_id, "kind": "user_message", "status": "completed", "input": { "text": "queue-second-followup", "attachments": [], "origin": "owner" } }).to_string(),
                t1_ts
            ],
        )?;
        conn.execute(
            "INSERT INTO queued_messages (id, session_id, input, sender, created_at, held_state, held_reason) VALUES ('q-later-held', ?1, ?2, 'user', ?3, 'held', 'phone_access_changed')",
            af_desk_db::rusqlite::params![&s_order.id, json!({ "text": "later-held" }).to_string(), q1_ts],
        )?;
        Ok(())
    })
    .expect("seed t1 before held q1");
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&s_order.id)
            .expect("peek order"),
        PeekQueuedMessageOutcome::Empty
    ));
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_order.id,
    )
    .await;
    let order_snap = fx.wait_session_idle(&s_order.id, 1).await;
    assert_eq!(order_snap["turns"][0]["id"], t1_id, "{order_snap}");
    assert_eq!(
        order_snap["turns"][0]["status"], "completed",
        "{order_snap}"
    );
    assert_eq!(
        db.list_queued_messages(&s_order.id).expect("q1 kept")[0].id,
        "q-later-held"
    );

    let (s_cap, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_cap");
    for i in 0..9 {
        let ts = format!("2026-12-01T10:00:{i:02}Z");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO queued_messages (id, session_id, input, sender, created_at) VALUES (?1, ?2, ?3, 'user', ?4)",
                af_desk_db::rusqlite::params![
                    format!("blank-{i}"),
                    &s_cap.id,
                    json!({ "text": "   " }).to_string(),
                    ts
                ],
            )?;
            Ok(())
        })
        .expect("seed blank");
    }
    let late_turn_id = uuid::Uuid::new_v4().to_string();
    let late_item_id = uuid::Uuid::new_v4().to_string();
    let late_ts = "2026-12-01T10:05:00Z";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages')",
            af_desk_db::rusqlite::params![&s_cap.id, &late_turn_id, &s_cap.id, late_ts],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_cap.id,
                &late_item_id,
                &s_cap.id,
                &late_turn_id,
                json!({ "id": &late_item_id, "kind": "user_message", "status": "completed", "input": { "text": "queue-second-followup", "attachments": [], "origin": "owner" } }).to_string(),
                late_ts
            ],
        )?;
        Ok(())
    })
    .expect("seed late turn");
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_cap.id,
    )
    .await;
    assert_eq!(
        db.list_turns(&s_cap.id).expect("late turn not jumped")[0].status,
        "queued"
    );
    let cap_snap = fx.wait_session_idle(&s_cap.id, 1).await;
    assert_eq!(cap_snap["turns"][0]["id"], late_turn_id, "{cap_snap}");
    assert!(
        db.list_queued_messages(&s_cap.id)
            .expect("all blanks drained")
            .is_empty()
    );

    let (s_cmid, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_cmid");
    db.enqueue_session_message_with_sender(
        &s_cmid.id,
        &json!({ "input": { "text": "nested-first", "clientMessageId": "nested-cmid-1" } }),
        Some("automation"),
        &[],
        None,
        None,
    )
    .expect("enqueue nested");
    let seq_unatt = db.head_seq().expect("seq before unatt");
    let snap_nested = match db
        .peek_next_queued_message_for_drain(&s_cmid.id)
        .expect("peek nested")
    {
        PeekQueuedMessageOutcome::Ready(s) => s,
        _ => panic!("expected ready nested"),
    };
    let promoted_unatt_id = match db
        .promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_cmid.id,
            snapshot: &snap_nested,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_cmid.id),
            queued_prov_value: "absent:0",
            mark_owner_origin: false,
            effort_patch: &TurnEffortPatch::Unchanged,
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("promote nested")
    {
        PromoteQueuedOutcome::Promoted((_, tid, _, _)) => tid,
        _ => panic!("expected promoted nested"),
    };
    let unatt_events = db
        .list_events_in_range(seq_unatt, i64::MAX, 20)
        .expect("unatt events");
    assert!(unatt_events.iter().any(|e| {
        e.event_type == "agent.item.completed"
            && e.payload["turnId"] == promoted_unatt_id
            && e.payload["item"]["clientMessageId"] == "nested-cmid-1"
            && e.payload["item"]["input"].get("origin").is_none()
    }));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&s_cmid.id, &promoted_unatt_id],
        )?;
        Ok(())
    })
    .expect("complete first nested turn");
    let (qm_conflict, _) = db
        .enqueue_session_message_with_sender(
            &s_cmid.id,
            &json!({ "input": { "text": "conflicting-text", "clientMessageId": "nested-cmid-1" } }),
            Some("automation"),
            &[],
            None,
            None,
        )
        .expect("enqueue conflict");
    let seq_conflict = db.head_seq().expect("seq before conflict");
    let snap_conflict = match db
        .peek_next_queued_message_for_drain(&s_cmid.id)
        .expect("peek conflict")
    {
        PeekQueuedMessageOutcome::Ready(s) => s,
        _ => panic!("expected ready conflict"),
    };
    assert!(matches!(
        db.promote_queued_message_to_turn_for_drain(PromoteQueuedMessageParams {
            session_id: &s_cmid.id,
            snapshot: &snap_conflict,
            connected_standard_device_ids: &HashSet::new(),
            queued_prov_key_prefix: &format!("queued_turn_prov:{}:", s_cmid.id),
            queued_prov_value: "absent:0",
            mark_owner_origin: false,
            effort_patch: &TurnEffortPatch::Unchanged,
            service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        })
        .expect("skip conflict"),
        PromoteQueuedOutcome::SkippedAdvance
    ));
    let conflict_events = db
        .list_events_in_range(seq_conflict, i64::MAX, 20)
        .expect("conflict events");
    assert!(conflict_events.iter().any(|e| {
        e.event_type == "session.queue.deleted"
            && e.payload["messageId"] == qm_conflict.id
            && e.payload["reason"] == "idempotency_key_conflict"
    }));

    let (s_start_arch, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_start_arch");
    let promoted_arch_tid = uuid::Uuid::new_v4().to_string();
    let promoted_arch_iid = uuid::Uuid::new_v4().to_string();
    let arch_ts = "2026-12-01T10:10:00Z";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages')",
            af_desk_db::rusqlite::params![&s_start_arch.id, &promoted_arch_tid, &s_start_arch.id, arch_ts],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_start_arch.id,
                &promoted_arch_iid,
                &s_start_arch.id,
                &promoted_arch_tid,
                json!({ "id": &promoted_arch_iid, "kind": "user_message", "status": "completed", "input": { "text": "archived-before-start", "attachments": [], "origin": "owner" } }).to_string(),
                arch_ts
            ],
        )?;
        Ok(())
    })
    .expect("seed turn before archive");
    db.archive_project(&project.id).expect("archive project");
    let (outcome, _) = db
        .start_queued_session_turn_checked(
            (&s_start_arch.id, &s_start_arch.id, &promoted_arch_tid),
            false,
            &HashSet::new(),
            false,
            None,
        )
        .expect("checked start on archived project");
    assert_eq!(outcome, PreStartTurnOutcome::BlockedByHeld);
    assert_eq!(
        db.list_turns(&s_start_arch.id).expect("turn kept queued")[0].status,
        "queued"
    );

    let (s_send_arch, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_send_arch");
    let (qm_send_arch, _) = db
        .enqueue_session_message_with_sender(
            &s_send_arch.id,
            &json!({ "text": "send-now-on-archived-project" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue send arch");
    let held_arch_tid = uuid::Uuid::new_v4().to_string();
    let held_arch_iid = uuid::Uuid::new_v4().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind, held_state, held_reason) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages', 'held', 'phone_access_changed')",
            af_desk_db::rusqlite::params![&s_send_arch.id, &held_arch_tid, &s_send_arch.id, arch_ts],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_send_arch.id,
                &held_arch_iid,
                &s_send_arch.id,
                &held_arch_tid,
                json!({ "id": &held_arch_iid, "kind": "user_message", "status": "completed", "input": { "text": "held-arch", "attachments": [], "origin": "owner" } }).to_string(),
                arch_ts
            ],
        )?;
        Ok(())
    })
    .expect("seed held owner turn on archived project");
    let (st_sn_qm, sn_qm_body) = fx
        .request(
            Method::POST,
            &format!(
                "/api/sessions/{}/queue/{}/send-now",
                s_send_arch.id, qm_send_arch.id
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_sn_qm, StatusCode::CONFLICT, "{sn_qm_body}");
    assert_eq!(sn_qm_body["error"]["code"], "project_archived");
    let (st_sn_turn, sn_turn_body) = fx
        .request(
            Method::POST,
            &format!(
                "/api/sessions/{}/queue/turn-{held_arch_tid}/send-now",
                s_send_arch.id
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_sn_turn, StatusCode::CONFLICT, "{sn_turn_body}");
    assert_eq!(sn_turn_body["error"]["code"], "project_archived");
    assert_eq!(
        db.with_conn(|conn| {
            let hs: Option<String> = conn.query_row(
                "SELECT held_state FROM turns WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![&s_send_arch.id, &held_arch_tid],
                |r| r.get(0),
            )?;
            Ok(hs)
        })
        .expect("check held state untouched")
        .as_deref(),
        Some("held")
    );

    let (s_stopped_send, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_stopped_send");
    let stopped_tid = uuid::Uuid::new_v4().to_string();
    let stopped_iid = uuid::Uuid::new_v4().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'stopped' WHERE id = ?1",
            [&s_stopped_send.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind, held_state, held_reason) VALUES (?1, ?2, ?3, 'queued', ?4, 'messages', 'held', 'phone_access_changed')",
            af_desk_db::rusqlite::params![&s_stopped_send.id, &stopped_tid, &s_stopped_send.id, "2026-12-01T10:15:00Z"],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, ?6, ?6)",
            af_desk_db::rusqlite::params![
                &s_stopped_send.id,
                &stopped_iid,
                &s_stopped_send.id,
                &stopped_tid,
                json!({ "id": &stopped_iid, "kind": "user_message", "status": "completed", "input": { "text": "queue-second-followup", "attachments": [], "origin": "owner" } }).to_string(),
                "2026-12-01T10:15:00Z"
            ],
        )?;
        Ok(())
    })
    .expect("seed stopped held turn");
    let (st_sn_stop, sn_stop_body) = fx
        .request(
            Method::POST,
            &format!(
                "/api/sessions/{}/queue/turn-{stopped_tid}/send-now",
                s_stopped_send.id
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_sn_stop, StatusCode::OK, "{sn_stop_body}");
    let stopped_snap = fx.wait_session_idle(&s_stopped_send.id, 1).await;
    assert_eq!(
        stopped_snap["turns"][0]["id"], stopped_tid,
        "{stopped_snap}"
    );
    assert_eq!(
        stopped_snap["turns"][0]["status"], "completed",
        "{stopped_snap}"
    );

    let (s_quotes, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_quotes");
    let too_many_quotes: Vec<Value> = (0..9)
        .map(|i| json!({ "sessionId": s_quotes.id, "itemId": format!("it-{i}"), "contentRevision": 1 }))
        .collect();
    let (st_bad_q, bad_q_body) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{}/queue", s_quotes.id),
            Some(json!({ "input": { "text": "bad quotes", "quoteRefs": too_many_quotes } })),
        )
        .await;
    assert!(
        st_bad_q.is_client_error() || st_bad_q == StatusCode::SERVICE_UNAVAILABLE,
        "expected rejection for 9 quoteRefs, got {st_bad_q}: {bad_q_body}"
    );
    assert!(
        db.enqueue_session_message_with_sender(
            &s_quotes.id,
            &json!({ "text": "bad quotes", "quoteRefs": too_many_quotes }),
            Some("user"),
            &[],
            None,
            None,
        )
        .is_err(),
        "DB enqueue must reject 9 quoteRefs"
    );
    assert!(
        db.list_queued_messages(&s_quotes.id)
            .expect("no invalid quote row saved")
            .is_empty()
    );
    let seq_bad_legacy = db.head_seq().expect("seq before legacy bad quote");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO queued_messages (id, session_id, input, sender, created_at) VALUES ('legacy-bad-quotes', ?1, ?2, 'user', '2026-12-01T10:00:00Z')",
            af_desk_db::rusqlite::params![
                &s_quotes.id,
                json!({ "text": "legacy-bad", "quoteRefs": too_many_quotes }).to_string()
            ],
        )?;
        conn.execute(
            "INSERT INTO queued_messages (id, session_id, input, sender, created_at) VALUES ('valid-after-bad-quote', ?1, ?2, 'user', '2026-12-01T10:00:05Z')",
            af_desk_db::rusqlite::params![
                &s_quotes.id,
                json!({ "text": "queue-second-followup" }).to_string()
            ],
        )?;
        Ok(())
    })
    .expect("seed legacy bad quote row");
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_quotes.id,
    )
    .await;
    let quotes_snap = fx.wait_session_idle(&s_quotes.id, 1).await;
    assert_eq!(
        quotes_snap["turns"][0]["status"], "completed",
        "{quotes_snap}"
    );
    let legacy_events = db
        .list_events_in_range(seq_bad_legacy, i64::MAX, 20)
        .expect("legacy bad quote events");
    assert!(legacy_events.iter().any(|e| {
        e.event_type == "session.queue.deleted"
            && e.payload["messageId"] == "legacy-bad-quotes"
            && e.payload["reason"] == "invalid_quote_or_recall_metadata"
    }));

    fx.finish().await;
}

#[tokio::test]
async fn queued_message_drain_r4_stopped_auto_drain_string_input_and_stale_cap() {
    use std::collections::HashSet;

    use af_desk_db::held_queue::PreStartTurnOutcome;

    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let data_dir = fx.root.join("data");
    let repo_dir = fx.root.join("repo-drain-r4");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let server_state = fx.server.state();
    let db = server_state.db.as_ref().expect("db");
    let session_state = &server_state.batch3_state.session;
    let realtime = &server_state.batch4_state;
    let cwd = repo_dir.display().to_string();

    let (s_stopped, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_stopped");
    let tid = uuid::Uuid::new_v4().to_string();
    let iid = uuid::Uuid::new_v4().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'stopped' WHERE id = ?1",
            [&s_stopped.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', '2026-12-01T10:00:00Z', 'messages')",
            af_desk_db::rusqlite::params![&s_stopped.id, &tid, &s_stopped.id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, 'user_message', 'completed', ?5, '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z')",
            af_desk_db::rusqlite::params![
                &s_stopped.id,
                &iid,
                &s_stopped.id,
                &tid,
                json!({ "id": &iid, "kind": "user_message", "status": "completed", "input": { "text": "stopped-auto", "attachments": [], "origin": "owner" } }).to_string()
            ],
        )?;
        Ok(())
    })
    .expect("seed stopped auto turn");
    let (auto_outcome, _) = db
        .start_queued_session_turn_checked(
            (&s_stopped.id, &s_stopped.id, &tid),
            false,
            &HashSet::new(),
            false,
            None,
        )
        .expect("auto drain on stopped session");
    assert_eq!(auto_outcome, PreStartTurnOutcome::BlockedByHeld);
    assert_eq!(
        db.list_turns(&s_stopped.id).expect("turns")[0].status,
        "queued"
    );
    af_desk_server::session_runner::drain_next_queued_turn(
        db,
        session_state,
        realtime,
        &data_dir,
        &s_stopped.id,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        db.list_turns(&s_stopped.id).expect("turns")[0].status,
        "queued"
    );

    let (s_str, _) = db
        .create_session(
            &json!({ "provider": "codex", "model": "gpt-5.4", "cwd": cwd }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("s_str");
    for bad_body in [
        json!({ "input": "hello", "excludeMemoryIds": 123 }),
        json!({ "input": "hello", "quoteRefs": 123 }),
    ] {
        let (st, resp) = fx
            .request(
                Method::POST,
                &format!("/api/sessions/{}/queue", s_str.id),
                Some(bad_body),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{resp}");
    }
    assert!(
        db.list_queued_messages(&s_str.id)
            .expect("empty")
            .is_empty()
    );
    let (st_ok, created_ok) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{}/queue", s_str.id),
            Some(json!({ "input": "hello" })),
        )
        .await;
    assert_eq!(st_ok, StatusCode::CREATED, "{created_ok}");
    let qid = created_ok["message"]["id"]
        .as_str()
        .expect("qid")
        .to_string();
    for bad_patch in [
        json!({ "input": "hello edited", "excludeMemoryIds": 123 }),
        json!({ "input": "hello edited", "quoteRefs": 123 }),
    ] {
        let (st, resp) = fx
            .request(
                Method::PATCH,
                &format!("/api/sessions/{}/queue/{qid}", s_str.id),
                Some(bad_patch),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{resp}");
    }
    assert_eq!(
        db.list_queued_messages(&s_str.id).expect("kept")[0].input,
        json!("hello")
    );

    let mut stale_count = 0usize;
    assert!(af_desk_server::session_runner::next_redrain_allowed(
        true,
        false,
        &mut stale_count
    ));
    assert!(af_desk_server::session_runner::next_redrain_allowed(
        true,
        false,
        &mut stale_count
    ));
    assert!(af_desk_server::session_runner::next_redrain_allowed(
        true,
        false,
        &mut stale_count
    ));
    assert!(!af_desk_server::session_runner::next_redrain_allowed(
        true,
        false,
        &mut stale_count
    ));
    assert_eq!(stale_count, 4);
    assert!(af_desk_server::session_runner::next_redrain_allowed(
        true,
        true,
        &mut stale_count
    ));
    assert_eq!(stale_count, 0);
    assert!(!af_desk_server::session_runner::next_redrain_allowed(
        false,
        true,
        &mut stale_count
    ));

    fx.finish().await;
}

#[tokio::test]
async fn codex_interrupt_then_resume_records_usage_deltas_end_to_end() {
    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let (st, int_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4",
                "input": { "text": "codex-interrupt-t1" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{int_sess}");
    let int_sid = int_sess["sessionId"].as_str().expect("int sid").to_string();
    let _ = fx.wait_session_idle(&int_sid, 1).await;

    let (st, _) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{int_sid}/messages"),
            Some(json!({ "text": "codex-interrupt-t2" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(120)).await;
    let (st, _) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{int_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let _ = fx.wait_session_idle(&int_sid, 2).await;

    let (st, _) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{int_sid}/messages"),
            Some(json!({ "text": "codex-interrupt-t3" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let _ = fx.wait_session_idle(&int_sid, 3).await;

    let (st, int_usage) = fx
        .request(Method::GET, &format!("/api/usage/sessions/{int_sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{int_usage}");
    assert_eq!(int_usage["totals"]["totalTokens"], 160, "{int_usage}");

    fx.finish().await;
}

#[tokio::test]
async fn agy_thinking_tokens_are_recorded_and_priced_end_to_end() {
    let fx = Fixture::start("2026-12-01T00:00:00Z").await;
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let (st, agy_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "agy",
                "model": "gemini-4-neon",
                "role": "worker",
                "autonomy": "supervised",
                "input": { "text": "agy-thinking-turn" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_sess}");
    let agy_sid = agy_sess["sessionId"].as_str().expect("agy sid").to_string();
    let agy_snap = fx.wait_session_idle(&agy_sid, 1).await;
    assert_eq!(agy_snap["turns"][0]["status"], "completed", "{agy_snap}");

    let (st, agy_usage) = fx
        .request(Method::GET, &format!("/api/usage/sessions/{agy_sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_usage}");
    assert_eq!(agy_usage["totals"]["totalTokens"], 160_534, "{agy_usage}");
    assert_eq!(agy_usage["totals"]["reasoningTokens"], 2_699, "{agy_usage}");
    let agy_cost = agy_usage["totals"]["costUsd"].as_f64().expect("agy cost");
    assert!(
        (agy_cost - 0.119981125).abs() < 1e-9,
        "expected agy cost counting 2699 thinking tokens once 0.119981125, got {agy_cost}"
    );

    fx.finish().await;
}

fn write_quota_probes(fx: &Fixture, accounts: &[(&str, i64)], observed_org: &str) {
    let probes = accounts.iter().map(|&(id, generation)| (id.to_owned(), json!({
        "authState":"ready", "verificationState":"verified", "lastCheckedAt":Utc::now(),
        "identitySource":"cli_status", "isolationStatus":"isolated_verified",
        "boundSubject":format!("{:x}",Sha256::digest(format!("acct:{id}"))),
        "identitySubject":format!("{:x}",Sha256::digest(format!("acct:{id}"))),
        "authGeneration":generation,
        "boundOrg":"org-a", "identityOrg":observed_org, "accountEmail":"same@example.test"
    }))).collect::<serde_json::Map<_,_>>();
    fs::write(
        fx.root.join("data/provider-account-probes.json"),
        serde_json::to_vec(&probes).unwrap(),
    )
    .unwrap();
}

fn paired_sql_opt_str(v: Option<&str>) -> String {
    match v {
        Some(s) => format!("'{}'", s.replace('\'', "''")),
        None => "NULL".to_string(),
    }
}

fn paired_sql_opt_f64(v: Option<f64>) -> String {
    match v {
        Some(n) => format!("{n}"),
        None => "NULL".to_string(),
    }
}

fn paired_find_summary_entry<'a>(limits: &'a Value, account_id: &str) -> &'a Value {
    limits["summary"]["entries"]
        .as_array()
        .expect("summary entries")
        .iter()
        .find(|e| e["accountId"] == account_id)
        .unwrap_or_else(|| panic!("missing summary entry {account_id}: {limits}"))
}

fn paired_find_account<'a>(accounts: &'a Value, account_id: &str) -> &'a Value {
    accounts["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|a| a["id"] == account_id)
        .unwrap_or_else(|| panic!("missing account {account_id}: {accounts}"))
}

#[tokio::test]
async fn paired_quota_summary_matches_across_limits_and_provider_accounts_endpoints() {
    let now = Utc::now();
    let ts =
        |delta: chrono::Duration| (now + delta).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let reset_extra = ts(chrono::Duration::hours(4));
    let reset_5h = ts(chrono::Duration::hours(6));
    let reset_weekly = ts(chrono::Duration::hours(11));
    let obs_ts = ts(-chrono::Duration::minutes(1));
    let measured_ts = ts(-chrono::Duration::minutes(6));
    let fx = Fixture::start(&reset_weekly).await;
    let bindings = [
        ("acc-codex-a", 2),
        ("acc-codex-b", 1),
        ("acc-claude-u", 1),
        ("acc-claude-z", 1),
    ];
    write_quota_probes(&fx, &bindings, "org-a");

    let state = fx.server.state();
    let db = state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
             VALUES
               ('acc-codex-a', 'codex', 'Codex A', 'subscription_cli', 'isolated_dir', 'profiles/a', 1, 0, 2, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z'),
               ('acc-codex-b', 'codex', 'Codex B', 'subscription_cli', 'isolated_dir', 'profiles/b', 1, 1, 1, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z'),
               ('acc-claude-u', 'claude', 'Claude U', 'subscription_cli', 'isolated_dir', 'profiles/u', 1, 0, 1, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z'),
               ('acc-claude-z', 'claude', 'Claude Z', 'subscription_cli', 'isolated_dir', 'profiles/z', 1, 1, 1, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z');",
        )?;
        for (acc, prov, auth_gen, win, status, used, used_at, reset, obs, src) in [
            ("acc-codex-a", "codex", 1, "weekly", "ok", Some(99.0), Some(measured_ts.as_str()), Some(reset_weekly.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-codex-a", "codex", 2, "extra", "ok", Some(30.0), Some(measured_ts.as_str()), Some(reset_extra.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-codex-a", "codex", 2, "5h", "ok", Some(20.0), Some(measured_ts.as_str()), Some(reset_5h.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-codex-a", "codex", 2, "weekly", "warning", Some(90.0), Some(measured_ts.as_str()), Some(reset_weekly.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-codex-b", "codex", 1, "5h", "ok", Some(15.4), Some(measured_ts.as_str()), Some(reset_5h.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-codex-b", "codex", 1, "weekly", "warning", Some(85.6), Some(measured_ts.as_str()), Some(reset_weekly.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-codex-b", "codex", 1, "legacy", "ok", Some(99.5), Some(measured_ts.as_str()), Some(reset_extra.as_str()), obs_ts.as_str(), "legacy_unverified"),
            ("acc-claude-u", "claude", 1, "5h", "ok", Some(20.0), Some(measured_ts.as_str()), Some(reset_5h.as_str()), obs_ts.as_str(), "official_cli"),
            ("acc-claude-u", "claude", 1, "account", "limited", None, None, Some(reset_weekly.as_str()), obs_ts.as_str(), "synthetic"),
            ("acc-claude-z", "claude", 1, "weekly", "limited", Some(100.0), Some(measured_ts.as_str()), Some(reset_weekly.as_str()), obs_ts.as_str(), "official_cli"),
        ] {
            let sql = format!(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
                 VALUES ('{acc}', '{prov}', {auth_gen}, '{win}', '{status}', {}, {}, {}, '{obs}', NULL, '{src}');",
                paired_sql_opt_f64(used),
                paired_sql_opt_str(used_at),
                paired_sql_opt_str(reset),
            );
            conn.execute_batch(&sql)?;
        }
        Ok(())
    })
    .expect("seed");

    let (st_limits, limits) = fx.request(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_limits, StatusCode::OK);
    let (st_accounts, accounts) = fx
        .request(Method::GET, "/api/provider-accounts", None)
        .await;
    assert_eq!(st_accounts, StatusCode::OK);

    let a_lim = paired_find_summary_entry(&limits, "acc-codex-a");
    let a_acc = paired_find_account(&accounts, "acc-codex-a");
    let a_snap = &a_acc["status"]["quotaSnapshot"];
    let a_usage = &a_acc["status"]["usage"];
    for target in [a_lim, a_snap, a_usage] {
        assert_eq!(target["limitingWindowId"], "weekly", "{target}");
        assert_eq!(target["limitingRemainingPercent"], 10.0, "{target}");
        assert_eq!(target["limitingResetsAt"], reset_weekly, "{target}");
        assert_eq!(target["limitingUsedPercentAt"], measured_ts, "{target}");
        assert_eq!(target["earliestResetsAt"], reset_extra, "{target}");
        assert_eq!(target["authGeneration"], 2, "{target}");
    }
    assert_eq!(a_lim["resetsAt"], reset_weekly);
    assert_eq!(a_lim["windowId"], "weekly");
    assert_eq!(a_lim["remainingPercent"], 10);
    assert_eq!(a_snap["resetsAt"], reset_weekly);
    assert_eq!(a_snap["worstRemainingPercent"], 10.0);
    assert_eq!(a_usage["resetsAt"], reset_weekly);
    assert_eq!(a_lim["observedAt"], obs_ts);
    assert!(a_lim["fetchedAt"].is_null());
    assert!(a_usage["fetchedAt"].is_null());
    assert!(a_lim["nextFetchAllowedAt"].is_null());
    assert!(a_usage["nextFetchAllowedAt"].is_null());

    let b_lim = paired_find_summary_entry(&limits, "acc-codex-b");
    let b_snap = &paired_find_account(&accounts, "acc-codex-b")["status"]["quotaSnapshot"];
    assert_eq!(b_lim["limitingWindowId"], "weekly");
    assert_eq!(b_snap["limitingWindowId"], "weekly");
    assert!((b_lim["limitingRemainingPercent"].as_f64().unwrap() - 14.4).abs() < 1e-9);
    assert!((b_snap["limitingRemainingPercent"].as_f64().unwrap() - 14.4).abs() < 1e-9);
    assert_eq!(b_lim["remainingPercent"], 14);
    assert_eq!(b_lim["earliestResetsAt"], reset_5h);
    assert_eq!(b_snap["earliestResetsAt"], reset_5h);

    let u_lim = paired_find_summary_entry(&limits, "acc-claude-u");
    let u_snap = &paired_find_account(&accounts, "acc-claude-u")["status"]["quotaSnapshot"];
    assert_eq!(u_lim["state"], "limited");
    assert_eq!(u_snap["status"], "limited");
    assert!(u_lim["remainingPercent"].is_null());
    assert!(u_lim["limitingRemainingPercent"].is_null());
    assert!(u_lim["limitingWindowId"].is_null());
    assert!(u_lim["limitingResetsAt"].is_null());
    assert!(u_snap["worstRemainingPercent"].is_null());
    assert!(u_snap["limitingWindowId"].is_null());
    assert!(u_snap["resetsAt"].is_null());
    assert_eq!(u_lim["earliestResetsAt"], reset_5h);
    assert_eq!(u_snap["earliestResetsAt"], reset_5h);

    let z_lim = paired_find_summary_entry(&limits, "acc-claude-z");
    let z_snap = &paired_find_account(&accounts, "acc-claude-z")["status"]["quotaSnapshot"];
    assert_eq!(z_lim["state"], "available");
    assert_eq!(z_snap["status"], "limited");
    assert_eq!(z_lim["remainingPercent"], 0);
    assert_eq!(z_lim["limitingRemainingPercent"], 0.0);
    assert_eq!(z_snap["worstRemainingPercent"], 0.0);
    assert_eq!(z_lim["limitingWindowId"], "weekly");
    assert_eq!(z_snap["limitingWindowId"], "weekly");
    assert_eq!(z_lim["resetsAt"], reset_weekly);
    assert_eq!(z_snap["resetsAt"], reset_weekly);
    assert_eq!(z_snap["observedAt"], obs_ts);
    assert_eq!(z_lim["observedAt"], obs_ts);
    write_quota_probes(&fx, &bindings, "org-b");
    for path in ["/api/usage/limits", "/api/usage/limits?headroom=new_task"] {
        let (status, hidden) = fx.request(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            hidden["windows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| !w["accountId"].as_str().unwrap().starts_with("acc-")),
            "{hidden}"
        );
        if let Some(entries) = hidden["summary"]["entries"].as_array() {
            for row in entries.iter().filter(|row| row["source"] == "account") {
                assert_eq!(row["unavailableReason"], "identity_unverified");
                assert!(row["remainingPercent"].is_null());
            }
        }
    }
    let (_, hidden) = fx
        .request(Method::GET, "/api/provider-accounts", None)
        .await;
    for (id, _) in bindings {
        let status = &paired_find_account(&hidden, id)["status"];
        assert_eq!(status["usage"]["unavailableReason"], "identity_unverified");
        assert!(status["quotaSnapshot"]["limitingRemainingPercent"].is_null());
        assert_eq!(status["quotaSnapshot"]["windows"], json!([]));
    }

    let bin = fx.root.join("probe-bin");
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("claude");
    fs::write(&cli, r#"#!/bin/sh
case "$CLAUDE_CONFIG_DIR" in
  */profiles/u) echo '{"loggedIn":true,"authMethod":"oauth","accountId":"acc-claude-u","email":"same@example.test"}' ;;
  *) echo '{"loggedIn":false,"authMethod":"oauth"}' ;;
esac
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
    fx.server.set_test_setup_probe_env(
        Some(
            af_desk_server::setup_status::SetupProbeEnv::for_isolated_path(
                bin,
                fx.root.join("empty-home"),
                Duration::from_secs(2),
            ),
        ),
        None,
    );
    let (status, rejected) = fx
        .request(
            Method::POST,
            "/api/provider-accounts/acc-claude-u/probe?refresh=manual",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["ok"], false);
    assert_eq!(
        rejected["status"]["failureClass"], "account_org_mismatch",
        "{rejected}"
    );
    write_quota_probes(&fx, &bindings, "org-a");
    let (_, restored) = fx.request(Method::GET, "/api/usage/limits", None).await;
    let windows = restored["windows"].as_array().unwrap();
    assert!(
        windows.iter().all(|w| w["accountId"] != "acc-claude-u"),
        "{restored}"
    );
    assert!(windows.iter().any(|w| w["accountId"] == "acc-claude-z"));

    fx.finish().await;
}

#[tokio::test]
async fn limits_fetched_at_comes_only_from_usage_query_cache_peek() {
    let now = Utc::now();
    let reset =
        (now + chrono::Duration::hours(5)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let obs =
        (now - chrono::Duration::minutes(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let state = fx.server.state();
    let db = state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        conn.execute_batch(&format!(
            "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
             VALUES ('acc-peek', 'codex', 'Peek', 'subscription_cli', 'isolated_dir', 'profiles/peek', 1, 0, 1, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z');
             INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
             VALUES ('acc-peek', 'codex', 1, '5h', 'ok', 40.0, '{obs}', '{reset}', '{obs}', NULL, 'official_cli');"
        ))?;
        Ok(())
    })
    .expect("seed");

    write_quota_probes(&fx, &[("acc-peek", 1)], "org-a");
    let (st1, lim1) = fx.request(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st1, StatusCode::OK);
    let e1 = paired_find_summary_entry(&lim1, "acc-peek");
    assert_eq!(e1["observedAt"], obs);
    assert!(e1["fetchedAt"].is_null());
    assert!(e1["nextFetchAllowedAt"].is_null());

    let key = af_desk_server::account_auth_runtime::UsageCacheKey {
        org_id: Some("org-a".to_owned()),
        host_id: fx.root.join("data").display().to_string(),
        provider: "codex".to_string(),
        account_id: "acc-peek".to_string(),
        auth_generation: 1,
        window_scope: "default".to_string(),
    };
    let snap = state
        .batch2_state
        .usage_cache
        .get_or_fetch(key, 60, false, || async {
            af_desk_server::account_auth_runtime::UsageFetchOutcome {
                data_source: "official_cli".to_string(),
                resets_at: Some(reset.clone()),
                unavailable_reason: None,
                retry_after_secs: None,
                succeeded: true,
            }
        })
        .await;
    assert!(snap.fetched_at.is_some());

    let (st2, lim2) = fx.request(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st2, StatusCode::OK);
    let (st_acc, accs) = fx
        .request(Method::GET, "/api/provider-accounts", None)
        .await;
    assert_eq!(st_acc, StatusCode::OK);
    let e2 = paired_find_summary_entry(&lim2, "acc-peek");
    let a2 = &paired_find_account(&accs, "acc-peek")["status"]["usage"];
    assert_eq!(e2["fetchedAt"], json!(snap.fetched_at));
    assert_eq!(a2["fetchedAt"], json!(snap.fetched_at));
    assert_eq!(e2["nextFetchAllowedAt"], json!(snap.next_fetch_allowed_at));
    assert_eq!(a2["nextFetchAllowedAt"], json!(snap.next_fetch_allowed_at));
    assert_eq!(e2["observedAt"], obs);

    fx.finish().await;
}

#[test]
fn agy_usage_probe_report_separates_limiting_and_earliest_resets_and_keeps_identity_unverified() {
    let now = Utc::now();
    let reset_5h =
        (now + chrono::Duration::hours(3)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let reset_weekly =
        (now + chrono::Duration::hours(9)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let stdout = json!({
        "status": "SUCCESS",
        "command": {
            "name": "usage",
            "data": {
                "groups": [{
                    "name": "main",
                    "buckets": [
                        { "id": "5h", "remaining_percent": 80, "reset_at": reset_5h },
                        { "id": "weekly", "remaining_percent": 12.5, "reset_at": reset_weekly }
                    ]
                }]
            }
        }
    })
    .to_string();
    let report = af_desk_server::providers::agy_usage_probe::parse_agy_usage_probe_report(
        &af_desk_server::providers::agy_usage_probe::AgyUsageProbeOutputInput {
            account_id: "default:agy",
            auth_generation: 0,
            exit_code: Some(0),
            timed_out: false,
            spawn_error: None,
            stdout: &stdout,
            stderr: "",
            min_interval: std::time::Duration::from_secs(300),
        },
    );
    assert!(!report.identity_verified);
    assert_eq!(report.limiting_window_id.as_deref(), Some("weekly"));
    assert_eq!(report.limiting_remaining_percent, Some(12.5));
    assert_eq!(
        report
            .resets_at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()),
        chrono::DateTime::parse_from_rfc3339(&reset_weekly).ok()
    );
    assert_eq!(
        report
            .earliest_resets_at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()),
        chrono::DateTime::parse_from_rfc3339(&reset_5h).ok()
    );
}

fn write_session_total_cli(path: &Path, version: &str, restores_totals: bool) {
    let restores_totals = if restores_totals { "yes" } else { "no" };
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
total_file="$(dirname "$0")/session-total-cents"
case "$*" in
  *--output-format\ stream-json*)
    spent=0
    case "$*" in
      *--resume\ cli-total-1*)
        if [ "{restores_totals}" = yes ]; then spent=$(cat "$total_file"); fi ;;
    esac
    total=$((spent + 10))
    if [ "$spent" -gt 0 ] || [ ! -f "$total_file" ]; then printf '%s' "$total" > "$total_file"; fi
    cost=$(printf '0.%02d' "$total")
    printf '%s\n' '{{"type":"system","subtype":"init","session_id":"cli-total-1","model":"claude-sonnet-5-5","claude_code_version":"{version}"}}'
    printf '%s\n' "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"cli-total-1\",\"result\":\"ok\",\"total_cost_usd\":$cost,\"usage\":{{\"input_tokens\":1000,\"output_tokens\":10}}}}"
    ;;
esac
"#
    );
    fs::write(path, script).expect("write session total cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod session total cli");
}

#[tokio::test]
async fn resumed_session_cost_is_counted_once_for_new_and_old_cli_versions() {
    for (version, restores_totals) in [("2.1.277", true), ("2.1.276", false)] {
        let fx = Fixture::start("2026-12-01T00:00:00Z").await;
        let cli = fx.root.join("session-total-cli.sh");
        write_session_total_cli(&cli, version, restores_totals);
        fx.server.set_test_provider_bin(Some(cli));
        let repo_dir = fx.root.join("repo");
        fs::create_dir_all(&repo_dir).expect("repo dir");

        let (status, session) = fx
            .request(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": "claude",
                    "model": "claude-sonnet-5-5",
                    "input": { "text": "first" },
                    "cwd": repo_dir.display().to_string()
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{session}");
        let sid = session["sessionId"].as_str().expect("sid").to_string();
        fx.wait_session_idle(&sid, 1).await;
        for (text, turns) in [("second", 2), ("third", 3)] {
            let (status, sent) = fx
                .request(
                    Method::POST,
                    &format!("/api/sessions/{sid}/messages"),
                    Some(json!({ "text": text })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{sent}");
            fx.wait_session_idle(&sid, turns).await;
        }

        let (status, usage) = fx
            .request(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{usage}");
        assert_eq!(usage["totals"]["inputTokens"], 3000, "{version} {usage}");
        let cost = usage["totals"]["costUsd"].as_f64().expect("costUsd");
        assert!((cost - 0.30).abs() < 1e-9, "{version} {usage}");
        fx.finish().await;
    }
}

fn budget(id: &str, project: Option<&str>, period: &str) -> Value {
    json!({
        "id": id, "projectId": project, "period": period,
        "limitUsd": 0.1, "warnAtPercent": 80, "enabled": true
    })
}

async fn open_budget_alerts(fx: &Fixture) -> Vec<Value> {
    let (status, items) = fx
        .request(Method::GET, "/api/inbox?status=open", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{items}");
    let (status, snapshot) = fx.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot["inbox"], items, "both reads show the same inbox");
    let mut alerts: Vec<Value> = items
        .as_array()
        .expect("inbox")
        .iter()
        .filter(|item| {
            item["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("budget:"))
        })
        .cloned()
        .collect();
    alerts.sort_by_key(|item| item["id"].to_string());
    alerts
}

async fn wait_budget_alerts(fx: &Fixture, count: usize) -> Vec<Value> {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let alerts = open_budget_alerts(fx).await;
            if alerts.len() >= count {
                return alerts;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("budget alerts")
}

#[tokio::test]
async fn a_crossed_budget_reaches_the_inbox_once_and_never_stops_a_turn() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let mut projects = Vec::new();
    for name in ["Shop", "Quiet"] {
        let dir = fx.root.join(name);
        fs::create_dir_all(&dir).expect("project dir");
        let (status, body) = fx
            .request(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": dir })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        projects.push(
            body["project"]["id"]
                .as_str()
                .expect("project id")
                .to_string(),
        );
    }
    let settings = json!({
        "timezone": "UTC",
        "prices": [],
        "budgets": [
            budget("day", None, "daily"),
            budget("month", None, "monthly"),
            budget("shop", Some(&projects[0]), "monthly"),
            budget("quiet", Some(&projects[1]), "monthly")
        ]
    });
    let (status, saved) = fx
        .request(Method::PUT, "/api/usage/settings", Some(settings.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        open_budget_alerts(&fx).await.is_empty(),
        "nothing spent yet"
    );

    let (status, created) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": projects[0],
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "claude-ok" },
                "cwd": fx.root.join("Shop")
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let session = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();
    fx.wait_session_idle(&session, 1).await;
    let alerts = wait_budget_alerts(&fx, 3).await;
    assert_eq!(alerts.len(), 3, "{alerts:?}");
    for alert in &alerts {
        assert_eq!(alert["kind"], "message");
        assert_eq!(alert["notify"], "needs_you");
        assert_eq!(alert["priority"], "normal");
        let title = alert["title"].as_str().expect("title");
        assert!(title.ends_with("$0.12 / $0.10"), "{title}");
    }
    let month = alerts[1]["title"].as_str().expect("month title");
    assert!(
        month.contains("월 예산을 다 썼어요 · 전체 프로젝트"),
        "{month}"
    );
    assert!(alerts[1]["projectId"].is_null());
    assert_eq!(alerts[2]["projectId"], projects[0].as_str());

    let ids: Vec<&Value> = alerts.iter().map(|alert| &alert["id"]).collect();
    let (status, dismissed) = fx
        .request(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "ids": ids })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismissed}");
    assert_eq!(dismissed["updated"], 3);

    let (status, next) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{session}/messages"),
            Some(json!({ "text": "claude-ok" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    let snapshot = fx.wait_session_idle(&session, 2).await;
    assert_eq!(
        snapshot["turns"][1]["status"], "completed",
        "a spent budget stops nothing"
    );

    let fx = fx.restart(&reset).await;
    let (status, saved) = fx
        .request(Method::PUT, "/api/usage/settings", Some(settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        open_budget_alerts(&fx).await.is_empty(),
        "dismissed alerts stay away in the same period, also after a restart"
    );
    fx.finish().await;
}

async fn spend_one_turn(fx: &Fixture) {
    let dir = fx.root.join("spend");
    fs::create_dir_all(&dir).expect("session dir");
    let (status, created) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "claude-ok" },
                "cwd": dir
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let session = created["sessionId"].as_str().expect("session id");
    fx.wait_session_idle(session, 1).await;
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let (status, report) = fx.request(Method::GET, "/api/usage/report", None).await;
            assert_eq!(status, StatusCode::OK, "{report}");
            if report["totals"]["turns"] == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("recorded usage");
}

#[tokio::test]
async fn a_budget_saved_from_the_phone_settings_alerts_without_another_turn() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let first = budget("first", None, "monthly");
    let mut patch = json!({ "usage": { "budgets": [first] } });
    let (status, saved) = fx
        .request(Method::PATCH, "/api/settings", Some(patch.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    spend_one_turn(&fx).await;
    assert_eq!(wait_budget_alerts(&fx, 1).await.len(), 1);

    patch["usage"]["budgets"] = json!([first, budget("mobile-daily-alert", None, "monthly")]);
    let (status, saved) = fx
        .request(Method::PATCH, "/api/settings", Some(patch))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let alerts = wait_budget_alerts(&fx, 2).await;
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    assert!(
        alerts.iter().any(|alert| alert["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("budget:mobile-daily-alert:"))),
        "{alerts:?}"
    );
    fx.finish().await;
}

#[tokio::test]
async fn a_changed_limit_alerts_once_more_and_the_same_limit_does_not() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let save = async |limit: f64| {
        let mut row = budget("month", None, "monthly");
        row["limitUsd"] = json!(limit);
        let settings = json!({ "timezone": "UTC", "prices": [], "budgets": [row] });
        let (status, saved) = fx
            .request(Method::PUT, "/api/usage/settings", Some(settings))
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    };
    save(0.1).await;
    spend_one_turn(&fx).await;
    let first = wait_budget_alerts(&fx, 1).await;
    assert_eq!(first.len(), 1, "{first:?}");
    let first_id = first[0]["id"].as_str().expect("id");
    assert!(first_id.ends_with(":exceeded@0.1"), "{first_id}");

    save(0.12).await;
    let second = open_budget_alerts(&fx).await;
    assert_eq!(second.len(), 1, "{second:?}");
    let second_id = second[0]["id"].as_str().expect("id");
    assert!(second_id.ends_with(":exceeded@0.12"), "{second_id}");
    save(0.12).await;
    assert_eq!(open_budget_alerts(&fx).await, second, "the same limit");

    let (status, dismissed) = fx
        .request(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "ids": [second_id] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismissed}");
    for limit in [0.12, 0.1] {
        save(limit).await;
        let open = open_budget_alerts(&fx).await;
        assert!(open.is_empty(), "{limit} was already announced: {open:?}");
    }
    fx.finish().await;
}

#[tokio::test]
async fn a_budget_for_all_projects_survives_an_ambiguous_project_registration() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let mut projects = Vec::new();
    for name in ["Shop", "Quiet"] {
        let dir = fx.root.join(name);
        fs::create_dir_all(&dir).expect("project dir");
        let (status, body) = fx
            .request(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": dir })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        projects.push(body["project"].clone());
    }
    spend_one_turn(&fx).await;
    let register_first_at = |path: &Value| {
        let applied = af_desk_db::ProjectionWriter::for_data_dir(&fx.root.join("data"))
            .apply_snapshot_value(&json!({
                "schema": "af-board/1",
                "projects": [{
                    "id": projects[0]["id"], "path": path, "board": { "runs": [] }
                }]
            }))
            .expect("projection");
        assert!(applied.is_complete());
    };
    register_first_at(&projects[1]["path"]);

    let all = budget("all", None, "monthly");
    let (status, saved) = fx
        .request(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({ "timezone": "UTC", "prices": [], "budgets": [all] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, shown) = fx.request(Method::GET, "/api/usage/budgets", None).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["budgets"][0]["knownSpentUsd"], 0.1234, "{shown}");

    let project = budget("shop", projects[0]["id"].as_str(), "monthly");
    let (status, saved) = fx
        .request(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({ "timezone": "UTC", "prices": [], "budgets": [all, project] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, shown) = fx.request(Method::GET, "/api/usage/budgets", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{shown}");
    assert!(shown.to_string().contains("ambiguous_project"), "{shown}");

    register_first_at(&projects[0]["path"]);
    let alerts = open_budget_alerts(&fx).await;
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0]["projectId"].is_null(), "{alerts:?}");
    fx.finish().await;
}

#[tokio::test]
async fn budgets_and_their_alerts_count_days_in_the_usage_timezone() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    spend_one_turn(&fx).await;
    for (zone, hours) in [("Pacific/Kiritimati", 14), ("Etc/GMT+12", -12)] {
        let settings = json!({
            "timezone": zone, "prices": [], "budgets": [budget("day", None, "daily")]
        });
        let (status, saved) = fx
            .request(Method::PUT, "/api/usage/settings", Some(settings))
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let today = || {
            (Utc::now() + chrono::Duration::hours(hours))
                .format("%Y-%m-%d")
                .to_string()
        };
        let before = today();
        let (status, local) = fx.request(Method::GET, "/api/usage/budgets", None).await;
        assert_eq!(status, StatusCode::OK, "{local}");
        let shown = local["budgets"][0]["periodStart"].as_str().expect("day");
        assert!(
            [before, today()].iter().any(|day| day == shown),
            "{zone}: {shown}"
        );
        let alerts = wait_budget_alerts(&fx, 1).await;
        assert_eq!(alerts.len(), 1, "{zone}: {alerts:?}");
        let id = alerts[0]["id"].as_str().expect("id");
        assert!(
            id.starts_with(&format!("budget:day:{shown}:")),
            "{zone}: {id} is not of {shown}"
        );
    }
    let before = Utc::now().format("%Y-%m-%d").to_string();
    let (status, asked) = fx
        .request(Method::GET, "/api/usage/budgets?tzOffsetMinutes=0", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    let shown = asked["budgets"][0]["periodStart"].as_str().expect("day");
    let after = Utc::now().format("%Y-%m-%d").to_string();
    assert!(
        shown == before || shown == after,
        "an asked offset still wins"
    );
    fx.finish().await;
}

#[tokio::test]
async fn a_budget_of_a_project_registered_later_counts_its_usage_and_alerts() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let dir = fx.root.join("Shop");
    fs::create_dir_all(&dir).expect("project dir");
    let (status, created) = fx
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "Shop", "path": dir })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let stored = created["project"]["id"].as_str().expect("project id");
    let path = &created["project"]["path"];
    let (status, session) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": stored,
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "claude-ok" },
                "cwd": dir
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let session = session["sessionId"].as_str().expect("session id");
    fx.wait_session_idle(session, 1).await;

    let registered = "a1b2c3d4e5f6";
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&fx.root.join("data"))
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [{ "id": registered, "path": path, "board": { "runs": [] } }]
        }))
        .expect("projection");
    assert!(applied.is_complete());
    let settings = json!({
        "timezone": "UTC", "prices": [],
        "budgets": [
            budget("after", Some(registered), "monthly"),
            budget("before", Some(stored), "monthly")
        ]
    });
    let (status, saved) = fx
        .request(Method::PUT, "/api/usage/settings", Some(settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let alerts = wait_budget_alerts(&fx, 2).await;
    for path in ["/api/usage/budgets", "/api/usage/budgets?tzOffsetMinutes=0"] {
        let (status, shown) = fx.request(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        for row in shown["budgets"].as_array().expect("budgets") {
            assert_eq!(row["knownSpentUsd"], 0.1234, "{path}: {row}");
            assert_eq!(row["state"], "exceeded", "{path}: {row}");
        }
    }
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    for alert in &alerts {
        assert_eq!(alert["projectId"], registered, "{alert}");
        let title = alert["title"].as_str().expect("title");
        assert!(title.contains(" · Shop · $0.12 / $0.10"), "{title}");
    }
    fx.finish().await;
}

fn pair_phones(fx: &Fixture, phones: &[(&str, &str, &[&str])]) {
    let expires_at = (Utc::now() + chrono::Duration::hours(2))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let devices: Vec<Value> = phones
        .iter()
        .map(|(id, token, project_ids)| {
            let mut hash = String::with_capacity(64);
            for byte in Sha256::digest(token.as_bytes()) {
                hash.push_str(&format!("{byte:02x}"));
            }
            json!({
                "id": id,
                "tokenHash": hash,
                "label": id,
                "scope": "mobile:standard",
                "boundHost": format!("127.0.0.1:{}", fx.server.port()),
                "expiresAt": expires_at,
                "projectIds": project_ids
            })
        })
        .collect();
    fs::write(
        fx.root.join("data/remote-access.json"),
        json!({ "devices": devices }).to_string(),
    )
    .expect("pair phones");
}

async fn replayed_events(fx: &Fixture, token: &str, until: &str) -> String {
    let mut req = format!("ws://127.0.0.1:{}/ws", fx.server.port())
        .into_client_request()
        .expect("ws request");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {token}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");
    let subscribe = json!({ "type": "subscribe", "fromSeq": 0 }).to_string();
    ws.send(Message::Text(subscribe.into()))
        .await
        .expect("subscribe");
    let mut seen = String::new();
    tokio::time::timeout(TIMEOUT, async {
        while !seen.contains(until) {
            let message = ws.next().await.expect("ws open").expect("ws message");
            if let Message::Text(raw) = message {
                seen.push_str(&raw);
                seen.push('\n');
            }
        }
    })
    .await
    .expect("replayed event");
    while let Ok(Some(Ok(message))) =
        tokio::time::timeout(Duration::from_millis(500), ws.next()).await
    {
        if let Message::Text(raw) = message {
            seen.push_str(&raw);
            seen.push('\n');
        }
    }
    seen
}

#[tokio::test]
async fn a_phone_limited_to_one_project_sees_only_that_projects_budget_alert() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let mut projects = Vec::new();
    for name in ["Shop", "Quiet"] {
        let dir = fx.root.join(name);
        fs::create_dir_all(&dir).expect("project dir");
        let (status, body) = fx
            .request(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": dir })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        projects.push(
            body["project"]["id"]
                .as_str()
                .expect("project id")
                .to_string(),
        );
    }
    let settings = json!({
        "timezone": "UTC",
        "prices": [],
        "budgets": [
            budget("shop", Some(&projects[0]), "monthly"),
            budget("quiet", Some(&projects[1]), "monthly")
        ]
    });
    let (status, saved) = fx
        .request(Method::PUT, "/api/usage/settings", Some(settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    for (count, project, name) in [(1, &projects[1], "Quiet"), (2, &projects[0], "Shop")] {
        let (status, created) = fx
            .request(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project,
                    "provider": "claude",
                    "model": "claude-sonnet-5-5",
                    "input": { "text": "claude-ok" },
                    "cwd": fx.root.join(name)
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let session = created["sessionId"].as_str().expect("session id");
        fx.wait_session_idle(session, 1).await;
        assert_eq!(wait_budget_alerts(&fx, count).await.len(), count);
    }
    let alerts = open_budget_alerts(&fx).await;
    let quiet = alerts[0]["id"].as_str().expect("alert id");
    let shop = alerts[1]["id"].as_str().expect("alert id");
    assert!(quiet.starts_with("budget:quiet:"), "{alerts:?}");
    assert!(shop.starts_with("budget:shop:"), "{alerts:?}");

    pair_phones(&fx, &[("shop-phone", SHOP_PHONE, &[projects[0].as_str()])]);
    let fx = fx.restart_on_same_port(&reset).await;
    for path in ["/api/inbox?status=open", "/api/snapshot"] {
        let (status, body) = fx.request_as(SHOP_PHONE, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let text = body.to_string();
        assert!(text.contains(shop), "{path}: {text}");
        assert!(!text.contains(quiet), "{path}: {text}");
    }

    let (status, listed) = fx
        .request_as(SHOP_PHONE, Method::GET, "/api/inbox?status=open", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let (status, counts) = fx
        .request_as(SHOP_PHONE, Method::GET, "/api/inbox/counts", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{counts}");
    assert_eq!(
        counts["open"],
        listed.as_array().expect("inbox").len(),
        "{counts} {listed}"
    );

    for (token, alert, expected) in [
        (SHOP_PHONE, shop, StatusCode::OK),
        (SHOP_PHONE, quiet, StatusCode::NOT_FOUND),
        (TOKEN, quiet, StatusCode::OK),
    ] {
        let path = format!("/api/inbox/{alert}");
        let (status, body) = fx.request_as(token, Method::GET, &path, None).await;
        assert_eq!(status, expected, "{path}: {body}");
    }

    let owner = replayed_events(&fx, TOKEN, shop).await;
    assert!(owner.contains(quiet), "{owner}");
    let phone = replayed_events(&fx, SHOP_PHONE, shop).await;
    assert!(!phone.contains(quiet), "{phone}");
    fx.finish().await;
}

#[tokio::test]
async fn a_limited_phone_never_sees_the_all_projects_budget_alert() {
    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let dir = fx.root.join("Shop");
    fs::create_dir_all(&dir).expect("project dir");
    let (status, body) = fx
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "Shop", "path": dir })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let shop_project = body["project"]["id"].as_str().expect("project id");
    let settings = json!({
        "timezone": "UTC",
        "prices": [],
        "budgets": [
            budget("all", None, "monthly"),
            budget("shop", Some(shop_project), "monthly")
        ]
    });
    let (status, saved) = fx
        .request(Method::PUT, "/api/usage/settings", Some(settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, created) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": shop_project,
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "claude-ok" },
                "cwd": dir
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let session = created["sessionId"].as_str().expect("session id");
    fx.wait_session_idle(session, 1).await;
    let alerts = wait_budget_alerts(&fx, 2).await;
    let all = alerts[0]["id"].as_str().expect("alert id");
    let shop = alerts[1]["id"].as_str().expect("alert id");
    assert!(all.starts_with("budget:all:"), "{alerts:?}");
    assert!(shop.starts_with("budget:shop:"), "{alerts:?}");

    pair_phones(
        &fx,
        &[
            ("shop-phone", SHOP_PHONE, &[shop_project]),
            ("open-phone", OPEN_PHONE, &[]),
        ],
    );
    let fx = fx.restart_on_same_port(&reset).await;
    let mut open = Vec::new();
    for token in [SHOP_PHONE, OPEN_PHONE, TOKEN] {
        let mut seen = Vec::new();
        for path in [
            "/api/inbox?status=open",
            "/api/snapshot",
            "/api/inbox/counts",
            "/api/activity",
        ] {
            let (status, body) = fx.request_as(token, Method::GET, path, None).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            seen.push(body);
        }
        let limited = token == SHOP_PHONE;
        for body in &seen[..2] {
            let text = body.to_string();
            assert!(text.contains(shop), "{token}: {text}");
            assert_eq!(text.contains(all), !limited, "{token}: {text}");
        }
        open.push((
            seen[2]["open"].as_i64().expect("open"),
            seen[2]["needsYou"].as_i64().expect("needs you"),
            seen[3]["inbox"].as_i64().expect("activity inbox"),
        ));

        let path = format!("/api/inbox/{all}");
        let (status, body) = fx.request_as(token, Method::GET, &path, None).await;
        let expected = if limited {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::OK
        };
        assert_eq!(status, expected, "{token}: {body}");

        let replayed = replayed_events(&fx, token, shop).await;
        assert_eq!(replayed.contains(all), !limited, "{token}: {replayed}");
    }
    let (hidden, shown, owner) = (open[0], open[1], open[2]);
    assert_eq!(shown, owner);
    assert_eq!(hidden, (owner.0 - 1, owner.1 - 1, owner.2 - 1));

    let (status, body) = fx
        .request_as(
            SHOP_PHONE,
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": all })),
        )
        .await;
    assert!(
        status != StatusCode::OK || body["updated"] == 0,
        "{status} {body}"
    );
    assert_eq!(open_budget_alerts(&fx).await.len(), 2);
    fx.finish().await;
}

#[tokio::test]
async fn usage_report_includes_utility_rows_and_preserves_conversation_metadata() {
    use af_desk_db::write_usage::{RecordTurnUsageInput, record_turn_usage_on_conn};

    let reset = (Utc::now() + chrono::Duration::hours(4))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fx = Fixture::start(&reset).await;
    let dir = fx.root.join("util-report");
    fs::create_dir_all(&dir).expect("session dir");
    let (status, created) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "claude-ok" },
                "cwd": dir
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let session_id = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();
    fx.wait_session_idle(&session_id, 1).await;

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let (base_in, base_out, base_turns) = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (status, report) = fx
                .request(
                    Method::GET,
                    &format!("/api/usage/report?from={today}&to={today}"),
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{report}");
            if report["totals"]["turns"].as_i64().unwrap_or(0) >= 1 {
                return (
                    report["totals"]["inputTokens"].as_i64().unwrap_or(0),
                    report["totals"]["outputTokens"].as_i64().unwrap_or(0),
                    report["totals"]["turns"].as_i64().unwrap_or(0),
                );
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("base usage");

    let db = af_desk_db::DeskDb::open(
        &fx.root.join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let newer_ts = (Utc::now() + chrono::Duration::seconds(5))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.with_conn(|conn| {
        record_turn_usage_on_conn(
            conn,
            &RecordTurnUsageInput {
                session_id: session_id.clone(),
                turn_id: "utility:session_title:e2e-1".to_string(),
                thread_id: session_id.clone(),
                project_id: None,
                provider: "claude".to_string(),
                account_id: Some("utility-acc".to_string()),
                model: "claude-haiku-4-5".to_string(),
                role: "worker".to_string(),
                source: "utility".to_string(),
                automation_id: None,
                input_tokens: 11,
                output_tokens: 7,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some(newer_ts.clone()),
                turn_kind: Some("utility:session_title".to_string()),
                api_request_count: Some(1),
                last_context_tokens: None,
                cache_write_5m_tokens: None,
                cache_write_1h_tokens: None,
                idle_gap_ms: None,
                prefix_sha256: None,
                peak_context_tokens: None,
                started_at: None,
                usage_observed: true,
                initiator_kind: af_desk_db::UsageInitiatorKind::Agent,
                ..Default::default()
            },
        )?;
        record_turn_usage_on_conn(
            conn,
            &RecordTurnUsageInput {
                session_id: "utility:triangulation:room:e2e".to_string(),
                turn_id: "utility:triangulation:e2e-1".to_string(),
                thread_id: "utility:triangulation:room:e2e".to_string(),
                project_id: None,
                provider: "claude".to_string(),
                account_id: Some("utility-acc".to_string()),
                model: "claude-haiku-4-5".to_string(),
                role: "worker".to_string(),
                source: "utility".to_string(),
                automation_id: None,
                input_tokens: 23,
                output_tokens: 12,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some(newer_ts),
                turn_kind: Some("utility:triangulation".to_string()),
                api_request_count: Some(1),
                last_context_tokens: None,
                cache_write_5m_tokens: None,
                cache_write_1h_tokens: None,
                idle_gap_ms: None,
                prefix_sha256: None,
                peak_context_tokens: None,
                started_at: None,
                usage_observed: true,
                initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .expect("insert utility usage rows");

    let (status, report) = fx
        .request(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["totals"]["turns"], base_turns + 2, "{report}");
    assert_eq!(report["totals"]["inputTokens"], base_in + 34, "{report}");
    assert_eq!(report["totals"]["outputTokens"], base_out + 19, "{report}");

    let top = report["topSessions"].as_array().expect("topSessions");
    let conv_row = top
        .iter()
        .find(|row| row["sessionId"].as_str() == Some(session_id.as_str()))
        .expect("conversation row in topSessions");
    assert_eq!(conv_row["source"], "user", "{conv_row}");
    assert_eq!(conv_row["model"], "claude-sonnet-5-5", "{conv_row}");
    let util_row = top
        .iter()
        .find(|row| row["sessionId"].as_str() == Some("utility:triangulation:room:e2e"))
        .expect("synthetic utility row in topSessions");
    assert_eq!(util_row["source"], "utility", "{util_row}");
    assert_eq!(util_row["tokens"], 35, "{util_row}");
    assert_ne!(
        db.get_session_resume_account_id(&session_id, "legacy-tok")
            .expect("resume acc")
            .flatten()
            .as_deref(),
        Some("utility-acc")
    );
    fx.finish().await;
}
