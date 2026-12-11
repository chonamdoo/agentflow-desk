use serde::Deserialize;
use serde_json::Value;

fn effective_write_scope_for_bot(
    db: &af_desk_db::DeskDb,
    disabled: &[String],
    bot: &Value,
) -> Result<af_protocol::bots::BotEffectiveWriteScope, af_desk_db::DbError> {
    let context = crate::bot_chat_runner::bot_turn_context_for_direct_body(bot, &Value::Null);
    let preference = bot
        .get("providerPreference")
        .and_then(|raw| {
            <Option<af_desk_db::read_bots::BotProviderPreference> as Deserialize>::deserialize(raw)
                .ok()
        })
        .flatten()
        .unwrap_or_default();
    let provider_id =
        match crate::bot_chat_runner::resolve_bot_provider_with(db, preference, disabled) {
            Ok((id, _, _)) => Some(id),
            Err(
                af_desk_db::DbError::Conflict {
                    code: "provider_disabled",
                    ..
                }
                | af_desk_db::DbError::InvalidInput {
                    code: "unknown_provider",
                    ..
                },
            ) => None,
            Err(err) => return Err(err),
        };
    let bot_id = bot.get("botId").and_then(Value::as_str).unwrap_or_default();
    let cwd_kind = crate::bot_chat_runner::precheck_cwd_kind(db, bot_id, context, None)?;
    let gate = crate::bot_chat_runner::gate_bot_turn(
        db.data_dir(),
        bot,
        provider_id.as_deref(),
        context,
        cwd_kind,
    );
    let direct = match (gate.blocked_by, &gate.turn.write_scope) {
        (Some(capability), af_protocol::bots::BotDirectWriteScope::ReadOnly { reason }) => {
            af_protocol::bots::BotDirectWriteScope::unavailable(*reason, capability)
        }
        (Some(capability), _) => af_protocol::bots::BotDirectWriteScope::unavailable(
            af_protocol::bots::BotWriteScopeReason::AsConfigured,
            capability,
        ),
        (None, scope) => scope.clone(),
    };
    Ok(af_protocol::bots::BotEffectiveWriteScope { direct })
}

fn disabled_providers_for(db: &af_desk_db::DeskDb) -> Vec<String> {
    db.data_dir()
        .map(af_desk_db::settings::read_disabled_providers)
        .unwrap_or_default()
}

fn attach_effective_write_scope_with(
    db: &af_desk_db::DeskDb,
    disabled: &[String],
    bot: &mut Value,
) -> Result<(), af_desk_db::DbError> {
    let scope = effective_write_scope_for_bot(db, disabled, bot)?;
    let value = serde_json::to_value(scope)?;
    if let Some(obj) = bot.as_object_mut() {
        obj.insert("effectiveWriteScope".to_string(), value);
    }
    Ok(())
}

pub(crate) fn with_effective_write_scope(
    db: &af_desk_db::DeskDb,
    mut bot: Value,
) -> Result<Value, af_desk_db::DbError> {
    attach_effective_write_scope_with(db, &disabled_providers_for(db), &mut bot)?;
    Ok(bot)
}

pub(crate) fn with_effective_write_scopes(
    db: &af_desk_db::DeskDb,
    mut bots: Vec<Value>,
) -> Result<Vec<Value>, af_desk_db::DbError> {
    let disabled = disabled_providers_for(db);
    for bot in &mut bots {
        attach_effective_write_scope_with(db, &disabled, bot)?;
    }
    Ok(bots)
}
