pub use af_desk_db_sessions::pm_swarm::coordination::*;

#[cfg(any(test, feature = "test-support"))]
mod ops {
    use crate::migrate::DeskDb;
    use af_desk_db_core::DbError;
    use af_desk_db_sessions::SessionsDb;

    use super::{
        ClaimPmCoordinationInput, DispatchPmCoordinationInput, PmCoordinationClaim,
        PmCoordinationClaimOutcome, SettlePmCoordinationInput,
    };

    impl DeskDb {
        pub fn claim_pm_coordination(
            &self,
            input: ClaimPmCoordinationInput,
        ) -> Result<PmCoordinationClaimOutcome, DbError> {
            SessionsDb(&self.handle).claim_pm_coordination(input)
        }

        pub fn mark_pm_coordination_dispatched(
            &self,
            input: DispatchPmCoordinationInput,
        ) -> Result<PmCoordinationClaim, DbError> {
            SessionsDb(&self.handle).mark_pm_coordination_dispatched(input)
        }

        pub fn request_pm_coordination_cancel(
            &self,
            project_id: &str,
            user_turn_id: &str,
            pm_session_id: &str,
            execution_generation: i64,
        ) -> Result<PmCoordinationClaim, DbError> {
            SessionsDb(&self.handle).request_pm_coordination_cancel(
                project_id,
                user_turn_id,
                pm_session_id,
                execution_generation,
            )
        }

        pub fn settle_pm_coordination(
            &self,
            input: SettlePmCoordinationInput,
        ) -> Result<PmCoordinationClaim, DbError> {
            SessionsDb(&self.handle).settle_pm_coordination(input)
        }

        pub fn get_pm_coordination_claim(
            &self,
            project_id: &str,
            user_turn_id: &str,
        ) -> Result<Option<PmCoordinationClaim>, DbError> {
            SessionsDb(&self.handle).get_pm_coordination_claim(project_id, user_turn_id)
        }

        pub fn list_pm_coordination_claims_for_session(
            &self,
            pm_session_id: &str,
        ) -> Result<Vec<PmCoordinationClaim>, DbError> {
            SessionsDb(&self.handle).list_pm_coordination_claims_for_session(pm_session_id)
        }

        pub fn recover_pm_coordination_on_restart(
            &self,
        ) -> Result<Vec<PmCoordinationClaim>, DbError> {
            SessionsDb(&self.handle).recover_pm_coordination_on_restart()
        }
    }
}
