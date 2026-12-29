use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::connectors::{ConnectorRuntimeRecord, get_connector_on_conn};
use crate::personal_connections::is_personal_connector_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::{now_millis, with_write_tx};

pub(crate) const AUTO_RECEIVE_KEY: &str = "autoReceive";
pub(crate) const RECEIVE_START_KEY: &str = "receiveStart";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiveStart {
    account: Option<String>,
    at_ms: i64,
    token_at_ms: Option<i64>,
    done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelegramReceiveStep {
    Starting { at_ms: i64 },
    Running,
}

pub fn connector_supports_auto_receive(kind: &str) -> bool {
    kind == "telegram"
}

impl ConnectorRuntimeRecord {
    pub fn auto_receive(&self) -> Option<bool> {
        connector_supports_auto_receive(&self.kind).then(|| {
            self.config_nonsecret
                .get(AUTO_RECEIVE_KEY)
                .and_then(Value::as_bool)
                .unwrap_or(true)
        })
    }

    fn receive_turned_on(&self) -> bool {
        self.auto_receive() == Some(true)
            && self.transport_mode == "polling"
            && self.bound_bot_count > 0
    }

    pub fn receives_on_its_own(&self) -> bool {
        self.receive_turned_on() && self.state != "paused"
    }
}

fn read_start(config: &Map<String, Value>) -> Option<ReceiveStart> {
    serde_json::from_value(config.get(RECEIVE_START_KEY)?.clone()).ok()
}

fn put_start(config: &mut Map<String, Value>, start: &ReceiveStart) {
    config.insert(
        RECEIVE_START_KEY.to_string(),
        json!({
            "account": start.account,
            "atMs": start.at_ms,
            "tokenAtMs": start.token_at_ms,
            "done": start.done,
        }),
    );
}

pub(crate) fn note_receive_start(
    config: &mut Map<String, Value>,
    turned_on: bool,
    new_token: bool,
    now_ms: i64,
) {
    if config.get(AUTO_RECEIVE_KEY) == Some(&Value::Bool(false)) {
        config.remove(RECEIVE_START_KEY);
        return;
    }
    match read_start(config) {
        Some(mut start) if new_token => {
            start.token_at_ms = Some(now_ms);
            put_start(config, &start);
        }
        None if turned_on => put_start(
            config,
            &ReceiveStart {
                account: None,
                at_ms: now_ms,
                token_at_ms: None,
                done: false,
            },
        ),
        _ => {}
    }
}

fn save_config(
    tx: &Connection,
    connector_id: &str,
    config: &Map<String, Value>,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE external_connectors SET config_json_nonsecret = ?2, updated_at = ?3 WHERE id = ?1",
        params![connector_id, serde_json::to_string(config)?, now_millis()],
    )?;
    Ok(())
}

fn config_of(rec: &ConnectorRuntimeRecord) -> Map<String, Value> {
    rec.config_nonsecret
        .as_object()
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn note_bot_bound_on_tx(
    tx: &Connection,
    connector_id: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    let Some(rec) = get_connector_on_conn(tx, connector_id)? else {
        return Ok(());
    };
    let mut config = config_of(&rec);
    if !rec.receive_turned_on() || read_start(&config).is_some() {
        return Ok(());
    }
    note_receive_start(&mut config, true, false, now_ms);
    save_config(tx, connector_id, &config)
}

impl crate::AccessDb<'_> {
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
                let mut config = config_of(&rec);
                let at_ms = match read_start(&config) {
                    Some(start) if start.account.as_deref() == Some(account) => {
                        return Ok(Some(if start.done {
                            TelegramReceiveStep::Running
                        } else {
                            TelegramReceiveStep::Starting { at_ms: start.at_ms }
                        }));
                    }
                    Some(start) if start.account.is_none() => {
                        start.at_ms.max(start.token_at_ms.unwrap_or(start.at_ms))
                    }
                    Some(start) => start.token_at_ms.unwrap_or(now_ms),
                    None => now_ms,
                };
                put_start(
                    &mut config,
                    &ReceiveStart {
                        account: Some(account.to_string()),
                        at_ms,
                        token_at_ms: None,
                        done: false,
                    },
                );
                save_config(tx, connector_id, &config)?;
                Ok(Some(TelegramReceiveStep::Starting { at_ms }))
            })
        })
    }

    pub fn finish_telegram_receive_start(
        &self,
        connector_id: &str,
        at_ms: i64,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(rec) = get_connector_on_conn(tx, connector_id)? else {
                    return Ok(());
                };
                let mut config = config_of(&rec);
                let Some(mut start) =
                    read_start(&config).filter(|start| start.at_ms == at_ms && !start.done)
                else {
                    return Ok(());
                };
                start.done = true;
                put_start(&mut config, &start);
                save_config(tx, connector_id, &config)
            })
        })
    }
}
