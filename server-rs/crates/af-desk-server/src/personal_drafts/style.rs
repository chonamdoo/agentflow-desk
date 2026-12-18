use super::*;
use af_desk_db::personal_assist::validate_opaque_id;
use af_desk_db::personal_drafts::style::{StyleJob, StyleResult};
use std::collections::HashMap;

struct Running {
    db: std::sync::Weak<DeskDb>,
    account: String,
    request: String,
    generation: String,
    stop: Option<oneshot::Sender<()>>,
}

static RUNNING: LazyLock<Mutex<HashMap<Uuid, Running>>> = LazyLock::new(Mutex::default);

struct Lease(Uuid);

impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut jobs) = RUNNING.lock() {
            jobs.remove(&self.0);
        }
    }
}

pub(crate) fn change_examples<T>(
    db: &DeskDb,
    account: &str,
    write: impl FnOnce() -> Result<T, DbError>,
) -> Result<T, DbError> {
    let mut jobs = RUNNING.lock().map_err(|_| DbError::Poisoned)?;
    let result = write()?;
    for item in jobs.values_mut() {
        if std::ptr::eq(db, item.db.as_ptr())
            && item.account == account
            && let Some(stop) = item.stop.take()
        {
            let _ = stop.send(());
        }
    }
    Ok(result)
}

pub(crate) fn id(path: &str) -> Option<&str> {
    path.trim_end_matches('/')
        .strip_prefix("/personal-assist/drafts/")?
        .strip_suffix("/apply-style")
        .filter(|id| !id.contains('/'))
}

fn response(host: Option<&str>, skip: bool, id: &str, value: StyleResult) -> Reply {
    let (status, code) = match value {
        StyleResult::Success {
            text,
            expires_at_ms,
        } if now() < expires_at_ms => {
            return json_response_opts(
                StatusCode::OK,
                &json!({"requestId":id,"styledDraft":text}),
                host,
                skip,
            );
        }
        StyleResult::Success { .. } => return reply(host, skip, DraftResult::Expired),
        StyleResult::Original(DraftResult::Success { .. }) => {
            return reply(host, skip, DraftResult::StoreFailed);
        }
        StyleResult::Original(state) => return reply(host, skip, state),
        StyleResult::Changed => (StatusCode::CONFLICT, "style_changed"),
        StyleResult::Pending => (StatusCode::CONFLICT, "style_pending"),
        StyleResult::Unavailable => (StatusCode::CONFLICT, "style_unavailable"),
        StyleResult::Start(_) => (StatusCode::INTERNAL_SERVER_ERROR, "draft_store_failed"),
        StyleResult::Failed => (StatusCode::BAD_GATEWAY, "style_failed"),
        StyleResult::Unverified => (StatusCode::UNPROCESSABLE_ENTITY, "style_facts_unverified"),
    };
    json_error_opts(status, code, "Could not apply style.", host, skip)
}

async fn generate<A: DraftAccess>(
    db: Arc<DeskDb>,
    grant: A,
    job: StyleJob,
    mut stop: Cancel,
    executor: impl FnOnce(A, DraftJob, model::Prompt, Cancel) -> DraftCompletion + Send + 'static,
) -> Result<StyleResult, DbError> {
    let (cancel, rx) = oneshot::channel();
    let original = job.original;
    let deadline = original.created_at_ms.saturating_add(DRAFT_LIFETIME_MS);
    let worker = grant.clone();
    let active = original.clone();
    let store = db.clone();
    let generation = job.generation;
    let version = generation.clone();
    let mut task = tokio::task::spawn_blocking(move || {
        let allowed = worker.confirm(|| {
            verify(&worker, &active.scope)?;
            store.personal_style_pending(&active, &version, now())
        })?;
        if !allowed {
            return Ok(DraftCompletion::Failed);
        }
        let prompt = model::Prompt::Style {
            generation: version,
            content: json!({"draft":job.draft,"examples":job.examples}).to_string(),
        };
        Ok(executor(worker, active, prompt, rx))
    });
    let outcome = loop {
        tokio::select! {
            value=&mut task=>break value.unwrap_or(Ok(DraftCompletion::Failed)),
            _=&mut stop=>{
                let _=cancel.send(());
                break Ok(DraftCompletion::Failed);
            }
            _=tokio::time::sleep(Duration::from_millis(250))=>{
                let access=grant.clone();
                let scope=original.scope.clone();
                if now()>=deadline {
                    let _=cancel.send(());
                    break Ok(DraftCompletion::Failed);
                }
                if let Err(err)=run_db(&db,move |_|access.confirm(||verify(&access,&scope))).await{
                    let _=cancel.send(());
                    break Err(err);
                }
            }
        }
    };
    run_db(&db, move |db| {
        let result = outcome.and_then(|outcome| {
            grant.confirm(|| {
                verify(&grant, &original.scope)?;
                db.finish_personal_style(&original, &generation, outcome, now(), || {
                    verify(&grant, &original.scope).is_ok()
                })
            })
        });
        if result.as_ref().is_err_and(access_lost) {
            db.purge_personal_draft_scope(&original.scope)?;
        }
        result
    })
    .await
}

async fn apply<A: DraftAccess>(
    req: &PersonalAssistRequest<'_>,
    access: A,
    id: &str,
    executor: impl FnOnce(A, DraftJob, model::Prompt, Cancel) -> DraftCompletion + Send + 'static,
) -> Reply {
    let available = access.clone();
    let scope = match run_db(req.db, move |_| available.available()).await {
        Ok(value) => value,
        Err(e) => return db_error(req, e),
    };
    if req.raw_query.is_some()
        || !matches!(serde_json::from_slice::<serde_json::Value>(req.body),Ok(serde_json::Value::Object(obj)) if obj.is_empty())
    {
        return error(req, StatusCode::BAD_REQUEST, "invalid_request");
    }
    let id = match validate_opaque_id(id, "invalid_request_id") {
        Ok(value) => value,
        Err(e) => return db_error(req, e),
    };
    let grant = access.clone();
    let db = Arc::clone(req.db);
    let key = id.clone();
    let reserved = scope.clone();
    let task = tokio::spawn(async move {
        let guard = grant.clone();
        let weak = Arc::downgrade(&db);
        let (state, lease) = run_db(&db, move |db| {
            guard.confirm(|| {
                verify(&guard, &reserved)?;
                let mut jobs = RUNNING.lock().map_err(|_| DbError::Poisoned)?;
                let running = jobs
                    .values()
                    .find(|job| {
                        job.db.ptr_eq(&weak)
                            && job.account == reserved.account_id
                            && job.request == key
                            && job.stop.is_some()
                    })
                    .map(|job| job.generation.as_str());
                let state = db.reserve_personal_style(&reserved, &key, now(), running)?;
                let lease = if let StyleResult::Start(job) = &state {
                    let token = Uuid::new_v4();
                    let (tx, rx) = oneshot::channel();
                    jobs.insert(
                        token,
                        Running {
                            request: key,
                            generation: job.generation.clone(),
                            db: weak,
                            account: reserved.account_id,
                            stop: Some(tx),
                        },
                    );
                    Some((Lease(token), rx))
                } else {
                    None
                };
                Ok((state, lease))
            })
        })
        .await?;
        match (state, lease) {
            (StyleResult::Start(job), Some((_lease, stop))) => {
                generate(db, grant, *job, stop, executor).await
            }
            (other, _) => Ok(other),
        }
    });
    let outcome = task
        .await
        .unwrap_or(Ok(StyleResult::Original(DraftResult::StoreFailed)));
    let host = req.csp_host.map(str::to_owned);
    let skip = req.skip_csp;
    let current = scope.clone();
    let observer = access.clone();
    let final_response = run_db(req.db, move |db| {
        access.confirm(|| {
            verify(&access, &current)?;
            let result = match outcome? {
                StyleResult::Success { .. }
                | StyleResult::Pending
                | StyleResult::Changed
                | StyleResult::Failed
                | StyleResult::Unverified => db.read_personal_style(&current, &id, now())?,
                other => other,
            };
            verify(&access, &current)?;
            Ok(response(host.as_deref(), skip, &id, result))
        })
    })
    .await;
    match final_response {
        Ok(reply) => reply,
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
    id: &str,
    executor: impl FnOnce(A, DraftJob, model::Prompt, Cancel) -> DraftCompletion + Send + 'static,
) -> Reply {
    let mut resp = apply(req, access, id, executor).await;
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub(crate) async fn handle<A: DraftAccess>(
    req: &PersonalAssistRequest<'_>,
    ctx: &crate::routes_batch3::Batch3Context<'_>,
    grant: A,
    id: &str,
) -> Reply {
    let db = Arc::clone(ctx.db);
    let state = Arc::clone(ctx.state);
    let dir = ctx.data_dir.to_owned();
    submit(req, grant, id, move |grant, job, input, cancel| {
        model::invoke(db, state, dir, grant, job, input, cancel)
    })
    .await
}
