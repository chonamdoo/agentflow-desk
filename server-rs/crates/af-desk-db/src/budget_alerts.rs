use std::collections::HashMap;
use std::path::Path;

pub use af_desk_db_usage::budget_alerts::*;

use crate::budget_periods::BudgetPeriods;
use crate::migrate::{DbError, DeskDb};
use crate::read::get_inbox_item_on_conn;

impl DeskDb {
    pub fn raise_budget_alerts(
        &self,
        data_dir: &Path,
        periods: &BudgetPeriods,
        storage_ids: &HashMap<String, String>,
    ) -> Result<usize, DbError> {
        let statuses = self
            .usage_budgets_in(Some(data_dir), periods, storage_ids)?
            .budgets;
        raise_budget_alerts_on_handle(&self.handle, &statuses, storage_ids, get_inbox_item_on_conn)
    }
}
