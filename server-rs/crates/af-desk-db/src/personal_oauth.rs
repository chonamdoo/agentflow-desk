use crate::{
    DbError, DeskDb,
    write::new_uuid,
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
    pub kind: String,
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
    let reserved: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM external_connectors WHERE id=?1)
         OR EXISTS(SELECT 1 FROM personal_oauth_sources WHERE connector=?1 AND (owner<>?2 OR binding<>?3))",
        params![connector, owner.account, owner.binding], |row|row.get(0))?;
    if reserved {
        return Err(changed());
    }
    Ok(tx
        .query_row(
            "SELECT instance FROM personal_oauth_sources WHERE connector=?1",
            [connector],
            |row| row.get(0),
        )
        .optional()?)
}

fn source_kind(
    tx: &Connection,
    owner: &Owner,
    connector: &str,
    kind: &str,
) -> Result<Option<String>, DbError> {
    let instance = source(tx, owner, connector)?;
    if !matches!(kind,"gmail"|"google_calendar") || (instance.is_some() &&
        !tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_oauth_sources WHERE connector=?1 AND kind=?2)",[connector,kind],|row|row.get::<_,bool>(0))?) {return Err(changed());}
    Ok(instance)
}

fn lookup(tx: &Connection, who: &Owner, connector: &str, id: &str) -> Result<Link, DbError> {
    source(tx, who, connector)?.ok_or_else(changed)?;
    tx.query_row(
        "SELECT c.account,c.version,s.kind FROM personal_connections c JOIN personal_oauth_sources s ON s.connector=c.connector
        WHERE c.id=?1 AND c.connector=?2 AND c.status='active' AND c.owner=?3 AND c.binding=?4
        ",
        params![id, connector, who.account, who.binding],
        |row| {
            Ok(Link {
                id: id.to_owned(),
                connector: connector.to_owned(),
                subject: row.get(0)?,
                kind: row.get(2)?,
                version: row.get(1)?,
                owner: who.clone(),
            })
        },
    )
    .optional()?
    .ok_or_else(changed)
}

fn impact(tx: &Connection, target: Link) -> Result<Impact, DbError> {
    let mut statement = tx.prepare(
        "SELECT c.id,c.connector,c.version FROM personal_connections c
        JOIN personal_oauth_sources s ON s.connector=c.connector WHERE c.status='active'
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

    pub fn google_source(
        &self,
        owner: &Owner,
        connector: &str,
        kind: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_write_tx(|tx| source_kind(tx, owner, connector, kind))
    }

    pub fn link_personal_google(
        &self,
        owner: &Owner,
        connector: &str,
        subject: &str,
        instance: Option<&str>,
        save: impl FnOnce(&str) -> Result<(), DbError>,
    ) -> Result<String, DbError> {
        self.link_google_service(owner, connector, "gmail", subject, instance, save)
    }

    pub fn link_google_service(
        &self,
        owner: &Owner,
        connector: &str,
        kind: &str,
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
            if source_kind(tx,owner,connector,kind)?.as_deref()!=instance{return Err(changed());}
            let id=new_uuid();
            if instance.is_none(){
            tx.execute("INSERT INTO personal_oauth_sources (connector,owner,binding,instance,kind) VALUES (?1,?2,?3,?4,?5)",
                params![connector,owner.account,owner.binding,new_uuid(),kind])?;
            }
            let n=tx.execute("INSERT INTO personal_connections(id,owner,binding,connector,account,status)
                VALUES (?1,?2,?3,?4,?5,'active')
                ON CONFLICT(connector,account) WHERE status='active' DO NOTHING",params![id,owner.account,owner.binding,connector,subject])?;
            if n!=1{return Err(changed());}
            tx.execute("INSERT INTO personal_connection_display(connection_id) VALUES (?1)",[&id])?;
            save(&id)?;
            Ok(id)
        })
    }

    pub fn oauth_link(&self, owner: &Owner, connector: &str, id: &str) -> Result<Link, DbError> {
        self.with_write_tx(|tx| {
            let link = lookup(tx, owner, connector, id)?;
            let blocked: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if blocked {
                return Err(changed());
            }
            Ok(link)
        })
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

    pub fn upgrade_google_oauth_connection(
        &self,
        link: &Link,
        subject: &str,
        save: impl FnOnce() -> Result<(), DbError>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            if lookup(tx, &link.owner, &link.connector, &link.id)? != *link
                || link.subject != subject
            {
                return Err(changed());
            }
            let blocked: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id=?1)",
                [&link.id],
                |r| r.get(0),
            )?;
            if blocked {
                return Err(changed());
            }
            tx.execute(
                "UPDATE personal_connections SET version=version+1 WHERE id=?1",
                [&link.id],
            )?;
            save()?;
            Ok(())
        })
    }

    pub fn suspend_personal_oauth(&self, link: &Link) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            if lookup(tx, &link.owner, &link.connector, &link.id)? != *link {
                return Err(changed());
            }
            tx.execute(
                "INSERT OR IGNORE INTO personal_oauth_suspended(connection_id) VALUES (?1)",
                [&link.id],
            )?;
            tx.execute(
                "UPDATE personal_connections SET version=version+1 WHERE id=?1",
                [&link.id],
            )?;
            tx.execute(
                "DELETE FROM personal_read_permissions WHERE connection_id=?1",
                [&link.id],
            )?;
            Ok(())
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
