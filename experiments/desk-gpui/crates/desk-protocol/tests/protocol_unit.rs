use std::path::PathBuf;

use desk_protocol::{
    AppliedEvent, ApprovalDecider, ApprovalDecision, ArchiveSessionRequest, ArchiveSessionResponse,
    DeskConfig, DiffChange, DiffFile, DiffLineKind, DiffResult, DiffScope, InboxItem,
    InboxItemKind, InboxItemStatus, Item, ItemStatus, ParsedPtyFrame, Project, PtyBinding,
    PtyBindingStore, PtyControlFrame, RawEventEnvelope, RunnerConnectionStatus, RunnerState,
    RuntimeResponse, ScrollbackTracker, Session, SessionSnapshot, SessionStatus, Snapshot,
    StartSessionOutcome, StartSessionRequest, ToolKind, TranscriptSearchQuery,
    TranscriptSearchResponse, TranscriptSearchRole, TurnStatus, VirtualDiffRow,
    WorktreeCleanupStatus, WsServerMessage, apply_domain_event, flatten_diff, parse_pty_text_frame,
    parse_unified_patch, resolve_desk_home_with,
};
use serde_json::json;

fn sample_snapshot(seq: u64) -> Snapshot {
    Snapshot {
        seq,
        server_version: "0.7.7".to_string(),
        generated_at: "2026-11-26T09:00:00.000Z".to_string(),
        settings: json!({}),
        projects: vec![Project {
            code_scope_globs: Vec::new(),
            project_mode: None,
            id: "proj-1".to_string(),
            name: "AgentFlow".to_string(),
            slug: "agentflow".to_string(),
            path: "/tmp/agentflow".to_string(),
            is_git_repo: true,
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
            created_at: "2026-11-26T00:00:00.000Z".to_string(),
            updated_at: "2026-11-26T00:00:00.000Z".to_string(),
            archived_at: None,
            kill_switch: false,
        }],
        sessions: vec![],
        archived_session_counts: Default::default(),
        inbox: vec![],
        af_inbox_version: None,
        automations: vec![],
        scheduled: vec![],
        role_sessions: None,
        runner: RunnerConnectionStatus {
            state: RunnerState::Connected,
            runner_id: Some("runner-home".to_string()),
            version: Some("0.7.7".to_string()),
            providers: vec![],
            last_error: None,
            responsive: Some(true),
        },
        providers: vec![],
        runners: vec![],
        af: None,
        host_mode: None,
        features: None,
        capabilities: None,
    }
}

#[test]
fn config_enforces_loopback_and_bearer_redaction() {
    assert!(DeskConfig::new("http://127.0.0.1:4317", "tok-1").is_ok());
    assert!(DeskConfig::new("http://localhost:4317", "tok-1").is_ok());
    assert!(DeskConfig::new("http://[::1]:4317", "tok-1").is_ok());

    assert!(DeskConfig::new("https://127.0.0.1:4317", "tok-1").is_err());
    assert!(DeskConfig::new("http://192.168.1.20:4317", "tok-1").is_err());
    assert!(DeskConfig::new("http://0.0.0.0:4317", "tok-1").is_err());
    assert!(DeskConfig::new("http://example.com:4317", "tok-1").is_err());
    assert!(DeskConfig::new("http://127.0.0.1@evil.com:4317", "tok-1").is_err());
    assert!(DeskConfig::new("http://127.0.0.1:4317", "   ").is_err());
    assert!(DeskConfig::new("http://127.0.0.1:4317", "tok\r\nX-Inject: 1").is_err());

    let cfg = DeskConfig::new("http://127.0.0.1:4317", "super-secret-token").unwrap();
    let debug_text = format!("{cfg:?}");
    assert!(!debug_text.contains("super-secret-token"));
    assert!(debug_text.contains("[REDACTED]"));
    assert_eq!(cfg.bearer_header_value(), "Bearer super-secret-token");
    assert_eq!(
        cfg.ws_url("ws/pty?ptyId=pty-1").unwrap().as_str(),
        "ws://127.0.0.1:4317/ws/pty?ptyId=pty-1"
    );

    assert!(
        cfg.clone()
            .with_pty_bindings_path("/tmp/desk/bindings.json")
            .is_ok()
    );
    assert!(
        cfg.clone()
            .with_pty_bindings_path("/tmp/.git/agent-flow/runs/r1/ledger.jsonl")
            .is_err()
    );
    assert!(
        cfg.with_pty_bindings_path("/tmp/state/control.jsonl")
            .is_err()
    );
}

#[test]
fn snapshot_parses_real_contract_shape_and_skips_unknown_events() {
    let raw = json!({
        "seq": 42,
        "serverVersion": "0.7.7",
        "generatedAt": "2026-11-26T09:10:00.000Z",
        "settings": { "schemaVersion": 1 },
        "projects": [{
            "id": "p1",
            "name": "agentflow-desk",
            "slug": "agentflow-desk",
            "path": "/repo",
            "kind": "local",
            "createdAt": "2026-11-26T00:00:00.000Z",
            "updatedAt": "2026-11-26T00:00:00.000Z",
            "archivedAt": null
        }],
        "sessions": [{
            "id": "s1",
            "projectId": "p1",
            "role": "agent",
            "purpose": "implement issue 139",
            "status": "running",
            "cwd": "/repo/wt",
            "provider": "claude",
            "afRun": "run-123",
            "createdAt": "2026-11-26T00:00:00.000Z",
            "updatedAt": "2026-11-26T00:00:00.000Z"
        }],
        "runner": {
            "state": "connected",
            "runnerId": "r1",
            "version": "0.7.7",
            "providers": [],
            "lastError": null,
            "responsive": true
        },
        "af": {
            "hold": { "gen": 2, "mode": "pause", "scope": "global", "drained": false },
            "cards": [{ "key": "card:139", "card_state": "RUNNING", "run": "run-123" }],
            "runs": [{ "run": "run-123", "project": "p1", "desired": "live", "card_state": "RUNNING", "worktree": "/repo/wt" }]
        }
    });

    let mut snap: Snapshot = serde_json::from_value(raw).unwrap();
    assert_eq!(snap.seq, 42);
    assert_eq!(snap.sessions[0].af_run.as_deref(), Some("run-123"));
    let af = snap.af.as_ref().unwrap();
    assert_eq!(af.hold.as_ref().unwrap().generation, 2);
    assert_eq!(af.runs.len(), 1);
    assert_eq!(af.cards.len(), 1);

    let stale = RawEventEnvelope {
        seq: 42,
        session_id: None,
        event_type: "session.created".to_string(),
        payload: json!({}),
        ts: "2026-11-26T09:10:01.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &stale),
        AppliedEvent::StaleSkipped
    );

    let unknown = RawEventEnvelope {
        seq: 43,
        session_id: None,
        event_type: "future.brand_new_event".to_string(),
        payload: json!({ "newField": [1, 2, 3] }),
        ts: "2026-11-26T09:10:02.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &unknown),
        AppliedEvent::UnknownSkipped
    );
    assert_eq!(snap.seq, 43);

    let unknown_ws: WsServerMessage =
        serde_json::from_str(r#"{"type":"future_message","foo":"bar"}"#).unwrap();
    assert_eq!(unknown_ws, WsServerMessage::Unknown);
}

#[test]
fn domain_reducer_applies_session_and_project_mutations() {
    let mut snap = sample_snapshot(1);

    let session = Session {
        service_tier: None,
        id: "sess-1".to_string(),
        project_id: Some("proj-1".to_string()),
        role: "agent".to_string(),
        session_mode: None,
        parent_session_id: None,
        purpose: "Build protocol".to_string(),
        work_key: Some("issue:139".to_string()),
        scope: None,
        title: Some("Issue 139".to_string()),
        provider: "claude".to_string(),
        model: None,
        effort: None,
        account_id: None,
        host_login_in_use: None,
        autonomy: Some("auto".to_string()),
        effective_autonomy: None,
        limit_resume: None,
        limit_notification: None,
        status: SessionStatus::Running,
        cwd: "/tmp/agentflow".to_string(),
        worktree_path: None,
        branch: None,
        base_branch: None,
        runner_id: None,
        root_thread_id: None,
        forked_from: None,
        context_handoff: None,
        archived_at: None,
        pinned_at: None,
        af_run: None,
        created_at: "2026-11-26T09:00:00.000Z".to_string(),
        updated_at: "2026-11-26T09:00:00.000Z".to_string(),
        ended_at: None,
    };

    let created = RawEventEnvelope {
        seq: 2,
        session_id: Some("sess-1".to_string()),
        event_type: "session.created".to_string(),
        payload: json!({ "session": session }),
        ts: "2026-11-26T09:01:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &created),
        AppliedEvent::Applied
    );
    assert_eq!(snap.sessions.len(), 1);
    assert_eq!(snap.sessions[0].status, SessionStatus::Running);

    let mut archived_session = snap.sessions[0].clone();
    archived_session.status = SessionStatus::Completed;
    archived_session.archived_at = Some("2026-11-26T09:05:00.000Z".to_string());
    let updated = RawEventEnvelope {
        seq: 3,
        session_id: Some("sess-1".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({ "session": archived_session }),
        ts: "2026-11-26T09:05:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &updated),
        AppliedEvent::Applied
    );
    assert_eq!(snap.archived_session_counts.get("proj-1"), Some(&1));
}

#[test]
fn pty_framing_and_scrollback_boundary_tracking() {
    let opened = parse_pty_text_frame(
        "\u{0000}{\"type\":\"opened\",\"ptyId\":\"pty-1\",\"pid\":777,\"attached\":true}",
    )
    .unwrap();
    assert_eq!(
        opened,
        ParsedPtyFrame::Control(PtyControlFrame::Opened {
            pty_id: "pty-1".to_string(),
            pid: 777,
            attached: true,
        })
    );

    let exited =
        parse_pty_text_frame("\u{0000}{\"type\":\"exited\",\"ptyId\":\"pty-1\",\"exitCode\":0}")
            .unwrap();
    assert_eq!(
        exited,
        ParsedPtyFrame::Control(PtyControlFrame::Exited {
            pty_id: "pty-1".to_string(),
            exit_code: Some(0),
        })
    );

    let err =
        parse_pty_text_frame("\u{0000}{\"type\":\"error\",\"message\":\"unknown_pty\"}").unwrap();
    assert_eq!(
        err,
        ParsedPtyFrame::Control(PtyControlFrame::Error {
            message: "unknown_pty".to_string(),
        })
    );

    let output = parse_pty_text_frame("\x1b[32m한글 테스트\x1b[0m\r\n").unwrap();
    assert_eq!(
        output,
        ParsedPtyFrame::Output("\x1b[32m한글 테스트\x1b[0m\r\n".to_string())
    );

    assert!(parse_pty_text_frame("\u{0000}{not-valid-json").is_err());

    let mut tracker = ScrollbackTracker::new(true);
    assert!(!tracker.is_live());
    assert_eq!(
        tracker.record_output("scrollback\n"),
        (desk_protocol::OutputOrigin::Scrollback, Some(11))
    );
    assert!(tracker.is_live());
    assert_eq!(
        tracker.record_output("live\n"),
        (desk_protocol::OutputOrigin::Live, None)
    );
    assert_eq!(tracker.scrollback_bytes(), 11);
    assert_eq!(tracker.live_bytes(), 5);
}

#[test]
fn pty_binding_store_persists_across_restarts() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("desk-protocol-test-{unique}"));
    let file: PathBuf = dir.join("bindings.json");

    let store1 = PtyBindingStore::new(&file).unwrap();
    store1
        .set(
            "main-terminal",
            PtyBinding {
                pty_id: "pty-abc-123".to_string(),
                session_id: Some("sess-1".to_string()),
                updated_at: Some("2026-11-26T09:00:00.000Z".to_string()),
            },
        )
        .unwrap();

    let store2 = PtyBindingStore::new(&file).unwrap();
    let loaded = store2.get("main-terminal").unwrap().unwrap();
    assert_eq!(loaded.pty_id, "pty-abc-123");
    assert_eq!(loaded.session_id.as_deref(), Some("sess-1"));
    assert!(store2.remove("main-terminal").unwrap());
    assert!(store2.get("main-terminal").unwrap().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unified_patch_parser_handles_edge_cases_and_large_diffs() {
    let tricky_patch = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1 +1,2 @@ fn main()
--- removed header-like line
+-- replaced header-like line
+++ added header-like line
\\ No newline at end of file
";
    let (headers, hunks) = parse_unified_patch(tricky_patch);
    assert_eq!(headers.len(), 4);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].section_heading.as_deref(), Some("fn main()"));
    assert_eq!(hunks[0].lines.len(), 4);
    assert_eq!(hunks[0].lines[0].kind, DiffLineKind::Deletion);
    assert_eq!(hunks[0].lines[0].old_line, Some(1));
    assert_eq!(hunks[0].lines[0].content, "-- removed header-like line");
    assert_eq!(hunks[0].lines[1].kind, DiffLineKind::Addition);
    assert_eq!(hunks[0].lines[1].new_line, Some(1));
    assert_eq!(hunks[0].lines[2].kind, DiffLineKind::Addition);
    assert_eq!(hunks[0].lines[2].new_line, Some(2));
    assert_eq!(hunks[0].lines[3].kind, DiffLineKind::NoNewlineMeta);

    let mut files = Vec::new();
    for f in 0..20 {
        let mut patch = format!(
            "diff --git a/file_{f}.rs b/file_{f}.rs\n--- a/file_{f}.rs\n+++ b/file_{f}.rs\n@@ -1,250 +1,250 @@\n"
        );
        for l in 0..250 {
            patch.push_str(&format!("-let old_{l} = {l};\n+let new_{l} = {};\n", l + 1));
        }
        files.push(DiffFile {
            path: format!("file_{f}.rs"),
            previous_path: None,
            session_path: None,
            project_path: None,
            change: DiffChange::Modify,
            additions: 250,
            deletions: 250,
            binary: false,
            patch,
        });
    }
    files.push(DiffFile {
        path: "logo.png".to_string(),
        previous_path: None,
        session_path: None,
        project_path: None,
        change: DiffChange::Add,
        additions: 0,
        deletions: 0,
        binary: true,
        patch: String::new(),
    });

    let result = DiffResult {
        scope: DiffScope::Uncommitted,
        files,
        turns: vec![],
        against: None,
    };

    let rows = flatten_diff(&result);
    let line_rows = rows
        .iter()
        .filter(|row| matches!(row, VirtualDiffRow::Line { .. }))
        .count();
    assert_eq!(line_rows, 20 * 500);
    assert!(
        rows.iter().any(
            |row| matches!(row, VirtualDiffRow::BinaryNotice { path, .. } if path == "logo.png")
        )
    );
}

#[test]
fn resolve_desk_home_follows_precedence_and_legacy_fallback() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("desk-home-resolve-{unique}"));
    let user_home = root.join("home");
    let legacy = user_home.join(".codeden");
    let preferred = user_home.join(".agentflow-desk");
    std::fs::create_dir_all(&legacy).unwrap();

    let explicit = root.join("explicit");
    let af_env = root.join("af-env");
    let cd_env = root.join("cd-env");

    assert_eq!(
        resolve_desk_home_with(
            Some(&explicit),
            Some(&af_env),
            Some(&cd_env),
            Some(&user_home)
        )
        .unwrap(),
        explicit
    );
    assert_eq!(
        resolve_desk_home_with(None, Some(&af_env), Some(&cd_env), Some(&user_home)).unwrap(),
        af_env
    );
    assert_eq!(
        resolve_desk_home_with(None, None, Some(&cd_env), Some(&user_home)).unwrap(),
        cd_env
    );
    assert_eq!(
        resolve_desk_home_with(None, None, None, Some(&user_home)).unwrap(),
        legacy
    );

    std::fs::create_dir_all(&preferred).unwrap();
    assert_eq!(
        resolve_desk_home_with(None, None, None, Some(&user_home)).unwrap(),
        preferred
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn session_snapshot_parses_known_items_and_unknown_fallback() {
    let raw = json!({
        "seq": 15,
        "session": {
            "id": "sess-1",
            "projectId": "proj-1",
            "role": "agent",
            "purpose": "P2 transcript",
            "status": "idle",
            "cwd": "/repo",
            "provider": "fake",
            "createdAt": "2026-11-26T00:00:00.000Z",
            "updatedAt": "2026-11-26T00:00:00.000Z"
        },
        "threads": [{
            "id": "th-root",
            "sessionId": "sess-1",
            "parentThreadId": null,
            "parentItemId": null,
            "title": null,
            "agentType": null,
            "createdAt": "2026-11-26T00:00:00.000Z"
        }],
        "turns": [{
            "id": "turn-1",
            "threadId": "th-root",
            "sessionId": "sess-1",
            "status": "completed",
            "startedAt": "2026-11-26T00:00:00.000Z",
            "completedAt": "2026-11-26T00:00:01.000Z",
            "error": null
        }],
        "items": [
            {
                "sessionId": "sess-1",
                "threadId": "th-root",
                "turnId": "turn-1",
                "position": 0,
                "item": {
                    "id": "i-1",
                    "status": "completed",
                    "kind": "user_message",
                    "input": { "text": "hello", "attachments": [] }
                }
            },
            {
                "sessionId": "sess-1",
                "threadId": "th-root",
                "turnId": "turn-1",
                "position": 1,
                "item": {
                    "id": "i-2",
                    "status": "completed",
                    "kind": "reasoning",
                    "text": "thinking..."
                }
            },
            {
                "sessionId": "sess-1",
                "threadId": "th-root",
                "turnId": "turn-1",
                "position": 2,
                "item": {
                    "id": "i-3",
                    "status": "completed",
                    "kind": "tool_call",
                    "toolKind": "command",
                    "toolName": "Bash",
                    "command": "cargo test",
                    "exitCode": 0,
                    "output": { "text": "ok", "truncated": false }
                }
            },
            {
                "sessionId": "sess-1",
                "threadId": "th-root",
                "turnId": "turn-1",
                "position": 3,
                "item": {
                    "id": "i-4",
                    "status": "completed",
                    "kind": "assistant_message",
                    "text": "Done!"
                }
            },
            {
                "sessionId": "sess-1",
                "threadId": "th-root",
                "turnId": "turn-1",
                "position": 4,
                "item": {
                    "id": "i-5",
                    "status": "failed",
                    "kind": "error",
                    "error": { "code": "boom", "message": "failed" }
                }
            },
            {
                "sessionId": "sess-1",
                "threadId": "th-root",
                "turnId": "turn-1",
                "position": 5,
                "item": {
                    "id": "i-6",
                    "status": "completed",
                    "kind": "future_item_kind",
                    "custom": [1, 2, 3]
                }
            }
        ],
        "earlierTurns": 0,
        "hasMoreTurns": false
    });

    let snap: SessionSnapshot = serde_json::from_value(raw).unwrap();
    assert_eq!(snap.seq, 15);
    assert_eq!(snap.turns.len(), 1);
    assert_eq!(snap.turns[0].status, TurnStatus::Completed);
    assert_eq!(snap.items.len(), 6);
    assert!(matches!(&snap.items[0].item, Item::UserMessage(u) if u.input.text == "hello"));
    assert!(matches!(&snap.items[1].item, Item::Reasoning(r) if r.text == "thinking..."));
    assert!(matches!(
        &snap.items[2].item,
        Item::ToolCall(tc) if tc.tool_kind == ToolKind::Command && tc.command.as_deref() == Some("cargo test")
    ));
    assert!(matches!(&snap.items[3].item, Item::AssistantMessage(a) if a.text == "Done!"));
    assert!(matches!(&snap.items[4].item, Item::Error(e) if e.error.message == "failed"));
    assert!(matches!(
        &snap.items[5].item,
        Item::Other(v) if v.get("kind").and_then(|k| k.as_str()) == Some("future_item_kind")
    ));
    assert_eq!(snap.items[5].item.status(), Some(ItemStatus::Completed));
    assert_eq!(snap.items[5].item.kind_name(), "future_item_kind");
}

#[test]
fn inbox_item_and_start_session_contracts_serialize_and_parse_resiliently() {
    let mut snap = sample_snapshot(10);
    let created = RawEventEnvelope {
        seq: 11,
        session_id: None,
        event_type: "inbox.created".to_string(),
        payload: json!({
            "item": {
                "id": "inb-1",
                "kind": "approval",
                "status": "open",
                "priority": "high",
                "notify": "needs_you",
                "title": "Approve git push",
                "body": "Push branch",
                "projectId": "proj-1",
                "sessionId": "sess-1",
                "requestId": "req-1",
                "createdAt": "2026-11-26T09:00:00.000Z",
                "updatedAt": "2026-11-26T09:00:00.000Z"
            }
        }),
        ts: "2026-11-26T09:00:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &created),
        AppliedEvent::Applied
    );
    assert_eq!(snap.inbox.len(), 1);
    assert_eq!(snap.inbox[0].kind, InboxItemKind::Approval);
    assert_eq!(snap.inbox[0].status, InboxItemStatus::Open);
    assert!(!snap.inbox[0].is_af_managed());

    let unknown_kind: InboxItem = serde_json::from_value(json!({
        "id": "af:run-1:hold",
        "kind": "future_alert",
        "status": "open",
        "title": "Hold active"
    }))
    .unwrap();
    assert_eq!(
        unknown_kind.kind,
        InboxItemKind::Other("future_alert".to_string())
    );
    assert!(unknown_kind.is_af_managed());

    let approval = RuntimeResponse::Approval {
        decision: ApprovalDecision::AllowOnce,
        message: None,
        decided_by: Some(ApprovalDecider::User),
    };
    assert_eq!(
        serde_json::to_value(&approval).unwrap(),
        json!({
            "kind": "approval",
            "decision": "allow_once",
            "decidedBy": "user"
        })
    );

    let req = StartSessionRequest {
        service_tier: None,
        project_id: None,
        provider: Some("fake".to_string()),
        model: None,
        effort: None,
        account_id: None,
        autonomy: None,
        purpose: Some("Check inbox".to_string()),
        title: Some("P3 Session".to_string()),
        text: Some("Run cargo test".to_string()),
        attachments: Vec::new(),
        create_worktree: Some(true),
        work_key: None,
        issue: None,
        pinned_skills: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&req).unwrap(),
        json!({
            "projectId": null,
            "provider": "fake",
            "purpose": "Check inbox",
            "title": "P3 Session",
            "input": { "text": "Run cargo test", "attachments": [] },
            "workspace": { "mode": "worktree" }
        })
    );

    let pinned_req = StartSessionRequest {
        project_id: Some("proj-1".to_string()),
        pinned_skills: vec![
            "alpha-check".to_string(),
            "beta-guide".to_string(),
            "alpha-check".to_string(),
        ],
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&pinned_req).unwrap(),
        json!({
            "projectId": "proj-1",
            "workspace": {},
            "startMeta": { "pinnedSkills": ["alpha-check", "beta-guide"] }
        })
    );
    let capped_req = StartSessionRequest {
        project_id: Some("proj-1".to_string()),
        pinned_skills: (1..=30).map(|i| format!("skill-{i:02}")).collect(),
        ..Default::default()
    };
    let capped_val = serde_json::to_value(&capped_req).unwrap();
    let capped_arr = capped_val["startMeta"]["pinnedSkills"]
        .as_array()
        .expect("pinnedSkills array");
    assert_eq!(capped_arr.len(), desk_protocol::MAX_PINNED_SKILLS);
    assert_eq!(capped_arr[0], "skill-01");
    assert_eq!(capped_arr[23], "skill-24");

    assert!(desk_protocol::is_empty_plan_body(""));
    assert!(desk_protocol::is_empty_plan_body("  {} "));
    assert!(desk_protocol::is_empty_plan_body("```json\n{}\n```"));
    assert!(desk_protocol::is_empty_plan_body("\u{200B}\u{202E}"));
    assert!(desk_protocol::is_empty_plan_body("{\"plan\": \"   \"}"));
    assert!(desk_protocol::is_empty_plan_body("{\"allowedPrompts\":[]}"));
    assert!(desk_protocol::is_empty_plan_body(
        "{\"allowedPrompts\":[{\"tool\":\"Bash\"}]}"
    ));
    assert!(!desk_protocol::is_empty_plan_body(
        "{\"plan\": \"\", \"content\": \"실제 계획\"}"
    ));
    assert!(!desk_protocol::is_empty_plan_body(
        "1. Step one\u{202E}hidden"
    ));
    assert!(!desk_protocol::is_empty_plan_body(
        "{\"plan\": \"1. Step one\"}"
    ));
    assert_eq!(
        desk_protocol::extract_plan_body_from_tool_input(&json!({ "plan": "1. Do X\u{202E}" })),
        Some("1. Do X\u{202E}".to_string())
    );
    assert_eq!(
        desk_protocol::extract_plan_body_from_tool_input(
            &json!({ "plan": "", "content": "실제 계획" })
        ),
        Some("실제 계획".to_string())
    );
    assert_eq!(
        desk_protocol::extract_plan_body_from_tool_input(&json!({ "allowedPrompts": [] })),
        None
    );
    assert_eq!(
        desk_protocol::extract_plan_body_from_text("{\"plan\": \"1. Real plan\"}"),
        "1. Real plan"
    );

    let handoff_session: desk_protocol::Session = serde_json::from_value(json!({
        "id": "sess-handoff-1",
        "provider": "agy",
        "model": "gemini-4",
        "status": "idle",
        "contextHandoff": {
            "seqIndex": 3,
            "sources": [
                { "provider": "claude", "model": "claude-sonnet-4-5", "accountDisplayName": "계정 1", "switchedAt": "2027-01-02T05:00:00Z" },
                { "provider": "codex", "model": "gpt-5.4", "switchedAt": "2027-01-02T05:01:00Z" },
                { "provider": "grok", "model": "grok-4", "switchedAt": "2027-01-02T05:02:00Z" }
            ],
            "target": { "provider": "agy", "model": "gemini-4", "switchedAt": "2027-01-02T05:03:00Z" },
            "updatedAt": "2027-01-02T05:03:00Z"
        }
    }))
    .unwrap();
    let ch = handoff_session.context_handoff.expect("contextHandoff");
    assert_eq!(ch.seq_index, 3);
    assert_eq!(ch.sources.len(), 3);
    assert_eq!(
        ch.sources[0].account_display_name.as_deref(),
        Some("계정 1")
    );
    assert!(ch.sources[1].account_display_name.is_none());
    assert_eq!(ch.target.provider, "agy");

    let handoff_err = desk_protocol::DeskError::HttpStatus {
        status: 400,
        message: r#"{"error":{"code":"handoff_no_change","message":"unchanged"}}"#.to_string(),
    };
    assert!(
        desk_protocol::format_context_handoff_error_ko(&handoff_err)
            .contains("전환할 내용이 없어요")
    );
    let secret_err = desk_protocol::DeskError::HttpStatus {
        status: 400,
        message: r#"{"error":{"code":"secret_detected","message":"secret"}}"#.to_string(),
    };
    assert!(desk_protocol::format_context_handoff_error_ko(&secret_err).contains("비밀 값"));

    let agents_unobs: desk_protocol::SessionAgentsResponse = serde_json::from_value(json!({
        "schema": "desk-session-agents/1",
        "sessionId": "sess-1",
        "projectId": null,
        "scope": "active",
        "revision": "0123456789abcdef",
        "observation": "unsupported",
        "unobserved": ["children"],
        "counts": null,
        "taskCounts": { "running": 1, "waiting": 0, "blocked": 0, "done": 0, "failed": 0, "cancelled": 0, "unconfirmed": 0, "active": 1, "past": 0, "total": 1 },
        "items": [{
            "key": "task:sess-1:slice-1:1",
            "parentKey": null,
            "kind": "task",
            "status": "running",
            "title": "자료 조사",
            "provider": "claude",
            "unobserved": ["children"],
            "target": { "type": "task", "sessionId": "sess-1", "taskId": "slice-1" }
        }],
        "nextCursor": "cur-2"
    }))
    .unwrap();
    assert!(agents_unobs.is_counts_unobservable());
    assert!(agents_unobs.counts.is_none());
    assert_eq!(agents_unobs.task_counts.as_ref().map(|c| c.active), Some(1));
    assert!(
        agents_unobs.items[0]
            .target
            .as_ref()
            .is_some_and(desk_protocol::SessionAgentTarget::is_navigable)
    );
    assert!(agents_unobs.items[0].account_label.is_none());
    let ws_agents: desk_protocol::WsServerMessage = serde_json::from_value(json!({
        "type": "session_agents",
        "action": "updated",
        "projectId": null,
        "sessionId": "sess-1",
        "revision": "0123456789abcdef",
        "at": "2027-01-02T05:00:00Z"
    }))
    .unwrap();
    assert!(matches!(
        ws_agents,
        desk_protocol::WsServerMessage::SessionAgents {
            project_id: None,
            ..
        }
    ));
    let stale_err = desk_protocol::DeskError::HttpStatus {
        status: 409,
        message: r#"{"error":{"code":"agents_cursor_stale"}}"#.to_string(),
    };
    assert!(stale_err.is_agents_cursor_stale());
    let cap_unavail_err = desk_protocol::DeskError::HttpStatus {
        status: 503,
        message: r#"{"error":{"code":"capability_unavailable"}}"#.to_string(),
    };
    assert!(cap_unavail_err.is_capability_unavailable());
    let unauth_err = desk_protocol::DeskError::HttpStatus {
        status: 401,
        message: r#"{"error":{"code":"unauthorized"}}"#.to_string(),
    };
    assert!(unauth_err.is_unauthorized());

    let null_title_item: desk_protocol::SessionAgentItem = serde_json::from_value(json!({
        "key": "thread:sess-1:child-1",
        "parentKey": "task:sess-1:slice-1:1",
        "kind": "teammate",
        "status": "waiting",
        "title": null,
        "role": "reviewer",
        "reason": "approval",
        "startedAt": "2027-01-02T05:00:00.000Z",
        "endedAt": null,
        "target": { "type": "run", "runId": "run-9" }
    }))
    .unwrap();
    assert_eq!(null_title_item.display_title(false), "reviewer");
    assert!(
        !null_title_item
            .target
            .as_ref()
            .is_some_and(desk_protocol::SessionAgentTarget::is_navigable)
    );
    let fallback_teammate: desk_protocol::SessionAgentItem = serde_json::from_value(json!({
        "key": "thread:sess-1:child-2",
        "kind": "teammate",
        "status": "running",
        "title": null,
        "role": null
    }))
    .unwrap();
    assert_eq!(fallback_teammate.display_title(false), "팀원");
    assert!(!fallback_teammate.display_title(false).contains("thread:"));
    let fallback_task: desk_protocol::SessionAgentItem = serde_json::from_value(json!({
        "key": "task:sess-1:t-2:1",
        "kind": "task",
        "status": "done",
        "title": null,
        "role": null
    }))
    .unwrap();
    assert_eq!(fallback_task.display_title(false), "작업");

    for code in [
        "superseded",
        "turn",
        "approval",
        "usage_limit",
        "declined",
        "question",
        "result",
        "dependency",
        "slot",
        "host_hold",
        "turn_failed",
        "start_unknown",
        "estop",
        "user",
        "server_restarted",
        "turn_interrupted",
        "no_result",
        "run_needs_you",
        "run_blocked",
        "start_failed",
        "run_failed",
        "cancelled",
        "send",
        "send_check",
        "provider_mcp_unsupported",
        "worker_permission",
        "worker_not_attached",
        "provider_disabled",
        "unknown_provider",
        "unsupported_af_coding_provider",
        "provider_not_selected",
        "withdrawn",
    ] {
        let label = desk_protocol::format_agent_reason_label(Some(code), false).unwrap();
        assert_ne!(label, "확인 필요", "missing reason label for {code}");
    }
    assert_eq!(
        desk_protocol::format_agent_reason_label(Some("future_unknown_code"), false),
        Some("확인 필요")
    );
    let paginated_50 = desk_protocol::SessionAgentsResponse {
        schema: desk_protocol::SESSION_AGENTS_SCHEMA.to_string(),
        session_id: "sess-1".to_string(),
        project_id: None,
        scope: desk_protocol::SessionAgentsScope::Active,
        revision: "rev-50".to_string(),
        observation: desk_protocol::SessionAgentsObservation::Observed,
        unobserved: Vec::new(),
        counts: Some(desk_protocol::SessionAgentsCounts {
            active: 62,
            total: 62,
            ..Default::default()
        }),
        task_counts: None,
        items: (0..50)
            .map(|ix| desk_protocol::SessionAgentItem {
                key: format!("thread:sess-1:m-{ix}"),
                kind: "teammate".to_string(),
                status: "running".to_string(),
                ..Default::default()
            })
            .collect(),
        next_cursor: Some("cur-51".to_string()),
    };
    assert!(paginated_50.format_summary_badge(false).contains("50+"));

    assert_eq!(
        desk_protocol::normalize_handoff_account_id(Some("host:claude")),
        None
    );
    assert_eq!(
        desk_protocol::normalize_handoff_account_id(Some("default:codex")),
        None
    );
    assert_eq!(
        desk_protocol::normalize_handoff_account_id(Some("default")),
        None
    );
    assert_eq!(
        desk_protocol::normalize_handoff_account_id(Some("acct-work-1")).as_deref(),
        Some("acct-work-1")
    );
    let revert_host_req = desk_protocol::SessionContextHandoffRequest {
        provider: Some("claude".to_string()),
        model: Some("claude-sonnet-4-6".to_string()),
        account_id: desk_protocol::SessionContextHandoffRequest::resolve_account_id_field(
            true,
            Some("acct-work-1"),
            Some(Some("host:claude")),
        ),
        effort: None,
        note: None,
    };
    let revert_json = serde_json::to_value(&revert_host_req).unwrap();
    assert!(
        revert_json
            .as_object()
            .is_some_and(|obj| obj.get("accountId") == Some(&serde_json::Value::Null)),
        "reverting registered account to host default must serialize explicit accountId: null: {revert_json}"
    );
    let keep_acct_req = desk_protocol::SessionContextHandoffRequest {
        provider: Some("claude".to_string()),
        model: Some("claude-opus-4-6".to_string()),
        account_id: desk_protocol::SessionContextHandoffRequest::resolve_account_id_field(
            true,
            Some("acct-work-1"),
            None,
        ),
        effort: None,
        note: None,
    };
    let keep_json = serde_json::to_value(&keep_acct_req).unwrap();
    assert!(!keep_json.as_object().unwrap().contains_key("accountId"));

    let raw_id_hop = desk_protocol::ContextHandoffHop {
        provider: "claude".to_string(),
        model: Some("claude-sonnet-4-6".to_string()),
        account_id: Some("acct-secret-id".to_string()),
        account_display_name: Some("acct-secret-id".to_string()),
        switched_at: "2027-01-02T05:00:00Z".to_string(),
    };
    assert!(raw_id_hop.safe_account_display_name().is_none());
    let handoff_notice: desk_protocol::NoticeItemFields = serde_json::from_value(json!({
        "id": "chnd-1",
        "status": "completed",
        "level": "info",
        "code": "context_handoff",
        "message": "⇄ 컨텍스트 인계 [claude] → [codex]",
        "data": {
            "seqIndex": 3,
            "sources": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "switchedAt": "2027-01-02T05:00:00Z" },
                { "provider": "codex", "model": "gpt-5.4", "switchedAt": "2027-01-02T05:01:00Z" },
                { "provider": "grok", "model": "grok-4", "switchedAt": "2027-01-02T05:02:00Z" }
            ],
            "target": { "provider": "agy", "model": "gemini-4", "switchedAt": "2027-01-02T05:03:00Z" }
        }
    }))
    .unwrap();
    let parsed_notice = desk_protocol::parse_context_handoff_notice(&handoff_notice).unwrap();
    assert_eq!(parsed_notice.seq_index, 3);
    assert_eq!(parsed_notice.sources.len(), 3);
    assert_eq!(parsed_notice.target.provider, "agy");

    let avail_handoff_caps: desk_protocol::Capabilities = serde_json::from_value(json!({
        "schema": desk_protocol::CAPABILITIES_SCHEMA,
        "os": "macos",
        "arch": "aarch64",
        "items": { "sessions.handoff": { "state": "available" } }
    }))
    .unwrap();
    for blocking_status in [
        desk_protocol::SessionStatus::Queued,
        desk_protocol::SessionStatus::Starting,
        desk_protocol::SessionStatus::Running,
        desk_protocol::SessionStatus::Waiting,
    ] {
        assert_eq!(
            desk_protocol::check_context_handoff_guard(desk_protocol::ContextHandoffGuardInput {
                capabilities: Some(&avail_handoff_caps),
                connected: true,
                status: blocking_status,
                ..Default::default()
            }),
            Err(desk_protocol::ContextHandoffBlockReason::TurnRunning)
        );
    }
    assert_eq!(
        desk_protocol::check_context_handoff_guard(desk_protocol::ContextHandoffGuardInput {
            capabilities: Some(&avail_handoff_caps),
            connected: true,
            in_flight: true,
            status: desk_protocol::SessionStatus::Idle,
            ..Default::default()
        }),
        Err(desk_protocol::ContextHandoffBlockReason::InFlight)
    );
    assert_eq!(
        desk_protocol::check_context_handoff_guard(desk_protocol::ContextHandoffGuardInput {
            capabilities: Some(&avail_handoff_caps),
            connected: true,
            is_read_only: true,
            status: desk_protocol::SessionStatus::Idle,
            ..Default::default()
        }),
        Err(desk_protocol::ContextHandoffBlockReason::ReadOnly)
    );
    assert_eq!(
        desk_protocol::check_context_handoff_guard(desk_protocol::ContextHandoffGuardInput {
            capabilities: None,
            connected: true,
            status: desk_protocol::SessionStatus::Idle,
            ..Default::default()
        }),
        Err(desk_protocol::ContextHandoffBlockReason::CapabilityUnavailable)
    );
    assert_eq!(
        desk_protocol::check_context_handoff_guard(desk_protocol::ContextHandoffGuardInput {
            capabilities: Some(&avail_handoff_caps),
            connected: false,
            status: desk_protocol::SessionStatus::Idle,
            ..Default::default()
        }),
        Err(desk_protocol::ContextHandoffBlockReason::Offline)
    );
    assert_eq!(
        desk_protocol::check_context_handoff_guard(desk_protocol::ContextHandoffGuardInput {
            capabilities: Some(&avail_handoff_caps),
            connected: true,
            status: desk_protocol::SessionStatus::Idle,
            ..Default::default()
        }),
        Ok(())
    );
    assert!(!desk_protocol::can_revert_session_to_host_default(
        true,
        1,
        Some("acct-1")
    ));
    assert!(desk_protocol::can_revert_session_to_host_default(
        true,
        0,
        Some("acct-1")
    ));
    assert!(desk_protocol::can_revert_session_to_host_default(
        false,
        2,
        Some("acct-1")
    ));
    assert!(!desk_protocol::can_revert_session_to_host_default(
        true, 0, None
    ));
    assert!(!desk_protocol::can_revert_session_to_host_default(
        true,
        0,
        Some("host:claude")
    ));

    let multi_turn_subagent_snap: desk_protocol::SessionSnapshot = serde_json::from_value(json!({
        "schemaVersion": 2,
        "seq": 10,
        "session": {
            "id": "sess-sub-multi",
            "role": "agent",
            "provider": "claude",
            "purpose": "multi-turn subagent target",
            "status": "idle",
            "cwd": "/tmp",
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:10Z"
        },
        "threads": [
            { "id": "thr-root", "sessionId": "sess-sub-multi", "title": "Root" },
            { "id": "thr-mate", "sessionId": "sess-sub-multi", "parentThreadId": "thr-root", "title": "Mate" }
        ],
        "turns": [
            { "id": "turn-1", "sessionId": "sess-sub-multi", "threadId": "thr-root", "status": "completed" },
            { "id": "turn-2", "sessionId": "sess-sub-multi", "threadId": "thr-root", "status": "completed" }
        ],
        "items": [
            {
                "sessionId": "sess-sub-multi",
                "threadId": "thr-root",
                "turnId": "turn-1",
                "position": 1,
                "item": {
                    "id": "item-sub-1",
                    "kind": "subagent",
                    "status": "completed",
                    "childThreadId": "thr-mate",
                    "description": "1차 검토",
                    "summary": "turn-1 summary"
                },
                "createdAt": "2026-01-01T00:00:01Z",
                "updatedAt": "2026-01-01T00:00:02Z"
            },
            {
                "sessionId": "sess-sub-multi",
                "threadId": "thr-root",
                "turnId": "turn-2",
                "position": 2,
                "item": {
                    "id": "item-sub-2",
                    "kind": "subagent",
                    "status": "completed",
                    "childThreadId": "thr-mate",
                    "description": "2차 검토",
                    "summary": "turn-2 summary"
                },
                "createdAt": "2026-01-01T00:00:03Z",
                "updatedAt": "2026-01-01T00:00:04Z"
            }
        ]
    }))
    .unwrap();
    let mut sub_coord = desk_protocol::SubagentControlCoordinator::from_snapshot(
        &multi_turn_subagent_snap,
        desk_protocol::LiveStreamSupport::Supported,
        desk_protocol::SubagentAutonomyLevel::Full,
    );
    let crumb_item1 = sub_coord
        .open_child_target(Some("item-sub-1"), Some("turn-1"), "thr-mate")
        .expect("open earlier turn by item_id");
    assert_eq!(crumb_item1.child_title, "1차 검토");
    assert_eq!(
        sub_coord
            .active_return_breadcrumb()
            .as_ref()
            .map(|b| b.child_title.as_str()),
        Some("1차 검토")
    );
    let crumb_turn1 = sub_coord
        .open_child_target(None, Some("turn-1"), "thr-mate")
        .expect("open earlier turn by turn_id");
    assert_eq!(crumb_turn1.child_title, "1차 검토");
    let crumb_latest = sub_coord
        .open_child_target(None, None, "thr-mate")
        .expect("fallback to latest child_thread_id");
    assert_eq!(crumb_latest.child_title, "2차 검토");

    let linked_req = StartSessionRequest {
        project_id: Some("proj-1".to_string()),
        work_key: Some(" issue:42 ".to_string()),
        issue: Some(desk_protocol::StartSessionIssueRef {
            number: 42,
            url: "https://github.com/acme/desk/issues/42".to_string(),
            title: "Bug report".to_string(),
        }),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&linked_req).unwrap(),
        json!({
            "projectId": "proj-1",
            "workKey": "issue:42",
            "issue": {
                "number": 42,
                "url": "https://github.com/acme/desk/issues/42",
                "title": "Bug report"
            },
            "workspace": {}
        })
    );

    let read_only_req = StartSessionRequest {
        project_id: Some("proj-1".to_string()),
        autonomy: Some(" read_only ".to_string()),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&read_only_req).unwrap(),
        json!({
            "projectId": "proj-1",
            "autonomy": "read_only",
            "workspace": {}
        })
    );

    let started: StartSessionOutcome = serde_json::from_value(json!({
        "status": "started",
        "sessionId": "sess-9"
    }))
    .unwrap();
    assert!(matches!(
        started,
        StartSessionOutcome::Started { session_id, .. } if session_id == "sess-9"
    ));

    let conflict: StartSessionOutcome = serde_json::from_value(json!({
        "status": "conflict",
        "conflictId": "conf-1",
        "existing": [{
            "kind": "session",
            "id": "sess-1",
            "sessionId": "sess-1",
            "projectId": "proj-1",
            "purpose": "Existing work",
            "workKey": "issue:139",
            "status": "running",
            "startedAt": "2026-11-26T09:00:00.000Z"
        }]
    }))
    .unwrap();
    assert!(matches!(
        conflict,
        StartSessionOutcome::Conflict {
            conflict_id: Some(cid),
            existing
        } if cid == "conf-1" && existing.len() == 1
    ));
}

#[test]
fn search_query_validation_and_archive_serde() {
    assert!(TranscriptSearchQuery::new("   ").validate().is_err());
    assert!(
        TranscriptSearchQuery::new("x".repeat(201))
            .validate()
            .is_err()
    );

    let mut bad_limit = TranscriptSearchQuery::new("panic");
    bad_limit.limit = Some(0);
    assert!(bad_limit.validate().is_err());
    bad_limit.limit = Some(101);
    assert!(bad_limit.validate().is_err());

    let mut bad_cursor = TranscriptSearchQuery::new("panic");
    bad_cursor.cursor = Some("abc".to_string());
    assert!(bad_cursor.validate().is_err());
    bad_cursor.cursor = Some("1".repeat(17));
    assert!(bad_cursor.validate().is_err());

    let valid = TranscriptSearchQuery {
        q: "  resync  ".to_string(),
        project_id: Some("proj-1".to_string()),
        role: Some(TranscriptSearchRole::Agent),
        include_archived: Some(false),
        cursor: Some("42".to_string()),
        limit: Some(25),
    };
    valid.validate().unwrap();

    let search_resp: TranscriptSearchResponse = serde_json::from_value(json!({
        "query": "resync",
        "hits": [{
            "sessionId": "sess-1",
            "threadId": "thread-1",
            "itemId": "item-9",
            "anchorItemId": "item-8",
            "kind": "tool_call",
            "toolKind": "search",
            "snippet": [
                { "text": "trigger ", "match": false },
                { "text": "resync", "match": true }
            ],
            "ts": "2026-11-26T09:05:00.000Z"
        }],
        "nextCursor": "100"
    }))
    .unwrap();
    assert_eq!(search_resp.query, "resync");
    assert_eq!(search_resp.hits.len(), 1);
    assert_eq!(search_resp.hits[0].tool_kind, Some(ToolKind::Search));
    assert!(!search_resp.hits[0].snippet[0].is_match);
    assert!(search_resp.hits[0].snippet[1].is_match);
    assert_eq!(search_resp.next_cursor.as_deref(), Some("100"));

    assert_eq!(
        serde_json::to_value(ArchiveSessionRequest { force: true }).unwrap(),
        json!({ "force": true })
    );

    let archived: ArchiveSessionResponse = serde_json::from_value(json!({
        "session": {
            "id": "sess-1",
            "projectId": "proj-1",
            "role": "agent",
            "title": "Run #139",
            "provider": "claude",
            "status": "stopped",
            "cwd": "/tmp/agentflow",
            "archivedAt": "2026-11-26T09:10:00.000Z",
            "createdAt": "2026-11-26T09:00:00.000Z",
            "updatedAt": "2026-11-26T09:10:00.000Z"
        },
        "worktree": {
            "status": "kept_changes",
            "message": "Uncommitted changes kept",
            "unpushed": { "commits": 2 }
        }
    }))
    .unwrap();
    assert_eq!(archived.worktree.status, WorktreeCleanupStatus::KeptChanges);
    assert_eq!(
        archived.session.archived_at.as_deref(),
        Some("2026-11-26T09:10:00.000Z")
    );
    assert!(archived.worktree.unpushed.is_some());
}

#[test]
fn golden_server_snapshot_providers_deserializes_into_registry() {
    let raw = include_str!(
        "../../../../../server-rs/crates/af-desk-server/tests/fixtures/snapshot_providers.golden.json"
    );
    let snap: Snapshot = serde_json::from_str(raw).expect("golden snapshot deserializes");
    assert_eq!(snap.providers.len(), 4);

    let registry = snap.provider_registry();
    assert_eq!(registry.ids(), vec!["claude", "codex", "agy", "grok"]);
    assert_eq!(registry.display_name("claude-code"), "Claude");
    assert_eq!(registry.display_name("antigravity"), "Antigravity");
    assert_eq!(registry.display_name("grok"), "Grok Build");
    assert_eq!(registry.display_name("custom-cli"), "custom-cli");
    assert_eq!(
        registry.config_root_ids(),
        vec!["claude", "codex", "agy", "grok"]
    );

    let agy = registry.resolve("antigravity").expect("agy resolves");
    assert_eq!(agy.id, "agy");
    assert!(agy.login_deferred_to_session);
    assert!(agy.manual_refresh_only);
    assert_eq!(agy.model_refresh, desk_protocol::ModelRefreshDto::Manual);
    assert!(!agy.capabilities.auto_fallback);
    assert!(agy.capabilities.routing_tools);
    assert_eq!(agy.cli_sync_path.as_deref(), Some(".gemini/GEMINI.md"));
    assert_eq!(agy.config_root.as_deref(), Some("agy"));

    let grok = registry.resolve("grok").expect("grok resolves");
    assert_eq!(grok.id, "grok");
    assert_eq!(grok.display_name, "Grok Build");
    assert!(!grok.login_deferred_to_session);
    assert!(!grok.manual_refresh_only);
    assert_eq!(
        grok.model_refresh,
        desk_protocol::ModelRefreshDto::Background
    );
    assert!(!grok.capabilities.auto_fallback);
    assert!(!grok.capabilities.routing_tools);
    assert!(grok.capabilities.read_only);
    assert_eq!(grok.cli_sync_path.as_deref(), Some(".grok/AGENTS.md"));
    assert_eq!(grok.config_root.as_deref(), Some("grok"));
}

#[test]
fn never_seen_provider_with_new_server_fields_keeps_its_server_label() {
    let raw = include_str!(
        "../../../../../server-rs/crates/af-desk-server/tests/fixtures/snapshot_providers.golden.json"
    );
    let mut golden: serde_json::Value = serde_json::from_str(raw).expect("golden");
    let mut unseen = golden["providers"][0].clone();
    unseen["id"] = json!("never-seen");
    unseen["displayName"] = json!("Never Seen");
    unseen["aliases"] = json!([]);
    unseen["fieldFromALaterServer"] = json!({ "nested": true });
    golden["providers"]
        .as_array_mut()
        .expect("providers")
        .push(unseen);

    let snap: Snapshot = serde_json::from_value(golden).expect("snapshot");
    let registry = snap.provider_registry();
    assert_eq!(
        registry.ids(),
        vec!["claude", "codex", "agy", "grok", "never-seen"]
    );
    assert_eq!(registry.display_name("never-seen"), "Never Seen");
}

#[test]
fn attach_af_state_handles_omitted_null_and_object() {
    let omitted: desk_protocol::AfState = serde_json::from_value(json!({
        "projects": [],
        "cards": [],
        "runs": []
    }))
    .unwrap();
    assert_eq!(omitted.attach, None);

    let explicit_null: desk_protocol::AfState = serde_json::from_value(json!({
        "projects": [],
        "cards": [],
        "runs": [],
        "attach": null
    }))
    .unwrap();
    assert_eq!(explicit_null.attach, None);

    let with_blocked: desk_protocol::AfState = serde_json::from_value(json!({
        "projects": [],
        "cards": [],
        "runs": [],
        "attach": {
            "running": true,
            "host_id": "host-1",
            "reason": null,
            "active_runs": ["run-active"],
            "blocked": [
                {
                    "project": "proj-1",
                    "card": "card:42",
                    "run": "run-42",
                    "code": "stalled",
                    "until": null,
                    "count": 5,
                    "inbox_id": "af:proj-1:card:42:attach_stalled"
                },
                {
                    "project": "proj-1",
                    "card": "card:43",
                    "run": null,
                    "code": "no_scope",
                    "until": null,
                    "count": null,
                    "inbox_id": null
                }
            ]
        }
    }))
    .unwrap();
    let attach = with_blocked.attach.expect("attach present");
    assert!(attach.running);
    assert_eq!(attach.host_id.as_deref(), Some("host-1"));
    assert_eq!(attach.reason, None);
    assert_eq!(attach.active_runs, vec!["run-active".to_string()]);
    assert_eq!(attach.blocked.len(), 2);
    assert_eq!(attach.blocked[0].code, "stalled");
    assert_eq!(attach.blocked[0].count, Some(5));
    assert_eq!(
        attach.blocked[0].inbox_id.as_deref(),
        Some("af:proj-1:card:42:attach_stalled")
    );
    assert_eq!(attach.blocked[1].code, "no_scope");
    assert_eq!(attach.blocked[1].run, None);

    let null_arrays: desk_protocol::AfState = serde_json::from_value(json!({
        "attach": {
            "running": false,
            "host_id": null,
            "reason": "not_started",
            "active_runs": null,
            "blocked": null
        }
    }))
    .unwrap();
    let attach_null_arrays = null_arrays.attach.expect("attach with null arrays");
    assert!(!attach_null_arrays.running);
    assert_eq!(attach_null_arrays.reason.as_deref(), Some("not_started"));
    assert!(attach_null_arrays.active_runs.is_empty());
    assert!(attach_null_arrays.blocked.is_empty());
}

#[test]
fn attach_stalled_inbox_kind_and_retry_target_extraction() {
    let stalled: InboxItem = serde_json::from_value(json!({
        "id": "af:proj-1:card:42:attach_stalled",
        "kind": "attach_stalled",
        "status": "open",
        "priority": "high",
        "notify": "needs_you",
        "title": "워커 붙이기 멈춤: card:42",
        "resolution": {
            "af": {
                "project": "proj-1",
                "cardKey": "card:42",
                "run": "run-42",
                "turns": 5
            }
        }
    }))
    .unwrap();
    assert_eq!(stalled.kind, InboxItemKind::AttachStalled);
    assert_eq!(stalled.kind.as_str(), "attach_stalled");
    assert_eq!(
        serde_json::to_value(&stalled.kind).unwrap(),
        json!("attach_stalled")
    );
    assert_eq!(
        stalled.attach_retry_target(),
        Some(desk_protocol::AfAttachRetryRequest {
            project: "proj-1".to_string(),
            card: "card:42".to_string(),
        })
    );

    let failed: InboxItem = serde_json::from_value(json!({
        "id": "af:proj-1:card:43:attach_failed",
        "kind": "attach_failed",
        "status": "open",
        "title": "워커 붙이기 실패: card:43",
        "resolution": {
            "af": {
                "project": "proj-1",
                "cardKey": "card:43"
            }
        }
    }))
    .unwrap();
    assert_eq!(failed.kind, InboxItemKind::AttachFailed);
    assert_eq!(
        failed.attach_retry_target(),
        Some(desk_protocol::AfAttachRetryRequest {
            project: "proj-1".to_string(),
            card: "card:43".to_string(),
        })
    );

    let other_af: InboxItem = serde_json::from_value(json!({
        "id": "af:proj-1:card:44:approval",
        "kind": "approval",
        "status": "open",
        "title": "승인",
        "resolution": { "af": { "project": "proj-1", "cardKey": "card:44" } }
    }))
    .unwrap();
    assert_eq!(other_af.attach_retry_target(), None);

    let non_af: InboxItem = serde_json::from_value(json!({
        "id": "inb-1",
        "kind": "attach_stalled",
        "status": "open",
        "title": "non-af",
        "resolution": { "af": { "project": "proj-1", "cardKey": "card:44" } }
    }))
    .unwrap();
    assert_eq!(non_af.attach_retry_target(), None);

    let missing_payload: InboxItem = serde_json::from_value(json!({
        "id": "af:proj-1:card:45:attach_stalled",
        "kind": "attach_stalled",
        "status": "open",
        "title": "missing payload"
    }))
    .unwrap();
    assert_eq!(missing_payload.attach_retry_target(), None);
}

#[test]
fn attach_retry_response_and_read_only_error_helpers() {
    let resp: desk_protocol::AfAttachRetryResponse = serde_json::from_value(json!({
        "ok": true,
        "cleared": ["stalled", "backoff", "future_kind"]
    }))
    .unwrap();
    assert!(resp.ok);
    assert_eq!(
        resp.cleared,
        vec![
            desk_protocol::AfAttachRetryCleared::Stalled,
            desk_protocol::AfAttachRetryCleared::Backoff,
            desk_protocol::AfAttachRetryCleared::Unknown,
        ]
    );

    let null_cleared: desk_protocol::AfAttachRetryResponse = serde_json::from_value(json!({
        "ok": true,
        "cleared": null
    }))
    .unwrap();
    assert!(null_cleared.ok);
    assert!(null_cleared.cleared.is_empty());

    assert_eq!(desk_protocol::AF_INBOX_READ_ONLY_CODE, "af_inbox_read_only");
    let ro_err = desk_protocol::DeskError::HttpStatus {
        status: 409,
        message: r#"{"error":{"code":"af_inbox_read_only"}}"#.to_string(),
    };
    assert!(ro_err.is_af_inbox_read_only());
    assert!(!ro_err.is_host_boot_hold());
    assert!(!ro_err.is_attach_loop_not_running());

    let not_running = desk_protocol::DeskError::HttpStatus {
        status: 409,
        message: r#"{"error":{"code":"attach_loop_not_running"}}"#.to_string(),
    };
    assert!(not_running.is_attach_loop_not_running());
    assert!(!not_running.is_af_inbox_read_only());

    assert!(desk_protocol::format_attach_retry_error(&ro_err).contains("읽기 전용"));
    assert!(desk_protocol::format_attach_retry_error(&not_running).contains("실행 중이 아닙니다"));
    assert_eq!(
        desk_protocol::format_attach_retry_cleared(&[]),
        "다시 붙이기를 요청했습니다. 해제할 제한이 없었습니다."
    );
    assert_eq!(
        desk_protocol::format_attach_retry_cleared(&[
            desk_protocol::AfAttachRetryCleared::Stalled,
            desk_protocol::AfAttachRetryCleared::Backoff,
        ]),
        "다시 붙이기를 요청했습니다. 해제됨: 정체 멈춤, 재시도 대기"
    );

    let state = desk_protocol::AfAttachState {
        running: true,
        host_id: Some("h1".to_string()),
        reason: None,
        active_runs: Vec::new(),
        blocked: vec![
            desk_protocol::AfAttachBlocked {
                project: "proj-1".to_string(),
                card: "card:42".to_string(),
                run: Some("run-42".to_string()),
                code: "stalled".to_string(),
                until: None,
                count: Some(5),
                inbox_id: Some("af:proj-1:card:42:attach_stalled".to_string()),
            },
            desk_protocol::AfAttachBlocked {
                project: "proj-1".to_string(),
                card: "77".to_string(),
                run: Some("run-77".to_string()),
                code: "no_scope".to_string(),
                until: None,
                count: None,
                inbox_id: None,
            },
        ],
    };
    let found =
        desk_protocol::find_card_attach_blocked(Some(&state), "proj-1", "card:42", Some("card:42"))
            .expect("matched exact card key");
    assert_eq!(
        desk_protocol::format_attach_blocked_reason(found),
        "진전 없는 턴이 이어져 연결이 멈췄습니다 · 5턴"
    );
    let found_stripped =
        desk_protocol::find_card_attach_blocked(Some(&state), "proj-1", "card:77", None)
            .expect("matched via card: prefix strip on card_key without origin");
    assert_eq!(found_stripped.code, "no_scope");
    let unknown_blocked = desk_protocol::AfAttachBlocked {
        project: "proj-1".to_string(),
        card: "99".to_string(),
        run: None,
        code: "future_code".to_string(),
        until: None,
        count: None,
        inbox_id: None,
    };
    assert_eq!(
        desk_protocol::format_attach_blocked_reason(&unknown_blocked),
        "붙이지 못함"
    );
}

#[test]
fn project_deserializes_factory_limits_and_handles_missing_or_null() {
    let with_limits: Project = serde_json::from_value(json!({
        "id": "proj-budget",
        "name": "Budget Project",
        "path": "/tmp/budget",
        "autonomyMode": "manual",
        "factoryLimits": {
            "dailyBudgetUsd": 25.5,
            "trustedAuthors": ["alice"],
            "protectedPaths": ["secrets/**"],
            "intakeBatchLimit": 5
        }
    }))
    .expect("project with factoryLimits");
    let limits = with_limits
        .factory_limits
        .as_ref()
        .expect("factory_limits present");
    assert_eq!(limits["dailyBudgetUsd"], json!(25.5));
    assert_eq!(limits["trustedAuthors"], json!(["alice"]));
    assert_eq!(limits["protectedPaths"], json!(["secrets/**"]));
    assert_eq!(limits["intakeBatchLimit"], json!(5));

    let without_limits: Project = serde_json::from_value(json!({
        "id": "proj-none",
        "name": "No Limits",
        "path": "/tmp/none"
    }))
    .expect("project without factoryLimits");
    assert_eq!(without_limits.factory_limits, None);

    let null_limits: Project = serde_json::from_value(json!({
        "id": "proj-null",
        "name": "Null Limits",
        "path": "/tmp/null",
        "factoryLimits": null
    }))
    .expect("project with null factoryLimits");
    assert_eq!(null_limits.factory_limits, None);

    let non_string_github_host: Project = serde_json::from_value(json!({
        "id": "proj-gh-num",
        "name": "GH Numeric Host",
        "path": "/tmp/gh-num",
        "kind": "github",
        "github": {
            "owner": "acme",
            "repo": "desk",
            "remoteUrl": "https://github.com/acme/desk.git",
            "defaultBranch": "main",
            "host": 123,
            "url": null,
            "htmlUrl": null
        }
    }))
    .expect("project with non-string github.host");
    let gh = non_string_github_host.github.expect("github metadata");
    assert_eq!(gh.host, Some(json!(123)));
    assert_eq!(gh.url, None);
    assert_eq!(gh.html_url, None);
}

#[test]
fn session_transcript_export_deserializes_markdown_and_json() {
    let parsed: desk_protocol::SessionTranscriptExport = serde_json::from_value(json!({
        "fileName": "export-demo-2026-12-08.md",
        "markdown": "# Export Demo\n",
        "jsonFileName": "export-demo-2026-12-08.json",
        "json": {
            "schemaVersion": 1,
            "turns": []
        }
    }))
    .expect("session transcript export");
    assert_eq!(parsed.file_name, "export-demo-2026-12-08.md");
    assert_eq!(
        parsed.json_file_name.as_deref(),
        Some("export-demo-2026-12-08.json")
    );
    assert_eq!(parsed.json.as_ref().unwrap()["schemaVersion"], json!(1));
}

mod wave2_2368_protocol {
    use std::sync::{Arc, Mutex};

    use desk_protocol::{
        Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
        CreateInstallApprovalRequest, DeskClient, DeskConfig, DeskError, is_capability_available,
    };
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        request_line: String,
        body: String,
    }

    async fn spawn_mock_server(
        responses: Vec<(u16, Value)>,
    ) -> (
        String,
        Arc<Mutex<Vec<RecordedRequest>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = recorded.clone();
        let handle = tokio::spawn(async move {
            for (status, body_json) in responses {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut raw = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = stream.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(hdr_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&raw[..hdr_end]);
                        let content_length = headers
                            .lines()
                            .find_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                if k.eq_ignore_ascii_case("content-length") {
                                    v.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        if raw.len() >= hdr_end + 4 + content_length {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let request_line = head.lines().next().unwrap_or("").to_string();
                recorded_clone.lock().unwrap().push(RecordedRequest {
                    request_line,
                    body: body.to_string(),
                });
                let body_str = body_json.to_string();
                let reason = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    403 => "Forbidden",
                    404 => "Not Found",
                    409 => "Conflict",
                    503 => "Service Unavailable",
                    _ => "Status",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_str.len(),
                    body_str
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        (format!("http://{addr}"), recorded, handle)
    }

    fn make_client(base_url: String) -> DeskClient {
        let cfg = DeskConfig::new(base_url, "test-token").unwrap();
        DeskClient::new(cfg).unwrap()
    }

    #[tokio::test]
    async fn automation_run_unscoped_posts_empty_object_once() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({
                    "status": "started",
                    "sessionId": "sess-1",
                    "run": {
                        "id": "run-1",
                        "automationId": "auto-1",
                        "status": "running",
                        "sessionId": "sess-1"
                    }
                }),
            ),
            (
                409,
                json!({
                    "error": { "code": "conflict", "message": "already running" }
                }),
            ),
        ])
        .await;
        let client = make_client(base);
        let ok = client.run_automation("auto-1").await.unwrap();
        assert_eq!(ok.get("status").and_then(Value::as_str), Some("started"));
        let err = client.run_automation("auto-1").await.unwrap_err();
        assert!(matches!(err, DeskError::HttpStatus { status: 409, .. }));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(
            reqs[0]
                .request_line
                .starts_with("POST /api/automations/auto-1/run ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
            json!({})
        );
    }

    #[tokio::test]
    async fn automation_upcoming_returns_array_and_respects_capability_gate() {
        let mut caps = Capabilities {
            schema: 1,
            items: std::collections::BTreeMap::new(),
            ..Default::default()
        };
        assert!(!is_capability_available(
            None,
            CapabilityId::AutomationsUpcoming
        ));
        assert!(!is_capability_available(
            Some(&caps),
            CapabilityId::AutomationsUpcoming
        ));
        caps.items.insert(
            "automations.upcoming".to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            },
        );
        assert!(!is_capability_available(
            Some(&caps),
            CapabilityId::AutomationsUpcoming
        ));
        caps.items.insert(
            "automations.upcoming".to_string(),
            CapabilityState::Available,
        );
        assert!(is_capability_available(
            Some(&caps),
            CapabilityId::AutomationsUpcoming
        ));

        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!([
                    {
                        "automationId": "a1",
                        "projectId": null,
                        "name": "Daily Digest",
                        "workKey": null,
                        "at": "2026-12-22T09:00:00Z",
                        "skipped": false
                    }
                ]),
            ),
            (200, json!([])),
        ])
        .await;
        let client = make_client(base);
        let first = client.list_upcoming_automations().await.unwrap();
        assert_eq!(first.as_array().map(Vec::len), Some(1));
        let empty = client.list_upcoming_automations().await.unwrap();
        assert_eq!(empty.as_array().map(Vec::len), Some(0));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("GET /api/automations/upcoming ")
        );
    }

    #[tokio::test]
    async fn automation_edit_fetches_current_definition_and_handles_404() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({
                    "id": "auto-42",
                    "name": "Nightly Check",
                    "enabled": true,
                    "trigger": { "type": "cron", "expression": "0 2 * * *" },
                    "action": { "type": "prompt", "prompt": "check" }
                }),
            ),
            (
                404,
                json!({ "error": { "code": "not_found", "message": "missing" } }),
            ),
        ])
        .await;
        let client = make_client(base);
        let rec = client.get_automation("auto-42").await.unwrap();
        assert_eq!(rec.id, "auto-42");
        assert_eq!(rec.name, "Nightly Check");
        let err = client.get_automation("auto-missing").await.unwrap_err();
        assert!(matches!(err, DeskError::HttpStatus { status: 404, .. }));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("GET /api/automations/auto-42 ")
        );
        assert!(
            reqs[1]
                .request_line
                .starts_with("GET /api/automations/auto-missing ")
        );
    }

    #[tokio::test]
    async fn factory_lesson_delete_returns_ok_boolean_and_preserves_false() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (200, json!({ "ok": true })),
            (200, json!({ "ok": false })),
        ])
        .await;
        let client = make_client(base);
        let deleted = client
            .delete_factory_lesson("proj-1", "les-1")
            .await
            .unwrap();
        assert_eq!(deleted.get("ok").and_then(Value::as_bool), Some(true));
        let failed = client
            .delete_factory_lesson("proj-1", "les-2")
            .await
            .unwrap();
        assert_eq!(failed.get("ok").and_then(Value::as_bool), Some(false));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("DELETE /api/projects/proj-1/factory/lessons/les-1 ")
        );
    }

    #[tokio::test]
    async fn session_work_items_loads_ordered_response() {
        let (base, recorded, handle) = spawn_mock_server(vec![(
            200,
            json!({
                "seq": 7,
                "workItems": [
                    {
                        "id": "wi-1",
                        "sessionId": "s-1",
                        "originTurnSeq": 1,
                        "title": "Verify wire",
                        "status": "open"
                    }
                ]
            }),
        )])
        .await;
        let client = make_client(base);
        let resp = client.get_session_work_items("s-1").await.unwrap();
        assert_eq!(resp.seq, Some(7));
        assert_eq!(resp.work_items.len(), 1);
        assert_eq!(resp.work_items[0].id, "wi-1");
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("GET /api/sessions/s-1/work-items ")
        );
    }

    #[tokio::test]
    async fn session_work_items_mutations_send_expected_revision_and_idempotency_key_and_read_history()
     {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                201,
                json!({
                    "seq": 8,
                    "workItems": [
                        {
                            "id": "wi-2",
                            "sessionId": "s-1",
                            "originTurnSeq": 2,
                            "title": "새 할 일",
                            "verbatimConstraint": "실패하면 글 유지",
                            "status": "open",
                            "doneReport": null,
                            "revision": 1
                        }
                    ]
                }),
            ),
            (
                200,
                json!({
                    "seq": 9,
                    "workItems": [
                        {
                            "id": "wi-2",
                            "sessionId": "s-1",
                            "originTurnSeq": 2,
                            "title": "새 할 일",
                            "verbatimConstraint": "실패하면 글 유지",
                            "status": "in_progress",
                            "doneReport": {
                                "evidence": "cargo test 통과",
                                "reportedAt": "2026-12-27T04:00:00Z"
                            },
                            "revision": 4
                        }
                    ]
                }),
            ),
            (
                200,
                json!({
                    "sessionId": "s-1",
                    "history": [
                        {
                            "id": 10,
                            "sessionId": "s-1",
                            "workItemId": "wi-2",
                            "revision": 4,
                            "action": "transitioned",
                            "actor": "user_host",
                            "fromStatus": "open",
                            "toStatus": "in_progress",
                            "title": "새 할 일",
                            "createdAt": "2026-12-25T05:00:00Z"
                        }
                    ]
                }),
            ),
        ])
        .await;
        let client = make_client(base);
        let created = client
            .create_session_work_item(
                "s-1",
                "새 할 일",
                Some("실패하면 글 유지"),
                Some("wi-key-1"),
            )
            .await
            .unwrap();
        assert_eq!(created.seq, Some(8));
        assert_eq!(created.work_items[0].revision, 1);
        assert!(created.work_items[0].done_report.is_none());

        let updated = client
            .transition_session_work_item("s-1", "wi-2", "in_progress", None, 3)
            .await
            .unwrap();
        assert_eq!(updated.seq, Some(9));
        assert_eq!(updated.work_items[0].revision, 4);
        assert_eq!(
            updated.work_items[0]
                .done_report
                .as_ref()
                .map(|r| (r.evidence.as_str(), r.reported_at.as_str())),
            Some(("cargo test 통과", "2026-12-27T04:00:00Z"))
        );

        let history = client.get_session_work_item_history("s-1").await.unwrap();
        assert_eq!(history.history.len(), 1);
        assert_eq!(history.history[0].revision, 4);
        assert_eq!(history.history[0].action, "transitioned");
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("POST /api/sessions/s-1/work-items ")
        );
        let create_body: Value = serde_json::from_str(&reqs[0].body).unwrap();
        assert_eq!(create_body["title"], "새 할 일");
        assert_eq!(create_body["verbatimConstraint"], "실패하면 글 유지");
        assert_eq!(create_body["idempotencyKey"], "wi-key-1");

        assert!(
            reqs[1]
                .request_line
                .starts_with("PATCH /api/sessions/s-1/work-items/wi-2 ")
        );
        let patch_body: Value = serde_json::from_str(&reqs[1].body).unwrap();
        assert_eq!(patch_body["status"], "in_progress");
        assert_eq!(patch_body["expectedRevision"], 3);
        assert!(patch_body.get("evidenceRef").is_none());

        assert!(
            reqs[2]
                .request_line
                .starts_with("GET /api/sessions/s-1/work-items/history ")
        );
    }

    #[tokio::test]
    async fn routine_preview_never_invokes_live_run_and_decodes_warnings() {
        let (base, recorded, handle) = spawn_mock_server(vec![(
            200,
            json!({
                "ok": false,
                "botId": "bot-1",
                "routineId": "rt-1",
                "routineRemainedPaused": true,
                "externalWritesAttempted": 0,
                "state": "paused",
                "summary": "paused preview",
                "dryRun": {
                    "valid": true,
                    "wouldExecute": false,
                    "nextRunLabel": "2026-12-22 09:00",
                    "warnings": ["quiet hours active"],
                    "errors": []
                }
            }),
        )])
        .await;
        let client = make_client(base);
        let preview = client
            .dry_run_bot_routine_preview("bot-1", "rt-1")
            .await
            .unwrap();
        assert!(!preview.ok);
        assert!(preview.routine_remained_paused);
        assert_eq!(preview.external_writes_attempted, 0);
        assert_eq!(preview.dry_run.warnings, vec!["quiet hours active"]);
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("POST /api/bots/bot-1/routines/rt-1/run ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
            json!({ "dryRun": true })
        );
    }

    #[tokio::test]
    async fn bot_and_room_triangulation_send_empty_object_and_surface_errors() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({
                    "botId": "b-1",
                    "blockId": "blk-1",
                    "triangulation": null
                }),
            ),
            (
                503,
                json!({ "error": { "code": "triangulation_disabled", "message": "off" } }),
            ),
            (
                200,
                json!({
                    "roomId": "r-1",
                    "cardId": "c-1",
                    "triangulation": null
                }),
            ),
            (
                403,
                json!({ "error": { "code": "subscription_owner_only_required", "message": "owner" } }),
            ),
        ])
        .await;
        let client = make_client(base);
        let bot_ok = client.triangulate_bot_genui("b-1", "blk-1").await.unwrap();
        assert_eq!(bot_ok.bot_id, "b-1");
        assert_eq!(bot_ok.block_id, "blk-1");
        let bot_err = client
            .triangulate_bot_genui("b-1", "blk-2")
            .await
            .unwrap_err();
        assert!(matches!(bot_err, DeskError::HttpStatus { status: 503, .. }));
        let room_ok = client.triangulate_room_card("r-1", "c-1").await.unwrap();
        assert_eq!(room_ok.room_id, "r-1");
        assert_eq!(room_ok.card_id, "c-1");
        let room_err = client
            .triangulate_room_card("r-1", "c-2")
            .await
            .unwrap_err();
        assert!(matches!(
            room_err,
            DeskError::HttpStatus { status: 403, .. }
        ));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("POST /api/bots/b-1/genui/blk-1/triangulate ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
            json!({})
        );
        assert!(
            reqs[2]
                .request_line
                .starts_with("POST /api/rooms/r-1/cards/c-1/triangulate ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[2].body).unwrap(),
            json!({})
        );
    }

    #[tokio::test]
    async fn incident_draft_detail_decodes_snake_case_and_404() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({
                    "draft_id": "d-1",
                    "owner_repo": "org/repo",
                    "visibility": "private",
                    "tracking": { "status": "local" }
                }),
            ),
            (
                404,
                json!({ "error": { "code": "draft_not_found", "message": "missing" } }),
            ),
        ])
        .await;
        let client = make_client(base);
        let detail = client.get_incident_draft("d-1").await.unwrap();
        assert_eq!(detail.get("draft_id").and_then(Value::as_str), Some("d-1"));
        assert_eq!(
            detail.get("owner_repo").and_then(Value::as_str),
            Some("org/repo")
        );
        let err = client.get_incident_draft("d-missing").await.unwrap_err();
        assert!(matches!(err, DeskError::HttpStatus { status: 404, .. }));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("GET /api/af/incidents/drafts/d-1 ")
        );
    }

    #[tokio::test]
    async fn network_toggle_puts_enabled_only_and_surfaces_403() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({ "enabled": true, "port": 39100, "hasPassword": true }),
            ),
            (
                403,
                json!({ "error": { "code": "local_ingress_required", "message": "local" } }),
            ),
        ])
        .await;
        let client = make_client(base);
        let status = client.set_network_enabled(true).await.unwrap();
        assert!(status.enabled);
        assert_eq!(status.port, 39100);
        assert!(status.password_set);
        let err = client.set_network_enabled(false).await.unwrap_err();
        assert!(matches!(err, DeskError::HttpStatus { status: 403, .. }));
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(reqs[0].request_line.starts_with("PUT /api/network "));
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
            json!({ "enabled": true })
        );
    }

    #[tokio::test]
    async fn composition_detail_sends_project_query_and_item_id() {
        let (base, recorded, handle) = spawn_mock_server(vec![(
            200,
            json!({
                "project": "proj-9",
                "kit": { "installed": true },
                "hasLiveRuns": true,
                "activeRunCount": 2,
                "item": {
                    "id": "core-stage1",
                    "selector": "core-stage1",
                    "label": "Core Stage 1",
                    "summary": "Core stage 1 summary",
                    "source": "builtin",
                    "readOnly": true,
                    "valid": true
                }
            }),
        )])
        .await;
        let client = make_client(base);
        let detail = client
            .get_af_composition("proj-9", "core-stage1")
            .await
            .unwrap();
        assert_eq!(detail.project, "proj-9");
        assert_eq!(detail.item.id, "core-stage1");
        assert!(detail.item.read_only);
        assert!(detail.has_live_runs);
        assert_eq!(detail.active_run_count, 2);
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("GET /api/af/compositions/core-stage1?project=proj-9 ")
        );
    }

    #[tokio::test]
    async fn pack_install_approval_two_step_uses_exact_routes_and_payloads() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({
                    "approval": {
                        "approvalId": "apr-77",
                        "intentId": "int-1",
                        "policyEpoch": 3
                    }
                }),
            ),
            (
                200,
                json!({
                    "approved": true,
                    "approvalId": "apr-77"
                }),
            ),
        ])
        .await;
        let client = make_client(base);
        let created = client
            .create_pack_install_approval(&CreateInstallApprovalRequest {
                intent_id: "int-1".to_string(),
                payload_sha256: "a".repeat(64),
                policy_epoch: Some(3),
            })
            .await
            .unwrap();
        assert_eq!(created.approval.approval_id, "apr-77");
        let approved = client
            .approve_pack_install_approval(&created.approval.approval_id)
            .await
            .unwrap();
        assert!(approved.approved);
        assert_eq!(approved.approval_id, "apr-77");
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("POST /api/bots/packs/install-approvals ")
        );
        assert!(
            reqs[1]
                .request_line
                .starts_with("POST /api/bots/packs/install-approvals/apr-77/approve ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[1].body).unwrap(),
            json!({})
        );
    }

    #[tokio::test]
    async fn github_issues_and_prs_preserve_connection_and_sync_metadata() {
        let (base, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({
                    "connection": { "connected": true },
                    "sync": { "projectId": "p-1", "lastSyncAt": "2026-12-22T01:00:00Z" },
                    "issues": [{ "number": 10, "title": "Fix wire", "state": "open" }]
                }),
            ),
            (
                200,
                json!({
                    "connection": { "connected": true },
                    "sync": { "projectId": "p-1", "lastSyncAt": "2026-12-22T01:05:00Z" },
                    "prs": [{ "number": 20, "title": "Wire PR", "state": "open" }]
                }),
            ),
        ])
        .await;
        let client = make_client(base);
        let issues = client
            .list_project_github_issues_response("p-1")
            .await
            .unwrap();
        assert_eq!(issues.connection.as_ref().map(|c| c.connected), Some(true));
        assert_eq!(
            issues.sync.as_ref().and_then(|s| s.last_sync_at.as_deref()),
            Some("2026-12-22T01:00:00Z")
        );
        assert_eq!(issues.issues.len(), 1);

        let prs = client
            .list_project_github_prs_response("p-1")
            .await
            .unwrap();
        assert_eq!(
            prs.sync.as_ref().and_then(|s| s.last_sync_at.as_deref()),
            Some("2026-12-22T01:05:00Z")
        );
        assert_eq!(prs.prs.len(), 1);
        handle.await.unwrap();

        let reqs = recorded.lock().unwrap();
        assert!(
            reqs[0]
                .request_line
                .starts_with("GET /api/projects/p-1/github/issues ")
        );
        assert!(
            reqs[1]
                .request_line
                .starts_with("GET /api/projects/p-1/github/prs ")
        );
    }
}

#[test]
fn refusal_message_returns_sanitized_server_reason_for_refusal_statuses() {
    let refusal = |status: u16, body: &str| {
        desk_protocol::DeskError::HttpStatus {
            status,
            message: body.to_string(),
        }
        .refusal_message()
    };
    assert_eq!(
        refusal(
            403,
            r#"{"error":{"code":"brand_new_refusal","message":" 새 거절 까닭 "}}"#
        ),
        Some("새 거절 까닭".to_string())
    );
    assert_eq!(
        refusal(
            409,
            r#"{"error":{"code":"invalid_session_cwd","message":"이 프로젝트 폴더의 실제 위치를 확인할 수 없어요."}}"#
        ),
        Some("이 프로젝트 폴더의 실제 위치를 확인할 수 없어요.".to_string())
    );
    assert_eq!(
        refusal(
            400,
            r#"{"error":{"code":"invalid_headroom_selection","message":"unsupported selection"}}"#
        ),
        Some("unsupported selection".to_string())
    );
    assert_eq!(
        refusal(
            422,
            r#"{"error":{"code":"validation_failed","message":"폴더 경로가 비어 있어요."}}"#
        ),
        Some("폴더 경로가 비어 있어요.".to_string())
    );
    let scrubbed = refusal(
        403,
        "{\"error\":{\"code\":\"protected_path\",\"message\":\"\\u001b[31mblocked\\u001b[0m\\nBearer secret-jwt \\u202Esk-ant-123456\"}}",
    )
    .expect("sanitized message");
    assert_eq!(scrubbed, "blocked Bearer [REDACTED] [REDACTED]");
    for body in [
        "",
        "{}",
        "not json",
        r#"{"error":{"code":"protected_path"}}"#,
        r#"{"error":{"code":"protected_path","message":" "}}"#,
        r#"{"error":{"code":"protected_path","message":"<!DOCTYPE html><html><body>err</body></html>"}}"#,
        r#"{"error":{"code":"protected_path","message":"<script>alert(1)</script>"}}"#,
        r#"{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"#,
    ] {
        assert_eq!(refusal(403, body), None, "{body}");
    }
    for status in [401, 404, 500, 502] {
        assert_eq!(
            refusal(status, r#"{"error":{"code":"other","message":"hidden"}}"#),
            None,
            "{status}"
        );
    }
}

#[test]
fn restore_files_request_validation_and_wire_json() {
    use desk_protocol::{RestoreFilesRequest, RestoreFilesResponse};

    let baseline = RestoreFilesRequest::for_session_baseline(vec![]);
    assert!(baseline.is_valid());
    assert_eq!(
        serde_json::to_value(&baseline).unwrap(),
        serde_json::json!({ "index": 0 })
    );
    let turn_req = RestoreFilesRequest::for_turn("turn-3".into(), vec!["src/lib.rs".into()]);
    assert!(turn_req.is_valid());
    assert_eq!(
        serde_json::to_value(&turn_req).unwrap(),
        serde_json::json!({ "turnId": "turn-3", "paths": ["src/lib.rs"] })
    );
    assert!(
        !RestoreFilesRequest {
            turn_id: Some("t1".into()),
            index: Some(0),
            paths: vec![],
        }
        .is_valid()
    );
    assert!(
        !RestoreFilesRequest {
            turn_id: None,
            index: None,
            paths: vec![],
        }
        .is_valid()
    );
    assert!(!RestoreFilesRequest::for_turn("   ".into(), vec!["src/lib.rs".into()]).is_valid());
    assert!(
        !RestoreFilesRequest {
            turn_id: None,
            index: Some((i64::MAX as u64) + 1),
            paths: vec!["src/lib.rs".into()],
        }
        .is_valid()
    );
    assert!(!RestoreFilesRequest::for_session_baseline(vec!["  ".into()]).is_valid());
    let resp: RestoreFilesResponse = serde_json::from_value(serde_json::json!({
        "index": 1,
        "restored": ["src/lib.rs"],
        "deleted": ["src/new.rs"],
        "lessonCaptureFailed": false
    }))
    .unwrap();
    assert_eq!(resp.index, 1);
    assert_eq!(resp.restored, vec!["src/lib.rs"]);
    assert_eq!(resp.deleted, vec!["src/new.rs"]);
    assert!(!resp.lesson_capture_failed);
}

#[test]
fn session_effective_autonomy_deserializes_and_updates_via_domain_event() {
    let capped: Session = serde_json::from_value(json!({
        "id": "sess-cap-1",
        "provider": "future-provider-z",
        "autonomy": "full",
        "effectiveAutonomy": "supervised",
        "status": "idle"
    }))
    .expect("decode capped session");
    assert_eq!(capped.autonomy.as_deref(), Some("full"));
    assert_eq!(capped.effective_autonomy.as_deref(), Some("supervised"));

    let legacy: Session = serde_json::from_value(json!({
        "id": "sess-legacy-1",
        "provider": "future-provider-z",
        "autonomy": "auto",
        "status": "idle"
    }))
    .expect("decode legacy session");
    assert_eq!(legacy.effective_autonomy, None);
    let encoded_legacy = serde_json::to_value(&legacy).expect("encode legacy session");
    assert!(encoded_legacy.get("effectiveAutonomy").is_none());

    let mut snap = sample_snapshot(1);
    let created = RawEventEnvelope {
        seq: 2,
        session_id: Some("sess-cap-1".to_string()),
        event_type: "session.created".to_string(),
        payload: json!({ "session": capped }),
        ts: "2026-12-27T09:00:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &created),
        AppliedEvent::Applied
    );
    assert_eq!(
        snap.sessions[0].effective_autonomy.as_deref(),
        Some("supervised")
    );

    let updated = RawEventEnvelope {
        seq: 3,
        session_id: Some("sess-cap-1".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-cap-1",
                "provider": "future-provider-z",
                "autonomy": "full",
                "effectiveAutonomy": "read_only",
                "status": "idle"
            }
        }),
        ts: "2026-12-27T09:01:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &updated),
        AppliedEvent::Applied
    );
    assert_eq!(snap.sessions[0].autonomy.as_deref(), Some("full"));
    assert_eq!(
        snap.sessions[0].effective_autonomy.as_deref(),
        Some("read_only")
    );

    let replay_omitted = RawEventEnvelope {
        seq: 4,
        session_id: Some("sess-cap-1".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-cap-1",
                "provider": "future-provider-z",
                "autonomy": "full",
                "status": "running"
            }
        }),
        ts: "2026-12-27T09:02:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &replay_omitted),
        AppliedEvent::Applied
    );
    assert_eq!(snap.sessions[0].status, SessionStatus::Running);
    assert_eq!(
        snap.sessions[0].effective_autonomy.as_deref(),
        Some("read_only")
    );

    let replay_lowered = RawEventEnvelope {
        seq: 5,
        session_id: Some("sess-cap-1".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-cap-1",
                "provider": "future-provider-z",
                "autonomy": "supervised",
                "effectiveAutonomy": "auto",
                "status": "idle"
            }
        }),
        ts: "2026-12-27T09:03:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &replay_lowered),
        AppliedEvent::Applied
    );
    let replay_omitted_lower = RawEventEnvelope {
        seq: 6,
        session_id: Some("sess-cap-1".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-cap-1",
                "provider": "future-provider-z",
                "autonomy": "supervised",
                "status": "idle"
            }
        }),
        ts: "2026-12-27T09:04:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &replay_omitted_lower),
        AppliedEvent::Applied
    );
    assert_eq!(
        snap.sessions[0].effective_autonomy.as_deref(),
        Some("supervised")
    );

    let replay_omitted_unknown = RawEventEnvelope {
        seq: 7,
        session_id: Some("sess-cap-1".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-cap-1",
                "provider": "future-provider-z",
                "autonomy": "future-narrow-tier",
                "status": "idle"
            }
        }),
        ts: "2026-12-27T09:05:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut snap, &replay_omitted_unknown),
        AppliedEvent::Applied
    );
    assert_eq!(
        snap.sessions[0].effective_autonomy.as_deref(),
        Some("read_only")
    );
}

#[test]
fn session_limit_resume_and_turn_error_resets_at_round_trip_and_domain_updates() {
    use desk_protocol::{Item, LimitResumeState, SessionSnapshot, Turn};

    let scheduled: Session = serde_json::from_value(json!({
        "id": "sess-lr-1",
        "provider": "claude",
        "status": "failed",
        "limitResume": {
            "state": "scheduled",
            "failedTurnId": "turn-1",
            "resumeAt": "2099-01-01T00:01:00Z",
            "reason": null
        }
    }))
    .expect("scheduled limitResume");
    let lr = scheduled.limit_resume.as_ref().expect("present");
    assert_eq!(lr.state, LimitResumeState::Scheduled);
    assert!(lr.is_scheduled());
    assert_eq!(lr.scheduled_resume_at(), Some("2099-01-01T00:01:00Z"));
    assert!(lr.matches_turn(Some("turn-1")));
    assert!(!lr.matches_turn(Some("turn-2")));
    assert_eq!(lr.reason_code(), None);

    let not_scheduled: Session = serde_json::from_value(json!({
        "id": "sess-lr-2",
        "provider": "codex",
        "status": "failed",
        "limitResume": {
            "state": "not_scheduled",
            "failedTurnId": "turn-2",
            "resumeAt": null,
            "reason": "account_changed"
        }
    }))
    .expect("not_scheduled limitResume");
    let nlr = not_scheduled.limit_resume.as_ref().expect("present");
    assert_eq!(nlr.state, LimitResumeState::NotScheduled);
    assert!(!nlr.is_scheduled());
    assert_eq!(nlr.scheduled_resume_at(), None);
    assert_eq!(nlr.reason_code(), Some("account_changed"));

    let missing_resume_at: Session = serde_json::from_value(json!({
        "id": "sess-lr-3",
        "provider": "claude",
        "status": "failed",
        "limitResume": {
            "state": "scheduled",
            "failedTurnId": "turn-3",
            "resumeAt": null
        }
    }))
    .expect("scheduled without resumeAt");
    assert!(
        !missing_resume_at
            .limit_resume
            .as_ref()
            .expect("present")
            .is_scheduled()
    );

    let invalid_resume_at: Session = serde_json::from_value(json!({
        "id": "sess-lr-4",
        "provider": "claude",
        "status": "failed",
        "limitResume": {
            "state": "scheduled",
            "failedTurnId": "turn-4",
            "resumeAt": "not-a-timestamp"
        }
    }))
    .expect("scheduled with invalid resumeAt");
    assert!(
        !invalid_resume_at
            .limit_resume
            .as_ref()
            .expect("present")
            .is_scheduled()
    );

    let unknown_state: Session = serde_json::from_value(json!({
        "id": "sess-lr-5",
        "provider": "claude",
        "status": "failed",
        "limitResume": {
            "state": "future_state",
            "failedTurnId": "turn-5",
            "resumeAt": "2099-01-01T00:01:00Z"
        }
    }))
    .expect("unknown state fails closed");
    let ulr = unknown_state.limit_resume.as_ref().expect("present");
    assert_eq!(ulr.state, LimitResumeState::Unknown);
    assert!(!ulr.is_scheduled());
    assert_eq!(ulr.reason_code(), None);

    let malformed: Session = serde_json::from_value(json!({
        "id": "sess-lr-6",
        "provider": "claude",
        "status": "failed",
        "limitResume": "unexpected"
    }))
    .expect("malformed limitResume fails closed to None");
    assert_eq!(malformed.limit_resume, None);

    let legacy: Session = serde_json::from_value(json!({
        "id": "sess-lr-7",
        "provider": "claude",
        "status": "idle"
    }))
    .expect("legacy session without limitResume");
    assert_eq!(legacy.limit_resume, None);

    let snap_with_error: SessionSnapshot = serde_json::from_value(json!({
        "seq": 10,
        "session": {
            "id": "sess-lr-snap",
            "provider": "claude",
            "status": "failed",
            "limitResume": {
                "state": "scheduled",
                "failedTurnId": "t-1",
                "resumeAt": "2099-01-01T00:01:00Z",
                "reason": null
            }
        },
        "turns": [
            {
                "id": "t-1",
                "threadId": "th-1",
                "sessionId": "sess-lr-snap",
                "status": "failed",
                "startedAt": "2026-12-27T09:00:00Z",
                "error": {
                    "code": "usage_limit_reached",
                    "message": "limit reached",
                    "resetsAt": "2099-01-01T00:00:00Z"
                }
            },
            {
                "id": "t-0",
                "threadId": "th-1",
                "sessionId": "sess-lr-snap",
                "status": "failed",
                "startedAt": "2026-12-27T08:00:00Z",
                "error": {
                    "code": "usage_limit_reached",
                    "message": "legacy error"
                }
            }
        ],
        "items": [
            {
                "sessionId": "sess-lr-snap",
                "threadId": "th-1",
                "turnId": "t-1",
                "position": 1,
                "item": {
                    "id": "err-1",
                    "kind": "error",
                    "status": "failed",
                    "error": {
                        "code": "usage_limit_reached",
                        "message": "limit reached",
                        "resetsAt": "2099-01-01T00:00:00Z"
                    }
                }
            }
        ]
    }))
    .expect("session snapshot with limitResume and resetsAt");
    let first_turn: &Turn = &snap_with_error.turns[0];
    assert_eq!(
        first_turn
            .error
            .as_ref()
            .and_then(|e| e.resets_at.as_deref()),
        Some("2099-01-01T00:00:00Z")
    );
    assert_eq!(
        snap_with_error.turns[1]
            .error
            .as_ref()
            .and_then(|e| e.resets_at.as_deref()),
        None
    );
    assert!(matches!(
        &snap_with_error.items[0].item,
        Item::Error(err) if err.error.resets_at.as_deref() == Some("2099-01-01T00:00:00Z")
    ));

    let mut desk_snap = sample_snapshot(1);
    let created = RawEventEnvelope {
        seq: 2,
        session_id: Some("sess-lr-ev".to_string()),
        event_type: "session.created".to_string(),
        payload: json!({
            "session": {
                "id": "sess-lr-ev",
                "provider": "claude",
                "status": "failed",
                "limitResume": {
                    "state": "scheduled",
                    "failedTurnId": "t-ev",
                    "resumeAt": "2099-01-01T00:01:00Z",
                    "reason": null
                }
            }
        }),
        ts: "2026-12-27T09:00:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut desk_snap, &created),
        AppliedEvent::Applied
    );
    assert!(
        desk_snap.sessions[0]
            .limit_resume
            .as_ref()
            .expect("scheduled")
            .is_scheduled()
    );

    let omitted_update = RawEventEnvelope {
        seq: 3,
        session_id: Some("sess-lr-ev".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-lr-ev",
                "provider": "claude",
                "status": "failed",
                "title": "renamed"
            }
        }),
        ts: "2026-12-27T09:01:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut desk_snap, &omitted_update),
        AppliedEvent::Applied
    );
    assert!(
        desk_snap.sessions[0]
            .limit_resume
            .as_ref()
            .expect("preserved when omitted")
            .is_scheduled()
    );

    let explicit_clear = RawEventEnvelope {
        seq: 4,
        session_id: Some("sess-lr-ev".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-lr-ev",
                "provider": "claude",
                "status": "idle",
                "limitResume": null
            }
        }),
        ts: "2026-12-27T09:02:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut desk_snap, &explicit_clear),
        AppliedEvent::Applied
    );
    assert_eq!(desk_snap.sessions[0].limit_resume, None);
}

#[test]
fn limit_notification_and_split_capabilities_fail_closed_and_preserve_domain_updates() {
    use desk_protocol::{
        CAPABILITIES_SCHEMA, Capabilities, CapabilityState, CapabilityUnavailableReason, DeskError,
        LimitNotificationState, LimitResumeMode, LimitResumeMutationErrorKind,
        SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID, SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID,
        SettingsDocument, is_limit_resume_split_available,
        is_sessions_limit_reset_notify_available, is_sessions_limit_resume_policy_available,
    };

    assert!(!is_limit_resume_split_available(None));
    let mut caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        ..Default::default()
    };
    caps.items.insert(
        SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID.to_string(),
        CapabilityState::Available,
    );
    assert!(is_sessions_limit_resume_policy_available(Some(&caps)));
    assert!(!is_sessions_limit_reset_notify_available(Some(&caps)));
    assert!(!is_limit_resume_split_available(Some(&caps)));

    caps.items.insert(
        SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID.to_string(),
        CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        },
    );
    assert!(!is_limit_resume_split_available(Some(&caps)));

    caps.items.insert(
        SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID.to_string(),
        CapabilityState::Available,
    );
    assert!(is_limit_resume_split_available(Some(&caps)));

    let legacy_settings = SettingsDocument::from_snapshot_value(&json!({
        "sessions": { "autoRetry": true }
    }));
    assert_eq!(legacy_settings.sessions.limit_resume_mode, None);

    let invalid_settings = SettingsDocument::from_snapshot_value(&json!({
        "sessions": { "autoRetry": false, "limitResumeMode": "unexpected_mode" }
    }));
    assert_eq!(invalid_settings.sessions.limit_resume_mode, None);

    let split_settings = SettingsDocument::from_snapshot_value(&json!({
        "sessions": { "autoRetry": false, "limitResumeMode": "notify" }
    }));
    assert!(!split_settings.sessions.auto_retry);
    assert_eq!(
        split_settings.sessions.limit_resume_mode,
        Some(LimitResumeMode::Notify)
    );

    let mut desk_snap = sample_snapshot(1);
    let created = RawEventEnvelope {
        seq: 2,
        session_id: Some("sess-ln-ev".to_string()),
        event_type: "session.created".to_string(),
        payload: json!({
            "session": {
                "id": "sess-ln-ev",
                "provider": "claude",
                "status": "failed",
                "limitResume": {
                    "state": "not_scheduled",
                    "failedTurnId": "t-ln",
                    "resumeAt": null,
                    "reason": "notify_only"
                },
                "limitNotification": {
                    "state": "scheduled",
                    "failedTurnId": "t-ln",
                    "notifyAt": "2099-01-01T00:01:00Z",
                    "notifiedAt": null,
                    "reason": null,
                    "revision": "rev-1"
                }
            }
        }),
        ts: "2026-12-31T09:00:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut desk_snap, &created),
        AppliedEvent::Applied
    );
    let ln = desk_snap.sessions[0]
        .limit_notification
        .as_ref()
        .expect("scheduled limitNotification");
    assert_eq!(ln.state, LimitNotificationState::Scheduled);
    assert!(ln.is_scheduled());
    assert_eq!(ln.normalized_revision(), Some("rev-1"));

    let omitted_update = RawEventEnvelope {
        seq: 3,
        session_id: Some("sess-ln-ev".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-ln-ev",
                "provider": "claude",
                "status": "failed",
                "title": "renamed"
            }
        }),
        ts: "2026-12-31T09:01:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut desk_snap, &omitted_update),
        AppliedEvent::Applied
    );
    assert!(
        desk_snap.sessions[0]
            .limit_notification
            .as_ref()
            .expect("preserved when both limit fields omitted")
            .is_scheduled()
    );

    let cleared_views_update = RawEventEnvelope {
        seq: 4,
        session_id: Some("sess-ln-ev".to_string()),
        event_type: "session.updated".to_string(),
        payload: json!({
            "session": {
                "id": "sess-ln-ev",
                "provider": "claude",
                "status": "idle",
                "limitResume": null
            }
        }),
        ts: "2026-12-31T09:02:00.000Z".to_string(),
    };
    assert_eq!(
        apply_domain_event(&mut desk_snap, &cleared_views_update),
        AppliedEvent::Applied
    );
    assert_eq!(desk_snap.sessions[0].limit_resume, None);
    assert_eq!(desk_snap.sessions[0].limit_notification, None);

    assert_eq!(
        LimitResumeMutationErrorKind::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"code":"limit_resume_already_started"}"#.to_string(),
        }),
        LimitResumeMutationErrorKind::AlreadyStarted
    );
    assert_eq!(
        LimitResumeMutationErrorKind::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"code":"limit_resume_already_notified"}"#.to_string(),
        }),
        LimitResumeMutationErrorKind::AlreadyNotified
    );
    assert_eq!(
        LimitResumeMutationErrorKind::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"code":"limit_resume_not_pending"}"#.to_string(),
        }),
        LimitResumeMutationErrorKind::NotPending
    );
    assert_eq!(
        LimitResumeMutationErrorKind::from_desk_error(&DeskError::HttpStatus {
            status: 503,
            message: r#"{"code":"capability_unavailable"}"#.to_string(),
        }),
        LimitResumeMutationErrorKind::Unsupported
    );
}

#[test]
fn server_error_resets_at_ignores_non_string_json_values() {
    use desk_protocol::ServerErrorInfo;

    for raw in [
        json!(12345),
        json!(true),
        json!({"at": "2099-01-01T00:00:00Z"}),
        json!(["x"]),
    ] {
        let info: ServerErrorInfo = serde_json::from_value(json!({
            "code": "usage_limit_reached",
            "message": "limit reached",
            "resetsAt": raw
        }))
        .expect("non-string resetsAt must not fail deserialization");
        assert_eq!(info.resets_at, None);
    }

    let valid: ServerErrorInfo = serde_json::from_value(json!({
        "code": "usage_limit_reached",
        "message": "limit reached",
        "resetsAt": "2099-01-01T00:00:00Z"
    }))
    .expect("string resetsAt");
    assert_eq!(valid.resets_at.as_deref(), Some("2099-01-01T00:00:00Z"));
}

#[test]
fn af_compositions_decode_team_pin_variants_and_stay_backward_compatible() {
    use desk_protocol::{
        AfCompositionDetailResponse, AfCompositionListResponse, AfTeamCompositionPin,
    };

    let legacy_list: AfCompositionListResponse = serde_json::from_value(json!({
        "project": "proj-legacy",
        "kit": {},
        "builtins": [{
            "id": "core-stage1",
            "selector": "core-stage1",
            "source": "builtin",
            "label": "기본 1단계",
            "summary": "표준 흐름",
            "valid": true
        }],
        "customs": []
    }))
    .expect("legacy list without team pin fields");
    assert_eq!(legacy_list.pinned_composition, None);
    let legacy_item = &legacy_list.builtins[0];
    assert!(!legacy_item.pinned);
    assert_eq!(legacy_item.selectable, None);
    assert!(legacy_item.is_selectable());
    assert!(!legacy_item.is_blocked_by_team_pin());
    assert_eq!(legacy_item.blocked_reason, None);
    assert_eq!(legacy_item.team_pin_conflict, None);

    let pinned_list: AfCompositionListResponse = serde_json::from_value(json!({
        "project": "proj-pin",
        "kit": {},
        "hasLiveRuns": false,
        "activeRunCount": 0,
        "pinnedComposition": {
            "kind": "id",
            "id": "bugfix",
            "version": 1,
            "selector": "bugfix",
            "label": "bugfix@1",
            "routable": true,
            "reason": null,
            "source": ".agent-flow/team.yaml"
        },
        "builtins": [
            {
                "id": "core-stage1",
                "selector": "core-stage1",
                "source": "builtin",
                "label": "기본 1단계",
                "summary": "표준 흐름",
                "valid": true,
                "pinned": false,
                "selectable": false,
                "blockedReason": "the team pins bugfix@1",
                "teamPinConflict": {
                    "code": "composition_conflicts_team_pin",
                    "message": "the team pins bugfix@1",
                    "pinnedLabel": "bugfix@1",
                    "routable": true
                }
            },
            {
                "id": "bugfix",
                "selector": "bugfix",
                "source": "builtin",
                "label": "버그 수정",
                "summary": "수정 흐름",
                "valid": true,
                "pinned": true,
                "selectable": true
            }
        ],
        "customs": []
    }))
    .expect("pinned list");
    assert!(matches!(
        pinned_list.pinned_composition,
        Some(AfTeamCompositionPin::Id {
            ref id,
            version: 1,
            ref selector,
            routable: true,
            ..
        }) if id == "bugfix" && selector.as_deref() == Some("bugfix")
    ));
    assert!(!pinned_list.builtins[0].is_selectable());
    assert!(pinned_list.builtins[0].is_blocked_by_team_pin());
    assert_eq!(
        pinned_list.builtins[0]
            .team_pin_conflict
            .as_ref()
            .map(|c| c.pinned_label.as_str()),
        Some("bugfix@1")
    );
    assert!(pinned_list.builtins[1].pinned);
    assert!(pinned_list.builtins[1].is_selectable());
    assert!(!pinned_list.builtins[1].is_blocked_by_team_pin());

    let path_detail: AfCompositionDetailResponse = serde_json::from_value(json!({
        "project": "proj-path",
        "kit": {},
        "pinnedComposition": {
            "kind": "path",
            "path": ".agent-flow/compositions/team.yaml",
            "blobDigest": "abc123",
            "label": "the graph at .agent-flow/compositions/team.yaml",
            "routable": false,
            "reason": "path pin unsupported",
            "source": ".agent-flow/team.yaml"
        },
        "item": {
            "id": "core-stage1",
            "selector": "core-stage1",
            "source": "builtin",
            "label": "기본 1단계",
            "summary": "표준 흐름",
            "valid": true,
            "pinned": false,
            "selectable": false,
            "teamPinConflict": {
                "code": "composition_conflicts_team_pin",
                "message": "path pin unsupported",
                "pinnedLabel": "the graph at .agent-flow/compositions/team.yaml",
                "routable": false
            }
        }
    }))
    .expect("path pinned detail");
    assert!(matches!(
        path_detail.pinned_composition,
        Some(AfTeamCompositionPin::Path {
            ref path,
            ref blob_digest,
            routable: false,
            ..
        }) if path == ".agent-flow/compositions/team.yaml" && blob_digest == "abc123"
    ));
    assert!(path_detail.item.is_blocked_by_team_pin());

    let invalid_pin: AfTeamCompositionPin = serde_json::from_value(json!({
        "kind": "invalid",
        "label": ".agent-flow/team.yaml",
        "routable": false,
        "reason": "symlink rejected",
        "source": ".agent-flow/team.yaml"
    }))
    .expect("invalid pin");
    assert!(matches!(
        invalid_pin,
        AfTeamCompositionPin::Invalid {
            routable: false,
            reason: Some(ref reason),
            ..
        } if reason == "symlink rejected"
    ));

    let unknown_pin: AfTeamCompositionPin = serde_json::from_value(json!({
        "kind": "future_kind",
        "label": "future",
        "source": ".agent-flow/team.yaml"
    }))
    .expect("unknown pin kind stays forward compatible");
    assert_eq!(unknown_pin, AfTeamCompositionPin::Unknown);
}
