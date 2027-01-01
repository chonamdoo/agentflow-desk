use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{
    TurnProvenance, park_queued_turn_provenance_db, remember_turn_sender_db,
};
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

const MISSING_SESSION: &str = "00000000-0000-4000-8000-000000000000";

pub(super) async fn call_as(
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

pub(super) async fn phone(harness: &SandboxHarness, scope: &str, projects: &[&str]) -> String {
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

pub(super) async fn waiting_path(harness: &SandboxHarness, sid: &str, text: &str) -> String {
    waiting(harness, sid)
        .await
        .into_iter()
        .find(|(said, _)| said == text)
        .unwrap_or_else(|| panic!("{text} is not waiting"))
        .1
}

pub(super) fn open_db(harness: &SandboxHarness) -> DeskDb {
    DeskDb::open(
        &harness.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

#[tokio::test]
async fn every_provider_sends_the_chosen_message_now_and_the_rest_in_order() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let harness = SandboxHarness::start(&format!("now-{}", provider.id())).await;
                let sid = start_held(&harness, provider).await;
                let chosen = waiting_path(&harness, &sid, "three").await;
                let (status, sent) = harness
                    .request(Method::POST, &format!("{chosen}/send-now"), Some(json!({})))
                    .await;
                assert_eq!(status, StatusCode::OK, "{}: {sent}", provider.id());
                assert_eq!(sent["status"], "steered", "{}: {sent}", provider.id());
                assert_eq!(
                    sent["sent"]["input"]["text"],
                    "three",
                    "{}: {sent}",
                    provider.id()
                );
                assert_eq!(
                    sent["messages"].as_array().map(Vec::len),
                    Some(1),
                    "{}: {sent}",
                    provider.id()
                );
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
                assert_eq!(status, StatusCode::CONFLICT, "{}: {again}", provider.id());
                assert_eq!(
                    again["error"]["code"],
                    "already_sent",
                    "{}: {again}",
                    provider.id()
                );
                harness.shutdown().await;
            }),
    )
    .await;
}

const FULL_ACCESS: &str = "--dangerously-skip-permissions";
const RUN_MARK: &str = "@@run ";

pub(super) fn install_recording(harness: &SandboxHarness, provider: SupportedProvider) -> PathBuf {
    install(harness, provider);
    let binary = harness.bin_dir.join(provider.descriptor().binary_name);
    let recorded = harness.root.join("arguments");
    let mut script = std::fs::read_to_string(&binary).expect("fake CLI");
    for (line, added) in [
        (
            "set -eu\n",
            include_str!("../fixtures/fake_acp_asks_to_run.sh").replace("__SESSION__", "s-1")
                + "arguments=\"$*\"\n",
        ),
        (
            "take() {\n",
            format!(
                r#"  printf '{RUN_MARK}%s\n' "$arguments" >> "{0}"
  case "$arguments" in --no-memory*) ask_to_run; printf '%s\n' "$answer" >> "{0}" ;; esac
"#,
                recorded.display()
            ),
        ),
    ] {
        assert!(script.contains(line));
        script = script.replacen(line, &format!("{line}{added}"), 1);
    }
    write_executable(&binary, &script);
    recorded
}

pub(super) fn recorded_runs(recorded: &Path) -> Vec<String> {
    std::fs::read_to_string(recorded)
        .expect("arguments")
        .split(RUN_MARK)
        .skip(1)
        .map(ToString::to_string)
        .collect()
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
        let runs = recorded_runs(&recorded);
        assert_eq!(runs.len(), 1, "{sender}: {runs:#?}");
        assert_eq!(
            runs[0].contains(FULL_ACCESS),
            full_access,
            "{sender}: {runs:#?}"
        );
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_retry_after_send_now_keeps_the_rights_of_the_message_it_repeats() {
    for phone_waits in [true, false] {
        let harness = SandboxHarness::start(&format!("retry-now-{phone_waits}")).await;
        let recorded = install_recording(&harness, SupportedProvider::ALL[0]);
        std::fs::write(harness.root.join("hold-1"), "1").expect("hold");
        let (status, created) = harness
            .request(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": SupportedProvider::ALL[0].id(),
                    "autonomy": "full",
                    "text": "one",
                    "cwd": harness.repo_dir.display().to_string(),
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        tokio::time::timeout(Duration::from_secs(20), async {
            while calls(&harness) == 0 {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("the first answer starts");

        let phone = phone(&harness, "mobile:standard", &[]).await;
        let (two, three) = if phone_waits {
            (phone.as_str(), SANDBOX_TOKEN)
        } else {
            (SANDBOX_TOKEN, phone.as_str())
        };
        for (token, text) in [(two, "two"), (three, "three")] {
            let (status, sent) = call_as(
                &harness,
                token,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                json!({ "text": text }),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{sent}");
            assert_eq!(sent["status"], "queued", "{sent}");
        }
        let path = waiting_path(&harness, &sid, "three").await;
        let (status, sent) = harness
            .request(Method::POST, &format!("{path}/send-now"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{sent}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-3"),
                answer("three", "completed", "reply-2"),
            ]
        );

        let (status, retried) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/resume-recovery"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{retried}");
        assert_eq!(retried["alreadyQueued"], false, "{retried}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await.last(),
            Some(&answer("", "completed", "reply-4"))
        );
        let runs = recorded_runs(&recorded);
        assert!(
            phone_waits || runs.last().is_some_and(|run| run.contains("two")),
            "only a full access prompt is an argument: {runs:#?}"
        );
        let full_access: Vec<bool> = runs.iter().map(|run| run.contains(FULL_ACCESS)).collect();
        assert_eq!(
            full_access,
            [true, phone_waits, !phone_waits, !phone_waits],
            "phone waits: {phone_waits} {runs:#?}"
        );
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_message_that_picked_another_provider_is_checked_and_sent_as_that_provider() {
    let pairs: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .zip(SupportedProvider::ALL.into_iter().cycle().skip(1))
        .collect();
    futures_util::future::join_all(pairs.into_iter().map(|(from, to)| async move {
        let case = format!("{} to {}", from.id(), to.id());
        let harness = SandboxHarness::start(&format!("now-pick-{}-{}", from.id(), to.id())).await;
        let db = open_db(&harness);
        let sid = start_held(&harness, from).await;
        install(&harness, to);
        let (status, queued) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({
                    "text": "picked",
                    "modelSelection": { "provider": to.id(), "model": "default" },
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{case}: {queued}");
        assert_eq!(queued["status"], "queued", "{case}: {queued}");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET model = 'not-in-the-list' WHERE id = ?1",
                [&sid],
            )?;
            Ok(())
        })
        .expect("session model");

        let plain = waiting_path(&harness, &sid, "two").await;
        let (status, refused) = harness
            .request(Method::POST, &format!("{plain}/send-now"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{case}: {refused}");
        assert_eq!(
            refused["error"]["code"], "model_not_allowed",
            "{case}: {refused}"
        );
        assert_eq!(waiting(&harness, &sid).await.len(), 3, "{case}");
        assert_eq!(calls(&harness), 1, "{case}");

        let picked = waiting_path(&harness, &sid, "picked").await;
        let (status, sent) = harness
            .request(Method::POST, &format!("{picked}/send-now"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{case}: {sent}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-3"),
                answer("three", "completed", "reply-4"),
                answer("picked", "completed", "reply-2"),
            ],
            "{case}"
        );
        let snap = snapshot(&harness, &sid).await;
        assert_eq!(snap["session"]["provider"], to.id(), "{case}");
        harness.shutdown().await;
    }))
    .await;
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

async fn two_projects(harness: &SandboxHarness) -> Vec<String> {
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
    projects
}

#[tokio::test]
async fn a_project_limited_phone_is_told_owner_required_only_for_a_chat_it_can_read() {
    let harness = SandboxHarness::start("phone-projectless").await;
    let db = open_db(&harness);
    let sid = start_held(&harness, SupportedProvider::ALL[0]).await;
    let projects = two_projects(&harness).await;
    let limited = phone(&harness, "mobile:standard", &[&projects[0]]).await;
    let chosen = waiting_path(&harness, &sid, "three").await;
    let before = waiting(&harness, &sid).await;
    let session = format!("/api/sessions/{sid}");
    let readable = (StatusCode::FORBIDDEN, "owner_required");
    let unseen = (StatusCode::NOT_FOUND, "session_not_found");
    for (role, af_run, project, (denied, code)) in [
        ("orchestrator", None, None, readable),
        ("worker", Some("run-1"), None, readable),
        ("worker", None, None, readable),
        ("orchestrator", None, Some(&projects[1]), unseen),
        ("worker", Some("run-1"), Some(&projects[1]), unseen),
        ("worker", None, Some(&projects[1]), unseen),
    ] {
        let kind = format!("{role} {af_run:?} {project:?}");
        db.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE sessions SET role = ?2, af_run = ?3, project_id = ?4 WHERE id = ?1",
                (&sid, role, af_run, project),
            )?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .expect("session kind");
        let (status, read) = call_as(&harness, &limited, Method::GET, &session, json!({})).await;
        assert_eq!(
            status == StatusCode::OK,
            denied == StatusCode::FORBIDDEN,
            "{kind}: {read}"
        );
        for (method, path) in [
            (Method::PATCH, chosen.clone()),
            (Method::DELETE, chosen.clone()),
            (Method::POST, format!("{chosen}/send-now")),
        ] {
            for (path, (denied, code)) in [
                (path.replace(&sid, MISSING_SESSION), unseen),
                (path, (denied, code)),
            ] {
                let body = json!({ "text": "changed" });
                let (status, refused) =
                    call_as(&harness, &limited, method.clone(), &path, body).await;
                assert_eq!(status, denied, "{kind} {method} {path}: {refused}");
                assert_eq!(refused["error"]["code"], code, "{kind} {method} {path}");
            }
        }
        assert_eq!(waiting(&harness, &sid).await, before, "{kind}");
    }
    assert_eq!(calls(&harness), 1);
    harness.shutdown().await;
}

#[tokio::test]
async fn a_phone_deletes_and_sends_what_a_person_sent_in_a_project_it_may_use() {
    let harness = SandboxHarness::start("phone-queue").await;
    let db = open_db(&harness);
    let sid = start_held(&harness, SupportedProvider::ALL[0]).await;
    let projects = two_projects(&harness).await;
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
    let owners = waiting_path(&harness, &sid, "three").await;
    let edit = |path: &str| vec![(Method::PATCH, path.to_string())];
    let every = |path: &str| {
        vec![
            (Method::PATCH, path.to_string()),
            (Method::DELETE, path.to_string()),
            (Method::POST, format!("{path}/send-now")),
        ]
    };
    let owner_only = (StatusCode::FORBIDDEN, "owner_required");
    let unseen = (StatusCode::NOT_FOUND, "session_not_found");
    let read_only = (StatusCode::FORBIDDEN, "forbidden");
    for (token, calls, (denied, code)) in [
        (&mine, edit(&owners), owner_only),
        (&mine, edit(&own), owner_only),
        (&stranger, every(&owners), unseen),
        (&stranger, every(&own), unseen),
        (&viewer, every(&owners), read_only),
        (&viewer, every(&own), read_only),
    ] {
        for (method, path) in calls {
            let (status, refused) = call_as(
                &harness,
                token,
                method.clone(),
                &path,
                json!({ "text": "changed" }),
            )
            .await;
            assert_eq!(status, denied, "{method} {path}: {refused}");
            assert_eq!(refused["error"]["code"], code, "{method} {path}: {refused}");
            if denied == StatusCode::NOT_FOUND {
                let (status, missing) = call_as(
                    &harness,
                    token,
                    method.clone(),
                    &path.replace(&sid, MISSING_SESSION),
                    json!({ "text": "changed" }),
                )
                .await;
                assert_eq!(status, denied, "{method} {path}: {missing}");
                assert_eq!(
                    refused.to_string().replace(&sid, MISSING_SESSION),
                    missing.to_string(),
                    "{method} {path}"
                );
            }
        }
    }
    assert_eq!(waiting(&harness, &sid).await, before);
    let snap = snapshot(&harness, &sid).await;
    assert_eq!(snap["turns"][0]["status"], "running", "{snap:#}");

    let dropped = waiting_path(&harness, &sid, "drop this").await;
    for path in [&dropped, &owners] {
        let (status, removed) = call_as(&harness, &mine, Method::DELETE, path, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{removed}");
    }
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
            answer("", "interrupted", ""),
            answer("from phone", "completed", "reply-2"),
            answer("", "interrupted", ""),
        ]
    );
    let late = (StatusCode::CONFLICT, "already_sent");
    for (token, edit, other) in [(&mine, owner_only, late), (&stranger, unseen, unseen)] {
        for path in [&own, &dropped, &owners] {
            for (method, path, (status, code)) in [
                (Method::PATCH, path.clone(), edit),
                (Method::DELETE, path.clone(), other),
                (Method::POST, format!("{path}/send-now"), other),
            ] {
                let (answered, late) = call_as(
                    &harness,
                    token,
                    method.clone(),
                    &path,
                    json!({ "text": "too late" }),
                )
                .await;
                assert_eq!(answered, status, "{method} {path}: {late}");
                assert_eq!(late["error"]["code"], code, "{method} {path}: {late}");
            }
        }
    }
    send(&harness, &sid, "later").await;
    harness.shutdown().await;
}

type Refusal<'a> = (&'a str, Vec<(Method, String)>, (StatusCode, &'a str));

async fn refused(harness: &SandboxHarness, expected: Vec<Refusal<'_>>) {
    for (token, requests, (denied, code)) in expected {
        for (method, path) in requests {
            let body = json!({ "text": "changed" });
            let (status, answered) = call_as(harness, token, method.clone(), &path, body).await;
            assert_eq!(status, denied, "{method} {path}: {answered}");
            assert_eq!(
                answered["error"]["code"], code,
                "{method} {path}: {answered}"
            );
        }
    }
}

#[tokio::test]
async fn a_message_added_to_the_queue_is_changed_only_by_those_who_may_change_a_waiting_one() {
    let harness = SandboxHarness::start("phone-added").await;
    let db = open_db(&harness);
    let sid = start_held(&harness, SupportedProvider::ALL[0]).await;
    let projects = two_projects(&harness).await;
    let bind = |role: &str, project: Option<&str>| {
        db.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE sessions SET role = ?2, project_id = ?3 WHERE id = ?1",
                (&sid, role, project),
            )?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .expect("session kind");
    };
    bind("worker", Some(&projects[0]));
    let mine = phone(&harness, "mobile:standard", &[&projects[0]]).await;
    let stranger = phone(&harness, "mobile:standard", &[&projects[1]]).await;
    let viewer = phone(&harness, "mobile:readonly", &[&projects[0]]).await;
    let anywhere = phone(&harness, "mobile:standard", &[]).await;

    for text in ["typed", "drop this"] {
        let path = format!("/api/sessions/{sid}/queue");
        let (status, added) = call_as(
            &harness,
            SANDBOX_TOKEN,
            Method::POST,
            &path,
            json!({ "text": text }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{added}");
    }
    for text in ["from a bot", "nobody signed"] {
        let (row, _) = db
            .enqueue_session_message_with_sender(
                &sid,
                &json!({ "text": text }),
                None,
                &[],
                None,
                None,
            )
            .expect("queued");
        if text == "from a bot" {
            let bot = TurnProvenance::for_actor("bot:helper");
            remember_turn_sender_db(&db, &sid, &row.id, bot);
        }
    }
    let typed = waiting_path(&harness, &sid, "typed").await;
    let dropped = waiting_path(&harness, &sid, "drop this").await;
    let bot = waiting_path(&harness, &sid, "from a bot").await;
    let unsigned = waiting_path(&harness, &sid, "nobody signed").await;
    let before = waiting(&harness, &sid).await;

    let edit = |path: &str| vec![(Method::PATCH, path.to_string())];
    let every = |path: &str| {
        vec![
            (Method::PATCH, path.to_string()),
            (Method::DELETE, path.to_string()),
            (Method::POST, format!("{path}/send-now")),
        ]
    };
    let owner_only = (StatusCode::FORBIDDEN, "owner_required");
    let unseen = (StatusCode::NOT_FOUND, "session_not_found");
    let read_only = (StatusCode::FORBIDDEN, "forbidden");
    refused(
        &harness,
        vec![
            (&mine, edit(&typed), owner_only),
            (&anywhere, edit(&typed), owner_only),
            (&mine, every(&bot), owner_only),
            (&mine, every(&unsigned), owner_only),
            (&anywhere, every(&bot), owner_only),
            (&anywhere, every(&unsigned), owner_only),
            (&stranger, every(&typed), unseen),
            (&viewer, every(&typed), read_only),
        ],
    )
    .await;
    bind("orchestrator", None);
    refused(
        &harness,
        vec![
            (&mine, every(&typed), owner_only),
            (&anywhere, every(&typed), owner_only),
        ],
    )
    .await;
    bind("worker", Some(&projects[0]));
    assert_eq!(waiting(&harness, &sid).await, before);
    assert_eq!(calls(&harness), 1);

    let (status, removed) = call_as(&harness, &mine, Method::DELETE, &dropped, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    let path = format!("{typed}/send-now");
    let (status, sent) = call_as(&harness, &mine, Method::POST, &path, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    harness.shutdown().await;
}
