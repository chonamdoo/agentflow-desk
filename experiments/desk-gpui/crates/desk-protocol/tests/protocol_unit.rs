use std::path::PathBuf;

use desk_protocol::{
    AppliedEvent, DeskConfig, DiffChange, DiffFile, DiffLineKind, DiffResult, DiffScope, Project,
    PtyBinding, PtyBindingStore, PtyControlFrame, ParsedPtyFrame, RawEventEnvelope,
    RunnerConnectionStatus, RunnerState, ScrollbackTracker, Session, SessionStatus, Snapshot,
    VirtualDiffRow, WsServerMessage, apply_domain_event, flatten_diff, parse_pty_text_frame,
    parse_unified_patch,
};
use serde_json::json;

fn sample_snapshot(seq: u64) -> Snapshot {
    Snapshot {
        seq,
        server_version: "0.7.7".to_string(),
        generated_at: "2026-11-26T09:00:00.000Z".to_string(),
        settings: json!({}),
        projects: vec![Project {
            id: "proj-1".to_string(),
            name: "AgentFlow".to_string(),
            slug: "agentflow".to_string(),
            path: "/tmp/agentflow".to_string(),
            is_git_repo: true,
            default_branch: Some("main".to_string()),
            default_provider: Some("claude".to_string()),
            default_model: None,
            default_effort: None,
            autonomy: None,
            autonomy_mode: "assisted".to_string(),
            pinned: false,
            sort_order: 0,
            kind: "local".to_string(),
            github: None,
            created_at: "2026-11-26T00:00:00.000Z".to_string(),
            updated_at: "2026-11-26T00:00:00.000Z".to_string(),
            archived_at: None,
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
        runners: vec![],
        af: None,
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

    assert!(cfg.clone().with_pty_bindings_path("/tmp/desk/bindings.json").is_ok());
    assert!(cfg.clone().with_pty_bindings_path("/tmp/.git/agent-flow/runs/r1/ledger.jsonl").is_err());
    assert!(cfg.with_pty_bindings_path("/tmp/state/control.jsonl").is_err());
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
            "af_run": "run-123",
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
    assert_eq!(apply_domain_event(&mut snap, &stale), AppliedEvent::StaleSkipped);

    let unknown = RawEventEnvelope {
        seq: 43,
        session_id: None,
        event_type: "future.brand_new_event".to_string(),
        payload: json!({ "newField": [1, 2, 3] }),
        ts: "2026-11-26T09:10:02.000Z".to_string(),
    };
    assert_eq!(apply_domain_event(&mut snap, &unknown), AppliedEvent::UnknownSkipped);
    assert_eq!(snap.seq, 43);

    let unknown_ws: WsServerMessage =
        serde_json::from_str(r#"{"type":"future_message","foo":"bar"}"#).unwrap();
    assert_eq!(unknown_ws, WsServerMessage::Unknown);
}

#[test]
fn domain_reducer_applies_session_and_project_mutations() {
    let mut snap = sample_snapshot(1);

    let session = Session {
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
        autonomy: Some("auto".to_string()),
        status: SessionStatus::Running,
        cwd: "/tmp/agentflow".to_string(),
        worktree_path: None,
        branch: None,
        base_branch: None,
        runner_id: None,
        root_thread_id: None,
        archived_at: None,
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
    assert_eq!(apply_domain_event(&mut snap, &created), AppliedEvent::Applied);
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
    assert_eq!(apply_domain_event(&mut snap, &updated), AppliedEvent::Applied);
    assert_eq!(snap.archived_session_counts.get("proj-1"), Some(&1));
}

#[test]
fn pty_framing_and_scrollback_boundary_tracking() {
    let opened = parse_pty_text_frame("\u{0000}{\"type\":\"opened\",\"ptyId\":\"pty-1\",\"pid\":777,\"attached\":true}").unwrap();
    assert_eq!(
        opened,
        ParsedPtyFrame::Control(PtyControlFrame::Opened {
            pty_id: "pty-1".to_string(),
            pid: 777,
            attached: true,
        })
    );

    let exited = parse_pty_text_frame("\u{0000}{\"type\":\"exited\",\"ptyId\":\"pty-1\",\"exitCode\":0}").unwrap();
    assert_eq!(
        exited,
        ParsedPtyFrame::Control(PtyControlFrame::Exited {
            pty_id: "pty-1".to_string(),
            exit_code: Some(0),
        })
    );

    let err = parse_pty_text_frame("\u{0000}{\"type\":\"error\",\"message\":\"unknown_pty\"}").unwrap();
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
    assert_eq!(tracker.record_output("scrollback\n"), (desk_protocol::OutputOrigin::Scrollback, Some(11)));
    assert!(tracker.is_live());
    assert_eq!(tracker.record_output("live\n"), (desk_protocol::OutputOrigin::Live, None));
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
        let mut patch = format!("diff --git a/file_{f}.rs b/file_{f}.rs\n--- a/file_{f}.rs\n+++ b/file_{f}.rs\n@@ -1,250 +1,250 @@\n");
        for l in 0..250 {
            patch.push_str(&format!("-let old_{l} = {l};\n+let new_{l} = {};\n", l + 1));
        }
        files.push(DiffFile {
            path: format!("file_{f}.rs"),
            previous_path: None,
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
    assert!(rows.iter().any(|row| matches!(row, VirtualDiffRow::BinaryNotice { path, .. } if path == "logo.png")));
}
