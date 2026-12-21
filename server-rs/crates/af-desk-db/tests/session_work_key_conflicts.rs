#![forbid(unsafe_code)]

use af_desk_db::{
    DbError, DeskDb, UsageInitiatorKind,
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
        db.append_initial_session_turn(&other, &req, None, Some(&force), Some(OWNER))
            .is_err()
    );
    let id = created(retry(&req, OWNER, &force).unwrap());
    assert!(
        db.append_initial_session_turn(&id, &json!({}), None, Some(&force), Some(OWNER))
            .is_err()
    );
    assert_eq!(db.session_conflict(cid, OWNER).unwrap()["status"], "open");
    db.append_initial_session_turn(&id, &req, None, Some(&force), Some(OWNER))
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
    db.append_initial_session_turn(&id, &req, None, Some(&force), Some(OWNER))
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
        db.append_initial_session_turn(&session_id, &bad, None, None, Some(OWNER))
            .is_err()
    );
    assert_eq!(
        db.session_conflict(second_id, OWNER).unwrap()["status"],
        "open"
    );
    db.append_initial_session_turn(&session_id, &replacement, None, None, Some(OWNER))
        .unwrap();
    assert_eq!(
        db.session_conflict(second_id, OWNER).unwrap()["status"],
        "dismissed"
    );
    assert!(db.list_conflicts(Some("alpha")).unwrap().is_empty());
}
