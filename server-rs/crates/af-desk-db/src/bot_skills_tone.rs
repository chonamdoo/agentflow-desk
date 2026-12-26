use std::path::Path;

use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_skills_tone::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn get_bot_tone_file(&self, bot_id: &str) -> Result<Option<BotToneFile>, DbError> {
        self.bots().get_bot_tone_file(bot_id)
    }

    pub fn set_bot_tone_file(
        &self,
        bot_id: &str,
        file_name: &str,
        content: &str,
    ) -> Result<BotToneFile, DbError> {
        self.bots().set_bot_tone_file(bot_id, file_name, content)
    }

    pub fn delete_bot_tone_file(&self, bot_id: &str) -> Result<bool, DbError> {
        self.bots().delete_bot_tone_file(bot_id)
    }

    pub fn get_bot_effective_instructions_md(
        &self,
        bot_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.bots().get_bot_effective_instructions_md(bot_id)
    }

    pub fn install_imported_bot_skill(
        &self,
        bot_id: &str,
        bots_root: &Path,
        input: ImportBotSkillInput,
    ) -> Result<Value, DbError> {
        self.bots()
            .install_imported_bot_skill(bot_id, bots_root, input)
    }

    pub fn unpin_bot_skill(&self, bot_id: &str, skill_id: &str) -> Result<Value, DbError> {
        self.bots().unpin_bot_skill(bot_id, skill_id)
    }
}
