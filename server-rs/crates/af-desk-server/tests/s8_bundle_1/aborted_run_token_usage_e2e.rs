#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "aborted-run-usage-e2e-install-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-aborted-usage-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_claude_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write fake claude script");
    let mut perms = fs::metadata(&path).expect("script metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod script");
    path
}

struct ServerFixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
}

impl ServerFixture {
    async fn start(label: &str, fake_cli: PathBuf) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "aborted-usage-e2e".to_string(),
                instance_id: format!("inst-{label}"),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_bin(Some(fake_cli));
        Self {
            server,
            root,
            data_dir,
        }
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    async fn req_json(
        &self,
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
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_bot_message_terminal(&self, bot_id: &str, message_id: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let (st, body) = self
                    .req_json(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                if st == StatusCode::OK
                    && let Some(items) = body["messages"].as_array()
                    && let Some(found) = items
                        .iter()
                        .find(|m| m["messageId"].as_str() == Some(message_id))
                    && matches!(found["phase"].as_str(), Some("done" | "failed"))
                {
                    return found.clone();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("wait bot message terminal")
    }

    async fn wait_session_usage_turns(&self, session_id: &str, min_turns: i64) -> Value {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (st, usage) = self
                    .req_json(
                        Method::GET,
                        &format!("/api/usage/sessions/{session_id}"),
                        None,
                    )
                    .await;
                if st == StatusCode::OK && usage["turns"].as_i64().unwrap_or(0) >= min_turns {
                    return usage;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("wait session usage turns")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn wait_file_exists(path: &Path) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("wait marker file");
}

#[tokio::test]
async fn bot_chat_killed_and_stopped_runs_record_emitted_usage() {
    let bin_root = temp_dir("bot-bin");
    let stop_ready = bin_root.join("bot-stop-ready");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         prompt=\"$*\"\n\
         case \"$prompt\" in\n\
           *\"[BOT:baseline]\"*)\n\
             printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-4-6\"}}'\n\
             printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-base\",\"model\":\"claude-sonnet-4-6\",\"content\":[{{\"type\":\"text\",\"text\":\"baseline ok\"}}],\"usage\":{{\"input_tokens\":1000,\"output_tokens\":20}}}}}}'\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"baseline ok\",\"usage\":{{\"input_tokens\":1000,\"output_tokens\":20}}}}'\n\
             exit 0\n\
             ;;\n\
           *\"[BOT:kill]\"*)\n\
             printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-4-6\"}}'\n\
             printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-kill\",\"model\":\"claude-sonnet-4-6\",\"content\":[{{\"type\":\"text\",\"text\":\"partial before kill\"}}],\"usage\":{{\"input_tokens\":4400,\"output_tokens\":40}}}}}}'\n\
             kill -9 $$\n\
             ;;\n\
           *\"[BOT:stop]\"*)\n\
             trap 'printf \"%s\\n\" '\\''{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"stopped\",\"usage\":{{\"input_tokens\":5500,\"output_tokens\":50}}}}'\\''; exit 0' TERM\n\
             printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-4-6\"}}'\n\
             touch \"{}\"\n\
             while true; do sleep 1; done\n\
             ;;\n\
           *)\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"fallback\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}}}}'\n\
             exit 0\n\
             ;;\n\
         esac\n",
        stop_ready.display()
    );
    let fake_cli = write_fake_claude_script(&bin_root, "claude", &script);
    let fx = ServerFixture::start("bot-aborted", fake_cli).await;

    let (st, created) = fx
        .req_json(
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "aborted-usage-bot",
                "instructionsMd": "# Test bot",
                "executionMode": "single_pass",
                "agentHarness": "claude",
                "model": "claude-sonnet-4-6"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    let (st, msg1) = fx
        .req_json(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "content": "[BOT:baseline] first turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{msg1}");
    let conv_id = msg1["conversationId"]
        .as_str()
        .expect("conversationId")
        .to_string();
    let mid1 = msg1["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid1")
        .to_string();
    let row1 = fx.wait_bot_message_terminal(&bot_id, &mid1).await;
    assert_eq!(row1["phase"], "done", "{row1}");

    let (st, u1) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/sessions/bot:{bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{u1}");
    assert_eq!(u1["turns"], 1, "{u1}");
    assert_eq!(u1["totals"]["inputTokens"], 1000, "{u1}");

    let (st, msg2) = fx
        .req_json(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "conversationId": conv_id, "content": "[BOT:kill] killed turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{msg2}");
    let mid2 = msg2["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid2")
        .to_string();
    let row2 = fx.wait_bot_message_terminal(&bot_id, &mid2).await;
    assert_eq!(row2["phase"], "failed", "{row2}");

    let (st, u2) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/sessions/bot:{bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{u2}");
    assert_eq!(u2["turns"], 2, "{u2}");
    assert_eq!(u2["totals"]["inputTokens"], 5400, "{u2}");
    assert_eq!(u2["totals"]["outputTokens"], 60, "{u2}");
    assert_eq!(u2["contextUsage"]["usedTokens"], 4400, "{u2}");

    let (st, msg3) = fx
        .req_json(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "conversationId": conv_id, "content": "[BOT:stop] stopped turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{msg3}");
    let mid3 = msg3["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid3")
        .to_string();
    wait_file_exists(&stop_ready).await;

    let (st, stop_res) = fx
        .req_json(
            Method::POST,
            &format!("/api/bots/{bot_id}/conversations/{conv_id}/stop"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{stop_res}");
    let row3 = fx.wait_bot_message_terminal(&bot_id, &mid3).await;
    assert_eq!(row3["phase"], "failed", "{row3}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let u3 = loop {
        let (st, usage) = fx
            .req_json(
                Method::GET,
                &format!("/api/usage/sessions/bot:{bot_id}"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{usage}");
        if usage["turns"] == 3 || tokio::time::Instant::now() >= deadline {
            break usage;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(u3["turns"], 3, "{u3}");
    assert_eq!(u3["totals"]["inputTokens"], 10900, "{u3}");
    assert_eq!(u3["totals"]["outputTokens"], 110, "{u3}");
    assert_eq!(u3["contextUsage"]["usedTokens"], 5500, "{u3}");

    fx.finish().await;
    let _ = fs::remove_dir_all(&bin_root);
}

#[tokio::test]
async fn session_cancelled_run_records_emitted_usage_and_emits_usage_updated_event() {
    let bin_root = temp_dir("sess-cancel-bin");
    let cancel_ready = bin_root.join("sess-cancel-ready");
    let ws = temp_dir("sess-cancel-ws");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         prompt=\"$*\"\n\
         case \"$prompt\" in\n\
           *\"[SESS:followup]\"*)\n\
             printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-4-6\"}}'\n\
             printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-follow\",\"model\":\"claude-sonnet-4-6\",\"content\":[{{\"type\":\"text\",\"text\":\"followup ok\"}}],\"usage\":{{\"input_tokens\":50000,\"output_tokens\":250}}}}}}'\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"followup ok\",\"usage\":{{\"input_tokens\":50000,\"output_tokens\":250}}}}'\n\
             exit 0\n\
             ;;\n\
           *)\n\
             trap 'printf \"%s\\n\" '\\''{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"cancelled\",\"usage\":{{\"input_tokens\":7777,\"output_tokens\":77}}}}'\\''; exit 0' TERM\n\
             printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-4-6\"}}'\n\
             touch \"{}\"\n\
             while true; do sleep 1; done\n\
             ;;\n\
         esac\n",
        cancel_ready.display()
    );
    let fake_cli = write_fake_claude_script(&bin_root, "claude", &script);
    let fx = ServerFixture::start("sess-cancel", fake_cli).await;

    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "Cancel Usage Proj", "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, sess) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("sid")
        .to_string();

    let (st, msg) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "run until cancelled" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg}");
    wait_file_exists(&cancel_ready).await;

    let (st, intr) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{intr}");

    let usage = fx.wait_session_usage_turns(&sid, 1).await;
    assert_eq!(usage["turns"], 1, "{usage}");
    assert_eq!(usage["totals"]["inputTokens"], 7777, "{usage}");
    assert_eq!(usage["totals"]["outputTokens"], 77, "{usage}");
    assert_eq!(usage["totals"]["usageStatus"], "observed", "{usage}");
    assert_eq!(usage["contextUsage"]["usageStatus"], "observed", "{usage}");
    assert_eq!(usage["contextUsage"]["usedTokens"], 7777, "{usage}");

    let db = fx.open_db();
    let usage_event_payload: Value = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let found = db
                .with_conn(|conn| {
                    let mut stmt = conn.prepare(
                        "SELECT payload FROM events WHERE session_id = ?1 AND type = 'agent.usage.updated' ORDER BY seq DESC LIMIT 1",
                    )?;
                    let mut rows = stmt.query([&sid])?;
                    if let Some(row) = rows.next()? {
                        let raw: String = row.get(0)?;
                        Ok(serde_json::from_str::<Value>(&raw).ok())
                    } else {
                        Ok(None)
                    }
                })
                .expect("query usage.updated event");
            if let Some(payload) = found {
                return payload;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("wait agent.usage.updated event");
    assert_eq!(usage_event_payload["type"], "usage.updated");
    assert_eq!(usage_event_payload["usage"]["inputTokens"], 7777);
    assert_eq!(usage_event_payload["usage"]["outputTokens"], 77);
    assert!(
        usage_event_payload["usage"].get("contextTokens").is_none(),
        "cancelled usage.updated must omit contextTokens so live UI does not pin context meter: {usage_event_payload}"
    );

    let (st, msg2) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[SESS:followup] normal follow-up turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    let usage_after = fx.wait_session_usage_turns(&sid, 2).await;
    assert_eq!(usage_after["turns"], 2, "{usage_after}");
    assert_eq!(usage_after["totals"]["inputTokens"], 57777, "{usage_after}");
    assert_eq!(usage_after["totals"]["outputTokens"], 327, "{usage_after}");
    assert_eq!(
        usage_after["contextUsage"]["usedTokens"], 50000,
        "{usage_after}"
    );

    fx.finish().await;
    let _ = fs::remove_dir_all(&bin_root);
    let _ = fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn cancelled_run_without_emitted_usage_stays_unknown_without_fabricating_zero() {
    let bin_root = temp_dir("sess-silent-bin");
    let ready = bin_root.join("sess-silent-ready");
    let exited = bin_root.join("sess-silent-exited");
    let ws = temp_dir("sess-silent-ws");
    let script = format!(
        "#!/bin/sh\n\
         trap 'touch \"{}\"; exit 0' TERM\n\
         touch \"{}\"\n\
         while true; do sleep 1; done\n",
        exited.display(),
        ready.display()
    );
    let fake_cli = write_fake_claude_script(&bin_root, "claude", &script);
    let fx = ServerFixture::start("sess-silent", fake_cli).await;

    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "Silent Cancel Proj", "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, sess) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("sid")
        .to_string();

    let (st, msg) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "silent cancel" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg}");
    wait_file_exists(&ready).await;

    let (st, intr) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{intr}");
    wait_file_exists(&exited).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let (st, usage) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{usage}");
    assert_eq!(usage["turns"], 0, "{usage}");
    assert_eq!(usage["totals"]["usageStatus"], "no_data", "{usage}");
    assert_eq!(usage["contextUsage"]["usageStatus"], "unknown", "{usage}");
    assert!(usage["contextUsage"]["usedTokens"].is_null(), "{usage}");

    let db = fx.open_db();
    let usage_event_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'agent.usage.updated'",
                [&sid],
                |r| r.get(0),
            )?)
        })
        .expect("count usage.updated events");
    assert_eq!(usage_event_count, 0);

    fx.finish().await;
    let _ = fs::remove_dir_all(&bin_root);
    let _ = fs::remove_dir_all(&ws);
}
