use crate::factory::FactoryItemStateRow;
pub use af_desk_db_delivery::post_merge_watch::*;
use af_factory_core::{ItemEvent, WatchOutcome};

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    pub fn apply_item_events(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        first: &ItemEvent,
        second: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, crate::DbError> {
        DeliveryDb(&self.handle).apply_item_events(
            project_id,
            item_id,
            expected_rev,
            first,
            second,
            at,
        )
    }

    pub fn record_post_merge_failure(
        &self,
        expected_rev: i64,
        outcome: &WatchOutcome,
        notice: &crate::factory::FactoryInboxNoticeInput<'_>,
        at: &str,
    ) -> Result<Option<PostMergeFailure>, crate::DbError> {
        DeliveryDb(&self.handle).record_post_merge_failure(
            expected_rev,
            outcome,
            notice,
            at,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn record_revert_call(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        resume_seq: u64,
        at: &str,
    ) -> Result<Option<FactoryItemStateRow>, crate::DbError> {
        DeliveryDb(&self.handle).record_revert_call(
            project_id,
            item_id,
            expected_rev,
            resume_seq,
            at,
        )
    }

    pub fn record_post_merge_event(
        &self,
        expected_rev: i64,
        event: &af_factory_core::ItemEvent,
        notice: &crate::factory::FactoryInboxNoticeInput<'_>,
        at: &str,
    ) -> Result<crate::factory::FactoryItemStateRow, crate::DbError> {
        DeliveryDb(&self.handle).record_post_merge_event(
            expected_rev,
            event,
            notice,
            at,
            crate::read::get_inbox_item_on_conn,
        )
    }
}
