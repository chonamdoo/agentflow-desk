use rusqlite::{Connection, OptionalExtension, params};

use af_desk_db_core::DbError;
use af_desk_db_core::new_uuid;
use af_desk_db_core::{estop_epoch_on_conn, is_estop_on_conn};

pub mod actions;
pub mod chat;
pub mod device;
mod management;
pub mod reply_drafts;

pub fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    af_desk_db_core::with_write_tx(conn, |tx| {
        let legacy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='personal_oauth_sources' AND instr(sql,?1)>0)",["CHECK(kind='gmail')"],|r|r.get(0))?;
        if legacy {
            tx.execute_batch(
                "DROP TRIGGER IF EXISTS personal_source_cleanup;
                DROP TRIGGER IF EXISTS personal_source_reserved;
                ALTER TABLE personal_oauth_sources RENAME TO personal_oauth_mail_legacy;",
            )?;
        }
        install_schema(tx)?;
        if legacy {
            tx.execute_batch(
                "INSERT INTO personal_oauth_sources(connector,kind,owner,binding,instance)
                SELECT connector,kind,owner,binding,instance FROM personal_oauth_mail_legacy;
                DROP TABLE personal_oauth_mail_legacy;",
            )?;
        }
        tx.execute("INSERT OR IGNORE INTO personal_connection_display(connection_id)
            SELECT c.id FROM personal_connections c
            LEFT JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
            LEFT JOIN external_connectors e ON e.id=c.connector AND e.kind='slack' AND e.state='connected'
            WHERE c.status='active' AND (s.connector IS NOT NULL OR e.id IS NOT NULL)
            ORDER BY c.rowid;",[])?;
        Ok(())
    })
}

fn install_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_connections (
            id TEXT PRIMARY KEY NOT NULL,
            owner TEXT NOT NULL,
            binding TEXT NOT NULL,
            connector TEXT,
            account TEXT,
            version INTEGER NOT NULL DEFAULT 1,
            status TEXT NOT NULL CHECK (status IN ('active','pending','removed'))
        );
        CREATE TABLE IF NOT EXISTS personal_oauth_sources (
            connector TEXT PRIMARY KEY NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('gmail','google_calendar')),
            owner TEXT NOT NULL,
            binding TEXT NOT NULL,
            instance TEXT NOT NULL UNIQUE
        );
        CREATE TABLE IF NOT EXISTS personal_connection_display (
            number INTEGER PRIMARY KEY AUTOINCREMENT,
            connection_id TEXT NOT NULL UNIQUE REFERENCES personal_connections(id) ON DELETE CASCADE,
            alias TEXT
        );
        CREATE TRIGGER IF NOT EXISTS personal_display_clear AFTER UPDATE OF status ON personal_connections
        WHEN NEW.status<>'active'
        BEGIN
            DELETE FROM personal_connection_display WHERE connection_id=NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS personal_source_reserved BEFORE INSERT ON external_connectors
        WHEN EXISTS(SELECT 1 FROM personal_oauth_sources WHERE connector=NEW.id)
        BEGIN
            SELECT RAISE(ABORT, 'reserved personal source');
        END;
        CREATE TABLE IF NOT EXISTS personal_oauth_suspended (
            connection_id TEXT PRIMARY KEY NOT NULL REFERENCES personal_connections(id) ON DELETE CASCADE
        );
        CREATE TRIGGER IF NOT EXISTS personal_source_cleanup AFTER UPDATE OF status ON personal_connections
        WHEN OLD.status='active' AND NEW.status<>'active'
        BEGIN
            DELETE FROM personal_oauth_suspended WHERE connection_id=OLD.id;
            DELETE FROM personal_oauth_sources WHERE connector=OLD.connector
                AND NOT EXISTS (SELECT 1 FROM personal_connections WHERE connector=OLD.connector AND status='active');
        END;
        CREATE INDEX IF NOT EXISTS personal_connection_source ON personal_connections(connector);
        CREATE UNIQUE INDEX IF NOT EXISTS personal_active_account
          ON personal_connections(connector, account) WHERE status='active';
        CREATE TABLE IF NOT EXISTS personal_read_permissions (
            connection_id TEXT NOT NULL REFERENCES personal_connections(id) ON DELETE CASCADE,
            device TEXT NOT NULL,
            bot TEXT NOT NULL,
            policy_epoch INTEGER NOT NULL,
            binding_generation INTEGER NOT NULL,
            context_kind TEXT NOT NULL CHECK(context_kind IN ('direct','workflow')),
            context_id TEXT NOT NULL,
            operation TEXT NOT NULL,
            PRIMARY KEY (connection_id,device,bot,context_kind,context_id,operation)
        );
        CREATE TABLE IF NOT EXISTS personal_chat_active (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),generation TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS personal_workflow_server (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), boot TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS personal_workflow_attempts (
            run_id TEXT PRIMARY KEY NOT NULL REFERENCES workflow_runs(workflow_run_id) ON DELETE CASCADE,
            boot TEXT NOT NULL, connection_id TEXT NOT NULL, permission_version INTEGER NOT NULL,
            stop_epoch INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS personal_pending_connector_cleanup (
            connection_id TEXT PRIMARY KEY NOT NULL REFERENCES personal_connections(id) ON DELETE CASCADE,
            connector_id TEXT NOT NULL
        );
        CREATE TRIGGER IF NOT EXISTS personal_clear_permissions
        AFTER UPDATE OF status ON personal_connections WHEN NEW.status <> 'active'
        BEGIN
            DELETE FROM personal_read_permissions WHERE connection_id = NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS personal_connector_deleted BEFORE DELETE ON external_connectors
        BEGIN
            UPDATE personal_connections SET status = 'pending', version = version + 1,
                account = NULL, connector = NULL WHERE connector = OLD.id AND status = 'active';
        END;
        CREATE TRIGGER IF NOT EXISTS personal_connector_changed
        BEFORE UPDATE OF state, kind, vault_ref, config_json_nonsecret, allowlist_json ON external_connectors
        WHEN (OLD.state='connected' AND NEW.state<>'connected') OR NEW.kind IS NOT OLD.kind OR NEW.vault_ref IS NOT OLD.vault_ref
            OR NEW.config_json_nonsecret IS NOT OLD.config_json_nonsecret
            OR NEW.allowlist_json IS NOT OLD.allowlist_json
        BEGIN
            UPDATE personal_connections SET status = 'pending', version = version + 1,
                account = NULL, connector = NULL WHERE connector = OLD.id AND status = 'active';
        END;"
    )?;
    device::install_schema(conn)?;
    conn.execute_batch(actions::SCHEMA_SQL)?;
    actions::ensure_schema_columns(conn)?;
    reply_drafts::install_schema(conn)?;
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub enum ReadContext {
    Direct(String),
    Chat(chat::Turn),
    Workflow(String),
    Attempt(crate::personal_workflow::Attempt),
}

impl ReadContext {
    pub fn parts(&self) -> (&'static str, &str) {
        match self {
            Self::Chat(turn) => ("direct", &turn.conversation),
            Self::Direct(id) => ("direct", id),
            Self::Attempt(a) => ("workflow", &a.workflow),
            Self::Workflow(id) => ("workflow", id),
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct ReadPrincipal {
    pub owner: String,
    pub device: String,
    pub bot: String,
    pub context: ReadContext,
}

#[derive(Clone, Eq, PartialEq)]
pub struct ReadPermit {
    pub connection: String,
    pub connector: String,
    pub kind: String,
    pub account: String,
    pub(crate) version: i64,
    pub(crate) stop_epoch: i64,
    binding: String,
}

impl ReadPermit {
    pub fn permission_version(&self) -> i64 {
        self.version
    }

    pub fn stop_epoch(&self) -> i64 {
        self.stop_epoch
    }
}

fn missing() -> DbError {
    DbError::NotFound {
        code: "personal_connection_not_found",
        message: "Connection not found".into(),
    }
}

fn denied() -> DbError {
    DbError::Forbidden {
        code: "personal_read_denied",
        message: "Personal read not allowed".into(),
    }
}

fn owner_binding(tx: &Connection, owner: &str) -> Result<String, DbError> {
    tx.query_row(
        "SELECT binding_id FROM personal_assist_install_owner
        WHERE singleton = 1 AND account_id = ?1",
        [owner],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(missing)
}

pub struct ImapLinkSnapshot {
    pub estop_epoch: i64,
    pub config_json: String,
    pub vault_ref: Option<String>,
    pub updated_at: i64,
}

pub struct ImapLinkCheck<'a> {
    pub expected_estop_epoch: i64,
    pub expected_config_json: &'a str,
    pub expected_vault_ref: Option<&'a str>,
    pub expected_updated_at: i64,
}

impl crate::AccessDb<'_> {
    pub fn link_verified_personal_account(
        &self,
        owner: &str,
        connector: &str,
        account: &str,
    ) -> Result<String, DbError> {
        if account.trim().is_empty()
            || account.trim() != account
            || account.len() > 256
            || account.chars().any(char::is_control)
        {
            return Err(denied());
        }
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            let id = new_uuid();
            let n = tx.execute(
                "INSERT INTO personal_connections (id,owner,binding,connector,account,status)
                SELECT ?1,?2,?3,id,?5,'active' FROM external_connectors WHERE id=?4 AND state='connected'
                ON CONFLICT(connector, account) WHERE status='active' DO NOTHING",
                params![id,owner,binding,connector,account])?;
            if n != 1 { return Err(missing()); }
            tx.execute(
                "INSERT OR IGNORE INTO personal_connection_display(connection_id) VALUES(?1)",
                [&id],
            )?;
            Ok(id)
        })
    }

    pub fn imap_link_snapshot(&self, connector: &str) -> Result<Option<ImapLinkSnapshot>, DbError> {
        self.with_conn(|tx| {
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Emergency stop is active".into(),
                });
            }
            let estop_epoch = estop_epoch_on_conn(tx)?;
            let row = tx
                .query_row(
                    "SELECT config_json_nonsecret, vault_ref, updated_at \
                     FROM external_connectors \
                     WHERE id = ?1 AND kind = 'imap_smtp' AND state = 'connected'",
                    [connector],
                    |r| {
                        Ok(ImapLinkSnapshot {
                            estop_epoch,
                            config_json: r.get(0)?,
                            vault_ref: r.get(1)?,
                            updated_at: r.get(2)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn link_verified_imap_account(
        &self,
        owner: &str,
        connector: &str,
        account: &str,
        check: &ImapLinkCheck<'_>,
    ) -> Result<String, DbError> {
        if account.trim().is_empty()
            || account.trim() != account
            || account.len() > 256
            || account.chars().any(char::is_control)
        {
            return Err(denied());
        }
        self.with_write_tx(|tx| {
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Emergency stop is active".into(),
                });
            }
            if estop_epoch_on_conn(tx)? != check.expected_estop_epoch {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Emergency stop state changed during IMAP verification".into(),
                });
            }
            let binding = owner_binding(tx, owner)?;
            let row = tx
                .query_row(
                    "SELECT kind, state, config_json_nonsecret, vault_ref, updated_at \
                     FROM external_connectors WHERE id = ?1",
                    [connector],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    },
                )
                .optional()?
                .ok_or_else(missing)?;
            if row.0 != "imap_smtp" || row.1 != "connected" {
                return Err(missing());
            }
            if row.2 != check.expected_config_json
                || row.3.as_deref() != check.expected_vault_ref
                || row.4 != check.expected_updated_at
            {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Connector configuration changed during IMAP verification".into(),
                });
            }
            let already_active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_connections \
                 WHERE connector = ?1 AND account = ?2 AND status = 'active')",
                params![connector, account],
                |r| r.get(0),
            )?;
            if already_active {
                return Err(DbError::Conflict {
                    code: "already_linked",
                    message: "This IMAP account is already linked".into(),
                });
            }
            let id = new_uuid();
            let n = tx.execute(
                "INSERT INTO personal_connections (id,owner,binding,connector,account,status)
                 VALUES (?1,?2,?3,?4,?5,'active')",
                params![id, owner, binding, connector, account],
            )?;
            if n != 1 {
                return Err(missing());
            }
            tx.execute(
                "INSERT OR IGNORE INTO personal_connection_display(connection_id) VALUES(?1)",
                [&id],
            )?;
            Ok(id)
        })
    }

    pub fn set_personal_read_permission(
        &self,
        id: &str,
        who: &ReadPrincipal,
        operation: &str,
        allow: bool,
    ) -> Result<(), DbError> {
        let (kind, context) = who.context.parts();
        if allow
            && !(matches!(operation, "mail.list" | "mail.read")
                || (who.device == chat::DEVICE
                    && kind == "direct"
                    && matches!(operation, "calendar.availability" | "channel.history")))
        {
            return Err(denied());
        }
        if [who.device.as_str(), who.bot.as_str(), context, operation]
            .iter()
            .any(|v| v.trim().is_empty() || v.len() > 256)
        {
            return Err(denied());
        }
        let expected = if allow && who.device == chat::DEVICE {
            Some(self.with_conn(|tx|{
                let binding=owner_binding(tx,&who.owner)?;
                let version=tx.query_row("SELECT version FROM personal_connections WHERE id=?1 AND owner=?2 AND binding=?3 AND status='active'",params![id,who.owner,binding],|r|r.get::<_,i64>(0)).optional()?.ok_or_else(missing)?;
                Ok((version,estop_epoch_on_conn(tx)?))
            })?)
        } else {
            None
        };
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, &who.owner)?;
            if let Some((version,stop))=expected && (is_estop_on_conn(tx)? || estop_epoch_on_conn(tx)?!=stop ||
                !tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_connections WHERE id=?1 AND version=?2 AND status='active')",params![id,version],|r|r.get::<_,bool>(0))?){
                return Err(DbError::Conflict{code:"permission_changed",message:"Permission changed".into()});
            }
            if allow && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id=?1)",[id],|r|r.get::<_,bool>(0)
            )? { return Err(denied()); }
            if tx.execute("UPDATE personal_connections SET version=version+1
                WHERE id=?1 AND owner=?2 AND binding=?3 AND status='active'", params![id,who.owner,binding])? != 1 {
                return Err(missing());
            }
            if allow && kind=="direct" && who.device==chat::DEVICE {
                chat::check_conversation(tx,&who.bot,context)?;
                let kind_ok = if operation == "channel.history" {
                    tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM personal_connections c JOIN external_connectors e
                        ON e.id=c.connector AND e.kind='slack' AND e.state='connected' WHERE c.id=?1)",
                        [id],
                        |r| r.get::<_, bool>(0),
                    )?
                } else if operation == "calendar.availability" {
                    tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM personal_connections c JOIN personal_oauth_sources s
                         ON c.connector=s.connector AND c.owner=s.owner AND c.binding=s.binding
                         WHERE c.id=?1 AND s.kind='google_calendar')",
                        [id],
                        |r| r.get::<_, bool>(0),
                    )?
                } else {
                    tx.query_row(
                        "SELECT EXISTS(
                            SELECT 1 FROM personal_connections c
                            LEFT JOIN personal_oauth_sources s
                              ON c.connector=s.connector AND c.owner=s.owner AND c.binding=s.binding
                            LEFT JOIN external_connectors e
                              ON e.id=c.connector AND e.state='connected'
                            WHERE c.id=?1 AND (s.kind='gmail' OR e.kind='imap_smtp')
                        )",
                        [id],
                        |r| r.get::<_, bool>(0),
                    )?
                };
                if !kind_ok {
                    return Err(denied());
                }
            }
            if kind=="workflow" && who.device.starts_with("local:") {
                if allow {
                    af_desk_db_core::ensure_bot_exec_host_local_ready_on_conn(tx,&who.bot)?;
                }
                if allow && !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM workflow_definitions d
                     JOIN personal_connections c ON c.id=?1
                     JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
                     WHERE d.bot_id=?2 AND d.workflow_id=?3 AND d.enabled=1 AND s.kind='gmail'
                     AND printf('local:%d:%s',d.version,d.definition_sha256)=?4
                     AND json_extract(d.definition_json,'$.steps[0].connectorId')=?1
                     AND json_extract(d.definition_json,'$.steps[0].operation')=?5)",
                    params![id,who.bot,context,who.device,operation], |r|r.get::<_,bool>(0))? {return Err(denied());}
                tx.execute("DELETE FROM personal_read_permissions WHERE connection_id=?1 AND bot=?2
                    AND context_kind='workflow' AND context_id=?3 AND operation=?4 AND device GLOB 'local:*'",
                    params![id,who.bot,context,operation])?;
            }
            let values = params![id,who.device,who.bot,kind,context,operation];
            tx.execute("DELETE FROM personal_read_permissions WHERE connection_id=?1 AND device=?2
                AND bot=?3 AND context_kind=?4 AND context_id=?5 AND operation=?6", values)?;
            if allow && tx.execute("INSERT INTO personal_read_permissions
                (connection_id,device,bot,context_kind,context_id,operation,policy_epoch,binding_generation)
                SELECT ?1,?2,?3,?4,?5,?6,policy_epoch,binding_generation FROM bots
                WHERE bot_id=?3 AND state='active'",values)? != 1 {
                return Err(denied());
            }
            Ok(())
        })
    }

    pub fn with_personal_read<T>(
        &self,
        id: &str,
        who: &ReadPrincipal,
        operation: &str,
        expected: Option<&ReadPermit>,
        commit: impl FnOnce(ReadPermit) -> T,
    ) -> Result<T, DbError> {
        if who.device == chat::DEVICE && !matches!(who.context, ReadContext::Chat(_)) {
            return Err(denied());
        }
        if matches!(who.context, ReadContext::Workflow(_)) && who.device.starts_with("local:") {
            return Err(denied());
        }
        self.with_write_tx(|tx| read_permit(tx, id, who, operation, expected).map(commit))
    }

    pub fn revoke_personal_connection(&self, owner: &str, id: &str) -> Result<bool, DbError> {
        let now = af_desk_db_core::now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            tx.execute(
                "INSERT OR IGNORE INTO personal_pending_connector_cleanup(connection_id, connector_id)
                 SELECT c.id, e.id FROM personal_connections c
                 JOIN external_connectors e ON e.id = c.connector
                 WHERE c.id = ?1 AND c.owner = ?2 AND c.binding = ?3
                   AND c.status = 'active' AND e.kind = 'imap_smtp'",
                params![id, owner, binding],
            )?;
            actions::revoke_pending_personal_actions_for_connection_on_tx(tx, id, owner, now)?;
            tx.execute("UPDATE personal_connections SET status='pending',version=version+1,
                connector=NULL, account=NULL WHERE id=?1 AND owner=?2 AND binding=?3 AND status='active'",
                params![id,owner,binding])?;
            tx.query_row("SELECT status='pending' FROM personal_connections
                WHERE id=?1 AND owner=?2 AND binding=?3",params![id,owner,binding], |r|r.get(0))
                .optional()?.ok_or_else(missing)
        })
    }

    pub fn personal_connection_kind(
        &self,
        owner: &str,
        id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|tx| {
            let Some(binding) = tx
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
            Ok(tx
                .query_row(
                    "SELECT COALESCE(e.kind, s.kind)
                     FROM personal_connections c
                     LEFT JOIN external_connectors e ON e.id = c.connector
                     LEFT JOIN personal_oauth_sources s
                       ON s.connector = c.connector AND s.owner = c.owner AND s.binding = c.binding
                     WHERE c.id = ?1 AND c.owner = ?2 AND c.binding = ?3 AND c.status = 'active'
                       AND ((e.id IS NOT NULL) <> (s.instance IS NOT NULL))",
                    params![id, owner, binding],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    pub fn personal_connection_imap_source(
        &self,
        owner: &str,
        id: &str,
    ) -> Result<Option<(String, String)>, DbError> {
        self.with_conn(|tx| {
            let Some(binding) = tx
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
            let active = tx
                .query_row(
                    "SELECT e.id, COALESCE(json_extract(e.config_json_nonsecret, '$.imapHost'), '')
                     FROM personal_connections c
                     JOIN external_connectors e ON e.id = c.connector
                     WHERE c.id = ?1 AND c.owner = ?2 AND c.binding = ?3
                       AND c.status = 'active' AND e.kind = 'imap_smtp'",
                    params![id, owner, binding],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?;
            if active.is_some() {
                return Ok(active);
            }
            Ok(tx
                .query_row(
                    "SELECT p.connector_id, COALESCE(json_extract(e.config_json_nonsecret, '$.imapHost'), '')
                     FROM personal_pending_connector_cleanup p
                     JOIN personal_connections c ON c.id = p.connection_id
                     LEFT JOIN external_connectors e ON e.id = p.connector_id
                     WHERE p.connection_id = ?1 AND c.owner = ?2 AND c.binding = ?3
                       AND c.status = 'pending'",
                    params![id, owner, binding],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?)
        })
    }

    pub fn finish_personal_cleanup(&self, owner: &str, id: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            if tx.execute(
                "UPDATE personal_connections SET status='removed'
                WHERE id=?1 AND owner=?2 AND binding=?3 AND status IN ('pending','removed')",
                params![id, owner, binding],
            )? != 1
            {
                return Err(missing());
            }
            tx.execute(
                "DELETE FROM personal_pending_connector_cleanup WHERE connection_id = ?1",
                [id],
            )?;
            Ok(())
        })
    }
}

pub fn verify_connector_owner(tx: &Connection, connector: &str) -> Result<(), DbError> {
    let mismatch: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_connections c
           WHERE c.connector=?1 AND c.status='active'
           AND NOT EXISTS(SELECT 1 FROM personal_assist_install_owner o
                WHERE o.singleton=1 AND o.account_id=c.owner AND o.binding_id=c.binding))",
        [connector],
        |r| r.get(0),
    )?;
    if mismatch {
        return Err(missing());
    }
    Ok(())
}

pub fn read_permit(
    tx: &Connection,
    id: &str,
    who: &ReadPrincipal,
    operation: &str,
    expected: Option<&ReadPermit>,
) -> Result<ReadPermit, DbError> {
    if is_estop_on_conn(tx)? {
        return Err(denied());
    }
    let binding = owner_binding(tx, &who.owner)?;
    let (kind, context) = who.context.parts();
    let stop_epoch = estop_epoch_on_conn(tx)?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_connections WHERE id=?1 AND owner=?2 AND binding=?3 AND status='active')", params![id,who.owner,binding], |r|r.get::<_,bool>(0))? {
                return Err(missing());
            }
    let permit = tx.query_row(
                "SELECT c.connector, COALESCE(e.kind,s.kind), c.account, c.version
                 FROM personal_connections c
                 JOIN personal_read_permissions p ON p.connection_id=c.id
                 LEFT JOIN external_connectors e ON e.id=c.connector AND e.state='connected'
                 LEFT JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
                 JOIN bots b ON b.bot_id=p.bot AND b.state='active'
                    AND b.policy_epoch=p.policy_epoch AND b.binding_generation=p.binding_generation
                 WHERE c.id=?1 AND c.owner=?2 AND c.binding=?3 AND c.status='active'
                    AND ((e.id IS NOT NULL) <> (s.instance IS NOT NULL))
                    AND NOT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id=c.id)
                    AND p.device=?4 AND p.bot=?5 AND p.context_kind=?6 AND p.context_id=?7 AND p.operation=?8",
                params![id,who.owner,binding,who.device,who.bot,kind,context,operation],
                |r| Ok(ReadPermit { connection: id.into(), connector: r.get(0)?, kind: r.get(1)?,
                    account:r.get(2)?, version:r.get(3)?, stop_epoch, binding:binding.clone() })
            ).optional()?.ok_or_else(denied)?;
    if expected.is_some_and(|before| before != &permit) {
        return Err(DbError::Conflict {
            code: "permission_changed",
            message: "Permission changed".into(),
        });
    }

    if let ReadContext::Chat(turn) = &who.context {
        chat::check_turn(tx, turn, who, &permit, operation)?;
    }
    if let ReadContext::Attempt(a) = &who.context {
        crate::personal_workflow::check_attempt(tx, a, &permit, who)?;
    }
    Ok(permit)
}

pub(crate) fn is_personal_connector_on_conn(
    tx: &Connection,
    connector_id: &str,
) -> Result<bool, DbError> {
    let has_conn: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_connections WHERE connector = ?1)",
        [connector_id],
        |r| r.get(0),
    )?;
    if has_conn {
        return Ok(true);
    }
    let oauth_src: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_oauth_sources WHERE connector = ?1)",
        [connector_id],
        |r| r.get(0),
    )?;
    Ok(oauth_src)
}

impl crate::AccessDb<'_> {
    pub fn is_personal_connector(&self, connector_id: &str) -> Result<bool, DbError> {
        self.with_conn(|tx| is_personal_connector_on_conn(tx, connector_id))
    }
}
