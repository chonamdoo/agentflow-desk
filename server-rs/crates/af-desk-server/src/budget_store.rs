use std::fs;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_desk_db::settings::{SettingsWriter, read_usage_settings_json};
use af_desk_db::write::write_json_atomic;
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

use crate::routes_batch2::Batch2State;

const USAGE_SETTINGS_FILE: &str = "usage-settings.json";

static ONE_SAVE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub(crate) fn one_save_at_a_time() -> MutexGuard<'static, ()> {
    ONE_SAVE_AT_A_TIME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn save_usage_settings(
    db: &DeskDb,
    b2: &Batch2State,
    data_dir: &Path,
    saved: &Value,
) -> Result<(), DbError> {
    write_json_atomic(&data_dir.join(USAGE_SETTINGS_FILE), saved)?;
    let budgets = &saved["budgets"];
    if budgets.is_array() && read_usage_settings_json(data_dir)["budgets"] != *budgets {
        crate::personal_access::change_owner_settings(
            db,
            b2,
            data_dir,
            &json!({ "usage": { "budgets": budgets } }),
            SettingsWriter::Other,
        )?;
    }
    Ok(())
}

pub(crate) fn follow_settings_budgets(data_dir: &Path, budgets: &Value) -> Result<(), DbError> {
    if read_usage_settings_json(data_dir)["budgets"] == *budgets {
        return Ok(());
    }
    let path = data_dir.join(USAGE_SETTINGS_FILE);
    let mut usage: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
    if let Some(fields) = usage.as_object_mut() {
        fields.insert("budgets".to_string(), budgets.clone());
    }
    write_json_atomic(&path, &usage)
}
