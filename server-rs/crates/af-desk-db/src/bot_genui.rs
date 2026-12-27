use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_genui::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn create_bot_genui_block(&self, bot_id: &str, block: &Value) -> Result<Value, DbError> {
        self.bots().create_bot_genui_block(bot_id, block)
    }

    pub fn create_bot_genui_block_with_estop_epoch(
        &self,
        bot_id: &str,
        block: &Value,
        expected_estop_epoch: i64,
    ) -> Result<Value, DbError> {
        self.bots()
            .create_bot_genui_block_with_estop_epoch(bot_id, block, expected_estop_epoch)
    }

    pub fn get_bot_genui_block(
        &self,
        bot_id: &str,
        block_id: &str,
    ) -> Result<Option<Value>, DbError> {
        self.bots().get_bot_genui_block(bot_id, block_id)
    }

    pub fn list_bot_genui_blocks(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_genui_blocks(bot_id)
    }

    pub fn update_open_bot_genui_block_with<F>(
        &self,
        bot_id: &str,
        block_id: &str,
        f: F,
    ) -> Result<Value, DbError>
    where
        F: FnOnce(&mut Value) -> bool,
    {
        self.bots()
            .update_open_bot_genui_block_with(bot_id, block_id, f)
    }

    pub fn submit_bot_genui_block(
        &self,
        bot_id: &str,
        block_id: &str,
        values: &Value,
        actor: &str,
    ) -> Result<BotGenUiSubmitRecord, DbError> {
        self.bots()
            .submit_bot_genui_block(bot_id, block_id, values, actor)
    }

    pub fn consume_genui_submission_for_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<BotGenUiDeliveryRecord>, DbError> {
        self.bots()
            .consume_genui_submission_for_approval(bot_id, approval_id)
    }

    pub fn mark_genui_submission_cancelled_for_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .mark_genui_submission_cancelled_for_approval(bot_id, approval_id)
    }
}
