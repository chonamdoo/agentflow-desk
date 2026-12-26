use af_desk_db::migrate::DeskDb;
use af_desk_db::pm_swarm::work::*;
use af_desk_db::pm_swarm::*;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db_core::{DbError, UsageInitiatorKind, now_iso};
use rusqlite::params;
use serde_json::{Value, json};

struct Fixture {
    db: DeskDb,
    pm: String,
}

const PLAN: &str = "plan-w";
const SHA: &str = "sha-w";

fn code_of(err: &DbError) -> &'static str {
    match err {
        DbError::Conflict { code, .. }
        | DbError::NotFound { code, .. }
        | DbError::InvalidInput { code, .. }
        | DbError::Forbidden { code, .. } => code,
        other => panic!("unexpected error: {other:?}"),
    }
}

fn task(slice_ref: &str, completion: WorkCompletion, depends_on: &[&str]) -> NewPmWorkTask {
    NewPmWorkTask {
        slice: NewPmSwarmSlice {
            slice_id: format!("slice-{slice_ref}"),
            project_id: "proj-a".to_string(),
            mode: SliceMode::Plan,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[]".to_string(),
            plan_id: Some(PLAN.to_string()),
            plan_sha: Some(SHA.to_string()),
            authorized_estop_epoch: 0,
            request_id: plan_slice_request_id(PLAN, slice_ref, 0),
            pinned_provider: "claude".to_string(),
            pinned_model: "model-x".to_string(),
            pinned_effort: None,
        },
        completion,
        kind: Some("design".to_string()),
        title: Some(format!("{slice_ref} 작업")),
        depends_on: depends_on.iter().map(ToString::to_string).collect(),
    }
}

fn pm_session(db: &DeskDb, project_id: &str) -> String {
    db.create_session(
        &json!({ "projectId": project_id, "role": "pm", "provider": "claude" }),
        UsageInitiatorKind::Owner,
    )
    .expect("create pm session")
    .0
    .id
}

impl Fixture {
    fn new(tasks: &[NewPmWorkTask]) -> Self {
        let db = DeskDb::open_in_memory(None).expect("open db");
        for id in ["proj-a", "proj-b"] {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at) \
                     VALUES (?1, 'local', ?1, ?1, ?2, ?3, ?3)",
                    params![id, format!("/tmp/{id}"), now_iso()],
                )?;
                Ok(())
            })
            .expect("insert project");
        }
        let pm = pm_session(&db, "proj-a");
        let fixture = Self { db, pm };
        fixture
            .propose(&fixture.pm, "proj-a", tasks)
            .expect("propose");
        fixture
    }

    fn propose(
        &self,
        parent: &str,
        project_id: &str,
        tasks: &[NewPmWorkTask],
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        self.db.create_pm_work_plan(&PmWorkPlanInput {
            parent_session_id: parent,
            project_id,
            plan_id: PLAN,
            plan_sha: SHA,
            body_json: "{}",
            tasks,
        })
    }

    fn approve(&self) {
        self.db
            .decide_pm_batch("proj-a", PLAN, SHA, true, |_, _| Ok(()))
            .expect("approve");
    }

    fn start(&self, slice_ref: &str) -> Result<PmWorkTask, DbError> {
        self.db
            .start_pm_work_session(&format!("slice-{slice_ref}"), &[], "시작 지시")
    }

    fn task(&self, slice_ref: &str) -> PmWorkTask {
        self.db
            .get_pm_work_task(&format!("slice-{slice_ref}"))
            .expect("load task")
            .expect("task exists")
    }

    fn deliver(&self, slice_ref: &str) {
        let task = self.task(slice_ref);
        let message = task.outbox.first().expect("pending message");
        self.db
            .append_session_turn_message(
                task.session_id.as_deref().expect("session"),
                "messages",
                &json!({ "input": { "text": message.text }, "clientMessageId": message.key }),
                TurnOrigin::Host,
            )
            .expect("append turn");
        self.db
            .finish_pm_work_message(&task.slice.slice_id, &message.key)
            .expect("finish message");
    }

    fn end_turn(&self, slice_ref: &str, status: &str) {
        let session_id = self.task(slice_ref).session_id.expect("session");
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE turns SET status = ?2, completed_at = ?3 \
                     WHERE session_id = ?1 AND status = 'running'",
                    params![session_id, status, now_iso()],
                )?;
                Ok(())
            })
            .expect("end turn");
    }

    fn running(&self, slice_ref: &str) {
        self.start(slice_ref).expect("start");
        self.deliver(slice_ref);
    }

    fn ask(&self, slice_ref: &str, request_type: WorkRequestType) -> Result<WorkRequest, DbError> {
        let options = if request_type == WorkRequestType::Result {
            vec![
                WorkOption {
                    id: "a".to_string(),
                    title: "따뜻한 색".to_string(),
                },
                WorkOption {
                    id: "b".to_string(),
                    title: "차가운 색".to_string(),
                },
            ]
        } else {
            Vec::new()
        };
        self.db.open_pm_work_request(
            self.task(slice_ref).session_id.as_deref().expect("session"),
            &NewWorkRequest {
                request_type,
                title: "골라 주세요".to_string(),
                body: "본문".to_string(),
                content: json!({ "summary": "시안" }),
                options,
            },
        )
    }

    fn answer(&self, slice_ref: &str, request_id: &str, response: Value) -> Result<Value, DbError> {
        self.db.settle_session_inbox_request(
            self.task(slice_ref).session_id.as_deref().expect("session"),
            request_id,
            &response,
        )
    }

    fn inbox_status(&self, id: &str) -> String {
        self.db.get_inbox_item(id).expect("inbox item").status
    }
}

fn choose(id: &str) -> Value {
    json!({ "kind": "answer", "answers": { "choice": [id] } })
}

fn allow() -> Value {
    json!({ "kind": "approval", "decision": "allow_once" })
}

fn poster_and_copy() -> Vec<NewPmWorkTask> {
    vec![
        task("poster", WorkCompletion::HumanChoice, &[]),
        task("copy", WorkCompletion::HumanApproval, &[]),
        task("post", WorkCompletion::HumanApproval, &["poster", "copy"]),
    ]
}

#[test]
fn nothing_starts_before_the_owner_approves_the_plan() {
    let fx = Fixture::new(&poster_and_copy());
    let err = fx.start("poster").expect_err("unapproved");
    assert_eq!(code_of(&err), "slice_not_approved");
    assert!(fx.task("poster").session_id.is_none());

    fx.approve();
    let plain = fx
        .db
        .claim_pm_swarm_slice_slot("slice-poster")
        .expect_err("start without the work task checks");
    assert_eq!(code_of(&plain), "work_task_claim_required");
    let started = fx.start("poster").expect("start");
    assert_eq!(started.slice.state, SliceState::Submitted);
    let session = fx
        .db
        .get_session(started.session_id.as_deref().expect("session"))
        .expect("session row");
    assert_eq!(session.purpose, WORK_SESSION_PURPOSE);
    assert_eq!(session.parent_session_id.as_deref(), Some(fx.pm.as_str()));
    assert_eq!(session.autonomy, "read_only");

    let again = fx.start("poster").expect_err("second start");
    assert_eq!(code_of(&again), "slice_not_approved");
}

#[test]
fn parent_must_be_an_open_pm_session_of_the_same_project() {
    let fx = Fixture::new(&poster_and_copy());
    let other = pm_session(&fx.db, "proj-b");
    let tasks: Vec<_> = poster_and_copy()
        .into_iter()
        .map(|mut item| {
            item.slice.slice_id.push_str("-x");
            item
        })
        .collect();
    for parent in [other.as_str(), "missing"] {
        let err = fx
            .propose(parent, "proj-a", &tasks)
            .expect_err("wrong parent");
        assert_eq!(code_of(&err), "parent_session_mismatch");
    }
    fx.db.set_session_archived(&fx.pm, true).expect("archive");
    let err = fx
        .propose(&fx.pm, "proj-a", &tasks)
        .expect_err("archived parent");
    assert_eq!(code_of(&err), "parent_session_mismatch");
}

#[test]
fn only_an_owner_answer_completes_a_task_and_closes_both_places() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("poster");
    let first = fx.ask("poster", WorkRequestType::Result).expect("result");
    fx.end_turn("poster", "completed");
    assert!(!fx.task("poster").is_accepted());

    let second = fx
        .ask("poster", WorkRequestType::Result)
        .expect("newer result");
    assert_eq!(fx.inbox_status(&first.id), "dismissed");
    assert_eq!(fx.inbox_status(&second.id), "open");
    let shown = fx.db.get_inbox_item(&second.id).expect("inbox");
    assert_eq!(
        shown.questions.expect("questions")[0]["options"][1]["id"],
        "b"
    );

    for id in ["zzz", ""] {
        fx.answer("poster", &second.id, choose(id))
            .expect_err("unknown choice");
    }
    for (other, code) in [
        (first.id.as_str(), "request_already_settled"),
        ("wreq-unknown", "request_not_found"),
    ] {
        let err = fx
            .answer("poster", other, choose("a"))
            .expect_err("answer to another request");
        assert_eq!(code_of(&err), code);
    }
    let session_id = fx.task("poster").session_id.expect("session");
    let mixed_up = fx
        .db
        .with_write_tx(|conn| apply_work_answer_on_conn(conn, &session_id, &first.id, &choose("a")))
        .expect_err("answer applied to another request");
    assert_eq!(code_of(&mixed_up), "request_already_settled");
    assert!(!fx.task("poster").is_accepted());
    for refused in [
        json!({ "kind": "cancel" }),
        allow(),
        json!({ "kind": "answer", "answers": { "answer": ["a"] } }),
    ] {
        fx.answer("poster", &second.id, refused)
            .expect_err("wrong answer shape");
        assert_eq!(fx.inbox_status(&second.id), "open");
    }

    fx.answer("poster", &second.id, choose("b"))
        .expect("choose");
    let done = fx.task("poster");
    assert!(done.is_accepted());
    assert_eq!(done.result.expect("result")["choice"]["id"], "b");
    assert_eq!(fx.inbox_status(&second.id), "resolved");
    let late = fx
        .answer("poster", &second.id, choose("a"))
        .expect_err("second answer");
    assert_eq!(code_of(&late), "request_already_settled");
    let after = fx
        .ask("poster", WorkRequestType::Result)
        .expect_err("done task");
    assert_eq!(code_of(&after), "task_already_done");
}

#[test]
fn work_requests_do_not_close_through_the_generic_inbox() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("copy");
    let request = fx.ask("copy", WorkRequestType::Result).expect("result");
    let ids = ["inb-other".to_string(), request.id.clone()];
    for status in ["resolved", "dismissed", "open"] {
        let err = fx
            .db
            .mutate_inbox_items(&ids, status, None)
            .expect_err("generic change");
        assert_eq!(code_of(&err), "work_request_needs_answer");
    }
    let err = fx
        .db
        .retry_inbox_item(&request.id, None)
        .expect_err("retry");
    assert_eq!(code_of(&err), "work_request_needs_answer");
    let err = fx
        .answer(
            "copy",
            &request.id,
            json!({ "kind": "approval", "decision": "allow_session" }),
        )
        .expect_err("session wide");
    assert_eq!(code_of(&err), "work_request_needs_answer");
    assert_eq!(fx.inbox_status(&request.id), "open");
}

#[test]
fn a_dependent_task_waits_for_every_earlier_task() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("poster");
    fx.running("copy");
    let poster = fx.ask("poster", WorkRequestType::Result).expect("poster");
    let copy = fx.ask("copy", WorkRequestType::Result).expect("copy");
    fx.answer("poster", &poster.id, choose("a"))
        .expect("choose");
    let err = fx.start("post").expect_err("copy is still open");
    assert_eq!(code_of(&err), "task_dependency_waiting");
    assert_eq!(fx.task("post").slice.state, SliceState::Approved);
    fx.answer("copy", &copy.id, allow()).expect("approve copy");
    fx.start("post").expect("both are complete");
}

#[test]
fn feedback_and_answers_reach_the_task_exactly_once() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("poster");
    let question = fx
        .ask("poster", WorkRequestType::Question)
        .expect("question");
    let busy = fx
        .ask("poster", WorkRequestType::Result)
        .expect_err("one request at a time");
    assert_eq!(code_of(&busy), "request_already_open");
    fx.answer(
        "poster",
        &question.id,
        json!({ "kind": "answer", "answers": { "answer": ["파란색으로"] } }),
    )
    .expect("answer");
    let task = fx.task("poster");
    assert!(task.request.is_none());
    assert_eq!(task.outbox.len(), 1);
    assert!(task.outbox[0].text.contains("파란색으로"));
    fx.end_turn("poster", "completed");
    fx.deliver("poster");
    assert!(fx.task("poster").outbox.is_empty());

    let result = fx.ask("poster", WorkRequestType::Result).expect("result");
    fx.answer(
        "poster",
        &result.id,
        json!({ "kind": "answer", "answers": { "feedback": ["글자를 크게"] } }),
    )
    .expect("feedback");
    let task = fx.task("poster");
    assert!(!task.is_accepted());
    assert!(task.outbox[0].text.contains("글자를 크게"));
}

#[test]
fn an_emergency_stop_blocks_the_start_and_keeps_the_task() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.db.set_estop(true).expect("stop");
    assert_eq!(
        code_of(&fx.start("poster").expect_err("stopped")),
        "estop_active"
    );
    let err = fx
        .db
        .resume_pm_work_task("slice-poster")
        .expect_err("resume while stopped");
    assert_eq!(code_of(&err), "estop_active");
    fx.db.set_estop(false).expect("release");
    assert_eq!(
        code_of(&fx.start("poster").expect_err("stale approval")),
        "estop_epoch_changed"
    );
    assert_eq!(fx.task("poster").slice.state, SliceState::Approved);

    fx.db.resume_pm_work_task("slice-poster").expect("resume");
    fx.start("poster").expect("bound to the new epoch");
    assert_eq!(
        code_of(&fx.start("copy").expect_err("other task is still stale")),
        "estop_epoch_changed"
    );
}

#[test]
fn a_pause_holds_one_task_until_the_owner_resumes_or_speaks() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.db.pause_pm_work_task("slice-poster").expect("pause");
    assert_eq!(
        code_of(&fx.start("poster").expect_err("paused")),
        "task_paused"
    );
    fx.running("copy");
    fx.db.resume_pm_work_task("slice-poster").expect("resume");
    fx.running("poster");

    fx.db.pause_pm_work_task("slice-poster").expect("pause");
    fx.end_turn("poster", "interrupted");
    assert_eq!(
        fx.db.note_interrupted_pm_work_turns().expect("note"),
        0,
        "the owner pause stays"
    );
    assert!(fx.task("poster").is_paused_by_user());
    let resumed = fx.db.resume_pm_work_task("slice-poster").expect("resume");
    assert_eq!(resumed.outbox.len(), 1);
    let twice = fx.db.resume_pm_work_task("slice-poster").expect("again");
    assert_eq!(twice.outbox, resumed.outbox);

    fx.db.pause_pm_work_task("slice-poster").expect("pause");
    fx.db
        .append_session_turn_message(
            fx.task("poster").session_id.as_deref().expect("session"),
            "messages",
            &json!({ "input": { "text": "직접 말할게요" } }),
            TurnOrigin::Owner,
        )
        .expect("owner message");
    let spoken = fx.task("poster");
    assert_eq!(spoken.pause(), None);
    assert_eq!(spoken.owner_message.expect("message").text, "직접 말할게요");
}

#[test]
fn restart_keeps_waiting_tasks_and_pauses_cut_turns() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("poster");
    let session = fx.task("poster").session_id;
    fx.end_turn("poster", "interrupted");
    fx.db.recover_pm_work_tasks_on_restart().expect("recover");
    let poster = fx.task("poster");
    assert_eq!(poster.pause(), Some(PAUSED_BY_RESTART));
    assert!(poster.outbox.is_empty());
    assert_eq!(poster.session_id, session);
    assert_eq!(fx.task("copy").slice.state, SliceState::Approved);

    fx.db
        .recover_pm_swarm_slices_on_restart()
        .expect("recover with the flag off");
    assert_eq!(fx.task("copy").slice.state, SliceState::Withdrawn);
}

#[test]
fn a_send_runs_once_and_an_unknown_outcome_asks_the_owner() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("copy");
    let send = fx.ask("copy", WorkRequestType::Send).expect("send");
    assert_eq!(
        fx.db.begin_pm_work_send("slice-copy").expect("begin"),
        None,
        "no send before the approval"
    );
    fx.answer("copy", &send.id, allow()).expect("allow");
    assert!(
        fx.db
            .begin_pm_work_send("slice-copy")
            .expect("begin")
            .is_some()
    );
    assert_eq!(fx.db.begin_pm_work_send("slice-copy").expect("again"), None);

    fx.db.recover_pm_work_tasks_on_restart().expect("recover");
    let check = fx.task("copy").request.expect("send check");
    assert_eq!(check.request_type, WorkRequestType::SendCheck);
    assert_eq!(fx.inbox_status(&check.id), "open");
    assert_eq!(fx.db.begin_pm_work_send("slice-copy").expect("third"), None);
    fx.answer("copy", &check.id, choose("sent"))
        .expect("confirm");
    assert!(fx.task("copy").is_accepted());
}

#[test]
fn a_stop_after_the_send_approval_prevents_the_send() {
    let fx = Fixture::new(&poster_and_copy());
    fx.approve();
    fx.running("copy");
    let send = fx.ask("copy", WorkRequestType::Send).expect("send");
    fx.db.set_estop(true).expect("stop");
    let stopped = fx
        .answer("copy", &send.id, allow())
        .expect_err("approval during a stop");
    assert_eq!(code_of(&stopped), "estop_active");
    assert_eq!(fx.inbox_status(&send.id), "open");
    fx.db.set_estop(false).expect("release");
    fx.answer("copy", &send.id, allow()).expect("allow");
    fx.db.set_estop(true).expect("stop again");
    fx.db.set_estop(false).expect("release again");
    assert_eq!(fx.db.begin_pm_work_send("slice-copy").expect("begin"), None);
    let task = fx.task("copy");
    assert!(task.request.is_none());
    assert!(task.outbox[0].text.contains(STOPPED_BEFORE_SEND));
}

#[test]
fn a_retried_run_task_keeps_its_place_in_the_plan() {
    let fx = Fixture::new(&[
        task("api", WorkCompletion::Checks, &[]),
        task("copy", WorkCompletion::HumanApproval, &["api"]),
    ]);
    fx.approve();
    fx.db
        .claim_pm_work_run("slice-api", &[])
        .expect("claim run");
    fx.db
        .record_pm_swarm_slice_run("slice-api", "run-1")
        .expect("record");
    let mut retry = task("api", WorkCompletion::Checks, &[]).slice;
    retry.slice_id = "slice-api-2".to_string();
    retry.request_id = plan_slice_request_id(PLAN, "api", 1);
    fx.db
        .prepare_pm_batch_retry(
            "proj-a",
            PLAN,
            SHA,
            &[("api".to_string(), "slice-api".to_string())],
            vec![retry],
            |_, _| Ok(()),
        )
        .expect("retry");
    let tasks = fx.db.list_pm_work_tasks(&fx.pm).expect("list");
    let shown: Vec<_> = tasks
        .iter()
        .map(|task| (task.slice.slice_id.as_str(), task.attempt))
        .collect();
    assert_eq!(shown, [("slice-api-2", 1), ("slice-copy", 0)]);
    assert_eq!(tasks[0].title.as_deref(), Some("api 작업"));

    for done in ["slice-api", "slice-other"] {
        let err = fx
            .db
            .start_pm_work_session("slice-copy", &[done.to_string()], "x")
            .expect_err("only the latest attempt counts");
        assert_eq!(code_of(&err), "task_dependency_waiting");
    }
    fx.db
        .start_pm_work_session("slice-copy", &["slice-api-2".to_string()], "x")
        .expect("run is done");
}

#[test]
fn a_rejected_plan_is_not_listed() {
    let fx = Fixture::new(&poster_and_copy());
    assert_eq!(fx.db.list_pm_work_tasks(&fx.pm).expect("list").len(), 3);
    fx.db
        .decide_pm_batch("proj-a", PLAN, SHA, false, |_, _| Ok(()))
        .expect("reject");
    assert!(fx.db.list_pm_work_tasks(&fx.pm).expect("list").is_empty());
}

#[test]
fn nothing_starts_or_resumes_in_an_archived_project_or_session() {
    let mut tasks = poster_and_copy();
    tasks.push(task("app", WorkCompletion::Checks, &[]));
    let fixture = Fixture::new(&tasks);
    fixture.approve();
    let poster = fixture.start("poster").expect("start");
    let session_id = poster.session_id.expect("session");
    let resume = |slice_ref: &str| {
        fixture
            .db
            .resume_pm_work_task(&format!("slice-{slice_ref}"))
            .map(|_| ())
    };
    fixture
        .db
        .set_session_archived(&session_id, true)
        .expect("archive session");
    assert_eq!(
        code_of(&resume("poster").expect_err("archived session")),
        "work_session_archived"
    );
    fixture
        .db
        .set_session_archived(&session_id, false)
        .expect("restore session");
    resume("poster").expect("resume");

    fixture.db.archive_project("proj-a").expect("archive");
    for refused in [
        fixture.start("copy").map(|_| ()),
        fixture.db.claim_pm_work_run("slice-app", &[]).map(|_| ()),
        resume("poster"),
    ] {
        assert_eq!(
            code_of(&refused.expect_err("archived project")),
            "project_archived"
        );
    }
}
