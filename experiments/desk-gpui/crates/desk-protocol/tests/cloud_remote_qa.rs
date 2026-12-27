use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use desk_protocol::{
    AbortTarget, AdvanceRoomRequest, CreateQaRequestBody, CreateRoomRequest, DeskClient,
    DeskConfig, DeskError, DeviceExchangeRequest, HostMode, QaPlatform, QaRequestState, QaVerdict,
    SendRoomMessageRequest, SessionGate, SessionScope, UpdateRoomRequest,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_one_shot_http(
    status_line: &'static str,
    extra_headers: &'static str,
    body: &'static str,
) -> (
    String,
    Arc<AtomicUsize>,
    tokio::sync::oneshot::Receiver<String>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();
    let (req_tx, req_rx) = tokio::sync::oneshot::channel();

    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            hits_clone.fetch_add(1, Ordering::SeqCst);
            let mut buf = vec![0u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let raw_req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let _ = req_tx.send(raw_req);
            let resp = format!(
                "{status_line}\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        }
    });

    (format!("http://127.0.0.1:{}", addr.port()), hits, req_rx)
}

#[tokio::test]
async fn auth_device_exchange_sends_origin_no_bearer_and_returns_cookie_config() {
    let body = r#"{
        "sessionId": "sess-1",
        "scope": "desktop:attach",
        "boundOrigin": "http://127.0.0.1:PORT",
        "expiresAt": "2026-11-27T18:00:00Z",
        "instanceId": "inst-xyz",
        "serverVersion": "0.9.1"
    }"#;
    let (base_url, hits, req_rx) = spawn_one_shot_http(
        "HTTP/1.1 200 OK",
        "Set-Cookie: codeden_attach_4327=tok_mem_only; HttpOnly; SameSite=Strict; Path=/\r\n",
        body,
    )
    .await;

    let req = DeviceExchangeRequest {
        code: "one-time-code-123".to_string(),
        device_label: "mac-gpui".to_string(),
        instance_id: "inst-xyz".to_string(),
    };
    let (cfg, res) = DeskClient::exchange_device_code(&base_url, &base_url, &req)
        .await
        .expect("exchange succeeds");

    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(res.scope, SessionScope::DesktopAttach);
    assert!(cfg.is_remote_attach());
    assert_eq!(
        cfg.cookie_header(),
        Some("codeden_attach_4327=tok_mem_only")
    );
    assert_eq!(cfg.origin(), Some(base_url.as_str()));

    let raw_req = req_rx.await.expect("captured request");
    let lower = raw_req.to_ascii_lowercase();
    assert!(lower.contains("post /api/auth/device/exchange "));
    assert!(lower.contains(&format!("origin: {}", base_url.to_ascii_lowercase())));
    assert!(!lower.contains("authorization:"));
}

#[tokio::test]
async fn session_gate_blocks_all_http_bots_genui_qa_and_ws_after_revoke() {
    let (base_url, hits, _req_rx) = spawn_one_shot_http("HTTP/1.1 200 OK", "", "{}").await;
    let cfg = DeskConfig::new_remote_attach(
        &base_url,
        "codeden_attach_4327=SECRET_COOKIE_LEAK_GUARD".to_string(),
        base_url.clone(),
    )
    .expect("remote config");
    let gate = SessionGate::open();
    let client = DeskClient::new_with_gate(cfg, gate.clone()).expect("client");

    gate.revoke();

    assert!(matches!(
        client.get_snapshot().await,
        Err(DeskError::SessionRevoked)
    ));
    assert!(matches!(
        client.get_host_status().await,
        Err(DeskError::SessionRevoked)
    ));
    assert!(matches!(
        client.list_bots().await,
        Err(DeskError::SessionRevoked)
    ));
    assert!(matches!(
        client.list_bot_genui("bot-1").await,
        Err(DeskError::SessionRevoked)
    ));
    assert!(matches!(
        client.list_qa_requests(None, None).await,
        Err(DeskError::SessionRevoked)
    ));
    assert!(matches!(
        client
            .post_af_abort(&AbortTarget::Run {
                project: "proj-1".to_string(),
                run: "run-1".to_string(),
            })
            .await,
        Err(DeskError::SessionRevoked)
    ));
    assert!(matches!(
        client.build_ws_request("/ws"),
        Err(DeskError::SessionRevoked)
    ));
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn remote_attach_http_and_ws_send_cookie_and_origin_never_bearer() {
    let body = r#"{"mode":"boot-hold","headlessHost":true,"canResume":true,"instanceId":"inst-1"}"#;
    let (base_url, hits, req_rx) = spawn_one_shot_http("HTTP/1.1 200 OK", "", body).await;
    let cfg = DeskConfig::new_remote_attach(
        &base_url,
        "codeden_attach_4327=cookie_val_99".to_string(),
        base_url.clone(),
    )
    .expect("remote config");
    let client = DeskClient::new(cfg).expect("client");

    let status = client.get_host_status().await.expect("host status");
    assert_eq!(status.mode, HostMode::BootHold);
    assert!(status.can_resume);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let raw_req = req_rx.await.expect("captured request");
    let lower = raw_req.to_ascii_lowercase();
    assert!(lower.contains("cookie: codeden_attach_4327=cookie_val_99"));
    assert!(lower.contains(&format!("origin: {}", base_url.to_ascii_lowercase())));
    assert!(!lower.contains("authorization:"));

    let ws_req = client.build_ws_request("/ws").expect("ws req");
    assert_eq!(
        ws_req.headers().get("cookie").and_then(|v| v.to_str().ok()),
        Some("codeden_attach_4327=cookie_val_99")
    );
    assert_eq!(
        ws_req.headers().get("origin").and_then(|v| v.to_str().ok()),
        Some(base_url.as_str())
    );
    assert!(ws_req.headers().get("authorization").is_none());
}

#[tokio::test]
async fn qa_client_create_and_approve_hit_contract_routes() {
    let body = r#"{
        "requestId": "req-qa-1",
        "projectId": "proj-1",
        "afRun": "run-1",
        "commitSha": "deadbeef",
        "suiteId": "smoke",
        "suiteVersion": "v1",
        "requiredPlatforms": ["android", "ios"],
        "payloadSha256": "sha-payload",
        "state": "draft",
        "attempts": []
    }"#;
    let (base_url, hits, req_rx) = spawn_one_shot_http("HTTP/1.1 200 OK", "", body).await;
    let cfg = DeskConfig::new(&base_url, "local-tok").expect("local cfg");
    let client = DeskClient::new(cfg).expect("client");

    let created = client
        .create_qa_request(&CreateQaRequestBody {
            request_id: "req-qa-1".to_string(),
            project_id: "proj-1".to_string(),
            af_run: "run-1".to_string(),
            commit_sha: None,
            suite_id: "smoke".to_string(),
            required_platforms: vec![QaPlatform::Android, QaPlatform::Ios],
        })
        .await
        .expect("create qa");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(created.state, QaRequestState::Draft);
    assert!(!created.is_af_run_done);
    assert!(!QaVerdict::Pass.is_af_run_done());

    let raw_req = req_rx.await.expect("captured request");
    assert!(raw_req.starts_with("POST /api/qa/requests "));
    assert!(raw_req.contains("\"afRun\":\"run-1\""));
    assert!(!raw_req.contains("\"commitSha\""));

    let (base_url_sha, hits_sha, req_rx_sha) =
        spawn_one_shot_http("HTTP/1.1 200 OK", "", body).await;
    let client_sha =
        DeskClient::new(DeskConfig::new(&base_url_sha, "local-tok").expect("cfg")).expect("client");
    client_sha
        .create_qa_request(&CreateQaRequestBody {
            request_id: "req-qa-2".to_string(),
            project_id: "proj-1".to_string(),
            af_run: "run-1".to_string(),
            commit_sha: Some("deadbeef".to_string()),
            suite_id: "smoke".to_string(),
            required_platforms: vec![QaPlatform::Android],
        })
        .await
        .expect("create qa with explicit commit_sha");
    assert_eq!(hits_sha.load(Ordering::SeqCst), 1);
    let raw_req_sha = req_rx_sha.await.expect("captured request with sha");
    assert!(raw_req_sha.contains("\"commitSha\":\"deadbeef\""));
}

#[test]
fn af_ops_boot_hold_409_error_helper_matches_wire_code() {
    let err = DeskError::HttpStatus {
        status: 409,
        message: r#"{"error":{"code":"host_boot_hold","message":"resume first"}}"#.to_string(),
    };
    assert!(err.is_host_boot_hold());
    let other = DeskError::HttpStatus {
        status: 409,
        message: r#"{"error":{"code":"conflict"}}"#.to_string(),
    };
    assert!(!other.is_host_boot_hold());
}

#[tokio::test]
async fn qa_discard_and_bounded_room_routes_roundtrip() {
    let discard_body = r#"{
        "request": {
            "requestId": "req-qa-discard",
            "projectId": "proj-1",
            "afRun": "run-1",
            "commitSha": "deadbeef",
            "suiteId": "smoke",
            "requiredPlatforms": ["android"],
            "payloadSha256": "sha-p",
            "state": "closed",
            "discardedAt": "2026-11-29T01:00:00Z",
            "attempts": []
        }
    }"#;
    let (base_url, _, req_rx) = spawn_one_shot_http("HTTP/1.1 200 OK", "", discard_body).await;
    let client = DeskClient::new(DeskConfig::new(&base_url, "local-tok").unwrap()).unwrap();
    let discarded = client
        .discard_qa_request("req-qa-discard")
        .await
        .expect("discard");
    assert_eq!(discarded.state, QaRequestState::Closed);
    assert_eq!(
        discarded.discarded_at.as_deref(),
        Some("2026-11-29T01:00:00Z")
    );
    let raw = req_rx.await.unwrap();
    assert!(raw.starts_with("POST /api/qa/requests/req-qa-discard/discard "));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let responses = [
            (
                "GET /api/rooms ",
                r#"{"rooms":[{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"IDLE","turnSeq":0,"hopCount":0,"maxHops":6,"members":["b1","b2"]}]}"#,
            ),
            (
                "POST /api/rooms ",
                r#"{"room":{"roomId":"room-2","name":"스탠드업","mode":"standup","state":"ACTIVE","turnSeq":1,"members":["b1","b2"]}}"#,
            ),
            (
                "GET /api/rooms/room-1 ",
                r#"{"roomSendScope":"sender-1","room":{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"ACTIVE","turnSeq":1,"hopCount":1,"maxHops":6,"members":["b1","b2"]},"messages":[{"messageId":"m1","roomId":"room-1","senderBotId":"b1","senderRole":"assistant","content":"시작","hop":1}]}"#,
            ),
            (
                "POST /api/rooms/room-1/messages ",
                r#"{"room":{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"ACTIVE","turnSeq":2,"hopCount":1,"maxHops":6,"members":["b1","b2"]},"messages":[]}"#,
            ),
            (
                "POST /api/rooms/room-1/advance ",
                r#"{"room":{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"HALTED_LOOP","turnSeq":3,"hopCount":2,"maxHops":6,"members":["b1","b2"]},"messages":[]}"#,
            ),
            (
                "POST /api/rooms/room-1/halt ",
                r#"{"room":{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"HALTED_LOOP","turnSeq":3,"hopCount":2,"maxHops":6,"members":["b1","b2"]},"messages":[]}"#,
            ),
            (
                "POST /api/rooms/room-1/stop ",
                r#"{"room":{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"HALTED","turnSeq":3,"hopCount":2,"maxHops":6,"members":["b1","b2"]},"messages":[]}"#,
            ),
            (
                "PATCH /api/rooms/room-1 ",
                r#"{"room":{"roomId":"room-1","name":"주간 리뷰","mode":"pipeline","state":"IDLE","turnSeq":3,"hopCount":2,"maxHops":6,"members":["b1","b2","b3"]},"messages":[]}"#,
            ),
            ("POST /api/rooms/room-1/archive ", r#"{"ok":true}"#),
        ];
        for (expected_prefix, resp_body) in responses {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            if expected_prefix.ends_with("/messages ") {
                let body: serde_json::Value =
                    serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
                assert_eq!(body["clientMessageId"], "intent-1");
                assert_eq!(body["roomSendScope"], "sender-1");
                assert_eq!(body["turnSeq"], 1);
            }
            assert!(
                req.starts_with(expected_prefix),
                "expected `{expected_prefix}`, got `{}`",
                req.lines().next().unwrap_or("")
            );
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            sock.write_all(http.as_bytes()).await.unwrap();
        }
    });

    let room_client =
        DeskClient::new(DeskConfig::new(format!("http://{addr}"), "local-tok").unwrap()).unwrap();
    let rooms = room_client.list_rooms(None).await.expect("list_rooms");
    assert_eq!(rooms.len(), 1);
    let created = room_client
        .create_room(&CreateRoomRequest {
            room_id: None,
            name: "스탠드업".to_string(),
            mode: "standup".to_string(),
            coordinator_bot_id: None,
            member_bot_ids: vec!["b1".to_string(), "b2".to_string()],
            max_hops: None,
            starter_prompt: None,
        })
        .await
        .expect("create_room");
    assert_eq!(created.room_id, "room-2");
    let detail = room_client.get_room("room-1").await.expect("get_room");
    assert_eq!(detail.messages.len(), 1);
    let sent = room_client
        .send_room_message(
            "room-1",
            &SendRoomMessageRequest {
                content: "진행".to_string(),
                sender_bot_id: None,
                turn_seq: Some(1),
                ..Default::default()
            },
            "intent-1",
            detail.room.room_send_scope.as_deref().unwrap(),
        )
        .await
        .expect("send_room_message");
    assert_eq!(sent.room.turn_seq, 2);
    let adv = room_client
        .advance_room(
            "room-1",
            &AdvanceRoomRequest {
                turn_seq: Some(2),
                handoff_to_bot_id: Some("b2".to_string()),
                content: None,
            },
        )
        .await
        .expect("advance_room");
    assert!(adv.room.is_halted_loop());
    let halted = room_client
        .halt_room("room-1", Some("manual"))
        .await
        .expect("halt_room");
    assert!(halted.room.is_halted_loop());
    let stopped = room_client
        .stop_room("room-1", Some("user stop"))
        .await
        .expect("stop_room");
    assert_eq!(stopped.room.state, "HALTED");
    let updated = room_client
        .update_room(
            "room-1",
            &UpdateRoomRequest {
                member_bot_ids: Some(vec!["b1".to_string(), "b2".to_string(), "b3".to_string()]),
                ..Default::default()
            },
        )
        .await
        .expect("update_room");
    assert_eq!(updated.room.member_bot_ids(), vec!["b1", "b2", "b3"]);
    room_client
        .archive_room("room-1")
        .await
        .expect("archive_room");
    server.await.unwrap();
}
