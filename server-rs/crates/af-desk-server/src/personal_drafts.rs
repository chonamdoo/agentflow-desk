use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use af_desk_db::personal_assist::validate_style_example_text;
use af_desk_db::personal_drafts::{
    DRAFT_LIFETIME_MS, DraftCompletion, DraftJob, DraftResult, DraftScope,
};
use af_desk_db::{DbError, DeskDb};
use af_journey_runner::state_model::hmac_sha256_hex;
use bytes::Bytes;
use http::{HeaderValue, StatusCode, header::CACHE_CONTROL};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::http_primitives::run_db;
use crate::routes_personal_assist::PersonalAssistRequest;
use crate::routes_wave0::{json_error_opts, json_response_opts};

mod model;
pub(crate) mod style;

type Reply = Response<Full<Bytes>>;
type Cancel = oneshot::Receiver<()>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftRequest {
    client_request_id: String,
    input: String,
}

pub(crate) type BackgroundErrorObserver = Arc<dyn Fn(&DeskDb, &DbError) + Send + Sync>;

pub(crate) trait DraftAccess: Clone + Send + Sync + 'static {
    fn scope(&self) -> Result<DraftScope, DbError>;
    fn confirm<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError>;
    fn available(&self) -> Result<DraftScope, DbError> {
        self.scope()
    }
    fn observe_error(&self, _error: &DbError) {}
    fn on_background_error(&self) -> BackgroundErrorObserver {
        Arc::new(|_, _| {})
    }
}

static ACTIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
static PROCESS_KEY: LazyLock<[u8; 32]> = LazyLock::new(|| {
    let mut key = [0; 32];
    key[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    key[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    key
});

struct Guard(String);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut registry) = ACTIVE.lock() {
            registry.remove(&self.0);
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn error(req: &PersonalAssistRequest<'_>, status: StatusCode, code: &str) -> Reply {
    json_error_opts(
        status,
        code,
        "Could not create personal reply draft.",
        req.csp_host,
        req.skip_csp,
    )
}

fn db_error(req: &PersonalAssistRequest<'_>, err: DbError) -> Reply {
    match err {
        DbError::InvalidInput { code, .. } if code == "secret_detected" => {
            error(req, StatusCode::BAD_REQUEST, code)
        }
        DbError::InvalidInput { code, .. } => error(req, StatusCode::UNPROCESSABLE_ENTITY, code),
        DbError::Forbidden {
            code: "session_expired",
            ..
        } => error(req, StatusCode::UNAUTHORIZED, "session_expired"),
        DbError::Conflict {
            code: "capability_unavailable",
            ..
        } => error(
            req,
            StatusCode::SERVICE_UNAVAILABLE,
            "capability_unavailable",
        ),
        DbError::Forbidden { code, .. } => error(req, StatusCode::FORBIDDEN, code),
        _ => error(req, StatusCode::INTERNAL_SERVER_ERROR, "draft_store_failed"),
    }
}

fn reply(csp_host: Option<&str>, skip_csp: bool, res: DraftResult) -> Reply {
    let (status, code) = match res {
        DraftResult::Success {
            request_id,
            draft,
            expires_at_ms,
        } if now() < expires_at_ms => {
            return json_response_opts(
                StatusCode::OK,
                &json!({"requestId":request_id,"draft":draft}),
                csp_host,
                skip_csp,
            );
        }
        DraftResult::Success { .. } | DraftResult::Expired => (StatusCode::GONE, "draft_expired"),
        DraftResult::Conflict => (StatusCode::CONFLICT, "draft_request_conflict"),
        DraftResult::NotFound => (StatusCode::NOT_FOUND, "draft_not_found"),
        DraftResult::Pending => (StatusCode::CONFLICT, "draft_pending"),
        DraftResult::Cancelled => (StatusCode::CONFLICT, "draft_cancelled"),
        DraftResult::Failed => (StatusCode::BAD_GATEWAY, "draft_failed"),
        DraftResult::StoreFailed | DraftResult::Start(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, "draft_store_failed")
        }
    };
    json_error_opts(
        status,
        code,
        "Could not create personal reply draft.",
        csp_host,
        skip_csp,
    )
}

fn access_lost(err: &DbError) -> bool {
    matches!(
        err,
        DbError::Forbidden {
            code: "owner_required" | "session_expired",
            ..
        } | DbError::Conflict {
            code: "capability_unavailable",
            ..
        }
    )
}

fn invalidated() -> DbError {
    DbError::Forbidden {
        code: "owner_required",
        message: "Personal assist access changed".into(),
    }
}

fn verify<A: DraftAccess>(grant: &A, scope: &DraftScope) -> Result<(), DbError> {
    if grant.scope()? != *scope {
        return Err(invalidated());
    }
    Ok(())
}

fn reserve<A: DraftAccess>(
    db: &DeskDb,
    grant: &A,
    scope: &DraftScope,
    client: &str,
    mac: &str,
) -> Result<(DraftResult, Option<Guard>), DbError> {
    grant.confirm(|| {
        verify(grant, scope)?;
        let mut active = ACTIVE.lock().map_err(|_| DbError::Poisoned)?;
        let res =
            db.reserve_personal_draft(scope, client, Some(mac), now(), |id| active.contains(id))?;
        let guard = if let DraftResult::Start(job) = &res {
            active.insert(job.request_id.clone());
            Some(Guard(job.request_id.clone()))
        } else {
            None
        };
        Ok((res, guard))
    })
}

async fn complete<A: DraftAccess>(
    db: Arc<DeskDb>,
    grant: A,
    job: DraftJob,
    input: String,
    executor: impl FnOnce(A, DraftJob, String, Cancel) -> DraftCompletion + Send + 'static,
) -> Result<DraftResult, DbError> {
    let (tx, rx) = oneshot::channel();
    let deadline = job.created_at_ms.saturating_add(DRAFT_LIFETIME_MS);
    let worker = grant.clone();
    let active = job.clone();
    let mut task = tokio::task::spawn_blocking(move || {
        worker.confirm(|| verify(&worker, &active.scope))?;
        if now() >= deadline {
            return Ok(DraftCompletion::Cancelled);
        }
        Ok(executor(worker, active, input, rx))
    });
    let outcome = loop {
        tokio::select! {
            res=&mut task=>break res.unwrap_or(Ok(DraftCompletion::Failed)),
            _=tokio::time::sleep(Duration::from_millis(250))=>{
                let guard=grant.clone();
                let scope=job.scope.clone();
                if now()>=deadline {
                    let _=tx.send(());
                    break Ok(DraftCompletion::Cancelled)
                }
                if let Err(err) = run_db(&db,move|_|guard.confirm(||verify(&guard,&scope))).await {
                    let _=tx.send(());
                    break Err(err)
                }
            }
        }
    };
    let on_error = grant.on_background_error();
    let res = run_db(&db, move |db| {
        let result = outcome.and_then(|outcome| {
            grant.confirm(|| {
                verify(&grant, &job.scope)?;
                db.finish_personal_draft(&job, outcome, now(), || {
                    verify(&grant, &job.scope).is_ok()
                })
            })
        });
        if result.as_ref().is_err_and(access_lost)
            && let Err(error) =
                db.finish_personal_draft(&job, DraftCompletion::Cancelled, now(), || false)
        {
            grant.observe_error(&error);
        }
        result
    })
    .await?;
    if let DraftResult::Success { expires_at_ms, .. } = &res {
        tokio::spawn(expire_at_with_observer(
            Arc::downgrade(&db),
            *expires_at_ms,
            on_error,
        ));
    }
    Ok(res)
}

#[cfg(test)]
async fn expire_at(weak: std::sync::Weak<DeskDb>, expires: i64) {
    expire_at_with_observer(weak, expires, Arc::new(|_, _| {})).await;
}

async fn expire_at_with_observer(
    weak: std::sync::Weak<DeskDb>,
    expires: i64,
    on_error: BackgroundErrorObserver,
) {
    let mut retry = Duration::from_millis(250);
    loop {
        let remaining = expires.saturating_sub(now());
        if remaining > 0 {
            tokio::time::sleep(Duration::from_millis(remaining as u64)).await;
            continue;
        }
        let Some(db) = weak.upgrade() else {
            return;
        };
        let observer = Arc::clone(&on_error);
        if run_db(&db, move |db| {
            match db.expire_personal_drafts(now().max(expires)) {
                Ok(()) => Ok(()),
                Err(error) => {
                    observer(db, &error);
                    Err(error)
                }
            }
        })
        .await
        .is_ok()
        {
            return;
        }
        drop(db);
        tokio::time::sleep(retry).await;
        retry = (retry * 2).min(Duration::from_secs(30));
    }
}

async fn dispatch<A: DraftAccess>(
    req: &PersonalAssistRequest<'_>,
    access: A,
    executor: impl FnOnce(A, DraftJob, String, Cancel) -> DraftCompletion + Send + 'static,
) -> Reply {
    let available = access.clone();
    let scope = match run_db(req.db, move |_| available.available()).await {
        Ok(s) => s,
        Err(err) => return db_error(req, err),
    };
    let Ok(DraftRequest {
        client_request_id,
        input,
    }) = serde_json::from_slice::<DraftRequest>(req.body)
    else {
        return error(req, StatusCode::BAD_REQUEST, "invalid_request");
    };
    if req.raw_query.is_some() || !req.body.trim_ascii_start().starts_with(b"{") {
        return error(req, StatusCode::BAD_REQUEST, "invalid_request");
    }
    let id = match Uuid::parse_str(&client_request_id) {
        Ok(id) if client_request_id.len() == 36 => id.to_string(),
        _ => {
            return error(
                req,
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_client_request_id",
            );
        }
    };
    let validated = match validate_style_example_text(&input) {
        Ok(value) => value,
        Err(err) => return db_error(req, err),
    };
    let mac = hmac_sha256_hex(
        &*PROCESS_KEY,
        format!("personal_reply\0{}\0{}\0{}", scope.account_id, id, input).as_bytes(),
    );
    let input = validated;
    let db = Arc::clone(req.db);
    let grant = access.clone();
    let reserved = scope.clone();
    let task = tokio::spawn(async move {
        let guard = grant.clone();
        let (result, _running) =
            run_db(&db, move |db| reserve(db, &guard, &reserved, &id, &mac)).await?;
        match result {
            DraftResult::Start(job) => complete(db, grant, job, input, executor).await,
            other => Ok(other),
        }
    });
    let result = task.await.unwrap_or(Ok(DraftResult::StoreFailed));
    let host = req.csp_host.map(str::to_owned);
    let skip_csp = req.skip_csp;
    let response_scope = scope.clone();
    let observer = access.clone();
    let response = run_db(req.db, move |_| {
        access.confirm(|| {
            verify(&access, &response_scope)?;
            Ok(result.map(|value| reply(host.as_deref(), skip_csp, value)))
        })
    })
    .await;
    match response {
        Ok(Ok(resp)) => resp,
        Ok(Err(err)) => db_error(req, err),
        Err(err) => {
            if access_lost(&err) {
                let _ = run_db(req.db, move |db| {
                    if let Err(error) = db.purge_personal_draft_scope(&scope) {
                        observer.observe_error(&error);
                    }
                    Ok(())
                })
                .await;
            }
            db_error(req, err)
        }
    }
}

pub(crate) async fn submit<A: DraftAccess>(
    req: &PersonalAssistRequest<'_>,
    access: A,
    executor: impl FnOnce(A, DraftJob, String, Cancel) -> DraftCompletion + Send + 'static,
) -> Reply {
    let mut response = dispatch(req, access, executor).await;
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub(crate) async fn handle<A: DraftAccess>(
    req: &PersonalAssistRequest<'_>,
    ctx: &crate::routes_batch3::Batch3Context<'_>,
    grant: A,
) -> Reply {
    let db = Arc::clone(ctx.db);
    let state = Arc::clone(ctx.state);
    let dir = ctx.data_dir.to_owned();
    submit(req, grant, move |grant, job, input, cancel| {
        model::invoke(
            db,
            state,
            dir,
            grant,
            job,
            model::Prompt::Original(input),
            cancel,
        )
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests;
