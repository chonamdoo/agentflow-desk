use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use desk_protocol::{
    AfState, AppliedEvent, CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableReason, ConnectionState, DeskClient, DeskConfig, HostDeploymentKind,
    McpMarketplaceCatalogResponse, McpMarketplaceHostKind, McpMarketplaceInstallsResponse, Project,
    ProviderAccountsListResponse, ProviderInfo, RawEventEnvelope, RealtimeClient, RealtimeNotice,
    RealtimeOptions, RunnerConnectionStatus, RunnerState, Session, SessionStatus, Snapshot,
    WsServerMessage, apply_domain_event, classify_realtime_event_notices, is_capability_available,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

const TEST_TOKEN: &str = "realtime-regression-token";

fn sample_project(id: &str, name: &str) -> Project {
    Project {
        id: id.to_string(),
        name: name.to_string(),
        slug: id.to_string(),
        path: format!("/tmp/{id}"),
        is_git_repo: true,
        project_mode: None,
        code_scope_globs: Vec::new(),
        default_branch: Some("main".to_string()),
        default_provider: Some("claude".to_string()),
        default_model: None,
        default_effort: None,
        default_accounts: Default::default(),
        autonomy: None,
        autonomy_mode: "assisted".to_string(),
        factory_limits: None,
        pinned: false,
        sort_order: 0,
        kind: "local".to_string(),
        github: None,
        archived_at: None,
        kill_switch: false,
        created_at: "2026-11-29T00:00:00.000Z".to_string(),
        updated_at: "2026-11-29T00:00:00.000Z".to_string(),
    }
}

fn sample_session(id: &str, project_id: Option<&str>, role: &str, provider: &str) -> Session {
    Session {
        id: id.to_string(),
        project_id: project_id.map(str::to_string),
        role: role.to_string(),
        session_mode: None,
        parent_session_id: None,
        purpose: "Regression test session".to_string(),
        work_key: None,
        scope: None,
        title: Some(format!("Session {id}")),
        provider: provider.to_string(),
        model: None,
        effort: None,
        service_tier: None,
        account_id: None,
        host_login_in_use: None,
        autonomy: Some("auto".to_string()),
        effective_autonomy: None,
        limit_resume: None,
        limit_notification: None,
        status: SessionStatus::Idle,
        cwd: "/tmp/proj-a".to_string(),
        worktree_path: None,
        branch: Some("main".to_string()),
        base_branch: Some("main".to_string()),
        runner_id: None,
        root_thread_id: None,
        forked_from: None,
        context_handoff: None,
        archived_at: None,
        pinned_at: None,
        af_run: None,
        created_at: "2026-11-29T00:00:00.000Z".to_string(),
        updated_at: "2026-11-29T00:00:00.000Z".to_string(),
        ended_at: None,
    }
}

fn sample_snapshot(seq: u64, model_id: &str, with_af: bool) -> Snapshot {
    let af = with_af.then(|| {
        serde_json::from_value::<AfState>(json!({
            "available": true,
            "projects": [{
                "id": "proj-a",
                "path": "/tmp/proj-a",
                "runs": [],
                "cards": [],
                "requests": []
            }],
            "runs": [],
            "cards": [],
            "requests": []
        }))
        .unwrap()
    });
    Snapshot {
        seq,
        server_version: "1.0.0".to_string(),
        generated_at: "2026-11-29T00:00:00.000Z".to_string(),
        settings: json!({}),
        projects: vec![sample_project("proj-a", "Alpha")],
        sessions: vec![
            sample_session("sess-orch-1", None, "orchestrator", "claude"),
            sample_session("sess-a-1", Some("proj-a"), "pm", "agy"),
        ],
        archived_session_counts: HashMap::new(),
        inbox: Vec::new(),
        automations: Vec::new(),
        scheduled: Vec::new(),
        runner: RunnerConnectionStatus {
            state: RunnerState::Connected,
            runner_id: Some("local".to_string()),
            version: Some("1.0.0".to_string()),
            last_error: None,
            responsive: Some(true),
            providers: vec![ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: json!({
                    "discoveryStatus": "live",
                    "models": [{ "id": model_id, "label": model_id, "efforts": ["medium", "high"] }]
                }),
                models: Vec::new(),
                dropped_models: None,
            }],
        },
        providers: Vec::new(),
        runners: Vec::new(),
        features: None,
        af,
        af_inbox_version: None,
        role_sessions: Some(json!({ "orchestrator": "sess-orch-1" })),
        host_mode: None,
        capabilities: None,
    }
}

fn raw_event(
    seq: u64,
    event_type: &str,
    session_id: Option<&str>,
    payload: Value,
) -> RawEventEnvelope {
    RawEventEnvelope {
        seq,
        session_id: session_id.map(str::to_string),
        event_type: event_type.to_string(),
        payload,
        ts: "2026-11-29T01:00:00.000Z".to_string(),
    }
}

#[test]
fn ws_events_classify_all_realtime_sync_notices_1_to_1() {
    let providers = raw_event(
        1,
        "providers.updated",
        None,
        json!({
            "provider": "codex",
            "status": "live",
            "modelCount": 4,
            "reason": "discovery"
        }),
    );
    assert_eq!(
        classify_realtime_event_notices(&providers),
        vec![RealtimeNotice::ProvidersUpdated {
            provider: Some("codex".to_string()),
            reason: Some("discovery".to_string()),
        }]
    );

    let schedule = raw_event(
        2,
        "schedule.updated",
        None,
        json!({
            "action": "routine_run_started",
            "botId": "bot-1",
            "routineId": "rt-9",
            "runId": "run-42"
        }),
    );
    assert_eq!(
        classify_realtime_event_notices(&schedule),
        vec![RealtimeNotice::ScheduleUpdated {
            action: Some("routine_run_started".to_string()),
            bot_id: Some("bot-1".to_string()),
            routine_id: Some("rt-9".to_string()),
        }]
    );

    let routine_created = raw_event(
        3,
        "bot.routine.created",
        None,
        json!({ "botId": "bot-1", "routineId": "rt-10" }),
    );
    assert_eq!(
        classify_realtime_event_notices(&routine_created),
        vec![
            RealtimeNotice::ScheduleUpdated {
                action: Some("bot.routine.created".to_string()),
                bot_id: Some("bot-1".to_string()),
                routine_id: Some("rt-10".to_string()),
            },
            RealtimeNotice::BotChatUpdated {
                bot_id: "bot-1".to_string(),
                conversation_id: None,
                event_type: "bot.routine.created".to_string(),
                progress: None,
            },
        ]
    );

    let af_comp = raw_event(
        4,
        "af.compositions.updated",
        None,
        json!({
            "action": "saved",
            "projectId": "proj-a",
            "compositionId": "review-flow"
        }),
    );
    assert_eq!(
        classify_realtime_event_notices(&af_comp),
        vec![RealtimeNotice::AfCompositionsUpdated {
            project_id: Some("proj-a".to_string()),
            composition_id: Some("review-flow".to_string()),
            action: Some("saved".to_string()),
        }]
    );

    let archived = raw_event(
        5,
        "session.archived",
        Some("sess-a-1"),
        json!({
            "sessionId": "sess-a-1",
            "projectId": "proj-a"
        }),
    );
    assert_eq!(
        classify_realtime_event_notices(&archived),
        vec![RealtimeNotice::SessionArchived {
            session_id: "sess-a-1".to_string(),
            project_id: Some("proj-a".to_string()),
        }]
    );

    let removed = raw_event(
        6,
        "project.removed",
        None,
        json!({ "projectId": "proj-a", "archivedAt": "2026-11-29T01:00:00.000Z" }),
    );
    assert_eq!(
        classify_realtime_event_notices(&removed),
        vec![RealtimeNotice::ProjectRemoved {
            project_id: "proj-a".to_string(),
        }]
    );

    let estop = raw_event(
        7,
        "bots.estop.updated",
        None,
        json!({ "estop": true, "active": true }),
    );
    assert_eq!(
        classify_realtime_event_notices(&estop),
        vec![RealtimeNotice::BotsEstopUpdated { active: Some(true) }]
    );

    let approval = raw_event(
        8,
        "bot.approval.created",
        None,
        json!({ "botId": "bot-1", "cardId": "card-1" }),
    );
    assert_eq!(
        classify_realtime_event_notices(&approval),
        vec![RealtimeNotice::BotApprovalsUpdated {
            bot_id: Some("bot-1".to_string()),
            event_type: "bot.approval.created".to_string(),
        }]
    );
}

#[test]
fn domain_reducer_applies_session_archived_project_removed_and_fresh_orchestrator_with_af_state() {
    let mut snap = sample_snapshot(10, "gpt-5.4", true);

    let created_proj = raw_event(
        11,
        "project.created",
        None,
        json!({ "project": sample_project("proj-b", "Beta") }),
    );
    assert_eq!(
        apply_domain_event(&mut snap, &created_proj),
        AppliedEvent::Applied
    );
    assert!(snap.projects.iter().any(|p| p.id == "proj-b"));

    let archived_sess = raw_event(
        12,
        "session.archived",
        Some("sess-a-1"),
        json!({ "sessionId": "sess-a-1", "projectId": "proj-a" }),
    );
    assert_eq!(
        apply_domain_event(&mut snap, &archived_sess),
        AppliedEvent::Applied
    );
    let sess = snap.sessions.iter().find(|s| s.id == "sess-a-1").unwrap();
    assert!(sess.archived_at.is_some());
    assert_eq!(snap.archived_session_counts.get("proj-a"), Some(&1));

    let removed_proj = raw_event(
        13,
        "project.removed",
        None,
        json!({ "projectId": "proj-a", "archivedAt": "2026-11-29T01:00:00.000Z" }),
    );
    assert_eq!(
        apply_domain_event(&mut snap, &removed_proj),
        AppliedEvent::Applied
    );
    assert!(!snap.projects.iter().any(|p| p.id == "proj-a"));
    assert!(
        !snap
            .af
            .as_ref()
            .unwrap()
            .projects
            .iter()
            .any(|p| p.id == "proj-a")
    );

    let fresh_orch = raw_event(
        14,
        "session.created",
        Some("sess-orch-2"),
        json!({ "session": sample_session("sess-orch-2", None, "orchestrator", "codex") }),
    );
    assert_eq!(
        apply_domain_event(&mut snap, &fresh_orch),
        AppliedEvent::Applied
    );
    assert_eq!(
        snap.role_sessions
            .as_ref()
            .and_then(|v| v.get("orchestrator"))
            .and_then(Value::as_str),
        Some("sess-orch-2")
    );
}

#[tokio::test]
async fn start_fresh_orchestrator_round_trips_and_returns_new_session_id() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut request_line = String::new();
        reader.read_line(&mut request_line).await.unwrap();
        let mut auth_header = None;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            if let Some((name, val)) = line.split_once(':')
                && name.eq_ignore_ascii_case("authorization")
            {
                auth_header = Some(val.trim().to_string());
            }
        }
        assert!(
            request_line.starts_with("POST /api/orchestration/orchestrator/start-fresh "),
            "unexpected request line: {request_line}"
        );
        assert_eq!(
            auth_header.as_deref(),
            Some("Bearer realtime-regression-token")
        );
        let body = serde_json::to_string(&json!({
            "session": sample_session("sess-orch-fresh", None, "orchestrator", "claude"),
            "seq": 22
        }))
        .unwrap();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();
    let fresh_id = client.start_fresh_orchestrator().await.unwrap();
    assert_eq!(fresh_id.as_deref(), Some("sess-orch-fresh"));
    server.await.unwrap();
}

#[tokio::test]
async fn realtime_handle_replace_snapshot_prevents_stale_resurrection_after_ws_event() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let send_ws_event = Arc::new(Notify::new());
    let send_ws_event_srv = send_ws_event.clone();

    let server = tokio::spawn(async move {
        let initial_body =
            serde_json::to_string(&sample_snapshot(10, "gpt-5.0-old", false)).unwrap();
        {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut req = String::new();
            reader.read_line(&mut req).await.unwrap();
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).await.unwrap();
                if h == "\r\n" || h.is_empty() {
                    break;
                }
            }
            assert!(
                req.starts_with("GET /api/snapshot "),
                "unexpected HTTP request: {req}"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                initial_body.len(),
                initial_body
            );
            socket.write_all(resp.as_bytes()).await.unwrap();
        }

        let (ws_tcp, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(ws_tcp).await.unwrap();
        let hello = json!({
            "type": "hello",
            "protocolVersion": 1,
            "serverVersion": "1.0.0",
            "seq": 10
        });
        ws.send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        let _sub = ws.next().await;

        send_ws_event_srv.notified().await;
        let event_frame = json!({
            "type": "events",
            "events": [
                {
                    "seq": 11,
                    "sessionId": null,
                    "type": "providers.updated",
                    "payload": { "provider": "codex", "reason": "discovery" },
                    "ts": "2026-11-29T01:05:00.000Z"
                }
            ]
        });
        ws.send(Message::Text(event_frame.to_string().into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        let _ = ws.close(None).await;
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();
    let handle = RealtimeClient::with_options(
        client,
        RealtimeOptions {
            heartbeat_interval: Duration::from_secs(30),
            ..RealtimeOptions::default()
        },
    )
    .start()
    .await
    .unwrap();

    let mut state_rx = handle.state();
    let mut notices = handle.subscribe_notices();

    let fresh_snap = sample_snapshot(10, "gpt-6.0-live", false);
    let replaced = handle.replace_snapshot(fresh_snap);
    assert_eq!(
        replaced.snapshot.as_ref().unwrap().runner.providers[0].capabilities["models"][0]["id"],
        "gpt-6.0-live"
    );

    send_ws_event.notify_one();

    let notice = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match notices.recv().await {
                Ok(n @ RealtimeNotice::ProvidersUpdated { .. }) => break n,
                Ok(_) => continue,
                Err(err) => panic!("notice stream ended unexpectedly: {err}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        notice,
        RealtimeNotice::ProvidersUpdated {
            provider: Some("codex".to_string()),
            reason: Some("discovery".to_string()),
        }
    );

    let after_ws = state_rx.borrow_and_update().clone();
    assert_eq!(after_ws.last_seq, 11);
    assert_eq!(
        after_ws.snapshot.as_ref().unwrap().runner.providers[0].capabilities["models"][0]["id"],
        "gpt-6.0-live",
        "subsequent WS event must never resurrect stale pre-refresh models"
    );

    handle.shutdown().await;
    server.await.unwrap();
}

#[tokio::test]
async fn replace_snapshot_for_epoch_updates_capabilities_below_last_seq_and_blocks_older_stale_snapshot()
 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let send_first_event = Arc::new(Notify::new());
    let send_first_event_srv = send_first_event.clone();
    let send_second_event = Arc::new(Notify::new());
    let send_second_event_srv = send_second_event.clone();

    let unavailable_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: BTreeMap::from([(
            CapabilityId::PersonalAssistReplyStyle.id().to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        )]),
        ..Default::default()
    };
    let available_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: BTreeMap::from([(
            CapabilityId::PersonalAssistReplyStyle.id().to_string(),
            CapabilityState::Available,
        )]),
        ..Default::default()
    };

    let mut initial = sample_snapshot(10, "gpt-5.0-old", false);
    initial.capabilities = Some(unavailable_caps.clone());
    let initial_body = serde_json::to_string(&initial).unwrap();

    let server = tokio::spawn(async move {
        {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut req = String::new();
            reader.read_line(&mut req).await.unwrap();
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).await.unwrap();
                if h == "\r\n" || h.is_empty() {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                initial_body.len(),
                initial_body
            );
            socket.write_all(resp.as_bytes()).await.unwrap();
        }

        let (ws_tcp, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(ws_tcp).await.unwrap();
        let hello = json!({
            "type": "hello",
            "protocolVersion": 1,
            "serverVersion": "1.0.0",
            "seq": 10
        });
        ws.send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        let _sub = ws.next().await;

        send_first_event_srv.notified().await;
        let first_event = json!({
            "type": "events",
            "events": [{
                "seq": 11,
                "sessionId": null,
                "type": "providers.updated",
                "payload": { "provider": "codex", "reason": "first" },
                "ts": "2026-11-29T01:05:00.000Z"
            }]
        });
        ws.send(Message::Text(first_event.to_string().into()))
            .await
            .unwrap();

        send_second_event_srv.notified().await;
        let second_event = json!({
            "type": "events",
            "events": [{
                "seq": 12,
                "sessionId": null,
                "type": "providers.updated",
                "payload": { "provider": "codex", "reason": "second" },
                "ts": "2026-11-29T01:06:00.000Z"
            }]
        });
        ws.send(Message::Text(second_event.to_string().into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        let _ = ws.close(None).await;
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();
    let handle = RealtimeClient::with_options(
        client,
        RealtimeOptions {
            heartbeat_interval: Duration::from_secs(30),
            ..RealtimeOptions::default()
        },
    )
    .start()
    .await
    .unwrap();

    let mut state_rx = handle.state();
    let mut notices = handle.subscribe_notices();

    send_first_event.notify_one();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(
                notices.recv().await,
                Ok(RealtimeNotice::ProvidersUpdated { reason: Some(r), .. }) if r == "first"
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(state_rx.borrow_and_update().last_seq, 11);

    let older_epoch = handle.begin_snapshot_fetch();
    let newer_epoch = handle.begin_snapshot_fetch();

    let mut available_snap = sample_snapshot(10, "gpt-6.0-live", false);
    available_snap.capabilities = Some(available_caps);
    let after_newer = handle.replace_snapshot_for_epoch(newer_epoch, available_snap);
    assert_eq!(after_newer.last_seq, 11);
    assert!(
        is_capability_available(
            after_newer
                .snapshot
                .as_ref()
                .and_then(|s| s.capabilities.as_ref()),
            CapabilityId::PersonalAssistReplyStyle,
        ),
        "fresh capabilities must apply even when snapshot.seq < state.last_seq"
    );

    let mut stale_unavailable_snap = sample_snapshot(11, "gpt-5.0-stale", false);
    stale_unavailable_snap.capabilities = Some(unavailable_caps);
    let after_older = handle.replace_snapshot_for_epoch(older_epoch, stale_unavailable_snap);
    assert!(
        is_capability_available(
            after_older
                .snapshot
                .as_ref()
                .and_then(|s| s.capabilities.as_ref()),
            CapabilityId::PersonalAssistReplyStyle,
        ),
        "older in-flight snapshot must not overwrite newer available capability with stale unavailable"
    );

    send_second_event.notify_one();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(
                notices.recv().await,
                Ok(RealtimeNotice::ProvidersUpdated { reason: Some(r), .. }) if r == "second"
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();

    let after_ws = state_rx.borrow_and_update().clone();
    assert_eq!(after_ws.last_seq, 12);
    assert!(
        is_capability_available(
            after_ws
                .snapshot
                .as_ref()
                .and_then(|s| s.capabilities.as_ref()),
            CapabilityId::PersonalAssistReplyStyle,
        ),
        "subsequent WS event must keep fresh available capability instead of stale unavailable"
    );

    handle.shutdown().await;
    server.await.unwrap();
}

#[tokio::test]
async fn noop_event_frame_advances_resume_seq_without_waking_state_watchers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let send_next = Arc::new(Notify::new());
    let send_next_srv = send_next.clone();
    let tool_event = |seq: u64| {
        json!({
            "seq": seq,
            "sessionId": "sess-a-1",
            "type": "agent.item.updated",
            "payload": { "itemId": format!("item-{seq}") },
            "ts": "2026-12-30T00:00:00.000Z"
        })
    };
    let mut renamed = sample_session("sess-a-1", Some("proj-a"), "pm", "agy");
    renamed.title = Some("Renamed".to_string());
    let frames = [
        json!([tool_event(11), tool_event(12)]),
        json!([{
            "seq": 13,
            "sessionId": "sess-a-1",
            "type": "session.updated",
            "payload": { "session": renamed },
            "ts": "2026-12-30T00:00:01.000Z"
        }, tool_event(14)]),
        json!([{
            "seq": 15,
            "sessionId": null,
            "type": "settings.updated",
            "payload": { "settings": { "language": "en" } },
            "ts": "2026-12-30T00:00:02.000Z"
        }]),
        json!([{
            "seq": 16,
            "sessionId": null,
            "type": "inbox.retried",
            "payload": {},
            "ts": "2026-12-30T00:00:03.000Z"
        }]),
        json!((17..=1016).map(tool_event).collect::<Vec<_>>()),
    ];

    let server = tokio::spawn(async move {
        let body = serde_json::to_string(&sample_snapshot(10, "gpt-5.0", false)).unwrap();
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        drop(socket);

        let hello = json!({
            "type": "hello",
            "protocolVersion": 1,
            "serverVersion": "1.0.0",
            "seq": 10
        });
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(tcp).await.unwrap();
        ws.send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        ws.next().await.unwrap().unwrap();
        for events in frames {
            send_next_srv.notified().await;
            let frame = json!({ "type": "events", "events": events });
            ws.send(Message::Text(frame.to_string().into()))
                .await
                .unwrap();
        }
        send_next_srv.notified().await;
        drop(ws);

        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(tcp).await.unwrap();
        ws.send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        let subscribe = ws.next().await.unwrap().unwrap();
        serde_json::from_str::<Value>(subscribe.to_text().unwrap()).unwrap()
    });

    let client =
        DeskClient::new(DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap()).unwrap();
    let handle = RealtimeClient::with_options(
        client,
        RealtimeOptions {
            initial_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(50),
            heartbeat_interval: Duration::from_secs(30),
            ..RealtimeOptions::default()
        },
    )
    .start()
    .await
    .unwrap();
    let mut state_rx = handle.state();
    let mut notices = handle.subscribe_notices();
    tokio::time::timeout(
        Duration::from_secs(3),
        state_rx.wait_for(|state| state.connection == ConnectionState::Open),
    )
    .await
    .unwrap()
    .unwrap();

    for (expected_seq, wakes) in [
        (12, false),
        (14, true),
        (15, true),
        (16, true),
        (1016, false),
    ] {
        send_next.notify_one();
        let applied_seq = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let RealtimeNotice::EventsApplied { last_seq, .. } =
                    notices.recv().await.unwrap()
                {
                    break last_seq;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(applied_seq, expected_seq);
        assert_eq!(state_rx.has_changed().unwrap(), wakes, "seq {expected_seq}");
        let state = state_rx.borrow_and_update();
        assert_eq!(state.last_seq, expected_seq);
        assert_eq!(state.snapshot.as_ref().unwrap().seq, expected_seq);
    }
    {
        let state = state_rx.borrow();
        let snapshot = state.snapshot.as_ref().unwrap();
        assert_eq!(snapshot.sessions[1].title.as_deref(), Some("Renamed"));
        assert_eq!(snapshot.settings["language"], "en");
    }

    send_next.notify_one();
    let subscribe = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(subscribe["fromSeq"], 1016);
    handle.shutdown().await;
}

#[test]
fn settings_provider_accounts_and_mcp_marketplace_wire_contracts_decode_without_error() {
    let mac_accounts: ProviderAccountsListResponse = serde_json::from_value(json!({
        "accounts": [],
        "hostKind": "local_mac",
        "isBOff": false
    }))
    .unwrap();
    assert_eq!(mac_accounts.host_kind, HostDeploymentKind::LocalMac);
    assert!(!mac_accounts.is_b_off);

    let linux_accounts: ProviderAccountsListResponse = serde_json::from_value(json!({
        "accounts": [],
        "hostKind": "local_linux"
    }))
    .unwrap();
    assert_eq!(linux_accounts.host_kind, HostDeploymentKind::LocalOther);

    let minimal_accounts: ProviderAccountsListResponse = serde_json::from_value(json!({
        "accounts": []
    }))
    .unwrap();
    assert_eq!(minimal_accounts.host_kind, HostDeploymentKind::LocalOther);

    let canonical_catalog: McpMarketplaceCatalogResponse = serde_json::from_value(json!({
        "entries": [{
            "id": "github",
            "name": "github",
            "titleKo": "GitHub",
            "summaryKo": "저장소 및 PR 도구",
            "publisher": "GitHub",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "streamable-http",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified"]
        }],
        "source": "bundled",
        "currentHostKind": "local_mac",
        "remoteUpdatedAt": null
    }))
    .unwrap();
    assert_eq!(canonical_catalog.entries.len(), 1);
    assert_eq!(canonical_catalog.entries[0].id, "github");
    assert_eq!(
        canonical_catalog.current_host_kind,
        McpMarketplaceHostKind::LocalMac
    );

    let legacy_catalog: McpMarketplaceCatalogResponse = serde_json::from_value(json!({
        "catalog": [],
        "currentHostKind": "local_linux"
    }))
    .unwrap();
    assert!(legacy_catalog.entries.is_empty());
    assert_eq!(
        legacy_catalog.current_host_kind,
        McpMarketplaceHostKind::LocalMac
    );

    let empty_catalog: McpMarketplaceCatalogResponse = serde_json::from_value(json!({})).unwrap();
    assert!(empty_catalog.entries.is_empty());

    let installs: McpMarketplaceInstallsResponse =
        serde_json::from_value(json!({ "installs": [] })).unwrap();
    assert!(installs.installs.is_empty());

    let empty_installs: McpMarketplaceInstallsResponse = serde_json::from_value(json!({})).unwrap();
    assert!(empty_installs.installs.is_empty());
}

#[test]
fn ws_events_frames_route_bot_browser_and_genui_block_with_server_shape() {
    let ts = "2026-12-22T00:00:00.000000+00:00";
    let frame = json!({
        "type": "events",
        "events": [
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.step",
                "payload": {
                    "botId": "bot-a",
                    "runId": "run-1",
                    "stepId": "step-uuid-1",
                    "kind": "click",
                    "url": "https://example.com/login",
                    "origin": "https://example.com",
                    "title": "Sign in",
                    "status": "blocked_wall",
                    "summary": "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
                    "artifactId": "shot-1",
                    "wallKind": "sign_in",
                    "at": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.screenshot",
                "payload": {
                    "botId": "bot-a",
                    "runId": "run-1",
                    "artifactId": "shot-1",
                    "url": "https://example.com/login",
                    "origin": "https://example.com",
                    "width": 1280,
                    "height": 720,
                    "redacted": true,
                    "capturedAt": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.wall",
                "payload": {
                    "botId": "bot-a",
                    "runId": "run-1",
                    "wallKind": "sign_in",
                    "url": "https://example.com/login",
                    "origin": "https://example.com",
                    "siteEtld1": "example.com",
                    "signal": "password_field",
                    "artifactId": "shot-1",
                    "message": "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
                    "at": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.genui_block",
                "payload": {
                    "blockId": "blk-tri-1",
                    "botId": "bot-b",
                    "runId": null,
                    "status": "open",
                    "content": {
                        "kind": "choice_list",
                        "title": "배포 방식 선택",
                        "triangulation": {
                            "independence": "cross_provider",
                            "outcome": "split",
                            "votes": [
                                { "source": "provider:alpha" },
                                { "source": "provider:future-provider-z" }
                            ]
                        }
                    },
                    "updatedAt": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.wall_resolved",
                "payload": {
                    "botId": "bot-a",
                    "runId": "run-1",
                    "state": "DONE",
                    "reason": "human_wall_finish"
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.step",
                "payload": {
                    "botId": "   ",
                    "stepId": "step-empty-bot",
                    "kind": "open",
                    "url": "https://example.com/",
                    "origin": "https://example.com",
                    "status": "succeeded",
                    "at": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.step",
                "payload": {
                    "botId": "bot-a",
                    "stepId": "",
                    "kind": "open",
                    "url": "https://example.com/",
                    "origin": "https://example.com",
                    "status": "succeeded",
                    "at": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.screenshot",
                "payload": {
                    "botId": "bot-a",
                    "artifactId": " ",
                    "url": "https://example.com/",
                    "origin": "https://example.com",
                    "width": 1280,
                    "height": 720,
                    "redacted": false,
                    "capturedAt": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.browser.wall",
                "payload": {
                    "botId": "",
                    "wallKind": "sign_in",
                    "url": "https://example.com/login",
                    "origin": "https://example.com",
                    "siteEtld1": "example.com",
                    "signal": "password_field",
                    "message": "Sign-in gate detected",
                    "at": ts
                },
                "ts": ts
            },
            {
                "seq": 0,
                "sessionId": null,
                "type": "bot.genui_block",
                "payload": {
                    "blockId": "blk-empty",
                    "botId": " ",
                    "runId": null,
                    "status": "open",
                    "content": { "kind": "choice_list", "title": "빈 봇" },
                    "updatedAt": ts
                },
                "ts": ts
            }
        ]
    });

    let WsServerMessage::Events { events } = serde_json::from_value(frame).unwrap() else {
        panic!("expected events frame");
    };
    let notices: Vec<Vec<RealtimeNotice>> =
        events.iter().map(classify_realtime_event_notices).collect();

    assert!(matches!(
        notices[0].as_slice(),
        [RealtimeNotice::BotBrowserStep(ev)]
            if ev.bot_id == "bot-a"
                && ev.step_id == "step-uuid-1"
                && ev.wall_kind.as_deref() == Some("sign_in")
                && ev.status == "blocked_wall"
    ));
    assert!(matches!(
        notices[1].as_slice(),
        [RealtimeNotice::BotBrowserScreenshot(ev)]
            if ev.bot_id == "bot-a"
                && ev.artifact_id == "shot-1"
                && ev.redacted
                && ev.width == 1280
                && ev.height == 720
    ));
    assert!(matches!(
        notices[2].as_slice(),
        [RealtimeNotice::BotBrowserWall(ev)]
            if ev.bot_id == "bot-a"
                && ev.run_id.as_deref() == Some("run-1")
                && ev.wall_kind == "sign_in"
                && ev.site_etld1 == "example.com"
                && ev.artifact_id.as_deref() == Some("shot-1")
    ));
    assert!(matches!(
        notices[3].as_slice(),
        [RealtimeNotice::BotGenUiBlock { bot_id, block_id }]
            if bot_id == "bot-b" && block_id == "blk-tri-1"
    ));
    for empty in &notices[4..] {
        assert!(empty.is_empty(), "unexpected notice: {empty:?}");
    }
}
