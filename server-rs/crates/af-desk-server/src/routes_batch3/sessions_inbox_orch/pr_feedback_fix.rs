use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write_sessions::{TurnEffortPatch, TurnOrigin};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::try_decode_uri_component;
use crate::batch1_context::db_error_response;
use crate::capability::{Capability, Reason, unavailable_response_with_message};
use crate::chat_attachments::PendingUploads;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::af_cli::attach_inbox::is_af_inbox_id;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{SCOPE_MOBILE_STANDARD, run_db};
use crate::routes_batch3::{Batch3Context, recall_scope_for_request};
use crate::routes_wave0::json_response_opts;
use crate::session_pr_feedback::fix_turn::{
    self, ClientMessageIdInput, FixTurnPromptInput, client_message_id_prefix,
    derive_client_message_id, validate_request_id, validate_when_busy,
};

use super::{
    SessionTurnDispatchError, TurnDispatchEnv, dispatch_session_turn_action_locked,
    session_turn_error_response, session_violates_agy_read_only,
};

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

struct ExistingFixTurn {
    item_id: String,
    thread_id: String,
    turn_id: String,
    status: String,
    client_message_id: String,
}

struct DispatchTarget {
    session_id: String,
    attempts: i64,
    repository: String,
    pr_number: i64,
    head_sha: String,
    category: String,
    pr_url: String,
    title: String,
    summary_json: Value,
    client_message_id: String,
}

enum FixPlan {
    Duplicate {
        item: Box<af_desk_db::InboxItemRecord>,
        client_message_id: String,
        fix_turn: Value,
    },
    Recover {
        target: Box<DispatchTarget>,
        existing_turn: ExistingFixTurn,
    },
    Dispatch(Box<DispatchTarget>),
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

fn find_existing_fix_turn_by_prefix(
    db: &DeskDb,
    session_id: &str,
    inbox_id: &str,
    attempts: i64,
) -> Result<Option<ExistingFixTurn>, DbError> {
    let prefix_pattern = format!("{}%", client_message_id_prefix(inbox_id, attempts));
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT i.id, i.thread_id, i.turn_id, COALESCE(t.status, 'completed'),
                    json_extract(i.data, '$.clientMessageId')
             FROM items i
             LEFT JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id
             WHERE i.session_id = ?1
               AND i.kind = 'user_message'
               AND json_extract(i.data, '$.clientMessageId') LIKE ?2
             ORDER BY i.position ASC, i.rowid ASC
             LIMIT 1",
        )?;
        let mut rows = stmt.query(af_desk_db::rusqlite::params![session_id, prefix_pattern])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(ExistingFixTurn {
            item_id: row.get(0)?,
            thread_id: row.get(1)?,
            turn_id: row.get(2)?,
            status: row.get(3)?,
            client_message_id: row.get(4)?,
        }))
    })
}

fn ensure_pr_link_active(
    db: &DeskDb,
    session_id: &str,
    repository: &str,
    pr_number: i64,
) -> Result<(), DbError> {
    let repo_lower = repository.to_ascii_lowercase();
    let active: Option<i64> = db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT 1
             FROM session_pr_links
             WHERE session_id = ?1
               AND repository = ?2
               AND pr_number = ?3
               AND closed_at IS NULL
             LIMIT 1",
        )?;
        let mut rows = stmt.query(af_desk_db::rusqlite::params![
            session_id, repo_lower, pr_number
        ])?;
        rows.next()?
            .map(|r| r.get(0))
            .transpose()
            .map_err(Into::into)
    })?;
    if active.is_none() {
        return Err(DbError::Conflict {
            code: "pr_link_closed",
            message: "연결된 PR이 닫혔거나 더 이상 활성 상태가 아니에요".to_string(),
        });
    }
    Ok(())
}

fn ensure_dispatch_preconditions(
    db: &DeskDb,
    data_dir: &Path,
    delivery: &DeliveryRow,
    check_unverified: bool,
) -> Result<(), SessionTurnDispatchError> {
    db.ensure_session_writable(&delivery.session_id)?;
    let session = db.get_session(&delivery.session_id)?;
    session.validate_wire_role()?;
    if session.ended_at.is_some()
        || matches!(
            session.status.as_str(),
            "archived" | "stopped" | "completed" | "failed" | "cancelled"
        )
    {
        return Err(SessionTurnDispatchError::Db(DbError::Conflict {
            code: "session_not_active",
            message: format!("Session {} is not active", delivery.session_id),
        }));
    }
    ensure_pr_link_active(
        db,
        &delivery.session_id,
        &delivery.repository,
        delivery.pr_number,
    )?;
    db.reject_if_prior_pm_work_attempt_session(&delivery.session_id)?;
    if check_unverified {
        db.with_conn(|conn| {
            af_desk_db::session_cli_processes::ensure_no_unverified_cli_process_on_conn(
                conn,
                &delivery.session_id,
            )
        })?;
    }
    if db.is_estop_active()? {
        return Err(SessionTurnDispatchError::Db(DbError::Forbidden {
            code: "estop_active",
            message: "긴급 정지 중이라 지금은 PR 피드백 수정 턴을 시작할 수 없어요".to_string(),
        }));
    }
    if session_violates_agy_read_only(db, data_dir, &session, None) {
        return Err(SessionTurnDispatchError::CapabilityUnavailable);
    }
    Ok(())
}

fn fix_turn_accepts_client_message_id(
    existing_fix: &Value,
    attempts: i64,
    candidate_cmid: &str,
    request_id: Option<&str>,
) -> bool {
    let recorded_attempts = existing_fix
        .get("attempts")
        .and_then(Value::as_i64)
        .unwrap_or(attempts);
    if recorded_attempts != attempts {
        return false;
    }
    if request_id.is_none() {
        return existing_fix
            .get("clientMessageId")
            .and_then(Value::as_str)
            .is_some();
    }
    if existing_fix.get("clientMessageId").and_then(Value::as_str) == Some(candidate_cmid) {
        return true;
    }
    if existing_fix
        .get("recoveredClientMessageId")
        .and_then(Value::as_str)
        == Some(candidate_cmid)
    {
        return true;
    }
    existing_fix
        .get("acceptedClientMessageIds")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(candidate_cmid)))
}

fn load_fix_plan(
    db: &DeskDb,
    data_dir: &Path,
    scope: &crate::approved_recall::RecallProjectScope,
    inbox_id: &str,
    request_id: Option<&str>,
    check_unverified: bool,
) -> Result<FixPlan, SessionTurnDispatchError> {
    let aliases = Registry::aliases(db)?;
    let item = match db.get_inbox_item(inbox_id) {
        Ok(item) => item,
        Err(DbError::NotFound { .. }) => return Err(missing_inbox_item(inbox_id).into()),
        Err(err) => return Err(err.into()),
    };
    if !scope.allows(item.project_id.as_deref(), &aliases) {
        return Err(missing_inbox_item(inbox_id).into());
    }
    if let Some(sid) = item.session_id.as_deref() {
        let session = match db.get_session(sid) {
            Ok(session) => session,
            Err(DbError::NotFound { .. }) => return Err(missing_inbox_item(inbox_id).into()),
            Err(err) => return Err(err.into()),
        };
        if !scope.allows(session.project_id.as_deref(), &aliases) {
            return Err(missing_inbox_item(inbox_id).into());
        }
    }
    if is_af_inbox_id(inbox_id)
        || af_desk_db::held_queue::is_held_inbox_id(inbox_id)
        || item.kind != "pr_review"
    {
        return Err(SessionTurnDispatchError::Db(DbError::Conflict {
            code: "not_pr_feedback_item",
            message: "PR 피드백 확인함 항목만 수정 턴으로 보낼 수 있어요".to_string(),
        }));
    }
    let Some(delivery) = load_latest_delivery(db, inbox_id)? else {
        return Err(SessionTurnDispatchError::Db(DbError::Conflict {
            code: "not_pr_feedback_item",
            message: "PR 피드백 확인함 항목만 수정 턴으로 보낼 수 있어요".to_string(),
        }));
    };
    let delivery_session = match db.get_session(&delivery.session_id) {
        Ok(session) => session,
        Err(DbError::NotFound { .. }) => return Err(missing_inbox_item(inbox_id).into()),
        Err(err) => return Err(err.into()),
    };
    if !scope.allows(delivery_session.project_id.as_deref(), &aliases) {
        return Err(missing_inbox_item(inbox_id).into());
    }
    if item.session_id.as_deref() != Some(delivery.session_id.as_str()) {
        return Err(SessionTurnDispatchError::Db(DbError::Conflict {
            code: "not_pr_feedback_item",
            message: "PR 피드백 항목과 연결된 대화가 일치하지 않아요".to_string(),
        }));
    }

    let attempts = item.attempts.max(0);
    let client_message_id = derive_client_message_id(&ClientMessageIdInput {
        inbox_item_id: inbox_id,
        attempts,
        repository: &delivery.repository,
        pr_number: delivery.pr_number,
        head_sha: &delivery.head_sha,
        category: &delivery.category,
        summary_json: &delivery.summary_json,
        request_id,
    });

    if let Some(existing_fix) = delivery.summary_json.get("fixTurn")
        && let Some(existing_cmid) = existing_fix.get("clientMessageId").and_then(Value::as_str)
        && item.status == "resolved"
        && fix_turn_accepts_client_message_id(
            existing_fix,
            attempts,
            &client_message_id,
            request_id,
        )
    {
        return Ok(FixPlan::Duplicate {
            item: Box::new(item),
            client_message_id: existing_cmid.to_string(),
            fix_turn: existing_fix.clone(),
        });
    }

    if item.status != "open" || item.resolved_at.is_some() {
        return Err(SessionTurnDispatchError::Db(DbError::Conflict {
            code: "inbox_item_not_open",
            message: "이미 처리되었거나 닫힌 PR 피드백 항목이에요".to_string(),
        }));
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

    let target = Box::new(DispatchTarget {
        session_id: delivery.session_id.clone(),
        attempts,
        repository: delivery.repository.clone(),
        pr_number: delivery.pr_number,
        head_sha: delivery.head_sha.clone(),
        category: delivery.category.clone(),
        pr_url,
        title,
        summary_json: delivery.summary_json.clone(),
        client_message_id,
    });

    if let Some(existing_turn) =
        find_existing_fix_turn_by_prefix(db, &delivery.session_id, inbox_id, attempts)?
    {
        return Ok(FixPlan::Recover {
            target,
            existing_turn,
        });
    }

    ensure_dispatch_preconditions(db, data_dir, &delivery, check_unverified)?;
    Ok(FixPlan::Dispatch(target))
}

struct ResolveFixInput {
    inbox_id: String,
    session_id: String,
    attempts: i64,
    repository: String,
    pr_number: i64,
    head_sha: String,
    client_message_id: String,
    recovered_client_message_id: Option<String>,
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
    let mut accepted_ids = vec![input.client_message_id.clone()];
    if let Some(ref recovered) = input.recovered_client_message_id
        && recovered != &input.client_message_id
    {
        accepted_ids.push(recovered.clone());
    }
    let fix_turn_json = json!({
        "clientMessageId": input.client_message_id,
        "recoveredClientMessageId": input.recovered_client_message_id,
        "acceptedClientMessageIds": accepted_ids,
        "attempts": input.attempts,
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
        "recoveredClientMessageId": input.recovered_client_message_id,
        "attempts": input.attempts,
        "requestId": input.request_id,
        "turnId": input.turn_id,
    });
    let resolution_str = serde_json::to_string(&resolution_json)?;
    let fix_turn_str = serde_json::to_string(&fix_turn_json)?;
    db.with_write_tx(|tx| {
        let updated = tx.execute(
            "UPDATE inbox_items
             SET status = 'resolved',
                 resolution = ?1,
                 resolved_at = ?2,
                 updated_at = ?2
             WHERE id = ?3 AND status = 'open' AND resolved_at IS NULL AND attempts = ?4",
            af_desk_db::rusqlite::params![resolution_str, now, input.inbox_id, input.attempts],
        )?;
        if updated > 0 {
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
        }
        let item = af_desk_db::read::get_inbox_item_on_conn(tx, &input.inbox_id)?;
        if updated > 0 {
            let item_val = serde_json::to_value(&item)?;
            af_desk_db::write::append_event_on_conn(
                tx,
                Some(&input.session_id),
                "inbox.updated",
                &json!({
                    "item": item_val,
                    "headSha": input.head_sha,
                    "action": "pr_feedback_fix_turn",
                }),
            )?;
            Ok(item)
        } else if item.status == "open" && item.attempts != input.attempts {
            Err(DbError::Conflict {
                code: "inbox_item_not_open",
                message: "확인함 항목 회차가 바뀌어 닫지 않았어요".to_string(),
            })
        } else {
            Ok(item)
        }
    })
}

fn duplicate_reply(
    ctx: &Batch3Context<'_>,
    item: &af_desk_db::InboxItemRecord,
    client_message_id: &str,
    turn: &Value,
) -> Reply {
    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "duplicate": true,
            "inboxItem": item,
            "clientMessageId": client_message_id,
            "turn": turn,
            "isRunDoneTruth": false,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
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

    let (scope_pre, iid_pre, rid_pre, dir_pre) = (
        recall_scope.clone(),
        inbox_id.clone(),
        request_id.clone(),
        ctx.data_dir.to_path_buf(),
    );
    let pre_plan = match run_db(ctx.db, move |db| {
        load_fix_plan(
            db,
            &dir_pre,
            &scope_pre,
            &iid_pre,
            rid_pre.as_deref(),
            false,
        )
        .map_err(|err| match err {
            SessionTurnDispatchError::Db(db_err) => db_err,
            SessionTurnDispatchError::CapabilityUnavailable => DbError::Conflict {
                code: crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                message: crate::providers::agy_read_only_unavailable_message(),
            },
            other => DbError::Io(std::io::Error::other(format!("{other:?}"))),
        })
    })
    .await
    {
        Ok(plan) => plan,
        Err(DbError::Conflict { code, .. })
            if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
        {
            return Some(session_turn_error_response(
                ctx,
                SessionTurnDispatchError::CapabilityUnavailable,
                &b1,
            ));
        }
        Err(err) => return Some(db_error_response(err, &b1)),
    };

    let session_id = match pre_plan {
        FixPlan::Duplicate {
            item,
            client_message_id,
            fix_turn,
        } => {
            return Some(duplicate_reply(ctx, &item, &client_message_id, &fix_turn));
        }
        FixPlan::Recover { target, .. } | FixPlan::Dispatch(target) => target.session_id,
    };

    let session_lock = ctx.state.session.session_lock(&session_id);
    let (target, is_duplicate, turn_val, recovered_client_message_id) = {
        let _session_guard = session_lock.lock().await;
        crate::session_cli_process::refresh_unverified_for_session(ctx.db, &session_id).await;

        let (scope_db, iid_db, rid_db, dir_db) = (
            recall_scope.clone(),
            inbox_id.clone(),
            request_id.clone(),
            ctx.data_dir.to_path_buf(),
        );
        let locked_plan = match run_db(ctx.db, move |db| {
            load_fix_plan(db, &dir_db, &scope_db, &iid_db, rid_db.as_deref(), true).map_err(|err| {
                match err {
                    SessionTurnDispatchError::Db(db_err) => db_err,
                    SessionTurnDispatchError::CapabilityUnavailable => DbError::Conflict {
                        code: crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        message: crate::providers::agy_read_only_unavailable_message(),
                    },
                    other => DbError::Io(std::io::Error::other(format!("{other:?}"))),
                }
            })
        })
        .await
        {
            Ok(plan) => plan,
            Err(DbError::Conflict { code, .. })
                if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
            {
                return Some(session_turn_error_response(
                    ctx,
                    SessionTurnDispatchError::CapabilityUnavailable,
                    &b1,
                ));
            }
            Err(err) => return Some(db_error_response(err, &b1)),
        };

        match locked_plan {
            FixPlan::Duplicate {
                item,
                client_message_id,
                fix_turn,
            } => {
                return Some(duplicate_reply(ctx, &item, &client_message_id, &fix_turn));
            }
            FixPlan::Recover {
                mut target,
                existing_turn,
            } => {
                let caller_cmid = target.client_message_id.clone();
                let saved_cmid = existing_turn.client_message_id.clone();
                let recovered_cmid = (caller_cmid != saved_cmid).then_some(caller_cmid);
                let turn_val = json!({
                    "ok": true,
                    "duplicate": true,
                    "sessionId": target.session_id,
                    "threadId": existing_turn.thread_id,
                    "turnId": existing_turn.turn_id,
                    "itemId": existing_turn.item_id,
                    "status": existing_turn.status,
                    "clientMessageId": saved_cmid,
                });
                target.client_message_id = saved_cmid;
                (target, true, turn_val, recovered_cmid)
            }
            FixPlan::Dispatch(target) => {
                let prompt = fix_turn::build_fix_prompt(&FixTurnPromptInput {
                    repository: &target.repository,
                    pr_number: target.pr_number,
                    head_sha: &target.head_sha,
                    category: &target.category,
                    pr_url: &target.pr_url,
                    title: &target.title,
                    summary_json: &target.summary_json,
                });
                let mut send_body = json!({
                    "input": { "text": prompt },
                    "clientMessageId": target.client_message_id,
                });
                if let Some(wb) = when_busy.as_deref() {
                    send_body["whenBusy"] = Value::String(wb.to_string());
                }
                let env = match TurnDispatchEnv::with_scope(ctx, recall_scope) {
                    Ok(env) => env,
                    Err(err) => {
                        return Some(session_turn_error_response(
                            ctx,
                            SessionTurnDispatchError::MobileDevice(err),
                            &b1,
                        ));
                    }
                };
                let turn_val = match dispatch_session_turn_action_locked(
                    &env,
                    target.session_id.clone(),
                    "messages".to_string(),
                    send_body,
                    (
                        None,
                        TurnEffortPatch::Unchanged,
                        af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
                    ),
                    PendingUploads::default(),
                    (None, true, TurnOrigin::Owner),
                )
                .await
                {
                    Ok(val) => val,
                    Err(err) => return Some(session_turn_error_response(ctx, err, &b1)),
                };
                let is_dup = turn_val.get("duplicate").and_then(Value::as_bool) == Some(true);
                (target, is_dup, turn_val, None)
            }
        }
    };

    let turn_id = turn_val
        .get("turnId")
        .or_else(|| turn_val.get("id"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let client_message_id = target.client_message_id.clone();
    let resolve_input = ResolveFixInput {
        inbox_id: inbox_id.clone(),
        session_id: target.session_id,
        attempts: target.attempts,
        repository: target.repository,
        pr_number: target.pr_number,
        head_sha: target.head_sha,
        client_message_id: client_message_id.clone(),
        recovered_client_message_id,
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

    if is_duplicate {
        Some(duplicate_reply(
            ctx,
            &updated_item,
            &client_message_id,
            &turn_val,
        ))
    } else {
        Some(json_response_opts(
            StatusCode::ACCEPTED,
            &json!({
                "ok": true,
                "duplicate": false,
                "inboxItem": updated_item,
                "clientMessageId": client_message_id,
                "turn": turn_val,
                "isRunDoneTruth": false,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_desk_db::automation_guards_pr_feedback::{
        BindSessionPrLinkInput, SessionPrFeedbackCategory, SessionPrFeedbackInput,
        SessionPrFeedbackOutcome, SessionPrFeedbackStore,
    };

    #[test]
    fn resolve_after_dispatch_rejects_stale_attempts_without_closing_reopened_item() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("in-memory db");
        let root = std::env::temp_dir().join(format!("af-stale-att-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("mkdir");
        db.create_project(&json!({ "id": "proj-1", "name": "P1", "path": root }))
            .expect("create project");
        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "worker",
                    "projectId": "proj-1",
                    "cwd": root,
                    "title": "Stale",
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create session");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: &sess.id,
            repository: "acme/stale",
            pr_number: 5,
            server_verified: true,
        })
        .expect("bind pr");
        let inbox_id = match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: &sess.id,
                repository: "acme/stale",
                pr_number: 5,
                head_sha: "sha-5",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("proj-1"),
                title: "Stale test",
                body: Some("fail"),
                pr_json: &json!({
                    "repository": "acme/stale",
                    "number": 5,
                    "url": "https://github.com/acme/stale/pull/5",
                    "state": "open",
                    "title": "Stale test",
                    "headSha": "sha-5",
                }),
                summary_json: &json!({ "failingChecks": ["check"] }),
                max_notifications_per_pr: None,
            })
            .expect("record feedback")
        {
            SessionPrFeedbackOutcome::Created { inbox_item_id, .. } => inbox_item_id,
            other => panic!("expected Created, got {other:?}"),
        };

        let retried = db.retry_inbox_item(&inbox_id, None).expect("retry");
        assert_eq!(retried.status, "open");
        assert_eq!(retried.attempts, 2);

        let err = resolve_after_dispatch(
            &db,
            ResolveFixInput {
                inbox_id: inbox_id.clone(),
                session_id: sess.id.clone(),
                attempts: 1,
                repository: "acme/stale".to_string(),
                pr_number: 5,
                head_sha: "sha-5".to_string(),
                client_message_id: "pr-feedback-fix:item:a1:key".to_string(),
                recovered_client_message_id: None,
                request_id: Some("r1".to_string()),
                turn_id: Some("t1".to_string()),
                approved_by: "local-human".to_string(),
                approved_by_kind: "desktop_owner",
            },
        )
        .expect_err("stale attempts must conflict");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "inbox_item_not_open",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );

        let after = db.get_inbox_item(&inbox_id).expect("re-read");
        assert_eq!(after.status, "open");
        assert_eq!(after.attempts, 2);
        assert!(after.resolution.is_none());
        assert!(after.resolved_at.is_none());
        let delivery = load_latest_delivery(&db, &inbox_id)
            .expect("load delivery")
            .expect("delivery");
        assert!(delivery.summary_json.get("fixTurn").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
