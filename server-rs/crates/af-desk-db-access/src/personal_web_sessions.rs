use rusqlite::{Connection, OptionalExtension, params};

use af_desk_db_core::DbError;
use af_desk_db_core::now_millis;

pub fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    af_desk_db_core::with_write_tx(conn, |tx| {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS personal_web_sessions (
                session_id TEXT PRIMARY KEY NOT NULL,
                owner TEXT NOT NULL,
                owner_binding TEXT NOT NULL,
                bot_id TEXT NOT NULL,
                site_id TEXT NOT NULL,
                origin TEXT NOT NULL,
                account_id TEXT NOT NULL,
                persistence_mode TEXT NOT NULL CHECK (persistence_mode IN ('ephemeral', 'retain')),
                status TEXT NOT NULL CHECK (status IN ('active', 'ended', 'expired', 'revoked')),
                bot_policy_epoch INTEGER NOT NULL,
                bot_binding_generation INTEGER NOT NULL,
                estop_epoch INTEGER NOT NULL,
                server_boot_id TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER,
                revoked_at_ms INTEGER,
                version INTEGER NOT NULL DEFAULT 1
            );
            CREATE INDEX IF NOT EXISTS personal_web_sessions_lookup
                ON personal_web_sessions(owner, owner_binding, bot_id, origin, account_id, status);
            CREATE INDEX IF NOT EXISTS personal_web_sessions_account
                ON personal_web_sessions(owner, owner_binding, origin, account_id, status);",
        )?;
        Ok(())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalWebSessionRow {
    pub session_id: String,
    pub owner: String,
    pub owner_binding: String,
    pub bot_id: String,
    pub site_id: String,
    pub origin: String,
    pub account_id: String,
    pub persistence_mode: String,
    pub status: String,
    pub bot_policy_epoch: i64,
    pub bot_binding_generation: i64,
    pub estop_epoch: i64,
    pub server_boot_id: String,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub struct NewPersonalWebSession {
    pub session_id: String,
    pub owner: String,
    pub bot_id: String,
    pub site_id: String,
    pub origin: String,
    pub account_id: String,
    pub persistence_mode: String,
    pub bot_policy_epoch: i64,
    pub bot_binding_generation: i64,
    pub estop_epoch: i64,
    pub server_boot_id: String,
    pub expires_at_ms: Option<i64>,
}

fn owner_binding(tx: &Connection, owner: &str) -> Result<String, DbError> {
    tx.query_row(
        "SELECT binding_id FROM personal_assist_install_owner
         WHERE singleton = 1 AND account_id = ?1",
        [owner],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "personal_web_session_not_found",
        message: "Web session not found".into(),
    })
}

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PersonalWebSessionRow> {
    Ok(PersonalWebSessionRow {
        session_id: r.get(0)?,
        owner: r.get(1)?,
        owner_binding: r.get(2)?,
        bot_id: r.get(3)?,
        site_id: r.get(4)?,
        origin: r.get(5)?,
        account_id: r.get(6)?,
        persistence_mode: r.get(7)?,
        status: r.get(8)?,
        bot_policy_epoch: r.get(9)?,
        bot_binding_generation: r.get(10)?,
        estop_epoch: r.get(11)?,
        server_boot_id: r.get(12)?,
        created_at_ms: r.get(13)?,
        expires_at_ms: r.get(14)?,
        revoked_at_ms: r.get(15)?,
        version: r.get(16)?,
    })
}

const SELECT_COLS: &str = "SELECT session_id, owner, owner_binding, bot_id, site_id, origin, \
    account_id, persistence_mode, status, bot_policy_epoch, bot_binding_generation, \
    estop_epoch, server_boot_id, created_at_ms, expires_at_ms, revoked_at_ms, version \
    FROM personal_web_sessions";

impl crate::AccessDb<'_> {
    pub fn create_personal_web_session(
        &self,
        spec: &NewPersonalWebSession,
    ) -> Result<PersonalWebSessionRow, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, &spec.owner)?;
            tx.execute(
                "INSERT INTO personal_web_sessions (
                    session_id, owner, owner_binding, bot_id, site_id, origin, account_id,
                    persistence_mode, status, bot_policy_epoch, bot_binding_generation,
                    estop_epoch, server_boot_id, created_at_ms, expires_at_ms, revoked_at_ms, version
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?10, ?11, ?12, ?13, ?14, NULL, 1)",
                params![
                    spec.session_id,
                    spec.owner,
                    binding,
                    spec.bot_id,
                    spec.site_id,
                    spec.origin,
                    spec.account_id,
                    spec.persistence_mode,
                    spec.bot_policy_epoch,
                    spec.bot_binding_generation,
                    spec.estop_epoch,
                    spec.server_boot_id,
                    now,
                    spec.expires_at_ms,
                ],
            )?;
            let sql = format!("{SELECT_COLS} WHERE session_id = ?1");
            tx.query_row(&sql, [spec.session_id.as_str()], map_row)
                .map_err(DbError::from)
        })
    }

    pub fn get_personal_web_session(
        &self,
        owner: &str,
        session_id: &str,
    ) -> Result<Option<PersonalWebSessionRow>, DbError> {
        self.with_conn(|conn| {
            let Some(binding) = conn
                .query_row(
                    "SELECT binding_id FROM personal_assist_install_owner
                     WHERE singleton = 1 AND account_id = ?1",
                    [owner],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            else {
                return Ok(None);
            };
            let sql = format!(
                "{SELECT_COLS} WHERE session_id = ?1 AND owner = ?2 AND owner_binding = ?3"
            );
            conn.query_row(&sql, params![session_id, owner, binding], map_row)
                .optional()
                .map_err(DbError::from)
        })
    }

    pub fn mark_personal_web_session_status(
        &self,
        owner: &str,
        session_id: &str,
        status: &str,
    ) -> Result<Option<PersonalWebSessionRow>, DbError> {
        if !matches!(status, "ended" | "expired" | "revoked") {
            return Err(DbError::InvalidInput {
                code: "invalid_web_session_status",
                message: format!("Unsupported web session status {status}"),
            });
        }
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            let sql = format!(
                "{SELECT_COLS} WHERE session_id = ?1 AND owner = ?2 AND owner_binding = ?3"
            );
            let Some(existing) = tx
                .query_row(&sql, params![session_id, owner, binding], map_row)
                .optional()?
            else {
                return Ok(None);
            };
            if existing.status == "revoked" || existing.status == status {
                return Ok(Some(existing));
            }
            let revoked_at = if status == "revoked" {
                Some(now)
            } else {
                existing.revoked_at_ms
            };
            tx.execute(
                "UPDATE personal_web_sessions
                 SET status = ?4, revoked_at_ms = ?5, version = version + 1
                 WHERE session_id = ?1 AND owner = ?2 AND owner_binding = ?3",
                params![session_id, owner, binding, status, revoked_at],
            )?;
            let updated = tx.query_row(&sql, params![session_id, owner, binding], map_row)?;
            Ok(Some(updated))
        })
    }

    pub fn revoke_personal_web_sessions_for_account(
        &self,
        owner: &str,
        origin: &str,
        account_id: &str,
    ) -> Result<Vec<PersonalWebSessionRow>, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            tx.execute(
                "UPDATE personal_web_sessions
                 SET status = 'revoked', revoked_at_ms = COALESCE(revoked_at_ms, ?4), version = version + 1
                 WHERE owner = ?1 AND owner_binding = ?2 AND origin = ?3 AND account_id = ?5
                   AND status <> 'revoked'",
                params![owner, binding, origin, now, account_id],
            )?;
            let sql = format!(
                "{SELECT_COLS} WHERE owner = ?1 AND owner_binding = ?2 AND origin = ?3 AND account_id = ?4"
            );
            let mut stmt = tx.prepare(&sql)?;
            let rows = stmt.query_map(params![owner, binding, origin, account_id], map_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn reap_stale_web_sessions_on_boot(
        &self,
        current_boot_id: &str,
    ) -> Result<std::collections::BTreeSet<String>, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE personal_web_sessions
                 SET status = 'expired', version = version + 1
                 WHERE status = 'active'
                   AND (
                       (persistence_mode = 'ephemeral' AND server_boot_id <> ?1)
                       OR (expires_at_ms IS NOT NULL AND expires_at_ms <= ?2)
                   )",
                params![current_boot_id, now],
            )?;
            let mut stmt =
                tx.prepare("SELECT session_id FROM personal_web_sessions WHERE status = 'active'")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut active = std::collections::BTreeSet::new();
            for row in rows {
                active.insert(row?);
            }
            Ok(active)
        })
    }
}
