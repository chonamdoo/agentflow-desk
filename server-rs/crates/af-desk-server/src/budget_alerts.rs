use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use af_desk_db::budget_periods::BudgetPeriods;
use af_desk_db::settings::read_usage_settings_json;
use af_desk_db::{DbError, DeskDb};
use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::blocking_db::run_db;
use crate::features::read_api::registry::Registry;
use crate::timezone::budget_periods;

static ONE_CHECK_AT_A_TIME: Mutex<()> = Mutex::new(());

pub(crate) async fn check(db: &Arc<DeskDb>) {
    if let Err(err) = run_db(db, check_now).await {
        eprintln!("Failed to file budget alerts: {err}");
    }
}

fn check_now(db: &DeskDb) -> Result<usize, DbError> {
    let Some(dir) = db.data_dir().map(Path::to_path_buf) else {
        return Ok(0);
    };
    let _held = ONE_CHECK_AT_A_TIME
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let periods = budget_periods_in(&dir, Utc::now())?;
    db.raise_budget_alerts(&dir, &periods, &budget_storage_ids(db, &dir)?)
}

pub(crate) fn budget_storage_ids(
    db: &DeskDb,
    data_dir: &Path,
) -> Result<HashMap<String, String>, DbError> {
    let settings = read_usage_settings_json(data_dir);
    let names_a_project = settings["budgets"].as_array().is_some_and(|budgets| {
        budgets.iter().any(|budget| {
            budget["projectId"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty())
        })
    });
    if !names_a_project {
        return Ok(HashMap::new());
    }
    Ok(Registry::aliases(db)?.storage_ids().clone())
}

pub(crate) fn budget_periods_in(
    data_dir: &Path,
    now: DateTime<Utc>,
) -> Result<BudgetPeriods, DbError> {
    let settings = read_usage_settings_json(data_dir);
    budget_periods(settings.get("timezone").and_then(Value::as_str), now)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use af_desk_db::write_usage::RecordTurnUsageInput;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_check_that_waited_uses_the_budgets_saved_meanwhile() {
        let dir =
            std::env::temp_dir().join(format!("af-budget-check-{}", af_desk_db::write::new_uuid()));
        fs::create_dir_all(&dir).expect("temp dir");
        let db = Arc::new(
            DeskDb::open(
                &dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("db"),
        );
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s1".to_string(),
            turn_id: "t1".to_string(),
            thread_id: "root".to_string(),
            provider: "never-seen-provider".to_string(),
            model: "m".to_string(),
            input_tokens: 1,
            reported_cost_usd: Some(12.0),
            ..Default::default()
        })
        .expect("usage");
        let save = |budgets: Value| {
            fs::write(
                dir.join("usage-settings.json"),
                json!({ "budgets": budgets }).to_string(),
            )
            .expect("usage settings");
        };
        let budgets = json!([{
            "id": "b", "projectId": null, "period": "monthly",
            "limitUsd": 10.0, "warnAtPercent": 80, "enabled": true
        }]);
        for (before, meanwhile, open) in [
            (json!([]), budgets.clone(), 1),
            (budgets.clone(), json!([]), 0),
        ] {
            save(before);
            let held = ONE_CHECK_AT_A_TIME
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let waiting = std::thread::spawn({
                let db = Arc::clone(&db);
                move || check_now(&db)
            });
            std::thread::sleep(Duration::from_millis(200));
            save(meanwhile);
            drop(held);
            waiting.join().expect("check").expect("budget alerts");
            let items = db.list_inbox(Some("open"), None, 10).expect("inbox");
            assert_eq!(items.len(), open, "{items:?}");
        }
        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }
}
