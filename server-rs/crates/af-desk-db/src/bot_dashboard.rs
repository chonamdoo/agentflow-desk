use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_dashboard::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn get_bot_dashboard_at(&self, bot_id: &str, now_ms: i64) -> Result<Value, DbError> {
        self.bots().get_bot_dashboard_at(bot_id, now_ms)
    }

    pub fn preview_bot_dashboard_layout(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.bots().preview_bot_dashboard_layout(bot_id, body)
    }

    pub fn confirm_bot_dashboard_layout(
        &self,
        bot_id: &str,
        body: &Value,
        actor_kind: &str,
        actor_label: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .confirm_bot_dashboard_layout(bot_id, body, actor_kind, actor_label)
    }

    pub fn record_bot_dashboard_metrics(
        &self,
        bot_id: &str,
        body: &Value,
        now_ms: i64,
    ) -> Result<Value, DbError> {
        self.bots()
            .record_bot_dashboard_metrics(bot_id, body, now_ms)
    }

    pub fn upsert_bot_dashboard_decisions(
        &self,
        bot_id: &str,
        body: &Value,
        actor_kind: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .upsert_bot_dashboard_decisions(bot_id, body, actor_kind)
    }

    pub fn delete_bot_dashboard(&self, bot_id: &str) -> Result<Value, DbError> {
        self.bots().delete_bot_dashboard(bot_id)
    }

    pub fn restore_bot_dashboard(&self, bot_id: &str) -> Result<Value, DbError> {
        self.bots().restore_bot_dashboard(bot_id)
    }

    pub fn revoke_bot_dashboard(&self, bot_id: &str) -> Result<Value, DbError> {
        self.bots().revoke_bot_dashboard(bot_id)
    }
}
