use super::*;
use crate::personal_workflow::current;
use af_desk_db_core::ensure_bot_exec_host_local_ready_on_conn;
use af_desk_db_core::{
    is_bot_conversation_unavailable_on_conn, resolve_default_bot_conversation_id_on_conn,
};

pub const DEVICE: &str = "chat:local";

pub struct Slot {
    boot: String,
    generation: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Turn {
    pub(super) conversation: String,
    bot: String,
    boot: String,
    generation: String,
    permit: ReadPermit,
    operation: Operation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    List,
    Detail,
    Calendar,
    ChannelHistory,
}

impl Operation {
    fn first(self) -> &'static str {
        match self {
            Self::List | Self::Detail => "mail.list",
            Self::Calendar => "calendar.availability",
            Self::ChannelHistory => "channel.history",
        }
    }
}

pub(super) fn check_conversation(
    tx: &Connection,
    bot: &str,
    conversation: &str,
) -> Result<(), DbError> {
    ensure_bot_exec_host_local_ready_on_conn(tx, bot)?;
    if is_bot_conversation_unavailable_on_conn(tx, bot, conversation, true, true)? {
        return Err(denied());
    }
    let exists:bool=tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_conversations WHERE bot_id=?1 AND conversation_id=?2 AND archived_at IS NULL)",
        params![bot,conversation],|r|r.get(0))?;
    if !exists && resolve_default_bot_conversation_id_on_conn(tx, bot)? != conversation {
        return Err(denied());
    }
    Ok(())
}

pub(super) fn check_turn(
    tx: &Connection,
    turn: &Turn,
    who: &ReadPrincipal,
    p: &ReadPermit,
    operation: &str,
) -> Result<(), DbError> {
    current(tx, &turn.boot)?;
    check_conversation(tx, &who.bot, &turn.conversation)?;
    if who.bot != turn.bot
        || who.device != DEVICE
        || turn.permit != *p
        || (operation != turn.operation.first()
            && !(turn.operation == Operation::Detail && operation == "mail.read"))
        || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM personal_chat_active WHERE singleton=1 AND generation=?1)",
            [&turn.generation],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(DbError::Conflict {
            code: "permission_changed",
            message: "Personal chat has changed.".into(),
        });
    }
    Ok(())
}

impl crate::AccessDb<'_> {
    pub fn personal_connector_available(&self, boot: &str) -> Result<bool, DbError> {
        if crate::personal_workflow::personal_workflow_available_on_handle(self, boot)? {
            return Ok(true);
        }
        self.with_conn(|tx|{
            current(tx,boot)?;
            if is_estop_on_conn(tx)? {return Ok(false);}
            let mut query=tx.prepare("SELECT p.bot,p.context_id FROM personal_read_permissions p
                JOIN bots b ON b.bot_id=p.bot AND b.state='active' AND b.policy_epoch=p.policy_epoch AND b.binding_generation=p.binding_generation
                JOIN personal_connections c ON c.id=p.connection_id AND c.status='active'
                JOIN personal_assist_install_owner o ON o.singleton=1 AND o.account_id=c.owner AND o.binding_id=c.binding
                LEFT JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
                LEFT JOIN external_connectors e ON e.id=c.connector AND e.state='connected'
                WHERE p.device=?1 AND p.context_kind='direct' AND ((s.instance IS NOT NULL) <> (e.id IS NOT NULL))
                AND ((p.operation='mail.list' AND (s.kind='gmail' OR e.kind='imap_smtp'))
                    OR (p.operation='calendar.availability' AND s.kind='google_calendar')
                    OR (p.operation='channel.history' AND e.kind='slack'))
                AND NOT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id=c.id)")?;
            let mut rows=query.query([DEVICE])?;
            while let Some(row)=rows.next()? {
                if check_conversation(tx,&row.get::<_,String>(0)?,&row.get::<_,String>(1)?).is_ok(){return Ok(true);}
            }
            Ok(false)
        })
    }

    pub fn reserve_personal_chat(&self, boot: &str) -> Result<Slot, DbError> {
        self.with_write_tx(|tx| {
            current(tx, boot)?;
            let generation = new_uuid();
            tx.execute(
                "INSERT INTO personal_chat_active(singleton,generation) VALUES(1,?1)
              ON CONFLICT(singleton) DO UPDATE SET generation=excluded.generation",
                [&generation],
            )?;
            Ok(Slot {
                boot: boot.to_string(),
                generation,
            })
        })
    }

    pub fn begin_personal_chat(
        &self,
        slot: Slot,
        id: &str,
        bot: &str,
        conversation: &str,
        operation: Operation,
    ) -> Result<ReadPrincipal, DbError> {
        let (owner, _) = crate::personal_access::personal_install_owner_on_handle(self, false)?
            .ok_or_else(denied)?;
        self.with_write_tx(|tx| {
            current(tx, &slot.boot)?;
            if !tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_chat_active WHERE singleton=1 AND generation=?1)",[&slot.generation],|row|row.get::<_,bool>(0))?{return Err(DbError::Conflict{code:"permission_changed",message:"A new request started.".into()});}
            check_conversation(tx, bot, conversation)?;
            let mut who = ReadPrincipal {
                owner,
                device: DEVICE.into(),
                bot: bot.into(),
                context: ReadContext::Direct(conversation.into()),
            };
            let permit = read_permit(tx, id, &who, operation.first(), None)?;
            if operation==Operation::Detail {
                read_permit(tx, id, &who, "mail.read", Some(&permit))?;
            }
            who.context = ReadContext::Chat(Turn {
                conversation: conversation.into(),
                bot: bot.into(),
                boot: slot.boot,
                generation:slot.generation,
                permit,
                operation,
            });
            Ok(who)
        })
    }

    pub fn interrupt_personal_chat(&self, boot: &str) -> Result<(), DbError> {
        let active = self.with_conn(|tx| {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_chat_active WHERE singleton=1)",
                [],
                |row| row.get::<_, bool>(0),
            )?)
        })?;
        if !active {
            return Ok(());
        }
        self.with_write_tx(|tx| {
            current(tx, boot)?;
            tx.execute("DELETE FROM personal_chat_active WHERE singleton=1", [])?;
            Ok(())
        })
    }

    pub fn finish_personal_chat<T>(
        &self,
        who: &ReadPrincipal,
        publish: impl FnOnce() -> T,
    ) -> Result<T, DbError> {
        let ReadContext::Chat(turn) = &who.context else {
            return Err(denied());
        };
        self.with_write_tx(|tx| {
            read_permit(
                tx,
                &turn.permit.connection,
                who,
                turn.operation.first(),
                Some(&turn.permit),
            )?;
            if turn.operation == Operation::Detail {
                read_permit(
                    tx,
                    &turn.permit.connection,
                    who,
                    "mail.read",
                    Some(&turn.permit),
                )?;
            }
            if tx.execute(
                "DELETE FROM personal_chat_active WHERE singleton=1 AND generation=?1",
                [&turn.generation],
            )? != 1
            {
                return Err(denied());
            }
            Ok(publish())
        })
    }
}
