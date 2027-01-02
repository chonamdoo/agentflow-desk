use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::host_mode::HostMode;
use bytes::Bytes;
use http::StatusCode;
use http::header::{CACHE_CONTROL, HeaderValue};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::projects::{
    CommandProviderFilter, list_folder_tree, read_slash_commands_for_context,
    resolve_command_home_dir,
};
use crate::providers::team_records::{MAX_RESULT_BYTES, RecordBases, TeamRecordRef};
#[cfg(windows)]
use crate::routes_batch1::resolve_contained_path;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::registry::Registry;

const MAX_READ_FILE_BYTES: usize = 1024 * 1024;
const SESSION_LOOKUP_MAX: usize = 100;
const SESSION_ID_MAX_CHARS: usize = 200;

fn lookup_ids(raw: &str) -> Result<Vec<String>, DbError> {
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    let mut count = 0usize;
    for part in raw.split(',') {
        count += 1;
        if count > SESSION_LOOKUP_MAX
            || part.is_empty()
            || part.trim().is_empty()
            || part.chars().nth(SESSION_ID_MAX_CHARS).is_some()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_query",
                message: "Invalid session ids".into(),
            });
        }
        if seen.insert(part) {
            ids.push(part.to_string());
        }
    }
    Ok(ids)
}

fn with_limit_resume(
    db: &DeskDb,
    data_dir: &Path,
    session: &SessionRecord,
    is_owner: bool,
) -> Result<Value, DbError> {
    let mut detail = serde_json::to_value(session)?;
    crate::policy_shadow::enrich_session_host_login_in_use_on_db(db, session, &mut detail);
    let views = crate::session_extensions::limit_session_views(db, data_dir, &session.id)?;
    detail["limitResume"] = views.limit_resume;
    if !views.limit_notification.is_null() {
        detail["limitNotification"] = views.limit_notification;
    }
    db.enrich_session_value_context_handoff(&session.id, &mut detail, is_owner)?;
    db.enrich_session_value_pm_pending_wake(&session.id, &mut detail)?;
    crate::session_cli_process::StopState::of(&db.list_stopping_cli_processes(&session.id)?)
        .describe(&mut detail);
    Ok(detail)
}

fn tool_call_output(item_id: &str, item: &Value) -> Value {
    let output = item.get("output");
    let text = output
        .and_then(|o| o.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let total_bytes = text.len() as u64;
    let truncated = output
        .and_then(|o| o.get("truncated"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let output_bytes = output
        .and_then(|o| o.get("totalBytes"))
        .and_then(Value::as_u64)
        .unwrap_or(total_bytes)
        .max(total_bytes);
    json!({
        "itemId": item_id,
        "text": text,
        "totalBytes": total_bytes,
        "truncated": truncated,
        "outputBytes": output_bytes,
    })
}

enum ItemOutput {
    Stored(Value),
    Recorded(String),
}

fn teammate_record(item: &Value, bases: RecordBases<'_>) -> Result<String, DbError> {
    item.get("result")
        .and_then(TeamRecordRef::from_wire_json)
        .and_then(|record| record.read_result(bases))
        .ok_or_else(|| DbError::NotFound {
            code: "output_gone",
            message: "The teammate record is gone".to_string(),
        })
}

fn teammate_output(item_id: &str, text: &str) -> Value {
    let shown = &text[..text.floor_char_boundary(MAX_RESULT_BYTES)];
    json!({
        "itemId": item_id,
        "text": shown,
        "totalBytes": shown.len(),
        "truncated": shown.len() < text.len(),
        "outputBytes": text.len(),
    })
}

async fn work_tasks_view(
    ctx: &Batch1Context<'_>,
    session_id: &str,
) -> Result<Option<Value>, DbError> {
    let Some(work_tasks) = ctx.work_tasks.as_ref() else {
        return Ok(None);
    };
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(ctx.data_dir)) {
        return Ok(None);
    }
    let Some((project_id, view)) = work_tasks
        .load_session_view(
            ctx.db,
            ctx.data_dir,
            session_id,
            ctx.host_mode != HostMode::Normal,
        )
        .await?
    else {
        return Ok(None);
    };
    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    let allowed = run_db(ctx.db, move |db| Ok(scope.project_filter(db)?(&project_id))).await?;
    Ok(allowed.then_some(view))
}

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    if path == "/sessions" {
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let q = parse_query_map(ctx.raw_query);
        let project_id = q.get("projectId").cloned();
        let role = q.get("role").cloned();
        let status = q.get("status").cloned();
        let include_archived = q.get("archived").is_some_and(|v| v == "true");
        let ids = q.get("ids").cloned();
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let ids = ids.as_deref().map(lookup_ids).transpose()?;
            let registry = Registry::aliases(db)?;
            let db_project_filter = if scope.is_restricted() {
                None
            } else {
                project_id.clone().map(|mut id| {
                    registry.storage_id(&mut id);
                    id
                })
            };
            let mut sessions = match &ids {
                Some(ids) => db.list_visible_sessions_by_ids(
                    ids,
                    db_project_filter.as_deref(),
                    role.as_deref(),
                    status.as_deref(),
                )?,
                None => db.list_visible_sessions(
                    db_project_filter.as_deref(),
                    role.as_deref(),
                    status.as_deref(),
                    include_archived,
                )?,
            };
            if scope.is_restricted() {
                sessions.retain(|session| {
                    scope.allows_requested(
                        project_id.as_deref(),
                        session.project_id.as_deref(),
                        &registry,
                    )
                });
            }
            crate::policy_shadow::populate_sessions_effective_autonomy_on_db(
                db,
                &data_dir,
                &mut sessions,
            );
            for session in &mut sessions {
                registry.session(session);
            }
            let mut list = serde_json::to_value(&sessions)?;
            crate::policy_shadow::enrich_sessions_host_login_in_use_on_db(
                db,
                sessions
                    .iter()
                    .map(|s| (s.id.as_str(), s.provider.as_str(), s.account_id.as_deref())),
                &mut list,
            );
            db.enrich_sessions_array_context_handoff(&mut list, is_owner)?;
            db.enrich_sessions_array_pm_pending_wake(&mut list)?;
            Ok(list)
        })
        .await;
        return Some(match res {
            Ok(list) => {
                let mut resp =
                    json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp);
                super::etag::mark(&mut resp, false, Vec::new());
                resp
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/sessions/resumable" {
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
            let mut sessions = db.list_resumable_sessions(
                scope.allowed_ids(None, &registry).as_deref(),
                crate::restart_resume::enabled(),
            )?;
            for session in &mut sessions {
                if let Some(id) = &mut session.project_id {
                    registry.public_id(id);
                }
            }
            let mut list = serde_json::to_value(&sessions)?;
            crate::policy_shadow::enrich_sessions_host_login_in_use_on_db(
                db,
                sessions
                    .iter()
                    .map(|s| (s.id.as_str(), s.provider.as_str(), s.account_id.as_deref())),
                &mut list,
            );
            db.enrich_sessions_array_context_handoff(&mut list, is_owner)?;
            db.enrich_sessions_array_pm_pending_wake(&mut list)?;
            Ok(list)
        })
        .await;
        return Some(match res {
            Ok(sessions) => json_response_opts(
                StatusCode::OK,
                &json!({ "sessions": sessions }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, ctx),
        });
    }

    let rest = path.strip_prefix("/sessions/")?;
    let mut parts = rest.splitn(2, '/');
    let id = parts.next()?.to_string();
    if id.is_empty() {
        return None;
    }
    let sub = parts.next();

    match sub {
        None => {
            let data_dir = ctx.data_dir.to_path_buf();
            let subagent_control = ctx.subagent_control.clone();
            let session_id = id.clone();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                let mut detail = db.session_detail(&id)?;
                let raw_project_id = detail.session.project_id.clone();
                let aliases = Registry::aliases(db)?;
                for rec in &mut detail.items {
                    crate::utility_model::normalize_legacy_utility_followups(std::slice::from_mut(
                        &mut rec.item,
                    ));
                    if !is_owner {
                        af_desk_db::context_handoff::redact_context_handoff_item_for_non_owner(
                            &mut rec.item,
                        );
                    }
                }
                let attached_control = subagent_control.as_ref().is_some_and(|ctrl| {
                    ctrl.coordinator.enrich_items_for_http(
                        &crate::subagent_control::HttpEnrichContext {
                            db,
                            data_dir: &data_dir,
                            session: &detail.session,
                            raw_project_id: raw_project_id.as_deref(),
                            aliases: &aliases,
                            threads: &detail.threads,
                        },
                        &mut detail.items,
                        ctrl,
                    )
                });
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut detail.session,
                );
                aliases.session(&mut detail.session);
                let session = with_limit_resume(db, &data_dir, &detail.session, is_owner)?;
                let queued_messages = crate::held_queue::shape_queued_messages_json(
                    &detail.queued_messages,
                    is_owner,
                );
                let turn_timing = crate::turn_budget_diagnostics::compute_session_turn_timing_on_db(
                    db,
                    &detail.session.id,
                    &detail.turns,
                );
                let mut detail = serde_json::to_value(&detail)?;
                detail["session"] = session;
                detail["queuedMessages"] = Value::Array(queued_messages);
                if let Some(timing) = turn_timing {
                    detail["turnTiming"] = serde_json::to_value(timing)?;
                }
                Ok((detail, attached_control))
            })
            .await;
            Some(match res {
                Ok((mut detail, attached_control)) => {
                    match work_tasks_view(ctx, &session_id).await {
                        Ok(Some(view)) => detail["workTasks"] = view,
                        Ok(None) => {}
                        Err(err) => return Some(db_error_response(err, ctx)),
                    }
                    let mut resp =
                        json_response_opts(StatusCode::OK, &detail, ctx.csp_host, ctx.skip_csp);
                    if attached_control {
                        resp.headers_mut()
                            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    } else {
                        super::etag::mark(&mut resp, false, Vec::new());
                    }
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("snapshot") => {
            let q = parse_query_map(ctx.raw_query);
            let data_dir = ctx.data_dir.to_path_buf();
            let subagent_control = ctx.subagent_control.clone();
            let actor = ctx.actor.to_string();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                let invalid = || DbError::InvalidInput {
                    code: "invalid_query",
                    message: "Invalid transcript window".into(),
                };
                let limit = q
                    .get("turns")
                    .map(|v| v.parse::<usize>())
                    .transpose()
                    .map_err(|_| invalid())?;
                let count = match q
                    .get("countEarlier")
                    .map(|v| v.to_ascii_lowercase())
                    .as_deref()
                {
                    None | Some("true" | "1" | "yes" | "on" | "y" | "enabled") => true,
                    Some("false" | "0" | "no" | "off" | "n" | "disabled") => false,
                    _ => return Err(invalid()),
                };
                if limit.is_none() && (q.contains_key("before") || q.contains_key("item")) {
                    return Err(invalid());
                }
                let mut snapshot = db.session_snapshot(
                    &id,
                    limit.map(|turns| af_desk_db::read::SnapshotQuery {
                        turns,
                        before: q.get("before").map(String::as_str),
                        item: q.get("item").map(String::as_str),
                        count_earlier: count,
                    }),
                )?;
                let allows_todo_reads = crate::session_todos::session_allows_todo_reads(
                    db,
                    &data_dir,
                    &actor,
                    &snapshot.session,
                );
                if !allows_todo_reads {
                    snapshot.active_todo_plan = None;
                    snapshot.items.retain(|rec| {
                        rec.item.get("kind").and_then(Value::as_str) != Some("todo_list")
                    });
                    if let Some(focused) = snapshot.focused.as_mut() {
                        focused.items.retain(|rec| {
                            rec.item.get("kind").and_then(Value::as_str) != Some("todo_list")
                        });
                    }
                }
                let raw_project_id = snapshot.session.project_id.clone();
                let aliases = Registry::aliases(db)?;
                for rec in &mut snapshot.items {
                    crate::utility_model::normalize_legacy_utility_followups(std::slice::from_mut(
                        &mut rec.item,
                    ));
                    if !is_owner {
                        af_desk_db::context_handoff::redact_context_handoff_item_for_non_owner(
                            &mut rec.item,
                        );
                    }
                }
                if let Some(focused) = snapshot.focused.as_mut() {
                    for rec in &mut focused.items {
                        crate::utility_model::normalize_legacy_utility_followups(
                            std::slice::from_mut(&mut rec.item),
                        );
                        if !is_owner {
                            af_desk_db::context_handoff::redact_context_handoff_item_for_non_owner(
                                &mut rec.item,
                            );
                        }
                    }
                }
                let mut attached_control = false;
                if let Some(ctrl) = subagent_control.as_ref() {
                    if ctrl.coordinator.enrich_items_for_http(
                        &crate::subagent_control::HttpEnrichContext {
                            db,
                            data_dir: &data_dir,
                            session: &snapshot.session,
                            raw_project_id: raw_project_id.as_deref(),
                            aliases: &aliases,
                            threads: &snapshot.threads,
                        },
                        &mut snapshot.items,
                        ctrl,
                    ) {
                        attached_control = true;
                    }
                    if let Some(focused) = snapshot.focused.as_mut()
                        && ctrl.coordinator.enrich_items_for_http(
                            &crate::subagent_control::HttpEnrichContext {
                                db,
                                data_dir: &data_dir,
                                session: &snapshot.session,
                                raw_project_id: raw_project_id.as_deref(),
                                aliases: &aliases,
                                threads: &focused.threads,
                            },
                            &mut focused.items,
                            ctrl,
                        )
                    {
                        attached_control = true;
                    }
                }
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut snapshot.session,
                );
                aliases.session(&mut snapshot.session);
                let session = with_limit_resume(db, &data_dir, &snapshot.session, is_owner)?;
                let turn_timing = crate::turn_budget_diagnostics::compute_session_turn_timing_on_db(
                    db,
                    &snapshot.session.id,
                    &snapshot.turns,
                );
                let mut detail = serde_json::to_value(&snapshot)?;
                detail["session"] = session;
                if let Some(timing) = turn_timing {
                    detail["turnTiming"] = serde_json::to_value(timing)?;
                }
                Ok((detail, attached_control))
            })
            .await;
            Some(match res {
                Ok((snap, attached_control)) => {
                    let mut resp =
                        json_response_opts(StatusCode::OK, &snap, ctx.csp_host, ctx.skip_csp);
                    if attached_control {
                        resp.headers_mut()
                            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    }
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("queue") => {
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                db.get_session(&id)?.validate_wire_role()?;
                db.list_queued_messages(&id)
            })
            .await;
            Some(match res {
                Ok(messages) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "messages": crate::held_queue::shape_queued_messages_json(&messages, is_owner) }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("export") => {
            let data_dir = ctx.data_dir.to_path_buf();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                let mut detail = db.session_detail(&id)?;
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut detail.session,
                );
                Registry::aliases(db)?.session(&mut detail.session);
                for rec in &mut detail.items {
                    crate::utility_model::normalize_legacy_utility_followups(std::slice::from_mut(
                        &mut rec.item,
                    ));
                    if !is_owner {
                        af_desk_db::context_handoff::redact_context_handoff_item_for_non_owner(
                            &mut rec.item,
                        );
                    }
                }
                Ok(
                    crate::features::read_api::session_export::build_session_export_payload(
                        &detail.session,
                        &detail.threads,
                        &detail.turns,
                        &detail.items,
                    ),
                )
            })
            .await;
            Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("commands") => {
            let provider_override = match CommandProviderFilter::from_query_override(ctx.raw_query)
            {
                Ok(filter) => filter,
                Err(msg) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let res = run_db(ctx.db, move |db| {
                let session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Ok(session)
            })
            .await;
            let session = match res {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let is_projectless_role = session.role.trim().eq_ignore_ascii_case("orchestrator")
                || session.session_mode.is_some();
            let provider_filter = provider_override
                .unwrap_or_else(|| CommandProviderFilter::from_session_provider(&session.provider));
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let home_dir = (!scope.is_restricted()).then(|| resolve_command_home_dir(ctx));
            let data_dir = ctx.data_dir.to_path_buf();
            let cmds = if is_projectless_role {
                tokio::task::spawn_blocking(move || {
                    read_slash_commands_for_context(
                        None,
                        home_dir.as_deref(),
                        Some(&data_dir),
                        None,
                        provider_filter,
                        true,
                    )
                })
                .await
                .unwrap_or_default()
            } else {
                let folder = match crate::session_runner::resolve_session_read_workspace_dir(
                    ctx.db,
                    ctx.data_dir,
                    &session,
                )
                .await
                {
                    Ok(dir) => dir,
                    Err((code, msg)) => {
                        return Some(json_error_opts(
                            StatusCode::NOT_FOUND,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let approved_project =
                    if !crate::session_runner::is_everyday_session_record(&session)
                        && !session.is_af_bound()
                    {
                        match session
                            .project_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            Some(pid) => {
                                let pid_owned = pid.to_string();
                                run_db(ctx.db, move |db| Registry::project(db, &pid_owned))
                                    .await
                                    .ok()
                                    .filter(|project| project.archived_at.is_none())
                                    .and_then(|project| {
                                        let root = crate::session_runner::real_project_folder(
                                            &project.path,
                                        )?;
                                        let normalized_cwd =
                                            crate::session_runner::normalize_non_traversing_path(
                                                &folder,
                                            )?;
                                        let cwd_in_project =
                                            crate::session_runner::verify_dir_within_allowed_root(
                                                &normalized_cwd,
                                                &root,
                                            );
                                        let cwd_in_worktree = session
                                        .worktree_path
                                        .as_deref()
                                        .and_then(
                                            crate::session_runner::normalize_non_traversing_path,
                                        )
                                        .filter(|wt| {
                                            crate::session_runner::verify_dir_no_symlinks_from_root(
                                                wt,
                                            )
                                        })
                                        .is_some_and(|wt| {
                                            crate::session_runner::verify_dir_within_allowed_root(
                                                &normalized_cwd,
                                                &wt,
                                            )
                                        });
                                        (cwd_in_project || cwd_in_worktree)
                                            .then_some((project.id, root))
                                    })
                            }
                            None => None,
                        }
                    } else {
                        None
                    };
                let folder_path = PathBuf::from(&folder);
                tokio::task::spawn_blocking(move || {
                    let approved_ref = approved_project
                        .as_ref()
                        .map(|(pid, root)| (pid.as_str(), root.as_path()));
                    read_slash_commands_for_context(
                        Some(&folder_path),
                        home_dir.as_deref(),
                        Some(&data_dir),
                        approved_ref,
                        provider_filter,
                        false,
                    )
                })
                .await
                .unwrap_or_default()
            };
            Some(json_response_opts(
                StatusCode::OK,
                &cmds,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Some("files") => {
            let res = run_db(ctx.db, move |db| {
                let session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Ok(session)
            })
            .await;
            let session = match res {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let folder = match crate::session_runner::resolve_session_read_workspace_dir(
                ctx.db,
                ctx.data_dir,
                &session,
            )
            .await
            {
                Ok(dir) => dir,
                Err((code, msg)) => {
                    return Some(json_error_opts(
                        StatusCode::NOT_FOUND,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            Some(match list_folder_tree(Path::new(&folder)) {
                Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
                Err((code, msg)) => json_error_opts(
                    StatusCode::NOT_FOUND,
                    code,
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        Some("files/content") => {
            let q = parse_query_map(ctx.raw_query);
            let Some(req_path) = q.get("path").filter(|s| !s.is_empty()).cloned() else {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Missing path query parameter",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let res = run_db(ctx.db, move |db| {
                let session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Ok(session)
            })
            .await;
            let session = match res {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let folder = match crate::session_runner::resolve_session_read_workspace_dir(
                ctx.db,
                ctx.data_dir,
                &session,
            )
            .await
            {
                Ok(dir) => dir,
                Err((code, msg)) => {
                    return Some(json_error_opts(
                        StatusCode::NOT_FOUND,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            Some(read_session_file_content(
                Path::new(&folder),
                &req_path,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Some(tail) => handle_nested_thread_or_item(&id, tail, ctx).await,
    }
}

async fn handle_nested_thread_or_item(
    session_id: &str,
    tail: &str,
    ctx: &Batch1Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if let Some(after_threads) = tail.strip_prefix("threads/")
        && let Some((thread_id, suffix)) = after_threads.split_once('/')
        && suffix == "items"
        && !thread_id.is_empty()
    {
        let q = parse_query_map(ctx.raw_query);
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(100);
        let offset = q
            .get("offset")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let sid = session_id.to_string();
        let tid = thread_id.to_string();
        let data_dir = ctx.data_dir.to_path_buf();
        let subagent_control = ctx.subagent_control.clone();
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let res = run_db(ctx.db, move |db| {
            let session = db.get_session(&sid)?;
            session.validate_wire_role()?;
            let mut page = db.list_thread_items(&sid, &tid, limit, offset)?;
            if !is_owner {
                for rec in &mut page.items {
                    af_desk_db::context_handoff::redact_context_handoff_item_for_non_owner(
                        &mut rec.item,
                    );
                }
            }
            let attached_control = if let Some(ctrl) = subagent_control.as_ref() {
                let aliases = Registry::aliases(db)?;
                let threads = db.list_threads(&sid)?;
                ctrl.coordinator.enrich_items_for_http(
                    &crate::subagent_control::HttpEnrichContext {
                        db,
                        data_dir: &data_dir,
                        session: &session,
                        raw_project_id: session.project_id.as_deref(),
                        aliases: &aliases,
                        threads: &threads,
                    },
                    &mut page.items,
                    ctrl,
                )
            } else {
                false
            };
            Ok((page, attached_control))
        })
        .await;
        return Some(match res {
            Ok((page, attached_control)) => {
                let mut resp =
                    json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp);
                if attached_control {
                    resp.headers_mut()
                        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                }
                resp
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(after_items) = tail.strip_prefix("items/")
        && let Some((item_id, suffix)) = after_items.split_once('/')
        && suffix == "source"
        && !item_id.is_empty()
    {
        return Some(
            crate::conversation_recall::handle_get_item_source(session_id, item_id, ctx).await,
        );
    }

    if let Some(after_items) = tail.strip_prefix("items/")
        && let Some((item_id, suffix)) = after_items.split_once('/')
        && suffix == "output"
        && !item_id.is_empty()
    {
        let sid = session_id.to_string();
        let iid = item_id.to_string();
        let home = resolve_command_home_dir(ctx);
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            db.get_session(&sid)?.validate_wire_role()?;
            let record = db.get_item(&sid, &iid)?;
            let kind = record
                .item
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match kind {
                "tool_call" => Ok(ItemOutput::Stored(tool_call_output(&iid, &record.item))),
                "subagent" => {
                    let bases = RecordBases {
                        home: &home,
                        data: &data_dir,
                    };
                    teammate_record(&record.item, bases).map(ItemOutput::Recorded)
                }
                _ => Err(DbError::InvalidInput {
                    code: "no_output",
                    message: "Only tool calls and teammates have output".to_string(),
                }),
            }
        })
        .await;
        let res = match res {
            Ok(ItemOutput::Stored(payload)) => Ok(payload),
            Ok(ItemOutput::Recorded(text)) => {
                let text =
                    crate::session_runner::hide_stored_secrets(ctx.session, ctx.data_dir, &text)
                        .await;
                Ok(teammate_output(item_id, &text))
            }
            Err(err) => Err(err),
        };
        return Some(match res {
            Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    None
}

#[cfg(not(windows))]
fn resolve_session_file_contained_path(
    root: &Path,
    rel: &str,
) -> Result<PathBuf, (&'static str, String)> {
    if rel.contains('\0') {
        return Err(("invalid_path", "Path contains null byte".to_string()));
    }
    let canon_root = fs::canonicalize(root).map_err(|_| {
        (
            "folder_not_found",
            format!("Folder not found: {}", root.display()),
        )
    })?;
    let rel_path = Path::new(rel.trim_start_matches('/'));
    let mut joined = canon_root.clone();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(("invalid_path", "Path escapes root directory".to_string()));
            }
        }
    }
    if joined.exists() {
        let canon_target = fs::canonicalize(&joined)
            .map_err(|_| ("file_not_found", "No such file".to_string()))?;
        if !canon_target.starts_with(&canon_root) {
            return Err(("invalid_path", "Path escapes root directory".to_string()));
        }
        Ok(canon_target)
    } else {
        Ok(joined)
    }
}

#[cfg(windows)]
fn resolve_session_file_contained_path(
    root: &Path,
    rel: &str,
) -> Result<PathBuf, (&'static str, String)> {
    resolve_contained_path(root, rel)
}

fn read_session_file_content(
    root: &Path,
    req_path: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    if let Err((code, msg)) = resolve_session_file_contained_path(root, req_path) {
        let status = if code == "invalid_path" {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::NOT_FOUND
        };
        return json_error_opts(status, code, &msg, csp_host, skip_csp);
    }
    let clean_rel = req_path
        .trim_start_matches('/')
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/");
    let (mut file, snap) =
        match crate::file_viewer::open_regular_file_for_session_read(root, &clean_rel) {
            Ok(opened) => opened,
            Err(err) => {
                return json_error_opts(err.status, err.code, &err.message, csp_host, skip_csp);
            }
        };
    let size_bytes = snap.size_bytes;
    let buf =
        match crate::file_viewer::read_pinned_file_prefix(&mut file, &snap, MAX_READ_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(err) => {
                return json_error_opts(err.status, err.code, &err.message, csp_host, skip_csp);
            }
        };
    let binary = buf.iter().take(8_000).any(|&b| b == 0);
    let content = if binary {
        String::new()
    } else {
        String::from_utf8_lossy(&buf).into_owned()
    };
    #[cfg(windows)]
    let response_path = req_path.replace('\\', "/");
    #[cfg(not(windows))]
    let response_path = req_path.to_string();
    let payload = json!({
        "path": response_path,
        "content": content,
        "sizeBytes": size_bytes,
        "binary": binary,
        "truncated": size_bytes > MAX_READ_FILE_BYTES as u64,
        "isExecutable": af_protocol::is_executable_name_and_mode(&response_path, snap.unix_mode, true),
    });
    json_response_opts(StatusCode::OK, &payload, csp_host, skip_csp)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use af_desk_db::DeskDb;
    use af_desk_db::rusqlite;
    use af_desk_db::rusqlite::functions::FunctionFlags;
    use af_desk_db::write_sessions::TurnOrigin;
    use http_body_util::BodyExt;

    use super::*;
    use crate::providers::SupportedProvider;

    type FinishTurn = Box<dyn FnOnce() -> Result<(), DbError> + Send>;

    async fn get(db: &Arc<DeskDb>, data_dir: &Path, path: &str) -> Value {
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ctx = Batch1Context {
            grant: af_policy::ElevationGrant::Absent,
            actor: "desktop_owner:local-human",
            db,
            af_attach: None,
            data_dir,
            version: "test",
            started_at: std::time::Instant::now(),
            host_state: &host_state,
            model_discovery: None,
            usage_cache: None,
            csp_host: None,
            skip_csp: true,
            host_mode: crate::config::HostMode::Normal,
            raw_query: None,
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: Ok(crate::approved_recall::RecallProjectScope::Unrestricted),
            subagent_control: None,
            work_tasks: None,
            session: None,
        };
        let resp = handle(path, &ctx).await.expect("session route");
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        serde_json::from_slice(&bytes).expect("json")
    }

    fn finish_turn_while_threads_are_read(
        db: &DeskDb,
        finish: FinishTurn,
    ) -> Arc<Mutex<Option<FinishTurn>>> {
        let pending = Arc::new(Mutex::new(Some(finish)));
        let hook = Arc::clone(&pending);
        db.with_conn(|conn| {
            conn.create_scalar_function(
                "finish_turn_once",
                0,
                FunctionFlags::SQLITE_UTF8,
                move |_| -> rusqlite::Result<i64> {
                    if let Some(finish) = hook.lock().expect("hook").take() {
                        finish().map_err(|err| {
                            rusqlite::Error::UserFunctionError(err.to_string().into())
                        })?;
                    }
                    Ok(1)
                },
            )?;
            conn.execute_batch(
                "CREATE TEMP VIEW threads AS SELECT * FROM main.threads WHERE finish_turn_once() = 1;",
            )?;
            Ok(())
        })
        .expect("install hook");
        pending
    }

    #[tokio::test]
    async fn session_reads_never_mix_a_finished_turn_with_an_unfinished_session() {
        let cases = SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
            .chain(["local-llm"])
            .flat_map(|provider| [(provider, "", ""), (provider, "/export", "/json")]);
        for (provider, suffix, root) in cases {
            let dir = std::env::temp_dir().join(format!("af-torn-read-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).expect("temp dir");
            let db_path = dir.join("agentflow.db");
            let migrations = af_desk_db::test_support::migrations_dir();
            let db = Arc::new(DeskDb::open(&db_path, Some(&migrations)).expect("db"));
            let writer = DeskDb::open(&db_path, Some(&migrations)).expect("writer");
            let (session, _) = db
                .create_session(
                    &json!({ "cwd": dir.display().to_string() }),
                    af_desk_db::UsageInitiatorKind::Unknown,
                )
                .expect("session");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                    [session.id.as_str(), provider],
                )?;
                Ok(())
            })
            .expect("store provider");
            let stored = db.get_session(&session.id).expect("stored session");
            assert_eq!(stored.provider, provider);
            let turn = db
                .append_session_turn_message(
                    &session.id,
                    "messages",
                    &json!({ "input": { "text": "hi" }, "whenBusy": "queue" }),
                    TurnOrigin::Host,
                )
                .expect("turn");
            let sid = session.id.clone();
            let pending = finish_turn_while_threads_are_read(
                &db,
                Box::new(move || {
                    let id = |key: &str| turn[key].as_str().unwrap_or_default().to_string();
                    writer
                        .complete_session_turn(
                            &sid,
                            &id("threadId"),
                            &id("turnId"),
                            "done",
                            Some("resume-1"),
                            None,
                        )
                        .map(|_| ())
                }),
            );
            let path = format!("/sessions/{}{suffix}", session.id);
            let seen = |body: &Value| {
                let at = |key: &str| {
                    body.pointer(&format!("{root}{key}"))
                        .cloned()
                        .unwrap_or_default()
                };
                (at("/session/status"), at("/turns/0/status"))
            };

            let during = get(&db, &dir, &path).await;
            assert!(pending.lock().expect("hook").is_none(), "{provider} {path}");
            assert_eq!(
                seen(&during),
                (json!("running"), json!("running")),
                "{provider} {path}: {during}"
            );

            let after = get(&db, &dir, &path).await;
            assert_eq!(
                seen(&after),
                (json!("idle"), json!("completed")),
                "{provider} {path}: {after}"
            );
            if suffix.is_empty() {
                assert_eq!(
                    during["session"]["resumeToken"],
                    Value::Null,
                    "{provider}: {during}"
                );
                assert_eq!(
                    after["session"]["resumeToken"], "resume-1",
                    "{provider}: {after}"
                );
            }
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[tokio::test]
    async fn read_session_file_content_includes_is_executable_metadata() {
        let root = std::env::temp_dir().join(format!(
            "af-session-exec-meta-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        fs::create_dir_all(&root).expect("mkdir");
        let sh = root.join("deploy.sh");
        let txt = root.join("notes.txt");
        fs::write(&sh, b"echo deploy\n").expect("write sh");
        fs::write(&txt, b"notes\n").expect("write txt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&sh, fs::Permissions::from_mode(0o644)).expect("chmod sh");
            fs::set_permissions(&txt, fs::Permissions::from_mode(0o644)).expect("chmod txt");
            let bin = root.join("tool");
            fs::write(&bin, b"#!/bin/sh\n").expect("write tool");
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod tool");
            let resp = read_session_file_content(&root, "tool", None, true);
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let json: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(json["isExecutable"].as_bool(), Some(true));
        }
        for (rel, want) in [("deploy.sh", true), ("notes.txt", false)] {
            let resp = read_session_file_content(&root, rel, None, true);
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let json: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(json["isExecutable"].as_bool(), Some(want), "{rel}: {json}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn restricted_mobile_scope_hides_user_home_commands_with_provider_override() {
        let root = std::env::temp_dir().join(format!(
            "af-session-cmds-mobile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let proj_dir = root.join("proj");
        let sub_dir = proj_dir.join("sub");
        let target_provider = SupportedProvider::ALL[0];
        let other_provider = SupportedProvider::ALL
            .into_iter()
            .find(|p| *p != target_provider && p.descriptor().skills.user_dir.is_some())
            .expect("alternate provider with user skill dir");
        let user_skill_dir = other_provider
            .descriptor()
            .skills
            .user_dir
            .expect("user skill dir");
        fs::create_dir_all(home_dir.join(user_skill_dir).join("private-home-skill")).unwrap();
        fs::write(
            home_dir
                .join(user_skill_dir)
                .join("private-home-skill/SKILL.md"),
            "---\nname: private-home-skill\ndescription: secret\n---\nbody\n",
        )
        .unwrap();
        fs::create_dir_all(sub_dir.join(".agent-flow/skills/sub-shared-skill")).unwrap();
        fs::write(
            sub_dir.join(".agent-flow/skills/sub-shared-skill/SKILL.md"),
            "---\nname: sub-shared-skill\ndescription: allowed\n---\nbody\n",
        )
        .unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("desk.db"),
                Some(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../migrations")
                        .as_path(),
                ),
            )
            .unwrap(),
        );
        let proj_str = proj_dir.display().to_string();
        let sub_str = sub_dir.display().to_string();
        let target_id = target_provider.id();
        let query = format!("provider={}", other_provider.id());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-mob', 'local', 'Allowed', 'allowed', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-mob', 'p-mob', 'agent', '{\"kind\":\"human\"}', 'Mobile', 'wk-mob', '{\"kind\":\"repo\"}', ?1, 'assisted', 'idle', ?2, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [target_id, &sub_str],
            )?;
            Ok(())
        })
        .unwrap();
        let discovery = Arc::new(
            crate::model_discovery::ModelDiscoveryCache::new_with_isolation(
                Some(&data_dir),
                Some(home_dir),
                None,
                true,
            ),
        );
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let unrestricted_ctx = Batch1Context {
            grant: af_policy::ElevationGrant::Absent,
            actor: "desktop_owner:local-human",
            db: &db,
            af_attach: None,
            data_dir: &data_dir,
            version: "test",
            started_at: std::time::Instant::now(),
            host_state: &host_state,
            model_discovery: Some(&discovery),
            usage_cache: None,
            csp_host: None,
            skip_csp: true,
            host_mode: crate::config::HostMode::Normal,
            raw_query: Some(&query),
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: Ok(crate::approved_recall::RecallProjectScope::Unrestricted),
            subagent_control: None,
            work_tasks: None,
            session: None,
        };
        let resp = handle("/sessions/s-mob/commands", &unrestricted_ctx)
            .await
            .expect("route");
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let owner_arr: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
        assert!(!owner_arr.iter().any(|v| v["name"] == "sub-shared-skill"));
        assert!(owner_arr.iter().any(|v| v["name"] == "private-home-skill"));

        let restricted_ctx = Batch1Context {
            grant: af_policy::ElevationGrant::Absent,
            actor: "mobile:dev-1",
            db: &db,
            af_attach: None,
            data_dir: &data_dir,
            version: "test",
            started_at: std::time::Instant::now(),
            host_state: &host_state,
            model_discovery: Some(&discovery),
            usage_cache: None,
            csp_host: None,
            skip_csp: true,
            host_mode: crate::config::HostMode::Normal,
            raw_query: Some(&query),
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: Ok(crate::approved_recall::RecallProjectScope::Projects(vec![
                "p-mob".to_string(),
            ])),
            subagent_control: None,
            work_tasks: None,
            session: None,
        };
        let resp = handle("/sessions/s-mob/commands", &restricted_ctx)
            .await
            .expect("route");
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let arr: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
        assert!(!arr.iter().any(|v| v["name"] == "sub-shared-skill"));
        assert!(!arr.iter().any(|v| v["name"] == "private-home-skill"));
        let _ = fs::remove_dir_all(&root);
    }
}
