#![forbid(unsafe_code)]

#[path = "common/personal_host.rs"]
mod host;
#[path = "common/codemode.rs"]
pub mod support;

use af_desk_server::{server::RunningServer, vault::InMemoryKeyStore};
use af_journey_runner::sandbox::SANDBOX_TOKEN;
use host::{TOKEN, spawn_test_server, temp_root};
use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc, time::Duration};

const PERMISSION: &str = "/api/personal-connections/device-permission";
const PRESENCE: &str = "/api/personal-connections/device-presence";
const QUERY: &str = "/api/personal-connections/device/query";
const PENDING: &str = "/api/personal-connections/device/pending";
const RESPOND: &str = "/api/personal-connections/device/respond";
const BOT_ID: &str = "bot-device";
const CONV_ID: &str = "conv-bot-device";

struct PairedDevice {
    id: String,
    token: String,
}

async fn req(
    s: &RunningServer,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    support::http_req_with_bearer(s.port(), method, path, token, body)
        .await
        .unwrap()
}

async fn pair_device(s: &RunningServer, scope: &str, name: &str) -> PairedDevice {
    let (st, issued) = req(
        s,
        Method::POST,
        "/api/network/mobile-pair",
        TOKEN,
        Some(json!({"scope": scope, "allowLoopback": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let code = issued["code"].as_str().unwrap().to_owned();
    let (st, exchanged) = support::http_req_with_bearer(
        s.port(),
        Method::POST,
        "/api/auth/pair/exchange",
        "",
        Some(json!({"code": code, "deviceName": name, "scope": scope})),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let token = exchanged["sessionToken"].as_str().unwrap().to_owned();
    let id = exchanged["deviceId"]
        .as_str()
        .or_else(|| exchanged["sessionId"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            s.state()
                .batch2_state
                .verify_cds_token(&token)
                .unwrap()
                .session_id
        });
    PairedDevice { id, token }
}

async fn set_presence(
    s: &RunningServer,
    dev: &PairedDevice,
    online: bool,
    supported_kinds: &[&str],
) -> (StatusCode, Value) {
    req(
        s,
        Method::PUT,
        PRESENCE,
        &dev.token,
        Some(json!({
            "online": online,
            "supportedKinds": supported_kinds,
            "ttlSecs": 60,
        })),
    )
    .await
}

async fn set_permission(
    s: &RunningServer,
    device_id: &str,
    conv_id: &str,
    query_kind: &str,
    allow: bool,
) -> (StatusCode, Value) {
    req(
        s,
        Method::PUT,
        PERMISSION,
        TOKEN,
        Some(json!({
            "deviceId": device_id,
            "botId": BOT_ID,
            "conversationId": conv_id,
            "queryKind": query_kind,
            "allow": allow,
        })),
    )
    .await
}

async fn setup(root: &Path) -> (RunningServer, std::path::PathBuf) {
    let (s, _, data_dir) = spawn_test_server(root, Arc::new(InMemoryKeyStore::new())).await;
    let db = s.state().db.clone().unwrap();
    db.create_bot(&json!({
        "botId": BOT_ID,
        "slug": BOT_ID,
        "displayName": "Device Bot",
        "agentHarness": "codex",
        "subagentConfig": {"mode": "off"}
    }))
    .unwrap();
    (s, data_dir)
}

fn calendar_scope() -> Value {
    json!({
        "timeZone": "Asia/Seoul",
        "start": "2026-12-20T09:00:00+09:00",
        "end": "2026-12-20T18:00:00+09:00",
    })
}

fn contact_scope() -> Value {
    json!({
        "allowedFields": ["displayName", "phone"],
    })
}

async fn wait_for_pending(s: &RunningServer, dev: &PairedDevice, request_id: &str) -> Value {
    for _ in 0..40 {
        let (st, body) = req(s, Method::GET, PENDING, &dev.token, None).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        if let Some(found) = body["requests"]
            .as_array()
            .and_then(|arr| arr.iter().find(|r| r["requestId"] == request_id))
        {
            return found.clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("pending request {request_id} did not appear for {}", dev.id);
}

#[tokio::test]
async fn pairing_separated_from_consent_and_single_chosen_device_delivery() {
    let root = temp_root("device-query-routing");
    let (s, _) = setup(&root).await;

    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    let dev_b = pair_device(&s, "mobile:standard", "Phone B").await;
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy", "contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_presence(&s, &dev_b, true, &["calendar_busy", "contact_selected"])
            .await
            .0,
        StatusCode::OK
    );

    let (snap_st, snap_before) = req(&s, Method::GET, "/api/snapshot", TOKEN, None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap_before["capabilities"]["items"]["personal_assist.device_query"]["state"],
        "unavailable"
    );

    let (st, blocked) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-no-consent",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "calendar_busy",
            "scope": calendar_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{blocked}");
    assert_eq!(blocked["error"]["code"], "capability_unavailable");

    let (st, perm_body) = set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true).await;
    assert_eq!(st, StatusCode::OK, "{perm_body}");
    let version = perm_body["permissionVersion"].as_i64().unwrap();
    assert!(version >= 1);

    let (st, wrong_dev) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-unconsented-dev-b",
            "deviceId": dev_b.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "calendar_busy",
            "scope": calendar_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{wrong_dev}");

    let (st, wrong_kind) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-unconsented-kind",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "contact_selected",
            "scope": contact_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{wrong_kind}");

    let (st, wrong_group) =
        set_permission(&s, &dev_a.id, "room-group-1", "calendar_busy", true).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{wrong_group}");

    let port = s.port();
    let dev_a_id = dev_a.id.clone();
    let query_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-cal-1",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });

    let pending_a = wait_for_pending(&s, &dev_a, "req-cal-1").await;
    assert_eq!(pending_a["deviceId"], dev_a.id);
    assert_eq!(pending_a["botId"], BOT_ID);
    assert_eq!(pending_a["conversationId"], CONV_ID);
    assert_eq!(pending_a["queryKind"], "calendar_busy");
    assert_eq!(pending_a["permissionVersion"], version);
    assert!(pending_a["expiresAt"].is_string());

    let (st_b, pending_b) = req(&s, Method::GET, PENDING, &dev_b.token, None).await;
    assert_eq!(st_b, StatusCode::OK, "{pending_b}");
    assert_eq!(pending_b["requests"], json!([]));

    let (st_extra, extra_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-cal-1",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {
                "busy": [{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}],
                "title": "FORBIDDEN_EVENT_TITLE"
            }
        })),
    )
    .await;
    assert_eq!(st_extra, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(extra_body["error"]["code"], "invalid_device_payload");

    let (st_resp, resp_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-cal-1",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {
                "busy": [{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}]
            }
        })),
    )
    .await;
    assert_eq!(st_resp, StatusCode::OK, "{resp_body}");

    let (q_status, q_body) = query_task.await.unwrap();
    assert_eq!(q_status, StatusCode::OK, "{q_body}");
    assert_eq!(q_body["status"], "accepted");
    assert_eq!(q_body["requestId"], "req-cal-1");
    assert_eq!(q_body["deviceId"], dev_a.id);
    assert_eq!(q_body["permissionVersion"], version);
    assert_eq!(
        q_body["result"]["busy"],
        json!([{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}])
    );

    let (st_dup, dup_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-cal-1",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {
                "busy": [{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}]
            }
        })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::CONFLICT, "{dup_body}");
    assert_eq!(dup_body["error"]["code"], "duplicate_response");

    let (st_reuse, reuse_body) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-cal-1",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "calendar_busy",
            "scope": calendar_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st_reuse, StatusCode::CONFLICT, "{reuse_body}");
    assert_eq!(reuse_body["error"]["code"], "duplicate_request");

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn contact_selected_only_allowed_fields_and_zero_persistence_leakage() {
    let root = temp_root("device-query-contact-leak");
    let (s, data_dir) = setup(&root).await;

    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    assert_eq!(
        set_presence(&s, &dev_a, true, &["contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    let (st, perm) = set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", true).await;
    assert_eq!(st, StatusCode::OK, "{perm}");
    let version = perm["permissionVersion"].as_i64().unwrap();

    let sentinel_name = "SYNTH_CONTACT_CANARY_99182";
    let sentinel_phone = "+82-10-9918-2736";

    let port = s.port();
    let dev_a_id = dev_a.id.clone();
    let query_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-contact-1",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "contact_selected",
                "scope": contact_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });

    let _ = wait_for_pending(&s, &dev_a, "req-contact-1").await;

    let (st_unrequested, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-contact-1",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {
                "contact": {
                    "displayName": sentinel_name,
                    "email": "unrequested@example.test"
                }
            }
        })),
    )
    .await;
    assert_eq!(st_unrequested, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_bulk, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-contact-1",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {
                "contacts": [{"displayName": sentinel_name}]
            }
        })),
    )
    .await;
    assert_eq!(st_bulk, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_ok, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-contact-1",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {
                "contact": {
                    "displayName": sentinel_name,
                    "phone": sentinel_phone
                }
            }
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);

    let (q_st, q_body) = query_task.await.unwrap();
    assert_eq!(q_st, StatusCode::OK, "{q_body}");
    assert_eq!(q_body["status"], "accepted");
    assert_eq!(q_body["result"]["contact"]["displayName"], sentinel_name);
    assert_eq!(q_body["result"]["contact"]["phone"], sentinel_phone);

    let (pending_st, pending_after) = req(&s, Method::GET, PENDING, &dev_a.token, None).await;
    assert_eq!(pending_st, StatusCode::OK);
    assert_eq!(pending_after["requests"], json!([]));

    let (snap_st, snap) = req(&s, Method::GET, "/api/snapshot", TOKEN, None).await;
    assert_eq!(snap_st, StatusCode::OK);
    let snap_str = snap.to_string();
    assert!(!snap_str.contains(sentinel_name));
    assert!(!snap_str.contains(sentinel_phone));

    let db = s.state().db.clone().unwrap();
    let bot_msgs = db.list_bot_chat_messages(BOT_ID, Some(CONV_ID)).unwrap();
    let bot_msgs_str = serde_json::to_string(&bot_msgs).unwrap();
    assert!(!bot_msgs_str.contains(sentinel_name));
    assert!(!bot_msgs_str.contains(sentinel_phone));

    let events = db.list_events_after(0, 500).unwrap();
    let events_str = serde_json::to_string(&events).unwrap();
    assert!(!events_str.contains(sentinel_name));
    assert!(!events_str.contains(sentinel_phone));

    for name in ["agentflow.db", "agentflow.db-wal", "agentflow.db-shm"] {
        let p = data_dir.join(name);
        if p.exists() {
            let bytes = fs::read(p).unwrap();
            let lossy = String::from_utf8_lossy(&bytes);
            assert!(!lossy.contains(sentinel_name));
            assert!(!lossy.contains(sentinel_phone));
        }
    }

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn distinguishes_denied_timed_out_offline_revoked_unsupported_and_no_reconnect_auto_exec() {
    let root = temp_root("device-query-states");
    let (s, _) = setup(&root).await;

    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let (st, perm_cal) = set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true).await;
    assert_eq!(st, StatusCode::OK, "{perm_cal}");
    let (st, perm_con) = set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", true).await;
    assert_eq!(st, StatusCode::OK, "{perm_con}");
    let version = perm_con["permissionVersion"].as_i64().unwrap();

    let (st_unsup, unsup) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-unsup",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "contact_selected",
            "scope": contact_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st_unsup, StatusCode::NOT_IMPLEMENTED, "{unsup}");
    assert_eq!(unsup["status"], "unsupported_device");

    let port = s.port();
    let dev_a_id = dev_a.id.clone();
    let denied_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-denied",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });
    let _ = wait_for_pending(&s, &dev_a, "req-denied").await;
    let (st_deny_resp, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-denied",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "denied",
        })),
    )
    .await;
    assert_eq!(st_deny_resp, StatusCode::OK);
    let (st_denied, denied_body) = denied_task.await.unwrap();
    assert_eq!(st_denied, StatusCode::FORBIDDEN, "{denied_body}");
    assert_eq!(denied_body["status"], "denied");
    assert!(denied_body.get("result").is_none());

    let (st_to, to_body) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-timeout",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "calendar_busy",
            "scope": calendar_scope(),
            "timeoutMs": 120,
        })),
    )
    .await;
    assert_eq!(st_to, StatusCode::GATEWAY_TIMEOUT, "{to_body}");
    assert_eq!(to_body["status"], "timed_out");
    assert!(to_body.get("result").is_none());

    assert_eq!(set_presence(&s, &dev_a, false, &[]).await.0, StatusCode::OK);
    let (st_off, off_body) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-offline",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "calendar_busy",
            "scope": calendar_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st_off, StatusCode::SERVICE_UNAVAILABLE, "{off_body}");
    assert_eq!(off_body["status"], "offline");
    assert_eq!(off_body["error"]["code"], "source_unavailable");

    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let (st_pend, pend_reconn) = req(&s, Method::GET, PENDING, &dev_a.token, None).await;
    assert_eq!(st_pend, StatusCode::OK);
    assert_eq!(pend_reconn["requests"], json!([]));

    let (st_late_exp, late_exp) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-timeout",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": []}
        })),
    )
    .await;
    assert_eq!(st_late_exp, StatusCode::GONE, "{late_exp}");
    assert_eq!(late_exp["error"]["code"], "request_expired");

    let dev_a_id = dev_a.id.clone();
    let inflight_off_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-inflight-offline",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });
    let _ = wait_for_pending(&s, &dev_a, "req-inflight-offline").await;
    assert_eq!(set_presence(&s, &dev_a, false, &[]).await.0, StatusCode::OK);
    let (st_ioff, ioff_body) = inflight_off_task.await.unwrap();
    assert_eq!(st_ioff, StatusCode::SERVICE_UNAVAILABLE, "{ioff_body}");
    assert_eq!(ioff_body["status"], "offline");
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let (st_pend_ioff, pend_ioff) = req(&s, Method::GET, PENDING, &dev_a.token, None).await;
    assert_eq!(st_pend_ioff, StatusCode::OK);
    assert_eq!(pend_ioff["requests"], json!([]));

    let dev_a_id = dev_a.id.clone();
    let rev_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-revoked-perm",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });
    let _ = wait_for_pending(&s, &dev_a, "req-revoked-perm").await;
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", false)
            .await
            .0,
        StatusCode::OK
    );
    let (st_rev, rev_body) = rev_task.await.unwrap();
    assert_eq!(st_rev, StatusCode::CONFLICT, "{rev_body}");
    assert_eq!(rev_body["status"], "revoked");
    assert_eq!(rev_body["error"]["code"], "permission_changed");

    let (st_late_rev, late_rev) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-revoked-perm",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": [{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}]}
        })),
    )
    .await;
    assert_eq!(st_late_rev, StatusCode::CONFLICT, "{late_rev}");

    let (st_regrant, _) = set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true).await;
    assert_eq!(st_regrant, StatusCode::OK);
    let dev_a_id = dev_a.id.clone();
    let dev_rev_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-revoked-dev",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });
    let _ = wait_for_pending(&s, &dev_a, "req-revoked-dev").await;
    let (st_del, _) = req(
        &s,
        Method::DELETE,
        &format!("/api/mobile/devices/{}", dev_a.id),
        TOKEN,
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK);
    let (st_dev_rev, dev_rev_body) = dev_rev_task.await.unwrap();
    assert_eq!(st_dev_rev, StatusCode::CONFLICT, "{dev_rev_body}");
    assert_eq!(dev_rev_body["status"], "revoked");

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn rejects_different_owner_spoofed_device_id_and_readonly_device() {
    let root = temp_root("device-query-security");
    let (s, _) = setup(&root).await;

    assert_eq!(
        req(&s, Method::POST, QUERY, SANDBOX_TOKEN, None).await.0,
        StatusCode::UNAUTHORIZED
    );

    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    let dev_b = pair_device(&s, "mobile:standard", "Phone B").await;
    let dev_ro = pair_device(&s, "mobile:readonly", "ReadOnly Phone").await;

    let (st_ro_perm, ro_perm_body) =
        set_permission(&s, &dev_ro.id, CONV_ID, "calendar_busy", true).await;
    assert_eq!(st_ro_perm, StatusCode::FORBIDDEN);
    assert_eq!(ro_perm_body["error"]["code"], "readonly_device_forbidden");

    let (st_non_mobile, non_mobile_body) = req(
        &s,
        Method::PUT,
        PRESENCE,
        TOKEN,
        Some(json!({"online": true, "supportedKinds": ["calendar_busy"]})),
    )
    .await;
    assert_eq!(st_non_mobile, StatusCode::FORBIDDEN);
    assert_eq!(non_mobile_body["error"]["code"], "mobile_device_required");

    assert_eq!(
        set_presence(&s, &dev_ro, true, &["calendar_busy"]).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        req(&s, Method::GET, PENDING, &dev_ro.token, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        req(
            &s,
            Method::POST,
            RESPOND,
            &dev_ro.token,
            Some(json!({
                "requestId": "req-ro",
                "deviceId": dev_ro.id,
                "permissionVersion": 1,
                "decision": "denied",
            })),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let (st_spoof_pres, spoof_pres_body) = req(
        &s,
        Method::PUT,
        PRESENCE,
        &dev_b.token,
        Some(json!({
            "deviceId": dev_a.id,
            "online": true,
            "supportedKinds": ["calendar_busy"],
        })),
    )
    .await;
    assert_eq!(st_spoof_pres, StatusCode::FORBIDDEN);
    assert_eq!(spoof_pres_body["error"]["code"], "device_id_mismatch");

    assert_eq!(
        req(
            &s,
            Method::PUT,
            PERMISSION,
            &dev_a.token,
            Some(json!({
                "deviceId": dev_a.id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "allow": true,
            })),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    let (st_perm, perm) = set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true).await;
    assert_eq!(st_perm, StatusCode::OK, "{perm}");
    let version = perm["permissionVersion"].as_i64().unwrap();

    assert_eq!(
        req(
            &s,
            Method::POST,
            QUERY,
            &dev_a.token,
            Some(json!({
                "requestId": "req-mobile-caller",
                "deviceId": dev_a.id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 500,
            })),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    for bad_path in [
        "/api/personal-connections/device/query/",
        "/api/personal-connections/device/qu%65ry",
        "/api/personal-connections/device/unknown",
    ] {
        assert_eq!(
            req(&s, Method::POST, bad_path, TOKEN, None).await.0,
            StatusCode::NOT_FOUND
        );
    }

    let port = s.port();
    let dev_a_id = dev_a.id.clone();
    let query_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-spoof-target",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });
    let _ = wait_for_pending(&s, &dev_a, "req-spoof-target").await;

    let (st_missing_req, missing_req_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-never-existed",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "denied",
        })),
    )
    .await;
    assert_eq!(st_missing_req, StatusCode::NOT_FOUND);
    assert_eq!(missing_req_body["error"]["code"], "request_not_found");

    let (st_spoof1, spoof1_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_b.token,
        Some(json!({
            "requestId": "req-spoof-target",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": []}
        })),
    )
    .await;
    assert_eq!(st_spoof1, StatusCode::FORBIDDEN);
    assert_eq!(spoof1_body["error"]["code"], "device_id_mismatch");

    let (st_spoof2, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_b.token,
        Some(json!({
            "requestId": "req-spoof-target",
            "deviceId": dev_b.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": []}
        })),
    )
    .await;
    assert_eq!(st_spoof2, StatusCode::FORBIDDEN);

    let (st_real, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-spoof-target",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": []}
        })),
    )
    .await;
    assert_eq!(st_real, StatusCode::OK);
    let (q_st, q_body) = query_task.await.unwrap();
    assert_eq!(q_st, StatusCode::OK, "{q_body}");
    assert_eq!(q_body["status"], "accepted");

    let dev_a_id = dev_a.id.clone();
    let owner_swap_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-different-owner",
                "deviceId": dev_a_id,
                "botId": BOT_ID,
                "conversationId": CONV_ID,
                "queryKind": "calendar_busy",
                "scope": calendar_scope(),
                "timeoutMs": 5000,
            })),
        )
        .await
        .unwrap()
    });
    let _ = wait_for_pending(&s, &dev_a, "req-different-owner").await;

    let db = s.state().db.clone().unwrap();
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE personal_assist_install_owner SET account_id = 'other-owner', binding_id = 'other-binding' WHERE singleton = 1",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let (st_after_owner_swap, swap_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-different-owner",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": [{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}]}
        })),
    )
    .await;
    assert_eq!(
        st_after_owner_swap,
        StatusCode::SERVICE_UNAVAILABLE,
        "{swap_body}"
    );
    assert_eq!(swap_body["error"]["code"], "capability_unavailable");

    db.set_personal_device_permission(
        "other-owner",
        &dev_b.id,
        BOT_ID,
        CONV_ID,
        "calendar_busy",
        true,
    )
    .unwrap();

    let (st_after_reopen, reopen_body) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-different-owner",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": [{"start": "2026-12-20T01:00:00Z", "end": "2026-12-20T02:00:00Z"}]}
        })),
    )
    .await;
    assert_eq!(st_after_reopen, StatusCode::CONFLICT, "{reopen_body}");

    let (st_owner_q, owner_q_body) = owner_swap_task.await.unwrap();
    assert_eq!(st_owner_q, StatusCode::CONFLICT, "{owner_q_body}");
    assert_eq!(owner_q_body["status"], "revoked");
    assert!(owner_q_body.get("result").is_none());

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
