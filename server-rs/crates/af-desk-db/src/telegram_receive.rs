use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::connectors::{ConnectorRuntimeRecord, get_connector_on_conn};
use crate::migrate::{DbError, DeskDb};
use crate::personal_connections::is_personal_connector_on_conn;
use crate::write::{now_millis, with_write_tx};

pub(crate) const AUTO_RECEIVE_KEY: &str = "autoReceive";
pub(crate) const RECEIVE_START_KEY: &str = "receiveStart";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiveStart {
    account: String,
    at_ms: i64,
    done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelegramReceiveStep {
    First { at_ms: i64 },
    Interrupted { at_ms: i64 },
    Running,
}

impl ConnectorRuntimeRecord {
    pub fn auto_receive(&self) -> Option<bool> {
        (self.kind == "telegram").then(|| {
            self.config_nonsecret
                .get(AUTO_RECEIVE_KEY)
                .and_then(Value::as_bool)
                .unwrap_or(true)
        })
    }

    pub fn receives_on_its_own(&self) -> bool {
        self.auto_receive() == Some(true)
            && self.transport_mode == "polling"
            && self.state != "paused"
            && self.bound_bot_count > 0
    }

    fn receive_start(&self) -> Option<ReceiveStart> {
        serde_json::from_value(self.config_nonsecret.get(RECEIVE_START_KEY)?.clone()).ok()
    }
}

fn save_receive_start(
    tx: &Connection,
    rec: &ConnectorRuntimeRecord,
    start: &ReceiveStart,
) -> Result<(), DbError> {
    let mut config = rec.config_nonsecret.clone();
    if !config.is_object() {
        config = json!({});
    }
    config[RECEIVE_START_KEY] = serde_json::to_value(start)?;
    tx.execute(
        "UPDATE external_connectors SET config_json_nonsecret = ?2, updated_at = ?3 WHERE id = ?1",
        params![rec.id, serde_json::to_string(&config)?, now_millis()],
    )?;
    Ok(())
}

impl DeskDb {
    pub fn begin_telegram_receive(
        &self,
        connector_id: &str,
        account: &str,
        now_ms: i64,
    ) -> Result<Option<TelegramReceiveStep>, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(rec) = get_connector_on_conn(tx, connector_id)? else {
                    return Ok(None);
                };
                if !rec.receives_on_its_own() || is_personal_connector_on_conn(tx, connector_id)? {
                    return Ok(None);
                }
                if let Some(start) = rec.receive_start().filter(|start| start.account == account) {
                    return Ok(Some(if start.done {
                        TelegramReceiveStep::Running
                    } else {
                        TelegramReceiveStep::Interrupted { at_ms: start.at_ms }
                    }));
                }
                let start = ReceiveStart {
                    account: account.to_string(),
                    at_ms: now_ms,
                    done: false,
                };
                save_receive_start(tx, &rec, &start)?;
                Ok(Some(TelegramReceiveStep::First { at_ms: now_ms }))
            })
        })
    }

    pub fn finish_telegram_receive_start(
        &self,
        connector_id: &str,
        at_ms: i64,
        cursor: Option<&Value>,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(rec) = get_connector_on_conn(tx, connector_id)? else {
                    return Ok(false);
                };
                let Some(mut start) = rec
                    .receive_start()
                    .filter(|start| start.at_ms == at_ms && !start.done)
                else {
                    return Ok(false);
                };
                start.done = true;
                save_receive_start(tx, &rec, &start)?;
                if let Some(cursor) = cursor {
                    tx.execute(
                        "UPDATE external_connectors SET cursor_json = ?2 WHERE id = ?1",
                        params![connector_id, serde_json::to_string(cursor)?],
                    )?;
                }
                Ok(true)
            })
        })
    }
}
