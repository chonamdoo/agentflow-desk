use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::rusqlite::{Connection, OpenFlags};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::vault::{PersistenceMode, ServerVault};
use af_vault::keychain_file::KeychainOnlyFile;
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::live_todo_list::{
    SignalScripts, acp_update, answers, install_fake_cli_scripts, print_lines,
};
use crate::common::sandbox_env::{SANDBOX_TOKEN, SandboxHarness};
use crate::run_session_turn;

const LEFT_OPEN: &str = "sleep 30\n";
const WAIT_LIMIT: Duration = Duration::from_secs(20);

struct Call {
    id: &'static str,
    command: String,
    end: Option<(String, i64)>,
}

fn ended(id: &'static str, command: &str, output: &str, exit_code: i64) -> Call {
    Call {
        id,
        command: command.to_string(),
        end: Some((output.to_string(), exit_code)),
    }
}

fn claude_start(call: &Call) -> Value {
    json!({
        "type": "assistant",
        "message": { "content": [{
            "type": "tool_use",
            "id": call.id,
            "name": "Bash",
            "input": { "command": call.command },
        }] },
    })
}

fn claude_end(id: &str, content: Value, failed: bool) -> Value {
    json!({
        "type": "user",
        "message": { "content": [{
            "type": "tool_result",
            "tool_use_id": id,
            "content": content,
            "is_error": failed,
        }] },
    })
}

fn codex_item(call: &Call, event: &str) -> Value {
    let (output, exit_code) = call
        .end
        .as_ref()
        .filter(|_| event == "item.completed")
        .map_or((String::new(), Value::Null), |(output, exit_code)| {
            (output.clone(), json!(exit_code))
        });
    json!({
        "type": event,
        "item": {
            "id": call.id,
            "type": "command_execution",
            "command": call.command,
            "aggregated_output": output,
            "exit_code": exit_code,
            "status": if event == "item.completed" { "completed" } else { "in_progress" },
        },
    })
}

fn acp_start(call: &Call) -> Value {
    acp_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": call.id,
        "title": call.command,
        "kind": "execute",
        "status": "in_progress",
        "rawInput": { "command": call.command },
    }))
}

fn acp_output(id: &str, output: &str, end: Option<i64>) -> Value {
    let mut update = json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "status": if end.is_some() { "completed" } else { "in_progress" },
        "content": [{ "type": "content", "content": { "type": "text", "text": output } }],
    });
    if let Some(exit_code) = end {
        update["rawOutput"] = json!({ "exitCode": exit_code });
    }
    acp_update(&update)
}

fn scripts_for(calls: &[Call], times: usize, tail: &str) -> SignalScripts {
    let mut frames = [Vec::new(), Vec::new(), Vec::new()];
    for call in calls {
        for _ in 0..times {
            frames[0].push(acp_start(call));
            frames[1].push(codex_item(call, "item.started"));
            frames[2].push(claude_start(call));
        }
        let Some((output, exit_code)) = &call.end else {
            continue;
        };
        for _ in 0..times {
            frames[0].push(acp_output(call.id, output, Some(*exit_code)));
            frames[1].push(codex_item(call, "item.completed"));
            frames[2].push(claude_end(call.id, json!(output), *exit_code != 0));
        }
    }
    let [acp, codex, claude] = frames.map(|lines| print_lines(&lines) + tail);
    SignalScripts { acp, codex, claude }
}

fn tool_rows(snapshot: &Value) -> Vec<Value> {
    snapshot["items"]
        .as_array()
        .expect("snapshot items")
        .iter()
        .map(|entry| entry["item"].clone())
        .filter(|item| item["kind"] == "tool_call")
        .collect()
}

fn without_provider_details(row: &Value) -> Value {
    let mut row = row.as_object().expect("tool row").clone();
    for key in ["id", "toolName", "durationMs", "exitCode", "cwd"] {
        row.remove(key);
    }
    Value::Object(row)
}

pub(super) fn open_db(harness: &SandboxHarness) -> Connection {
    Connection::open_with_flags(
        harness.data_dir.join("agentflow.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open desk db")
}

fn event_counts(harness: &SandboxHarness, sid: &str) -> BTreeMap<String, usize> {
    let db = open_db(harness);
    let mut statement = db
        .prepare("SELECT type, payload FROM events WHERE session_id = ?1 ORDER BY seq")
        .expect("events query");
    let rows = statement
        .query_map([sid], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .expect("events");
    let mut counts = BTreeMap::new();
    for row in rows {
        let (kind, payload) = row.expect("event row");
        let payload: Value = serde_json::from_str(&payload).expect("event payload");
        let item = &payload["item"];
        if item["kind"] == "tool_call" {
            let key = format!(
                "{} {} {}",
                kind.trim_start_matches("agent.item."),
                item["title"].as_str().expect("title"),
                item["status"].as_str().expect("status")
            );
            *counts.entry(key).or_default() += 1;
        }
    }
    counts
}

async fn start_turn(harness: &SandboxHarness, provider: SupportedProvider) -> String {
    let (status, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "run it",
                "cwd": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string()
}

async fn snapshot_of(harness: &SandboxHarness, sid: &str) -> Value {
    let (status, snapshot) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    snapshot
}

async fn wait_for_rows(harness: &SandboxHarness, sid: &str, statuses: &[&str]) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + WAIT_LIMIT;
    loop {
        let rows = tool_rows(&snapshot_of(harness, sid).await);
        if rows.iter().map(|row| &row["status"]).eq(statuses) {
            return rows;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "wanted {statuses:?}, got {rows:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn every_provider_saves_one_row_per_call_and_tells_the_app_the_same_thing() {
    let calls = [
        ended("call-1", "echo hello", "hello 가나다\n", 0),
        ended("call-2", "./check.sh", "Exit code 3\nboom", 3),
    ];
    let expected = json!([
        {
            "kind": "tool_call",
            "toolKind": "command",
            "status": "completed",
            "title": "Run echo hello",
            "command": "echo hello",
            "input": { "command": "echo hello" },
            "output": { "text": "hello 가나다\n", "truncated": false, "totalBytes": 16 },
        },
        {
            "kind": "tool_call",
            "toolKind": "command",
            "status": "failed",
            "title": "Run ./check.sh",
            "command": "./check.sh",
            "input": { "command": "./check.sh" },
            "output": { "text": "Exit code 3\nboom", "truncated": false, "totalBytes": 16 },
            "error": { "message": "Exit code 3" },
        },
    ]);
    let told: BTreeMap<String, usize> = [
        "started Run echo hello in_progress",
        "completed Run echo hello completed",
        "started Run ./check.sh in_progress",
        "completed Run ./check.sh failed",
    ]
    .iter()
    .map(|line| (line.to_string(), 1))
    .collect();
    for provider in SupportedProvider::ALL {
        let label = provider.id();
        let harness = SandboxHarness::start(&format!("tool-same-{label}")).await;
        install_fake_cli_scripts(&harness, provider, &scripts_for(&calls, 2, ""));
        let snapshot = run_session_turn(&harness, provider, "run it").await;
        assert_eq!(answers(&snapshot), ["turn ok"], "{label}: {snapshot}");
        let rows = tool_rows(&snapshot);
        let shown: Vec<Value> = rows.iter().map(without_provider_details).collect();
        assert_eq!(json!(shown), expected, "{label}: {snapshot}");
        assert!(
            rows.iter().all(|row| row["cwd"]
                .as_str()
                .is_some_and(|cwd| cwd.ends_with("/repo"))),
            "{label}: {rows:?}"
        );
        assert_eq!(rows[1]["exitCode"], 3, "{label}: {rows:?}");
        let sid = snapshot["session"]["id"].as_str().expect("session id");
        assert_eq!(event_counts(&harness, sid), told, "{label}");
        let (status, output) = harness
            .request(
                Method::GET,
                &format!(
                    "/api/sessions/{sid}/items/{}/output",
                    rows[0]["id"].as_str().expect("row id")
                ),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{label}: {output}");
        assert_eq!(output["text"], "hello 가나다\n", "{label}: {output}");
        assert_eq!(output["truncated"], false, "{label}: {output}");
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_provider_without_tool_calls_finishes_without_rows() {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("tool-none-{}", provider.id())).await;
        install_fake_cli_scripts(&harness, provider, &scripts_for(&[], 1, ""));
        let snapshot = run_session_turn(&harness, provider, "just talk").await;
        assert_eq!(answers(&snapshot), ["turn ok"], "{snapshot}");
        assert_eq!(snapshot["turns"][0]["status"], "completed", "{snapshot}");
        assert!(tool_rows(&snapshot).is_empty(), "{snapshot}");
        harness.shutdown().await;
    }
}

fn one_ended_and_one_open() -> [Call; 2] {
    [
        ended("call-1", "echo first", "first\n", 0),
        Call {
            id: "call-2",
            command: "./long.sh".to_string(),
            end: None,
        },
    ]
}

#[tokio::test]
async fn a_call_still_open_when_the_turn_finishes_is_cancelled_on_every_provider() {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("tool-end-{}", provider.id())).await;
        install_fake_cli_scripts(
            &harness,
            provider,
            &scripts_for(&one_ended_and_one_open(), 1, ""),
        );
        let snapshot = run_session_turn(&harness, provider, "run it").await;
        assert_eq!(snapshot["turns"][0]["status"], "completed", "{snapshot}");
        let rows = tool_rows(&snapshot);
        assert_eq!(rows[0]["status"], "completed", "{snapshot}");
        assert_eq!(rows[1]["status"], "cancelled", "{snapshot}");
        assert_eq!(rows.len(), 2, "{snapshot}");
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn stopping_a_turn_cancels_its_open_call_on_every_provider() {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("tool-stop-{}", provider.id())).await;
        install_fake_cli_scripts(
            &harness,
            provider,
            &scripts_for(&one_ended_and_one_open(), 1, LEFT_OPEN),
        );
        let sid = start_turn(&harness, provider).await;
        wait_for_rows(&harness, &sid, &["completed", "in_progress"]).await;
        let (status, stopped) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/interrupt"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{stopped}");
        wait_for_rows(&harness, &sid, &["completed", "cancelled"]).await;
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_restart_keeps_ended_rows_and_cancels_open_ones_on_every_provider() {
    for provider in SupportedProvider::ALL {
        let mut harness = SandboxHarness::start(&format!("tool-restart-{}", provider.id())).await;
        install_fake_cli_scripts(
            &harness,
            provider,
            &scripts_for(&one_ended_and_one_open(), 1, LEFT_OPEN),
        );
        let sid = start_turn(&harness, provider).await;
        let before = wait_for_rows(&harness, &sid, &["completed", "in_progress"]).await;
        harness.restart_after_crash().await;
        let after = wait_for_rows(&harness, &sid, &["completed", "cancelled"]).await;
        assert_eq!(after[0], before[0], "{}", provider.id());
        assert_eq!(after[1]["id"], before[1]["id"], "{}", provider.id());
        let told = event_counts(&harness, &sid);
        harness.restart_after_crash().await;
        assert_eq!(
            tool_rows(&snapshot_of(&harness, &sid).await),
            after,
            "{}",
            provider.id()
        );
        assert_eq!(event_counts(&harness, &sid), told, "{}", provider.id());
        harness.shutdown().await;
    }
}

async fn request_as(
    port: u16,
    token: Option<&str>,
    method: Method,
    path: &str,
    body: &Value,
) -> (StatusCode, String) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = connection.await;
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
        String::new()
    } else {
        body.to_string()
    };
    let response = sender
        .send_request(
            request
                .body(Full::new(bytes::Bytes::from(payload)))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, String::from_utf8_lossy(&raw).into_owned())
}

async fn json_as(
    port: u16,
    token: Option<&str>,
    method: Method,
    path: &str,
    body: &Value,
) -> Value {
    let (status, text) = request_as(port, token, method, path, body).await;
    assert_eq!(status, StatusCode::OK, "{path}: {text}");
    serde_json::from_str(&text).expect("json body")
}

async fn pair_phone(port: u16) -> String {
    let issued = json_as(
        port,
        Some(SANDBOX_TOKEN),
        Method::POST,
        "/api/network/mobile-pair",
        &json!({ "allowLoopback": true, "scope": "mobile:readonly" }),
    )
    .await;
    let exchanged = json_as(
        port,
        None,
        Method::POST,
        "/api/auth/pair/exchange",
        &json!({
            "code": issued["code"],
            "env": issued["environmentId"],
            "deviceId": "tool-phone",
            "deviceName": "tool-phone",
            "platform": "ios",
        }),
    )
    .await;
    exchanged["sessionToken"]
        .as_str()
        .expect("phone token")
        .to_string()
}

async fn listen_until_the_turn_ends(
    port: u16,
    phone: Option<&str>,
) -> tokio::task::JoinHandle<Vec<String>> {
    let request = if let Some(phone) = phone {
        let issued = json_as(
            port,
            Some(phone),
            Method::POST,
            "/api/auth/ws-ticket",
            &json!({}),
        )
        .await;
        let ticket = issued["ticket"].as_str().expect("ticket");
        format!("ws://127.0.0.1:{port}/ws?ticket={ticket}")
            .into_client_request()
            .expect("phone ws request")
    } else {
        let mut request = format!("ws://127.0.0.1:{port}/ws")
            .into_client_request()
            .expect("ws request");
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {SANDBOX_TOKEN}")
                .parse()
                .expect("auth header"),
        );
        request
    };
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connect ws");
    let hello = socket.next().await.expect("hello frame").expect("hello ok");
    let hello: Value = serde_json::from_str(hello.to_text().expect("hello text")).expect("hello");
    socket
        .send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": hello["seq"].as_u64().unwrap_or(0) })
                .to_string()
                .into(),
        ))
        .await
        .expect("subscribe");
    tokio::spawn(async move {
        let mut frames = Vec::new();
        let _ = tokio::time::timeout(WAIT_LIMIT, async {
            while let Some(Ok(message)) = socket.next().await {
                let Ok(text) = message.to_text() else {
                    continue;
                };
                frames.push(text.to_string());
                if text.contains("\"agent.turn.completed\"") {
                    break;
                }
            }
        })
        .await;
        frames
    })
}

fn told_items(frames: &[String]) -> Vec<Value> {
    frames
        .iter()
        .filter_map(|frame| serde_json::from_str::<Value>(frame).ok())
        .filter_map(|frame| frame["events"].as_array().cloned())
        .flatten()
        .map(|event| event["payload"]["item"].clone())
        .filter(|item| item["kind"] == "tool_call")
        .collect()
}

fn assert_only_the_secret_is_hidden(text: &str, before: &str, after: &str) {
    let hidden = text
        .strip_prefix(before)
        .and_then(|rest| rest.strip_suffix(after))
        .unwrap_or_else(|| panic!("text around the secret changed: {text}"));
    assert!(
        hidden.starts_with("[REDACTED sha256:") && hidden.ends_with(']') && hidden.len() < 40,
        "{text}"
    );
}

fn places_in_db(harness: &SandboxHarness, needle: &str) -> Vec<String> {
    let db = open_db(harness);
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .expect("tables query")
        .query_map([], |row| row.get(0))
        .expect("tables")
        .collect::<Result<_, _>>()
        .expect("table names");
    let mut places = Vec::new();
    for table in tables {
        let columns: Vec<String> = db
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .expect("columns query")
            .query_map([], |row| row.get(0))
            .expect("columns")
            .collect::<Result<_, _>>()
            .expect("column names");
        for column in columns {
            let found = db.query_row(
                &format!(
                    "SELECT COUNT(*) FROM \"{table}\" WHERE instr(CAST(\"{column}\" AS TEXT), ?1) > 0"
                ),
                [needle],
                |row| row.get::<_, i64>(0),
            );
            if found.is_ok_and(|count| count > 0) {
                places.push(format!("{table}.{column}"));
            }
        }
    }
    for name in ["agentflow.db", "agentflow.db-wal"] {
        let bytes = fs::read(harness.data_dir.join(name)).unwrap_or_default();
        if String::from_utf8_lossy(&bytes).contains(needle) {
            places.push(name.to_string());
        }
    }
    places
}

struct SplitSecret {
    command: String,
    first: String,
    second: String,
    edge: String,
}

fn split_secret_scripts(sample: &SplitSecret) -> SignalScripts {
    let whole = format!("{}{}", sample.first, sample.second);
    let split = ended("call-1", &sample.command, &whole, 0);
    let edge = ended("call-2", "cat big.txt", &sample.edge, 0);
    let pause = "sleep 0.2\n";
    let edge_only = scripts_for(&[edge], 1, "");
    SignalScripts {
        acp: [
            print_lines(&[acp_start(&split), acp_output("call-1", &sample.first, None)]),
            print_lines(&[acp_output("call-1", &whole, None)]),
            print_lines(&[acp_output("call-1", &whole, Some(0))]) + &edge_only.acp,
        ]
        .join(pause),
        codex: [
            print_lines(&[codex_item(&split, "item.started")]),
            print_lines(&[codex_item(&split, "item.completed")]) + &edge_only.codex,
        ]
        .join(pause),
        claude: print_lines(&[
            claude_start(&split),
            claude_end(
                "call-1",
                json!([
                    { "type": "text", "text": sample.first },
                    { "type": "text", "text": sample.second },
                ]),
                false,
            ),
        ]) + &edge_only.claude,
    }
}

#[tokio::test]
async fn a_secret_split_in_two_pieces_reaches_nobody_and_the_text_around_it_stays() {
    let secret = ["gh", "p_", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8"].concat();
    assert_a_split_secret_reaches_nobody("shape", &secret, None).await;
}

#[tokio::test]
async fn a_secret_the_server_knows_reaches_nobody_even_when_it_looks_like_a_word() {
    let secret = "violetharborlanternbreeze";
    let stored = json!({ "botToken": secret }).to_string();
    assert_a_split_secret_reaches_nobody("known", secret, Some(&stored)).await;
}

#[tokio::test]
async fn a_registered_api_key_and_the_server_token_reach_nobody() {
    let key = "violetharborlanternbreeze";
    let output = format!("before {key} between {SANDBOX_TOKEN} after\n");
    for provider in SupportedProvider::ALL {
        let label = provider.id();
        let harness = SandboxHarness::start(&format!("tool-own-{label}")).await;
        KeychainOnlyFile::new(
            &harness.data_dir,
            harness.server().direct_api_state().keystore(),
        )
        .put("provider.account-1.apiKey", key, "registration-1")
        .expect("register key");
        install_fake_cli_scripts(
            &harness,
            provider,
            &scripts_for(&[ended("call-1", "cat keys", &output, 0)], 1, ""),
        );
        let snapshot = run_session_turn(&harness, provider, "run it").await;
        let rows = tool_rows(&snapshot);
        assert_eq!(rows.len(), 1, "{label}: {snapshot}");
        let shown = rows[0]["output"]["text"].as_str().expect("output");
        assert!(shown.starts_with("before [REDACTED sha256:"), "{shown}");
        assert!(shown.contains("] between [REDACTED sha256:"), "{shown}");
        assert!(shown.ends_with("] after\n"), "{shown}");
        for needle in [key, SANDBOX_TOKEN] {
            assert!(
                !snapshot.to_string().contains(needle),
                "{label}: {snapshot}"
            );
        }
        assert_eq!(places_in_db(&harness, key), Vec::<String>::new(), "{label}");
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_password_in_nested_shell_quotes_reaches_nobody_and_the_command_stays_readable() {
    let secret = "x9Kfoo7";
    let in_double = format!(r#"bash -lc "mysql --password=\"&{secret}\" -e 1""#);
    let in_single = format!(r"bash -lc 'mysql --password='\''&{secret}'\'' -e 1'");
    let calls = [
        ended("call-1", &in_double, &format!("+ {in_double}\n"), 0),
        ended("call-2", &in_single, &format!("+ {in_single}\n"), 0),
    ];
    for provider in SupportedProvider::ALL {
        let label = provider.id();
        let harness = SandboxHarness::start(&format!("tool-nested-{label}")).await;
        install_fake_cli_scripts(&harness, provider, &scripts_for(&calls, 1, ""));
        let frames = listen_until_the_turn_ends(harness.server().port(), None).await;
        let sid = start_turn(&harness, provider).await;
        let frames = frames.await.expect("app frames");
        let snapshot = harness.wait_for_session_terminal(&sid).await;
        let rows = tool_rows(&snapshot);
        assert_eq!(rows.len(), 2, "{label}: {snapshot}");
        let told = told_items(&frames);
        for (row, (before, after)) in rows.iter().zip([
            (r#"bash -lc "mysql --password=\""#, r#"\" -e 1""#),
            ("bash -lc 'mysql --password=", " -e 1'"),
        ]) {
            let last = told
                .iter()
                .rfind(|item| item["id"] == row["id"])
                .unwrap_or_else(|| panic!("{label}: no live row in {frames:?}"));
            assert_eq!(last, row, "{label}");
            for (text, start, end) in [
                (&row["command"], "", ""),
                (&row["input"]["command"], "", ""),
                (&row["output"]["text"], "+ ", "\n"),
            ] {
                assert_only_the_secret_is_hidden(
                    text.as_str().expect("row text"),
                    &format!("{start}{before}"),
                    &format!("{after}{end}"),
                );
            }
        }
        assert!(!frames.join("\n").contains(secret), "{label}: {frames:?}");
        assert!(
            !snapshot.to_string().contains(secret),
            "{label}: {snapshot}"
        );
        assert_eq!(
            places_in_db(&harness, secret),
            Vec::<String>::new(),
            "{label}"
        );
        harness.shutdown().await;
    }
}

async fn assert_a_split_secret_reaches_nobody(name: &str, secret: &str, stored: Option<&str>) {
    let (half, other_half) = secret.split_at(16);
    let sample = SplitSecret {
        command: format!("./deploy.sh {secret} --verbose"),
        first: format!("첫 줄 first line 끝\nbefore-visible 가 {half}"),
        second: format!("{other_half} after-visible 끝\nlast line"),
        edge: format!("{} {secret} cut-away", "나".repeat(15_989)),
    };
    let hidden = [half, &secret[..10], other_half];
    let before = "첫 줄 first line 끝\nbefore-visible 가 ";
    let after = " after-visible 끝\nlast line";
    let sample = &sample;
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let label = provider.id();
                let harness = SandboxHarness::start(&format!("tool-{name}-{label}")).await;
                harness
                    .server()
                    .set_test_running_output_interval(Some(Duration::from_millis(50)));
                if let Some(stored) = stored {
                    let vault = ServerVault::new_for_runtime(None);
                    vault
                        .set_secret("connector.known", stored, PersistenceMode::MemoryOnly)
                        .expect("store secret");
                    harness.server().replace_test_vault(Arc::new(vault));
                }
                install_fake_cli_scripts(&harness, provider, &split_secret_scripts(sample));
                let port = harness.server().port();
                let phone = pair_phone(port).await;
                let app_frames = listen_until_the_turn_ends(port, None).await;
                let phone_frames = listen_until_the_turn_ends(port, Some(&phone)).await;
                let sid = start_turn(&harness, provider).await;
                let app_frames = app_frames.await.expect("app frames");
                let phone_frames = phone_frames.await.expect("phone frames");
                let snapshot = harness.wait_for_session_terminal(&sid).await;
                assert_eq!(answers(&snapshot), ["turn ok"], "{label}: {snapshot}");

                let rows = tool_rows(&snapshot);
                assert_eq!(rows.len(), 2, "{label}: {snapshot}");
                assert_only_the_secret_is_hidden(
                    rows[0]["output"]["text"].as_str().expect("output"),
                    before,
                    after,
                );
                for text in [&rows[0]["command"], &rows[0]["input"]["command"]] {
                    assert_only_the_secret_is_hidden(
                        text.as_str().expect("command"),
                        "./deploy.sh ",
                        " --verbose",
                    );
                }
                let edge = &rows[1]["output"];
                let edge_text = edge["text"].as_str().expect("edge output");
                assert_eq!(edge["truncated"], true, "{label}");
                assert_eq!(edge["totalBytes"], sample.edge.len(), "{label}");
                assert_eq!(edge_text.chars().count(), 16_004, "{label}");
                assert!(edge_text.starts_with(&"나".repeat(15_989)), "{label}");
                assert!(edge_text.ends_with("\n..."), "{label}");

                for frames in [&app_frames, &phone_frames] {
                    let told = told_items(frames);
                    let last = told
                        .iter()
                        .rfind(|item| item["id"] == rows[0]["id"])
                        .unwrap_or_else(|| panic!("{label}: no live row in {frames:?}"));
                    assert_eq!(last, &rows[0], "{label}");
                    let running: Vec<&str> = told
                        .iter()
                        .filter(|item| item["status"] == "in_progress")
                        .filter_map(|item| item["output"]["text"].as_str())
                        .collect();
                    if matches!(
                        provider,
                        SupportedProvider::Claude | SupportedProvider::Codex
                    ) {
                        assert!(running.is_empty(), "{label}: {running:?}");
                    } else {
                        assert_eq!(running.first(), Some(&"첫 줄 first line 끝\n"), "{label}");
                        assert_only_the_secret_is_hidden(
                            running.last().expect("running output"),
                            before,
                            " after-visible 끝\n",
                        );
                    }
                }

                let row_id = rows[0]["id"].as_str().expect("row id");
                let edge_id = rows[1]["id"].as_str().expect("edge row id");
                let mut seen = vec![
                    ("app frames".to_string(), app_frames.join("\n")),
                    ("phone frames".to_string(), phone_frames.join("\n")),
                ];
                for (reader, token) in [("app", SANDBOX_TOKEN), ("phone", phone.as_str())] {
                    for (path, visible) in [
                        (format!("/api/sessions/{sid}/snapshot"), "before-visible"),
                        (
                            format!("/api/sessions/{sid}/items/{row_id}/output"),
                            "after-visible",
                        ),
                        (
                            format!("/api/sessions/{sid}/items/{edge_id}/output"),
                            "나나",
                        ),
                        (
                            "/api/search/transcripts?q=before-visible".to_string(),
                            row_id,
                        ),
                        (format!("/api/sessions/{sid}/export"), "--verbose"),
                    ] {
                        let (status, text) =
                            request_as(port, Some(token), Method::GET, &path, &Value::Null).await;
                        assert_eq!(status, StatusCode::OK, "{label} {reader} {path}: {text}");
                        assert!(text.contains(visible), "{label} {reader} {path}: {text}");
                        seen.push((format!("{reader} {path}"), text));
                    }
                    for needle in hidden {
                        let (_, found) = request_as(
                            port,
                            Some(token),
                            Method::GET,
                            &format!("/api/search/transcripts?q={needle}"),
                            &Value::Null,
                        )
                        .await;
                        let found: Value = serde_json::from_str(&found).expect("search result");
                        assert_eq!(found["hits"], json!([]), "{label} {reader}: {found}");
                    }
                }
                for needle in hidden {
                    for (place, text) in &seen {
                        assert!(!text.contains(needle), "{label}: secret in {place}");
                    }
                    assert_eq!(
                        places_in_db(&harness, needle),
                        Vec::<String>::new(),
                        "{label}"
                    );
                }
                assert!(
                    !places_in_db(&harness, "after-visible").is_empty(),
                    "{label}"
                );
                harness.shutdown().await;
            }),
    )
    .await;
}
