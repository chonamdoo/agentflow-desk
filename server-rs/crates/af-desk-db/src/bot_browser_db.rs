use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_browser_db::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn has_verified_public_web_read_site(&self) -> Result<bool, DbError> {
        self.bots().has_verified_public_web_read_site()
    }

    pub fn has_verified_web_handoff_site(&self) -> Result<bool, DbError> {
        self.bots().has_verified_web_handoff_site()
    }

    pub fn bot_browser_policy(&self, bot_id: &str) -> Result<BotBrowserDbPolicy, DbError> {
        self.bots().bot_browser_policy(bot_id)
    }

    pub fn get_bot_browser_run_wall_state(
        &self,
        bot_id: &str,
        run_id: &str,
    ) -> Result<BotRunWallState, DbError> {
        self.bots().get_bot_browser_run_wall_state(bot_id, run_id)
    }

    pub fn pause_bot_run_for_human_wall(
        &self,
        bot_id: &str,
        run_id: &str,
        wall_kind: &str,
        signal: &str,
        url: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .pause_bot_run_for_human_wall(bot_id, run_id, wall_kind, signal, url)
    }

    pub fn resolve_bot_run_human_wall(
        &self,
        bot_id: &str,
        run_id: Option<&str>,
        target_state: &str,
        action: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .resolve_bot_run_human_wall(bot_id, run_id, target_state, action)
    }
}
