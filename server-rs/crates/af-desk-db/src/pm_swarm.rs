use std::collections::BTreeMap;

pub use af_desk_db_sessions::pm_swarm::*;
pub mod coordination;
pub mod work;
use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_core::models::ProjectRecord;
use af_desk_db_sessions::SessionsDb;

pub(super) fn validate_pinned_provider(provider: &str) -> Result<(), DbError> {
    let bytes = provider.as_bytes();
    let valid = (1..=63).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if !valid {
        return Err(DbError::InvalidInput {
            code: "invalid_pinned_provider",
            message: "pinned provider must be a valid lowercase provider id".to_string(),
        });
    }
    Ok(())
}

impl DeskDb {
    pub fn project_target_epoch(&self, project_id: &str) -> Result<Option<String>, DbError> {
        SessionsDb(&self.handle).project_target_epoch(project_id)
    }

    pub fn find_active_projects_by_name(&self, name: &str) -> Result<Vec<ProjectRecord>, DbError> {
        SessionsDb(&self.handle).find_active_projects_by_name(name)
    }

    pub fn create_home_target_binding(
        &self,
        input: NewHomeTargetBinding,
    ) -> Result<HomeTargetBinding, DbError> {
        SessionsDb(&self.handle).create_home_target_binding(input)
    }

    pub fn get_home_target_binding(
        &self,
        binding_id: &str,
    ) -> Result<Option<HomeTargetBinding>, DbError> {
        SessionsDb(&self.handle).get_home_target_binding(binding_id)
    }

    pub fn confirm_home_target_binding(
        &self,
        binding_id: &str,
        project_id: &str,
        target_epoch: &str,
    ) -> Result<HomeTargetBinding, DbError> {
        SessionsDb(&self.handle).confirm_home_target_binding(binding_id, project_id, target_epoch)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn consume_home_target_binding(
        &self,
        binding_id: &str,
        raw_sha256: &str,
    ) -> Result<ConsumedHomeBinding, DbError> {
        SessionsDb(&self.handle).consume_home_target_binding(binding_id, raw_sha256)
    }

    pub fn check_home_target_binding_deliverable(
        &self,
        binding_id: &str,
        raw_sha256: &str,
    ) -> Result<HomeTargetBinding, DbError> {
        SessionsDb(&self.handle).check_home_target_binding_deliverable(binding_id, raw_sha256)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_role_session_ids(&self) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).list_role_session_ids()
    }

    pub fn home_relay_count(&self, turn_id: &str, max_turns: i64) -> Result<i64, DbError> {
        SessionsDb(&self.handle).home_relay_count(turn_id, max_turns)
    }

    pub fn reserve_home_binding_turn(
        &self,
        binding_id: &str,
        max_turns: i64,
    ) -> Result<i64, DbError> {
        SessionsDb(&self.handle).reserve_home_binding_turn(binding_id, max_turns)
    }

    pub fn proposed_pm_batches(&self, project: &str) -> Result<Vec<PmSwarmPlan>, DbError> {
        SessionsDb(&self.handle).proposed_pm_batches(project)
    }

    pub fn list_pm_batches(
        &self,
        project: &str,
        limit: usize,
    ) -> Result<Vec<PmSwarmPlan>, DbError> {
        SessionsDb(&self.handle).list_pm_batches(project, limit)
    }

    pub fn get_pm_plan(&self, plan_id: &str) -> Result<Option<PmSwarmPlan>, DbError> {
        SessionsDb(&self.handle).get_pm_plan(plan_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn create_pm_plan(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        body_json: &str,
    ) -> Result<PmSwarmPlan, DbError> {
        SessionsDb(&self.handle).create_pm_plan(project_id, plan_id, plan_sha, body_json)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn revise_pm_plan(
        &self,
        plan_id: &str,
        new_plan_sha: &str,
        body_json: &str,
    ) -> Result<PmSwarmPlan, DbError> {
        SessionsDb(&self.handle).revise_pm_plan(plan_id, new_plan_sha, body_json)
    }

    pub fn revise_pm_plan_with_scoped_slices(
        &self,
        project_id: &str,
        plan_id: &str,
        expected_plan_sha: Option<&str>,
        new_plan_sha: &str,
        body_json: &str,
        slices: Vec<NewPmSwarmSlice>,
    ) -> Result<(PmSwarmPlan, Vec<PmSwarmSlice>), DbError> {
        SessionsDb(&self.handle).revise_pm_plan_with_scoped_slices(
            PmRevisePlanArgs {
                project_id,
                plan_id,
                expected_plan_sha,
                new_plan_sha,
                body_json,
                slices,
            },
            validate_pinned_provider,
        )
    }

    pub fn decide_pm_batch(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        approve: bool,
        validate: impl FnOnce(&[PmSwarmSlice], bool) -> Result<(), DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).decide_pm_batch(project_id, plan_id, plan_sha, approve, validate)
    }

    pub fn get_pm_swarm_slice(&self, slice_id: &str) -> Result<Option<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).get_pm_swarm_slice(slice_id)
    }

    pub fn list_pm_swarm_slices(&self, project_id: &str) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).list_pm_swarm_slices(project_id)
    }

    pub fn list_submitted_pm_slice_runs(
        &self,
        project_ids: &[String],
    ) -> Result<BTreeMap<String, BTreeMap<String, String>>, DbError> {
        SessionsDb(&self.handle).list_submitted_pm_slice_runs(project_ids)
    }

    pub fn list_pm_plan_slices(
        &self,
        project_id: &str,
        plan_id: &str,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).list_pm_plan_slices(project_id, plan_id)
    }

    pub fn record_pm_swarm_slice_model_observation(
        &self,
        slice_id: &str,
        status: &str,
    ) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).record_pm_swarm_slice_model_observation(slice_id, status)
    }

    pub fn prepare_pm_batch_retry(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        expected_latest_by_ref: &[(String, String)],
        new_slices: Vec<NewPmSwarmSlice>,
        validate: impl FnOnce(&[PmSwarmSlice], bool) -> Result<(), DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).prepare_pm_batch_retry(
            PmBatchRetryArgs {
                project_id,
                plan_id,
                plan_sha,
                expected_latest_by_ref,
                new_slices,
            },
            validate_pinned_provider,
            validate,
        )
    }

    pub fn create_pm_swarm_slice(&self, input: NewPmSwarmSlice) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).create_pm_swarm_slice(input, validate_pinned_provider)
    }

    pub fn create_pm_plan_with_scoped_slices(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        body_json: &str,
        slices: Vec<NewPmSwarmSlice>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).create_pm_plan_with_scoped_slices(
            project_id,
            plan_id,
            plan_sha,
            body_json,
            slices,
            validate_pinned_provider,
        )
    }

    pub fn transition_pm_swarm_slice(
        &self,
        slice_id: &str,
        from: SliceState,
        to: SliceState,
    ) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).transition_pm_swarm_slice(slice_id, from, to)
    }

    pub fn requeue_pm_slice_after_pause(&self, slice_id: &str) -> Result<bool, DbError> {
        SessionsDb(&self.handle).requeue_pm_slice_after_pause(slice_id)
    }

    pub fn claim_pm_swarm_slice_slot(&self, slice_id: &str) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).claim_pm_swarm_slice_slot(slice_id)
    }

    pub fn claim_pm_swarm_single_slice_slot(
        &self,
        slice_id: &str,
        user_turn_id: &str,
    ) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).claim_pm_swarm_single_slice_slot(slice_id, user_turn_id)
    }

    pub fn count_pm_user_turn_slots(&self, user_turn_id: &str) -> Result<i64, DbError> {
        SessionsDb(&self.handle).count_pm_user_turn_slots(user_turn_id)
    }

    pub fn recheck_estop_epoch(&self, expected: i64) -> Result<(), DbError> {
        SessionsDb(&self.handle).recheck_estop_epoch(expected)
    }

    pub fn get_pm_swarm_slice_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Option<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).get_pm_swarm_slice_by_request_id(request_id)
    }

    pub fn create_pm_swarm_note(
        &self,
        project_id: &str,
        body_json: &str,
    ) -> Result<PmSwarmNote, DbError> {
        SessionsDb(&self.handle).create_pm_swarm_note(project_id, body_json)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_pm_swarm_notes(&self, project_id: &str) -> Result<Vec<PmSwarmNote>, DbError> {
        SessionsDb(&self.handle).list_pm_swarm_notes(project_id)
    }

    pub fn record_pm_swarm_slice_run(
        &self,
        slice_id: &str,
        af_run_id: &str,
    ) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).record_pm_swarm_slice_run(slice_id, af_run_id)
    }

    pub fn recover_pm_swarm_slices_on_restart(&self) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).recover_pm_swarm_slices_on_restart()
    }
}
