#![forbid(unsafe_code)]

use std::fs;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{
    TurnProvenance, park_queued_turn_provenance_db, peek_queued_turn_provenance_db,
};
use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::json;

mod common;
#[path = "common/waiting_messages.rs"]
mod waiting_messages;

use common::sandbox_env::SandboxHarness;
use waiting_messages::{answer, answers_when_idle, calls, install, send, snapshot, start_held};

#[tokio::test]
async fn every_provider_sends_the_waiting_messages_after_a_manual_compaction() {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("compact-{}", provider.id())).await;
        let sid = start_held(&harness, provider).await;
        let (status, compacted) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/compact"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{compacted}");
        assert_eq!(compacted["status"], "queued", "{compacted}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-2"),
                answer("three", "completed", "reply-3"),
            ],
            "{}",
            provider.id()
        );
        assert_eq!(calls(&harness), 3, "{}", provider.id());
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn stop_and_interrupt_still_drop_the_waiting_messages() {
    for action in ["stop", "interrupt"] {
        let harness = SandboxHarness::start(action).await;
        let provider = SupportedProvider::ALL[0];
        let sid = start_held(&harness, provider).await;
        let (status, stopped) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/{action}"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{stopped}");
        tokio::time::sleep(Duration::from_millis(700)).await;
        let snap = snapshot(&harness, &sid).await;
        assert!(
            snap["turns"]
                .as_array()
                .expect("turns")
                .iter()
                .all(|turn| turn["status"] == "interrupted"),
            "{action}: {snap:#}"
        );
        assert_eq!(calls(&harness), 1, "{action}");
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn an_automatic_compaction_keeps_the_waiting_messages() {
    let harness = SandboxHarness::start("auto").await;
    let provider = SupportedProvider::Claude;
    let sid = start_held(&harness, provider).await;
    fs::write(harness.root.join("boundary-1"), "1").expect("boundary");
    fs::remove_file(harness.root.join("hold-1")).expect("release");
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("one", "completed", "reply-1"),
            answer("two", "completed", "reply-2"),
            answer("three", "completed", "reply-3"),
        ]
    );
    let snap = snapshot(&harness, &sid).await;
    assert_eq!(snap["session"]["status"], "idle", "{snap:#}");
    harness.shutdown().await;
}

#[tokio::test]
async fn compacting_a_resting_session_leaves_the_waiting_message_and_its_permission() {
    let harness = SandboxHarness::start("resting").await;
    install(&harness, SupportedProvider::ALL[0]);
    let (status, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": SupportedProvider::ALL[0].id(),
                "cwd": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let db = DeskDb::open(
        &harness.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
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
    let waiting = add("two");
    db.complete_session_turn(
        &sid,
        first["threadId"].as_str().expect("thread"),
        first["turnId"].as_str().expect("turn"),
        "done",
        None,
        None,
    )
    .expect("complete");
    let waiting_id = waiting["turnId"].as_str().expect("turn");
    let sender = TurnProvenance::for_actor("mobile:standard");
    park_queued_turn_provenance_db(&db, &sid, waiting_id, sender).expect("park");

    let (status, compacted) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{compacted}");
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(calls(&harness), 0);
    let (_, queue) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert!(queue.to_string().contains(waiting_id), "{queue}");
    assert_eq!(
        peek_queued_turn_provenance_db(&db, &sid, waiting_id),
        Some(sender)
    );

    send(&harness, &sid, "three").await;
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("one", "completed", "done"),
            answer("two", "completed", "reply-1"),
            answer("three", "completed", "reply-2"),
        ]
    );
    harness.shutdown().await;
}
