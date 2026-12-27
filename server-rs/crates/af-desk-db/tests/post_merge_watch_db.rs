#![forbid(unsafe_code)]

use af_desk_db::factory::{FactoryInboxNoticeInput, FactoryItemStateRow};
use af_desk_db::post_merge_watch::LimitsWriter;
use af_desk_db::{DbError, DeskDb};
use af_factory_core::{
    HumanReason, InboxKind, IssueRef, ItemEvent, ItemStage, ItemState, PauseReason, PrRef,
    SignalSource, StageData, TrustKind, WatchOutcome, WatchResult, WorkType, admit_issue,
};
use af_protocol::capabilities::{CapabilityId, CapabilityUnavailableReason};
use af_protocol::factory::SpotCheckVerdict;
use serde_json::{Value, json};

const AT: &str = "2026-12-23T00:00:00Z";
const ITEM: &str = "item-1";
const MERGE_SHA: &str = "1111111111111111111111111111111111111111";

const PHONE: LimitsWriter = LimitsWriter {
    is_owner: false,
    watch_unavailable: None,
};
const CLOSED: LimitsWriter = LimitsWriter {
    is_owner: true,
    watch_unavailable: Some(CapabilityUnavailableReason::Disabled),
};

struct Fixture {
    root: std::path::PathBuf,
    db: DeskDb,
    project: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-desk-db-watch-{label}-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&root.join("agentflow.db"), Some(&migrations)).expect("open");
        let (project, _) = db
            .create_project(&json!({ "name": "Shop", "path": root.join("shop") }))
            .expect("project");
        Self {
            root,
            db,
            project: project.id,
        }
    }

    fn save(&self, limits: Value, writer: LimitsWriter) -> Result<Value, DbError> {
        self.db
            .update_project_as(&self.project, &json!({ "factoryLimits": limits }), writer)
            .map(|project| project.factory_limits.unwrap_or(Value::Null))
    }

    fn save_with_mode(&self, limits: Value, writer: LimitsWriter) -> Result<Value, DbError> {
        self.db
            .set_project_factory_mode_and_sampling_at(
                &self.project,
                "software_factory",
                Some(&limits),
                None,
                0,
                writer,
            )
            .map(|saved| {
                assert_eq!(
                    saved["factoryLimits"],
                    saved["loop"].get("limits").cloned().unwrap_or(Value::Null)
                );
                saved["factoryLimits"].clone()
            })
    }

    fn watching_item(&self) -> FactoryItemStateRow {
        let state = ItemState {
            id: ITEM.to_string(),
            issue: issue(),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: None,
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            post_merge: None,
            provider: None,
            data: StageData::Ready {
                run: "run-7".to_string(),
                done_sha: MERGE_SHA.to_string(),
                head_sha: MERGE_SHA.to_string(),
                pr: pull_request(),
            },
        };
        let seen = ItemEvent::IssueSeen {
            trusted: true,
            work_type: WorkType::Bug,
            request_id: None,
        };
        let row = self
            .db
            .insert_factory_item_from_issue(&self.project, &state, &seen, AT)
            .expect("insert");
        let merged = ItemEvent::MergedObserved {
            sha: MERGE_SHA.to_string(),
            watch_main_ci: true,
            at: 1_000,
        };
        let started = ItemEvent::WatchStarted {
            until: 8_200,
            pr: state.attached_pr().cloned(),
        };
        self.db
            .apply_item_events(&self.project, ITEM, row.rev, &merged, &started, AT)
            .expect("watching")
    }

    fn fail(&self, rev: i64) -> Result<Option<u64>, DbError> {
        let kind = InboxKind::LoopPaused {
            reason: PauseReason::Regression,
        };
        self.db
            .record_post_merge_failure(rev, &failed(), &self.notice(&kind, "멈춤"), AT)
            .map(|saved| saved.map(|saved| saved.resume_seq))
    }

    fn notice<'a>(&'a self, kind: &'a InboxKind, body: &'a str) -> FactoryInboxNoticeInput<'a> {
        FactoryInboxNoticeInput {
            project_id: &self.project,
            item_id: ITEM,
            core_kind: kind,
            wire_kind: "message",
            priority: "high",
            title: "병합 뒤 CI 실패: #7 Fix cart",
            body: Some(body),
            pr: None,
        }
    }

    fn loop_state(&self) -> Value {
        self.db
            .get_factory_project_state(&self.project)
            .expect("state")["loop"]
            .clone()
    }

    fn item(&self) -> FactoryItemStateRow {
        self.db
            .get_factory_item_state(&self.project, ITEM)
            .expect("read")
            .expect("item")
    }

    fn count(&self, sql: &str) -> i64 {
        self.db
            .with_conn(|conn| Ok(conn.query_row(sql, [], |row| row.get(0))?))
            .expect("count")
    }
}

fn issue() -> IssueRef {
    IssueRef {
        repo: "acme/shop".to_string(),
        number: 7,
        title: "Fix cart".to_string(),
        author: "maintainer".to_string(),
        labels: Vec::new(),
        created_at: 0,
    }
}

fn pull_request() -> PrRef {
    PrRef {
        number: 7,
        url: "https://github.com/acme/shop/pull/7".to_string(),
        head_sha: MERGE_SHA.to_string(),
    }
}

fn failed() -> WatchOutcome {
    WatchOutcome {
        result: WatchResult::Failed,
        failed_signals: vec![SignalSource::Ci],
        no_deployment_record: false,
    }
}

fn code(result: Result<Value, DbError>) -> &'static str {
    match result.expect_err("refused") {
        DbError::InvalidInput { code, .. } | DbError::Forbidden { code, .. } => code,
        DbError::CapabilityUnavailable { capability, .. } => capability.id(),
        other => panic!("unexpected {other}"),
    }
}

#[test]
fn regression_watch_setting_follows_the_owner_rules_on_both_writers() {
    let on = json!({ "dailyBudgetUsd": 20.0, "postMergeWatch": { "enabled": true } });
    type Save = fn(&Fixture, Value, LimitsWriter) -> Result<Value, DbError>;
    let writers: [(&str, Save); 2] = [
        ("patch", Fixture::save),
        ("autonomy", Fixture::save_with_mode),
    ];
    for (label, save) in writers {
        let fx = Fixture::new(label);
        assert_eq!(code(save(&fx, on.clone(), PHONE)), "owner_required");
        assert_eq!(
            code(save(&fx, on.clone(), CLOSED)),
            CapabilityId::FactoryRegressionWatch.id()
        );
        let project = fx.db.get_project(&fx.project).expect("project");
        assert_eq!(project.factory_limits, None, "{label}");

        assert_eq!(save(&fx, on.clone(), LimitsWriter::OWNER).expect("on"), on);
        for writer in [PHONE, CLOSED, LimitsWriter::OWNER] {
            let kept = save(&fx, json!({ "dailyBudgetUsd": 30.0 }), writer).expect("kept");
            assert_eq!(kept["dailyBudgetUsd"], 30.0);
            assert_eq!(kept["postMergeWatch"], on["postMergeWatch"], "{label}");
            let cleared = save(&fx, Value::Null, writer).expect("cleared");
            assert_eq!(cleared, json!({ "postMergeWatch": { "enabled": true } }));
            let same = json!({ "postMergeWatch": { "enabled": true, "environments": [] } });
            assert_eq!(save(&fx, same.clone(), writer).expect("same"), same);
            save(&fx, on.clone(), LimitsWriter::OWNER).expect("reset");
        }

        let off = json!({ "postMergeWatch": { "enabled": false } });
        assert_eq!(code(save(&fx, off.clone(), PHONE)), "owner_required");
        assert_eq!(save(&fx, off.clone(), CLOSED).expect("off"), off);
    }
}

#[test]
fn regression_watch_setting_refuses_unknown_fields_and_wrong_types() {
    let fx = Fixture::new("format");
    for watch in [
        json!(null),
        json!([]),
        json!([true]),
        json!("on"),
        json!({ "enabled": "yes" }),
        json!({ "enabled": true, "later": 1 }),
        json!({ "environments": "production" }),
        json!({ "migrationPaths": [1] }),
    ] {
        let limits = json!({ "postMergeWatch": watch });
        for writer in [LimitsWriter::OWNER, PHONE, CLOSED] {
            assert_eq!(code(fx.save(limits.clone(), writer)), "invalid_request");
            assert_eq!(
                code(fx.save_with_mode(limits.clone(), writer)),
                "invalid_request"
            );
        }
    }
    let project = fx.db.get_project(&fx.project).expect("project");
    assert_eq!(project.factory_limits, None);
}

#[test]
fn regression_watch_failure_pause_and_notice_are_saved_together_or_not_at_all() {
    let fx = Fixture::new("atomic");
    let on = json!({ "postMergeWatch": { "enabled": true } });
    fx.save(on, LimitsWriter::OWNER).expect("on");
    fx.db.resume_project_factory(&fx.project).expect("resume");
    let watching = fx.watching_item();
    let loop_before = fx.loop_state();

    fx.db
        .with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER refuse_notice BEFORE INSERT ON inbox_items \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )?;
            Ok(())
        })
        .expect("trigger");
    fx.fail(watching.rev).expect_err("notice refused");
    assert_eq!(fx.item().rev, watching.rev);
    assert_eq!(fx.item().state, watching.state);
    assert_eq!(fx.loop_state(), loop_before);

    fx.db
        .with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER refuse_notice;")?;
            Ok(())
        })
        .expect("drop trigger");
    assert_eq!(fx.fail(watching.rev).expect("saved"), Some(1));
    assert!(fx.item().state.has_failed_after_merge());
    assert_eq!(fx.item().state.stage(), ItemStage::Watching);
    assert_eq!(fx.loop_state()["state"], "paused");
    assert_eq!(fx.loop_state()["loop"]["pausedReason"], "regression");
    assert_eq!(fx.count("SELECT COUNT(*) FROM inbox_items"), 1);

    let stale = fx.fail(watching.rev).expect_err("second save");
    assert!(matches!(stale, DbError::Conflict { .. }));
    assert_eq!(fx.count("SELECT SUM(attempts) FROM inbox_items"), 1);
}

#[test]
fn regression_watch_failure_is_dropped_when_the_owner_just_turned_the_watch_off() {
    let fx = Fixture::new("off");
    let watching = fx.watching_item();
    let loop_before = fx.loop_state();
    assert_eq!(fx.fail(watching.rev).expect("skipped"), None);
    assert_eq!(fx.item().rev, watching.rev);
    assert_eq!(fx.loop_state(), loop_before);
    assert_eq!(fx.count("SELECT COUNT(*) FROM inbox_items"), 0);
}

#[test]
fn regression_watch_human_reason_updates_the_same_notice() {
    let fx = Fixture::new("reason");
    let on = json!({ "postMergeWatch": { "enabled": true } });
    fx.save(on, LimitsWriter::OWNER).expect("on");
    let watching = fx.watching_item();
    fx.fail(watching.rev).expect("failure");
    let kind = InboxKind::LoopPaused {
        reason: PauseReason::Regression,
    };
    let flagged = fx
        .db
        .record_post_merge_event(
            fx.item().rev,
            &ItemEvent::WatchNeedsHuman {
                reason: HumanReason::RepoChanged,
            },
            &fx.notice(&kind, "저장소가 바뀌었어요"),
            AT,
        )
        .expect("reason");
    let api = flagged.to_api_json().expect("api");
    assert_eq!(
        api["item"]["postMerge"],
        json!({
            "result": "failed",
            "source": "ci",
            "since": "1970-01-01T00:16:40Z",
            "until": "1970-01-01T02:16:40Z",
            "humanReason": "repo_changed",
            "deploymentRecord": null,
            "revert": null
        })
    );
    let body = "SELECT COUNT(*) FROM inbox_items WHERE body = '저장소가 바뀌었어요'";
    assert_eq!(fx.count(body), 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM inbox_items"), 1);
}

#[test]
fn regression_revert_call_is_saved_only_while_nothing_stops_it() {
    let fx = Fixture::new("revert-call");
    let on = json!({ "postMergeWatch": { "enabled": true } });
    fx.save(on.clone(), LimitsWriter::OWNER).expect("on");
    fx.db.resume_project_factory(&fx.project).expect("resume");
    let watching = fx.watching_item();
    let resume_seq = fx.fail(watching.rev).expect("failure").expect("saved");
    let intended = fx
        .db
        .apply_item_event(
            &fx.project,
            ITEM,
            fx.item().rev,
            &ItemEvent::RevertIntended,
            AT,
        )
        .expect("intended");
    let call = |rev: i64, seq: u64| fx.db.record_revert_call(&fx.project, ITEM, rev, seq, AT);
    let called = || {
        let record = fx.item().state.post_merge.expect("record");
        record.creation.expect("creation").called
    };
    let not_saved = |label: &str| {
        let saved = call(intended.rev, resume_seq).expect(label);
        assert!(saved.is_none(), "{label}");
        assert_eq!(fx.item().rev, intended.rev, "{label}");
        assert!(!called(), "{label}");
    };

    let off = json!({ "postMergeWatch": { "enabled": false } });
    fx.save(off, LimitsWriter::OWNER).expect("off");
    not_saved("turned off");
    fx.save(on, LimitsWriter::OWNER).expect("on again");
    fx.db.set_estop(true).expect("estop");
    not_saved("estop");
    fx.db.set_estop(false).expect("estop off");
    fx.db
        .set_project_kill_switch(&fx.project, true)
        .expect("kill switch");
    not_saved("kill switch");
    fx.db
        .set_project_kill_switch(&fx.project, false)
        .expect("kill switch off");
    let older = call(intended.rev, resume_seq - 1).expect("resumed since");
    assert!(older.is_none());

    let stale = call(watching.rev, resume_seq).expect_err("stale revision");
    assert!(matches!(stale, DbError::Conflict { .. }));
    let saved = call(intended.rev, resume_seq).expect("called");
    assert_eq!(saved.expect("row").rev, fx.item().rev);
    assert!(called());
    call(fx.item().rev, resume_seq).expect_err("called twice");
}

#[test]
fn regression_watch_record_reads_the_same_in_every_answer_and_keeps_the_stage_times() {
    let fx = Fixture::new("answers");
    fx.db
        .set_project_factory_mode_and_sampling_at(
            &fx.project,
            "software_factory",
            Some(&json!({ "postMergeWatch": { "enabled": true } })),
            Some(Some(10)),
            0,
            LimitsWriter::OWNER,
        )
        .expect("on");
    let ignored = admit_issue(ITEM, issue(), false, WorkType::Bug, None).expect("ignored");
    let seen = ItemEvent::IssueSeen {
        trusted: false,
        work_type: WorkType::Bug,
        request_id: None,
    };
    let mut row = fx
        .db
        .insert_factory_item_from_issue(&fx.project, &ignored, &seen, "2026-12-23T00:00:00Z")
        .expect("insert");
    let history = [
        ItemEvent::Admitted {
            by: "maintainer".to_string(),
            work_type: WorkType::Bug,
            request_id: "req-7".to_string(),
        },
        ItemEvent::StartAccepted {
            run: "run-7".to_string(),
        },
        ItemEvent::RunDone {
            sha: MERGE_SHA.to_string(),
        },
        ItemEvent::Published { pr: pull_request() },
        ItemEvent::IssueClosedObserved,
        ItemEvent::MergedObserved {
            sha: MERGE_SHA.to_string(),
            watch_main_ci: true,
            at: 1_000,
        },
        ItemEvent::WatchStarted {
            until: 8_200,
            pr: Some(pull_request()),
        },
    ];
    for (minute, event) in history.iter().enumerate() {
        let at = format!("2026-12-23T00:{:02}:00Z", minute + 1);
        row = fx
            .db
            .apply_item_event(&fx.project, ITEM, row.rev, event, &at)
            .expect("history");
    }

    let expected = json!({
        "result": "watching",
        "source": null,
        "since": "1970-01-01T00:16:40Z",
        "until": "1970-01-01T02:16:40Z",
        "humanReason": null,
        "deploymentRecord": null,
        "revert": null
    });
    let single = fx.db.get_factory_item(&fx.project, ITEM).expect("item");
    assert_eq!(single["item"]["postMerge"], expected);
    let stages: Vec<(&str, i64)> = single["stageDurations"]
        .as_array()
        .expect("durations")
        .iter()
        .filter(|entry| entry["stage"] != "watching")
        .map(|entry| {
            (
                entry["stage"].as_str().expect("stage"),
                entry["durationMs"].as_i64().expect("duration"),
            )
        })
        .collect();
    assert_eq!(
        stages,
        [
            ("ignored", 60_000),
            ("queued", 60_000),
            ("building", 60_000),
            ("verifying", 120_000),
            ("held", 60_000),
        ]
    );

    let project = || {
        fx.db
            .get_factory_project_state(&fx.project)
            .expect("project")
    };
    let listed = project();
    assert_eq!(listed["items"][0]["item"]["postMerge"], expected);
    let pending = &listed["spotCheckSummary"]["pending"][0];
    assert_eq!(pending["item"]["postMerge"], expected);
    let checked = fx
        .db
        .record_factory_spot_check(
            &fx.project,
            ITEM,
            SpotCheckVerdict::Problem,
            Some("느려졌어요"),
        )
        .expect("spot check");
    assert_eq!(checked["postMerge"], expected);
    let recent = project()["spotCheckSummary"]["recent"][0].clone();
    assert_eq!(recent["item"]["postMerge"], expected);
    let staged = fx
        .db
        .update_factory_item_stage(&fx.project, ITEM, "watching", &json!({}))
        .expect("stage");
    assert_eq!(staged["item"]["postMerge"], expected);
    assert_eq!(fx.item().state.post_merge, row.state.post_merge);
}
