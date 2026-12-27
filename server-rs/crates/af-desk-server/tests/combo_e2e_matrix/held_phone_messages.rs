use std::fs;
use std::time::Duration;

use af_desk_server::auth::IngressMode;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::routes_batch3::{Batch3Context, try_handle_batch3};
use http::{Method, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};

use super::live_tool_calls::open_db;
use super::send_waiting_message_now::call_as;
use crate::common::sandbox_env::{SANDBOX_TOKEN, SandboxHarness};
use crate::common::waiting_messages::{answer, answers_when_idle, calls, install, snapshot};

const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(30);
const PHONE_A_DEVICE_ID: &str = "held-e2e-dev-a";
const PHONE_A_NAME: &str = "Nam Phone A";
const PHONE_B_DEVICE_ID: &str = "held-e2e-dev-b";
const PHONE_B_NAME: &str = "Nam Phone B";

async fn pair_phone(
    harness: &SandboxHarness,
    device_id: &str,
    device_name: &str,
    scope: &str,
    projects: &[&str],
) -> (String, String) {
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
            "deviceId": device_id,
            "deviceName": device_name,
            "platform": "ios",
        }),
    )
    .await;
    assert!(status.is_success(), "{device}");
    (
        device["sessionId"].as_str().expect("sessionId").to_string(),
        device["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string(),
    )
}

async fn call_as_actor(
    harness: &SandboxHarness,
    actor: &str,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let state = harness.server().state();
    let db = state.db.as_ref().expect("db");
    let data_dir = state.data_dir.as_ref().expect("data_dir");
    let payload = body.to_string();
    let ingress = IngressMode::Local;
    let ctx = Batch3Context {
        model_discovery: state.model_discovery.as_ref(),
        db,
        b2: &state.batch2_state,
        state: &state.batch3_state,
        realtime: &state.batch4_state,
        data_dir: data_dir.as_path(),
        host_state: &state.host_state,
        ingress_mode: &ingress,
        actor,
        install_token: SANDBOX_TOKEN,
        version: &state.config.version,
        port: harness.server().port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: payload.as_bytes(),
    };
    let resp = try_handle_batch3(&method, path, &ctx)
        .await
        .expect("batch3 queue route");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

fn assert_no_device_id_leak(value: &Value, secret_ids: &[&str], label: &str) {
    let rendered = value.to_string();
    for forbidden in [
        "deviceId",
        "senderDeviceId",
        "device_id",
        "sender_device_id",
    ] {
        assert!(
            !rendered.contains(forbidden),
            "{label} leaked key {forbidden}: {rendered}"
        );
    }
    for secret in secret_ids {
        assert!(
            !rendered.contains(secret),
            "{label} leaked device identifier {secret}: {rendered}"
        );
    }
}

fn max_event_seq(harness: &SandboxHarness) -> i64 {
    open_db(harness)
        .query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))
        .expect("max seq")
}

fn events_after(harness: &SandboxHarness, after_seq: i64) -> Vec<(String, Value)> {
    let db = open_db(harness);
    let mut stmt = db
        .prepare("SELECT type, payload FROM events WHERE seq > ?1 ORDER BY seq ASC")
        .expect("events query");
    stmt.query_map([after_seq], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })
    .expect("event rows")
    .map(|row| {
        let (event_type, raw) = row.expect("event row");
        (
            event_type,
            serde_json::from_str(&raw).unwrap_or(Value::Null),
        )
    })
    .collect()
}

fn assert_held_inbox_item(item: &Value, expected_id: &str) {
    assert_eq!(item["id"], expected_id, "{item}");
    assert_eq!(item["kind"], "message", "{item}");
    assert_eq!(item["notify"], "needs_you", "{item}");
    assert_eq!(item["priority"], "high", "{item}");
    assert_eq!(item["status"], "open", "{item}");
    assert_eq!(item["body"], Value::Null, "{item}");
    let title = item["title"].as_str().expect("title");
    assert!(title.starts_with("멈춘 말이 있어요 · "), "{item}");
}

#[tokio::test]
async fn phone_disconnect_holds_queued_message_until_owner_sends_it() {
    let mut harness = SandboxHarness::start("held-phone-messages").await;
    let provider = SupportedProvider::ALL[0];
    install(&harness, provider);

    let proj_dir = harness.root.join("proj-a");
    fs::create_dir_all(&proj_dir).expect("project dir");
    let (status, made) = harness
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "proj-a", "path": proj_dir.display().to_string() })),
        )
        .await;
    assert!(status.is_success(), "{made}");
    let pid = made["project"]["id"].as_str().expect("pid").to_string();

    fs::write(harness.root.join("hold-1"), "1").expect("hold-1");
    let (status, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "projectId": pid,
                "text": "one",
                "cwd": proj_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let held_flag = harness.root.join("held-1");
    tokio::time::timeout(TIMEOUT, async {
        while !held_flag.exists() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("first turn starts");

    let (phone_a_sid, phone_a_tok) = pair_phone(
        &harness,
        PHONE_A_DEVICE_ID,
        PHONE_A_NAME,
        "mobile:standard",
        &[&pid],
    )
    .await;
    let (phone_b_sid, phone_b_tok) = pair_phone(
        &harness,
        PHONE_B_DEVICE_ID,
        PHONE_B_NAME,
        "mobile:standard",
        &[&pid],
    )
    .await;
    let secret_ids = [
        phone_a_sid.as_str(),
        phone_b_sid.as_str(),
        PHONE_A_DEVICE_ID,
        PHONE_B_DEVICE_ID,
    ];

    let (status, queued_resp) = call_as(
        &harness,
        &phone_a_tok,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        json!({ "text": "from disconnected phone" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{queued_resp}");
    assert_eq!(queued_resp["status"], "queued", "{queued_resp}");

    let (status, queue_before) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{queue_before}");
    let msg_before = queue_before["messages"]
        .as_array()
        .and_then(|arr| arr.first())
        .expect("queued message");
    let msg_id = msg_before["id"].as_str().expect("msg id").to_string();
    let msg_obj = msg_before.as_object().expect("msg obj");
    assert!(!msg_obj.contains_key("state"), "{msg_before}");
    assert!(!msg_obj.contains_key("heldReason"), "{msg_before}");
    assert!(!msg_obj.contains_key("deviceName"), "{msg_before}");
    assert_no_device_id_leak(&queue_before, &secret_ids, "queue before revoke");

    let seq_before = max_event_seq(&harness);
    let (status, revoked) = harness
        .request(
            Method::DELETE,
            &format!("/api/network/devices/{phone_a_sid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");

    for surface in [
        format!("/api/sessions/{sid}/queue"),
        format!("/api/sessions/{sid}"),
    ] {
        let (owner_st, owner_body) = harness.request(Method::GET, &surface, None).await;
        assert_eq!(owner_st, StatusCode::OK, "{surface}: {owner_body}");
        assert_no_device_id_leak(&owner_body, &secret_ids, &format!("owner {surface}"));
        let owner_msg = if surface.ends_with("/queue") {
            &owner_body["messages"][0]
        } else {
            &owner_body["queuedMessages"][0]
        };
        assert_eq!(owner_msg["id"], msg_id, "{surface}: {owner_msg}");
        assert_eq!(owner_msg["state"], "held", "{surface}: {owner_msg}");
        assert_eq!(
            owner_msg["heldReason"], "phone_access_changed",
            "{surface}: {owner_msg}"
        );
        assert_eq!(
            owner_msg["deviceName"], PHONE_A_NAME,
            "{surface}: {owner_msg}"
        );

        let (phone_st, phone_body) =
            call_as(&harness, &phone_b_tok, Method::GET, &surface, json!({})).await;
        assert_eq!(phone_st, StatusCode::OK, "{surface}: {phone_body}");
        assert_no_device_id_leak(&phone_body, &secret_ids, &format!("phone {surface}"));
        let phone_msg = if surface.ends_with("/queue") {
            &phone_body["messages"][0]
        } else {
            &phone_body["queuedMessages"][0]
        };
        assert_eq!(phone_msg["state"], "held", "{surface}: {phone_msg}");
        assert_eq!(
            phone_msg["heldReason"], "phone_access_changed",
            "{surface}: {phone_msg}"
        );
        assert!(
            phone_msg
                .as_object()
                .is_some_and(|obj| !obj.contains_key("deviceName")),
            "non-owner {surface} leaked deviceName: {phone_msg}"
        );
    }

    let expected_inbox_id = format!("held:{sid}");
    let after_revoke_events = events_after(&harness, seq_before);
    let held_queued_event = after_revoke_events
        .iter()
        .find(|(t, p)| {
            t == "message.queued" && p["message"]["id"] == msg_id && p["message"]["state"] == "held"
        })
        .map(|(_, p)| p)
        .expect("re-emitted message.queued");
    assert_eq!(
        held_queued_event["message"]["heldReason"], "phone_access_changed",
        "{held_queued_event}"
    );
    assert!(
        held_queued_event["message"]
            .as_object()
            .is_some_and(|obj| !obj.contains_key("deviceName")),
        "broadcast message.queued leaked deviceName: {held_queued_event}"
    );
    assert_no_device_id_leak(held_queued_event, &secret_ids, "message.queued event");
    assert!(
        after_revoke_events
            .iter()
            .any(|(t, p)| t == "session.updated" && p["session"]["id"] == sid),
        "session.updated missing: {after_revoke_events:?}"
    );
    let inbox_created = after_revoke_events
        .iter()
        .find(|(t, p)| t == "inbox.created" && p["item"]["id"] == expected_inbox_id)
        .map(|(_, p)| &p["item"])
        .expect("inbox.created event");
    assert_held_inbox_item(inbox_created, &expected_inbox_id);
    for (event_type, payload) in &after_revoke_events {
        if event_type == "message.dequeued" {
            let reason = payload["reason"].as_str().unwrap_or("");
            assert!(
                matches!(reason, "sent" | "dropped" | "deleted"),
                "unexpected message.dequeued reason: {payload}"
            );
        }
    }

    fs::remove_file(harness.root.join("hold-1")).expect("release hold-1");
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let snap = snapshot(&harness, &sid).await;
            if snap["turns"][0]["status"] == "completed"
                && harness.server().active_turn_count() == 0
            {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("first turn finishes");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(calls(&harness), 1, "held message started automatically");
    assert_eq!(snapshot(&harness, &sid).await["session"]["status"], "idle");

    let (compact_st, compacted) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(compact_st, StatusCode::OK, "{compacted}");
    assert_eq!(compacted["status"], "idle", "{compacted}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(calls(&harness), 1, "compact started held message");

    harness.restart_after_crash().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(calls(&harness), 1, "restart started held message");
    assert_eq!(snapshot(&harness, &sid).await["session"]["status"], "idle");
    let (status, queue_after_restart) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{queue_after_restart}");
    assert_eq!(queue_after_restart["messages"][0]["id"], msg_id);
    assert_eq!(queue_after_restart["messages"][0]["state"], "held");
    assert_eq!(
        queue_after_restart["messages"][0]["deviceName"],
        PHONE_A_NAME
    );

    let (_repaired_a_sid, repaired_a_tok) = pair_phone(
        &harness,
        PHONE_A_DEVICE_ID,
        PHONE_A_NAME,
        "mobile:standard",
        &[&pid],
    )
    .await;
    let (_phone_c_sid, phone_c_tok) = pair_phone(
        &harness,
        "held-e2e-dev-c",
        "Nam Phone C",
        "mobile:standard",
        &[&pid],
    )
    .await;
    let queue_msg_path = format!("/api/sessions/{sid}/queue/{msg_id}");
    for (method, path) in [
        (Method::PATCH, queue_msg_path.clone()),
        (Method::DELETE, queue_msg_path.clone()),
        (Method::POST, format!("{queue_msg_path}/send-now")),
    ] {
        let (st, denied) = call_as(
            &harness,
            &repaired_a_tok,
            method.clone(),
            &path,
            json!({ "text": "forbidden" }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "repaired {method} {path}: {denied}"
        );
        assert_eq!(denied["error"]["code"], "owner_required", "{denied}");

        let (bot_st, bot_denied) = call_as_actor(
            &harness,
            "bot:held-e2e",
            method.clone(),
            &path,
            json!({ "text": "forbidden" }),
        )
        .await;
        assert_eq!(
            bot_st,
            StatusCode::FORBIDDEN,
            "bot {method} {path}: {bot_denied}"
        );
        assert_eq!(
            bot_denied["error"]["code"], "owner_required",
            "{bot_denied}"
        );
    }
    let (other_st, other_denied) = call_as(
        &harness,
        &phone_c_tok,
        Method::POST,
        &format!("{queue_msg_path}/send-now"),
        json!({}),
    )
    .await;
    assert_eq!(other_st, StatusCode::FORBIDDEN, "{other_denied}");
    assert_eq!(
        other_denied["error"]["code"], "owner_required",
        "{other_denied}"
    );

    let (dismiss_st, dismiss_denied) = call_as(
        &harness,
        &phone_c_tok,
        Method::POST,
        "/api/inbox/dismiss",
        json!({ "id": expected_inbox_id }),
    )
    .await;
    assert_eq!(dismiss_st, StatusCode::FORBIDDEN, "{dismiss_denied}");
    assert_eq!(
        dismiss_denied["error"]["code"], "owner_required",
        "{dismiss_denied}"
    );
    let (bulk_dismiss_st, bulk_dismiss_ok) = call_as(
        &harness,
        &phone_c_tok,
        Method::POST,
        "/api/inbox/dismiss",
        json!({ "ids": [expected_inbox_id] }),
    )
    .await;
    assert_eq!(bulk_dismiss_st, StatusCode::OK, "{bulk_dismiss_ok}");
    assert_eq!(bulk_dismiss_ok["updated"], 0, "{bulk_dismiss_ok}");

    let proj_b_dir = harness.root.join("proj-b");
    fs::create_dir_all(&proj_b_dir).expect("project b dir");
    let (pb_st, pb_made) = harness
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "proj-b", "path": proj_b_dir.display().to_string() })),
        )
        .await;
    assert!(pb_st.is_success(), "{pb_made}");
    let pid_b = pb_made["project"]["id"]
        .as_str()
        .expect("pid b")
        .to_string();
    let (_phone_b_only_sid, phone_b_only_tok) = pair_phone(
        &harness,
        "held-e2e-dev-b-only",
        "Nam Phone B Only",
        "mobile:standard",
        &[&pid_b],
    )
    .await;
    let (owner_rm_st, owner_rm_err) = harness
        .request(
            Method::POST,
            "/api/af/project-remove",
            Some(json!({ "id": pid })),
        )
        .await;
    assert_eq!(owner_rm_st, StatusCode::CONFLICT, "{owner_rm_err}");
    assert_eq!(
        owner_rm_err["error"]["code"], "held_messages_pending",
        "{owner_rm_err}"
    );
    let (scoped_rm_st, scoped_rm_err) = call_as(
        &harness,
        &phone_b_only_tok,
        Method::POST,
        "/api/af/project-remove",
        json!({ "id": pid }),
    )
    .await;
    assert_eq!(scoped_rm_st, StatusCode::FORBIDDEN, "{scoped_rm_err}");
    assert_eq!(
        scoped_rm_err["error"]["code"], "project_forbidden",
        "{scoped_rm_err}"
    );

    let (arch_st, arch_err) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/archive"),
            Some(json!({ "force": true })),
        )
        .await;
    assert_eq!(arch_st, StatusCode::CONFLICT, "{arch_err}");
    assert_eq!(
        arch_err["error"]["code"], "held_messages_pending",
        "{arch_err}"
    );
    let (detail_st, detail_after_arch) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(detail_st, StatusCode::OK, "{detail_after_arch}");
    assert_eq!(detail_after_arch["session"]["archivedAt"], Value::Null);
    assert_eq!(detail_after_arch["queuedMessages"][0]["id"], msg_id);
    assert_eq!(detail_after_arch["queuedMessages"][0]["state"], "held");
    assert_eq!(calls(&harness), 1);

    let (open_st, open_inbox) = harness
        .request(Method::GET, "/api/inbox?status=open", None)
        .await;
    assert_eq!(open_st, StatusCode::OK, "{open_inbox}");
    let open_item = open_inbox
        .as_array()
        .expect("inbox array")
        .iter()
        .find(|item| item["id"] == expected_inbox_id)
        .expect("open held inbox item");
    assert_held_inbox_item(open_item, &expected_inbox_id);

    let seq_before_send = max_event_seq(&harness);
    let (send_st, sent) = harness
        .request(
            Method::POST,
            &format!("{queue_msg_path}/send-now"),
            Some(json!({})),
        )
        .await;
    assert_eq!(send_st, StatusCode::OK, "{sent}");
    assert_eq!(sent["status"], "steered", "{sent}");
    assert_eq!(sent["sent"]["state"], "held", "{sent}");
    assert_eq!(sent["sent"]["heldReason"], "phone_access_changed", "{sent}");
    assert_eq!(sent["sent"]["deviceName"], PHONE_A_NAME, "{sent}");
    assert_eq!(sent["messages"], json!([]), "{sent}");
    assert_no_device_id_leak(&sent, &secret_ids, "send-now response");

    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("one", "completed", "reply-1"),
            answer("from disconnected phone", "completed", "reply-2"),
        ]
    );
    assert_eq!(calls(&harness), 2);

    let (open_after_st, open_after) = harness
        .request(Method::GET, "/api/inbox?status=open", None)
        .await;
    assert_eq!(open_after_st, StatusCode::OK, "{open_after}");
    assert!(
        open_after
            .as_array()
            .expect("open inbox array")
            .iter()
            .all(|item| item["id"] != expected_inbox_id),
        "held inbox item still open: {open_after}"
    );
    let (all_after_st, all_after) = harness.request(Method::GET, "/api/inbox", None).await;
    assert_eq!(all_after_st, StatusCode::OK, "{all_after}");
    let resolved_item = all_after
        .as_array()
        .expect("inbox array")
        .iter()
        .find(|item| item["id"] == expected_inbox_id)
        .expect("resolved held inbox item");
    assert_eq!(resolved_item["status"], "resolved", "{resolved_item}");
    assert_eq!(
        resolved_item["resolution"]["by"], "codeden",
        "{resolved_item}"
    );

    let resolve_events = events_after(&harness, seq_before_send);
    assert!(
        resolve_events.iter().any(|(t, p)| {
            t == "inbox.updated"
                && p["item"]["id"] == expected_inbox_id
                && p["item"]["status"] == "resolved"
        }),
        "inbox.updated missing: {resolve_events:?}"
    );

    let (del_sid_st, del_created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "projectId": pid,
                "text": "del-first",
                "cwd": proj_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(del_sid_st, StatusCode::CREATED, "{del_created}");
    let del_sid = del_created["sessionId"]
        .as_str()
        .expect("del sid")
        .to_string();
    assert_eq!(
        answers_when_idle(&harness, &del_sid).await,
        [answer("del-first", "completed", "reply-3")]
    );
    fs::write(harness.root.join("hold-4"), "1").expect("hold-4");
    let (d1_st, d1_resp) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{del_sid}/messages"),
            Some(json!({ "text": "del-blocker" })),
        )
        .await;
    assert_eq!(d1_st, StatusCode::OK, "{d1_resp}");
    let held_flag_4 = harness.root.join("held-4");
    tokio::time::timeout(TIMEOUT, async {
        while !held_flag_4.exists() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("del blocker starts");
    let (phone_d_sid, phone_d_tok) = pair_phone(
        &harness,
        "held-e2e-dev-d",
        "Nam Phone D",
        "mobile:standard",
        &[&pid],
    )
    .await;
    let (dq1_st, dq1) = call_as(
        &harness,
        &phone_d_tok,
        Method::POST,
        &format!("/api/sessions/{del_sid}/messages"),
        json!({ "text": "held-to-delete" }),
    )
    .await;
    assert_eq!(dq1_st, StatusCode::OK, "{dq1}");
    let (dq2_st, dq2) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{del_sid}/messages"),
            Some(json!({ "text": "released-after-delete" })),
        )
        .await;
    assert_eq!(dq2_st, StatusCode::OK, "{dq2}");
    let (q_del_st, q_del_body) = harness
        .request(Method::GET, &format!("/api/sessions/{del_sid}/queue"), None)
        .await;
    assert_eq!(q_del_st, StatusCode::OK, "{q_del_body}");
    let held_del_id = q_del_body["messages"][0]["id"]
        .as_str()
        .expect("held del id")
        .to_string();
    let (rev_d_st, rev_d) = harness
        .request(
            Method::DELETE,
            &format!("/api/network/devices/{phone_d_sid}"),
            None,
        )
        .await;
    assert_eq!(rev_d_st, StatusCode::OK, "{rev_d}");
    fs::remove_file(harness.root.join("hold-4")).expect("release hold-4");
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let snap = snapshot(&harness, &del_sid).await;
            if snap["turns"][1]["status"] == "completed"
                && harness.server().active_turn_count() == 0
            {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("del blocker finishes");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(calls(&harness), 4);
    let (owner_del_st, owner_del) = harness
        .request(
            Method::DELETE,
            &format!("/api/sessions/{del_sid}/queue/{held_del_id}"),
            None,
        )
        .await;
    assert_eq!(owner_del_st, StatusCode::OK, "{owner_del}");
    assert_eq!(
        answers_when_idle(&harness, &del_sid).await,
        [
            answer("del-first", "completed", "reply-3"),
            answer("del-blocker", "completed", "reply-4"),
            answer("", "interrupted", ""),
            answer("released-after-delete", "completed", "reply-5"),
        ]
    );
    assert_eq!(calls(&harness), 5);

    let (qm_sid_st, qm_created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "projectId": pid,
                "text": "qm-first",
                "cwd": proj_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(qm_sid_st, StatusCode::CREATED, "{qm_created}");
    let qm_sid = qm_created["sessionId"]
        .as_str()
        .expect("qm sid")
        .to_string();
    assert_eq!(
        answers_when_idle(&harness, &qm_sid).await,
        [answer("qm-first", "completed", "reply-6")]
    );
    let (phone_e_sid, phone_e_tok) = pair_phone(
        &harness,
        "held-e2e-dev-e",
        "Nam Phone E",
        "mobile:standard",
        &[&pid],
    )
    .await;
    let (qm_add_st, qm_added) = call_as(
        &harness,
        &phone_e_tok,
        Method::POST,
        &format!("/api/sessions/{qm_sid}/queue"),
        json!({ "input": { "text": "held-qm-to-delete" } }),
    )
    .await;
    assert_eq!(qm_add_st, StatusCode::CREATED, "{qm_added}");
    let held_qm_id = qm_added["message"]["id"]
        .as_str()
        .expect("held qm id")
        .to_string();
    let (rev_e_st, rev_e) = harness
        .request(
            Method::DELETE,
            &format!("/api/network/devices/{phone_e_sid}"),
            None,
        )
        .await;
    assert_eq!(rev_e_st, StatusCode::OK, "{rev_e}");
    let (behind_st, behind_resp) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{qm_sid}/messages"),
            Some(json!({ "text": "released-after-qm-delete" })),
        )
        .await;
    assert_eq!(behind_st, StatusCode::OK, "{behind_resp}");
    assert_eq!(behind_resp["status"], "queued", "{behind_resp}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(calls(&harness), 6);
    let (qm_del_st, qm_del) = harness
        .request(
            Method::DELETE,
            &format!("/api/sessions/{qm_sid}/queue/{held_qm_id}"),
            None,
        )
        .await;
    assert_eq!(qm_del_st, StatusCode::OK, "{qm_del}");
    assert_eq!(
        answers_when_idle(&harness, &qm_sid).await,
        [
            answer("qm-first", "completed", "reply-6"),
            answer("released-after-qm-delete", "completed", "reply-7"),
        ]
    );
    assert_eq!(calls(&harness), 7);

    harness.shutdown().await;
}

#[tokio::test]
async fn duplicate_send_now_on_held_message_syncs_state_and_drains_next_turn() {
    let harness = SandboxHarness::start("held-dup-send-now").await;
    let provider = SupportedProvider::ALL[0];
    install(&harness, provider);

    let proj_dir = harness.root.join("proj-dup");
    fs::create_dir_all(&proj_dir).expect("project dir");
    let (status, made) = harness
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "proj-dup", "path": proj_dir.display().to_string() })),
        )
        .await;
    assert!(status.is_success(), "{made}");
    let pid = made["project"]["id"].as_str().expect("pid").to_string();

    let (status, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "projectId": pid,
                "text": "dup-init",
                "cwd": proj_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [answer("dup-init", "completed", "reply-1")]
    );

    let dup_cmid = "held-dup-cmid-1";
    let (dup_turn_st, dup_turn) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "dup-original", "clientMessageId": dup_cmid })),
        )
        .await;
    assert_eq!(dup_turn_st, StatusCode::OK, "{dup_turn}");
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("dup-init", "completed", "reply-1"),
            answer("dup-original", "completed", "reply-2"),
        ]
    );
    assert_eq!(calls(&harness), 2);

    fs::write(harness.root.join("hold-3"), "1").expect("hold-3");
    let (blocker_st, blocker_resp) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "dup-blocker" })),
        )
        .await;
    assert_eq!(blocker_st, StatusCode::OK, "{blocker_resp}");
    let held_flag_3 = harness.root.join("hold-3");
    let running_flag_3 = harness.root.join("held-3");
    tokio::time::timeout(TIMEOUT, async {
        while !running_flag_3.exists() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("blocker turn starts");

    let (phone_sid, phone_tok) = pair_phone(
        &harness,
        "held-dup-dev-a",
        "Nam Dup Phone",
        "mobile:standard",
        &[&pid],
    )
    .await;
    let (qm_st, qm_resp) = call_as(
        &harness,
        &phone_tok,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        json!({ "input": { "text": "dup-original", "clientMessageId": dup_cmid } }),
    )
    .await;
    assert_eq!(qm_st, StatusCode::CREATED, "{qm_resp}");
    let held_dup_id = qm_resp["message"]["id"]
        .as_str()
        .expect("held dup id")
        .to_string();

    let (rev_st, rev_resp) = harness
        .request(
            Method::DELETE,
            &format!("/api/network/devices/{phone_sid}"),
            None,
        )
        .await;
    assert_eq!(rev_st, StatusCode::OK, "{rev_resp}");

    let (after_st, after_resp) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "after-dup-held" })),
        )
        .await;
    assert_eq!(after_st, StatusCode::OK, "{after_resp}");
    assert_eq!(after_resp["status"], "queued", "{after_resp}");

    fs::remove_file(held_flag_3).expect("release hold-3");
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let snap = snapshot(&harness, &sid).await;
            if snap["turns"][2]["status"] == "completed"
                && harness.server().active_turn_count() == 0
            {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("blocker turn finishes");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(calls(&harness), 3);
    assert_eq!(snapshot(&harness, &sid).await["session"]["status"], "idle");

    let expected_inbox_id = format!("held:{sid}");
    let seq_before_send = max_event_seq(&harness);
    let mut subscriber = harness.server().state().batch4_state.subscribe();
    let (send_st, sent) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/queue/{held_dup_id}/send-now"),
            Some(json!({})),
        )
        .await;
    assert_eq!(send_st, StatusCode::OK, "{sent}");
    assert_eq!(sent["status"], "steered", "{sent}");
    assert_eq!(sent["sent"]["id"], held_dup_id, "{sent}");
    assert_eq!(sent["sent"]["state"], "held", "{sent}");
    assert_eq!(sent["sent"]["deviceName"], "Nam Dup Phone", "{sent}");
    assert_eq!(sent["turn"]["duplicate"], true, "{sent}");

    let mut saw_sent_now = false;
    let mut saw_inbox_resolved = false;
    let mut saw_status_recomputed = false;
    tokio::time::timeout(Duration::from_secs(3), async {
        while !(saw_sent_now && saw_inbox_resolved && saw_status_recomputed) {
            if let Ok(event) = subscriber.recv().await {
                let kind = event.event_type.as_str();
                let payload = &event.payload;
                if kind == "session.queue.sent_now" && payload["messageId"] == held_dup_id {
                    saw_sent_now = true;
                }
                if kind == "inbox.updated"
                    && payload["item"]["id"] == expected_inbox_id
                    && payload["item"]["status"] == "resolved"
                {
                    saw_inbox_resolved = true;
                }
                if kind == "session.updated"
                    && payload["session"]["id"] == sid
                    && matches!(
                        payload["session"]["status"].as_str(),
                        Some("queued" | "running")
                    )
                {
                    saw_status_recomputed = true;
                }
            }
        }
    })
    .await
    .expect("live events synced after duplicate send-now");

    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("dup-init", "completed", "reply-1"),
            answer("dup-original", "completed", "reply-2"),
            answer("dup-blocker", "completed", "reply-3"),
            answer("after-dup-held", "completed", "reply-4"),
        ]
    );
    assert_eq!(calls(&harness), 4);

    let (queue_st, queue_after) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(queue_st, StatusCode::OK, "{queue_after}");
    assert_eq!(queue_after["messages"], json!([]), "{queue_after}");

    let (open_st, open_after) = harness
        .request(Method::GET, "/api/inbox?status=open", None)
        .await;
    assert_eq!(open_st, StatusCode::OK, "{open_after}");
    assert!(
        open_after
            .as_array()
            .expect("open inbox array")
            .iter()
            .all(|item| item["id"] != expected_inbox_id),
        "held inbox item still open: {open_after}"
    );

    let events = events_after(&harness, seq_before_send);
    assert!(
        events
            .iter()
            .any(|(t, p)| t == "session.queue.sent_now" && p["messageId"] == held_dup_id),
        "session.queue.sent_now missing: {events:?}"
    );
    assert!(
        events.iter().any(|(t, p)| {
            t == "inbox.updated"
                && p["item"]["id"] == expected_inbox_id
                && p["item"]["status"] == "resolved"
        }),
        "inbox.updated missing: {events:?}"
    );
    assert!(
        events.iter().any(|(t, p)| t == "session.updated"
            && p["session"]["id"] == sid
            && p["session"]["status"] == "queued"),
        "session.updated (queued) missing: {events:?}"
    );

    harness.shutdown().await;
}
