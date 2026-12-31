pub(crate) use af_desk_db_access::personal_safety::disable_feature_state_on_conn;
pub use af_desk_db_access::personal_safety::{
    BootFeatureVerdict, PersonalSafetyResolution, PersonalSafetyStop, PersonalViolation,
    ReleaseEvidence, ResolvedRecoveryEvidence, ResolvedStopEvidence, SafetyAccessVerdict,
    SafetyPolicyBlock, is_safety_error, observed_violation, reply_style_unavailable,
};
#[cfg(test)]
pub(crate) use af_desk_db_access::personal_safety::{
    Definition, INSTALLED, STATE, STOPS, duplicate_execution_for_test,
    without_new_examples_for_test,
};

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

fn append_guarded_personal_reply_style_event_on_conn(
    tx: &rusqlite::Connection,
    data_dir: &std::path::Path,
    enabled: bool,
) -> Result<(serde_json::Value, serde_json::Value), crate::DbError> {
    #[derive(serde::Serialize)]
    struct SettingsUpdated<'a> {
        settings: &'a serde_json::Value,
    }
    let origin = crate::write::ensure_limit_resume_settings_write_allowed_on_conn(tx)?;
    let mut current = crate::write::try_read_persisted_settings_json_on_conn(tx, data_dir)?;
    crate::write::merge_settings_value(
        &mut current,
        &serde_json::json!({ "personalAssist": { "replyStyleEnabled": enabled } }),
    );
    af_desk_db_base::write::ensure_limit_resume_policy_for_initial_seed_on_tx(
        tx,
        &mut current,
        af_desk_db_core::now_millis(),
    )?;
    let policy = crate::settings::resolve_sessions_limit_policy(&current, origin);
    let projected =
        crate::settings::project_settings_for_read_with_reply_style_and_limit_resume_policy(
            &current, enabled, policy,
        );
    af_desk_db_core::append_serialized_event_on_conn(
        tx,
        None,
        "settings.updated",
        &SettingsUpdated {
            settings: &projected,
        },
    )?;
    Ok((current, projected))
}

impl DeskDb {
    pub fn disable_personal_feature_state_only(&self) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).disable_personal_feature_state_only()
    }

    pub fn set_personal_feature_disabled(
        &self,
        data_dir: Option<&std::path::Path>,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).set_personal_feature_disabled(
            data_dir,
            append_guarded_personal_reply_style_event_on_conn,
            crate::write::write_settings_file_best_effort,
        )
    }

    pub fn consume_personal_boot_state(
        &self,
        data_dir: &std::path::Path,
        evidence: Option<&ReleaseEvidence>,
        session: &str,
    ) -> Result<BootFeatureVerdict, crate::DbError> {
        AccessDb(&self.handle).consume_personal_boot_state(
            self.personal_boot_cleanup_done(),
            data_dir,
            evidence,
            session,
            append_guarded_personal_reply_style_event_on_conn,
            crate::write::write_settings_file_best_effort,
        )
    }

    pub fn mark_personal_clean_shutdown(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
        armed: bool,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).mark_personal_clean_shutdown(
            deployment_id,
            deployment_revision,
            session,
            armed,
        )
    }

    pub fn probe_personal_safety_boot(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
    ) -> Result<SafetyAccessVerdict, crate::DbError> {
        AccessDb(&self.handle).probe_personal_safety_boot(deployment_id, deployment_revision)
    }

    pub fn arm_personal_safety_with_revision(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
    ) -> Result<SafetyAccessVerdict, crate::DbError> {
        AccessDb(&self.handle).arm_personal_safety_with_revision(
            deployment_id,
            deployment_revision,
            session,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn arm_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).arm_personal_safety(deployment_id, session)
    }

    pub fn require_armed_personal_safety_with_revision(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).require_armed_personal_safety_with_revision(
            deployment_id,
            deployment_revision,
            session,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn require_armed_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).require_armed_personal_safety(deployment_id, session)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn owns_personal_safety_marker(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).owns_personal_safety_marker(deployment_id, session)
    }

    pub fn cleanup_personal_safety_work(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).cleanup_personal_safety_work(deployment_id, session)
    }

    pub fn disarm_personal_safety_with_revision(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).disarm_personal_safety_with_revision(
            deployment_id,
            deployment_revision,
            session,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn disarm_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).disarm_personal_safety(deployment_id, session)
    }

    pub fn enable_personal_reply_style(
        &self,
        data_dir: &std::path::Path,
        evidence: &ReleaseEvidence,
        session: &str,
    ) -> Result<serde_json::Value, crate::DbError> {
        AccessDb(&self.handle).enable_personal_reply_style(
            self.personal_boot_cleanup_done(),
            data_dir,
            evidence,
            session,
            append_guarded_personal_reply_style_event_on_conn,
            crate::write::write_settings_file_best_effort,
        )
    }

    pub fn record_personal_safety_stop(
        &self,
        deployment_id: &str,
        violation: PersonalViolation,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).record_personal_safety_stop(deployment_id, violation)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn personal_safety_stops(&self) -> Result<Vec<PersonalSafetyStop>, crate::DbError> {
        AccessDb(&self.handle).personal_safety_stops()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn personal_safety_resolutions(
        &self,
    ) -> Result<Vec<PersonalSafetyResolution>, crate::DbError> {
        AccessDb(&self.handle).personal_safety_resolutions()
    }
}
