use af_desk_db::bot_answer_source::{
    BotAnswerChange, BotAnswerSelection, BotAnswerSource, is_binding_refusal,
};
use af_desk_db::direct_api_binding::BotRuntimeSelection;
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

use crate::bot_write_scope::{ProviderRules, answer_block};
use crate::direct_api::DirectApiRuntimeState;
use crate::providers::SupportedProvider;
use crate::workspace_isolation::BotCwdKind;

const BOT_MODEL_UNREADABLE: &str = "bot_model_unreadable";

pub(crate) enum BotAnswer {
    Selected(BotAnswerSelection),
    CannotAnswer {
        source: BotAnswerSource,
        code: &'static str,
        message: String,
    },
}

pub(crate) fn answer_of_bot(db: &DeskDb, bot: &Value) -> Result<BotAnswer, DbError> {
    let bot_id = bot["botId"].as_str().unwrap_or_default();
    match db.bot_answer_selection(bot_id) {
        Ok(selection) => Ok(BotAnswer::Selected(selection)),
        Err(DbError::Conflict { code, message }) if is_binding_refusal(code) => {
            Ok(BotAnswer::CannotAnswer {
                source: BotAnswerSource::Binding,
                code,
                message,
            })
        }
        Err(DbError::Json(_)) => Ok(BotAnswer::CannotAnswer {
            source: BotAnswerSource::BotModel,
            code: BOT_MODEL_UNREADABLE,
            message: "저장한 봇 모델 값을 읽지 못해 이 봇은 답할 수 없습니다. \
                      바인딩을 다시 붙이면서 봇 모델을 지우세요."
                .to_string(),
        }),
        Err(err) => Err(err),
    }
}

fn describe_selection(
    db: &DeskDb,
    rules: &ProviderRules<'_>,
    selection: &BotAnswerSelection,
) -> Result<Value, DbError> {
    let runtime = selection.runtime.clone();
    let (provider, model, account_id) =
        if let BotRuntimeSelection::DirectApi(direct) = &selection.runtime_selection {
            (
                direct.harness.clone(),
                direct.model.clone(),
                direct.account_id.clone(),
            )
        } else {
            match crate::bot_chat_runner::resolve_bot_provider_target_with_settings(
                db,
                runtime.clone(),
                || rules.settings_or_empty(),
            ) {
                Ok(target) => target,
                Err(DbError::InvalidInput {
                    code: "unknown_provider",
                    ..
                }) => (
                    runtime.harness.unwrap_or_default(),
                    runtime.model,
                    runtime.account_id,
                ),
                Err(err) => return Err(err),
            }
        };
    let provider_label = SupportedProvider::from_id(&provider)
        .map_or(provider.as_str(), |known| known.descriptor().display_name);
    Ok(json!({
        "source": selection.source,
        "provider": provider,
        "providerLabel": provider_label,
        "model": model,
        "accountId": account_id,
    }))
}

pub(crate) fn describe_answer(
    db: &DeskDb,
    rules: &ProviderRules<'_>,
    bot: &Value,
    answer: &BotAnswer,
    cwd_kind: BotCwdKind,
) -> Result<Value, DbError> {
    match answer {
        BotAnswer::Selected(selection) => {
            let mut described = describe_selection(db, rules, selection)?;
            if let Some(block) = answer_block(db, rules, bot, selection, Some(cwd_kind))? {
                described["error"] = block;
            }
            Ok(described)
        }
        BotAnswer::CannotAnswer {
            source,
            code,
            message,
        } => Ok(json!({
            "source": source,
            "provider": null,
            "providerLabel": null,
            "model": null,
            "accountId": null,
            "error": { "code": code, "message": message },
        })),
    }
}

fn answers_with_the_same_model(before: &Value, after: &Value) -> bool {
    ["provider", "model", "accountId"]
        .into_iter()
        .all(|key| before[key] == after[key])
}

pub(crate) fn describe_changes(
    db: &DeskDb,
    direct_api: &DirectApiRuntimeState,
    changes: Vec<BotAnswerChange>,
) -> Result<Vec<Value>, DbError> {
    let rules = ProviderRules::read(db, direct_api);
    let mut described = Vec::new();
    for BotAnswerChange {
        bot_id,
        before,
        after,
    } in changes
    {
        let starts_to_conflict = after.conflicts_with_its_binding()
            && !before
                .as_ref()
                .is_some_and(BotAnswerSelection::conflicts_with_its_binding);
        let before = before
            .map(|selection| describe_selection(db, &rules, &selection))
            .transpose()?;
        let after_json = describe_selection(db, &rules, &after)?;
        if !starts_to_conflict
            && before
                .as_ref()
                .is_some_and(|before| answers_with_the_same_model(before, &after_json))
        {
            continue;
        }
        let bot = db.get_bot(&bot_id)?;
        described.push(json!({
            "botId": bot_id,
            "displayName": bot["displayName"],
            "before": before,
            "after": after_json,
            "blocked": answer_block(db, &rules, &bot, &after, None)?,
        }));
    }
    Ok(described)
}
