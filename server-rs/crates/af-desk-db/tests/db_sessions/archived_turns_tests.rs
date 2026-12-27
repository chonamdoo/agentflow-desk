use serde_json::{Value, json};

use af_desk_db::archived_turns::ROLE_SESSIONS_CHANGED_CODE;
use af_desk_db::migrate::{DbError, DeskDb};
use af_desk_db::test_support::migrations_dir;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::write_usage::UsageInitiatorKind;

fn answering_session(db: &DeskDb, role: &str) -> String {
    let (session, _) = db
        .create_session(
            &json!({ "provider": "codex", "cwd": "/tmp", "role": role }),
            UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    for text in ["answering", "waiting in line"] {
        db.append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": text }),
            TurnOrigin::Owner,
        )
        .expect("append turn");
    }
    assert_eq!(turn_statuses(db, &session.id), ["running", "queued"]);
    session.id
}

fn turn_statuses(db: &DeskDb, session_id: &str) -> Vec<String> {
    db.session_snapshot(session_id, None)
        .expect("snapshot")
        .turns
        .into_iter()
        .map(|turn| turn.status)
        .collect()
}

fn cancelled_events(db: &DeskDb, session_id: &str) -> Vec<Value> {
    db.with_conn(|conn| {
        let mut statement = conn.prepare(
            "SELECT payload FROM events \
             WHERE session_id = ?1 AND type = 'agent.turn.cancelled' ORDER BY seq",
        )?;
        let payloads = statement
            .query_map([session_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(payloads
            .iter()
            .filter_map(|raw| serde_json::from_str(raw).ok())
            .collect())
    })
    .expect("events")
}

#[test]
fn archiving_ends_the_running_turn_and_leaves_the_line() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let session_id = answering_session(&db, "agent");

    db.set_session_archived(&session_id, true).expect("archive");
    assert_eq!(turn_statuses(&db, &session_id), ["interrupted", "queued"]);
    let events = cancelled_events(&db, &session_id);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["turn"]["status"], "interrupted");
    assert!(events[0]["turn"]["completedAt"].is_string());

    db.set_session_archived(&session_id, false)
        .expect("unarchive");
    assert_eq!(turn_statuses(&db, &session_id), ["interrupted", "queued"]);
    assert_eq!(cancelled_events(&db, &session_id).len(), 1);
}

#[test]
fn start_fresh_ends_the_turns_of_every_session_it_archives() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let mut open = [
        answering_session(&db, "orchestrator"),
        answering_session(&db, "orchestrator"),
    ];
    let other_role = answering_session(&db, "agent");
    let (fresh, _, mut archived) = db
        .ensure_role_session_with_archived(
            "orchestrator",
            None,
            true,
            &json!({ "provider": "codex", "cwd": "/tmp" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("start fresh");
    open.sort();
    archived.sort();
    assert_eq!(archived, open);

    for session_id in &archived {
        assert_eq!(turn_statuses(&db, session_id), ["interrupted", "queued"]);
        assert_eq!(cancelled_events(&db, session_id).len(), 1);
    }
    assert!(turn_statuses(&db, &fresh.id).is_empty());
    assert_eq!(
        db.open_role_session_ids("orchestrator", None)
            .expect("open role sessions"),
        [fresh.id]
    );
    assert_eq!(turn_statuses(&db, &other_role), ["running", "queued"]);
    assert!(cancelled_events(&db, &other_role).is_empty());
}

#[test]
fn start_fresh_archives_nothing_when_an_open_session_is_not_held() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let held = [answering_session(&db, "orchestrator")];
    let opened_since = answering_session(&db, "orchestrator");
    let body = json!({ "provider": "codex", "cwd": "/tmp" });
    let start_fresh = |held: &[String]| {
        db.replace_held_role_sessions(
            "orchestrator",
            None,
            held,
            &body,
            UsageInitiatorKind::Unknown,
        )
    };

    let refused = start_fresh(&held).expect_err("an open session is not held");
    assert!(
        matches!(
            refused,
            DbError::Conflict { code, .. } if code == ROLE_SESSIONS_CHANGED_CODE
        ),
        "{refused}"
    );
    for session_id in [&held[0], &opened_since] {
        assert_eq!(turn_statuses(&db, session_id), ["running", "queued"]);
        assert!(cancelled_events(&db, session_id).is_empty());
    }
    let mut open = db
        .open_role_session_ids("orchestrator", None)
        .expect("open role sessions");
    let mut both = [held[0].clone(), opened_since];
    open.sort();
    both.sort();
    assert_eq!(open, both);

    let (fresh, _, mut archived) = start_fresh(&both).expect("every open session is held");
    archived.sort();
    assert_eq!(archived, both);
    assert_eq!(
        db.open_role_session_ids("orchestrator", None)
            .expect("open role sessions"),
        std::slice::from_ref(&fresh.id)
    );

    db.set_session_archived(&fresh.id, true)
        .expect("archive the held session first");
    let (_, _, archived) =
        start_fresh(&[fresh.id]).expect("a held session that is already archived is fine");
    assert!(archived.is_empty());
}

fn held_state_of_turn(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
) -> (Option<String>, Option<String>) {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT held_state, held_reason FROM turns WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![session_id, turn_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    })
    .expect("turn held state")
}

fn held_state_of_queued_message(
    db: &DeskDb,
    session_id: &str,
    msg_id: &str,
) -> (Option<String>, Option<String>) {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT held_state, held_reason FROM queued_messages WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![session_id, msg_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    })
    .expect("queued_message held state")
}

#[test]
fn archiving_session_parks_queued_turns_and_messages_without_autodrain_on_unarchive() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (session, _) = db
        .create_session(
            &json!({ "provider": "codex", "cwd": "/tmp", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let running = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "answering" }),
            TurnOrigin::Owner,
        )
        .expect("running");
    let leftover_turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "old queued turn" }),
            TurnOrigin::Owner,
        )
        .expect("leftover turn");
    let tid = running["threadId"].as_str().expect("thread").to_string();
    let leftover_tid = leftover_turn["threadId"]
        .as_str()
        .expect("leftover thread")
        .to_string();
    let leftover_turn_id = leftover_turn["turnId"]
        .as_str()
        .expect("leftover turn id")
        .to_string();
    let (leftover_qm, _) = db
        .enqueue_session_message_with_sender(
            &session.id,
            &json!({ "text": "old queued msg" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("leftover qm");

    db.set_session_archived(&session.id, true).expect("archive");
    assert_eq!(
        held_state_of_turn(&db, &session.id, &leftover_turn_id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    assert_eq!(
        held_state_of_queued_message(&db, &session.id, &leftover_qm.id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    let listed = db.list_queued_messages(&session.id).expect("list");
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|m| m.state.is_none()));

    db.set_session_archived(&session.id, false)
        .expect("unarchive");
    assert!(
        db.next_queued_session_turn_with_attachments(&session.id)
            .expect("next turn")
            .is_none()
    );
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&session.id)
            .expect("peek qm"),
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Empty
    ));
    assert_eq!(
        db.start_queued_session_turn_checked(
            (&session.id, &leftover_tid, &leftover_turn_id),
            false,
            &std::collections::HashSet::new(),
            false,
            None,
        )
        .expect("checked start")
        .0,
        af_desk_db::PreStartTurnOutcome::BlockedByHeld
    );

    let fresh = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "new after unarchive" }),
            TurnOrigin::Owner,
        )
        .expect("new turn");
    assert_eq!(fresh["status"], "running");
    let fresh_turn_id = fresh["turnId"].as_str().expect("fresh id");
    let queued_after = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "queued after unarchive" }),
            TurnOrigin::Owner,
        )
        .expect("queued after");
    assert_eq!(queued_after["status"], "queued");
    let queued_after_id = queued_after["turnId"].as_str().expect("queued after id");
    let (fresh_qm, _) = db
        .enqueue_session_message_with_sender(
            &session.id,
            &json!({ "text": "new qm after unarchive" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("new qm");
    db.complete_session_turn(&session.id, &tid, fresh_turn_id, "ok", None, None)
        .expect("complete fresh");
    assert_eq!(
        db.next_queued_session_turn_with_attachments(&session.id)
            .expect("next turn after")
            .map(|(_, id, _, _)| id),
        Some(queued_after_id.to_string())
    );
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&session.id)
            .expect("peek qm while new queued turn is earlier"),
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Empty
    ));
    db.start_queued_session_turn(&session.id, &tid, queued_after_id)
        .expect("start queued after");
    db.complete_session_turn(&session.id, &tid, queued_after_id, "ok-2", None, None)
        .expect("complete queued after");
    assert!(
        db.next_queued_session_turn_with_attachments(&session.id)
            .expect("no more unheld turns")
            .is_none()
    );
    match db
        .peek_next_queued_message_for_drain(&session.id)
        .expect("peek qm after")
    {
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Ready(snap) => {
            assert_eq!(snap.record.id, fresh_qm.id);
        }
        _ => panic!("expected fresh_qm to be ready while leftover_qm stays parked"),
    }

    assert_eq!(
        db.start_queued_session_turn_checked_with_leftover(
            (&session.id, &leftover_tid, &leftover_turn_id),
            false,
            &std::collections::HashSet::new(),
            false,
            true,
            None,
        )
        .expect("explicit send-now leftover")
        .0,
        af_desk_db::PreStartTurnOutcome::Ready
    );
    assert_eq!(
        held_state_of_turn(&db, &session.id, &leftover_turn_id),
        (None, None)
    );
    assert_eq!(
        held_state_of_queued_message(&db, &session.id, &leftover_qm.id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
}

#[test]
fn archiving_project_parks_queued_rows_and_phone_disconnect_upgrades_leftover_to_held() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (project, _) = db
        .create_project(&json!({ "name": "ArchiveProj", "path": "/tmp/archive-proj" }))
        .expect("project");
    let (session, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "cwd": "/tmp/archive-proj", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("session");
    let device = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-phone-1".to_string(),
        device_name: Some("Phone One".to_string()),
    };
    db.register_mobile_device_state(&device.device_id)
        .expect("register device");
    let _running = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "active" }),
            TurnOrigin::Owner,
        )
        .expect("running");
    let phone_turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "from phone" }),
            TurnOrigin::Owner,
        )
        .expect("phone turn");
    let phone_turn_id = phone_turn["turnId"].as_str().expect("phone turn id");
    db.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE turns SET sender_device_id = ?1, sender_device_name = ?2 WHERE session_id = ?3 AND id = ?4",
            af_desk_db::rusqlite::params![
                &device.device_id,
                device.device_name.as_deref(),
                &session.id,
                phone_turn_id
            ],
        )?)
    })
    .expect("set sender device");
    let (phone_qm, _) = db
        .enqueue_session_message_with_sender(
            &session.id,
            &json!({ "text": "qm from phone" }),
            Some("user"),
            &[],
            Some(&device),
            None,
        )
        .expect("phone qm");

    db.archive_project(&project.id).expect("archive project");
    assert_eq!(
        held_state_of_turn(&db, &session.id, phone_turn_id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    assert_eq!(
        held_state_of_queued_message(&db, &session.id, &phone_qm.id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );

    assert!(
        db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&device.device_id))
            .expect("disconnect")
    );
    assert_eq!(
        held_state_of_turn(&db, &session.id, phone_turn_id),
        (
            Some(af_desk_db::HELD_STATE_HELD.to_string()),
            Some(af_desk_db::HELD_REASON_PHONE_ACCESS_CHANGED.to_string()),
        )
    );
    assert_eq!(
        held_state_of_queued_message(&db, &session.id, &phone_qm.id),
        (
            Some(af_desk_db::HELD_STATE_HELD.to_string()),
            Some(af_desk_db::HELD_REASON_PHONE_ACCESS_CHANGED.to_string()),
        )
    );
}

#[test]
fn pre_upgrade_archived_session_and_restored_project_park_unmarked_queues() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (session, _) = db
        .create_session(
            &json!({ "provider": "codex", "cwd": "/tmp", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("session");
    let _running = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "active" }),
            TurnOrigin::Owner,
        )
        .expect("running");
    let leftover = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "pre-upgrade turn" }),
            TurnOrigin::Owner,
        )
        .expect("leftover");
    let leftover_id = leftover["turnId"].as_str().expect("turn id");
    let (leftover_qm, _) = db
        .enqueue_session_message_with_sender(
            &session.id,
            &json!({ "text": "pre-upgrade qm" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("leftover qm");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE turns SET status = 'interrupted' WHERE session_id = ?1 AND status = 'running'",
            [&session.id],
        )?;
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-01-01T00:00:00Z', status = 'archived' WHERE id = ?1",
            [&session.id],
        )?;
        Ok(())
    })
    .expect("simulate pre-upgrade archive");

    db.set_session_archived(&session.id, false)
        .expect("unarchive");
    assert_eq!(
        held_state_of_turn(&db, &session.id, leftover_id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    assert_eq!(
        held_state_of_queued_message(&db, &session.id, &leftover_qm.id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    assert!(
        db.next_queued_session_turn_with_attachments(&session.id)
            .expect("next turn")
            .is_none()
    );
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&session.id)
            .expect("peek qm"),
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Empty
    ));

    let (project, _) = db
        .create_project(&json!({ "name": "RestoreProj", "path": "/tmp/restore-proj" }))
        .expect("project");
    let (psess, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "cwd": "/tmp/restore-proj", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("psess");
    db.archive_project(&project.id).expect("archive project");
    let (in_archive_qm, _) = db
        .enqueue_session_message_with_sender(
            &psess.id,
            &json!({ "text": "queued while project archived" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("in-archive qm");
    db.restore_registered_project(&project.id)
        .expect("restore project");
    assert_eq!(
        held_state_of_queued_message(&db, &psess.id, &in_archive_qm.id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&psess.id)
            .expect("peek restored qm"),
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Empty
    ));

    let (active_qm, _) = db
        .enqueue_session_message_with_sender(
            &psess.id,
            &json!({ "text": "queued while project active" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("active qm");
    db.restore_registered_project(&project.id)
        .expect("noop restore active project");
    assert_eq!(
        held_state_of_queued_message(&db, &psess.id, &active_qm.id),
        (None, None)
    );

    let (active_sess, _) = db
        .create_session(
            &json!({ "provider": "codex", "cwd": "/tmp", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("active sess");
    let _active_run = db
        .append_session_turn_message(
            &active_sess.id,
            "messages",
            &json!({ "text": "active running" }),
            TurnOrigin::Owner,
        )
        .expect("active running");
    let active_owner_queued = db
        .append_session_turn_message(
            &active_sess.id,
            "messages",
            &json!({ "text": "active owner queued" }),
            TurnOrigin::Owner,
        )
        .expect("active owner queued");
    let active_owner_tid = active_owner_queued["turnId"].as_str().expect("owner tid");
    let active_host_queued = db
        .append_session_turn_message(
            &active_sess.id,
            "messages",
            &json!({ "text": "active host queued" }),
            TurnOrigin::Host,
        )
        .expect("active host queued");
    let active_host_tid = active_host_queued["turnId"].as_str().expect("host tid");
    db.set_session_archived(&active_sess.id, false)
        .expect("noop unarchive active session");
    assert_eq!(
        held_state_of_turn(&db, &active_sess.id, active_owner_tid),
        (None, None)
    );
    assert_eq!(
        held_state_of_turn(&db, &active_sess.id, active_host_tid),
        (None, None)
    );
    let active_host_status: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![&active_sess.id, active_host_tid],
                |r| r.get(0),
            )?)
        })
        .expect("host status");
    assert_eq!(active_host_status, "queued");
}

#[test]
fn recovery_material_excludes_archived_leftover_turns_and_project_archive_recomputes_status() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let mat = |id: &str| {
        json!({
            "id": id,
            "projectId": "proj-mat",
            "sha256": format!("sha-{id}"),
            "kind": "file"
        })
    };
    let (project, _) = db
        .create_project(&json!({ "id": "proj-mat", "name": "MatProj", "path": "/tmp/mat-proj" }))
        .expect("project");
    let (session, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "cwd": "/tmp/mat-proj", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("session");
    let kept = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "first with material", "materialRef": mat("m-kept") }),
            TurnOrigin::Owner,
        )
        .expect("kept");
    let kept_tid = kept["turnId"].as_str().expect("kept tid");
    let leftover = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "leftover with material", "materialRef": mat("m-leftover") }),
            TurnOrigin::Owner,
        )
        .expect("leftover");
    let leftover_tid = leftover["turnId"].as_str().expect("leftover tid");

    db.set_session_archived(&session.id, true).expect("archive");
    db.set_session_archived(&session.id, false)
        .expect("unarchive");
    let rec = db
        .resume_session_recovery(&session.id)
        .expect("resume recovery");
    let rec_tid = rec["turnId"].as_str().expect("rec tid");
    let picked_id = db
        .turn_material(&session.id, rec_tid)
        .expect("turn material")
        .map(|delivery| delivery.material.id);
    assert_eq!(picked_id.as_deref(), Some("m-kept"));
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM turns WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&session.id, rec_tid],
        )?;
        Ok(())
    })
    .expect("delete rec");
    let rec_explicit = db
        .resume_session_recovery_for_turn(&session.id, Some(kept_tid))
        .expect("recovery for kept turn");
    let rec_explicit_tid = rec_explicit["turnId"].as_str().expect("explicit tid");
    assert_eq!(
        db.turn_material(&session.id, rec_explicit_tid)
            .expect("explicit material")
            .map(|d| d.material.id)
            .as_deref(),
        Some("m-kept")
    );
    assert_eq!(
        held_state_of_turn(&db, &session.id, leftover_tid)
            .0
            .as_deref(),
        Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER)
    );

    let (status_sess, _) = db
        .create_session(
            &json!({ "projectId": project.id, "provider": "codex", "cwd": "/tmp/mat-proj", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("status sess");
    let status_turn = db
        .append_session_turn_message(
            &status_sess.id,
            "messages",
            &json!({ "text": "host only" }),
            TurnOrigin::Host,
        )
        .expect("status turn");
    let status_tid = status_turn["turnId"].as_str().expect("status tid");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE turns SET status = 'queued' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&status_sess.id, status_tid],
        )?;
        conn.execute(
            "UPDATE sessions SET status = 'queued' WHERE id = ?1",
            [&status_sess.id],
        )?;
        Ok(())
    })
    .expect("seed queued host session");
    db.archive_project(&project.id).expect("archive project");
    assert_eq!(
        db.get_session(&status_sess.id)
            .expect("get status sess")
            .status,
        "idle"
    );
}

#[test]
fn stop_and_interrupt_do_not_drop_or_clear_home_bound_flag_for_archived_leftover() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (session, _) = db
        .create_session(
            &json!({ "provider": "codex", "cwd": "/tmp", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("session");
    let _running = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "active" }),
            TurnOrigin::Owner,
        )
        .expect("running");
    let leftover = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "bound leftover" }),
            TurnOrigin::Owner,
        )
        .expect("leftover");
    let leftover_id = leftover["turnId"].as_str().expect("leftover id");
    let flag_key = format!("home_bound_turn:{}:{leftover_id}", session.id);
    db.set_policy_flag(&flag_key, "sha256:bound")
        .expect("set flag");

    db.set_session_archived(&session.id, true).expect("archive");
    db.set_session_archived(&session.id, false)
        .expect("unarchive");
    db.append_session_turn_message(&session.id, "stop", &json!({}), TurnOrigin::Owner)
        .expect("stop");
    db.append_session_turn_message(&session.id, "interrupt", &json!({}), TurnOrigin::Owner)
        .expect("interrupt");
    db.append_session_turn_message(
        &session.id,
        "messages",
        &json!({ "text": "urgent", "whenBusy": "interrupt" }),
        TurnOrigin::Owner,
    )
    .expect("urgent");

    assert_eq!(
        held_state_of_turn(&db, &session.id, leftover_id),
        (
            Some(af_desk_db::HELD_STATE_ARCHIVED_LEFTOVER.to_string()),
            Some(af_desk_db::HELD_REASON_SESSION_ARCHIVED.to_string()),
        )
    );
    assert_eq!(
        db.get_policy_flag(&flag_key).expect("get flag").as_deref(),
        Some("sha256:bound")
    );
    let dropped_events: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM events
                 WHERE session_id = ?1
                   AND type = 'message.dequeued'
                   AND json_extract(payload, '$.reason') = 'dropped'
                   AND json_extract(payload, '$.messageId') = ?2",
                af_desk_db::rusqlite::params![&session.id, format!("turn-{leftover_id}")],
                |r| r.get(0),
            )?)
        })
        .expect("dropped count");
    assert_eq!(dropped_events, 0);
}

#[test]
fn archiving_interrupts_non_owner_queued_turns_so_session_purge_succeeds() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (session, _) = db
        .create_session(
            &json!({ "provider": "codex", "cwd": "/tmp", "role": "agent" }),
            UsageInitiatorKind::Unknown,
        )
        .expect("session");
    let _running = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "active" }),
            TurnOrigin::Owner,
        )
        .expect("running");
    let host_queued = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "host relay" }),
            TurnOrigin::Host,
        )
        .expect("host queued");
    let host_turn_id = host_queued["turnId"].as_str().expect("host turn id");
    let recovery_turn_id = "recovery-queued-1";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind)
             VALUES (?1, ?2, ?1, 'queued', '2026-12-27T00:00:00Z', 'resume_recovery')",
            af_desk_db::rusqlite::params![&session.id, recovery_turn_id],
        )?;
        Ok(())
    })
    .expect("seed recovery turn");

    db.set_session_archived(&session.id, true).expect("archive");
    for tid in [host_turn_id, recovery_turn_id] {
        let (status, stop_reason, held_state): (String, Option<String>, Option<String>) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status, stop_reason, held_state FROM turns WHERE session_id = ?1 AND id = ?2",
                    af_desk_db::rusqlite::params![&session.id, tid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("turn row");
        assert_eq!(status, "interrupted", "{tid}");
        assert_eq!(stop_reason.as_deref(), Some("system_interrupted"), "{tid}");
        assert_eq!(held_state, None, "{tid}");
    }
    assert_eq!(cancelled_events(&db, &session.id).len(), 3);
    db.delete_session(&session.id, |_| None)
        .expect("purge succeeds without hidden queued turns");
}
