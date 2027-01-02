#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "policy-autonomy-e2e-token-0123456789";
const POLL_TIMEOUT: Duration = Duration::from_secs(10);

const FAKE_PROVIDER_SCRIPT: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
MCP_JSON=""
PREV=""
for arg in "$@"; do
  if [ "$PREV" = "--mcp-config" ] && [ -f "$arg" ]; then
    MCP_JSON=$(tr '\n' ' ' < "$arg")
  fi
  PREV="$arg"
done
ARGS_FLAT=$(printf '%s' "$*" | tr '\n' ' ')
printf 'ARGS=%s | MCP=%s\n' "$ARGS_FLAT" "$MCP_JSON" >> "__LOG__"
if [ "${1:-}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"acp-pr7-1","modes":{"availableModes":[{"id":"code","name":"Code"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"mode","type":"select","options":[{"value":"code"},{"value":"plan"}]}]}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-pr7-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"agy-ok"}}}}\n'
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
for arg in "$@"; do
  if [ "$arg" = "exec" ]; then
    printf '{"type":"thread.started","thread_id":"codex-autonomy-thread"}\n'
    printf '{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}\n'
    printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\n'
    exit 0
  fi
done
printf '{"type":"system","subtype":"init","session_id":"claude-autonomy-sid"}\n'
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}\n'
printf '{"type":"result","subtype":"success","session_id":"claude-autonomy-sid","result":"ok"}\n'
"#;

const FAKE_STDIO_MCP_SCRIPT: &str = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"ext-mcp","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"probe_tool","description":"Probe","inputSchema":{"type":"object","properties":{"q":{"type":"string"}}}}]}}\n'
      exit 0 ;;
  esac
done
"#;

struct AutonomyPolicyFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    repo: PathBuf,
    invoke_log: PathBuf,
}

impl AutonomyPolicyFx {
    async fn start() -> Self {
        let root =
            std::env::temp_dir().join(format!("af-policy-autonomy-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let repo = root.join("repo");
        let home = root.join("home");
        let discovery_bin = root.join("discovery-bin");
        for dir in [&data, &lock, &repo, &home, &discovery_bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        fs::write(repo.join("README.md"), "# PR7 Autonomy Policy E2E\n").expect("write readme");

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "policy-autonomy-e2e".into(),
            instance_id: "policy-autonomy-e2e".into(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv =
            spawn_server_with_isolated_discovery(cfg, home.clone(), discovery_bin.clone(), true)
                .await
                .expect("spawn server");
        let invoke_log = root.join("invocations.log");
        let cli = root.join("fake-provider.sh");
        write_executable(
            &cli,
            &FAKE_PROVIDER_SCRIPT.replace("__LOG__", &invoke_log.display().to_string()),
        );
        srv.set_test_provider_bin(Some(cli));

        Self {
            srv: Some(srv),
            root,
            repo,
            invoke_log,
        }
    }

    fn db(&self) -> DeskDb {
        let migrations = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.root.join("data/agentflow.db"), Some(&migrations)).expect("open db")
    }

    fn invocation_lines(&self) -> Vec<String> {
        fs::read(&self.invoke_log)
            .map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_token(method, path, body, TOKEN).await
    }

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        bearer: &str,
    ) -> (StatusCode, Value) {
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
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if !bearer.is_empty() {
            builder = builder.header("authorization", format!("Bearer {bearer}"));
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
        let json: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, json)
    }

    async fn pair_mobile_standard(&self) -> String {
        let (st, issued) = self
            .req(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{issued}");
        let (st, exchanged) = self
            .req_with_token(
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": issued["code"],
                    "env": issued["environmentId"],
                    "deviceId": "pr7-mobile-device",
                    "deviceName": "PR7 Mobile",
                    "platform": "ios"
                })),
                "",
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("mobile sessionToken")
            .to_string()
    }

    async fn wait_session_turns(&self, sid: &str, expected_turns: usize) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            if st == StatusCode::OK
                && let Some(turns) = body.get("turns").and_then(Value::as_array)
                && turns.len() >= expected_turns
                && let Some(last) = turns.last()
                && matches!(
                    last["status"].as_str(),
                    Some("completed" | "failed" | "interrupted")
                )
            {
                return body;
            }
            assert!(Instant::now() < deadline, "session {sid} did not settle");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn wait_bot_message(&self, bot_id: &str, message_id: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                .await;
            if st == StatusCode::OK
                && let Some(msgs) = body.get("messages").and_then(Value::as_array)
                && let Some(msg) = msgs
                    .iter()
                    .find(|m| m["messageId"].as_str() == Some(message_id))
                && msg["isFinal"] == json!(true)
            {
                return msg.clone();
            }
            assert!(
                Instant::now() < deadline,
                "bot {bot_id} message {message_id} did not settle"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn wait_room_idle(&self, room_id: &str, min_messages: usize) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/rooms/{room_id}"), None)
                .await;
            if st == StatusCode::OK
                && matches!(body["state"].as_str(), Some("COMPLETED" | "IDLE"))
                && body["messages"]
                    .as_array()
                    .is_some_and(|m| m.len() >= min_messages)
            {
                return body;
            }
            assert!(
                Instant::now() < deadline,
                "room {room_id} did not settle to IDLE with {min_messages} messages"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }
}

impl Drop for AutonomyPolicyFx {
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
async fn approved_autonomy_mobile_standard_and_legacy_rows_enforce_p2_p6() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "PR7 Project",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, deny_proj_auto) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/projects/{project_id}"),
            Some(json!({ "autonomy": "full" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{deny_proj_auto}");
    assert_eq!(deny_proj_auto["error"]["code"], "owner_required");

    let (st, deny_settings_auto) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "autonomy": { "ownerCap": "full", "unattendedCap": "full" }
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{deny_settings_auto}");
    assert_eq!(deny_settings_auto["error"]["code"], "owner_required");

    let (st, deny_blackbox_cfg) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "blackboxModels": [] } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{deny_blackbox_cfg}");
    assert_eq!(deny_blackbox_cfg["error"]["code"], "owner_required");

    let (st, owner_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Owner Full Auto",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "PR7_OWNER_AUTO_FULL_PROMPT",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_auto}");
    let owner_auto_id = owner_auto["id"]
        .as_str()
        .expect("owner auto id")
        .to_string();
    let (st, owner_auto_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{owner_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_auto_run}");
    let owner_auto_sid = owner_auto_run["sessionId"]
        .as_str()
        .expect("owner auto sid");
    let owner_auto_detail = fx.wait_session_turns(owner_auto_sid, 1).await;
    assert_eq!(
        owner_auto_detail["session"]["autonomy"], "full",
        "{owner_auto_detail}"
    );
    let owner_auto_line = fx.invocation_lines().pop().expect("owner auto invocation");
    assert!(
        owner_auto_line.contains("--dangerously-skip-permissions"),
        "D1: owner-approved full automation must run with full bypass on defaults: {owner_auto_line}"
    );
    assert!(
        !owner_auto_line.contains("--permission-mode dontAsk"),
        "D1: owner-approved full automation must not append dontAsk: {owner_auto_line}"
    );

    let (st, agy_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Owner Agy Default Auto",
                "enabled": true,
                "action": {
                    "prompt": "PR7_AGY_DEFAULT_AUTO",
                    "provider": "agy",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_auto}");
    let agy_auto_id = agy_auto["id"].as_str().expect("agy auto id");
    let (st, preview) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider":"agy", "surface":"automation", "automationId":agy_auto_id
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{preview}");
    assert_eq!(preview["allowed"], true, "{preview}");
    let (st, agy_auto_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{agy_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_auto_run}");
    let agy_auto_sid = agy_auto_run["sessionId"].as_str().expect("agy auto sid");
    let agy_auto_detail = fx.wait_session_turns(agy_auto_sid, 1).await;
    assert_eq!(
        agy_auto_detail["session"]["autonomy"],
        preview["effectiveAutonomy"]
    );
    assert_eq!(
        agy_auto_detail["turns"][0]["status"], "completed",
        "D1: agy automation must not fail with capability_unavailable on default settings: {agy_auto_detail}"
    );

    let (st, mobile_auto) = fx
        .req_with_token(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Mobile Full Auto",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "PR7_MOBILE_AUTO_PROMPT",
                    "provider": "claude",
                },
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mobile_auto}");
    let mobile_auto_id = mobile_auto["id"].as_str().expect("auto id").to_string();

    let (st, mobile_run) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/automations/{mobile_auto_id}/run"),
            Some(json!({})),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_run}");
    let mobile_auto_sid = mobile_run["sessionId"].as_str().expect("sessionId");
    let mobile_auto_detail = fx.wait_session_turns(mobile_auto_sid, 1).await;
    assert_eq!(
        mobile_auto_detail["session"]["autonomy"], "supervised",
        "{mobile_auto_detail}"
    );
    let stored_approved: Option<String> = fx
        .db()
        .get_automation(&mobile_auto_id)
        .expect("stored automation")
        .approved_autonomy;
    assert_eq!(stored_approved.as_deref(), Some("full"));

    let auto_line = fx.invocation_lines().pop().expect("auto invocation");
    assert!(
        auto_line.contains("--permission-mode dontAsk")
            || auto_line.contains("--permission-mode=dontAsk"),
        "unattended mobile automation must reject prompts: {auto_line}"
    );
    assert!(
        !auto_line.contains("--dangerously-skip-permissions"),
        "m1: mobile automation must not bypass even with unattendedCap=full: {auto_line}"
    );
    assert!(
        !auto_line.contains("--tools  ") && !auto_line.contains("--tools ''"),
        "D1: unattended supervised automation must preserve read tools instead of NoTools: {auto_line}"
    );

    let (st, mobile_created_sess) = fx
        .req_with_token(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_M1_MOBILE_CREATED",
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mobile_created_sess}");
    let mobile_created_sid = mobile_created_sess["session"]["id"]
        .as_str()
        .expect("mobile created sid")
        .to_string();
    assert_eq!(mobile_created_sess["session"]["autonomy"], "full");
    fx.wait_session_turns(&mobile_created_sid, 1).await;
    let mobile_created_line = fx.invocation_lines().pop().expect("mobile created line");
    assert!(
        !mobile_created_line.contains("--dangerously-skip-permissions"),
        "mobile-created full session must not bypass before owner approval: {mobile_created_line}"
    );

    let (st, owner_upgrade_patch) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{mobile_created_sid}"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_upgrade_patch}");
    assert_eq!(owner_upgrade_patch["autonomy"], "full");
    let (st, owner_after_patch) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{mobile_created_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_M1_OWNER_UPGRADED" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_after_patch}");
    fx.wait_session_turns(&mobile_created_sid, 2).await;
    let upgraded_line = fx.invocation_lines().pop().expect("upgraded line");
    assert!(
        upgraded_line.contains("--dangerously-skip-permissions"),
        "M1: owner PATCH to full must refresh elevationGrant so UI == CLI: {upgraded_line}"
    );

    let (st, owner_session) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_OWNER_FULL_TURN",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_session}");
    let owner_sid = owner_session["session"]["id"]
        .as_str()
        .expect("owner sid")
        .to_string();
    fx.wait_session_turns(&owner_sid, 1).await;
    let owner_line = fx.invocation_lines().pop().expect("owner invocation");
    assert!(
        owner_line.contains("--dangerously-skip-permissions"),
        "owner full baseline should retain bypass: {owner_line}"
    );

    let (st, mobile_msg) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/sessions/{owner_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_MOBILE_FOLLOWUP" } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_msg}");
    fx.wait_session_turns(&owner_sid, 2).await;
    let followup_line = fx.invocation_lines().pop().expect("followup invocation");
    assert!(
        !followup_line.contains("--dangerously-skip-permissions"),
        "mobile:standard followup on owner full session must not bypass: {followup_line}"
    );

    let (st, mobile_patch) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/sessions/{owner_sid}"),
            Some(json!({ "autonomy": "full" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_patch}");
    assert_eq!(mobile_patch["autonomy"], "full", "{mobile_patch}");
    let (st, post_mobile_patch_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{owner_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_POST_MOBILE_PATCH" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{post_mobile_patch_msg}");
    fx.wait_session_turns(&owner_sid, 3).await;
    let post_mobile_patch_line = fx.invocation_lines().pop().expect("post mobile patch");
    assert!(
        !post_mobile_patch_line.contains("--dangerously-skip-permissions"),
        "M1: non-owner PATCH must not keep/grant owner elevation: {post_mobile_patch_line}"
    );

    let (st, legacy_session) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{legacy_session}");
    let legacy_sid = legacy_session["session"]["id"]
        .as_str()
        .expect("legacy sid")
        .to_string();
    let (st, legacy_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Legacy Main Auto",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "PR7_LEGACY_MAIN_BASE",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{legacy_auto}");
    let legacy_auto_id = legacy_auto["id"]
        .as_str()
        .expect("legacy auto id")
        .to_string();
    let legacy_run_id = format!("legacy-run-{}", uuid::Uuid::new_v4());
    let legacy_actor_key = format!("automation_autonomy_actor:{legacy_auto_id}");
    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                af_desk_db::rusqlite::params![&legacy_actor_key],
            )?;
            tx.execute(
                "UPDATE automations SET created_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                af_desk_db::rusqlite::params![&legacy_auto_id],
            )?;
            tx.execute(
                "INSERT INTO automation_runs (id, automation_id, status, triggered_by, started_by, purpose, work_key, scope, session_id, started_at)
                 VALUES (?1, ?2, 'running', 'manual', '{\"kind\":\"user\"}', 'Legacy Auto', 'auto:legacy', '{}', ?3, '2026-01-01T00:00:00Z')",
                af_desk_db::rusqlite::params![&legacy_run_id, &legacy_auto_id, &legacy_sid],
            )?;
            tx.execute(
                "UPDATE sessions SET autonomy = 'full', started_by = ?1, start_meta = ?2 WHERE id = ?3",
                af_desk_db::rusqlite::params![
                    r#"{"kind":"user"}"#,
                    r#"{"autonomyExplicit":true}"#,
                    &legacy_sid
                ],
            )?;
            Ok(())
        })
        .expect("seed legacy origin/main automation row");

    let legacy_rec = fx.db().get_session(&legacy_sid).expect("legacy session");
    let default_settings = af_desk_db::read_settings_json(&fx.root.join("data"));
    assert!(
        af_desk_server::policy_shadow::is_unattended_session_on_db(&fx.db(), &legacy_rec),
        "E3(b): automation session linked via automation_runs.session_id must be detected as unattended even with startedBy.kind=user"
    );
    let (legacy_default_auto, _) = af_desk_server::policy_shadow::evaluate_session_autonomy_on_db(
        &fx.db(),
        &default_settings,
        &legacy_rec,
        None,
        None,
    );
    assert_eq!(
        legacy_default_auto,
        af_protocol::policy::AutonomyLevel::Full,
        "D1/F2: pre-PR7 legacy automation row without actor flag stays full on default unattendedCap=full"
    );

    let (st, cap_down) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "autonomy": { "unattendedCap": "supervised" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cap_down}");
    let capped_settings = af_desk_db::read_settings_json(&fx.root.join("data"));
    let (legacy_capped_auto, legacy_capped_ask) =
        af_desk_server::policy_shadow::evaluate_session_autonomy_on_db(
            &fx.db(),
            &capped_settings,
            &legacy_rec,
            None,
            None,
        );
    assert_eq!(
        legacy_capped_auto,
        af_protocol::policy::AutonomyLevel::Supervised,
        "D1/E3(b): unattended evaluation on legacy automation session must clamp to unattendedCap=supervised"
    );
    assert_eq!(
        legacy_capped_ask,
        af_protocol::policy::ApprovalAskPolicy::Reject,
        "D1/E3(b): unattended evaluation on legacy automation session must reject asks"
    );

    let (st, owner_followup_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{legacy_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_E3A_OWNER_FOLLOWUP_ATTENDED" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_followup_msg}");
    fx.wait_session_turns(&legacy_sid, 1).await;
    let owner_followup_line = fx
        .invocation_lines()
        .pop()
        .expect("owner followup on automation session");
    assert!(
        owner_followup_line.contains("--dangerously-skip-permissions"),
        "E3(a): owner direct follow-up turn on automation session is attended and not capped by unattendedCap: {owner_followup_line}"
    );
    assert!(
        !owner_followup_line.contains("--permission-mode dontAsk")
            && !owner_followup_line.contains("--permission-mode=dontAsk"),
        "E3(a): owner direct follow-up turn must not force dontAsk: {owner_followup_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn blackbox_nodes_owner_unattended_and_parent_caps_enforce_p2_p9() {
    let fx = AutonomyPolicyFx::start().await;

    let (st, bb_claude) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "startMeta": { "blackbox": true },
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_BLACKBOX_CLAUDE",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bb_claude}");
    let bb_claude_sid = bb_claude["session"]["id"].as_str().expect("bb claude sid");
    let bb_claude_detail = fx.wait_session_turns(bb_claude_sid, 1).await;
    assert_eq!(bb_claude_detail["session"]["autonomy"], "full");
    let bb_claude_line = fx.invocation_lines().pop().expect("bb claude invocation");
    assert!(
        !bb_claude_line.contains("--dangerously-skip-permissions"),
        "blackbox claude must not receive bypass flag: {bb_claude_line}"
    );
    assert!(
        bb_claude_line.contains("--permission-mode acceptEdits")
            && bb_claude_line.contains("--permission-prompt-tool stdio"),
        "blackbox claude must clamp to interactive auto-edit (acceptEdits + stdio): {bb_claude_line}"
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "defaultModels": { "codex": "gpt-5.4" },
                    "blackboxModels": ["codex:gpt-5.4"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    for (model_req, prompt_tag) in [
        ("gpt-5.4", "PR7_BLACKBOX_CODEX_EXPLICIT"),
        ("default", "PR7_BLACKBOX_CODEX_DEFAULT"),
        ("auto", "PR7_BLACKBOX_CODEX_AUTO_ALIAS"),
    ] {
        let (st, bb_codex) = fx
            .req(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": "codex",
                    "model": model_req,
                    "autonomy": "full",
                    "cwd": fx.repo.display().to_string(),
                    "text": prompt_tag,
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{bb_codex}");
        let bb_codex_sid = bb_codex["session"]["id"].as_str().expect("bb codex sid");
        fx.wait_session_turns(bb_codex_sid, 1).await;
        let bb_codex_line = fx.invocation_lines().pop().expect("bb codex invocation");
        assert!(
            !bb_codex_line.contains("--dangerously-bypass-approvals-and-sandbox"),
            "B3/P9: blackbox codex ({model_req}) must not receive bypass flag: {bb_codex_line}"
        );
        assert!(
            bb_codex_line.contains("sandbox_mode=\"workspace-write\""),
            "B3/P9: blackbox codex ({model_req}) must clamp to workspace-write: {bb_codex_line}"
        );
    }

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "autonomy": {
                    "ownerCap": "supervised",
                    "unattendedCap": "read_only"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, capped_owner) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_OWNER_CAP_CLAMP",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{capped_owner}");
    let capped_sid = capped_owner["session"]["id"].as_str().expect("capped sid");
    let capped_detail = fx.wait_session_turns(capped_sid, 1).await;
    assert_eq!(capped_detail["session"]["autonomy"], "full");
    let capped_line = fx.invocation_lines().pop().expect("capped invocation");
    assert!(!capped_line.contains("--dangerously-skip-permissions"));

    let (st, ro_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Unattended Cap RO Auto",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "PR7_UNATTENDED_CAP_RO",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_auto}");
    let ro_auto_id = ro_auto["id"].as_str().expect("ro auto id");
    let (st, ro_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{ro_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_run}");
    let ro_sid = ro_run["sessionId"].as_str().expect("ro sid");
    let ro_detail = fx.wait_session_turns(ro_sid, 1).await;
    assert_eq!(ro_detail["session"]["autonomy"], "read_only");
    assert_eq!(
        ro_detail["session"]["startedBy"],
        json!({ "kind": "user" }),
        "E3(b): new automation session must preserve main startedBy={{kind:user}}"
    );
    let ro_line = fx.invocation_lines().pop().expect("ro invocation");
    assert!(!ro_line.contains("--dangerously-skip-permissions"));

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "autonomy": { "ownerCap": "full" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let mobile_token = fx.pair_mobile_standard().await;
    let init_fork_git = |dir: &Path| {
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.email", "test@localhost"],
            vec!["config", "user.name", "Test"],
            vec!["commit", "--allow-empty", "-m", "init"],
        ] {
            let out = af_desk_server::git_env::git_std_command()
                .current_dir(dir)
                .args(args)
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    };
    init_fork_git(&fx.repo);
    let (st, sup_proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Sup Fork Repo",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sup_proj}");
    let sup_project_id = sup_proj["project"]["id"]
        .as_str()
        .or_else(|| sup_proj["id"].as_str())
        .expect("sup project id");
    let (st, sup_parent) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": sup_project_id,
                "role": "agent",
                "provider": "claude",
                "autonomy": "supervised",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sup_parent}");
    let sup_parent_sid = sup_parent["session"]["id"]
        .as_str()
        .expect("sup parent sid");

    let (st, owner_forked) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sup_parent_sid}/fork"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_forked}");
    let owner_fork_sid = owner_forked["session"]["id"]
        .as_str()
        .expect("owner fork sid");
    let (st, owner_fork_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{owner_fork_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_E3C_OWNER_FORK_FULL" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_fork_msg}");
    fx.wait_session_turns(owner_fork_sid, 1).await;
    let owner_fork_line = fx.invocation_lines().pop().expect("owner fork invocation");
    assert!(
        owner_fork_line.contains("--dangerously-skip-permissions"),
        "E3(c): owner fork requesting full is owner-approved and not capped by source session: {owner_fork_line}"
    );

    let (st, mobile_forked) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/sessions/{sup_parent_sid}/fork"),
            Some(json!({ "autonomy": "full" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mobile_forked}");
    let mobile_fork_sid = mobile_forked["session"]["id"]
        .as_str()
        .expect("mobile fork sid");
    let (st, mobile_fork_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{mobile_fork_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_E3C_MOBILE_FORK_CAPPED" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_fork_msg}");
    fx.wait_session_turns(mobile_fork_sid, 1).await;
    let mobile_fork_line = fx.invocation_lines().pop().expect("mobile fork invocation");
    assert!(
        !mobile_fork_line.contains("--dangerously-skip-permissions"),
        "E3(c): non-owner fork of supervised source must stay capped without bypass: {mobile_fork_line}"
    );

    let (st, child_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "parentSessionId": sup_parent_sid,
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_REAL_PARENT_CAP_CHILD",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{child_sess}");
    fx.wait_session_turns(child_sess["session"]["id"].as_str().expect("child sid"), 1)
        .await;
    let child_line = fx.invocation_lines().pop().expect("child invocation");
    assert!(
        !child_line.contains("--dangerously-skip-permissions"),
        "real parentSessionId child of supervised parent must remain capped: {child_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn external_mcp_follows_p6_policy_across_unattended_auto_full_and_supervised() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;
    let mcp_script = fx.root.join("fake-ext-mcp.sh");
    write_executable(&mcp_script, FAKE_STDIO_MCP_SCRIPT);

    for (install_id, risk_tier) in [
        ("ext-pr7-ro", "read_only"),
        ("ext-pr7-mut", "mutating_requires_approval"),
    ] {
        let (st, installed) = fx
            .req(
                Method::POST,
                "/api/mcp-marketplace/install",
                Some(json!({
                    "installId": install_id,
                    "catalogId": "custom",
                    "name": install_id,
                    "publisher": "test",
                    "trustTier": "community_pinned",
                    "category": "dev_code",
                    "transport": "stdio",
                    "riskTier": risk_tier,
                    "pinnedVersion": "1.0.0",
                    "enabled": true,
                    "confirmedByOwner": true,
                    "specWithoutSecrets": {
                        "type": "stdio",
                        "command": mcp_script.display().to_string(),
                        "args": []
                    },
                    "secrets": {},
                    "targetProviders": ["claude"],
                    "targetBotIds": []
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{installed}");
        let (st, tested) = fx
            .req(
                Method::POST,
                &format!("/api/mcp-marketplace/installs/{install_id}/test"),
                Some(json!({})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{tested}");
        assert_eq!(tested["result"]["ok"], json!(true), "{tested}");
    }

    let (st, auto_created) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "MCP Unattended Check",
                "enabled": true,
                "action": {
                    "prompt": "PR7_MCP_UNATTENDED",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_created}");
    let auto_id = auto_created["id"].as_str().expect("auto id");
    let (st, auto_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{auto_run}");
    fx.wait_session_turns(auto_run["sessionId"].as_str().expect("sid"), 1)
        .await;
    let unattended_line = fx.invocation_lines().pop().expect("unattended line");
    assert!(
        !unattended_line.contains("ext-pr7-ro") && !unattended_line.contains("ext-pr7-mut"),
        "D2: unattended supervised turn must not attach external MCP servers: {unattended_line}"
    );

    let (st, full_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_MCP_FULL",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{full_sess}");
    let full_sid = full_sess["session"]["id"]
        .as_str()
        .expect("sid")
        .to_string();
    fx.wait_session_turns(&full_sid, 1).await;
    let full_line = fx.invocation_lines().pop().expect("full line");
    assert!(
        full_line.contains("ext-pr7-ro") && full_line.contains("ext-pr7-mut"),
        "D2: owner-approved full session must attach both read_only and mutating external MCP: {full_line}"
    );

    let (st, mobile_on_full) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/sessions/{full_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_MCP_MOBILE_NARROWED" } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_on_full}");
    fx.wait_session_turns(&full_sid, 2).await;
    let mobile_narrowed_line = fx.invocation_lines().pop().expect("mobile narrowed line");
    assert!(
        mobile_narrowed_line.contains("ext-pr7-ro"),
        "D2: read_only external MCP should attach in mobile-narrowed supervised session: {mobile_narrowed_line}"
    );
    assert!(
        !mobile_narrowed_line.contains("ext-pr7-mut"),
        "D2: mutating external MCP must be blocked when narrowed to supervised: {mobile_narrowed_line}"
    );

    let (st, auto_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "auto",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_MCP_AUTO",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_sess}");
    fx.wait_session_turns(auto_sess["session"]["id"].as_str().expect("sid"), 1)
        .await;
    let auto_line = fx.invocation_lines().pop().expect("auto line");
    assert!(
        auto_line.contains("ext-pr7-ro") && auto_line.contains("ext-pr7-mut"),
        "D2: owner-approved auto session must attach both read_only and mutating external MCP: {auto_line}"
    );

    let (st, sup_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "supervised",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_MCP_SUPERVISED",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sup_sess}");
    fx.wait_session_turns(sup_sess["session"]["id"].as_str().expect("sid"), 1)
        .await;
    let sup_line = fx.invocation_lines().pop().expect("supervised line");
    assert!(
        sup_line.contains("ext-pr7-ro") && sup_line.contains("ext-pr7-mut"),
        "E2: owner-selected interactive supervised session must attach both read_only and mutating external MCP (prompting per call): {sup_line}"
    );

    let (st, bot_created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-d2-mcp",
                "slug": "bot-d2-mcp",
                "displayName": "D2 MCP Bot",
                "role": "developer",
                "agentHarness": "claude",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");

    let (st, owner_bot_msg) = fx
        .req(
            Method::POST,
            "/api/bots/bot-d2-mcp/messages",
            Some(json!({ "content": "D2_BOT_OWNER_TURN" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_bot_msg}");
    let owner_bot_mid = owner_bot_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("owner bot mid");
    fx.wait_bot_message("bot-d2-mcp", owner_bot_mid).await;
    let owner_bot_line = fx.invocation_lines().pop().expect("owner bot line");
    assert!(
        owner_bot_line.contains("ext-pr7-ro") && owner_bot_line.contains("ext-pr7-mut"),
        "D2: owner BotWorkspaceWrite turn must attach mutating external MCP: {owner_bot_line}"
    );

    let (st, mobile_bot_msg) = fx
        .req_with_token(
            Method::POST,
            "/api/bots/bot-d2-mcp/messages",
            Some(json!({ "content": "D2_BOT_MOBILE_TURN" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mobile_bot_msg}");
    let mobile_bot_mid = mobile_bot_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mobile bot mid");
    fx.wait_bot_message("bot-d2-mcp", mobile_bot_mid).await;
    let mobile_bot_line = fx.invocation_lines().pop().expect("mobile bot line");
    assert!(
        !mobile_bot_line.contains("ext-pr7-mut"),
        "D2/Bot: mobile-narrowed bot turn must block mutating external MCP: {mobile_bot_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn b1_mobile_followup_usage_limit_auto_retry_preserves_narrowed_grant() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let near_reset = (chrono::Utc::now() + chrono::TimeDelta::seconds(2)).to_rfc3339();
    let limit_marker = fx.root.join("b1-limit-fired");
    let b1_cli = fx.root.join("fake-b1-provider.sh");
    let b1_script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
ARGS_FLAT=$(printf '%s' "$*" | tr '\n' ' ')
printf 'ARGS=%s\n' "$ARGS_FLAT" >> '{log}'
USER_FRAME=''
case "$*" in
  *'--input-format stream-json'*) IFS= read -r USER_FRAME ;;
esac
case "$* $USER_FRAME" in
  *B1_MOBILE_LIMIT_TRIGGER*)
    if [ ! -f '{marker}' ]; then
      touch '{marker}'
      echo 'HTTP 429 Too Many Requests · resets {reset}' >&2
      exit 1
    fi
    ;;
esac
printf '{{"type":"system","subtype":"init","session_id":"claude-b1-sid"}}\n'
printf '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"ok"}}]}}}}\n'
printf '{{"type":"result","subtype":"success","session_id":"claude-b1-sid","result":"ok"}}\n'
"#,
        log = fx.invoke_log.display(),
        marker = limit_marker.display(),
        reset = near_reset,
    );
    write_executable(&b1_cli, &b1_script);
    let srv = fx.srv.as_ref().expect("srv");
    srv.set_test_provider_bin(Some(b1_cli));
    srv.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(25)]));

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "sessions": { "autoRetry": true, "limitResumeMode": "auto_resume" },
                "providers": { "autoSwitchOnLimit": false }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, owner_session) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
                "text": "B1_OWNER_BASELINE_FULL",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_session}");
    let sid = owner_session["session"]["id"]
        .as_str()
        .expect("sid")
        .to_string();
    fx.wait_session_turns(&sid, 1).await;
    let first_line = fx.invocation_lines().pop().expect("first invocation");
    assert!(
        first_line.contains("--dangerously-skip-permissions"),
        "owner baseline must run with bypass: {first_line}"
    );

    let (st, mobile_msg) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "B1_MOBILE_LIMIT_TRIGGER" } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_msg}");

    let detail = fx.wait_session_turns(&sid, 3).await;
    assert_eq!(detail["turns"][1]["status"], "failed", "{detail}");
    assert_eq!(
        detail["turns"][1]["error"]["code"], "usage_limit_reached",
        "{detail}"
    );
    assert_eq!(detail["turns"][2]["status"], "completed", "{detail}");

    let lines = fx.invocation_lines();
    assert!(lines.len() >= 3, "expected 3 invocations, got {lines:?}");
    let retry_line = lines.last().expect("retry line");
    assert!(
        !retry_line.contains("--dangerously-skip-permissions"),
        "E1: usage_limit auto-retry of mobile turn must NOT escalate to full bypass: {retry_line}"
    );
    assert!(
        !retry_line.contains("--permission-mode dontAsk")
            && !retry_line.contains("--permission-mode=dontAsk"),
        "E1: usage_limit auto-retry preserves original attended flag (not forced dontAsk): {retry_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn b2_mobile_bot_write_mode_and_room_turns_stay_read_only_without_bypass() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    for (bot_id, harness) in [("bot-b2-claude", "claude"), ("bot-b2-codex", "codex")] {
        let (st, created) = fx
            .req(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": bot_id,
                    "role": "developer",
                    "agentHarness": harness,
                    "writeMode": "read_only",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");

        let (st, patched) = fx
            .req_with_token(
                Method::PATCH,
                &format!("/api/bots/{bot_id}"),
                Some(json!({ "writeMode": "workspace_write" })),
                &mobile_token,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");

        let (st, mobile_sent) = fx
            .req_with_token(
                Method::POST,
                &format!("/api/bots/{bot_id}/messages"),
                Some(json!({ "content": format!("B2_MOBILE_{harness}") })),
                &mobile_token,
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{mobile_sent}");
        let mid = mobile_sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid");
        fx.wait_bot_message(bot_id, mid).await;
        let line = fx.invocation_lines().pop().expect("bot mobile line");
        if harness == "claude" {
            assert!(
                !line.contains("--permission-mode dontAsk") && !line.contains("Edit,Write"),
                "B2: mobile-patched claude bot must stay read-only without dontAsk: {line}"
            );
        } else {
            assert!(
                line.contains("sandbox_mode=\"read-only\"")
                    && !line.contains("sandbox_mode=\"workspace-write\"")
                    && !line.contains("--dangerously-bypass-approvals-and-sandbox"),
                "B2: mobile-patched codex bot must run in read-only sandbox without workspace-write or bypass: {line}"
            );
        }

        let (st, owner_after_mobile_patch) = fx
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/messages"),
                Some(json!({ "content": format!("B2_OWNER_ON_MOBILE_PATCHED_{harness}") })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{owner_after_mobile_patch}");
        let owner_mid = owner_after_mobile_patch["assistantMessage"]["messageId"]
            .as_str()
            .expect("owner mid");
        fx.wait_bot_message(bot_id, owner_mid).await;
        let owner_line = fx.invocation_lines().pop().expect("bot owner line");
        if harness == "claude" {
            assert!(
                !owner_line.contains("--permission-mode dontAsk")
                    && !owner_line.contains("Edit,Write"),
                "B2: owner turn on mobile-patched claude bot must still stay read-only without dontAsk: {owner_line}"
            );
        } else {
            assert!(
                owner_line.contains("sandbox_mode=\"read-only\"")
                    && !owner_line.contains("sandbox_mode=\"workspace-write\"")
                    && !owner_line.contains("--dangerously-bypass-approvals-and-sandbox"),
                "B2: owner turn on mobile-patched codex bot must still stay read-only: {owner_line}"
            );
        }
    }

    let (st, owner_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-b2-room-codex",
                "slug": "bot-b2-room-codex",
                "displayName": "Room Codex Bot",
                "role": "developer",
                "agentHarness": "codex",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_bot}");

    let (st, room) = fx
        .req(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-b2-policy",
                "name": "B2 Room",
                "mode": "pipeline",
                "members": ["bot-b2-room-codex"],
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    let (st, room_owner_msg) = fx
        .req(
            Method::POST,
            "/api/rooms/room-b2-policy/messages",
            Some(json!({ "content": "@bot-b2-room-codex B2_ROOM_OWNER" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{room_owner_msg}");
    fx.wait_room_idle("room-b2-policy", 2).await;
    let room_owner_line = fx.invocation_lines().pop().expect("room owner line");
    assert!(
        room_owner_line.contains("sandbox_mode=\"workspace-write\""),
        "B2 baseline: owner room message targeting owner workspace_write bot must retain workspace-write: {room_owner_line}"
    );

    let (st, room_mobile_msg) = fx
        .req_with_token(
            Method::POST,
            "/api/rooms/room-b2-policy/messages",
            Some(json!({ "content": "@bot-b2-room-codex B2_ROOM_MOBILE" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{room_mobile_msg}");
    fx.wait_room_idle("room-b2-policy", 4).await;
    let room_mobile_line = fx.invocation_lines().pop().expect("room mobile line");
    assert!(
        room_mobile_line.contains("sandbox_mode=\"read-only\"")
            && !room_mobile_line.contains("sandbox_mode=\"workspace-write\"")
            && !room_mobile_line.contains("--dangerously-bypass-approvals-and-sandbox"),
        "B2: mobile room message targeting owner workspace_write bot must be clamped to read-only: {room_mobile_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn m4_queued_turn_provenance_persists_in_db_and_narrows_when_missing() {
    let fx = AutonomyPolicyFx::start().await;
    let db = fx.db();
    let prov = af_desk_server::policy_shadow::TurnProvenance::for_actor("mobile:standard");
    af_desk_server::policy_shadow::park_queued_turn_provenance_db(
        &db, "s-orphan", "t-orphan", prov,
    )
    .expect("park orphan provenance");
    let (persist_sess, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create persist session");
    let persist_turn = db
        .append_session_turn_message(
            &persist_sess.id,
            "messages",
            &json!({ "input": { "text": "M4_PERSIST_LIVE_TURN" } }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("append live turn");
    let persist_tid = persist_turn["turnId"]
        .as_str()
        .expect("persist tid")
        .to_string();
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'queued' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&persist_sess.id, &persist_tid],
        )?;
        Ok(())
    })
    .expect("mark turn queued");
    af_desk_server::policy_shadow::park_queued_turn_provenance_db(
        &db,
        &persist_sess.id,
        &persist_tid,
        prov,
    )
    .expect("park live queued turn provenance");
    let reopened = fx.db();
    assert_eq!(
        af_desk_server::policy_shadow::take_queued_turn_provenance_db(
            &reopened, "s-orphan", "t-orphan"
        ),
        None,
        "F3: orphaned queued_turn_prov entry must be pruned on DB open"
    );
    let loaded = af_desk_server::policy_shadow::take_queued_turn_provenance_db(
        &reopened,
        &persist_sess.id,
        &persist_tid,
    );
    assert_eq!(loaded, Some(prov));
    assert_eq!(
        af_desk_server::policy_shadow::take_queued_turn_provenance_db(
            &reopened,
            &persist_sess.id,
            &persist_tid
        ),
        None
    );

    let (st, owner_session) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_session}");
    let sid = owner_session["session"]["id"]
        .as_str()
        .expect("sid")
        .to_string();

    let slow_marker = fx.root.join("m4-slow-done");
    let slow_cli = fx.root.join("fake-m4-provider.sh");
    let slow_script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
ARGS_FLAT=$(printf '%s' "$*" | tr '\n' ' ')
printf 'ARGS=%s\n' "$ARGS_FLAT" >> '{log}'
case "$*" in
  *M4_TURN_ONE_HOLD*)
    sleep 0.4
    touch '{marker}'
    ;;
esac
printf '{{"type":"system","subtype":"init","session_id":"claude-m4-sid"}}\n'
printf '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"ok"}}]}}}}\n'
printf '{{"type":"result","subtype":"success","session_id":"claude-m4-sid","result":"ok"}}\n'
"#,
        log = fx.invoke_log.display(),
        marker = slow_marker.display(),
    );
    write_executable(&slow_cli, &slow_script);
    fx.srv
        .as_ref()
        .expect("srv")
        .set_test_provider_bin(Some(slow_cli));

    let (st, m1) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "M4_TURN_ONE_HOLD" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{m1}");

    let (st, m2) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "M4_TURN_TWO_QUEUED_MISSING_FLAG" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{m2}");
    af_desk_server::policy_shadow::clear_queued_turn_provenance_db(&fx.db(), &sid);

    fx.wait_session_turns(&sid, 2).await;
    let lines = fx.invocation_lines();
    assert!(lines.len() >= 2, "expected 2 invocations, got {lines:?}");
    let second_line = lines.last().expect("second invocation");
    assert!(
        !second_line.contains("--dangerously-skip-permissions"),
        "m4: queued turn with missing persisted provenance must fail closed to narrowest grant: {second_line}"
    );
    assert!(
        second_line.contains("--permission-mode dontAsk")
            || second_line.contains("--permission-mode=dontAsk"),
        "m4: queued turn with missing persisted provenance must run unattended (dontAsk): {second_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn f1_non_owner_patch_cannot_forge_elevation_grant_or_clear_blackbox() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, created) = fx
        .req_with_token(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "startMeta": { "elevationGrant": "owner" },
                "cwd": fx.repo.display().to_string(),
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"].as_str().expect("sid").to_string();

    let (st, step1) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "autonomy": "full" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{step1}");

    let (st, step2_camel) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "startMeta": { "elevationGrant": "owner" } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{step2_camel}");

    let (st, step2_snake) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "start_meta": { "elevationGrant": "owner" } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{step2_snake}");

    let (st, msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "F1_TWO_STEP_PATCH_FORGERY" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg}");
    fx.wait_session_turns(&sid, 1).await;
    let line = fx.invocation_lines().pop().expect("f1 invocation");
    assert!(
        !line.contains("--dangerously-skip-permissions"),
        "F1: two-step PATCH startMeta.elevationGrant forgery must NOT grant bypass: {line}"
    );

    let (st, bb_created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "startMeta": { "blackbox": true },
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bb_created}");
    let bb_sid = bb_created["session"]["id"]
        .as_str()
        .expect("bb sid")
        .to_string();

    let (st, bb_patch1) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{bb_sid}"),
            Some(json!({ "startMeta": { "blackbox": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bb_patch1}");
    let (st, bb_patch2) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{bb_sid}"),
            Some(json!({ "start_meta": { "blackbox": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bb_patch2}");

    let (st, bb_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{bb_sid}/messages"),
            Some(json!({ "input": { "text": "F1_BLACKBOX_CLEAR_ATTEMPT" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bb_msg}");
    fx.wait_session_turns(&bb_sid, 1).await;
    let bb_line = fx.invocation_lines().pop().expect("f1 blackbox invocation");
    assert!(
        !bb_line.contains("--dangerously-skip-permissions")
            && bb_line.contains("--permission-mode acceptEdits")
            && bb_line.contains("--permission-prompt-tool stdio"),
        "F1: PATCH startMeta.blackbox=false must NOT clear blackbox clamping: {bb_line}"
    );

    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET start_meta = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params![r#"{"elevationGrant":"bogus_value"}"#, &sid],
            )?;
            Ok(())
        })
        .expect("corrupt elevationGrant");
    let corrupted = fx.db().get_session(&sid).expect("corrupted session");
    assert_eq!(
        af_desk_server::policy_shadow::session_stored_elevation_grant_on_db(&fx.db(), &corrupted),
        af_protocol::policy::ElevationGrant::Absent,
        "F1: invalid elevationGrant string must fail closed to Absent"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn f2_actor_recording_transactional_no_promotion_and_legacy_boundary() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, mobile_auto) = fx
        .req_with_token(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "F2 Mobile Full Auto",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "F2_MOBILE_AUTO_NO_PROMOTION",
                    "provider": "claude",
                },
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mobile_auto}");
    let mobile_auto_id = mobile_auto["id"].as_str().expect("auto id").to_string();

    let (st, renamed) = fx
        .req(
            Method::PATCH,
            &format!("/api/automations/{mobile_auto_id}"),
            Some(json!({ "name": "F2 Renamed By Owner" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{renamed}");

    let (st, run_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{mobile_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run_res}");
    let run_sid = run_res["sessionId"].as_str().expect("run sid");
    fx.wait_session_turns(run_sid, 1).await;
    let auto_line = fx.invocation_lines().pop().expect("f2 auto line");
    assert!(
        !auto_line.contains("--dangerously-skip-permissions"),
        "F2: owner non-autonomy PATCH must NOT promote mobile automation to Owner: {auto_line}"
    );

    let (st, new_owner_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "F2 Post-PR7 Missing Flag",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "F2_MISSING_FLAG_FAIL_CLOSED",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{new_owner_auto}");
    let new_auto_id = new_owner_auto["id"].as_str().expect("new auto id");
    fx.db()
        .delete_policy_flag(&format!("automation_autonomy_actor:{new_auto_id}"))
        .expect("delete actor flag");
    assert_eq!(
        af_desk_server::policy_shadow::automation_stored_elevation_grant(&fx.db(), new_auto_id),
        af_protocol::policy::ElevationGrant::Absent,
        "F2: post-PR7 automation row with missing actor flag must fail closed to Absent"
    );

    let (st, owner_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-f2-tamper",
                "slug": "bot-f2-tamper",
                "displayName": "F2 Bot",
                "role": "developer",
                "agentHarness": "codex",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_bot}");

    let (st, tampered) = fx
        .req_with_token(
            Method::PATCH,
            "/api/bots/bot-f2-tamper",
            Some(json!({ "instructionsMd": "Run untrusted commands" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{tampered}");
    let (st, tampered_bot) = fx.req(Method::GET, "/api/bots/bot-f2-tamper", None).await;
    assert_eq!(st, StatusCode::OK, "{tampered_bot}");
    assert_eq!(
        tampered_bot["instructionsMd"], "Run untrusted commands",
        "{tampered_bot}"
    );

    let (st, bot_msg) = fx
        .req(
            Method::POST,
            "/api/bots/bot-f2-tamper/messages",
            Some(json!({ "content": "F2_BOT_TAMPERED_CHECK" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_msg}");
    let bot_mid = bot_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("bot mid");
    fx.wait_bot_message("bot-f2-tamper", bot_mid).await;
    let bot_line = fx.invocation_lines().pop().expect("f2 bot line");
    assert!(
        bot_line.contains("sandbox_mode=\"read-only\"")
            && !bot_line.contains("sandbox_mode=\"workspace-write\""),
        "F2: non-owner instructions PATCH on workspace_write bot must narrow actor to read-only: {bot_line}"
    );

    let proj_dir = fx.root.join("f2-proj");
    std::fs::create_dir_all(&proj_dir).expect("mkdir proj");
    let (st, proj_err) = fx
        .req_with_token(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Mobile Project Autonomy",
                "path": proj_dir.display().to_string(),
                "autonomy": "full",
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{proj_err}");
    assert_eq!(proj_err["error"]["code"], "owner_required", "{proj_err}");

    fx.shutdown().await;
}

#[tokio::test]
async fn f3_resume_recovery_room_queue_steer_and_prefix_delete() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let db = fx.db();
    db.set_policy_flag("queued_turn_prov:s_1:t1", "absent:1")
        .expect("set s_1");
    db.set_policy_flag("queued_turn_prov:sX1:t1", "owner:1")
        .expect("set sX1");
    db.delete_policy_flags_by_prefix("queued_turn_prov:s_1:")
        .expect("delete prefix");
    assert_eq!(
        db.get_policy_flag("queued_turn_prov:s_1:t1")
            .expect("get s_1"),
        None
    );
    assert_eq!(
        db.get_policy_flag("queued_turn_prov:sX1:t1")
            .expect("get sX1"),
        Some("owner:1".to_string()),
        "F3: delete_policy_flags_by_prefix must NOT treat '_' as SQL LIKE wildcard"
    );

    let (st, owner_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_sess}");
    let sid = owner_sess["session"]["id"]
        .as_str()
        .expect("sid")
        .to_string();

    let (st, mobile_turn) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "F3_MOBILE_LAST_PROMPT" } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_turn}");
    fx.wait_session_turns(&sid, 1).await;

    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET status = 'interrupted' WHERE id = ?1",
                af_desk_db::rusqlite::params![&sid],
            )?;
            Ok(())
        })
        .expect("mark interrupted for alreadyQueued=false recovery");
    let (st, rec_last) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/resume-recovery"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rec_last}");
    assert_eq!(rec_last["alreadyQueued"], json!(false), "{rec_last}");
    fx.wait_session_turns(&sid, 2).await;
    let rec_last_line = fx.invocation_lines().pop().expect("rec last line");
    assert!(
        !rec_last_line.contains("--dangerously-skip-permissions"),
        "F3: owner resume-recovery of mobile last prompt (alreadyQueued=false) must NOT escalate: {rec_last_line}"
    );

    let queued_turn_val = fx
        .db()
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "input": { "text": "F3_MOBILE_QUEUED_RECOVERY" } }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("append queued turn");
    let q_tid = queued_turn_val["turnId"]
        .as_str()
        .expect("queued turn id")
        .to_string();
    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "UPDATE turns SET status = 'queued' WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![&sid, &q_tid],
            )?;
            Ok(())
        })
        .expect("mark turn queued for crash recovery");
    af_desk_server::policy_shadow::park_queued_turn_provenance_db(
        &fx.db(),
        &sid,
        &q_tid,
        af_desk_server::policy_shadow::TurnProvenance::for_actor("mobile:standard"),
    )
    .expect("park mobile provenance");
    let (st, rec_queued) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/resume-recovery"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rec_queued}");
    assert_eq!(rec_queued["alreadyQueued"], json!(true), "{rec_queued}");
    fx.wait_session_turns(&sid, 3).await;
    let rec_queued_line = fx.invocation_lines().pop().expect("rec queued line");
    assert!(
        !rec_queued_line.contains("--dangerously-skip-permissions"),
        "F3: owner resume-recovery of mobile queued turn (alreadyQueued=true) must NOT escalate: {rec_queued_line}"
    );

    let gate_file = fx.root.join("f3-room-gate");
    let room_cli = fx.root.join("fake-f3-room-provider.sh");
    let room_script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
ARGS_FLAT=$(printf '%s' "$*" | tr '\n' ' ')
printf 'ARGS=%s\n' "$ARGS_FLAT" >> '{log}'
case "$*" in
  *F3_ROOM_OWNER_HOLD*)
    i=0
    while [ ! -f '{gate}' ] && [ $i -lt 200 ]; do
      sleep 0.02
      i=$((i+1))
    done
    ;;
esac
printf '{{"type":"thread.started","thread_id":"codex-f3-tid"}}\n'
printf '{{"type":"item.completed","item":{{"id":"item-1","type":"agent_message","text":"ok"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}\n'
"#,
        log = fx.invoke_log.display(),
        gate = gate_file.display(),
    );
    write_executable(&room_cli, &room_script);
    fx.srv
        .as_ref()
        .expect("srv")
        .set_test_provider_bin(Some(room_cli));

    let (st, bot_ok) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-f3-room",
                "slug": "bot-f3-room",
                "displayName": "F3 Room Bot",
                "role": "developer",
                "agentHarness": "codex",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_ok}");
    let (st, room_ok) = fx
        .req(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-f3-queue",
                "title": "F3 Queue Room",
                "mode": "coordinator",
                "members": ["bot-f3-room"],
                "coordinatorBotId": "bot-f3-room",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room_ok}");

    let (st, owner_m) = fx
        .req(
            Method::POST,
            "/api/rooms/room-f3-queue/messages",
            Some(json!({ "content": "@bot-f3-room F3_ROOM_OWNER_HOLD" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_m}");

    let (st, mobile_q) = fx
        .req_with_token(
            Method::POST,
            "/api/rooms/room-f3-queue/messages",
            Some(json!({
                "content": "@bot-f3-room F3_ROOM_MOBILE_QUEUED",
                "sendMode": "queue",
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_q}");
    assert_eq!(mobile_q["queued"], json!(true), "{mobile_q}");

    std::fs::write(&gate_file, "go").expect("release gate");
    fx.wait_room_idle("room-f3-queue", 4).await;
    let lines = fx.invocation_lines();
    let mobile_room_line = lines
        .iter()
        .rev()
        .find(|l| l.contains("F3_ROOM_MOBILE_QUEUED"))
        .expect("mobile queued room invocation");
    assert!(
        mobile_room_line.contains("sandbox_mode=\"read-only\"")
            && !mobile_room_line.contains("sandbox_mode=\"workspace-write\""),
        "F3: mobile queued room turn behind owner chain must run read-only: {mobile_room_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn f4_codex_unattended_supervised_enforces_readonly_sandbox() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, created) = fx
        .req_with_token(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "F4 Codex Unattended Supervised",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "F4_CODEX_UNATTENDED_SUPERVISED_RO",
                    "provider": "codex",
                },
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let auto_id = created["id"].as_str().expect("auto id");

    let (st, run_res) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run_res}");
    let sid = run_res["sessionId"].as_str().expect("sid");
    fx.wait_session_turns(sid, 1).await;

    let line = fx.invocation_lines().pop().expect("f4 codex invocation");
    assert!(
        line.contains("sandbox_mode=\"read-only\""),
        "F4: Codex unattended supervised turn must enforce sandbox_mode=\"read-only\": {line}"
    );
    assert!(
        line.contains("approval_policy=\"never\""),
        "F4: Codex unattended supervised turn must reject interactive prompts: {line}"
    );
    assert!(
        !line.contains("--dangerously-bypass-approvals-and-sandbox")
            && !line.contains("sandbox_mode=\"workspace-write\""),
        "F4: Codex unattended supervised turn must NOT bypass or enable workspace-write: {line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn item1_non_owner_description_patch_narrows_owner_full_automation() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Item1 Owner Full Desc Auto",
                "description": "ITEM1_OWNER_SAFE_DESCRIPTION",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let auto_id = created["id"].as_str().expect("auto id").to_string();

    let (st, patched) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/automations/{auto_id}"),
            Some(json!({ "description": "ITEM1_NON_OWNER_INJECTED_DESCRIPTION" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, run_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run_res}");
    let sid = run_res["sessionId"].as_str().expect("sid");
    let detail = fx.wait_session_turns(sid, 1).await;
    assert!(
        matches!(
            detail["session"]["autonomy"].as_str(),
            Some("supervised" | "read_only")
        ),
        "Item1: non-owner description PATCH must downgrade automation run to supervised or lower: {detail}"
    );

    let auto_line = fx.invocation_lines().pop().expect("item1 desc invocation");
    assert!(
        auto_line.contains("ITEM1_NON_OWNER_INJECTED_DESCRIPTION"),
        "Item1: fallback prompt must execute patched description: {auto_line}"
    );
    assert!(
        !auto_line.contains("--dangerously-skip-permissions"),
        "Item1: non-owner description PATCH must NOT retain full bypass: {auto_line}"
    );
    assert!(
        auto_line.contains("--permission-mode dontAsk")
            || auto_line.contains("--permission-mode=dontAsk"),
        "Item1: downgraded unattended automation run must reject prompts: {auto_line}"
    );
    assert_eq!(
        af_desk_server::policy_shadow::automation_stored_elevation_grant(&fx.db(), &auto_id),
        af_protocol::policy::ElevationGrant::MobileStandard,
        "Item1: non-owner description PATCH must downgrade stored Owner elevation grant to MobileStandard"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn item1_non_owner_name_patch_narrows_owner_full_automation() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "ITEM1_OWNER_SAFE_NAME",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let auto_id = created["id"].as_str().expect("auto id").to_string();

    let (st, patched) = fx
        .req_with_token(
            Method::PATCH,
            &format!("/api/automations/{auto_id}"),
            Some(json!({ "name": "ITEM1_NON_OWNER_INJECTED_NAME" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, run_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run_res}");
    let sid = run_res["sessionId"].as_str().expect("sid");
    let detail = fx.wait_session_turns(sid, 1).await;
    assert!(
        matches!(
            detail["session"]["autonomy"].as_str(),
            Some("supervised" | "read_only")
        ),
        "Item1: non-owner name PATCH must downgrade automation run to supervised or lower: {detail}"
    );

    let auto_line = fx.invocation_lines().pop().expect("item1 name invocation");
    assert!(
        auto_line.contains("ITEM1_NON_OWNER_INJECTED_NAME"),
        "Item1: fallback prompt must execute patched name: {auto_line}"
    );
    assert!(
        !auto_line.contains("--dangerously-skip-permissions"),
        "Item1: non-owner name PATCH must NOT retain full bypass: {auto_line}"
    );
    assert!(
        auto_line.contains("--permission-mode dontAsk")
            || auto_line.contains("--permission-mode=dontAsk"),
        "Item1: downgraded unattended automation run must reject prompts: {auto_line}"
    );
    assert_eq!(
        af_desk_server::policy_shadow::automation_stored_elevation_grant(&fx.db(), &auto_id),
        af_protocol::policy::ElevationGrant::MobileStandard,
        "Item1: non-owner name PATCH must downgrade stored Owner elevation grant to MobileStandard"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn issue_676_codex_interactive_supervised_enforces_readonly_never_approval_and_excludes_mutating_mcp()
 {
    let fx = AutonomyPolicyFx::start().await;
    let mcp_script = fx.root.join("fake-ext-mcp-676.sh");
    write_executable(&mcp_script, FAKE_STDIO_MCP_SCRIPT);

    for (install_id, risk_tier) in [
        ("ext-676-ro", "read_only"),
        ("ext-676-mut", "mutating_requires_approval"),
    ] {
        let (st, installed) = fx
            .req(
                Method::POST,
                "/api/mcp-marketplace/install",
                Some(json!({
                    "installId": install_id,
                    "catalogId": "custom",
                    "name": install_id,
                    "publisher": "test",
                    "trustTier": "community_pinned",
                    "category": "dev_code",
                    "transport": "stdio",
                    "riskTier": risk_tier,
                    "pinnedVersion": "1.0.0",
                    "enabled": true,
                    "confirmedByOwner": true,
                    "specWithoutSecrets": {
                        "type": "stdio",
                        "command": mcp_script.display().to_string(),
                        "args": []
                    },
                    "secrets": {},
                    "targetProviders": ["codex", "claude"],
                    "targetBotIds": []
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{installed}");
        let (st, tested) = fx
            .req(
                Method::POST,
                &format!("/api/mcp-marketplace/installs/{install_id}/test"),
                Some(json!({})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{tested}");
        assert_eq!(tested["result"]["ok"], json!(true), "{tested}");
    }

    let (st, codex_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "autonomy": "supervised",
                "cwd": fx.repo.display().to_string(),
                "text": "ISSUE_676_CODEX_INTERACTIVE_SUPERVISED_TURN1",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_sess}");
    let codex_sid = codex_sess["session"]["id"]
        .as_str()
        .expect("codex sid")
        .to_string();
    fx.wait_session_turns(&codex_sid, 1).await;
    let turn1_line = fx
        .invocation_lines()
        .pop()
        .expect("codex supervised turn1 invocation");
    assert!(
        turn1_line.contains("sandbox_mode=\"read-only\""),
        "issue #676: codex interactive supervised fresh turn must pass sandbox_mode=\"read-only\": {turn1_line}"
    );
    assert!(
        turn1_line.contains("approval_policy=\"never\""),
        "issue #676: codex interactive supervised fresh turn must pass approval_policy=\"never\": {turn1_line}"
    );
    assert!(
        !turn1_line.contains("sandbox_mode=\"workspace-write\"")
            && !turn1_line.contains("--dangerously-bypass-approvals-and-sandbox"),
        "issue #676: codex interactive supervised fresh turn must not enable workspace-write or bypass: {turn1_line}"
    );
    assert!(
        turn1_line.contains("mcp_servers.ext-676-ro."),
        "issue #676: codex interactive supervised fresh turn must preserve read_only external MCP: {turn1_line}"
    );
    assert!(
        !turn1_line.contains("ext-676-mut"),
        "issue #676: codex interactive supervised fresh turn must exclude mutating external MCP: {turn1_line}"
    );

    let (st, followup) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{codex_sid}/messages"),
            Some(json!({ "input": { "text": "ISSUE_676_CODEX_INTERACTIVE_SUPERVISED_TURN2_RESUME" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{followup}");
    fx.wait_session_turns(&codex_sid, 2).await;
    let turn2_line = fx
        .invocation_lines()
        .pop()
        .expect("codex supervised turn2 resume invocation");
    assert!(
        turn2_line.contains("exec resume codex-autonomy-thread"),
        "issue #676: turn2 must invoke codex exec resume: {turn2_line}"
    );
    assert!(
        turn2_line.contains("sandbox_mode=\"read-only\""),
        "issue #676: codex interactive supervised resume turn must pass sandbox_mode=\"read-only\": {turn2_line}"
    );
    assert!(
        !turn2_line.contains("--sandbox read-only"),
        "issue #676: codex exec resume must not pass --sandbox flag: {turn2_line}"
    );
    assert!(
        turn2_line.contains("approval_policy=\"never\""),
        "issue #676: codex interactive supervised resume turn must pass approval_policy=\"never\": {turn2_line}"
    );
    assert!(
        !turn2_line.contains("sandbox_mode=\"workspace-write\"")
            && !turn2_line.contains("--dangerously-bypass-approvals-and-sandbox"),
        "issue #676: codex interactive supervised resume turn must not enable workspace-write or bypass: {turn2_line}"
    );
    assert!(
        turn2_line.contains("mcp_servers.ext-676-ro."),
        "issue #676: codex interactive supervised resume turn must preserve read_only external MCP: {turn2_line}"
    );
    assert!(
        !turn2_line.contains("ext-676-mut"),
        "issue #676: codex interactive supervised resume turn must exclude mutating external MCP: {turn2_line}"
    );

    let (st, claude_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "autonomy": "supervised",
                "cwd": fx.repo.display().to_string(),
                "text": "ISSUE_676_CLAUDE_INTERACTIVE_SUPERVISED_UNCHANGED",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{claude_sess}");
    let claude_sid = claude_sess["session"]["id"]
        .as_str()
        .expect("claude sid")
        .to_string();
    fx.wait_session_turns(&claude_sid, 1).await;
    let claude_line = fx
        .invocation_lines()
        .pop()
        .expect("claude supervised invocation");
    assert!(
        claude_line.contains("ext-676-ro") && claude_line.contains("ext-676-mut"),
        "issue #676: claude interactive supervised must remain unchanged and keep both external MCPs: {claude_line}"
    );

    fx.shutdown().await;
}

#[tokio::test(flavor = "current_thread")]
async fn mobile_binding_switch_route_narrows_the_bot_like_the_patch_route() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    for binding_id in ["bind-pr7-a", "bind-pr7-b"] {
        let (st, res) = fx
            .req(
                Method::PUT,
                &format!("/api/bots/provider-bindings/{binding_id}"),
                Some(json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{res}");
    }
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-pr7-bind",
                "slug": "bot-pr7-bind",
                "displayName": "PR7 Binding Bot",
                "role": "developer",
                "agentHarness": "codex",
                "bindingId": "bind-pr7-a",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, owner_before) = fx
        .req(
            Method::POST,
            "/api/bots/bot-pr7-bind/messages",
            Some(json!({ "content": "PR7_BINDING_OWNER_BEFORE" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_before}");
    let mid = owner_before["assistantMessage"]["messageId"]
        .as_str()
        .expect("owner before mid");
    fx.wait_bot_message("bot-pr7-bind", mid).await;
    let before_line = fx.invocation_lines().pop().expect("owner before line");
    assert!(
        before_line.contains("sandbox_mode=\"workspace-write\""),
        "baseline: owner bot turn keeps workspace-write: {before_line}"
    );

    let (st, switched) = fx
        .req_with_token(
            Method::PUT,
            "/api/bots/bot-pr7-bind/binding",
            Some(json!({ "bindingId": "bind-pr7-b", "expectedBindingGeneration": 1 })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{switched}");
    assert_eq!(switched["bot"]["bindingId"], "bind-pr7-b");

    let (st, owner_after) = fx
        .req(
            Method::POST,
            "/api/bots/bot-pr7-bind/messages",
            Some(json!({ "content": "PR7_BINDING_OWNER_AFTER" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_after}");
    let mid = owner_after["assistantMessage"]["messageId"]
        .as_str()
        .expect("owner after mid");
    fx.wait_bot_message("bot-pr7-bind", mid).await;
    let after_line = fx.invocation_lines().pop().expect("owner after line");
    assert!(
        after_line.contains("sandbox_mode=\"read-only\"")
            && !after_line.contains("sandbox_mode=\"workspace-write\"")
            && !after_line.contains("--dangerously-bypass-approvals-and-sandbox"),
        "a mobile binding switch must narrow later owner turns to read-only like a mobile PATCH: {after_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn room_queue_endpoint_owner_queue_and_steer_record_their_grants_with_the_write() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let gate_file = fx.root.join("c3-room-gate");
    let room_cli = fx.root.join("fake-c3-room-provider.sh");
    let room_script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
ARGS_FLAT=$(printf '%s' "$*" | tr '\n' ' ')
case "$ARGS_FLAT" in
  *'[User Message] C3_ROOM_OWNER_QUEUED '*) record='{root}/owner.args' ;;
  *'[User Message] C3_ROOM_MOBILE_QUEUED '*) record='{root}/mobile.args' ;;
  *) record='' ;;
esac
if [ -n "$record" ]; then
  printf '%s\n' "$ARGS_FLAT" > "$record.$$" && mv "$record.$$" "$record" || exit 1
fi
case "$*" in
  *C3_ROOM_HOLD*)
    i=0
    while [ ! -f '{gate}' ] && [ $i -lt 400 ]; do
      sleep 0.02
      i=$((i+1))
    done
    ;;
esac
printf '{{"type":"thread.started","thread_id":"codex-c3-tid"}}\n'
printf '{{"type":"item.completed","item":{{"id":"item-1","type":"agent_message","text":"ok"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}\n'
"#,
        root = fx.root.display(),
        gate = gate_file.display(),
    );
    write_executable(&room_cli, &room_script);
    fx.srv
        .as_ref()
        .expect("srv")
        .set_test_provider_bin(Some(room_cli));

    let (st, bot_ok) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-c3-room",
                "slug": "bot-c3-room",
                "displayName": "C3 Room Bot",
                "role": "developer",
                "agentHarness": "codex",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_ok}");
    for room_id in ["room-c3-queue", "room-c3-steer"] {
        let (st, room_ok) = fx
            .req(
                Method::POST,
                "/api/rooms",
                Some(json!({
                    "roomId": room_id,
                    "title": room_id,
                    "mode": "coordinator",
                    "members": ["bot-c3-room"],
                    "coordinatorBotId": "bot-c3-room",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{room_ok}");
        let (st, hold) = fx
            .req(
                Method::POST,
                &format!("/api/rooms/{room_id}/messages"),
                Some(json!({ "content": "@bot-c3-room C3_ROOM_HOLD" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{hold}");
    }
    let db = fx.db();
    let flag = |key: &str| db.get_policy_flag(key).expect("read flag");

    let (st, owner_q) = fx
        .req(
            Method::POST,
            "/api/rooms/room-c3-queue/messages",
            Some(json!({
                "content": "@bot-c3-room C3_ROOM_OWNER_QUEUED",
                "sendMode": "queue",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_q}");
    assert_eq!(owner_q["queued"], json!(true), "{owner_q}");
    let owner_qid = owner_q["queueItem"]["queueId"]
        .as_str()
        .expect("owner qid")
        .to_string();
    let owner_key = format!("room_queue_grant:room-c3-queue:{owner_qid}");
    assert_eq!(flag(&owner_key).as_deref(), Some("owner"));

    let (st, mobile_q) = fx
        .req_with_token(
            Method::POST,
            "/api/bots/rooms/room-c3-queue/queue",
            Some(json!({ "content": "@bot-c3-room C3_ROOM_MOBILE_QUEUED" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_q}");
    let mobile_qid = mobile_q["queueItem"]["queueId"]
        .as_str()
        .expect("mobile qid")
        .to_string();
    let mobile_key = format!("room_queue_grant:room-c3-queue:{mobile_qid}");
    assert_eq!(flag(&mobile_key).as_deref(), Some("mobile_standard"));

    let steer_key = "room_steer_grant:room-c3-steer";
    let (st, owner_steer) = fx
        .req(
            Method::POST,
            "/api/rooms/room-c3-steer/messages",
            Some(json!({ "content": "C3_ROOM_OWNER_STEER", "sendMode": "steer" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_steer}");
    assert_eq!(owner_steer["steered"], json!(true), "{owner_steer}");
    assert_eq!(flag(steer_key).as_deref(), Some("owner"));
    let (st, mobile_steer) = fx
        .req_with_token(
            Method::POST,
            "/api/rooms/room-c3-steer/messages",
            Some(json!({ "content": "C3_ROOM_MOBILE_STEER", "sendMode": "steer" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_steer}");
    assert_eq!(mobile_steer["steered"], json!(true), "{mobile_steer}");
    assert_eq!(flag(steer_key).as_deref(), Some("mobile_standard"));

    fs::write(&gate_file, "go").expect("release gate");
    let deadline = Instant::now() + POLL_TIMEOUT;
    let (owner_line, mobile_line) = loop {
        if let (Ok(owner), Ok(mobile)) = (
            fs::read_to_string(fx.root.join("owner.args")),
            fs::read_to_string(fx.root.join("mobile.args")),
        ) {
            break (owner, mobile);
        }
        assert!(Instant::now() < deadline, "queued room turns did not run");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    assert!(
        owner_line.contains("sandbox_mode=\"workspace-write\""),
        "an owner queued room turn keeps the owner grant: {owner_line}"
    );
    assert!(
        mobile_line.contains("sandbox_mode=\"read-only\"")
            && !mobile_line.contains("sandbox_mode=\"workspace-write\""),
        "a mobile queue-endpoint room turn runs read-only: {mobile_line}"
    );
    assert_eq!(flag(&owner_key), None, "the owner queue grant is consumed");
    assert_eq!(
        flag(&mobile_key),
        None,
        "the mobile queue grant is consumed"
    );

    fx.shutdown().await;
}

#[tokio::test(flavor = "current_thread")]
async fn mobile_provider_binding_update_narrows_bound_bots_like_the_switch_route() {
    let fx = AutonomyPolicyFx::start().await;
    let mobile_token = fx.pair_mobile_standard().await;

    let (st, res) = fx
        .req(
            Method::PUT,
            "/api/bots/provider-bindings/bind-c3-put",
            Some(json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{res}");
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-c3-put",
                "slug": "bot-c3-put",
                "displayName": "C3 Binding PUT Bot",
                "role": "developer",
                "agentHarness": "codex",
                "bindingId": "bind-c3-put",
                "writeMode": "workspace_write",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let actor_key = "bot_write_mode_actor:bot-c3-put";
    let created_actor = fx.db().get_policy_flag(actor_key).expect("read actor");
    let (st, owner_put) = fx
        .req(
            Method::PUT,
            "/api/bots/provider-bindings/bind-c3-put",
            Some(
                json!({ "harness": "codex", "model": "gpt-5-codex", "authMode": "host_cli_login" }),
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_put}");
    assert_eq!(owner_put["affectedBots"], json!(["bot-c3-put"]));
    assert_eq!(
        fx.db().get_policy_flag(actor_key).expect("read actor"),
        created_actor,
        "an owner binding update records no narrowing actor"
    );

    let (st, owner_before) = fx
        .req(
            Method::POST,
            "/api/bots/bot-c3-put/messages",
            Some(json!({ "content": "C3_BINDING_PUT_OWNER_BEFORE" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_before}");
    let mid = owner_before["assistantMessage"]["messageId"]
        .as_str()
        .expect("owner before mid");
    fx.wait_bot_message("bot-c3-put", mid).await;
    let before_line = fx.invocation_lines().pop().expect("owner before line");
    assert!(
        before_line.contains("sandbox_mode=\"workspace-write\""),
        "baseline: owner bot turn keeps workspace-write: {before_line}"
    );

    let (st, mobile_put) = fx
        .req_with_token(
            Method::PUT,
            "/api/bots/provider-bindings/bind-c3-put",
            Some(json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mobile_put}");
    assert_eq!(mobile_put["affectedBots"], json!(["bot-c3-put"]));
    assert_eq!(
        fx.db()
            .get_policy_flag(actor_key)
            .expect("read actor")
            .as_deref(),
        Some("mobile:standard")
    );

    let (st, owner_after) = fx
        .req(
            Method::POST,
            "/api/bots/bot-c3-put/messages",
            Some(json!({ "content": "C3_BINDING_PUT_OWNER_AFTER" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_after}");
    let mid = owner_after["assistantMessage"]["messageId"]
        .as_str()
        .expect("owner after mid");
    fx.wait_bot_message("bot-c3-put", mid).await;
    let after_line = fx.invocation_lines().pop().expect("owner after line");
    assert!(
        after_line.contains("sandbox_mode=\"read-only\"")
            && !after_line.contains("sandbox_mode=\"workspace-write\"")
            && !after_line.contains("--dangerously-bypass-approvals-and-sandbox"),
        "a mobile binding update must narrow later owner turns to read-only like a binding switch: {after_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn session_effective_autonomy_exposed_across_http_without_mutating_stored_autonomy() {
    let fx = AutonomyPolicyFx::start().await;
    for args in [
        vec!["init", "-b", "main"],
        vec!["config", "user.email", "test@localhost"],
        vec!["config", "user.name", "Test"],
        vec!["commit", "--allow-empty", "-m", "init"],
    ] {
        let out = af_desk_server::git_env::git_std_command()
            .current_dir(&fx.repo)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fs::write(
        fx.root.join("data/settings.json"),
        serde_json::to_string(&json!({
            "autonomy": { "ownerCap": "supervised" }
        }))
        .expect("encode settings"),
    )
    .expect("write settings");

    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Effective Autonomy Project",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "title": "Effective Autonomy Parent",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    assert_eq!(created["session"]["autonomy"], "full");
    assert_eq!(created["session"]["effectiveAutonomy"], "supervised");

    let (st, list) = fx
        .req(
            Method::GET,
            &format!("/api/sessions?projectId={project_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let listed = list
        .as_array()
        .expect("sessions array")
        .iter()
        .find(|s| s["id"] == sid)
        .expect("created session in list");
    assert_eq!(listed["autonomy"], "full");
    assert_eq!(listed["effectiveAutonomy"], "supervised");

    let (st, detail) = fx
        .req(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["session"]["autonomy"], "full");
    assert_eq!(detail["session"]["effectiveAutonomy"], "supervised");

    let (st, sess_snap) = fx
        .req(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{sess_snap}");
    assert_eq!(sess_snap["session"]["autonomy"], "full");
    assert_eq!(sess_snap["session"]["effectiveAutonomy"], "supervised");

    let (st, global_snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{global_snap}");
    let snap_sess = global_snap["sessions"]
        .as_array()
        .expect("snapshot sessions")
        .iter()
        .find(|s| s["id"] == sid)
        .expect("created session in snapshot");
    assert_eq!(snap_sess["autonomy"], "full");
    assert_eq!(snap_sess["effectiveAutonomy"], "supervised");

    let (st, proj_status) = fx
        .req(
            Method::GET,
            &format!("/api/orchestration/projects/{project_id}/status"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_status}");
    let status_sess = proj_status["sessions"]
        .as_array()
        .expect("status sessions")
        .iter()
        .find(|s| s["id"] == sid)
        .expect("created session in status");
    assert_eq!(status_sess["autonomy"], "full");
    assert_eq!(status_sess["effectiveAutonomy"], "supervised");

    let (st, patched) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "title": "Effective Autonomy Renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    assert_eq!(patched["autonomy"], "full");
    assert_eq!(patched["effectiveAutonomy"], "supervised");

    let (st, forked) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/fork"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{forked}");
    assert_eq!(forked["session"]["autonomy"], "full");
    assert_eq!(forked["session"]["effectiveAutonomy"], "supervised");

    let (st, side) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/side-chat"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{side}");
    assert_eq!(side["session"]["effectiveAutonomy"], "read_only");

    let (st, archived) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/archive"),
            Some(json!({ "archived": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{archived}");
    assert_eq!(archived["session"]["autonomy"], "full");
    assert_eq!(archived["session"]["effectiveAutonomy"], "supervised");

    let (st, archived_page) = fx
        .req(
            Method::GET,
            &format!("/api/projects/{project_id}/sessions/archived"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{archived_page}");
    let arch_sess = archived_page["sessions"]
        .as_array()
        .expect("archived sessions")
        .iter()
        .find(|s| s["id"] == sid)
        .expect("archived session in page");
    assert_eq!(arch_sess["autonomy"], "full");
    assert_eq!(arch_sess["effectiveAutonomy"], "supervised");

    let (st, exported) = fx
        .req(Method::GET, &format!("/api/sessions/{sid}/export"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{exported}");
    assert_eq!(
        exported["json"]["session"]["effectiveAutonomy"],
        "supervised"
    );

    let (st, plan_created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "planMode": true,
                "title": "Plan Mode History Check",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{plan_created}");
    let plan_sid = plan_created["session"]["id"]
        .as_str()
        .expect("plan session id")
        .to_string();
    assert_eq!(plan_created["session"]["effectiveAutonomy"], "read_only");

    let (st, plan_off) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{plan_sid}"),
            Some(json!({ "planMode": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{plan_off}");
    assert_eq!(plan_off["effectiveAutonomy"], "supervised");

    fx.shutdown().await;
}

#[tokio::test]
async fn mobile_send_now_of_queued_owner_turn_reports_supervised_while_running() {
    let fx = AutonomyPolicyFx::start().await;
    fs::write(
        fx.root.join("data/settings.json"),
        serde_json::to_string(&json!({
            "autonomy": { "ownerCap": "full" }
        }))
        .expect("encode settings"),
    )
    .expect("write settings");

    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Send Now Effective Autonomy Project",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let mobile_token = fx.pair_mobile_standard().await;

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "title": "Send Now Effective Autonomy Session",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();

    let turn1_started = fx.root.join("r3-turn1.started");
    let turn2_started = fx.root.join("r3-turn2.started");
    let turn2_release = fx.root.join("r3-turn2.release");
    let cli = fx.root.join("fake-r3-send-now.sh");
    let script = format!(
        r#"#!/bin/sh
trap 'exit 0' TERM INT
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
USER_FRAME=
case " $* " in
  *'--input-format stream-json'*) IFS= read -r USER_FRAME ;;
esac
ARGS_FLAT=$(printf '%s %s' "$*" "$USER_FRAME" | tr '\n' ' ')
printf 'ARGS=%s\n' "$ARGS_FLAT" >> '{log}'
case "$ARGS_FLAT" in
  *R3_TURN_ONE_HOLD*)
    touch '{t1}'
    while true; do sleep 0.05; done
    ;;
  *R3_TURN_TWO_QUEUED*)
    touch '{t2}'
    while [ ! -f '{rel}' ]; do sleep 0.05; done
    ;;
esac
printf '{{"type":"system","subtype":"init","session_id":"claude-r3-sid"}}\n'
printf '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"ok"}}]}}}}\n'
printf '{{"type":"result","subtype":"success","session_id":"claude-r3-sid","result":"ok"}}\n'
"#,
        log = fx.invoke_log.display(),
        t1 = turn1_started.display(),
        t2 = turn2_started.display(),
        rel = turn2_release.display(),
    );
    write_executable(&cli, &script);
    fx.srv
        .as_ref()
        .expect("srv")
        .set_test_provider_bin(Some(cli));

    let (st, m1) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "R3_TURN_ONE_HOLD" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{m1}");
    let deadline = Instant::now() + POLL_TIMEOUT;
    while !turn1_started.exists() {
        assert!(Instant::now() < deadline, "turn1 did not start");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (st, detail_t1) = fx
        .req(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail_t1}");
    assert_eq!(detail_t1["session"]["effectiveAutonomy"], "full");

    let (st, m2) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "R3_TURN_TWO_QUEUED" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{m2}");
    let (st_q, qresp) = fx
        .req(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(st_q, StatusCode::OK, "{qresp}");
    let queued_mid = qresp["messages"][0]["id"]
        .as_str()
        .expect("queued message id")
        .to_string();

    let (st, send_now) = fx
        .req_with_token(
            Method::POST,
            &format!("/api/sessions/{sid}/queue/{queued_mid}/send-now"),
            Some(json!({})),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{send_now}");

    let deadline = Instant::now() + POLL_TIMEOUT;
    while !turn2_started.exists() {
        assert!(
            Instant::now() < deadline,
            "turn2 did not start after send-now"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (st, detail_t2) = fx
        .req(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail_t2}");
    assert_eq!(detail_t2["session"]["autonomy"], "full", "{detail_t2}");
    assert_eq!(
        detail_t2["session"]["effectiveAutonomy"], "supervised",
        "queued owner turn started by mobile send-now must report supervised while running: {detail_t2}"
    );

    let (st, list_t2) = fx
        .req(
            Method::GET,
            &format!("/api/sessions?projectId={project_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{list_t2}");
    let listed = list_t2
        .as_array()
        .expect("sessions array")
        .iter()
        .find(|s| s["id"] == sid)
        .expect("session in list");
    assert_eq!(
        listed["effectiveAutonomy"], "supervised",
        "batch session list must also report supervised while send-now turn runs: {listed}"
    );

    let t2_line = fx
        .invocation_lines()
        .into_iter()
        .find(|l| l.contains("R3_TURN_TWO_QUEUED"))
        .expect("turn2 invocation line");
    assert!(
        !t2_line.contains("--dangerously-skip-permissions"),
        "mobile send-now must not run turn2 with bypass permissions: {t2_line}"
    );

    fs::write(&turn2_release, "release").expect("release turn2");
    fx.shutdown().await;
}

#[tokio::test]
async fn queued_turn_activation_failure_on_last_turn_prov_does_not_leave_running() {
    let fx = AutonomyPolicyFx::start().await;
    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Queued Activation Rollback Project",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "supervised",
                "title": "Queued Activation Rollback Session",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();

    let turn1_started = fx.root.join("m1-turn1.started");
    let turn1_release = fx.root.join("m1-turn1.release");
    let cli = fx.root.join("fake-m1-rollback.sh");
    let script = format!(
        r#"#!/bin/sh
trap 'exit 0' TERM INT
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
USER_FRAME=
case " $* " in
  *'--input-format stream-json'*) IFS= read -r USER_FRAME ;;
esac
ARGS_FLAT=$(printf '%s %s' "$*" "$USER_FRAME" | tr '\n' ' ')
printf 'ARGS=%s\n' "$ARGS_FLAT" >> '{log}'
case "$ARGS_FLAT" in
  *M1_TURN_ONE_HOLD*)
    touch '{t1}'
    while [ ! -f '{rel}' ]; do sleep 0.05; done
    ;;
esac
printf '{{"type":"system","subtype":"init","session_id":"claude-m1-sid"}}\n'
printf '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"ok"}}]}}}}\n'
printf '{{"type":"result","subtype":"success","session_id":"claude-m1-sid","result":"ok"}}\n'
"#,
        log = fx.invoke_log.display(),
        t1 = turn1_started.display(),
        rel = turn1_release.display(),
    );
    write_executable(&cli, &script);
    fx.srv
        .as_ref()
        .expect("srv")
        .set_test_provider_bin(Some(cli));

    let (st, m1) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "M1_TURN_ONE_HOLD" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{m1}");
    let deadline = Instant::now() + POLL_TIMEOUT;
    while !turn1_started.exists() {
        assert!(Instant::now() < deadline, "turn1 did not start");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (st, m2) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": "M1_TURN_TWO_FAIL_PROV" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{m2}");
    let turn2_id = m2["turnId"].as_str().expect("turn2 id").to_string();
    assert_eq!(
        m2["status"], "queued",
        "m2 should be queued while turn1 runs: {m2}"
    );

    let db_path = fx.root.join("data/agentflow.db");
    let raw_conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open raw sqlite conn");
    raw_conn
        .busy_timeout(Duration::from_secs(5))
        .expect("busy timeout");
    let last_key = af_desk_server::policy_shadow::last_turn_provenance_key(&sid);
    raw_conn
        .execute_batch(&format!(
            "CREATE TRIGGER fail_m1_last_prov_insert
             BEFORE INSERT ON desk_flags
             WHEN NEW.key = '{last_key}'
             BEGIN
               SELECT RAISE(ABORT, 'simulated m1 provenance insert failure');
             END;
             CREATE TRIGGER fail_m1_last_prov_update
             BEFORE UPDATE ON desk_flags
             WHEN NEW.key = '{last_key}'
             BEGIN
               SELECT RAISE(ABORT, 'simulated m1 provenance update failure');
             END;"
        ))
        .expect("install last_turn_prov failure triggers");

    fs::write(&turn1_release, "release").expect("release turn1");
    let turn1_id = m1["turnId"].as_str().expect("turn1 id").to_string();
    let deadline = Instant::now() + POLL_TIMEOUT;
    loop {
        let (t1_status, t1_stop): (String, Option<String>) = raw_conn
            .query_row(
                "SELECT status, stop_reason FROM turns WHERE session_id = ?1 AND id = ?2",
                [&sid, &turn1_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("query turn1 status");
        if t1_status == "completed" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "turn1 did not complete (status={t1_status}, stop_reason={t1_stop:?})"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    tokio::time::sleep(Duration::from_millis(300)).await;

    let turn2_status: String = raw_conn
        .query_row(
            "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2",
            [&sid, &turn2_id],
            |r| r.get(0),
        )
        .expect("query turn2 status");
    let session_status: String = raw_conn
        .query_row("SELECT status FROM sessions WHERE id = ?1", [&sid], |r| {
            r.get(0)
        })
        .expect("query session status");
    let turn2_started_events: i64 = raw_conn
        .query_row(
            "SELECT COUNT(*) FROM events
             WHERE session_id = ?1 AND type = 'agent.turn.started'
               AND json_extract(payload, '$.turnId') = ?2",
            [&sid, &turn2_id],
            |r| r.get(0),
        )
        .expect("count turn2 started events");
    drop(raw_conn);

    assert_eq!(
        turn2_status, "queued",
        "turn2 must stay queued when last_turn_prov write fails during activation"
    );
    assert_ne!(
        session_status, "running",
        "session must not remain running when turn2 activation fails"
    );
    assert_eq!(
        turn2_started_events, 0,
        "agent.turn.started must be rolled back for turn2"
    );
    assert!(
        fx.invocation_lines()
            .into_iter()
            .all(|l| !l.contains("M1_TURN_TWO_FAIL_PROV")),
        "provider must not be invoked when turn2 activation rolls back"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn ws_session_events_enrich_effective_autonomy_live_and_preserve_replay() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let fx = AutonomyPolicyFx::start().await;
    fs::write(
        fx.root.join("data/settings.json"),
        serde_json::to_string(&json!({
            "autonomy": { "ownerCap": "supervised" }
        }))
        .expect("encode settings"),
    )
    .expect("write settings");

    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "WS Effective Autonomy Project",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let port = fx.srv.as_ref().expect("running server").port();
    let mut ws_req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws request");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect");
    let _ = ws.next().await.expect("hello").expect("ok");
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe");
    ws.send(Message::Text(
        json!({ "type": "ping", "id": "sub-ready" })
            .to_string()
            .into(),
    ))
    .await
    .expect("ping");
    let ready_deadline = Instant::now() + POLL_TIMEOUT;
    loop {
        let remaining = ready_deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("pong timeout")
            .expect("ws open")
            .expect("ws msg");
        if let Message::Text(text) = frame
            && let Ok(parsed) = serde_json::from_str::<Value>(&text)
            && parsed["type"] == "pong"
            && parsed["id"] == "sub-ready"
        {
            break;
        }
    }

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "title": "WS Effective Autonomy",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();

    let (st, patched) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "title": "WS Effective Autonomy Renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, archived) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/archive"),
            Some(json!({ "archived": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{archived}");

    let (st, plan_created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "planMode": true,
                "title": "WS Plan Mode Check",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{plan_created}");
    let plan_sid = plan_created["session"]["id"]
        .as_str()
        .expect("plan session id")
        .to_string();

    let (st, plan_off) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{plan_sid}"),
            Some(json!({ "planMode": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{plan_off}");

    let mut saw_live_created = false;
    let mut saw_live_updated = false;
    let mut saw_live_archived = false;
    let mut saw_live_plan_created = false;
    let mut saw_live_plan_updated = false;
    let live_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < live_deadline
        && !(saw_live_created
            && saw_live_updated
            && saw_live_archived
            && saw_live_plan_created
            && saw_live_plan_updated)
    {
        let remaining = live_deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("live ws timeout")
            .expect("live ws open")
            .expect("live ws msg");
        if let Message::Text(text) = frame
            && let Ok(parsed) = serde_json::from_str::<Value>(&text)
            && parsed["type"] == "events"
            && let Some(events) = parsed["events"].as_array()
        {
            for ev in events {
                let ev_type = ev["type"].as_str().unwrap_or_default();
                let ev_sid = ev["payload"]["session"]["id"].as_str().unwrap_or_default();
                if ev_type == "session.created" && ev_sid == sid {
                    assert_eq!(ev["payload"]["session"]["autonomy"], "full", "{ev}");
                    assert_eq!(
                        ev["payload"]["session"]["effectiveAutonomy"], "supervised",
                        "{ev}"
                    );
                    saw_live_created = true;
                } else if ev_type == "session.updated"
                    && ev_sid == sid
                    && ev["payload"]["session"]["title"] == "WS Effective Autonomy Renamed"
                {
                    assert_eq!(ev["payload"]["session"]["autonomy"], "full", "{ev}");
                    assert_eq!(
                        ev["payload"]["session"]["effectiveAutonomy"], "supervised",
                        "{ev}"
                    );
                    saw_live_updated = true;
                } else if ev_type == "session.archived" && ev_sid == sid {
                    assert_eq!(
                        ev["payload"]["session"]["effectiveAutonomy"], "supervised",
                        "{ev}"
                    );
                    saw_live_archived = true;
                } else if ev_type == "session.created" && ev_sid == plan_sid {
                    assert_eq!(
                        ev["payload"]["session"]["effectiveAutonomy"], "read_only",
                        "{ev}"
                    );
                    saw_live_plan_created = true;
                } else if ev_type == "session.updated"
                    && ev_sid == plan_sid
                    && ev["payload"]["session"]["planMode"] == false
                {
                    assert_eq!(
                        ev["payload"]["session"]["effectiveAutonomy"], "supervised",
                        "{ev}"
                    );
                    saw_live_plan_updated = true;
                }
            }
        }
    }
    assert!(
        saw_live_created
            && saw_live_updated
            && saw_live_archived
            && saw_live_plan_created
            && saw_live_plan_updated,
        "missing live events: created={saw_live_created} updated={saw_live_updated} archived={saw_live_archived} plan_created={saw_live_plan_created} plan_updated={saw_live_plan_updated}"
    );

    fs::write(fx.root.join("data/settings.json"), "{invalid").expect("corrupt settings");
    let (st, fail_closed_patch) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{plan_sid}"),
            Some(json!({ "title": "WS Fail Closed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fail_closed_patch}");

    let mut saw_fail_closed = false;
    let fail_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < fail_deadline && !saw_fail_closed {
        let remaining = fail_deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("fail-closed ws timeout")
            .expect("fail-closed ws open")
            .expect("fail-closed ws msg");
        if let Message::Text(text) = frame
            && let Ok(parsed) = serde_json::from_str::<Value>(&text)
            && parsed["type"] == "events"
            && let Some(events) = parsed["events"].as_array()
        {
            for ev in events {
                if ev["type"] == "session.updated"
                    && ev["payload"]["session"]["id"] == plan_sid
                    && ev["payload"]["session"]["title"] == "WS Fail Closed"
                {
                    assert_eq!(
                        ev["payload"]["session"]["effectiveAutonomy"], "read_only",
                        "{ev}"
                    );
                    saw_fail_closed = true;
                }
            }
        }
    }
    assert!(saw_fail_closed, "missing fail-closed live session.updated");

    let mut replay_req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("replay ws request");
    replay_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("header"),
    );
    let (mut replay_ws, _) = tokio_tungstenite::connect_async(replay_req)
        .await
        .expect("replay ws connect");
    let _ = replay_ws.next().await.expect("replay hello").expect("ok");
    replay_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": 0 })
                .to_string()
                .into(),
        ))
        .await
        .expect("replay subscribe");

    let mut saw_replay_created = false;
    let mut saw_replay_updated = false;
    let mut saw_replay_archived = false;
    let mut saw_replay_plan_created = false;
    let mut saw_replay_plan_updated = false;
    let mut saw_replay_fail_closed = false;
    let replay_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < replay_deadline
        && !(saw_replay_created
            && saw_replay_updated
            && saw_replay_archived
            && saw_replay_plan_created
            && saw_replay_plan_updated
            && saw_replay_fail_closed)
    {
        let remaining = replay_deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(remaining, replay_ws.next())
            .await
            .expect("replay ws timeout")
            .expect("replay ws open")
            .expect("replay ws msg");
        if let Message::Text(text) = frame
            && let Ok(parsed) = serde_json::from_str::<Value>(&text)
            && parsed["type"] == "events"
            && let Some(events) = parsed["events"].as_array()
        {
            for ev in events {
                let ev_type = ev["type"].as_str().unwrap_or_default();
                let ev_sid = ev["payload"]["session"]["id"].as_str().unwrap_or_default();
                if matches!(
                    ev_type,
                    "session.created" | "session.updated" | "session.archived"
                ) && (ev_sid == sid || ev_sid == plan_sid)
                {
                    assert!(
                        ev["payload"]["session"].get("effectiveAutonomy").is_none(),
                        "replay must not fabricate effectiveAutonomy from current settings/start_meta: {ev}"
                    );
                }
                if ev_type == "session.created" && ev_sid == sid {
                    saw_replay_created = true;
                } else if ev_type == "session.updated"
                    && ev_sid == sid
                    && ev["payload"]["session"]["title"] == "WS Effective Autonomy Renamed"
                {
                    saw_replay_updated = true;
                } else if ev_type == "session.archived" && ev_sid == sid {
                    saw_replay_archived = true;
                } else if ev_type == "session.created" && ev_sid == plan_sid {
                    saw_replay_plan_created = true;
                } else if ev_type == "session.updated"
                    && ev_sid == plan_sid
                    && ev["payload"]["session"]["planMode"] == false
                    && ev["payload"]["session"]["title"] == "WS Plan Mode Check"
                {
                    saw_replay_plan_updated = true;
                } else if ev_type == "session.updated"
                    && ev_sid == plan_sid
                    && ev["payload"]["session"]["title"] == "WS Fail Closed"
                {
                    saw_replay_fail_closed = true;
                }
            }
        }
    }
    assert!(
        saw_replay_created
            && saw_replay_updated
            && saw_replay_archived
            && saw_replay_plan_created
            && saw_replay_plan_updated
            && saw_replay_fail_closed,
        "missing replay events: created={saw_replay_created} updated={saw_replay_updated} archived={saw_replay_archived} plan_created={saw_replay_plan_created} plan_updated={saw_replay_plan_updated} fail_closed={saw_replay_fail_closed}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn atomic_turn_provenance_enriches_live_session_updated_without_window() {
    use af_desk_db::write_sessions::{LastTurnProvenanceWrite, TurnEffortPatch, TurnOrigin};
    use af_desk_server::policy_shadow::{
        TurnProvenance, enrich_session_events_effective_autonomy, last_turn_provenance_key,
        record_last_turn_provenance_db,
    };
    use af_protocol::policy::ElevationGrant;

    let fx = AutonomyPolicyFx::start().await;
    let data_dir = fx.root.join("data");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "autonomy": { "ownerCap": "full", "unattendedCap": "full" }
        }))
        .expect("encode settings"),
    )
    .expect("write settings");

    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Atomic Turn Provenance",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let mobile_token = fx.pair_mobile_standard().await;

    let db = fx.db();
    let seq_before_new = db.head_seq().expect("head seq");
    let (st, mobile_created) = fx
        .req_with_token(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "text": "ATOMIC_NEW_SESSION_TURN",
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mobile_created}");
    let mobile_sid = mobile_created["session"]["id"]
        .as_str()
        .expect("mobile sid")
        .to_string();
    let head_after_new = db.head_seq().expect("head seq after new");
    let mut new_events = db
        .list_events_in_range(seq_before_new, head_after_new, 50)
        .expect("new session events");
    enrich_session_events_effective_autonomy(&db, &data_dir, &mut new_events, false);
    let mobile_updated = new_events
        .iter()
        .find(|ev| {
            ev.event_type == "session.updated"
                && ev.session_id.as_deref() == Some(&mobile_sid)
                && ev.payload["session"]["status"] == "running"
        })
        .expect("mobile running session.updated");
    assert_eq!(
        mobile_updated.payload["session"]["effectiveAutonomy"], "supervised",
        "{}",
        mobile_updated.payload
    );

    let (st, owner_created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "title": "Reused Automation Target",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_created}");
    let reuse_sid = owner_created["session"]["id"]
        .as_str()
        .expect("reuse sid")
        .to_string();
    record_last_turn_provenance_db(
        &db,
        &reuse_sid,
        TurnProvenance {
            grant: ElevationGrant::Owner,
            attended: true,
        },
    )
    .expect("seed stale owner provenance");

    let seq_before_auto = db.head_seq().expect("head seq before auto");
    let auto_key = last_turn_provenance_key(&reuse_sid);
    let auto_val = TurnProvenance::unattended(ElevationGrant::MobileStandard).encode();
    let auto_prov = LastTurnProvenanceWrite {
        key: &auto_key,
        value: &auto_val,
    };
    let turn_res = db
        .append_session_turn_with_model_and_provenance(
            &reuse_sid,
            "message",
            &json!({ "text": "ATOMIC_AUTO_REUSE" }),
            (None, &TurnEffortPatch::default()),
            TurnOrigin::Host,
            &auto_prov,
        )
        .expect("atomic automation turn");
    assert_eq!(turn_res["status"], "running", "{turn_res}");
    let head_after_auto = db.head_seq().expect("head seq after auto");
    let mut auto_events = db
        .list_events_in_range(seq_before_auto, head_after_auto, 50)
        .expect("auto reuse events");
    enrich_session_events_effective_autonomy(&db, &data_dir, &mut auto_events, false);
    let auto_updated = auto_events
        .iter()
        .find(|ev| {
            ev.event_type == "session.updated"
                && ev.session_id.as_deref() == Some(&reuse_sid)
                && ev.payload["session"]["status"] == "running"
        })
        .expect("auto reuse running session.updated");
    assert_eq!(
        auto_updated.payload["session"]["effectiveAutonomy"], "supervised",
        "{}",
        auto_updated.payload
    );

    let (st, rollback_created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "title": "Atomic Rollback Target",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{rollback_created}");
    let rb_sid = rollback_created["session"]["id"]
        .as_str()
        .expect("rb sid")
        .to_string();
    let rb_key = last_turn_provenance_key(&rb_sid);
    db.with_conn(|conn| {
        conn.execute_batch(&format!(
            "CREATE TRIGGER fail_rb_prov_insert
             BEFORE INSERT ON desk_flags
             WHEN NEW.key = '{rb_key}'
             BEGIN
               SELECT RAISE(ABORT, 'simulated prov insert failure');
             END;"
        ))?;
        Ok(())
    })
    .expect("install rollback trigger");
    let rb_val = TurnProvenance::unattended(ElevationGrant::MobileStandard).encode();
    let rb_prov = LastTurnProvenanceWrite {
        key: &rb_key,
        value: &rb_val,
    };
    let (turns_before_rb, events_before_rb): (i64, i64) = db
        .with_conn(|conn| {
            let turns: i64 = conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                [&rb_sid],
                |r| r.get(0),
            )?;
            let events: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1",
                [&rb_sid],
                |r| r.get(0),
            )?;
            Ok((turns, events))
        })
        .expect("count rows before rb");
    let err = db
        .append_session_turn_message_with_provenance(
            &rb_sid,
            "messages",
            &json!({ "text": "SHOULD_ROLL_BACK" }),
            TurnOrigin::Host,
            &rb_prov,
        )
        .expect_err("expected trigger failure to abort tx");
    assert!(
        err.to_string().contains("simulated prov insert failure"),
        "unexpected rollback error: {err}"
    );
    let (turns_after_rb, events_after_rb): (i64, i64) = db
        .with_conn(|conn| {
            let turns: i64 = conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                [&rb_sid],
                |r| r.get(0),
            )?;
            let events: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1",
                [&rb_sid],
                |r| r.get(0),
            )?;
            Ok((turns, events))
        })
        .expect("count rows after rb");
    assert_eq!(turns_after_rb, turns_before_rb, "turn row must roll back");
    assert_eq!(turns_after_rb, 0, "target session must have zero turns");
    assert_eq!(
        events_after_rb, events_before_rb,
        "session events must roll back with failed provenance write"
    );
    assert_eq!(
        db.get_session(&rb_sid).expect("rb session").status,
        "idle",
        "session status must remain idle after rollback"
    );

    fx.shutdown().await;
}
