use std::time::Duration;

use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, call};

const LOCAL: SupportedProvider = SupportedProvider::SyntheticLocal;

async fn settled(port: u16, sid: &str, turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (_, snap) = call(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            Value::Null,
        )
        .await;
        let done = snap["turns"].as_array().map_or(0, |rows| {
            rows.iter()
                .filter(|turn| {
                    !matches!(
                        turn["status"].as_str(),
                        Some("running" | "starting" | "queued")
                    )
                })
                .count()
        });
        if snap["session"]["status"] == "idle" && done >= turns {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "not settled: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn say(port: u16, sid: &str, text: &str) {
    let (status, body) = call(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        json!({"text": text}),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
}

fn call_saying(install: &Install, text: &str) -> Vec<String> {
    let args = install.turn_args();
    args.split(|arg| arg == "-p")
        .find(|call| call.first().is_some_and(|prompt| prompt.contains(text)))
        .map(<[String]>::to_vec)
        .expect("a call with this message")
}

#[tokio::test]
async fn a_new_provider_is_offered_compaction_and_its_next_turn_starts_fresh() {
    let install = Install::existing_before_the_provider_was_registered(LOCAL, "compact");
    let srv = install.boot().await;

    let (_, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    let providers = snapshot["runner"]["providers"]
        .as_array()
        .expect("runner providers");
    for provider in providers {
        assert_eq!(provider["capabilities"]["compact"], true, "{provider}");
        assert_eq!(provider["capabilities"]["planMode"], false, "{provider}");
    }
    assert!(
        providers
            .iter()
            .any(|provider| provider["id"] == LOCAL.id())
    );

    let first = install
        .first_turn(srv.port(), LOCAL.id())
        .await
        .expect("turn");
    let sid = first["session"]["id"].as_str().expect("session id");
    say(srv.port(), sid, "again").await;
    settled(srv.port(), sid, 2).await;
    assert!(call_saying(&install, "again").contains(&"--resume".to_string()));

    let (status, compacted) = call(
        srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{compacted}");
    assert_eq!(compacted["status"], "idle", "{compacted}");
    let (again, _) = call(
        srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        json!({}),
    )
    .await;
    assert_eq!(again, StatusCode::OK);
    let after = settled(srv.port(), sid, 2).await;
    let notices = after["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["item"]["code"] == "manual_compaction")
        .count();
    assert_eq!(notices, 1, "{after}");
    assert_eq!(after["session"]["resumeToken"], Value::Null, "{after}");

    say(srv.port(), sid, "after compaction").await;
    let resumed = settled(srv.port(), sid, 3).await;
    let last_turn = resumed["turns"].as_array().and_then(|rows| rows.last());
    assert_eq!(
        last_turn.map(|turn| &turn["status"]),
        Some(&json!("completed")),
        "{resumed}"
    );
    let next = call_saying(&install, "after compaction");
    assert!(!next.contains(&"--resume".to_string()), "{next:?}");
    let prompt = next.first().map(String::as_str).unwrap_or_default();
    assert!(
        prompt.contains("[Previous Conversation Handoff]"),
        "{next:?}"
    );
    assert!(prompt.contains("User: hello"), "{next:?}");
    assert!(prompt.contains("first answer"), "{next:?}");

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}
