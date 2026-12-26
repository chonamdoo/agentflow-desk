pub use af_desk_db_access::telegram_receive::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn begin_telegram_receive(
        &self,
        connector_id: &str,
        account: &str,
        now_ms: i64,
    ) -> Result<Option<TelegramReceiveStep>, crate::DbError> {
        AccessDb(&self.handle).begin_telegram_receive(connector_id, account, now_ms)
    }

    pub fn finish_telegram_receive_start(
        &self,
        connector_id: &str,
        at_ms: i64,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).finish_telegram_receive_start(connector_id, at_ms)
    }
}
