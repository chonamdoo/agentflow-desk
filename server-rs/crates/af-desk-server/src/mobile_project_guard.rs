use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use af_desk_db::conversation_recall::ERR_CROSS_SCOPE_RECALL_FORBIDDEN;
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use http::request::Parts;
use http::{Method, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use serde_json::Value;

use crate::approved_recall::{
    RecallProjectScope, RecallScope, recall_scope_for_bearer, recall_scope_unverified,
};
use crate::auth::try_decode_uri_component;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::VerifiedMobileSession;
use crate::http_primitives::run_db;
use crate::http1::{BoxBody, boxed_response};
use crate::mobile_project_scope::{
    Binding, ForeignOwners, MobileReadScopePolicy, bot_binding, classify_mobile_read_route,
    project_binding, room_binding, session_binding,
};
use crate::mobile_project_writes::{
    Refusal, WriteCheck, foreign_write_refusal, is_fixed_path_word,
};
pub use crate::recall_scope::REQUEST_SCOPE;
use crate::routes_wave0::json_error_opts;

pub use crate::recall_scope::read_scope;

pub async fn with_request_scope<F: Future>(scope: RecallProjectScope, work: F) -> F::Output {
    REQUEST_SCOPE.scope(scope, work).await
}

pub fn mobile_session_scope(
    actor: &str,
    bearer: Option<&str>,
    verify: impl Fn(&str) -> Option<VerifiedMobileSession>,
) -> RecallScope {
    if !actor.starts_with("mobile:") {
        return Ok(RecallProjectScope::Unrestricted);
    }
    recall_scope_for_bearer(actor, bearer, verify)
}

pub fn ingress_session_scope(
    ingress_mode: &crate::auth::IngressMode,
    actor: &str,
    bearer: Option<&str>,
    verify: impl Fn(&str) -> Option<VerifiedMobileSession>,
) -> RecallScope {
    if let crate::auth::IngressMode::EncryptedRemote { session } = ingress_mode {
        return Ok(session.recall_project_scope());
    }
    mobile_session_scope(actor, bearer, verify)
}

pub fn actor_read_scope(actor: &str) -> RecallProjectScope {
    read_scope(&mobile_session_scope(actor, None, |_| None))
}

pub trait DeviceTokens: Sync {
    fn verify_cds_token(&self, token: &str) -> Option<VerifiedMobileSession>;
}

pub struct GuardedRequest<'a> {
    pub parts: &'a Parts,
    pub path: &'a str,
    pub body: &'a Bytes,
    pub ingress_mode: &'a crate::auth::IngressMode,
    pub actor: &'a str,
    pub handler_bearer: Option<&'a str>,
    pub db: Option<&'a Arc<DeskDb>>,
    pub b2: &'a dyn DeviceTokens,
    pub data_dir: Option<&'a Path>,
    pub starts_held: bool,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

impl GuardedRequest<'_> {
    fn deny(&self, refusal: &Refusal) -> Box<Response<Full<Bytes>>> {
        Box::new(json_error_opts(
            refusal.status,
            refusal.code,
            &refusal.message,
            self.csp_host,
            self.skip_csp,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authorized {
    pub scope: RecallProjectScope,
    pub strip_foreign_items: bool,
    missing: Option<Refusal>,
}

impl Authorized {
    pub fn missing_answer(
        &self,
        csp_host: Option<&str>,
        skip_csp: bool,
    ) -> Option<Response<Full<Bytes>>> {
        self.missing.as_ref().map(|refusal| {
            json_error_opts(
                refusal.status,
                refusal.code,
                &refusal.message,
                csp_host,
                skip_csp,
            )
        })
    }
}

fn pass(
    scope: RecallProjectScope,
    strip_foreign_items: bool,
) -> Result<Authorized, Box<Response<Full<Bytes>>>> {
    Ok(Authorized {
        scope,
        strip_foreign_items,
        missing: None,
    })
}

pub fn is_project_scoped(
    parts: &Parts,
    ingress_mode: &crate::auth::IngressMode,
    actor: &str,
    b2: &dyn DeviceTokens,
) -> bool {
    let presented = crate::auth::presented_bearer(parts);
    ingress_session_scope(ingress_mode, actor, presented.as_deref(), |token| {
        b2.verify_cds_token(token)
    })
    .is_ok_and(|scope| scope.is_restricted())
}

pub async fn authorize(req: GuardedRequest<'_>) -> Result<Authorized, Box<Response<Full<Bytes>>>> {
    let is_encrypted_remote = matches!(
        req.ingress_mode,
        crate::auth::IngressMode::EncryptedRemote { .. }
    );
    let presented = crate::auth::presented_bearer(req.parts);
    let scope = ingress_session_scope(req.ingress_mode, req.actor, presented.as_deref(), |token| {
        req.b2.verify_cds_token(token)
    })
    .and_then(|scope| {
        if !is_encrypted_remote
            && scope.is_restricted()
            && presented.as_deref() != req.handler_bearer
        {
            recall_scope_unverified()
        } else {
            Ok(scope)
        }
    })
    .map_err(|err| Box::new(err.into_response(req.csp_host, req.skip_csp)))?;
    if !scope.is_restricted() || !req.path.starts_with("/api/") {
        return pass(scope, false);
    }
    if let crate::auth::IngressMode::EncryptedRemote { session } = req.ingress_mode
        && ((session.permission_scope() == crate::encrypted_remote_ingress::REMOTE_SCOPE_QA_NODE
            && req.path.starts_with("/api/qa-node/"))
            || (session.permission_scope()
                == crate::encrypted_remote_ingress::REMOTE_SCOPE_WORKER_BUILD
                && req.path.starts_with("/api/workers/"))
            || (session.permission_scope()
                == crate::encrypted_remote_ingress::REMOTE_SCOPE_CLOUD_WEB_CHECK
                && req.path.starts_with("/api/cloud-web/")))
    {
        return pass(scope, false);
    }
    let is_read = matches!(req.parts.method, Method::GET | Method::HEAD);
    if !is_read
        && let crate::auth::IngressMode::EncryptedRemote { session } = req.ingress_mode
        && let Err(err) = crate::encrypted_remote_ingress::enforce_body_project_scope_for_request(
            session,
            &req.parts.method,
            req.path,
            req.parts.headers.get(http::header::CONTENT_TYPE),
            req.body,
        )
    {
        return Err(Box::new(err.into_response(req.skip_csp)));
    }
    let policy = classify_mobile_read_route(req.path).map(|entry| entry.policy);
    let denied = (!is_read
        && crate::mobile_project_writes::is_denied_when_project_scoped(
            &req.parts.method,
            req.path,
        ))
        || match policy {
            Some(MobileReadScopePolicy::DeniedWhenProjectScoped) => {
                is_read || !req.path.starts_with("/api/af/")
            }
            Some(MobileReadScopePolicy::DeniedForMobile) | None => is_read,
            Some(_) => false,
        };
    if denied {
        return Err(req.deny(&Refusal {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: "This endpoint is not permitted for a project-scoped mobile session."
                .to_string(),
        }));
    }
    if handler_refuses_every_restricted_phone(&req) {
        return pass(scope, false);
    }
    let (mut authorized, path_missing) = authorize_resource(&req, scope, policy, is_read).await?;
    if !is_read
        && let Some(missing) =
            refuse_foreign_write(&req, &authorized.scope, path_missing.as_ref()).await?
        && authorized.missing.is_none()
    {
        authorized.missing = Some(missing);
    }
    Ok(authorized)
}

fn handler_refuses_every_restricted_phone(req: &GuardedRequest<'_>) -> bool {
    req.parts.method == Method::POST
        && matches!(
            req.path,
            "/api/projects" | "/api/projects/clone" | "/api/projects/empty"
        )
}
fn query_values_json(raw_query: Option<&str>) -> Value {
    let mut map = serde_json::Map::new();
    let Some(q) = raw_query else {
        return Value::Object(map);
    };
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        let key = k.into_owned();
        let val = Value::String(v.into_owned());
        match map.get_mut(&key) {
            Some(Value::Array(items)) => items.push(val),
            Some(existing) => {
                let prev = std::mem::replace(existing, Value::Null);
                *existing = Value::Array(vec![prev, val]);
            }
            None => {
                map.insert(key, val);
            }
        }
    }
    Value::Object(map)
}

async fn refuse_foreign_write(
    req: &GuardedRequest<'_>,
    scope: &RecallProjectScope,
    path_missing: Option<&Refusal>,
) -> Result<Option<Refusal>, Box<Response<Full<Bytes>>>> {
    let Some(db) = req.db else {
        return Ok(None);
    };
    let starts_held = req.starts_held;
    let quote_scope = scope.clone();
    let method = req.parts.method.clone();
    let (scope, path, body) = (scope.clone(), req.path.to_string(), req.body.clone());
    let query = query_values_json(req.parts.uri.query());
    let check = run_db(db, move |db| {
        foreign_write_refusal(db, &scope, &method, &path, query, &body, starts_held)
    })
    .await;
    match check {
        Ok(WriteCheck::Allowed) => Ok(None),
        Ok(WriteCheck::Missing(refusal)) => Ok(Some(refusal)),
        Ok(WriteCheck::Refused(refusal)) => Err(req.deny(path_missing.unwrap_or(&refusal))),
        Ok(WriteCheck::QuotedCreate {
            project_id,
            refusal,
        }) => Err(quote_gate_answer(req, db, quote_scope, project_id)
            .await
            .unwrap_or_else(|| req.deny(&refusal))),
        Err(_) => Err(req.deny(&scope_unknown())),
    }
}

async fn quote_gate_answer(
    req: &GuardedRequest<'_>,
    db: &Arc<DeskDb>,
    scope: RecallProjectScope,
    project_id: String,
) -> Option<Box<Response<Full<Bytes>>>> {
    let data_dir = req.data_dir?.to_path_buf();
    let actor = req.actor.to_string();
    let mut body = serde_json::from_slice::<Value>(req.body).ok()?;
    let answer = run_db(db, move |db| {
        Ok(
            crate::conversation_recall::validate_and_prepare_session_create_quotes_on_db(
                db,
                &data_dir,
                &actor,
                &scope,
                Some(&project_id),
                true,
                &mut body,
            )
            .err(),
        )
    })
    .await
    .ok()??;
    Some(Box::new(answer.into_response(req.csp_host, req.skip_csp)))
}

fn scope_unknown() -> Refusal {
    Refusal {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "internal_error",
        message: "The project scope of this request could not be checked.".to_string(),
    }
}

async fn authorize_resource(
    req: &GuardedRequest<'_>,
    scope: RecallProjectScope,
    policy: Option<MobileReadScopePolicy>,
    is_read: bool,
) -> Result<(Authorized, Option<Refusal>), Box<Response<Full<Bytes>>>> {
    let must_be_visible = policy == Some(MobileReadScopePolicy::ProjectScopedResource);
    if (is_read && !must_be_visible) || (!is_read && handler_checks_write_scope(req.path)) {
        return pass(scope, is_orchestrator_path(req.path)).map(|auth| (auth, None));
    }
    let Some(resource) = BoundResource::from_path(req.path) else {
        return pass(scope, is_orchestrator_path(req.path)).map(|auth| (auth, None));
    };
    let is_shared = matches!(resource, BoundResource::Bot(_) | BoundResource::Room(_));
    let quote_gated = is_quote_gated_path(req.path, is_read);
    let answers_missing = !is_fixed_path_word(resource.id()) && !is_session_git_path(req.path);
    let refusal = if quote_gated {
        Refusal {
            status: StatusCode::FORBIDDEN,
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            message: "This session is not permitted to access this conversation.".to_string(),
        }
    } else if !is_read && is_session_git_path(req.path) {
        Refusal::project_forbidden()
    } else {
        resource.not_found()
    };
    let Some(db) = req.db else {
        return Err(req.deny(&refusal));
    };
    let check_scope = scope.clone();
    let binding = run_db(db, move |db| {
        resource.binding(db, &Registry::aliases(db)?, &check_scope)
    })
    .await;
    match binding {
        Ok(Binding::Visible) => pass(scope, is_shared).map(|auth| (auth, None)),
        Ok(Binding::Projectless) => pass(scope, true).map(|auth| (auth, None)),
        Ok(Binding::Missing) if !is_read && !quote_gated => {
            let override_refusal = (!is_static_bot_write_route(&req.parts.method, req.path))
                .then_some(refusal.clone());
            Ok((
                Authorized {
                    scope,
                    strip_foreign_items: false,
                    missing: answers_missing.then_some(refusal),
                },
                override_refusal,
            ))
        }
        Ok(_) => Err(req.deny(&refusal)),
        Err(_) => Err(req.deny(&scope_unknown())),
    }
}

fn is_static_bot_write_route(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    matches!(
        (method, parts.as_slice()),
        (&Method::POST, ["", "api", "bots", "watches"])
            | (
                &Method::POST,
                [
                    "",
                    "api",
                    "bots",
                    "tickets",
                    "issue" | "dispatch" | "biometric-challenge",
                ],
            )
            | (&Method::PUT, ["", "api", "bots", "provider-bindings", _])
            | (
                &Method::POST,
                ["", "api", "bots", "provider-bindings", _, "preview"]
            )
    )
}

fn is_session_git_path(path: &str) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "api", "sessions", _, "git", "commit" | "push"]
    )
}

fn handler_checks_write_scope(path: &str) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "api", "sessions", _, "switch-account"]
            | ["", "api", "sessions", _, "secret-requests", _, "answer"]
            | ["", "api", "bots", _, "result-checklists", ..]
    )
}

fn is_orchestrator_path(path: &str) -> bool {
    path.strip_prefix("/api/orchestration/orchestrator")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub async fn strip_foreign_items(
    db: Option<&Arc<DeskDb>>,
    scope: RecallProjectScope,
    response: Response<BoxBody>,
) -> Result<Response<BoxBody>, std::io::Error> {
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    let (true, true, Some(db)) = (is_json, response.status().is_success(), db) else {
        return Ok(response);
    };
    let (mut parts, body) = response.into_parts();
    let raw = body
        .collect()
        .await
        .map_err(std::io::Error::other)?
        .to_bytes();
    let filtered = run_db(db, move |db| {
        let Ok(mut body) = serde_json::from_slice::<Value>(&raw) else {
            return Ok(raw);
        };
        let aliases = Registry::aliases(db)?;
        ForeignOwners::new(db, &aliases, &scope).strip_response(&mut body)?;
        Ok(Bytes::from(body.to_string()))
    })
    .await
    .map_err(|_| std::io::Error::other("The project scope of this response is unknown"))?;
    parts.headers.remove(CONTENT_LENGTH);
    Ok(boxed_response(Response::from_parts(
        parts,
        Full::new(filtered),
    )))
}

fn is_quote_gated_path(path: &str, is_read: bool) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    match parts.as_slice() {
        ["", "api", "sessions", _, "items", _, "source"] => true,
        ["", "api", "sessions", _, "messages" | "steer"] => !is_read,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundResource {
    Project(String),
    Session(String),
    Bot(String),
    Room(String),
}

impl BoundResource {
    fn from_path(path: &str) -> Option<Self> {
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        match parts.as_slice() {
            ["", "api", "projects", _, "materials" | "starter-issues", ..] => None,
            ["", "api", "projects", id, ..]
            | ["", "api", "orchestration", "projects", id, ..]
            | ["", "api", "usage", "projects", id] => Some(Self::Project((*id).to_string())),
            ["", "api", "usage", "sessions", key] => Some(match key.split_once(':') {
                Some(("bot", id)) => Self::Bot(id.to_string()),
                Some(("room", id)) => Self::Room(id.to_string()),
                _ => Self::Session((*key).to_string()),
            }),
            ["", "api", "sessions", id, ..] => Some(Self::Session((*id).to_string())),
            ["", "api", "rooms", id, ..] | ["", "api", "bots", "rooms", id, ..] => {
                Some(Self::Room((*id).to_string()))
            }
            [
                "",
                "api",
                "bots",
                "rooms" | "workflows" | "tool-output" | "approvals",
                ..,
            ] => None,
            ["", "api", "bots", "knowledge-folders"]
            | ["", "api", "bots", "knowledge-folders", _]
            | ["", "api", "bots", "knowledge-folders", _, "bindings"]
            | ["", "api", "bots", "knowledge-folders", _, "bindings", _] => None,
            ["", "api", "bots", id, ..] | ["", "api", "ag-ui" | "connectors", "bots", id, ..] => {
                Some(Self::Bot((*id).to_string()))
            }
            _ => None,
        }
    }

    fn id(&self) -> &str {
        let (Self::Project(id) | Self::Session(id) | Self::Bot(id) | Self::Room(id)) = self;
        id
    }

    pub fn not_found(&self) -> Refusal {
        let (code, message) = match self {
            Self::Project(id) => ("project_not_found", format!("No project {id}")),
            Self::Session(id) => ("session_not_found", format!("No such session {id}")),
            Self::Bot(id) => ("bot_not_found", format!("Bot {id} not found")),
            Self::Room(id) => ("room_not_found", format!("No room {id}")),
        };
        Refusal::missing(code, message)
    }

    pub(crate) fn binding(
        &self,
        db: &DeskDb,
        aliases: &Registry,
        scope: &RecallProjectScope,
    ) -> Result<Binding, DbError> {
        let raw = self.id();
        let decoded = try_decode_uri_component(raw);
        let mut binding = self.binding_of(db, aliases, scope, raw)?;
        if decoded != *raw {
            binding = binding.or(self.binding_of(db, aliases, scope, &decoded)?);
        }
        let trimmed = decoded.trim();
        if !trimmed.is_empty() && trimmed != raw && trimmed != decoded {
            binding = binding.or(self.binding_of(db, aliases, scope, trimmed)?);
        }
        Ok(binding)
    }

    fn binding_of(
        &self,
        db: &DeskDb,
        aliases: &Registry,
        scope: &RecallProjectScope,
        id: &str,
    ) -> Result<Binding, DbError> {
        match self {
            Self::Project(_) => project_binding(db, aliases, scope, id),
            Self::Session(_) => session_binding(db, aliases, scope, id),
            Self::Bot(_) => bot_binding(db, aliases, scope, id),
            Self::Room(_) => room_binding(db, aliases, scope, id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bound_resource_covers_every_project_scoped_id_path() {
        let project = |id: &str| Some(BoundResource::Project(id.to_string()));
        let session = |id: &str| Some(BoundResource::Session(id.to_string()));
        let bot = |id: &str| Some(BoundResource::Bot(id.to_string()));
        let room = |id: &str| Some(BoundResource::Room(id.to_string()));
        for (path, expected) in [
            ("/api/projects/p1", project("p1")),
            ("/api/projects/p1/checks", project("p1")),
            ("/api/projects/p1/materials", None),
            ("/api/projects/p1/starter-issues", None),
            ("/api/orchestration/projects/p1/pm", project("p1")),
            ("/api/usage/projects/p1", project("p1")),
            ("/api/usage/sessions/s1", session("s1")),
            ("/api/usage/sessions/bot:b1", bot("b1")),
            ("/api/usage/sessions/room:r1", room("r1")),
            ("/api/sessions/s1", session("s1")),
            ("/api/sessions/s1/limit-resume/cancel", session("s1")),
            ("/api/sessions/s1/limit-resume/change", session("s1")),
            ("/api/sessions/s1/items/i1/source", session("s1")),
            ("/api/rooms/r1", room("r1")),
            ("/api/bots/rooms/r1/summary", room("r1")),
            ("/api/bots/rooms", None),
            ("/api/bots/workflows/w1", None),
            ("/api/bots/tool-output/t1", None),
            ("/api/bots/b1", bot("b1")),
            ("/api/bots/b1/memory", bot("b1")),
            ("/api/ag-ui/bots/b1/stream", bot("b1")),
            ("/api/connectors/bots/b1/bindings", bot("b1")),
            ("/api/inbox/i1", None),
        ] {
            assert_eq!(BoundResource::from_path(path), expected, "{path}");
        }
    }

    #[test]
    fn quote_gated_paths_keep_the_cross_scope_denial() {
        for (path, is_read, expected) in [
            ("/api/sessions/s1/items/i1/source", true, true),
            ("/api/sessions/s1/messages", false, true),
            ("/api/sessions/s1/steer", false, true),
            ("/api/sessions/s1/messages", true, false),
            ("/api/sessions/s1", false, false),
            ("/api/sessions/s1/items/i1/output", true, false),
        ] {
            assert_eq!(is_quote_gated_path(path, is_read), expected, "{path}");
        }
    }

    #[test]
    fn only_session_commits_and_pushes_answer_project_forbidden() {
        for (path, expected) in [
            ("/api/sessions/s1/git/commit", true),
            ("/api/sessions/s1/git/push", true),
            ("/api/sessions/s1/git/status", false),
            ("/api/sessions/s1", false),
        ] {
            assert_eq!(is_session_git_path(path), expected, "{path}");
        }
    }

    #[test]
    fn only_routes_with_their_own_project_check_skip_the_write_guard() {
        for (path, expected) in [
            ("/api/sessions/s1/switch-account", true),
            ("/api/bots/b1/result-checklists/k1/items/i1", true),
            ("/api/sessions/s1", false),
            ("/api/sessions/s1/limit-resume/cancel", false),
            ("/api/sessions/s1/limit-resume/change", false),
            ("/api/sessions/s1/messages", false),
            ("/api/bots/b1", false),
            ("/api/projects/p1", false),
        ] {
            assert_eq!(handler_checks_write_scope(path), expected, "{path}");
        }
    }

    #[test]
    fn read_scope_without_a_verified_request_shows_nothing() {
        let scope = read_scope(&recall_scope_unverified());
        assert!(scope.is_restricted());
        assert!(!scope.allows(Some("proj-any"), &Registry::default()));
        assert!(!scope.allows(None, &Registry::default()));
    }

    #[test]
    fn bound_resource_trims_padded_project_ids_before_binding_lookup() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("in-memory db");
        let root = std::env::temp_dir().join(format!("af-bound-trim-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        std::fs::create_dir_all(&dir_a).expect("mkdir alpha");
        std::fs::create_dir_all(&dir_b).expect("mkdir bravo");
        db.create_project(&json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        let aliases = Registry::aliases(&db).expect("aliases");
        let scope = RecallProjectScope::from_allowed(Some(vec!["proj-alpha".to_string()]));
        for foreign in [
            "proj-bravo",
            "proj-bravo ",
            "proj-bravo%20",
            "%20proj-bravo%20",
        ] {
            assert_eq!(
                BoundResource::Project(foreign.to_string())
                    .binding(&db, &aliases, &scope)
                    .expect("binding"),
                Binding::Foreign,
                "{foreign}"
            );
        }
        for allowed in ["proj-alpha", "proj-alpha ", "proj-alpha%20"] {
            assert_eq!(
                BoundResource::Project(allowed.to_string())
                    .binding(&db, &aliases, &scope)
                    .expect("binding"),
                Binding::Visible,
                "{allowed}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    struct StubDeviceTokens {
        allowed: Vec<String>,
    }

    impl DeviceTokens for StubDeviceTokens {
        fn verify_cds_token(&self, token: &str) -> Option<VerifiedMobileSession> {
            (token == "cds_scoped").then(|| VerifiedMobileSession {
                session_id: "dev-1".to_string(),
                label: "Phone".to_string(),
                scope: crate::http_primitives::SCOPE_MOBILE_STANDARD.to_string(),
                bound_host: "127.0.0.1:0".to_string(),
                node_id: None,
                allowed_project_ids: self.allowed.clone(),
                project_scope_restricted: true,
                allowed_platforms: Vec::new(),
            })
        }
    }

    #[tokio::test]
    async fn authorize_refuses_foreign_and_missing_query_project_ids_identically() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("in-memory db"),
        );
        let root = std::env::temp_dir().join(format!("af-query-oracle-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        std::fs::create_dir_all(&dir_a).expect("mkdir alpha");
        std::fs::create_dir_all(&dir_b).expect("mkdir bravo");
        db.create_project(&json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        let tokens = StubDeviceTokens {
            allowed: vec!["proj-alpha".to_string()],
        };
        let empty = Bytes::new();
        let run_req = |method: Method, uri: &'static str, path: &'static str| {
            let db = Arc::clone(&db);
            let tokens = &tokens;
            let empty = &empty;
            async move {
                let (parts, ()) = http::Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(http::header::AUTHORIZATION, "Bearer cds_scoped")
                    .body(())
                    .expect("request")
                    .into_parts();
                authorize(GuardedRequest {
                    parts: &parts,
                    path,
                    body: empty,
                    ingress_mode: &crate::auth::IngressMode::Local,
                    actor: "mobile:standard",
                    handler_bearer: Some("cds_scoped"),
                    db: Some(&db),
                    b2: tokens,
                    data_dir: None,
                    starts_held: false,
                    csp_host: None,
                    skip_csp: true,
                })
                .await
            }
        };

        let parse_err = |res: Result<Authorized, Box<Response<Full<Bytes>>>>| async {
            let resp = res.expect_err("expected refusal");
            let status = resp.status();
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let body: Value = serde_json::from_slice(&bytes).expect("json");
            (status, body)
        };

        let (foreign_st, foreign_body) = parse_err(
            run_req(
                Method::POST,
                "/api/sessions?projectId=proj-bravo",
                "/api/sessions",
            )
            .await,
        )
        .await;
        let (missing_st, missing_body) = parse_err(
            run_req(
                Method::POST,
                "/api/sessions?projectId=proj-nonexistent",
                "/api/sessions",
            )
            .await,
        )
        .await;
        assert_eq!(foreign_st, StatusCode::NOT_FOUND);
        assert_eq!(foreign_st, missing_st);
        assert_eq!(foreign_body["error"]["code"], "project_not_found");
        assert_eq!(foreign_body["error"]["code"], missing_body["error"]["code"]);
        assert_eq!(
            foreign_body["error"]["message"]
                .as_str()
                .expect("msg")
                .replace("proj-bravo", "<id>"),
            missing_body["error"]["message"]
                .as_str()
                .expect("msg")
                .replace("proj-nonexistent", "<id>")
        );

        let (polluted_st, polluted_body) = parse_err(
            run_req(
                Method::POST,
                "/api/sessions?projectId=proj-bravo&projectId=proj-alpha",
                "/api/sessions",
            )
            .await,
        )
        .await;
        assert_eq!(polluted_st, StatusCode::NOT_FOUND);
        assert_eq!(polluted_body["error"]["code"], "project_not_found");

        assert!(
            run_req(
                Method::POST,
                "/api/sessions?projectId=proj-alpha",
                "/api/sessions",
            )
            .await
            .is_ok()
        );

        let (read_foreign_st, read_foreign_body) = parse_err(
            run_req(
                Method::GET,
                "/api/projects/proj-bravo",
                "/api/projects/proj-bravo",
            )
            .await,
        )
        .await;
        let (read_missing_st, read_missing_body) = parse_err(
            run_req(
                Method::GET,
                "/api/projects/proj-nonexistent",
                "/api/projects/proj-nonexistent",
            )
            .await,
        )
        .await;
        assert_eq!(read_foreign_st, StatusCode::NOT_FOUND);
        assert_eq!(read_foreign_st, read_missing_st);
        assert_eq!(read_foreign_body["error"]["code"], "project_not_found");
        assert_eq!(
            read_foreign_body["error"]["code"],
            read_missing_body["error"]["code"]
        );
        assert!(
            run_req(
                Method::GET,
                "/api/projects/proj-alpha",
                "/api/projects/proj-alpha"
            )
            .await
            .is_ok()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn authorize_keeps_path_and_body_bytes_identical_against_query_and_body_oracles() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("in-memory db"),
        );
        let root = std::env::temp_dir().join(format!("af-path-oracle-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        let dir_probe = root.join("probe");
        let dir_board = root.join("board");
        for dir in [&dir_a, &dir_b, &dir_probe, &dir_board] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        db.create_project(&json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        let tokens = StubDeviceTokens {
            allowed: vec!["proj-alpha".to_string()],
        };
        let send_post = |uri: &'static str, path: &'static str, body: &'static [u8]| {
            let db = Arc::clone(&db);
            let tokens = &tokens;
            let body_bytes = Bytes::from_static(body);
            async move {
                let (parts, ()) = http::Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(http::header::AUTHORIZATION, "Bearer cds_scoped")
                    .body(())
                    .expect("request")
                    .into_parts();
                let resp = authorize(GuardedRequest {
                    parts: &parts,
                    path,
                    body: &body_bytes,
                    ingress_mode: &crate::auth::IngressMode::Local,
                    actor: "mobile:standard",
                    handler_bearer: Some("cds_scoped"),
                    db: Some(&db),
                    b2: tokens,
                    data_dir: None,
                    starts_held: false,
                    csp_host: None,
                    skip_csp: true,
                })
                .await
                .expect_err("expected refusal");
                let status = resp.status();
                let raw = resp.into_body().collect().await.expect("body").to_bytes();
                (status, raw)
            }
        };

        let body_zzz: &[u8] = br#"{"projectId":"zzz"}"#;
        let empty: &[u8] = b"";
        let miss_proj_q = send_post(
            "/api/projects/probe-proj/github/sync?projectId=zzz",
            "/api/projects/probe-proj/github/sync",
            empty,
        )
        .await;
        let miss_proj_b = send_post(
            "/api/projects/probe-proj/github/sync",
            "/api/projects/probe-proj/github/sync",
            body_zzz,
        )
        .await;
        let miss_auto_q = send_post(
            "/api/automations/probe-auto/run?projectId=zzz",
            "/api/automations/probe-auto/run",
            empty,
        )
        .await;
        let miss_board_proj_q = send_post(
            "/api/projects/board/github/sync?projectId=zzz",
            "/api/projects/board/github/sync",
            empty,
        )
        .await;
        let miss_board_proj_b = send_post(
            "/api/projects/board/github/sync",
            "/api/projects/board/github/sync",
            body_zzz,
        )
        .await;
        let miss_board_auto_q = send_post(
            "/api/automations/board/run?projectId=zzz",
            "/api/automations/board/run",
            empty,
        )
        .await;

        db.create_project(&json!({"id": "probe-proj", "name": "Probe", "path": dir_probe}))
            .expect("create probe-proj");
        db.create_project(&json!({"id": "board", "name": "Board", "path": dir_board}))
            .expect("create board project");
        for auto_id in ["probe-auto", "board"] {
            db.create_automation(&json!({
                "id": auto_id,
                "name": auto_id,
                "target": { "type": "project", "projectId": "proj-bravo" }
            }))
            .expect("create foreign automation");
        }

        let foreign_proj_q = send_post(
            "/api/projects/probe-proj/github/sync?projectId=zzz",
            "/api/projects/probe-proj/github/sync",
            empty,
        )
        .await;
        let foreign_proj_b = send_post(
            "/api/projects/probe-proj/github/sync",
            "/api/projects/probe-proj/github/sync",
            body_zzz,
        )
        .await;
        let foreign_auto_q = send_post(
            "/api/automations/probe-auto/run?projectId=zzz",
            "/api/automations/probe-auto/run",
            empty,
        )
        .await;
        let foreign_board_proj_q = send_post(
            "/api/projects/board/github/sync?projectId=zzz",
            "/api/projects/board/github/sync",
            empty,
        )
        .await;
        let foreign_board_proj_b = send_post(
            "/api/projects/board/github/sync",
            "/api/projects/board/github/sync",
            body_zzz,
        )
        .await;
        let foreign_board_auto_q = send_post(
            "/api/automations/board/run?projectId=zzz",
            "/api/automations/board/run",
            empty,
        )
        .await;

        for (label, missing, foreign, expected_id) in [
            ("project query", miss_proj_q, foreign_proj_q, "probe-proj"),
            ("project body", miss_proj_b, foreign_proj_b, "probe-proj"),
            (
                "automation query",
                miss_auto_q,
                foreign_auto_q,
                "probe-auto",
            ),
            (
                "board project query",
                miss_board_proj_q,
                foreign_board_proj_q,
                "board",
            ),
            (
                "board project body",
                miss_board_proj_b,
                foreign_board_proj_b,
                "board",
            ),
            (
                "board automation query",
                miss_board_auto_q,
                foreign_board_auto_q,
                "board",
            ),
        ] {
            assert_eq!(missing.0, StatusCode::NOT_FOUND, "{label}");
            assert_eq!(missing.0, foreign.0, "{label}");
            assert_eq!(missing.1, foreign.1, "{label}");
            let text = std::str::from_utf8(&missing.1).expect("utf8");
            assert!(text.contains(expected_id), "{label}: {text}");
            assert!(!text.contains("zzz"), "{label}: {text}");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn foreign_resources_named_like_static_words_stay_blocked() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("in-memory db"),
        );
        let root = std::env::temp_dir().join(format!("af-static-word-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        std::fs::create_dir_all(&dir_a).expect("mkdir alpha");
        std::fs::create_dir_all(&dir_b).expect("mkdir bravo");
        db.create_project(&json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        db.create_automation(&json!({
            "id": "events",
            "name": "events",
            "target": { "type": "project", "projectId": "proj-bravo" }
        }))
        .expect("create events automation");
        for bot_id in ["watches", "provider-bindings"] {
            db.create_bot_with_actor(
                &json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": bot_id,
                    "projectId": "proj-bravo"
                }),
                "desktop_owner:local-human",
            )
            .expect("create foreign bot");
        }
        let tokens = StubDeviceTokens {
            allowed: vec!["proj-alpha".to_string()],
        };
        let empty = Bytes::new();
        for (method, path, expected_code) in [
            (
                Method::DELETE,
                "/api/automations/events",
                "automation_not_found",
            ),
            (Method::GET, "/api/bots/watches/memory", "bot_not_found"),
            (
                Method::GET,
                "/api/bots/provider-bindings/memory",
                "bot_not_found",
            ),
        ] {
            let (parts, ()) = http::Request::builder()
                .method(method)
                .uri(path)
                .header(http::header::AUTHORIZATION, "Bearer cds_scoped")
                .body(())
                .expect("request")
                .into_parts();
            let resp = authorize(GuardedRequest {
                parts: &parts,
                path,
                body: &empty,
                ingress_mode: &crate::auth::IngressMode::Local,
                actor: "mobile:standard",
                handler_bearer: Some("cds_scoped"),
                db: Some(&db),
                b2: &tokens,
                data_dir: None,
                starts_held: false,
                csp_host: None,
                skip_csp: true,
            })
            .await
            .expect_err("foreign resource named like static word must be denied");
            assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{path}");
            let raw = resp.into_body().collect().await.expect("body").to_bytes();
            let parsed: Value = serde_json::from_slice(&raw).expect("json");
            assert_eq!(parsed["error"]["code"], expected_code, "{path}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn tickets_issue_returns_byte_identical_approval_not_found_for_foreign_and_missing() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("in-memory db"),
        );
        let root = std::env::temp_dir().join(format!("af-ticket-oracle-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        std::fs::create_dir_all(&dir_a).expect("mkdir alpha");
        std::fs::create_dir_all(&dir_b).expect("mkdir bravo");
        db.create_project(&json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        db.create_bot_with_actor(
            &json!({
                "botId": "bot-bravo",
                "slug": "bot-bravo",
                "displayName": "bot-bravo",
                "projectId": "proj-bravo"
            }),
            "desktop_owner:local-human",
        )
        .expect("create bravo bot");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
                 reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
                 VALUES ('approval-bravo', 'bot-bravo', 'run-1', 'act-1', 'write_external', 0, 1, \
                 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1, 'pending', 1, 9999999999999)",
                [],
            )?;
            Ok(())
        })
        .expect("seed foreign approval");
        let tokens = StubDeviceTokens {
            allowed: vec!["proj-alpha".to_string()],
        };
        let call = |approval_id: &str, starts_held: bool| {
            let db = Arc::clone(&db);
            let tokens = &tokens;
            let body = Bytes::from(json!({ "approvalId": approval_id }).to_string());
            async move {
                let (parts, ()) = http::Request::builder()
                    .method(Method::POST)
                    .uri("/api/bots/tickets/issue")
                    .header(http::header::AUTHORIZATION, "Bearer cds_scoped")
                    .body(())
                    .expect("request")
                    .into_parts();
                let resp = authorize(GuardedRequest {
                    parts: &parts,
                    path: "/api/bots/tickets/issue",
                    body: &body,
                    ingress_mode: &crate::auth::IngressMode::Local,
                    actor: "mobile:standard",
                    handler_bearer: Some("cds_scoped"),
                    db: Some(&db),
                    b2: tokens,
                    data_dir: None,
                    starts_held,
                    csp_host: None,
                    skip_csp: true,
                })
                .await
                .expect_err("expected refusal");
                let status = resp.status();
                let raw = resp.into_body().collect().await.expect("body").to_bytes();
                (status, raw)
            }
        };
        let (foreign_st, foreign_raw) = call("approval-bravo", true).await;
        let (missing_st, missing_raw) = call("approval-missing", true).await;
        let (unheld_st, unheld_raw) = call("approval-bravo", false).await;
        assert_eq!(foreign_st, StatusCode::NOT_FOUND);
        assert_eq!(foreign_st, missing_st);
        assert_eq!(foreign_raw, missing_raw);
        assert_eq!(unheld_st, StatusCode::NOT_FOUND);
        assert_eq!(unheld_raw, foreign_raw);
        let parsed: Value = serde_json::from_slice(&foreign_raw).expect("json");
        assert_eq!(parsed["error"]["code"], "approval_not_found");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn ingress_session_scope_propagates_encrypted_remote_without_bearer_for_mobile_and_desktop() {
        for scope in [
            crate::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_READONLY,
            crate::encrypted_remote_ingress::REMOTE_SCOPE_DESKTOP_ATTACH,
        ] {
            let session = crate::encrypted_remote_ingress::handshake_session_for_test(
                scope,
                vec!["proj-a".to_owned()],
            );
            let mode = crate::auth::IngressMode::EncryptedRemote {
                session: session.clone(),
            };
            let resolved = ingress_session_scope(&mode, &session.actor(), None, |_| None).unwrap();
            assert_eq!(
                resolved,
                RecallProjectScope::Projects(vec!["proj-a".to_owned()])
            );
        }
    }
}
