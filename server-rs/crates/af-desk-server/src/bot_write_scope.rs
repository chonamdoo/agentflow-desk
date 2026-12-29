use std::borrow::Cow;

use af_desk_db::bot_answer_source::BotAnswerSelection;
use af_desk_db::direct_api_binding::BotRuntimeSelection;
use af_desk_db::{DbError, DeskDb};
use af_protocol::policy::PolicyDenyReason;
use serde_json::{Value, json};

use crate::bot_answer::{BotAnswer, answer_of_bot, describe_answer};
use crate::bot_chat_runner::{
    BotTurnGate, binding_selection_conflict_error, ensure_direct_api_can_answer,
};
use crate::direct_api::DirectApiRuntimeState;
use crate::providers::CAPABILITY_UNAVAILABLE_CODE;
use crate::workspace_isolation::BotCwdKind;

fn turn_gate(
    db: &DeskDb,
    bot: &Value,
    provider_id: Option<&str>,
    known_cwd_kind: Option<BotCwdKind>,
) -> Result<(BotTurnGate, BotCwdKind), DbError> {
    let context = crate::bot_chat_runner::bot_turn_context_for_direct_body(bot, &Value::Null);
    let cwd_kind = match known_cwd_kind {
        Some(cwd_kind) => cwd_kind,
        None => {
            let bot_id = bot.get("botId").and_then(Value::as_str).unwrap_or_default();
            crate::bot_chat_runner::precheck_cwd_kind(db, bot_id, context, None)?
        }
    };
    Ok((
        crate::bot_chat_runner::gate_bot_turn(db.data_dir(), bot, provider_id, context, cwd_kind),
        cwd_kind,
    ))
}

pub(crate) struct ProviderRules<'a> {
    disabled: Vec<String>,
    settings: Option<Value>,
    direct_api: &'a DirectApiRuntimeState,
}

impl<'a> ProviderRules<'a> {
    pub(crate) fn read(db: &DeskDb, direct_api: &'a DirectApiRuntimeState) -> Self {
        Self {
            direct_api,
            disabled: db
                .data_dir()
                .map(af_desk_db::settings::read_disabled_providers)
                .unwrap_or_default(),
            settings: db.data_dir().map(af_desk_db::read_settings_json),
        }
    }

    pub(crate) fn settings_or_empty(&self) -> Cow<'_, Value> {
        match self.settings.as_ref() {
            Some(settings) => Cow::Borrowed(settings),
            None => Cow::Owned(json!({})),
        }
    }
}

fn account_block(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
) -> Result<Option<Value>, DbError> {
    let Some(account_id) = account_id.map(str::trim).filter(|id| !id.is_empty()) else {
        if let Some(dir) = db.data_dir()
            && let Err(err) = crate::bot_account_gate::ensure_default_account_usable(dir, provider)
        {
            return Ok(Some(json!({ "code": err.code, "message": err.message })));
        }
        return Ok(None);
    };
    match crate::bot_account_gate::load_usable_account_on_db(
        db,
        db.data_dir(),
        account_id,
        provider,
    ) {
        Ok(_) => Ok(None),
        Err(crate::bot_account_gate::AccountGateError::Blocked(err)) => {
            Ok(Some(json!({ "code": err.code, "message": err.message })))
        }
        Err(crate::bot_account_gate::AccountGateError::Db(err)) => Err(err),
    }
}

fn find_answer_block(
    db: &DeskDb,
    rules: &ProviderRules<'_>,
    bot: &Value,
    answer: &BotAnswerSelection,
    known_cwd_kind: Option<BotCwdKind>,
) -> Result<Option<Value>, DbError> {
    if let BotRuntimeSelection::DirectApi(selection) = &answer.runtime_selection {
        ensure_direct_api_can_answer(db, selection, &rules.disabled, rules.direct_api)?;
        return account_block(db, &selection.harness, selection.account_id.as_deref());
    }
    let (provider, model, account_id) = crate::bot_chat_runner::resolve_bot_provider_with_settings(
        db,
        answer.clone().into_installed_preference(),
        &rules.disabled,
        || rules.settings_or_empty(),
    )?;
    if answer.conflicts_with_its_binding() {
        return Err(binding_selection_conflict_error());
    }
    if let Some(rejection) = turn_gate(db, bot, Some(&provider), known_cwd_kind)?
        .0
        .rejection
    {
        return Ok(Some(match rejection.capability() {
            Some(capability) => json!({
                "code": "read_only_unsupported",
                "capability": capability.id(),
                "message": "읽기 전용으로 실행하지 못하는 프로바이더라 이 봇의 대화에 답할 수 없습니다. 다른 프로바이더를 고르세요.",
            }),
            None => json!({ "code": rejection.code(), "message": rejection.message() }),
        }));
    }
    if let Some(block) = account_block(db, &provider, account_id.as_deref())? {
        return Ok(Some(block));
    }
    Ok(rules
        .settings
        .as_ref()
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

pub(crate) fn answer_block(
    db: &DeskDb,
    rules: &ProviderRules<'_>,
    bot: &Value,
    answer: &BotAnswerSelection,
    known_cwd_kind: Option<BotCwdKind>,
) -> Result<Option<Value>, DbError> {
    match find_answer_block(db, rules, bot, answer, known_cwd_kind) {
        Err(
            DbError::Conflict { code, message }
            | DbError::InvalidInput { code, message }
            | DbError::Forbidden { code, message },
        ) => Ok(Some(json!({ "code": code, "message": message }))),
        Err(DbError::CapabilityUnavailable {
            capability,
            message,
            ..
        }) => Ok(Some(json!({
            "code": CAPABILITY_UNAVAILABLE_CODE,
            "capability": capability.id(),
            "message": message,
        }))),
        found => found,
    }
}

fn effective_write_scope_for_bot(
    db: &DeskDb,
    rules: &ProviderRules<'_>,
    bot: &Value,
    answer: &BotAnswer,
) -> Result<(af_protocol::bots::BotEffectiveWriteScope, BotCwdKind), DbError> {
    let provider_id = match answer {
        BotAnswer::Selected(selection) => {
            match crate::bot_chat_runner::resolve_bot_provider_with_settings(
                db,
                selection.clone().into_installed_preference(),
                &rules.disabled,
                || rules.settings_or_empty(),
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
            }
        }
        BotAnswer::CannotAnswer { .. } => None,
    };
    let (gate, cwd_kind) = turn_gate(db, bot, provider_id.as_deref(), None)?;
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
    Ok((
        af_protocol::bots::BotEffectiveWriteScope { direct },
        cwd_kind,
    ))
}

const PROJECT_IMPROVEMENT_TITLE_KO: &str = "프로젝트 개선";

fn is_legacy_codebase_gardener_default_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "코드 정원사" | "codebase gardener" | "codebase_gardener" | "codebase-gardener"
    )
}

pub fn project_legacy_bot_display_name(bot: &mut Value) {
    let Some(obj) = bot.as_object_mut() else {
        return;
    };
    let origin_matches = obj
        .get("originTemplateId")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|tpl| {
            matches!(
                tpl.to_ascii_lowercase().as_str(),
                "codebase_gardener" | "codebase-gardener"
            )
        });
    if !origin_matches {
        return;
    }
    let name_matches = obj
        .get("displayName")
        .and_then(Value::as_str)
        .is_some_and(is_legacy_codebase_gardener_default_name);
    if name_matches {
        obj.insert(
            "displayName".to_string(),
            Value::String(PROJECT_IMPROVEMENT_TITLE_KO.to_string()),
        );
    }
}

fn attach_effective_write_scope_with(
    db: &DeskDb,
    rules: &ProviderRules<'_>,
    bot: &mut Value,
) -> Result<(), DbError> {
    let answer = answer_of_bot(db, bot)?;
    let (scope, cwd_kind) = effective_write_scope_for_bot(db, rules, bot, &answer)?;
    let value = serde_json::to_value(scope)?;
    let answered_by = describe_answer(db, rules, bot, &answer, cwd_kind)?;
    if let Some(obj) = bot.as_object_mut() {
        obj.insert("effectiveWriteScope".to_string(), value);
        obj.insert("answeredBy".to_string(), answered_by);
    }
    project_legacy_bot_display_name(bot);
    Ok(())
}

pub fn with_effective_write_scope(
    db: &DeskDb,
    direct_api: &DirectApiRuntimeState,
    mut bot: Value,
) -> Result<Value, DbError> {
    attach_effective_write_scope_with(db, &ProviderRules::read(db, direct_api), &mut bot)?;
    Ok(bot)
}

pub fn with_effective_write_scopes(
    db: &DeskDb,
    direct_api: &DirectApiRuntimeState,
    mut bots: Vec<Value>,
) -> Result<Vec<Value>, DbError> {
    let rules = ProviderRules::read(db, direct_api);
    for bot in &mut bots {
        attach_effective_write_scope_with(db, &rules, bot)?;
    }
    Ok(bots)
}
