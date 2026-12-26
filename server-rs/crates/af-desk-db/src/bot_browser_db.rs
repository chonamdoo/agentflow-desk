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
        wall: BotHumanWallDetails<'_>,
    ) -> Result<Value, DbError> {
        self.bots()
            .pause_bot_run_for_human_wall(bot_id, run_id, wall)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::now_millis;
    use rusqlite::params;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn pause_bot_run_for_human_wall_persists_ios_alert_fields() {
        let root =
            std::env::temp_dir().join(format!("af-db-wall-payload-{}", crate::write::new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        let migrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/migrations");
        let db = DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations)).expect("db");
        let bot = db
            .create_bot(&json!({ "displayName": "Wall Bot", "role": "researcher" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        let run_id = "run-wall-1";
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, \
                 authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                 VALUES (?1, ?2, 'browser_ops', 'chain-1', NULL, 'owner', 0, 1, 1, 'RUNNING', 1000, ?3, ?3)",
                params![run_id, bot_id, now],
            )?;
            Ok(())
        })
        .expect("insert bot run");

        db.pause_bot_run_for_human_wall(
            &bot_id,
            run_id,
            BotHumanWallDetails {
                wall_kind: "sign_in",
                signal: "dom:password-field",
                url: "https://login.example.com/auth",
                origin: "https://login.example.com",
                site_etld1: "example.com",
                message: "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
            },
        )
        .expect("pause run");

        let events = db
            .list_bot_run_events_in_range(&bot_id, 0, i64::MAX, 10)
            .expect("list events");
        let wall_ev = events
            .iter()
            .find(|ev| ev.event_type == "bot.browser.wall")
            .expect("bot.browser.wall event");
        assert_eq!(wall_ev.payload["origin"], "https://login.example.com");
        assert_eq!(wall_ev.payload["siteEtld1"], "example.com");
        assert_eq!(
            wall_ev.payload["message"],
            "Sign-in gate detected; run paused in WAITING_HUMAN_WALL"
        );
        assert!(
            wall_ev.payload["at"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "expected non-empty ISO timestamp in at: {}",
            wall_ev.payload
        );
        let _ = fs::remove_dir_all(&root);
    }
}
