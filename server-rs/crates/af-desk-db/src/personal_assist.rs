pub use af_desk_db_access::personal_assist::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn personal_assist_ready(&self) -> bool {
        self.personal_assist_ready
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_personal_assist_signal(
        &self,

        account_id: &str,
        request_id: &str,
        task_kind: &str,
        outcome: &str,
        completed_at_ms: i64,
        received_at_ms: i64,
    ) -> Result<SignalRecord, crate::DbError> {
        AccessDb(&self.handle).record_personal_assist_signal(
            self.personal_assist_ready,
            account_id,
            request_id,
            task_kind,
            outcome,
            (completed_at_ms, received_at_ms),
        )
    }

    pub fn evaluate_and_claim_reply_style(
        &self,

        account_id: &str,
        device_id: &str,
        request_id: &str,
        now_ms: i64,
    ) -> Result<SuggestionDecision, crate::DbError> {
        AccessDb(&self.handle).evaluate_and_claim_reply_style(
            self.personal_assist_ready,
            account_id,
            device_id,
            request_id,
            now_ms,
        )
    }

    pub fn mark_personal_assist_suggestion_shown(
        &self,

        account_id: &str,
        suggestion_id: &str,
        device_id: &str,
        now_ms: i64,
    ) -> Result<Suggestion, crate::DbError> {
        AccessDb(&self.handle).mark_personal_assist_suggestion_shown(
            self.personal_assist_ready,
            account_id,
            suggestion_id,
            device_id,
            now_ms,
        )
    }

    pub fn record_personal_assist_feedback(
        &self,

        account_id: &str,
        suggestion_id: &str,
        device_id: &str,
        action: FeedbackAction,
        now_ms: i64,
    ) -> Result<FeaturePrefs, crate::DbError> {
        AccessDb(&self.handle).record_personal_assist_feedback(
            self.personal_assist_ready,
            account_id,
            suggestion_id,
            device_id,
            action,
            now_ms,
        )
    }

    pub fn opt_in_personal_assist_reply_style(
        &self,

        account_id: &str,
        now_ms: i64,
    ) -> Result<FeaturePrefs, crate::DbError> {
        AccessDb(&self.handle).opt_in_personal_assist_reply_style(
            self.personal_assist_ready,
            account_id,
            now_ms,
        )
    }

    pub fn personal_assist_reply_style_prefs(
        &self,

        account_id: &str,
    ) -> Result<FeaturePrefs, crate::DbError> {
        AccessDb(&self.handle)
            .personal_assist_reply_style_prefs(self.personal_assist_ready, account_id)
    }

    pub fn add_personal_style_example(
        &self,

        account_id: &str,
        text: &str,
        now_ms: i64,
    ) -> Result<StyleExample, crate::DbError> {
        AccessDb(&self.handle).add_personal_style_example(
            self.personal_assist_ready,
            account_id,
            text,
            now_ms,
        )
    }

    pub fn list_personal_style_examples(
        &self,

        account_id: &str,
    ) -> Result<Vec<StyleExample>, crate::DbError> {
        AccessDb(&self.handle).list_personal_style_examples(self.personal_assist_ready, account_id)
    }

    pub fn delete_personal_style_example(
        &self,

        account_id: &str,
        example_id: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).delete_personal_style_example(
            self.personal_assist_ready,
            account_id,
            example_id,
        )
    }

    pub fn revoke_personal_style(
        &self,

        account_id: &str,
        now_ms: i64,
    ) -> Result<usize, crate::DbError> {
        AccessDb(&self.handle).revoke_personal_style(self.personal_assist_ready, account_id, now_ms)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn personal_style_prompt_examples(
        &self,

        account_id: &str,
    ) -> Result<Option<Vec<String>>, crate::DbError> {
        AccessDb(&self.handle)
            .personal_style_prompt_examples(self.personal_assist_ready, account_id)
    }
}
