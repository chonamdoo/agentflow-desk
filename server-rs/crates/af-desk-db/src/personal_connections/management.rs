use super::*;
use crate::personal_oauth::{Link, Owner};
use serde_json::{Value, json};

fn owner(tx: &Connection) -> Result<Option<Owner>, DbError> {
    if is_estop_on_conn(tx)? {
        return Err(denied());
    }
    let stop_epoch = estop_epoch_on_conn(tx)?;
    Ok(tx
        .query_row(
            "SELECT account_id,binding_id FROM personal_assist_install_owner WHERE singleton=1",
            [],
            |row| {
                Ok(Owner {
                    account: row.get(0)?,
                    binding: row.get(1)?,
                    stop_epoch,
                })
            },
        )
        .optional()?)
}

fn assignments(tx: &Connection, link: &Link) -> Result<Vec<Value>, DbError> {
    let mut query=tx.prepare("SELECT p.bot,p.context_kind,p.context_id,p.operation,p.device,
        EXISTS(SELECT 1 FROM workflow_definitions d WHERE d.bot_id=p.bot AND d.workflow_id=p.context_id AND d.enabled=1
        AND printf('local:%d:%s',d.version,d.definition_sha256)=p.device
        AND json_extract(d.definition_json,'$.steps[0].connectorId')=p.connection_id
        AND json_extract(d.definition_json,'$.steps[0].operation')=p.operation)
        FROM personal_read_permissions p WHERE p.connection_id=?1 ORDER BY p.bot,p.context_kind,p.context_id,p.operation")?;
    let mut rows = query.query([&link.id])?;
    let mut grants = Vec::new();
    while let Some(row) = rows.next()? {
        let bot: String = row.get(0)?;
        let kind: String = row.get(1)?;
        let id: String = row.get(2)?;
        let op: String = row.get(3)?;
        let device: String = row.get(4)?;
        let (context, ready) = match kind.as_str() {
            "direct" if device == chat::DEVICE => (
                ReadContext::Direct(id.clone()),
                chat::check_conversation(tx, &bot, &id).is_ok(),
            ),
            "workflow" if device.starts_with("local:") => (
                ReadContext::Workflow(id.clone()),
                row.get::<_, bool>(5)?
                    && crate::read_bots::ensure_bot_exec_host_local_ready_on_conn(tx, &bot).is_ok(),
            ),
            _ => continue,
        };
        let who = ReadPrincipal {
            owner: link.owner.account.clone(),
            device,
            bot,
            context,
        };
        let valid = ready
            && matches!(
                (link.kind.as_str(), kind.as_str(), op.as_str()),
                ("gmail", "workflow" | "direct", "mail.list")
                    | ("gmail", "direct", "mail.read")
                    | ("google_calendar", "direct", "calendar.availability")
            )
            && read_permit(tx, &link.id, &who, &op, None).is_ok()
            && (op != "mail.read" || read_permit(tx, &link.id, &who, "mail.list", None).is_ok());
        grants.push(
            json!({"botId":who.bot,"contextKind":kind,"contextId":id,"operation":op,"valid":valid}),
        );
    }
    Ok(grants)
}

impl DeskDb {
    pub fn personal_management<T>(
        &self,
        inspect: impl Fn(&Link, bool) -> Value,
        finish: impl FnOnce(Vec<Value>) -> T,
    ) -> Result<T, DbError> {
        self.with_write_tx(|tx|{
            let Some(owner)=owner(tx)? else{return Ok(finish(Vec::new()));};
            let mut query=tx.prepare("SELECT c.id,c.status,c.connector,c.account,c.version,s.kind,d.number,d.alias,
                EXISTS(SELECT 1 FROM personal_oauth_suspended u WHERE u.connection_id=c.id)
                FROM personal_connections c LEFT JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
                LEFT JOIN personal_connection_display d ON d.connection_id=c.id
                WHERE c.owner=?1 AND c.binding=?2 AND (c.status='pending' OR (c.status='active' AND s.kind IS NOT NULL))
                ORDER BY d.number,c.id")?;
            let mut rows=query.query(params![owner.account,owner.binding])?;
            let mut result=Vec::new();
            while let Some(row)=rows.next()?{
                let id:String=row.get(0)?;
                if row.get::<_,String>(1)?=="pending" {
                    result.push(json!({"connectionId":id,"status":"cleanup_pending"}));
                    continue;
                }
                let link=Link{id,owner:owner.clone(),connector:row.get(2)?,subject:row.get(3)?,version:row.get(4)?,kind:row.get(5)?};
                let mut page=inspect(&link,row.get(8)?);
                page["connectionId"]=json!(link.id);
                page["connectorId"]=json!(link.connector);
                page["kind"]=json!(link.kind);
                page["number"]=json!(row.get::<_,i64>(6)?);
                page["alias"]=json!(row.get::<_,Option<String>>(7)?);
                page["version"]=json!(link.version);
                let grants=assignments(tx,&link)?;
                if page["status"]=="connected" && grants.iter().any(|g|g["valid"]==true) {
                    page["status"]=json!("readable");
                }
                page["grants"]=Value::Array(grants);
                result.push(page);
            }
            Ok(finish(result))
        })
    }

    pub fn set_personal_alias(&self, id: &str, version: i64, alias: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx|{
            let owner=owner(tx)?.ok_or_else(missing)?;
            let actual=tx.query_row("SELECT c.version FROM personal_connections c JOIN personal_connection_display d ON d.connection_id=c.id
                JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
                WHERE c.id=?1 AND c.owner=?2 AND c.binding=?3 AND c.status='active'",params![id,owner.account,owner.binding],|row|row.get::<_,i64>(0)).optional()?.ok_or_else(missing)?;
            if actual!=version{return Err(DbError::Conflict{code:"permission_changed",message:"Connection changed".into()});}
            if tx.execute("UPDATE personal_connection_display SET alias=NULLIF(?2,'') WHERE connection_id=?1",params![id,alias])?!=1 {return Err(missing());}
            tx.execute("UPDATE personal_connections SET version=version+1 WHERE id=?1",[id])?;
            Ok(())
        })
    }
}
