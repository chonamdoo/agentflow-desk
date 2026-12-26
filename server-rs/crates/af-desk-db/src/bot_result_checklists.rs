use af_desk_db_core::DbError;

pub use af_desk_db_bots::bot_result_checklists::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn get_bot_result_checklist(
        &self,
        bot_id: &str,
        block_id: &str,
    ) -> Result<BotResultChecklistResponse, DbError> {
        self.bots().get_bot_result_checklist(bot_id, block_id)
    }

    pub fn upsert_bot_result_checklist_item(
        &self,
        input: UpsertBotResultChecklistItemInput<'_>,
    ) -> Result<BotResultChecklistResponse, DbError> {
        self.bots().upsert_bot_result_checklist_item(input)
    }
}
