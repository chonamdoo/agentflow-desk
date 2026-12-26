use std::path::Path;

use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::skill_release::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn install_bot_skill_release(
        &self,
        bot_id: &str,
        bots_root: &Path,
        release_id: &str,
        version: &str,
        expected_tree_sha256: &str,
    ) -> Result<Value, DbError> {
        self.bots().install_bot_skill_release(
            bot_id,
            bots_root,
            release_id,
            version,
            expected_tree_sha256,
        )
    }

    pub fn resolve_pinned_bot_skill_for_turn(
        &self,
        bot_id: &str,
        bots_root: &Path,
        requested_skill: &str,
    ) -> Result<ResolvedBotSkill, DbError> {
        self.bots()
            .resolve_pinned_bot_skill_for_turn(bot_id, bots_root, requested_skill)
    }
}
