use std::sync::Arc;

use af_desk_db::bot_answer_source::{BindingWriteMode, BotAnswerChange, BotBindingSwitch};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::approved_recall::RecallProjectScope;
use crate::batch1_context::db_error_response;
use crate::direct_api::DirectApiRuntimeState;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{is_owner_approval_actor, run_db};
use crate::mobile_project_scope::bot_in_scope;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

fn write_mode_actor(ctx: &Batch3Context<'_>) -> Option<String> {
    (!is_owner_approval_actor(ctx.actor)).then(|| ctx.actor.trim().to_string())
}

fn answer_changes(
    db: &DeskDb,
    direct_api: &DirectApiRuntimeState,
    scope: &RecallProjectScope,
    changes: Vec<BotAnswerChange>,
) -> Result<Value, DbError> {
    let changes = if scope.is_restricted() {
        let aliases = Registry::aliases(db)?;
        let mut kept = Vec::with_capacity(changes.len());
        for change in changes {
            if bot_in_scope(db, &aliases, scope, &change.bot_id)? {
                kept.push(change);
            }
        }
        kept
    } else {
        changes
    };
    let rows = crate::bot_answer::describe_changes(db, direct_api, changes)?;
    Ok(json!({ "answerChanges": rows }))
}

fn scope_affected_bots(
    db: &DeskDb,
    scope: &RecallProjectScope,
    binding: &mut Value,
) -> Result<(), DbError> {
    if !scope.is_restricted() {
        return Ok(());
    }
    let Some(affected) = binding
        .get_mut("affectedBots")
        .and_then(Value::as_array_mut)
    else {
        return Ok(());
    };
    let aliases = Registry::aliases(db)?;
    let mut kept = Vec::with_capacity(affected.len());
    for item in affected.drain(..) {
        let keep = match item.as_str() {
            Some(bot_id) => bot_in_scope(db, &aliases, scope, bot_id)?,
            None => false,
        };
        if keep {
            kept.push(item);
        }
    }
    *affected = kept;
    Ok(())
}

fn scope_binding_error(db: &DeskDb, scope: &RecallProjectScope, err: DbError) -> DbError {
    if !scope.is_restricted() {
        return err;
    }
    let DbError::ForbiddenForBot {
        code,
        message,
        bot_id,
    } = err
    else {
        return err;
    };
    let visible = Registry::aliases(db)
        .and_then(|aliases| bot_in_scope(db, &aliases, scope, &bot_id))
        .unwrap_or(false);
    if visible {
        return DbError::ForbiddenForBot {
            code,
            message,
            bot_id,
        };
    }
    DbError::Forbidden {
        code: "project_forbidden",
        message: "This session is not permitted to access this project.".to_string(),
    }
}

fn respond(ctx: &Batch3Context<'_>, result: Result<Value, DbError>) -> Response<Full<Bytes>> {
    match result {
        Ok(body) => json_response_opts(StatusCode::OK, &body, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    }
}

pub(crate) async fn handle_binding_switch(
    ctx: &Batch3Context<'_>,
    bot_id: String,
    mode: BindingWriteMode,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json() {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let binding_id = body["bindingId"].as_str().unwrap_or_default().to_string();
    let expected_binding_generation = body["expectedBindingGeneration"].as_i64().unwrap_or(0);
    if binding_id.trim().is_empty() || expected_binding_generation < 1 {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "bindingId and positive expectedBindingGeneration are required",
        );
    }
    let clear_bot_model = body["clearBotModel"].as_bool().unwrap_or(false);
    let actor = write_mode_actor(ctx);
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let direct_api = Arc::clone(&ctx.state.bot.direct_api);
    let result = run_db(ctx.db, move |db| {
        let changes = db.write_bot_binding_switch(
            &BotBindingSwitch {
                bot_id: &bot_id,
                binding_id: &binding_id,
                expected_binding_generation,
                clear_bot_model,
                write_mode_actor: actor.as_deref(),
            },
            mode,
        )?;
        Ok(match mode {
            BindingWriteMode::Preview => answer_changes(db, &direct_api, &scope, changes)?,
            BindingWriteMode::Save => json!({
                "bot": crate::bot_write_scope::with_effective_write_scope(
                    db,
                    &direct_api,
                    db.get_bot(&bot_id)?,
                )?,
            }),
        })
    })
    .await;
    respond(ctx, result)
}

pub(crate) async fn handle_installed_binding_write(
    ctx: &Batch3Context<'_>,
    binding_id: &str,
    body: Value,
    mode: BindingWriteMode,
) -> Response<Full<Bytes>> {
    let binding_id = binding_id.to_string();
    let actor = write_mode_actor(ctx);
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let direct_api = Arc::clone(&ctx.state.bot.direct_api);
    let result = run_db(ctx.db, move |db| {
        let (mut binding, changes) = db
            .write_provider_binding(&binding_id, &body, actor.as_deref(), mode)
            .map_err(|err| scope_binding_error(db, &scope, err))?;
        match mode {
            BindingWriteMode::Preview => answer_changes(db, &direct_api, &scope, changes),
            BindingWriteMode::Save => {
                scope_affected_bots(db, &scope, &mut binding)?;
                Ok(binding)
            }
        }
    })
    .await;
    respond(ctx, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approved_recall::RecallProjectScope;
    use af_desk_db::bot_answer_source::BotAnswerSelection;

    fn seed_scoped_bots() -> (std::path::PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-binding-scope-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        std::fs::create_dir_all(&dir_a).expect("mkdir alpha");
        std::fs::create_dir_all(&dir_b).expect("mkdir bravo");
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("in-memory db");
        db.create_project(&json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        for (bot, project) in [("bot-alpha", "proj-alpha"), ("bot-bravo", "proj-bravo")] {
            db.create_bot_with_actor(
                &json!({"botId": bot, "slug": bot, "displayName": bot, "projectId": project}),
                "desktop_owner:local-human",
            )
            .expect("create bot");
        }
        (root, db)
    }

    #[test]
    fn scope_affected_bots_filters_only_when_restricted() {
        let (root, db) = seed_scoped_bots();
        let restricted = RecallProjectScope::from_allowed(Some(vec!["proj-alpha".to_string()]));
        let mut binding = json!({
            "bindingId": "bind-1",
            "affectedBots": ["bot-alpha", "bot-bravo"]
        });
        scope_affected_bots(&db, &restricted, &mut binding).expect("filter restricted");
        assert_eq!(binding["affectedBots"], json!(["bot-alpha"]));

        let mut unrestricted_binding = json!({
            "bindingId": "bind-1",
            "affectedBots": ["bot-alpha", "bot-bravo"]
        });
        scope_affected_bots(
            &db,
            &RecallProjectScope::Unrestricted,
            &mut unrestricted_binding,
        )
        .expect("unrestricted");
        assert_eq!(
            unrestricted_binding["affectedBots"],
            json!(["bot-alpha", "bot-bravo"])
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scope_binding_error_masks_foreign_bot_id_only_when_restricted() {
        let (root, db) = seed_scoped_bots();
        let restricted = RecallProjectScope::from_allowed(Some(vec!["proj-alpha".to_string()]));
        let foreign_err = DbError::ForbiddenForBot {
            code: "owner_only_chat",
            message: "Requires owner-only chat on all channel bindings (botId: bot-bravo)"
                .to_string(),
            bot_id: "bot-bravo".to_string(),
        };
        let masked = scope_binding_error(&db, &restricted, foreign_err);
        match masked {
            DbError::Forbidden { code, message } => {
                assert_eq!(code, "project_forbidden");
                assert!(!message.contains("bot-bravo"), "{message}");
            }
            other => panic!("expected masked Forbidden, got {other:?}"),
        }

        let allowed_err = DbError::ForbiddenForBot {
            code: "owner_only_chat",
            message: "Requires owner-only chat on all channel bindings (botId: bot-alpha)"
                .to_string(),
            bot_id: "bot-alpha".to_string(),
        };
        let kept = scope_binding_error(&db, &restricted, allowed_err);
        assert!(matches!(
            kept,
            DbError::ForbiddenForBot { bot_id, .. } if bot_id == "bot-alpha"
        ));

        let owner_err = DbError::ForbiddenForBot {
            code: "owner_only_chat",
            message: "Requires owner-only chat on all channel bindings (botId: bot-bravo)"
                .to_string(),
            bot_id: "bot-bravo".to_string(),
        };
        let owner_kept = scope_binding_error(&db, &RecallProjectScope::Unrestricted, owner_err);
        assert!(matches!(
            owner_kept,
            DbError::ForbiddenForBot { bot_id, .. } if bot_id == "bot-bravo"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn answer_changes_filters_foreign_bots_when_restricted() {
        let (root, db) = seed_scoped_bots();
        db.create_bot_with_actor(
            &json!({
                "botId": "bot-alpha ",
                "slug": "bot-alpha-padded",
                "displayName": "bot-alpha-padded",
                "projectId": "proj-bravo"
            }),
            "desktop_owner:local-human",
        )
        .expect("create padded foreign bot");
        let direct_api = DirectApiRuntimeState::default();
        let make_change = |bot_id: &str| BotAnswerChange {
            bot_id: bot_id.to_string(),
            before: None,
            after: BotAnswerSelection::bot_default(),
        };
        let restricted = RecallProjectScope::from_allowed(Some(vec!["proj-alpha".to_string()]));
        let filtered = answer_changes(
            &db,
            &direct_api,
            &restricted,
            vec![
                make_change("bot-alpha"),
                make_change("bot-alpha "),
                make_change("bot-bravo"),
            ],
        )
        .expect("filtered changes");
        let ids: Vec<&str> = filtered["answerChanges"]
            .as_array()
            .expect("array")
            .iter()
            .filter_map(|row| row["botId"].as_str())
            .collect();
        assert_eq!(ids, vec!["bot-alpha"]);

        let unfiltered = answer_changes(
            &db,
            &direct_api,
            &RecallProjectScope::Unrestricted,
            vec![
                make_change("bot-alpha"),
                make_change("bot-alpha "),
                make_change("bot-bravo"),
            ],
        )
        .expect("unfiltered changes");
        let all_ids: Vec<&str> = unfiltered["answerChanges"]
            .as_array()
            .expect("array")
            .iter()
            .filter_map(|row| row["botId"].as_str())
            .collect();
        assert_eq!(all_ids, vec!["bot-alpha", "bot-alpha ", "bot-bravo"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
