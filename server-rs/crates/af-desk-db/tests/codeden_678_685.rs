#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::path::PathBuf;

use af_desk_db::DeskDb;
use af_desk_db::session_lifecycle::find_active_session_by_work_key;
use serde_json::json;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn find_active_session_by_work_key_filters_active_and_project() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");

    let (completed_sess, _) = db
        .create_session(
            &json!({
                "projectId": "proj-a",
                "role": "agent",
                "workKey": "issue:10",
                "status": "completed"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create completed session");
    assert_eq!(completed_sess.status, "completed");

    let (active_a, _) = db
        .create_session(
            &json!({
                "projectId": "proj-a",
                "role": "agent",
                "workKey": "issue:10",
                "status": "running",
                "title": "#10 Active A"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active session");

    let (active_b, _) = db
        .create_session(
            &json!({
                "projectId": "proj-b",
                "role": "agent",
                "workKey": "issue:10",
                "status": "waiting",
                "title": "#10 Active B"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active session b");

    db.with_conn(|conn| {
        assert!(find_active_session_by_work_key(conn, Some("proj-a"), "")?.is_none());
        let found_a = find_active_session_by_work_key(conn, Some("proj-a"), "issue:10")?
            .expect("proj-a active session");
        assert_eq!(found_a.id, active_a.id);

        let found_b = find_active_session_by_work_key(conn, Some("proj-b"), "issue:10")?
            .expect("proj-b active session");
        assert_eq!(found_b.id, active_b.id);

        let found_any = find_active_session_by_work_key(conn, None, "issue:10")?
            .expect("any-project active session");
        assert!(found_any.id == active_a.id || found_any.id == active_b.id);
        Ok(())
    })
    .expect("query active sessions");

    db.set_session_archived(&active_a.id, true)
        .expect("archive active_a");
    db.with_conn(|conn| {
        assert!(find_active_session_by_work_key(conn, Some("proj-a"), "issue:10")?.is_none());
        Ok(())
    })
    .expect("archived session excluded");
}

#[test]
fn triage_report_deduplicates_active_work_and_accept_settles_without_conflict_card() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");

    let (report_res, seq1) = db
        .report_triage_ready(
            "proj-1",
            42,
            "Fix session leak",
            &json!({ "summary": "Needs fix" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report triage ready -> inbox");
    assert!(seq1 > 0);
    assert_eq!(report_res["status"], "inbox");
    assert_eq!(report_res["workKey"], "issue:42");
    assert_eq!(report_res["item"]["status"], "open");
    let item_id = report_res["item"]["id"]
        .as_str()
        .expect("item id")
        .to_string();

    let (report_dup, _) = db
        .report_triage_ready(
            "proj-1",
            42,
            "Fix session leak",
            &json!({ "summary": "Still open" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("duplicate open inbox report");
    assert_eq!(report_dup["status"], "inbox");
    assert_eq!(report_dup["item"]["id"], item_id);

    let (active_sess, _) = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "workKey": "issue:42",
                "status": "running",
                "title": "#42 Fix session leak"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active session");

    let (dedup_res, seq2) = db
        .report_triage_ready(
            "proj-1",
            42,
            "Fix session leak",
            &json!({ "summary": "Duplicate report" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("dedup active work");
    assert!(seq2 > seq1);
    assert_eq!(dedup_res["status"], "already_running");
    assert_eq!(dedup_res["workKey"], "issue:42");
    assert_eq!(dedup_res["existing"]["id"], active_sess.id);
    assert_eq!(dedup_res["settledCount"], 1);

    let settled = db.get_inbox_item(&item_id).expect("load settled inbox");
    assert_eq!(settled.status, "resolved");
    assert!(settled.resolved_at.is_some());
    let summary = settled
        .resolution
        .as_ref()
        .and_then(|r| r.get("summary"))
        .and_then(|v| v.as_str())
        .expect("resolution summary");
    assert!(summary.starts_with("Already being worked on:"));

    let (started_res, _) = db
        .report_triage_ready(
            "proj-1",
            99,
            "Auto start issue",
            &json!({ "policyAllowStart": true }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("policyAllowStart starts session");
    assert_eq!(started_res["status"], "started");
    assert_eq!(started_res["workKey"], "issue:99");
    assert_eq!(started_res["session"]["workKey"], "issue:99");

    let (report_accept, _) = db
        .report_triage_ready(
            "proj-1",
            55,
            "Race condition",
            &json!({ "summary": "Ask" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create open triage item for #55");
    let item_55_id = report_accept["item"]["id"]
        .as_str()
        .expect("item 55 id")
        .to_string();

    let (active_55, _) = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "workKey": "issue:55",
                "status": "waiting",
                "title": "#55 Race condition"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active #55 session");

    let (accept_conflict, _) = db
        .accept_triage_inbox_item(
            &item_55_id,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("accept settles on existing active work");
    assert_eq!(accept_conflict["item"]["status"], "resolved");
    assert_eq!(accept_conflict["start"]["status"], "conflict");
    assert_eq!(accept_conflict["start"]["existing"]["id"], active_55.id);
    let accept_summary = accept_conflict["item"]["resolution"]["summary"]
        .as_str()
        .expect("accept resolution summary");
    assert!(accept_summary.starts_with("Already being worked on:"));
    assert!(
        db.list_conflicts(Some("proj-1"))
            .expect("list conflicts")
            .is_empty()
    );

    let (report_fresh, _) = db
        .report_triage_ready(
            "proj-1",
            77,
            "Fresh issue",
            &json!({ "summary": "Start me" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create open triage item for #77");
    let item_77_id = report_fresh["item"]["id"]
        .as_str()
        .expect("item 77 id")
        .to_string();
    let (accept_ok, _) = db
        .accept_triage_inbox_item(
            &item_77_id,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("accept starts new session");
    assert_eq!(accept_ok["item"]["status"], "resolved");
    assert_eq!(accept_ok["start"]["status"], "started");
    assert_eq!(accept_ok["start"]["session"]["workKey"], "issue:77");
}

#[test]
fn runner_lifecycle_events_transition_orchestrator_and_project_sessions() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");

    let (orch, _) = db
        .create_session(
            &json!({
                "role": "orchestrator",
                "title": "Main Orchestrator",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create orchestrator");
    assert!(orch.project_id.is_none());

    let msg_res = db
        .append_session_turn_message(
            &orch.id,
            "messages",
            &json!({ "text": "hello" }),
            TurnOrigin::Host,
        )
        .expect("start orchestrator turn");
    let turn_id = msg_res["turnId"].as_str().expect("turnId").to_string();
    assert_eq!(db.get_session(&orch.id).expect("get").status, "running");

    let (updated_orch, seq1) = db
        .apply_runner_session_lifecycle_event(
            "turn.completed",
            &json!({ "sessionId": orch.id, "turnId": turn_id }),
        )
        .expect("apply turn.completed")
        .expect("session updated");
    assert!(seq1 > 0);
    assert_eq!(updated_orch.status, "idle");
    assert!(updated_orch.ended_at.is_none());

    let orch_turns = db.list_turns(&orch.id).expect("list turns");
    assert_eq!(orch_turns.len(), 1);
    assert_eq!(orch_turns[0].status, "completed");
    assert!(orch_turns[0].completed_at.is_some());

    let _ = db
        .append_session_turn_message(
            &orch.id,
            "messages",
            &json!({ "text": "next turn" }),
            TurnOrigin::Host,
        )
        .expect("second orchestrator turn");
    let (after_end, _) = db
        .apply_runner_session_lifecycle_event(
            "SessionEnd",
            &json!({ "payload": { "session_id": orch.id } }),
        )
        .expect("apply SessionEnd")
        .expect("orchestrator updated on SessionEnd");
    assert_eq!(after_end.status, "idle");
    assert!(after_end.ended_at.is_none());
    let orch_turns_after = db.list_turns(&orch.id).expect("list turns");
    assert!(orch_turns_after.iter().all(|t| t.status == "completed"));

    let (proj_sess, _) = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "status": "running",
                "workKey": "issue:123"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create project session");
    let (failed_sess, _) = db
        .apply_runner_session_lifecycle_event(
            "turn.failed",
            &json!({ "sessionId": proj_sess.id, "error": { "message": "boom" } }),
        )
        .expect("apply turn.failed")
        .expect("session failed");
    assert_eq!(failed_sess.status, "failed");
    assert!(failed_sess.ended_at.is_some());

    assert!(
        db.apply_runner_session_lifecycle_event(
            "turn.completed",
            &json!({ "sessionId": proj_sess.id }),
        )
        .expect("terminal session ignored")
        .is_none()
    );

    let (cancel_sess, _) = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "status": "waiting"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting session");
    let (interrupted, _) = db
        .apply_runner_session_lifecycle_event(
            "turn.cancelled",
            &json!({ "sessionId": cancel_sess.id }),
        )
        .expect("apply turn.cancelled")
        .expect("session interrupted");
    assert_eq!(interrupted.status, "interrupted");
    assert!(interrupted.ended_at.is_some());

    assert!(
        db.apply_runner_session_lifecycle_event("turn.completed", &json!({}))
            .expect("missing sessionId")
            .is_none()
    );
    assert!(
        db.apply_runner_session_lifecycle_event(
            "turn.completed",
            &json!({ "sessionId": "nonexistent-session" })
        )
        .expect("unknown sessionId")
        .is_none()
    );
}

#[test]
fn triage_treats_idle_non_archived_session_as_active_work() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (project, _) = db
        .create_project(&json!({ "name": "IdleDedup", "path": "/tmp/idle-dedup" }))
        .expect("create project");
    let (idle_session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "agent",
                "status": "idle",
                "workKey": "issue:91"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create idle session");
    let (report, _) = db
        .report_triage_ready(
            &project.id,
            91,
            "Idle issue still active",
            &json!({ "issue": { "number": 91, "title": "Idle issue still active" } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report triage ready");
    assert_eq!(report["status"], "already_running");
    assert_eq!(report["existing"]["id"], idle_session.id);
}
