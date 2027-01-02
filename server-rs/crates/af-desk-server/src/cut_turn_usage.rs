use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::rusqlite::{OptionalExtension, params};
use af_desk_db::team_budget::check_team_budget_on_tx;
use af_desk_db::write_usage::{
    RecoveredUsage, UsageStage, recover_cut_turn_usage_on_conn, usage_open_turn_key,
    usage_open_turn_key_prefix,
};
use af_desk_db::{DbError, DeskDb, RecordTurnUsageInput};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::http_primitives::run_db;
use crate::providers::SupportedProvider;
use crate::providers::team_usage::{CutTurn, RecoverCutTurn};

pub const UNSHIP_TRIGGER: &str = "Remove cut_turn_usage.rs, the recover entries of each TeamRecordSpec and the usage_open_turn flags once every provider reports a killed turn's usage when the conversation resumes (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTurn {
    pub session_id: String,
    pub turn_id: String,
    pub provider: String,
    pub thread_id: String,
    pub lead: String,
    pub root: PathBuf,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub started_at: DateTime<Utc>,
}

impl OpenTurn {
    fn recover_with(&self) -> Option<RecoverCutTurn> {
        SupportedProvider::from_id(&self.provider)
            .ok()?
            .descriptor()
            .team
            .records?
            .recover
    }
}

struct LeftOpen {
    key: String,
    stored: String,
    usage_turn_id: String,
    turn: OpenTurn,
    mates: Vec<String>,
}

pub async fn keep_open_turn(db: &Arc<DeskDb>, usage_turn_id: &str, turn: OpenTurn) {
    if crate::mcp_schema_compat::is_class_b_disabled() || turn.recover_with().is_none() {
        return;
    }
    let key = usage_open_turn_key(&turn.session_id, usage_turn_id);
    let kept = run_db(db, move |d| {
        let value = serde_json::to_string(&turn)?;
        d.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![key, value, Utc::now().timestamp_millis()],
            )?;
            Ok(())
        })
    })
    .await;
    if let Err(err) = kept {
        crate::session_runner::turn_db_failed();
        eprintln!("Failed to keep the open turn's usage marker: {err}");
    }
}

pub async fn close_open_turn(db: &Arc<DeskDb>, session_id: &str, usage_turn_id: &str) {
    let key = usage_open_turn_key(session_id, usage_turn_id);
    let closed = run_db(db, move |d| {
        d.with_write_tx(|tx| {
            tx.execute("DELETE FROM desk_flags WHERE key = ?1", [key])?;
            Ok(())
        })
    })
    .await;
    if let Err(err) = closed {
        crate::session_runner::turn_db_failed();
        eprintln!("Failed to clear the closed turn's usage marker: {err}");
    }
}

pub async fn recover_cut_turns(db: &Arc<DeskDb>, session_id: Option<&str>) {
    if crate::mcp_schema_compat::is_class_b_disabled() {
        return;
    }
    let prefix = usage_open_turn_key_prefix(session_id);
    let left_open = match run_db(db, move |d| load_left_open(d, &prefix)).await {
        Ok(left_open) => left_open,
        Err(err) => {
            crate::session_runner::turn_db_failed();
            eprintln!("Failed to list turns whose usage was cut: {err}");
            return;
        }
    };
    for left in left_open {
        let cut = CutTurn {
            root: left.turn.root.clone(),
            lead: left.turn.lead.clone(),
            started_at: left.turn.started_at,
            mates: left.mates.clone(),
        };
        let recover = left.turn.recover_with();
        let recovered = tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&cut.root).ok()?;
            recover?(&CutTurn { root, ..cut })
        })
        .await
        .ok()
        .flatten();
        if let Err(err) = run_db(db, move |d| settle(d, &left, recovered.as_ref())).await {
            crate::session_runner::turn_db_failed();
            eprintln!("Failed to recover the usage of a cut turn: {err}");
        }
    }
}

fn load_left_open(db: &DeskDb, prefix: &str) -> Result<Vec<LeftOpen>, DbError> {
    db.with_conn(|conn| {
        let rows = conn
            .prepare(
                "SELECT key, value FROM desk_flags
                 WHERE substr(key, 1, length(?1)) = ?1
                   AND json_valid(value)
                   AND NOT EXISTS (
                     SELECT 1 FROM session_cli_processes p
                     WHERE p.session_id = json_extract(value, '$.sessionId'))
                 ORDER BY json_extract(value, '$.startedAt'), key",
            )?
            .query_map([prefix], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut teammates = conn.prepare(
            "SELECT DISTINCT COALESCE(json_extract(data, '$.result.member'),
                                      json_extract(data, '$.childThreadId'))
             FROM items WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'subagent'",
        )?;
        let mut left_open = Vec::new();
        for (key, stored) in rows {
            let Ok(turn) = serde_json::from_str::<OpenTurn>(&stored) else {
                continue;
            };
            let Some(usage_turn_id) =
                key.strip_prefix(&usage_open_turn_key_prefix(Some(&turn.session_id)))
            else {
                continue;
            };
            let mates = teammates
                .query_map([&turn.session_id, &turn.turn_id], |r| {
                    r.get::<_, Option<String>>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            left_open.push(LeftOpen {
                usage_turn_id: usage_turn_id.to_string(),
                key,
                stored,
                turn,
                mates: mates.into_iter().flatten().collect(),
            });
        }
        Ok(left_open)
    })
}

fn settle(db: &DeskDb, left: &LeftOpen, recovered: Option<&RecoveredUsage>) -> Result<(), DbError> {
    let attribution = db.session_usage_attribution(&left.turn.session_id)?;
    db.with_write_tx(|tx| {
        let stored: Option<String> = tx
            .query_row(
                "SELECT value FROM desk_flags WHERE key = ?1",
                [&left.key],
                |r| r.get(0),
            )
            .optional()?;
        if stored.as_deref() != Some(left.stored.as_str()) {
            return Ok(());
        }
        if let (Some(recovered), Some(from)) = (recovered, attribution) {
            let turn_kind = crate::completion_checks::usage_origin_for_turn_on_conn(
                tx,
                &left.turn.session_id,
                &left.turn.turn_id,
            );
            let turn = RecordTurnUsageInput {
                session_id: left.turn.session_id.clone(),
                turn_id: left.usage_turn_id.clone(),
                thread_id: left.turn.thread_id.clone(),
                project_id: from.project_id,
                provider: left.turn.provider.clone(),
                account_id: left.turn.account_id.clone(),
                model: left.turn.model.clone().unwrap_or(from.model),
                role: from.role,
                source: from.source,
                automation_id: from.automation_id,
                initiator_kind: from.initiator_kind,
                turn_kind,
                started_at: Some(left.turn.started_at.timestamp_millis()),
                usage_observed: true,
                ..RecordTurnUsageInput::default()
            };
            recover_cut_turn_usage_on_conn(tx, turn, recovered)?;
            check_team_budget_on_tx(
                tx,
                &left.turn.session_id,
                &left.usage_turn_id,
                UsageStage::Cut,
            )?;
        }
        tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&left.key])?;
        Ok(())
    })
}
