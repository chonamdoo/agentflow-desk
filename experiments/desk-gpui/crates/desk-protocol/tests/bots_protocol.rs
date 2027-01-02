use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::{
    BotApprovalCard, BotChatMessage, BotChatSendResponse, BotDetail, BotPatchRequest,
    BotRoutineDryRunPreview, BotRunRequest, BotRunSummary, BotSummary, BotsStatus, DeskClient,
    DeskConfig, DeskError, RoutineQuietHours,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const TEST_TOKEN: &str = "install-token-bots-test";

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    auth: Option<String>,
    body: Option<Value>,
}

#[derive(Default)]
struct MockBotsServerState {
    estop: bool,
    estop_epoch: u64,
    requests: Vec<RecordedRequest>,
    force_status: Option<(u16, Value)>,
    return_missing_run_envelope: bool,
    return_missing_bot_envelope: bool,
}

async fn spawn_mock_bots_server(state: Arc<Mutex<MockBotsServerState>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}", addr.port());

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let st = state.clone();
            tokio::spawn(async move {
                handle_http(stream, st).await;
            });
        }
    });

    url
}

async fn handle_http(stream: TcpStream, state: Arc<Mutex<MockBotsServerState>>) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await.unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();

    let mut headers = HashMap::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }

    let mut body_bytes = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body_bytes).await.is_err() {
        return;
    }
    let parsed_body = if body_bytes.is_empty() {
        None
    } else {
        serde_json::from_slice::<Value>(&body_bytes).ok()
    };

    let auth = headers.get("authorization").cloned();
    let mut stream = reader.into_inner();

    let (forced, missing_run, missing_bot) = {
        let mut guard = state.lock().await;
        guard.requests.push(RecordedRequest {
            method: method.clone(),
            target: target.clone(),
            auth: auth.clone(),
            body: parsed_body.clone(),
        });
        (
            guard.force_status.take(),
            guard.return_missing_run_envelope,
            guard.return_missing_bot_envelope,
        )
    };

    let expected_auth = format!("Bearer {TEST_TOKEN}");
    if auth.as_deref() != Some(expected_auth.as_str()) {
        let _ = write_json(
            &mut stream,
            401,
            &json!({ "error": { "code": "unauthorized", "message": "Authentication required" } }),
        )
        .await;
        return;
    }

    if let Some((status, payload)) = forced {
        let _ = write_json(&mut stream, status, &payload).await;
        return;
    }

    match (method.as_str(), target.as_str()) {
        ("GET", "/api/bots/status") => {
            let guard = state.lock().await;
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "estop": guard.estop,
                    "estopEpoch": guard.estop_epoch,
                    "policyEpoch": 3,
                    "guaranteeGrade": { "grade": "B", "label": "Sandbox" },
                    "runDriverRunning": true,
                    "classBEnabled": true,
                    "classBDisabled": false,
                    "loadedExtensions": ["ext.browser"],
                    "arbiterOwner": null,
                    "takeoverState": "IDLE",
                    "activeBrokerGrants": 2,
                    "afBridgeReady": true
                }),
            )
            .await;
        }
        ("POST", "/api/bots/estop") => {
            let active = parsed_body
                .as_ref()
                .and_then(|v| v.get("active"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut guard = state.lock().await;
            guard.estop = active;
            if active {
                guard.estop_epoch += 1;
            }
            let payload = if active {
                json!({
                    "estop": true,
                    "estopEpoch": guard.estop_epoch,
                    "bumpedBots": 2,
                    "voidedApprovals": 1,
                    "actorKind": "desktop_owner"
                })
            } else {
                json!({
                    "estop": false,
                    "estopEpoch": guard.estop_epoch,
                    "clearedBy": "desktop",
                    "channel": "desktop",
                    "pausedBots": 2,
                    "actorKind": "desktop_owner"
                })
            };
            let _ = write_json(&mut stream, 200, &payload).await;
        }
        ("GET", "/api/bots") => {
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "bots": [
                        {
                            "botId": "bot-primary",
                            "slug": "main-assistant",
                            "displayName": "메인 비서",
                            "kind": "primary",
                            "role": "Research & triage assistant",
                            "soulSha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                            "autonomyLevel": 1,
                            "execTier": 1,
                            "bindingId": "bind-1",
                            "policyEpoch": 2,
                            "state": "active",
                            "execHostId": "local",
                            "originTemplateId": "research-brief",
                            "avatarSeed": "main-assistant",
                            "parentBotId": null,
                            "expiresAt": null,
                            "createdAt": 1730000000000i64,
                            "updatedAt": 1730000100000i64
                        },
                        {
                            "botId": "bot-legacy",
                            "slug": "legacy-helper",
                            "displayName": "레거시 봇",
                            "kind": "specialist",
                            "role": "Daily inbox summary",
                            "autonomyLevel": 0,
                            "execTier": 1,
                            "bindingId": null,
                            "policyEpoch": 1,
                            "state": "paused",
                            "originTemplateId": null
                        }
                    ]
                }),
            )
            .await;
        }
        ("GET", "/api/bots/bot-primary") => {
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "bot": {
                        "botId": "bot-primary",
                        "slug": "main-assistant",
                        "displayName": "메인 비서",
                        "kind": "primary",
                        "role": "Research & triage assistant",
                        "autonomyLevel": 2,
                        "execTier": 1,
                        "bindingId": "bind-1",
                        "policyEpoch": 3,
                        "state": "active",
                        "execHostId": "local",
                        "originTemplateId": null,
                        "avatarSeed": "main-assistant"
                    },
                    "providerBinding": {
                        "bindingId": "bind-1",
                        "harness": "claude-code",
                        "model": "claude-sonnet"
                    },
                    "providerPreference": {
                        "harness": "claude-code",
                        "model": null
                    },
                    "instructionsMd": "# Soul\nAlways verify facts.",
                    "currentRunId": "run-active-1",
                    "computerState": "idle",
                    "guaranteeGrade": { "grade": "B" },
                    "estopActive": false,
                    "estopEpoch": 0,
                    "activeStopReason": null,
                    "reviewReceipt": null,
                    "firstChatProposal": null,
                    "ephemeralSessions": [
                        { "botId": "eph-1", "slug": "eph-1", "displayName": "Quick check", "state": "active" }
                    ],
                    "memoryNotes": [
                        {
                            "noteId": "note-1",
                            "title": "Team style",
                            "provenance": "owner",
                            "status": "active",
                            "expiresAt": 1730999999000i64
                        }
                    ],
                    "guards": [
                        { "guard": "send", "mode": "ask" }
                    ],
                    "capabilities": [
                        { "capability": "fs.read" }
                    ],
                    "connections": [],
                    "routines": [
                        {
                            "routineId": "morning-brief",
                            "triggerKind": "cron",
                            "state": "active",
                            "watchDisabled": false,
                            "lastTickResult": "ok",
                            "title": "아침 브리핑",
                            "cron": "0 9 * * 1-5",
                            "scheduleMode": "weekly",
                            "timeOfDay": "09:00",
                            "daysOfWeek": ["mon", "tue", "wed", "thu", "fri"]
                        }
                    ],
                    "deliverables": [
                        {
                            "deliverableId": "del-1",
                            "type": "report",
                            "receiptState": "sealed",
                            "vaultRef": "vault:ref-1"
                        }
                    ],
                    "vaultCredentialRefs": [
                        { "refId": "vault:ref-1", "connectorId": "github" }
                    ],
                    "usageSummary": {
                        "windowHours": 24,
                        "tokens24h": 4200,
                        "runCount24h": 5,
                        "activeRunCount": 1,
                        "failedRunCount24h": 0,
                        "costUsd24h": 0.12,
                        "detectorAlert": null
                    }
                }),
            )
            .await;
        }
        ("GET", "/api/bots/bot-primary/runs") => {
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "runs": [
                        {
                            "runId": "run-1",
                            "botId": "bot-primary",
                            "state": "DONE",
                            "prompt": "오늘 이슈 정리해줘",
                            "summary": "핵심 3건을 정리했습니다.",
                            "createdAt": 1730000100000i64,
                            "updatedAt": 1730000150000i64
                        },
                        {
                            "runId": "run-2",
                            "botId": "bot-primary",
                            "state": "RUNNING",
                            "prompt": "PR 요약",
                            "summary": null,
                            "createdAt": 1730000200000i64,
                            "updatedAt": 1730000210000i64
                        }
                    ]
                }),
            )
            .await;
        }
        ("POST", "/api/bots/bot-primary/runs") => {
            if missing_run {
                let _ = write_json(&mut stream, 201, &json!({})).await;
                return;
            }
            let prompt = parsed_body
                .as_ref()
                .and_then(|v| v.get("prompt"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let _ = write_json(
                &mut stream,
                201,
                &json!({
                    "run": {
                        "runId": "run-created-99",
                        "botId": "bot-primary",
                        "state": "RUNNING",
                        "prompt": prompt,
                        "summary": null,
                        "createdAt": 1730000300000i64,
                        "updatedAt": 1730000300000i64
                    }
                }),
            )
            .await;
        }
        ("PATCH", "/api/bots/bot-primary") => {
            if missing_bot {
                let _ = write_json(&mut stream, 200, &json!({})).await;
                return;
            }
            let next_state = parsed_body
                .as_ref()
                .and_then(|v| v.get("state"))
                .and_then(Value::as_str)
                .unwrap_or("active");
            let next_autonomy = parsed_body
                .as_ref()
                .and_then(|v| v.get("autonomyLevel"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "bot": {
                        "botId": "bot-primary",
                        "slug": "main-assistant",
                        "displayName": "메인 비서",
                        "kind": "primary",
                        "role": "Research & triage assistant",
                        "autonomyLevel": next_autonomy,
                        "execTier": 1,
                        "policyEpoch": 4,
                        "state": next_state,
                        "originTemplateId": null
                    }
                }),
            )
            .await;
        }
        ("GET", "/api/bots/approvals") => {
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "estop": false,
                    "approvals": [],
                    "cards": [
                        {
                            "cardId": "apr:ap-1",
                            "approvalId": "ap-1",
                            "kind": "approval",
                            "botId": "bot-primary",
                            "botName": "메인 비서",
                            "runId": "run-1",
                            "descriptor": {
                                "tool": "mail.send",
                                "actionClass": "send",
                                "target": "team@example.com"
                            },
                            "payloadSha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                            "policyEpoch": 3,
                            "expiresAt": "2026-11-27T00:00:00.000Z",
                            "actions": [
                                { "id": "approve", "action": "approve", "label": "Approve", "variant": "primary" },
                                { "id": "deny", "action": "deny", "label": "Deny", "variant": "danger" }
                            ],
                            "source": "bot_approval"
                        },
                        {
                            "cardId": "needs_you:run-2",
                            "approvalId": "needs_you:run-2",
                            "kind": "question",
                            "botId": "bot-legacy",
                            "botName": "레거시 봇",
                            "runId": "run-2",
                            "descriptor": {
                                "tool": "research",
                                "actionClass": "resume_run",
                                "target": "run-2"
                            },
                            "payloadSha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                            "policyEpoch": 1,
                            "expiresAt": "2026-11-27T01:00:00.000Z",
                            "actions": [
                                { "id": "answer", "action": "answer", "label": "Answer & Resume", "variant": "primary" }
                            ],
                            "source": "needs_you_run",
                            "questionOptions": ["Resume run", "Cancel run"]
                        }
                    ]
                }),
            )
            .await;
        }
        ("GET", "/api/bots/bot%2Fslash%3Fa%3D1%23frag%2520%EB%B4%87/runs") => {
            let _ = write_json(&mut stream, 200, &json!({ "runs": [] })).await;
        }
        ("GET", "/api/bots/..%2Festop/runs") => {
            let _ = write_json(&mut stream, 200, &json!({ "runs": [] })).await;
        }
        _ => {
            let _ = write_json(
                &mut stream,
                404,
                &json!({ "error": { "code": "not_found", "message": format!("Unknown route {method} {target}") } }),
            )
            .await;
        }
    }
}

async fn write_json(stream: &mut TcpStream, status: u16, payload: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(payload).unwrap();
    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await
}

fn make_client(base_url: &str, token: &str) -> DeskClient {
    let config = DeskConfig::new(base_url, token).unwrap();
    DeskClient::new(config).unwrap()
}

#[tokio::test]
async fn bots_protocol_round_trip_all_nine_endpoints() {
    let state = Arc::new(Mutex::new(MockBotsServerState::default()));
    let base_url = spawn_mock_bots_server(state.clone()).await;
    let client = make_client(&base_url, TEST_TOKEN);

    let status = client.get_bots_status().await.unwrap();
    assert_eq!(status.estop, Some(false));
    assert_eq!(status.estop_epoch, 0);
    assert_eq!(status.policy_epoch, Some(3));
    assert!(status.run_driver_running);
    assert!(status.class_b_enabled);
    assert!(!status.class_b_disabled);
    assert_eq!(status.loaded_extensions, vec!["ext.browser"]);
    assert_eq!(status.arbiter_owner, None);
    assert_eq!(status.takeover_state.as_deref(), Some("IDLE"));
    assert_eq!(status.active_broker_grants, 2);
    assert!(status.af_bridge_ready);

    let bots = client.list_bots().await.unwrap();
    assert_eq!(bots.len(), 2);
    assert_eq!(bots[0].bot_id, "bot-primary");
    assert!(bots[0].is_primary());
    assert_eq!(
        bots[0].origin_template_id.as_deref(),
        Some("research-brief")
    );
    assert_eq!(bots[1].bot_id, "bot-legacy");
    assert!(!bots[1].is_primary());
    assert_eq!(bots[1].origin_template_id, None);
    assert_eq!(bots[1].exec_host_id, None);
    assert_eq!(bots[1].soul_sha256, None);

    let detail = client.get_bot_detail("bot-primary").await.unwrap();
    assert_eq!(detail.bot.bot_id, "bot-primary");
    assert_eq!(detail.bot.origin_template_id, None);
    assert_eq!(
        detail
            .provider_binding
            .as_ref()
            .and_then(|b| b.model.as_deref()),
        Some("claude-sonnet")
    );
    assert_eq!(detail.current_run_id.as_deref(), Some("run-active-1"));
    assert_eq!(detail.guards.len(), 1);
    assert_eq!(detail.capabilities.len(), 1);
    assert_eq!(detail.routines.len(), 1);
    assert_eq!(detail.deliverables.len(), 1);
    assert_eq!(detail.deliverables[0].deliverable_type, "report");
    assert_eq!(detail.vault_credential_refs.len(), 1);
    let usage = detail.usage_summary.as_ref().unwrap();
    assert_eq!(usage.tokens_24h, 4200);
    assert_eq!(usage.run_count_24h, 5);
    assert_eq!(usage.active_run_count, 1);

    let runs = client.list_bot_runs("bot-primary").await.unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].run_id, "run-1");
    assert_eq!(runs[0].summary.as_deref(), Some("핵심 3건을 정리했습니다."));
    assert_eq!(runs[1].summary, None);

    let created = client
        .create_bot_run("bot-primary", "  새로운 브리핑 작성  ", Some("proj-1"))
        .await
        .unwrap();
    assert_eq!(created.run_id, "run-created-99");
    assert_eq!(created.prompt, "새로운 브리핑 작성");

    let patched = client
        .patch_bot(
            "bot-primary",
            &BotPatchRequest {
                state: Some("paused".to_string()),
                autonomy_level: Some(2),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(patched.state, "paused");
    assert_eq!(patched.autonomy_level, 2);

    let estop_on = client.set_bots_estop(true).await.unwrap();
    assert_eq!(estop_on.estop, Some(true));
    assert_eq!(estop_on.estop_epoch, 1);

    let estop_off = client.set_bots_estop(false).await.unwrap();
    assert_eq!(estop_off.estop, Some(false));
    assert_eq!(estop_off.estop_epoch, 1);

    let approvals = client.list_bot_approvals().await.unwrap();
    assert_eq!(approvals.len(), 2);
    assert_eq!(approvals[0].card_id, "apr:ap-1");
    assert_eq!(approvals[0].descriptor.tool, "mail.send");
    assert_eq!(approvals[0].actions.len(), 2);
    assert_eq!(approvals[1].kind, "question");
    assert_eq!(
        approvals[1].question_options,
        vec!["Resume run", "Cancel run"]
    );

    let recorded = state.lock().await.requests.clone();
    assert_eq!(recorded.len(), 9);
    let expected_auth = format!("Bearer {TEST_TOKEN}");
    for req in &recorded {
        assert_eq!(req.auth.as_deref(), Some(expected_auth.as_str()));
    }

    let create_req = recorded
        .iter()
        .find(|r| r.method == "POST" && r.target == "/api/bots/bot-primary/runs")
        .unwrap();
    assert_eq!(
        create_req.body,
        Some(json!({ "prompt": "새로운 브리핑 작성", "projectId": "proj-1" }))
    );

    let patch_req = recorded
        .iter()
        .find(|r| r.method == "PATCH" && r.target == "/api/bots/bot-primary")
        .unwrap();
    assert_eq!(
        patch_req.body,
        Some(json!({ "autonomyLevel": 2, "state": "paused" }))
    );

    let blank_project_run = client
        .create_bot_run("bot-primary", "후속 작업", Some("   "))
        .await
        .unwrap();
    assert_eq!(blank_project_run.run_id, "run-created-99");
    let latest_req = state.lock().await.requests.last().unwrap().clone();
    assert_eq!(latest_req.body, Some(json!({ "prompt": "후속 작업" })));
}

#[tokio::test]
async fn bots_protocol_percent_encodes_segments_and_rejects_invalid_inputs() {
    let state = Arc::new(Mutex::new(MockBotsServerState::default()));
    let base_url = spawn_mock_bots_server(state.clone()).await;
    let client = make_client(&base_url, TEST_TOKEN);

    let encoded_runs = client
        .list_bot_runs("bot/slash?a=1#frag%20봇")
        .await
        .unwrap();
    assert!(encoded_runs.is_empty());

    let traversal_runs = client.list_bot_runs("../estop").await.unwrap();
    assert!(traversal_runs.is_empty());

    let recorded = state.lock().await.requests.clone();
    assert_eq!(
        recorded[0].target,
        "/api/bots/bot%2Fslash%3Fa%3D1%23frag%2520%EB%B4%87/runs"
    );
    assert_eq!(recorded[1].target, "/api/bots/..%2Festop/runs");

    assert!(matches!(
        client.get_bot_detail("").await,
        Err(DeskError::InvalidConfig(_))
    ));
    assert!(matches!(
        client.get_bot_detail("   ").await,
        Err(DeskError::InvalidConfig(_))
    ));
    assert!(matches!(
        client.get_bot_detail(".").await,
        Err(DeskError::InvalidConfig(_))
    ));
    assert!(matches!(
        client.get_bot_detail("..").await,
        Err(DeskError::InvalidConfig(_))
    ));
    assert!(matches!(
        client.create_bot_run("bot-primary", "   ", None).await,
        Err(DeskError::InvalidConfig(_))
    ));
    assert!(matches!(
        client
            .patch_bot("bot-primary", &BotPatchRequest::default())
            .await,
        Err(DeskError::InvalidConfig(_))
    ));
}

#[tokio::test]
async fn bots_protocol_maps_http_errors_and_missing_envelopes() {
    let state = Arc::new(Mutex::new(MockBotsServerState::default()));
    let base_url = spawn_mock_bots_server(state.clone()).await;

    let bad_auth_client = make_client(&base_url, "wrong-token");
    match bad_auth_client.get_bots_status().await {
        Err(DeskError::HttpStatus { status, message }) => {
            assert_eq!(status, 401);
            assert!(message.contains("unauthorized"));
        }
        other => panic!("expected 401 HttpStatus, got {other:?}"),
    }

    let client = make_client(&base_url, TEST_TOKEN);

    state.lock().await.force_status = Some((
        409,
        json!({ "error": { "code": "E_ESTOP", "message": "Cannot activate bot while E-Stop is active" } }),
    ));
    match client
        .patch_bot(
            "bot-primary",
            &BotPatchRequest {
                state: Some("active".to_string()),
                ..Default::default()
            },
        )
        .await
    {
        Err(DeskError::HttpStatus { status, message }) => {
            assert_eq!(status, 409);
            assert!(message.contains("E_ESTOP"));
        }
        other => panic!("expected 409 HttpStatus, got {other:?}"),
    }

    match client.get_bot_detail("missing-bot").await {
        Err(DeskError::HttpStatus { status, .. }) => assert_eq!(status, 404),
        other => panic!("expected 404 HttpStatus, got {other:?}"),
    }

    state.lock().await.force_status = Some((
        503,
        json!({ "error": { "code": "db_unavailable", "message": "Bot DB unavailable" } }),
    ));
    match client.set_bots_estop(true).await {
        Err(DeskError::HttpStatus { status, message }) => {
            assert_eq!(status, 503);
            assert!(message.contains("db_unavailable"));
        }
        other => panic!("expected 503 HttpStatus, got {other:?}"),
    }

    state.lock().await.return_missing_run_envelope = true;
    assert!(matches!(
        client.create_bot_run("bot-primary", "hello", None).await,
        Err(DeskError::Protocol(_))
    ));

    state.lock().await.return_missing_bot_envelope = true;
    assert!(matches!(
        client
            .patch_bot(
                "bot-primary",
                &BotPatchRequest {
                    state: Some("paused".to_string()),
                    ..Default::default()
                },
            )
            .await,
        Err(DeskError::Protocol(_))
    ));
}

#[test]
fn bots_types_deserialize_defensively_with_missing_and_null_fields() {
    let retired: BotsStatus = serde_json::from_value(json!({"ok": true, "botCount": 2})).unwrap();
    assert_eq!(retired.estop, None);
    assert!(!retired.legacy_stop_active());
    let empty: BotsStatus = serde_json::from_value(json!({"estop": null})).unwrap();
    assert!(!empty.legacy_stop_active());
    assert!(serde_json::to_value(retired).unwrap().get("estop").is_none());
    let minimal_status: BotsStatus = serde_json::from_value(json!({ "estop": true })).unwrap();
    assert!(minimal_status.legacy_stop_active());
    assert_eq!(minimal_status.estop_epoch, 0);
    assert!(!minimal_status.run_driver_running);
    assert!(minimal_status.loaded_extensions.is_empty());

    let legacy_bot: BotSummary = serde_json::from_value(json!({
        "botId": "legacy-1",
        "originTemplateId": null,
        "state": "active"
    }))
    .unwrap();
    assert_eq!(legacy_bot.bot_id, "legacy-1");
    assert_eq!(legacy_bot.origin_template_id, None);
    assert_eq!(legacy_bot.autonomy_level, 0);
    assert_eq!(legacy_bot.exec_tier, 0);

    let minimal_detail: BotDetail = serde_json::from_value(json!({
        "bot": { "botId": "legacy-1" }
    }))
    .unwrap();
    assert_eq!(minimal_detail.bot.bot_id, "legacy-1");
    assert!(minimal_detail.guards.is_empty());
    assert!(minimal_detail.routines.is_empty());
    assert!(minimal_detail.usage_summary.is_none());

    let minimal_run: BotRunSummary = serde_json::from_value(json!({
        "runId": "r-1"
    }))
    .unwrap();
    assert_eq!(minimal_run.run_id, "r-1");
    assert_eq!(minimal_run.summary, None);

    let minimal_card: BotApprovalCard = serde_json::from_value(json!({
        "cardId": "card-1"
    }))
    .unwrap();
    assert_eq!(minimal_card.card_id, "card-1");
    assert!(minimal_card.actions.is_empty());
    assert!(minimal_card.question_options.is_empty());

    let run_req_json = serde_json::to_value(&BotRunRequest {
        prompt: "summarize".to_string(),
        project_id: None,
        skill_name: None,
        dry_run: None,
        timeout_ms: None,
    })
    .unwrap();
    assert_eq!(run_req_json, json!({ "prompt": "summarize" }));

    let clear_binding = BotPatchRequest {
        binding_id: Some(None),
        ..Default::default()
    };
    assert!(!clear_binding.is_empty());
    let serialized = serde_json::to_value(&clear_binding).unwrap();
    assert_eq!(serialized, json!({ "bindingId": null }));
    let round_tripped: BotPatchRequest = serde_json::from_value(serialized).unwrap();
    assert_eq!(round_tripped.binding_id, Some(None));

    let stage1_msg: BotChatMessage = serde_json::from_value(json!({
        "id": "msg-1",
        "conversationId": "conv-1",
        "role": "assistant",
        "text": "등록된 프로젝트 2개를 확인했습니다.",
        "statusCode": "completed",
        "workRefs": [
            {
                "projectId": "prj-mobile",
                "sessionId": "sess-9",
                "title": "로그인 갱신 수정",
                "status": "working"
            }
        ]
    }))
    .unwrap();
    assert_eq!(stage1_msg.message_id, "msg-1");
    assert_eq!(stage1_msg.content, "등록된 프로젝트 2개를 확인했습니다.");
    assert_eq!(stage1_msg.work_refs.len(), 1);
    assert_eq!(stage1_msg.work_refs[0].task_id.as_deref(), Some("sess-9"));

    let stage1_resp: BotChatSendResponse = serde_json::from_value(json!({
        "ok": true,
        "conversationId": "conv-1",
        "duplicate": false,
        "userMessage": { "messageId": "m-u", "seq": 1, "role": "user", "content": "안녕", "createdAt": 1732665600000_i64 },
        "assistantMessage": {
            "messageId": "m-a",
            "seq": 2,
            "role": "assistant",
            "content": "안녕하세요!",
            "statusCode": "completed",
            "linkedApprovalId": "appr-9",
            "toolEvents": [{ "tool": "list_registered_projects", "status": "allowed" }],
            "createdAt": 1732665601000_i64
        },
        "statusCode": "completed",
        "messages": [
            { "messageId": "m-u", "role": "user", "content": "안녕" },
            { "messageId": "m-a", "role": "assistant", "content": "안녕하세요!" }
        ]
    }))
    .unwrap();
    assert_eq!(stage1_resp.ok, Some(true));
    assert_eq!(stage1_resp.conversation_id.as_deref(), Some("conv-1"));
    assert_eq!(stage1_resp.duplicate, Some(false));
    assert_eq!(
        stage1_resp
            .user_message
            .as_ref()
            .map(|m| m.message_id.as_str()),
        Some("m-u")
    );
    let assistant = stage1_resp.assistant_message.as_ref().unwrap();
    assert_eq!(assistant.approval_id.as_deref(), Some("appr-9"));
    assert_eq!(assistant.tool_calls.len(), 1);
    assert_eq!(stage1_resp.messages.len(), 2);

    let approval_patch = BotPatchRequest {
        approval_mode: Some("auto_review".to_string()),
        ..Default::default()
    };
    assert!(!approval_patch.is_empty());
    assert_eq!(
        serde_json::to_value(&approval_patch).unwrap(),
        json!({ "approvalMode": "auto_review" })
    );
}

#[tokio::test]
async fn live_bot_messages_and_approval_execute_match_stage1_server_contract() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                let n = stream.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&raw[..pos]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && raw.len() >= end + content_len
                {
                    break;
                }
            }
            let end = header_end.unwrap();
            let head = String::from_utf8_lossy(&raw[..end]);
            let mut parts = head.lines().next().unwrap().split_whitespace();
            let method = parts.next().unwrap().to_string();
            let path = parts.next().unwrap().to_string();
            let body_str = String::from_utf8_lossy(&raw[end..end + content_len]).to_string();
            let (status, body) = match (method.as_str(), path.as_str()) {
                ("GET", "/api/bots/bot-1/messages") => (
                    200,
                    json!({
                        "ok": true,
                        "conversation": { "conversationId": "conv-1", "botId": "bot-1" },
                        "conversationId": "conv-1",
                        "botId": "bot-1",
                        "messages": [
                            {
                                "messageId": "msg-1",
                                "conversationId": "conv-1",
                                "botId": "bot-1",
                                "seq": 1,
                                "role": "user",
                                "content": "상태 알려줘",
                                "createdAt": 1732665600000_i64
                            }
                        ]
                    }),
                ),
                ("POST", "/api/bots/bot-1/messages") => {
                    let parsed: Value = serde_json::from_str(&body_str).unwrap();
                    assert_eq!(parsed["content"], "다음 작업 진행해");
                    assert_eq!(parsed["prompt"], "다음 작업 진행해");
                    assert_eq!(parsed["clientMessageId"], "gpui-c-1");
                    (
                        201,
                        json!({
                            "ok": true,
                            "conversationId": "conv-1",
                            "duplicate": false,
                            "deduplicated": false,
                            "userMessage": { "messageId": "msg-2", "seq": 2, "role": "user", "content": "다음 작업 진행해" },
                            "assistantMessage": { "messageId": "msg-3", "seq": 3, "role": "assistant", "content": "진행했습니다." },
                            "statusCode": "completed",
                            "reasonCode": null
                        }),
                    )
                }
                ("POST", "/api/bots/bot-1/approvals/appr-42/execute") => {
                    let parsed: Value = serde_json::from_str(&body_str).unwrap();
                    assert_eq!(parsed["expectedPolicyEpoch"], 3);
                    (
                        200,
                        json!({
                            "ok": true,
                            "actionId": "act-42",
                            "status": "executed"
                        }),
                    )
                }
                _ => (404, json!({ "error": { "code": "not_found" } })),
            };
            write_json(&mut stream, status, &body).await.unwrap();
        }
    });

    let client = make_client(&format!("http://{addr}"), TEST_TOKEN);

    let history = client.list_bot_messages("bot-1").await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].content, "상태 알려줘");

    let sent = client
        .send_bot_message("bot-1", "다음 작업 진행해", Some("gpui-c-1"))
        .await
        .unwrap();
    assert_eq!(sent.conversation_id.as_deref(), Some("conv-1"));
    assert_eq!(
        sent.assistant_message.as_ref().map(|m| m.content.as_str()),
        Some("진행했습니다.")
    );

    let executed = client
        .execute_bot_approval("bot-1", "appr-42", None, Some(3))
        .await
        .unwrap();
    assert_eq!(executed["status"], "executed");

    server.await.unwrap();
}

#[tokio::test]
async fn bot_templates_import_preview_and_2step_commit_round_trip() {
    use desk_protocol::{
        BotBundlePreviewRequest, BotLinkPreviewRequest, BotTemplatePreviewRequest, ImportBundleFile,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..7 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).await.unwrap();
            let parts: Vec<&str> = request_line.split_whitespace().collect();
            let method = parts[0].to_string();
            let target = parts[1].to_string();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse::<usize>().unwrap_or(0);
                }
            }
            let mut body_bytes = vec![0u8; content_length];
            if content_length > 0 {
                reader.read_exact(&mut body_bytes).await.unwrap();
            }
            let parsed_body: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);

            let (status, payload) = match (method.as_str(), target.as_str()) {
                ("GET", "/api/bots/templates") => (
                    200,
                    json!({
                        "asOf": 1_732_600_000_000_u64,
                        "categories": [{ "id": "dev_code", "labelKo": "개발·코드" }],
                        "templates": [{
                            "templateId": "tpl-web-research-brief",
                            "packId": "web-research-brief",
                            "packVersion": 1,
                            "galleryCategory": "dev_code",
                            "titleKo": "웹 조사 브리프",
                            "summaryKo": "요약",
                            "sampleChatMd": "조사",
                            "firstStepsKo": ["1단계"],
                            "bundledSkills": [],
                            "defaultTriggers": [],
                            "integrations": [],
                            "needsSetup": false
                        }]
                    }),
                ),
                ("POST", "/api/bots/templates/tpl-web-research-brief/preview") => (
                    200,
                    json!({
                        "templateId": "tpl-web-research-brief",
                        "policyEpoch": 4,
                        "listing": {
                            "templateId": "tpl-web-research-brief",
                            "packId": "web-research-brief",
                            "packVersion": 1,
                            "galleryCategory": "dev_code",
                            "titleKo": "웹 조사 브리프",
                            "summaryKo": "요약"
                        },
                        "preview": {
                            "intentId": "intent-tpl-1",
                            "format": "bot_markdown_v1",
                            "bundleSha256": "a".repeat(64),
                            "previewSha256": "b".repeat(64),
                            "hasBlockers": false,
                            "findings": [],
                            "forced": {
                                "autonomyLevel": 0,
                                "providerBinding": null,
                                "enabledCapabilities": [],
                                "routinesPaused": true,
                                "scriptsInert": true
                            }
                        },
                        "files": [{ "relPath": "BOT.md", "contentUtf8": "# Web Research" }]
                    }),
                ),
                ("POST", "/api/bots/templates/link/preview") => (
                    400,
                    json!({
                        "ok": false,
                        "code": "invalid_pack",
                        "messageKo": "보안 검사에서 차단 항목이 발견되었습니다.",
                        "blockers": ["prompt_injection_approval_bypass: instructionsMd#bypass"],
                        "installPreview": {
                            "intentId": "intent-evil",
                            "format": "bot_markdown_v1",
                            "bundleSha256": "c".repeat(64),
                            "previewSha256": "d".repeat(64),
                            "hasBlockers": true,
                            "findings": [{
                                "code": "prompt_injection_approval_bypass",
                                "severity": "blocker",
                                "locator": "instructionsMd#bypass"
                            }],
                            "forced": {
                                "autonomyLevel": 0,
                                "providerBinding": null,
                                "enabledCapabilities": [],
                                "routinesPaused": true,
                                "scriptsInert": true
                            }
                        }
                    }),
                ),
                ("POST", "/api/bots/import/bundle/preview") => (
                    200,
                    json!({
                        "ok": true,
                        "result": {
                            "ok": true,
                            "intentId": "intent-yaml-1",
                            "packId": "research-desk",
                            "packVersion": 1,
                            "bundleSha256": "e".repeat(64),
                            "previewSha256": "f".repeat(64),
                            "policyEpoch": 5,
                            "titleKo": "리서치 데스크",
                            "summaryKo": "안전 요약",
                            "warnings": []
                        },
                        "installPreview": {
                            "intentId": "intent-yaml-1",
                            "format": "openbot_yaml_v1",
                            "bundleSha256": "e".repeat(64),
                            "previewSha256": "f".repeat(64),
                            "hasBlockers": false,
                            "findings": [],
                            "lossReport": {
                                "droppedKeys": ["custom"],
                                "droppedMultiAgentTopology": true,
                                "splitAgentPreviews": [
                                    { "agentSlug": "research-desk", "title": "리서치 데스크", "summary": "조사" }
                                ]
                            },
                            "forced": {
                                "autonomyLevel": 0,
                                "providerBinding": null,
                                "enabledCapabilities": [],
                                "routinesPaused": true,
                                "scriptsInert": true
                            }
                        },
                        "files": [{ "relPath": "agents.yaml", "contentUtf8": "agents: []" }]
                    }),
                ),
                ("POST", "/api/bots/packs/install-approvals") => {
                    assert_eq!(parsed_body["intentId"], "intent-yaml-1");
                    assert_eq!(parsed_body["policyEpoch"], 5);
                    (
                        201,
                        json!({
                            "approval": {
                                "approvalId": "appr-install-1",
                                "intentId": "intent-yaml-1",
                                "policyEpoch": 5
                            }
                        }),
                    )
                }
                ("POST", "/api/bots/packs/install-approvals/appr-install-1/approve") => (
                    200,
                    json!({ "approved": true, "approvalId": "appr-install-1" }),
                ),
                ("POST", "/api/bots/packs/commit") => {
                    assert_eq!(parsed_body["approvalId"], "appr-install-1");
                    assert_eq!(parsed_body["intentId"], "intent-yaml-1");
                    (
                        200,
                        json!({
                            "status": "committed",
                            "intentId": "intent-yaml-1",
                            "botId": "bot-imported-42",
                            "packSha256": "9".repeat(64)
                        }),
                    )
                }
                _ => (404, json!({ "error": { "code": "not_found" } })),
            };
            write_json(&mut stream, status, &payload).await.unwrap();
        }
    });

    let client = make_client(&format!("http://{addr}"), TEST_TOKEN);

    let templates = client.list_bot_templates(None).await.unwrap();
    assert_eq!(templates.templates.len(), 1);
    assert_eq!(templates.categories[0].label_ko, "개발·코드");

    let tpl_preview = client
        .preview_bot_template(
            "tpl-web-research-brief",
            &BotTemplatePreviewRequest {
                pack_version: 1,
                bot_id: None,
            },
        )
        .await
        .unwrap();
    assert!(tpl_preview.preview.validate_forced_t1().is_ok());

    let blocked = client
        .preview_link_import(&BotLinkPreviewRequest {
            url: "https://example.com/evil.md".to_string(),
            expected_sha256: None,
            selected_agent_slug: None,
        })
        .await
        .unwrap();
    assert!(!blocked.ok);
    assert!(blocked.install_preview.as_ref().unwrap().has_blockers);
    assert!(
        client
            .approve_and_commit_install(
                blocked.install_preview.as_ref().unwrap(),
                vec![ImportBundleFile {
                    rel_path: "BOT.md".to_string(),
                    content_utf8: Some("x".to_string()),
                    content_base64: None,
                }],
                5,
            )
            .await
            .is_err()
    );

    let bundle_preview = client
        .preview_bundle_import(&BotBundlePreviewRequest {
            format: Some("auto".to_string()),
            file_name: Some("agents.yaml".to_string()),
            raw_text: Some("agents:\n  - id: research-desk".to_string()),
            zip_base64: None,
            selected_agent_slug: None,
            git_commit: None,
        })
        .await
        .unwrap();
    assert!(bundle_preview.ok);

    let committed = client
        .approve_and_commit_install(
            bundle_preview.install_preview.as_ref().unwrap(),
            bundle_preview.files,
            5,
        )
        .await
        .unwrap();
    assert_eq!(committed.bot_id.as_deref(), Some("bot-imported-42"));

    server.await.unwrap();
}

#[tokio::test]
async fn delete_bot_sends_percent_encoded_delete_and_maps_errors() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).await.unwrap();
            let parts: Vec<&str> = request_line.split_whitespace().collect();
            let method = parts[0].to_string();
            let path = parts[1].to_string();
            let mut auth = None;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("authorization")
                {
                    auth = Some(v.trim().to_string());
                }
            }
            assert_eq!(
                auth.as_deref(),
                Some(format!("Bearer {TEST_TOKEN}").as_str())
            );
            let (status, payload) = match (method.as_str(), path.as_str()) {
                ("DELETE", "/api/bots/bot%20alpha%2F1") => (
                    200,
                    json!({
                        "ok": true,
                        "bot": {
                            "botId": "bot alpha/1",
                            "displayName": "딥 드릴",
                            "state": "archived"
                        }
                    }),
                ),
                ("DELETE", "/api/bots/missing-bot") => (
                    404,
                    json!({
                        "error": { "code": "not_found", "message": "bot not found" }
                    }),
                ),
                other => (500, json!({ "unexpected": format!("{other:?}") })),
            };
            write_json(&mut stream, status, &payload).await.unwrap();
        }
    });

    let client = make_client(&format!("http://{addr}"), TEST_TOKEN);

    assert!(client.delete_bot("   ").await.is_err());
    assert!(client.delete_bot("..").await.is_err());

    let deleted = client.delete_bot("bot alpha/1").await.unwrap();
    assert!(deleted);

    let err = client.delete_bot("missing-bot").await.unwrap_err();
    assert!(err.to_string().contains("404") || err.to_string().contains("not_found"));

    server.await.unwrap();
}

#[tokio::test]
async fn transcript_paging_and_tool_output_blob_round_trip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).await.unwrap();
            let parts: Vec<&str> = request_line.split_whitespace().collect();
            let method = parts[0].to_string();
            let target = parts[1].to_string();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                if line.trim_end_matches(['\r', '\n']).is_empty() {
                    break;
                }
            }
            let (status, payload) = match (method.as_str(), target.as_str()) {
                ("GET", "/api/bots/rooms/room-42/messages?limit=40&beforeSeq=100") => (
                    200,
                    json!({
                        "roomId": "room-42",
                        "messages": [
                            {
                                "messageId": "rm-60",
                                "roomId": "room-42",
                                "senderBotId": "bot-9",
                                "senderRole": "assistant",
                                "content": "이전 방 대화",
                                "turnSeq": 12,
                                "seqOrder": 60,
                                "toolOutputBlobId": "blob-abc",
                                "truncated": true
                            }
                        ],
                        "items": [
                            {
                                "messageId": "rm-60",
                                "roomId": "room-42",
                                "senderBotId": "bot-9",
                                "senderRole": "assistant",
                                "content": "이전 방 대화",
                                "turnSeq": 12,
                                "seqOrder": 60,
                                "toolOutputBlobId": "blob-abc",
                                "truncated": true
                            }
                        ],
                        "hasMore": true,
                        "nextBeforeSeq": "60",
                        "totalCount": 120
                    }),
                ),
                ("GET", "/api/bots/bot-9/messages?limit=40&beforeSeq=50&conversationId=conv-7") => {
                    (
                        200,
                        json!({
                            "ok": true,
                            "botId": "bot-9",
                            "conversationId": "conv-7",
                            "messages": [
                                {
                                    "messageId": "bm-49",
                                    "role": "assistant",
                                    "content": "이전 1:1 답변",
                                    "pageSeq": 49,
                                    "contentRevision": 4,
                                    "toolOutputBlobId": "blob-abc",
                                    "truncated": true
                                }
                            ],
                            "items": [
                                {
                                    "messageId": "bm-49",
                                    "role": "assistant",
                                    "content": "이전 1:1 답변",
                                    "pageSeq": "49",
                                    "contentRevision": 4,
                                    "toolOutputBlobId": "blob-abc",
                                    "truncated": true
                                }
                            ],
                            "hasMore": true,
                            "nextBeforeSeq": 49
                        }),
                    )
                }
                ("GET", "/api/bots/tool-output/blob-abc") => (
                    200,
                    json!({
                        "blobId": "blob-abc",
                        "ownerKind": "bot_chat_message",
                        "ownerId": "bm-49",
                        "sourceBytes": 120000,
                        "byteLen": 26,
                        "storedBytes": 26,
                        "truncated": false,
                        "content": "전체 도구 출력 본문",
                        "bodySha256": "deadbeef",
                        "createdAt": 1764679000000_i64
                    }),
                ),
                other => (500, json!({ "unexpected": format!("{other:?}") })),
            };
            write_json(&mut stream, status, &payload).await.unwrap();
        }
    });

    let client = make_client(&format!("http://{addr}"), TEST_TOKEN);

    assert!(
        client
            .list_room_messages_page("room-42", Some("not-a-number"), 40)
            .await
            .is_err()
    );
    assert!(
        client
            .list_bot_messages_page("bot-9", None, Some("12;drop"), 40)
            .await
            .is_err()
    );
    assert!(client.get_tool_output_blob("../secret").await.is_err());
    assert!(client.get_tool_output_blob("a/b").await.is_err());

    let room_page = client
        .list_room_messages_page("room-42", Some("100"), 40)
        .await
        .unwrap();
    assert!(room_page.has_more);
    assert_eq!(room_page.next_before_seq.as_deref(), Some("60"));
    assert_eq!(room_page.total_count, Some(120));
    assert_eq!(room_page.messages.len(), 1);
    assert_eq!(room_page.messages[0].seq_order, Some(60));
    assert_eq!(
        room_page.messages[0].tool_output_blob_id.as_deref(),
        Some("blob-abc")
    );
    assert!(room_page.messages[0].truncated);

    let bot_page = client
        .list_bot_messages_page("bot-9", Some("conv-7"), Some("50"), 40)
        .await
        .unwrap();
    assert!(bot_page.has_more);
    assert_eq!(bot_page.next_before_seq.as_deref(), Some("49"));
    assert_eq!(bot_page.messages.len(), 1);
    assert_eq!(bot_page.messages[0].page_seq.as_deref(), Some("49"));
    assert_eq!(bot_page.messages[0].content_revision, Some(4));
    assert_eq!(
        bot_page.messages[0].tool_output_blob_id.as_deref(),
        Some("blob-abc")
    );
    assert!(bot_page.messages[0].truncated);

    let blob = client.get_tool_output_blob("blob-abc").await.unwrap();
    assert_eq!(blob.blob_id, "blob-abc");
    assert_eq!(blob.content, "전체 도구 출력 본문");
    assert_eq!(blob.byte_len, 26);
    assert!(!blob.truncated);

    server.await.unwrap();
}

#[tokio::test]
async fn dry_run_bot_routine_posts_dry_run_true_and_decodes_preview_for_gpui_and_typed_client() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for idx in 0..3 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).await.unwrap();
            let parts: Vec<&str> = request_line.split_whitespace().collect();
            assert_eq!(
                (parts[0], parts[1]),
                (
                    "POST",
                    "/api/bots/bot-g12/routines/bot-g12%3Adaily-brief/run"
                )
            );

            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body_bytes = vec![0u8; content_length];
            reader.read_exact(&mut body_bytes).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body_bytes).unwrap(),
                json!({ "dryRun": true })
            );

            let mut stream = reader.into_inner();
            let payload = if idx < 2 {
                json!({
                    "ok": true, "botId": "bot-g12", "routineId": "bot-g12:daily-brief",
                    "routineRemainedPaused": false, "externalWritesAttempted": 0, "state": "DONE",
                    "summary": "정상(매일 09:00 · 다음 예정 2026-12-07 09:00 Asia/Seoul) · 외부 쓰기 0건 · 실행 없음",
                    "dryRun": {
                        "result": "정상(매일 09:00 · 다음 예정 2026-12-07 09:00 Asia/Seoul) · 외부 쓰기 0건 · 실행 없음",
                        "valid": true, "wouldExecute": true, "sideEffects": false,
                        "botRunCreated": false, "providerInvoked": false, "estopActive": false,
                        "botArchived": false, "paused": false, "activeRunExists": false,
                        "scheduleMode": "daily", "scheduleSummary": "매일 09:00", "cron": "0 9 * * *",
                        "timezone": "Asia/Seoul", "nextRunAtMs": 1796601600000_i64,
                        "nextScheduledSlotMs": 1796601600000_i64, "nextRunLabel": "2026-12-07 09:00 Asia/Seoul",
                        "missedPolicy": "skip", "overlapPolicy": "skip",
                        "quietHours": { "start": "22:00", "end": "07:00" },
                        "deepDrill": false, "promptPreview": "Check daily metrics",
                        "warnings": [], "errors": []
                    }
                })
            } else {
                json!({
                    "ok": false, "botId": "bot-g12", "routineId": "bot-g12:daily-brief",
                    "routineRemainedPaused": true, "externalWritesAttempted": 0, "state": "FAILED",
                    "summary": "점검 실패(invalid_cron) · 외부 쓰기 0건 · 실행 없음",
                    "dryRun": {
                        "result": "점검 실패(invalid_cron) · 외부 쓰기 0건 · 실행 없음",
                        "valid": false, "wouldExecute": false, "sideEffects": false,
                        "botRunCreated": false, "providerInvoked": false, "estopActive": true,
                        "botArchived": false, "paused": true, "activeRunExists": false,
                        "scheduleMode": "custom", "scheduleSummary": "bad cron", "cron": "bad cron",
                        "timezone": "Asia/Seoul", "nextRunAtMs": null, "nextScheduledSlotMs": null,
                        "nextRunLabel": null, "missedPolicy": "skip", "overlapPolicy": "skip",
                        "quietHours": null, "deepDrill": false, "promptPreview": "Check daily metrics",
                        "warnings": ["estop_active", "routine_paused"], "errors": ["invalid_cron"]
                    }
                })
            };
            write_json(&mut stream, 200, &payload).await.unwrap();
        }
    });

    let client = make_client(&format!("http://{addr}"), TEST_TOKEN);
    assert!(matches!(
        client.dry_run_bot_routine("bot-g12", "..").await,
        Err(DeskError::InvalidConfig(_))
    ));

    let raw = client
        .dry_run_bot_routine("bot-g12", "bot-g12:daily-brief")
        .await
        .unwrap();
    let gpui_label = raw
        .get("dryRun")
        .and_then(|d| d.get("result"))
        .and_then(|r| r.as_str())
        .expect("dryRun.result");
    assert!(gpui_label.contains("외부 쓰기 0건"));

    let typed = client
        .dry_run_bot_routine_preview("bot-g12", "bot-g12:daily-brief")
        .await
        .unwrap();
    assert!(typed.ok && !typed.routine_remained_paused && typed.external_writes_attempted == 0);
    assert_eq!(
        (
            typed.bot_id.as_str(),
            typed.routine_id.as_str(),
            typed.state.as_str()
        ),
        ("bot-g12", "bot-g12:daily-brief", "DONE")
    );
    assert!(
        typed.dry_run.valid
            && typed.dry_run.would_execute
            && !typed.dry_run.side_effects
            && !typed.dry_run.bot_run_created
            && !typed.dry_run.provider_invoked
    );
    assert_eq!(
        (
            typed.dry_run.cron.as_deref(),
            typed.dry_run.next_run_at_ms,
            typed.dry_run.schedule_summary.as_str()
        ),
        (Some("0 9 * * *"), Some(1796601600000), "매일 09:00")
    );
    assert_eq!(
        typed.dry_run.quiet_hours.as_ref().map(|q| q.start.as_str()),
        Some("22:00")
    );
    assert!(typed.dry_run.warnings.is_empty() && typed.dry_run.errors.is_empty());

    let bad = client
        .dry_run_bot_routine_preview("bot-g12", "bot-g12:daily-brief")
        .await
        .unwrap();
    assert!(!bad.ok && bad.routine_remained_paused && bad.state == "FAILED");
    assert!(
        !bad.dry_run.valid
            && !bad.dry_run.would_execute
            && bad.dry_run.estop_active
            && bad.dry_run.paused
            && bad.dry_run.next_run_at_ms.is_none()
    );
    assert_eq!(bad.dry_run.warnings, vec!["estop_active", "routine_paused"]);
    assert_eq!(bad.dry_run.errors, vec!["invalid_cron"]);

    server.await.unwrap();
}

#[test]
fn dry_run_preview_defensively_decodes_optional_null_and_invalid_quiet_hours() {
    for quiet_hours in [
        json!(null),
        json!("not-an-object"),
        json!(["22:00", "07:00"]),
        json!({ "start": "22:00" }),
        json!({ "start": "", "end": "07:00" }),
        json!({ "start": "22:00", "end": "07:00", "timezone": 123 }),
    ] {
        let preview: BotRoutineDryRunPreview = serde_json::from_value(json!({
            "result": "ok",
            "valid": true,
            "quietHours": quiet_hours
        }))
        .expect("invalid quietHours must decode defensively");
        assert!(preview.quiet_hours.is_none());
    }

    let omitted: BotRoutineDryRunPreview = serde_json::from_value(json!({
        "result": "ok",
        "valid": true
    }))
    .expect("omitted quietHours");
    assert!(omitted.quiet_hours.is_none());

    let valid: BotRoutineDryRunPreview = serde_json::from_value(json!({
        "result": "ok",
        "valid": true,
        "quietHours": {
            "start": "22:00",
            "end": "07:00",
            "timezone": " Asia/Seoul "
        }
    }))
    .expect("valid quietHours");
    assert_eq!(
        valid.quiet_hours,
        Some(RoutineQuietHours {
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: Some("Asia/Seoul".to_string()),
        })
    );
}

#[test]
fn workflow_steps_response_decodes_server_canonical_trace_and_handoff_fields() {
    let payload = json!({
        "workflowRun": {
            "workflowRunId": "wfr_123",
            "workflowId": "wf_abc",
            "definitionVersion": 2,
            "botId": "bot-1",
            "status": "WAITING_HANDOFF",
            "stepCount": 2,
            "completedSteps": 1,
            "currentStepIndex": 1,
            "createdAt": 1700000000000i64,
            "updatedAt": 1700000001000i64
        },
        "steps": [
            {
                "workflowRunId": "wfr_123",
                "stepIndex": 0,
                "attempt": 1,
                "stepName": "check_ready",
                "kind": "check",
                "status": "succeeded",
                "outputKey": "check_1",
                "output": { "passed": true },
                "outputJson": "{\"passed\":true}",
                "llmCalls": 0,
                "startedAt": 1700000000000i64,
                "endedAt": 1700000000120i64
            }
        ],
        "handoffs": [
            {
                "handoffId": "hoff_1",
                "workflowRunId": "wfr_123",
                "stepIndex": 1,
                "generation": 1,
                "kind": "ask_owner",
                "state": "dispatched",
                "goal": { "question": "배포를 승인할까요?", "stepName": "ask_owner_2" },
                "goalJson": "{\"question\":\"배포를 승인할까요?\"}",
                "deadlineAt": 1700001800000i64,
                "escalationCardId": null,
                "result": null
            }
        ]
    });
    let decoded: desk_protocol::WorkflowRunStepsResponse =
        serde_json::from_value(payload).expect("decode steps response");
    assert_eq!(decoded.steps.len(), 1);
    assert_eq!(decoded.steps[0].kind, "check");
    assert_eq!(decoded.steps[0].step_name, "check_ready");
    assert_eq!(decoded.steps[0].ended_at, Some(1700000000120));
    assert_eq!(decoded.steps[0].output_key.as_deref(), Some("check_1"));
    assert_eq!(decoded.handoffs.len(), 1);
    assert_eq!(
        decoded.handoffs[0]
            .goal
            .as_ref()
            .and_then(|g| g.get("question"))
            .and_then(Value::as_str),
        Some("배포를 승인할까요?")
    );
    assert!(desk_protocol::workflows::is_workflow_run_active(
        "WAITING_HANDOFF"
    ));
    assert!(!desk_protocol::workflows::is_workflow_run_active(
        "SUCCEEDED"
    ));
    assert!(desk_protocol::workflows::is_handoff_pending("queued"));
    assert!(desk_protocol::workflows::is_handoff_pending("dispatched"));
    assert!(!desk_protocol::workflows::is_handoff_pending("consumed"));
    assert_eq!(
        desk_protocol::workflows::format_step_trace_line(&decoded.steps[0]),
        "1. check_ready [check] -> succeeded (120ms)"
    );
    assert_eq!(
        desk_protocol::workflows::format_handoff_goal_summary(&decoded.handoffs[0]).as_deref(),
        Some("배포를 승인할까요?")
    );
}

#[tokio::test]
async fn held_message_checks_status_before_resuming_without_reposting_content() {
    use desk_protocol::rooms::RoomExecutionStatus;
    let state = Arc::new(Mutex::new(MockBotsServerState::default()));
    let client = make_client(&spawn_mock_bots_server(state.clone()).await, TEST_TOKEN);
    state.lock().await.force_status =
        Some((200, json!({"status":"resumable","resumeToken":"once"})));
    let RoomExecutionStatus::Resumable(token) = client
        .room_execution_status("room", "scope", "client", None)
        .await
        .unwrap()
    else {
        panic!("missing explicit resume option")
    };
    assert_eq!(state.lock().await.requests.len(), 1);
    state.lock().await.force_status = Some((200, json!({"status":"accepted"})));
    assert!(matches!(
        client
            .room_execution_status("room", "scope", "client", Some(&token))
            .await
            .unwrap(),
        RoomExecutionStatus::Accepted
    ));
    let guard = state.lock().await;
    assert_eq!(guard.requests.len(), 2);
    let check = &guard.requests[0];
    assert_eq!(check.method, "POST");
    assert_eq!(check.target, "/api/bots/rooms/room/delivery-status");
    assert_eq!(
        check.body,
        Some(json!({"clientMessageId":"client","roomSendScope":"scope"}))
    );
    let resume = &guard.requests[1];
    assert_eq!(resume.method, "POST");
    assert_eq!(resume.target, "/api/bots/rooms/room/resume-delivery");
    assert_eq!(
        resume.body,
        Some(json!({"clientMessageId":"client","roomSendScope":"scope","resumeToken":"once"}))
    );
}

#[tokio::test]
async fn skill_script_approval_list_shape_decodes_for_unseen_provider() {
    let state = Arc::new(Mutex::new(MockBotsServerState::default()));
    let base_url = spawn_mock_bots_server(state.clone()).await;
    let client = DeskClient::new(DeskConfig::new(base_url, TEST_TOKEN).unwrap()).unwrap();
    let tree_sha = "a".repeat(64);
    let file_sha = "b".repeat(64);
    let payload_sha = "c".repeat(64);

    state.lock().await.force_status = Some((
        200,
        json!({
            "cards": [
                {
                    "cardId": "apr:apr-script-1",
                    "approvalId": "apr-script-1",
                    "kind": "approval",
                    "botId": "bot-unseen",
                    "botName": "Unseen Provider Bot",
                    "runId": "run-1",
                    "actionId": "skill_script:sk-script",
                    "actionClass": "write_scoped",
                    "descriptor": {
                        "tool": "skill_script",
                        "actionClass": "write_scoped",
                        "target": "Script Skill"
                    },
                    "reversible": false,
                    "tainted": true,
                    "payloadSha256": payload_sha,
                    "policyEpoch": 2,
                    "status": "pending",
                    "createdAt": 1735000000000_i64,
                    "expiresAt": "2026-12-25T08:00:00.000Z",
                    "actions": [
                        { "id": "approve", "action": "approve", "label": "Approve", "variant": "primary" },
                        { "id": "deny", "action": "deny", "label": "Deny", "variant": "danger" }
                    ],
                    "source": "bot_approval",
                    "isAfItem": false,
                    "questionOptions": [],
                    "skillScript": {
                        "skillId": "sk-script",
                        "skillName": "Script Skill",
                        "treeSha256": tree_sha,
                        "files": [
                            { "relPath": "scripts/run.sh", "sha256": file_sha, "bytes": 7 }
                        ],
                        "keptUntil": "content_or_policy_change"
                    }
                },
                {
                    "cardId": "apr:apr-plain-1",
                    "approvalId": "apr-plain-1",
                    "kind": "approval",
                    "botId": "bot-unseen",
                    "botName": "Unseen Provider Bot",
                    "runId": "run-2",
                    "actionId": "mail.send",
                    "actionClass": "send",
                    "descriptor": {
                        "tool": "mail.send",
                        "actionClass": "send",
                        "target": "team@example.com"
                    },
                    "payloadSha256": payload_sha,
                    "policyEpoch": 2,
                    "expiresAt": "2026-12-25T08:00:00.000Z",
                    "source": "bot_approval"
                }
            ],
            "approvals": []
        }),
    ));
    let cards = client.list_bot_approvals().await.expect("list approvals");
    assert_eq!(cards.len(), 2);
    assert!(cards[0].is_skill_script());
    assert_eq!(cards[0].bot_id, "bot-unseen");
    assert_eq!(cards[0].card_id, "apr:apr-script-1");
    assert_eq!(cards[0].action_id, "skill_script:sk-script");
    let script = cards[0].skill_script.as_ref().expect("skillScript");
    assert_eq!(script.skill_id, "sk-script");
    assert_eq!(script.skill_name, "Script Skill");
    assert_eq!(script.tree_sha256, tree_sha);
    assert_eq!(script.kept_until, "content_or_policy_change");
    assert_eq!(script.files.len(), 1);
    assert_eq!(script.files[0].rel_path, "scripts/run.sh");
    assert_eq!(script.files[0].sha256, file_sha);
    assert_eq!(script.files[0].bytes, 7);
    assert!(!cards[1].is_skill_script());
    assert!(cards[1].skill_script.is_none());
}

#[tokio::test]
async fn issue_2878_wiring_contract_covers_role_packs_release_promote_revise_and_gc() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let seen = Arc::new(Mutex::new(Vec::<(String, String, Option<Value>)>::new()));
    let seen_srv = seen.clone();

    let server_task = tokio::spawn(async move {
        for _ in 0..6 {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let mut reader = BufReader::new(stream);
            let mut req_line = String::new();
            reader.read_line(&mut req_line).await.unwrap();
            let mut parts = req_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("").to_string();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
            let body = if content_len > 0 {
                let mut buf = vec![0u8; content_len];
                reader.read_exact(&mut buf).await.unwrap();
                serde_json::from_slice(&buf).ok()
            } else {
                None
            };
            let body_for_match = body.clone();
            seen_srv
                .lock()
                .await
                .push((method.clone(), target.clone(), body));
            let (status, payload) = match (method.as_str(), target.as_str()) {
                ("GET", "/api/bots/role-packs") => {
                    let pack = json!({
                        "packId": "qa_engineer",
                        "packVersion": 1,
                        "title": "QA Engineer",
                        "summary": "Runs verification",
                        "category": "ops_incident",
                        "autonomyLevel": 0,
                        "skills": [{ "skillId": "qa-summary", "name": "QA Summary" }],
                        "routines": []
                    });
                    (
                        "200 OK",
                        json!({
                            "asOf": 1,
                            "categories": [],
                            "templates": [],
                            "packs": [pack.clone()],
                            "rolePacks": [pack]
                        }),
                    )
                }
                ("POST", "/api/bots/b1/skills/install-release")
                    if body_for_match
                        .as_ref()
                        .and_then(|v| v.get("expectedTreeSha256"))
                        .and_then(Value::as_str)
                        == Some(&"a".repeat(64)) =>
                {
                    (
                        "201 Created",
                        json!({
                            "ok": true,
                            "botId": "b1",
                            "skillId": "qa-summary",
                            "version": "1.0.0",
                            "treeSha256": "a".repeat(64)
                        }),
                    )
                }
                ("POST", "/api/sessions/s1/promote") => (
                    "200 OK",
                    json!({
                        "target": "note",
                        "path": "/tmp/notes/s1.md",
                        "fileName": "s1.md",
                        "markdown": "# S1"
                    }),
                ),
                ("PATCH", "/api/projects/p1/swarm/batches/batch1") => (
                    "200 OK",
                    json!({
                        "batchId": "batch1",
                        "planSha": "newsha1234567890",
                        "previousPlanSha": "oldsha1234567890",
                        "state": "proposed",
                        "slices": []
                    }),
                ),
                ("POST", "/api/af/gc") => (
                    "200 OK",
                    json!({ "ok": true, "code": 0, "stdout": "", "stderr": "" }),
                ),
                _ => (
                    "409 Conflict",
                    json!({ "error": { "code": "tree_sha256_mismatch", "message": "mismatch" } }),
                ),
            };
            let body_bytes = serde_json::to_vec(&payload).unwrap();
            let resp = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body_bytes.len()
            );
            let mut stream = reader.into_inner();
            stream.write_all(resp.as_bytes()).await.unwrap();
            stream.write_all(&body_bytes).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    });

    let cfg = DeskConfig::new(base_url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let packs = client.list_bot_role_packs(None).await.expect("role packs");
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].pack_id, "qa_engineer");

    let installed = client
        .install_bot_skill_release(
            "b1",
            &desk_protocol::InstallBotSkillReleaseRequest {
                id: "qa-summary".to_string(),
                version: "1.0.0".to_string(),
                expected_tree_sha256: "a".repeat(64),
            },
        )
        .await
        .expect("install release");
    assert!(installed.ok);
    assert_eq!(installed.skill_id, "qa-summary");

    let promoted = client
        .promote_session(
            "s1",
            &desk_protocol::PromoteSessionRequest::for_target(
                desk_protocol::PromoteSessionTarget::Note,
            ),
        )
        .await
        .expect("promote");
    assert_eq!(promoted.saved_name(), "s1.md");

    let revised = client
        .revise_swarm_batch(
            "p1",
            "batch1",
            &desk_protocol::SwarmBatchReviseRequest {
                plan_sha: "oldsha1234567890".to_string(),
                base_oid: None,
                slices: vec![
                    desk_protocol::SwarmBatchReviseSliceRequest {
                        slice_ref: "s1".to_string(),
                        task: "One".to_string(),
                        owned_paths: vec!["a.rs".to_string()],
                        acceptance_command: "cargo test".to_string(),
                        provider: "provider-a".to_string(),
                        model: "model-x".to_string(),
                        effort: None,
                        composition: None,
                    },
                    desk_protocol::SwarmBatchReviseSliceRequest {
                        slice_ref: "s2".to_string(),
                        task: "Two".to_string(),
                        owned_paths: vec!["b.rs".to_string()],
                        acceptance_command: "cargo test".to_string(),
                        provider: "provider-a".to_string(),
                        model: "model-x".to_string(),
                        effort: None,
                        composition: None,
                    },
                ],
            },
        )
        .await
        .expect("revise");
    assert_eq!(revised.plan_sha, "newsha1234567890");

    let _ = client
        .post_af_gc("p1", "01900000-0000-7000-8000-000000000000")
        .await
        .expect("gc");

    let err = client
        .install_bot_skill_release(
            "b1",
            &desk_protocol::InstallBotSkillReleaseRequest {
                id: "other".to_string(),
                version: "1.0.0".to_string(),
                expected_tree_sha256: "b".repeat(64),
            },
        )
        .await;
    assert!(matches!(
        err,
        Err(DeskError::HttpStatus { status: 409, .. })
    ));

    server_task.await.unwrap();
    let recorded = seen.lock().await;
    assert_eq!(recorded.len(), 6);
    assert_eq!(recorded[3].0, "PATCH");
    assert_eq!(recorded[3].1, "/api/projects/p1/swarm/batches/batch1");
    assert_eq!(
        recorded[3].2.as_ref().unwrap()["slices"][0]["ref"],
        json!("s1")
    );
    assert_eq!(recorded[4].0, "POST");
    assert_eq!(recorded[4].1, "/api/af/gc");
}

#[tokio::test]
async fn delegate_bot_and_room_af_wire_round_trip_and_refusals() {
    let seen = Arc::new(Mutex::new(Vec::<(String, String, Option<Value>)>::new()));
    let replies = Arc::new(Mutex::new(std::collections::VecDeque::from([
        (
            200u16,
            json!({
                "ok": true,
                "delegated": true,
                "afRunId": "run-af-1",
                "branch": "feat/bot-task"
            }),
        ),
        (
            200u16,
            json!({
                "ok": true,
                "delegated": false,
                "reason": "Prefill required"
            }),
        ),
        (
            409u16,
            json!({
                "error": {
                    "code": "approval_required",
                    "message": "Approval is required"
                }
            }),
        ),
        (
            409u16,
            json!({
                "error": {
                    "code": "bot_not_active",
                    "message": "Bot is paused"
                }
            }),
        ),
        (
            403u16,
            json!({
                "error": {
                    "code": "af_delegate_denied",
                    "message": "Denied by delegation guard"
                }
            }),
        ),
        (
            409u16,
            json!({
                "error": {
                    "code": "estop_active",
                    "message": "Emergency stop active"
                }
            }),
        ),
        (
            200u16,
            json!({
                "ok": true,
                "delegated": true,
                "afRunId": "run-af-room-2",
                "branch": "feat/room-task"
            }),
        ),
        (
            409u16,
            json!({
                "error": {
                    "code": "room_archived",
                    "message": "Room is archived"
                }
            }),
        ),
        (
            409u16,
            json!({
                "error": {
                    "code": "tainted_room_confirmation_required",
                    "message": "Owner confirmation required for tainted room"
                }
            }),
        ),
        (
            409u16,
            json!({
                "error": {
                    "code": "scope_paused",
                    "message": "Bot scope is paused"
                }
            }),
        ),
    ])));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_srv = seen.clone();
    let replies_srv = replies.clone();
    let server = tokio::spawn(async move {
        for _ in 0..10 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut req_line = String::new();
            reader.read_line(&mut req_line).await.unwrap();
            let mut parts = req_line.split_whitespace();
            let method = parts.next().unwrap().to_string();
            let target = parts.next().unwrap().to_string();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut buf = vec![0u8; content_len];
            if content_len > 0 {
                reader.read_exact(&mut buf).await.unwrap();
            }
            let body = if buf.is_empty() {
                None
            } else {
                serde_json::from_slice::<Value>(&buf).ok()
            };
            seen_srv.lock().await.push((method, target, body));
            let (status, payload) = replies_srv.lock().await.pop_front().unwrap();
            let mut stream = reader.into_inner();
            write_json(&mut stream, status, &payload).await.unwrap();
        }
    });

    let client = make_client(&format!("http://127.0.0.1:{}", addr.port()), TEST_TOKEN);

    assert!(matches!(
        client
            .delegate_bot_af(
                "bot-1",
                &desk_protocol::BotDelegateAfRequest {
                    task: "   ".to_string(),
                    project_id: "proj-1".to_string(),
                    composition: None,
                    conversation_id: None,
                },
            )
            .await,
        Err(DeskError::InvalidConfig(_))
    ));
    assert!(matches!(
        client
            .delegate_room_af(
                "../bad",
                &desk_protocol::RoomDelegateAfRequest {
                    task: "Fix bug".to_string(),
                    project_id: "proj-1".to_string(),
                    composition: None,
                    bot_id: None,
                },
            )
            .await,
        Err(DeskError::InvalidConfig(_))
    ));

    let bot_ok = client
        .delegate_bot_af(
            "bot/1",
            &desk_protocol::BotDelegateAfRequest {
                task: "  Implement feature  ".to_string(),
                project_id: "  proj-1  ".to_string(),
                composition: Some("  builtin:solo  ".to_string()),
                conversation_id: Some("  conv-7  ".to_string()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        bot_ok,
        desk_protocol::DelegateAfOutcome::Delegated {
            af_run_id: Some("run-af-1".to_string()),
            branch: "feat/bot-task".to_string(),
        }
    );

    let bot_fallback = client
        .delegate_bot_af(
            "bot-1",
            &desk_protocol::BotDelegateAfRequest {
                task: "Check logs".to_string(),
                project_id: "proj-1".to_string(),
                composition: Some("   ".to_string()),
                conversation_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        bot_fallback,
        desk_protocol::DelegateAfOutcome::NotDelegated {
            reason: "Prefill required".to_string(),
        }
    );

    for (expected_status, expected_code) in [
        (409, "approval_required"),
        (409, "bot_not_active"),
        (403, "af_delegate_denied"),
        (409, "estop_active"),
    ] {
        let refused = client
            .delegate_bot_af(
                "bot-1",
                &desk_protocol::BotDelegateAfRequest {
                    task: "Task".to_string(),
                    project_id: "proj-1".to_string(),
                    composition: None,
                    conversation_id: None,
                },
            )
            .await
            .unwrap();
        match refused {
            desk_protocol::DelegateAfOutcome::Refused { status, code, .. } => {
                assert_eq!(status, expected_status);
                assert_eq!(code.as_deref(), Some(expected_code));
            }
            other => panic!("expected refused outcome, got {other:?}"),
        }
    }

    let room_ok = client
        .delegate_room_af(
            "room-9",
            &desk_protocol::RoomDelegateAfRequest {
                task: "Fix tests".to_string(),
                project_id: "proj-2".to_string(),
                composition: Some("custom:team".to_string()),
                bot_id: Some("bot-member".to_string()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        room_ok,
        desk_protocol::DelegateAfOutcome::Delegated {
            af_run_id: Some("run-af-room-2".to_string()),
            branch: "feat/room-task".to_string(),
        }
    );

    for expected_code in [
        "room_archived",
        "tainted_room_confirmation_required",
        "scope_paused",
    ] {
        let refused = client
            .delegate_room_af(
                "room-9",
                &desk_protocol::RoomDelegateAfRequest {
                    task: "Fix tests".to_string(),
                    project_id: "proj-2".to_string(),
                    composition: None,
                    bot_id: None,
                },
            )
            .await
            .unwrap();
        match refused {
            desk_protocol::DelegateAfOutcome::Refused { status, code, .. } => {
                assert_eq!(status, 409);
                assert_eq!(code.as_deref(), Some(expected_code));
            }
            other => panic!("expected room refused outcome, got {other:?}"),
        }
    }

    server.await.unwrap();
    let recorded = seen.lock().await;
    assert_eq!(recorded.len(), 10);
    assert_eq!(recorded[0].0, "POST");
    assert_eq!(recorded[0].1, "/api/bots/bot%2F1/delegate-af");
    assert_eq!(
        recorded[0].2,
        Some(json!({
            "task": "Implement feature",
            "projectId": "proj-1",
            "composition": "builtin:solo",
            "conversationId": "conv-7"
        }))
    );
    assert_eq!(
        recorded[1].2,
        Some(json!({
            "task": "Check logs",
            "projectId": "proj-1"
        }))
    );
    assert_eq!(recorded[6].0, "POST");
    assert_eq!(recorded[6].1, "/api/rooms/room-9/delegate-af");
    assert_eq!(
        recorded[6].2,
        Some(json!({
            "task": "Fix tests",
            "projectId": "proj-2",
            "composition": "custom:team",
            "botId": "bot-member"
        }))
    );
    assert_eq!(
        recorded[7].2,
        Some(json!({
            "task": "Fix tests",
            "projectId": "proj-2"
        }))
    );
}

#[tokio::test]
async fn delegate_af_timeout_maps_to_timed_out_transport_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (_stream, _) = listener.accept().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    });
    let client = make_client(&format!("http://127.0.0.1:{}", addr.port()), TEST_TOKEN);
    let err = client
        .delegate_bot_af_with_timeout(
            "bot-slow",
            &desk_protocol::BotDelegateAfRequest {
                task: "Slow call".to_string(),
                project_id: "proj-1".to_string(),
                composition: None,
                conversation_id: None,
            },
            std::time::Duration::from_millis(50),
        )
        .await
        .expect_err("delayed server should trigger reqwest timeout");
    match err {
        DeskError::Transport(msg) => assert!(
            msg.contains("timed out"),
            "expected 'timed out' in transport error, got: {msg}"
        ),
        other => panic!("expected Transport timeout error, got {other:?}"),
    }
    let _ = server.await;
}
