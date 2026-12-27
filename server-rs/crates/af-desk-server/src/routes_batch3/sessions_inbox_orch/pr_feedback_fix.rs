use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::try_decode_uri_component;
use crate::batch1_context::db_error_response;
use crate::capability::{Capability, Reason, unavailable_response_with_message};
use crate::event_hub::sync_db_events_and_notify;
use crate::features::af_cli::attach_inbox::is_af_inbox_id;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{SCOPE_MOBILE_STANDARD, run_db};
use crate::routes_batch3::{Batch3Context, recall_scope_for_request};
use crate::routes_wave0::json_response_opts;
use crate::session_pr_feedback::fix_turn::{
    self, FixTurnPromptInput, derive_client_message_id, validate_request_id, validate_when_busy,
};

use super::{dispatch_session_turn_action, session_turn_error_response};

type Reply = Response<Full<Bytes>>;

struct HumanCaller {
    approved_by: String,
    approved_by_kind: &'static str,
}

struct DeliveryRow {
    session_id: String,
    repository: String,
    pr_number: i64,
    head_sha: String,
    category: String,
    summary_json: Value,
}

enum FixPlan {
    Duplicate {
        item: Box<af_desk_db::InboxItemRecord>,
        client_message_id: String,
        fix_turn: Value,
    },
    Dispatch {
        session_id: String,
        repository: String,
        pr_number: i64,
        head_sha: String,
        category: String,
        pr_url: String,
        title: String,
        summary_json: Value,
        client_message_id: String,
    },
}

fn inbox_fix_lock(inbox_item_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.retain(|_, weak| weak.strong_count() > 0);
    if let Some(existing) = guard.get(inbox_item_id).and_then(std::sync::Weak::upgrade) {
        return existing;
    }
    let created = Arc::new(tokio::sync::Mutex::new(()));
    guard.insert(inbox_item_id.to_string(), Arc::downgrade(&created));
    created
}

fn sanitize_caller_label(raw: &str, fallback: &str) -> String {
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

fn resolve_human_caller(ctx: &Batch3Context<'_>) -> Result<HumanCaller, Box<Reply>> {
    if ctx.actor == "mobile:readonly" || ctx.actor.starts_with("mobile:readonly:") {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "읽기 전용 휴대폰은 PR 피드백 수정 턴을 시작할 수 없어요",
        )));
    }
    if ctx.actor.starts_with("desktop_owner:") {
        return Ok(HumanCaller {
            approved_by: "local-human".to_string(),
            approved_by_kind: "desktop_owner",
        });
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
                Box::new(ctx.err(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "데스크톱 연결 세션을 확인하지 못했어요",
                ))
            })?;
        let records = manager.list_active_device_records(Some(attach_id));
        let record = records
            .iter()
            .find(|rec| rec.get("id").and_then(Value::as_str) == Some(attach_id))
            .ok_or_else(|| {
                Box::new(ctx.err(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "데스크톱 연결 세션이 끝났거나 유효하지 않아요",
                ))
            })?;
        let label = record
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("AgentFlow Desktop");
        return Ok(HumanCaller {
            approved_by: sanitize_caller_label(label, "AgentFlow Desktop"),
            approved_by_kind: "ssh_attach",
        });
    }
    if ctx.actor == SCOPE_MOBILE_STANDARD
        || ctx.actor.starts_with(&format!("{SCOPE_MOBILE_STANDARD}:"))
    {
        let bearer = ctx
            .bearer_token
            .filter(|tok| tok.starts_with("cds_"))
            .ok_or_else(|| {
                Box::new(ctx.err(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "휴대폰 세션 인증 정보가 없어요",
                ))
            })?;
        let verified = ctx.b2.verify_cds_token(bearer).ok_or_else(|| {
            Box::new(ctx.err(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "휴대폰 세션이 끝났거나 유효하지 않아요",
            ))
        })?;
        if verified.scope != SCOPE_MOBILE_STANDARD {
            return Err(Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                "forbidden",
                "사람 호출자만 PR 피드백 수정 턴을 시작할 수 있어요",
            )));
        }
        return Ok(HumanCaller {
            approved_by: sanitize_caller_label(&verified.label, "Mobile Device"),
            approved_by_kind: "mobile_standard",
        });
    }
    Err(Box::new(ctx.err(
        StatusCode::FORBIDDEN,
        "owner_required",
        "사람 호출자만 PR 피드백 수정 턴을 시작할 수 있어요",
    )))
}

fn missing_inbox_item(inbox_id: &str) -> DbError {
    DbError::NotFound {
        code: "inbox_item_not_found",
        message: format!("Inbox item {inbox_id} not found"),
    }
}

fn load_latest_delivery(db: &DeskDb, inbox_id: &str) -> Result<Option<DeliveryRow>, DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT session_id, repository, pr_number, head_sha, category, summary_json
             FROM session_pr_feedback_deliveries
             WHERE inbox_item_id = ?1
             ORDER BY updated_at DESC, rowid DESC
             LIMIT 1",
        )?;
        let mut rows = stmt.query([inbox_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let raw_summary: String = row.get(5)?;
        let summary_json = serde_json::from_str::<Value>(&raw_summary).unwrap_or(Value::Null);
        Ok(Some(DeliveryRow {
            session_id: row.get(0)?,
            repository: row.get(1)?,
            pr_number: row.get(2)?,
            head_sha: row.get(3)?,
            category: row.get(4)?,
            summary_json,
        }))
    })
}

fn ensure_active_session_and_unverified_clear(
    db: &DeskDb,
    session_id: &str,
) -> Result<(), DbError> {
    db.ensure_session_writable(session_id)?;
    let session = db.get_session(session_id)?;
    if session.ended_at.is_some()
        || matches!(
            session.status.as_str(),
            "archived" | "stopped" | "completed" | "failed" | "cancelled"
        )
    {
        return Err(DbError::Conflict {
            code: "session_not_active",
            message: format!("Session {session_id} is not active"),
        });
    }
    db.reject_if_prior_pm_work_attempt_session(session_id)?;
    db.with_conn(|conn| {
        af_desk_db::session_cli_processes::ensure_no_unverified_cli_process_on_conn(
            conn, session_id,
        )
    })?;
    if db.is_estop_active()? {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "긴급 정지 중이라 지금은 PR 피드백 수정 턴을 시작할 수 없어요".to_string(),
        });
    }
    Ok(())
}

fn load_fix_plan(
    db: &DeskDb,
    scope: &crate::approved_recall::RecallProjectScope,
    inbox_id: &str,
    request_id: Option<&str>,
) -> Result<FixPlan, DbError> {
    let aliases = Registry::aliases(db)?;
    let item = match db.get_inbox_item(inbox_id) {
        Ok(item) => item,
        Err(DbError::NotFound { .. }) => return Err(missing_inbox_item(inbox_id)),
        Err(err) => return Err(err),
    };
    if !scope.allows(item.project_id.as_deref(), &aliases) {
        return Err(missing_inbox_item(inbox_id));
    }
    if let Some(sid) = item.session_id.as_deref() {
        let session = match db.get_session(sid) {
            Ok(session) => session,
            Err(DbError::NotFound { .. }) => return Err(missing_inbox_item(inbox_id)),
            Err(err) => return Err(err),
        };
        if !scope.allows(session.project_id.as_deref(), &aliases) {
            return Err(missing_inbox_item(inbox_id));
        }
    }
    if is_af_inbox_id(inbox_id)
        || af_desk_db::held_queue::is_held_inbox_id(inbox_id)
        || item.kind != "pr_review"
    {
        return Err(DbError::Conflict {
            code: "not_pr_feedback_item",
            message: "PR 피드백 확인함 항목만 수정 턴으로 보낼 수 있어요".to_string(),
        });
    }
    let Some(delivery) = load_latest_delivery(db, inbox_id)? else {
        return Err(DbError::Conflict {
            code: "not_pr_feedback_item",
            message: "PR 피드백 확인함 항목만 수정 턴으로 보낼 수 있어요".to_string(),
        });
    };
    let delivery_session = match db.get_session(&delivery.session_id) {
        Ok(session) => session,
        Err(DbError::NotFound { .. }) => return Err(missing_inbox_item(inbox_id)),
        Err(err) => return Err(err),
    };
    if !scope.allows(delivery_session.project_id.as_deref(), &aliases) {
        return Err(missing_inbox_item(inbox_id));
    }
    if item.session_id.as_deref() != Some(delivery.session_id.as_str()) {
        return Err(DbError::Conflict {
            code: "not_pr_feedback_item",
            message: "PR 피드백 항목과 연결된 대화가 일치하지 않아요".to_string(),
        });
    }

    let client_message_id = derive_client_message_id(
        inbox_id,
        &delivery.repository,
        delivery.pr_number,
        &delivery.head_sha,
        &delivery.category,
        &delivery.summary_json,
        request_id,
    );

    if let Some(existing_fix) = delivery.summary_json.get("fixTurn")
        && let Some(existing_cmid) = existing_fix.get("clientMessageId").and_then(Value::as_str)
        && item.status == "resolved"
        && (existing_cmid == client_message_id || request_id.is_none())
    {
        return Ok(FixPlan::Duplicate {
            item: Box::new(item),
            client_message_id: existing_cmid.to_string(),
            fix_turn: existing_fix.clone(),
        });
    }

    if item.status != "open" || item.resolved_at.is_some() {
        return Err(DbError::Conflict {
            code: "inbox_item_not_open",
            message: "이미 처리되었거나 닫힌 PR 피드백 항목이에요".to_string(),
        });
    }

    db.ensure_session_writable(&delivery.session_id)?;
    if delivery_session.ended_at.is_some()
        || matches!(
            delivery_session.status.as_str(),
            "archived" | "stopped" | "completed" | "failed" | "cancelled"
        )
    {
        return Err(DbError::Conflict {
            code: "session_not_active",
            message: format!("Session {} is not active", delivery.session_id),
        });
    }
    db.reject_if_prior_pm_work_attempt_session(&delivery.session_id)?;
    if db.is_estop_active()? {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "긴급 정지 중이라 지금은 PR 피드백 수정 턴을 시작할 수 없어요".to_string(),
        });
    }

    let pr_url = item
        .pr
        .as_ref()
        .and_then(|pr| pr.get("url"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let title = item
        .pr
        .as_ref()
        .and_then(|pr| pr.get("title"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&item.title)
        .to_string();

    Ok(FixPlan::Dispatch {
        session_id: delivery.session_id,
        repository: delivery.repository,
        pr_number: delivery.pr_number,
        head_sha: delivery.head_sha,
        category: delivery.category,
        pr_url,
        title,
        summary_json: delivery.summary_json,
        client_message_id,
    })
}

struct ResolveFixInput {
    inbox_id: String,
    session_id: String,
    repository: String,
    pr_number: i64,
    head_sha: String,
    client_message_id: String,
    request_id: Option<String>,
    turn_id: Option<String>,
    approved_by: String,
    approved_by_kind: &'static str,
}

fn resolve_after_dispatch(
    db: &DeskDb,
    input: ResolveFixInput,
) -> Result<af_desk_db::InboxItemRecord, DbError> {
    let now = af_desk_db::write::now_iso();
    let fix_turn_json = json!({
        "clientMessageId": input.client_message_id,
        "requestId": input.request_id,
        "turnId": input.turn_id,
        "by": input.approved_by,
        "byKind": input.approved_by_kind,
        "requestedAt": now,
    });
    let resolution_json = json!({
        "by": input.approved_by,
        "byKind": input.approved_by_kind,
        "action": "pr_feedback_fix_turn",
        "clientMessageId": input.client_message_id,
        "requestId": input.request_id,
        "turnId": input.turn_id,
    });
    let resolution_str = serde_json::to_string(&resolution_json)?;
    let fix_turn_str = serde_json::to_string(&fix_turn_json)?;
    let resolved_now = db.with_write_tx(|tx| {
        let updated = tx.execute(
            "UPDATE inbox_items
             SET status = 'resolved',
                 resolution = ?1,
                 resolved_at = ?2,
                 updated_at = ?2
             WHERE id = ?3 AND status = 'open' AND resolved_at IS NULL",
            af_desk_db::rusqlite::params![resolution_str, now, input.inbox_id],
        )?;
        tx.execute(
            "UPDATE session_pr_feedback_deliveries
             SET summary_json = json_set(summary_json, '$.fixTurn', json(?1), '$.dispatchState', 'fix_requested'),
                 updated_at = ?2
             WHERE session_id = ?3
               AND repository = ?4
               AND pr_number = ?5
               AND head_sha = ?6
               AND inbox_item_id = ?7",
            af_desk_db::rusqlite::params![
                fix_turn_str,
                now,
                input.session_id,
                input.repository,
                input.pr_number,
                input.head_sha,
                input.inbox_id,
            ],
        )?;
        Ok(updated > 0)
    })?;
    let item = db.get_inbox_item(&input.inbox_id)?;
    if resolved_now {
        let item_val = serde_json::to_value(&item)?;
        db.with_write_tx(|tx| {
            af_desk_db::write::append_event_on_conn(
                tx,
                Some(&input.session_id),
                "inbox.updated",
                &json!({
                    "item": item_val,
                    "headSha": input.head_sha,
                    "action": "pr_feedback_fix_turn",
                }),
            )
        })?;
    }
    Ok(item)
}

pub(super) async fn handle(raw_iid: &str, ctx: &Batch3Context<'_>) -> Option<Reply> {
    if raw_iid.is_empty() || raw_iid.contains('/') || raw_iid.contains('\0') {
        return None;
    }
    let inbox_id = try_decode_uri_component(raw_iid);
    if inbox_id.is_empty()
        || inbox_id == "."
        || inbox_id == ".."
        || inbox_id.contains('/')
        || inbox_id.contains('\0')
    {
        return Some(ctx.err(
            StatusCode::NOT_FOUND,
            "inbox_item_not_found",
            &format!("Inbox item {inbox_id} not found"),
        ));
    }
    let caller = match resolve_human_caller(ctx) {
        Ok(caller) => caller,
        Err(resp) => return Some(*resp),
    };
    let recall_scope = match recall_scope_for_request(ctx) {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    if fix_turn::is_class_b_off() {
        return Some(unavailable_response_with_message(
            Capability::SessionsPrFeedback,
            Reason::Disabled,
            "PR 피드백 1클릭 수정 기능이 꺼져 있어요",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(resp) => return Some(*resp),
    };
    let request_id = match validate_request_id(body.get("requestId")) {
        Ok(rid) => rid,
        Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request_id", msg)),
    };
    let when_busy = match validate_when_busy(body.get("whenBusy")) {
        Ok(wb) => wb,
        Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_when_busy", msg)),
    };

    let b1 = ctx.as_batch1();
    let item_lock = inbox_fix_lock(&inbox_id);
    let _item_guard = item_lock.lock().await;

    let (scope_db, iid_db, rid_db) = (recall_scope.clone(), inbox_id.clone(), request_id.clone());
    let plan = match run_db(ctx.db, move |db| {
        load_fix_plan(db, &scope_db, &iid_db, rid_db.as_deref())
    })
    .await
    {
        Ok(plan) => plan,
        Err(err) => return Some(db_error_response(err, &b1)),
    };

    let (
        session_id,
        repository,
        pr_number,
        head_sha,
        category,
        pr_url,
        title,
        summary_json,
        client_message_id,
    ) = match plan {
        FixPlan::Duplicate {
            item,
            client_message_id,
            fix_turn,
        } => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "duplicate": true,
                    "inboxItem": item,
                    "clientMessageId": client_message_id,
                    "turn": fix_turn,
                    "isRunDoneTruth": false,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        FixPlan::Dispatch {
            session_id,
            repository,
            pr_number,
            head_sha,
            category,
            pr_url,
            title,
            summary_json,
            client_message_id,
        } => (
            session_id,
            repository,
            pr_number,
            head_sha,
            category,
            pr_url,
            title,
            summary_json,
            client_message_id,
        ),
    };

    crate::session_cli_process::refresh_unverified_for_session(ctx.db, &session_id).await;
    let sid_check = session_id.clone();
    if let Err(err) = run_db(ctx.db, move |db| {
        ensure_active_session_and_unverified_clear(db, &sid_check)
    })
    .await
    {
        return Some(db_error_response(err, &b1));
    }

    let prompt = fix_turn::build_fix_prompt(&FixTurnPromptInput {
        repository: &repository,
        pr_number,
        head_sha: &head_sha,
        category: &category,
        pr_url: &pr_url,
        title: &title,
        summary_json: &summary_json,
    });
    let mut send_body = json!({
        "input": { "text": prompt },
        "clientMessageId": client_message_id,
    });
    if let Some(wb) = when_busy.as_deref() {
        send_body["whenBusy"] = Value::String(wb.to_string());
    }

    let turn_val = match dispatch_session_turn_action(
        ctx,
        recall_scope,
        session_id.clone(),
        "messages".to_string(),
        send_body,
        TurnOrigin::Owner,
    )
    .await
    {
        Ok(val) => val,
        Err(err) => return Some(session_turn_error_response(ctx, err, &b1)),
    };

    let turn_id = turn_val
        .get("turnId")
        .or_else(|| turn_val.get("id"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let is_duplicate = turn_val.get("duplicate").and_then(Value::as_bool) == Some(true);
    let resolve_input = ResolveFixInput {
        inbox_id: inbox_id.clone(),
        session_id,
        repository,
        pr_number,
        head_sha,
        client_message_id: client_message_id.clone(),
        request_id,
        turn_id,
        approved_by: caller.approved_by,
        approved_by_kind: caller.approved_by_kind,
    };
    let updated_item =
        match run_db(ctx.db, move |db| resolve_after_dispatch(db, resolve_input)).await {
            Ok(item) => item,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;

    let status = if is_duplicate {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Some(json_response_opts(
        status,
        &json!({
            "ok": true,
            "duplicate": is_duplicate,
            "inboxItem": updated_item,
            "clientMessageId": client_message_id,
            "turn": turn_val,
            "isRunDoneTruth": false,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}
