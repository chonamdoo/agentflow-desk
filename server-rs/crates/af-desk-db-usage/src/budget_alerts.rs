use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use af_desk_db_core::{
    DbError, DbHandle, InboxItemRecord, append_event_on_conn, now_iso, with_write_tx,
};

const ALERT_BODY: &str = "예산을 알려 드리기만 해요. 실행은 멈추지 않아요. 자세한 금액은 사용량 화면의 예산에서 볼 수 있어요.";

fn alert_marks(budget: &Value) -> Option<[String; 2]> {
    let limit = budget["limitUsd"].as_f64()?;
    let percent = budget["warnAtPercent"].as_i64().unwrap_or(80);
    let usd = |amount: f64| (amount * 10_000.0).round() / 10_000.0;
    let warn_at = limit * percent as f64 / 100.0;
    Some([
        format!("warn@{}", usd(warn_at)),
        format!("exceeded@{}", usd(limit)),
    ])
}

struct BudgetAlert {
    id: String,
    exceeded_id: String,
    budget_id: String,
    project_id: Option<String>,
    headline: String,
    amounts: String,
}

impl BudgetAlert {
    fn from_status(status: &Value, storage_ids: &HashMap<String, String>) -> Option<Self> {
        let budget = &status["budget"];
        let budget_id = budget["id"].as_str().filter(|id| !id.trim().is_empty())?;
        let period_start = status["periodStart"].as_str()?;
        let date = NaiveDate::parse_from_str(period_start, "%Y-%m-%d").ok()?;
        let period = if budget["period"].as_str() == Some("monthly") {
            format!("{}월", date.month())
        } else {
            format!("{}월 {}일", date.month(), date.day())
        };
        let [warn, exceeded] = alert_marks(budget)?;
        let (mark, headline) = match status["state"].as_str()? {
            "exceeded" => (&exceeded, format!("{period} 예산을 다 썼어요")),
            "warning" => {
                let percent = budget["warnAtPercent"].as_i64().unwrap_or(80);
                (&warn, format!("{period} 예산의 {percent}% 이상을 썼어요"))
            }
            _ => return None,
        };
        let spent = status["knownSpentUsd"].as_f64()?;
        let limit = budget["limitUsd"].as_f64()?;
        let mut amounts = format!("${spent:.2} / ${limit:.2}");
        if status["unpricedTurns"]
            .as_u64()
            .is_some_and(|turns| turns > 0)
        {
            amounts.push_str(" · 가격을 모르는 사용량이 더 있어요");
        }
        let key = format!("budget:{budget_id}:{period_start}");
        Some(Self {
            id: format!("{key}:{mark}"),
            exceeded_id: format!("{key}:{exceeded}"),
            budget_id: budget_id.to_string(),
            project_id: budget["projectId"]
                .as_str()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| storage_ids.get(id).map_or(id, String::as_str).to_string()),
            headline,
            amounts,
        })
    }

    fn title(&self, conn: &Connection) -> Result<String, DbError> {
        let scope = match self.project_id.as_deref() {
            None => "전체 프로젝트".to_string(),
            Some(id) => conn
                .query_row("SELECT name FROM projects WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?
                .unwrap_or_else(|| id.to_string()),
        };
        Ok(format!("{} · {scope} · {}", self.headline, self.amounts))
    }

    fn create(
        &self,
        tx: &Connection,
        read_inbox_item: &impl Fn(&Connection, &str) -> Result<InboxItemRecord, DbError>,
    ) -> Result<bool, DbError> {
        let created = tx.execute(
            "INSERT INTO inbox_items (
                id, kind, status, priority, notify, title, body, project_id,
                attempts, created_at, updated_at
             )
             SELECT ?1, 'message', 'open', 'normal', 'needs_you', ?2, ?3, ?4, 1, ?5, ?5
             WHERE NOT EXISTS (SELECT 1 FROM inbox_items WHERE id IN (?1, ?6))",
            params![
                self.id,
                self.title(tx)?,
                ALERT_BODY,
                self.project_id,
                now_iso(),
                self.exceeded_id,
            ],
        )?;
        if created == 0 {
            return Ok(false);
        }
        let item = read_inbox_item(tx, &self.id)?;
        append_event_on_conn(tx, None, "inbox.created", &json!({ "item": item }))?;
        Ok(true)
    }
}

fn open_alerts(conn: &Connection) -> Result<Vec<(String, String)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id FROM inbox_items WHERE id LIKE 'budget:%' AND status = 'open' ORDER BY id",
    )?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut open = Vec::new();
    for id in ids {
        let id = id?;
        let budget_id = id
            .strip_prefix("budget:")
            .and_then(|rest| rest.rsplitn(3, ':').nth(2))
            .map(ToString::to_string);
        if let Some(budget_id) = budget_id {
            open.push((id, budget_id));
        }
    }
    Ok(open)
}

fn settle(
    tx: &Connection,
    id: &str,
    note: &str,
    read_inbox_item: &impl Fn(&Connection, &str) -> Result<InboxItemRecord, DbError>,
) -> Result<(), DbError> {
    let resolution = json!({ "by": "codeden", "note": note });
    tx.execute(
        "UPDATE inbox_items SET status = 'resolved', resolution = ?2, resolved_at = ?3, updated_at = ?3
         WHERE id = ?1 AND status = 'open'",
        params![id, resolution.to_string(), now_iso()],
    )?;
    let item = read_inbox_item(tx, id)?;
    append_event_on_conn(
        tx,
        None,
        "inbox.updated",
        &json!({ "id": id, "status": "resolved", "item": item }),
    )?;
    Ok(())
}

pub fn raise_budget_alerts_on_handle(
    handle: &DbHandle,
    statuses: &[Value],
    storage_ids: &HashMap<String, String>,
    read_inbox_item: impl Fn(&Connection, &str) -> Result<InboxItemRecord, DbError>,
) -> Result<usize, DbError> {
    let active: BTreeMap<&str, [String; 2]> = statuses
        .iter()
        .map(|status| &status["budget"])
        .filter(|budget| budget["enabled"] == json!(true))
        .filter_map(|budget| Some((budget["id"].as_str()?, alert_marks(budget)?)))
        .collect();
    let alerts: Vec<BudgetAlert> = statuses
        .iter()
        .filter_map(|status| BudgetAlert::from_status(status, storage_ids))
        .collect();
    handle.with_conn(|conn| {
        let open = open_alerts(conn)?;
        if alerts.is_empty() && open.is_empty() {
            return Ok(0);
        }
        with_write_tx(conn, |tx| {
            let mut renewed = BTreeSet::new();
            for alert in &alerts {
                if alert.create(tx, &read_inbox_item)? {
                    renewed.insert(alert.budget_id.as_str());
                }
            }
            for (id, budget_id) in &open {
                if renewed.contains(budget_id.as_str()) {
                    settle(tx, id, "새 예산 알림으로 바뀌었어요", &read_inbox_item)?;
                    continue;
                }
                match active.get(budget_id.as_str()) {
                    None => settle(tx, id, "예산을 지웠거나 껐어요", &read_inbox_item)?,
                    Some(marks) if !marks.iter().any(|mark| id.ends_with(mark)) => {
                        settle(tx, id, "예산 기준이 바뀌었어요", &read_inbox_item)?;
                    }
                    Some(_) => {}
                }
            }
            Ok(renewed.len())
        })
    })
}
