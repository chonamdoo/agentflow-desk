use crate::{
    DbError, DeskDb,
    write::{new_uuid, now_millis},
    write_bots::{estop_epoch_on_conn, is_estop_on_conn},
};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Owner {
    pub account: String,
    pub binding: String,
    pub stop_epoch: i64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Link {
    pub id: String,
    pub connector: String,
    pub subject: String,
    pub version: i64,
    pub owner: Owner,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Impact {
    pub target: Link,
    pub related: Vec<(String, String, i64)>,
    pub legacy: Vec<String>,
}

fn changed() -> DbError {
    DbError::Conflict {
        code: "permission_changed",
        message: "Connection changed".into(),
    }
}

fn validate(tx: &Connection, who: &Owner) -> Result<(), DbError> {
    let matches:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_assist_install_owner WHERE singleton=1 AND account_id=?1 AND binding_id=?2)",params![who.account,who.binding],|r|r.get(0))?;
    if !matches || is_estop_on_conn(tx)? || estop_epoch_on_conn(tx)? != who.stop_epoch {
        return Err(changed());
    }
    Ok(())
}

fn source(tx: &Connection, owner: &Owner, connector: &str) -> Result<Option<String>, DbError> {
    validate(tx, owner)?;
    let found: Option<Option<String>> = tx
        .query_row(
            "SELECT s.instance FROM external_connectors e
        LEFT JOIN personal_oauth_sources s ON s.connector=e.id AND s.owner=?1 AND s.binding=?2
        AND e.kind='gmail' AND e.state='connected' AND e.vault_ref IS NULL WHERE e.id=?3",
            params![owner.account, owner.binding, connector],
            |row| row.get(0),
        )
        .optional()?;
    match found {
        Some(None) => Err(changed()),
        other => Ok(other.flatten()),
    }
}

fn lookup(tx: &Connection, who: &Owner, connector: &str, id: &str) -> Result<Link, DbError> {
    source(tx, who, connector)?.ok_or_else(changed)?;
    tx.query_row("SELECT c.account,c.version FROM personal_connections c JOIN external_connectors e ON e.id=c.connector
        WHERE c.id=?1 AND c.connector=?2 AND c.status='active' AND c.owner=?3 AND c.binding=?4
        AND e.kind='gmail' AND e.state='connected'",params![id,connector,who.account,who.binding],
        |row|Ok(Link{id:id.to_owned(),connector:connector.to_owned(),subject:row.get(0)?,version:row.get(1)?,owner:who.clone()}))
        .optional()?.ok_or_else(changed)
}

fn impact(tx: &Connection, target: Link) -> Result<Impact, DbError> {
    let mut statement = tx.prepare(
        "SELECT c.id,c.connector,c.version FROM personal_connections c
        JOIN external_connectors e ON e.id=c.connector WHERE e.kind='gmail' AND c.status='active'
        AND c.owner=?1 AND c.binding=?2 AND c.account=?3 ORDER BY c.id",
    )?;
    let related = statement
        .query_map(
            params![target.owner.account, target.owner.binding, target.subject],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
        .collect::<Result<_, _>>()?;
    let mut query=tx.prepare("SELECT id FROM external_connectors WHERE kind='gmail' AND vault_ref IS NOT NULL ORDER BY id")?;
    let legacy = query
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(Impact {
        target,
        related,
        legacy,
    })
}

impl DeskDb {
    pub fn oauth_owner(&self, provision: bool) -> Result<Owner, DbError> {
        let (account, binding) = self
            .personal_install_owner(provision)?
            .ok_or_else(changed)?;
        self.with_conn(|tx| {
            let owner = Owner {
                account,
                binding,
                stop_epoch: estop_epoch_on_conn(tx)?,
            };
            validate(tx, &owner)?;
            Ok(owner)
        })
    }

    pub fn personal_oauth_source(
        &self,
        owner: &Owner,
        connector: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_write_tx(|tx| source(tx, owner, connector))
    }

    pub fn link_personal_google(
        &self,
        owner: &Owner,
        connector: &str,
        subject: &str,
        instance: Option<&str>,
        save: impl FnOnce(&str) -> Result<(), DbError>,
    ) -> Result<String, DbError> {
        if subject.is_empty()
            || subject.len() > 255
            || !subject.bytes().all(|v| v.is_ascii_graphic())
        {
            return Err(changed());
        }
        self.with_write_tx(|tx|{
            if source(tx,owner,connector)?.as_deref()!=instance{return Err(changed());}
            let id=new_uuid();
            if instance.is_none(){
            tx.execute("INSERT INTO external_connectors
                (id,kind,label,transport_mode,state,config_json_nonsecret,cursor_json,allowlist_json,created_at,updated_at)
                VALUES (?1,'gmail','Gmail','oauth_polling','connected','{}','{}','{\"ownerOnlyChat\":true}',?2,?2)
                ",params![connector,now_millis()])?;
            tx.execute("INSERT INTO personal_oauth_sources (connector,owner,binding,instance) VALUES (?1,?2,?3,?4)",
                params![connector,owner.account,owner.binding,new_uuid()])?;
            }
            let n=tx.execute("INSERT INTO personal_connections(id,owner,binding,connector,account,status)
                SELECT ?1,?2,?3,id,?5,'active' FROM external_connectors WHERE id=?4 AND kind='gmail' AND state='connected'
                ON CONFLICT(connector,account) WHERE status='active' DO NOTHING",params![id,owner.account,owner.binding,connector,subject])?;
            if n!=1{return Err(changed());}
            save(&id)?;
            Ok(id)
        })
    }

    pub fn oauth_link(&self, owner: &Owner, connector: &str, id: &str) -> Result<Link, DbError> {
        self.with_write_tx(|tx| lookup(tx, owner, connector, id))
    }

    pub fn with_current_oauth<T>(
        &self,
        link: &Link,
        action: impl FnOnce() -> T,
    ) -> Result<T, DbError> {
        self.with_write_tx(|tx| {
            if lookup(tx, &link.owner, &link.connector, &link.id)? != *link {
                return Err(changed());
            }
            Ok(action())
        })
    }

    pub fn oauth_impact(
        &self,
        owner: &Owner,
        connector: &str,
        id: &str,
    ) -> Result<Impact, DbError> {
        self.with_write_tx(|tx| impact(tx, lookup(tx, owner, connector, id)?))
    }

    pub fn confirm_oauth_revoke(&self, expected: &Impact) -> Result<(), DbError> {
        let link = &expected.target;
        self.with_write_tx(|tx|{
            let current=lookup(tx,&link.owner,&link.connector,&link.id)?;
            if impact(tx,current)?!=*expected{return Err(changed());}
            if tx.execute("UPDATE personal_connections SET status='pending',version=version+1,connector=NULL,account=NULL WHERE id=?1 AND status='active'",[&link.id])?!=1{return Err(changed());}
            Ok(())
        })
    }
}
