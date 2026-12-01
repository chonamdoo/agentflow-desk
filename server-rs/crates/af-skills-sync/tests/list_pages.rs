use std::collections::VecDeque;

use af_skills_sync::SyncError;
use af_skills_sync::client::list_all;
use af_skills_sync::transport::McpTransport;
use serde_json::{Value, json};

struct Scripted {
    replies: VecDeque<Value>,
    seen: Vec<Value>,
}

impl McpTransport for Scripted {
    fn call(
        &mut self,
        _method: &str,
        params: Value,
        _resource_name: Option<&str>,
    ) -> Result<Value, SyncError> {
        self.seen.push(params);
        self.replies
            .pop_front()
            .ok_or_else(|| SyncError::Transport("script exhausted".to_string()))
    }
}

fn page(revision: u64, skill: &str, next: Option<&str>) -> Value {
    let digest = format!("sha256:{}", "a".repeat(64));
    let mut result = json!({
        "resultType": "complete",
        "ttlMs": 300000,
        "skills": [{
            "uri": format!("skill://desk/releases/1.0.0/{skill}/SKILL.md"),
            "resources": [{"uri": format!("skill://desk/releases/1.0.0/{skill}/SKILL.md"), "digest": digest, "size": 1}]
        }],
        "_meta": {
            "com.agentflow.skills/revision": revision,
            "com.agentflow.skills/channelSignature": "unsigned"
        }
    });
    if let Some(cursor) = next {
        result["nextCursor"] = json!(cursor);
    }
    result
}

fn script(pages: Vec<Value>) -> Scripted {
    Scripted {
        replies: pages.into(),
        seen: Vec::new(),
    }
}

#[test]
fn every_page_is_read_following_the_cursor() {
    let mut transport = script(vec![page(4, "one", Some("c1")), page(4, "two", None)]);

    let snapshot = list_all(&mut transport).expect("list");

    assert_eq!(snapshot.revision, 4);
    assert_eq!(snapshot.skills.len(), 2);
    assert_eq!(transport.seen[1]["cursor"], "c1");
    assert_eq!(snapshot.ttl_ms, 300000);
}

#[test]
fn a_revision_change_between_pages_restarts_the_listing_from_the_first_page() {
    let mut transport = script(vec![
        page(4, "one", Some("c1")),
        page(5, "two", None),
        page(5, "one", Some("c1")),
        page(5, "two", None),
    ]);

    let snapshot = list_all(&mut transport).expect("list");

    assert_eq!(snapshot.revision, 5);
    assert_eq!(snapshot.skills.len(), 2);
    assert!(
        transport.seen[2].get("cursor").is_none(),
        "the restart begins at page one"
    );
}

#[test]
fn a_channel_that_keeps_moving_is_given_up_on() {
    let mut replies = Vec::new();
    for revision in 1..=6 {
        replies.push(page(revision, "one", Some("c")));
        replies.push(page(revision + 100, "two", None));
    }
    let mut transport = script(replies);

    let error = list_all(&mut transport).expect_err("gives up");

    assert!(error.to_string().contains("kept changing"));
}

#[test]
fn an_incomplete_result_is_a_protocol_error() {
    let mut incomplete = page(1, "one", None);
    incomplete["resultType"] = json!("input_required");
    let mut transport = script(vec![incomplete]);

    assert!(list_all(&mut transport).is_err());
}
