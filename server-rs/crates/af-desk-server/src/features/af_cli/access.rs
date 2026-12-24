use std::path::{Component, Path, PathBuf};

use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

use af_desk_db::ProjectionReader;

use crate::approved_recall::RecallProjectScope;
use crate::batch1_context::db_error_response;
use crate::features::af_cli::context::AfHttpContext;
use crate::http_primitives::SCOPE_MOBILE_STANDARD;
use crate::http_primitives::is_owner_approval_actor;
use crate::http_primitives::parse_json_body_or_empty_obj_opts;
use crate::http_primitives::{parse_query_map, run_db};
use crate::routes_wave0::json_error_opts;

use super::cli::{non_empty_body_str, resolve_af_project_cwd};
use super::compositions::resolve_project_root;

type Refusal = Box<Response<Full<Bytes>>>;

#[derive(Clone, Copy, Debug)]
enum PhoneAccess {
    AddProject,
    ReadProject(&'static [&'static str]),
    ChangeProject(&'static [&'static str]),
    ChangeInRoot(&'static [&'static str]),
    ChangeRun,
    ChangeProjectFromQuery,
    EveryProject,
}

fn phone_access(actor: &str, method: &Method, route: &str) -> Option<PhoneAccess> {
    if actor != SCOPE_MOBILE_STANDARD {
        return None;
    }
    let composition = route
        .strip_prefix("compositions/")
        .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    match (method.as_str(), route) {
        ("POST", "project-add") => Some(PhoneAccess::AddProject),
        ("POST", "board" | "cost" | "doctor") => Some(PhoneAccess::ReadProject(&["project"])),
        ("POST", "diagnostics/compare") => Some(PhoneAccess::ReadProject(&["projectId"])),
        ("PUT", "review/config") | ("POST", "review/floor") => {
            Some(PhoneAccess::ChangeProject(&["projectId", "project"]))
        }
        ("POST", "project-remove") => Some(PhoneAccess::ChangeInRoot(&["id", "project"])),
        ("POST", "abort" | "claim" | "hold" | "install" | "pm-start") => {
            Some(PhoneAccess::ChangeInRoot(&["project"]))
        }
        (
            "POST",
            "abort-run" | "act" | "approve" | "close" | "decide" | "merge" | "pause" | "publish"
            | "reconcile" | "resume" | "retro" | "unhold",
        ) => Some(PhoneAccess::ChangeRun),
        ("POST", "attach/retry" | "compositions/check" | "start") => {
            Some(PhoneAccess::ChangeProject(&["project"]))
        }
        ("POST", "retro/proposals") => Some(PhoneAccess::ChangeProject(&["projectId"])),
        ("PUT", _) if composition => Some(PhoneAccess::ChangeProject(&["project"])),
        ("DELETE", _) if composition => Some(PhoneAccess::ChangeProjectFromQuery),
        (
            "POST",
            "hold-global"
            | "compositions/resolve-models"
            | "diagnostics/toggle"
            | "diagnostics/render"
            | "incidents/report"
            | "incidents/forward-diagnostic"
            | "incidents/reassign"
            | "incidents/merge"
            | "incidents/split"
            | "incidents/link"
            | "incidents/evaluate-reopen"
            | "incidents/tracking"
            | "retro/incident-cohort",
        ) => Some(PhoneAccess::EveryProject),
        _ => None,
    }
}

pub(crate) async fn refuse_phone_outside_project(
    project: &str,
    ctx: &AfHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    if ctx.actor != SCOPE_MOBILE_STANDARD {
        return None;
    }
    let scope = match ctx.as_batch1().recall_scope {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    require_allowed(&scope, project, ctx)
        .await
        .err()
        .map(|refusal| *refusal)
}

pub(crate) async fn refuse(
    method: &Method,
    path: &str,
    ctx: &AfHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    if matches!(*method, Method::GET | Method::HEAD) {
        return None;
    }
    let route = path.strip_prefix("/af/").unwrap_or_default();
    check(method, route, ctx)
        .await
        .err()
        .map(|refusal| *refusal)
}

pub(crate) async fn refuse_new_project(ctx: &AfHttpContext<'_>) -> Option<Response<Full<Bytes>>> {
    check_phone(PhoneAccess::AddProject, "project-add", &Value::Null, ctx)
        .await
        .err()
        .map(|refusal| *refusal)
}

async fn check(method: &Method, route: &str, ctx: &AfHttpContext<'_>) -> Result<(), Refusal> {
    if is_owner_approval_actor(ctx.actor) {
        return Ok(());
    }
    let access = phone_access(ctx.actor, method, route).ok_or_else(|| {
        error(
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Only an owner session may run this af operation.",
            ctx,
        )
    })?;
    let body = parse_json_body_or_empty_obj_opts(ctx.body, ctx.csp_host, ctx.skip_csp)?;
    check_phone(access, route, &body, ctx).await?;
    let is_op = *method == Method::POST && !route.contains('/');
    if is_op && body.get("argv").is_some() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("Client-supplied argv is forbidden for /api/af/{route}."),
            ctx,
        ));
    }
    Ok(())
}

async fn check_phone(
    access: PhoneAccess,
    route: &str,
    body: &Value,
    ctx: &AfHttpContext<'_>,
) -> Result<(), Refusal> {
    let scope = ctx
        .as_batch1()
        .recall_scope
        .map_err(|err| Box::new(err.into_response(ctx.csp_host, ctx.skip_csp)))?;
    let unrestricted = scope == RecallProjectScope::Unrestricted;
    let query = parse_query_map(ctx.raw_query);
    let project = match access {
        PhoneAccess::AddProject if !unrestricted => {
            return Err(error(
                StatusCode::FORBIDDEN,
                "project_add_restricted",
                "이 휴대폰은 정해진 프로젝트만 쓸 수 있어 새 프로젝트를 추가할 수 없어요. Mac에서 추가해 주세요.",
                ctx,
            ));
        }
        PhoneAccess::AddProject | PhoneAccess::EveryProject => None,
        PhoneAccess::ReadProject(fields)
        | PhoneAccess::ChangeProject(fields)
        | PhoneAccess::ChangeInRoot(fields) => fields
            .iter()
            .find_map(|field| body.get(*field))
            .and_then(Value::as_str),
        PhoneAccess::ChangeRun => body.get("project").and_then(Value::as_str),
        PhoneAccess::ChangeProjectFromQuery => query.get("project").map(String::as_str),
    };
    let reads = matches!(access, PhoneAccess::ReadProject(_));
    if unrestricted && (project.is_none() || !reads) {
        return Ok(());
    }
    let beyond_project = match route {
        "hold" => body.get("global").and_then(Value::as_bool) == Some(true),
        "install" => non_empty_body_str(body, &["path"]).is_some(),
        _ => false,
    };
    if beyond_project {
        return Err(project_forbidden(ctx));
    }
    let run_is_known =
        matches!(access, PhoneAccess::ChangeRun) && require_allowed_run(&scope, body, ctx).await?;
    let Some(project) = project else {
        return if run_is_known {
            Ok(())
        } else {
            Err(project_forbidden(ctx))
        };
    };
    require_allowed(&scope, project.trim(), ctx).await?;
    let (id, root) = resolve_project_root(project, ctx).await.map_err(Box::new)?;
    require_allowed(&scope, &id, ctx).await?;
    let runs_in_root = || {
        resolve_af_project_cwd(ctx.data_dir, project)
            .and_then(|cwd| cwd.canonicalize().ok())
            .is_some_and(|cwd| cwd == root)
    };
    let must_run_in_root = !matches!(
        access,
        PhoneAccess::ChangeProject(_) | PhoneAccess::ChangeProjectFromQuery
    );
    if must_run_in_root && !runs_in_root() {
        return Err(error(
            StatusCode::NOT_FOUND,
            "project_not_found",
            "Project not found.",
            ctx,
        ));
    }
    let leaves_project = matches!(route, "start" | "pm-start")
        && ["spec", "route"]
            .iter()
            .filter_map(|field| non_empty_body_str(body, &[*field]))
            .any(|file| !stays_inside(&root, file));
    if leaves_project {
        return Err(project_forbidden(ctx));
    }
    Ok(())
}

fn stays_inside(root: &Path, file: &str) -> bool {
    let target: PathBuf = root.join(file).components().collect();
    if let Ok(real) = target.canonicalize() {
        return real.starts_with(root);
    }
    let climbs = target
        .components()
        .any(|part| matches!(part, Component::ParentDir));
    !climbs
        && target
            .ancestors()
            .find(|path| path.symlink_metadata().is_ok())
            .and_then(|path| path.canonicalize().ok())
            .is_some_and(|real| real.starts_with(root))
}

async fn require_allowed_run(
    scope: &RecallProjectScope,
    body: &Value,
    ctx: &AfHttpContext<'_>,
) -> Result<bool, Refusal> {
    let Some(run) = non_empty_body_str(body, &["run"]).map(str::to_string) else {
        return Ok(false);
    };
    let reader = ProjectionReader::for_data_dir(ctx.data_dir);
    let projects = run_db(ctx.db, move |_| reader.projects_of_run(&run))
        .await
        .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1())))?;
    for project in &projects {
        require_allowed(scope, project, ctx).await?;
    }
    Ok(!projects.is_empty())
}

async fn require_allowed(
    scope: &RecallProjectScope,
    project: &str,
    ctx: &AfHttpContext<'_>,
) -> Result<(), Refusal> {
    let scope = scope.clone();
    let project = project.to_string();
    match run_db(ctx.db, move |db| Ok(scope.project_filter(db)?(&project))).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(project_forbidden(ctx)),
        Err(err) => Err(Box::new(db_error_response(err, &ctx.as_batch1()))),
    }
}

pub(crate) fn project_forbidden(ctx: &AfHttpContext<'_>) -> Refusal {
    error(
        StatusCode::FORBIDDEN,
        "project_forbidden",
        "This session is not permitted to access this project.",
        ctx,
    )
}

fn error(status: StatusCode, code: &str, message: &str, ctx: &AfHttpContext<'_>) -> Refusal {
    Box::new(json_error_opts(
        status,
        code,
        message,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

#[cfg(test)]
mod tests {
    use http::Method;

    use super::phone_access;

    #[test]
    fn only_a_standard_phone_gets_the_allowlist() {
        assert!(phone_access("mobile:standard", &Method::POST, "project-add").is_some());
        for actor in [
            "",
            "anonymous",
            "mobile:readonly",
            "qa:node",
            "bot:b",
            "session:s",
        ] {
            for route in ["project-add", "board", "review/floor", "diagnostics/toggle"] {
                assert!(
                    phone_access(actor, &Method::POST, route).is_none(),
                    "{actor} {route}"
                );
            }
        }
    }

    #[test]
    fn unlisted_routes_and_methods_are_denied_by_default() {
        for (method, route) in [
            (Method::POST, "act/"),
            (Method::POST, "future-op"),
            (Method::POST, ""),
            (Method::POST, "project-add/"),
            (Method::POST, "/project-add"),
            (Method::PUT, "project-add"),
            (Method::PATCH, "review/config"),
            (Method::DELETE, "compositions/"),
            (Method::DELETE, "compositions/a/b"),
        ] {
            assert!(
                phone_access("mobile:standard", &method, route).is_none(),
                "{method} {route}"
            );
        }
    }
}
