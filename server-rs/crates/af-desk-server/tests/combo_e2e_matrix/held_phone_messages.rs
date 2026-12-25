use std::fs;
use std::time::Duration;

use af_desk_server::auth::IngressMode;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::routes_batch3::{Batch3Context, try_handle_batch3};
use http::{Method, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};

use super::send_waiting_message_now::{call_as, open_db};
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
        .with_conn(|conn| {
            let seq: i64 =
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
            Ok(seq)
        })
        .expect("max seq")
}

fn events_after(harness: &SandboxHarness, after_seq: i64) -> Vec<(String, Value)> {
    open_db(harness)
        .with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT type, payload FROM events WHERE seq > ?1 ORDER BY seq ASC")?;
            let rows = stmt
                .query_map([after_seq], |r| {
                    let event_type: String = r.get(0)?;
                    let raw: String = r.get(1)?;
                    Ok((event_type, raw))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .map(|(event_type, raw)| {
                    let payload = serde_json::from_str(&raw).unwrap_or(Value::Null);
                    (event_type, payload)
                })
                .collect())
        })
        .expect("events after")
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

    harness.shutdown().await;
}
