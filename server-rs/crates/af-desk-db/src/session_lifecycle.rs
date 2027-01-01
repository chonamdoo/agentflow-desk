use crate::migrate::DeskDb;
use crate::settings::{
    DefaultProviderKind, default_settings_json, read_settings_json,
    resolve_default_provider_for_kind,
};
use af_desk_db_core::DbError;
use af_desk_db_core::UsageInitiatorKind;
use af_desk_db_core::models::SessionRecord;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_lifecycle::*;
use serde_json::Value;

impl DeskDb {
    fn default_triage_provider(&self) -> String {
        let settings = self
            .data_dir()
            .map(read_settings_json)
            .unwrap_or_else(default_settings_json);
        resolve_default_provider_for_kind(DefaultProviderKind::Bot, &settings)
    }

    pub fn report_triage_ready(
        &self,
        project_id: &str,
        issue_number: i64,
        title: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(Value, i64), DbError> {
        let default_provider = self.default_triage_provider();
        SessionsDb(&self.handle).report_triage_ready(
            project_id,
            issue_number,
            title,
            body,
            initiator,
            TriageDeps {
                create_session: crate::write_sessions::create_session_on_conn,
                get_inbox: crate::read::get_inbox_item_on_conn,
                default_provider,
            },
        )
    }

    pub fn accept_triage_inbox_item(
        &self,
        item_id: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(Value, i64), DbError> {
        let default_provider = self.default_triage_provider();
        SessionsDb(&self.handle).accept_triage_inbox_item(
            item_id,
            body,
            initiator,
            TriageDeps {
                create_session: crate::write_sessions::create_session_on_conn,
                get_inbox: crate::read::get_inbox_item_on_conn,
                default_provider,
            },
        )
    }

    pub fn decline_triage_inbox_item(
        &self,
        item_id: &str,
        body: &Value,
    ) -> Result<(Value, i64), DbError> {
        SessionsDb(&self.handle).decline_triage_inbox_item(
            item_id,
            body,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn apply_runner_session_lifecycle_event(
        &self,
        event_kind: &str,
        msg: &Value,
    ) -> Result<Option<(SessionRecord, i64)>, DbError> {
        SessionsDb(&self.handle).apply_runner_session_lifecycle_event(
            event_kind,
            msg,
            crate::read::get_inbox_item_on_conn,
        )
    }
}
