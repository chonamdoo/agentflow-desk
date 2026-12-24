use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use desk_protocol::{
    A2UI_ALLOWED_COMPONENTS, A2UI_REJECTED_CATALOG_COMPONENTS, A2UI_SPEC_VERSION,
    A2UiActionPayload, DeskClient, DeskConfig, DeskError, GENUI_ALLOWED_KINDS,
    GENUI_FORBIDDEN_KINDS, GenUiBlock, GenUiKind, RealtimeClient, RealtimeNotice,
    a2ui::{
        A2UI_MAX_EXPR_DEPTH, A2UI_PRIVACY_REJECTED_COMPONENTS, A2UiExpressionErrorCode,
        A2UiRejectionCode, evaluate_a2ui_checks, evaluate_a2ui_expression, reevaluate_a2ui_surface,
        validate_and_classify_a2ui_surface,
    },
    genui::{GENUI_PRIVACY_REJECTED_KINDS, is_privacy_rejected_genui_kind},
    is_forbidden_genui_kind, is_forbidden_submit_label, is_forbidden_title, is_secret_field_hint,
    parse_bot_genui_ws_event, safe_submit_label,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

const TEST_TOKEN: &str = "install-token-genui-test";

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    auth: Option<String>,
    body: Option<Value>,
}

#[derive(Default)]
struct MockGenUiServerState {
    requests: Vec<RecordedRequest>,
    force_status: Option<(u16, Value)>,
}

async fn spawn_mock_genui_http_server(state: Arc<Mutex<MockGenUiServerState>>) -> String {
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

async fn handle_http(stream: TcpStream, state: Arc<Mutex<MockGenUiServerState>>) {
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

    let forced = {
        let mut guard = state.lock().await;
        guard.requests.push(RecordedRequest {
            method: method.clone(),
            target: target.clone(),
            auth: auth.clone(),
            body: parsed_body.clone(),
        });
        guard.force_status.take()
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
        ("GET", "/api/bots/bot-research/genui") => {
            let _ = write_json(
                &mut stream,
                200,
                &json!({
                    "blocks": [
                        server_form_public_block(),
                        server_progress_public_block(),
                    ]
                }),
            )
            .await;
        }
        ("POST", "/api/bots/bot-research/genui/gen_0123456789abcdef0123/submit") => {
            let _ = write_json(
                &mut stream,
                201,
                &json!({
                    "blockId": "gen_0123456789abcdef0123",
                    "approvalId": "apr-genui-99",
                    "cardId": "apr:apr-genui-99",
                    "runId": "run-ui-1",
                    "actionClass": "write_external",
                    "payloadSha256": "deadbeef0123456789abcdef0123456789abcdef0123456789abcdef01234567",
                    "policyEpoch": 4,
                    "expiresAt": "2026-11-27T01:00:00.000Z"
                }),
            )
            .await;
        }
        _ => {
            let _ = write_json(
                &mut stream,
                404,
                &json!({ "error": { "code": "not_found", "message": "not found" } }),
            )
            .await;
        }
    }
}

async fn write_json(stream: &mut TcpStream, status: u16, value: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(value).unwrap();
    let reason = match status {
        200 => "OK",
        201 => "Created",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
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

fn server_form_public_block() -> Value {
    json!({
        "blockId": "gen_0123456789abcdef0123",
        "messageId": "genui:gen_0123456789abcdef0123",
        "activityType": "genui",
        "runId": "run-ui-1",
        "status": "open",
        "createdAt": 1730000000000i64,
        "updatedAt": 1730000100000i64,
        "content": {
            "blockId": "gen_0123456789abcdef0123",
            "status": "open",
            "kind": "form",
            "componentType": "form",
            "title": "가게 정보를 채워 주세요",
            "subtitle": "입력 후 승인 카드로 전달됩니다",
            "submitLabel": "보내기",
            "fields": [
                {
                    "id": "name",
                    "label": "가게 이름",
                    "value": "써니 베이커리",
                    "placeholder": "가게 이름을 입력",
                    "required": true
                },
                {
                    "id": "about",
                    "label": "소개",
                    "value": "",
                    "placeholder": "한 줄 소개",
                    "required": false
                }
            ],
            "options": [],
            "progress": [],
            "columns": [],
            "rows": [],
            "fallback": "가게 정보를 채워 주세요\n가게 이름: 써니 베이커리",
            "payload": {
                "fields": [
                    {
                        "id": "name",
                        "label": "가게 이름",
                        "value": "써니 베이커리",
                        "placeholder": "가게 이름을 입력",
                        "required": true
                    },
                    {
                        "id": "about",
                        "label": "소개",
                        "value": "",
                        "placeholder": "한 줄 소개",
                        "required": false
                    }
                ],
                "options": [],
                "progressItems": [],
                "tableHeaders": [],
                "tableRows": [],
                "toggles": [],
                "fallbackText": "가게 정보를 채워 주세요\n가게 이름: 써니 베이커리"
            }
        }
    })
}

fn server_progress_public_block() -> Value {
    json!({
        "blockId": "gen_progress_01",
        "messageId": "genui:gen_progress_01",
        "activityType": "genui",
        "runId": "run-ui-2",
        "status": "open",
        "createdAt": 1730000200000i64,
        "updatedAt": 1730000250000i64,
        "content": {
            "blockId": "gen_progress_01",
            "status": "open",
            "kind": "progress_group",
            "componentType": "progress_group",
            "title": "워커 3명이 나눠 맡았습니다",
            "fields": [],
            "options": [],
            "progress": [
                { "id": "p1", "label": "소개 페이지", "fraction": 1.0 },
                { "id": "p2", "label": "상품 사진", "fraction": 0.7 }
            ],
            "columns": [],
            "rows": [],
            "fallback": "워커 3명이 나눠 맡았습니다",
            "payload": {
                "fields": [],
                "options": [],
                "progressItems": [
                    { "label": "소개 페이지", "detail": "메뉴·가격·주문 버튼", "fraction": 1.0 },
                    { "label": "상품 사진", "detail": "6장 중 4장 보정", "fraction": 0.7 }
                ],
                "tableHeaders": [],
                "tableRows": [],
                "toggles": [],
                "fallbackText": "워커 3명이 나눠 맡았습니다"
            }
        }
    })
}

#[test]
fn policy_gate_rejects_all_five_forbidden_kinds_and_authority_mimicry() {
    assert_eq!(GENUI_FORBIDDEN_KINDS.len(), 5);
    for forbidden in GENUI_FORBIDDEN_KINDS {
        assert!(is_forbidden_genui_kind(forbidden));
        assert!(is_forbidden_genui_kind(&format!(
            "  {}  ",
            forbidden.to_ascii_uppercase()
        )));

        let block: GenUiBlock = serde_json::from_value(json!({
            "blockId": format!("gen_bad_{forbidden}"),
            "botId": "bot-1",
            "kind": forbidden,
            "title": "Spoofed authority widget",
            "status": "open",
            "payload": { "fallbackText": "plain text fallback" }
        }))
        .unwrap();
        assert!(block.kind.is_forbidden());
        assert!(!block.kind.is_allowed());
        assert!(!block.is_policy_allowed());
        assert_eq!(block.fallback_text(), "plain text fallback");
    }

    assert_eq!(GENUI_ALLOWED_KINDS.len(), 7);
    for allowed in GENUI_ALLOWED_KINDS {
        assert!(!is_forbidden_genui_kind(allowed));
        assert!(!is_privacy_rejected_genui_kind(allowed));
        assert!(GenUiKind::from_wire(allowed).is_allowed());
    }
    assert_eq!(GENUI_PRIVACY_REJECTED_KINDS.len(), 4);
    for rejected in GENUI_PRIVACY_REJECTED_KINDS {
        assert!(is_privacy_rejected_genui_kind(rejected));
        assert!(!GenUiKind::from_wire(rejected).is_allowed());
    }

    for word in [
        "approve",
        "Allow",
        "CONFIRM",
        "승인",
        "허용하기",
        "최종 확인",
    ] {
        assert!(is_forbidden_submit_label(word));
        assert_eq!(safe_submit_label(Some(word)), "보내기");
    }
    assert_eq!(safe_submit_label(Some("요청 보내기")), "요청 보내기");
    assert_eq!(safe_submit_label(None), "보내기");

    assert!(is_forbidden_title("AgentFlow 검증 요약 · ActionDescriptor"));
    assert!(is_forbidden_title("Nara 검증 요약"));
    assert!(is_secret_field_hint("비밀번호"));
    assert!(is_secret_field_hint("API key"));
    assert!(is_secret_field_hint("OTP"));
    assert!(!is_secret_field_hint("가게 이름"));
}

#[test]
fn parses_all_six_allowed_kinds_from_live_server_payloads() {
    let form: GenUiBlock = serde_json::from_value(server_form_public_block()).unwrap();
    assert_eq!(form.kind, GenUiKind::Form);
    assert!(form.is_policy_allowed());
    assert_eq!(form.title, "가게 정보를 채워 주세요");
    assert_eq!(form.fields().len(), 2);
    assert_eq!(form.fields()[0].id, "name");
    assert!(form.fields()[0].required);

    let choice: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_choice_1",
        "status": "open",
        "content": {
            "kind": "choice_list",
            "componentType": "choice_list",
            "title": "어느 저장소에 넣을까요?",
            "options": [
                { "id": "repo-1", "title": "agentflow", "subtitle": "origin/main", "selected": true },
                { "id": "repo-2", "title": "agentflow-web", "subtitle": "유휴", "selected": false }
            ],
            "payload": {
                "options": [
                    { "id": "repo-1", "title": "agentflow", "subtitle": "origin/main" },
                    { "id": "repo-2", "title": "agentflow-web", "subtitle": "유휴" }
                ]
            }
        }
    }))
    .unwrap();
    assert_eq!(choice.kind, GenUiKind::ChoiceList);
    assert!(choice.is_policy_allowed());
    let options = choice.options();
    assert_eq!(options.len(), 2);
    assert!(options[0].selected);
    assert_eq!(options[1].title, "agentflow-web");

    let progress: GenUiBlock = serde_json::from_value(server_progress_public_block()).unwrap();
    assert_eq!(progress.kind, GenUiKind::ProgressGroup);
    assert!(progress.is_policy_allowed());
    let items = progress.progress_items();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, "p1");
    assert_eq!(items[0].detail, "메뉴·가격·주문 버튼");
    assert!(items[0].is_done());
    assert_eq!(items[1].percent(), 70);
    assert!(!items[1].is_done());

    let table: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_table_1",
        "status": "open",
        "content": {
            "kind": "table",
            "componentType": "table",
            "title": "경쟁사 가격 비교",
            "columns": ["가게", "크루아상", "식빵"],
            "rows": [
                ["A 베이커리", "4,500", "6,000"],
                ["B 제과", "3,800", "5,500"]
            ],
            "payload": {
                "tableHeaders": ["가게", "크루아상", "식빵"],
                "tableRows": [
                    ["A 베이커리", "4,500", "6,000"],
                    ["B 제과", "3,800", "5,500"]
                ]
            }
        }
    }))
    .unwrap();
    assert_eq!(table.kind, GenUiKind::Table);
    assert!(table.is_policy_allowed());
    assert_eq!(table.table().columns, vec!["가게", "크루아상", "식빵"]);
    assert_eq!(table.table().rows.len(), 2);

    let preview: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_preview_1",
        "status": "open",
        "content": {
            "kind": "preview_card",
            "componentType": "preview_card",
            "title": "써니 베이커리",
            "payload": {
                "previewTitle": "써니 베이커리",
                "previewSubtitle": "매일 아침 굽는 빵 · 픽업 주문",
                "previewUrl": "https://sunnybakery.example",
                "previewLive": true
            }
        }
    }))
    .unwrap();
    assert_eq!(preview.kind, GenUiKind::PreviewCard);
    assert!(preview.is_policy_allowed());
    let prev = preview.preview();
    assert_eq!(prev.title, "써니 베이커리");
    assert_eq!(
        prev.subtitle.as_deref(),
        Some("매일 아침 굽는 빵 · 픽업 주문")
    );
    assert!(prev.live);
    assert!(prev.has_safe_url());

    let toggles: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_toggle_1",
        "status": "open",
        "content": {
            "kind": "toggle_group",
            "componentType": "toggle_group",
            "title": "내 루틴",
            "payload": {
                "toggles": [
                    { "id": "t1", "label": "아침 브리핑", "schedule": "평일 08:30", "enabled": true },
                    { "id": "t2", "label": "주간 보고", "schedule": "매주 월 09:00", "enabled": false }
                ]
            }
        }
    }))
    .unwrap();
    assert_eq!(toggles.kind, GenUiKind::ToggleGroup);
    assert!(toggles.is_policy_allowed());
    let toggle_items = toggles.toggles();
    assert_eq!(toggle_items.len(), 2);
    assert_eq!(toggle_items[0].schedule, "평일 08:30");
    assert!(toggle_items[0].enabled);
    assert!(!toggle_items[1].enabled);

    let breakdown: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_breakdown_1",
        "status": "open",
        "content": {
            "kind": "breakdown",
            "componentType": "breakdown",
            "title": "주간 지출",
            "currency": "₩",
            "totalLabel": "총 지출",
            "max": 100000,
            "items": [
                { "id": "coffee", "label": "커피", "amount": 18000 },
                { "id": "lunch", "label": "점심", "amount": 42000 }
            ]
        }
    }))
    .unwrap();
    assert_eq!(breakdown.kind, GenUiKind::Breakdown);
    assert!(breakdown.is_policy_allowed());
    let bd = breakdown.breakdown();
    assert_eq!(bd.items.len(), 2);
    assert_eq!(bd.total(), 60000.0);
    assert_eq!(bd.format_amount(60000.0), "₩60,000");
    assert_eq!(bd.effective_total_label(), "총 지출");
}

#[tokio::test]
async fn list_and_submit_bot_genui_round_trip_matches_server_routes() {
    let state = Arc::new(Mutex::new(MockGenUiServerState::default()));
    let base_url = spawn_mock_genui_http_server(state.clone()).await;
    let client = DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).unwrap()).unwrap();

    let blocks = client.list_bot_genui("bot-research").await.unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].block_id, "gen_0123456789abcdef0123");
    assert_eq!(blocks[0].bot_id, "bot-research");
    assert_eq!(blocks[0].kind, GenUiKind::Form);
    assert_eq!(blocks[1].kind, GenUiKind::ProgressGroup);

    let submit = client
        .submit_bot_genui(
            "bot-research",
            "gen_0123456789abcdef0123",
            json!({ "name": "써니 베이커리", "about": "매일 아침 굽는 빵" }),
        )
        .await
        .unwrap();
    assert!(submit.ok);
    assert_eq!(submit.block_id, "gen_0123456789abcdef0123");
    assert_eq!(submit.approval_id, "apr-genui-99");
    assert_eq!(submit.card_id, "apr:apr-genui-99");
    assert_eq!(submit.status, "submitted");
    assert_eq!(submit.action_class.as_deref(), Some("write_external"));
    assert_eq!(submit.policy_epoch, Some(4));

    let reqs = state.lock().await.requests.clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].target, "/api/bots/bot-research/genui");
    assert_eq!(
        reqs[0].auth.as_deref(),
        Some(format!("Bearer {TEST_TOKEN}").as_str())
    );
    assert_eq!(reqs[1].method, "POST");
    assert_eq!(
        reqs[1].target,
        "/api/bots/bot-research/genui/gen_0123456789abcdef0123/submit"
    );
    assert_eq!(
        reqs[1].body,
        Some(json!({
            "values": {
                "name": "써니 베이커리",
                "about": "매일 아침 굽는 빵"
            }
        }))
    );

    let bad_values = client
        .submit_bot_genui("bot-research", "gen_1", json!(["not-an-object"]))
        .await;
    assert!(matches!(bad_values, Err(DeskError::InvalidConfig(_))));

    let bad_bot = client.list_bot_genui("..").await;
    assert!(matches!(bad_bot, Err(DeskError::InvalidConfig(_))));

    state.lock().await.force_status = Some((
        409,
        json!({ "error": { "code": "E_ESTOP", "message": "E-Stop active" } }),
    ));
    let estop_err = client
        .submit_bot_genui("bot-research", "gen_0123456789abcdef0123", json!({}))
        .await;
    assert!(matches!(
        estop_err,
        Err(DeskError::HttpStatus { status: 409, .. })
    ));
}

#[test]
fn parses_bot_genui_ws_event_and_ignores_other_bot_events() {
    let raw = json!({
        "type": "bot.genui_block",
        "payload": {
            "blockId": "gen_ws_42",
            "botId": "bot-studio",
            "runId": "run-77",
            "status": "open",
            "content": {
                "kind": "choice_list",
                "title": "형식을 골라 주세요",
                "options": [
                    { "id": "a", "title": "카드뉴스 5장", "subtitle": "SNS용", "selected": true }
                ]
            },
            "updatedAt": "2026-11-26T15:30:00.000Z"
        },
        "ts": "2026-11-26T15:30:00.000Z"
    });
    let parsed = parse_bot_genui_ws_event(&raw).expect("should parse bot.genui_block");
    assert_eq!(parsed.bot_id, "bot-studio");
    assert_eq!(parsed.block_id, "gen_ws_42");
    assert_eq!(parsed.run_id.as_deref(), Some("run-77"));

    let block = parsed.to_block();
    assert_eq!(block.kind, GenUiKind::ChoiceList);
    assert_eq!(block.title, "형식을 골라 주세요");
    assert_eq!(block.options().len(), 1);

    let other = json!({
        "type": "bot.status_changed",
        "payload": { "botId": "bot-studio", "state": "RUNNING" }
    });
    assert!(parse_bot_genui_ws_event(&other).is_none());
}

#[tokio::test]
async fn realtime_client_emits_bot_genui_block_notice_on_ws_bot_event() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let mut reader = BufReader::new(stream);
        let mut req_line = String::new();
        let _ = reader.read_line(&mut req_line).await;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" || line == "\n"
            {
                break;
            }
        }
        let mut stream = reader.into_inner();
        let _ = write_json(
            &mut stream,
            200,
            &json!({
                "seq": 1,
                "serverVersion": "test",
                "generatedAt": "2026-11-26T15:00:00.000Z",
                "projects": [],
                "sessions": [],
                "inbox": [],
                "runner": { "state": "connected", "providers": [] },
                "runners": []
            }),
        )
        .await;

        let Ok((ws_tcp, _)) = listener.accept().await else {
            return;
        };
        let Ok(mut ws) = accept_async(ws_tcp).await else {
            return;
        };
        let _ = ws
            .send(Message::Text(
                json!({
                    "type": "hello",
                    "protocolVersion": 1,
                    "serverVersion": "test",
                    "seq": 1
                })
                .to_string()
                .into(),
            ))
            .await;
        let _ = ws.next().await;

        let _ = ws
            .send(Message::Text(
                json!({
                    "type": "bot_event",
                    "event": {
                        "type": "bot.status_changed",
                        "payload": { "botId": "bot-1", "state": "RUNNING" },
                        "ts": "2026-11-26T15:00:01.000Z"
                    }
                })
                .to_string()
                .into(),
            ))
            .await;

        let _ = ws
            .send(Message::Text(
                json!({
                    "type": "bot_event",
                    "event": {
                        "type": "bot.genui_block",
                        "payload": {
                            "blockId": "gen_live_77",
                            "botId": "bot-research",
                            "runId": "run-live-1",
                            "status": "open",
                            "content": { "kind": "form", "title": "실시간 폼" },
                            "updatedAt": "2026-11-26T15:00:02.000Z"
                        },
                        "ts": "2026-11-26T15:00:02.000Z"
                    }
                })
                .to_string()
                .into(),
            ))
            .await;

        tokio::time::sleep(Duration::from_millis(200)).await;
    });

    let client = DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).unwrap()).unwrap();
    let handle = RealtimeClient::new(client).start().await.unwrap();
    let mut notices = handle.subscribe_notices();

    let received = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match notices.recv().await {
                Ok(RealtimeNotice::BotGenUiBlock { bot_id, block_id }) => {
                    break (bot_id, block_id);
                }
                Ok(_) => continue,
                Err(err) => panic!("notice stream ended unexpectedly: {err}"),
            }
        }
    })
    .await
    .expect("timed out waiting for BotGenUiBlock notice");

    assert_eq!(received.0, "bot-research");
    assert_eq!(received.1, "gen_live_77");
    handle.shutdown().await;
}

#[tokio::test]
async fn a2ui_v1_surface_deserialization_and_action_submit_round_trip() {
    assert_eq!(A2UI_SPEC_VERSION, "1.0");
    assert!(A2UI_ALLOWED_COMPONENTS.contains(&"ProgressBar"));
    assert!(A2UI_ALLOWED_COMPONENTS.contains(&"Breakdown"));
    assert!(A2UI_ALLOWED_COMPONENTS.contains(&"Code"));
    assert!(A2UI_ALLOWED_COMPONENTS.contains(&"Markdown"));
    assert_eq!(
        A2UI_PRIVACY_REJECTED_COMPONENTS,
        ["Map", "Favicon", "LinkCard", "Citation"]
    );
    assert_eq!(
        A2UI_REJECTED_CATALOG_COMPONENTS,
        ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"]
    );

    let state = Arc::new(Mutex::new(MockGenUiServerState::default()));
    let base_url = spawn_mock_genui_http_server(state.clone()).await;
    let client = DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).unwrap()).unwrap();

    let mut ctx = serde_json::Map::new();
    ctx.insert("name".to_string(), json!("써니 베이커리"));
    let action = A2UiActionPayload::new(
        "genui.submit",
        "gen_0123456789abcdef0123",
        "submit_btn",
        ctx,
    );
    let submit = client
        .submit_bot_genui_action(
            "bot-research",
            "gen_0123456789abcdef0123",
            action,
            Some(json!({ "name": "써니 베이커리" })),
        )
        .await
        .unwrap();
    assert!(submit.ok);
    assert_eq!(submit.approval_id, "apr-genui-99");

    let reqs = state.lock().await.requests.clone();
    let body = reqs.last().and_then(|r| r.body.as_ref()).unwrap();
    assert_eq!(body["action"]["name"], "genui.submit");
    assert_eq!(body["action"]["event"]["name"], "genui.submit");

    let spoof = A2UiActionPayload::new(
        "approve",
        "gen_0123456789abcdef0123",
        "submit_btn",
        serde_json::Map::new(),
    );
    let err = client
        .submit_bot_genui_action("bot-research", "gen_0123456789abcdef0123", spoof, None)
        .await;
    assert!(matches!(err, Err(DeskError::InvalidConfig(_))));
}

#[tokio::test]
async fn typed_numeric_form_and_breakdown_submit_round_trip_and_privacy_guard() {
    let state = Arc::new(Mutex::new(MockGenUiServerState::default()));
    let base_url = spawn_mock_genui_http_server(state.clone()).await;
    let client = DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).unwrap()).unwrap();

    let numeric_form: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_0123456789abcdef0123",
        "botId": "bot-research",
        "status": "open",
        "content": {
            "surfaceId": "gen_0123456789abcdef0123",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t", "qty", "ratio", "label"] },
                { "id": "t", "component": "Text", "text": "수치 폼" },
                { "id": "qty", "component": "TextField", "label": "수량", "type": "integer", "value": "5" },
                { "id": "ratio", "component": "TextField", "label": "비율", "type": "decimal", "value": "0.75" },
                { "id": "label", "component": "TextField", "label": "비고", "value": "정상" }
            ],
            "dataModel": {}
        }
    }))
    .unwrap();

    let mut form_values = numeric_form.default_form_values();
    form_values.insert("qty".to_string(), "12".to_string());
    let submit = client
        .submit_bot_genui_typed("bot-research", &numeric_form, &form_values)
        .await
        .unwrap();
    assert!(submit.ok);

    let reqs = state.lock().await.requests.clone();
    let last_body = reqs.last().and_then(|r| r.body.as_ref()).unwrap();
    assert_eq!(
        last_body,
        &json!({
            "values": {
                "qty": 12,
                "ratio": 0.75,
                "label": "정상"
            }
        })
    );

    let breakdown_block: GenUiBlock = serde_json::from_value(json!({
        "blockId": "gen_0123456789abcdef0123",
        "botId": "bot-research",
        "status": "open",
        "content": {
            "surfaceId": "gen_0123456789abcdef0123",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "bd" },
                {
                    "id": "bd",
                    "component": "Breakdown",
                    "title": "예산",
                    "currency": "USD",
                    "items": [
                        { "id": "compute", "label": "연산", "amount": 250 },
                        { "id": "storage", "label": "저장", "amount": 50 }
                    ]
                }
            ],
            "dataModel": {}
        }
    }))
    .unwrap();
    let mut bd_values = HashMap::new();
    bd_values.insert("compute".to_string(), "300".to_string());
    bd_values.insert("storage".to_string(), "50".to_string());
    let bd_submit = client
        .submit_bot_genui_typed("bot-research", &breakdown_block, &bd_values)
        .await
        .unwrap();
    assert!(bd_submit.ok);
    let reqs = state.lock().await.requests.clone();
    let bd_body = reqs.last().and_then(|r| r.body.as_ref()).unwrap();
    assert_eq!(
        bd_body,
        &json!({
            "values": {
                "compute": 300,
                "storage": 50,
                "total": 350
            }
        })
    );

    for comp in A2UI_PRIVACY_REJECTED_COMPONENTS {
        let surface = json!({
            "surfaceId": format!("priv_{comp}"),
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "n" },
                { "id": "n", "component": comp, "text": "차단된 컴포넌트" }
            ],
            "dataModel": {}
        });
        assert!(validate_and_classify_a2ui_surface(&surface).is_err());
    }
}

fn build_nested_not(depth: usize) -> Value {
    let mut expr = json!(true);
    for _ in 0..depth {
        expr = json!({ "@call": "not", "args": { "value": expr } });
    }
    expr
}

#[test]
fn a2ui_v1_expressions_parity_security_checks_and_reactive_reevaluation() {
    let dm = json!({
        "user": { "name": "Sunny", "email": "user.name+tag@example.co.kr", "count": 3 },
        "price": 1234.5,
        "negPrice": -42.1,
        "krw": 12500,
        "flag": true,
        "empty": null,
        "meta": { "b": 1, "a": 2 },
        "tags": ["alpha", "beta"],
        "ts": "2026-03-15T01:30:00+09:00",
        "epochMs": 1773532800000i64,
        "unicode": "가나다😀",
        "tiny": 1e-7,
        "negZero": -0.0
    });

    let vectors: Vec<(Value, Value)> = vec![
        (
            json!({"@call":"formatString","args":{"value":"Hello ${/user/name} (${tier})","tier":"Pro"}}),
            json!("Hello Sunny (Pro)"),
        ),
        (
            json!({"@call":"formatString","args":{"value":"Escaped \\${/user/name} / ${/missing} / ${/flag} / ${/negZero} / ${/tiny}"}}),
            json!("Escaped ${/user/name} /  / true / 0 / 0.0000001"),
        ),
        (
            json!({"@call":"formatString","args":{"value":"${/meta}|${/tags}"}}),
            json!("{\"a\":2,\"b\":1}|[\"alpha\",\"beta\"]"),
        ),
        (
            json!({"@call":"formatString","args":{"value":"Hi ${who}","who":{"@call":"upper","args":{"value":{"@path":"/user/name"}}}}}),
            json!("Hi SUNNY"),
        ),
        (
            json!({"@call":"formatNumber","args":{"value":1234.565,"decimals":2}}),
            json!("1,234.57"),
        ),
        (
            json!({"@call":"formatNumber","args":{"value":1234.5,"decimals":0,"grouping":false}}),
            json!("1235"),
        ),
        (
            json!({"@call":"formatNumber","args":{"value":-0.001,"decimals":2}}),
            json!("0.00"),
        ),
        (
            json!({"@call":"formatNumber","args":{"value":1000000}}),
            json!("1,000,000"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":{"@path":"/price"},"currency":"USD"}}),
            json!("$1,234.50"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":{"@path":"/krw"},"currency":"KRW"}}),
            json!("₩12,500"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":99.9,"currency":"EUR"}}),
            json!("€99.90"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":10,"currency":"GBP"}}),
            json!("£10.00"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":500,"currency":"JPY"}}),
            json!("¥500"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":{"@path":"/negPrice"},"currency":"USD"}}),
            json!("-$42.10"),
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":12.345,"currency":"CAD","decimals":2}}),
            json!("CAD 12.35"),
        ),
        (
            json!({"@call":"formatDate","args":{"value":"2026-03-15"}}),
            json!("2026-03-15"),
        ),
        (
            json!({"@call":"formatDate","args":{"value":"0050-01-01"}}),
            json!("0050-01-01"),
        ),
        (
            json!({"@call":"formatDate","args":{"value":{"@path":"/ts"},"format":"datetime"}}),
            json!("2026-03-14 16:30"),
        ),
        (
            json!({"@call":"formatDate","args":{"value":"2024-02-29T23:59:59Z","format":"iso"}}),
            json!("2024-02-29T23:59:59Z"),
        ),
        (
            json!({"@call":"formatDate","args":{"value":{"@path":"/epochMs"},"format":"yyyy/MM/dd 100%"}}),
            json!("2026/03/15 100%"),
        ),
        (
            json!({"@call":"formatDate","args":{"value":"2026-03-15T08:05:09Z","format":"time"}}),
            json!("08:05"),
        ),
        (
            json!({"@call":"upper","args":{"value":"abc-123"}}),
            json!("ABC-123"),
        ),
        (
            json!({"@call":"lower","args":{"value":"AbC"}}),
            json!("abc"),
        ),
        (
            json!({"@call":"trim","args":{"value":"  hello  "}}),
            json!("hello"),
        ),
        (
            json!({"@call":"pluralize","args":{"count":0,"zero":"none","one":"{count} item","other":"{count} items"}}),
            json!("none"),
        ),
        (
            json!({"@call":"pluralize","args":{"count":1,"zero":"none","one":"{count} item","other":"{count} items"}}),
            json!("1 item"),
        ),
        (
            json!({"@call":"pluralize","args":{"count":{"@path":"/user/count"},"one":"{count} item","other":"{count} items"}}),
            json!("3 items"),
        ),
        (
            json!({"@call":"required","args":{"value":" ok "}}),
            json!(true),
        ),
        (
            json!({"@call":"required","args":{"value":"   "}}),
            json!(false),
        ),
        (json!({"@call":"required","args":{"value":0}}), json!(true)),
        (
            json!({"@call":"required","args":{"value":false}}),
            json!(false),
        ),
        (
            json!({"@call":"required","args":{"value":{"@path":"/empty"}}}),
            json!(false),
        ),
        (
            json!({"@call":"required","args":{"value":{"@path":"/tags"}}}),
            json!(true),
        ),
        (
            json!({"@call":"length","args":{"value":{"@path":"/unicode"},"min":4,"max":4}}),
            json!(true),
        ),
        (
            json!({"@call":"length","args":{"value":{"@path":"/tags"},"min":2,"max":3}}),
            json!(true),
        ),
        (
            json!({"@call":"length","args":{"value":{"@path":"/empty"},"min":1}}),
            json!(false),
        ),
        (
            json!({"@call":"regex","args":{"value":"order_42","pattern":"^[a-z0-9_]+$"}}),
            json!(true),
        ),
        (
            json!({"@call":"regex","args":{"value":"Order!","pattern":"^[a-z0-9_]+$"}}),
            json!(false),
        ),
        (
            json!({"@call":"regex","args":{"value":"foo","pattern":"^(foo|bar)?$"}}),
            json!(true),
        ),
        (
            json!({"@call":"regex","args":{"value":"\\1","pattern":"^\\\\1$"}}),
            json!(true),
        ),
        (
            json!({"@call":"email","args":{"value":{"@path":"/user/email"}}}),
            json!(true),
        ),
        (
            json!({"@call":"email","args":{"value":"a..b@example.com"}}),
            json!(false),
        ),
        (
            json!({"@call":"email","args":{"value":".lead@example.com"}}),
            json!(false),
        ),
        (
            json!({"@call":"numeric","args":{"value":" 42.5 ","min":10,"max":50}}),
            json!(true),
        ),
        (
            json!({"@call":"numeric","args":{"value":"42.5","integer":true}}),
            json!(false),
        ),
        (
            json!({"@call":"numeric","args":{"value":42,"integer":true,"min":42,"max":42}}),
            json!(true),
        ),
        (
            json!({"@call":"numeric","args":{"value":"abc"}}),
            json!(false),
        ),
        (
            json!({"@call":"and","args":{"values":[true,{"@call":"gt","args":{"a":5,"b":3}}]}}),
            json!(true),
        ),
        (
            json!({"@call":"or","args":{"values":[false,{"@call":"lte","args":{"left":3,"right":3}}]}}),
            json!(true),
        ),
        (json!({"@call":"not","args":{"value":false}}), json!(true)),
        (json!({"@call":"eq","args":{"a":1,"b":1.0}}), json!(true)),
        (
            json!({"@call":"eq","args":{"left":{"b":1,"a":2},"right":{"a":2,"b":1}}}),
            json!(true),
        ),
        (
            json!({"@call":"eq","args":{"a":{"@path":"/missing"},"b":null}}),
            json!(true),
        ),
        (json!({"@call":"neq","args":{"a":1,"b":"1"}}), json!(true)),
        (json!({"@call":"gt","args":{"a":10,"b":2}}), json!(true)),
        (json!({"@call":"gte","args":{"a":2,"b":2}}), json!(true)),
        (json!({"@call":"lt","args":{"a":1,"b":2}}), json!(true)),
        (json!({"@call":"lte","args":{"a":3,"b":2}}), json!(false)),
        (
            json!({"@call":"if","args":{"condition":{"@call":"gt","args":{"a":{"@path":"/user/count"},"b":2}},"then":"many","else":"few"}}),
            json!("many"),
        ),
        (
            json!({"@call":"if","args":{"condition":false,"then":"yes"}}),
            json!(null),
        ),
    ];

    for (expr, expected) in vectors {
        let actual =
            evaluate_a2ui_expression(&expr, &dm).unwrap_or_else(|e| panic!("failed {expr}: {e:?}"));
        assert_eq!(actual, expected, "mismatch for {expr}");
    }

    assert_eq!(A2UI_MAX_EXPR_DEPTH, 8);
    assert_eq!(
        evaluate_a2ui_expression(&build_nested_not(8), &dm).unwrap(),
        json!(true)
    );

    let bad_vectors: Vec<(Value, A2UiExpressionErrorCode)> = vec![
        (
            json!({"@call":"eval","args":{"value":"1+1"}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@call":"fetch","args":{"value":"https://example.com"}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@call":"require","args":{"value":"fs"}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@call":"constructor","args":{}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@call":"__proto__","args":{}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@call":"","args":{}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@path":"/__proto__/polluted"}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (
            json!({"@path":"/a/constructor/b"}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (
            json!({"@path":"/prototype/x"}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (
            json!({"@call":"formatString","args":{"__proto__":{"polluted":true}}}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (
            json!({"@call":"formatString","args":{"value":"${/__proto__/x}"}}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (
            json!({"@call":"formatString","args":{"value":"${constructor}"}}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (
            json!({"@call":"if","args":{"condition":true,"then":"ok","else":{"@call":"eval","args":{}}}}),
            A2UiExpressionErrorCode::UnregisteredFunction,
        ),
        (
            json!({"@call":"if","args":{"condition":true,"then":"ok","else":{"@call":"formatString","args":{"value":"${/__proto__/x}"}}}}),
            A2UiExpressionErrorCode::UnsafePath,
        ),
        (build_nested_not(9), A2UiExpressionErrorCode::DepthExceeded),
        (
            json!({"@path":"/user/name","@call":"upper"}),
            A2UiExpressionErrorCode::InvalidExpression,
        ),
        (
            json!({"@call":"regex","args":{"value":"aaaaaaaaaaaaaaaaaaaaaaaaaaaa!","pattern":"(a+)+$"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"aaaaaaaaaaaaaaaaaaaaaaaaaaaa!","pattern":"([a-z]+)*b"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"aaaaaaaaaaaaaaaaaaaaaaaaaaaa!","pattern":"(a|aa)+$"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"aaaa","pattern":"(a{2,5}){2,5}"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"aaaa","pattern":"a{99}"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"aaaa","pattern":"a{5,2}"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"aa","pattern":"(a)\\1"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"ab","pattern":"(?=a)ab"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"a","pattern":"[]"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"a","pattern":"a++"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"a","pattern":"a+?"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"regex","args":{"value":"a","pattern":"a".repeat(129)}}),
            A2UiExpressionErrorCode::SizeLimitExceeded,
        ),
        (
            json!({"@call":"regex","args":{"value":"a".repeat(513),"pattern":"^a+$"}}),
            A2UiExpressionErrorCode::SizeLimitExceeded,
        ),
        (
            json!({"@call":"upper","args":{"value":"a".repeat(4097)}}),
            A2UiExpressionErrorCode::SizeLimitExceeded,
        ),
        (
            json!({"@call":"formatString","args":{"value":"${/a}".repeat(65)}}),
            A2UiExpressionErrorCode::SizeLimitExceeded,
        ),
        (
            json!({"@call":"formatNumber","args":{"value":2e15}}),
            A2UiExpressionErrorCode::SizeLimitExceeded,
        ),
        (
            json!({"@call":"formatDate","args":{"value":"2026-02-30"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"formatCurrency","args":{"value":10,"currency":"usd"}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"formatNumber","args":{"value":10,"decimals":null}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"length","args":{"value":"abc","min":5,"max":2}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"numeric","args":{"value":5,"min":10,"max":2}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"and","args":{"values":[false,123]}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"if","args":{"condition":"not-bool","then":1}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
        (
            json!({"@call":"upper","args":{"value":"hi","extra":true}}),
            A2UiExpressionErrorCode::InvalidArgs,
        ),
    ];

    for (expr, expected_code) in bad_vectors {
        let err = evaluate_a2ui_expression(&expr, &dm)
            .expect_err(&format!("expected failure for {expr}"));
        assert_eq!(err.code, expected_code, "wrong error code for {expr}");
    }

    let too_many_checks = Value::Array(
        (0..33)
            .map(|_| json!({"condition":true,"message":"m"}))
            .collect(),
    );
    assert_eq!(
        evaluate_a2ui_checks(Some(&too_many_checks), &dm)
            .unwrap_err()
            .code,
        A2UiExpressionErrorCode::SizeLimitExceeded
    );

    let computed_approve = validate_and_classify_a2ui_surface(&json!({
        "surfaceId": "expr_spoof_btn",
        "root": "root",
        "components": [
            { "id": "root", "component": "Card", "child": "col" },
            { "id": "col", "component": "Column", "children": ["t", "f1", "btn"] },
            { "id": "t", "component": "Text", "text": "가게 정보" },
            { "id": "f1", "component": "TextField", "label": "이름", "value": { "@path": "/name" } },
            { "id": "btn", "component": "Button", "label": { "@call": "upper", "args": { "value": "approve" } }, "action": { "name": "submit" } }
        ],
        "dataModel": { "name": "써니" }
    }));
    assert_eq!(
        computed_approve.unwrap_err().code,
        A2UiRejectionCode::AuthorityMimicry
    );

    let computed_secret = validate_and_classify_a2ui_surface(&json!({
        "surfaceId": "expr_secret_field",
        "root": "root",
        "components": [
            { "id": "root", "component": "Card", "child": "col" },
            { "id": "col", "component": "Column", "children": ["t", "f1"] },
            { "id": "t", "component": "Text", "text": "입력" },
            { "id": "f1", "component": "TextField", "label": { "@call": "formatString", "args": { "value": "${/lbl}" } }, "value": { "@path": "/v" } }
        ],
        "dataModel": { "lbl": "비밀번호", "v": "" }
    }));
    assert_eq!(
        computed_secret.unwrap_err().code,
        A2UiRejectionCode::SecretFieldForbidden
    );

    let bad_expr_surface = validate_and_classify_a2ui_surface(&json!({
        "surfaceId": "expr_invalid",
        "root": "root",
        "components": [
            { "id": "root", "component": "Card", "child": "col" },
            { "id": "col", "component": "Column", "children": ["t", "f1"] },
            { "id": "t", "component": "Text", "text": { "@call": "eval", "args": { "value": "1" } } },
            { "id": "f1", "component": "TextField", "label": "메모", "value": { "@path": "/m" } }
        ],
        "dataModel": { "m": "" }
    }));
    assert_eq!(
        bad_expr_surface.unwrap_err().code,
        A2UiRejectionCode::InvalidExpression
    );

    let (surface, block) = validate_and_classify_a2ui_surface(&json!({
        "surfaceId": "expr_reactive",
        "root": "root",
        "components": [
            { "id": "root", "component": "Card", "child": "col" },
            { "id": "col", "component": "Column", "children": ["t", "email", "btn"] },
            { "id": "t", "component": "Text", "text": { "@call": "formatString", "args": { "value": "주문: ${/shop}" } } },
            {
                "id": "email",
                "component": "TextField",
                "label": "이메일",
                "value": { "@path": "/email" },
                "@checks": [
                    {
                        "condition": { "@call": "email", "args": { "value": { "@path": "/email" } } },
                        "message": { "@call": "formatString", "args": { "value": "잘못된 이메일: ${/email}" } }
                    }
                ]
            },
            { "id": "btn", "component": "Button", "label": "보내기", "action": { "name": "submit" } }
        ],
        "dataModel": { "shop": "써니", "email": "bad" }
    }))
    .unwrap();
    assert_eq!(block.title, "주문: 써니");
    let chk_fail = evaluate_a2ui_checks(
        surface.components[3].props.get("@checks"),
        &surface.data_model,
    )
    .unwrap();
    assert!(!chk_fail.valid);
    assert_eq!(chk_fail.failures[0].message, "잘못된 이메일: bad");

    let (updated_surface, updated_block) = reevaluate_a2ui_surface(
        &surface,
        json!({ "shop": "베이커리", "email": "ok@example.com" }),
    )
    .unwrap();
    assert_eq!(updated_block.title, "주문: 베이커리");
    let chk_pass = evaluate_a2ui_checks(
        updated_surface.components[3].props.get("@checks"),
        &updated_surface.data_model,
    )
    .unwrap();
    assert!(chk_pass.valid);
    assert!(chk_pass.failures.is_empty());
}

#[test]
fn genui_submit_response_accepts_numeric_epoch_ms_expires_at() {
    let parsed: desk_protocol::GenUiSubmitResponse = serde_json::from_value(json!({
        "blockId": "blk-epoch",
        "approvalId": "apr-1",
        "cardId": "apr:apr-1",
        "runId": "run-1",
        "actionClass": "write_external",
        "payloadSha256": "abcd",
        "policyEpoch": 1,
        "expiresAt": 1796659549939i64
    }))
    .expect("decode numeric expiresAt");
    assert_eq!(parsed.expires_at.as_deref(), Some("1796659549939"));
}

#[test]
fn fence_extraction_matches_shared_fixture() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../design/fixtures/decision-cards/core-a2ui/02-fence-extraction.json");
    let raw = std::fs::read_to_string(&path).expect("read fence fixture");
    let fixture: serde_json::Value = serde_json::from_str(&raw).expect("parse fence fixture");
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let text = case["text"].as_str().expect("case text");
        let (fences, remaining) = desk_protocol::extract_target_fences(text);
        let expected = &case["expected"];
        let expected_fences = expected["fences"].as_array().expect("fences");
        assert_eq!(fences.len(), expected_fences.len(), "{id}: fence count");
        for (actual, want) in fences.iter().zip(expected_fences) {
            assert_eq!(
                actual.index as u64,
                want["index"].as_u64().unwrap(),
                "{id}: index"
            );
            assert_eq!(actual.json, want["json"].as_str().unwrap(), "{id}: json");
        }
        assert_eq!(
            remaining,
            expected["textWithoutTargetFences"].as_str().unwrap(),
            "{id}: remaining text"
        );
    }
}

#[test]
fn option_name_rule_prefers_title_then_label_then_id() {
    let block: desk_protocol::GenUiBlock = serde_json::from_value(serde_json::json!({
        "blockId": "b",
        "botId": "",
        "status": "open",
        "content": {
            "kind": "choice_list",
            "options": [
                {"id": "both", "title": "제목", "label": "라벨", "subtitle": "부제", "detail": "상세"},
                {"id": "label-only", "label": "라벨만", "detail": "상세만"},
                {"id": "blank-title", "title": "  ", "label": "라벨"},
                {"id": "id-only"}
            ]
        }
    }))
    .expect("block");
    let options = block.options();
    let names: Vec<(&str, &str)> = options
        .iter()
        .map(|o| (o.title.as_str(), o.subtitle.as_str()))
        .collect();
    assert_eq!(
        names,
        vec![
            ("제목", "부제"),
            ("라벨만", "상세만"),
            ("라벨", ""),
            ("id-only", ""),
        ]
    );
}

#[test]
fn core_block_with_odd_root_scalars_still_builds_a_card_with_its_stored_decision_data() {
    let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(json!({
        "blockId": "x",
        "fenceIndex": 0,
        "block": {
            "kind": "choice_list",
            "title": "T",
            "subtitle": {"x": 1},
            "content": {
                "options": [{"id": "a", "title": "A"}, {"id": "b", "label": "B"}],
                "unverified": [{"text": "없는 파일", "origin": "host", "code": "file_not_found", "optionId": "a", "field": "pros"}]
            }
        }
    }))
    .expect("entry");
    let block = entry.to_genui_block("item:a2ui:0").expect("block");
    assert_eq!(block.kind, desk_protocol::GenUiKind::ChoiceList);
    assert_eq!(block.block_id, "item:a2ui:0");
    assert_eq!(block.options().len(), 2);
    assert_eq!(block.decision_evidence().unverified.len(), 1);
}

#[test]
fn core_block_ignores_model_root_a2ui_keys_and_nested_kind() {
    let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(json!({
        "blockId": "x",
        "fenceIndex": 0,
        "block": {
            "kind": "choice_list",
            "a2ui": null,
            "components": 7,
            "messages": "x",
            "content": {
                "kind": "form",
                "options": [{"id": "a", "title": "A"}]
            }
        }
    }))
    .expect("entry");
    let block = entry.to_genui_block("item:a2ui:0").expect("block");
    assert_eq!(block.kind, desk_protocol::GenUiKind::ChoiceList);
    assert_eq!(block.options().len(), 1);
    let content = block
        .content
        .as_ref()
        .and_then(|c| c.as_object())
        .expect("content");
    for key in ["a2ui", "components", "messages"] {
        assert!(!content.contains_key(key), "{key}");
    }
}

#[test]
fn options_without_id_are_skipped() {
    let block: desk_protocol::GenUiBlock = serde_json::from_value(json!({
        "blockId": "b",
        "botId": "",
        "status": "open",
        "content": {
            "kind": "choice_list",
            "options": [
                {"title": "id 없음"},
                {"id": "  ", "title": "공백 id"},
                {"id": "ok", "title": "정상"}
            ]
        }
    }))
    .expect("block");
    let ids: Vec<String> = block.options().into_iter().map(|o| o.id).collect();
    assert_eq!(ids, vec!["ok".to_string()]);
}

#[test]
fn option_id_is_trimmed_and_used_as_title_fallback() {
    let block: desk_protocol::GenUiBlock = serde_json::from_value(json!({
        "blockId": "b",
        "botId": "",
        "status": "open",
        "content": {"kind": "choice_list", "options": [{"id": " a "}]}
    }))
    .expect("block");
    let options = block.options();
    assert_eq!(options[0].id, "a");
    assert_eq!(options[0].title, "a");
}

#[test]
fn form_block_keeps_root_a2ui_key() {
    let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(json!({
        "blockId": "x",
        "fenceIndex": 0,
        "block": {"kind": "form", "a2ui": {"keep": true}, "fields": []}
    }))
    .expect("entry");
    let block = entry.to_genui_block("item:a2ui:0").expect("block");
    let content = block
        .content
        .as_ref()
        .and_then(|c| c.as_object())
        .expect("content");
    assert!(content.contains_key("a2ui"));
}

#[test]
fn room_card_evidence_carries_grounding_skipped() {
    let card: desk_protocol::RoomOwnerCard = serde_json::from_value(json!({
        "cardId": "c",
        "kind": "action_proposal",
        "roomId": "r",
        "reason": "x",
        "status": "pending",
        "optionsJson": r#"[{"optionId":"o","actionKind":"dismiss","label":"닫기"}]"#,
        "evidenceJson": {"groundingSkipped": 3}
    }))
    .expect("card");
    assert_eq!(card.parsed_evidence().grounding_skipped, 3);
}

#[test]
fn id_only_option_title_uses_cleaned_id() {
    let block: desk_protocol::GenUiBlock = serde_json::from_value(json!({
        "blockId": "b",
        "botId": "",
        "status": "open",
        "content": {"kind": "choice_list", "options": [{"id": "\u{202e}ab\u{7}"}]}
    }))
    .expect("block");
    assert_eq!(block.options()[0].title, "ab");
}

fn room_card_with_evidence(evidence: serde_json::Value) -> desk_protocol::RoomOwnerCard {
    serde_json::from_value(json!({
        "cardId": "c",
        "kind": "action_proposal",
        "roomId": "r",
        "reason": "x",
        "status": "pending",
        "optionsJson": r#"[{"optionId":"o","actionKind":"dismiss","label":"닫기"}]"#,
        "evidenceJson": evidence
    }))
    .expect("card")
}

#[test]
fn room_card_grounding_skipped_only_is_present_and_zero_is_missing_evidence() {
    assert_eq!(
        room_card_with_evidence(json!({"groundingSkipped": 3})).evidence_state(),
        desk_protocol::RoomCardEvidenceState::Present
    );
    assert_eq!(
        room_card_with_evidence(json!({"groundingSkipped": 0})).evidence_state(),
        desk_protocol::RoomCardEvidenceState::MissingEvidence
    );
}

const OFFICIAL_EXPRESS_SAMPLE: &str = r#"
<a2ui>
  $/flight/number = "NH 105"
  $/flight/gate = "B12"
  $/flight/legs = [
    ["ICN", "NRT"],
    ["NRT", "SFO"]
  ]
  $/flight/meta = {
    carrier: "ANA",
    "cabin-class": "economy",
    tags: ["on_time", "direct"],
    metrics: { seatsLeft: 4, boarding: true, note: null }
  }
  $/selected = ""
  header = Text($/flight/number, "h2")
  root = Card(
    Column([
      header,
      Text($/flight/gate, _, "bold"),
      ChoicePicker(
        [
          { id: "window", label: "Window" },
          { id: "aisle", label: "Aisle" }
        ],
        $/selected,
        "Seat preference"
      ),
      Button(
        Text("Board now"),
        action=Event("check_in", {
          flight: $/flight/number,
          seat: $/selected,
          legs: [["ICN", "NRT"], ["NRT", "SFO"]],
          meta: { source: "inline_card", nested: { ok: true } }
        }),
        enabled=?required($/selected)
      )
    ])
  )
</a2ui>
"#;

fn collect_binding_nodes(value: &Value, out: &mut Vec<Value>) {
    match value {
        Value::Object(map) if map.contains_key("@call") || map.contains_key("@path") => {
            out.push(value.clone());
        }
        Value::Object(map) => map.values().for_each(|v| collect_binding_nodes(v, out)),
        Value::Array(items) => items.iter().for_each(|v| collect_binding_nodes(v, out)),
        _ => {}
    }
}

fn assert_same_evaluation(expr: &Value, dm: &Value) {
    let server = af_protocol::evaluate_a2ui_expression(expr, dm);
    let gpui = evaluate_a2ui_expression(expr, dm);
    match (server, gpui) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "value mismatch for {expr}"),
        (Err(_), Err(_)) => {}
        (a, b) => panic!("server/gpui disagree for {expr}: server={a:?} gpui={b:?}"),
    }
}

#[test]
fn gpui_evaluator_matches_server_on_official_express_sample_and_grammar_edges() {
    let opts = af_protocol::A2UiCompileOptions::for_untrusted_model("flight-v1");
    let compiled = af_protocol::compile_a2ui_express(OFFICIAL_EXPRESS_SAMPLE, &opts)
        .expect("official Express sample compiles");

    let mut nodes = Vec::new();
    for component in &compiled.components {
        for prop in component.props.values() {
            collect_binding_nodes(prop, &mut nodes);
        }
    }
    assert!(
        nodes
            .iter()
            .any(|n| n.get("@call") == Some(&json!("required"))),
        "official sample must contribute the required() call"
    );
    assert!(
        nodes.iter().filter(|n| n.get("@path").is_some()).count() >= 4,
        "official sample must contribute path bindings"
    );
    for node in &nodes {
        assert_same_evaluation(node, &compiled.data_model);
    }

    let selected = json!({ "flight": compiled.data_model["flight"].clone(), "selected": "aisle" });
    for node in &nodes {
        assert_same_evaluation(node, &selected);
    }

    let dm = json!({ "x": 1 });
    let mut edges: Vec<Value> = vec![
        json!({"@call":"eq","args":{"a":[{"@path":"/x"}],"b":[1]}}),
        json!({"@call":"gt","args":{"a":"1.","b":0}}),
        json!({"@call":"numeric","args":{"value":"abc","min":5,"max":1}}),
        json!({"@call":"numeric","args":{"value":"abc","min":1,"max":5}}),
        json!({"@call":"formatDate","args":{"value":"2026-12-13"}}),
        json!({"@call":"formatString","args":{"value":"${bad name}"}}),
        json!({"@call":"length","args":{"value":(0..33).collect::<Vec<i32>>(),"min":1}}),
    ];
    for literal in ["1.5", ".5", "+2", "1e3"] {
        edges.push(json!({"@call":"gt","args":{"a":literal,"b":0}}));
    }
    for bad in ["+202-+5-+1", "2026-12-13T09:30.5Z", "2026-1 -13"] {
        edges.push(json!({"@call":"formatDate","args":{"value":bad}}));
    }
    for edge in &edges {
        assert_same_evaluation(edge, &dm);
    }
}
