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

const TOKEN: &str = "n02-contract-replay-token-0123456789";
const POLL_TIMEOUT: Duration = Duration::from_secs(10);

struct ProviderPolicyFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    repo: PathBuf,
    invoke_log: PathBuf,
}

impl ProviderPolicyFx {
    async fn start(script_body: &str) -> Self {
        Self::start_with_settings(script_body, None).await
    }

    async fn start_with_settings(script_body: &str, initial_settings: Option<Value>) -> Self {
        let root =
            std::env::temp_dir().join(format!("af-n02-contract-replay-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let repo = root.join("repo");
        let home = root.join("home");
        let discovery_bin = root.join("discovery-bin");
        for dir in [&data, &lock, &repo, &home, &discovery_bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        if let Some(settings) = initial_settings {
            fs::write(
                data.join("settings.json"),
                serde_json::to_vec_pretty(&settings).expect("encode initial settings"),
            )
            .expect("write initial settings.json");
        }
        fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        fs::write(repo.join("README.md"), "# N02 contract E2E\n").expect("write readme");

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
            version: "n02-contract-replay".into(),
            instance_id: "n02-contract-replay".into(),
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
            &script_body.replace("__LOG__", &invoke_log.display().to_string()),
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
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {bearer}"))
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

    async fn wait_session_terminal(&self, sid: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            if st == StatusCode::OK
                && let Some(turns) = body.get("turns").and_then(Value::as_array)
                && let Some(last) = turns.last()
                && matches!(
                    last["status"].as_str(),
                    Some("completed" | "failed" | "interrupted")
                )
            {
                let state = self.srv.as_ref().expect("running server").batch3_state();
                let session_lock = state.session_lock(sid);
                let has_live_runner = {
                    let _guard = tokio::time::timeout_at(
                        tokio::time::Instant::from_std(deadline),
                        session_lock.lock(),
                    )
                    .await
                    .expect("session lock did not release after terminal turn");
                    state
                        .session
                        .active_turns
                        .lock()
                        .expect("active_turns lock")
                        .contains_key(sid)
                };
                if !has_live_runner && !self.db().has_active_session_turn(sid).expect("active turn")
                {
                    return body;
                }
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

impl Drop for ProviderPolicyFx {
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

const DEFAULT_FAKE_SCRIPT: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
case "$*" in *--input-format*) IFS= read -r af_stdin ;; *) af_stdin= ;; esac
printf '%s %s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" "$(printf '%s' "$af_stdin" | tr '\n' ' ')" >> "__LOG__"
case "$*" in
  *"--model unsupported-codex-model"*|*"-m unsupported-codex-model"*)
    printf '%s\n' "The 'unsupported-codex-model' model is not supported when using Codex." >&2
    exit 1
    ;;
  *"--model claude-opus-4-6"*)
    printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"seven_day_opus","status":"rejected","resetsAt":"2099-01-01T00:00:00Z"}}'
    printf '%s\n' '{"type":"result","is_error":true,"result":"You have hit your limit · resets 2099-01-01T00:00:00Z"}'
    exit 0
    ;;
esac
case "$*" in
  *"exec"*)
    printf '%s\n' '{"type":"thread.started","thread_id":"codex-th-1"}'
    printf '%s\n' '{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"codex ok"}}'
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
    ;;
  *)
    printf '%s\n' '{"type":"result","result":"claude ok","session_id":"claude-s-1"}'
    ;;
esac
exit 0
"#;

fn session_count(fx: &ProviderPolicyFx) -> usize {
    fx.db()
        .with_conn(|c| {
            c.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                .map_err(Into::into)
        })
        .expect("count sessions") as usize
}

fn turn_count(fx: &ProviderPolicyFx) -> usize {
    fx.db()
        .with_conn(|c| {
            c.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get::<_, i64>(0))
                .map_err(Into::into)
        })
        .expect("count turns") as usize
}

async fn create_claude_account(fx: &ProviderPolicyFx, id: &str) {
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "claude",
                "label": "N02 Claude Account",
                "authMode": "subscription_cli"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
}

async fn start_session(
    fx: &ProviderPolicyFx,
    provider: &str,
    account: Option<&str>,
    text: &str,
) -> (StatusCode, Value) {
    let mut body = json!({
        "provider": provider,
        "text": text,
        "cwd": fx.repo.display().to_string()
    });
    if let Some(acc) = account {
        body["accountId"] = json!(acc);
    }
    fx.req(Method::POST, "/api/sessions", Some(body)).await
}

#[derive(Debug, PartialEq, Eq)]
struct ReplayOutcome {
    status: StatusCode,
    code: Option<String>,
    spawns: usize,
    sessions: usize,
    turns: usize,
}

async fn replay(
    fx: &ProviderPolicyFx,
    provider: &str,
    account: Option<&str>,
    text: &str,
) -> ReplayOutcome {
    let spawns_before = fx.invocation_lines().len();
    let sessions_before = session_count(fx);
    let turns_before = turn_count(fx);
    let (status, body) = start_session(fx, provider, account, text).await;
    if status == StatusCode::CREATED {
        let sid = body["sessionId"].as_str().expect("sid");
        let settled = fx.wait_session_terminal(sid).await;
        assert_eq!(settled["turns"][0]["status"], "completed", "{settled}");
    }
    ReplayOutcome {
        status,
        code: body["error"]["code"].as_str().map(ToString::to_string),
        spawns: fx.invocation_lines().len() - spawns_before,
        sessions: session_count(fx) - sessions_before,
        turns: turn_count(fx) - turns_before,
    }
}

fn denied(status: StatusCode, code: &str) -> ReplayOutcome {
    ReplayOutcome {
        status,
        code: Some(code.to_string()),
        spawns: 0,
        sessions: 0,
        turns: 0,
    }
}

fn allowed() -> ReplayOutcome {
    ReplayOutcome {
        status: StatusCode::CREATED,
        code: None,
        spawns: 1,
        sessions: 1,
        turns: 1,
    }
}

#[tokio::test]
async fn n02_session_start_replays_same_request_across_providers_with_contract_codes_and_zero_side_effects()
 {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-claude").await;

    assert_eq!(
        replay(&fx, "claude", Some("acc-n02-claude"), "N02_SAME_REQUEST").await,
        allowed()
    );
    assert_eq!(
        replay(&fx, "codex", Some("acc-n02-claude"), "N02_SAME_REQUEST").await,
        denied(StatusCode::FORBIDDEN, "credential_forwarding_forbidden")
    );
    assert_eq!(
        replay(&fx, "agy", Some("acc-n02-claude"), "N02_SAME_REQUEST").await,
        denied(StatusCode::FORBIDDEN, "credential_forwarding_forbidden")
    );
    assert_eq!(
        replay(&fx, "codex", None, "N02_SAME_REQUEST").await,
        allowed()
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": ["codex"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        replay(&fx, "codex", Some("acc-n02-claude"), "N02_SAME_REQUEST").await,
        denied(StatusCode::CONFLICT, "provider_disabled")
    );
    assert_eq!(
        replay(&fx, "codex", None, "N02_SAME_REQUEST").await,
        denied(StatusCode::CONFLICT, "provider_disabled")
    );
    assert_eq!(
        replay(&fx, "claude", Some("acc-n02-claude"), "N02_SAME_REQUEST").await,
        allowed()
    );

    let lines = fx.invocation_lines();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines.iter().all(|l| l.contains("N02_SAME_REQUEST")),
        "{lines:?}"
    );
    fx.shutdown().await;
}

#[tokio::test]
async fn n02_policy_evaluate_matches_execution_for_contract_violation_and_conforming_swap() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-eval").await;

    let (st, conforming) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({"provider":"claude","surface":"session","accountId":"acc-n02-eval"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{conforming}");
    assert_eq!(conforming["allowed"], true, "{conforming}");

    let (st, swapped) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({"provider":"codex","surface":"session","accountId":"acc-n02-eval"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{swapped}");
    assert_eq!(swapped["allowed"], false, "{swapped}");
    assert_eq!(
        swapped["code"], "credential_forwarding_forbidden",
        "{swapped}"
    );

    let (st, blocked) = start_session(&fx, "codex", Some("acc-n02-eval"), "N02_EVAL_MATCH").await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{blocked}");
    assert_eq!(swapped["code"], blocked["error"]["code"]);
    assert_eq!(fx.invocation_lines().len(), 0);
    fx.shutdown().await;
}

#[tokio::test]
async fn n02_provider_switch_then_follow_up_turn_is_rejected_before_spawn_and_conforming_switch_runs()
 {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-switch").await;

    let (st, created) =
        start_session(&fx, "claude", Some("acc-n02-switch"), "N02_SWITCH_FIRST").await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    fx.wait_session_terminal(&sid).await;
    assert_eq!(fx.invocation_lines().len(), 1);

    let (st, patched) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "codex", "model": null })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{patched}");
    assert_eq!(patched["error"]["code"], "model_not_allowed", "{patched}");
    force_stale_provider(&fx, &sid, "codex");
    let session_after_patch = fx.db().get_session(&sid).expect("session");
    assert_eq!(session_after_patch.provider, "codex");
    assert_eq!(
        session_after_patch.account_id.as_deref(),
        Some("acc-n02-switch")
    );

    let turns_before = turn_count(&fx);
    let (st, denied_body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "N02_SWITCH_FOLLOW_UP" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied_body}");
    assert_eq!(
        denied_body["error"]["code"], "credential_forwarding_forbidden",
        "{denied_body}"
    );
    assert_eq!(fx.invocation_lines().len(), 1);
    assert_eq!(turn_count(&fx), turns_before);

    let (st, patched) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "claude", "model": null })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    let (st, accepted) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "N02_SWITCH_BACK" })),
        )
        .await;
    assert!(st.is_success(), "{st} {accepted}");
    let deadline = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_lines().len() < 2 {
        assert!(Instant::now() < deadline, "conforming switch did not spawn");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert_eq!(turn_count(&fx), turns_before + 1);
    fx.shutdown().await;
}

#[tokio::test]
async fn n02_follow_up_turn_claiming_another_parent_is_rejected_before_spawn() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-parent").await;

    let (st, created) =
        start_session(&fx, "claude", Some("acc-n02-parent"), "N02_PARENT_FIRST").await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    fx.wait_session_terminal(&sid).await;
    assert_eq!(fx.invocation_lines().len(), 1);

    let turns_before = turn_count(&fx);
    let (st, denied_body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "N02_PARENT_CLAIM", "parentSessionId": "n02-other-parent" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied_body}");
    assert_eq!(
        denied_body["error"]["code"], "permission_escalation_denied",
        "{denied_body}"
    );
    assert_eq!(fx.invocation_lines().len(), 1);
    assert_eq!(turn_count(&fx), turns_before);

    let (st, queued) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/queue"),
            Some(json!({
                "input": { "text": "N02_PARENT_QUEUED", "parentSessionId": "n02-other-parent" },
                "sender": "human"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{queued}");
    let qid = queued["message"]["id"].as_str().expect("qid").to_string();
    let (st, send_now) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/queue/{qid}/send-now"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{send_now}");
    assert_eq!(
        send_now["error"]["code"], "permission_escalation_denied",
        "{send_now}"
    );
    assert_eq!(fx.invocation_lines().len(), 1);
    assert_eq!(turn_count(&fx), turns_before);

    let (st, accepted) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "N02_PARENT_OWN" })),
        )
        .await;
    assert!(st.is_success(), "{st} {accepted}");
    let deadline = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_lines().len() < 2 {
        assert!(Instant::now() < deadline, "own follow-up did not spawn");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert_eq!(turn_count(&fx), turns_before + 1);
    fx.shutdown().await;
}

#[tokio::test]
async fn n02_model_selection_switch_without_account_drops_previous_account_and_runs() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-select").await;

    let (st, created) =
        start_session(&fx, "claude", Some("acc-n02-select"), "N02_SELECT_FIRST").await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    fx.wait_session_terminal(&sid).await;
    assert_eq!(fx.invocation_lines().len(), 1);

    let turns_before = turn_count(&fx);
    let (st, accepted) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({
                "text": "N02_SELECT_SWITCH",
                "modelSelection": { "provider": "codex", "model": "default" }
            })),
        )
        .await;
    assert!(st.is_success(), "{st} {accepted}");
    let deadline = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_lines().len() < 2 {
        assert!(Instant::now() < deadline, "switched turn did not spawn");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert_eq!(turn_count(&fx), turns_before + 1);
    let session = fx.db().get_session(&sid).expect("session");
    assert_eq!(session.provider, "codex");
    assert_eq!(session.account_id, None);
    fx.shutdown().await;
}

async fn enqueue(fx: &ProviderPolicyFx, sid: &str, input: Value) -> String {
    let (st, queued) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/queue"),
            Some(json!({ "input": input, "sender": "human" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{queued}");
    queued["message"]["id"].as_str().expect("qid").to_string()
}

#[tokio::test]
async fn n02_send_now_reports_order_2a_before_model_allowlist() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-order").await;
    let (st, created) =
        start_session(&fx, "claude", Some("acc-n02-order"), "N02_ORDER_FIRST").await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    fx.wait_session_terminal(&sid).await;

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "allowlist": [
                { "provider": "claude", "model": "claude-haiku-4-5", "account": "acc-n02-order" }
            ] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let turns_before = turn_count(&fx);
    let claimed = enqueue(
        &fx,
        &sid,
        json!({ "text": "N02_ORDER_CLAIM", "parentSessionId": "n02-other-parent" }),
    )
    .await;
    let (st, body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/queue/{claimed}/send-now"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"]["code"], "permission_escalation_denied",
        "{body}"
    );

    let plain = enqueue(&fx, &sid, json!({ "text": "N02_ORDER_PLAIN" })).await;
    let (st, body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/queue/{plain}/send-now"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "model_not_allowed", "{body}");
    assert_eq!(fx.invocation_lines().len(), 1);
    assert_eq!(turn_count(&fx), turns_before);
    fx.shutdown().await;
}

fn turn_status(db: &DeskDb, turn_id: &str) -> String {
    db.with_conn(|conn| {
        Ok(
            conn.query_row("SELECT status FROM turns WHERE id = ?1", [turn_id], |row| {
                row.get::<_, String>(0)
            })?,
        )
    })
    .expect("turn status")
}

fn turn_error(db: &DeskDb, turn_id: &str) -> Value {
    let raw = db
        .with_conn(|conn| {
            Ok(
                conn.query_row("SELECT error FROM turns WHERE id = ?1", [turn_id], |row| {
                    row.get::<_, Option<String>>(0)
                })?,
            )
        })
        .expect("turn error")
        .expect("turn error json");
    serde_json::from_str(&raw).expect("parse turn error json")
}

#[tokio::test]
async fn n02_resume_recovery_contract_denial_closes_the_orphaned_queued_turn() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-recover").await;
    let (st, created) =
        start_session(&fx, "claude", Some("acc-n02-recover"), "N02_RECOVER_FIRST").await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    fx.wait_session_terminal(&sid).await;

    let (st, patched) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "codex", "model": null })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{patched}");
    assert_eq!(patched["error"]["code"], "model_not_allowed", "{patched}");
    force_stale_provider(&fx, &sid, "codex");

    let db = fx.db();
    let queued = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "input": { "text": "N02_RECOVER_QUEUED" } }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("append queued turn");
    let q_tid = queued["turnId"].as_str().expect("turn id").to_string();
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'queued' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&sid, &q_tid],
        )?;
        tx.execute(
            "UPDATE sessions SET status = 'interrupted' WHERE id = ?1",
            af_desk_db::rusqlite::params![&sid],
        )?;
        Ok(())
    })
    .expect("orphan queued turn");
    let prov = af_desk_server::policy_shadow::TurnProvenance::for_actor("owner");
    af_desk_server::policy_shadow::park_queued_turn_provenance_db(&db, &sid, &q_tid, prov)
        .expect("park provenance");

    let (st, body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/resume-recovery"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"]["code"], "credential_forwarding_forbidden",
        "{body}"
    );
    assert_eq!(turn_status(&db, &q_tid), "failed");
    let err = turn_error(&db, &q_tid);
    assert_eq!(err["code"], "credential_forwarding_forbidden", "{err}");
    assert_eq!(err["retryable"], false, "{err}");
    assert_eq!(
        af_desk_server::policy_shadow::peek_queued_turn_provenance_db(&db, &sid, &q_tid),
        None
    );
    assert!(!db.has_active_session_turn(&sid).expect("active turn"));
    assert_eq!(fx.invocation_lines().len(), 1);
    fx.shutdown().await;
}

#[tokio::test]
async fn n02_resume_recovery_contract_denial_keeps_provenance_when_fail_write_errors() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    create_claude_account(&fx, "acc-n02-recover-err").await;
    let (st, created) = start_session(
        &fx,
        "claude",
        Some("acc-n02-recover-err"),
        "N02_RECOVER_ERR",
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    fx.wait_session_terminal(&sid).await;
    force_stale_provider(&fx, &sid, "codex");

    let db = fx.db();
    let queued = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "input": { "text": "N02_RECOVER_ERR_QUEUED" } }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("append queued turn");
    let q_tid = queued["turnId"].as_str().expect("turn id").to_string();
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'queued' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&sid, &q_tid],
        )?;
        tx.execute(
            "UPDATE sessions SET status = 'interrupted' WHERE id = ?1",
            af_desk_db::rusqlite::params![&sid],
        )?;
        tx.execute_batch(
            "CREATE TRIGGER n02_block_turn_fail \
             BEFORE UPDATE ON turns \
             WHEN NEW.status = 'failed' \
             BEGIN \
                 SELECT RAISE(ABORT, 'simulated fail_session_turn write failure'); \
             END;",
        )?;
        Ok(())
    })
    .expect("orphan queued turn with trigger");
    let prov = af_desk_server::policy_shadow::TurnProvenance::for_actor("owner");
    af_desk_server::policy_shadow::park_queued_turn_provenance_db(&db, &sid, &q_tid, prov)
        .expect("park provenance");

    let (st, body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/resume-recovery"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(turn_status(&db, &q_tid), "queued");
    assert_eq!(
        af_desk_server::policy_shadow::peek_queued_turn_provenance_db(&db, &sid, &q_tid),
        Some(prov)
    );
    assert_eq!(fx.invocation_lines().len(), 1);

    db.with_write_tx(|tx| {
        tx.execute_batch("DROP TRIGGER n02_block_turn_fail;")?;
        Ok(())
    })
    .expect("drop fail trigger");

    let (st, body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/resume-recovery"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"]["code"], "credential_forwarding_forbidden",
        "{body}"
    );
    assert_eq!(turn_status(&db, &q_tid), "failed");
    let err = turn_error(&db, &q_tid);
    assert_eq!(err["code"], "credential_forwarding_forbidden", "{err}");
    assert_eq!(err["retryable"], false, "{err}");
    assert_eq!(
        af_desk_server::policy_shadow::peek_queued_turn_provenance_db(&db, &sid, &q_tid),
        None
    );
    assert!(!db.has_active_session_turn(&sid).expect("active turn"));
    assert_eq!(fx.invocation_lines().len(), 1);
    fx.shutdown().await;
}

fn force_stale_provider(fx: &ProviderPolicyFx, sid: &str, provider: &str) {
    fx.db()
        .with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET provider = ?2, model = NULL WHERE id = ?1",
                af_desk_db::rusqlite::params![sid, provider],
            )?;
            Ok(())
        })
        .expect("force stale provider");
}
