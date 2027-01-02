pub use af_desk_db_usage::decision_metrics::*;

use crate::migrate::{DbError, DeskDb};

impl DeskDb {
    pub fn insert_decision_card_metrics(
        &self,
        row: &DecisionCardMetricsRow,
    ) -> Result<bool, DbError> {
        self.handle.insert_decision_card_metrics(row)
    }

    pub fn record_decision_card_selection(
        &self,
        card_key: &str,
        selected_at: i64,
        selected_index: Option<i64>,
        selected_is_recommended: Option<bool>,
    ) -> Result<bool, DbError> {
        self.handle.record_decision_card_selection(
            card_key,
            selected_at,
            selected_index,
            selected_is_recommended,
        )
    }

    pub fn latest_unreverted_selected_decision_card(
        &self,
        card_keys: &[String],
    ) -> Result<Option<String>, DbError> {
        self.handle
            .latest_unreverted_selected_decision_card(card_keys)
    }

    pub fn record_decision_card_revert(
        &self,
        card_key: &str,
        reverted_at: i64,
    ) -> Result<bool, DbError> {
        self.handle
            .record_decision_card_revert(card_key, reverted_at)
    }

    pub fn decision_metrics_summary(
        &self,
        since_ms: Option<i64>,
        surface: Option<&str>,
    ) -> Result<DecisionMetricsSummary, DbError> {
        self.handle.decision_metrics_summary(since_ms, surface)
    }
}
