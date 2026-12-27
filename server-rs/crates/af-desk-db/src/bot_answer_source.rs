use af_desk_db_core::DbError;

pub use af_desk_db_bots::bot_answer_source::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn bot_route_step_selection(
        &self,
        bot_id: &str,
        routine_key: &str,
        slot: &str,
    ) -> Result<Option<BotAnswerSelection>, DbError> {
        self.bots()
            .bot_route_step_selection(bot_id, routine_key, slot)
    }

    pub fn bot_answer_selection(&self, bot_id: &str) -> Result<BotAnswerSelection, DbError> {
        self.bots().bot_answer_selection(bot_id)
    }

    pub fn write_bot_binding_switch(
        &self,
        input: &BotBindingSwitch<'_>,
        mode: BindingWriteMode,
    ) -> Result<Vec<BotAnswerChange>, DbError> {
        self.bots().write_bot_binding_switch(input, mode)
    }
}
