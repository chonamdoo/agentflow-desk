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
const DISCOVERY: &str = "/api/personal-connections/device/discovery";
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

async fn req_with_cache_header(
    s: &RunningServer,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value, Option<String>) {
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpStream;

    let stream = TcpStream::connect(("127.0.0.1", s.port()))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{}", s.port()));
    if !token.is_empty() {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(&v).expect("encode json")
        }
        None => Vec::new(),
    };
    let resp = sender
        .send_request(
            builder
                .body(Full::new(bytes::Bytes::from(bytes)))
                .expect("request"),
        )
        .await
        .expect("send");
    let status = resp.status();
    let cache_control = resp
        .headers()
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body_bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let json_val = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
    (status, json_val, cache_control)
}

fn discovery_body(device_id: &str, bot_id: &str, conv_id: &str) -> Value {
    json!({
        "deviceId": device_id,
        "botId": bot_id,
        "conversationId": conv_id,
    })
}

async fn set_presence_with_ttl(
    s: &RunningServer,
    dev: &PairedDevice,
    online: bool,
    supported_kinds: &[&str],
    ttl_secs: u64,
) -> (StatusCode, Value) {
    req(
        s,
        Method::PUT,
        PRESENCE,
        &dev.token,
        Some(json!({
            "online": online,
            "supportedKinds": supported_kinds,
            "ttlSecs": ttl_secs,
        })),
    )
    .await
}

#[tokio::test]
async fn device_discovery_reports_supported_and_allowed_intersection() {
    let root = temp_root("device-discovery-intersection");
    let (s, _) = setup(&root).await;
    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    let dev_ro = pair_device(&s, "mobile:readonly", "ReadOnly A").await;

    let (st_cap, cap_body, cap_cc) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_cap, StatusCode::SERVICE_UNAVAILABLE, "{cap_body}");
    assert_eq!(cap_body["error"]["code"], "capability_unavailable");
    assert_eq!(
        cap_body["error"]["capability"],
        "personal_assist.device_query"
    );
    assert_eq!(cap_cc.as_deref(), Some("no-store"));

    let (st_cap_slash, _, _) = req_with_cache_header(
        &s,
        Method::POST,
        &format!("{DISCOVERY}/"),
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_cap_slash, StatusCode::NOT_FOUND);

    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy", "contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );

    let (st_unauth, _, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        "",
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let (st_std_caller, std_body, std_cc) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        &dev_a.token,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_std_caller, StatusCode::FORBIDDEN, "{std_body}");
    assert_eq!(std_body["error"]["code"], "owner_required");
    assert_eq!(std_cc.as_deref(), Some("no-store"));

    let (st_ro_caller, ro_caller_body, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        &dev_ro.token,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_ro_caller, StatusCode::FORBIDDEN, "{ro_caller_body}");
    assert_eq!(ro_caller_body["error"]["code"], "forbidden");

    let (st_ro_target, ro_body, ro_cc) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_ro.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_ro_target, StatusCode::FORBIDDEN, "{ro_body}");
    assert_eq!(ro_body["error"]["code"], "readonly_device_forbidden");
    assert_eq!(ro_cc.as_deref(), Some("no-store"));

    let (st_missing, missing_body, missing_cc) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body("dev-missing", BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_missing, StatusCode::NOT_FOUND, "{missing_body}");
    assert_eq!(missing_body["error"]["code"], "device_not_found");
    assert_eq!(missing_cc.as_deref(), Some("no-store"));

    for bad_key in ["allow", "scope", "requestId", "queryKind", "device_id"] {
        let mut payload = discovery_body(&dev_a.id, BOT_ID, CONV_ID);
        payload
            .as_object_mut()
            .unwrap()
            .insert(bad_key.to_string(), json!("bad"));
        let (st_bad, body, cc) =
            req_with_cache_header(&s, Method::POST, DISCOVERY, TOKEN, Some(payload)).await;
        assert_eq!(
            st_bad,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad_key}: {body}"
        );
        assert_eq!(body["error"]["code"], "invalid_input");
        assert_eq!(cc.as_deref(), Some("no-store"));
    }
    let (st_q, q_body, _) = req_with_cache_header(
        &s,
        Method::POST,
        &format!("{DISCOVERY}?extra=1"),
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_q, StatusCode::UNPROCESSABLE_ENTITY, "{q_body}");
    assert_eq!(q_body["error"]["code"], "invalid_input");

    let (st_bad_id, bad_id_body, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body("bad id!", BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_bad_id, StatusCode::UNPROCESSABLE_ENTITY, "{bad_id_body}");
    assert_eq!(bad_id_body["error"]["code"], "invalid_input");

    for bad_path in [
        "/api/personal-connections/device/discovery/",
        "/api/personal-connections/device/disc%6fvery",
    ] {
        assert_eq!(
            req(&s, Method::POST, bad_path, TOKEN, None).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        req(&s, Method::GET, DISCOVERY, TOKEN, None).await.0,
        StatusCode::NOT_FOUND
    );

    let (st, disc, cc) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{disc}");
    assert_eq!(cc.as_deref(), Some("no-store"));
    assert_eq!(disc["schema"], 1);
    assert_eq!(disc["deviceId"], dev_a.id);
    assert_eq!(disc["online"], true);
    assert_eq!(
        disc["supportedKinds"],
        json!(["calendar_busy", "contact_selected"])
    );
    assert_eq!(disc["allowedKinds"], json!(["calendar_busy"]));
    assert_eq!(disc["availableKinds"], json!(["calendar_busy"]));
    assert!(disc["presenceExpiresInMs"].as_u64().unwrap() > 0);

    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", true)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let (st2, disc2, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st2, StatusCode::OK, "{disc2}");
    assert_eq!(disc2["supportedKinds"], json!(["calendar_busy"]));
    assert_eq!(
        disc2["allowedKinds"],
        json!(["calendar_busy", "contact_selected"])
    );
    assert_eq!(disc2["availableKinds"], json!(["calendar_busy"]));

    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", false)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_presence(&s, &dev_a, true, &["contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    let (st3, disc3, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st3, StatusCode::OK, "{disc3}");
    assert_eq!(disc3["online"], true);
    assert_eq!(disc3["supportedKinds"], json!(["contact_selected"]));
    assert_eq!(disc3["allowedKinds"], json!(["calendar_busy"]));
    assert_eq!(disc3["availableKinds"], json!([]));

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_discovery_does_not_enqueue_or_read_personal_data() {
    let root = temp_root("device-discovery-no-side-effects");
    let (s, _) = setup(&root).await;
    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy", "contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );
    let db = s.state().db.clone().unwrap();
    let count_before: i64 = db
        .with_conn(|conn| {
            let n = conn.query_row(
                "SELECT COUNT(*) FROM personal_device_query_permissions",
                [],
                |r| r.get(0),
            )?;
            Ok(n)
        })
        .unwrap();
    let versions_before: i64 = db
        .with_conn(|conn| {
            let n = conn.query_row(
                "SELECT COUNT(*) FROM personal_device_query_versions",
                [],
                |r| r.get(0),
            )?;
            Ok(n)
        })
        .unwrap();

    for _ in 0..3 {
        let (st, disc, cc) = req_with_cache_header(
            &s,
            Method::POST,
            DISCOVERY,
            TOKEN,
            Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{disc}");
        assert_eq!(cc.as_deref(), Some("no-store"));
        assert!(disc.get("requestId").is_none());
        assert!(disc.get("result").is_none());
        assert!(disc.get("contact").is_none());
        assert!(disc.get("busy").is_none());
        let raw = disc.to_string();
        assert!(!raw.contains(&dev_a.token));
        assert!(!raw.contains(TOKEN));
    }

    let (st_pend, pend) = req(&s, Method::GET, PENDING, &dev_a.token, None).await;
    assert_eq!(st_pend, StatusCode::OK, "{pend}");
    assert_eq!(pend["requests"], json!([]));

    let count_after: i64 = db
        .with_conn(|conn| {
            let n = conn.query_row(
                "SELECT COUNT(*) FROM personal_device_query_permissions",
                [],
                |r| r.get(0),
            )?;
            Ok(n)
        })
        .unwrap();
    assert_eq!(count_after, count_before);
    let versions_after: i64 = db
        .with_conn(|conn| {
            let n = conn.query_row(
                "SELECT COUNT(*) FROM personal_device_query_versions",
                [],
                |r| r.get(0),
            )?;
            Ok(n)
        })
        .unwrap();
    assert_eq!(versions_after, versions_before);

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_discovery_rejects_ssh_attach_caller_with_owner_required_no_store() {
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpStream;

    let root = temp_root("device-discovery-ssh-attach");
    let data_dir = root.join("data");
    let lock_home = root.join("home");
    let discovery_home = root.join("discovery-home");
    let discovery_bin = root.join("discovery-bin");
    for d in [&data_dir, &lock_home, &discovery_home, &discovery_bin] {
        fs::create_dir_all(d).expect("mkdir");
    }
    let config = af_desk_server::config::Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: Some(root.join("shadow.jsonl")),
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.14-conn-p3".to_string(),
        instance_id: "conn-p3-attach".to_string(),
        attach_port: Some(0),
        headless_host: true,
        host_mode: af_desk_server::config::HostMode::Normal,
        resume_cmd: None,
    };
    let s = af_desk_server::server::spawn_server_with_isolated_discovery(
        config,
        discovery_home,
        discovery_bin,
        true,
    )
    .await
    .expect("spawn server");
    let db = s.state().db.clone().unwrap();
    db.create_bot(&json!({
        "botId": BOT_ID,
        "slug": BOT_ID,
        "displayName": "Device Bot",
        "agentHarness": "codex",
        "subagentConfig": {"mode": "off"}
    }))
    .unwrap();
    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );

    let attach_port = s.ssh_attach_port().expect("ssh attach active");
    let (st_issue, issued) = req(
        &s,
        Method::POST,
        "/api/auth/device/issue",
        TOKEN,
        Some(json!({ "label": "Attach Test" })),
    )
    .await;
    assert_eq!(st_issue, StatusCode::OK, "{issued}");
    let code = issued["code"].as_str().expect("code");
    let host_hdr = format!("127.0.0.1:{attach_port}");
    let origin = format!("http://{host_hdr}");

    let stream = TcpStream::connect(("127.0.0.1", attach_port))
        .await
        .expect("connect attach");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let ex_body = serde_json::to_vec(&json!({
        "code": code,
        "deviceLabel": "Attach Test",
        "instanceId": s.instance_id(),
    }))
    .unwrap();
    let ex_req = hyper::Request::builder()
        .method(Method::POST)
        .uri("/api/auth/device/exchange")
        .header("host", &host_hdr)
        .header("origin", &origin)
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(ex_body)))
        .unwrap();
    let ex_resp = sender.send_request(ex_req).await.unwrap();
    assert_eq!(ex_resp.status(), StatusCode::OK);
    let cookie_prefix = format!("codeden_attach_{attach_port}=");
    let cookie = ex_resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|raw| {
            let first = raw.split(';').next()?.trim();
            first.starts_with(&cookie_prefix).then(|| first.to_string())
        })
        .expect("attach cookie");

    let disc_stream = TcpStream::connect(("127.0.0.1", attach_port))
        .await
        .expect("connect attach disc");
    let (mut disc_sender, disc_conn) =
        hyper::client::conn::http1::handshake(TokioIo::new(disc_stream))
            .await
            .expect("handshake disc");
    tokio::spawn(async move {
        let _ = disc_conn.await;
    });
    let disc_bytes = serde_json::to_vec(&discovery_body(&dev_a.id, BOT_ID, CONV_ID)).unwrap();
    let disc_req = hyper::Request::builder()
        .method(Method::POST)
        .uri(DISCOVERY)
        .header("host", &host_hdr)
        .header("origin", &origin)
        .header("cookie", cookie)
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(disc_bytes)))
        .unwrap();
    let disc_resp = disc_sender.send_request(disc_req).await.unwrap();
    let disc_status = disc_resp.status();
    let disc_cc = disc_resp
        .headers()
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let disc_body_bytes = disc_resp.into_body().collect().await.unwrap().to_bytes();
    let disc_json: Value = serde_json::from_slice(&disc_body_bytes).unwrap_or(Value::Null);
    assert_eq!(disc_status, StatusCode::FORBIDDEN, "{disc_json}");
    assert_eq!(disc_json["error"]["code"], "owner_required");
    assert_eq!(disc_cc.as_deref(), Some("no-store"));

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_discovery_expires_with_presence() {
    let root = temp_root("device-discovery-ttl");
    let (s, _) = setup(&root).await;
    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_presence_with_ttl(&s, &dev_a, true, &["calendar_busy"], 5)
            .await
            .0,
        StatusCode::OK
    );

    let (st_on, on_body, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_on, StatusCode::OK, "{on_body}");
    assert_eq!(on_body["online"], true);
    assert_eq!(on_body["availableKinds"], json!(["calendar_busy"]));
    let remaining = on_body["presenceExpiresInMs"].as_u64().unwrap();
    assert!((1..=5000).contains(&remaining), "{on_body}");

    tokio::time::sleep(Duration::from_millis(5200)).await;

    let (st_exp, exp_body, cc) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_exp, StatusCode::OK, "{exp_body}");
    assert_eq!(cc.as_deref(), Some("no-store"));
    assert_eq!(exp_body["online"], false);
    assert_eq!(exp_body["supportedKinds"], json!([]));
    assert_eq!(exp_body["allowedKinds"], json!(["calendar_busy"]));
    assert_eq!(exp_body["availableKinds"], json!([]));
    assert_eq!(exp_body["presenceExpiresInMs"], 0);

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_discovery_rechecks_revoked_permission() {
    let root = temp_root("device-discovery-revoked");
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
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", true)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_b.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );

    let (st1, d1, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st1, StatusCode::OK, "{d1}");
    assert_eq!(
        d1["allowedKinds"],
        json!(["calendar_busy", "contact_selected"])
    );

    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", false)
            .await
            .0,
        StatusCode::OK
    );
    let (st2, d2, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st2, StatusCode::OK, "{d2}");
    assert_eq!(d2["allowedKinds"], json!(["calendar_busy"]));
    assert_eq!(d2["availableKinds"], json!(["calendar_busy"]));

    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", false)
            .await
            .0,
        StatusCode::OK
    );
    let (st3, d3, cc3) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st3, StatusCode::FORBIDDEN, "{d3}");
    assert_eq!(d3["error"]["code"], "personal_device_query_denied");
    assert_eq!(cc3.as_deref(), Some("no-store"));

    assert_eq!(
        set_permission(&s, &dev_b.id, CONV_ID, "calendar_busy", false)
            .await
            .0,
        StatusCode::OK
    );
    let (st4, d4, cc4) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st4, StatusCode::SERVICE_UNAVAILABLE, "{d4}");
    assert_eq!(d4["error"]["code"], "capability_unavailable");
    assert_eq!(cc4.as_deref(), Some("no-store"));

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_discovery_is_bound_to_requested_conversation() {
    let root = temp_root("device-discovery-conv-bound");
    let (s, _) = setup(&root).await;
    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy", "contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );

    let (st_ok, ok_body, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{ok_body}");
    assert_eq!(ok_body["allowedKinds"], json!(["calendar_busy"]));

    let (st_other_conv, other_conv, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, "conv-other")),
    )
    .await;
    assert_eq!(st_other_conv, StatusCode::FORBIDDEN, "{other_conv}");
    assert_eq!(other_conv["error"]["code"], "personal_device_query_denied");

    let (st_other_bot, other_bot, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, "bot-other", CONV_ID)),
    )
    .await;
    assert_eq!(st_other_bot, StatusCode::FORBIDDEN, "{other_bot}");
    assert_eq!(other_bot["error"]["code"], "personal_device_query_denied");

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_discovery_does_not_expose_other_devices() {
    let root = temp_root("device-discovery-isolation");
    let (s, _) = setup(&root).await;
    let dev_a = pair_device(&s, "mobile:standard", "Phone A").await;
    let dev_b = pair_device(&s, "mobile:standard", "Phone B").await;
    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    assert_eq!(
        set_presence(&s, &dev_b, true, &["contact_selected"])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        set_permission(&s, &dev_b.id, CONV_ID, "contact_selected", true)
            .await
            .0,
        StatusCode::OK
    );

    let (st_a, body_a, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_a, StatusCode::OK, "{body_a}");
    let raw_a = body_a.to_string();
    assert_eq!(body_a["deviceId"], dev_a.id);
    assert_eq!(body_a["supportedKinds"], json!(["calendar_busy"]));
    assert_eq!(body_a["allowedKinds"], json!(["calendar_busy"]));
    assert_eq!(body_a["availableKinds"], json!(["calendar_busy"]));
    assert!(!raw_a.contains(&dev_b.id));
    assert!(!raw_a.contains("contact_selected"));

    let (st_b, body_b, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_b.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_b, StatusCode::OK, "{body_b}");
    let raw_b = body_b.to_string();
    assert_eq!(body_b["deviceId"], dev_b.id);
    assert_eq!(body_b["supportedKinds"], json!(["contact_selected"]));
    assert_eq!(body_b["allowedKinds"], json!(["contact_selected"]));
    assert_eq!(body_b["availableKinds"], json!(["contact_selected"]));
    assert!(!raw_b.contains(&dev_a.id));
    assert!(!raw_b.contains("calendar_busy"));

    let (st_snap, snap) = req(&s, Method::GET, "/api/snapshot", TOKEN, None).await;
    assert_eq!(st_snap, StatusCode::OK);
    let cap_entry = &snap["capabilities"]["items"]["personal_assist.device_query"];
    assert_eq!(cap_entry, &json!({ "state": "available" }));

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn device_query_still_rejects_changed_support_after_discovery() {
    let root = temp_root("device-discovery-query-drift");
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
    assert_eq!(
        set_permission(&s, &dev_a.id, CONV_ID, "calendar_busy", true)
            .await
            .0,
        StatusCode::OK
    );
    let (st_perm, perm) = set_permission(&s, &dev_a.id, CONV_ID, "contact_selected", true).await;
    assert_eq!(st_perm, StatusCode::OK, "{perm}");
    let version = perm["permissionVersion"].as_i64().unwrap();

    let (st_disc, disc, _) = req_with_cache_header(
        &s,
        Method::POST,
        DISCOVERY,
        TOKEN,
        Some(discovery_body(&dev_a.id, BOT_ID, CONV_ID)),
    )
    .await;
    assert_eq!(st_disc, StatusCode::OK, "{disc}");
    assert_eq!(
        disc["availableKinds"],
        json!(["calendar_busy", "contact_selected"])
    );

    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let (st_unsup, unsup) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-drift-unsup",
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

    assert_eq!(set_presence(&s, &dev_a, false, &[]).await.0, StatusCode::OK);
    let (st_off, off) = req(
        &s,
        Method::POST,
        QUERY,
        TOKEN,
        Some(json!({
            "requestId": "req-drift-offline",
            "deviceId": dev_a.id,
            "botId": BOT_ID,
            "conversationId": CONV_ID,
            "queryKind": "calendar_busy",
            "scope": calendar_scope(),
            "timeoutMs": 500,
        })),
    )
    .await;
    assert_eq!(st_off, StatusCode::SERVICE_UNAVAILABLE, "{off}");
    assert_eq!(off["error"]["code"], "source_unavailable");

    assert_eq!(
        set_presence(&s, &dev_a, true, &["calendar_busy"]).await.0,
        StatusCode::OK
    );
    let port = s.port();
    let dev_a_id = dev_a.id.clone();
    let q_task = tokio::spawn(async move {
        support::http_req_with_bearer(
            port,
            Method::POST,
            QUERY,
            TOKEN,
            Some(json!({
                "requestId": "req-drift-ok",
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
    let _ = wait_for_pending(&s, &dev_a, "req-drift-ok").await;
    let (_, pend_b) = req(&s, Method::GET, PENDING, &dev_b.token, None).await;
    assert_eq!(pend_b["requests"], json!([]));
    let (st_resp, _) = req(
        &s,
        Method::POST,
        RESPOND,
        &dev_a.token,
        Some(json!({
            "requestId": "req-drift-ok",
            "deviceId": dev_a.id,
            "permissionVersion": version,
            "decision": "accepted",
            "payload": {"busy": []}
        })),
    )
    .await;
    assert_eq!(st_resp, StatusCode::OK);
    let (st_q, q_body) = q_task.await.unwrap();
    assert_eq!(st_q, StatusCode::OK, "{q_body}");
    assert_eq!(q_body["status"], "accepted");
    assert_eq!(q_body["deviceId"], dev_a.id);

    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
