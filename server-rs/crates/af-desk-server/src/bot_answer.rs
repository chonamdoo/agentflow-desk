use af_desk_db::bot_answer_source::{
    BotAnswerChange, BotAnswerSelection, BotAnswerSource, is_binding_refusal,
};
use af_desk_db::direct_api_binding::BotRuntimeSelection;
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

use crate::bot_write_scope::{ProviderRules, answer_block};
use crate::providers::SupportedProvider;

pub(crate) enum BotAnswer {
    Selected(BotAnswerSelection),
    CannotAnswer { code: &'static str, message: String },
}

pub(crate) fn answer_of_bot(db: &DeskDb, bot: &Value) -> Result<BotAnswer, DbError> {
    let bot_id = bot["botId"].as_str().unwrap_or_default();
    match db.bot_answer_selection(bot_id) {
        Ok(selection) => Ok(BotAnswer::Selected(selection)),
        Err(DbError::Conflict { code, message }) if is_binding_refusal(code) => {
            Ok(BotAnswer::CannotAnswer { code, message })
        }
        Err(DbError::Json(_)) => Ok(BotAnswer::Selected(BotAnswerSelection::bot_default())),
        Err(err) => Err(err),
    }
}

fn describe_selection(db: &DeskDb, selection: &BotAnswerSelection) -> Result<Value, DbError> {
    let runtime = selection.runtime.clone();
    let (provider, model, account_id) =
        if let BotRuntimeSelection::DirectApi(direct) = &selection.runtime_selection {
            (
                direct.harness.clone(),
                direct.model.clone(),
                direct.account_id.clone(),
            )
        } else {
            match crate::bot_chat_runner::resolve_bot_provider_target_with(db, runtime.clone()) {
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
    rules: &ProviderRules,
    bot: &Value,
    answer: &BotAnswer,
) -> Result<Value, DbError> {
    match answer {
        BotAnswer::Selected(selection) => {
            let mut described = describe_selection(db, selection)?;
            if let Some(block) = answer_block(db, rules, bot, selection)? {
                described["error"] = block;
            }
            Ok(described)
        }
        BotAnswer::CannotAnswer { code, message } => Ok(json!({
            "source": BotAnswerSource::Binding,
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
    changes: Vec<BotAnswerChange>,
) -> Result<Vec<Value>, DbError> {
    let rules = ProviderRules::read(db);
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
            .map(|selection| describe_selection(db, &selection))
            .transpose()?;
        let after_json = describe_selection(db, &after)?;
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
            "blocked": answer_block(db, &rules, &bot, &after)?,
        }));
    }
    Ok(described)
}
