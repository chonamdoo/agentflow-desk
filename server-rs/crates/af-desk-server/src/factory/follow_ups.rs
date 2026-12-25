use af_desk_db::DbError;
use af_desk_db::factory::SpotCheckFilingReservation;
use af_desk_db::write::now_iso;
use af_factory_core::WorkType;
use af_protocol::factory::is_spot_check_blank_char;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Registry, project_response};
use crate::factory::github_gh::GhCli;
use crate::factory::ports::{PortError, RepoRef};
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;

const FOLLOW_UP_LABEL: &str = "codeden-follow-up";
const MAX_SET_TYPE_REASON_CHARS: usize = 500;
const MAX_SPOT_CHECK_ISSUE_TITLE_CHARS: usize = 120;

fn work_type_wire_str(wt: WorkType) -> &'static str {
    match wt {
        WorkType::Bug => "bug",
        WorkType::Feature => "feature",
        WorkType::Chore => "chore",
        WorkType::Docs => "docs",
        WorkType::Refactor => "refactor",
        WorkType::Security => "security",
    }
}

fn parse_required_json_object(
    ctx: &Batch3Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let body = ctx.parse_json()?;
    if !body.is_object() {
        return Err(Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object body",
        )));
    }
    Ok(body)
}

fn parse_follow_up_index(
    body: &Value,
    ctx: &Batch3Context<'_>,
) -> Result<usize, Box<Response<Full<Bytes>>>> {
    let Some(idx_u64) = body.get("index").and_then(Value::as_u64) else {
        return Err(Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'index' must be a non-negative integer",
        )));
    };
    usize::try_from(idx_u64).map_err(|_| {
        Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'index' is out of range",
        ))
    })
}

fn map_port_error_status_and_code(err: PortError) -> (StatusCode, &'static str, String) {
    match err {
        PortError::GhNotFound => (
            StatusCode::SERVICE_UNAVAILABLE,
            "gh_not_found",
            "GitHub CLI (gh) is not installed".to_string(),
        ),
        PortError::GhUnauthenticated(_, m) => (StatusCode::UNAUTHORIZED, "gh_unauthenticated", m),
        PortError::NotFound(m) => (StatusCode::NOT_FOUND, "github_not_found", m),
        PortError::Conflict(m) => (StatusCode::CONFLICT, "github_conflict", m),
        PortError::InvalidInput(m) => (StatusCode::BAD_REQUEST, "invalid_request", m),
        other => (
            StatusCode::BAD_GATEWAY,
            "github_cli_failed",
            other.to_string(),
        ),
    }
}

fn map_port_error_response(err: PortError, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let (status, code, msg) = map_port_error_status_and_code(err);
    ctx.err(status, code, &msg)
}

fn compact_title(raw: &str, max_chars: usize) -> String {
    let first_line = raw
        .lines()
        .next()
        .unwrap_or("")
        .trim_matches(is_spot_check_blank_char);
    let mut out = String::new();
    for ch in first_line.chars().take(max_chars) {
        out.push(ch);
    }
    if first_line.chars().count() > max_chars {
        out.push_str("...");
    }
    if out.is_empty() {
        "Factory follow-up".to_string()
    } else {
        out
    }
}

fn extract_pr_number(pr_value: Option<&Value>) -> Option<u64> {
    pr_value
        .and_then(|pr| pr.get("number"))
        .and_then(Value::as_u64)
}

fn spot_check_pr_number(item_obj: &Value) -> Option<u64> {
    extract_pr_number(item_obj.get("pr"))
        .or_else(|| extract_pr_number(item_obj.get("spotCheck").and_then(|spot| spot.get("pr"))))
}

fn build_follow_up_issue_body(item_id: &str, item_obj: &Value, entry: &Value) -> String {
    let item_title = item_obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(item_id);
    let mut lines = vec![format!(
        "Review follow-up from factory item `{item_id}` ({item_title})."
    )];
    if let Some(pr_num) = extract_pr_number(item_obj.get("pr")) {
        lines.push(format!("Source PR: #{pr_num}"));
    }
    if let Some(area) = entry
        .get("area")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("Area: `{area}`"));
    }
    if let Some(sev) = entry
        .get("severity")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("Severity: `{sev}`"));
    }
    lines.join("\n")
}

fn build_spot_check_issue_title(item_obj: &Value, note: &str) -> String {
    let note_head = compact_title(note, 72);
    if let Some(pr_num) = spot_check_pr_number(item_obj) {
        compact_title(
            &format!("Spot-check follow-up (PR #{pr_num}): {note_head}"),
            MAX_SPOT_CHECK_ISSUE_TITLE_CHARS,
        )
    } else {
        compact_title(
            &format!("Spot-check follow-up: {note_head}"),
            MAX_SPOT_CHECK_ISSUE_TITLE_CHARS,
        )
    }
}

fn build_spot_check_issue_body(item_id: &str, item_obj: &Value, note: &str) -> String {
    let mut lines = vec![format!(
        "Problem found during human spot-check of factory item `{item_id}`."
    )];
    if let Some(pr_num) = spot_check_pr_number(item_obj) {
        lines.push(format!("Source PR: #{pr_num}"));
    }
    lines.push(String::new());
    lines.push(note.to_string());
    lines.join("\n")
}

fn extract_follow_ups_vec(
    item_obj: &Value,
    item_id: &str,
    index: usize,
) -> Result<Vec<Value>, DbError> {
    let list = item_obj
        .get("followUps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if index >= list.len() {
        return Err(DbError::NotFound {
            code: "follow_up_not_found",
            message: format!("Follow-up {index} on factory item {item_id} not found"),
        });
    }
    Ok(list)
}

pub(super) async fn handle_set_type(
    project_id: String,
    aliases: &Registry,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_required_json_object(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let item_id = match super::parse_optional_non_empty_str_field(
        &body,
        &["itemId"],
        "invalid_request",
        "Field 'itemId' must be a non-empty string",
    ) {
        Ok(Some(id)) => id,
        Ok(None) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Field 'itemId' must be a non-empty string",
            );
        }
        Err((code, msg)) => return ctx.err(StatusCode::BAD_REQUEST, code, msg),
    };
    let Some(raw_type) = body.get("type").and_then(Value::as_str) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_work_type",
            "Field 'type' must be one of bug, feature, chore, docs, refactor, or security",
        );
    };
    let Some(work_type) = super::parse_work_type_wire(raw_type) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_work_type",
            "Field 'type' must be one of bug, feature, chore, docs, refactor, or security",
        );
    };
    let reason = match body.get("reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.chars().count() > MAX_SET_TYPE_REASON_CHARS {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Field 'reason' must be at most 500 characters",
                );
            }
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Field 'reason' must be a string",
            );
        }
    };

    let wt_str = work_type_wire_str(work_type);
    let pid_notify = project_id.clone();
    let res = run_db(ctx.db, move |db| {
        let project = db.get_project(&project_id)?;
        if project.archived_at.is_some() {
            return Err(DbError::Conflict {
                code: "project_archived",
                message: "The project is archived".to_string(),
            });
        }
        let existing = db.get_factory_item(&project_id, &item_id)?;
        let stage = existing.get("stage").and_then(Value::as_str).unwrap_or("");
        if !matches!(stage, "candidate" | "backlog" | "queued") {
            return Err(DbError::Conflict {
                code: "item_already_started",
                message: format!(
                    "Cannot change pipeline type for factory item {item_id} in stage '{stage}'"
                ),
            });
        }
        let rationale = reason.unwrap_or_else(|| "Pipeline type corrected by user".to_string());
        let patch = json!({
            "type": wt_str,
            "work_type": wt_str,
            "classification": {
                "type": wt_str,
                "confidence": "high",
                "rationale": rationale,
                "by": "user",
                "at": now_iso(),
            }
        });
        db.update_factory_item_stage(&project_id, &item_id, stage, &patch)
    })
    .await;

    match res {
        Ok(updated) => {
            if let Some(sup) = ctx.state.factory_supervisor() {
                sup.notify_project_if_tracked(&pid_notify);
            }
            project_response(aliases, ctx, StatusCode::OK, updated)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

pub(super) async fn handle_follow_up_file(
    project_id: String,
    item_id: String,
    aliases: &Registry,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_required_json_object(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let index = match parse_follow_up_index(&body, ctx) {
        Ok(i) => i,
        Err(r) => return *r,
    };

    let pid_load = project_id.clone();
    let iid_load = item_id.clone();
    let loaded = run_db(ctx.db, move |db| {
        let proj = db.get_project(&pid_load)?;
        let item = db.get_factory_item(&pid_load, &iid_load)?;
        Ok((proj, item))
    })
    .await;
    let (project, item_row) = match loaded {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };
    if let Some(resp) = super::ensure_project_not_archived(&project, ctx) {
        return resp;
    }

    let item_obj = item_row.get("item").cloned().unwrap_or_else(|| json!({}));
    let list = match extract_follow_ups_vec(&item_obj, &item_id, index) {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };
    let entry = &list[index];
    if entry.get("issue").is_some_and(|v| !v.is_null()) {
        return project_response(aliases, ctx, StatusCode::OK, item_row);
    }

    let Some(title) = entry
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Follow-up title is empty",
        );
    };

    let Some(repo) = crate::factory::loop_task::resolve_project_repo(&project) else {
        return ctx.err(
            StatusCode::CONFLICT,
            "github_repo_not_configured",
            "Project has no GitHub repository configured",
        );
    };

    let issue_body = build_follow_up_issue_body(&item_id, &item_obj, entry);
    let labels = vec![FOLLOW_UP_LABEL.to_string()];
    let created = match GhCli::new()
        .create_issue(&repo, &title, Some(&issue_body), &labels)
        .await
    {
        Ok(v) => v,
        Err(err) => return map_port_error_response(err, ctx),
    };
    let issue_ref = json!({
        "number": created["number"],
        "url": created["url"],
    });

    let res = run_db(ctx.db, move |db| {
        let current = db.get_factory_item(&project_id, &item_id)?;
        let stage = current
            .get("stage")
            .and_then(Value::as_str)
            .unwrap_or("merged");
        let cur_item = current.get("item").cloned().unwrap_or_else(|| json!({}));
        let mut cur_list = extract_follow_ups_vec(&cur_item, &item_id, index)?;
        if cur_list[index].get("issue").is_some_and(|v| !v.is_null()) {
            return Ok(current);
        }
        if let Some(obj) = cur_list[index].as_object_mut() {
            obj.insert("issue".to_string(), issue_ref);
            obj.insert("filedAt".to_string(), Value::String(now_iso()));
            obj.remove("dropped");
        }
        db.update_factory_item_stage(
            &project_id,
            &item_id,
            stage,
            &json!({ "followUps": cur_list }),
        )
    })
    .await;

    match res {
        Ok(updated) => project_response(aliases, ctx, StatusCode::OK, updated),
        Err(err) => db_error_response(err, &b1),
    }
}

pub(super) async fn handle_follow_up_dismiss(
    project_id: String,
    item_id: String,
    aliases: &Registry,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_required_json_object(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let index = match parse_follow_up_index(&body, ctx) {
        Ok(i) => i,
        Err(r) => return *r,
    };

    let res = run_db(ctx.db, move |db| {
        let project = db.get_project(&project_id)?;
        if project.archived_at.is_some() {
            return Err(DbError::Conflict {
                code: "project_archived",
                message: "The project is archived".to_string(),
            });
        }
        let current = db.get_factory_item(&project_id, &item_id)?;
        let stage = current
            .get("stage")
            .and_then(Value::as_str)
            .unwrap_or("merged");
        let cur_item = current.get("item").cloned().unwrap_or_else(|| json!({}));
        let mut cur_list = extract_follow_ups_vec(&cur_item, &item_id, index)?;
        if cur_list[index].get("issue").is_some_and(|v| !v.is_null()) {
            return Err(DbError::Conflict {
                code: "follow_up_filed",
                message: format!(
                    "Follow-up {index} on factory item {item_id} already has an issue"
                ),
            });
        }
        if let Some(obj) = cur_list[index].as_object_mut() {
            obj.insert(
                "dropped".to_string(),
                json!({ "reason": "dismissed", "at": now_iso() }),
            );
        }
        db.update_factory_item_stage(
            &project_id,
            &item_id,
            stage,
            &json!({ "followUps": cur_list }),
        )
    })
    .await;

    match res {
        Ok(updated) => project_response(aliases, ctx, StatusCode::OK, updated),
        Err(err) => db_error_response(err, &b1),
    }
}

pub(super) async fn handle_spot_check_file_issue(
    project_id: String,
    item_id: String,
    aliases: &Registry,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if !body.is_object() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object body",
        );
    }

    let lock = super::spot_check_issue_lock(ctx, &project_id, &item_id);
    let Ok(_filing) = lock.try_lock_owned() else {
        return ctx.err(
            StatusCode::CONFLICT,
            "spot_check_issue_filed",
            "A follow-up issue is already being filed for this spot-check",
        );
    };

    let pid_repo = project_id.clone();
    let repo = match run_db(ctx.db, move |db| {
        let project = db.get_project(&pid_repo)?;
        if project.archived_at.is_some() {
            return Err(DbError::Conflict {
                code: "project_archived",
                message: "The project is archived".to_string(),
            });
        }
        Ok(crate::factory::loop_task::resolve_project_repo(&project))
    })
    .await
    {
        Ok(repo) => repo,
        Err(err) => return db_error_response(err, &b1),
    };
    let pid_check = project_id.clone();
    let iid_check = item_id.clone();
    let has_repo = repo.is_some();
    let fresh = match run_db(ctx.db, move |db| {
        db.factory_spot_check_issue_filing_is_fresh(&pid_check, &iid_check, has_repo)
    })
    .await
    {
        Ok(fresh) => fresh,
        Err(err) => return db_error_response(err, &b1),
    };
    let mut label_checked = false;
    if let (Some(repo), true) = (repo.as_ref(), fresh) {
        if let Err(issue_error) = preflight_spot_check_label(repo).await {
            let pid_item = project_id.clone();
            let iid_item = item_id.clone();
            return match run_db(ctx.db, move |db| db.get_factory_item(&pid_item, &iid_item)).await {
                Ok(current) => {
                    spot_check_response(&current["item"], Some(&issue_error), aliases, ctx)
                }
                Err(err) => db_error_response(err, &b1),
            };
        }
        label_checked = true;
    }
    let pid_load = project_id.clone();
    let iid_load = item_id.clone();
    let reservation = match run_db(ctx.db, move |db| {
        db.reserve_factory_spot_check_issue_filing(&pid_load, &iid_load, has_repo)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };
    let Some(repo) = repo else {
        return ctx.err(
            StatusCode::CONFLICT,
            "github_repo_not_configured",
            "Project has no GitHub repository configured",
        );
    };

    publish_reserved_spot_check_issue(
        project_id,
        item_id,
        repo,
        reservation,
        label_checked,
        aliases,
        ctx,
    )
    .await
}

pub(super) const SPOT_CHECK_PREFLIGHT_SKIPPED: &str =
    "The spot-check changed while the label was being checked. Use File issue to try again.";

pub(super) async fn preflight_spot_check_label(repo: &RepoRef) -> Result<(), String> {
    GhCli::new()
        .check_spot_check_label(repo, FOLLOW_UP_LABEL)
        .await
        .map_err(|err| {
            format!("Check the {FOLLOW_UP_LABEL} label and repository access before filing: {err}")
        })
}

fn is_definite_non_creation_error(err: &PortError) -> bool {
    match err {
        PortError::GhNotFound
        | PortError::SpawnFailed(_)
        | PortError::InvalidInput(_)
        | PortError::GhUnauthenticated(Some(4), _) => true,
        PortError::GhUnauthenticated(_, message)
        | PortError::NotFound(message)
        | PortError::CommandFailed {
            code: Some(_),
            message,
        } => message
            .trim_start()
            .trim_start_matches("gh: ")
            .strip_prefix("HTTP ")
            .and_then(|s| s.split([':', ' ']).next())
            .is_some_and(|status| matches!(status, "401" | "403" | "404" | "422" | "429")),
        _ => false,
    }
}

pub(super) fn spot_check_response(
    item: &Value,
    issue_error: Option<&str>,
    aliases: &Registry,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    project_response(
        aliases,
        ctx,
        StatusCode::OK,
        json!({ "item": item, "spotCheck": item["spotCheck"], "issueError": issue_error }),
    )
}

pub(super) async fn publish_reserved_spot_check_issue(
    project_id: String,
    item_id: String,
    repo: RepoRef,
    reservation: SpotCheckFilingReservation,
    label_checked: bool,
    aliases: &Registry,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let marker_id = format!(
        "{:x}",
        Sha256::digest(
            format!(
                "afdesk:spot-check:v1:{}:{}",
                repo.slug().to_ascii_lowercase(),
                reservation.attempt_token
            )
            .as_bytes()
        )
    );
    let gh = GhCli::new();
    let issue_ref = if let Some(since) = reservation.reconcile_since.as_deref() {
        match gh
            .spot_check_issue_by_marker(&repo, &marker_id, since)
            .await
        {
            Ok(Some(issue)) => issue,
            other => {
                let (code, reason) = match other {
                    Ok(None) => (
                        "spot_check_publication_missing",
                        "No issue with the exact filing marker was found.",
                    ),
                    Err(PortError::Conflict(_)) => (
                        "spot_check_publication_ambiguous",
                        "Multiple candidates matched or the search was incomplete.",
                    ),
                    _ => (
                        "spot_check_publication_unavailable",
                        "GitHub could not confirm the filing.",
                    ),
                };
                return ctx.err(StatusCode::CONFLICT, code, &format!("{reason} This check did not create a new issue. Check open and closed issues for the exact marker <!-- afdesk-spot-check:{marker_id} -->, then use File issue to check again. If it remains unresolved, contact the repository maintainer."));
            }
        }
    } else {
        let title = build_spot_check_issue_title(&reservation.item, &reservation.note);
        let issue_body = format!(
            "{}\n\n<!-- afdesk-spot-check:{marker_id} -->",
            build_spot_check_issue_body(&item_id, &reservation.item, &reservation.note)
        );
        let publication = match label_checked {
            false => Err((SPOT_CHECK_PREFLIGHT_SKIPPED.to_string(), true)),
            true => gh
                .create_issue(
                    &repo,
                    &title,
                    Some(&issue_body),
                    &[FOLLOW_UP_LABEL.to_owned()],
                )
                .await
                .map_err(|err| (err.to_string(), is_definite_non_creation_error(&err))),
        };
        let created = match publication {
            Ok(v) => v,
            Err((err_text, definite_failure)) => {
                let pid = project_id.clone();
                let iid = item_id.clone();
                let sample_key = reservation.sample_key.clone();
                let attempt_token = reservation.attempt_token.clone();
                let err_for_db = err_text.clone();
                let released = run_db(ctx.db, move |db| {
                    db.release_factory_spot_check_issue_filing(
                        &pid,
                        &iid,
                        &sample_key,
                        &attempt_token,
                        definite_failure,
                        &err_for_db,
                    )
                })
                .await;
                if let Err(err) = released {
                    return db_error_response(err, &ctx.as_batch1());
                }
                let user_error = if definite_failure {
                    err_text
                } else {
                    format!(
                        "Issue creation was not confirmed. File issue checks the existing filing without creating another. {err_text}"
                    )
                };
                return spot_check_response(&reservation.item, Some(&user_error), aliases, ctx);
            }
        };
        json!({ "number": created["number"], "url": created["url"] })
    };
    let sample_key = reservation.sample_key;
    let attempt_token = reservation.attempt_token;
    let res = run_db(ctx.db, move |db| {
        db.complete_factory_spot_check_issue_filing(
            &project_id,
            &item_id,
            &sample_key,
            &attempt_token,
            &issue_ref,
        )
    })
    .await;

    match res {
        Ok(updated_item) => spot_check_response(&updated_item, None, aliases, ctx),
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_error_mapping_covers_all_rejection_codes() {
        assert_eq!(
            map_port_error_status_and_code(PortError::GhNotFound).1,
            "gh_not_found"
        );
        assert_eq!(
            map_port_error_status_and_code(PortError::GhUnauthenticated(None, "auth".into())).1,
            "gh_unauthenticated"
        );
        assert_eq!(
            map_port_error_status_and_code(PortError::NotFound("missing".into())).1,
            "github_not_found"
        );
        assert_eq!(
            map_port_error_status_and_code(PortError::Conflict("conflict".into())).1,
            "github_conflict"
        );
        assert_eq!(
            map_port_error_status_and_code(PortError::InvalidInput("bad".into())).1,
            "invalid_request"
        );
        assert_eq!(
            map_port_error_status_and_code(PortError::ParseError("oops".into())).1,
            "github_cli_failed"
        );
    }

    #[test]
    fn spot_check_issue_body_links_the_sampled_merge_pr() {
        let body = build_spot_check_issue_body(
            "item-1",
            &json!({ "spotCheck": { "pr": { "number": 101, "url": "https://github.com/acme/demo/pull/101" } } }),
            "retry fails",
        );
        assert!(body.contains("Source PR: #101"), "{body}");
    }

    #[test]
    fn spot_check_pr_number_extracts_top_level_and_falls_back_to_spot_check_pr() {
        assert_eq!(
            spot_check_pr_number(&json!({ "pr": { "number": 42 } })),
            Some(42)
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "pr": { "number": 42 },
                "spotCheck": { "pr": { "number": 101 } }
            })),
            Some(42)
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "spotCheck": { "pr": { "number": 101 } }
            })),
            Some(101)
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "pr": null,
                "spotCheck": { "pr": { "number": 101 } }
            })),
            Some(101)
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "pr": { "number": "42" },
                "spotCheck": { "pr": { "number": 101 } }
            })),
            Some(101)
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "pr": { "number": -1 },
                "spotCheck": { "pr": { "number": 101 } }
            })),
            Some(101)
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "pr": {},
                "spotCheck": { "pr": { "number": 101 } }
            })),
            Some(101)
        );
        assert_eq!(spot_check_pr_number(&json!({})), None);
        assert_eq!(
            spot_check_pr_number(&json!({ "pr": null, "spotCheck": null })),
            None
        );
        assert_eq!(
            spot_check_pr_number(&json!({ "pr": null, "spotCheck": { "pr": null } })),
            None
        );
        assert_eq!(
            spot_check_pr_number(&json!({
                "pr": { "number": "bad" },
                "spotCheck": { "pr": { "number": -5 } }
            })),
            None
        );
    }

    #[test]
    fn spot_check_issue_title_and_body_include_pr_when_top_level_pr_present() {
        let item = json!({ "pr": { "number": 42 } });
        let title = build_spot_check_issue_title(&item, "retry fails");
        let body = build_spot_check_issue_body("item-1", &item, "retry fails");
        assert_eq!(title, "Spot-check follow-up (PR #42): retry fails");
        assert!(body.contains("Source PR: #42"), "{body}");
        assert!(body.contains("retry fails"), "{body}");
    }

    #[test]
    fn spot_check_issue_title_and_body_fall_back_to_spot_check_pr_when_item_pr_is_null_or_absent() {
        for item in [
            json!({ "spotCheck": { "pr": { "number": 101, "url": "https://github.com/acme/demo/pull/101" } } }),
            json!({ "pr": null, "spotCheck": { "pr": { "number": 101 } } }),
            json!({ "pr": { "number": "invalid" }, "spotCheck": { "pr": { "number": 101 } } }),
        ] {
            let title = build_spot_check_issue_title(&item, "retry fails");
            let body = build_spot_check_issue_body("item-1", &item, "retry fails");
            assert_eq!(
                title, "Spot-check follow-up (PR #101): retry fails",
                "unexpected title for {item}"
            );
            assert!(
                body.contains("Source PR: #101"),
                "missing Source PR in body for {item}: {body}"
            );
        }
    }

    #[test]
    fn spot_check_issue_title_and_body_omit_pr_when_both_sources_absent() {
        for item in [
            json!({}),
            json!({ "pr": null, "spotCheck": { "pr": null } }),
        ] {
            let title = build_spot_check_issue_title(&item, "retry fails");
            let body = build_spot_check_issue_body("item-1", &item, "retry fails");
            assert_eq!(title, "Spot-check follow-up: retry fails");
            assert!(!title.contains("PR #"), "{title}");
            assert!(!body.contains("Source PR:"), "{body}");
            assert!(body.contains("retry fails"), "{body}");
        }
    }

    #[test]
    fn compact_title_trims_multiline_and_caps_length() {
        assert_eq!(compact_title("", 10), "Factory follow-up");
        assert_eq!(compact_title("first line\nsecond", 10), "first line");
        assert_eq!(compact_title("abcdefghijkl", 5), "abcde...");
    }

    #[test]
    fn definite_non_creation_error_classifies_ambiguous_and_client_failures() {
        assert!(!is_definite_non_creation_error(&PortError::CommandFailed {
            code: None,
            message: "terminated by signal".to_string(),
        }));
        for ambiguous in [
            "HTTP 500: Internal Server Error",
            "HTTP 502: Bad Gateway",
            "HTTP 503 Service Unavailable",
            "HTTP 504 Gateway Timeout",
            "HTTP 520 Web Server Returned an Unknown Error",
            "HTTP 522 Connection Timed Out",
            "HTTP 524 A Timeout Occurred",
            "gh command failed",
            "context canceled",
            "net/http: request canceled",
            "stream error: stream ID 1; INTERNAL_ERROR; received from peer",
            "http2: server sent GOAWAY and closed the connection",
            "stream error: connection lost",
            "Post https://api.github.com/repos/a/b/issues: unexpected EOF",
            "read tcp: connection reset by peer",
            "write tcp: broken pipe",
            "context deadline exceeded",
            "request timed out",
            "dial tcp: i/o timeout",
            "net/http: TLS handshake timeout",
        ] {
            assert!(
                !is_definite_non_creation_error(&PortError::CommandFailed {
                    code: Some(1),
                    message: ambiguous.to_string(),
                }),
                "expected fail-closed ambiguous classification for: {ambiguous}"
            );
        }
        assert!(!is_definite_non_creation_error(&PortError::TimedOut(
            "gh timed out".to_string()
        )));
        assert!(!is_definite_non_creation_error(&PortError::ParseError(
            "missing url".to_string()
        )));
        assert!(is_definite_non_creation_error(&PortError::SpawnFailed(
            "gh: permission denied".to_string()
        )));
        assert!(!is_definite_non_creation_error(&PortError::Io(
            "broken pipe".to_string()
        )));

        for definite in [
            "HTTP 422: Validation Failed",
            "HTTP 403: Resource not accessible by integration",
            "HTTP 404: Not Found",
            "HTTP 429: API rate limit exceeded",
        ] {
            assert!(
                is_definite_non_creation_error(&PortError::CommandFailed {
                    code: Some(1),
                    message: definite.to_string(),
                }),
                "expected definite client rejection for: {definite}"
            );
        }
        assert!(is_definite_non_creation_error(&PortError::GhNotFound));
        assert!(!is_definite_non_creation_error(
            &PortError::GhUnauthenticated(
                Some(1),
                "unclassified authentication diagnostic".to_string()
            )
        ));
    }
}
