use std::collections::BTreeSet;
use std::fs;

use af_desk_db::rusqlite::params;
use http::StatusCode;
use serde_json::{Value, json};

use crate::{
    TEST_TOKEN, create_bot, issue_readonly_mobile_token, send_request, spawn_test_server, temp_dir,
};

struct Board {
    port: u16,
    bot: String,
}

impl Board {
    async fn new(port: u16, slug: &str) -> Self {
        Self {
            port,
            bot: create_bot(port, slug, slug).await,
        }
    }

    async fn call(
        &self,
        method: &str,
        tail: &str,
        token: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let path = format!("/api/bots/{}/dashboard{tail}", self.bot);
        send_request(self.port, method, &path, Some(token), body).await
    }

    async fn read(&self) -> Value {
        let (status, dashboard) = self.call("GET", "", TEST_TOKEN, None).await;
        assert_eq!(status, StatusCode::OK, "{dashboard}");
        dashboard
    }

    async fn save(&self, body: Value) -> (StatusCode, Value) {
        self.call("POST", "/decisions", TEST_TOKEN, Some(&body))
            .await
    }

    async fn saved(&self, body: Value) -> Value {
        let (status, saved) = self.save(body).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        saved
    }

    async fn refused(&self, body: Value, status: StatusCode, code: &str) {
        let before = self.read().await;
        let (got, error) = self.save(body).await;
        assert_eq!(got, status, "{error}");
        assert_eq!(error["error"]["code"], code, "{error}");
        let after = self.read().await;
        assert_eq!(after["decisionItems"], before["decisionItems"]);
        assert_eq!(after["decisionsVersion"], before["decisionsVersion"]);
    }
}

fn version(value: &Value) -> String {
    let version = value["decisionsVersion"].as_str().expect("version");
    assert!(!version.is_empty());
    version.to_string()
}

fn titles(value: &Value) -> Vec<&str> {
    value["decisionItems"]
        .as_array()
        .expect("decisionItems")
        .iter()
        .map(|item| item["title"].as_str().expect("title"))
        .collect()
}

fn ids(value: &Value) -> Vec<&str> {
    value["decisionItems"]
        .as_array()
        .expect("decisionItems")
        .iter()
        .map(|item| item["itemId"].as_str().expect("itemId"))
        .collect()
}

fn item(id: &str, title: &str, status: &str) -> Value {
    json!({ "itemId": id, "title": title, "status": status })
}

#[tokio::test]
async fn stale_add_change_and_delete_are_refused_and_keep_the_list() {
    let root = temp_dir("dec-stale");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-stale").await;

    let first = board
        .saved(json!({ "decisionItems": [item("a", "A", "open")] }))
        .await;
    let seen = version(&first);
    assert_eq!(version(&board.read().await), seen);
    let second = board
        .saved(json!({
            "expectedDecisionsVersion": seen,
            "decisionItems": [item("a", "A", "open"), item("b", "B", "open")]
        }))
        .await;
    assert_ne!(version(&second), seen);

    for stale_items in [
        json!([item("a", "A", "open"), item("c", "C", "open")]),
        json!([item("a", "A", "resolved")]),
        json!([item("a", "A 고침", "open")]),
        json!([]),
    ] {
        board
            .refused(
                json!({ "expectedDecisionsVersion": seen, "decisionItems": stale_items }),
                StatusCode::CONFLICT,
                "dashboard_decisions_conflict",
            )
            .await;
    }

    let latest = board.read().await;
    assert_eq!(titles(&latest), ["A", "B"]);
    let mut retried = latest["decisionItems"].as_array().expect("items").clone();
    retried.push(json!({ "title": "C" }));
    let merged = board
        .saved(json!({
            "expectedDecisionsVersion": version(&latest),
            "decisionItems": retried
        }))
        .await;
    assert_eq!(titles(&merged), ["A", "B", "C"]);
    assert_eq!(titles(&board.read().await), ["A", "B", "C"]);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn only_one_of_two_simultaneous_saves_is_stored() {
    let root = temp_dir("dec-race");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-race").await;

    for round in 0..8 {
        let before = board.read().await;
        let seen = version(&before);
        let kept = before["decisionItems"].as_array().expect("items").clone();
        let with = |name: &str| {
            let mut items = kept.clone();
            items.push(json!({ "title": format!("{name}{round}") }));
            json!({ "expectedDecisionsVersion": seen, "decisionItems": items })
        };
        let (left, right) = tokio::join!(board.save(with("왼쪽")), board.save(with("오른쪽")));
        let statuses = BTreeSet::from([left.0.as_u16(), right.0.as_u16()]);
        assert_eq!(statuses, BTreeSet::from([200, 409]), "{left:?} {right:?}");
        let (winner, loser) = if left.0 == StatusCode::OK {
            (left.1, right.1)
        } else {
            (right.1, left.1)
        };
        assert_eq!(loser["error"]["code"], "dashboard_decisions_conflict");
        let after = board.read().await;
        assert_eq!(titles(&after), titles(&winner));
        assert_eq!(version(&after), version(&winner));
        assert_eq!(titles(&after).len(), round + 1);
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn other_dashboard_saves_and_a_restart_keep_the_version() {
    let root = temp_dir("dec-version");
    let server = spawn_test_server(&root).await;
    let mut board = Board::new(server.port(), "dec-version").await;

    let empty = version(&board.read().await);
    let (status, metrics) = board
        .call(
            "POST",
            "/metrics",
            TEST_TOKEN,
            Some(&json!({ "metrics": [{ "metricId": "errors", "label": "오류", "value": 0.0 }] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{metrics}");
    assert_eq!(version(&board.read().await), empty);

    let saved = board
        .saved(json!({
            "expectedDecisionsVersion": empty,
            "decisionItems": [item("a", "A", "open")]
        }))
        .await;
    let seen = version(&saved);

    let (status, metrics) = board
        .call(
            "POST",
            "/metrics",
            TEST_TOKEN,
            Some(&json!({ "metrics": [{ "metricId": "errors", "label": "오류", "value": 3.0 }] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{metrics}");
    let (status, preview) = board
        .call(
            "POST",
            "/preview",
            TEST_TOKEN,
            Some(&json!({
                "goal": "목표를 바꿈",
                "milestones": [{ "milestoneId": "m1", "title": "첫 단계", "status": "planned" }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let (status, confirmed) = board
        .call(
            "POST",
            "/confirm",
            TEST_TOKEN,
            Some(&json!({
                "confirm": true,
                "previewSha256": preview["preview"]["previewSha256"],
                "requestId": "dec-version-confirm"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
    assert_eq!(version(&board.read().await), seen);

    server.shutdown().await;
    let restarted = spawn_test_server(&root).await;
    board.port = restarted.port();
    assert_eq!(version(&board.read().await), seen);
    board
        .saved(json!({
            "expectedDecisionsVersion": seen,
            "decisionItems": [item("a", "A", "resolved")]
        }))
        .await;

    let kept = version(&board.read().await);
    let (status, deleted) = board
        .call("POST", "/delete", TEST_TOKEN, Some(&json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    let hidden = board.read().await;
    assert_eq!(hidden["state"], "deleted");
    assert_eq!(version(&hidden), kept);

    restarted.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_request_without_a_version_still_replaces_the_list() {
    let root = temp_dir("dec-old-app");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-old-app").await;

    board
        .saved(json!({ "decisionItems": [{ "title": "A" }, { "title": "B" }] }))
        .await;
    assert_eq!(ids(&board.read().await), ["dec-1", "dec-2"]);
    board
        .saved(json!({ "decisionItems": [item("dec-2", "B", "resolved")] }))
        .await;
    assert_eq!(titles(&board.read().await), ["B"]);
    board
        .saved(json!({ "expectedDecisionsVersion": null, "decisionItems": [] }))
        .await;
    assert!(titles(&board.read().await).is_empty());
    board
        .refused(
            json!({ "expectedDecisionsVersion": 7, "decisionItems": [] }),
            StatusCode::BAD_REQUEST,
            "invalid_decisions_payload",
        )
        .await;

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn too_many_items_are_refused_instead_of_dropped() {
    let root = temp_dir("dec-limit");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-limit").await;
    let many = |count: usize| -> Vec<Value> {
        (0..count)
            .map(|n| json!({ "title": format!("항목 {n}") }))
            .collect()
    };

    let full = board.saved(json!({ "decisionItems": many(64) })).await;
    assert_eq!(titles(&full).len(), 64);
    board
        .refused(
            json!({ "decisionItems": many(65) }),
            StatusCode::BAD_REQUEST,
            "invalid_decisions_payload",
        )
        .await;

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn item_ids_never_repeat() {
    let root = temp_dir("dec-ids");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-ids").await;

    let saved = board
        .saved(json!({
            "decisionItems": [item("dec-2", "이미 있던 것", "open"), { "title": "새 것" }]
        }))
        .await;
    assert_eq!(ids(&saved), ["dec-2", "dec-3"]);
    board
        .refused(
            json!({ "decisionItems": [item("x", "하나", "open"), item(" x ", "둘", "open")] }),
            StatusCode::BAD_REQUEST,
            "invalid_decisions_payload",
        )
        .await;

    let old = json!([
        item("dec-2", "하나", "resolved"),
        item("dec-2", "둘", "open")
    ])
    .to_string();
    let state = server.state();
    let db = state.db.as_ref().expect("server db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_dashboards SET decision_items_json = ?2 WHERE bot_id = ?1",
            params![board.bot, old],
        )?;
        Ok(())
    })
    .expect("store a list written before the fix");
    let read = board.read().await;
    assert_eq!(titles(&read), ["하나", "둘"]);
    let read_ids = ids(&read);
    assert_ne!(read_ids[0], read_ids[1]);
    let again = board
        .saved(json!({
            "actorKind": "agent",
            "expectedDecisionsVersion": version(&read),
            "decisionItems": read["decisionItems"]
        }))
        .await;
    assert_eq!(ids(&again), read_ids);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn only_the_owner_changes_a_closed_item() {
    let root = temp_dir("dec-owner");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-owner").await;

    board
        .saved(json!({
            "decisionItems": [
                {
                    "itemId": "a",
                    "title": "A",
                    "reason": "이유",
                    "status": "resolved",
                    "evidenceLinks": [{ "kind": "bot_page", "targetId": "pg-1", "label": "근거" }]
                },
                item("b", "B", "dismissed"),
                item("c", "C", "open")
            ]
        }))
        .await;
    let read = board.read().await;
    let items = read["decisionItems"].as_array().expect("items").clone();
    let edited = |index: usize, key: &str, value: Value| {
        let mut changed = items.clone();
        changed[index][key] = value;
        changed
    };
    for refused in [
        edited(0, "status", json!("open")),
        edited(1, "status", json!("resolved")),
        edited(0, "title", json!("다른 제목")),
        edited(0, "reason", json!("다른 이유")),
        edited(0, "evidenceLinks", json!([])),
        edited(2, "status", json!("resolved")),
        items[1..].to_vec(),
        Vec::new(),
    ] {
        board
            .refused(
                json!({ "actorKind": "agent", "decisionItems": refused }),
                StatusCode::FORBIDDEN,
                "owner_confirmation_required",
            )
            .await;
    }

    let mut added = edited(2, "title", json!("C 고침"));
    added.push(json!({ "title": "D" }));
    let saved = board
        .saved(json!({ "actorKind": "agent", "decisionItems": added }))
        .await;
    assert_eq!(titles(&saved), ["A", "B", "C 고침", "D"]);
    assert_eq!(saved["decisionItems"][0]["status"], "resolved");
    assert_eq!(saved["decisionItems"][1]["status"], "dismissed");

    let reopened = board
        .saved(json!({ "decisionItems": [item("a", "A", "open")] }))
        .await;
    assert_eq!(titles(&reopened), ["A"]);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn readonly_phones_and_revoked_dashboards_stay_closed() {
    let root = temp_dir("dec-closed");
    let server = spawn_test_server(&root).await;
    let board = Board::new(server.port(), "dec-closed").await;
    let saved = board
        .saved(json!({ "decisionItems": [item("a", "A", "open")] }))
        .await;
    let body = json!({
        "expectedDecisionsVersion": version(&saved),
        "decisionItems": [item("a", "바꿈", "open")]
    });

    let phone = issue_readonly_mobile_token(board.port).await;
    let (status, denied) = board.call("POST", "/decisions", &phone, Some(&body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(titles(&board.read().await), ["A"]);
    let (status, seen) = board.call("GET", "", &phone, None).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(version(&seen), version(&saved));

    let (status, revoked) = board
        .call("POST", "/revoke", TEST_TOKEN, Some(&json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    let (status, gone) = board.save(body).await;
    assert_eq!(status, StatusCode::GONE, "{gone}");
    assert_eq!(gone["error"]["code"], "dashboard_revoked");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
