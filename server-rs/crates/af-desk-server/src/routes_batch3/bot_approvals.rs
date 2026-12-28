use af_desk_db::write_bots::CreateBotApprovalBoundInput;
use af_desk_db::{
    AnswerNeedsYouRunInput, AttachPendingApprovalMetaInput, DbError, DenyBotApprovalInput,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::try_decode_uri_component;
use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::skill_script_approvals::{list_scope, visible_approvals};
use crate::routes_wave0::json_response_opts;

fn parse_question_options(body: &Value) -> Vec<String> {
    body.get("questionOptions")
        .or_else(|| body.get("options"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn actor_or_default(ctx: &Batch3Context<'_>) -> String {
    let trimmed = ctx.actor.trim();
    if trimmed.is_empty() {
        "local-human".to_string()
    } else {
        trimmed.to_string()
    }
}

fn reject_readonly_actor(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    if ctx.actor == "mobile:readonly" || ctx.actor.starts_with("mobile:readonly:") {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile session cannot decide approvals",
        ));
    }
    None
}

async fn handle_list_all_approvals(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);
    let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
    let status_filter = q.get("status").filter(|s| !s.is_empty()).cloned();
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let res = run_db(ctx.db, move |db| {
        let mut list = db.list_bot_approval_cards(
            bot_filter.as_deref(),
            status_filter.as_deref(),
            true,
            scope.allowed_in(db)?.as_deref(),
        )?;
        list.cards = visible_approvals(db, &scope, list.cards)?;
        list.approvals = visible_approvals(db, &scope, list.approvals)?;
        Ok(list)
    })
    .await;
    match res {
        Ok(list) => json_response_opts(
            StatusCode::OK,
            &json!({
                "cards": list.cards,
                "approvals": list.approvals,
                "items": list.approvals,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_bot_scoped_list(bot_id: String, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);
    let status_filter = q.get("status").filter(|s| !s.is_empty()).cloned();
    let bid = bot_id.clone();
    let scope = list_scope(ctx);
    let res = run_db(ctx.db, move |db| {
        let mut list =
            db.list_bot_approval_cards(Some(&bid), status_filter.as_deref(), false, None)?;
        list.cards = visible_approvals(db, &scope, list.cards)?;
        list.approvals = visible_approvals(db, &scope, list.approvals)?;
        Ok(list)
    })
    .await;
    match res {
        Ok(list) => json_response_opts(
            StatusCode::OK,
            &json!({
                "botId": bot_id,
                "cards": list.cards,
                "approvals": list.approvals,
                "items": list.approvals,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

pub(super) fn af_delegate_payload_override(
    action_class: &str,
    body: &Value,
) -> Result<Option<String>, &'static str> {
    if action_class != "af_delegate" {
        return Ok(None);
    }
    let text = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    };
    match (text("repoId"), text("task")) {
        (Some(repo_id), Some(task)) => {
            Ok(Some(af_desk_db::af_delegate_payload_sha256(repo_id, task)))
        }
        _ => Err("af_delegate approvals require repoId and task"),
    }
}

async fn handle_bot_scoped_create(
    bot_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let run_id = body
        .get("runId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let step_id = body
        .get("stepId")
        .or_else(|| body.get("actionId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if run_id.is_empty() || step_id.is_empty() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "runId and stepId are required",
        );
    }
    let action_class = body
        .get("actionClass")
        .and_then(Value::as_str)
        .unwrap_or("write_external")
        .to_string();
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let explicit_sha = match af_delegate_payload_override(&action_class, &body) {
        Ok(Some(sha)) => Some(sha),
        Ok(None) => body
            .get("payloadSha256")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg),
    };
    let reversible = body
        .get("reversible")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let tainted = body.get("tainted").and_then(Value::as_bool).unwrap_or(true);
    let ttl_sec = body.get("ttlSec").and_then(Value::as_u64);
    let question_options = parse_question_options(&body);
    let tool_name = body
        .get("tool")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let target = body
        .get("target")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let prompt = body
        .get("botExplanation")
        .or_else(|| body.get("prompt"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let res = run_db(ctx.db, move |db| {
        let created = if let Some(sha) = explicit_sha.as_deref() {
            let default_ttl = if matches!(action_class.as_str(), "financial" | "destructive") {
                300
            } else {
                600
            };
            db.create_bot_approval_bound(CreateBotApprovalBoundInput {
                bot_id: &bot_id,
                run_id: &run_id,
                action_id: &step_id,
                action_class: &action_class,
                reversible,
                tainted,
                payload_sha256: sha,
                ttl_sec: ttl_sec.unwrap_or(default_ttl),
                channel: channel.as_deref(),
            })?
        } else {
            db.create_bot_approval(
                &bot_id,
                &run_id,
                &step_id,
                &action_class,
                channel.as_deref(),
            )?
        };
        if let (Some(aid), Some(sha), Some(epoch)) = (
            created.get("approvalId").and_then(Value::as_str),
            created.get("payloadSha256").and_then(Value::as_str),
            created.get("policyEpoch").and_then(Value::as_i64),
        ) {
            let canonical_bid = created
                .get("botId")
                .and_then(Value::as_str)
                .unwrap_or(&bot_id);
            let canonical_cls = created
                .get("actionClass")
                .and_then(Value::as_str)
                .unwrap_or(&action_class);
            db.attach_pending_approval_meta(&AttachPendingApprovalMetaInput {
                approval_id: aid,
                bot_id: canonical_bid,
                run_id: &run_id,
                action_id: &step_id,
                action_class: canonical_cls,
                payload_sha256: sha,
                policy_epoch: epoch,
                tool_name: tool_name.as_deref(),
                target: target.as_deref(),
                question_options: &question_options,
                prompt: prompt.as_deref(),
            })?;
        }
        Ok(created)
    })
    .await;

    if res.is_ok() {
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }
    match res {
        Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_deny_approval(
    bot_id: Option<String>,
    approval_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(err_resp) = reject_readonly_actor(ctx) {
        return err_resp;
    }
    let approval_id = approval_id.trim().to_string();
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let expected_sha = body
        .get("expectedPayloadSha256")
        .or_else(|| body.get("payloadSha256"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let expected_epoch = body
        .get("expectedPolicyEpoch")
        .or_else(|| body.get("policyEpoch"))
        .and_then(Value::as_i64);
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let actor = actor_or_default(ctx);
    let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);

    let res = run_db(ctx.db, move |db| {
        let out = db.deny_bot_approval_as(
            &DenyBotApprovalInput {
                bot_id: bot_id.as_deref(),
                approval_id: &approval_id,
                expected_payload_sha256: expected_sha.as_deref(),
                expected_policy_epoch: expected_epoch,
                actor: &actor,
                reason: reason.as_deref(),
            },
            is_owner,
        )?;
        let doc_draft_rel = db
            .lookup_document_draft_by_approval(bot_id.as_deref().unwrap_or(""), &approval_id)
            .ok()
            .flatten()
            .map(|m| m.draft_rel_path);
        db.mark_genui_submission_cancelled_for_approval(
            bot_id.as_deref().unwrap_or(""),
            &approval_id,
        )?;
        Ok((out, doc_draft_rel))
    })
    .await;

    if let Ok((_, Some(ref draft_rel))) = res {
        let data_dir = ctx.data_dir.to_path_buf();
        let draft_rel = draft_rel.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::routes_batch3::bots_document_drafts::remove_doc_draft_artifact_best_effort(
                &data_dir, &draft_rel,
            );
        })
        .await;
    }
    if res.is_ok() {
        crate::routes_batch3::bots_document_drafts::sweep_stale_doc_draft_artifacts_request_budget(
            ctx.db,
            ctx.data_dir,
        )
        .await;
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }
    match res {
        Ok((v, _)) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(
            DbError::Conflict {
                code: "approval_bot_mismatch",
                ..
            }
            | DbError::NotFound {
                code: "approval_not_found",
                ..
            },
        ) => ctx.err(
            StatusCode::NOT_FOUND,
            "approval_not_found",
            "Approval not found",
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_answer_approval(
    bot_id: String,
    approval_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(err_resp) = reject_readonly_actor(ctx) {
        return err_resp;
    }
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let selected_option = body
        .get("selectedOption")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let body_run_id = body
        .get("runId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let payload_sha256 = body
        .get("payloadSha256")
        .or_else(|| body.get("expectedPayloadSha256"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let policy_epoch = body
        .get("policyEpoch")
        .or_else(|| body.get("expectedPolicyEpoch"))
        .and_then(Value::as_i64);
    let actor = actor_or_default(ctx);

    let host_mode = ctx.host_state.current_mode();
    let res = run_db(ctx.db, move |db| {
        if !selected_option.eq_ignore_ascii_case("cancel") {
            let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bot_id);
            if let Err(reason) =
                crate::policy_shadow::enforce_stop_policy(db, host_mode, bot_paused, false)
            {
                return Err(crate::policy_shadow::stop_deny_db_error(reason));
            }
        }
        let resolved_run_id = if let Some(rid) = body_run_id {
            rid
        } else if let Some(stripped) = approval_id.strip_prefix("needs_you:") {
            stripped.to_string()
        } else if db
            .owning_bot_id(af_desk_db::BotOwned::Approval, &approval_id)?
            .as_deref()
            == Some(bot_id.as_str())
        {
            db.lookup_bot_approval_run_id(&approval_id)?
                .unwrap_or_default()
        } else {
            return Err(DbError::Conflict {
                code: "resume_approval_not_found",
                message: "Matching resume_run approval not found".to_string(),
            });
        };
        let approval_id_opt = if approval_id.starts_with("needs_you:") {
            None
        } else {
            Some(approval_id)
        };
        db.answer_needs_you_bot_run(&AnswerNeedsYouRunInput {
            bot_id,
            run_id: resolved_run_id,
            selected_option,
            approval_id: approval_id_opt,
            payload_sha256,
            policy_epoch,
            actor,
        })
    })
    .await;

    if res.is_ok() {
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }
    match res {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_session_runtime_respond(
    sid: String,
    body: Value,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(err_resp) = reject_readonly_actor(ctx) {
        return err_resp;
    }
    if ctx.actor == "qa:node" || ctx.actor.starts_with("qa:node:") {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This session is not permitted to respond to session requests",
        );
    }
    if let Some(bearer) = ctx.bearer_token.filter(|tok| tok.starts_with("cds_")) {
        let Some(verified) = ctx.b2.verify_cds_token(bearer) else {
            return ctx.err(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid token",
            );
        };
        if verified.scope == crate::http_primitives::SCOPE_QA_NODE
            || verified.scope == crate::http_primitives::SCOPE_MOBILE_READONLY
        {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This session is not permitted to respond to session requests",
            );
        }
    }
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let b1 = ctx.as_batch1();
    let req_id = body
        .get("requestId")
        .or_else(|| body.get("request_id"))
        .and_then(Value::as_str)
        .filter(|s| {
            !s.is_empty() && *s == s.trim() && s.len() <= 256 && !s.chars().any(char::is_control)
        })
        .map(ToString::to_string);
    let Some(request_id) = req_id else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "requestId must be a valid non-empty identifier",
        );
    };
    if request_id.starts_with(af_desk_db::WORK_REQUEST_PREFIX)
        && !super::work_tasks::may_answer(ctx.actor)
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the owner can answer a work task request",
        );
    }
    let Some(response_payload) = body.get("response").filter(|v| v.is_object()).cloned() else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "response must be an object",
        );
    };

    let sid_notify = sid.clone();
    let req_id_notify = request_id.clone();
    let res = run_db(ctx.db, move |db| {
        if scope.is_restricted() {
            let session = db.get_session(&sid)?;
            let aliases = Registry::aliases(db)?;
            if !scope.allows_or_projectless(session.project_id.as_deref(), &aliases) {
                return Err(DbError::Forbidden {
                    code: "project_forbidden",
                    message: "This session is not permitted to access this project.".to_string(),
                });
            }
        }
        super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid)?;
        db.settle_session_inbox_request(&sid, &request_id, &response_payload)
    })
    .await;
    if res
        .as_ref()
        .is_ok_and(|v| v.get("idempotentReplay").and_then(Value::as_bool) != Some(true))
    {
        ctx.state
            .session
            .tool_approvals
            .notify_question_settled(&sid_notify, &req_id_notify);
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }
    match res {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

pub async fn try_handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::POST
        && let Some(rest) = trimmed.strip_prefix("/sessions/")
        && let Some(raw_sid) = rest.strip_suffix("/respond")
        && !raw_sid.is_empty()
        && !raw_sid.contains('/')
        && let Ok(body) = serde_json::from_slice::<Value>(ctx.body)
        && body.get("input").is_none()
        && body.get("text").is_none()
        && body.get("content").is_none()
        && (body.get("response").is_some()
            || body.get("requestId").is_some()
            || body.get("request_id").is_some())
    {
        let sid = try_decode_uri_component(raw_sid);
        return Some(handle_session_runtime_respond(sid, body, ctx).await);
    }

    let sub = trimmed.strip_prefix("/bots")?;
    if sub == "/approvals" && *method == Method::GET {
        return Some(handle_list_all_approvals(ctx).await);
    }
    if let Some(rest) = sub.strip_prefix("/approvals/")
        && let Some(raw_aid) = rest.strip_suffix("/deny")
        && !raw_aid.is_empty()
        && !raw_aid.contains('/')
        && *method == Method::POST
    {
        let aid = try_decode_uri_component(raw_aid);
        return Some(handle_deny_approval(None, aid, ctx).await);
    }

    let rest = sub.strip_prefix('/')?;
    let (raw_bid, tail) = rest.split_once('/')?;
    if raw_bid.is_empty() || matches!(raw_bid, "approvals" | "packs" | "rooms" | "tickets") {
        return None;
    }
    let bot_id = try_decode_uri_component(raw_bid);
    if tail == "approvals" {
        if *method == Method::GET {
            return Some(handle_bot_scoped_list(bot_id, ctx).await);
        }
        if *method == Method::POST {
            return Some(handle_bot_scoped_create(bot_id, ctx).await);
        }
        return None;
    }
    if let Some(apr_rest) = tail.strip_prefix("approvals/") {
        if let Some(raw_aid) = apr_rest.strip_suffix("/deny")
            && !raw_aid.is_empty()
            && !raw_aid.contains('/')
            && *method == Method::POST
        {
            let aid = try_decode_uri_component(raw_aid);
            return Some(handle_deny_approval(Some(bot_id), aid, ctx).await);
        }
        if let Some(raw_aid) = apr_rest.strip_suffix("/answer")
            && !raw_aid.is_empty()
            && !raw_aid.contains('/')
            && *method == Method::POST
        {
            let aid = try_decode_uri_component(raw_aid);
            return Some(handle_answer_approval(bot_id, aid, ctx).await);
        }
    }
    None
}
