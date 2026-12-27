use std::path::PathBuf;

use serde_json::json;

use af_desk_db::{DbError, DeskDb};
use af_factory_core::{ItemEvent, StageData, next as next_factory_item_state};
use rusqlite::params;
use serde_json::Value;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn set_project_kill_switch_atomically_updates_project_and_loop() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (proj, _) = db
        .create_project(&json!({ "name": "Kill Switch", "path": "/tmp/ks" }))
        .expect("create project");

    let stopped = db
        .set_project_kill_switch(&proj.id, true)
        .expect("activate kill switch");
    assert_eq!(stopped["killSwitch"], true);
    assert_eq!(stopped["state"], "stopped");
    assert!(db.get_project(&proj.id).expect("reload").kill_switch);
    let state = db.get_factory_project_state(&proj.id).expect("state");
    assert_eq!(state["loop"]["state"], "stopped");

    let resumed = db
        .set_project_kill_switch(&proj.id, false)
        .expect("clear kill switch");
    assert_eq!(resumed["killSwitch"], false);
    assert_eq!(resumed["state"], "idle");
    assert!(!db.get_project(&proj.id).expect("reload").kill_switch);
    let state = db.get_factory_project_state(&proj.id).expect("state");
    assert_eq!(state["loop"]["state"], "idle");
}

#[test]
fn migration_moves_legacy_session_permission_from_autonomy_mode_without_fail_open_escalation() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("af-db-autonomy-mig-{nanos}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let db_path = dir.join("agentflow.db");

    let proj_id = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open initial db");
        db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "full" } }))
            .expect("set global default full");
        let (proj, _) = db
            .create_project(
                &json!({ "name": "Legacy Restricted", "path": dir.display().to_string() }),
            )
            .expect("create project");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET autonomy = NULL, autonomy_mode = 'read_only' WHERE id = ?1",
                params![proj.id],
            )
            .map_err(DbError::from)
        })
        .expect("seed legacy read_only in autonomy_mode");
        proj.id
    };

    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen migrated db");
    let migrated = reopened
        .get_project(&proj_id)
        .expect("load migrated project");
    assert_eq!(migrated.autonomy.as_deref(), Some("read_only"));
    assert_eq!(migrated.autonomy_mode, "assisted");

    let resolved = af_desk_db::settings::resolve_session_body_with_enabled_provider(
        &reopened,
        &dir,
        "worker",
        Some(&proj_id),
        None,
        &json!({ "provider": "codex" }),
    )
    .expect("resolve session after migration");
    assert_eq!(resolved["autonomy"], json!("read_only"));
    drop(reopened);

    let reopened_again =
        DeskDb::open(&db_path, Some(&migrations_dir())).expect("idempotent second reopen");
    let again = reopened_again
        .get_project(&proj_id)
        .expect("reload after second reopen");
    assert_eq!(again.autonomy.as_deref(), Some("read_only"));
    assert_eq!(again.autonomy_mode, "assisted");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_project_factory_clears_kill_switch_and_resumes_only_resume_required_items() {
    use af_factory_core::{IssueRef, WorkType, admit_issue};

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (proj, _) = db
        .create_project(&json!({ "name": "Resume Proj", "path": "/tmp/resume-proj" }))
        .expect("create project");
    db.set_project_kill_switch(&proj.id, true)
        .expect("activate kill switch");
    db.merge_factory_loop_state(
        &proj.id,
        "stopped",
        &json!({ "pausedReason": " failures ", "consecutiveFailures": 3 }),
    )
    .expect("seed failure pause");

    let queued_aborted = admit_issue(
        "item-ks",
        IssueRef {
            repo: "acme/demo".to_string(),
            number: 1,
            title: "Kill aborted".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: 1_764_892_800,
        },
        true,
        WorkType::Bug,
        Some("req-1".to_string()),
    )
    .expect("admit 1");
    let building = next_factory_item_state(&queued_aborted, ItemEvent::StartInitiated)
        .expect("start initiated");
    let ks_requeued = next_factory_item_state(
        &building,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-2".to_string(),
        },
    )
    .expect("kill switch aborted");
    db.insert_factory_item_from_issue(
        &proj.id,
        &ks_requeued,
        &ItemEvent::KillSwitchAborted {
            next_request_id: "req-2".to_string(),
        },
        "2025-12-05T00:00:00Z",
    )
    .expect("insert ks item");

    let plain_queued = admit_issue(
        "item-plain",
        IssueRef {
            repo: "acme/demo".to_string(),
            number: 2,
            title: "Plain queued".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: 1_764_892_801,
        },
        true,
        WorkType::Chore,
        Some("req-plain".to_string()),
    )
    .expect("admit 2");
    db.insert_factory_item_from_issue(
        &proj.id,
        &plain_queued,
        &ItemEvent::IssueSeen {
            trusted: true,
            work_type: WorkType::Chore,
            request_id: Some("req-plain".to_string()),
        },
        "2025-12-05T00:00:01Z",
    )
    .expect("insert plain item");

    let res = db.resume_project_factory(&proj.id).expect("resume factory");
    assert_eq!(res["killSwitch"], false);
    assert_eq!(res["project"]["killSwitch"], false);
    assert!(
        !db.get_project(&proj.id)
            .expect("reload project")
            .kill_switch
    );
    assert_eq!(res["state"], "idle");
    assert_eq!(res["resumedItems"], 1);
    assert_eq!(res["loop"]["pausedReason"], Value::Null);
    assert_eq!(res["loop"]["consecutiveFailures"], 0);
    assert_eq!(
        db.get_factory_loop_row(&proj.id)
            .expect("loop row after idle resume")
            .expect("loop row present")
            .state,
        "idle"
    );

    let ks_row = db
        .get_factory_item_state(&proj.id, "item-ks")
        .expect("load ks")
        .expect("ks row");
    assert_eq!(
        ks_row.state.data,
        StageData::Queued {
            request_id: "req-2".to_string(),
            resume_required: false,
        }
    );
    assert_eq!(ks_row.rev, 2);

    let plain_row = db
        .get_factory_item_state(&proj.id, "item-plain")
        .expect("load plain")
        .expect("plain row");
    assert_eq!(plain_row.rev, 1);

    let events = db
        .list_factory_item_events(&proj.id, "item-ks")
        .expect("ks events");
    assert_eq!(events.last().expect("last event").1["type"], "resume");

    db.merge_factory_loop_state(
        &proj.id,
        "paused",
        &json!({ "pausedReason": "daily_budget" }),
    )
    .expect("seed daily_budget pause");
    let after_budget = db
        .resume_project_factory(&proj.id)
        .expect("resume preserves daily_budget");
    assert_eq!(after_budget["resumedItems"], 0);
    assert_eq!(after_budget["state"], "paused");
    assert_eq!(after_budget["loop"]["pausedReason"], "daily_budget");
    assert_eq!(
        db.get_factory_loop_row(&proj.id)
            .expect("loop row after budget resume")
            .expect("loop row present")
            .state,
        "paused"
    );

    let cur_seq = after_budget["loop"]["resumeSeq"]
        .as_u64()
        .expect("resumeSeq");
    assert!(cur_seq >= 2);
    let merged_stale = db
        .merge_factory_loop_state_checking_resume(
            &proj.id,
            cur_seq - 1,
            "paused",
            &json!({ "pausedReason": "failures", "consecutiveFailures": 3 }),
            "paused",
            &json!({ "pausedReason": "daily_budget", "consecutiveFailures": 0 }),
        )
        .expect("checking resume picks resumed fallback");
    assert_eq!(merged_stale["loop"]["pausedReason"], "daily_budget");
    assert_eq!(merged_stale["loop"]["consecutiveFailures"], 0);
    assert_eq!(merged_stale["loop"]["resumeSeq"], cur_seq);

    let merged_fresh = db
        .merge_factory_loop_state_checking_resume(
            &proj.id,
            cur_seq,
            "idle",
            &json!({ "pausedReason": Value::Null, "consecutiveFailures": 0 }),
            "paused",
            &json!({ "pausedReason": "daily_budget", "consecutiveFailures": 0 }),
        )
        .expect("matching seq writes normal patch");
    assert_eq!(merged_fresh["state"], "idle");
    assert_eq!(merged_fresh["loop"]["pausedReason"], Value::Null);
}

#[test]
fn spot_check_complete_filing_does_not_contaminate_resampled_item() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (proj, _) = db
        .create_project(&json!({ "name": "Resample", "path": "/tmp/spot-resample" }))
        .expect("create project");
    let old_at = "2026-12-08T00:00:00Z";
    let new_at = "2026-12-09T00:00:00Z";
    db.upsert_factory_item(
        &proj.id,
        Some("item-rs"),
        "merged",
        "issue:rs-1",
        &json!({
            "id": "item-rs",
            "spotCheck": { "state": "pending", "reason": "sampled", "sampledAt": old_at }
        }),
    )
    .unwrap();
    let res = db
        .record_factory_spot_check_and_reserve_issue(&proj.id, "item-rs", Some("first bug"))
        .expect("reserve old sample");

    db.upsert_factory_item(
        &proj.id,
        Some("item-rs"),
        "merged",
        "issue:rs-1",
        &json!({
            "id": "item-rs",
            "spotCheck": {
                "state": "pending",
                "reason": "sampled",
                "sampledAt": new_at,
                "issue": null
            }
        }),
    )
    .unwrap();

    let err = db
        .complete_factory_spot_check_issue_filing(
            &proj.id,
            "item-rs",
            &res.sample_key,
            &res.attempt_token,
            &json!({ "number": 402, "url": "https://github.com/acme/demo/issues/402" }),
        )
        .unwrap_err();
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "spot_check_not_problem",
            ..
        }
    ));

    let current = db.get_factory_item(&proj.id, "item-rs").unwrap();
    assert_eq!(current["item"]["spotCheck"]["state"], "pending");
    assert_eq!(current["item"]["spotCheck"]["sampledAt"], new_at);
    assert!(current["item"]["spotCheck"]["issue"].is_null());

    let (pub_status, pub_num): (String, Option<i64>) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status, issue_number FROM factory_spot_check_publications \
                     WHERE project_id = ?1 AND item_id = ?2 AND sampled_at = ?3",
                params![proj.id, "item-rs", old_at],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(DbError::from)
        })
        .unwrap();
    assert_eq!(pub_status, "filed");
    assert_eq!(pub_num, Some(402));
}

#[test]
fn factory_item_api_exposes_fix_attempts_max_fix_attempts_work_type_and_step() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (proj, _) = db
        .create_project(&json!({ "name": "Factory Revise", "path": "/tmp/factory-revise" }))
        .expect("create project");
    db.set_project_factory_mode(&proj.id, "assisted", Some(&json!({ "maxFixAttempts": 1 })))
        .unwrap();

    let issue = af_factory_core::IssueRef {
        repo: "acme/demo".into(),
        number: 3254,
        title: "Auto revise".into(),
        author: "owner".into(),
        labels: vec!["bug".into()],
        created_at: 100,
    };
    let queued = af_factory_core::admit_issue(
        "item-3254",
        issue,
        true,
        af_factory_core::WorkType::Bug,
        Some("req-3254-0".into()),
    )
    .unwrap();
    db.insert_factory_item_from_issue(
        &proj.id,
        &queued,
        &ItemEvent::IssueSeen {
            trusted: true,
            work_type: af_factory_core::WorkType::Bug,
            request_id: Some("req-3254-0".into()),
        },
        "2026-12-27T00:00:00Z",
    )
    .unwrap();

    let mut row = db
        .get_factory_item_state(&proj.id, "item-3254")
        .unwrap()
        .unwrap();
    row = db
        .apply_item_event(
            &proj.id,
            &row.id,
            row.rev,
            &ItemEvent::StartInitiated,
            "2026-12-27T00:01:00Z",
        )
        .unwrap();
    row = db
        .apply_item_event(
            &proj.id,
            &row.id,
            row.rev,
            &ItemEvent::StartAccepted {
                run: "run-3254-1".into(),
            },
            "2026-12-27T00:02:00Z",
        )
        .unwrap();
    row = db
        .apply_item_event(
            &proj.id,
            &row.id,
            row.rev,
            &ItemEvent::RunDone {
                sha: "a".repeat(40),
            },
            "2026-12-27T00:03:00Z",
        )
        .unwrap();
    row = db
        .apply_item_event(
            &proj.id,
            &row.id,
            row.rev,
            &ItemEvent::Published {
                pr: af_factory_core::PrRef {
                    number: 3254,
                    url: "https://github.com/acme/demo/pull/3254".into(),
                    head_sha: "a".repeat(40),
                },
            },
            "2026-12-27T00:04:00Z",
        )
        .unwrap();
    row = db
        .apply_item_event(
            &proj.id,
            &row.id,
            row.rev,
            &ItemEvent::GatesEvaluated {
                report: af_factory_core::GateReport {
                    passed: true,
                    head_sha: "a".repeat(40),
                    reviewable_lines: 3,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: af_factory_core::DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: 200,
            },
            "2026-12-27T00:05:00Z",
        )
        .unwrap();
    row = db
        .apply_item_event(
            &proj.id,
            &row.id,
            row.rev,
            &ItemEvent::ReviseRequested {
                new_request_id: "req-3254-1".into(),
                max_fix_attempts: 1,
                reason: Some("changes_requested".into()),
                feedback: None,
            },
            "2026-12-27T00:06:00Z",
        )
        .unwrap();
    assert_eq!(row.state.fix_attempts, 1);
    assert_eq!(row.state.retry_count, 0);

    let detail = db.get_factory_item(&proj.id, "item-3254").unwrap();
    assert_eq!(detail["item"]["fixAttempts"], 1);
    assert_eq!(detail["item"]["attempts"], 1);
    assert_eq!(detail["item"]["maxFixAttempts"], 1);
    assert_eq!(detail["item"]["work_type"], "bug");
    assert_eq!(detail["item"]["workType"], "bug");
    assert_eq!(detail["item"]["step"], "queued");

    let state = db.get_factory_project_state(&proj.id).unwrap();
    let listed = &state["items"][0]["item"];
    assert_eq!(listed["fixAttempts"], 1);
    assert_eq!(listed["attempts"], 1);
    assert_eq!(listed["maxFixAttempts"], 1);
    assert_eq!(listed["workType"], "bug");
    assert_eq!(listed["step"], "queued");

    db.set_project_factory_mode(&proj.id, "assisted", Some(&json!({ "maxFixAttempts": 9 })))
        .unwrap();
    let clamped = db.get_factory_item(&proj.id, "item-3254").unwrap();
    assert_eq!(clamped["item"]["maxFixAttempts"], 2);

    let legacy = db
        .upsert_factory_item(
            &proj.id,
            Some("legacy-item-3254"),
            "reviewing",
            "legacy:3254",
            &json!({ "work_type": "chore" }),
        )
        .unwrap();
    assert_eq!(legacy["id"], "legacy-item-3254");
    let updated_legacy = db
        .update_factory_item_stage(
            &proj.id,
            "legacy-item-3254",
            "reviewing",
            &json!({ "attempts": 1 }),
        )
        .unwrap();
    assert_eq!(updated_legacy["item"]["fixAttempts"], 0);
    assert_eq!(updated_legacy["item"]["attempts"], 1);
    assert_eq!(updated_legacy["item"]["maxFixAttempts"], 2);
    assert_eq!(updated_legacy["item"]["workType"], "chore");
    assert_eq!(updated_legacy["item"]["step"], "ci");
}
