use std::sync::Arc;

use af_desk_db::human_checks::{
    AppendHumanCheckResultInput, HumanCheckApprovedByKind, HumanCheckItemRecord,
    HumanCheckRequestRecord, HumanCheckRequestStatus, HumanCheckResultRecord, HumanCheckVerdict,
    MAX_HUMAN_CHECK_NOTE_CHARS, MAX_HUMAN_CHECK_REQUEST_ID_CHARS, ReserveHumanCheckAskFixOutcome,
    ReserveHumanCheckListOutcome,
};
use af_desk_db::models::SessionRecord;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::records::{
    build_ask_fix_attachments_json, format_ask_fix_prompt, format_request_json, format_result_json,
    format_state_json, persist_result_and_artifacts, read_workspace_code_state,
    stage_photo_uploads, sweep_waiting_and_notify,
};
use crate::approved_recall::RecallProjectScope;
use crate::batch1_context::db_error_response;
use crate::capability::{Capability, Reason, unavailable_response_with_message};
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{SCOPE_MOBILE_STANDARD, run_db};
use crate::human_checks::ask;
use crate::human_checks::ask::fail_unsent_request_and_notify;
use crate::mcp_schema_compat::is_class_b_off;
use crate::routes_batch3::sessions_inbox_orch::{
    dispatch_session_turn_action, session_turn_error_response,
};
use crate::routes_batch3::{Batch3Context, recall_scope_for_request};
use crate::routes_wave0::json_response_opts;
use crate::tool_approvals::is_mobile_standard_actor;

type Reply = Response<Full<Bytes>>;
const MAX_CODE_STATE_CHARS: usize = 128;

fn reply_err(ctx: &Batch3Context<'_>, status: StatusCode, code: &str, msg: &str) -> Box<Reply> {
    Box::new(ctx.err(status, code, msg))
}

fn reply_json(ctx: &Batch3Context<'_>, status: StatusCode, payload: &Value) -> Reply {
    json_response_opts(status, payload, ctx.csp_host, ctx.skip_csp)
}

fn sanitize_label(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(128)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn resolve_writer(
    ctx: &Batch3Context<'_>,
) -> Result<(String, HumanCheckApprovedByKind), Box<Reply>> {
    if ctx.actor == "mobile:readonly" || ctx.actor.starts_with("mobile:readonly:") {
        return Err(reply_err(
            ctx,
            StatusCode::FORBIDDEN,
            "forbidden",
            "읽기 전용 휴대폰은 직접 확인을 바꿀 수 없어요",
        ));
    }
    if ctx.actor.starts_with("desktop_owner:") {
        return Ok((
            "local-human".to_string(),
            HumanCheckApprovedByKind::DesktopOwner,
        ));
    }
    if let Some(attach_id) = ctx.actor.strip_prefix("ssh_attach:") {
        let manager = ctx
            .state
            .bot
            .room_attach
            .get()
            .and_then(|weak| weak.upgrade())
            .filter(|_| !attach_id.is_empty())
            .ok_or_else(|| {
                reply_err(
                    ctx,
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "데스크톱 연결 세션을 확인하지 못했어요",
                )
            })?;
        let records = manager.list_active_device_records(Some(attach_id));
        let record = records
            .iter()
            .find(|rec| rec.get("id").and_then(Value::as_str) == Some(attach_id))
            .ok_or_else(|| {
                reply_err(
                    ctx,
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "데스크톱 연결 세션이 끝났거나 유효하지 않아요",
                )
            })?;
        let label = record
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("AgentFlow Desktop");
        return Ok((
            sanitize_label(label, "AgentFlow Desktop"),
            HumanCheckApprovedByKind::SshAttach,
        ));
    }
    if is_mobile_standard_actor(ctx.actor) {
        let bearer = ctx
            .bearer_token
            .filter(|tok| tok.starts_with("cds_"))
            .ok_or_else(|| {
                reply_err(
                    ctx,
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "휴대폰 세션 인증 정보가 없어요",
                )
            })?;
        let verified = ctx.b2.verify_cds_token(bearer).ok_or_else(|| {
            reply_err(
                ctx,
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "휴대폰 세션이 끝났거나 유효하지 않아요",
            )
        })?;
        if verified.scope != SCOPE_MOBILE_STANDARD {
            return Err(reply_err(
                ctx,
                StatusCode::FORBIDDEN,
                "forbidden",
                "사람 호출자만 직접 확인을 바꿀 수 있어요",
            ));
        }
        return Ok((
            sanitize_label(&verified.label, "Mobile Device"),
            HumanCheckApprovedByKind::MobileStandard,
        ));
    }
    Err(reply_err(
        ctx,
        StatusCode::FORBIDDEN,
        "owner_required",
        "사람 호출자만 직접 확인을 바꿀 수 있어요",
    ))
}

async fn load_scoped_session(
    ctx: &Batch3Context<'_>,
    session_id: &str,
) -> Result<(SessionRecord, RecallProjectScope), Box<Reply>> {
    let scope = recall_scope_for_request(ctx)
        .map_err(|err| Box::new(err.into_response(ctx.csp_host, ctx.skip_csp)))?;
    let (sid, scope_db) = (session_id.to_string(), scope.clone());
    let session = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid)?;
        if !scope_db.allows(session.project_id.as_deref(), &Registry::aliases(db)?) {
            return Err(DbError::NotFound {
                code: "session_not_found",
                message: format!("Session {sid} not found"),
            });
        }
        Ok(session)
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1())))?;
    Ok((session, scope))
}

fn parse_request_id(body: &Value, ctx: &Batch3Context<'_>) -> Result<String, Box<Reply>> {
    let bad = || {
        reply_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_request_id",
            "요청 식별자(requestId)가 올바르지 않아요",
        )
    };
    let raw = body
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or_else(bad)?;
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_HUMAN_CHECK_REQUEST_ID_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(bad());
    }
    Ok(trimmed.to_string())
}

fn parse_opt_text(
    body: &Value,
    key: &str,
    max_chars: usize,
    no_ws: bool,
    ctx: &Batch3Context<'_>,
    msg: &str,
) -> Result<Option<String>, Box<Reply>> {
    let bad = || {
        reply_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_human_check_result",
            msg,
        )
    };
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            if raw.contains('\r') || raw.contains('\n') || raw.contains('\0') {
                return Err(bad());
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.chars().count() > max_chars
                || (no_ws && trimmed.chars().any(|c| c.is_control() || c.is_whitespace()))
            {
                return Err(bad());
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(bad()),
    }
}

async fn ensure_send_allowed(ctx: &Batch3Context<'_>, session_id: &str) -> Result<(), Box<Reply>> {
    let sid = session_id.to_string();
    let estop = run_db(ctx.db, move |db| {
        db.ensure_session_writable(&sid)?;
        db.is_estop_active()
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1())))?;
    if estop {
        return Err(reply_err(
            ctx,
            StatusCode::FORBIDDEN,
            "estop_active",
            "긴급 정지 중이라 지금은 AI에게 보낼 수 없어요",
        ));
    }
    Ok(())
}

async fn prepare_send_request(
    ctx: &Batch3Context<'_>,
    session_id: &str,
) -> Result<(SessionRecord, RecallProjectScope, String), Box<Reply>> {
    resolve_writer(ctx)?;
    let (session, recall_scope) = load_scoped_session(ctx, session_id).await?;
    let body = ctx.parse_json()?;
    let request_id = parse_request_id(&body, ctx)?;
    ensure_send_allowed(ctx, &session.id).await?;
    Ok((session, recall_scope, request_id))
}

fn reply_duplicate(ctx: &Batch3Context<'_>, req: &HumanCheckRequestRecord) -> Reply {
    let ok = req.status != HumanCheckRequestStatus::Failed;
    reply_json(
        ctx,
        StatusCode::OK,
        &json!({ "ok": ok, "duplicate": true, "request": format_request_json(req), "isRunDoneTruth": false }),
    )
}

fn reply_dispatched(
    ctx: &Batch3Context<'_>,
    req: &HumanCheckRequestRecord,
    turn_val: Value,
    existing: bool,
) -> Reply {
    let is_dup = existing || turn_val.get("duplicate").and_then(Value::as_bool) == Some(true);
    let status = if is_dup {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    reply_json(
        ctx,
        status,
        &json!({ "ok": true, "duplicate": is_dup, "request": format_request_json(req), "turn": turn_val, "isRunDoneTruth": false }),
    )
}

async fn finish_send(
    ctx: &Batch3Context<'_>,
    recall_scope: RecallProjectScope,
    session_id: &str,
    send_body: Value,
) -> Result<Value, Box<Reply>> {
    dispatch_session_turn_action(
        ctx,
        recall_scope,
        session_id.to_string(),
        "messages".to_string(),
        send_body,
        TurnOrigin::Owner,
    )
    .await
    .map_err(|err| Box::new(session_turn_error_response(ctx, err, &ctx.as_batch1())))
}

fn parse_human_checks_subpath(rest: &str) -> Option<Vec<&str>> {
    if rest.is_empty() {
        return Some(Vec::new());
    }
    let after_slash = rest.strip_prefix('/')?;
    if after_slash.is_empty() {
        return Some(Vec::new());
    }
    let trimmed = after_slash.strip_suffix('/').unwrap_or(after_slash);
    let split: Vec<&str> = trimmed.split('/').collect();
    if split.iter().any(|p| p.is_empty()) {
        return None;
    }
    Some(split)
}

fn capability_disabled_reply(ctx: &Batch3Context<'_>, msg: &'static str) -> Reply {
    unavailable_response_with_message(
        Capability::SessionsHumanChecks,
        Reason::Disabled,
        msg,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_human_checks_route(
    method: &Method,
    session_id: &str,
    rest: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Reply> {
    let parts = parse_human_checks_subpath(rest)?;
    let matched = matches!(
        (method, parts.as_slice()),
        (&Method::GET, [])
            | (&Method::POST, [])
            | (&Method::PUT, [_, "result"])
            | (&Method::POST, [_, "ask-fix"])
    );
    if !matched {
        return None;
    }
    if !ctx
        .state
        .human_checks_enabled
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Some(capability_disabled_reply(
            ctx,
            "직접 확인 기능이 꺼져 있어요",
        ));
    }
    match (method, parts.as_slice()) {
        (&Method::GET, []) => Some(handle_get(session_id, ctx).await),
        (&Method::POST, []) => Some(handle_create_list(session_id, ctx).await),
        (&Method::PUT, [check_id, "result"]) => {
            Some(handle_put_result(session_id, check_id, ctx).await)
        }
        (&Method::POST, [check_id, "ask-fix"]) => {
            Some(handle_ask_fix(session_id, check_id, ctx).await)
        }
        _ => None,
    }
}

async fn handle_get(session_id: &str, ctx: &Batch3Context<'_>) -> Reply {
    let (session, _) = match load_scoped_session(ctx, session_id).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    if let Err(err) = sweep_waiting_and_notify(ctx.db, ctx.realtime, &session.id).await {
        return db_error_response(err, &ctx.as_batch1());
    }
    let code = read_workspace_code_state(&session).await;
    let sid = session.id.clone();
    match run_db(ctx.db, move |db| db.get_human_checks(&sid)).await {
        Ok(state) => reply_json(
            ctx,
            StatusCode::OK,
            &format_state_json(&session.id, &code, &state),
        ),
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    }
}

async fn handle_create_list(session_id: &str, ctx: &Batch3Context<'_>) -> Reply {
    if is_class_b_off()
        || !ctx
            .state
            .human_checks_enabled
            .load(std::sync::atomic::Ordering::Acquire)
    {
        return capability_disabled_reply(ctx, "직접 확인 목록 만들기 기능이 꺼져 있어요");
    }
    let (session, recall_scope, request_id) = match prepare_send_request(ctx, session_id).await {
        Ok(tuple) => tuple,
        Err(resp) => return *resp,
    };
    if let Err(err) = sweep_waiting_and_notify(ctx.db, ctx.realtime, &session.id).await {
        return db_error_response(err, &ctx.as_batch1());
    }
    let sid = session.id.clone();
    let outcome = match run_db(ctx.db, move |db| {
        db.reserve_human_check_list_request(&sid, &request_id)
    })
    .await
    {
        Ok(o) => o,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let (req, existing) = match outcome {
        ReserveHumanCheckListOutcome::Reserved(req) => (req, false),
        ReserveHumanCheckListOutcome::Existing(req)
            if req.status != HumanCheckRequestStatus::Waiting =>
        {
            return reply_duplicate(ctx, &req);
        }
        ReserveHumanCheckListOutcome::Existing(req) => (req, true),
    };
    let send_body = json!({ "input": { "text": ask::user_visible_request_message() }, "clientMessageId": req.client_message_id() });
    let turn_val = match finish_send(ctx, recall_scope, &session.id, send_body).await {
        Ok(val) => val,
        Err(resp) => {
            if resp.status() == StatusCode::CONFLICT {
                let (sid_chk, rid_chk) = (session.id.clone(), req.id.clone());
                if let Ok(latest) = run_db(ctx.db, move |db| {
                    db.get_human_check_request_by_id(&sid_chk, &rid_chk)
                })
                .await
                    && latest.status != HumanCheckRequestStatus::Waiting
                {
                    return reply_duplicate(ctx, &latest);
                }
            }
            if !existing
                && (resp.status().is_client_error()
                    || resp.status() == StatusCode::SERVICE_UNAVAILABLE)
                && let Err(err) = fail_unsent_request_and_notify(
                    ctx.db,
                    ctx.realtime,
                    &session.id,
                    &req.id,
                    "요청을 보내지 못해 확인 목록을 만들지 못했어요.",
                )
                .await
            {
                eprintln!(
                    "human_checks fail_unsent failed for {}/{}: {err}",
                    session.id, req.id
                );
            }
            return *resp;
        }
    };
    reply_dispatched(ctx, &req, turn_val, existing)
}

async fn handle_put_result(session_id: &str, check_id: &str, ctx: &Batch3Context<'_>) -> Reply {
    let (approved_by, approved_by_kind) = match resolve_writer(ctx) {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let (session, _) = match load_scoped_session(ctx, session_id).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(verdict) = body
        .get("result")
        .and_then(Value::as_str)
        .and_then(|s| HumanCheckVerdict::parse(s.trim()))
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_human_check_result",
            "확인 결과는 matches, differs, skipped 중 하나여야 해요",
        );
    };
    let note = match parse_opt_text(
        &body,
        "note",
        MAX_HUMAN_CHECK_NOTE_CHARS,
        false,
        ctx,
        "메모는 한 줄, 400자 이내 문자열이어야 해요",
    ) {
        Ok(n) => n,
        Err(resp) => return *resp,
    };
    let req_code_state = match parse_opt_text(
        &body,
        "codeState",
        MAX_CODE_STATE_CHARS,
        true,
        ctx,
        "코드 상태 값이 올바르지 않아요",
    ) {
        Ok(cs) => cs,
        Err(resp) => return *resp,
    };
    let (sid_c, cid_c) = (session.id.clone(), check_id.to_string());
    if let Err(err) = run_db(ctx.db, move |db| {
        db.ensure_session_writable(&sid_c)?;
        db.get_human_check_item(&sid_c, &cid_c)?;
        Ok(())
    })
    .await
    {
        return db_error_response(err, &ctx.as_batch1());
    }
    let (pending, attachment_ids) =
        match stage_photo_uploads(ctx.data_dir, &session.id, body.get("attachments")).await {
            Ok(pair) => pair,
            Err(err) => return ctx.err(err.status, err.code, err.message),
        };
    let code = read_workspace_code_state(&session).await;
    let commit_sha = match (req_code_state.as_deref(), code.code_state.as_deref()) {
        (Some(req_cs), Some(cur_cs)) if req_cs == cur_cs => code.commit_sha.clone(),
        _ => None,
    };
    let (sid_w, cid_w, pid, dir) = (
        session.id.clone(),
        check_id.to_string(),
        session.project_id.clone(),
        ctx.data_dir.to_path_buf(),
    );
    let current_code_state = code.code_state.clone();
    let outcome = match run_db(ctx.db, move |db| {
        let input = AppendHumanCheckResultInput {
            session_id: &sid_w,
            check_id: &cid_w,
            result: verdict,
            note: note.as_deref(),
            attachment_ids: &attachment_ids,
            commit_sha: commit_sha.as_deref(),
            code_state: req_code_state.as_deref(),
            current_code_state: current_code_state.as_deref(),
            approved_by: &approved_by,
            approved_by_kind,
        };
        persist_result_and_artifacts(db, &dir, pid.as_deref(), pending, &input)
    })
    .await
    {
        Ok(o) => o,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    reply_json(
        ctx,
        StatusCode::OK,
        &json!({
            "ok": true, "result": format_result_json(&outcome.result, code.code_state.as_deref()), "isRunDoneTruth": false,
        }),
    )
}

enum AskFixPlan {
    AlreadyDone(HumanCheckRequestRecord),
    Send {
        check: HumanCheckItemRecord,
        result: HumanCheckResultRecord,
    },
}

async fn load_ask_fix_plan(
    db: &Arc<DeskDb>,
    session_id: &str,
    check_id: &str,
    request_id: &str,
) -> Result<AskFixPlan, DbError> {
    let (sid, cid, rid) = (
        session_id.to_string(),
        check_id.to_string(),
        request_id.to_string(),
    );
    run_db(db, move |db| {
        db.ensure_session_writable(&sid)?;
        if let Some(existing) = db.get_human_check_ask_fix_request(&sid, &rid)? {
            if existing.check_id.as_deref() != Some(cid.as_str()) {
                return Err(DbError::Conflict {
                    code: "human_check_request_conflict",
                    message: "같은 요청 식별자를 다른 확인 항목에 쓸 수 없어요".to_string(),
                });
            }
            if existing.status != HumanCheckRequestStatus::Waiting {
                return Ok(AskFixPlan::AlreadyDone(existing));
            }
            let view = db.get_human_check_item(&sid, &cid)?;
            let Some(latest) = view
                .result
                .filter(|r| r.result == HumanCheckVerdict::Differs)
            else {
                return Err(DbError::Conflict {
                    code: "check_not_differs",
                    message: "가장 새 확인 결과가 다를 때만 다시 시킬 수 있어요".to_string(),
                });
            };
            if let Some(seq) = existing.result_seq
                && latest.seq != seq
            {
                return Err(DbError::Conflict {
                    code: "check_not_differs",
                    message: "확인 결과가 바뀌어 다시 시키기를 새로 눌러 주세요".to_string(),
                });
            }
            return Ok(AskFixPlan::Send {
                check: view.item,
                result: latest,
            });
        }
        let view = db.get_human_check_item(&sid, &cid)?;
        let Some(latest) = view
            .result
            .filter(|r| r.result == HumanCheckVerdict::Differs)
        else {
            return Err(DbError::Conflict {
                code: "check_not_differs",
                message: "가장 새 확인 결과가 다를 때만 다시 시킬 수 있어요".to_string(),
            });
        };
        Ok(AskFixPlan::Send {
            check: view.item,
            result: latest,
        })
    })
    .await
}

async fn handle_ask_fix(session_id: &str, check_id: &str, ctx: &Batch3Context<'_>) -> Reply {
    let (session, recall_scope, request_id) = match prepare_send_request(ctx, session_id).await {
        Ok(tuple) => tuple,
        Err(resp) => return *resp,
    };
    let (check, result) = match load_ask_fix_plan(ctx.db, &session.id, check_id, &request_id).await
    {
        Ok(AskFixPlan::AlreadyDone(req)) => return reply_duplicate(ctx, &req),
        Ok(AskFixPlan::Send { check, result }) => (check, result),
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let attachments = if result.attachment_ids.is_empty() {
        Vec::new()
    } else {
        let (sid_a, dir, ids) = (
            session.id.clone(),
            ctx.data_dir.to_path_buf(),
            result.attachment_ids.clone(),
        );
        match run_db(ctx.db, move |db| {
            build_ask_fix_attachments_json(db, &dir, &sid_a, &ids)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &ctx.as_batch1()),
        }
    };
    let (sid_r, cid_r, req_id_r, expected_seq) = (
        session.id.clone(),
        check_id.to_string(),
        request_id,
        Some(result.seq),
    );
    let outcome = match run_db(ctx.db, move |db| {
        db.reserve_human_check_ask_fix_expected(&sid_r, &cid_r, &req_id_r, expected_seq)
    })
    .await
    {
        Ok(o) => o,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let (req, existing) = match outcome {
        ReserveHumanCheckAskFixOutcome::Reserved { request, .. } => (request, false),
        ReserveHumanCheckAskFixOutcome::Existing(req)
            if req.status != HumanCheckRequestStatus::Waiting =>
        {
            return reply_duplicate(ctx, &req);
        }
        ReserveHumanCheckAskFixOutcome::Existing(req) => (req, true),
    };
    let mut input = json!({ "text": format_ask_fix_prompt(&check, &result, attachments.len()) });
    if !attachments.is_empty() {
        input["attachments"] = Value::Array(attachments);
    }
    let send_body = json!({ "input": input, "clientMessageId": req.client_message_id() });
    let turn_val = match finish_send(ctx, recall_scope, &session.id, send_body).await {
        Ok(val) => val,
        Err(resp) => return *resp,
    };
    let (sid_d, row_d) = (session.id.clone(), req.id.clone());
    let updated = match run_db(ctx.db, move |db| {
        db.complete_human_check_ask_fix(&sid_d, &row_d)
    })
    .await
    {
        Ok(u) => u.request,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    reply_dispatched(ctx, &updated, turn_val, existing)
}
