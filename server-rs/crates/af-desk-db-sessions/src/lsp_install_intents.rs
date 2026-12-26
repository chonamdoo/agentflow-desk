use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::SessionsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::ct_eq_hex_64;
use af_desk_db_core::with_write_tx;

const LSP_INSTALL_INTENT_KEY_PREFIX: &str = "lsp.install.intent.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredLspInstallIntent {
    pub approval_id: String,
    pub intent_hash: String,
    pub owner: String,
    pub host: String,
    pub root: String,
    pub policy_generation: u64,
    pub expires_at_ms: u64,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumeLspInstallCasInput<'a> {
    pub approval_id: &'a str,
    pub expected_intent_hash: &'a str,
    pub expected_owner: &'a str,
    pub expected_host: &'a str,
    pub expected_root: &'a str,
    pub expected_policy_generation: u64,
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspInstallCasOutcome {
    Consumed(StoredLspInstallIntent),
    NotFoundOrExpired,
    IntentHashMismatch,
    BindingMismatch,
}

impl SessionsDb<'_> {
    pub fn store_lsp_install_intent(
        &self,
        record: &StoredLspInstallIntent,
        now_ms: u64,
    ) -> Result<(), DbError> {
        let key = format!("{LSP_INSTALL_INTENT_KEY_PREFIX}{}", record.approval_id);
        let serialized = serde_json::to_string(record).map_err(|err| DbError::InvalidInput {
            code: "invalid_lsp_request",
            message: format!("serialize lsp intent: {err}"),
        })?;
        let now_i64 = i64::try_from(now_ms).unwrap_or(i64::MAX);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let like_pattern = format!("{LSP_INSTALL_INTENT_KEY_PREFIX}%");
                let expired_keys: Vec<String> = {
                    let mut stmt =
                        tx.prepare("SELECT key, value FROM desk_flags WHERE key LIKE ?1")?;
                    let rows = stmt.query_map(params![&like_pattern], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?;
                    let mut expired = Vec::new();
                    for row in rows {
                        let (existing_key, raw_val) = row?;
                        let is_expired = serde_json::from_str::<StoredLspInstallIntent>(&raw_val)
                            .map(|item| item.expires_at_ms <= now_ms)
                            .unwrap_or(true);
                        if is_expired {
                            expired.push(existing_key);
                        }
                    }
                    expired
                };
                for expired_key in expired_keys {
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", params![&expired_key])?;
                }
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![&key, &serialized, now_i64],
                )?;
                Ok(())
            })
        })
    }

    pub fn consume_lsp_install_intent_cas(
        &self,
        input: &ConsumeLspInstallCasInput<'_>,
    ) -> Result<LspInstallCasOutcome, DbError> {
        let key = format!("{LSP_INSTALL_INTENT_KEY_PREFIX}{}", input.approval_id);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let raw: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        params![&key],
                        |row| row.get(0),
                    )
                    .optional()?;
                let Some(raw_json) = raw else {
                    return Ok(LspInstallCasOutcome::NotFoundOrExpired);
                };
                let Ok(record) = serde_json::from_str::<StoredLspInstallIntent>(&raw_json) else {
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", params![&key])?;
                    return Ok(LspInstallCasOutcome::NotFoundOrExpired);
                };
                if record.expires_at_ms <= input.now_ms {
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", params![&key])?;
                    return Ok(LspInstallCasOutcome::NotFoundOrExpired);
                }
                if !ct_eq_hex_64(&record.intent_hash, input.expected_intent_hash.trim()) {
                    return Ok(LspInstallCasOutcome::IntentHashMismatch);
                }
                if record.owner != input.expected_owner
                    || record.host != input.expected_host
                    || record.root != input.expected_root
                    || record.policy_generation != input.expected_policy_generation
                {
                    return Ok(LspInstallCasOutcome::BindingMismatch);
                }
                let deleted = tx.execute("DELETE FROM desk_flags WHERE key = ?1", params![&key])?;
                if deleted == 1 {
                    Ok(LspInstallCasOutcome::Consumed(record))
                } else {
                    Ok(LspInstallCasOutcome::NotFoundOrExpired)
                }
            })
        })
    }

    pub fn delete_lsp_install_intent(
        &self,
        approval_id: &str,
    ) -> Result<Option<StoredLspInstallIntent>, DbError> {
        let key = format!("{LSP_INSTALL_INTENT_KEY_PREFIX}{approval_id}");
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let raw: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        params![&key],
                        |row| row.get(0),
                    )
                    .optional()?;
                let deleted = tx.execute("DELETE FROM desk_flags WHERE key = ?1", params![&key])?;
                if deleted == 0 {
                    return Ok(None);
                }
                let parsed = raw
                    .as_deref()
                    .and_then(|json| serde_json::from_str::<StoredLspInstallIntent>(json).ok());
                Ok(parsed)
            })
        })
    }

    pub fn get_lsp_install_intent(
        &self,
        approval_id: &str,
    ) -> Result<Option<StoredLspInstallIntent>, DbError> {
        let key = format!("{LSP_INSTALL_INTENT_KEY_PREFIX}{approval_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    params![&key],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(raw
                .as_deref()
                .and_then(|json| serde_json::from_str::<StoredLspInstallIntent>(json).ok()))
        })
    }
}
