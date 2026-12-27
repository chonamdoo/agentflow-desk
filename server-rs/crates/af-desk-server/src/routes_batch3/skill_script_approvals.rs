use std::collections::HashSet;
use std::sync::Arc;

use af_desk_db::bot_home_skills::SkillActivation;
use af_desk_db::skill_script_approvals::is_skill_script_action;
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::approved_recall::RecallProjectScope;
use crate::auth::try_decode_uri_component;
use crate::batch1_context::db_error_response;
use crate::batch2_state::Batch2State;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::routes_batch3::{Batch3Context, recall_scope_for_request};
use crate::routes_wave0::json_response_opts;

enum Target {
    Approval {
        approval_id: String,
        path_bot_id: Option<String>,
    },
    Ticket(String),
}

impl Target {
    fn of(method: &Method, trimmed: &str, body: &[u8]) -> Option<Self> {
        if *method != Method::POST {
            return None;
        }
        let route = trimmed.strip_prefix("/bots/")?;
        match route {
            "tickets/issue" => {
                return body_text(body, "/approvalId").map(|approval_id| Self::Approval {
                    approval_id,
                    path_bot_id: None,
                });
            }
            "tickets/dispatch" => {
                return body_text(body, "/ticket/ticketId").map(Self::Ticket);
            }
            _ => {}
        }
        if let Some(rest) = route.strip_prefix("approvals/") {
            return rest.strip_suffix("/deny").map(|id| Self::Approval {
                approval_id: try_decode_uri_component(id),
                path_bot_id: None,
            });
        }
        let (raw_bot_id, tail) = route.split_once('/')?;
        let (raw_approval_id, decision) = tail.strip_prefix("approvals/")?.rsplit_once('/')?;
        matches!(decision, "approve" | "execute" | "deny" | "answer").then(|| Self::Approval {
            approval_id: try_decode_uri_component(raw_approval_id),
            path_bot_id: Some(try_decode_uri_component(raw_bot_id)),
        })
    }

    fn path_bot_id(&self) -> Option<&str> {
        match self {
            Self::Approval { path_bot_id, .. } => path_bot_id.as_deref(),
            Self::Ticket(_) => None,
        }
    }

    fn bot_id(self, db: &DeskDb) -> Result<Option<String>, DbError> {
        let approval_id = match self {
            Self::Approval { approval_id, .. } => approval_id,
            Self::Ticket(ticket_id) => match db.load_bot_action_ticket(&ticket_id)? {
                Some(ticket) => ticket.approval_id,
                None => return Ok(None),
            },
        };
        db.skill_script_approval_bot_id(&approval_id)
    }
}

fn body_text(body: &[u8], pointer: &str) -> Option<String> {
    serde_json::from_slice::<Value>(body)
        .ok()?
        .pointer(pointer)?
        .as_str()
        .map(|text| text.trim().to_string())
}

fn bot_in_scope(
    db: &DeskDb,
    bot_id: &str,
    allows_project: &impl Fn(&str) -> bool,
) -> Result<bool, DbError> {
    let bot = db.get_bot(bot_id)?;
    Ok(bot["projectId"]
        .as_str()
        .map(str::trim)
        .is_some_and(|project_id| !project_id.is_empty() && allows_project(project_id)))
}

pub(super) fn scripts_in_scope(
    db: &DeskDb,
    scope: RecallProjectScope,
    bot_id: &str,
) -> Result<bool, DbError> {
    if scope == RecallProjectScope::Unrestricted {
        return Ok(true);
    }
    bot_in_scope(db, bot_id, &scope.project_filter(db)?)
}

pub(super) async fn refuse_out_of_scope(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let target = Target::of(method, trimmed, ctx.body)?;
    let scope = recall_scope_for_request(ctx);
    if matches!(scope, Ok(RecallProjectScope::Unrestricted)) {
        return None;
    }
    let b1 = ctx.as_batch1();
    let path_bot_id = target.path_bot_id().map(ToString::to_string);
    let lookup = run_db(ctx.db, move |db| {
        let Some(owner_bot_id) = target.bot_id(db)? else {
            return Ok(None);
        };
        if let Some(req_bot_id) = path_bot_id {
            let trimmed_bot_id = req_bot_id.trim();
            let matches_owner = !trimmed_bot_id.is_empty()
                && db
                    .get_bot(trimmed_bot_id)
                    .ok()
                    .and_then(|bot| bot["botId"].as_str().map(str::to_string))
                    .as_deref()
                    == Some(owner_bot_id.as_str());
            if !matches_owner {
                return Ok(None);
            }
        }
        Ok(Some(owner_bot_id))
    })
    .await;
    let bot_id = match lookup {
        Ok(bot_id) => bot_id?,
        Err(err) => return Some(db_error_response(err, &b1)),
    };
    let scope = match scope {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    let allowed = run_db(ctx.db, move |db| {
        bot_in_scope(db, &bot_id, &scope.project_filter(db)?)
    })
    .await;
    match allowed {
        Ok(true) => None,
        Ok(false) => Some(ctx.err(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session is not permitted to access this bot's project.",
        )),
        Err(err) => Some(db_error_response(err, &b1)),
    }
}

pub(super) fn list_scope(ctx: &Batch3Context<'_>) -> RecallProjectScope {
    recall_scope_for_request(ctx).unwrap_or_else(|_| RecallProjectScope::Projects(Vec::new()))
}

pub(super) fn visible_approvals(
    db: &DeskDb,
    scope: &RecallProjectScope,
    approvals: Vec<Value>,
) -> Result<Vec<Value>, DbError> {
    if *scope == RecallProjectScope::Unrestricted {
        return Ok(approvals);
    }
    let allows_project = scope.clone().project_filter(db)?;
    let mut visible = Vec::with_capacity(approvals.len());
    for approval in approvals {
        let is_script = approval["actionId"]
            .as_str()
            .is_some_and(is_skill_script_action);
        let bot_id = approval["botId"].as_str().unwrap_or_default();
        if !is_script || bot_in_scope(db, bot_id, &allows_project)? {
            visible.push(approval);
        }
    }
    Ok(visible)
}

pub(super) async fn phones_in_scope(
    db: &Arc<DeskDb>,
    b2: &Batch2State,
    approval_id: &str,
) -> HashSet<String> {
    let live = b2.live_mobile_device_ids();
    let approval_id = approval_id.to_string();
    let phones: Vec<(String, RecallProjectScope)> = live
        .iter()
        .filter_map(|id| b2.verified_mobile_session_by_id(id))
        .map(|phone| {
            (
                phone.session_id,
                RecallProjectScope::from_allowed(Some(phone.allowed_project_ids)),
            )
        })
        .collect();
    run_db(db, move |db| {
        let Some(bot_id) = db.skill_script_approval_bot_id(&approval_id)? else {
            return Ok(live);
        };
        let mut reached = HashSet::new();
        for (session_id, scope) in phones {
            if scripts_in_scope(db, scope, &bot_id)? {
                reached.insert(session_id);
            }
        }
        Ok(reached)
    })
    .await
    .unwrap_or_default()
}

pub(super) async fn activation_response(
    activation: SkillActivation,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    match activation {
        SkillActivation::Activated(payload) => {
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
        SkillActivation::ApprovalRequired(approval) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(
                StatusCode::FORBIDDEN,
                &json!({
                    "error": {
                        "code": "script_execution_not_approved",
                        "message": "This skill contains scripts and needs approval first."
                    },
                    "approval": approval
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}
