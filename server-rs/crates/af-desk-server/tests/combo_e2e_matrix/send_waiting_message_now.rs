use std::path::PathBuf;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{TurnProvenance, park_queued_turn_provenance_db};
use af_desk_server::providers::SupportedProvider;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use crate::common::fake_provider::write_executable;
use crate::common::sandbox_env::{SANDBOX_TOKEN, SandboxHarness};
use crate::common::waiting_messages::{
    answer, answers_when_idle, calls, install, send, snapshot, start_held,
};

async fn call_as(
    harness: &SandboxHarness,
    token: &str,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let port = harness.server().port();
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(body.to_string())))
        .expect("request");
    let response = sender.send_request(request).await.expect("send");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn phone(harness: &SandboxHarness, scope: &str, projects: &[&str]) -> String {
    let (status, pair) = call_as(
        harness,
        SANDBOX_TOKEN,
        Method::POST,
        "/api/network/mobile-pair",
        json!({ "allowLoopback": true, "scope": scope, "projectIds": projects }),
    )
    .await;
    assert!(status.is_success(), "{pair}");
    let (status, device) = call_as(
        harness,
        SANDBOX_TOKEN,
        Method::POST,
        "/api/auth/pair/exchange",
        json!({
            "code": pair["code"],
            "env": pair["environmentId"],
            "deviceId": format!("phone-{scope}-{}", projects.join("-")),
            "deviceName": "Phone",
            "platform": "ios",
        }),
    )
    .await;
    assert!(status.is_success(), "{device}");
    device["sessionToken"].as_str().expect("token").to_string()
}

async fn waiting(harness: &SandboxHarness, sid: &str) -> Vec<(String, String)> {
    let (status, queue) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    queue["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|row| {
            (
                row["input"]["text"].as_str().expect("text").to_string(),
                format!(
                    "/api/sessions/{sid}/queue/{}",
                    row["id"].as_str().expect("id")
                ),
            )
        })
        .collect()
}

async fn waiting_path(harness: &SandboxHarness, sid: &str, text: &str) -> String {
    waiting(harness, sid)
        .await
        .into_iter()
        .find(|(said, _)| said == text)
        .unwrap_or_else(|| panic!("{text} is not waiting"))
        .1
}

fn open_db(harness: &SandboxHarness) -> DeskDb {
    DeskDb::open(
        &harness.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

#[tokio::test]
async fn every_provider_sends_the_chosen_message_now_and_the_rest_in_order() {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("now-{}", provider.id())).await;
        let sid = start_held(&harness, provider).await;
        let chosen = waiting_path(&harness, &sid, "three").await;
        let (status, sent) = harness
            .request(Method::POST, &format!("{chosen}/send-now"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{}: {sent}", provider.id());
        assert_eq!(sent["status"], "steered", "{sent}");
        assert_eq!(sent["sent"]["input"]["text"], "three", "{sent}");
        assert_eq!(sent["messages"].as_array().map(Vec::len), Some(1), "{sent}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-3"),
                answer("three", "completed", "reply-2"),
            ],
            "{}",
            provider.id()
        );
        assert_eq!(calls(&harness), 3, "{}", provider.id());
        let (status, again) = harness
            .request(Method::POST, &format!("{chosen}/send-now"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{again}");
        assert_eq!(again["error"]["code"], "already_sent", "{again}");
        harness.shutdown().await;
    }
}

fn install_recording(harness: &SandboxHarness, provider: SupportedProvider) -> PathBuf {
    install(harness, provider);
    let binary = harness.bin_dir.join(provider.descriptor().binary_name);
    let recorded = harness.root.join("arguments");
    let script = std::fs::read_to_string(&binary).expect("fake CLI");
    let recording = format!(
        "set -eu\nprintf '%s\\n' \"$*\" >> \"{}\"\n",
        recorded.display()
    );
    assert!(script.contains("set -eu\n"));
    write_executable(&binary, &script.replacen("set -eu\n", &recording, 1));
    recorded
}

#[tokio::test]
async fn a_message_left_in_a_resting_session_is_sent_alone_with_its_senders_rights() {
    for (sender, full_access) in [("mobile:standard", false), ("desktop_owner:local", true)] {
        let harness = SandboxHarness::start(&format!("resting-now-{full_access}")).await;
        let recorded = install_recording(&harness, SupportedProvider::ALL[0]);
        let (status, created) = harness
            .request(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": SupportedProvider::ALL[0].id(),
                    "autonomy": "full",
                    "cwd": harness.repo_dir.display().to_string(),
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        let db = open_db(&harness);
        let add = |text: &str| {
            db.append_session_turn_message(
                &sid,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Owner,
            )
            .expect("append")
        };
        let first = add("one");
        let left = add("two");
        db.complete_session_turn(
            &sid,
            first["threadId"].as_str().expect("thread"),
            first["turnId"].as_str().expect("turn"),
            "done",
            None,
            None,
        )
        .expect("complete");
        park_queued_turn_provenance_db(
            &db,
            &sid,
            left["turnId"].as_str().expect("turn"),
            TurnProvenance::for_actor(sender),
        )
        .expect("park");

        let path = waiting_path(&harness, &sid, "two").await;
        let (status, sent) = harness
            .request(Method::POST, &format!("{path}/send-now"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{sent}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await,
            [
                answer("one", "completed", "done"),
                answer("two", "completed", "reply-1"),
            ],
            "{sender}"
        );
        let arguments = std::fs::read_to_string(&recorded).expect("arguments");
        assert_eq!(
            arguments.contains("--dangerously-skip-permissions"),
            full_access,
            "{sender}: {arguments}"
        );
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn an_emergency_stop_refuses_send_now_and_keeps_the_message() {
    let harness = SandboxHarness::start("estop-now").await;
    let db = open_db(&harness);
    let sid = start_held(&harness, SupportedProvider::ALL[0]).await;
    let path = waiting_path(&harness, &sid, "two").await;
    db.set_estop(true).expect("estop");
    let (status, refused) = harness
        .request(Method::POST, &format!("{path}/send-now"), Some(json!({})))
        .await;
    assert!(status.is_client_error(), "{status} {refused}");
    assert_eq!(waiting(&harness, &sid).await.len(), 2);
    let snap = snapshot(&harness, &sid).await;
    assert_eq!(snap["turns"][0]["status"], "running", "{snap:#}");
    assert_eq!(calls(&harness), 1);
    harness.shutdown().await;
}

#[tokio::test]
async fn a_phone_changes_only_what_a_phone_sent_in_a_project_it_may_use() {
    let harness = SandboxHarness::start("phone-queue").await;
    let db = open_db(&harness);
    let sid = start_held(&harness, SupportedProvider::ALL[0]).await;
    let mut projects = Vec::new();
    for name in ["mine", "other"] {
        let dir = harness.root.join(name);
        std::fs::create_dir_all(&dir).expect("project dir");
        let (status, made) = harness
            .request(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": dir.display().to_string() })),
            )
            .await;
        assert!(status.is_success(), "{made}");
        projects.push(made["project"]["id"].as_str().expect("id").to_string());
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET project_id = ?1 WHERE id = ?2",
            [&projects[0], &sid],
        )?;
        Ok(())
    })
    .expect("bind project");

    let mine = phone(&harness, "mobile:standard", &[&projects[0]]).await;
    let stranger = phone(&harness, "mobile:standard", &[&projects[1]]).await;
    let viewer = phone(&harness, "mobile:readonly", &[&projects[0]]).await;
    for text in ["from phone", "drop this"] {
        let (status, sent) = call_as(
            &harness,
            &mine,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            json!({ "text": text }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{sent}");
        assert_eq!(sent["status"], "queued", "{sent}");
    }
    let before = waiting(&harness, &sid).await;
    let own = waiting_path(&harness, &sid, "from phone").await;
    let owners = waiting_path(&harness, &sid, "two").await;
    for (token, path, code) in [
        (&mine, &owners, "owner_required"),
        (&stranger, &own, "project_forbidden"),
        (&viewer, &own, "forbidden"),
    ] {
        for (method, path) in [
            (Method::PATCH, path.clone()),
            (Method::DELETE, path.clone()),
            (Method::POST, format!("{path}/send-now")),
        ] {
            let (status, refused) = call_as(
                &harness,
                token,
                method.clone(),
                &path,
                json!({ "text": "changed" }),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {refused}");
            assert_eq!(refused["error"]["code"], code, "{method} {path}: {refused}");
        }
    }
    assert_eq!(waiting(&harness, &sid).await, before);
    let snap = snapshot(&harness, &sid).await;
    assert_eq!(snap["turns"][0]["status"], "running", "{snap:#}");

    let (status, edited) = call_as(
        &harness,
        &mine,
        Method::PATCH,
        &own,
        json!({ "text": "phone edited" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    let dropped = waiting_path(&harness, &sid, "drop this").await;
    let (status, removed) = call_as(&harness, &mine, Method::DELETE, &dropped, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    let (status, sent) = call_as(
        &harness,
        &mine,
        Method::POST,
        &format!("{own}/send-now"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("one", "interrupted", ""),
            answer("two", "completed", "reply-3"),
            answer("three", "completed", "reply-4"),
            answer("phone edited", "completed", "reply-2"),
            answer("", "interrupted", ""),
        ]
    );
    send(&harness, &sid, "later").await;
    harness.shutdown().await;
}
