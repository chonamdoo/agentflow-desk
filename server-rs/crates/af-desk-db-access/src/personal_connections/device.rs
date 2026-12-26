use super::*;
use serde_json::Value;

pub const QUERY_KIND_CALENDAR_BUSY: &str = "calendar_busy";
pub const QUERY_KIND_CONTACT_SELECTED: &str = "contact_selected";

const INSERT_MESSAGE_PREFIX: &str = "device-insert:";

pub fn device_insert_message_id(request_id: &str) -> String {
    format!("{INSERT_MESSAGE_PREFIX}{request_id}")
}

pub fn is_device_insert_message_id(client_message_id: &str) -> bool {
    client_message_id.starts_with(INSERT_MESSAGE_PREFIX)
}

pub fn refuse_device_insert_message_id(body: &Value) -> Result<(), DbError> {
    let reserved = body
        .get("clientMessageId")
        .and_then(Value::as_str)
        .is_some_and(|id| is_device_insert_message_id(id.trim()));
    if reserved {
        return Err(DbError::InvalidInput {
            code: "invalid_client_message_id",
            message: "This clientMessageId is reserved".into(),
        });
    }
    Ok(())
}

pub fn is_valid_query_kind(kind: &str) -> bool {
    matches!(kind, QUERY_KIND_CALENDAR_BUSY | QUERY_KIND_CONTACT_SELECTED)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceQueryPermit {
    pub owner: String,
    pub binding: String,
    pub device_id: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub query_kind: String,
    pub permission_version: i64,
    pub stop_epoch: i64,
}

pub(super) fn install_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_device_query_versions (
            owner TEXT NOT NULL,
            binding TEXT NOT NULL,
            device_id TEXT NOT NULL,
            version INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (owner, binding, device_id)
        );
        CREATE TABLE IF NOT EXISTS personal_device_query_permissions (
            owner TEXT NOT NULL,
            binding TEXT NOT NULL,
            device_id TEXT NOT NULL,
            bot_id TEXT NOT NULL,
            policy_epoch INTEGER NOT NULL,
            binding_generation INTEGER NOT NULL,
            conversation_id TEXT NOT NULL,
            query_kind TEXT NOT NULL CHECK(query_kind IN ('calendar_busy','contact_selected')),
            PRIMARY KEY (owner, binding, device_id, bot_id, conversation_id, query_kind)
        );",
    )?;
    Ok(())
}

fn device_denied() -> DbError {
    DbError::Forbidden {
        code: "personal_device_query_denied",
        message: "Personal device query not allowed".into(),
    }
}

fn bump_version(
    tx: &Connection,
    owner: &str,
    binding: &str,
    device_id: &str,
) -> Result<i64, DbError> {
    tx.execute(
        "INSERT INTO personal_device_query_versions (owner, binding, device_id, version)
         VALUES (?1, ?2, ?3, 1)
         ON CONFLICT(owner, binding, device_id) DO UPDATE SET version = version + 1",
        params![owner, binding, device_id],
    )?;
    let version: i64 = tx.query_row(
        "SELECT version FROM personal_device_query_versions
         WHERE owner = ?1 AND binding = ?2 AND device_id = ?3",
        params![owner, binding, device_id],
        |r| r.get(0),
    )?;
    Ok(version)
}

impl crate::AccessDb<'_> {
    pub fn set_personal_device_permission(
        &self,
        owner: &str,
        device_id: &str,
        bot_id: &str,
        conversation_id: &str,
        query_kind: &str,
        allow: bool,
    ) -> Result<i64, DbError> {
        if !is_valid_query_kind(query_kind)
            || [owner, device_id, bot_id, conversation_id]
                .iter()
                .any(|v| v.trim().is_empty() || v.len() > 256)
        {
            return Err(device_denied());
        }
        self.with_write_tx(|tx| {
            if is_estop_on_conn(tx)? {
                return Err(device_denied());
            }
            let binding = owner_binding(tx, owner)?;
            if allow {
                chat::check_conversation(tx, bot_id, conversation_id)?;
            }
            let version = bump_version(tx, owner, &binding, device_id)?;
            tx.execute(
                "DELETE FROM personal_device_query_permissions
                 WHERE owner = ?1 AND binding = ?2 AND device_id = ?3
                   AND bot_id = ?4 AND conversation_id = ?5 AND query_kind = ?6",
                params![owner, binding, device_id, bot_id, conversation_id, query_kind],
            )?;
            if allow {
                let inserted = tx.execute(
                    "INSERT INTO personal_device_query_permissions
                     (owner, binding, device_id, bot_id, policy_epoch, binding_generation, conversation_id, query_kind)
                     SELECT ?1, ?2, ?3, ?4, policy_epoch, binding_generation, ?5, ?6
                     FROM bots WHERE bot_id = ?4 AND state = 'active'",
                    params![owner, binding, device_id, bot_id, conversation_id, query_kind],
                )?;
                if inserted != 1 {
                    return Err(device_denied());
                }
            }
            Ok(version)
        })
    }

    pub fn revoke_personal_device_permissions(&self, device_id: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE personal_device_query_versions SET version = version + 1 WHERE device_id = ?1",
                [device_id],
            )?;
            tx.execute(
                "DELETE FROM personal_device_query_permissions WHERE device_id = ?1",
                [device_id],
            )?;
            Ok(())
        })
    }

    pub fn revoke_all_personal_device_permissions(&self) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE personal_device_query_versions SET version = version + 1",
                [],
            )?;
            tx.execute("DELETE FROM personal_device_query_permissions", [])?;
            Ok(())
        })
    }

    pub fn verify_personal_device_permit(
        &self,
        owner: &str,
        device_id: &str,
        bot_id: &str,
        conversation_id: &str,
        query_kind: &str,
        expected: Option<&DeviceQueryPermit>,
    ) -> Result<DeviceQueryPermit, DbError> {
        if !is_valid_query_kind(query_kind) {
            return Err(device_denied());
        }
        self.with_conn(|tx| {
            if is_estop_on_conn(tx)? {
                return Err(device_denied());
            }
            let binding = owner_binding(tx, owner)?;
            chat::check_conversation(tx, bot_id, conversation_id)?;
            let stop_epoch = estop_epoch_on_conn(tx)?;
            let version: Option<i64> = tx
                .query_row(
                    "SELECT v.version
                     FROM personal_device_query_permissions p
                     JOIN personal_device_query_versions v
                       ON v.owner = p.owner AND v.binding = p.binding AND v.device_id = p.device_id
                     JOIN bots b
                       ON b.bot_id = p.bot_id AND b.state = 'active'
                      AND b.policy_epoch = p.policy_epoch
                      AND b.binding_generation = p.binding_generation
                     WHERE p.owner = ?1 AND p.binding = ?2 AND p.device_id = ?3
                       AND p.bot_id = ?4 AND p.conversation_id = ?5 AND p.query_kind = ?6",
                    params![
                        owner,
                        binding,
                        device_id,
                        bot_id,
                        conversation_id,
                        query_kind
                    ],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(permission_version) = version else {
                return Err(device_denied());
            };
            let permit = DeviceQueryPermit {
                owner: owner.to_owned(),
                binding,
                device_id: device_id.to_owned(),
                bot_id: bot_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                query_kind: query_kind.to_owned(),
                permission_version,
                stop_epoch,
            };
            if expected.is_some_and(|before| before != &permit) {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Permission changed".into(),
                });
            }
            Ok(permit)
        })
    }

    pub fn device_answer_inserted(&self, bot_id: &str, request_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_chat_messages
                 WHERE bot_id = ?1 AND client_message_id = ?2)",
                params![bot_id, device_insert_message_id(request_id)],
                |r| r.get(0),
            )?)
        })
    }

    pub fn conversation_holds_device_answer(&self, conversation_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_chat_messages
                 WHERE conversation_id = ?1 AND role = 'user'
                   AND substr(client_message_id, 1, length(?2)) = ?2)",
                params![conversation_id, INSERT_MESSAGE_PREFIX],
                |r| r.get(0),
            )?)
        })
    }

    pub fn personal_device_query_available_for_devices(
        &self,
        live_device_ids: &std::collections::HashSet<String>,
    ) -> Result<bool, DbError> {
        if live_device_ids.is_empty() {
            return Ok(false);
        }
        self.with_conn(|tx| {
            if is_estop_on_conn(tx)? {
                return Ok(false);
            }
            let mut stmt = tx.prepare(
                "SELECT p.device_id, p.bot_id, p.conversation_id
                 FROM personal_device_query_permissions p
                 JOIN personal_assist_install_owner o
                   ON o.singleton = 1 AND o.account_id = p.owner AND o.binding_id = p.binding
                 JOIN bots b
                   ON b.bot_id = p.bot_id AND b.state = 'active'
                  AND b.policy_epoch = p.policy_epoch
                  AND b.binding_generation = p.binding_generation",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (device_id, bot_id, conversation_id) = row?;
                if live_device_ids.contains(&device_id)
                    && chat::check_conversation(tx, &bot_id, &conversation_id).is_ok()
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }
}
