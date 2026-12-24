use std::sync::Arc;

use af_desk_db::bot_answer_source::{BindingWriteMode, BotAnswerChange, BotBindingSwitch};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::direct_api::DirectApiRuntimeState;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

fn write_mode_actor(ctx: &Batch3Context<'_>) -> Option<String> {
    (!crate::oncall_repro::is_owner_approval_actor(ctx.actor)).then(|| ctx.actor.trim().to_string())
}

fn answer_changes(
    db: &DeskDb,
    direct_api: &DirectApiRuntimeState,
    changes: Vec<BotAnswerChange>,
) -> Result<Value, DbError> {
    Ok(json!({ "answerChanges": crate::bot_answer::describe_changes(db, direct_api, changes)? }))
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
    let direct_api = Arc::clone(&ctx.state.direct_api);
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
            BindingWriteMode::Preview => answer_changes(db, &direct_api, changes)?,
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
    let direct_api = Arc::clone(&ctx.state.direct_api);
    let scope = crate::mobile_project_guard::request_read_scope(ctx);
    let result = run_db(ctx.db, move |db| {
        let (binding, changes) =
            db.write_provider_binding(&binding_id, &body, actor.as_deref(), mode)?;
        match mode {
            BindingWriteMode::Preview => {
                let mut rows = crate::bot_answer::describe_changes(db, &direct_api, changes)?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut rows)?;
                Ok(json!({ "answerChanges": rows }))
            }
            BindingWriteMode::Save => Ok(binding),
        }
    })
    .await;
    respond(ctx, result)
}
