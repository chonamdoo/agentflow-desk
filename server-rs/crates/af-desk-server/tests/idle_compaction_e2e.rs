#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

use af_desk_db::rusqlite::{Connection, params};
use af_desk_server::providers::SupportedProvider;
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "idle-compaction-e2e-install-token-0123456789abcdef";
const MINUTE_MS: i64 = 60_000;
const HANDOFF_MARKER: &str = "[Previous Conversation Handoff]";
const UNSEEN_PROVIDER: &str = "unseen-local-llm";

const FAKE_CLI: &str = r#"#!/bin/sh
set -eu
case "$*" in
  *--output-format\ stream-json*|*--output-format\ json*) ;;
  *) exit 0 ;;
esac
input=$(cat)
if [ -z "$input" ]; then echo 'fake cli: empty input' >&2; exit 97; fi
flat=$(printf '%s %s' "$*" "$input" | tr '\n' ' ')
printf 'CALL:%s\n' "$flat" >> "__ROOT__/calls.log"
count=$(wc -l < "__ROOT__/calls.log" | tr -d ' ')
session="cl-idle-$count"
previous=""
for arg in "$@"; do
  if [ "$previous" = "--resume" ]; then session="$arg"; fi
  previous="$arg"
done
latest=${flat##*NOW:}
tokens=120000
short=0
case "$latest" in
  tokens-*) tokens=$(printf '%s' "$latest" | sed 's/^tokens-\([0-9]*\).*/\1/') ;;
esac
case "$latest" in
  *short-cache*) short=1 ;;
esac
case "$latest" in
  *fail-now*) echo 'synthetic failure' >&2; exit 7 ;;
esac
case "$latest" in
  *hold-open*)
    : > "__ROOT__/held"
    while [ -d "__ROOT__" ] && [ ! -f "__ROOT__/release" ]; do sleep 0.05; done
    ;;
esac
case "$latest" in
  *no-usage*)
    printf '{"type":"assistant","message":{"id":"msg-%s","model":"claude-sonnet-4-6"}}\n' "$count"
    printf '{"type":"result","subtype":"success","is_error":false,"session_id":"%s","result":"reply-%s"}\n' "$session" "$count"
    exit 0
    ;;
esac
write=1000
read=$((tokens - write))
if [ "$short" = 1 ]; then w5=$write; w1=0; else w5=0; w1=$write; fi
usage="{\"input_tokens\":0,\"cache_read_input_tokens\":$read,\"cache_creation_input_tokens\":$write,\"cache_creation\":{\"ephemeral_5m_input_tokens\":$w5,\"ephemeral_1h_input_tokens\":$w1},\"output_tokens\":20}"
printf '{"type":"assistant","message":{"id":"msg-%s","model":"claude-sonnet-4-6","usage":%s}}\n' "$count" "$usage"
printf '{"type":"result","subtype":"success","is_error":false,"session_id":"%s","result":"reply-%s","usage":%s}\n' "$session" "$count" "$usage"
"#;

const FAKE_MODEL_CLI: &str = r#"#!/bin/sh
if [ "$1" = "auth" ]; then
  echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","subscriptionType":"max"}'
  exit 0
fi
read -r request
echo '{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet"}]}}}'
"#;

struct Desk {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::write(self.root.join("release"), "");
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn launch(root: &Path, class_b_off: bool) -> (Child, u16) {
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env(
        "AFDESK_MIGRATIONS_DIR",
        af_desk_db::test_support::migrations_dir(),
    )
    .env("HOME", root.join("home"))
    .env("PATH", "/usr/bin:/bin")
    .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "0")
    .env("AFDESK_TEST_PROVIDER_BIN", root.join("provider.sh"))
    .env_remove("CLAUDE_CONFIG_DIR")
    .env_remove("AF_B_OFF")
    .env_remove("AFDESK_B_OFF");
    let disabled_bin = root.join("disabled-discovery-bin");
    for provider in SupportedProvider::ALL {
        let key = format!(
            "AFDESK_TEST_DISCOVERY_BIN_{}",
            provider.id().to_ascii_uppercase()
        );
        let value = if provider == SupportedProvider::Claude {
            root.join("models.sh")
        } else {
            disabled_bin.clone()
        };
        cmd.env(key, value);
    }
    if class_b_off {
        cmd.env("AFDESK_B_OFF", "1");
    }
    let mut child = cmd
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--token-file")
        .arg(root.join("token.txt"))
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    assert!(reader.read_line(&mut line).expect("ready line") > 0);
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });
    (child, ready["port"].as_u64().expect("port") as u16)
}

fn shift(raw: &str, back_ms: i64) -> String {
    let moved = DateTime::parse_from_rfc3339(raw)
        .expect("stored timestamp")
        .timestamp_millis()
        - back_ms;
    DateTime::<Utc>::from_timestamp_millis(moved)
        .expect("timestamp")
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

impl Desk {
    fn start(label: &str, class_b_off: bool) -> Self {
        let root = std::env::temp_dir().join(format!("af-idle-{label}-{}", uuid::Uuid::new_v4()));
        for dir in ["home", "lock", "data", "ws", "child-ws"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        let write_mode = |name: &str, body: &str, mode: u32| {
            let path = root.join(name);
            fs::write(&path, body).expect("write setup file");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
        };
        write_mode("token.txt", &format!("{TOKEN}\n"), 0o600);
        write_mode(
            "provider.sh",
            &FAKE_CLI.replace("__ROOT__", &root.display().to_string()),
            0o755,
        );
        write_mode("models.sh", FAKE_MODEL_CLI, 0o755);
        let (child, port) = launch(&root, class_b_off);
        Self { child, port, root }
    }

    fn restart(&mut self, class_b_off: bool) {
        let _ = self.child.kill();
        self.child.wait().expect("reap server");
        (self.child, self.port) = launch(&self.root, class_b_off);
    }

    fn finish(self) {
        let root = self.root.clone();
        drop(self);
        fs::remove_dir_all(root).expect("cleanup");
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let socket = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body.map(|v| v.to_string()).unwrap_or_default();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("request");
        let response = sender.send_request(request).await.expect("send");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    async fn set_compaction(&self, section: Value) {
        self.ok(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": section })),
        )
        .await;
    }

    async fn add_account(&self, id: &str) {
        self.ok(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "claude",
                "label": id,
                "authMode": "subscription_cli"
            })),
        )
        .await;
    }

    async fn new_session(&self) -> String {
        self.new_session_in("ws").await
    }

    async fn new_session_in(&self, folder: &str) -> String {
        self.new_session_with(folder, json!({})).await
    }

    async fn new_session_with(&self, folder: &str, start_meta: Value) -> String {
        let ws = self.root.join(folder).display().to_string();
        let projects = self.ok(Method::GET, "/api/projects", None).await;
        let known = projects["projects"]
            .as_array()
            .and_then(|list| list.iter().find(|p| p["name"] == folder))
            .and_then(|p| p["id"].as_str())
            .map(ToString::to_string);
        let project_id = match known {
            Some(id) => id,
            None => self
                .ok(
                    Method::POST,
                    "/api/projects",
                    Some(json!({ "name": folder, "path": ws })),
                )
                .await["project"]["id"]
                .as_str()
                .expect("project id")
                .to_string(),
        };
        let created = self
            .ok(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "provider": "claude",
                    "model": "claude-sonnet-4-6",
                    "role": "worker",
                    "autonomy": "full",
                    "cwd": ws,
                    "startMeta": start_meta
                })),
            )
            .await;
        created["sessionId"]
            .as_str()
            .or_else(|| created["session"]["id"].as_str())
            .expect("session id")
            .to_string()
    }

    async fn post(&self, sid: &str, text: &str) {
        self.ok(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": format!("NOW:{text}") })),
        )
        .await;
    }

    async fn say_with_login(&self, login: &str, sid: &str, text: &str, turns: usize) -> String {
        self.ok(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({
                "text": format!("NOW:{text}"),
                "modelSelection": {
                    "accountId": login,
                    "provider": "claude",
                    "model": "claude-sonnet-4-6"
                }
            })),
        )
        .await;
        self.wait_settled(sid, turns).await;
        self.calls().last().expect("provider call").clone()
    }

    async fn wait_settled(&self, sid: &str, turns: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let snap = self
                .ok(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                .await;
            let statuses: Vec<&str> = snap["turns"]
                .as_array()
                .map(|list| list.iter().filter_map(|t| t["status"].as_str()).collect())
                .unwrap_or_default();
            let is_active = |status: &str| matches!(status, "running" | "starting" | "queued");
            let session_status = snap["session"]["status"].as_str().unwrap_or_default();
            if statuses.len() >= turns
                && !statuses.iter().any(|status| is_active(status))
                && !is_active(session_status)
            {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "session {session_status}, turns {statuses:?}, expected {turns}, last call {:?}",
                self.calls().last()
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn say(&self, sid: &str, text: &str, turns: usize) -> String {
        self.post(sid, text).await;
        self.wait_settled(sid, turns).await;
        self.calls().last().expect("provider call").clone()
    }

    async fn reported_and_done(&self, sid: &str, turns: usize) -> Value {
        let reported = self.compaction(sid).await["idle"].clone();
        let calls = self.calls().len();
        let next = self.say(sid, "tokens-20000 next", turns).await;
        assert_eq!(self.calls().len(), calls + 1, "the next turn must run");
        assert!(!next.contains("--resume"), "{next}");
        let done = self.compaction(sid).await;
        json!([
            reported["wouldTrigger"],
            reported["blockedReason"],
            done["idle"]["idleCompactCount"],
            done["deskCompactCount"]
        ])
    }

    async fn compaction(&self, sid: &str) -> Value {
        self.ok(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
            .await["contextUsage"]["compaction"]
            .clone()
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn conn(&self) -> Connection {
        let conn = Connection::open(self.root.join("data/agentflow.db")).expect("open db");
        conn.busy_timeout(Duration::from_secs(10)).expect("busy");
        conn
    }

    fn age(&self, sid: &str, back_ms: i64) {
        let conn = self.conn();
        let turns: Vec<(String, String, Option<String>)> = conn
            .prepare("SELECT id, started_at, completed_at FROM turns WHERE session_id = ?1")
            .expect("prepare")
            .query_map([sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .expect("turns")
            .collect::<Result<_, _>>()
            .expect("turn rows");
        for (id, started, completed) in turns {
            conn.execute(
                "UPDATE turns SET started_at = ?1, completed_at = ?2 WHERE session_id = ?3 AND id = ?4",
                params![
                    shift(&started, back_ms),
                    completed.map(|raw| shift(&raw, back_ms)),
                    sid,
                    id
                ],
            )
            .expect("age turn");
        }
        let rows: Vec<(String, String, String)> = conn
            .prepare("SELECT turn_id, ts, updated_at FROM usage_ledger WHERE session_id = ?1")
            .expect("prepare")
            .query_map([sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .expect("usage")
            .collect::<Result<_, _>>()
            .expect("usage rows");
        for (turn_id, ts, updated) in rows {
            conn.execute(
                "UPDATE usage_ledger SET ts = ?1, updated_at = ?2 WHERE session_id = ?3 AND turn_id = ?4",
                params![shift(&ts, back_ms), shift(&updated, back_ms), sid, turn_id],
            )
            .expect("age usage");
        }
    }
}

fn assert_counts(compaction: &Value, auto: u64, desk: u64, provider: u64, idle: u64) {
    assert_eq!(
        (
            compaction["autoCompactCount"].as_u64(),
            compaction["deskCompactCount"].as_u64(),
            compaction["providerCompactCount"].as_u64(),
            compaction["idle"]["idleCompactCount"].as_u64(),
        ),
        (Some(auto), Some(desk), Some(provider), Some(idle)),
        "{compaction}"
    );
}

#[tokio::test]
async fn idle_setting_saves_compacts_once_and_the_next_turn_continues_the_new_session() {
    let mut desk = Desk::start("journey", false);
    let initial = desk.ok(Method::GET, "/api/settings", None).await;
    assert_eq!(
        initial["compaction"],
        json!({ "idleCompactEnabled": false, "idleCompactMinUsedPercent": 50 })
    );
    for bad in [
        json!({ "idleCompactMinUsedPercent": 39 }),
        json!({ "idleCompactMinUsedPercent": 91 }),
        json!({ "idleCompactEnabled": "yes" }),
    ] {
        let (status, body) = desk
            .call(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "compaction": bad })),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let saved = desk.ok(Method::GET, "/api/settings", None).await;
    assert_eq!(
        saved["compaction"],
        json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 50 })
    );

    let sid = desk.new_session().await;
    let first = desk.say(&sid, "tokens-120000 opening-question", 1).await;
    assert!(!first.contains("--resume"), "{first}");
    let warm = desk.compaction(&sid).await;
    assert_counts(&warm, 0, 0, 0, 0);
    assert_eq!(warm["idle"]["owner"], "user");
    assert_eq!(warm["idle"]["source"], "user_idle_setting");
    assert_eq!(warm["idle"]["minUsedTokens"], 100_000);
    assert_eq!(warm["idle"]["cacheLifetimeMs"], 3_600_000);
    assert_eq!(warm["idle"]["wouldTrigger"], false);
    assert_eq!(warm["idle"]["blockedReason"], "cache_alive");

    desk.age(&sid, 61 * MINUTE_MS);
    let cold = desk.compaction(&sid).await;
    assert_eq!(cold["idle"]["wouldTrigger"], true, "{cold}");
    assert!(cold["idle"]["blockedReason"].is_null());

    let second = desk.say(&sid, "tokens-20000 after-the-break", 2).await;
    assert!(!second.contains("--resume"), "{second}");
    assert!(second.contains(HANDOFF_MARKER), "{second}");
    assert!(second.contains("opening-question"), "{second}");
    assert_counts(&desk.compaction(&sid).await, 1, 1, 0, 1);

    let third = desk.say(&sid, "tokens-120000 follow-up", 3).await;
    assert!(third.contains("--resume cl-idle-2"), "{third}");
    assert_counts(&desk.compaction(&sid).await, 1, 1, 0, 1);

    desk.restart(false);
    let reloaded = desk.ok(Method::GET, "/api/settings", None).await;
    assert_eq!(reloaded["compaction"], saved["compaction"]);
    assert_counts(&desk.compaction(&sid).await, 1, 1, 0, 1);
    desk.age(&sid, 61 * MINUTE_MS);
    let fourth = desk.say(&sid, "tokens-20000 second-break", 4).await;
    assert!(!fourth.contains("--resume"), "{fourth}");
    assert_counts(&desk.compaction(&sid).await, 2, 2, 0, 2);
    assert_eq!(desk.calls().len(), 4);
    desk.finish();
}

#[tokio::test]
async fn idle_setting_off_and_class_b_off_keep_the_session_and_the_response_shape() {
    for (label, class_b_off, enabled) in [("off", false, false), ("class-b-off", true, true)] {
        let desk = Desk::start(label, class_b_off);
        if enabled {
            desk.set_compaction(json!({ "idleCompactEnabled": true }))
                .await;
        }
        let sid = desk.new_session().await;
        desk.say(&sid, "tokens-120000 first", 1).await;
        desk.age(&sid, 600 * MINUTE_MS);
        let before = desk.compaction(&sid).await;
        assert!(before.get("idle").is_none(), "{label}: {before}");
        let second = desk.say(&sid, "tokens-121000 second", 2).await;
        assert!(second.contains("--resume cl-idle-1"), "{label}: {second}");
        assert!(!second.contains(HANDOFF_MARKER), "{label}: {second}");
        let after = desk.compaction(&sid).await;
        assert_eq!(after, before, "{label}");
        let stored: i64 = desk
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("session_compact_counts:{sid}")],
                |r| r.get(0),
            )
            .expect("count flags");
        assert_eq!(stored, 0, "{label}");
        desk.finish();
    }
}

#[tokio::test]
async fn class_b_off_after_use_stops_only_idle_compaction_and_keeps_the_data() {
    let mut desk = Desk::start("switched-off", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 45 }))
        .await;
    let sid = desk.new_session().await;
    desk.say(&sid, "tokens-120000 first", 1).await;
    desk.age(&sid, 61 * MINUTE_MS);
    let compacted = desk.say(&sid, "tokens-120000 second", 2).await;
    assert!(!compacted.contains("--resume"), "{compacted}");
    let used = desk.compaction(&sid).await;
    assert_eq!(used["idle"]["idleCompactCount"], 1, "{used}");
    desk.age(&sid, 61 * MINUTE_MS);

    desk.restart(true);
    let off = desk.compaction(&sid).await;
    assert!(off.get("idle").is_none(), "{off}");
    assert_eq!(off["deskCompactCount"], used["deskCompactCount"], "{off}");
    let kept = desk.say(&sid, "tokens-120000 third", 3).await;
    assert!(kept.contains("--resume cl-idle-2"), "{kept}");
    assert!(!kept.contains(HANDOFF_MARKER), "{kept}");
    desk.set_compaction(json!({ "autoCompactThresholdPercent": 55 }))
        .await;
    let over_threshold = desk.say(&sid, "tokens-20000 fourth", 4).await;
    assert!(!over_threshold.contains("--resume"), "{over_threshold}");
    assert!(over_threshold.contains(HANDOFF_MARKER), "{over_threshold}");

    desk.restart(false);
    let settings = desk.ok(Method::GET, "/api/settings", None).await;
    let section = &settings["compaction"];
    assert_eq!(section["idleCompactEnabled"], true, "{section}");
    assert_eq!(section["idleCompactMinUsedPercent"], 45, "{section}");
    let back = desk.compaction(&sid).await;
    assert_eq!(back["idle"]["idleCompactCount"], 1, "{back}");
    desk.finish();
}

#[tokio::test]
async fn minimum_percent_and_unknown_lifetime_decide_whether_the_session_is_kept() {
    let desk = Desk::start("bounds", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 60 }))
        .await;
    for (text, reason, compacted) in [
        ("tokens-119999 below", Some("below_min_usage"), false),
        ("tokens-120000 exact", None, true),
        (
            "tokens-150000 short-cache",
            Some("cache_lifetime_unknown"),
            false,
        ),
    ] {
        let sid = desk.new_session().await;
        desk.say(&sid, text, 1).await;
        desk.age(&sid, 61 * MINUTE_MS);
        let idle = desk.compaction(&sid).await["idle"].clone();
        assert_eq!(idle["blockedReason"].as_str(), reason, "{text}: {idle}");
        let next = desk.say(&sid, "tokens-150000 next", 2).await;
        assert_eq!(!next.contains("--resume"), compacted, "{text}: {next}");
        assert_counts(
            &desk.compaction(&sid).await,
            u64::from(compacted),
            u64::from(compacted),
            0,
            u64::from(compacted),
        );
    }
    desk.finish();
}

#[tokio::test]
async fn message_in_between_running_work_and_pending_approval_keep_the_session() {
    let desk = Desk::start("guards", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;

    let chatty = desk.new_session().await;
    desk.say(&chatty, "tokens-120000 one", 1).await;
    desk.age(&chatty, 50 * MINUTE_MS);
    desk.say(&chatty, "tokens-120000 two", 2).await;
    desk.age(&chatty, 50 * MINUTE_MS);
    let third = desk.say(&chatty, "tokens-120000 three", 3).await;
    assert!(third.contains("--resume"), "{third}");
    assert_counts(&desk.compaction(&chatty).await, 0, 0, 0, 0);

    let waiting = desk.new_session().await;
    desk.say(&waiting, "tokens-120000 ask", 1).await;
    desk.age(&waiting, 61 * MINUTE_MS);
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    desk.conn()
        .execute(
            "INSERT INTO inbox_items (id, kind, status, title, session_id, created_at, updated_at)
             VALUES ('idle-approval', 'approval', 'open', 'Approve', ?1, ?2, ?2)",
            params![waiting, now],
        )
        .expect("open approval");
    assert_eq!(
        desk.compaction(&waiting).await["idle"]["blockedReason"],
        "approval_pending"
    );
    let kept = desk.say(&waiting, "tokens-120000 still-waiting", 2).await;
    assert!(kept.contains("--resume"), "{kept}");
    desk.conn()
        .execute(
            "UPDATE inbox_items SET status = 'resolved', resolved_at = ?1 WHERE id = 'idle-approval'",
            [&now],
        )
        .expect("resolve approval");
    desk.age(&waiting, 61 * MINUTE_MS);
    let released = desk.say(&waiting, "tokens-120000 resolved", 3).await;
    assert!(!released.contains("--resume"), "{released}");

    let parent = desk.new_session().await;
    desk.say(&parent, "tokens-120000 parent", 1).await;
    desk.age(&parent, 61 * MINUTE_MS);
    let child = desk.new_session_in("child-ws").await;
    desk.say(&child, "tokens-120000 child-first", 1).await;
    desk.conn()
        .execute(
            "UPDATE sessions SET parent_session_id = ?1 WHERE id = ?2",
            params![parent, child],
        )
        .expect("link child");
    desk.post(&child, "tokens-120000 hold-open").await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !desk.root.join("held").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("child turn is running");
    desk.age(&child, 61 * MINUTE_MS);
    let busy = desk.compaction(&child).await["idle"].clone();
    assert_eq!(busy["wouldTrigger"], false);
    assert_eq!(busy["blockedReason"], "turn_active");
    desk.post(&child, "tokens-120000 queued-while-running")
        .await;
    assert_eq!(
        desk.compaction(&parent).await["idle"]["blockedReason"],
        "child_session_active"
    );
    let parent_next = desk.say(&parent, "tokens-120000 parent-next", 2).await;
    assert!(parent_next.contains("--resume"), "{parent_next}");
    fs::write(desk.root.join("release"), "").expect("release child");
    desk.wait_settled(&child, 3).await;
    let queued = desk.calls().last().expect("queued call").clone();
    assert!(queued.contains("queued-while-running"), "{queued}");
    assert!(queued.contains("--resume"), "{queued}");
    assert_counts(&desk.compaction(&child).await, 0, 0, 0, 0);
    desk.finish();
}

#[tokio::test]
async fn usage_threshold_wins_and_a_failed_first_turn_is_not_counted_twice() {
    let desk = Desk::start("counts", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true, "autoCompactThresholdPercent": 55 }))
        .await;
    let both = desk.new_session().await;
    desk.say(&both, "tokens-120000 full", 1).await;
    desk.age(&both, 61 * MINUTE_MS);
    let idle = desk.compaction(&both).await["idle"].clone();
    assert_eq!(idle["wouldTrigger"], false);
    assert_eq!(idle["blockedReason"], "threshold_applies");
    let next = desk.say(&both, "tokens-120000 next", 2).await;
    assert!(!next.contains("--resume"), "{next}");
    assert_counts(&desk.compaction(&both).await, 1, 1, 0, 0);

    desk.set_compaction(json!({ "autoCompactThresholdPercent": null }))
        .await;
    let failing = desk.new_session().await;
    desk.say(&failing, "tokens-120000 long", 1).await;
    desk.age(&failing, 61 * MINUTE_MS);
    let failed = desk.say(&failing, "fail-now", 2).await;
    assert!(!failed.contains("--resume"), "{failed}");
    assert_counts(&desk.compaction(&failing).await, 1, 1, 0, 1);
    let recovered = desk.say(&failing, "tokens-20000 recovered", 3).await;
    assert!(!recovered.contains("--resume"), "{recovered}");
    assert_counts(&desk.compaction(&failing).await, 1, 1, 0, 1);
    desk.finish();
}

#[tokio::test]
async fn provider_drop_is_counted_when_the_token_count_repeats_after_an_idle_compaction() {
    let desk = Desk::start("drops", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let repeated = desk.new_session().await;
    desk.say(&repeated, "tokens-120000 long", 1).await;
    desk.age(&repeated, 61 * MINUTE_MS);
    desk.say(&repeated, "tokens-20000 compacted", 2).await;
    desk.say(&repeated, "tokens-120000 same-size-again", 3)
        .await;
    assert_counts(&desk.compaction(&repeated).await, 1, 1, 0, 1);
    let dropped = desk
        .say(&repeated, "tokens-20000 provider-dropped", 4)
        .await;
    assert!(dropped.contains("--resume"), "{dropped}");
    assert_counts(&desk.compaction(&repeated).await, 2, 1, 1, 1);
    desk.finish();
}

#[tokio::test]
async fn compacted_turn_without_usage_is_not_counted_as_a_provider_drop_later() {
    let desk = Desk::start("unmeasured", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let unmeasured = desk.new_session().await;
    desk.say(&unmeasured, "tokens-120000 long", 1).await;
    desk.age(&unmeasured, 61 * MINUTE_MS);
    let silent = desk.say(&unmeasured, "no-usage compacted", 2).await;
    assert!(!silent.contains("--resume"), "{silent}");
    let latest: i64 = desk
        .conn()
        .query_row(
            "SELECT last_context_tokens FROM usage_ledger WHERE session_id = ?1
             ORDER BY updated_at DESC, ts DESC, rowid DESC LIMIT 1",
            [&unmeasured],
            |r| r.get(0),
        )
        .expect("latest usage");
    assert_eq!(latest, 120_000);
    let measured = desk.say(&unmeasured, "tokens-20000 measured", 3).await;
    assert!(measured.contains("--resume"), "{measured}");
    assert_counts(&desk.compaction(&unmeasured).await, 1, 1, 0, 1);
    desk.finish();
}

#[tokio::test]
async fn compacted_turn_resends_summary_open_work_and_skills_that_a_kept_turn_omits() {
    let desk = Desk::start("handoff", false);
    fs::write(
        desk.root.join("ws/Cargo.toml"),
        "[package]\nname = \"handoff-demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("Cargo.toml");
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let sid = desk
        .new_session_with(
            "ws",
            json!({ "pinnedSkills": ["coding-and-review-principles"] }),
        )
        .await;
    desk.ok(
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({ "title": "finish-the-report" })),
    )
    .await;
    for turn in 1..=8usize {
        desk.say(&sid, &format!("tokens-120000 topic-{turn}"), turn)
            .await;
    }
    let markers = [
        "[Conversation Summary]",
        HANDOFF_MARKER,
        "[Open Work Items]",
        "[Auto-Loaded Stack Skills]",
    ];
    let kept = desk.calls().last().expect("kept call").clone();
    assert!(kept.contains("--resume"), "{kept}");
    for marker in markers {
        assert!(!kept.contains(marker), "{marker}: {kept}");
    }
    desk.age(&sid, 61 * MINUTE_MS);
    let compacted = desk.say(&sid, "tokens-20000 back-again", 9).await;
    assert!(!compacted.contains("--resume"), "{compacted}");
    for marker in markers {
        assert!(compacted.contains(marker), "{marker}: {compacted}");
    }
    assert!(compacted.contains("finish-the-report"), "{compacted}");
    assert_counts(&desk.compaction(&sid).await, 1, 1, 0, 1);

    desk.say(&sid, "fail-now", 10).await;
    desk.age(&sid, 61 * MINUTE_MS);
    assert_eq!(
        desk.compaction(&sid).await["idle"]["blockedReason"],
        "prior_turn_unsettled"
    );
    desk.finish();
}

#[tokio::test]
async fn account_change_is_not_reported_as_idle_compaction() {
    let desk = Desk::start("account", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let marked = desk.new_session().await;
    let switched = desk.new_session().await;
    let kept = desk.new_session().await;
    let over_threshold = desk.new_session().await;
    desk.add_account("acc-first").await;
    for sid in [&marked, &switched, &kept, &over_threshold] {
        desk.say(sid, "tokens-120000 long", 1).await;
        desk.age(sid, 61 * MINUTE_MS);
        let idle = desk.compaction(sid).await["idle"].clone();
        assert_eq!(idle["wouldTrigger"], true, "same account: {idle}");
    }
    desk.conn()
        .execute(
            "INSERT INTO desk_flags (key, value, updated_at)
             VALUES (?1, '1', '2026-12-22T00:00:00Z')",
            [format!("session_account_reseed:{marked}")],
        )
        .expect("account reseed mark");
    let marked_row = desk.reported_and_done(&marked, 2).await;
    desk.add_account("acc-second").await;
    desk.ok(
        Method::POST,
        "/api/provider-accounts/reorder",
        Some(json!({ "orderedIds": ["acc-second", "acc-first"] })),
    )
    .await;
    let kept_row = desk.reported_and_done(&kept, 2).await;
    let refilled = desk.say(&kept, "tokens-120000 long-again", 3).await;
    assert!(refilled.contains("--resume"), "{refilled}");
    let warm = desk.compaction(&kept).await["idle"].clone();
    assert_eq!(warm["blockedReason"], "cache_alive", "{warm}");
    let resumed = desk.say(&kept, "tokens-20000 same-login", 4).await;
    assert!(resumed.contains("--resume"), "{resumed}");
    desk.ok(
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-own",
            "providerKind": "claude",
            "label": "acc-own",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        })),
    )
    .await;
    let failed = desk
        .say_with_login("acc-own", &switched, "fail-now", 2)
        .await;
    assert!(!failed.contains("--resume"), "{failed}");
    desk.age(&switched, 61 * MINUTE_MS);
    let switched_row = desk.reported_and_done(&switched, 3).await;
    desk.set_compaction(json!({ "autoCompactThresholdPercent": 55 }))
        .await;
    let over_threshold_row = desk.reported_and_done(&over_threshold, 2).await;
    assert_eq!(
        [marked_row, switched_row, kept_row, over_threshold_row],
        [
            json!([false, "account_changed", 0, 0]),
            json!([false, "no_resume_session", 0, 0]),
            json!([true, null, 1, 1]),
            json!([false, "threshold_applies", 0, 1]),
        ]
    );
    desk.ok(Method::DELETE, "/api/provider-accounts/acc-first", None)
        .await;
    let deleted = desk.compaction(&kept).await["idle"].clone();
    assert_ne!(deleted["blockedReason"], "account_changed", "{deleted}");
    let path = format!("/api/sessions/{kept}/messages");
    let (status, refused) = desk
        .call(Method::POST, &path, Some(json!({ "text": "NOW:next" })))
        .await;
    assert_eq!(
        (status, &refused["error"]["code"]),
        (StatusCode::CONFLICT, &json!("account_unavailable")),
        "{refused}"
    );
    desk.finish();
}

#[tokio::test]
async fn host_login_choice_is_not_reported_as_an_account_change() {
    let desk = Desk::start("host-login", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let sid = desk.new_session().await;
    desk.ok(
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-active",
            "providerKind": "claude",
            "label": "acc-active",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        })),
    )
    .await;
    desk.say_with_login("host:claude", &sid, "tokens-120000 long", 1)
        .await;
    desk.age(&sid, 61 * MINUTE_MS);
    let reported = desk.compaction(&sid).await["idle"].clone();
    let next = desk
        .say_with_login("host:claude", &sid, "tokens-20000 next", 2)
        .await;
    assert!(!next.contains("--resume"), "{next}");
    let done = desk.compaction(&sid).await["idle"]["idleCompactCount"].clone();
    assert_eq!(
        json!([reported["wouldTrigger"], reported["blockedReason"], done]),
        json!([true, null, 1])
    );
    desk.finish();
}

#[tokio::test]
async fn date_range_does_not_change_the_idle_report() {
    let desk = Desk::start("range", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let sid = desk.new_session().await;
    desk.say(&sid, "tokens-120000 long", 1).await;
    desk.age(&sid, 3 * 24 * 60 * MINUTE_MS);
    let today = Utc::now().format("%Y-%m-%d");
    let ranged = format!("/api/usage/sessions/{sid}?from={today}&to={today}");
    let mut rows = Vec::new();
    for (model, threshold) in [
        ("claude-sonnet-4-6", Value::Null),
        ("claude-sonnet-4-6", json!(55)),
        ("default", Value::Null),
        ("default", json!(55)),
    ] {
        desk.conn()
            .execute(
                "UPDATE sessions SET model = ?1 WHERE id = ?2",
                params![model, sid],
            )
            .expect("session model");
        desk.set_compaction(json!({ "autoCompactThresholdPercent": threshold }))
            .await;
        let whole = desk.compaction(&sid).await["idle"].clone();
        let summary = desk.ok(Method::GET, &ranged, None).await;
        assert_eq!(summary["turns"], 0, "{summary}");
        let part = summary["contextUsage"]["compaction"]["idle"].clone();
        rows.push(json!([model, whole["blockedReason"], part == whole, part]));
    }
    let expected = |model: &str, reason: Value| json!([model, reason, true]);
    let seen: Vec<Value> = rows
        .iter()
        .map(|row| json!([row[0], row[1], row[2]]))
        .collect();
    assert_eq!(
        seen,
        [
            expected("claude-sonnet-4-6", Value::Null),
            expected("claude-sonnet-4-6", json!("threshold_applies")),
            expected("default", Value::Null),
            expected("default", json!("threshold_applies")),
        ],
        "{rows:?}"
    );
    desk.finish();
}

#[tokio::test]
async fn every_registered_and_unseen_provider_gets_the_same_idle_report() {
    let desk = Desk::start("providers", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let registered = SupportedProvider::ALL.map(|provider| provider.descriptor().id);
    for provider in registered.into_iter().chain([UNSEEN_PROVIDER]) {
        let sid = desk.new_session().await;
        desk.say(&sid, "tokens-120000 first", 1).await;
        desk.age(&sid, 61 * MINUTE_MS);
        let conn = desk.conn();
        conn.execute(
            "UPDATE sessions SET provider = ?1 WHERE id = ?2",
            params![provider, sid],
        )
        .expect("move session");
        conn.execute(
            "UPDATE usage_ledger SET provider = ?1 WHERE session_id = ?2",
            params![provider, sid],
        )
        .expect("move usage");
        for (cache_write_1h, context_tokens, expected) in [
            (1_000, 120_000, json!([true, null, 3_600_000])),
            (0, 120_000, json!([null, "cache_lifetime_unknown", null])),
            (0, 0, json!([null, "usage_unknown", null])),
        ] {
            conn.execute(
                "UPDATE usage_ledger SET cache_write_1h_tokens = ?1, last_context_tokens = ?2
                 WHERE session_id = ?3",
                params![cache_write_1h, context_tokens, sid],
            )
            .expect("record facts");
            let idle = desk.compaction(&sid).await["idle"].clone();
            assert_eq!(
                json!([
                    idle["wouldTrigger"],
                    idle["blockedReason"],
                    idle["cacheLifetimeMs"]
                ]),
                expected,
                "{provider}: {idle}"
            );
        }
    }
    desk.finish();
}

#[tokio::test]
async fn message_to_an_unseen_provider_is_not_run_by_another_provider_or_compacted() {
    let desk = Desk::start("unseen", false);
    desk.set_compaction(json!({ "idleCompactEnabled": true }))
        .await;
    let sid = desk.new_session().await;
    desk.say(&sid, "tokens-120000 first", 1).await;
    desk.age(&sid, 61 * MINUTE_MS);
    for sql in [
        "UPDATE sessions SET provider = ?1 WHERE id = ?2",
        "UPDATE usage_ledger SET provider = ?1 WHERE session_id = ?2",
    ] {
        desk.conn()
            .execute(sql, params![UNSEEN_PROVIDER, sid])
            .expect("move to the unseen provider");
    }
    let calls = desk.calls();
    let path = format!("/api/sessions/{sid}/messages");
    let (status, answer) = desk
        .call(Method::POST, &path, Some(json!({ "text": "NOW:next" })))
        .await;
    desk.wait_settled(&sid, 1).await;
    assert_eq!(desk.calls(), calls, "{status} {answer}");
    assert_eq!(
        desk.compaction(&sid).await["idle"]["idleCompactCount"],
        0,
        "{status} {answer}"
    );
    desk.finish();
}
