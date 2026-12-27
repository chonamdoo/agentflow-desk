#![forbid(unsafe_code)]

use af_desk_db::{
    DbError, DeskDb, EventRecord, UsageInitiatorKind,
    write_sessions::{
        TurnOrigin,
        conflicts::{CheckedStart, Force},
    },
};
use serde_json::{Value, json};
use std::sync::{Arc, Barrier};

const OWNER: &str = "desktop_owner:local-human";
const OTHER: &str = "ssh_attach:other";

fn draft(project: &str, key: &str, status: &str) -> Value {
    json!({"projectId":project,"role":"worker","workKey":key,"status":status,
        "input":{"text":"task text"},"purpose":"Same task"})
}

fn start(db: &DeskDb, input: &Value) -> CheckedStart {
    db.create_checked_session(
        input,
        UsageInitiatorKind::Unknown,
        input,
        Some(OWNER),
        None,
        false,
    )
    .unwrap()
}

fn created(result: CheckedStart) -> String {
    let CheckedStart::Created(s, _) = result else {
        panic!("expected new session")
    };
    s.id
}

fn blocked(result: CheckedStart) -> Value {
    let CheckedStart::Conflict(record) = result else {
        panic!("expected conflict")
    };
    record
}

fn resolved_events(db: &DeskDb, cid: &str) -> Vec<EventRecord> {
    db.list_events_after(0, 500)
        .unwrap()
        .into_iter()
        .filter(|ev| ev.event_type == "conflict.resolved" && ev.payload["conflictId"] == cid)
        .collect()
}

fn seed_conflict_inbox_item(db: &DeskDb, id: &str, created_at: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (
                id, kind, status, priority, notify, title, attempts, created_at, updated_at
             ) VALUES (?1, 'conflict', 'open', 'normal', 'needs_you', 'Conflict', 1, ?2, ?2)",
            [id, created_at],
        )?;
        Ok(())
    })
    .unwrap();
}

fn set_inbox_sentinel(db: &DeskDb, id: &str, ts: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE inbox_items SET resolved_at = ?2, updated_at = ?2 WHERE id = ?1",
            [id, ts],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_in_flight_work_in_same_project_conflicts() {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    for status in [
        "idle",
        "completed",
        "interrupted",
        "stopped",
        "failed",
        "archived",
    ] {
        created(start(&db, &draft("alpha", "issue:42", status)));
    }
    for status in ["running", "starting", "waiting", "queued"] {
        let req = draft("alpha", "issue:42", status);
        let id = created(start(&db, &req));
        let duplicate = blocked(start(&db, &draft("alpha", " issue:42 ", "idle")));
        assert_eq!(duplicate["existing"][0]["id"], id);
        assert_eq!(duplicate["existing"].as_array().unwrap().len(), 1);
        created(start(&db, &draft("other", "issue:42", "idle")));
        created(start(&db, &draft("alpha", "issue:43", "idle")));
        db.set_session_archived(&id, true).unwrap();
    }
    let id = created(start(&db, &draft("alpha", "issue:42", "running")));
    db.append_session_turn_message(&id, "stop", &json!({}), TurnOrigin::Owner)
        .unwrap();
    created(start(&db, &draft("alpha", "issue:42", "running")));
}

#[test]
fn racing_starts_create_once_and_owner_decisions_survive_reopen() {
    let temp = std::env::temp_dir().join(format!("af-work-key-{}", af_desk_db::write::new_uuid()));
    let path = temp.join("desk.db");
    let open = || DeskDb::open(&path, Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let gate = Arc::new(Barrier::new(2));
    let jobs = [open(), open()].map(|db| {
        let gate = Arc::clone(&gate);
        std::thread::spawn(move || {
            gate.wait();
            start(&db, &draft("alpha", "issue:42", "queued"))
        })
    });
    let mut results = jobs.map(|j| j.join().unwrap());
    if matches!(results[0], CheckedStart::Conflict(_)) {
        results.swap(0, 1);
    }
    let [a, b] = results;
    let id = created(a);
    let record = blocked(b);
    assert_eq!(record["existing"][0]["id"], id);
    let cid = record["conflictId"].as_str().unwrap();
    {
        let db = open();
        let req = draft("alpha", "issue:42", "queued");
        assert_eq!(blocked(start(&db, &req))["conflictId"], cid);
        assert!(
            db.list_session_conflicts(None, OTHER, "open")
                .unwrap()
                .is_empty()
        );
        assert!(db.session_conflict(cid, OTHER).is_err());
        assert!(db.skip_session_conflict(cid, OTHER).is_err());
        assert!(matches!(
            db.create_checked_session(&req, UsageInitiatorKind::Unknown, &req, None, None, false),
            Err(DbError::Conflict {
                code: "work_in_progress",
                ..
            })
        ));
        let first = db.skip_session_conflict(cid, OWNER).unwrap();
        assert_eq!(first["outcome"]["status"], "skipped");
        assert_eq!(db.skip_session_conflict(cid, OWNER).unwrap(), first);
        assert!(db.list_conflicts(Some("alpha")).unwrap().is_empty());
    }
    {
        let db = open();
        assert_eq!(
            db.session_conflict(cid, OWNER).unwrap()["status"],
            "resolved"
        );
        let force = Force {
            id: cid.into(),
            actor: OWNER.into(),
            reason: "another copy".into(),
            start: draft("alpha", "issue:42", "queued"),
        };
        let req = draft("alpha", "issue:42", "queued");
        assert!(
            db.create_checked_session(
                &req,
                UsageInitiatorKind::Unknown,
                &req,
                Some(OWNER),
                Some(&force),
                false
            )
            .is_err()
        );
    }
    std::fs::remove_dir_all(temp).unwrap();
}

#[test]
fn force_is_bound_to_owner_project_key_and_committed_turn() {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    created(start(&db, &draft("alpha", "issue:42", "running")));
    let req = draft("alpha", "issue:42", "idle");
    let duplicate = blocked(start(&db, &req));
    let cid = duplicate["conflictId"].as_str().unwrap();
    let force = Force {
        id: cid.into(),
        actor: OWNER.into(),
        reason: "independent check".into(),
        start: req.clone(),
    };
    let retry = |input: &Value, owner: &str, decision: &Force| {
        db.create_checked_session(
            input,
            UsageInitiatorKind::Unknown,
            input,
            Some(owner),
            Some(decision),
            true,
        )
    };
    assert!(retry(&req, OTHER, &force).is_err());
    assert!(retry(&draft("alpha", "issue:43", "idle"), OWNER, &force).is_err());
    assert!(retry(&draft("beta", "issue:42", "idle"), OWNER, &force).is_err());
    assert!(
        retry(
            &req,
            OWNER,
            &Force {
                reason: " ".into(),
                ..force.clone()
            }
        )
        .is_err()
    );
    let other = created(start(&db, &draft("beta", "issue:42", "idle")));
    assert!(
        db.append_initial_session_turn_publishing(
            &other,
            &req,
            None,
            Some(&force),
            Some(OWNER),
            None
        )
        .is_err()
    );
    let id = created(retry(&req, OWNER, &force).unwrap());
    assert!(
        db.append_initial_session_turn_publishing(
            &id,
            &json!({}),
            None,
            Some(&force),
            Some(OWNER),
            None
        )
        .is_err()
    );
    assert_eq!(db.session_conflict(cid, OWNER).unwrap()["status"], "open");
    db.append_initial_session_turn_publishing(&id, &req, None, Some(&force), Some(OWNER), None)
        .unwrap();
    let resolved = db.session_conflict(cid, OWNER).unwrap();
    assert_eq!(resolved["resolution"]["reason"], force.reason);
    assert_eq!(resolved["outcome"]["sessionId"], id);
    assert!(retry(&req, OWNER, &force).is_err());
    assert!(db.skip_session_conflict(cid, OWNER).is_err());
}

#[test]
fn forced_turn_cannot_be_started_again_after_reopening() {
    let temp = std::env::temp_dir().join(format!("af-work-key-{}", af_desk_db::write::new_uuid()));
    let path = temp.join("desk.db");
    let open = || DeskDb::open(&path, Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let db = open();
    created(start(&db, &draft("alpha", "issue:42", "queued")));
    let mut req = draft("alpha", "issue:42", "idle");
    let duplicate = blocked(start(&db, &req));
    req["input"]["text"] = json!("Edited draft");
    let force = Force {
        id: duplicate["conflictId"].as_str().unwrap().into(),
        actor: OWNER.into(),
        reason: "check in parallel".into(),
        start: req.clone(),
    };
    let retry = |db: &DeskDb| {
        db.create_checked_session(
            &req,
            UsageInitiatorKind::Unknown,
            &req,
            Some(OWNER),
            Some(&force),
            true,
        )
    };
    let id = created(retry(&db).unwrap());
    db.append_initial_session_turn_publishing(&id, &req, None, Some(&force), Some(OWNER), None)
        .unwrap();
    drop(db);
    let reopened = open();
    let record = reopened.session_conflict(&force.id, OWNER).unwrap();
    assert_eq!(record["outcome"]["sessionId"], id);
    assert_eq!(record["start"]["input"]["text"], "Edited draft");
    assert!(matches!(
        retry(&reopened),
        Err(DbError::Conflict {
            code: "conflict_already_resolved",
            ..
        })
    ));
    assert!(reopened.session_conflict(&force.id, OTHER).is_err());
    drop(reopened);
    std::fs::remove_dir_all(temp).unwrap();
}

#[test]
fn replacing_a_draft_dismisses_only_its_own_open_card_after_success() {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    created(start(&db, &draft("alpha", "issue:42", "running")));
    let initial = draft("alpha", "issue:42", "idle");
    let first = blocked(start(&db, &initial));
    let cid = first["conflictId"].as_str().unwrap();
    let mut replacement = draft("beta", "issue:43", "idle");
    replacement["replacesConflict"] = json!(cid);
    created(start(&db, &replacement));
    replacement["projectId"] = json!("alpha");
    created(
        db.create_checked_session(
            &replacement,
            UsageInitiatorKind::Unknown,
            &replacement,
            Some(OTHER),
            None,
            false,
        )
        .unwrap(),
    );
    assert_eq!(db.session_conflict(cid, OWNER).unwrap()["status"], "open");
    replacement["workKey"] = json!("issue:42");
    replacement["input"]["text"] = json!("Changed wording");
    let second = blocked(start(&db, &replacement));
    assert_eq!(
        db.session_conflict(cid, OWNER).unwrap()["status"],
        "dismissed"
    );
    let second_id = second["conflictId"].as_str().unwrap();
    assert_eq!(blocked(start(&db, &replacement))["conflictId"], second_id);
    replacement["replacesConflict"] = json!(second_id);
    replacement.as_object_mut().unwrap().remove("workKey");
    let session_id = created(
        db.create_checked_session(
            &replacement,
            UsageInitiatorKind::Unknown,
            &replacement,
            Some(OWNER),
            None,
            true,
        )
        .unwrap(),
    );
    let bad = json!({"replacesConflict":second_id});
    assert!(
        db.append_initial_session_turn_publishing(&session_id, &bad, None, None, Some(OWNER), None)
            .is_err()
    );
    assert_eq!(
        db.session_conflict(second_id, OWNER).unwrap()["status"],
        "open"
    );
    db.append_initial_session_turn_publishing(
        &session_id,
        &replacement,
        None,
        None,
        Some(OWNER),
        None,
    )
    .unwrap();
    assert_eq!(
        db.session_conflict(second_id, OWNER).unwrap()["status"],
        "dismissed"
    );
    assert!(db.list_conflicts(Some("alpha")).unwrap().is_empty());
}

#[test]
fn racing_initial_turns_across_independent_connections_allow_only_one() {
    let temp = std::env::temp_dir().join(format!("af-work-key-{}", af_desk_db::write::new_uuid()));
    let path = temp.join("desk.db");
    let open = || DeskDb::open(&path, Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let req = draft("alpha", "issue:42", "idle");
    let live = open();
    let inactive_idle = created(start(&live, &req));
    let db_a = open();
    let db_b = open();
    let sid_a = created(
        db_a.create_checked_session(
            &req,
            UsageInitiatorKind::Unknown,
            &req,
            Some(OWNER),
            None,
            true,
        )
        .unwrap(),
    );
    let sid_b = created(
        db_b.create_checked_session(
            &req,
            UsageInitiatorKind::Unknown,
            &req,
            Some(OWNER),
            None,
            true,
        )
        .unwrap(),
    );
    let gate = Arc::new(Barrier::new(2));
    let jobs = [(db_a, sid_a), (db_b, sid_b)].map(|(db, sid)| {
        let gate = Arc::clone(&gate);
        let req = req.clone();
        std::thread::spawn(move || {
            gate.wait();
            let res = db.append_initial_session_turn_publishing(
                &sid,
                &req,
                None,
                None,
                Some(OWNER),
                None,
            );
            (sid, res)
        })
    });
    let mut results = jobs.map(|j| j.join().unwrap());
    if results[0].1.is_err() {
        results.swap(0, 1);
    }
    let [(winner, win_res), (loser, lose_res)] = results;
    assert!(win_res.is_ok());
    assert!(matches!(
        lose_res,
        Err(DbError::Conflict {
            code: "work_in_progress",
            ..
        })
    ));

    assert_eq!(live.get_session(&winner).unwrap().status, "running");
    let winner_turns = live.list_turns(&winner).unwrap();
    assert_eq!(winner_turns.len(), 1);
    assert_eq!(winner_turns[0].status, "running");
    assert_eq!(live.list_items(&winner).unwrap().len(), 1);
    assert_eq!(live.get_session(&loser).unwrap().status, "idle");
    assert!(live.list_turns(&loser).unwrap().is_empty());
    assert!(live.list_items(&loser).unwrap().is_empty());
    assert_eq!(live.get_session(&inactive_idle).unwrap().status, "idle");
    assert!(live.list_turns(&inactive_idle).unwrap().is_empty());

    let conflict = blocked(start(&live, &req));
    assert_eq!(conflict["existing"].as_array().unwrap().len(), 1);
    assert_eq!(conflict["existing"][0]["id"], winner);
    let force_cid = conflict["conflictId"].as_str().unwrap().to_string();
    let force = Force {
        id: force_cid.clone(),
        actor: OWNER.into(),
        reason: "authorized parallel check".into(),
        start: req.clone(),
    };
    let forced = created(
        live.create_checked_session(
            &req,
            UsageInitiatorKind::Unknown,
            &req,
            Some(OWNER),
            Some(&force),
            true,
        )
        .unwrap(),
    );
    live.append_initial_session_turn_publishing(
        &forced,
        &req,
        None,
        Some(&force),
        Some(OWNER),
        None,
    )
    .unwrap();
    assert_eq!(live.get_session(&forced).unwrap().status, "running");
    let force_events = resolved_events(&live, &force_cid);
    assert_eq!(force_events.len(), 1);
    assert_eq!(force_events[0].payload, json!({"conflictId": force_cid}));

    live.append_session_turn_message(&winner, "stop", &json!({}), TurnOrigin::Owner)
        .unwrap();
    live.append_session_turn_message(&forced, "stop", &json!({}), TurnOrigin::Owner)
        .unwrap();
    live.append_initial_session_turn_publishing(&loser, &req, None, None, Some(OWNER), None)
        .unwrap();
    assert_eq!(live.get_session(&loser).unwrap().status, "running");
    let loser_turns_live = live.list_turns(&loser).unwrap();
    assert_eq!(loser_turns_live.len(), 1);
    assert_eq!(loser_turns_live[0].status, "running");
    let seq_before_restart = live.head_seq().unwrap();
    drop(live);

    let restarted = open();
    assert_eq!(restarted.get_session(&loser).unwrap().status, "idle");
    let loser_turns = restarted.list_turns(&loser).unwrap();
    assert_eq!(loser_turns.len(), 1);
    assert_eq!(loser_turns[0].status, "interrupted");
    assert!(loser_turns[0].completed_at.is_some());
    assert_eq!(restarted.get_session(&winner).unwrap().status, "stopped");
    assert_eq!(restarted.get_session(&forced).unwrap().status, "stopped");
    let restarted_inactive = restarted.get_session(&inactive_idle).unwrap();
    assert_eq!(restarted_inactive.status, "idle");
    let restarted_events = resolved_events(&restarted, &force_cid);
    assert_eq!(restarted_events.len(), 1);
    let expected_payload = json!({"conflictId": force_cid});
    assert_eq!(restarted_events[0].payload, expected_payload);
    assert_eq!(restarted.head_seq().unwrap(), seq_before_restart);
    drop(restarted);
    std::fs::remove_dir_all(temp).unwrap();
}

#[test]
fn conflict_resolved_event_emits_once_atomically_and_preserves_privacy() {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    created(start(&db, &draft("alpha", "issue:42", "running")));
    let unrelated_inbox_id = "unrelated-conflict-inbox";
    seed_conflict_inbox_item(&db, unrelated_inbox_id, "2026-01-01T00:00:00Z");

    let mut skip_req = draft("alpha", "issue:42", "idle");
    skip_req["input"]["text"] = json!("secret skip draft text");
    skip_req["purpose"] = json!("secret skip purpose");
    let skip_cid = blocked(start(&db, &skip_req))["conflictId"]
        .as_str()
        .unwrap()
        .to_string();
    seed_conflict_inbox_item(&db, &skip_cid, "2026-01-01T00:00:00Z");
    assert!(resolved_events(&db, &skip_cid).is_empty());
    assert!(db.skip_session_conflict(&skip_cid, OTHER).is_err());
    assert!(resolved_events(&db, &skip_cid).is_empty());
    let skip_inbox_before = db.get_inbox_item(&skip_cid).unwrap();
    assert_eq!(skip_inbox_before.status, "open");
    assert!(skip_inbox_before.resolved_at.is_none());

    let skipped = db.skip_session_conflict(&skip_cid, OWNER).unwrap();
    let seq_after_skip = db.head_seq().unwrap();
    let skip_events = resolved_events(&db, &skip_cid);
    assert_eq!(skip_events.len(), 1);
    assert!(skip_events[0].session_id.is_none());
    assert_eq!(skip_events[0].payload, json!({"conflictId": skip_cid}));
    let skip_payload_raw = skip_events[0].payload.to_string();
    for secret in [
        OWNER,
        "secret skip draft text",
        "secret skip purpose",
        "issue:42",
        "alpha",
    ] {
        assert!(!skip_payload_raw.contains(secret));
    }
    let skip_inbox = db.get_inbox_item(&skip_cid).unwrap();
    assert_eq!(skip_inbox.status, "resolved");
    assert!(skip_inbox.resolved_at.is_some());
    assert_eq!(
        skip_inbox.resolved_at.as_deref(),
        skipped["resolvedAt"].as_str()
    );
    assert_eq!(
        skip_inbox.updated_at,
        skipped["resolvedAt"].as_str().unwrap()
    );

    let sentinel = "2026-01-02T00:00:00Z";
    set_inbox_sentinel(&db, &skip_cid, sentinel);
    assert_eq!(db.skip_session_conflict(&skip_cid, OWNER).unwrap(), skipped);
    assert_eq!(db.head_seq().unwrap(), seq_after_skip);
    assert_eq!(resolved_events(&db, &skip_cid).len(), 1);
    let skip_inbox_after = db.get_inbox_item(&skip_cid).unwrap();
    assert_eq!(skip_inbox_after.resolved_at.as_deref(), Some(sentinel));
    assert_eq!(skip_inbox_after.updated_at, sentinel);

    let mut force_req = draft("alpha", "issue:42", "idle");
    force_req["input"]["text"] = json!("secret force prompt text");
    force_req["input"]["clientMessageId"] = json!("force-init-1");
    force_req["purpose"] = json!("secret force purpose");
    let force_cid = blocked(start(&db, &force_req))["conflictId"]
        .as_str()
        .unwrap()
        .to_string();
    seed_conflict_inbox_item(&db, &force_cid, "2026-01-01T00:00:00Z");
    let force = Force {
        id: force_cid.clone(),
        actor: OWNER.into(),
        reason: "private override rationale".into(),
        start: force_req.clone(),
    };
    let forced_id = created(
        db.create_checked_session(
            &force_req,
            UsageInitiatorKind::Unknown,
            &force_req,
            Some(OWNER),
            Some(&force),
            true,
        )
        .unwrap(),
    );
    assert!(resolved_events(&db, &force_cid).is_empty());
    assert!(
        db.append_initial_session_turn_publishing(
            &forced_id,
            &json!({}),
            None,
            Some(&force),
            Some(OWNER),
            None
        )
        .is_err()
    );
    assert!(
        db.append_initial_session_turn_publishing(
            &forced_id,
            &force_req,
            None,
            Some(&force),
            Some(OTHER),
            None
        )
        .is_err()
    );
    assert!(resolved_events(&db, &force_cid).is_empty());
    let force_inbox_before = db.get_inbox_item(&force_cid).unwrap();
    assert_eq!(force_inbox_before.status, "open");
    assert!(force_inbox_before.resolved_at.is_none());

    let committed = db
        .append_initial_session_turn_publishing(
            &forced_id,
            &force_req,
            None,
            Some(&force),
            Some(OWNER),
            None,
        )
        .unwrap();
    let seq_after_force = db.head_seq().unwrap();
    assert_eq!(committed["seq"], seq_after_force);
    let force_events = resolved_events(&db, &force_cid);
    assert_eq!(force_events.len(), 1);
    assert!(force_events[0].session_id.is_none());
    assert_eq!(force_events[0].payload, json!({"conflictId": force_cid}));
    let force_payload_raw = force_events[0].payload.to_string();
    for secret in [
        OWNER,
        "private override rationale",
        "secret force prompt text",
        "secret force purpose",
        "issue:42",
        "alpha",
        forced_id.as_str(),
    ] {
        assert!(!force_payload_raw.contains(secret));
    }
    let forced_conflict = db.session_conflict(&force_cid, OWNER).unwrap();
    let force_inbox = db.get_inbox_item(&force_cid).unwrap();
    assert_eq!(force_inbox.status, "resolved");
    assert!(force_inbox.resolved_at.is_some());
    assert_eq!(
        force_inbox.resolved_at.as_deref(),
        forced_conflict["resolvedAt"].as_str()
    );
    assert_eq!(
        force_inbox.updated_at,
        forced_conflict["resolvedAt"].as_str().unwrap()
    );
    set_inbox_sentinel(&db, &force_cid, sentinel);

    let replayed = db
        .append_initial_session_turn_publishing(
            &forced_id,
            &force_req,
            None,
            Some(&force),
            Some(OWNER),
            None,
        )
        .unwrap();
    assert_eq!(replayed["duplicate"], true);
    assert_eq!(db.head_seq().unwrap(), seq_after_force);
    assert_eq!(resolved_events(&db, &force_cid).len(), 1);
    assert!(matches!(
        db.append_initial_session_turn_publishing(
            &forced_id,
            &draft("alpha", "issue:42", "idle"),
            None,
            Some(&force),
            Some(OWNER),
            None,
        ),
        Err(DbError::Conflict {
            code: "conflict_already_resolved",
            ..
        })
    ));
    assert!(db.skip_session_conflict(&force_cid, OWNER).is_err());
    assert_eq!(resolved_events(&db, &force_cid).len(), 1);
    let force_inbox_after = db.get_inbox_item(&force_cid).unwrap();
    assert_eq!(force_inbox_after.resolved_at.as_deref(), Some(sentinel));
    assert_eq!(force_inbox_after.updated_at, sentinel);

    created(start(&db, &draft("beta", "issue:99", "running")));
    let immediate_req = draft("beta", "issue:99", "idle");
    let immediate_cid = blocked(start(&db, &immediate_req))["conflictId"]
        .as_str()
        .unwrap()
        .to_string();
    seed_conflict_inbox_item(&db, &immediate_cid, "2026-01-01T00:00:00Z");
    let immediate_force = Force {
        id: immediate_cid.clone(),
        actor: OWNER.into(),
        reason: "immediate force rationale".into(),
        start: immediate_req.clone(),
    };
    let CheckedStart::Created(_, immediate_seq) = db
        .create_checked_session(
            &immediate_req,
            UsageInitiatorKind::Unknown,
            &immediate_req,
            Some(OWNER),
            Some(&immediate_force),
            false,
        )
        .unwrap()
    else {
        panic!("expected forced session")
    };
    assert_eq!(immediate_seq, db.head_seq().unwrap());
    let immediate_events = resolved_events(&db, &immediate_cid);
    assert_eq!(immediate_events.len(), 1);
    let expected_immediate = json!({"conflictId": immediate_cid});
    assert_eq!(immediate_events[0].payload, expected_immediate);
    let immediate_conflict = db.session_conflict(&immediate_cid, OWNER).unwrap();
    let immediate_inbox = db.get_inbox_item(&immediate_cid).unwrap();
    assert_eq!(immediate_inbox.status, "resolved");
    assert!(immediate_inbox.resolved_at.is_some());
    assert_eq!(
        immediate_inbox.resolved_at.as_deref(),
        immediate_conflict["resolvedAt"].as_str()
    );
    assert_eq!(
        immediate_inbox.updated_at,
        immediate_conflict["resolvedAt"].as_str().unwrap()
    );
    set_inbox_sentinel(&db, &immediate_cid, sentinel);
    assert!(matches!(
        db.create_checked_session(
            &immediate_req,
            UsageInitiatorKind::Unknown,
            &immediate_req,
            Some(OWNER),
            Some(&immediate_force),
            false,
        ),
        Err(DbError::Conflict {
            code: "conflict_already_resolved",
            ..
        })
    ));
    assert_eq!(resolved_events(&db, &immediate_cid).len(), 1);
    let after_immediate = db.get_inbox_item(&immediate_cid).unwrap();
    assert_eq!(after_immediate.resolved_at.as_deref(), Some(sentinel));
    assert_eq!(after_immediate.updated_at, sentinel);

    let unrelated_inbox = db.get_inbox_item(unrelated_inbox_id).unwrap();
    assert_eq!(unrelated_inbox.status, "open");
    assert!(unrelated_inbox.resolved_at.is_none());
}

#[test]
fn racing_forced_initial_turns_commit_and_emit_resolved_event_once() {
    let temp = std::env::temp_dir().join(format!("af-work-key-{}", af_desk_db::write::new_uuid()));
    let path = temp.join("desk.db");
    let open = || DeskDb::open(&path, Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let req = draft("alpha", "issue:42", "idle");
    let live = open();
    let db_a = open();
    let db_b = open();
    let initial_running = created(start(&live, &draft("alpha", "issue:42", "running")));
    let cid = blocked(start(&live, &req))["conflictId"]
        .as_str()
        .unwrap()
        .to_string();
    seed_conflict_inbox_item(&live, &cid, "2026-01-01T00:00:00Z");
    let force = Force {
        id: cid.clone(),
        actor: OWNER.into(),
        reason: "racing force".into(),
        start: req.clone(),
    };
    let sid_a = created(
        db_a.create_checked_session(
            &req,
            UsageInitiatorKind::Unknown,
            &req,
            Some(OWNER),
            Some(&force),
            true,
        )
        .unwrap(),
    );
    let sid_b = created(
        db_b.create_checked_session(
            &req,
            UsageInitiatorKind::Unknown,
            &req,
            Some(OWNER),
            Some(&force),
            true,
        )
        .unwrap(),
    );
    let gate = Arc::new(Barrier::new(2));
    let jobs = [(db_a, sid_a), (db_b, sid_b)].map(|(db, sid)| {
        let gate = Arc::clone(&gate);
        let req = req.clone();
        let force = force.clone();
        std::thread::spawn(move || {
            gate.wait();
            let res = db.append_initial_session_turn_publishing(
                &sid,
                &req,
                None,
                Some(&force),
                Some(OWNER),
                None,
            );
            (sid, res)
        })
    });
    let mut results = jobs.map(|j| j.join().unwrap());
    if results[0].1.is_err() {
        results.swap(0, 1);
    }
    let [(winner, win_res), (loser, lose_res)] = results;
    assert!(win_res.is_ok());
    assert!(matches!(
        lose_res,
        Err(DbError::Conflict {
            code: "conflict_already_resolved",
            ..
        })
    ));

    let initial_live = live.get_session(&initial_running).unwrap();
    assert_eq!(initial_live.status, "running");
    assert_eq!(live.get_session(&winner).unwrap().status, "running");
    let winner_turns = live.list_turns(&winner).unwrap();
    assert_eq!(winner_turns.len(), 1);
    assert_eq!(winner_turns[0].status, "running");
    assert_eq!(live.get_session(&loser).unwrap().status, "idle");
    assert!(live.list_turns(&loser).unwrap().is_empty());
    let conflict = live.session_conflict(&cid, OWNER).unwrap();
    assert_eq!(conflict["outcome"]["sessionId"], winner);
    let events = resolved_events(&live, &cid);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload, json!({"conflictId": cid}));
    let inbox = live.get_inbox_item(&cid).unwrap();
    assert_eq!(inbox.status, "resolved");
    assert!(inbox.resolved_at.is_some());
    assert_eq!(
        inbox.resolved_at.as_deref(),
        conflict["resolvedAt"].as_str()
    );
    let seq_before_restart = live.head_seq().unwrap();
    drop(live);

    let restarted = open();
    assert_eq!(restarted.get_session(&winner).unwrap().status, "idle");
    let restarted_turns = restarted.list_turns(&winner).unwrap();
    assert_eq!(restarted_turns.len(), 1);
    assert_eq!(restarted_turns[0].status, "interrupted");
    assert!(restarted_turns[0].completed_at.is_some());
    let initial_restarted = restarted.get_session(&initial_running).unwrap();
    assert_eq!(initial_restarted.status, "idle");
    assert_eq!(restarted.get_session(&loser).unwrap().status, "idle");
    assert!(restarted.list_turns(&loser).unwrap().is_empty());
    let restarted_conflict = restarted.session_conflict(&cid, OWNER).unwrap();
    assert_eq!(restarted_conflict["outcome"]["sessionId"], winner);
    let restarted_events = resolved_events(&restarted, &cid);
    assert_eq!(restarted_events.len(), 1);
    assert_eq!(restarted_events[0].payload, json!({"conflictId": cid}));
    assert_eq!(restarted.head_seq().unwrap(), seq_before_restart);
    let restarted_inbox = restarted.get_inbox_item(&cid).unwrap();
    assert_eq!(restarted_inbox.status, "resolved");
    assert_eq!(restarted_inbox.resolved_at, inbox.resolved_at);
    drop(restarted);
    std::fs::remove_dir_all(temp).unwrap();
}
