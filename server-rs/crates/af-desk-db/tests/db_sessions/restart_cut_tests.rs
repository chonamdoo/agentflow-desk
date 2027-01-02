use serde_json::{Value, json};

use af_desk_db::DeskDb;
use af_desk_db::test_support::migrations_dir;
use af_desk_db::write_sessions::{TurnOrigin, repair_orphaned_running_turns_on_conn};
use af_desk_db::write_usage::UsageInitiatorKind;

fn chat() -> (DeskDb, String) {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (session, _) = db
        .create_session(
            &json!({"provider": "codex", "cwd": "/tmp/ws"}),
            UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    (db, session.id)
}

fn send(db: &DeskDb, sid: &str, action: &str) -> Value {
    db.append_session_turn_message(sid, action, &json!({"text": "go"}), TurnOrigin::Owner)
        .expect("send")
}

fn restart(db: &DeskDb) {
    db.with_conn(repair_orphaned_running_turns_on_conn)
        .expect("repair");
}

fn listed(db: &DeskDb, sid: &str, include_cut: bool) -> Option<(String, String)> {
    db.list_resumable_sessions(None, include_cut)
        .expect("list")
        .into_iter()
        .find(|item| item.id == sid)
        .map(|item| (item.status, item.reason))
}

#[test]
fn a_cut_chat_is_listed_once_until_it_is_resumed() {
    let (db, sid) = chat();
    send(&db, &sid, "messages");
    restart(&db);

    assert_eq!(
        listed(&db, &sid, true),
        Some(("interrupted".to_string(), "interrupted".to_string()))
    );
    assert_eq!(listed(&db, &sid, false), None);
    db.resume_session_recovery(&sid).expect("resume");
    assert!(!db.session_cut_by_restart(&sid).expect("cut"));
    assert_eq!(listed(&db, &sid, true), None);
}

#[test]
fn a_user_stop_is_not_a_restart_cut() {
    let (db, sid) = chat();
    send(&db, &sid, "messages");
    db.append_session_turn_message(&sid, "interrupt", &json!({}), TurnOrigin::Owner)
        .expect("stop");
    restart(&db);

    assert!(!db.session_cut_by_restart(&sid).expect("cut"));
    assert_eq!(listed(&db, &sid, true), None);
}

#[test]
fn an_automatic_continue_without_an_answer_keeps_the_provider_session() {
    let (db, sid) = chat();
    let token = || db.get_session(&sid).expect("session").resume_token;
    let begin = |turn: &Value| {
        let turn_id = turn["turnId"].as_str().expect("turn").to_string();
        let thread_id = turn["threadId"].as_str().expect("thread").to_string();
        db.start_queued_session_turn(&sid, &thread_id, &turn_id)
            .expect("start");
        (thread_id, turn_id)
    };
    let (thread_id, turn_id) = begin(&send(&db, &sid, "messages"));
    db.complete_session_turn(&sid, &thread_id, &turn_id, "done", Some("old"), None)
        .expect("complete");
    let cut = send(&db, &sid, "messages");
    restart(&db);

    let automatic = db
        .continue_session_after_restart(&sid, cut["turnId"].as_str().expect("cut"), None)
        .expect("continue");
    let (thread_id, turn_id) = begin(&automatic);
    db.set_session_resume_token_if_identity_matches(&sid, "new", "codex", None)
        .expect("empty answer");
    assert_eq!(token().as_deref(), Some("old"));
    db.fail_session_turn(&sid, &thread_id, &turn_id, "cli_missing_result", "x", None)
        .expect("fail");
    assert_eq!(token().as_deref(), Some("old"));

    let (thread_id, turn_id) = begin(&send(&db, &sid, "messages"));
    db.fail_session_turn(&sid, &thread_id, &turn_id, "cli_missing_result", "x", None)
        .expect("fail");
    assert_eq!(token(), None);
}

#[test]
fn waiting_messages_that_never_ran_do_not_hide_the_cut_turn() {
    let (db, sid) = chat();
    send(&db, &sid, "messages");
    let waiting = send(&db, &sid, "messages");
    restart(&db);
    assert!(db.session_cut_by_restart(&sid).expect("cut"));

    let turn_id = waiting["turnId"].as_str().expect("queued turn");
    db.change_queued_owner_turn_checked(&sid, turn_id, None, true)
        .expect("remove waiting message");
    assert!(db.session_cut_by_restart(&sid).expect("cut"));

    send(&db, &sid, "messages");
    assert!(!db.session_cut_by_restart(&sid).expect("cut"));

    for drained in [false, true] {
        let (db, sid) = chat();
        send(&db, &sid, "messages");
        db.append_session_turn_message(
            &sid,
            "messages",
            &json!({"text": "from the manager"}),
            TurnOrigin::Host,
        )
        .expect("queue a message the user did not send");
        restart(&db);
        if drained {
            let (thread_id, turn_id, ..) = db
                .next_queued_session_turn_with_attachments(&sid)
                .expect("queue")
                .expect("waiting turn");
            assert!(matches!(
                db.start_queued_session_turn_checked(
                    (&sid, &thread_id, &turn_id),
                    false,
                    &std::collections::HashSet::new(),
                    false,
                    None,
                )
                .expect("start waiting turn"),
                (af_desk_db::PreStartTurnOutcome::Ready, _)
            ));
        }
        db.append_session_turn_message(&sid, "interrupt", &json!({}), TurnOrigin::Owner)
            .expect("stop");

        assert_eq!(
            db.session_cut_by_restart(&sid).expect("cut"),
            !drained,
            "drained: {drained}"
        );
    }
}

#[test]
fn a_waiting_continue_stays_closed_after_a_pause_an_archive_or_an_emergency_stop() {
    type Change = fn(&DeskDb, &str, bool);
    let pause: Change = |db, project, on| {
        db.set_project_kill_switch(project, on).expect("pause");
    };
    let patch: Change = |db, project, on| {
        db.update_project(project, &json!({ "killSwitch": on }))
            .expect("patch");
    };
    let archive: Change = |db, project, on| {
        if on {
            db.archive_project(project).expect("archive");
        } else {
            db.restore_registered_project(project).expect("restore");
        }
    };
    let estop: Change = |db, _, on| {
        db.set_estop(on).expect("estop");
    };
    for (name, change, before_restart) in [
        ("pause", pause, false),
        ("patch", patch, false),
        ("archive", archive, false),
        ("estop", estop, false),
        ("already paused", pause, true),
    ] {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (project, _) = db
            .create_project(&json!({ "name": "Stop", "path": "/tmp/ws" }))
            .expect("project");
        let project = project.id;
        let (session, _) = db
            .create_session(
                &json!({"provider": "codex", "cwd": "/tmp/ws", "projectId": project}),
                UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let cut = send(&db, &session.id, "messages");
        if before_restart {
            change(&db, &project, true);
            restart(&db);
        } else {
            restart(&db);
            assert!(
                db.next_restart_continue_except(&[])
                    .expect("next")
                    .is_some()
            );
            change(&db, &project, true);
        }
        change(&db, &project, false);

        assert_eq!(
            db.next_restart_continue_except(&[]).expect("next"),
            None,
            "{name}"
        );
        db.continue_session_after_restart(&session.id, cut["turnId"].as_str().expect("cut"), None)
            .expect_err(name);
    }
}

#[test]
fn resume_atomic_completion_and_failure_survive_reopen() {
    use af_desk_db::limit_resume::{LimitFailureAction, LimitFailurePlan};
    use af_desk_db::write_sessions::{
        CompactFocusDelivery, CompleteSessionTurnParams, FailSessionTurnWithLimitPlanParams,
        FailedTurnResume, ResumeIdentity, ResumeUpdate, TurnTeamResults,
    };

    let dir = std::env::temp_dir().join(format!("af-resume-{}", af_desk_db::write::new_uuid()));
    let path = dir.join("desk.db");
    let open = || DeskDb::open(&path, Some(&migrations_dir())).unwrap();
    for failed in [false, true] {
        let db = open();
        let (session, _) = db
            .create_session(
                &json!({"provider":"agy","cwd":"/tmp/ws"}),
                UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let sid = &session.id;
        let turn = send(&db, sid, "messages");
        let tid = turn["turnId"].as_str().unwrap();
        let thread = turn["threadId"].as_str().unwrap();
        db.start_queued_session_turn(sid, thread, tid).unwrap();
        let sql = |statement| {
            db.with_conn(|conn| {
                conn.execute_batch(statement)?;
                Ok(())
            })
            .unwrap()
        };
        sql("CREATE TRIGGER reject_identity BEFORE INSERT ON desk_flags
             WHEN NEW.key GLOB 'agy_session_identity:*'
             BEGIN SELECT RAISE(ABORT, 'identity refused'); END;");
        let finish = || {
            let update = ResumeUpdate::Bind {
                token: "new".into(),
                account_id: Some("account".into()),
                identity: Some(ResumeIdentity {
                    subject: "subject".into(),
                    organization: Some("org".into()),
                    source: "acp_session",
                }),
                seen_turn_ids: if failed { vec![] } else { vec![tid.into()] },
                floor_position: 0,
            };
            let focus = CompactFocusDelivery::NotDelivered;
            if failed {
                db.fail_session_turn_with_resume(
                    FailSessionTurnWithLimitPlanParams {
                        session_id: sid,
                        thread_id: thread,
                        turn_id: tid,
                        error_code: "cli_error",
                        error_message: "empty",
                        file_evidence: None,
                        limit: LimitFailurePlan {
                            resets_at: None,
                            action: LimitFailureAction::None,
                        },
                    },
                    Some(FailedTurnResume {
                        update,
                        expected_provider: session.provider.clone(),
                        expected_account_id: None,
                        focus,
                        pm_isolated: None,
                    }),
                )
            } else {
                db.complete_session_turn_with_human_check_and_pm_isolation(
                    CompleteSessionTurnParams {
                        session_id: sid,
                        thread_id: thread,
                        turn_id: tid,
                        assistant_text: "done",
                        resume_token: Some("new"),
                        file_evidence: None,
                        genui_blocks: vec![],
                        expected_provider: Some(&session.provider),
                        expected_account_id: Some(None),
                    },
                    focus,
                    None,
                    None,
                    TurnTeamResults::Collected,
                    Some(update),
                )
            }
        };
        assert!(
            finish()
                .unwrap_err()
                .to_string()
                .contains("identity refused")
        );
        assert_eq!(db.get_session(sid).unwrap().resume_token, None);
        assert!(db.get_session_resume_anchor(sid).unwrap().is_none());
        assert_eq!(db.get_session_resume_account_id(sid, "new").unwrap(), None);
        assert_eq!(db.get_agy_session_identity(sid, "new").unwrap(), None);
        sql("DROP TRIGGER reject_identity");
        assert_eq!(finish().unwrap()["ok"], true);
        drop(db);
        let db = open();
        assert_eq!(
            db.get_session(sid).unwrap().resume_token.as_deref(),
            Some("new")
        );
        assert_eq!(
            db.get_session_resume_account_id(sid, "new").unwrap(),
            Some(Some("account".into()))
        );
        assert_eq!(
            db.get_agy_session_identity(sid, "new").unwrap(),
            Some(("subject".into(), Some("org".into()), "acp_session".into()))
        );
        if !failed {
            let anchor = db.get_session_resume_anchor(sid).unwrap().unwrap();
            assert_eq!(anchor.resume_token, "new");
            assert_eq!(anchor.seen_turn_ids, [tid]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
