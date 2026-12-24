use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use http::header::{AUTHORIZATION, HOST};
use http::{HeaderValue, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::{TEST_TOKEN, TestServer, pair_device_with_scope, send_http};

async fn connect_ws_conn_id(
    port: u16,
    bearer: &str,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    String,
) {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut req = url.into_client_request().expect("ws req");
    req.headers_mut().insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {bearer}")).expect("ws auth"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");
    let hello = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("hello timeout")
        .expect("hello item")
        .expect("hello ok");
    let hello_json: Value = serde_json::from_str(hello.to_text().expect("text")).expect("json");
    assert_eq!(hello_json["type"], "hello");
    let conn_id = hello_json["connectionId"]
        .as_str()
        .expect("hello.connectionId")
        .to_string();
    (ws, conn_id)
}

async fn snapshot_with_conn(port: u16, id: &str, connection_id: &str) -> Value {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method("GET")
        .uri(format!("/api/sessions/{id}/snapshot"))
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
        .header("x-af-connection-id", connection_id)
        .body(Full::new(Bytes::new()))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

async fn rejection(port: u16, path: &str, bearer: Option<&str>, body: Value) -> (u16, String) {
    let (status, reply) = send_http(port, "POST", path, bearer, Some(&body)).await;
    (
        status.as_u16(),
        reply["error"]["code"]
            .as_str()
            .expect("error code")
            .to_owned(),
    )
}

async fn create_parent(server: &TestServer, body: Value) -> String {
    let workspace = server.root.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let mut input = json!({"cwd": workspace, "provider":"codex", "role":"worker"});
    input
        .as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    let (status, result) = send_http(
        server.port(),
        "POST",
        "/api/sessions",
        Some(TEST_TOKEN),
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{result}");
    result["sessionId"].as_str().unwrap().to_owned()
}

async fn snapshot(port: u16, id: &str) -> Value {
    let (status, body) = send_http(
        port,
        "GET",
        &format!("/api/sessions/{id}/snapshot"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn child<'a>(snapshot: &'a Value, id: &str) -> Option<&'a Value> {
    snapshot["items"]
        .as_array()?
        .iter()
        .map(|entry| &entry["item"])
        .find(|item| item["kind"] == "subagent" && item["childThreadId"] == id)
}

fn child_started_as(snapshot: &Value, id: &str, state: &str) -> bool {
    child(snapshot, id).is_some_and(|item| {
        item["status"] == state
            && snapshot["threads"].as_array().is_some_and(|threads| {
                threads
                    .iter()
                    .any(|thread| thread["id"] == id && thread["parentItemId"] == item["id"])
            })
    })
}

async fn wait_for(port: u16, id: &str, connection_id: &str, first: &str, sibling: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let current = snapshot_with_conn(port, id, connection_id).await;
            if child_started_as(&current, "first", first)
                && child_started_as(&current, "sibling", sibling)
                && (first == "in_progress" || current["session"]["status"] == "idle")
            {
                return current;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("subagent snapshot")
}

#[tokio::test]
async fn subagent_stop_rejects_in_contract_order_without_interrupting_the_parent() {
    let server = TestServer::start("subagent-stop").await;
    let port = server.port();
    let cli = server.root.join("fake-codex");
    let gate = server.root.join("release");
    let script = r#"#!/bin/sh
echo invoked >> "$0.calls"
printf '%s\n' '{"type":"thread.started","thread_id":"root"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"spawn-a","type":"collab_agent_tool_call","tool":"spawn_agent","status":"completed","receiver_thread_ids":["first"],"agents_states":{"first":{"status":"running"}}}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"spawn-b","type":"collab_agent_tool_call","tool":"spawn_agent","status":"completed","receiver_thread_ids":["sibling"],"agents_states":{"sibling":{"status":"running"}}}}'
ticks=0
while [ ! -f "$(dirname "$0")/release" ] && [ "$ticks" -lt 300 ]; do
    sleep 0.05
    ticks=$((ticks + 1))
done
printf '%s\n' '{"type":"item.completed","item":{"id":"wait-a","type":"collab_agent_tool_call","tool":"wait","status":"completed","receiver_thread_ids":["first"],"agents_states":{"first":{"status":"completed"}}}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"end","type":"agent_message","text":"done"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;
    fs::write(&cli, script).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    server.srv.set_test_provider_bin(Some(cli.clone()));
    let viewer = pair_device_with_scope(port, "viewer", None, "mobile:readonly").await;
    let owner = Some(TEST_TOKEN);
    let readonly = Some(viewer.token.as_str());
    let absent = "/api/sessions/missing/subagents/stop";
    assert_eq!(
        rejection(port, absent, None, json!({})).await,
        (401, "unauthorized".to_owned())
    );
    for who in [owner, readonly] {
        assert_eq!(
            rejection(port, absent, who, json!({})).await,
            (404, "subagent_not_found".to_owned())
        );
    }
    assert_eq!(
        rejection(port, "/api/sessions/missing/interrupt", readonly, json!({})).await,
        (403, "forbidden".to_owned())
    );
    let other = create_parent(&server, json!({})).await;
    let blocked = create_parent(&server, json!({"autonomy":"read_only"})).await;
    assert_eq!(
        rejection(
            port,
            &format!("/api/sessions/{blocked}/subagents/stop"),
            owner,
            json!({})
        )
        .await,
        (403, "forbidden".to_owned())
    );
    let (ws, conn_id) = connect_ws_conn_id(port, TEST_TOKEN).await;
    let id = create_parent(&server, json!({"text":"start"})).await;
    let path = format!("/api/sessions/{id}/subagents/stop");
    let before = wait_for(port, &id, &conn_id, "in_progress", "in_progress").await;
    let first = child(&before, "first").unwrap();
    assert!(first.get("controlId").is_none() && first.get("controllable").is_none());
    let body = json!({"itemId": first["id"], "controlId":"unissued"});
    assert_eq!(
        rejection(port, &path, readonly, json!({})).await,
        (403, "forbidden".to_owned())
    );
    for malformed in [
        json!({"itemId":first["id"]}),
        json!([first["id"], "unissued"]),
        json!({"itemId":first["id"], "controlId":" "}),
        json!({"itemId":first["id"], "controlId":"unissued", "extra":true}),
    ] {
        assert_eq!(
            rejection(port, &path, owner, malformed).await,
            (400, "invalid_request".to_owned())
        );
    }
    assert_eq!(
        rejection(
            port,
            &format!("/api/sessions/{other}/subagents/stop"),
            owner,
            body.clone()
        )
        .await,
        (404, "subagent_not_found".to_owned())
    );
    assert_eq!(
        rejection(
            port,
            &path,
            owner,
            json!({"itemId":"absent", "controlId":"unissued"})
        )
        .await,
        (404, "subagent_not_found".to_owned())
    );
    for _ in 0..2 {
        assert_eq!(
            rejection(port, &path, owner, body.clone()).await,
            (409, "subagent_not_controllable".to_owned())
        );
    }
    let after = snapshot_with_conn(port, &id, &conn_id).await;
    for key in ["items", "threads", "turns"] {
        assert_eq!(after[key], before[key]);
    }
    fs::write(gate, "").unwrap();
    let settled = wait_for(port, &id, &conn_id, "completed", "in_progress").await;
    let sibling = child(&settled, "sibling").unwrap();
    assert_eq!(
        rejection(
            port,
            &path,
            owner,
            json!({"itemId":sibling["id"], "controlId":"unissued"})
        )
        .await,
        (409, "subagent_not_controllable".to_owned())
    );
    assert_eq!(
        rejection(port, &path, owner, body).await,
        (409, "subagent_stale".to_owned())
    );
    let (status, _) = send_http(
        port,
        "DELETE",
        "/api/mobile/devices/current",
        readonly,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        rejection(port, absent, readonly, json!({})).await,
        (401, "unauthorized".to_owned())
    );
    assert_eq!(
        fs::read_to_string(cli.with_extension("calls")).unwrap(),
        "invoked\n"
    );
    drop(ws);
    server.stop().await;
}

const SUPERVISED_CLAUDE: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
kind=unexpected
case " $* " in
    " --version " | " auth status ") kind=discovery ;;
    *" --input-format stream-json --permission-prompt-tool stdio "*) kind=turn ;;
esac
echo "$kind" >> "$0.calls"
case "$kind" in
    turn) ;;
    discovery) exit 0 ;;
    *) exit 64 ;;
esac
exec 3<&0
cat <&3 > "$0.stdin" &
writer=$!
exec 3<&-
for child in first sibling; do
    printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"%s","name":"Agent","input":{}}]}}\n' "$child"
done
for child in first sibling; do
    printf '{"type":"system","subtype":"task_started","task_id":"task-%s","tool_use_id":"%s","task_type":"local_agent","description":"started %s"}\n' "$child" "$child" "$child"
done
ticks=0
while [ ! -f "$(dirname "$0")/release" ] && [ "$ticks" -lt 300 ]; do
    sleep 0.05
    ticks=$((ticks + 1))
done
printf '%s\n' '{"type":"system","subtype":"task_notification","task_id":"task-first","tool_use_id":"first","status":"stopped"}'
printf '%s\n' '{"type":"system","subtype":"task_notification","task_id":"task-sibling","tool_use_id":"sibling","status":"completed"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"claude-root"}'
ticks=0
while kill -0 "$writer" 2>/dev/null && [ "$ticks" -lt 100 ]; do
    sleep 0.05
    ticks=$((ticks + 1))
done
if kill -KILL "$writer" 2>/dev/null; then
    wait "$writer" 2>/dev/null
    echo open > "$0.capture"
else
    wait "$writer"
    echo "closed $?" > "$0.capture"
fi
exit 0
"#;

#[tokio::test]
async fn supervised_claude_fixture_reaps_its_stdin_writer_while_stdin_stays_open() {
    let server = TestServer::start("subagent-claude-open-stdin").await;
    let cli = server.root.join("fake-claude");
    fs::write(&cli, SUPERVISED_CLAUDE).unwrap();
    fs::write(server.root.join("release"), "").unwrap();
    let mut process = tokio::process::Command::new("/bin/sh")
        .arg(&cli)
        .args([
            "--input-format",
            "stream-json",
            "--permission-prompt-tool",
            "stdio",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut held_stdin = process.stdin.take().unwrap();
    held_stdin.write_all(b"held\n").await.unwrap();
    held_stdin.flush().await.unwrap();
    let output = tokio::time::timeout(Duration::from_secs(10), process.wait_with_output())
        .await
        .expect("fixture and its stdin writer must exit while stdin is open")
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read_to_string(cli.with_extension("capture")).unwrap(),
        "open\n"
    );
    assert_eq!(
        fs::read_to_string(cli.with_extension("stdin")).unwrap(),
        "held\n"
    );
    drop(held_stdin);
    server.stop().await;
}

#[tokio::test]
async fn supervised_claude_siblings_stay_observe_only_without_stdin_control() {
    let server = TestServer::start("subagent-claude").await;
    let port = server.port();
    let cli = server.root.join("fake-claude");
    fs::write(&cli, SUPERVISED_CLAUDE).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    server.srv.set_test_provider_bin(Some(cli.clone()));
    let writer = pair_device_with_scope(port, "writer", None, "mobile:standard").await;
    let revoked = pair_device_with_scope(port, "revoked", None, "mobile:standard").await;
    let viewer = pair_device_with_scope(port, "viewer", None, "mobile:readonly").await;
    let claude = json!({"provider":"claude", "autonomy":"supervised"});
    let other = create_parent(&server, claude.clone()).await;
    let mut started = claude;
    started["text"] = json!("start");
    let (ws, conn_id) = connect_ws_conn_id(port, TEST_TOKEN).await;
    let id = create_parent(&server, started).await;
    let path = format!("/api/sessions/{id}/subagents/stop");
    let other_path = format!("/api/sessions/{other}/subagents/stop");
    let before = wait_for(port, &id, &conn_id, "in_progress", "in_progress").await;
    let requests = ["first", "sibling"].map(|name| {
        let item = child(&before, name).unwrap();
        assert_eq!(item["description"], format!("started {name}"));
        assert!(item.get("controlId").is_none() && item.get("controllable").is_none());
        json!({"itemId":item["id"], "controlId":"unissued"})
    });
    for request in &requests {
        for (target, bearer, expected) in [
            (&path, TEST_TOKEN, (409, "subagent_not_controllable")),
            (
                &path,
                writer.token.as_str(),
                (409, "subagent_not_controllable"),
            ),
            (
                &path,
                revoked.token.as_str(),
                (409, "subagent_not_controllable"),
            ),
            (&path, viewer.token.as_str(), (403, "forbidden")),
            (
                &other_path,
                writer.token.as_str(),
                (404, "subagent_not_found"),
            ),
        ] {
            assert_eq!(
                rejection(port, target, Some(bearer), request.clone()).await,
                (expected.0, expected.1.to_owned())
            );
        }
    }
    let (status, reply) = send_http(
        port,
        "DELETE",
        &format!("/api/mobile/devices/{}", revoked.session_id),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    for request in &requests {
        assert_eq!(
            rejection(port, &path, Some(&revoked.token), request.clone()).await,
            (401, "unauthorized".to_owned())
        );
    }
    let after = snapshot_with_conn(port, &id, &conn_id).await;
    for key in ["items", "threads", "turns"] {
        assert_eq!(after[key], before[key]);
    }
    let launches = || -> Vec<String> {
        fs::read_to_string(cli.with_extension("calls"))
            .unwrap()
            .lines()
            .filter(|kind| *kind != "discovery")
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(launches(), ["turn"]);
    fs::write(server.root.join("release"), "").unwrap();
    let settled = wait_for(port, &id, &conn_id, "cancelled", "completed").await;
    for request in &requests {
        assert_eq!(
            rejection(port, &path, Some(&writer.token), request.clone()).await,
            (409, "subagent_stale".to_owned())
        );
    }
    assert_eq!(
        snapshot_with_conn(port, &id, &conn_id).await["items"],
        settled["items"]
    );
    assert_eq!(
        fs::read_to_string(cli.with_extension("capture")).unwrap(),
        "closed 0\n"
    );
    let input = fs::read_to_string(cli.with_extension("stdin")).unwrap();
    let kinds: Vec<Value> = input
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["type"].clone())
        .collect();
    assert_eq!(kinds, [json!("user")]);
    assert_eq!(launches(), ["turn"]);
    drop(ws);
    server.stop().await;
}

#[tokio::test]
async fn reused_child_thread_keeps_the_previous_item_stale() {
    let server = TestServer::start("subagent-reuse").await;
    let port = server.port();
    let cli = server.root.join("fake-codex");
    let script = r#"#!/bin/sh
printf '%s\n' '{"type":"thread.started","thread_id":"root"}'
if [ -f "$0.next" ]; then
    printf '%s\n' '{"type":"item.completed","item":{"id":"new","type":"collab_agent_tool_call","tool":"spawn_agent","status":"completed","receiver_thread_ids":["reused"],"agents_states":{"reused":{"status":"running"}}}}'
else
    printf '%s\n' '{"type":"item.completed","item":{"id":"old","type":"collab_agent_tool_call","tool":"spawn_agent","status":"declined","receiver_thread_ids":["reused"]}}'
fi
printf '%s\n' '{"type":"item.completed","item":{"id":"end","type":"agent_message","text":"done"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;
    fs::write(&cli, script).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    server.srv.set_test_provider_bin(Some(cli.clone()));
    let owner = Some(TEST_TOKEN);
    let id = create_parent(&server, json!({"text":"first"})).await;
    let path = format!("/api/sessions/{id}/subagents/stop");
    let settled = async |turns: usize| {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let current = snapshot(port, &id).await;
                if current["turns"].as_array().unwrap().len() == turns
                    && current["session"]["status"] == "idle"
                {
                    return current;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("settled turns")
    };
    let previous = settled(1).await;
    let old = child(&previous, "reused").unwrap();
    assert_eq!(old["status"], "declined");
    fs::write(cli.with_extension("next"), "").unwrap();
    let (status, reply) = send_http(
        port,
        "POST",
        &format!("/api/sessions/{id}/messages"),
        owner,
        Some(&json!({"text":"second"})),
    )
    .await;
    assert!(status.is_success(), "{reply}");
    let current = settled(2).await;
    let thread = current["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "reused")
        .unwrap();
    let active = &thread["parentItemId"];
    assert_ne!(*active, old["id"]);
    assert!(
        current["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["item"] == *old)
    );
    for (item, code) in [
        (&old["id"], "subagent_stale"),
        (active, "subagent_not_controllable"),
    ] {
        assert_eq!(
            rejection(
                port,
                &path,
                owner,
                json!({"itemId":item, "controlId":"unissued"})
            )
            .await,
            (409, code.to_owned())
        );
    }
    let after = snapshot(port, &id).await;
    assert_eq!(after["items"], current["items"]);
    assert_eq!(after["threads"], current["threads"]);
    server.stop().await;
}
