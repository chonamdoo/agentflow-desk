use std::path::Path;
use std::sync::Arc;

use af_desk_db::DeskDb;
use chrono::Utc;

use crate::features::read_api::registry::Registry;
use crate::routes_batch1::run_db;
use crate::routes_batch1::usage::budget_periods_in;

pub(crate) async fn check(db: &Arc<DeskDb>) {
    let result = run_db(db, |db| {
        let Some(dir) = db.data_dir().map(Path::to_path_buf) else {
            return Ok(0);
        };
        let periods = budget_periods_in(&dir, Utc::now())?;
        db.raise_budget_alerts(&dir, &periods, Registry::aliases(db)?.storage_ids())
    })
    .await;
    if let Err(err) = result {
        eprintln!("Failed to file budget alerts: {err}");
    }
}
