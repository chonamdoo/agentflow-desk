use af_desk_db_base::BaseDb;
pub use af_desk_db_base::mobile_push::{
    ApprovalPushSummary, MAX_MOBILE_PUSH_TOKEN_LEN, MobilePushQuietHours, MobilePushTokenRecord,
};

use crate::migrate::{DbError, DeskDb};

impl DeskDb {
    pub fn upsert_mobile_push_token(
        &self,
        device_id: &str,
        platform: &str,
        token: &str,
    ) -> Result<MobilePushTokenRecord, DbError> {
        BaseDb(&self.handle).upsert_mobile_push_token(device_id, platform, token)
    }

    pub fn upsert_mobile_push_token_with_quiet_hours(
        &self,
        device_id: &str,
        platform: &str,
        token: &str,
        quiet_hours: Option<MobilePushQuietHours>,
    ) -> Result<MobilePushTokenRecord, DbError> {
        BaseDb(&self.handle).upsert_mobile_push_token_with_quiet_hours(
            device_id,
            platform,
            token,
            quiet_hours,
        )
    }

    pub fn delete_mobile_push_token(&self, device_id: &str) -> Result<bool, DbError> {
        BaseDb(&self.handle).delete_mobile_push_token(device_id)
    }

    pub fn delete_mobile_push_token_entry(
        &self,
        device_id: &str,
        platform: &str,
        token: &str,
    ) -> Result<bool, DbError> {
        BaseDb(&self.handle).delete_mobile_push_token_entry(device_id, platform, token)
    }

    pub fn list_mobile_push_tokens(&self) -> Result<Vec<MobilePushTokenRecord>, DbError> {
        BaseDb(&self.handle).list_mobile_push_tokens()
    }

    pub fn get_approval_push_summary(
        &self,
        approval_id: &str,
    ) -> Result<Option<ApprovalPushSummary>, DbError> {
        BaseDb(&self.handle).get_approval_push_summary(approval_id)
    }
}
