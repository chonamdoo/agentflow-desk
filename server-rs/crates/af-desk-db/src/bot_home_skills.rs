use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_home_skills::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn detect_skill_promotion_candidates(
        &self,
        bot_id: &str,
        min_distinct_runs: usize,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .detect_skill_promotion_candidates(bot_id, min_distinct_runs)
    }

    pub fn promote_staged_bot_skill(&self, bot_id: &str, input: &Value) -> Result<Value, DbError> {
        self.bots().promote_staged_bot_skill(bot_id, input)
    }

    pub fn activate_bot_skill_for_session(
        &self,
        input: &ActivateBotSkillForSessionInput<'_>,
    ) -> Result<SkillActivation, DbError> {
        self.bots().activate_bot_skill_for_session(input)
    }

    pub fn materialize_bot_home_views(
        &self,
        bot_id: &str,
        bots_root: &Path,
        session_dir: Option<&Path>,
        approved_skill_sources: &BTreeMap<String, PathBuf>,
    ) -> Result<Value, DbError> {
        let mut deduper = crate::bot_turn_context::MemoryDeduperAdapter::new(&[]);
        self.bots().materialize_bot_home_views(
            bot_id,
            bots_root,
            session_dir,
            approved_skill_sources,
            &mut deduper,
        )
    }
}
