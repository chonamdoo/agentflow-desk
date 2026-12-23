use af_desk_db::bot_answer_source::{
    BINDING_CANNOT_ANSWER, BotAnswerChange, BotAnswerSelection, BotAnswerSource,
};
use af_desk_db::read_bots::BotProviderPreference;
use af_desk_db::{DbError, DeskDb};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::providers::SupportedProvider;

pub(crate) enum BotAnswer {
    Selected(BotAnswerSelection),
    CannotAnswer { message: String },
}

pub(crate) fn answer_of_bot(db: &DeskDb, bot: &Value) -> Result<BotAnswer, DbError> {
    let bot_model = bot
        .get("providerPreference")
        .and_then(|raw| Option::<BotProviderPreference>::deserialize(raw).ok())
        .flatten()
        .and_then(BotAnswerSelection::from_bot_model);
    if let Some(selection) = bot_model {
        return Ok(BotAnswer::Selected(selection));
    }
    let (Some(bot_id), Some(_)) = (bot["botId"].as_str(), bot["bindingId"].as_str()) else {
        return Ok(BotAnswer::Selected(BotAnswerSelection::bot_default()));
    };
    match db.bot_answer_selection(bot_id) {
        Ok(selection) => Ok(BotAnswer::Selected(selection)),
        Err(DbError::Conflict {
            code: BINDING_CANNOT_ANSWER,
            message,
        }) => Ok(BotAnswer::CannotAnswer { message }),
        Err(DbError::Json(_)) => Ok(BotAnswer::Selected(BotAnswerSelection::bot_default())),
        Err(err) => Err(err),
    }
}

fn describe_selection(db: &DeskDb, selection: &BotAnswerSelection) -> Result<Value, DbError> {
    let runtime = selection.runtime.clone();
    let (provider, model, account_id) = if selection.direct_api {
        (
            runtime.harness.unwrap_or_default(),
            runtime.model,
            runtime.account_id,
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

pub(crate) fn describe_answer(db: &DeskDb, answer: &BotAnswer) -> Result<Value, DbError> {
    match answer {
        BotAnswer::Selected(selection) => describe_selection(db, selection),
        BotAnswer::CannotAnswer { message } => Ok(json!({
            "source": BotAnswerSource::Binding,
            "provider": null,
            "providerLabel": null,
            "model": null,
            "accountId": null,
            "error": { "code": BINDING_CANNOT_ANSWER, "message": message },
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
    let mut described = Vec::new();
    for BotAnswerChange {
        bot_id,
        before,
        after,
    } in changes
    {
        let before = before
            .map(|selection| describe_selection(db, &selection))
            .transpose()?;
        let after_json = describe_selection(db, &after)?;
        if before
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
            "blocked": crate::bot_write_scope::answer_block(db, &bot, after)?,
        }));
    }
    Ok(described)
}
