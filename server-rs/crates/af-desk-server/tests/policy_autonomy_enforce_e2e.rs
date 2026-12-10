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
MCP_JSON=""
PREV=""
for arg in "$@"; do
  if [ "$PREV" = "--mcp-config" ] && [ -f "$arg" ]; then
    MCP_JSON=$(tr '\n' ' ' < "$arg")
  fi
  PREV="$arg"
done
printf 'ARGS=%s | MCP=%s\n' "$*" "$MCP_JSON" >> "__LOG__"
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
        fs::read_to_string(&self.invoke_log)
            .map(|s| {
                s.lines()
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

    let lines = fx.invocation_lines();
    let auto_line = lines.last().expect("auto invocation");
    assert!(
        auto_line.contains("--permission-mode dontAsk")
            || auto_line.contains("--permission-mode=dontAsk"),
        "unattended automation must reject prompts: {auto_line}"
    );
    assert!(
        !auto_line.contains("--dangerously-skip-permissions"),
        "automation must not receive bypass flag: {auto_line}"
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
    assert_eq!(mobile_patch["autonomy"], "supervised", "{mobile_patch}");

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
    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET autonomy = 'full', started_by = ?1, start_meta = NULL WHERE id = ?2",
                af_desk_db::rusqlite::params![
                    r#"{"kind":"automation","automationId":"legacy-auto-1"}"#,
                    &legacy_sid
                ],
            )?;
            Ok(())
        })
        .expect("seed legacy automation row");

    let (st, legacy_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{legacy_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_LEGACY_READ_TIME_CLAMP" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{legacy_msg}");
    fx.wait_session_turns(&legacy_sid, 1).await;
    let legacy_line = fx.invocation_lines().pop().expect("legacy invocation");
    assert!(
        legacy_line.contains("--permission-mode dontAsk")
            || legacy_line.contains("--permission-mode=dontAsk"),
        "legacy automation row must enforce unattended dontAsk at read time: {legacy_line}"
    );
    assert!(
        !legacy_line.contains("--dangerously-skip-permissions"),
        "legacy automation row must not bypass at read time: {legacy_line}"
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
    assert_eq!(bb_claude_detail["session"]["autonomy"], "auto");
    let bb_claude_line = fx.invocation_lines().pop().expect("bb claude invocation");
    assert!(
        !bb_claude_line.contains("--dangerously-skip-permissions"),
        "blackbox claude must not receive bypass flag: {bb_claude_line}"
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "blackboxModels": ["codex:gpt-5.4"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bb_codex) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4",
                "autonomy": "full",
                "cwd": fx.repo.display().to_string(),
                "text": "PR7_BLACKBOX_CODEX",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bb_codex}");
    let bb_codex_sid = bb_codex["session"]["id"].as_str().expect("bb codex sid");
    let bb_codex_detail = fx.wait_session_turns(bb_codex_sid, 1).await;
    assert_eq!(bb_codex_detail["session"]["autonomy"], "auto");
    let bb_codex_line = fx.invocation_lines().pop().expect("bb codex invocation");
    assert!(
        !bb_codex_line.contains("--dangerously-bypass-approvals-and-sandbox"),
        "blackbox codex must not receive bypass flag: {bb_codex_line}"
    );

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
    assert_eq!(capped_detail["session"]["autonomy"], "supervised");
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

    let (st, forked) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{capped_sid}/fork"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{forked}");
    let fork_sid = forked["session"]["id"].as_str().expect("fork sid");
    assert_eq!(forked["session"]["autonomy"], "supervised", "{forked}");
    let (st, fork_msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{fork_sid}/messages"),
            Some(json!({ "input": { "text": "PR7_FORK_PARENT_CAP" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fork_msg}");
    fx.wait_session_turns(fork_sid, 1).await;
    let fork_line = fx.invocation_lines().pop().expect("fork invocation");
    assert!(
        !fork_line.contains("--dangerously-skip-permissions"),
        "forked child of supervised parent must not bypass: {fork_line}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn external_mcp_follows_p6_policy_across_unattended_auto_full_and_supervised() {
    let fx = AutonomyPolicyFx::start().await;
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
        "unattended turn must not attach external MCP servers: {unattended_line}"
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
    fx.wait_session_turns(full_sess["session"]["id"].as_str().expect("sid"), 1)
        .await;
    let full_line = fx.invocation_lines().pop().expect("full line");
    assert!(
        full_line.contains("ext-pr7-ro"),
        "read_only external MCP should attach in full session: {full_line}"
    );
    assert!(
        !full_line.contains("ext-pr7-mut"),
        "mutating external MCP must not auto-attach without approval in full session: {full_line}"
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
        auto_line.contains("ext-pr7-ro"),
        "read_only external MCP should attach in auto session: {auto_line}"
    );
    assert!(
        !auto_line.contains("ext-pr7-mut"),
        "mutating external MCP must not auto-attach without approval in auto session: {auto_line}"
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
        "supervised interactive session should attach both external MCP servers: {sup_line}"
    );

    fx.shutdown().await;
}
