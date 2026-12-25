use std::fs;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{
    TurnProvenance, park_queued_turn_provenance_db, peek_queued_turn_provenance_db,
};
use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::json;

use crate::common::sandbox_env::SandboxHarness;
use crate::common::waiting_messages::{
    answer, answers_when_idle, calls, install, send, snapshot, start_held,
};

fn open_db(harness: &SandboxHarness) -> DeskDb {
    DeskDb::open(
        &harness.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

async fn until(what: &str, ready: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out: {what}"));
}

#[tokio::test]
async fn every_provider_sends_the_waiting_messages_after_a_manual_compaction() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let name = provider.id();
                let harness = SandboxHarness::start(&format!("compact-{name}")).await;
                let sid = start_held(&harness, provider).await;
                let (status, compacted) = harness
                    .request(
                        Method::POST,
                        &format!("/api/sessions/{sid}/compact"),
                        Some(json!({})),
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "{name}: {compacted}");
                assert_eq!(compacted["status"], "queued", "{name}: {compacted}");
                assert_eq!(
                    answers_when_idle(&harness, &sid).await,
                    [
                        answer("one", "interrupted", ""),
                        answer("two", "completed", "reply-2"),
                        answer("three", "completed", "reply-3"),
                    ],
                    "{name}"
                );
                assert_eq!(calls(&harness), 3, "{name}");
                harness.shutdown().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn compacting_again_before_the_next_message_starts_keeps_it_and_its_sender() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let name = provider.id();
                let harness = SandboxHarness::start(&format!("compact-twice-{name}")).await;
                let db = open_db(&harness);
                let sid = start_held(&harness, provider).await;
                fs::write(harness.root.join("hold-2"), "1").expect("hold");
                let (_, next, _) = db
                    .next_queued_session_turn(&sid)
                    .expect("read queue")
                    .expect("next message");
                let sender = peek_queued_turn_provenance_db(&db, &sid, &next);
                assert!(sender.is_some(), "{name}");

                let lock = harness.server().state().batch3_state.session_lock(&sid);
                let held = Arc::clone(&lock).lock_owned().await;
                let others = Arc::strong_count(&lock);
                let path = format!("/api/sessions/{sid}/compact");
                let compact = || harness.request(Method::POST, &path, Some(json!({})));
                let (first, second, after_both) = tokio::join!(
                    compact(),
                    async {
                        until("the first compaction waits", || {
                            Arc::strong_count(&lock) > others
                        })
                        .await;
                        compact().await
                    },
                    async {
                        until("the second compaction waits", || {
                            Arc::strong_count(&lock) > others + 1
                        })
                        .await;
                        let last = tokio::spawn(Arc::clone(&lock).lock_owned());
                        tokio::task::yield_now().await;
                        drop(held);
                        last.await.expect("session lock")
                    },
                );
                for (status, compacted) in [first, second] {
                    assert_eq!(status, StatusCode::OK, "{name}: {compacted}");
                    assert_eq!(compacted["status"], "queued", "{name}: {compacted}");
                }
                assert!(
                    db.is_session_turn_queued(&sid, &next).expect("read turn"),
                    "{name}"
                );
                assert_eq!(
                    peek_queued_turn_provenance_db(&db, &sid, &next),
                    sender,
                    "{name}"
                );
                drop(after_both);

                let started = harness.root.join("held-2");
                until("the next message starts", || started.exists()).await;
                assert_eq!(harness.server().active_turn_count(), 1, "{name}");
                assert_eq!(
                    peek_queued_turn_provenance_db(&db, &sid, &next),
                    None,
                    "{name}"
                );
                fs::remove_file(harness.root.join("hold-2")).expect("release");
                assert_eq!(
                    answers_when_idle(&harness, &sid).await,
                    [
                        answer("one", "interrupted", ""),
                        answer("two", "completed", "reply-2"),
                        answer("three", "completed", "reply-3"),
                    ],
                    "{name}"
                );
                assert_eq!(calls(&harness), 3, "{name}");
                harness.shutdown().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn compacting_an_unarchived_session_does_not_send_what_was_waiting() {
    let harness = SandboxHarness::start("compact-unarchived").await;
    let sid = start_held(&harness, SupportedProvider::ALL[0]).await;
    let mut answered = json!(null);
    for action in ["archive", "unarchive", "compact"] {
        let (status, body) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/{action}"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{action}: {body}");
        answered = body;
    }
    assert_eq!(answered["status"], "idle", "{answered}");
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(calls(&harness), 1);
    let (_, queue) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(
        queue["messages"].as_array().map(Vec::len),
        Some(2),
        "{queue}"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn stop_and_interrupt_still_drop_the_waiting_messages() {
    futures_util::future::join_all(["stop", "interrupt"].into_iter().map(|action| async move {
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
        assert_eq!(status, StatusCode::OK, "{action}: {stopped}");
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
    }))
    .await;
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
    let (status, usage) = harness
        .request(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{usage}");
    assert_eq!(
        usage["contextUsage"]["compaction"]["autoCompactCount"], 1,
        "{usage}"
    );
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
