pub use af_desk_db_delivery::qa_oncall_repro::*;
use serde_json::Value;
use std::collections::HashMap;

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    pub fn dispatch_oncall_repro_attempt(
        &self,
        dispatch: &OncallReproDispatch,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).dispatch_oncall_repro_attempt(dispatch)
    }

    pub fn oncall_repro_bindings(&self) -> Result<HashMap<String, Value>, crate::DbError> {
        DeliveryDb(&self.handle).oncall_repro_bindings()
    }

    pub fn close_oncall_repro_request(
        &self,
        plan_id: &str,
    ) -> Result<Option<Value>, crate::DbError> {
        DeliveryDb(&self.handle).close_oncall_repro_request(plan_id)
    }
}
