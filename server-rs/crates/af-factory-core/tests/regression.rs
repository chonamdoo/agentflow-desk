use af_factory_core::{
    AutonomyMode, ChangedFile, Deployment, DeploymentStatus, Effect, FactoryLimits, GatePolicy,
    HEALTH_MIN_INTERVAL_SECONDS, HealthProgress, HumanReason, InboxKind, InboxPriority, ItemEvent,
    ItemStage, ItemState, LocalDay, LoopState, MergeCommitFacts, MergeEvidence, Observations,
    PauseReason, PostMergeRecord, PostMergeWatch, PrRef, PreviousPath, PullRequestFacts,
    REVERT_LOOKUP_LIMIT, RevertCheck, RevertComparison, RevertCreation, RevertFacts,
    RevertPrRecord, SignalReading, SignalReadings, SignalSource, SignalVerdict, TreeFile,
    TreeListing, WatchOutcome, WatchResult, WorkflowRun, build_protected_path_policy_with_vision,
    check_revert_conditions, commit_has_no_deployment, compare_revert, decide_watch, desired_inbox,
    judge_ci, judge_deployments, next, plan,
};

const SINCE: i64 = 1_000;
const UNTIL: i64 = 1_300;
const URL: &str = "https://example.test/health";
const MERGE_SHA: &str = "1111111111111111111111111111111111111111";
const OTHER_SHA: &str = "2222222222222222222222222222222222222222";

fn run(id: u64, attempt: u32, status: &str, conclusion: Option<&str>) -> WorkflowRun {
    WorkflowRun {
        id,
        attempt,
        status: status.to_string(),
        conclusion: conclusion.map(str::to_string),
    }
}

fn finished(conclusions: &[&str]) -> Vec<WorkflowRun> {
    (1u64..)
        .zip(conclusions)
        .map(|(id, conclusion)| run(id, 1, "completed", Some(conclusion)))
        .collect()
}

#[test]
fn regression_ci_passes_only_when_every_run_finished_well_with_one_success() {
    for passing in [
        vec!["success"],
        vec!["success", "neutral"],
        vec!["skipped", "success", "neutral"],
    ] {
        assert_eq!(
            judge_ci(Some(&finished(&passing)), 50),
            SignalVerdict::Pass,
            "{passing:?}"
        );
    }
    for unknown in [vec![], vec!["neutral"], vec!["skipped", "neutral"]] {
        assert_eq!(
            judge_ci(Some(&finished(&unknown)), 50),
            SignalVerdict::Unknown,
            "{unknown:?}"
        );
    }
    assert_eq!(judge_ci(None, 50), SignalVerdict::Unknown);
}

#[test]
fn regression_ci_fails_only_on_failure() {
    assert_eq!(
        judge_ci(Some(&finished(&["success", "failure"])), 50),
        SignalVerdict::Fail
    );
    for conclusion in [
        "cancelled",
        "timed_out",
        "action_required",
        "startup_failure",
        "stale",
        "a_future_value",
        "",
    ] {
        assert_eq!(
            judge_ci(Some(&finished(&["success", conclusion])), 50),
            SignalVerdict::Unknown,
            "{conclusion}"
        );
    }
    for status in ["queued", "in_progress", "waiting", "a_future_status"] {
        let runs = [
            run(1, 1, "completed", Some("success")),
            run(2, 1, status, None),
        ];
        assert_eq!(
            judge_ci(Some(&runs), 50),
            SignalVerdict::Unknown,
            "{status}"
        );
        let stale_conclusion = [
            run(1, 1, "completed", Some("success")),
            run(2, 1, status, Some("success")),
        ];
        assert_eq!(
            judge_ci(Some(&stale_conclusion), 50),
            SignalVerdict::Unknown,
            "{status}"
        );
    }
}

#[test]
fn regression_ci_reads_only_the_newest_attempt_of_each_run() {
    let failed_then_passed = [
        run(7, 1, "completed", Some("failure")),
        run(7, 2, "completed", Some("success")),
    ];
    assert_eq!(judge_ci(Some(&failed_then_passed), 50), SignalVerdict::Pass);
    let passed_then_failed = [
        run(7, 2, "completed", Some("failure")),
        run(7, 1, "completed", Some("success")),
    ];
    assert_eq!(judge_ci(Some(&passed_then_failed), 50), SignalVerdict::Fail);
    let different_runs = [
        run(7, 1, "completed", Some("failure")),
        run(8, 2, "completed", Some("success")),
    ];
    assert_eq!(judge_ci(Some(&different_runs), 50), SignalVerdict::Fail);
}

#[test]
fn regression_ci_does_not_pass_when_the_list_reached_the_limit() {
    let runs = finished(&["success", "success"]);
    assert_eq!(judge_ci(Some(&runs), 3), SignalVerdict::Pass);
    assert_eq!(judge_ci(Some(&runs), 2), SignalVerdict::Unknown);
    let failing = finished(&["success", "failure"]);
    assert_eq!(judge_ci(Some(&failing), 2), SignalVerdict::Fail);
}

fn deployment(id: u64, created_at: i64, environment: &str, states: &[&str]) -> Deployment {
    Deployment {
        id,
        created_at,
        environment: environment.to_string(),
        statuses: Some(
            (1u64..)
                .zip(states)
                .map(|(id, state)| DeploymentStatus {
                    id,
                    created_at,
                    state: (*state).to_string(),
                })
                .collect(),
        ),
    }
}

#[test]
fn regression_deployment_judges_each_state() {
    let environments = ["production".to_string()];
    for (state, expected) in [
        ("success", SignalVerdict::Pass),
        ("failure", SignalVerdict::Fail),
        ("error", SignalVerdict::Fail),
        ("inactive", SignalVerdict::Unknown),
        ("pending", SignalVerdict::Unknown),
        ("queued", SignalVerdict::Unknown),
        ("in_progress", SignalVerdict::Unknown),
        ("a_future_value", SignalVerdict::Unknown),
    ] {
        assert_eq!(
            judge_deployments(
                &environments,
                Some(&[deployment(1, 10, "production", &[state])])
            ),
            expected,
            "{state}"
        );
    }
}

#[test]
fn regression_deployment_record_is_missing_only_when_the_list_was_read_and_has_none() {
    let named = ["staging".to_string(), "production".to_string()];
    let elsewhere = [deployment(1, 10, "preview", &["success"])];
    let one = [deployment(1, 10, "production", &["success"])];
    assert!(commit_has_no_deployment(&named, Some(&[])));
    assert!(commit_has_no_deployment(&named, Some(&elsewhere)));
    assert!(!commit_has_no_deployment(&named, Some(&one)));
    assert!(!commit_has_no_deployment(&named, None));
    assert!(!commit_has_no_deployment(&[], Some(&[])));
}

#[test]
fn regression_record_saved_without_the_deployment_field_reads_as_not_missing() {
    let saved = serde_json::json!({
        "result": "unknown",
        "failedSignals": [],
        "since": SINCE,
        "until": UNTIL,
    });
    let record: PostMergeRecord = serde_json::from_value(saved.clone()).expect("record");
    assert!(!record.outcome.no_deployment_record);
    assert_eq!(serde_json::to_value(&record).expect("json"), saved);
}

#[test]
fn regression_deployment_uses_the_newest_status_of_the_newest_deployment() {
    let environments = ["production".to_string()];
    let newest_wins = [
        deployment(2, 20, "production", &["in_progress", "success"]),
        deployment(1, 10, "production", &["failure"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&newest_wins)),
        SignalVerdict::Pass
    );
    let now_failing = [
        deployment(1, 10, "production", &["success"]),
        deployment(2, 20, "production", &["success", "failure"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&now_failing)),
        SignalVerdict::Fail
    );
    let lower_id_is_newer = [
        deployment(1, 20, "production", &["success"]),
        deployment(2, 10, "production", &["failure"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&lower_id_is_newer)),
        SignalVerdict::Pass
    );
    let same_second = [
        deployment(2, 10, "production", &["success"]),
        deployment(1, 10, "production", &["failure"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&same_second)),
        SignalVerdict::Pass
    );
    let mut out_of_order = deployment(1, 10, "production", &["success", "failure"]);
    if let Some(statuses) = out_of_order.statuses.as_mut() {
        statuses[0].created_at = 12;
        statuses[1].created_at = 11;
    }
    assert_eq!(
        judge_deployments(&environments, Some(&[out_of_order])),
        SignalVerdict::Pass
    );
}

#[test]
fn regression_deployment_needs_every_named_environment() {
    let environments = ["staging".to_string(), "production".to_string()];
    let staging = deployment(1, 10, "staging", &["success"]);
    let both = [
        staging.clone(),
        deployment(2, 10, "production", &["success"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&both)),
        SignalVerdict::Pass
    );
    assert_eq!(
        judge_deployments(&environments, Some(std::slice::from_ref(&staging))),
        SignalVerdict::Unknown
    );
    let one_failed = [
        staging.clone(),
        deployment(2, 10, "production", &["failure"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&one_failed)),
        SignalVerdict::Fail
    );
    let unlisted_failed = [
        both[0].clone(),
        both[1].clone(),
        deployment(3, 10, "preview", &["failure"]),
    ];
    assert_eq!(
        judge_deployments(&environments, Some(&unlisted_failed)),
        SignalVerdict::Pass
    );
}

#[test]
fn regression_deployment_that_was_not_read_is_unknown() {
    let environments = ["production".to_string()];
    let mut unread = deployment(2, 20, "production", &[]);
    assert_eq!(
        judge_deployments(&environments, Some(&[unread.clone()])),
        SignalVerdict::Unknown
    );
    unread.statuses = None;
    let older_passed = [deployment(1, 10, "production", &["success"]), unread];
    assert_eq!(
        judge_deployments(&environments, Some(&older_passed)),
        SignalVerdict::Unknown
    );
    assert_eq!(
        judge_deployments(&environments, None),
        SignalVerdict::Unknown
    );
    assert_eq!(
        judge_deployments(&environments, Some(&[])),
        SignalVerdict::Unknown
    );
    assert_eq!(judge_deployments(&[], Some(&[])), SignalVerdict::Unknown);
}

fn health(checks: &[(i64, Option<u16>)]) -> HealthProgress {
    checks
        .iter()
        .fold(HealthProgress::start(URL), |progress, (at, status)| {
            progress.record(SINCE, URL, *status, *at)
        })
}

fn health_verdict(checks: &[(i64, Option<u16>)]) -> SignalVerdict {
    health(checks).reading(UNTIL).verdict
}

const OK: Option<u16> = Some(200);
const BROKEN: Option<u16> = Some(503);

#[test]
fn regression_health_passes_only_at_the_first_check_after_the_deadline() {
    let before = [(1_100, OK), (1_200, Some(204)), (1_299, Some(299))];
    assert_eq!(health_verdict(&before), SignalVerdict::Unknown);
    let after = [before.as_slice(), &[(1_300, OK)]].concat();
    assert_eq!(health_verdict(&after), SignalVerdict::Pass);
    assert_eq!(
        HealthProgress::start(URL).reading(SINCE).verdict,
        SignalVerdict::Unknown
    );
}

#[test]
fn regression_health_fails_on_three_consecutive_5xx() {
    assert_eq!(
        health_verdict(&[(1_060, BROKEN), (1_120, BROKEN)]),
        SignalVerdict::Unknown
    );
    assert_eq!(
        health_verdict(&[(1_060, Some(500)), (1_120, BROKEN), (1_180, Some(599))]),
        SignalVerdict::Fail
    );
    for reset in [OK, None, Some(404)] {
        assert_eq!(
            health_verdict(&[
                (1_060, BROKEN),
                (1_120, BROKEN),
                (1_180, reset),
                (1_240, BROKEN),
                (1_299, BROKEN),
            ]),
            SignalVerdict::Unknown,
            "{reset:?}"
        );
    }
}

#[test]
fn regression_health_is_due_at_once_then_after_a_minute_or_a_clock_that_moved_back() {
    assert!(HealthProgress::start(URL).is_due(SINCE));
    let checked = health(&[(1_100, OK)]);
    for (at, due) in [
        (1_100, false),
        (1_100 + HEALTH_MIN_INTERVAL_SECONDS - 1, false),
        (1_100 + HEALTH_MIN_INTERVAL_SECONDS, true),
        (1_099, true),
    ] {
        assert_eq!(checked.is_due(at), due, "{at}");
    }
}

#[test]
fn regression_health_other_answers_are_unknown_and_block_a_pass() {
    for status in [
        None,
        Some(101),
        Some(199),
        Some(300),
        Some(302),
        Some(404),
        Some(499),
        Some(600),
    ] {
        let repeated = [(1_060, status), (1_120, status), (1_180, status)];
        assert_eq!(
            health_verdict(&repeated),
            SignalVerdict::Unknown,
            "{status:?}"
        );
        assert_eq!(
            health_verdict(&[(1_100, status), (1_200, OK), (1_300, OK)]),
            SignalVerdict::Unknown,
            "{status:?}"
        );
    }
    assert_eq!(
        health_verdict(&[(1_100, BROKEN), (1_200, OK), (1_300, OK)]),
        SignalVerdict::Unknown
    );
}

#[test]
fn regression_health_gap_counts_as_one_unknown() {
    assert_eq!(
        health_verdict(&[(1_180, OK), (1_360, OK)]),
        SignalVerdict::Pass
    );
    assert_eq!(
        health_verdict(&[(1_181, OK), (1_360, OK)]),
        SignalVerdict::Unknown
    );
    assert_eq!(
        health_verdict(&[(1_120, OK), (1_301, OK)]),
        SignalVerdict::Unknown
    );
    let across_gap = health(&[(1_060, BROKEN), (1_120, BROKEN), (1_301, BROKEN)]);
    assert_eq!(across_gap.consecutive_failures, 1);
    assert_eq!(across_gap.reading(UNTIL).verdict, SignalVerdict::Unknown);
    let clock_moved_back = [(1_100, OK), (1_050, OK), (1_200, OK), (1_300, OK)];
    assert_eq!(health_verdict(&clock_moved_back), SignalVerdict::Unknown);
}

#[test]
fn regression_health_address_change_restarts_the_streak_and_blocks_a_pass() {
    let moved = "https://example.test/moved";
    let failing = health(&[(1_060, BROKEN), (1_120, BROKEN)]).record(SINCE, moved, BROKEN, 1_180);
    assert_eq!(failing.consecutive_failures, 1);
    assert_eq!(failing.reading(UNTIL).verdict, SignalVerdict::Unknown);
    let passing = health(&[(1_100, OK), (1_200, OK)]).record(SINCE, moved, OK, 1_300);
    assert_eq!(passing.reading(UNTIL).verdict, SignalVerdict::Unknown);
}

fn read(verdict: SignalVerdict, at: i64) -> SignalReading {
    SignalReading {
        verdict,
        read_at: Some(at),
    }
}

fn ci_only(ci: SignalReading) -> SignalReadings {
    SignalReadings {
        ci,
        deployment: None,
        health: None,
    }
}

#[test]
fn regression_watch_separates_pass_fail_waiting_and_unknown() {
    for (verdict, at, expected) in [
        (SignalVerdict::Pass, UNTIL - 1, WatchResult::Passed),
        (SignalVerdict::Fail, UNTIL - 1, WatchResult::Failed),
        (SignalVerdict::Unknown, UNTIL - 1, WatchResult::Watching),
        (SignalVerdict::Pass, UNTIL, WatchResult::Passed),
        (SignalVerdict::Fail, UNTIL, WatchResult::Failed),
        (SignalVerdict::Unknown, UNTIL, WatchResult::Unknown),
    ] {
        assert_eq!(
            decide_watch(&ci_only(read(verdict, at)), UNTIL).result,
            expected,
            "{verdict:?} at {at}"
        );
    }
}

#[test]
fn regression_watch_waits_for_the_final_read_of_every_enabled_signal() {
    let never_read = SignalReading {
        verdict: SignalVerdict::Unknown,
        read_at: None,
    };
    assert_eq!(
        decide_watch(&ci_only(never_read), UNTIL).result,
        WatchResult::Watching
    );
    let mut readings = SignalReadings {
        ci: read(SignalVerdict::Pass, UNTIL),
        deployment: None,
        health: Some(health(&[(1_100, OK), (1_280, OK)]).reading(UNTIL)),
    };
    assert_eq!(decide_watch(&readings, UNTIL).result, WatchResult::Watching);
    readings.health = Some(health(&[(1_100, OK), (1_280, OK), (1_340, OK)]).reading(UNTIL));
    assert_eq!(decide_watch(&readings, UNTIL).result, WatchResult::Passed);
    readings.health = Some(health(&[(1_100, OK), (1_280, OK), (1_340, None)]).reading(UNTIL));
    assert_eq!(decide_watch(&readings, UNTIL).result, WatchResult::Unknown);
}

#[test]
fn regression_watch_needs_every_signal_and_names_failures_in_table_order() {
    let passed = read(SignalVerdict::Pass, SINCE);
    let failed = read(SignalVerdict::Fail, SINCE);
    let unknown = read(SignalVerdict::Unknown, SINCE);
    let decide = |ci, deployment, health| {
        decide_watch(
            &SignalReadings {
                ci,
                deployment: Some(deployment),
                health: Some(health),
            },
            UNTIL,
        )
    };
    assert_eq!(decide(passed, passed, passed).result, WatchResult::Passed);
    for one_unknown in [
        decide(unknown, passed, passed),
        decide(passed, unknown, passed),
        decide(passed, passed, unknown),
    ] {
        assert_eq!(one_unknown.result, WatchResult::Watching);
        assert_eq!(one_unknown.source(), None);
    }
    for (outcome, failed_signals) in [
        (decide(failed, unknown, passed), vec![SignalSource::Ci]),
        (
            decide(passed, failed, unknown),
            vec![SignalSource::Deployment],
        ),
        (decide(unknown, passed, failed), vec![SignalSource::Health]),
        (
            decide(failed, failed, failed),
            vec![
                SignalSource::Ci,
                SignalSource::Deployment,
                SignalSource::Health,
            ],
        ),
    ] {
        assert_eq!(outcome.result, WatchResult::Failed);
        assert_eq!(outcome.source(), failed_signals.first().copied());
        assert_eq!(outcome.failed_signals, failed_signals);
    }
}

fn changed(path: &str, additions: u64, deletions: u64) -> ChangedFile {
    ChangedFile {
        path: path.to_string(),
        previous_path: PreviousPath::NotRenamed,
        additions,
        deletions,
    }
}

fn renamed(from: &str, to: &str) -> ChangedFile {
    ChangedFile {
        previous_path: PreviousPath::Renamed(from.to_string()),
        ..changed(to, 0, 0)
    }
}

fn tree(files: &[(&str, &str)]) -> TreeListing {
    TreeListing {
        truncated: false,
        files: files
            .iter()
            .map(|(path, object_id)| {
                (
                    (*path).to_string(),
                    TreeFile {
                        mode: "100644".to_string(),
                        object_id: (*object_id).to_string(),
                    },
                )
            })
            .collect(),
    }
}

struct Merge {
    files: Vec<ChangedFile>,
    messages: Vec<String>,
    merge_files: Vec<ChangedFile>,
    tree: TreeListing,
    policy: GatePolicy,
}

impl Merge {
    fn new() -> Self {
        let files = vec![changed("src/app.rs", 3, 1)];
        Self {
            merge_files: files.clone(),
            files,
            messages: vec!["feat: add button".to_string()],
            tree: tree(&[("src/app.rs", "a"), ("db/migrations/001_init.up", "b")]),
            policy: build_protected_path_policy_with_vision(None, None, &FactoryLimits::default())
                .expect("default protected paths"),
        }
    }

    fn evidence(&self) -> MergeEvidence<'_> {
        MergeEvidence {
            pull_request: Some(PullRequestFacts {
                title: "Add button",
                body: "Closes #3",
                changed_files: self.files.len(),
                commits: self.messages.len(),
            }),
            pull_request_files: Some(&self.files),
            pull_request_commit_messages: Some(&self.messages),
            merge_commit: Some(MergeCommitFacts {
                message: "Add button (#4)",
                parents: 1,
            }),
            merge_commit_files: Some(&self.merge_files),
        }
    }

    fn facts(&self) -> RevertFacts<'_> {
        RevertFacts {
            same_repository: true,
            failed_signals: &[SignalSource::Ci],
            previous_ci: SignalVerdict::Pass,
            previous_deployment: SignalVerdict::Pass,
            merge_sha: MERGE_SHA,
            base_tip_sha: Some(MERGE_SHA),
            evidence: self.evidence(),
            merge_tree: Some(&self.tree),
            migration_paths: None,
            protected_policy: Some(&self.policy),
        }
    }
}

type Break = fn(&mut RevertFacts<'static>);

const BREAKS: [(HumanReason, Break); 7] = [
    (HumanReason::RepoChanged, |facts| {
        facts.same_repository = false;
    }),
    (HumanReason::PreviousNotGreen, |facts| {
        facts.previous_ci = SignalVerdict::Fail;
    }),
    (HumanReason::LaterMerge, |facts| {
        facts.base_tip_sha = Some(OTHER_SHA);
    }),
    (HumanReason::MigrationChanged, |facts| {
        facts.merge_tree = None;
    }),
    (HumanReason::ProtectedPath, |facts| {
        facts.protected_policy = None;
    }),
    (HumanReason::IsRevert, |facts| {
        if let Some(pull_request) = facts.evidence.pull_request.as_mut() {
            pull_request.title = "Revert \"Add button\"";
        }
    }),
    (HumanReason::MultiCommitRebase, |facts| {
        facts.evidence.merge_commit_files = None;
    }),
];

fn two_commit_squash() -> &'static Merge {
    let mut merge = Merge::new();
    merge.messages.push("fix: review".to_string());
    Box::leak(Box::new(merge))
}

#[test]
fn regression_revert_is_allowed_when_every_condition_holds() {
    assert_eq!(
        check_revert_conditions(&two_commit_squash().facts()),
        Ok(())
    );
}

#[test]
fn regression_revert_is_refused_with_its_reason_when_one_condition_is_false() {
    for (reason, break_condition) in BREAKS {
        let mut facts = two_commit_squash().facts();
        break_condition(&mut facts);
        assert_eq!(check_revert_conditions(&facts), Err(reason));
    }
}

#[test]
fn regression_revert_reports_the_first_false_condition_in_table_order() {
    for first in 0..BREAKS.len() {
        let mut facts = two_commit_squash().facts();
        for (_, break_condition) in &BREAKS[first..] {
            break_condition(&mut facts);
        }
        assert_eq!(check_revert_conditions(&facts), Err(BREAKS[first].0));
    }
}

#[test]
fn regression_previous_commit_must_pass_every_failed_signal() {
    let merge = Merge::new();
    let check = |failed_signals: &[SignalSource], previous_ci, previous_deployment| {
        check_revert_conditions(&RevertFacts {
            failed_signals,
            previous_ci,
            previous_deployment,
            ..merge.facts()
        })
    };
    let refused = Err(HumanReason::PreviousNotGreen);
    let (pass, fail, unknown) = (
        SignalVerdict::Pass,
        SignalVerdict::Fail,
        SignalVerdict::Unknown,
    );
    let both = [SignalSource::Ci, SignalSource::Deployment];
    assert_eq!(check(&both, pass, pass), Ok(()));
    assert_eq!(check(&both, pass, unknown), refused);
    assert_eq!(check(&both, fail, pass), refused);
    assert_eq!(check(&[SignalSource::Ci], pass, unknown), Ok(()));
    assert_eq!(check(&[SignalSource::Ci], unknown, pass), refused);
    assert_eq!(check(&[SignalSource::Deployment], unknown, pass), Ok(()));
    assert_eq!(check(&[SignalSource::Health], pass, pass), refused);
    assert_eq!(
        check(&[SignalSource::Ci, SignalSource::Health], pass, pass),
        refused
    );
    assert_eq!(check(&[], pass, pass), refused);
}

#[test]
fn regression_later_merge_needs_the_base_tip_to_be_the_merge_commit() {
    let merge = Merge::new();
    let check = |base_tip_sha| {
        check_revert_conditions(&RevertFacts {
            base_tip_sha,
            ..merge.facts()
        })
    };
    assert_eq!(check(Some(MERGE_SHA)), Ok(()));
    assert_eq!(check(Some(OTHER_SHA)), Err(HumanReason::LaterMerge));
    assert_eq!(check(Some("")), Err(HumanReason::LaterMerge));
    assert_eq!(check(None), Err(HumanReason::LaterMerge));
}

fn check_files(
    files: Vec<ChangedFile>,
    migration_paths: Option<&[String]>,
) -> Result<(), HumanReason> {
    let mut merge = Merge::new();
    merge.files = files;
    check_revert_conditions(&RevertFacts {
        migration_paths,
        ..merge.facts()
    })
}

#[test]
fn regression_migration_paths_are_recognized_by_name() {
    for path in [
        "db/migrations/002_add.up",
        "migration/a.txt",
        "app/Migrate/b.txt",
        "alembic/versions/c.py",
        "db/changelog/d.xml",
        "db/changelogs/e.xml",
        "flyway/f.conf",
        "liquibase/g.xml",
        "tables.SQL",
        "prisma/model.prisma",
        "db/Schema.rb",
    ] {
        assert_eq!(
            check_files(vec![changed(path, 1, 0)], None),
            Err(HumanReason::MigrationChanged),
            "{path}"
        );
        assert_eq!(
            check_files(vec![renamed(path, "src/moved.txt")], Some(&[])),
            Err(HumanReason::MigrationChanged),
            "{path}"
        );
    }
    for path in [
        "src/migrations.rs",
        "src/immigration/form.rs",
        "bin/migrate",
        "src/sql.rs",
        "db/schema.rb.md",
    ] {
        assert_eq!(
            check_files(vec![changed(path, 1, 0)], None),
            Ok(()),
            "{path}"
        );
    }
}

#[test]
fn regression_migration_paths_named_by_the_project_are_refused() {
    let declared = [" Storage/versions/** ".to_string()];
    for file in [
        changed("storage/versions/3.txt", 1, 0),
        renamed("storage/versions/3.txt", "src/3.txt"),
    ] {
        assert_eq!(
            check_files(vec![file.clone()], Some(&declared)),
            Err(HumanReason::MigrationChanged)
        );
        assert_eq!(check_files(vec![file], Some(&[])), Ok(()));
    }
    assert_eq!(
        check_files(vec![changed("src/app.rs", 1, 0)], Some(&declared)),
        Ok(())
    );
}

#[test]
fn regression_unknown_migration_layout_is_refused_until_the_owner_answers() {
    let without_migrations = tree(&[("src/app.rs", "a")]);
    let mut truncated = tree(&[("db/migrations/001.up", "b")]);
    truncated.truncated = true;
    for merge_tree in [None, Some(&without_migrations), Some(&truncated)] {
        let merge = Merge::new();
        let check = |migration_paths| {
            check_revert_conditions(&RevertFacts {
                merge_tree,
                migration_paths,
                ..merge.facts()
            })
        };
        assert_eq!(check(None), Err(HumanReason::MigrationChanged));
        assert_eq!(check(Some(&[])), Ok(()));
    }
}

#[test]
fn regression_changed_files_must_be_read_completely() {
    let mut merge = Merge::new();
    merge.files.push(changed("src/lib.rs", 1, 0));
    let whole = merge.files.clone();
    let repeated = [whole[0].clone(), whole[0].clone()];
    let check = |pull_request_files| {
        check_revert_conditions(&RevertFacts {
            evidence: MergeEvidence {
                pull_request_files,
                ..merge.evidence()
            },
            ..merge.facts()
        })
    };
    assert_eq!(check(Some(whole.as_slice())), Ok(()));
    for incomplete in [None, Some(&whole[..1]), Some(repeated.as_slice())] {
        assert_eq!(check(incomplete), Err(HumanReason::MigrationChanged));
    }
}

#[test]
fn regression_protected_paths_follow_the_pre_merge_gate() {
    let limits = FactoryLimits {
        protected_paths: vec!["infra/prod/**".to_string()],
        ..FactoryLimits::default()
    };
    let vision = "# Vision\n\n## Protected paths\n\n- `billing/**`\n";
    let mut merge = Merge::new();
    merge.policy =
        build_protected_path_policy_with_vision(Some("docs/VISION.md"), Some(vision), &limits)
            .expect("vision protected paths");
    assert_eq!(check_revert_conditions(&merge.facts()), Ok(()));
    for path in [
        ".github/workflows/ci.yml",
        "infra/prod/main.tf",
        "docs/VISION.md",
        "billing/invoice.rs",
    ] {
        for file in [changed(path, 1, 1), renamed(path, "src/moved.rs")] {
            merge.files = vec![file];
            assert_eq!(
                check_revert_conditions(&merge.facts()),
                Err(HumanReason::ProtectedPath),
                "{path}"
            );
        }
    }
}

fn check_text(
    title: &str,
    body: &str,
    commit_message: &str,
    merge_message: &str,
) -> Result<(), HumanReason> {
    let mut merge = Merge::new();
    merge.messages = vec![commit_message.to_string()];
    let mut facts = merge.facts();
    facts.evidence.pull_request =
        facts
            .evidence
            .pull_request
            .map(|pull_request| PullRequestFacts {
                title,
                body,
                ..pull_request
            });
    facts.evidence.merge_commit = Some(MergeCommitFacts {
        message: merge_message,
        parents: 1,
    });
    check_revert_conditions(&facts)
}

#[test]
fn regression_revert_pull_requests_are_recognized_by_any_mark() {
    let refused = Err(HumanReason::IsRevert);
    let names_commit = format!("Undo\n\nthis REVERTS commit {MERGE_SHA}.");
    for title in ["Revert \"x\"", "revert: x", "REVERT x"] {
        assert_eq!(check_text(title, "", "x", "x"), refused, "{title}");
    }
    for body in [
        "<!-- AFDESK-REVERT:item-1 -->",
        "Reverts #12",
        "text\nreverts acme/shop#12",
    ] {
        assert_eq!(check_text("x", body, "x", "x"), refused, "{body}");
    }
    assert_eq!(check_text("x", "", &names_commit, "x"), refused);
    assert_eq!(check_text("x", "", "x", &names_commit), refused);
    for body in [
        "",
        "Fixes #12",
        "This never reverts",
        "It reverts the cursor, see #12",
        "Reverts acme#12",
        "Reverts #next",
    ] {
        assert_eq!(
            check_text("Add revert button", body, "x", "x"),
            Ok(()),
            "{body}"
        );
    }
    assert_eq!(
        check_text("x", "", "This reverts commit messages", "x"),
        Ok(())
    );
}

#[test]
fn regression_revert_marks_that_were_not_read_are_refused() {
    let mut merge = Merge::new();
    merge.messages.push("fix: review".to_string());
    let partial = [merge.messages[0].clone()];
    for pull_request_commit_messages in [None, Some(partial.as_slice())] {
        assert_eq!(
            check_revert_conditions(&RevertFacts {
                evidence: MergeEvidence {
                    pull_request_commit_messages,
                    ..merge.evidence()
                },
                ..merge.facts()
            }),
            Err(HumanReason::IsRevert)
        );
    }
    assert_eq!(
        check_revert_conditions(&RevertFacts {
            evidence: MergeEvidence {
                merge_commit: None,
                ..merge.evidence()
            },
            ..merge.facts()
        }),
        Err(HumanReason::IsRevert)
    );
}

fn check_merge(
    pull_request: (&[&str], &[ChangedFile]),
    merge_commit: (&str, usize, Option<&[ChangedFile]>),
) -> (Result<(), HumanReason>, RevertCheck) {
    let (messages, files) = pull_request;
    let (message, parents, merge_commit_files) = merge_commit;
    let mut merge = Merge::new();
    merge.files = files.to_vec();
    merge.messages = messages.iter().map(|text| (*text).to_string()).collect();
    let evidence = MergeEvidence {
        merge_commit: Some(MergeCommitFacts { message, parents }),
        merge_commit_files,
        ..merge.evidence()
    };
    let conditions = check_revert_conditions(&RevertFacts {
        evidence,
        ..merge.facts()
    });
    let (merged, parent) = (tree(&MERGED), tree(&PARENT));
    let check = compare_revert(&RevertComparison {
        mergeable: Some("MERGEABLE"),
        evidence,
        merge: Some(&merged),
        first_parent: Some(&parent),
        base_tip: Some(&merged),
        head: Some(&parent),
    });
    (conditions, check)
}

const SINGLE: (Result<(), HumanReason>, RevertCheck) = (Ok(()), RevertCheck::Exact);
const UNPROVEN: (Result<(), HumanReason>, RevertCheck) =
    (Err(HumanReason::MultiCommitRebase), RevertCheck::Pending);
const TWO_COMMITS: [&str; 2] = ["feat: first", "feat: second\n\nbody"];
const SQUASHED: &str = "Add button (#4)\n\n* feat: first\n\n* feat: second";

#[test]
fn regression_single_commit_squash_and_merge_commit_are_proven() {
    let files = [changed("src/app.rs", 3, 1), changed("src/lib.rs", 5, 0)];
    let reordered = [files[1].clone(), files[0].clone()];
    for (messages, message, parents, merge_files) in [
        (&TWO_COMMITS[..1], TWO_COMMITS[0], 1, None),
        (&TWO_COMMITS[..], SQUASHED, 1, Some(&files[..])),
        (&TWO_COMMITS[..], SQUASHED, 1, Some(&reordered[..])),
        (&TWO_COMMITS[..], "Merge pull request #4", 2, None),
        (&TWO_COMMITS[..1], "Merge pull request #4", 2, None),
    ] {
        assert_eq!(
            check_merge((messages, &files), (message, parents, merge_files)),
            SINGLE,
            "{message}, parents {parents}"
        );
    }
}

#[test]
fn regression_rebase_that_keeps_the_same_file_list_is_refused_by_its_headline() {
    let edited_twice = [changed("src/app.rs", 1, 1)];
    let changed_and_changed_back = [changed("src/lib.rs", 5, 0)];
    for files in [&edited_twice, &changed_and_changed_back] {
        for message in [
            "feat: second\n\nbody",
            "  feat: second \r\n\r\nSigned-off-by: a",
        ] {
            assert_eq!(
                check_merge((&TWO_COMMITS, files), (message, 1, Some(files))),
                UNPROVEN,
                "{message}"
            );
        }
        assert_eq!(
            check_merge((&TWO_COMMITS, files), (SQUASHED, 1, Some(files))),
            SINGLE
        );
    }
}

#[test]
fn regression_pushed_branch_that_ends_in_a_merge_commit_is_not_a_merged_pull_request() {
    let files = [changed("src/app.rs", 3, 1)];
    let messages = ["feat: first", "Merge branch 'main' into feature"];
    assert_eq!(
        check_merge((&messages, &files), (messages[1], 2, Some(&files))),
        UNPROVEN
    );
    assert_eq!(
        check_merge((&messages[1..], &files), (messages[1], 2, Some(&files))),
        UNPROVEN
    );
}

#[test]
fn regression_merge_commit_must_carry_every_file_of_the_pull_request() {
    let edited = changed("src/b.rs", 5, 2);
    let renamed_and_edited = ChangedFile {
        previous_path: PreviousPath::Renamed("src/a.rs".to_string()),
        ..edited.clone()
    };
    let old_name_not_read = ChangedFile {
        previous_path: PreviousPath::Unread,
        ..edited.clone()
    };
    let other = changed("src/lib.rs", 1, 0);
    for (whole, last_commit) in [
        (vec![renamed_and_edited.clone()], vec![edited.clone()]),
        (
            vec![renamed("src/a.rs", "src/c.rs")],
            vec![renamed("src/b.rs", "src/c.rs")],
        ),
        (vec![renamed_and_edited], vec![old_name_not_read]),
        (vec![edited.clone(), other.clone()], vec![other.clone()]),
        (vec![other.clone()], vec![other.clone(), edited.clone()]),
        (vec![other.clone()], vec![other.clone(), other.clone()]),
        (vec![edited.clone()], vec![changed("src/b.rs", 4, 2)]),
        (vec![edited.clone()], vec![changed("src/b.rs", 5, 1)]),
        (vec![edited], vec![changed("src/z.rs", 5, 2)]),
    ] {
        assert_eq!(
            check_merge((&TWO_COMMITS, &whole), (SQUASHED, 1, Some(&whole))),
            SINGLE,
            "{whole:?}"
        );
        assert_eq!(
            check_merge((&TWO_COMMITS, &whole), (SQUASHED, 1, Some(&last_commit))),
            UNPROVEN,
            "{whole:?} against {last_commit:?}"
        );
    }
}

#[test]
fn regression_merge_without_enough_evidence_is_refused() {
    let files = [changed("src/app.rs", 3, 1)];
    for (message, parents, merge_files) in [
        (SQUASHED, 1, None),
        (SQUASHED, 0, Some(&files[..])),
        (SQUASHED, 3, Some(&files[..])),
        (" \n", 1, Some(&files[..])),
        ("", 2, Some(&files[..])),
    ] {
        assert_eq!(
            check_merge((&TWO_COMMITS, &files), (message, parents, merge_files)),
            UNPROVEN,
            "{message:?}, parents {parents}"
        );
    }
    let mut merge = Merge::new();
    merge.messages.push("fix: review".to_string());
    let (merged, parent) = (tree(&MERGED), tree(&PARENT));
    let compare_with = |evidence| {
        compare_revert(&RevertComparison {
            mergeable: Some("MERGEABLE"),
            evidence,
            merge: Some(&merged),
            first_parent: Some(&parent),
            base_tip: Some(&merged),
            head: Some(&parent),
        })
    };
    let whole = merge.evidence();
    assert_eq!(compare_with(whole), RevertCheck::Exact);
    for unread in [
        MergeEvidence {
            pull_request: None,
            ..whole
        },
        MergeEvidence {
            pull_request_files: None,
            ..whole
        },
        MergeEvidence {
            pull_request_commit_messages: None,
            ..whole
        },
        MergeEvidence {
            pull_request_commit_messages: Some(&merge.messages[..1]),
            ..whole
        },
        MergeEvidence {
            merge_commit: None,
            ..whole
        },
    ] {
        assert_eq!(compare_with(unread), RevertCheck::Pending);
    }
    let no_commits = MergeEvidence {
        pull_request: whole.pull_request.map(|pull_request| PullRequestFacts {
            commits: 0,
            ..pull_request
        }),
        pull_request_commit_messages: Some(&[]),
        merge_commit: Some(MergeCommitFacts {
            message: SQUASHED,
            parents: 2,
        }),
        ..whole
    };
    assert_eq!(compare_with(no_commits), RevertCheck::Pending);
}

#[test]
fn regression_renamed_file_without_its_old_name_is_refused() {
    let mut merge = Merge::new();
    for (previous_path, expected) in [
        (PreviousPath::NotRenamed, Ok(())),
        (PreviousPath::Renamed("src/old.rs".to_string()), Ok(())),
        (
            PreviousPath::Renamed(".github/workflows/ci.yml".to_string()),
            Err(HumanReason::ProtectedPath),
        ),
        (
            PreviousPath::Renamed("db/migrations/001.up".to_string()),
            Err(HumanReason::MigrationChanged),
        ),
        (PreviousPath::Unread, Err(HumanReason::MigrationChanged)),
    ] {
        merge.files = vec![ChangedFile {
            previous_path: previous_path.clone(),
            ..changed("src/new.rs", 0, 0)
        }];
        assert_eq!(
            check_revert_conditions(&merge.facts()),
            expected,
            "{previous_path:?}"
        );
    }
}

const PARENT: [(&str, &str); 4] = [
    ("app.rs", "app-1"),
    ("old.rs", "old-1"),
    ("main-only.rs", "main-2"),
    ("same.rs", "same-1"),
];
const MERGED: [(&str, &str); 4] = [
    ("app.rs", "app-2"),
    ("new.rs", "new-1"),
    ("main-only.rs", "main-2"),
    ("same.rs", "same-1"),
];

fn compare(base_tip: &TreeListing, head: &TreeListing) -> RevertCheck {
    compare_revert(&RevertComparison {
        mergeable: Some("MERGEABLE"),
        evidence: Merge::new().evidence(),
        merge: Some(&tree(&MERGED)),
        first_parent: Some(&tree(&PARENT)),
        base_tip: Some(base_tip),
        head: Some(head),
    })
}

#[test]
fn regression_compare_accepts_only_the_exact_inverse_against_the_first_parent() {
    let merged = tree(&MERGED);
    assert_eq!(compare(&merged, &tree(&PARENT)), RevertCheck::Exact);
    let second_parent_side = tree(&[
        ("app.rs", "app-1"),
        ("old.rs", "old-1"),
        ("main-only.rs", "main-1"),
        ("same.rs", "same-1"),
    ]);
    assert_eq!(
        compare(&merged, &second_parent_side),
        RevertCheck::Different
    );
    assert_eq!(compare(&merged, &merged), RevertCheck::Different);
}

#[test]
fn regression_compare_reports_a_revert_mixed_with_other_changes() {
    let merged = tree(&MERGED);
    let mut edited = tree(&PARENT);
    edited.files.extend(tree(&[("same.rs", "same-2")]).files);
    let mut added = tree(&PARENT);
    added.files.extend(tree(&[("extra.rs", "extra-1")]).files);
    let mut removed = tree(&PARENT);
    removed.files.remove("same.rs");
    let mut kept_new_file = tree(&PARENT);
    kept_new_file
        .files
        .extend(tree(&[("new.rs", "new-1")]).files);
    let mut other_mode = tree(&PARENT);
    if let Some(file) = other_mode.files.get_mut("app.rs") {
        file.mode = "100755".to_string();
    }
    for head in [edited, added, removed, kept_new_file, other_mode] {
        assert_eq!(compare(&merged, &head), RevertCheck::Different, "{head:?}");
    }
}

#[test]
fn regression_compare_follows_the_current_base_tip() {
    let mut moved_base = tree(&MERGED);
    moved_base
        .files
        .extend(tree(&[("later.rs", "later-1")]).files);
    assert_eq!(compare(&moved_base, &tree(&PARENT)), RevertCheck::Different);
    let mut rebuilt = tree(&PARENT);
    rebuilt.files.extend(tree(&[("later.rs", "later-1")]).files);
    assert_eq!(compare(&moved_base, &rebuilt), RevertCheck::Exact);
    let mut overlapping_base = tree(&MERGED);
    overlapping_base
        .files
        .extend(tree(&[("app.rs", "app-3")]).files);
    let mut mismatch_before = tree(&PARENT);
    mismatch_before
        .files
        .extend(tree(&[("a-extra.rs", "extra-1")]).files);
    let mut mismatch_after = tree(&PARENT);
    mismatch_after
        .files
        .extend(tree(&[("z-extra.rs", "extra-1")]).files);
    for head in [tree(&PARENT), mismatch_before, mismatch_after] {
        assert_eq!(
            compare(&overlapping_base, &head),
            RevertCheck::Pending,
            "{head:?}"
        );
    }
}

#[test]
fn regression_compare_checks_conflict_then_unread_then_content() {
    let (merge, parent) = (tree(&MERGED), tree(&PARENT));
    let mut truncated = tree(&PARENT);
    truncated.truncated = true;
    let single = Merge::new();
    let readable = RevertComparison {
        mergeable: Some("MERGEABLE"),
        evidence: single.evidence(),
        merge: Some(&merge),
        first_parent: Some(&parent),
        base_tip: Some(&merge),
        head: Some(&parent),
    };
    assert_eq!(compare_revert(&readable), RevertCheck::Exact);
    for unread in [None, Some(&truncated)] {
        for input in [
            RevertComparison {
                merge: unread,
                ..readable
            },
            RevertComparison {
                first_parent: unread,
                ..readable
            },
            RevertComparison {
                base_tip: unread,
                ..readable
            },
            RevertComparison {
                head: unread,
                ..readable
            },
        ] {
            assert_eq!(compare_revert(&input), RevertCheck::Pending);
            assert_eq!(
                compare_revert(&RevertComparison {
                    mergeable: Some("CONFLICTING"),
                    ..input
                }),
                RevertCheck::Conflict
            );
        }
    }
    assert_eq!(
        compare_revert(&RevertComparison {
            mergeable: Some("CONFLICTING"),
            ..readable
        }),
        RevertCheck::Conflict
    );
    let without_evidence = MergeEvidence {
        merge_commit: None,
        ..single.evidence()
    };
    for (mergeable, expected) in [
        ("CONFLICTING", RevertCheck::Conflict),
        ("MERGEABLE", RevertCheck::Pending),
    ] {
        assert_eq!(
            compare_revert(&RevertComparison {
                mergeable: Some(mergeable),
                evidence: without_evidence,
                ..readable
            }),
            expected
        );
    }
    for mergeable in [None, Some("UNKNOWN"), Some("A_FUTURE_VALUE")] {
        assert_eq!(
            compare_revert(&RevertComparison {
                mergeable,
                ..readable
            }),
            RevertCheck::Pending
        );
    }
}

const OLD_WATCHING_RECORD: &str = r#"{
    "id": "item-1",
    "issue": {
        "repo": "acme/shop",
        "number": 7,
        "title": "Fix cart",
        "author": "alice",
        "labels": ["bug"],
        "created_at": 100
    },
    "work_type": "bug",
    "trust": "trusted",
    "last_request_id": "req-1",
    "protected_touched": false,
    "retry_count": 0,
    "title": "Fix cart",
    "data": {
        "stage": "watching",
        "merge_sha": "1111111111111111111111111111111111111111",
        "since": 1000
    }
}"#;

fn old_record() -> ItemState {
    serde_json::from_str(OLD_WATCHING_RECORD).expect("record without postMerge")
}

fn failed_record() -> PostMergeRecord {
    PostMergeRecord {
        outcome: WatchOutcome {
            result: WatchResult::Failed,
            failed_signals: vec![SignalSource::Deployment, SignalSource::Health],
            no_deployment_record: false,
        },
        since: SINCE,
        until: UNTIL,
        health: Some(health(&[(1_060, BROKEN), (1_120, BROKEN)])),
        human_reason: Some(HumanReason::PreviousNotGreen),
        creation: Some(RevertCreation {
            called: true,
            lookups: 2,
        }),
        revert: Some(RevertPrRecord {
            number: 12,
            url: "https://github.com/acme/shop/pull/12".to_string(),
            check: RevertCheck::Exact,
            base_sha: Some(MERGE_SHA.to_string()),
            head_sha: Some(OTHER_SHA.to_string()),
        }),
        pr: None,
        resume_seq: Some(4),
    }
}

#[test]
fn regression_records_without_post_merge_are_read_and_written_unchanged() {
    let mut old: serde_json::Value = serde_json::from_str(OLD_WATCHING_RECORD).expect("json");
    let stages = [
        old["data"].clone(),
        serde_json::json!({ "stage": "merged", "merge_sha": MERGE_SHA }),
        serde_json::json!({ "stage": "reverted", "revert_pr": 12 }),
    ];
    for data in stages {
        old["data"] = data;
        let state: ItemState = serde_json::from_value(old.clone()).expect("old record");
        assert_eq!(state.post_merge, None);
        let mut written = serde_json::to_value(&state).expect("written");
        written["title"] = old["title"].clone();
        assert_eq!(written, old);
    }
}

#[test]
fn regression_post_merge_record_survives_save_and_restart() {
    let minimal: PostMergeRecord = serde_json::from_value(serde_json::json!({
        "result": "watching",
        "since": SINCE,
        "until": UNTIL
    }))
    .expect("record without optional fields");
    for record in [failed_record(), minimal] {
        let mut state = old_record();
        state.post_merge = Some(record.clone());
        let saved = serde_json::to_string(&state).expect("saved");
        let restored: ItemState = serde_json::from_str(&saved).expect("restored");
        assert_eq!(restored, state);
        assert_eq!(restored.post_merge, Some(record));
    }
    let resumed = failed_record()
        .health
        .expect("health progress")
        .record(SINCE, URL, BROKEN, 1_180);
    assert_eq!(resumed.reading(UNTIL).verdict, SignalVerdict::Fail);
}

#[test]
fn regression_post_merge_record_uses_the_contract_names() {
    let mut state = old_record();
    state.post_merge = Some(failed_record());
    let saved = serde_json::to_value(&state).expect("saved");
    let record = &saved["postMerge"];
    assert_eq!(record["result"], "failed");
    assert_eq!(record["humanReason"], "previous_not_green");
    assert_eq!(
        record["creation"],
        serde_json::json!({ "called": true, "lookups": 2 })
    );
    assert_eq!(record["revert"]["number"], 12);
    assert_eq!(record["revert"]["check"], "exact");
    for (reason, name) in [
        (HumanReason::RepoChanged, "repo_changed"),
        (HumanReason::PreviousNotGreen, "previous_not_green"),
        (HumanReason::LaterMerge, "later_merge"),
        (HumanReason::MigrationChanged, "migration_changed"),
        (HumanReason::ProtectedPath, "protected_path"),
        (HumanReason::IsRevert, "is_revert"),
        (HumanReason::MultiCommitRebase, "multi_commit_rebase"),
        (HumanReason::GhUnavailable, "gh_unavailable"),
        (HumanReason::GhPermission, "gh_permission"),
        (HumanReason::Conflict, "conflict"),
        (HumanReason::CreateFailed, "create_failed"),
        (HumanReason::RevertClosed, "revert_closed"),
    ] {
        assert_eq!(serde_json::to_value(reason).expect("reason"), name);
    }
}

#[test]
fn regression_post_merge_record_is_kept_when_the_item_closes() {
    let mut watching = old_record();
    watching.post_merge = Some(failed_record());
    let merged = next(&watching, ItemEvent::WatchingCompleted).expect("merged");
    let reverted =
        next(&watching, ItemEvent::RevertedObserved { revert_pr: 12 }).expect("reverted");
    assert_eq!(merged.stage(), ItemStage::Merged);
    assert_eq!(reverted.stage(), ItemStage::Reverted);
    for closed in [merged, reverted] {
        assert_eq!(closed.post_merge, Some(failed_record()));
    }
}

fn outcome(result: WatchResult, failed_signals: &[SignalSource]) -> WatchOutcome {
    WatchOutcome {
        result,
        failed_signals: failed_signals.to_vec(),
        no_deployment_record: false,
    }
}

fn started() -> ItemState {
    let pr = PrRef {
        number: 7,
        url: "https://github.com/acme/shop/pull/7".to_string(),
        head_sha: OTHER_SHA.to_string(),
    };
    next(
        &old_record(),
        ItemEvent::WatchStarted {
            until: UNTIL,
            pr: Some(pr),
        },
    )
    .expect("watch started")
}

fn decided(result: WatchResult, failed_signals: &[SignalSource]) -> ItemState {
    next(
        &started(),
        ItemEvent::WatchDecided {
            outcome: outcome(result, failed_signals),
            resume_seq: 4,
        },
    )
    .expect("watch decided")
}

#[test]
fn regression_watch_starts_once_from_the_merge_time() {
    let watching = started();
    let record = watching.post_merge.as_ref().expect("record");
    assert_eq!(watching.stage(), ItemStage::Watching);
    assert_eq!(record.outcome, outcome(WatchResult::Watching, &[]));
    assert_eq!((record.since, record.until), (SINCE, UNTIL));
    assert_eq!(record.pr.as_ref().map(|pr| pr.number), Some(7));
    let again = ItemEvent::WatchStarted {
        until: UNTIL + 1,
        pr: None,
    };
    assert!(next(&watching, again.clone()).is_err());
    let merged = next(&old_record(), ItemEvent::WatchingCompleted).expect("merged");
    assert!(next(&merged, again).is_err());
}

#[test]
fn regression_watch_decision_closes_or_keeps_the_item() {
    for result in [WatchResult::Passed, WatchResult::Unknown] {
        let closed = decided(result, &[]);
        let record = closed.post_merge.as_ref().expect("record");
        assert_eq!(closed.stage(), ItemStage::Merged);
        assert_eq!((record.outcome.result, record.resume_seq), (result, None));
        assert!(!closed.has_failed_after_merge());
    }
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    let record = failed.post_merge.as_ref().expect("record");
    assert_eq!(failed.stage(), ItemStage::Watching);
    assert_eq!(record.resume_seq, Some(4));
    assert!(failed.has_failed_after_merge());
    assert!(!record.resumed_after_failure(4));
    assert!(record.resumed_after_failure(5));
}

#[test]
fn regression_watch_keeps_health_checks_only_while_it_watches() {
    let checked = |status, at| ItemEvent::HealthChecked {
        url: URL.to_string(),
        status,
        at,
    };
    let once = next(&started(), checked(BROKEN, 1_060)).expect("first check");
    let twice = next(&once, checked(BROKEN, 1_120)).expect("second check");
    let record = twice.post_merge.as_ref().expect("record");
    assert_eq!(
        record.health,
        Some(health(&[(1_060, BROKEN), (1_120, BROKEN)]))
    );
    assert_eq!(record.outcome, outcome(WatchResult::Watching, &[]));
    for state in [
        old_record(),
        decided(WatchResult::Passed, &[]),
        decided(WatchResult::Failed, &[SignalSource::Ci]),
    ] {
        assert!(next(&state, checked(OK, 1_060)).is_err());
    }
}

#[test]
fn regression_watch_result_is_decided_once() {
    let late_failure = ItemEvent::WatchDecided {
        outcome: outcome(WatchResult::Failed, &[SignalSource::Ci]),
        resume_seq: 9,
    };
    for state in [
        old_record(),
        decided(WatchResult::Passed, &[]),
        decided(WatchResult::Unknown, &[]),
        decided(WatchResult::Failed, &[SignalSource::Ci]),
    ] {
        assert!(next(&state, late_failure.clone()).is_err());
    }
    let undecided = ItemEvent::WatchDecided {
        outcome: outcome(WatchResult::Watching, &[]),
        resume_seq: 0,
    };
    assert!(next(&started(), undecided).is_err());
    assert!(next(&started(), ItemEvent::WatchingCompleted).is_err());
}

#[test]
fn regression_watch_needs_a_person_only_after_a_failure_and_keeps_the_first_reason() {
    let repo_changed = ItemEvent::WatchNeedsHuman {
        reason: HumanReason::RepoChanged,
    };
    assert!(next(&started(), repo_changed.clone()).is_err());
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    let flagged = next(&failed, repo_changed).expect("flagged");
    assert_eq!(
        flagged.post_merge.as_ref().and_then(|r| r.human_reason),
        Some(HumanReason::RepoChanged)
    );
    let second = ItemEvent::WatchNeedsHuman {
        reason: HumanReason::LaterMerge,
    };
    assert!(next(&flagged, second).is_err());
    let closed = next(&flagged, ItemEvent::WatchingCompleted).expect("closed");
    assert_eq!(closed.stage(), ItemStage::Merged);
    assert!(closed.has_failed_after_merge());
}

const REVERT_URL: &str = "https://github.com/acme/shop/pull/12";

fn accepted(state: &ItemState, events: &[ItemEvent]) -> ItemState {
    events.iter().fold(state.clone(), |state, event| {
        next(&state, event.clone()).unwrap_or_else(|err| panic!("{event:?}: {err:?}"))
    })
}

fn refused(state: &ItemState, events: &[ItemEvent]) {
    for event in events {
        assert!(next(state, event.clone()).is_err(), "{event:?}");
    }
}

fn watch_record(state: &ItemState) -> &PostMergeRecord {
    state.post_merge.as_ref().expect("watch record")
}

fn revert_linked() -> ItemEvent {
    ItemEvent::RevertLinked {
        number: 12,
        url: REVERT_URL.to_string(),
    }
}

fn not_created(reason: HumanReason) -> ItemEvent {
    ItemEvent::RevertNotCreated { reason }
}

fn compared(check: RevertCheck, shas: Option<(&str, &str)>) -> ItemEvent {
    ItemEvent::RevertCompared {
        check,
        base_sha: shas.map(|(base, _)| base.to_string()),
        head_sha: shas.map(|(_, head)| head.to_string()),
    }
}

fn needs_human(reason: HumanReason) -> ItemEvent {
    ItemEvent::WatchNeedsHuman { reason }
}

#[test]
fn regression_revert_is_called_once_after_its_intent_and_linked_once() {
    let every_step = [
        ItemEvent::RevertIntended,
        ItemEvent::RevertCalled,
        not_created(HumanReason::Conflict),
        ItemEvent::RevertLookupMissed,
        revert_linked(),
        compared(RevertCheck::Pending, None),
    ];
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    let closed = accepted(&failed, &[ItemEvent::WatchingCompleted]);
    for state in [old_record(), started(), closed] {
        refused(&state, &every_step);
    }
    refused(&failed, &every_step[1..]);

    let intended = accepted(&failed, &[ItemEvent::RevertIntended]);
    assert!(!watch_record(&intended).has_unlinked_call());
    refused(
        &intended,
        &[
            ItemEvent::RevertIntended,
            not_created(HumanReason::Conflict),
            ItemEvent::RevertLookupMissed,
            compared(RevertCheck::Pending, None),
        ],
    );

    let called = accepted(&intended, &[ItemEvent::RevertCalled]);
    assert!(watch_record(&called).has_unlinked_call());
    refused(
        &called,
        &[ItemEvent::RevertIntended, ItemEvent::RevertCalled],
    );

    for before in [intended, called] {
        let linked = accepted(&before, &[revert_linked()]);
        let revert = watch_record(&linked).revert.as_ref().expect("revert");
        assert_eq!((revert.number, revert.url.as_str()), (12, REVERT_URL));
        assert_eq!(revert.check, RevertCheck::Pending);
        assert!(!watch_record(&linked).has_unlinked_call());
        refused(&linked, &every_step[..5]);
    }
}

#[test]
fn regression_revert_that_was_refused_is_not_called_or_searched_again() {
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    let refusal = accepted(
        &failed,
        &[
            ItemEvent::RevertIntended,
            ItemEvent::RevertCalled,
            not_created(HumanReason::GhPermission),
        ],
    );
    let record = watch_record(&refusal);
    assert_eq!(record.human_reason, Some(HumanReason::GhPermission));
    assert!(!record.has_unlinked_call());
    let stopped = accepted(&failed, &[needs_human(HumanReason::LaterMerge)]);
    let stopped_late = accepted(
        &failed,
        &[
            ItemEvent::RevertIntended,
            needs_human(HumanReason::LaterMerge),
        ],
    );
    for state in [refusal, stopped, stopped_late] {
        refused(
            &state,
            &[
                ItemEvent::RevertIntended,
                ItemEvent::RevertCalled,
                not_created(HumanReason::Conflict),
                ItemEvent::RevertLookupMissed,
                revert_linked(),
            ],
        );
    }
}

#[test]
fn regression_revert_missing_three_times_needs_a_person_but_can_still_be_found() {
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    let mut state = accepted(
        &failed,
        &[ItemEvent::RevertIntended, ItemEvent::RevertCalled],
    );
    for lookups in 1..=REVERT_LOOKUP_LIMIT {
        state = accepted(&state, &[ItemEvent::RevertLookupMissed]);
        let creation = watch_record(&state).creation.expect("creation");
        assert_eq!((creation.called, creation.lookups), (true, lookups));
        assert_eq!(
            watch_record(&state).human_reason,
            (lookups == 3).then_some(HumanReason::CreateFailed)
        );
    }
    refused(&state, &[ItemEvent::RevertLookupMissed]);
    let found = accepted(&state, &[revert_linked()]);
    assert_eq!(watch_record(&found).human_reason, None);
    assert_eq!(
        watch_record(&found).revert.as_ref().map(|pr| pr.number),
        Some(12)
    );
}

#[test]
fn regression_revert_is_ready_only_while_the_newest_contents_are_the_exact_inverse() {
    let paused = (
        InboxKind::LoopPaused {
            reason: PauseReason::Regression,
        },
        InboxPriority::High,
    );
    let ready = (InboxKind::ReadyToMerge, InboxPriority::Normal);
    let shas = Some((MERGE_SHA, OTHER_SHA));
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    let linked = accepted(&failed, &[ItemEvent::RevertIntended, revert_linked()]);
    assert_eq!(desired_inbox(&linked), Some(paused.clone()));
    for check in [
        RevertCheck::Exact,
        RevertCheck::Different,
        RevertCheck::Conflict,
    ] {
        refused(&linked, &[compared(check, None)]);
    }

    let exact = accepted(&linked, &[compared(RevertCheck::Exact, shas)]);
    assert!(watch_record(&exact).is_revert_ready());
    assert_eq!(desired_inbox(&exact), Some(ready.clone()));
    for changed in [
        compared(RevertCheck::Pending, None),
        compared(RevertCheck::Pending, shas),
        compared(RevertCheck::Different, shas),
        compared(RevertCheck::Conflict, shas),
        needs_human(HumanReason::RevertClosed),
    ] {
        let taken_back = accepted(&exact, &[changed]);
        assert_eq!(desired_inbox(&taken_back), Some(paused.clone()));
        let again = accepted(&taken_back, &[compared(RevertCheck::Exact, shas)]);
        assert_eq!(watch_record(&again), watch_record(&exact));
    }

    let closed = accepted(&exact, &[needs_human(HumanReason::RevertClosed)]);
    let revert = watch_record(&closed).revert.as_ref().expect("revert");
    assert_eq!(revert.check, RevertCheck::Pending);
    assert_eq!((&revert.base_sha, &revert.head_sha), (&None, &None));

    let merged = accepted(&exact, &[ItemEvent::RevertedObserved { revert_pr: 12 }]);
    assert_eq!(merged.stage(), ItemStage::Reverted);
    assert_eq!(desired_inbox(&merged), None);
}

#[test]
fn regression_revert_events_survive_save_and_read_older_forms() {
    for event in [
        ItemEvent::RevertIntended,
        ItemEvent::RevertCalled,
        not_created(HumanReason::Conflict),
        ItemEvent::RevertLookupMissed,
        revert_linked(),
        compared(RevertCheck::Exact, Some((MERGE_SHA, OTHER_SHA))),
    ] {
        let saved = serde_json::to_string(&event).expect("saved");
        let restored: ItemEvent = serde_json::from_str(&saved).expect("restored");
        assert_eq!(restored, event);
    }
    let mut before_reverts = serde_json::to_value(failed_record()).expect("saved");
    let fields = before_reverts.as_object_mut().expect("record");
    fields.remove("creation");
    fields.remove("revert");
    let restored: PostMergeRecord =
        serde_json::from_value(before_reverts.clone()).expect("older record");
    assert_eq!((restored.creation, &restored.revert), (None, &None));
    assert_eq!(
        serde_json::to_value(&restored).expect("written"),
        before_reverts
    );
}

fn regression_loop() -> LoopState {
    LoopState {
        mode: AutonomyMode::DarkFactory,
        enabled: true,
        global_kill_switch: false,
        project_kill_switch: false,
        boot_hold: false,
        estop: false,
        paused_reason: Some(PauseReason::Regression),
        current_day: LocalDay::new("2026-12-23"),
        spend_today_usd: 0.0,
        consecutive_failures: 0,
        active_builds: 0,
        open_prs: 0,
    }
}

#[test]
fn regression_watch_pause_outlives_failures_and_the_day_but_not_a_resume() {
    let limits = FactoryLimits {
        consecutive_failure_limit: 1,
        daily_budget_usd: Some(20.0),
        ..FactoryLimits::default()
    };
    let paused = regression_loop()
        .record_failure_outcome(true, &limits)
        .roll_new_day(LocalDay::new("2026-12-24"));
    assert_eq!(paused.consecutive_failures, 1);
    assert_eq!(paused.paused_reason, Some(PauseReason::Regression));
    assert_eq!(paused.apply_resume().paused_reason, None);
}

#[test]
fn regression_watch_failure_asks_for_one_notice_and_closing_resolves_it() {
    let limits = FactoryLimits {
        daily_budget_usd: Some(20.0),
        ..FactoryLimits::default()
    };
    let kind = InboxKind::LoopPaused {
        reason: PauseReason::Regression,
    };
    let planned = |state: &ItemState, open_inbox: Option<InboxKind>| {
        let seen = Observations {
            open_inbox,
            ..Observations::default()
        };
        plan(state, &regression_loop(), &limits, &seen)
    };
    let failed = decided(WatchResult::Failed, &[SignalSource::Ci]);
    assert_eq!(
        planned(&failed, None),
        vec![Effect::RaiseInbox {
            item_id: failed.id.clone(),
            kind: kind.clone(),
            priority: InboxPriority::High,
        }]
    );
    assert_eq!(planned(&failed, Some(kind.clone())), Vec::new());
    assert_eq!(planned(&started(), None), Vec::new());
    let closed = next(&failed, ItemEvent::WatchingCompleted).expect("closed");
    assert_eq!(
        planned(&closed, Some(kind)),
        vec![Effect::ResolveInbox {
            item_id: failed.id.clone(),
        }]
    );
}

#[test]
fn regression_watch_setting_defaults_to_off_and_unreadable_values_stay_off() {
    let read = |raw: serde_json::Value| -> FactoryLimits {
        serde_json::from_value(raw).expect("limits stay readable")
    };
    assert_eq!(
        read(serde_json::json!({})).post_merge_watch,
        PostMergeWatch::default()
    );
    assert!(!PostMergeWatch::default().enabled);
    let full = serde_json::json!({
        "enabled": true,
        "environments": ["production"],
        "healthUrl": URL,
        "migrationPaths": []
    });
    let watch = read(serde_json::json!({ "postMergeWatch": full })).post_merge_watch;
    assert_eq!(serde_json::to_value(&watch).expect("written"), full);
    assert_eq!(watch.migration_paths, Some(Vec::new()));
    for unreadable in [
        serde_json::json!(null),
        serde_json::json!("on"),
        serde_json::json!({ "enabled": "yes" }),
        serde_json::json!({ "enabled": true, "later": 1 }),
    ] {
        let limits = read(serde_json::json!({
            "dailyBudgetUsd": 20.0,
            "postMergeWatch": unreadable
        }));
        assert_eq!(limits.post_merge_watch, PostMergeWatch::default());
        assert_eq!(limits.daily_budget_usd, Some(20.0));
    }
}
