use crate::models::ProjectRecord;
use crate::post_merge_watch::LimitsWriter;
pub(crate) use af_desk_db_delivery::factory::ensure_factory_spot_check_schema;
pub use af_desk_db_delivery::factory::{
    DEFAULT_FACTORY_LESSONS_IN_BRIEF, DrainCompletion, FACTORY_AUTONOMY_MODES, FactoryDrainRecord,
    FactoryInboxNoticeInput, FactoryItemStateRow, FactoryLessonInput, FactoryLoopRow,
    FactoryPassOutcome, FactoryRevertScan, FactoryReviewGateReportInput, FactoryTuningPatch,
    MAX_FACTORY_LESSON_CHARS, MAX_FACTORY_LESSONS_PER_VERDICT, SpotCheckFilingReservation,
    factory_learn_from_reviews_enabled, is_factory_autonomy_mode, is_item_in_flight_for_drain,
    is_item_in_flight_for_drain_with_ids, migrate_legacy_project_autonomy_mode_on_conn,
    normalize_factory_autonomy_mode, parse_factory_drain,
};
use af_desk_db_delivery::factory::{FactoryCostBreakdown, FactorySessionCostSlice};
use af_factory_core::{InboxKind, ItemEvent, ItemState};
use af_protocol::factory::SpotCheckVerdict;
use serde_json::Value;

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_project_factory_mode(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).set_project_factory_mode(project_id, mode, limits)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_project_factory_mode_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        enabled_at_ts: i64,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).set_project_factory_mode_at(
            project_id,
            mode,
            limits,
            enabled_at_ts,
        )
    }

    pub fn set_project_factory_mode_and_sampling_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        spot_check_percent: Option<Option<u8>>,
        enabled_at_ts: i64,
        writer: LimitsWriter,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).set_project_factory_mode_and_sampling_at(
            project_id,
            mode,
            limits,
            spot_check_percent,
            enabled_at_ts,
            writer,
        )
    }

    pub fn set_project_factory_mode_with_tuning_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        tuning_patch: FactoryTuningPatch,
        enabled_at_ts: i64,
        writer: LimitsWriter,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).set_project_factory_mode_with_tuning_at(
            project_id,
            mode,
            limits,
            tuning_patch,
            enabled_at_ts,
            writer,
        )
    }

    pub fn set_project_kill_switch(
        &self,
        project_id: &str,
        active: bool,
    ) -> Result<serde_json::Value, crate::DbError> {
        DeliveryDb(&self.handle).set_project_kill_switch(project_id, active, |tx, pid, now| {
            crate::completion_checks::record_stop_for_project_on_conn(
                tx,
                pid,
                crate::completion_checks::STOP_PROJECT_PAUSED,
                Some(crate::completion_checks::STOP_PROJECT_PAUSED),
                now,
            )?;
            Ok(())
        })
    }

    pub fn is_project_draining(&self, project_id: &str) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).is_project_draining(project_id)
    }

    pub fn can_start_item_during_drain(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).can_start_item_during_drain(project_id, item_id)
    }

    pub fn start_project_drain(
        &self,
        project_id: &str,
        drain_limit_min: Option<Option<u64>>,
        now_ts: i64,
    ) -> Result<serde_json::Value, crate::DbError> {
        DeliveryDb(&self.handle).start_project_drain(
            project_id,
            drain_limit_min,
            now_ts,
            |tx, pid, now| {
                crate::completion_checks::record_stop_for_project_on_conn(
                    tx,
                    pid,
                    crate::completion_checks::STOP_PROJECT_PAUSED,
                    Some(crate::completion_checks::STOP_PROJECT_PAUSED),
                    now,
                )?;
                Ok(())
            },
        )
    }

    pub fn complete_project_drain_if_ready(
        &self,
        project_id: &str,
        now_ts: i64,
    ) -> Result<DrainCompletion, crate::DbError> {
        DeliveryDb(&self.handle).complete_project_drain_if_ready(
            project_id,
            now_ts,
            |tx, pid, now| {
                crate::completion_checks::record_stop_for_project_on_conn(
                    tx,
                    pid,
                    crate::completion_checks::STOP_PROJECT_PAUSED,
                    Some(crate::completion_checks::STOP_PROJECT_PAUSED),
                    now,
                )?;
                Ok(())
            },
        )
    }

    pub fn resume_project_factory(&self, project_id: &str) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).resume_project_factory(project_id)
    }

    pub fn record_factory_idle_probe(
        &self,
        project_id: &str,
        action: &str,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).record_factory_idle_probe(project_id, action)
    }

    pub fn validate_factory_control_target(
        &self,
        project_id: &str,
        action: &str,
    ) -> Result<ProjectRecord, crate::DbError> {
        DeliveryDb(&self.handle).validate_factory_control_target(project_id, action)
    }

    pub fn record_factory_pass_outcome(
        &self,
        project_id: &str,
        outcome: &FactoryPassOutcome,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).record_factory_pass_outcome(project_id, outcome)
    }

    pub fn get_factory_loop_row(
        &self,
        project_id: &str,
    ) -> Result<Option<FactoryLoopRow>, crate::DbError> {
        DeliveryDb(&self.handle).get_factory_loop_row(project_id)
    }

    pub fn list_factory_item_states(
        &self,
        project_id: &str,
    ) -> Result<Vec<FactoryItemStateRow>, crate::DbError> {
        DeliveryDb(&self.handle).list_factory_item_states(project_id)
    }

    pub fn get_factory_item_state(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Option<FactoryItemStateRow>, crate::DbError> {
        DeliveryDb(&self.handle).get_factory_item_state(project_id, item_id)
    }

    pub fn find_factory_item_state_by_work_key(
        &self,
        project_id: &str,
        work_key: &str,
    ) -> Result<Option<FactoryItemStateRow>, crate::DbError> {
        DeliveryDb(&self.handle).find_factory_item_state_by_work_key(project_id, work_key)
    }

    pub fn insert_factory_item_state(
        &self,
        project_id: &str,
        work_key: &str,
        state: &ItemState,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, crate::DbError> {
        DeliveryDb(&self.handle).insert_factory_item_state(project_id, work_key, state, event, at)
    }

    pub fn insert_factory_item_from_issue(
        &self,
        project_id: &str,
        state: &ItemState,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, crate::DbError> {
        DeliveryDb(&self.handle).insert_factory_item_from_issue(project_id, state, event, at)
    }

    pub fn apply_item_event_for_active_project(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, crate::DbError> {
        DeliveryDb(&self.handle).apply_item_event_for_active_project(
            project_id,
            item_id,
            expected_rev,
            event,
            at,
        )
    }

    pub fn decide_factory_item_spec_for_active_project(
        &self,
        project_id: &str,
        item_id: &str,
        expected_version_ms: Option<i64>,
        event: &ItemEvent,
        at: &str,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).decide_factory_item_spec_for_active_project(
            project_id,
            item_id,
            expected_version_ms,
            event,
            at,
        )
    }

    pub fn list_factory_item_spec_feedback(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Vec<String>, crate::DbError> {
        DeliveryDb(&self.handle).list_factory_item_spec_feedback(project_id, item_id)
    }

    pub fn get_open_factory_inbox_body(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Option<String>, crate::DbError> {
        DeliveryDb(&self.handle).get_open_factory_inbox_body(project_id, item_id)
    }

    pub fn apply_item_event(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, crate::DbError> {
        DeliveryDb(&self.handle).apply_item_event(project_id, item_id, expected_rev, event, at)
    }

    pub fn has_factory_digest_for_day(
        &self,
        project_id: &str,
        day: &str,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).has_factory_digest_for_day(project_id, day)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_factory_item_events(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Vec<(i64, Value, String)>, crate::DbError> {
        DeliveryDb(&self.handle).list_factory_item_events(project_id, item_id)
    }

    pub fn upsert_factory_review_gate_report(
        &self,
        input: &FactoryReviewGateReportInput<'_>,
    ) -> Result<i64, crate::DbError> {
        DeliveryDb(&self.handle).upsert_factory_review_gate_report(input)
    }

    pub fn list_factory_review_gate_reports(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Vec<Value>, crate::DbError> {
        DeliveryDb(&self.handle).factory_review_gate_reports_for_item(project_id, item_id)
    }

    pub fn raise_factory_inbox_notice(
        &self,
        input: &FactoryInboxNoticeInput<'_>,
    ) -> Result<crate::models::InboxItemRecord, crate::DbError> {
        DeliveryDb(&self.handle)
            .raise_factory_inbox_notice(input, crate::read::get_inbox_item_on_conn)
    }

    pub fn resolve_factory_inbox_notice(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).resolve_factory_inbox_notice(
            project_id,
            item_id,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn get_open_factory_inbox_kind(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Option<InboxKind>, crate::DbError> {
        DeliveryDb(&self.handle).get_open_factory_inbox_kind(project_id, item_id)
    }

    pub fn with_active_project_vision_write<T>(
        &self,
        project_id: &str,
        next_vision_path: Option<&str>,
        validate: impl FnOnce(&ProjectRecord) -> Result<(), crate::DbError>,
        commit_file: impl FnOnce() -> Result<T, crate::DbError>,
    ) -> Result<T, crate::DbError> {
        DeliveryDb(&self.handle).with_active_project_vision_write(
            project_id,
            next_vision_path,
            validate,
            commit_file,
        )
    }

    pub fn get_factory_project_state(&self, project_id: &str) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).get_factory_project_state(project_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn merge_factory_loop_state(
        &self,
        project_id: &str,
        state: &str,
        loop_patch: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).merge_factory_loop_state(project_id, state, loop_patch)
    }

    pub fn merge_factory_loop_state_checking_resume(
        &self,
        project_id: &str,
        expected_resume_seq: u64,
        state: &str,
        loop_patch: &Value,
        resumed_state: &str,
        resumed_loop_patch: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).merge_factory_loop_state_checking_resume(
            project_id,
            expected_resume_seq,
            state,
            loop_patch,
            resumed_state,
            resumed_loop_patch,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_factory_loop_state(
        &self,
        project_id: &str,
        state: &str,
        loop_patch: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).upsert_factory_loop_state(project_id, state, loop_patch)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_factory_item(
        &self,
        project_id: &str,
        item_id: Option<&str>,
        stage: &str,
        work_key: &str,
        item: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).upsert_factory_item(project_id, item_id, stage, work_key, item)
    }

    pub fn record_factory_review_lessons(
        &self,
        project_id: &str,
        item_id: &str,
        pr_number: Option<u64>,
        raw_lessons: &[String],
    ) -> Result<usize, crate::DbError> {
        DeliveryDb(&self.handle).record_factory_review_lessons(
            project_id,
            item_id,
            pr_number,
            raw_lessons,
        )
    }

    pub fn record_factory_review_lessons_for_verdict(
        &self,
        project_id: &str,
        item_id: &str,
        pr_number: Option<u64>,
        verdict_key: Option<&str>,
        inputs: &[FactoryLessonInput],
    ) -> Result<usize, crate::DbError> {
        DeliveryDb(&self.handle).record_factory_review_lessons_for_verdict(
            project_id,
            item_id,
            pr_number,
            verdict_key,
            inputs,
        )
    }

    pub fn list_factory_lessons_for_brief(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, crate::DbError> {
        DeliveryDb(&self.handle).list_factory_lessons_for_brief(project_id, limit)
    }

    pub fn list_factory_lessons_for_brief_if_enabled(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, crate::DbError> {
        DeliveryDb(&self.handle).list_factory_lessons_for_brief_if_enabled(project_id, limit)
    }

    pub fn remove_factory_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).remove_factory_lesson(project_id, lesson_id)
    }

    pub fn get_factory_item(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).get_factory_item(project_id, item_id)
    }

    pub fn record_factory_spot_check(
        &self,
        project_id: &str,
        item_id: &str,
        verdict: SpotCheckVerdict,
        note: Option<&str>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).record_factory_spot_check(project_id, item_id, verdict, note)
    }

    pub fn record_factory_spot_check_and_reserve_issue(
        &self,
        project_id: &str,
        item_id: &str,
        note: Option<&str>,
    ) -> Result<SpotCheckFilingReservation, crate::DbError> {
        DeliveryDb(&self.handle)
            .record_factory_spot_check_and_reserve_issue(project_id, item_id, note)
    }

    pub fn reserve_factory_spot_check_issue_filing(
        &self,
        project_id: &str,
        item_id: &str,
        has_repo: bool,
    ) -> Result<SpotCheckFilingReservation, crate::DbError> {
        DeliveryDb(&self.handle)
            .reserve_factory_spot_check_issue_filing(project_id, item_id, has_repo)
    }

    pub fn factory_spot_check_issue_filing_is_fresh(
        &self,
        project_id: &str,
        item_id: &str,
        has_repo: bool,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle)
            .factory_spot_check_issue_filing_is_fresh(project_id, item_id, has_repo)
    }

    pub fn factory_spot_check_is_pending(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).factory_spot_check_is_pending(project_id, item_id)
    }

    pub fn complete_factory_spot_check_issue_filing(
        &self,
        project_id: &str,
        item_id: &str,
        sample_key: &str,
        attempt_token: &str,
        issue_ref: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).complete_factory_spot_check_issue_filing(
            project_id,
            item_id,
            sample_key,
            attempt_token,
            issue_ref,
        )
    }

    pub fn release_factory_spot_check_issue_filing(
        &self,
        project_id: &str,
        item_id: &str,
        sample_key: &str,
        attempt_token: &str,
        definite_failure: bool,
        error_message: &str,
    ) -> Result<(), crate::DbError> {
        DeliveryDb(&self.handle).release_factory_spot_check_issue_filing(
            project_id,
            item_id,
            sample_key,
            attempt_token,
            definite_failure,
            error_message,
        )
    }

    pub fn record_factory_follow_up_issue(
        &self,
        project_id: &str,
        item_id: &str,
        index: usize,
        issue_ref: &Value,
        filed_at: &str,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle)
            .record_factory_follow_up_issue(project_id, item_id, index, issue_ref, filed_at)
    }

    pub fn update_factory_item_stage(
        &self,
        project_id: &str,
        item_id: &str,
        stage: &str,
        patch: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).update_factory_item_stage(project_id, item_id, stage, patch)
    }

    pub fn create_factory_digest(
        &self,
        project_id: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, crate::DbError> {
        DeliveryDb(&self.handle).create_factory_digest(
            project_id,
            body,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn factory_scorecard_merge_targets(
        &self,
        project_id: &str,
        days: i64,
    ) -> Result<Vec<String>, crate::DbError> {
        DeliveryDb(&self.handle).factory_scorecard_merge_targets(project_id, days)
    }

    pub fn factory_scorecard_with_reverts(
        &self,
        project_id: &str,
        days: i64,
        revert_scan: &FactoryRevertScan,
    ) -> Result<serde_json::Value, crate::DbError> {
        DeliveryDb(&self.handle).factory_scorecard_with_reverts(
            project_id,
            days,
            revert_scan,
            |conn, data_dir, pid, since| {
                let raw = crate::read::sum_project_effective_cost_since_breakdown(
                    conn, data_dir, pid, since,
                )?;
                Ok(FactoryCostBreakdown {
                    total_usd: raw.total_usd,
                    by_session_keys: raw
                        .by_session_keys
                        .into_iter()
                        .map(|(k, v)| {
                            (
                                k,
                                FactorySessionCostSlice {
                                    total_usd: v.total_usd,
                                    estimated_usd: v.estimated_usd,
                                    unpriced_turns: v.unpriced_turns,
                                },
                            )
                        })
                        .collect(),
                })
            },
        )
    }
}
