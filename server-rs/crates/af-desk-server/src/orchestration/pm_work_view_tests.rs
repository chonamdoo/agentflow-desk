use af_desk_db::conversation_quotes::ConversationMessage;
use af_desk_db::{
    PAUSED_BY_RESTART, PmSwarmSlice, SliceMode, SliceProvenance, WorkMessage, WorkOption,
    WorkOwnerMessage, WorkRequest, WorkRequestType, WorkTurn,
};

use super::*;
use crate::orchestration::pm_work_block::attach_block;
use crate::session_extensions::BlockedRun;

const AT: &str = "2026-12-23T05:00:00.000Z";
const LATER: &str = "2026-12-23T05:10:00.000Z";

fn task(slice_ref: &str, completion: WorkCompletion) -> PmWorkTask {
    PmWorkTask {
        slice: PmSwarmSlice {
            slice_id: format!("slice-{slice_ref}"),
            project_id: "project".to_string(),
            mode: SliceMode::Plan,
            state: SliceState::Submitted,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[]".to_string(),
            plan_id: Some("plan".to_string()),
            plan_sha: Some("sha".to_string()),
            authorized_estop_epoch: 0,
            start_attempted: true,
            request_id: format!("plan:attempt-0:{slice_ref}"),
            af_run_id: None,
            pinned_provider: "any-provider".to_string(),
            pinned_model: "model".to_string(),
            pinned_effort: None,
            model_observation_status: "none".to_string(),
            created_at: AT.to_string(),
            updated_at: AT.to_string(),
        },
        slice_ref: slice_ref.to_string(),
        attempt: 0,
        completion,
        kind: None,
        title: Some(slice_ref.to_string()),
        depends_on: Vec::new(),
        requires_full_results: Vec::new(),
        parent_session_id: "pm".to_string(),
        session_id: Some(format!("session-{slice_ref}")),
        stopped_at: None,
        stop_reason: None,
        outbox: Vec::new(),
        request: None,
        result: None,
        accepted_at: None,
        failure_code: None,
        failure_detail: None,
        failure_seen: None,
        plan_approved: true,
        started_at: Some(AT.to_string()),
        turn: None,
        owner_message: None,
    }
}

fn session_task(turn: Option<&str>) -> PmWorkTask {
    let mut task = task("poster", WorkCompletion::HumanChoice);
    task.turn = turn.map(|status| WorkTurn {
        id: "turn".to_string(),
        status: status.to_string(),
        started_at: AT.to_string(),
        completed_at: (status != "running").then(|| LATER.to_string()),
        first_started_at: AT.to_string(),
    });
    task
}

fn with(mut task: PmWorkTask, change: impl FnOnce(&mut PmWorkTask)) -> PmWorkTask {
    change(&mut task);
    task
}

fn request(request_type: WorkRequestType, phase: WorkRequestPhase) -> WorkRequest {
    WorkRequest {
        id: "wreq-1".to_string(),
        request_type,
        phase,
        title: "골라 주세요".to_string(),
        content: json!({}),
        options: vec![WorkOption {
            id: "option-1".to_string(),
            title: "따뜻한 색".to_string(),
        }],
        created_at: AT.to_string(),
        turn_id: None,
        approved_epoch: None,
    }
}

fn snapshot(tasks: Vec<PmWorkTask>) -> WorkSnapshot {
    WorkSnapshot {
        parent_archived: false,
        session_id: "pm".to_string(),
        project_id: "project".to_string(),
        tasks,
        notes: HashMap::new(),
        session_providers: HashMap::new(),
        provider_refusals: HashMap::new(),
        read_only_blocked_providers: HashSet::new(),
        runs: HashMap::new(),
        board_read_epoch: None,
        blocks: HashMap::new(),
        answers: PmAnswerSummary::default(),
        teams: WorkTeams::default(),
        waiting_teams: Default::default(),
        estop: false,
        estop_epoch: 0,
        host_hold: false,
    }
}

fn run(status: RunStatus) -> RunFacts {
    RunFacts {
        status,
        board_paused: None,
        board_notices: Vec::new(),
        evidence: RunEvidence::Found("run-1".to_string()),
        changed_files: None,
        activity: None,
        ended_at: None,
    }
}

fn later() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(LATER)
        .expect("time")
        .with_timezone(&chrono::Utc)
}

fn first(snapshot: &WorkSnapshot) -> Value {
    snapshot.to_json(later())["tasks"][0].clone()
}

fn standing_of(task: PmWorkTask) -> (String, Option<String>) {
    let view = first(&snapshot(vec![task]));
    (
        view["status"].as_str().expect("status").to_string(),
        view["reason"].as_str().map(str::to_string),
    )
}

#[test]
fn session_tasks_follow_the_contract_table() {
    let open = |kind| request(kind, WorkRequestPhase::Open);
    let message = WorkMessage {
        key: "k".to_string(),
        text: "t".to_string(),
    };
    let paused = |reason: &str| {
        let reason = reason.to_string();
        move |task: &mut PmWorkTask| {
            task.stopped_at = Some(AT.to_string());
            task.stop_reason = Some(reason);
        }
    };
    let cases: Vec<(PmWorkTask, &str, Option<&str>)> = vec![
        (
            with(session_task(None), |t| {
                t.plan_approved = false;
                t.slice.state = SliceState::Scoped;
            }),
            "not_started",
            Some("plan_not_approved"),
        ),
        (
            with(session_task(None), |t| {
                t.session_id = None;
                t.slice.state = SliceState::Approved;
            }),
            "waiting",
            Some("slot"),
        ),
        (session_task(Some("running")), "running", None),
        (
            session_task(Some("completed")),
            "needs_review",
            Some("no_result"),
        ),
        (
            session_task(Some("interrupted")),
            "paused",
            Some("turn_interrupted"),
        ),
        (session_task(Some("failed")), "failed", Some("turn_failed")),
        (
            with(session_task(Some("completed")), |t| {
                t.request = Some(open(WorkRequestType::Result));
            }),
            "needs_review",
            Some("result"),
        ),
        (
            with(session_task(Some("completed")), |t| {
                t.request = Some(open(WorkRequestType::SendCheck));
            }),
            "needs_review",
            Some("send_check"),
        ),
        (
            with(session_task(Some("completed")), |t| {
                t.request = Some(request(WorkRequestType::Send, WorkRequestPhase::Sending));
            }),
            "running",
            None,
        ),
        (
            with(session_task(Some("completed")), paused("user")),
            "paused",
            Some("user"),
        ),
        (
            with(session_task(Some("interrupted")), paused(PAUSED_BY_RESTART)),
            "paused",
            Some("server_restarted"),
        ),
        (
            with(session_task(Some("completed")), |t| {
                paused("user")(t);
                t.request = Some(open(WorkRequestType::Question));
            }),
            "needs_review",
            Some("question"),
        ),
        (
            with(session_task(Some("completed")), |t| {
                t.outbox = vec![message.clone()];
                t.failure_code = Some("start_failed".to_string());
            }),
            "failed",
            Some("start_failed"),
        ),
        (
            with(session_task(None), |t| {
                t.slice.state = SliceState::Withdrawn;
            }),
            "failed",
            Some("withdrawn"),
        ),
        (
            with(session_task(Some("completed")), |t| {
                t.accepted_at = Some(LATER.to_string());
            }),
            "done",
            None,
        ),
    ];
    for (task, status, reason) in cases {
        assert_eq!(
            standing_of(task.clone()),
            (status.to_string(), reason.map(str::to_string)),
            "{task:#?}"
        );
    }
}

#[test]
fn only_work_that_can_still_continue_holds_a_delete() {
    let hold = |task: PmWorkTask| snapshot(vec![task]).delete_hold(None);
    let answer = Some(DeleteHold::Answer);
    let paused = |mut task: PmWorkTask| {
        task.stopped_at = Some(AT.to_string());
        task.stop_reason = Some("user".to_string());
        task
    };
    assert_eq!(hold(session_task(Some("running"))), answer);
    assert_eq!(hold(session_task(Some("completed"))), answer);
    assert_eq!(hold(session_task(Some("interrupted"))), answer);
    assert_eq!(hold(session_task(Some("failed"))), answer);
    assert_eq!(hold(paused(session_task(Some("completed")))), answer);
    assert_eq!(
        hold(with(session_task(Some("completed")), |t| {
            t.outbox = vec![WorkMessage {
                key: "k".to_string(),
                text: "t".to_string(),
            }];
            t.failure_code = Some("start_failed".to_string());
        })),
        answer
    );
    assert_eq!(
        hold(with(session_task(None), |t| {
            t.session_id = None;
            t.slice.state = SliceState::Approved;
        })),
        answer
    );
    assert_eq!(
        hold(with(session_task(None), |t| {
            t.plan_approved = false;
            t.slice.state = SliceState::Scoped;
        })),
        None
    );
    assert_eq!(
        hold(with(session_task(Some("completed")), |t| {
            t.slice.state = SliceState::Withdrawn;
        })),
        None
    );
    assert_eq!(
        hold(with(session_task(Some("completed")), |t| {
            t.accepted_at = Some(LATER.to_string());
        })),
        None
    );

    let checked = |status: RunStatus| {
        let checked = task("checks", WorkCompletion::Checks);
        let id = checked.slice.slice_id.clone();
        let mut view = snapshot(vec![checked]);
        view.runs.insert(id, run(status));
        view.delete_hold(None)
    };
    for status in [
        RunStatus::Running,
        RunStatus::NeedsYou,
        RunStatus::Blocked(None),
        RunStatus::Unknown,
    ] {
        assert_eq!(checked(status.clone()), Some(DeleteHold::Run), "{status:?}");
    }
    for status in [
        RunStatus::Done,
        RunStatus::Failed,
        RunStatus::Refused,
        RunStatus::Cancelled,
    ] {
        assert_eq!(checked(status.clone()), None, "{status:?}");
    }
    let mut paused_check = snapshot(vec![paused(task("checks", WorkCompletion::Checks))]);
    paused_check
        .runs
        .insert("slice-checks".to_string(), run(RunStatus::Running));
    assert_eq!(paused_check.delete_hold(None), answer);

    let both = snapshot(vec![
        task("checks", WorkCompletion::Checks),
        session_task(Some("running")),
    ]);
    assert_eq!(both.delete_hold(None), answer);
    assert_eq!(
        both.delete_hold(Some("slice-checks")),
        Some(DeleteHold::Run)
    );
    assert_eq!(both.delete_hold(Some("slice-poster")), answer);
    assert_eq!(both.delete_hold(Some("slice-other")), None);
}

#[test]
fn what_an_agent_says_never_reads_as_done() {
    let task = with(session_task(Some("completed")), |t| {
        t.request = Some(request(WorkRequestType::Result, WorkRequestPhase::Open));
    });
    let mut snapshot = snapshot(vec![task]);
    snapshot.notes.insert(
        "session-poster".to_string(),
        WorkSessionNotes {
            todo_list: Some(json!({ "todos": [{ "text": "다 했어요", "status": "completed" }] })),
            last_text: Some("작업을 완료했어요".to_string()),
            last_error: None,
        },
    );
    let view = first(&snapshot);
    assert_eq!(view["status"], "needs_review");
    assert_eq!(view["endedAt"], Value::Null);
    assert_eq!(view["elapsedMs"], 600_000);
}

#[test]
fn runs_follow_the_board_and_unknown_counts_stay_null() {
    let states = [
        (RunStatus::Running, "running", None),
        (RunStatus::NeedsYou, "needs_review", Some("run_needs_you")),
        (
            RunStatus::Blocked(None),
            "needs_review",
            Some("run_blocked"),
        ),
        (RunStatus::Unknown, "needs_review", Some("start_unknown")),
        (RunStatus::Failed, "failed", Some("run_failed")),
        (RunStatus::Refused, "failed", Some("start_failed")),
        (RunStatus::Cancelled, "failed", Some("cancelled")),
        (RunStatus::Done, "done", None),
    ];
    for (status, name, reason) in states {
        let mut snapshot = snapshot(vec![task("app", WorkCompletion::Checks)]);
        snapshot
            .runs
            .insert("slice-app".to_string(), run(status.clone()));
        let view = first(&snapshot);
        assert_eq!(view["status"], name);
        assert_eq!(view["reason"].as_str(), reason);
        assert_eq!(view["changedFiles"], Value::Null);
        assert_eq!(view["runId"], "run-1");
        assert_eq!(
            view["canPause"].as_bool(),
            Some(matches!(status, RunStatus::Running | RunStatus::NeedsYou)),
            "{status:?}"
        );
        assert_eq!(view["canResume"], false, "{status:?}");
        assert_eq!(
            snapshot.is_unfinished(&snapshot.tasks[0]),
            matches!(
                status,
                RunStatus::Running
                    | RunStatus::NeedsYou
                    | RunStatus::Blocked(_)
                    | RunStatus::Unknown
            ),
            "{status:?}"
        );
    }
    let blocked_with_detail = WorkBlock {
        reason: "custom_blocked",
        text: "리뷰어 인증이 필요해요.".to_string(),
        unblock: None,
    };
    let mut blocked_detail_snap = snapshot(vec![task("app", WorkCompletion::Checks)]);
    blocked_detail_snap.runs.insert(
        "slice-app".to_string(),
        run(RunStatus::Blocked(Some(blocked_with_detail))),
    );
    let detail_view = first(&blocked_detail_snap);
    assert_eq!(detail_view["status"], "needs_review");
    assert_eq!(detail_view["canPause"], false);
    assert_eq!(detail_view["canResume"], false);
    assert_eq!(detail_view["activity"], "리뷰어 인증이 필요해요.");
    let mut unattached = snapshot(vec![task("app", WorkCompletion::Checks)]);
    unattached
        .runs
        .insert("slice-app".to_string(), run(RunStatus::Running));
    let card = BlockedRun {
        run: unattached
            .run_id(&unattached.tasks[0])
            .expect("run")
            .to_string(),
        code: "stalled".to_string(),
        count: Some(3),
    };
    for provider in SupportedProvider::ALL {
        unattached
            .blocks
            .insert("slice-app".to_string(), attach_block(&card, provider.id()));
        let view = first(&unattached);
        assert_eq!(view["status"], "needs_review");
        assert_eq!(view["reason"], "worker_not_attached");
        assert_eq!(view["unblock"], "inbox");
        assert!(view["activity"].as_str().unwrap().contains("3번"));
    }
    unattached
        .runs
        .insert("slice-app".to_string(), run(RunStatus::Done));
    assert_eq!(first(&unattached)["status"], "done");
    assert_eq!(first(&unattached)["unblock"], Value::Null);

    let lost = with(task("app", WorkCompletion::Checks), |t| {
        t.slice.state = SliceState::Unknown;
    });
    assert_eq!(standing_of(lost).1.as_deref(), Some("start_unknown"));

    let blocked_paused = with(task("app", WorkCompletion::Checks), |t| {
        t.stopped_at = Some(AT.to_string());
        t.stop_reason = Some("user".to_string());
    });
    let mut blocked_snap = snapshot(vec![blocked_paused]);
    blocked_snap
        .runs
        .insert("slice-app".to_string(), run(RunStatus::Blocked(None)));
    let view = first(&blocked_snap);
    assert_eq!(view["status"], "paused");
    assert_eq!(view["reason"], "user");
    assert_eq!(view["canResume"], false);
    assert!(!blocked_snap.can_resume_task(&blocked_snap.tasks[0]));
}

#[test]
fn a_stop_holds_waiting_tasks_until_the_owner_continues() {
    let waiting = with(session_task(None), |t| {
        t.session_id = None;
        t.slice.state = SliceState::Approved;
    });
    let mut stopped = snapshot(vec![waiting]);
    stopped.estop = true;
    stopped.estop_epoch = 1;
    let view = first(&stopped);
    assert_eq!(
        (view["reason"].as_str(), view["canResume"].as_bool()),
        (Some("estop"), Some(false))
    );
    stopped.estop = false;
    let view = first(&stopped);
    assert_eq!(
        (view["reason"].as_str(), view["canResume"].as_bool()),
        (Some("estop"), Some(true))
    );
    stopped.tasks[0].slice.authorized_estop_epoch = 1;
    assert_eq!(first(&stopped)["reason"], "slot");
}

#[test]
fn dependencies_name_only_the_unfinished_tasks() {
    let done = with(session_task(Some("completed")), |t| {
        t.accepted_at = Some(LATER.to_string());
    });
    let copy = task("copy", WorkCompletion::HumanApproval);
    let post = with(task("post", WorkCompletion::HumanApproval), |t| {
        t.session_id = None;
        t.slice.state = SliceState::Approved;
        t.depends_on = vec!["poster".to_string(), "copy".to_string()];
    });
    let view = first(&snapshot(vec![post, copy, done]));
    assert_eq!(view["reason"], "dependency");
    assert_eq!(
        view["waitingFor"],
        json!([{ "ref": "copy", "title": "copy" }])
    );
}

#[test]
fn talking_to_a_paused_task_reaches_the_pm_and_time_never_changes_the_revision() {
    let task = with(session_task(Some("running")), |t| {
        t.stopped_at = Some(AT.to_string());
        t.stop_reason = Some("user".to_string());
        t.owner_message = Some(WorkOwnerMessage {
            text: "더 밝게\n부탁해요".to_string(),
            at: LATER.to_string(),
        });
    });
    let snapshot = snapshot(vec![task]);
    assert_eq!(
        snapshot.digest(|id, limit| {
            assert_eq!(id, "session-poster");
            assert_eq!(limit, 8);
            Ok(ConversationWindow {
                messages: vec![ConversationMessage {
                    message_id: "direct".to_string(),
                    text: "더 밝게\n부탁해요".to_string(),
                }],
                omitted: false,
            })
        }),
        [r#"- poster [poster] status=running owner_said_in_task="더 밝게\n부탁해요""#]
    );
    let unavailable = snapshot.digest(|_, _| {
        Err(DbError::NotFound {
            code: "session_not_found",
            message: "unavailable".into(),
        })
    });
    assert_eq!(
        unavailable,
        ["- poster [poster] status=running owner_messages_incomplete=true"]
    );
    let early = snapshot.to_json(later());
    let late = snapshot.to_json(later() + chrono::Duration::seconds(30));
    assert_eq!(early["revision"], late["revision"]);
    assert_ne!(
        early["tasks"][0]["elapsedMs"],
        late["tasks"][0]["elapsedMs"]
    );
}

#[test]
fn pm_sees_the_last_constraint_without_treating_a_partial_message_as_complete() {
    let token = ["ghp", "_", &"a1B2".repeat(9)].concat();
    let mut digest = String::new();
    append_direct_messages(
        &mut digest,
        ConversationWindow {
            messages: vec![ConversationMessage {
                message_id: "long".to_string(),
                text: format!(
                    "포스터 {token}\n{}\n게시하지 마세요",
                    "구성".repeat(MAX_DIRECT_CHARS)
                ),
            }],
            omitted: false,
        },
    );
    assert!(digest.contains("owner_messages_incomplete=true"));
    assert!(digest.contains("포스터") && digest.contains("게시하지 마세요"));
    assert!(!digest.contains(&token) && !digest.contains('\n'));
    assert!(digest.chars().count() < MAX_DIRECT_CHARS + 100);
    digest.clear();
    append_direct_messages(&mut digest, ConversationWindow::default());
    assert_eq!(digest, " owner_messages_incomplete=true");
}

#[test]
fn one_line_is_short_and_hides_secrets() {
    assert_eq!(
        one_line("\n  첫 줄  입니다 \n둘째"),
        Some("첫 줄 입니다".to_string())
    );
    assert_eq!(one_line(" \n "), None);
    let long = one_line(&"가".repeat(400)).expect("line");
    assert_eq!(long.chars().count(), 200);
    let token = ["ghp", "_", &"a1B2".repeat(9)].concat();
    assert!(
        !one_line(&format!("값은 {token} 이에요"))
            .expect("line")
            .contains(&token)
    );
}

#[test]
fn a_past_attempt_keeps_its_own_ending_whatever_the_host_does_now() {
    let providers = crate::providers::registered_descriptors()
        .map(|descriptor| descriptor.id.to_string())
        .chain(["brand-new-local".to_string()]);
    for provider in providers {
        let past = with(session_task(Some("failed")), |task| {
            task.slice.pinned_provider.clone_from(&provider);
        });
        let mut now = snapshot(Vec::new());
        now.estop = true;
        now.estop_epoch = 3;
        now.host_hold = true;
        let view = first(&now.for_past_attempt(past, HashMap::new()));
        assert_eq!(view["status"], "failed", "{provider}");
        assert_eq!(view["reason"], "turn_failed", "{provider}");
        assert_eq!(view["endedAt"], LATER, "{provider}");
    }
}

#[test]
fn completed_work_session_without_mcp_transport_reports_explicit_reason() {
    for provider in SupportedProvider::ALL {
        let completed = with(session_task(Some("completed")), |task| {
            task.slice.pinned_provider = provider.id().to_string();
        });
        let view = first(&snapshot(vec![completed]));
        assert_eq!(view["status"], "needs_review", "{}", provider.id());
        if !provider.supports_session_work_tools_mcp() {
            assert_eq!(
                view["reason"],
                "provider_mcp_unsupported",
                "{}",
                provider.id()
            );
            assert_eq!(view["canPause"], false, "{}", provider.id());
            assert_eq!(view["canResume"], false, "{}", provider.id());
        } else {
            assert_eq!(view["reason"], "no_result", "{}", provider.id());
            assert_eq!(view["canPause"], false, "{}", provider.id());
            assert_eq!(view["canResume"], true, "{}", provider.id());
        }
    }

    let mcp_provider = SupportedProvider::ALL
        .into_iter()
        .find(|provider| provider.supports_session_work_tools_mcp())
        .expect("mcp provider");
    let unsupported_provider = SupportedProvider::ALL
        .into_iter()
        .find(|provider| !provider.supports_session_work_tools_mcp());
    if let Some(unsupported_provider) = unsupported_provider {
        let switched_to_mcp = with(session_task(Some("completed")), |task| {
            task.slice.pinned_provider = unsupported_provider.id().to_string();
        });
        let mut snap = snapshot(vec![switched_to_mcp]);
        snap.session_providers
            .insert("slice-poster".to_string(), mcp_provider.id().to_string());
        let view = first(&snap);
        assert_eq!(view["reason"], "no_result");
        assert_eq!(view["canResume"], true);
        assert!(snap.can_resume_task(&snap.tasks[0]));
        assert!(!snap.is_mcp_unsupported(&snap.tasks[0]));

        let switched_to_unsupported = with(session_task(Some("completed")), |task| {
            task.slice.pinned_provider = mcp_provider.id().to_string();
        });
        let mut snap = snapshot(vec![switched_to_unsupported]);
        snap.session_providers.insert(
            "slice-poster".to_string(),
            unsupported_provider.id().to_string(),
        );
        let view = first(&snap);
        assert_eq!(view["reason"], "provider_mcp_unsupported");
        assert_eq!(view["canResume"], false);
        assert!(!snap.can_resume_task(&snap.tasks[0]));
        assert!(snap.is_mcp_unsupported(&snap.tasks[0]));
    }
}

#[test]
fn approved_check_run_with_provider_refusal_reports_refusal_instead_of_waiting_slot() {
    let approved = with(task("app", WorkCompletion::Checks), |task| {
        task.slice.state = SliceState::Approved;
        task.session_id = None;
    });
    let mut snap = snapshot(vec![approved]);
    snap.provider_refusals.insert(
        "slice-app".to_string(),
        FactoryWorkerRefusal {
            provider: Some("codex".to_string()),
            code: "provider_disabled".to_string(),
            missing: None,
            message: "Codex이(가) 꺼져 있어요. 설정에서 켤 수 있어요.".to_string(),
        },
    );
    let view = first(&snap);
    assert_eq!(view["status"], "paused");
    assert_eq!(view["reason"], "provider_disabled");
    assert_eq!(
        view["activity"],
        "Codex이(가) 꺼져 있어요. 설정에서 켤 수 있어요."
    );
    assert_eq!(view["canPause"], false);
    assert_eq!(view["canResume"], false);
    assert!(!snap.can_resume_task(&snap.tasks[0]));

    let approved_session = with(session_task(None), |task| {
        task.slice.state = SliceState::Approved;
        task.session_id = None;
    });
    let mut sess_snap = snapshot(vec![approved_session]);
    sess_snap.provider_refusals.insert(
        "slice-poster".to_string(),
        FactoryWorkerRefusal {
            provider: Some("codex".to_string()),
            code: "provider_disabled".to_string(),
            missing: None,
            message: "Codex이(가) 꺼져 있어요. 설정에서 켤 수 있어요.".to_string(),
        },
    );
    let sess_view = first(&sess_snap);
    assert_eq!(sess_view["status"], "paused");
    assert_eq!(sess_view["reason"], "provider_disabled");
    assert_eq!(
        sess_view["activity"],
        "Codex이(가) 꺼져 있어요. 설정에서 켤 수 있어요."
    );
    assert_eq!(sess_view["canPause"], false);
    assert_eq!(sess_view["canResume"], false);
    assert!(!sess_snap.can_resume_task(&sess_snap.tasks[0]));
}

#[test]
fn for_past_attempt_preserves_session_provider_override() {
    let mcp_provider = SupportedProvider::ALL
        .into_iter()
        .find(|provider| provider.supports_session_work_tools_mcp())
        .expect("mcp provider");
    let unsupported_provider = SupportedProvider::ALL
        .into_iter()
        .find(|provider| !provider.supports_session_work_tools_mcp());
    if let Some(unsupported_provider) = unsupported_provider {
        let past = with(session_task(Some("completed")), |task| {
            task.slice.pinned_provider = mcp_provider.id().to_string();
        });
        let mut parent = snapshot(Vec::new());
        parent.session_providers.insert(
            "slice-poster".to_string(),
            unsupported_provider.id().to_string(),
        );
        let view = first(&parent.for_past_attempt(past, HashMap::new()));
        assert_eq!(view["status"], "needs_review");
        assert_eq!(view["reason"], "provider_mcp_unsupported");
        assert_eq!(view["canResume"], false);
    }
}

#[test]
fn approved_runnable_task_without_work_tool_mcp_stops_before_slot_and_host_hold() {
    let approved = |provider: &str| {
        with(session_task(None), |task| {
            task.slice.state = SliceState::Approved;
            task.session_id = None;
            task.slice.pinned_provider = provider.to_string();
        })
    };
    for provider in SupportedProvider::ALL {
        let mut snap = snapshot(vec![approved(provider.id())]);
        let view = first(&snap);
        if provider.supports_session_work_tools_mcp() {
            assert_eq!(view["status"], "waiting", "{}", provider.id());
            assert_eq!(view["reason"], "slot", "{}", provider.id());
            assert!(
                !snap.is_mcp_unsupported(&snap.tasks[0]),
                "{}",
                provider.id()
            );
        } else {
            assert_eq!(view["status"], "needs_review", "{}", provider.id());
            assert_eq!(
                view["reason"],
                "provider_mcp_unsupported",
                "{}",
                provider.id()
            );
            assert_eq!(view["canPause"], false, "{}", provider.id());
            assert_eq!(view["canResume"], false, "{}", provider.id());
            assert!(snap.is_mcp_unsupported(&snap.tasks[0]), "{}", provider.id());
            assert!(!snap.can_resume_task(&snap.tasks[0]), "{}", provider.id());

            snap.host_hold = true;
            let held = first(&snap);
            assert_eq!(held["status"], "needs_review", "{}", provider.id());
            assert_eq!(
                held["reason"],
                "provider_mcp_unsupported",
                "{}",
                provider.id()
            );
            assert_eq!(held["canPause"], false, "{}", provider.id());
            assert_eq!(held["canResume"], false, "{}", provider.id());
        }
    }

    let checks = with(task("app", WorkCompletion::Checks), |task| {
        task.slice.state = SliceState::Approved;
        task.session_id = None;
        task.slice.pinned_provider = SupportedProvider::Grok.id().to_string();
    });
    let checks_snap = snapshot(vec![checks]);
    assert_eq!(first(&checks_snap)["status"], "waiting");
    assert_eq!(first(&checks_snap)["reason"], "slot");
    assert!(!checks_snap.is_mcp_unsupported(&checks_snap.tasks[0]));

    let mcp_provider = SupportedProvider::ALL
        .into_iter()
        .find(|provider| provider.supports_session_work_tools_mcp())
        .expect("mcp provider");
    let mut overridden_to_unsupported = snapshot(vec![approved(mcp_provider.id())]);
    overridden_to_unsupported.session_providers.insert(
        "slice-poster".to_string(),
        SupportedProvider::Grok.id().to_string(),
    );
    assert_eq!(
        first(&overridden_to_unsupported)["reason"],
        "provider_mcp_unsupported"
    );
    assert!(overridden_to_unsupported.is_mcp_unsupported(&overridden_to_unsupported.tasks[0]));

    let mut overridden_to_supported = snapshot(vec![approved(SupportedProvider::Grok.id())]);
    overridden_to_supported
        .session_providers
        .insert("slice-poster".to_string(), mcp_provider.id().to_string());
    assert_eq!(first(&overridden_to_supported)["status"], "waiting");
    assert_eq!(first(&overridden_to_supported)["reason"], "slot");
    assert!(!overridden_to_supported.is_mcp_unsupported(&overridden_to_supported.tasks[0]));
}

#[test]
fn approved_unsupported_task_preserves_existing_status_priorities() {
    let base = || {
        with(session_task(None), |task| {
            task.slice.state = SliceState::Approved;
            task.session_id = None;
            task.slice.pinned_provider = SupportedProvider::Grok.id().to_string();
        })
    };

    let dep = task("copy", WorkCompletion::HumanApproval);
    let waiting = with(base(), |task| {
        task.depends_on = vec!["copy".to_string()];
    });
    let waiting_snap = snapshot(vec![waiting, dep]);
    assert_eq!(first(&waiting_snap)["status"], "waiting");
    assert_eq!(first(&waiting_snap)["reason"], "dependency");
    assert!(!waiting_snap.is_mcp_unsupported(&waiting_snap.tasks[0]));

    let mut refused_snap = snapshot(vec![base()]);
    refused_snap.provider_refusals.insert(
        "slice-poster".to_string(),
        FactoryWorkerRefusal {
            provider: Some(SupportedProvider::Grok.id().to_string()),
            code: "provider_disabled".to_string(),
            missing: None,
            message: "Grok disabled".to_string(),
        },
    );
    assert_eq!(first(&refused_snap)["status"], "paused");
    assert_eq!(first(&refused_snap)["reason"], "provider_disabled");
    assert!(!refused_snap.is_mcp_unsupported(&refused_snap.tasks[0]));

    let paused = with(base(), |task| {
        task.stopped_at = Some(AT.to_string());
        task.stop_reason = Some("user".to_string());
    });
    let paused_snap = snapshot(vec![paused]);
    assert_eq!(first(&paused_snap)["status"], "paused");
    assert_eq!(first(&paused_snap)["reason"], "user");
    assert_eq!(first(&paused_snap)["canResume"], false);
    assert!(paused_snap.is_mcp_unsupported(&paused_snap.tasks[0]));

    let mut estop_snap = snapshot(vec![base()]);
    estop_snap.estop = true;
    estop_snap.estop_epoch = 1;
    assert_eq!(first(&estop_snap)["status"], "paused");
    assert_eq!(first(&estop_snap)["reason"], "estop");
    assert_eq!(first(&estop_snap)["canResume"], false);

    let open_req = with(base(), |task| {
        task.request = Some(request(WorkRequestType::Question, WorkRequestPhase::Open));
    });
    let req_snap = snapshot(vec![open_req]);
    assert_eq!(first(&req_snap)["status"], "needs_review");
    assert_eq!(first(&req_snap)["reason"], "question");
    assert!(!req_snap.is_mcp_unsupported(&req_snap.tasks[0]));

    let running = with(base(), |task| {
        task.turn = Some(WorkTurn {
            id: "turn".to_string(),
            status: "running".to_string(),
            started_at: AT.to_string(),
            completed_at: None,
            first_started_at: AT.to_string(),
        });
    });
    let running_snap = snapshot(vec![running]);
    assert_eq!(first(&running_snap)["status"], "running");
    assert!(!running_snap.is_mcp_unsupported(&running_snap.tasks[0]));

    let unapproved = with(base(), |task| {
        task.plan_approved = false;
        task.slice.state = SliceState::Scoped;
    });
    let unapproved_snap = snapshot(vec![unapproved]);
    assert_eq!(first(&unapproved_snap)["status"], "not_started");
    assert_eq!(first(&unapproved_snap)["reason"], "plan_not_approved");
    assert!(!unapproved_snap.is_mcp_unsupported(&unapproved_snap.tasks[0]));

    let withdrawn = with(base(), |task| {
        task.slice.state = SliceState::Withdrawn;
    });
    let withdrawn_snap = snapshot(vec![withdrawn]);
    assert_eq!(first(&withdrawn_snap)["status"], "failed");
    assert_eq!(first(&withdrawn_snap)["reason"], "withdrawn");
    assert!(!withdrawn_snap.is_mcp_unsupported(&withdrawn_snap.tasks[0]));

    let done = with(base(), |task| {
        task.accepted_at = Some(LATER.to_string());
    });
    let done_snap = snapshot(vec![done]);
    assert_eq!(first(&done_snap)["status"], "done");
    assert!(!done_snap.is_mcp_unsupported(&done_snap.tasks[0]));

    let start_failed = with(base(), |task| {
        task.outbox = vec![WorkMessage {
            key: "k".to_string(),
            text: "t".to_string(),
        }];
        task.failure_code = Some("start_failed".to_string());
    });
    let failed_snap = snapshot(vec![start_failed]);
    assert_eq!(first(&failed_snap)["status"], "failed");
    assert_eq!(first(&failed_snap)["reason"], "start_failed");
    assert!(!failed_snap.is_mcp_unsupported(&failed_snap.tasks[0]));
}
