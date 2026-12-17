use std::sync::Arc;

use af_desk_db::rusqlite::OptionalExtension;
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;

use crate::approved_recall::{RecallProjectScope, RecallScope};
use crate::features::read_api::registry::Registry;
use crate::routes_batch1::run_db;
use crate::routes_wave0::json_error_opts;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopRequest {
    item_id: String,
    control_id: String,
}

pub(crate) fn parent_id<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    let id = path
        .strip_prefix("/api/sessions/")?
        .strip_suffix("/subagents/stop")?;
    (*method == Method::POST && !id.is_empty() && !id.contains('/')).then_some(id)
}

const NOT_FOUND: (StatusCode, &str) = (StatusCode::NOT_FOUND, "subagent_not_found");
const INVALID: (StatusCode, &str) = (StatusCode::BAD_REQUEST, "invalid_request");
const FORBIDDEN: (StatusCode, &str) = (StatusCode::FORBIDDEN, "forbidden");

fn denial_on_db(
    db: &DeskDb,
    parent: &str,
    scope: RecallProjectScope,
    writable_body: Option<Vec<u8>>,
) -> Result<(StatusCode, &'static str), DbError> {
    let session = db.get_session(parent)?;
    if session.wire_role().is_none()
        || !scope.allows(session.project_id.as_deref(), &Registry::aliases(db)?)
    {
        return Ok(NOT_FOUND);
    }
    let Some(body) = writable_body else {
        return Ok(FORBIDDEN);
    };
    if session.archived_at.is_some()
        || session.status == "archived"
        || session
            .project_id
            .as_deref()
            .map(|id| db.get_project(id))
            .transpose()?
            .is_some_and(|p| p.archived_at.is_some())
        || db.data_dir().is_none_or(|dir| {
            crate::session_runner::effective_session_autonomy_on_db(db, dir, &session)
                == "read_only"
        })
    {
        return Ok(FORBIDDEN);
    }
    let Ok(request) = serde_json::from_slice::<StopRequest>(&body) else {
        return Ok(INVALID);
    };
    if !body.trim_ascii_start().starts_with(b"{")
        || request.item_id.trim().is_empty()
        || request.control_id.trim().is_empty()
        || request.control_id.trim() != request.control_id
    {
        return Ok(INVALID);
    }
    let current_binding: Option<bool> = db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT i.status = 'in_progress' AND EXISTS (
                     SELECT 1 FROM threads child
                     WHERE child.session_id = i.session_id
                       AND child.id = json_extract(i.data, '$.childThreadId')
                       AND child.parent_thread_id = i.thread_id
                       AND child.parent_item_id = i.id
                 )
                 FROM items i
                 WHERE i.session_id = ?1 AND i.id = ?2 AND i.kind = 'subagent'",
                [parent, request.item_id.as_str()],
                |row| row.get(0),
            )
            .optional()?)
    })?;
    Ok(match current_binding {
        None => NOT_FOUND,
        Some(false) => (StatusCode::CONFLICT, "subagent_stale"),
        Some(true) => (StatusCode::CONFLICT, "subagent_not_controllable"),
    })
}

pub(crate) async fn reject(
    db: &Arc<DeskDb>,
    parent: &str,
    scope: RecallScope,
    writable_body: Option<&[u8]>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let scope = match scope {
        Ok(scope) => scope,
        Err(err) => return err.into_response(csp_host, skip_csp),
    };
    let parent = parent.to_owned();
    let body = writable_body.map(<[u8]>::to_vec);
    let result = run_db(db, move |db| denial_on_db(db, &parent, scope, body)).await;
    let (status, code) = match result {
        Ok(denial) => denial,
        Err(DbError::NotFound { .. }) => NOT_FOUND,
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "database_error"),
    };
    json_error_opts(
        status,
        code,
        "Cannot stop this subagent.",
        csp_host,
        skip_csp,
    )
}
