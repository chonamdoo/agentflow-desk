#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use chrono::Utc;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "usage-initiator-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(20);

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root =
            std::env::temp_dir().join(format!("af-usage-initiator-{}", uuid::Uuid::new_v4()));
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
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "usage-initiator-e2e".to_string(),
                instance_id: "usage-initiator-e2e".to_string(),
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
        write_fake_cli(&cli);
        server.set_test_provider_bin(Some(cli));
        Self { server, root }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.request_as(Some(TOKEN), method, path, body).await
    }

    async fn request_as(
        &self,
        token: Option<&str>,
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
            .header("host", format!("127.0.0.1:{port}"));
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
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
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn wait_usage_turns(&self, session_id: &str, min_turns: i64) {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, usage) = self
                    .request(
                        Method::GET,
                        &format!("/api/usage/sessions/{session_id}"),
                        None,
                    )
                    .await;
                if st == StatusCode::OK && usage["turns"].as_i64().unwrap_or(0) >= min_turns {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("usage rows for {session_id}"));
    }

    fn ledger_kinds(&self) -> BTreeMap<String, String> {
        let conn =
            af_desk_db::rusqlite::Connection::open(self.root.join("data").join("agentflow.db"))
                .expect("open ledger db");
        let mut stmt = conn
            .prepare("SELECT session_id, initiator_kind FROM usage_ledger ORDER BY session_id")
            .expect("prepare");
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .expect("query")
            .map(|row| row.expect("row"))
            .collect()
    }

    fn session_initiators(&self) -> BTreeMap<String, (String, String)> {
        let conn =
            af_desk_db::rusqlite::Connection::open(self.root.join("data").join("agentflow.db"))
                .expect("open db");
        let mut stmt = conn
            .prepare("SELECT id, role, initiator_kind FROM sessions")
            .expect("prepare");
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, String>(1)?, r.get::<_, String>(2)?),
            ))
        })
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
    }

    fn new_session_initiators(
        &self,
        before: &BTreeMap<String, (String, String)>,
    ) -> Vec<(String, String)> {
        self.session_initiators()
            .into_iter()
            .filter(|(id, _)| !before.contains_key(id))
            .map(|(_, v)| v)
            .collect()
    }

    fn ledger_kind_sets(&self) -> BTreeMap<String, BTreeSet<String>> {
        let conn =
            af_desk_db::rusqlite::Connection::open(self.root.join("data").join("agentflow.db"))
                .expect("open ledger db");
        let mut stmt = conn
            .prepare("SELECT session_id, initiator_kind FROM usage_ledger")
            .expect("prepare");
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for row in stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .expect("query")
        {
            let (sid, kind) = row.expect("row");
            out.entry(sid).or_default().insert(kind);
        }
        out
    }

    async fn pair_mobile_standard(&self) -> String {
        let (st, issued) = self
            .request(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{issued}");
        let (st, exchanged) = self
            .request_as(
                None,
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": issued["code"],
                    "env": issued["environmentId"],
                    "deviceId": "initiator-mobile-device",
                    "deviceName": "Initiator Mobile",
                    "platform": "android"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("mobile sessionToken")
            .to_string()
    }

    async fn create_bot(&self, bot_id: &str, execution_mode: &str) {
        let (status, bot) = self
            .request(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": bot_id,
                    "agentHarness": "codex",
                    "model": "gpt-5.4",
                    "executionMode": execution_mode
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{bot}");
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_fake_cli(path: &Path) {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
case "$*" in
  *--output-format\ stream-json*|*--output-format\ json*)
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"claude-init-1","result":"initiator ok","total_cost_usd":0.01,"usage":{"input_tokens":100,"output_tokens":20}}'
    ;;
  *exec*)
    printf '%s\n' '{"type":"thread.started","thread_id":"codex-init-1"}'
    printf '%s\n' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"initiator ok"}}'
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":200,"cached_input_tokens":0,"output_tokens":30,"reasoning_output_tokens":0}}'
    ;;
  *)
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"initiator ok","usage":{"input_tokens":1,"output_tokens":1}}'
    ;;
esac
"#;
    fs::write(path, script).expect("write fake cli");
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

fn bucket_turns(body: &Value, field: &str, key: &str) -> i64 {
    body[field]
        .as_array()
        .unwrap_or_else(|| panic!("{field} array: {body}"))
        .iter()
        .find(|b| b["key"] == key)
        .and_then(|b| b["totals"]["turns"].as_i64())
        .unwrap_or(0)
}

#[tokio::test]
async fn session_bot_room_and_automation_starts_record_initiator_kind_over_http() {
    let fx = Fixture::start().await;
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let (status, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "InitiatorProj", "path": repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (status, owner_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "input": { "text": "owner-start" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{owner_sess}");
    let owner_sid = owner_sess["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&owner_sid, 1).await;

    let (status, agent_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "model": "claude-sonnet-5-5",
                "startedBy": { "kind": "orchestrator" },
                "input": { "text": "agent-start" },
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{agent_sess}");
    let agent_sid = agent_sess["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&agent_sid, 1).await;

    let (status, bot) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "initiator-bot",
                "slug": "initiator-bot",
                "displayName": "Initiator Bot",
                "agentHarness": "codex",
                "model": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{bot}");
    let (status, bot_msg) = fx
        .request(
            Method::POST,
            "/api/bots/initiator-bot/messages",
            Some(json!({ "content": "bot-direct" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{bot_msg}");
    fx.wait_usage_turns("bot:initiator-bot", 1).await;

    let (status, room) = fx
        .request(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-initiator-1",
                "name": "Initiator Room",
                "mode": "pipeline",
                "memberBotIds": ["initiator-bot"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");
    let (status, _) = fx
        .request(
            Method::POST,
            "/api/rooms/room-initiator-1/messages",
            Some(json!({ "content": "@initiator-bot room-topic" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    fx.wait_usage_turns("room:room-initiator-1", 1).await;

    let (status, imported) = fx
        .request(
            Method::POST,
            "/api/automations/import",
            Some(json!({
                "automations": [{
                    "name": "Initiator Check",
                    "enabled": true,
                    "trigger": { "type": "cron", "cron": "0 0 1 1 *" },
                    "action": { "type": "prompt", "prompt": "automation-start" },
                    "target": { "projectId": project_id }
                }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    let auto_id = imported["imported"][0]["id"]
        .as_str()
        .expect("automation id")
        .to_string();
    let (status, run) = fx
        .request(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({ "projectId": project_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let auto_sid = run["sessionId"]
        .as_str()
        .expect("automation sid")
        .to_string();
    fx.wait_usage_turns(&auto_sid, 1).await;

    let kinds = fx.ledger_kinds();
    assert_eq!(
        kinds.get(&owner_sid).map(String::as_str),
        Some("owner"),
        "{kinds:?}"
    );
    assert_eq!(
        kinds.get(&agent_sid).map(String::as_str),
        Some("agent"),
        "{kinds:?}"
    );
    assert_eq!(
        kinds.get("bot:initiator-bot").map(String::as_str),
        Some("owner"),
        "{kinds:?}"
    );
    assert_eq!(
        kinds.get("room:room-initiator-1").map(String::as_str),
        Some("owner"),
        "{kinds:?}"
    );
    assert_eq!(
        kinds.get(&auto_sid).map(String::as_str),
        Some("automation"),
        "{kinds:?}"
    );

    let (status, report) = fx
        .request(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(
        bucket_turns(&report, "byInitiatorKind", "owner"),
        3,
        "{report}"
    );
    assert_eq!(
        bucket_turns(&report, "byInitiatorKind", "agent"),
        1,
        "{report}"
    );
    assert_eq!(
        bucket_turns(&report, "byInitiatorKind", "automation"),
        1,
        "{report}"
    );
    assert_eq!(
        bucket_turns(&report, "byInitiatorKind", "unknown"),
        0,
        "{report}"
    );
    let bucket_sum: i64 = report["byInitiatorKind"]
        .as_array()
        .expect("byInitiatorKind")
        .iter()
        .filter_map(|b| b["totals"]["turns"].as_i64())
        .sum();
    assert_eq!(
        Some(bucket_sum),
        report["totals"]["turns"].as_i64(),
        "{report}"
    );

    let (status, breakdown) = fx
        .request(
            Method::POST,
            "/api/usage/breakdown",
            Some(json!({ "groupBy": "initiator_kind", "from": today, "to": today })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{breakdown}");
    assert_eq!(breakdown["groupBy"], "initiator_kind");
    assert_eq!(
        bucket_turns(&breakdown, "buckets", "owner"),
        3,
        "{breakdown}"
    );
    assert_eq!(
        bucket_turns(&breakdown, "buckets", "agent"),
        1,
        "{breakdown}"
    );
    assert_eq!(
        bucket_turns(&breakdown, "buckets", "automation"),
        1,
        "{breakdown}"
    );

    let (status, breakdown_alias) = fx
        .request(
            Method::POST,
            "/api/usage/breakdown",
            Some(json!({ "groupBy": "by_initiator_kind", "from": today, "to": today })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{breakdown_alias}");
    assert_eq!(
        bucket_turns(&breakdown_alias, "buckets", "owner"),
        3,
        "{breakdown_alias}"
    );
    assert_eq!(
        bucket_turns(&breakdown_alias, "buckets", "agent"),
        1,
        "{breakdown_alias}"
    );
    assert_eq!(
        bucket_turns(&breakdown_alias, "buckets", "automation"),
        1,
        "{breakdown_alias}"
    );

    fx.finish().await;
}

fn kinds_of(sets: &BTreeMap<String, BTreeSet<String>>, sid: &str) -> Vec<String> {
    sets.get(sid)
        .unwrap_or_else(|| panic!("no ledger rows for {sid}: {sets:?}"))
        .iter()
        .cloned()
        .collect()
}

#[tokio::test]
async fn initiator_follows_the_starter_not_the_effective_grant_over_http() {
    let fx = Fixture::start().await;
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let cwd = repo_dir.display().to_string();
    let mobile = fx.pair_mobile_standard().await;

    let (status, mobile_sess) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            "/api/sessions",
            Some(json!({ "provider": "claude", "cwd": cwd, "text": "mobile-start" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{mobile_sess}");
    let mobile_sid = mobile_sess["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&mobile_sid, 1).await;
    let (status, patched) = fx
        .request(
            Method::PATCH,
            &format!("/api/sessions/{mobile_sid}"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    let (status, follow) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{mobile_sid}/messages"),
            Some(json!({ "text": "owner-follow-up" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{follow}");
    fx.wait_usage_turns(&mobile_sid, 2).await;

    let (status, owner_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({ "provider": "claude", "cwd": cwd, "text": "owner-start" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{owner_sess}");
    let owner_sid = owner_sess["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&owner_sid, 1).await;
    let (status, patched) = fx
        .request_as(
            Some(&mobile),
            Method::PATCH,
            &format!("/api/sessions/{owner_sid}"),
            Some(json!({ "autonomy": "supervised" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    let (status, follow) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{owner_sid}/messages"),
            Some(json!({ "text": "owner-after-mobile-patch" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{follow}");
    fx.wait_usage_turns(&owner_sid, 2).await;

    let (status, mobile_side) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            &format!("/api/sessions/{owner_sid}/side-chat"),
            Some(json!({ "question": "mobile side question" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{mobile_side}");
    let mobile_side_sid = mobile_side["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&mobile_side_sid, 1).await;
    let (status, owner_side) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{owner_sid}/side-chat"),
            Some(json!({ "question": "owner side question" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{owner_side}");
    let owner_side_sid = owner_side["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&owner_side_sid, 1).await;

    fx.create_bot("handoff-bot", "single_pass").await;
    let (status, agent_sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "cwd": cwd,
                "startedBy": { "kind": "orchestrator" },
                "text": "@handoff-bot check the handoff"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{agent_sess}");
    let agent_sid = agent_sess["sessionId"].as_str().expect("sid").to_string();
    fx.wait_usage_turns(&agent_sid, 1).await;

    fx.create_bot("deleg-host", "single_pass").await;
    fx.create_bot("deleg-target", "single_pass").await;
    let (status, delegated) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            "/api/bots/deleg-host/messages",
            Some(json!({ "content": "@deleg-target delegate the check", "clientMessageId": "deleg-1" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{delegated}");
    fx.wait_usage_turns("bot:deleg-target", 1).await;
    fx.wait_usage_turns("bot:deleg-host", 1).await;

    for (bot_id, token) in [
        ("routine-bot", TOKEN),
        ("mobile-routine-bot", mobile.as_str()),
    ] {
        fx.create_bot(bot_id, "single_pass").await;
        let (status, routine) = fx
            .request(
                Method::POST,
                &format!("/api/bots/{bot_id}/routines"),
                Some(json!({
                    "routineId": "rt-initiator",
                    "name": "Initiator Routine",
                    "prompt": "routine check",
                    "scheduleType": "interval",
                    "intervalSeconds": 3600
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{routine}");
        let (status, run) = fx
            .request_as(
                Some(token),
                Method::POST,
                &format!("/api/bots/{bot_id}/routines/rt-initiator/run"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{run}");
        fx.wait_usage_turns(&format!("bot:{bot_id}"), 1).await;
    }

    fx.create_bot("drill-bot", "rewrite_and_execute").await;
    let (status, room) = fx
        .request(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-drill-1",
                "name": "Drill Room",
                "mode": "pipeline",
                "memberBotIds": ["drill-bot"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");
    let (status, _) = fx
        .request(
            Method::POST,
            "/api/rooms/room-drill-1/messages",
            Some(json!({ "content": "@drill-bot drill-topic" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    fx.wait_usage_turns("room:room-drill-1", 2).await;

    let sets = fx.ledger_kind_sets();
    assert_eq!(kinds_of(&sets, &mobile_sid), ["non_owner"], "{sets:?}");
    assert_eq!(kinds_of(&sets, &owner_sid), ["owner"], "{sets:?}");
    assert_eq!(kinds_of(&sets, &mobile_side_sid), ["non_owner"], "{sets:?}");
    assert_eq!(kinds_of(&sets, &owner_side_sid), ["owner"], "{sets:?}");
    assert_eq!(kinds_of(&sets, &agent_sid), ["agent"], "{sets:?}");
    assert_eq!(kinds_of(&sets, "bot:deleg-host"), ["non_owner"], "{sets:?}");
    assert_eq!(
        kinds_of(&sets, "bot:deleg-target"),
        ["non_owner"],
        "{sets:?}"
    );
    assert_eq!(kinds_of(&sets, "bot:routine-bot"), ["owner"], "{sets:?}");
    assert_eq!(kinds_of(&sets, "room:room-drill-1"), ["owner"], "{sets:?}");
    assert_eq!(
        kinds_of(&sets, "bot:mobile-routine-bot"),
        ["non_owner"],
        "{sets:?}"
    );

    fx.finish().await;
}

#[tokio::test]
async fn schedule_tick_is_owner_routine_and_mobile_role_sessions_cannot_forge_owner() {
    use af_desk_server::power_gate::{FakePowerStateProvider, PowerStateProvider};
    use af_desk_server::schedule::RoutineSchedulerState;
    use std::sync::Arc;

    let fx = Fixture::start().await;
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let cwd = repo_dir.display().to_string();
    let mobile = fx.pair_mobile_standard().await;

    let fake = FakePowerStateProvider::new(false, true, 1);
    fx.server
        .set_test_power_provider(Some(Arc::clone(&fake) as Arc<dyn PowerStateProvider>));
    fx.create_bot("tick-bot", "single_pass").await;
    let (status, routine) = fx
        .request(
            Method::POST,
            "/api/bots/tick-bot/routines",
            Some(json!({
                "routineId": "rt-tick",
                "title": "Tick Routine",
                "scheduleMode": "interval",
                "intervalMinutes": 15,
                "timezone": "UTC",
                "paused": false,
                "promptMd": "scheduled check"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{routine}");
    let t0 = 1_764_000_000_000i64;
    let mut sched = RoutineSchedulerState::new(t0 - 10_000);
    fx.server
        .run_test_routine_scheduler_tick(&mut sched, t0 + 905_000)
        .await;
    fx.wait_usage_turns("bot:tick-bot", 1).await;
    assert_eq!(
        kinds_of(&fx.ledger_kind_sets(), "bot:tick-bot"),
        ["owner_routine"]
    );

    fx.create_bot("forge-bot", "single_pass").await;
    let (status, routine) = fx
        .request(
            Method::POST,
            "/api/bots/forge-bot/routines",
            Some(json!({
                "routineId": "rt-forge",
                "title": "Forge Routine",
                "scheduleMode": "interval",
                "intervalMinutes": 1440,
                "timezone": "UTC",
                "paused": false,
                "promptMd": "forge check"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{routine}");
    let (status, queued) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            "/api/bots/forge-bot/runs",
            Some(json!({
                "domain": "custom",
                "routineId": "rt-forge",
                "prompt": "forged queued run",
                "state": "QUEUED",
                "overlapPolicy": "queue",
                "initiatorKind": "owner"
            })),
        )
        .await;
    assert!(status.is_success(), "{status} {queued}");
    assert_eq!(queued["state"], "QUEUED", "{queued}");
    fx.server
        .run_test_routine_scheduler_tick(&mut sched, t0 + 1_810_000)
        .await;
    fx.wait_usage_turns("bot:forge-bot", 1).await;
    assert_eq!(
        kinds_of(&fx.ledger_kind_sets(), "bot:forge-bot"),
        ["non_owner"]
    );

    let (status, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "ForgeProj", "path": cwd })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let forged = json!({ "elevationGrant": "owner" });

    let before = fx.session_initiators();
    let (status, owner_orch) = fx
        .request(
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{owner_orch}");
    assert_eq!(
        fx.new_session_initiators(&before),
        [("orchestrator".to_string(), "owner".to_string())]
    );

    let before = fx.session_initiators();
    let (status, orch) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            Some(json!({ "provider": "claude", "startMeta": forged })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{orch}");
    assert_eq!(
        fx.new_session_initiators(&before),
        [("orchestrator".to_string(), "non_owner".to_string())]
    );

    let before = fx.session_initiators();
    let (status, owner_pm) = fx
        .request(
            Method::POST,
            &format!("/api/orchestration/projects/{project_id}/pm/start-fresh"),
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{owner_pm}");
    assert_eq!(
        fx.new_session_initiators(&before),
        [("pm".to_string(), "owner".to_string())]
    );

    let before = fx.session_initiators();
    let (status, pm) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            &format!("/api/orchestration/projects/{project_id}/pm/start-fresh"),
            Some(json!({ "provider": "claude", "startMeta": forged })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pm}");
    assert_eq!(
        fx.new_session_initiators(&before),
        [("pm".to_string(), "non_owner".to_string())]
    );

    for (proj_name, token, expected_kind) in [
        ("OwnerWakeProj", TOKEN, "owner"),
        ("MobileWakeProj", mobile.as_str(), "non_owner"),
    ] {
        let wake_dir = fx.root.join(proj_name);
        fs::create_dir_all(&wake_dir).expect("wake dir");
        let (status, wake_proj) = fx
            .request(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": proj_name, "path": wake_dir.display().to_string() })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{wake_proj}");
        let wake_pid = wake_proj["project"]["id"]
            .as_str()
            .expect("wake project id")
            .to_string();
        let before_wake = fx.session_initiators();
        let (status, wake_msg) = fx
            .request_as(
                Some(token),
                Method::POST,
                &format!("/api/orchestration/projects/{wake_pid}/pm/messages"),
                Some(json!({ "text": format!("wake pm as {expected_kind}") })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{wake_msg}");
        let created_wake: Vec<(String, String, String)> = fx
            .session_initiators()
            .into_iter()
            .filter(|(id, _)| !before_wake.contains_key(id))
            .map(|(id, (role, kind))| (id, role, kind))
            .collect();
        assert_eq!(created_wake.len(), 1, "{proj_name}: {created_wake:?}");
        assert_eq!(created_wake[0].1, "pm", "{proj_name}: {created_wake:?}");
        assert_eq!(
            created_wake[0].2, expected_kind,
            "{proj_name}: {created_wake:?}"
        );
        fx.wait_usage_turns(&created_wake[0].0, 1).await;
        assert_eq!(
            kinds_of(&fx.ledger_kind_sets(), &created_wake[0].0),
            [expected_kind],
            "{proj_name}"
        );
    }

    let before = fx.session_initiators();
    let (status, report) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            "/api/automations/triage/report",
            Some(json!({
                "projectId": project_id,
                "issueNumber": 91,
                "title": "Forged start",
                "policyAllowStart": true,
                "provider": "claude",
                "startedBy": { "kind": "user" },
                "startMeta": forged
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let reported = fx.new_session_initiators(&before);
    assert_eq!(reported.len(), 1, "{report} {reported:?}");
    assert_eq!(reported[0].1, "non_owner", "{reported:?}");

    let (status, inbox) = fx
        .request(
            Method::POST,
            "/api/automations/triage/report",
            Some(json!({ "projectId": project_id, "issueNumber": 92, "title": "Accept me" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    let item_id = inbox["item"]["id"].as_str().expect("inbox id").to_string();
    let before = fx.session_initiators();
    let (status, accepted) = fx
        .request_as(
            Some(&mobile),
            Method::POST,
            &format!("/api/automations/triage/{item_id}/accept"),
            Some(json!({ "provider": "claude", "startMeta": forged })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    let accepted_rows = fx.new_session_initiators(&before);
    assert_eq!(accepted_rows.len(), 1, "{accepted} {accepted_rows:?}");
    assert_eq!(accepted_rows[0].1, "non_owner", "{accepted_rows:?}");

    fx.finish().await;
}
