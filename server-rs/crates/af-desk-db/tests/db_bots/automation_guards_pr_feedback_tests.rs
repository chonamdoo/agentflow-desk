#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use af_desk_db::automation_guards_pr_feedback::*;
    use af_desk_db::migrate::DeskDb;
    use af_desk_db::test_support::migrations_dir;
    use af_desk_db_core::DbError;
    use chrono::{TimeZone, Utc};
    use rusqlite::params;
    use serde_json::Value;

    fn temp_db_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-desk-db-g5-2363-{label}-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn seed_automation(db: &DeskDb, id: &str, enabled: bool, work_key: Option<&str>) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO automations (id, name, enabled, source, trigger, action, target, guards, work_key, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'user', '{}', '{}', '{}', '{}', ?4, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                params![id, format!("Auto {id}"), i64::from(enabled), work_key],
            )?;
            Ok(())
        })
        .expect("seed automation");
    }

    fn seed_session(db: &DeskDb, session_id: &str, project_id: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES (?1, 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                [project_id],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES (?1, ?2, 'agent', '{\"kind\":\"human\"}', 'PR test', 'wk:pr', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', '/tmp/alpha', '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                params![session_id, project_id],
            )?;
            Ok(())
        })
        .expect("seed session");
    }

    fn base_admission_req<'a>(
        automation_id: &'a str,
        now_ms: i64,
    ) -> AutomationAdmissionRequest<'a> {
        AutomationAdmissionRequest {
            automation_id,
            project_id: Some("p1"),
            triggered_by: "cron",
            slot_key: None,
            work_key_override: None,
            session_id: None,
            now_ms,
            max_concurrent: 1,
            max_per_day: None,
            quiet_hours_active: false,
            overlap_policy_skip: true,
            force: false,
            allow_when_disabled: false,
            mode: AutomationAdmissionMode::ReserveSlot,
            promote_run_id: None,
            record_skip_run: false,
        }
    }

    #[test]
    fn max_concurrent_admission_is_atomic_across_32_threads() {
        let dir = temp_db_dir("race-32");
        let db_path = dir.join("agentflow.db");
        let mig = migrations_dir();
        let seed_db = DeskDb::open(&db_path, Some(&mig)).expect("open seed db");
        seed_automation(&seed_db, "auto-race", true, Some("wk:race"));
        seed_db.close().expect("close seed db");
        drop(seed_db);

        let threads = 32_usize;
        let barrier = Arc::new(Barrier::new(threads));
        let now_ms = Utc
            .with_ymd_and_hms(2026, 12, 22, 12, 0, 0)
            .single()
            .expect("valid utc")
            .timestamp_millis();

        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            let path = db_path.clone();
            let mig_path = mig.clone();
            let gate = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let conn_db = DeskDb::open(&path, Some(&mig_path)).expect("open thread db");
                gate.wait();
                let mut req = base_admission_req("auto-race", now_ms);
                req.max_concurrent = 2;
                req.overlap_policy_skip = false;
                conn_db
                    .try_admit_automation_run(&req)
                    .expect("try_admit_automation_run")
            }));
        }

        let mut admitted = 0_usize;
        let mut denied_max_concurrent = 0_usize;
        for handle in handles {
            match handle.join().expect("thread join") {
                AutomationAdmissionOutcome::Admitted { .. } => admitted += 1,
                AutomationAdmissionOutcome::Denied(audit) => {
                    assert_eq!(audit.reason, AutomationGuardDenyReason::MaxConcurrent);
                    assert_eq!(audit.limit, Some(2));
                    denied_max_concurrent += 1;
                }
            }
        }

        assert_eq!(admitted, 2);
        assert_eq!(denied_max_concurrent, 30);

        let check_db = DeskDb::open(&db_path, Some(&mig)).expect("open check db");
        let reserved_count: i64 = check_db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM automation_runs WHERE automation_id = 'auto-race' AND status = 'queued' AND admission_state = 'reserved'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count reserved");
        assert_eq!(reserved_count, 2);
        check_db.close().expect("close check db");
        drop(check_db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_per_day_utc_boundary_force_and_wait_promotion() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        seed_automation(&db, "a1", true, Some("wk:shared"));
        seed_automation(&db, "a2", true, Some("wk:shared"));

        let day1_morning = Utc
            .with_ymd_and_hms(2026, 12, 22, 8, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();
        let day1_late = Utc
            .with_ymd_and_hms(2026, 12, 22, 23, 59, 59)
            .single()
            .expect("utc")
            .timestamp_millis();
        let day2_midnight = Utc
            .with_ymd_and_hms(2026, 12, 23, 0, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();

        let mut req1 = base_admission_req("a1", day1_morning);
        req1.max_concurrent = 2;
        req1.max_per_day = Some(2);
        req1.slot_key = Some("cron:a1:p1:2026-12-22T08:00");
        let run1_id = match db.try_admit_automation_run(&req1).expect("admit 1") {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };

        let dup = db.try_admit_automation_run(&req1).expect("dup slot");
        assert!(matches!(
            dup,
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::DuplicateSlot,
                ..
            })
        ));

        let mut quiet_req = base_admission_req("a1", day1_morning + 1_000);
        quiet_req.quiet_hours_active = true;
        quiet_req.force = true;
        quiet_req.record_skip_run = true;
        let quiet = db.try_admit_automation_run(&quiet_req).expect("quiet");
        assert!(matches!(
            quiet,
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::QuietHours,
                skipped_run_id: Some(_),
                ..
            })
        ));

        let mut wait_req = base_admission_req("a1", day1_morning + 2_000);
        wait_req.triggered_by = "manual";
        wait_req.mode = AutomationAdmissionMode::EnqueueWait;
        let wait_id = match db.try_admit_automation_run(&wait_req).expect("wait") {
            AutomationAdmissionOutcome::Admitted {
                run_id,
                admission_state,
                used_today,
                ..
            } => {
                assert_eq!(admission_state, AUTOMATION_ADMISSION_WAITING);
                assert_eq!(used_today, 1);
                run_id
            }
            other => panic!("expected waiting, got {other:?}"),
        };

        let mut wait_cancel_req = base_admission_req("a1", day1_morning + 3_000);
        wait_cancel_req.triggered_by = "manual";
        wait_cancel_req.mode = AutomationAdmissionMode::EnqueueWait;
        let cancelled_wait_id = match db
            .try_admit_automation_run(&wait_cancel_req)
            .expect("wait cancel")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting, got {other:?}"),
        };
        db.update_automation_run_state(&cancelled_wait_id, "cancelled", None, None, true)
            .expect("cancel pre-start wait");

        db.update_automation_run_state(&run1_id, "failed", None, None, true)
            .expect("fail run1");

        let mut pre_start_reserved_req = base_admission_req("a1", day1_morning + 5_000);
        pre_start_reserved_req.max_concurrent = 2;
        pre_start_reserved_req.max_per_day = Some(2);
        pre_start_reserved_req.session_id = None;
        let pre_start_reserved_id = match db
            .try_admit_automation_run(&pre_start_reserved_req)
            .expect("admit pre-start reserved")
        {
            AutomationAdmissionOutcome::Admitted {
                run_id, used_today, ..
            } => {
                assert_eq!(used_today, 2);
                run_id
            }
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&pre_start_reserved_id, "cancelled", None, None, true)
            .expect("cancel pre-start reserved without session");

        let mut promote_req = base_admission_req("a1", day1_morning + 10_000);
        promote_req.max_concurrent = 2;
        promote_req.max_per_day = Some(2);
        promote_req.session_id = Some("s-started");
        promote_req.promote_run_id = Some(&wait_id);
        let promoted = db.try_admit_automation_run(&promote_req).expect("promote");
        match promoted {
            AutomationAdmissionOutcome::Admitted {
                run_id,
                admission_state,
                used_today,
                promoted,
                ..
            } => {
                assert_eq!(run_id, wait_id);
                assert_eq!(admission_state, AUTOMATION_ADMISSION_RESERVED);
                assert_eq!(used_today, 2);
                assert!(promoted);
            }
            other => panic!("expected promoted, got {other:?}"),
        }

        db.update_automation_run_state(&wait_id, "cancelled", None, None, true)
            .expect("cancel after start");

        let mut force_day_req = base_admission_req("a1", day1_late);
        force_day_req.max_concurrent = 5;
        force_day_req.max_per_day = Some(2);
        force_day_req.force = true;
        force_day_req.overlap_policy_skip = false;
        let denied_day = db
            .try_admit_automation_run(&force_day_req)
            .expect("max per day");
        assert!(matches!(
            denied_day,
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxPerDay,
                limit: Some(2),
                observed: Some(2),
                ..
            })
        ));

        let mut day2_req = base_admission_req("a1", day2_midnight);
        day2_req.max_concurrent = 1;
        day2_req.max_per_day = Some(2);
        day2_req.slot_key = Some("cron:a1:p1:2026-12-23T00:00");
        let day2_run = match db.try_admit_automation_run(&day2_req).expect("day2 admit") {
            AutomationAdmissionOutcome::Admitted {
                run_id, used_today, ..
            } => {
                assert_eq!(used_today, 1);
                run_id
            }
            other => panic!("expected day2 admit, got {other:?}"),
        };

        let mut a2_overlap = base_admission_req("a2", day2_midnight + 1_000);
        a2_overlap.max_concurrent = 2;
        a2_overlap.overlap_policy_skip = true;
        a2_overlap.force = false;
        assert!(matches!(
            db.try_admit_automation_run(&a2_overlap).expect("overlap"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Overlap,
                ..
            })
        ));

        a2_overlap.force = true;
        assert!(matches!(
            db.try_admit_automation_run(&a2_overlap)
                .expect("force overlap"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));

        a2_overlap.max_concurrent = 1;
        assert!(matches!(
            db.try_admit_automation_run(&a2_overlap)
                .expect("force cannot bypass max_concurrent"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxConcurrent,
                limit: Some(1),
                observed: Some(1),
                ..
            })
        ));

        let mut disabled_check = base_admission_req("a1", day2_midnight + 2_000);
        db.with_conn(|conn| {
            conn.execute("UPDATE automations SET enabled = 0 WHERE id = 'a1'", [])?;
            Ok(())
        })
        .expect("disable a1");
        disabled_check.allow_when_disabled = false;
        assert!(matches!(
            db.try_admit_automation_run(&disabled_check)
                .expect("disabled"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Disabled,
                ..
            })
        ));

        let _ = day2_run;
    }

    #[test]
    fn schedule_cursor_coalesces_long_downtime_and_resets_on_edit() {
        let dir = temp_db_dir("cursor");
        let db_path = dir.join("agentflow.db");
        let mig = migrations_dir();

        let t0 = 1_797_897_600_000_i64;
        let missed: Vec<i64> = (1..=100).map(|i| t0 + i * 60_000).collect();
        let latest = *missed.last().expect("latest");

        {
            let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
            let init = db
                .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                    automation_id: "auto-c",
                    project_scope_key: "p1",
                    schedule_version: "v1",
                    now_ms: t0,
                    missed_slots_ms: &[],
                    catch_up_missed: true,
                    claim_slot_ms: None,
                    clear_pending: false,
                })
                .expect("init cursor");
            assert!(init.initialized);
            assert_eq!(init.candidate_slot_ms, None);

            let wake = db
                .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                    automation_id: "auto-c",
                    project_scope_key: "p1",
                    schedule_version: "v1",
                    now_ms: latest,
                    missed_slots_ms: &missed,
                    catch_up_missed: true,
                    claim_slot_ms: None,
                    clear_pending: false,
                })
                .expect("wake coalesce");
            assert_eq!(wake.candidate_slot_ms, Some(latest));
            assert_eq!(wake.skipped_missed_count, 99);
            assert_eq!(wake.cursor.pending_slot_ms, Some(latest));

            let claimed = db
                .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                    automation_id: "auto-c",
                    project_scope_key: "p1",
                    schedule_version: "v1",
                    now_ms: latest,
                    missed_slots_ms: &[],
                    catch_up_missed: true,
                    claim_slot_ms: Some(latest),
                    clear_pending: false,
                })
                .expect("claim latest");
            assert_eq!(claimed.cursor.last_claimed_slot_ms, Some(latest));
            assert_eq!(claimed.cursor.pending_slot_ms, None);
            db.close().expect("close");
        }

        let reopened = DeskDb::open(&db_path, Some(&mig)).expect("reopen db");
        let after_restart = reopened
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: "auto-c",
                project_scope_key: "p1",
                schedule_version: "v1",
                now_ms: latest + 10_000,
                missed_slots_ms: &missed,
                catch_up_missed: true,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("after restart");
        assert_eq!(after_restart.candidate_slot_ms, None);
        assert_eq!(after_restart.skipped_missed_count, 0);

        let edit_reset = reopened
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: "auto-c",
                project_scope_key: "p1",
                schedule_version: "v2",
                now_ms: latest + 300_000,
                missed_slots_ms: &[latest + 60_000, latest + 120_000],
                catch_up_missed: true,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("schedule edit reset");
        assert!(edit_reset.schedule_reset);
        assert_eq!(edit_reset.candidate_slot_ms, None);
        assert_eq!(edit_reset.cursor.schedule_version, "v2");
        assert_eq!(edit_reset.cursor.pending_slot_ms, None);
        assert_eq!(edit_reset.cursor.last_claimed_slot_ms, None);

        let no_catchup = reopened
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: "auto-c",
                project_scope_key: "p1",
                schedule_version: "v2",
                now_ms: latest + 600_000,
                missed_slots_ms: &[latest + 360_000, latest + 420_000],
                catch_up_missed: false,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("catchup false");
        assert_eq!(no_catchup.candidate_slot_ms, None);
        assert_eq!(no_catchup.skipped_missed_count, 2);

        reopened.close().expect("close reopened");
        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_pr_feedback_deduplicates_same_head_caps_at_three_and_excludes_closed() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        seed_session(&db, "s-pr", "p1");

        let unverified = db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-pr",
            repository: "owner/repo",
            pr_number: 42,
            server_verified: false,
        });
        assert!(matches!(unverified, Err(DbError::Forbidden { .. })));

        let invalid_pr = db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-pr",
            repository: "owner/repo",
            pr_number: 0,
            server_verified: true,
        });
        assert!(matches!(invalid_pr, Err(DbError::InvalidInput { .. })));

        let link = db
            .bind_session_verified_pr(&BindSessionPrLinkInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                server_verified: true,
            })
            .expect("bind verified pr");
        assert_eq!(link.pr_number, 42);
        assert!(link.closed_at.is_none());
        assert_eq!(
            db.list_active_session_pr_links(Some("s-pr"))
                .expect("list active")
                .len(),
            1
        );

        let pr_json = json!({ "number": 42, "url": "https://example.com/owner/repo/pull/42", "state": "open" });
        let first_inbox_id = match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "CI failed on #42",
                body: Some("check lint failed"),
                pr_json: &pr_json,
                summary_json: &json!({ "checks": 1 }),
                max_notifications_per_pr: Some(3),
            })
            .expect("first feedback")
        {
            SessionPrFeedbackOutcome::Created {
                inbox_item_id,
                notification_count,
                ..
            } => {
                assert_eq!(notification_count, 1);
                inbox_item_id
            }
            other => panic!("expected created, got {other:?}"),
        };

        match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "CI and review update on #42",
                body: Some("please fix edge case"),
                pr_json: &pr_json,
                summary_json: &json!({ "checks": 1, "reviews": 1 }),
                max_notifications_per_pr: Some(3),
            })
            .expect("same head feedback")
        {
            SessionPrFeedbackOutcome::UpdatedExistingHead {
                inbox_item_id,
                notification_count,
                delivery,
            } => {
                assert_eq!(inbox_item_id, first_inbox_id);
                assert_eq!(notification_count, 1);
                assert_eq!(delivery.category, "changes_requested");
            }
            other => panic!("expected updated existing head, got {other:?}"),
        }

        let item = db.get_inbox_item(&first_inbox_id).expect("read inbox item");
        assert_eq!(item.kind, "pr_review");
        assert_eq!(item.attempts, 1);
        assert_eq!(item.title, "CI and review update on #42");

        let events_before: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'inbox.updated'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count updated events before");

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE inbox_items SET status = 'resolved', resolved_at = '2026-12-22T02:00:00Z' WHERE id = ?1",
                [&first_inbox_id],
            )?;
            Ok(())
        })
        .expect("resolve inbox item");

        match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "Owner/Repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "CI and review update on #42",
                body: Some("please fix edge case"),
                pr_json: &pr_json,
                summary_json: &json!({ "checks": 1, "reviews": 1 }),
                max_notifications_per_pr: Some(3),
            })
            .expect("unchanged same head feedback")
        {
            SessionPrFeedbackOutcome::UnchangedExistingHead {
                inbox_item_id,
                notification_count,
                ..
            } => {
                assert_eq!(inbox_item_id, first_inbox_id);
                assert_eq!(notification_count, 1);
            }
            other => panic!("expected unchanged existing head, got {other:?}"),
        }

        let still_resolved = db.get_inbox_item(&first_inbox_id).expect("still resolved");
        assert_eq!(still_resolved.status, "resolved");
        assert_eq!(still_resolved.attempts, 1);
        let events_after: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'inbox.updated'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count updated events after");
        assert_eq!(events_before, events_after);

        match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::MergeConflict,
                project_id: Some("p1"),
                title: "Conflict on #42",
                body: Some("rebase needed"),
                pr_json: &pr_json,
                summary_json: &json!({ "conflict": true }),
                max_notifications_per_pr: Some(3),
            })
            .expect("changed same head reopens")
        {
            SessionPrFeedbackOutcome::UpdatedExistingHead {
                inbox_item_id,
                notification_count,
                delivery,
            } => {
                assert_eq!(inbox_item_id, first_inbox_id);
                assert_eq!(notification_count, 1);
                assert_eq!(delivery.category, "merge_conflict");
            }
            other => panic!("expected reopened update, got {other:?}"),
        }
        let reopened_item = db.get_inbox_item(&first_inbox_id).expect("reopened item");
        assert_eq!(reopened_item.status, "open");
        assert!(reopened_item.resolved_at.is_none());
        assert_eq!(reopened_item.attempts, 2);
        assert_eq!(reopened_item.title, "Conflict on #42");

        db.with_conn(|conn| {
            conn.execute("DELETE FROM inbox_items WHERE id = ?1", [&first_inbox_id])?;
            Ok(())
        })
        .expect("delete inbox item");

        let recreated_inbox_id = match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "Recreated after delete",
                body: Some("re-delivered"),
                pr_json: &pr_json,
                summary_json: &json!({ "recreated": true }),
                max_notifications_per_pr: Some(3),
            })
            .expect("recreate deleted inbox item")
        {
            SessionPrFeedbackOutcome::UpdatedExistingHead {
                inbox_item_id,
                notification_count,
                delivery,
            } => {
                assert_ne!(inbox_item_id, first_inbox_id);
                assert_eq!(delivery.inbox_item_id, inbox_item_id);
                assert_eq!(notification_count, 1);
                inbox_item_id
            }
            other => panic!("expected recreated updated existing head, got {other:?}"),
        };
        let recreated_item = db
            .get_inbox_item(&recreated_inbox_id)
            .expect("read recreated inbox item");
        assert_eq!(recreated_item.title, "Recreated after delete");
        assert_eq!(recreated_item.attempts, 1);

        for (sha, cat, expected_count) in [
            ("sha-2", SessionPrFeedbackCategory::MergeConflict, 2),
            ("sha-3", SessionPrFeedbackCategory::CiFailure, 3),
        ] {
            match db
                .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                    session_id: "s-pr",
                    repository: "owner/repo",
                    pr_number: 42,
                    head_sha: sha,
                    category: cat,
                    project_id: Some("p1"),
                    title: "PR update",
                    body: None,
                    pr_json: &pr_json,
                    summary_json: &json!({ "sha": sha }),
                    max_notifications_per_pr: Some(10),
                })
                .expect("head feedback")
            {
                SessionPrFeedbackOutcome::Created {
                    notification_count, ..
                } => assert_eq!(notification_count, expected_count),
                other => panic!("expected created, got {other:?}"),
            }
        }

        seed_session(&db, "s-pr-2", "p1");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-pr-2",
            repository: "Owner/Repo",
            pr_number: 42,
            server_verified: true,
        })
        .expect("bind second session same pr");

        let capped_same_head = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr-2",
                repository: "Owner/Repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "Second session same HEAD",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({ "sha": "sha-1", "session": "s-pr-2" }),
                max_notifications_per_pr: Some(10),
            })
            .expect("capped same head across sessions");
        assert_eq!(
            capped_same_head,
            SessionPrFeedbackOutcome::CapReached {
                notification_count: 3,
                limit: 3,
            }
        );

        let capped = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr-2",
                repository: "Owner/Repo",
                pr_number: 42,
                head_sha: "sha-4",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "Fourth HEAD",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({ "sha": "sha-4" }),
                max_notifications_per_pr: Some(10),
            })
            .expect("capped feedback");
        assert_eq!(
            capped,
            SessionPrFeedbackOutcome::CapReached {
                notification_count: 3,
                limit: 3,
            }
        );

        let total_inbox: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM inbox_items WHERE kind = 'pr_review'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count inbox");
        assert_eq!(total_inbox, 3);

        assert!(
            db.mark_session_pr_closed("s-pr", "owner/repo", 42)
                .expect("close pr")
        );
        assert!(
            db.list_active_session_pr_links(Some("s-pr"))
                .expect("list active after close")
                .is_empty()
        );

        let closed_outcome = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-5",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "After close",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({}),
                max_notifications_per_pr: Some(3),
            })
            .expect("closed feedback");
        assert_eq!(closed_outcome, SessionPrFeedbackOutcome::LinkNotActive);

        seed_session(&db, "s-stopped", "p1");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-stopped",
            repository: "owner/repo",
            pr_number: 77,
            server_verified: true,
        })
        .expect("bind stopped session pr");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'stopped', ended_at = NULL WHERE id = 's-stopped'",
                [],
            )?;
            Ok(())
        })
        .expect("stop session");
        assert!(
            db.list_active_session_pr_links(Some("s-stopped"))
                .expect("stopped session excluded")
                .is_empty()
        );
        assert_eq!(
            db.record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-stopped",
                repository: "owner/repo",
                pr_number: 77,
                head_sha: "sha-stop",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "Stopped session PR",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({}),
                max_notifications_per_pr: Some(3),
            })
            .expect("stopped feedback"),
            SessionPrFeedbackOutcome::LinkNotActive
        );

        seed_session(&db, "s-archived", "p1");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-archived",
            repository: "owner/repo",
            pr_number: 99,
            server_verified: true,
        })
        .expect("bind archived session pr");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET archived_at = '2026-12-22T01:00:00Z', status = 'archived' WHERE id = 's-archived'",
                [],
            )?;
            Ok(())
        })
        .expect("archive session");
        assert!(
            db.list_active_session_pr_links(Some("s-archived"))
                .expect("archived session excluded")
                .is_empty()
        );
        let remaining_active = db
            .list_active_session_pr_links(None)
            .expect("all active links exclude archived and stopped");
        assert_eq!(remaining_active.len(), 1);
        assert_eq!(remaining_active[0].session_id, "s-pr-2");
        assert_eq!(
            db.record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-archived",
                repository: "owner/repo",
                pr_number: 99,
                head_sha: "sha-arch",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "Archived session PR",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({}),
                max_notifications_per_pr: Some(3),
            })
            .expect("archived feedback"),
            SessionPrFeedbackOutcome::LinkNotActive
        );
    }

    #[test]
    fn legacy_queued_backfill_contract_skip_reasons_stale_release_and_deleted_overlap() {
        let all_mig_dir = migrations_dir();
        let temp = temp_db_dir("legacy-and-recovery");
        let pre_mig_dir = temp.join("pre_migrations");
        fs::create_dir_all(&pre_mig_dir).expect("create pre_migrations");
        let target_mig = "20261222050000_automation_guards_pr_feedback";
        for entry in fs::read_dir(&all_mig_dir).expect("read migrations dir") {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
                continue;
            }
            let dst = pre_mig_dir.join(&name);
            fs::create_dir_all(&dst).expect("dst dir");
            fs::copy(
                entry.path().join("migration.sql"),
                dst.join("migration.sql"),
            )
            .expect("copy migration.sql");
        }

        let db_path = temp.join("agentflow.db");
        {
            let pre_db = DeskDb::open(&db_path, Some(&pre_mig_dir)).expect("open pre db");
            seed_automation(&pre_db, "a-legacy", true, Some("wk:legacy"));
            pre_db
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO automation_runs (
                            id, automation_id, project_id, status, triggered_by, started_by,
                            purpose, work_key, scope, session_id, started_at
                         ) VALUES ('legacy-wait', 'a-legacy', 'p1', 'queued', 'manual', '{\"kind\":\"user\"}',
                                   'Legacy wait', 'wk:legacy', '{\"projectId\":\"p1\"}', 's-legacy-wait', '2026-12-22T01:00:00Z')",
                        [],
                    )?;
                    Ok(())
                })
                .expect("seed legacy queued wait");
            pre_db.close().expect("close pre db");
        }

        let db = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("upgrade db");
        let backfilled_state: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = 'legacy-wait'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read backfilled state");
        assert_eq!(backfilled_state, AUTOMATION_ADMISSION_WAITING);

        let created_wait = db
            .create_automation_run("a-legacy", Some("p1"))
            .expect("create legacy queued run");
        let created_wait_state: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [&created_wait.id],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read created wait state");
        assert_eq!(created_wait_state, AUTOMATION_ADMISSION_WAITING);

        let now_ms = Utc
            .with_ymd_and_hms(2026, 12, 22, 10, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();

        let mut admit_req = base_admission_req("a-legacy", now_ms);
        admit_req.max_concurrent = 1;
        admit_req.max_per_day = Some(2);
        admit_req.record_skip_run = true;
        let run1_id = match db
            .try_admit_automation_run(&admit_req)
            .expect("admit over legacy wait")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted over backfilled wait, got {other:?}"),
        };

        let conc_skip_id = match db
            .try_admit_automation_run(&admit_req)
            .expect("concurrency skip")
        {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxConcurrent);
                audit.skipped_run_id.expect("skipped id")
            }
            other => panic!("expected concurrency deny, got {other:?}"),
        };
        assert_eq!(
            db.get_automation_run(&conc_skip_id)
                .expect("read skip")
                .skip_reason
                .as_deref(),
            Some("concurrency")
        );

        let mut quiet_req = base_admission_req("a-legacy", now_ms + 1_000);
        quiet_req.quiet_hours_active = true;
        quiet_req.record_skip_run = true;
        let quiet_skip_id = match db.try_admit_automation_run(&quiet_req).expect("quiet skip") {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::QuietHours);
                audit.skipped_run_id.expect("skipped id")
            }
            other => panic!("expected quiet deny, got {other:?}"),
        };
        assert_eq!(
            db.get_automation_run(&quiet_skip_id)
                .expect("read quiet skip")
                .skip_reason
                .as_deref(),
            Some("quiet_hours")
        );

        let audit_payload: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT payload FROM events WHERE type = 'automation.guard.denied' ORDER BY seq ASC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read audit payload");
        let parsed_audit: Value = serde_json::from_str(&audit_payload).expect("parse audit");
        assert_eq!(parsed_audit["reason"], "max_concurrent");
        assert_eq!(parsed_audit["skipReason"], "concurrency");

        let report_orphan = db
            .release_stale_automation_reservations(Some("a-legacy"), now_ms - 1, now_ms + 10_000)
            .expect("fresh orphan not released");
        assert!(report_orphan.released_run_ids.is_empty());

        let report_released = db
            .release_stale_automation_reservations(Some("a-legacy"), now_ms, now_ms + 601_000)
            .expect("expired orphan released");
        assert_eq!(report_released.expired_orphan_released, 1);
        assert_eq!(report_released.terminal_session_released, 0);
        assert_eq!(report_released.released_run_ids, vec![run1_id]);

        seed_session(&db, "s-term", "p1");
        let mut started_req = base_admission_req("a-legacy", now_ms + 602_000);
        started_req.max_concurrent = 1;
        started_req.max_per_day = Some(1);
        started_req.session_id = Some("s-term");
        let started_id = match db
            .try_admit_automation_run(&started_req)
            .expect("admit started")
        {
            AutomationAdmissionOutcome::Admitted {
                run_id, used_today, ..
            } => {
                assert_eq!(used_today, 1);
                run_id
            }
            other => panic!("expected admitted after orphan release, got {other:?}"),
        };

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'stopped' WHERE id = 's-term'",
                [],
            )?;
            Ok(())
        })
        .expect("stop session");

        let report_term = db
            .release_stale_automation_reservations(Some("a-legacy"), now_ms, now_ms + 603_000)
            .expect("terminal session released");
        assert_eq!(report_term.terminal_session_released, 1);
        assert_eq!(report_term.released_run_ids, vec![started_id]);

        let mut daily_skip_req = base_admission_req("a-legacy", now_ms + 604_000);
        daily_skip_req.max_concurrent = 2;
        daily_skip_req.max_per_day = Some(1);
        daily_skip_req.record_skip_run = true;
        let daily_skip_id = match db
            .try_admit_automation_run(&daily_skip_req)
            .expect("daily cap skip")
        {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxPerDay);
                assert_eq!(audit.observed, Some(1));
                audit.skipped_run_id.expect("skipped id")
            }
            other => panic!("expected daily cap deny, got {other:?}"),
        };
        assert_eq!(
            db.get_automation_run(&daily_skip_id)
                .expect("read daily skip")
                .skip_reason
                .as_deref(),
            Some("daily_cap")
        );

        seed_automation(&db, "a-del-1", true, Some("wk:orphan-overlap"));
        seed_automation(&db, "a-del-2", true, Some("wk:orphan-overlap"));
        let mut del_req = base_admission_req("a-del-1", now_ms + 605_000);
        del_req.slot_key = Some("cron:a-del-1:p1:slot");
        assert!(matches!(
            db.try_admit_automation_run(&del_req).expect("admit del 1"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE automation_runs SET work_key = 'wk:orphan-overlap' WHERE automation_id = 'a-del-1'",
                [],
            )?;
            conn.execute("DELETE FROM automations WHERE id = 'a-del-1'", [])?;
            Ok(())
        })
        .expect("delete a-del-1");
        let mut del_check = base_admission_req("a-del-2", now_ms + 606_000);
        del_check.overlap_policy_skip = true;
        del_check.force = false;
        assert!(matches!(
            db.try_admit_automation_run(&del_check)
                .expect("overlap with deleted automation run"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Overlap,
                ..
            })
        ));

        let mut wait_proj_req = base_admission_req("a-del-2", now_ms + 607_000);
        wait_proj_req.project_id = Some("p1");
        wait_proj_req.session_id = Some("s-stored");
        wait_proj_req.mode = AutomationAdmissionMode::EnqueueWait;
        let wait_proj_id = match db
            .try_admit_automation_run(&wait_proj_req)
            .expect("wait proj")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected wait admitted, got {other:?}"),
        };
        let mut promote_mismatch = base_admission_req("a-del-2", now_ms + 608_000);
        promote_mismatch.project_id = Some("p2");
        promote_mismatch.session_id = None;
        promote_mismatch.promote_run_id = Some(&wait_proj_id);
        promote_mismatch.overlap_policy_skip = true;
        promote_mismatch.force = false;
        assert!(matches!(
            db.try_admit_automation_run(&promote_mismatch)
                .expect("promote uses stored project_id p1"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Overlap,
                ..
            })
        ));

        let _ = db.close();
        drop(db);

        let boot_dir = temp_db_dir("boot-recovery");
        let boot_db_path = boot_dir.join("agentflow.db");
        let boot_run_id = {
            let boot_db = DeskDb::open(&boot_db_path, Some(&all_mig_dir)).expect("open boot db");
            seed_automation(&boot_db, "a-boot", true, Some("wk:boot"));
            seed_session(&boot_db, "s-boot", "p1");
            boot_db
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO threads (session_id, id, created_at) VALUES ('s-boot', 'th-boot', '2026-12-22T10:00:00Z')",
                        [],
                    )?;
                    conn.execute(
                        "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-boot', 'tu-boot', 'th-boot', 'running', '2026-12-22T10:00:01Z')",
                        [],
                    )?;
                    Ok(())
                })
                .expect("seed running turn");
            let mut boot_req = base_admission_req("a-boot", now_ms);
            boot_req.max_concurrent = 1;
            boot_req.max_per_day = Some(1);
            boot_req.session_id = Some("s-boot");
            let rid = match boot_db
                .try_admit_automation_run(&boot_req)
                .expect("admit boot run")
            {
                AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
                other => panic!("expected boot admitted, got {other:?}"),
            };
            boot_db
                .update_automation_run_state(&rid, "running", Some("s-boot"), None, false)
                .expect("mark running");
            boot_db.close().expect("close before simulated crash");
            rid
        };

        let reopened_db =
            DeskDb::open(&boot_db_path, Some(&all_mig_dir)).expect("reopen triggers boot recovery");
        let sess_after_boot: String = reopened_db
            .with_conn(|conn| {
                conn.query_row("SELECT status FROM sessions WHERE id = 's-boot'", [], |r| {
                    r.get(0)
                })
                .map_err(Into::into)
            })
            .expect("read s-boot status");
        assert!(
            matches!(sess_after_boot.as_str(), "idle" | "interrupted"),
            "expected idle/interrupted after boot recovery, got {sess_after_boot}"
        );

        let boot_release = reopened_db
            .release_stale_automation_reservations(Some("a-boot"), now_ms, now_ms + 601_000)
            .expect("release stale idle session run after boot");
        assert_eq!(boot_release.terminal_session_released, 1);
        assert_eq!(boot_release.released_run_ids, vec![boot_run_id.clone()]);

        let mut boot_day_cap = base_admission_req("a-boot", now_ms + 602_000);
        boot_day_cap.max_concurrent = 1;
        boot_day_cap.max_per_day = Some(1);
        assert!(matches!(
            reopened_db
                .try_admit_automation_run(&boot_day_cap)
                .expect("maxPerDay retains started recovered run"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxPerDay,
                limit: Some(1),
                observed: Some(1),
                ..
            })
        ));

        let mut next_boot_req = base_admission_req("a-boot", now_ms + 603_000);
        next_boot_req.max_concurrent = 1;
        next_boot_req.max_per_day = None;
        assert!(matches!(
            reopened_db
                .try_admit_automation_run(&next_boot_req)
                .expect("maxConcurrent unblocked after boot recovery"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));

        let _ = reopened_db.close();
        drop(reopened_db);
        let _ = fs::remove_dir_all(&boot_dir);
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn max_concurrent_counts_per_effective_project() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        seed_automation(&db, "a-multi", true, Some("wk:multi"));
        let now_ms = Utc
            .with_ymd_and_hms(2026, 12, 22, 12, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();

        let mut p1_req = base_admission_req("a-multi", now_ms);
        p1_req.project_id = Some("p1");
        p1_req.max_concurrent = 1;
        p1_req.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&p1_req).expect("admit p1"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));

        let mut p1_second = base_admission_req("a-multi", now_ms + 1_000);
        p1_second.project_id = Some("p1");
        p1_second.max_concurrent = 1;
        p1_second.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&p1_second)
                .expect("deny p1 second"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxConcurrent,
                limit: Some(1),
                observed: Some(1),
                ..
            })
        ));

        let mut p2_req = base_admission_req("a-multi", now_ms + 2_000);
        p2_req.project_id = Some("p2");
        p2_req.max_concurrent = 1;
        p2_req.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&p2_req).expect("admit p2"),
            AutomationAdmissionOutcome::Admitted {
                active_concurrent: 1,
                ..
            }
        ));

        let mut global_req = base_admission_req("a-multi", now_ms + 3_000);
        global_req.project_id = None;
        global_req.max_concurrent = 1;
        global_req.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&global_req)
                .expect("deny global when projects active"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxConcurrent,
                limit: Some(1),
                observed: Some(2),
                ..
            })
        ));
    }

    #[test]
    fn reconcile_orphaned_automation_runs_marks_no_turn_runs_failed_with_reason() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let now_ms = 1_797_933_600_000_i64;
        seed_automation(&db, "a-orphan", true, Some("wk:orphan"));
        seed_session(&db, "s-no-turn", "p1");
        seed_session(&db, "s-with-turn", "p1");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-with-turn', 'th-1', '2026-12-22T10:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-with-turn', 'tu-1', 'th-1', 'interrupted', '2026-12-22T10:00:01Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed turn");

        let mut null_sess_req = base_admission_req("a-orphan", now_ms);
        null_sess_req.max_concurrent = 4;
        null_sess_req.overlap_policy_skip = false;
        let null_sess_id = match db
            .try_admit_automation_run(&null_sess_req)
            .expect("admit null session run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };

        let mut no_turn_req = base_admission_req("a-orphan", now_ms + 1_000);
        no_turn_req.max_concurrent = 4;
        no_turn_req.overlap_policy_skip = false;
        no_turn_req.session_id = Some("s-no-turn");
        let no_turn_id = match db
            .try_admit_automation_run(&no_turn_req)
            .expect("admit no-turn run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&no_turn_id, "running", Some("s-no-turn"), None, false)
            .expect("mark no-turn running");

        let mut with_turn_req = base_admission_req("a-orphan", now_ms + 2_000);
        with_turn_req.max_concurrent = 4;
        with_turn_req.overlap_policy_skip = false;
        with_turn_req.session_id = Some("s-with-turn");
        let with_turn_id = match db
            .try_admit_automation_run(&with_turn_req)
            .expect("admit with-turn run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&with_turn_id, "running", Some("s-with-turn"), None, false)
            .expect("mark with-turn running");

        let mut waiting_req = base_admission_req("a-orphan", now_ms + 3_000);
        waiting_req.max_concurrent = 4;
        waiting_req.mode = AutomationAdmissionMode::EnqueueWait;
        let waiting_id = match db
            .try_admit_automation_run(&waiting_req)
            .expect("enqueue waiting run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting admitted, got {other:?}"),
        };

        let reconciled = db
            .reconcile_orphaned_automation_runs_on_boot()
            .expect("reconcile on boot");
        assert_eq!(reconciled, 2);

        for rid in [&null_sess_id, &no_turn_id] {
            let rec = db.get_automation_run(rid).expect("load reconciled run");
            assert_eq!(rec.status, "failed");
            assert!(rec.finished_at.is_some());
            let err = rec.error.expect("restart failure reason");
            assert_eq!(err["code"], "interrupted_by_restart");
            assert!(
                err["message"]
                    .as_str()
                    .is_some_and(|m| !m.trim().is_empty()),
                "error message must not be empty: {err}"
            );
            let admission_state: String = db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT admission_state FROM automation_runs WHERE id = ?1",
                        [rid.as_str()],
                        |r| r.get(0),
                    )
                    .map_err(Into::into)
                })
                .expect("read admission state");
            assert_eq!(admission_state, AUTOMATION_ADMISSION_RELEASED);
        }

        let still_running = db.get_automation_run(&with_turn_id).expect("with-turn run");
        assert_eq!(still_running.status, "running");
        let still_waiting = db.get_automation_run(&waiting_id).expect("waiting run");
        assert_eq!(still_waiting.status, "queued");
    }
}
