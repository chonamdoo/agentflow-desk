use af_desk_db_core::DbError;

pub use af_desk_db_bots::skill_script_approvals::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn skill_script_approval_bot_id(
        &self,
        approval_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.bots().skill_script_approval_bot_id(approval_id)
    }
}
