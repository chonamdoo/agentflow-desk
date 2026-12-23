use af_desk_db::bot_answer_source::BotAnswerSelection;
use af_desk_db::{DbError, DeskDb};
use af_protocol::policy::PolicyDenyReason;
use serde_json::{Value, json};

use crate::bot_answer::{BotAnswer, answer_of_bot, describe_answer};
use crate::bot_chat_runner::BotTurnGate;

fn turn_gate(db: &DeskDb, bot: &Value, provider_id: Option<&str>) -> Result<BotTurnGate, DbError> {
    let context = crate::bot_chat_runner::bot_turn_context_for_direct_body(bot, &Value::Null);
    let bot_id = bot.get("botId").and_then(Value::as_str).unwrap_or_default();
    let cwd_kind = crate::bot_chat_runner::precheck_cwd_kind(db, bot_id, context, None)?;
    Ok(crate::bot_chat_runner::gate_bot_turn(
        db.data_dir(),
        bot,
        provider_id,
        context,
        cwd_kind,
    ))
}

pub(crate) fn answer_block(
    db: &DeskDb,
    bot: &Value,
    answer: BotAnswerSelection,
) -> Result<Option<Value>, DbError> {
    if answer.direct_api {
        return Ok(None);
    }
    let (provider, model, account_id) = match crate::bot_chat_runner::resolve_bot_provider_with(
        db,
        answer.into_installed_preference(),
        &disabled_providers_for(db),
    ) {
        Ok(target) => target,
        Err(DbError::Conflict { code, message } | DbError::InvalidInput { code, message }) => {
            return Ok(Some(json!({ "code": code, "message": message })));
        }
        Err(err) => return Err(err),
    };
    if let Some(rejection) = turn_gate(db, bot, Some(&provider))?.rejection {
        return Ok(Some(match rejection.capability() {
            Some(capability) => json!({
                "code": "read_only_unsupported",
                "capability": capability.id(),
                "message": "읽기 전용으로 실행하지 못하는 프로바이더라 이 봇의 대화에 답할 수 없습니다. 다른 프로바이더를 고르세요.",
            }),
            None => json!({ "code": rejection.code(), "message": rejection.message() }),
        }));
    }
    let settings = db.data_dir().map(af_desk_db::read_settings_json);
    Ok(settings
        .filter(|settings| {
            crate::policy_shadow::session_target_model_not_allowed(
                settings,
                &provider,
                model.as_deref(),
                account_id.as_deref(),
            )
        })
        .map(|_| {
            json!({
                "code": PolicyDenyReason::ModelNotAllowed.as_str(),
                "message": "허용 목록에 없는 모델입니다. 프로바이더 설정에서 모델을 켜세요.",
            })
        }))
}

fn effective_write_scope_for_bot(
    db: &DeskDb,
    disabled: &[String],
    bot: &Value,
    answer: &BotAnswer,
) -> Result<af_protocol::bots::BotEffectiveWriteScope, DbError> {
    let provider_id = match answer {
        BotAnswer::Selected(selection) => match crate::bot_chat_runner::resolve_bot_provider_with(
            db,
            selection.clone().into_installed_preference(),
            disabled,
        ) {
            Ok((id, _, _)) => Some(id),
            Err(
                DbError::Conflict {
                    code: "provider_disabled",
                    ..
                }
                | DbError::InvalidInput {
                    code: "unknown_provider",
                    ..
                },
            ) => None,
            Err(err) => return Err(err),
        },
        BotAnswer::CannotAnswer { .. } => None,
    };
    let gate = turn_gate(db, bot, provider_id.as_deref())?;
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

fn disabled_providers_for(db: &DeskDb) -> Vec<String> {
    db.data_dir()
        .map(af_desk_db::settings::read_disabled_providers)
        .unwrap_or_default()
}

fn attach_effective_write_scope_with(
    db: &DeskDb,
    disabled: &[String],
    bot: &mut Value,
) -> Result<(), DbError> {
    let answer = answer_of_bot(db, bot)?;
    let scope = effective_write_scope_for_bot(db, disabled, bot, &answer)?;
    let value = serde_json::to_value(scope)?;
    let answered_by = describe_answer(db, &answer)?;
    if let Some(obj) = bot.as_object_mut() {
        obj.insert("effectiveWriteScope".to_string(), value);
        obj.insert("answeredBy".to_string(), answered_by);
    }
    Ok(())
}

pub(crate) fn with_effective_write_scope(db: &DeskDb, mut bot: Value) -> Result<Value, DbError> {
    attach_effective_write_scope_with(db, &disabled_providers_for(db), &mut bot)?;
    Ok(bot)
}

pub(crate) fn with_effective_write_scopes(
    db: &DeskDb,
    mut bots: Vec<Value>,
) -> Result<Vec<Value>, DbError> {
    let disabled = disabled_providers_for(db);
    for bot in &mut bots {
        attach_effective_write_scope_with(db, &disabled, bot)?;
    }
    Ok(bots)
}
