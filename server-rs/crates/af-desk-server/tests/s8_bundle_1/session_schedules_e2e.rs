#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_db::rusqlite::{Connection, types::FromSql};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_without_af_projector};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "session-schedules-token-0123456789abcdef";
const ASKED: &str = "매일 오전 9시에 열린 일을 정리해 줘";
const CLI: &str = r#"#!/bin/sh
set -eu
dir='@DIR@'
case "${1:-}" in
  --version|-v) echo '9.9.9'; exit 0 ;;
  auth|login) printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'; exit 0 ;;
esac
before=''
for arg in "$@"; do
  if [ "$before" = '--mcp-config' ]; then cat "$arg" >> "$dir/mcp"; echo >> "$dir/mcp"; fi
  before="$arg"
done
printf '%s\n' "$*" | tr '\n' ' ' >> "$dir/turns"; echo >> "$dir/turns"
while [ -f "$dir/hold" ]; do sleep 0.02; done
printf '%s\n' '{"type":"result","result":"done","session_id":"schedule-c-1"}'
"#;

struct Desk {
    root: PathBuf,
    srv: RunningServer,
}

impl Desk {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-schedules-{}", uuid::Uuid::new_v4()));
        for dir in ["repo", "home", "data"] {
            fs::create_dir_all(root.join(dir)).expect("create dir");
        }
        let cli = root.join("cli");
        fs::write(&cli, CLI.replace("@DIR@", &root.display().to_string())).expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        Self {
            srv: serve(&root).await,
            root,
        }
    }

    async fn restart(self) -> Self {
        self.srv.shutdown().await;
        Self {
            srv: serve(&self.root).await,
            root: self.root,
        }
    }

    async fn stop(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }

    async fn send(
        &self,
        token: Option<&str>,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let port = self.srv.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let payload = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(&body).expect("encode body")
        };
        let response = sender
            .send_request(
                request
                    .body(Full::new(bytes::Bytes::from(payload)))
                    .expect("request"),
            )
            .await
            .expect("send request");
        let status = response.status();
        let raw = response.into_body().collect().await.expect("body");
        (
            status,
            serde_json::from_slice(&raw.to_bytes()).unwrap_or(Value::Null),
        )
    }

    async fn ok(&self, method: Method, path: &str, body: Value) -> Value {
        let (status, reply) = self.send(Some(TOKEN), method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {reply}");
        reply
    }

    async fn refused(&self, method: Method, path: &str, body: Value, code: &str) -> Value {
        let (status, reply) = self.send(Some(TOKEN), method, path, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {reply}");
        assert_eq!(reply["error"]["code"], code, "{path}: {reply}");
        reply
    }

    async fn chat(&self, text: &str) -> String {
        let chat = self
            .ok(
                Method::POST,
                "/api/sessions",
                json!({ "provider": "claude", "text": text, "cwd": self.root.join("repo") }),
            )
            .await;
        chat["sessionId"].as_str().expect("sessionId").to_string()
    }

    async fn phone(&self, scope: &str) -> String {
        let pair = self
            .ok(
                Method::POST,
                "/api/network/mobile-pair",
                json!({ "scope": scope, "allowLoopback": true }),
            )
            .await;
        let (_, paired) = self
            .send(
                None,
                Method::POST,
                "/api/auth/pair/exchange",
                json!({
                    "code": pair["code"],
                    "deviceName": "phone",
                    "host": format!("127.0.0.1:{}", self.srv.port())
                }),
            )
            .await;
        paired["sessionToken"].as_str().expect("token").to_string()
    }

    fn sql(&self, sql: &str) {
        self.database().execute_batch(sql).expect("run sql");
    }

    fn read<T: FromSql>(&self, sql: &str) -> T {
        self.database()
            .query_row(sql, [], |row| row.get(0))
            .expect("read sql")
    }

    fn database(&self) -> Connection {
        let conn = Connection::open(self.root.join("data/agentflow.db")).expect("open database");
        conn.execute_batch("PRAGMA busy_timeout = 5000;")
            .expect("busy timeout");
        conn
    }

    fn turns(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("turns"))
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    async fn until(&self, what: &str, is_done: impl Fn(&Self) -> bool) {
        for _ in 0..800 {
            if is_done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what}: {:?}", self.turns());
    }

    async fn idle(&self, turns: usize) {
        self.until("the turns did not settle", |desk| {
            desk.turns().len() == turns
                && desk.srv.active_turn_count() == 0
                && desk.read::<i64>("SELECT COUNT(*) FROM turns WHERE completed_at IS NULL") == 0
        })
        .await;
    }

    async fn next_slot(&self, schedule: &str, in_ms: i64) -> (String, Option<String>) {
        let before = self.read::<i64>("SELECT COUNT(*) FROM session_schedule_runs");
        self.sql(&format!(
            "UPDATE session_schedules SET next_slot_ms = {} WHERE id = '{schedule}'",
            af_desk_db::write::now_millis() + in_ms
        ));
        self.until("the slot was not taken", |desk| {
            desk.read::<i64>("SELECT COUNT(*) FROM session_schedule_runs") == before + 1
        })
        .await;
        let last = "FROM session_schedule_runs ORDER BY created_at_ms DESC, rowid DESC LIMIT 1";
        (
            self.read(&format!("SELECT decision {last}")),
            self.read(&format!("SELECT reason {last}")),
        )
    }

    async fn scheduled(&self, sid: &str, request: &str) -> Value {
        let draft = self
            .ok(
                Method::POST,
                &format!("/api/sessions/{sid}/schedule-drafts"),
                json!({ "requestId": request, "promptMd": "열린 일을 정리해 줘",
                        "scheduleText": "매일 오전 9시", "timezone": "Asia/Seoul" }),
            )
            .await;
        self.ok(
            Method::POST,
            &format!(
                "/api/sessions/{sid}/schedule-drafts/{}/confirm",
                draft["draft"]["id"].as_str().expect("draft id")
            ),
            confirmation(&draft["draft"], &format!("{request}-confirm")),
        )
        .await["schedule"]
            .clone()
    }
}

async fn serve(root: &Path) -> RunningServer {
    let srv = spawn_server_without_af_projector(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: root.join("home"),
            data_dir: Some(root.join("data")),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.2.0-test".to_string(),
            instance_id: "session-schedules".to_string(),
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
    srv.set_test_provider_bin(Some(root.join("cli")));
    srv
}

fn confirmation(draft: &Value, request: &str) -> Value {
    json!({
        "requestId": request,
        "expectedRevision": draft["revision"],
        "confirmedNextRunsMs": draft["nextRunsMs"],
        "confirmedAutonomy": draft["autonomy"],
    })
}

async fn propose(desk: &Desk, token: &str, method: &str, args: Value) -> Value {
    let params = match method {
        "tools/list" => json!({}),
        _ => json!({ "name": "propose_schedule", "arguments": args }),
    };
    let (_, reply) = desk
        .send(
            Some(token),
            Method::POST,
            "/mcp",
            json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        )
        .await;
    reply["result"].clone()
}

#[tokio::test]
async fn a_proposed_schedule_runs_only_after_confirmation_and_once_per_slot() {
    let desk = Desk::start().await;
    fs::write(desk.root.join("hold"), "").expect("hold");
    let sid = desk.chat(ASKED).await;
    desk.until("the turn did not start", |desk| desk.turns().len() == 1)
        .await;
    let token = fs::read_to_string(desk.root.join("mcp"))
        .expect("mcp configs")
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|config| {
            let header = &config["mcpServers"]["afdesk_work_items"]["headers"]["Authorization"];
            Some(header.as_str()?.trim_start_matches("Bearer ").to_string())
        })
        .expect("work items server");

    let listed = propose(&desk, &token, "tools/list", Value::Null).await;
    assert!(listed.to_string().contains("propose_schedule"), "{listed}");
    let asked =
        |quote: &str| json!({ "promptMd": "열린 일을 정리해 줘", "scheduleQuotes": [quote] });
    let invented = propose(&desk, &token, "tools/call", asked("매주 월요일 8시")).await;
    assert_eq!(
        invented["structuredContent"]["error"]["code"],
        "schedule_source_unverified"
    );
    let vague = propose(&desk, &token, "tools/call", asked("열린 일을 정리해 줘")).await;
    assert_eq!(vague["structuredContent"]["data"]["state"], "needs_input");
    let ready = propose(&desk, &token, "tools/call", asked("매일 오전 9시")).await;
    assert_eq!(ready["structuredContent"]["data"]["state"], "ready");

    fs::remove_file(desk.root.join("hold")).expect("release");
    desk.idle(1).await;
    let list = format!("/api/sessions/{sid}/schedules");
    let shown = desk.ok(Method::GET, &list, Value::Null).await;
    assert_eq!(shown["schedules"], json!([]));
    assert_eq!(shown["drafts"].as_array().map(Vec::len), Some(1));
    let draft = &shown["drafts"][0];
    assert_eq!(draft["nextRunsMs"].as_array().map(Vec::len), Some(3));

    let confirm = format!(
        "/api/sessions/{sid}/schedule-drafts/{}/confirm",
        draft["id"].as_str().expect("draft id")
    );
    let mut moved = confirmation(draft, "moved");
    moved["confirmedNextRunsMs"] = json!([1, 2, 3]);
    desk.refused(Method::POST, &confirm, moved, "schedule_draft_changed")
        .await;
    assert_eq!(
        desk.read::<i64>("SELECT COUNT(*) FROM session_schedules"),
        0
    );
    let first = desk
        .ok(Method::POST, &confirm, confirmation(draft, "yes"))
        .await;
    let again = desk
        .ok(Method::POST, &confirm, confirmation(draft, "yes"))
        .await;
    assert_eq!(again["idempotentReplay"], true);
    assert_eq!(again["schedule"]["id"], first["schedule"]["id"]);
    let mut other = confirmation(draft, "yes");
    other["confirmedAutonomy"] = json!("full");
    desk.refused(Method::POST, &confirm, other, "request_id_reused")
        .await;
    assert_eq!(
        desk.read::<i64>("SELECT COUNT(*) FROM session_schedules"),
        1
    );
    let id = first["schedule"]["id"].as_str().expect("schedule id");

    let (decision, _) = desk.next_slot(id, 1_000).await;
    assert_eq!(decision, "started");
    desk.idle(2).await;
    assert!(
        desk.turns()[1].contains("--resume schedule-c-1"),
        "{:?}",
        desk.turns()
    );
    assert_eq!(
        desk.read::<i64>(&format!(
            "SELECT COUNT(*) FROM turns WHERE session_id = '{sid}'"
        )),
        2
    );

    let desk = desk.restart().await;
    desk.sql(
        "UPDATE session_schedules SET next_slot_ms = \
         (SELECT slot_ms FROM session_schedule_runs WHERE trigger = 'schedule')",
    );
    desk.until("the repeated slot was not taken", |desk| {
        desk.read::<i64>("SELECT next_slot_ms FROM session_schedules")
            > af_desk_db::write::now_millis()
    })
    .await;
    let runs = desk
        .ok(Method::GET, &format!("{list}/{id}/runs"), Value::Null)
        .await;
    assert_eq!(runs["runs"].as_array().map(Vec::len), Some(1), "{runs}");
    assert_eq!(runs["runs"][0]["status"], "completed");
    assert_eq!(desk.turns().len(), 2);

    let (decision, reason) = desk.next_slot(id, -3 * 86_400_000).await;
    assert_eq!(
        (decision.as_str(), reason.as_deref()),
        ("skipped", Some("missed"))
    );
    assert_eq!(desk.turns().len(), 2);

    let other = desk.chat("안녕").await;
    let other_list = format!("/api/sessions/{other}/schedules");
    let shown = desk.ok(Method::GET, &other_list, Value::Null).await;
    assert_eq!(shown["schedules"], json!([]));
    let (status, _) = desk
        .send(
            Some(TOKEN),
            Method::GET,
            &format!("{other_list}/{id}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    desk.stop().await;
}

#[tokio::test]
async fn schedules_hold_narrow_and_stop_with_their_conversation() {
    let desk = Desk::start().await;
    let sid = desk.chat("안녕").await;
    desk.idle(1).await;
    desk.ok(
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        json!({ "autonomy": "read_only" }),
    )
    .await;
    let schedule = desk.scheduled(&sid, "a").await;
    assert_eq!(schedule["autonomy"], "read_only");
    let id = schedule["id"].as_str().expect("schedule id");
    let path = format!("/api/sessions/{sid}/schedules/{id}");
    let act = |request: &str, revision: &Value| json!({ "requestId": request, "expectedRevision": revision });

    let (decision, _) = desk.next_slot(id, 1_000).await;
    assert_eq!(decision, "started");
    desk.idle(2).await;
    desk.ok(
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        json!({ "autonomy": "full" }),
    )
    .await;
    fs::write(desk.root.join("hold"), "").expect("hold");
    let revision = &schedule["revision"];
    let run = desk
        .ok(Method::POST, &format!("{path}/run"), act("go", revision))
        .await;
    assert_eq!(run["run"]["decision"], "started", "{run}");
    desk.until("the run did not start", |desk| desk.turns().len() == 3)
        .await;
    let permission = |turn: &str| {
        let words: Vec<&str> = turn.split(' ').collect();
        words
            .iter()
            .position(|word| *word == "--permission-mode")
            .map(|at| words[at + 1].to_string())
    };
    assert_eq!(permission(&desk.turns()[2]), permission(&desk.turns()[1]));

    let (decision, reason) = desk.next_slot(id, 1_000).await;
    assert_eq!(
        (decision.as_str(), reason.as_deref()),
        ("skipped", Some("turn_running"))
    );
    let rejected = desk
        .ok(Method::POST, &format!("{path}/run"), act("more", revision))
        .await;
    assert_eq!(rejected["run"]["decision"], "rejected");
    assert_eq!(rejected["run"]["reason"], "turn_running");
    fs::remove_file(desk.root.join("hold")).expect("release");
    desk.idle(3).await;

    desk.ok(
        Method::PATCH,
        "/api/settings",
        json!({ "automations": { "enabled": false } }),
    )
    .await;
    let (decision, reason) = desk.next_slot(id, 1_000).await;
    assert_eq!(
        (decision.as_str(), reason.as_deref()),
        ("skipped", Some("automations_paused"))
    );
    desk.ok(
        Method::PATCH,
        "/api/settings",
        json!({ "automations": { "enabled": true } }),
    )
    .await;

    let mut edit = act("when", revision);
    edit["scheduleText"] = json!("매주 월요일 오전 8시");
    let asked = desk
        .refused(Method::PATCH, &path, edit, "schedule_confirmation_required")
        .await;
    assert_eq!(
        asked["preview"]["nextRunsMs"].as_array().map(Vec::len),
        Some(3)
    );
    let mut rename = act("name", revision);
    rename["title"] = json!("아침 정리");
    let renamed = desk.ok(Method::PATCH, &path, rename).await["schedule"].clone();
    assert_eq!(renamed["state"], "active");
    assert_eq!(renamed["schedule"], schedule["schedule"]);
    let stale = desk
        .refused(
            Method::POST,
            &format!("{path}/pause"),
            act("stop", revision),
            "schedule_revision_conflict",
        )
        .await;
    assert_eq!(stale["current"]["title"], "아침 정리");

    let viewer = desk.phone("mobile:readonly").await;
    let phone = desk.phone("mobile:standard").await;
    for (token, method, wanted) in [
        (Some(viewer.as_str()), Method::GET, StatusCode::OK),
        (Some(viewer.as_str()), Method::DELETE, StatusCode::FORBIDDEN),
        (None, Method::GET, StatusCode::UNAUTHORIZED),
        (Some(phone.as_str()), Method::GET, StatusCode::OK),
    ] {
        let (status, body) = desk
            .send(token, method, &path, act("phone", &renamed["revision"]))
            .await;
        assert_eq!(status, wanted, "{body}");
    }

    let session = format!("/api/sessions/{sid}");
    let held = desk
        .refused(
            Method::DELETE,
            &session,
            Value::Null,
            "session_has_active_schedules",
        )
        .await;
    assert_eq!(held["activeScheduleCount"], 1);
    desk.ok(Method::POST, &format!("{session}/archive"), json!({}))
        .await;
    desk.ok(Method::POST, &format!("{session}/unarchive"), json!({}))
        .await;
    let paused = desk.ok(Method::GET, &path, Value::Null).await["schedule"].clone();
    assert_eq!(paused["pauseReason"], "session_archived", "{paused}");
    let (status, resumed) = desk
        .send(
            Some(&phone),
            Method::POST,
            &format!("{path}/resume"),
            act("back", &paused["revision"]),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["schedule"]["state"], "active");

    let cascade = |revision: &Value| json!({ "cascadeSchedules": true, "expectedSchedulesRevision": revision });
    let moved = desk
        .refused(
            Method::DELETE,
            &session,
            cascade(&held["schedulesRevision"]),
            "schedule_revision_conflict",
        )
        .await;
    let automations = desk.read::<i64>("SELECT COUNT(*) FROM automations");
    desk.ok(
        Method::DELETE,
        &session,
        cascade(&moved["schedulesRevision"]),
    )
    .await;
    assert_eq!(
        desk.read::<i64>("SELECT COUNT(*) FROM session_schedules"),
        0
    );
    assert_eq!(
        desk.read::<i64>("SELECT COUNT(*) FROM session_schedule_runs"),
        5
    );
    assert_eq!(
        desk.read::<i64>("SELECT COUNT(*) FROM automations"),
        automations
    );
    desk.stop().await;
}
