#![forbid(unsafe_code)]

use std::cell::Cell;
use std::fs;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::Connection;
use af_desk_db::test_support::migrations_dir;
use serde_json::{Value, json};

const BOT_ID: &str = "bot-lost-update";
const SEEDED_FINISHED_AT: &str = "2020-01-01T00:00:00+00:00";

type WriteLockWait = (Sender<()>, Receiver<()>);

thread_local! {
    static WRITE_LOCK_WAIT: Cell<Option<WriteLockWait>> = const { Cell::new(None) };
}

fn pause_until_resumed(_attempt: i32) -> bool {
    WRITE_LOCK_WAIT
        .take()
        .is_some_and(|(waiting, resume)| waiting.send(()).is_ok() && resume.recv().is_ok())
}

fn rename_overlapping(prepare: impl FnOnce(&DeskDb), concurrent: impl FnOnce(&DeskDb)) -> Value {
    let dir = std::env::temp_dir().join(format!("af-desk-db-overlap-{}", uuid::Uuid::new_v4()));
    let db_path = dir.join("desk.sqlite");
    let other = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open other desk");
    let renaming = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open renaming desk");
    other
        .create_bot(&json!({
            "botId": BOT_ID,
            "slug": BOT_ID,
            "displayName": "Before",
            "autonomyLevel": 3
        }))
        .expect("create bot");
    prepare(&other);

    let writer = Connection::open(&db_path).expect("open writer");
    writer
        .execute_batch("BEGIN IMMEDIATE;")
        .expect("hold the write lock");
    let (waiting_tx, waiting_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let rename = thread::spawn(move || {
        renaming
            .with_conn(|conn| {
                conn.busy_handler(Some(pause_until_resumed))
                    .map_err(Into::into)
            })
            .expect("install busy handler");
        WRITE_LOCK_WAIT.set(Some((waiting_tx, resume_rx)));
        let renamed = renaming.update_bot(BOT_ID, &json!({ "displayName": "After" }));
        WRITE_LOCK_WAIT.set(None);
        renamed
    });
    waiting_rx
        .recv()
        .expect("rename waits for the write lock after its first read");
    writer
        .execute_batch("ROLLBACK;")
        .expect("release the write lock");
    concurrent(&other);
    resume_tx.send(()).expect("resume rename");
    rename.join().expect("join rename").expect("rename bot");

    let bot = other.get_bot(BOT_ID).expect("read bot");
    let _ = fs::remove_dir_all(&dir);
    bot
}

fn automation_desk() -> (DeskDb, String) {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let automation = db
        .create_automation(&json!({
            "name": "Daily Audit",
            "trigger": { "kind": "cron", "expr": "0 9 * * *" },
            "action": { "kind": "prompt", "text": "audit" }
        }))
        .expect("create automation");
    (db, automation.id)
}

fn run_events(db: &DeskDb, run_id: &str) -> Vec<String> {
    db.list_events_after(0, 2000)
        .expect("list events")
        .into_iter()
        .filter(|event| event.payload["runId"] == run_id)
        .map(|event| event.event_type)
        .collect()
}

#[test]
fn rename_overlapping_a_pause_keeps_both_changes() {
    let bot = rename_overlapping(
        |_| {},
        |desk| {
            desk.update_bot(BOT_ID, &json!({ "state": "paused" }))
                .expect("pause bot");
        },
    );
    assert_eq!(bot["displayName"], "After");
    assert_eq!(bot["state"], "paused");
}

#[test]
fn rename_overlapping_an_autonomy_cut_keeps_both_changes() {
    let bot = rename_overlapping(
        |_| {},
        |desk| {
            desk.update_bot(BOT_ID, &json!({ "autonomyLevel": 1 }))
                .expect("cut autonomy");
        },
    );
    assert_eq!(bot["displayName"], "After");
    assert_eq!(bot["autonomyLevel"], 1);
}

#[test]
fn rename_overlapping_an_estop_release_does_not_write_estopped_back() {
    let bot = rename_overlapping(
        |desk| {
            desk.set_estop(true).expect("engage estop");
            assert_eq!(desk.get_bot(BOT_ID).expect("read bot")["state"], "estopped");
        },
        |desk| {
            desk.set_estop(false).expect("release estop");
        },
    );
    assert_eq!(bot["displayName"], "After");
    assert_eq!(bot["state"], "active");
}

#[test]
fn late_cancel_leaves_a_finished_automation_run_unchanged() {
    let (db, automation_id) = automation_desk();
    for finished in ["completed", "failed", "cancelled"] {
        let run = db
            .create_automation_run(&automation_id, None)
            .expect("create run");
        db.update_automation_run_state(&run.id, finished, None, None, true)
            .expect("finish run");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE automation_runs SET finished_at = ?1 WHERE id = ?2",
                [SEEDED_FINISHED_AT, run.id.as_str()],
            )?;
            Ok(())
        })
        .expect("seed finished_at");
        let events_before = run_events(&db, &run.id);

        let late = db.cancel_automation_run(&run.id).expect("late cancel");

        assert_eq!(late.status, finished);
        assert_eq!(late.finished_at.as_deref(), Some(SEEDED_FINISHED_AT));
        assert_eq!(run_events(&db, &run.id), events_before);
    }
}

#[test]
fn cancel_still_ends_a_queued_or_running_automation_run() {
    let (db, automation_id) = automation_desk();
    for open in ["queued", "running"] {
        let run = db
            .create_automation_run(&automation_id, None)
            .expect("create run");
        db.update_automation_run_state(&run.id, open, None, None, false)
            .expect("set open status");

        let cancelled = db.cancel_automation_run(&run.id).expect("cancel run");

        assert_eq!(cancelled.status, "cancelled");
        assert!(cancelled.finished_at.is_some());
        assert_eq!(
            run_events(&db, &run.id).last().map(String::as_str),
            Some("automation.run.cancelled")
        );
    }
}

#[test]
fn second_failure_write_still_attaches_the_error() {
    let (db, automation_id) = automation_desk();
    let run = db
        .create_automation_run(&automation_id, None)
        .expect("create run");
    db.update_automation_run_state(&run.id, "failed", None, None, true)
        .expect("fail run");
    let error = json!({ "code": "provider_update_in_progress" });

    let failed = db
        .update_automation_run_state(&run.id, "failed", None, Some(&error), true)
        .expect("attach error");

    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error, Some(error));
}
