use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use af_desk_db::{DbError, DeskDb};
use chrono::Utc;

use crate::routes_batch1::run_db;
use crate::routes_batch1::usage::{budget_periods_in, budget_storage_ids};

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
