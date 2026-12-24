use std::sync::Arc;

use af_desk_db::personal_assist::{FeedbackAction, SuggestionDecision};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::capability::{Capability, ProbeCtx, State, capability_state, unavailable_response};
use crate::personal_access::{PersonalAssistContext, PersonalAssistGrant};
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

const PREFIX: &str = "/personal-assist";

pub struct PersonalAssistRequest<'a> {
    pub db: &'a Arc<DeskDb>,
    pub actor: &'a str,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

pub fn reply_style_state() -> State {
    capability_state(Capability::PersonalAssistReplyStyle, &ProbeCtx::default())
}

pub(crate) fn reply_style_state_for(db: &DeskDb, b2: &crate::batch2_state::Batch2State) -> State {
    b2.personal.reply_style_state(db, b2)
}

pub fn is_personal_assist_path(trimmed_path: &str) -> bool {
    trimmed_path == PREFIX
        || trimmed_path
            .strip_prefix(PREFIX)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub async fn handle_batch3(
    method: &Method,
    trimmed_path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let req = PersonalAssistRequest {
        db: ctx.db,
        actor: ctx.actor,
        raw_query: ctx.raw_query,
        body: ctx.body,
        csp_host: ctx.csp_host,
        skip_csp: ctx.skip_csp,
    };
    let state = reply_style_state_for(ctx.db, ctx.b2);
    let grant = if matches!(state, State::Available) {
        Some(crate::personal_access::authorize(ctx))
    } else {
        None
    };
    let style_id = crate::personal_drafts::style::id(trimmed_path);
    let mut reply = match (grant, style_id) {
        (Some(Ok(grant)), Some(id))
            if state == State::Available
                && req.db.personal_assist_ready()
                && *method == Method::POST =>
        {
            crate::personal_drafts::style::handle(&req, ctx, grant.for_draft(), id).await
        }
        (Some(Ok(grant)), _)
            if state == State::Available
                && req.db.personal_assist_ready()
                && *method == Method::POST
                && trimmed_path.trim_end_matches('/') == "/personal-assist/drafts" =>
        {
            crate::personal_drafts::handle(&req, ctx, grant.for_draft()).await
        }
        (grant, _) => handle_with_state(method, trimmed_path, &req, state, grant).await?,
    };
    reply.headers_mut().insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    Some(reply)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn error(
    req: &PersonalAssistRequest<'_>,
    status: StatusCode,
    code: &str,
    message: &str,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, req.csp_host, req.skip_csp)
}

fn db_error_response(req: &PersonalAssistRequest<'_>, err: DbError) -> Response<Full<Bytes>> {
    match err {
        DbError::Forbidden { code, message } => error(req, StatusCode::FORBIDDEN, code, &message),
        DbError::InvalidInput { code, message } if code == "secret_detected" => {
            error(req, StatusCode::BAD_REQUEST, code, &message)
        }
        DbError::InvalidInput { code, message } => {
            error(req, StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        DbError::NotFound { code, message } => error(req, StatusCode::NOT_FOUND, code, &message),
        DbError::Conflict {
            code: crate::capability::CAPABILITY_UNAVAILABLE_CODE,
            ..
        } => unavailable_response(
            Capability::PersonalAssistReplyStyle,
            crate::capability::Reason::Disabled,
            req.csp_host,
            req.skip_csp,
        ),
        DbError::Conflict { code, message } => error(req, StatusCode::CONFLICT, code, &message),
        DbError::Gone { code, message } => error(req, StatusCode::GONE, code, &message),
        _ => error(
            req,
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Personal assist storage failed.",
        ),
    }
}

fn respond<T: serde::Serialize>(
    req: &PersonalAssistRequest<'_>,
    status: StatusCode,
    res: Result<T, DbError>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(payload) => json_response_opts(status, &payload, req.csp_host, req.skip_csp),
        Err(err) => db_error_response(req, err),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EvaluateBody {
    account_id: String,
    device_id: String,
    request_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShownBody {
    device_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FeedbackBody {
    action: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AccountBody {
    account_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StyleExampleBody {
    account_id: String,
    text: String,
}

fn parse_body<T: DeserializeOwned>(
    req: &PersonalAssistRequest<'_>,
) -> Result<T, Box<Response<Full<Bytes>>>> {
    let invalid = || {
        Box::new(error(
            req,
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Request body must be a JSON object with only the documented string fields.",
        ))
    };
    match serde_json::from_slice::<Value>(req.body) {
        Ok(value @ Value::Object(_)) => T::deserialize(value).map_err(|_| invalid()),
        _ => Err(invalid()),
    }
}

fn required_query(
    req: &PersonalAssistRequest<'_>,
    key: &str,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    crate::routes_batch1::parse_query_map(req.raw_query)
        .get(key)
        .cloned()
        .ok_or_else(|| {
            Box::new(error(
                req,
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &format!("{key} query parameter is required."),
            ))
        })
}

fn decision_json(decision: SuggestionDecision) -> Value {
    match decision {
        SuggestionDecision::Show { suggestion, reused } => json!({
            "decision": "show",
            "reused": reused,
            "suggestion": suggestion,
        }),
        SuggestionDecision::Quiet { reason } => json!({
            "decision": "none",
            "reason": reason,
        }),
    }
}

macro_rules! try_resp {
    ($expr:expr) => {
        match $expr {
            Ok(v) => v,
            Err(resp) => return Some(*resp),
        }
    };
}

pub(crate) trait Access: Clone + Send + 'static {
    fn context(&self) -> &PersonalAssistContext;
    fn checked<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError>;
    fn changed_locked(&self);
}

impl Access for PersonalAssistGrant {
    fn context(&self) -> &PersonalAssistContext {
        &self.context
    }

    fn checked<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
        self.confirm(f)
    }

    fn changed_locked(&self) {
        self.style_changed_locked()
    }
}

fn refused(code: &'static str) -> DbError {
    DbError::Forbidden {
        code,
        message: "Personal assist access required".into(),
    }
}

async fn guarded<T: Send + 'static>(
    db: &Arc<DeskDb>,
    access: &impl Access,
    account: Option<String>,
    device: Option<String>,
    action: impl FnOnce(&DeskDb, &PersonalAssistContext) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    let access = access.clone();
    run_db(db, move |db| {
        access.checked(|| {
            let context = access.context();
            if let Some(account) = account
                && af_desk_db::personal_assist::validate_opaque_id(&account, "invalid_account_id")?
                    != context.account_id
            {
                return Err(refused("owner_required"));
            }
            if let Some(device) = device
                && af_desk_db::personal_assist::validate_opaque_id(&device, "invalid_device_id")?
                    != context.device_id
            {
                return Err(refused("device_mismatch"));
            }
            action(db, context)
        })
    })
    .await
}

async fn change_style<T: Send + 'static>(
    db: &Arc<DeskDb>,
    access: &impl Access,
    account: String,
    action: impl FnOnce(&DeskDb, &PersonalAssistContext) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    let writer = access.clone();
    guarded(db, access, Some(account), None, move |db, identity| {
        let value =
            crate::personal_drafts::style::change_examples(db, &identity.account_id, || {
                action(db, identity)
            })?;
        writer.changed_locked();
        Ok(value)
    })
    .await
}

pub(crate) fn retired_signal(actor: &str, host: Option<&str>, skip: bool) -> Response<Full<Bytes>> {
    let (status, code) = if crate::oncall_repro::is_owner_approval_actor(actor) {
        (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed")
    } else {
        (StatusCode::FORBIDDEN, "owner_required")
    };
    let mut response = json_error_opts(status, code, code, host, skip);
    if status == StatusCode::METHOD_NOT_ALLOWED {
        response
            .headers_mut()
            .insert(http::header::ALLOW, http::HeaderValue::from_static(""));
    }
    response
}

pub(crate) fn before_body(
    method: &Method,
    trimmed_path: &str,
    req: &PersonalAssistRequest<'_>,
    state: State,
) -> Option<Response<Full<Bytes>>> {
    let mut reply = if !req.db.personal_assist_ready() {
        unavailable_response(
            Capability::PersonalAssistReplyStyle,
            crate::capability::Reason::MissingDependency,
            req.csp_host,
            req.skip_csp,
        )
    } else if let State::Unavailable(reason) = state {
        unavailable_response(
            Capability::PersonalAssistReplyStyle,
            reason,
            req.csp_host,
            req.skip_csp,
        )
    } else if *method == Method::POST
        && trimmed_path.trim_end_matches('/') == "/personal-assist/signals"
    {
        retired_signal(req.actor, req.csp_host, req.skip_csp)
    } else {
        return None;
    };
    reply.headers_mut().insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    Some(reply)
}

pub(crate) async fn handle_with_state<A: Access>(
    method: &Method,
    trimmed_path: &str,
    req: &PersonalAssistRequest<'_>,
    state: State,
    grant: Option<Result<A, DbError>>,
) -> Option<Response<Full<Bytes>>> {
    if !is_personal_assist_path(trimmed_path) {
        return None;
    }
    if let Some(rejection) = before_body(method, trimmed_path, req, state) {
        return Some(rejection);
    }
    let access = match grant {
        Some(Ok(access)) => access,
        Some(Err(err)) => return Some(db_error_response(req, err)),
        None => return Some(db_error_response(req, refused("owner_required"))),
    };
    let rest = trimmed_path.strip_prefix(PREFIX).unwrap_or_default();
    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let db = Arc::clone(req.db);
    let resp = match (method, segments.as_slice()) {
        (&Method::POST, ["suggestions", "evaluate"]) => {
            let EvaluateBody {
                account_id,
                device_id,
                request_id,
            } = try_resp!(parse_body(req));
            if let Err(err) =
                af_desk_db::personal_assist::validate_opaque_id(&request_id, "invalid_request_id")
            {
                return Some(db_error_response(req, err));
            }
            let now = now_ms();
            let res = guarded(
                &db,
                &access,
                Some(account_id),
                Some(device_id),
                move |db, identity| {
                    db.evaluate_and_claim_reply_style(
                        &identity.account_id,
                        &identity.device_id,
                        &request_id,
                        now,
                    )
                    .map(decision_json)
                },
            )
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::POST, ["suggestions", suggestion_id, "shown"]) => {
            let ShownBody { device_id } = try_resp!(parse_body(req));
            let suggestion_id = (*suggestion_id).to_string();
            let now = now_ms();
            let res = guarded(&db, &access, None, Some(device_id), move |db, identity| {
                db.mark_personal_assist_suggestion_shown(
                    &identity.account_id,
                    &suggestion_id,
                    &identity.device_id,
                    now,
                )
                .map(|suggestion| json!({ "suggestion": suggestion }))
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::POST, ["suggestions", suggestion_id, "feedback"]) => {
            let FeedbackBody { action: raw_action } = try_resp!(parse_body(req));
            let Some(action) = FeedbackAction::parse(&raw_action) else {
                return Some(error(
                    req,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_action",
                    "action must be dismiss or opt_out.",
                ));
            };
            let suggestion_id = (*suggestion_id).to_string();
            let now = now_ms();
            let res = guarded(&db, &access, None, None, move |db, identity| {
                db.record_personal_assist_feedback(
                    &identity.account_id,
                    &suggestion_id,
                    &identity.device_id,
                    action,
                    now,
                )
                .map(|prefs| json!({ "preferences": prefs }))
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::GET, ["preferences"]) => {
            let account_id = try_resp!(required_query(req, "accountId"));
            let res = guarded(&db, &access, Some(account_id), None, move |db, identity| {
                db.personal_assist_reply_style_prefs(&identity.account_id)
                    .map(|prefs| json!({ "preferences": prefs }))
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::POST, ["preferences", "opt-in"]) => {
            let AccountBody { account_id } = try_resp!(parse_body(req));
            let now = now_ms();
            let res = guarded(&db, &access, Some(account_id), None, move |db, identity| {
                db.opt_in_personal_assist_reply_style(&identity.account_id, now)
                    .map(|prefs| json!({ "preferences": prefs }))
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::GET, ["style"]) => {
            let account_id = try_resp!(required_query(req, "accountId"))
                .trim()
                .to_string();
            let res = guarded(&db, &access, Some(account_id), None, move |db, identity| {
                db.list_personal_style_examples(&identity.account_id)
                    .map(|examples| {
                        json!({
                            "accountId": identity.account_id,
                            "styleActive": !examples.is_empty(),
                            "examples": examples,
                        })
                    })
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::POST, ["style", "examples"]) => {
            let StyleExampleBody { account_id, text } = try_resp!(parse_body(req));
            let now = now_ms();
            let res = change_style(&db, &access, account_id, move |db, identity| {
                db.add_personal_style_example(&identity.account_id, &text, now)
                    .map(|example| json!({ "example": example }))
            })
            .await;
            respond(req, StatusCode::CREATED, res)
        }
        (&Method::DELETE, ["style", "examples", example_id]) => {
            let account_id = try_resp!(required_query(req, "accountId"));
            let example_id = (*example_id).to_string();
            let res = change_style(&db, &access, account_id, move |db, identity| {
                db.delete_personal_style_example(&identity.account_id, &example_id)
                    .map(|()| json!({ "deleted": true }))
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        (&Method::POST, ["style", "revoke"]) => {
            let AccountBody { account_id } = try_resp!(parse_body(req));
            let now = now_ms();
            let res = change_style(&db, &access, account_id, move |db, identity| {
                db.revoke_personal_style(&identity.account_id, now)
                    .map(|removed| json!({ "revoked": true, "deletedCount": removed }))
            })
            .await;
            respond(req, StatusCode::OK, res)
        }
        _ => error(
            req,
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Unsupported personal assist route.",
        ),
    };
    Some(
        access
            .checked(|| Ok(resp))
            .unwrap_or_else(|err| db_error_response(req, err)),
    )
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;
    use crate::capability::Reason;

    const OWNER: &str = "desktop_owner:test";

    fn test_db() -> Arc<DeskDb> {
        Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        )
    }

    #[derive(Clone)]
    struct TestAccess(PersonalAssistContext);

    impl Access for TestAccess {
        fn context(&self) -> &PersonalAssistContext {
            &self.0
        }
        fn checked<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
            f()
        }
        fn changed_locked(&self) {}
    }

    async fn call_as(
        db: &Arc<DeskDb>,
        actor: &str,
        state: State,
        method: Method,
        path: &str,
        query: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        call_for(
            db,
            (actor, "acct-a", "dev-1"),
            state,
            method,
            path,
            query,
            body,
        )
        .await
    }

    async fn call_for(
        db: &Arc<DeskDb>,
        identity: (&str, &str, &str),
        state: State,
        method: Method,
        path: &str,
        query: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let (actor, account, device) = identity;
        let grant = crate::http_primitives::is_owner_approval_actor(actor).then(|| {
            Ok(TestAccess(PersonalAssistContext {
                account_id: account.into(),
                device_id: device.into(),
            }))
        });
        let raw = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(&body).expect("encode")
        };
        let req = PersonalAssistRequest {
            db,
            actor,
            raw_query: query,
            body: &raw,
            csp_host: None,
            skip_csp: true,
        };
        let resp = handle_with_state(&method, path, &req, state, grant)
            .await
            .expect("handled");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("json")
        };
        (status, value)
    }

    async fn call(
        db: &Arc<DeskDb>,
        method: Method,
        path: &str,
        query: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        call_as(db, OWNER, State::Available, method, path, query, body).await
    }

    use crate::personal_drafts::tests::success as record_success;

    async fn evaluate(db: &Arc<DeskDb>, account: &str, device: &str, request: &str) -> Value {
        let (status, body) = call_for(
            db,
            (OWNER, account, device),
            State::Available,
            Method::POST,
            "/personal-assist/suggestions/evaluate",
            None,
            json!({ "accountId": account, "deviceId": device, "requestId": request }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    fn row_count(db: &DeskDb, table: &str, account: &str) -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE account_id = ?1"),
                [account],
                |r| r.get(0),
            )?)
        })
        .expect("count")
    }

    const TABLES: [&str; 6] = [
        "personal_reply_drafts",
        "personal_assist_server_receipts",
        "personal_assist_signals",
        "personal_assist_feature_prefs",
        "personal_assist_exposures",
        "personal_assist_style_examples",
    ];

    fn total_rows(db: &DeskDb) -> i64 {
        TABLES
            .iter()
            .map(|table| {
                db.with_conn(|conn| {
                    Ok(
                        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
                            r.get::<_, i64>(0)
                        })?,
                    )
                })
                .expect("count")
            })
            .sum()
    }

    fn every_route() -> Vec<(Method, &'static str, Option<&'static str>, Value)> {
        vec![
            (
                Method::POST,
                "/personal-assist/drafts/9af75cb2-27d8-4ad0-aa22-cc3dbc418e72/apply-style",
                None,
                json!({}),
            ),
            (
                Method::POST,
                "/personal-assist/drafts",
                None,
                json!({"clientRequestId":"9af75cb2-27d8-4ad0-aa22-cc3dbc418e72","input":"답장"}),
            ),
            (
                Method::POST,
                "/personal-assist/signals",
                None,
                json!({
                    "accountId": "acct-a",
                    "requestId": "r1",
                    "taskKind": "personal_reply",
                    "outcome": "succeeded",
                }),
            ),
            (
                Method::POST,
                "/personal-assist/suggestions/evaluate",
                None,
                json!({ "accountId": "acct-a", "deviceId": "dev-1", "requestId": "r1" }),
            ),
            (
                Method::POST,
                "/personal-assist/suggestions/pa-sug-1/shown",
                None,
                json!({ "deviceId": "dev-1" }),
            ),
            (
                Method::POST,
                "/personal-assist/suggestions/pa-sug-1/feedback",
                None,
                json!({ "action": "opt_out" }),
            ),
            (
                Method::GET,
                "/personal-assist/preferences",
                Some("accountId=acct-a"),
                Value::Null,
            ),
            (
                Method::POST,
                "/personal-assist/preferences/opt-in",
                None,
                json!({ "accountId": "acct-a" }),
            ),
            (
                Method::GET,
                "/personal-assist/style",
                Some("accountId=acct-a"),
                Value::Null,
            ),
            (
                Method::POST,
                "/personal-assist/style/examples",
                None,
                json!({ "accountId": "acct-a", "text": "hello" }),
            ),
            (
                Method::DELETE,
                "/personal-assist/style/examples/pa-ex-1",
                Some("accountId=acct-a"),
                Value::Null,
            ),
            (
                Method::POST,
                "/personal-assist/style/revoke",
                None,
                json!({ "accountId": "acct-a" }),
            ),
        ]
    }

    struct TempRoot(std::path::PathBuf);

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn real_request(
        port: u16,
        method: &Method,
        path: &str,
        body: &Value,
    ) -> (StatusCode, Value) {
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
                .await
                .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(body).expect("encode")
        };
        let req = hyper::Request::builder()
            .method(method.clone())
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {REAL_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    const REAL_TOKEN: &str = "personal-assist-1082-router-token-0123456789abcdef";

    #[test]
    fn capability_is_registered_disabled_by_default() {
        assert_eq!(reply_style_state(), State::Unavailable(Reason::Disabled));
        assert_eq!(
            Capability::PersonalAssistReplyStyle.id(),
            "personal_assist.reply_style"
        );
    }

    #[tokio::test]
    async fn default_disabled_capability_returns_503_without_writing() {
        let db = test_db();
        let (status, body) = call_as(
            &db,
            OWNER,
            reply_style_state(),
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "acct-a", "text": "hello" }),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "capability_unavailable");
        assert_eq!(body["error"]["capability"], "personal_assist.reply_style");
        assert_eq!(body["error"]["reason"], "disabled");
        assert_eq!(
            row_count(&db, "personal_assist_style_examples", "acct-a"),
            0
        );
        assert!(
            handle_with_state(
                &Method::GET,
                "/personal-assistant",
                &PersonalAssistRequest {
                    db: &db,
                    actor: OWNER,
                    raw_query: None,
                    body: &[],
                    csp_host: None,
                    skip_csp: true,
                },
                State::Available,
                None::<Result<TestAccess, DbError>>,
            )
            .await
            .is_none()
        );
    }

    #[tokio::test]
    async fn non_owner_actors_receive_403() {
        let db = test_db();
        for actor in ["mobile:readonly", "mobile:standard", "bot:b-1", "qa_node"] {
            let (status, body) = call_as(
                &db,
                actor,
                State::Available,
                Method::POST,
                "/personal-assist/style/examples",
                None,
                json!({ "accountId": "acct-a", "text": "hello" }),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{actor}");
            assert_eq!(body["error"]["code"], "owner_required");
        }
        assert_eq!(
            row_count(&db, "personal_assist_style_examples", "acct-a"),
            0
        );
        let (status, _) = call_as(
            &db,
            "ssh_attach:owner",
            State::Available,
            Method::GET,
            "/personal-assist/style",
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn daily_cap_and_two_device_claim_over_http() {
        let db = test_db();
        record_success(&db, "acct-a", "r1").await;
        let r2 = record_success(&db, "acct-a", "r2").await;
        let rb = record_success(&db, "acct-b", "rb").await;
        assert_eq!(
            evaluate(&db, "acct-b", "dev-1", &rb).await["reason"],
            "insufficient_signals"
        );
        assert_eq!(
            evaluate(&db, "acct-a", "dev-1", &r2).await["reason"],
            "insufficient_signals"
        );
        let r3 = record_success(&db, "acct-a", "r3").await;
        let first = evaluate(&db, "acct-a", "dev-1", &r3).await;
        assert_eq!(first["decision"], "show", "{first}");
        assert_eq!(first["reused"], false);
        assert_eq!(first["suggestion"]["completedCount"], 3);
        assert_eq!(first["suggestion"]["windowDays"], 7);
        let second = evaluate(&db, "acct-a", "dev-2", &r3).await;
        assert_eq!(
            second,
            json!({ "decision": "none", "reason": "already_claimed" })
        );
        let id = first["suggestion"]["suggestionId"]
            .as_str()
            .expect("id")
            .to_string();
        let (status, body) = call_for(
            &db,
            (OWNER, "acct-a", "dev-2"),
            State::Available,
            Method::POST,
            &format!("/personal-assist/suggestions/{id}/shown"),
            None,
            json!({ "deviceId": "dev-2" }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "suggestion_claimed_by_other_device");
        let (status, body) = call(
            &db,
            Method::POST,
            &format!("/personal-assist/suggestions/{id}/shown"),
            None,
            json!({ "deviceId": "dev-1" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["suggestion"]["status"], "shown");

        let r4 = record_success(&db, "acct-a", "r4").await;
        assert_eq!(
            evaluate(&db, "acct-a", "dev-2", &r4).await,
            json!({ "decision": "none", "reason": "daily_cap" })
        );
        assert_eq!(row_count(&db, "personal_assist_exposures", "acct-a"), 1);
    }

    #[tokio::test]
    async fn concurrent_http_claims_grant_exactly_one_device() {
        let db = test_db();
        record_success(&db, "acct-a", "r1").await;
        record_success(&db, "acct-a", "r2").await;
        let r3 = record_success(&db, "acct-a", "r3").await;
        let (a, b, c) = tokio::join!(
            evaluate(&db, "acct-a", "dev-1", &r3),
            evaluate(&db, "acct-a", "dev-2", &r3),
            evaluate(&db, "acct-a", "dev-3", &r3),
        );
        let results = [a, b, c];
        let shown = results.iter().filter(|r| r["decision"] == "show").count();
        assert_eq!(shown, 1, "{results:?}");
        assert_eq!(
            results
                .iter()
                .filter(|r| r["reason"] == "already_claimed")
                .count(),
            2
        );
        assert_eq!(row_count(&db, "personal_assist_exposures", "acct-a"), 1);
    }

    #[tokio::test]
    async fn dismiss_and_opt_out_feedback_block_reexposure() {
        let db = test_db();
        record_success(&db, "acct-a", "r1").await;
        record_success(&db, "acct-a", "r2").await;
        let r3 = record_success(&db, "acct-a", "r3").await;
        let first = evaluate(&db, "acct-a", "dev-1", &r3).await;
        let id = first["suggestion"]["suggestionId"]
            .as_str()
            .expect("id")
            .to_string();
        let (status, body) = call(
            &db,
            Method::POST,
            &format!("/personal-assist/suggestions/{id}/feedback"),
            None,
            json!({ "action": "later" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "invalid_action");
        let (status, body) = call(
            &db,
            Method::POST,
            &format!("/personal-assist/suggestions/{id}/feedback"),
            None,
            json!({ "action": "dismiss" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let snoozed = body["preferences"]["snoozedUntilMs"]
            .as_i64()
            .expect("snooze");
        let dismissed = body["preferences"]["dismissedAtMs"].as_i64().expect("at");
        assert_eq!(
            snoozed - dismissed,
            af_desk_db::personal_assist::DISMISS_COOLDOWN_MS
        );
        let (status, body) = call(
            &db,
            Method::POST,
            &format!("/personal-assist/suggestions/{id}/feedback"),
            None,
            json!({ "action": "opt_out" }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "suggestion_closed");
        let r4 = record_success(&db, "acct-a", "r4").await;
        assert_eq!(
            evaluate(&db, "acct-a", "dev-1", &r4).await,
            json!({ "decision": "none", "reason": "cooldown" })
        );

        record_success(&db, "acct-c", "s1").await;
        record_success(&db, "acct-c", "s2").await;
        let s3 = record_success(&db, "acct-c", "s3").await;
        let card = evaluate(&db, "acct-c", "dev-1", &s3).await;
        let cid = card["suggestion"]["suggestionId"]
            .as_str()
            .expect("id")
            .to_string();
        let (status, body) = call_for(
            &db,
            (OWNER, "acct-c", "dev-1"),
            State::Available,
            Method::POST,
            &format!("/personal-assist/suggestions/{cid}/feedback"),
            None,
            json!({ "action": "opt_out" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["preferences"]["optedOut"], true);
        let s4 = record_success(&db, "acct-c", "s4").await;
        assert_eq!(
            evaluate(&db, "acct-c", "dev-1", &s4).await["reason"],
            "opted_out"
        );
        let (status, body) = call_for(
            &db,
            (OWNER, "acct-c", "dev-1"),
            State::Available,
            Method::GET,
            "/personal-assist/preferences",
            Some("accountId=acct-c"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["preferences"]["optedOut"], true);
        let (status, body) = call_for(
            &db,
            (OWNER, "acct-c", "dev-1"),
            State::Available,
            Method::POST,
            "/personal-assist/preferences/opt-in",
            None,
            json!({ "accountId": "acct-c" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["preferences"]["optedOut"], false);
    }

    #[tokio::test]
    async fn style_store_validates_and_revoke_deletes_everything() {
        let db = test_db();
        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "acct-a" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_request");
        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "acct-a", "text": "x".repeat(1001) }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "style_example_too_long");
        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "acct-a", "text": " \n\t " }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "style_example_empty");
        assert_eq!(
            row_count(&db, "personal_assist_style_examples", "acct-a"),
            0
        );
        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "acct-a", "text": "가".repeat(1000) }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let boundary_id = body["example"]["exampleId"]
            .as_str()
            .expect("id")
            .to_string();
        let (status, _) = call(
            &db,
            Method::DELETE,
            &format!("/personal-assist/style/examples/{boundary_id}"),
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let mut ids = Vec::new();
        for i in 0..10 {
            let (status, body) = call(
                &db,
                Method::POST,
                "/personal-assist/style/examples",
                None,
                json!({ "accountId": "acct-a", "text": format!("좋아요, 목요일 {i}시에 뵐게요!") }),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            ids.push(
                body["example"]["exampleId"]
                    .as_str()
                    .expect("id")
                    .to_string(),
            );
        }
        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "acct-a", "text": "eleventh" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "style_example_limit_reached");
        let (status, body) = call(
            &db,
            Method::DELETE,
            &format!("/personal-assist/style/examples/{}", ids[0]),
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = call(
            &db,
            Method::GET,
            "/personal-assist/style",
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["styleActive"], true);
        assert_eq!(body["examples"].as_array().map(Vec::len), Some(9));

        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/revoke",
            None,
            json!({ "accountId": "acct-a" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["deletedCount"], 9);
        assert_eq!(
            row_count(&db, "personal_assist_style_examples", "acct-a"),
            0
        );
        assert_eq!(
            db.personal_style_prompt_examples("acct-a").expect("prompt"),
            None
        );
        let (_, body) = call(
            &db,
            Method::GET,
            "/personal-assist/style",
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(body["styleActive"], false);
        assert_eq!(body["examples"], json!([]));
        let (status, body) = call(
            &db,
            Method::DELETE,
            &format!("/personal-assist/style/examples/{}", ids[1]),
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "style_example_not_found");
    }

    #[tokio::test]
    async fn real_http_router_returns_503_by_default_without_writing() {
        let root = TempRoot(std::env::temp_dir().join(format!(
            "af-pa-1082-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        )));
        let data_dir = root.0.join("data");
        for dir in ["home", "data", "discovery-home", "discovery-bin"] {
            std::fs::create_dir_all(root.0.join(dir)).expect("mkdir");
        }
        let config = crate::config::Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: REAL_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: root.0.join("home"),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-test".to_string(),
            instance_id: "pa-1082-inst".to_string(),
            attach_port: None,
            headless_host: true,
            host_mode: crate::config::HostMode::Normal,
            resume_cmd: None,
        };
        let server = crate::server::spawn_server_with_isolated_discovery(
            config,
            root.0.join("discovery-home"),
            root.0.join("discovery-bin"),
            true,
        )
        .await
        .expect("spawn server");
        let port = server.local_addr.port();
        let (status, snapshot) =
            real_request(port, &Method::GET, "/api/snapshot", &Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        assert_eq!(
            snapshot["capabilities"]["items"]["personal_assist.reply_style"],
            json!({ "state": "unavailable", "reason": "disabled" })
        );
        for (method, path, query, body) in every_route() {
            let uri = match query {
                Some(q) => format!("/api{path}?{q}"),
                None => format!("/api{path}"),
            };
            let (status, resp) = real_request(port, &method, &uri, &body).await;
            assert_eq!(
                status,
                StatusCode::SERVICE_UNAVAILABLE,
                "{method} {uri}: {resp}"
            );
            assert_eq!(resp["error"]["code"], "capability_unavailable", "{uri}");
            assert_eq!(
                resp["error"]["capability"], "personal_assist.reply_style",
                "{uri}"
            );
            assert_eq!(resp["error"]["reason"], "disabled", "{uri}");
        }
        server.shutdown().await;
        let db = DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("reopen db");
        assert_eq!(total_rows(&db), 0);
    }

    #[tokio::test]
    async fn session_scope_rejects_another_account_or_device_before_mutation() {
        let db = test_db();
        for (path, body, code) in [
            (
                "style/examples",
                json!({"accountId":"acct-b","text":"hello"}),
                "owner_required",
            ),
            (
                "suggestions/evaluate",
                json!({"accountId":"acct-a","deviceId":"dev-2","requestId":"r1"}),
                "device_mismatch",
            ),
            (
                "style/revoke",
                json!({"accountId":"acct-b"}),
                "owner_required",
            ),
        ] {
            let (status, resp) = call(
                &db,
                Method::POST,
                &format!("/personal-assist/{path}"),
                None,
                body,
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(resp["error"]["code"], code);
        }
        let (status, _) = call(
            &db,
            Method::GET,
            "/personal-assist/style",
            Some("accountId=acct-b"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(total_rows(&db), 0);
    }

    #[tokio::test]
    async fn every_route_rejects_non_owner_with_zero_mutations() {
        let db = test_db();
        for actor in ["mobile:readonly", "mobile:standard", "bot:b-1", "qa_node"] {
            for (method, path, query, body) in every_route() {
                let (status, resp) = call_as(
                    &db,
                    actor,
                    State::Available,
                    method.clone(),
                    path,
                    query,
                    body,
                )
                .await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{actor} {method} {path}");
                assert_eq!(resp["error"]["code"], "owner_required");
            }
        }
        assert_eq!(total_rows(&db), 0);
    }

    #[tokio::test]
    async fn malformed_or_unknown_field_bodies_return_400_without_writing() {
        let db = test_db();
        let cases = [
            (
                "/personal-assist/suggestions/evaluate",
                json!({ "accountId": "acct-a", "deviceId": 7, "requestId": "r1" }),
            ),
            (
                "/personal-assist/style/examples",
                json!({ "accountId": "acct-a", "text": "hi", "pinned": true }),
            ),
            (
                "/personal-assist/style/revoke",
                json!({ "accountId": "acct-a", "scope": "all" }),
            ),
            ("/personal-assist/preferences/opt-in", json!("acct-a")),
        ];
        for (path, body) in cases {
            let (status, resp) = call(&db, Method::POST, path, None, body.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {body}");
            assert_eq!(resp["error"]["code"], "invalid_request", "{path} {body}");
        }
        for (account, request, code) in [
            ("  ", "r1", "invalid_account_id"),
            ("acct-a", "r".repeat(129).as_str(), "invalid_request_id"),
        ] {
            let (status, resp) = call(
                &db,
                Method::POST,
                "/personal-assist/suggestions/evaluate",
                None,
                json!({"accountId": account, "requestId": request, "deviceId": "device"}),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(resp["error"]["code"], code);
        }
        assert_eq!(total_rows(&db), 0);
    }

    #[tokio::test]
    async fn retired_signal_intake_never_reads_body_or_grants_display_rights() {
        let db = test_db();
        for (state, actor, status) in [
            (
                State::Unavailable(Reason::Disabled),
                OWNER,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (State::Available, "mobile:standard", StatusCode::FORBIDDEN),
            (State::Available, OWNER, StatusCode::METHOD_NOT_ALLOWED),
        ] {
            for body in [
                b"{".as_slice(),
                b"",
                br#"{"taskKind":"personal_reply","outcome":"succeeded"}"#,
            ] {
                let req = PersonalAssistRequest {
                    db: &db,
                    actor,
                    raw_query: None,
                    body,
                    csp_host: None,
                    skip_csp: true,
                };
                let response = handle_with_state::<TestAccess>(
                    &Method::POST,
                    "/personal-assist/signals",
                    &req,
                    state,
                    None,
                )
                .await
                .unwrap();
                assert_eq!(response.status(), status);
            }
        }
        for id in ["r1", "r2", "r3"] {
            let (status, body) = call(
                &db, Method::POST, "/personal-assist/signals", None,
                json!({"accountId": "acct-a", "requestId": id, "taskKind": "personal_reply", "outcome": "succeeded"}),
            ).await;
            assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
            assert_eq!(body["error"]["code"], "method_not_allowed");
            assert_eq!(
                evaluate(&db, "acct-a", "dev-1", id).await["reason"],
                "unknown_request"
            );
        }
        assert_eq!(total_rows(&db), 0);
    }

    #[tokio::test]
    async fn style_example_control_chars_return_422_and_secrets_return_400_without_writing() {
        let db = test_db();
        for bad in [
            "\0hello".to_string(),
            "hi\0<hidden>".to_string(),
            format!("ring{}bell", '\u{0007}'),
            format!("csi{}seq", '\u{009B}'),
        ] {
            let (status, body) = call(
                &db,
                Method::POST,
                "/personal-assist/style/examples",
                None,
                json!({ "accountId": "acct-a", "text": bad }),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert_eq!(body["error"]["code"], "style_example_invalid_char");
        }
        for secret in [
            format!("토큰은 ghp_{} 이에요", "a".repeat(30)),
            format!("key AKIA{} 입니다", "A1".repeat(8)),
        ] {
            let (status, body) = call(
                &db,
                Method::POST,
                "/personal-assist/style/examples",
                None,
                json!({ "accountId": "acct-a", "text": secret }),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(body["error"]["code"], "secret_detected");
        }
        assert_eq!(total_rows(&db), 0);
        for ok in ["줄\n바꿈", "탭\t구분", "캐리지\r\n리턴"] {
            let (status, body) = call(
                &db,
                Method::POST,
                "/personal-assist/style/examples",
                None,
                json!({ "accountId": "acct-a", "text": ok }),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            assert_eq!(body["example"]["text"], ok);
        }
        assert_eq!(
            row_count(&db, "personal_assist_style_examples", "acct-a"),
            3
        );
    }

    #[tokio::test]
    async fn get_style_returns_trimmed_account_id() {
        let db = test_db();
        let (status, body) = call(
            &db,
            Method::POST,
            "/personal-assist/style/examples",
            None,
            json!({ "accountId": "  acct-a  ", "text": "좋아요!" }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["example"]["accountId"], "acct-a");
        let (status, body) = call(
            &db,
            Method::GET,
            "/personal-assist/style",
            Some("accountId=%20%20acct-a%20%20"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["accountId"], "acct-a");
        assert_eq!(body["styleActive"], true);
        assert_eq!(body["examples"].as_array().map(Vec::len), Some(1));
    }

    #[tokio::test]
    async fn feedback_on_expired_unshown_reservation_returns_410_and_keeps_cap_free() {
        let db = test_db();
        let past = now_ms() - af_desk_db::personal_assist::EXPOSURE_LEASE_MS - 60_000;
        for id in ["r1", "r2"] {
            record_success(&db, "acct-a", id).await;
        }
        let request = record_success(&db, "acct-a", "r3").await;
        let stale = match db
            .evaluate_and_claim_reply_style("acct-a", "dev-1", &request, now_ms())
            .expect("claim")
        {
            SuggestionDecision::Show { suggestion, .. } => suggestion,
            SuggestionDecision::Quiet { reason } => panic!("expected show, got {reason}"),
        };
        db.with_conn(|conn|{
            conn.execute("UPDATE personal_assist_exposures SET claimed_at_ms=?1,lease_expires_at_ms=?2 WHERE suggestion_id=?3",
                (past,past+af_desk_db::personal_assist::EXPOSURE_LEASE_MS,&stale.suggestion_id))?;
            Ok(())
        }).unwrap();
        for action in ["dismiss", "opt_out"] {
            let (status, body) = call(
                &db,
                Method::POST,
                &format!(
                    "/personal-assist/suggestions/{}/feedback",
                    stale.suggestion_id
                ),
                None,
                json!({ "action": action }),
            )
            .await;
            assert_eq!(status, StatusCode::GONE, "{body}");
            assert_eq!(body["error"]["code"], "suggestion_expired");
        }
        let (status, body) = call(
            &db,
            Method::GET,
            "/personal-assist/preferences",
            Some("accountId=acct-a"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["preferences"]["optedOut"], false);
        assert_eq!(body["preferences"]["snoozedUntilMs"], Value::Null);
        let r4 = record_success(&db, "acct-a", "r4").await;
        let next = evaluate(&db, "acct-a", "dev-1", &r4).await;
        assert_eq!(next["decision"], "show", "{next}");
    }
}
