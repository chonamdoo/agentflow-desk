#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::workspace_isolation::planned_room_workspace_dir;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "room-n02-policy-order-token-0123456789";
const POLL_TIMEOUT: Duration = Duration::from_secs(10);
const CREDENTIAL_FORWARDING_MSG: &str =
    "The selected account belongs to a different provider; credentials are not forwarded.";

const FAKE_ROOM_CLI_SCRIPT: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "__LOG__"
if [ "${1:-}" = "exec" ]; then
  printf '%s\n' '{"type":"thread.started","thread_id":"codex-room-th-1"}'
  printf '%s\n' '{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"codex room ok"}}'
  printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
else
  printf '%s\n' '{"type":"assistant","parent_tool_use_id":null,"message":{"id":"msg_1","model":"claude-sonnet-4-6","content":[{"type":"text","text":"ROOM_CONFORMING_OK"}]}}'
  printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"ROOM_CONFORMING_OK","session_id":"claude-room-s-1"}'
fi
exit 0
"#;

struct RoomN02Fx {
    srv: Option<RunningServer>,
    root: PathBuf,
    data_dir: PathBuf,
    invoke_log: PathBuf,
}

impl RoomN02Fx {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-room-n02-order-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock = root.join("lock");
        let home = root.join("home");
        let discovery_bin = root.join("discovery-bin");
        for dir in [&data_dir, &lock, &home, &discovery_bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "room-n02-order".into(),
            instance_id: "room-n02-order".into(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home, discovery_bin, true)
            .await
            .expect("spawn server");
        let invoke_log = root.join("invocations.log");
        let cli = root.join("fake-room-provider.sh");
        write_executable(
            &cli,
            &FAKE_ROOM_CLI_SCRIPT.replace("__LOG__", &invoke_log.display().to_string()),
        );
        srv.set_test_provider_bin(Some(cli));
        Self {
            srv: Some(srv),
            root,
            data_dir,
            invoke_log,
        }
    }

    fn db(&self) -> DeskDb {
        let migrations = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations)).expect("open db")
    }

    fn invocation_lines(&self) -> Vec<String> {
        fs::read_to_string(&self.invoke_log)
            .map(|s| {
                s.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn room_policy_stopped_events(&self, room_id: &str) -> Vec<Value> {
        let rows: Vec<String> = self
            .db()
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT payload FROM events WHERE type = 'room.policy_stopped' ORDER BY seq ASC",
                )?;
                let iter = stmt.query_map([], |row| row.get::<_, String>(0))?;
                let mut out = Vec::new();
                for item in iter {
                    out.push(item?);
                }
                Ok(out)
            })
            .expect("query room.policy_stopped events");
        rows.into_iter()
            .filter_map(|raw| serde_json::from_str::<Value>(&raw).ok())
            .filter(|payload| payload["roomId"].as_str() == Some(room_id))
            .collect()
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.srv.as_ref().expect("running server").port();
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
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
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
        let json: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, json)
    }

    async fn wait_for_room_state(&self, room_id: &str, expected_state: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, room) = self
                .req(Method::GET, &format!("/api/rooms/{room_id}"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{room}");
            if room["state"].as_str() == Some(expected_state) {
                return room;
            }
            assert!(
                Instant::now() < deadline,
                "room {room_id} did not reach state {expected_state}; last={room}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn create_claude_account(&self, account_id: &str) {
        let (st, body) = self
            .req(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": account_id,
                    "providerKind": "claude",
                    "label": format!("Claude {account_id}"),
                    "authMode": "subscription_cli"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
    }

    async fn create_cross_provider_room_bot(&self, bot_id: &str, account_id: &str) {
        let (st, created) = self
            .req(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": format!("Bot {bot_id}"),
                    "role": "reviewer",
                    "agentHarness": "claude",
                    "providerAccountId": account_id
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");

        let (st, patched) = self
            .req(
                Method::PATCH,
                &format!("/api/bots/{bot_id}"),
                Some(json!({ "agentHarness": "codex" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");

        let pref = self
            .db()
            .get_bot_provider_preference(bot_id)
            .expect("pref")
            .expect("pref present");
        assert_eq!(pref.harness.as_deref(), Some("codex"));
        assert_eq!(pref.account_id.as_deref(), Some(account_id));
    }

    async fn create_room(&self, room_id: &str, member_bot_id: &str) {
        let (st, created) = self
            .req(
                Method::POST,
                "/api/rooms",
                Some(json!({
                    "roomId": room_id,
                    "name": format!("Room {room_id}"),
                    "mode": "pipeline",
                    "memberBotIds": [member_bot_id]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }
}

impl Drop for RoomN02Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

#[tokio::test]
async fn room_turn_rejects_cross_provider_account_with_order_2a_before_model_allowlist_and_zero_cli_spawns()
 {
    let fx = RoomN02Fx::start().await;
    fx.create_claude_account("acc-room-n02-model").await;
    fx.create_cross_provider_room_bot("bot-room-n02-model", "acc-room-n02-model")
        .await;
    fx.create_room("room-n02-model", "bot-room-n02-model").await;

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "acc-room-n02-model" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sent) = fx
        .req(
            Method::POST,
            "/api/rooms/room-n02-model/messages",
            Some(json!({ "content": "N02_ROOM_BEFORE_MODEL" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    let settled = fx.wait_for_room_state("room-n02-model", "IDLE").await;
    let msgs = settled["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 2, "{settled}");
    assert_eq!(msgs[1]["status"], "failed", "{settled}");
    let fail_content = msgs[1]["content"].as_str().expect("fail content");
    assert!(
        fail_content.contains(CREDENTIAL_FORWARDING_MSG),
        "expected order 2a deny message, got: {fail_content}"
    );

    let events = fx.room_policy_stopped_events("room-n02-model");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        events[0]["reason"], "credential_forwarding_forbidden",
        "{events:?}"
    );
    assert_eq!(fx.invocation_lines().len(), 0);
    assert!(
        !planned_room_workspace_dir(&fx.data_dir, Some("room-n02-model")).exists(),
        "denied room turn must not create workspace dir"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn room_turn_rejects_cross_provider_account_with_order_2a_before_account_env_resolution_when_allowlisted()
 {
    let fx = RoomN02Fx::start().await;
    fx.create_claude_account("acc-room-n02-env").await;
    fx.create_cross_provider_room_bot("bot-room-n02-env", "acc-room-n02-env")
        .await;
    fx.create_room("room-n02-env", "bot-room-n02-env").await;

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "codex", "model": "default", "account": "acc-room-n02-env" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sent) = fx
        .req(
            Method::POST,
            "/api/rooms/room-n02-env/messages",
            Some(json!({ "content": "N02_ROOM_BEFORE_ACCOUNT_ENV" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    let settled = fx.wait_for_room_state("room-n02-env", "IDLE").await;
    let msgs = settled["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 2, "{settled}");
    assert_eq!(msgs[1]["status"], "failed", "{settled}");
    assert!(
        msgs[1]["content"]
            .as_str()
            .is_some_and(|c| c.contains(CREDENTIAL_FORWARDING_MSG)),
        "{settled}"
    );
    let events = fx.room_policy_stopped_events("room-n02-env");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        events[0]["reason"], "credential_forwarding_forbidden",
        "{events:?}"
    );
    assert_eq!(fx.invocation_lines().len(), 0);
    assert!(
        !planned_room_workspace_dir(&fx.data_dir, Some("room-n02-env")).exists(),
        "denied room turn must not create workspace dir"
    );

    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "UPDATE provider_accounts SET enabled = 0, archived_at = '2026-12-16T00:00:00Z' WHERE id = ?1",
                ["acc-room-n02-env"],
            )?;
            Ok(())
        })
        .expect("archive cross-provider account");

    let (st, sent2) = fx
        .req(
            Method::POST,
            "/api/rooms/room-n02-env/messages",
            Some(json!({ "content": "N02_ROOM_ARCHIVED_CROSS_ACCOUNT" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent2}");

    let settled2 = fx.wait_for_room_state("room-n02-env", "IDLE").await;
    let msgs2 = settled2["messages"].as_array().expect("messages");
    assert_eq!(msgs2.len(), 4, "{settled2}");
    assert_eq!(msgs2[3]["status"], "failed", "{settled2}");
    assert!(
        msgs2[3]["content"]
            .as_str()
            .is_some_and(|c| c.contains(CREDENTIAL_FORWARDING_MSG)),
        "{settled2}"
    );
    let events2 = fx.room_policy_stopped_events("room-n02-env");
    assert_eq!(events2.len(), 2, "{events2:?}");
    assert_eq!(
        events2[1]["reason"], "credential_forwarding_forbidden",
        "{events2:?}"
    );
    assert_eq!(fx.invocation_lines().len(), 0);
    assert!(
        !planned_room_workspace_dir(&fx.data_dir, Some("room-n02-env")).exists(),
        "archived cross-provider account must still fail at order 2a with zero workspace side effects"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn room_deep_drill_entry_rejects_cross_provider_account_with_order_2a_and_settles_to_idle() {
    let fx = RoomN02Fx::start().await;
    fx.create_claude_account("acc-room-n02-dd").await;
    fx.create_cross_provider_room_bot("bot-room-n02-dd", "acc-room-n02-dd")
        .await;
    fx.create_room("room-n02-dd", "bot-room-n02-dd").await;

    let (st, sent) = fx
        .req(
            Method::POST,
            "/api/rooms/room-n02-dd/messages",
            Some(json!({
                "content": "N02_ROOM_DEEP_DRILL_DENY",
                "deepDrill": true
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    let settled = fx.wait_for_room_state("room-n02-dd", "IDLE").await;
    let msgs = settled["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 2, "{settled}");
    assert_eq!(msgs[1]["status"], "failed", "{settled}");
    assert!(
        msgs[1]["content"]
            .as_str()
            .is_some_and(|c| c.contains(CREDENTIAL_FORWARDING_MSG)),
        "{settled}"
    );

    let events = fx.room_policy_stopped_events("room-n02-dd");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        events[0]["reason"], "credential_forwarding_forbidden",
        "{events:?}"
    );
    assert_eq!(fx.invocation_lines().len(), 0);
    assert!(
        !planned_room_workspace_dir(&fx.data_dir, Some("room-n02-dd")).exists(),
        "denied deep-drill entry must not create workspace dir"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn room_turn_runs_conforming_same_provider_account_after_matching_harness() {
    let fx = RoomN02Fx::start().await;
    fx.create_claude_account("acc-room-n02-ok").await;
    fx.create_cross_provider_room_bot("bot-room-n02-ok", "acc-room-n02-ok")
        .await;
    fx.create_room("room-n02-ok", "bot-room-n02-ok").await;

    let (st, sent) = fx
        .req(
            Method::POST,
            "/api/rooms/room-n02-ok/messages",
            Some(json!({ "content": "N02_ROOM_DENIED_FIRST" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    fx.wait_for_room_state("room-n02-ok", "IDLE").await;
    assert_eq!(fx.invocation_lines().len(), 0);

    let (st, patched) = fx
        .req(
            Method::PATCH,
            "/api/bots/bot-room-n02-ok",
            Some(json!({ "agentHarness": "claude" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, sent_ok) = fx
        .req(
            Method::POST,
            "/api/rooms/room-n02-ok/messages",
            Some(json!({ "content": "N02_ROOM_CONFORMING_SECOND" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent_ok}");

    let completed = fx.wait_for_room_state("room-n02-ok", "COMPLETED").await;
    let msgs = completed["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 4, "{completed}");
    assert!(
        msgs[3]["content"]
            .as_str()
            .is_some_and(|c| c.contains("ROOM_CONFORMING_OK")),
        "{completed}"
    );
    assert_eq!(fx.invocation_lines().len(), 1);

    fx.shutdown().await;
}
