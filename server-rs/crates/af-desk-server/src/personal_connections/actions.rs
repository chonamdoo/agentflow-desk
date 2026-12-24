use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use af_desk_db::personal_connections::actions::{
    ApplyReconcilePersonalActionInput, CalendarCreatePayload, ChannelSendPayload,
    ClaimPersonalActionInput, ClaimedPersonalAction, DecidePersonalActionInput,
    EditPersonalActionInput, FinalizePersonalActionInput, MailSendPayload, PersonalActionActor,
    PersonalActionActorKind, PersonalActionKind, PersonalActionOutcome, ProposePersonalActionInput,
    ReconcileTarget, RejectPersonalActionInput, device_scope_allows,
};
use af_desk_db::{BotOwned, DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{calendar, identifier};
use crate::approved_recall::RecallProjectScope;
use crate::auth::IngressMode;
use crate::features::read_api::registry::Registry;
use crate::mobile_project_guard::request_read_scope;
use crate::mobile_project_scope::bot_in_scope;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::connectors_runtime::{self as rt, with_no_store};
use crate::routes_batch3::{Batch3Context, personal_oauth};
use crate::routes_wave0::json_response_opts;

pub(crate) const ACTION_PERMISSION: &str = "/api/personal-connections/action-permission";
const ACTIONS_ROOT: &str = "/api/personal-connections/actions";

pub(crate) enum ActionRoute<'a> {
    List,
    Propose,
    Get(&'a str),
    Edit(&'a str),
    RequestApproval(&'a str),
    Approve(&'a str),
    Reject(&'a str),
    Execute(&'a str),
    Reconcile(&'a str),
    Audit(&'a str),
}

pub(crate) fn parse_action_route<'a>(method: &Method, path: &'a str) -> Option<ActionRoute<'a>> {
    if path == ACTIONS_ROOT {
        return (*method == Method::GET).then_some(ActionRoute::List);
    }
    let rest = path.strip_prefix("/api/personal-connections/actions/")?;
    if rest == "propose" {
        return (*method == Method::POST).then_some(ActionRoute::Propose);
    }
    if let Some((id, sub)) = rest.split_once('/') {
        if !identifier(id) || sub.contains('/') {
            return None;
        }
        return match (method, sub) {
            (&Method::POST, "request-approval") => Some(ActionRoute::RequestApproval(id)),
            (&Method::POST, "approve") => Some(ActionRoute::Approve(id)),
            (&Method::POST, "reject") => Some(ActionRoute::Reject(id)),
            (&Method::POST, "execute") => Some(ActionRoute::Execute(id)),
            (&Method::POST, "reconcile") => Some(ActionRoute::Reconcile(id)),
            (&Method::GET, "audit") => Some(ActionRoute::Audit(id)),
            _ => None,
        };
    }
    if !identifier(rest) {
        return None;
    }
    match *method {
        Method::GET => Some(ActionRoute::Get(rest)),
        Method::PUT => Some(ActionRoute::Edit(rest)),
        _ => None,
    }
}

pub(crate) fn matches_known_path(method: &Method, path: &str) -> bool {
    (*method == Method::PUT && path == ACTION_PERMISSION)
        || parse_action_route(method, path).is_some()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionPermissionBody {
    connection_id: String,
    bot_id: String,
    conversation_id: String,
    action_kind: String,
    allow: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProposeBody {
    connection_id: String,
    bot_id: String,
    conversation_id: String,
    action_kind: String,
    device_scope: String,
    payload: Value,
    #[serde(default)]
    ttl_ms: Option<i64>,
    #[serde(default)]
    confirm_repeat: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditBody {
    #[serde(default)]
    connection_id: Option<String>,
    payload: Value,
    #[serde(default)]
    device_scope: Option<String>,
    #[serde(default)]
    ttl_ms: Option<i64>,
    #[serde(default)]
    confirm_repeat: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BoundDecisionBody {
    approval_id: String,
    canonical_payload_sha256: String,
    permission_version: i64,
    effect_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RejectBody {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReconcileBody {
    #[serde(default)]
    provider_result_id: Option<String>,
}

pub(super) fn resolve_action_actor(
    ctx: &Batch3Context<'_>,
) -> Result<PersonalActionActor, Box<Response<Full<Bytes>>>> {
    if ctx.actor == "mobile:readonly" {
        return Err(Box::new(with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only device cannot access personal actions",
        ))));
    }
    if ctx.actor == "desktop_owner:local-human" && matches!(ctx.ingress_mode, IngressMode::Local) {
        return Ok(PersonalActionActor {
            kind: PersonalActionActorKind::LocalOwner,
            actor: "desktop_owner:local-human".to_string(),
            device_id: "desktop_owner:local-human".to_string(),
        });
    }
    if matches!(ctx.ingress_mode, IngressMode::SshAttach { .. })
        && ctx.actor.starts_with("ssh_attach:")
        && crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return Ok(PersonalActionActor {
            kind: PersonalActionActorKind::AttachOwner,
            actor: ctx.actor.to_string(),
            device_id: ctx.actor.to_string(),
        });
    }
    if ctx.actor == "mobile:standard"
        && let Some(token) = ctx.bearer_token
        && let Some(verified) = ctx.b2.verify_cds_token(token)
        && verified.scope == "mobile:standard"
    {
        return Ok(PersonalActionActor {
            kind: PersonalActionActorKind::MobileStandard,
            actor: format!("mobile:standard:{}", verified.session_id),
            device_id: format!("mobile:{}", verified.session_id),
        });
    }
    Err(Box::new(with_no_store(ctx.err(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Authorized owner device required",
    ))))
}

fn validate_and_normalize_if_calendar(
    kind: PersonalActionKind,
    payload: &mut Value,
) -> Result<(), calendar::CalendarValidationError> {
    if kind != PersonalActionKind::CalendarCreate {
        return Ok(());
    }
    calendar::validate_and_normalize_create_payload(payload)
}

struct ActiveLeaseGuard {
    leases: Arc<Mutex<HashSet<String>>>,
    lease_id: String,
}

impl ActiveLeaseGuard {
    fn acquire(leases: Arc<Mutex<HashSet<String>>>, lease_id: String) -> Self {
        leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(lease_id.clone());
        Self { leases, lease_id }
    }
}

impl Drop for ActiveLeaseGuard {
    fn drop(&mut self) {
        self.leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.lease_id);
    }
}

fn active_lease_checker(leases: Arc<Mutex<HashSet<String>>>) -> impl Fn(&str) -> bool {
    move |lease_id: &str| {
        leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(lease_id)
    }
}

pub(super) fn install_owner(db: &DeskDb) -> Result<String, DbError> {
    db.personal_install_owner(false)?
        .map(|(owner, _)| owner)
        .ok_or_else(|| DbError::NotFound {
            code: "personal_connection_not_found",
            message: "Owner connection not found".into(),
        })
}

pub(super) fn action_db_error_response(
    err: DbError,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        DbError::InvalidInput { code, message } => {
            ctx.err(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        other => db_error_response(other, &ctx.as_batch1()),
    }
}

fn boot_id(ctx: &Batch3Context<'_>) -> Result<String, Box<Response<Full<Bytes>>>> {
    ctx.state
        .personal_workflow_server
        .as_ref()
        .map(|s| s.boot_id().to_string())
        .ok_or_else(|| {
            Box::new(with_no_store(ctx.err(
                StatusCode::SERVICE_UNAVAILABLE,
                "server_boot_unavailable",
                "Server boot generation unavailable",
            )))
        })
}

pub(crate) async fn handle_action_permission(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return with_no_store(resp);
    }
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local install owner required",
        ));
    }
    if ctx.raw_query.is_some() || ctx.body.len() > 8192 {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid personal action permission request",
        ));
    }
    let Ok(body) = serde_json::from_slice::<ActionPermissionBody>(ctx.body) else {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid personal action permission payload",
        ));
    };
    let Some(action_kind) = PersonalActionKind::parse(&body.action_kind) else {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_action_kind",
            "Only registered actions (mail.send, channel.send, calendar.create) are supported",
        ));
    };
    if !identifier(&body.connection_id)
        || !identifier(&body.bot_id)
        || !identifier(&body.conversation_id)
    {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid identifier",
        ));
    }
    let allow = body.allow;
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.set_personal_action_permission(
            &body.connection_id,
            &owner,
            &body.bot_id,
            &body.conversation_id,
            action_kind,
            allow,
        )
    })
    .await;
    with_no_store(match res {
        Ok(()) => json_response_opts(
            StatusCode::OK,
            &json!({ "allowed": allow, "actionKind": action_kind.as_str() }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    })
}

pub(crate) async fn handle_actions_route(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let Some(route) = parse_action_route(method, path) else {
        return with_no_store(ctx.err(StatusCode::NOT_FOUND, "not_found", "Not found"));
    };
    let cap_open = match ctx.state.personal_workflow_server.clone() {
        Some(server) => run_db(ctx.db, move |db| db.personal_action_available(&server))
            .await
            .unwrap_or(false),
        None => false,
    };
    if !cap_open {
        return with_no_store(crate::capability::unavailable_response(
            crate::capability::Capability::PersonalAssistAction,
            crate::capability::Reason::Disabled,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if ctx.raw_query.is_some() {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Query parameters are not allowed",
        ));
    }
    let actor = match resolve_action_actor(ctx) {
        Ok(a) => a,
        Err(resp) => return *resp,
    };
    let resp = match route {
        ActionRoute::List => handle_list(ctx, actor).await,
        ActionRoute::Propose => handle_propose(ctx, actor).await,
        ActionRoute::Get(id) => handle_get(ctx, actor, id.to_string()).await,
        ActionRoute::Edit(id) => handle_edit(ctx, actor, id.to_string()).await,
        ActionRoute::RequestApproval(id) => {
            handle_request_approval(ctx, actor, id.to_string()).await
        }
        ActionRoute::Approve(id) => handle_approve(ctx, actor, id.to_string()).await,
        ActionRoute::Reject(id) => handle_reject(ctx, actor, id.to_string()).await,
        ActionRoute::Execute(id) => handle_execute(ctx, actor, id.to_string()).await,
        ActionRoute::Reconcile(id) => handle_reconcile(ctx, actor, id.to_string()).await,
        ActionRoute::Audit(id) => handle_audit(ctx, actor, id.to_string()).await,
    };
    with_no_store(resp)
}

fn require_action_in_scope(
    db: &DeskDb,
    scope: &RecallProjectScope,
    action_id: &str,
) -> Result<(), DbError> {
    if !scope.is_restricted() {
        return Ok(());
    }
    let visible = match db.owning_bot_id(BotOwned::PersonalAction, action_id)? {
        Some(bot_id) => bot_in_scope(db, &Registry::aliases(db)?, scope, &bot_id)?,
        None => false,
    };
    if visible {
        Ok(())
    } else {
        Err(DbError::NotFound {
            code: "personal_action_not_found",
            message: "Personal action not found".into(),
        })
    }
}

async fn handle_list(ctx: &Batch3Context<'_>, actor: PersonalActionActor) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let boot = match boot_id(ctx) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let leases = Arc::clone(&ctx.state.personal_action_leases);
    let scope = request_read_scope(ctx);
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        let allowed = scope.allowed_in(db)?;
        let listed = db.list_personal_actions(
            &owner,
            &boot,
            allowed.as_deref(),
            active_lease_checker(leases),
        )?;
        let aliases = scope.aliases_in(db)?;
        let mut actions = Vec::with_capacity(listed.len());
        for action in listed {
            if device_scope_allows(&action.device_scope, &actor)
                && bot_in_scope(db, &aliases, &scope, &action.bot_id)?
            {
                actions.push(action);
            }
        }
        Ok(actions)
    })
    .await;
    match res {
        Ok(actions) => json_response_opts(
            StatusCode::OK,
            &json!({ "actions": actions }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_get(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let boot = match boot_id(ctx) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let leases = Arc::clone(&ctx.state.personal_action_leases);
    let scope = request_read_scope(ctx);
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        require_action_in_scope(db, &scope, &action_id)?;
        let action =
            db.get_personal_action(&owner, &boot, &action_id, active_lease_checker(leases))?;
        if !device_scope_allows(&action.device_scope, &actor) {
            return Err(DbError::Forbidden {
                code: "device_scope_denied",
                message: "Device is not allowed to view this personal action".into(),
            });
        }
        Ok(action)
    })
    .await;
    match res {
        Ok(action) => json_response_opts(
            StatusCode::OK,
            &json!({ "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_audit(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let boot = match boot_id(ctx) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let leases = Arc::clone(&ctx.state.personal_action_leases);
    let scope = request_read_scope(ctx);
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        require_action_in_scope(db, &scope, &action_id)?;
        let action =
            db.get_personal_action(&owner, &boot, &action_id, active_lease_checker(leases))?;
        if !device_scope_allows(&action.device_scope, &actor) {
            return Err(DbError::Forbidden {
                code: "device_scope_denied",
                message: "Device is not allowed to view this personal action audit".into(),
            });
        }
        db.list_personal_action_audit(&owner, &action_id)
    })
    .await;
    match res {
        Ok(records) => json_response_opts(
            StatusCode::OK,
            &json!({ "audit": records }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_propose(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return resp;
    }
    if !matches!(
        actor.kind,
        PersonalActionActorKind::LocalOwner | PersonalActionActorKind::AttachOwner
    ) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only owner host session can propose personal actions",
        );
    }
    let Ok(mut body) = serde_json::from_slice::<ProposeBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_action_payload",
            "Invalid proposal payload",
        );
    };
    let Some(action_kind) = PersonalActionKind::parse(&body.action_kind) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_action_kind",
            "Only registered actions (mail.send, channel.send, calendar.create) are allowed",
        );
    };
    if !identifier(&body.connection_id)
        || !identifier(&body.bot_id)
        || !identifier(&body.conversation_id)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid identifier",
        );
    }
    if action_kind == PersonalActionKind::CalendarCreate {
        let cid_check = body.connection_id.clone();
        let bid_check = body.bot_id.clone();
        let conv_check = body.conversation_id.clone();
        let account_id = match run_db(ctx.db, move |db| {
            let owner = install_owner(db)?;
            db.verify_personal_action_scope_active(
                &owner,
                &cid_check,
                &bid_check,
                &conv_check,
                action_kind,
            )
        })
        .await
        {
            Ok(acct) => acct,
            Err(err) => return action_db_error_response(err, ctx),
        };
        if let Err((status, code, msg)) = personal_oauth::google_calendar_write_access(
            ctx,
            &body.connection_id,
            Some(&account_id),
        ) {
            return ctx.err(status, code, &msg);
        }
    }
    if let Err(err) = validate_and_normalize_if_calendar(action_kind, &mut body.payload) {
        return ctx.err(StatusCode::UNPROCESSABLE_ENTITY, err.code, &err.message);
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.propose_personal_action(ProposePersonalActionInput {
            owner,
            actor,
            device_scope: body.device_scope,
            bot_id: body.bot_id,
            conversation_id: body.conversation_id,
            connection_id: body.connection_id,
            action_kind,
            raw_payload: body.payload,
            ttl_ms: body.ttl_ms,
            confirm_repeat: body.confirm_repeat,
        })
    })
    .await;
    match res {
        Ok(action) => json_response_opts(
            StatusCode::CREATED,
            &json!({ "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_edit(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return resp;
    }
    if !matches!(
        actor.kind,
        PersonalActionActorKind::LocalOwner | PersonalActionActorKind::AttachOwner
    ) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only owner host session can edit personal actions",
        );
    }
    let Ok(mut body) = serde_json::from_slice::<EditBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_action_payload",
            "Invalid edit payload",
        );
    };
    let boot = match boot_id(ctx) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let aid_check = action_id.clone();
    let leases = Arc::clone(&ctx.state.personal_action_leases);
    let current_kind = match run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        let cur =
            db.get_personal_action(&owner, &boot, &aid_check, active_lease_checker(leases))?;
        Ok(PersonalActionKind::parse(&cur.action_kind))
    })
    .await
    {
        Ok(Some(k)) => k,
        Ok(None) => {
            return ctx.err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_action_kind",
                "Unknown action kind",
            );
        }
        Err(err) => return action_db_error_response(err, ctx),
    };
    if let Err(err) = validate_and_normalize_if_calendar(current_kind, &mut body.payload) {
        return ctx.err(StatusCode::UNPROCESSABLE_ENTITY, err.code, &err.message);
    }
    if let Some(ref conn_id) = body.connection_id
        && !identifier(conn_id)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid connectionId",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.edit_personal_action(EditPersonalActionInput {
            owner,
            actor,
            action_id,
            connection_id: body.connection_id,
            raw_payload: body.payload,
            device_scope: body.device_scope,
            ttl_ms: body.ttl_ms,
            confirm_repeat: body.confirm_repeat,
        })
    })
    .await;
    match res {
        Ok(action) => json_response_opts(
            StatusCode::OK,
            &json!({ "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_request_approval(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return resp;
    }
    if !matches!(
        actor.kind,
        PersonalActionActorKind::LocalOwner | PersonalActionActorKind::AttachOwner
    ) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only owner host session can request approval",
        );
    }
    if !ctx.body.is_empty() && ctx.body != b"{}" {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Unexpected body",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.request_personal_action_approval(&owner, &actor, &action_id)
    })
    .await;
    match res {
        Ok(action) => json_response_opts(
            StatusCode::OK,
            &json!({ "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_approve(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return resp;
    }
    let Ok(body) = serde_json::from_slice::<BoundDecisionBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "approvalId, canonicalPayloadSha256, permissionVersion, and effectId are required",
        );
    };
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.approve_personal_action(DecidePersonalActionInput {
            owner,
            actor,
            action_id,
            approval_id: body.approval_id,
            canonical_payload_sha256: body.canonical_payload_sha256,
            permission_version: body.permission_version,
            effect_id: body.effect_id,
        })
    })
    .await;
    match res {
        Ok(action) => json_response_opts(
            StatusCode::OK,
            &json!({ "approved": true, "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_reject(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    let body = if ctx.body.is_empty() {
        RejectBody { reason: None }
    } else {
        match serde_json::from_slice::<RejectBody>(ctx.body) {
            Ok(b) => b,
            Err(_) => {
                return ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "Invalid reject payload",
                );
            }
        }
    };
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.reject_personal_action(RejectPersonalActionInput {
            owner,
            actor,
            action_id,
            reason: body.reason,
        })
    })
    .await;
    match res {
        Ok(action) => json_response_opts(
            StatusCode::OK,
            &json!({ "rejected": true, "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

struct ProviderAuth {
    base_url: String,
    bearer: String,
}

fn check_explicit_send_scope(
    scopes_container: &Value,
    required_scope: &str,
    message: &str,
) -> Result<(), (StatusCode, &'static str, String)> {
    let Some(arr) = scopes_container
        .get("scopes")
        .or_else(|| scopes_container.get("grantedScopes"))
        .and_then(Value::as_array)
    else {
        return Ok(());
    };
    let has_scope = arr
        .iter()
        .filter_map(Value::as_str)
        .any(|s| s.trim() == required_scope);
    if !has_scope {
        return Err((
            StatusCode::FORBIDDEN,
            "insufficient_scope",
            message.to_string(),
        ));
    }
    Ok(())
}

async fn resolve_provider_auth(
    ctx: &Batch3Context<'_>,
    connection_id: &str,
    connector_id: &str,
    is_oauth_source: bool,
    service_kind: &str,
    account_id: &str,
    require_send_scope: bool,
) -> Result<ProviderAuth, (StatusCode, &'static str, String)> {
    let vault = rt::resolve_vault(ctx);
    if is_oauth_source {
        if service_kind == "google_calendar" {
            let token =
                personal_oauth::google_calendar_write_access(ctx, connection_id, Some(account_id))?;
            return Ok(ProviderAuth {
                base_url: personal_oauth::endpoint(ctx, calendar::API_BASE),
                bearer: token.as_str().to_string(),
            });
        }
        let raw = vault
            .get_secret(&format!("personal.{connection_id}"))
            .ok_or_else(|| {
                (
                    StatusCode::CONFLICT,
                    "reauth_required",
                    "Personal OAuth credentials are missing".to_string(),
                )
            })?;
        let parsed: Value = serde_json::from_str(&raw).map_err(|_| {
            (
                StatusCode::CONFLICT,
                "reauth_required",
                "Personal OAuth credentials are unreadable".to_string(),
            )
        })?;
        if require_send_scope && service_kind == "gmail" {
            check_explicit_send_scope(
                &parsed,
                rt::GMAIL_SEND_SCOPE,
                "Gmail send scope is required for outbound email",
            )?;
        }
        let bearer = parsed
            .get("accessToken")
            .or_else(|| parsed.get("access_token"))
            .or_else(|| parsed.get("access"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                (
                    StatusCode::CONFLICT,
                    "reauth_required",
                    "Personal OAuth access token missing".to_string(),
                )
            })?
            .to_string();
        #[cfg(any(test, feature = "test-support"))]
        if ctx
            .state
            .connector_egress_override("connector.test.example:80")
            .is_some()
        {
            return Ok(ProviderAuth {
                base_url: "http://connector.test.example".to_string(),
                bearer,
            });
        }
        let base_url = if service_kind == "gmail" {
            rt::default_api_base("gmail").to_string()
        } else {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "provider_endpoint_unavailable",
                "Provider write endpoint is not enabled for this service".to_string(),
            ));
        };
        return Ok(ProviderAuth { base_url, bearer });
    }

    let cid = connector_id.to_string();
    let rec = run_db(ctx.db, move |db| db.get_connector_runtime_record(&cid))
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed to load connector record".to_string(),
            )
        })?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                "connector_not_found",
                "Connector not found".to_string(),
            )
        })?;
    let secrets: Map<String, Value> =
        rt::load_connector_secrets(&vault, &rec.id).ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                "connector_credentials_missing",
                "Connector credentials are not loaded in vault".to_string(),
            )
        })?;
    if require_send_scope {
        let secrets_val = Value::Object(secrets.clone());
        if service_kind == "gmail" {
            check_explicit_send_scope(
                &secrets_val,
                rt::GMAIL_SEND_SCOPE,
                "Gmail send scope is required for outbound email",
            )?;
            check_explicit_send_scope(
                &rec.config_nonsecret,
                rt::GMAIL_SEND_SCOPE,
                "Gmail send scope is required for outbound email",
            )?;
        } else if service_kind == "slack" {
            check_explicit_send_scope(
                &secrets_val,
                "chat:write",
                "Slack chat:write scope is required for outbound messages",
            )?;
            check_explicit_send_scope(
                &rec.config_nonsecret,
                "chat:write",
                "Slack chat:write scope is required for outbound messages",
            )?;
        }
    }
    let token_key = if service_kind == "slack" {
        "botToken"
    } else {
        "accessToken"
    };
    let bearer = rt::secret_str(&secrets, token_key)
        .ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                "connector_credentials_missing",
                "Required provider credential missing in vault".to_string(),
            )
        })?
        .to_string();
    let base_url =
        rt::nonsecret_base_url(&rec).unwrap_or_else(|| rt::default_api_base(&rec.kind).to_string());
    Ok(ProviderAuth { base_url, bearer })
}

struct ProviderHttpRequest {
    method: &'static str,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
}

fn build_dispatch_request(
    claimed: &ClaimedPersonalAction,
    auth: &ProviderAuth,
) -> Result<ProviderHttpRequest, String> {
    let base = auth.base_url.trim_end_matches('/');
    let mut headers = vec![
        (
            "Authorization".to_string(),
            format!("Bearer {}", auth.bearer),
        ),
        ("Content-Type".to_string(), "application/json".to_string()),
        (
            "X-AgentFlow-Effect-Id".to_string(),
            claimed.effect_id.clone(),
        ),
    ];
    match claimed.action_kind {
        PersonalActionKind::MailSend => {
            let p: MailSendPayload = serde_json::from_value(claimed.payload.clone())
                .map_err(|_| "Invalid canonical mail.send payload".to_string())?;
            let mut mime = format!("To: {}\r\n", p.to.join(", "));
            if !p.cc.is_empty() {
                mime.push_str(&format!("Cc: {}\r\n", p.cc.join(", ")));
            }
            mime.push_str(&format!("Subject: {}\r\n", p.subject));
            mime.push_str(&format!(
                "Message-ID: <{}@agentflow.local>\r\n",
                claimed.effect_id
            ));
            mime.push_str(&format!("X-AgentFlow-Effect-Id: {}\r\n", claimed.effect_id));
            if let Some(ref reply_id) = p.reply_to_message_id {
                mime.push_str(&format!("In-Reply-To: <{reply_id}>\r\n"));
            }
            mime.push_str("Content-Type: text/plain; charset=utf-8\r\n\r\n");
            mime.push_str(&p.body);
            let mut body = json!({ "raw": rt::base64url_no_pad(mime.as_bytes()) });
            if let Some(ref tid) = p.thread_id {
                body["threadId"] = Value::String(tid.clone());
            }
            Ok(ProviderHttpRequest {
                method: "POST",
                url: format!("{base}/gmail/v1/users/me/messages/send"),
                headers,
                body: Some(body.to_string()),
            })
        }
        PersonalActionKind::ChannelSend => {
            let p: ChannelSendPayload = serde_json::from_value(claimed.payload.clone())
                .map_err(|_| "Invalid canonical channel.send payload".to_string())?;
            let mut body = json!({
                "channel": p.channel_id,
                "text": p.text,
                "metadata": {
                    "event_type": "af_personal_action",
                    "event_payload": { "effect_id": claimed.effect_id }
                }
            });
            if let Some(ref ts) = p.thread_ts {
                body["thread_ts"] = Value::String(ts.clone());
            }
            Ok(ProviderHttpRequest {
                method: "POST",
                url: format!("{base}/chat.postMessage"),
                headers,
                body: Some(body.to_string()),
            })
        }
        PersonalActionKind::CalendarCreate => {
            let p: CalendarCreatePayload = serde_json::from_value(claimed.payload.clone())
                .map_err(|_| "Invalid canonical calendar.create payload".to_string())?;
            let encoded_cal: String =
                url::form_urlencoded::byte_serialize(p.calendar_id.as_bytes()).collect();
            let send_updates = if p.send_invites && !p.attendees.is_empty() {
                "all"
            } else {
                "none"
            };
            let attendees: Vec<Value> = p
                .attendees
                .iter()
                .map(|email| json!({ "email": email }))
                .collect();
            let (start_obj, end_obj) = if p.all_day {
                (json!({ "date": p.start }), json!({ "date": p.end }))
            } else {
                (
                    json!({ "dateTime": p.start, "timeZone": p.time_zone }),
                    json!({ "dateTime": p.end, "timeZone": p.time_zone }),
                )
            };
            let mut body = json!({
                "summary": p.title,
                "start": start_obj,
                "end": end_obj,
                "attendees": attendees,
                "extendedProperties": {
                    "private": { "afEffectId": claimed.effect_id }
                }
            });
            if let Some(ref desc) = p.description {
                body["description"] = Value::String(desc.clone());
            }
            if let Some(mins) = p.reminder_minutes {
                body["reminders"] = json!({
                    "useDefault": false,
                    "overrides": [{ "method": "popup", "minutes": mins }]
                });
            }
            headers.push((
                "X-AgentFlow-Action".to_string(),
                "calendar.create".to_string(),
            ));
            Ok(ProviderHttpRequest {
                method: "POST",
                url: format!(
                    "{base}/calendar/v3/calendars/{encoded_cal}/events?sendUpdates={send_updates}"
                ),
                headers,
                body: Some(body.to_string()),
            })
        }
    }
}

fn build_reconcile_request(
    target: &ReconcileTarget,
    auth: &ProviderAuth,
    provider_result_id: Option<&str>,
) -> ProviderHttpRequest {
    let base = auth.base_url.trim_end_matches('/');
    let headers = vec![(
        "Authorization".to_string(),
        format!("Bearer {}", auth.bearer),
    )];
    let url = match target.action_kind {
        PersonalActionKind::MailSend => {
            if let Some(pid) = provider_result_id {
                let enc: String = url::form_urlencoded::byte_serialize(pid.as_bytes()).collect();
                format!(
                    "{base}/gmail/v1/users/me/messages/{enc}?format=metadata&metadataHeaders=Message-ID&metadataHeaders=X-AgentFlow-Effect-Id"
                )
            } else {
                let msg_id = format!("rfc822msgid:<{}@agentflow.local>", target.effect_id);
                let enc_q: String =
                    url::form_urlencoded::byte_serialize(msg_id.as_bytes()).collect();
                format!("{base}/gmail/v1/users/me/messages?q={enc_q}")
            }
        }
        PersonalActionKind::ChannelSend => {
            if let Some((channel_id, thread_ts)) = target.reconcile_scope.split_once('\t') {
                let enc_ch: String =
                    url::form_urlencoded::byte_serialize(channel_id.as_bytes()).collect();
                let enc_ts: String =
                    url::form_urlencoded::byte_serialize(thread_ts.as_bytes()).collect();
                format!(
                    "{base}/conversations.replies?channel={enc_ch}&ts={enc_ts}&limit=20&include_all_metadata=true"
                )
            } else {
                let enc_ch: String =
                    url::form_urlencoded::byte_serialize(target.reconcile_scope.as_bytes())
                        .collect();
                format!(
                    "{base}/conversations.history?channel={enc_ch}&limit=20&include_all_metadata=true"
                )
            }
        }
        PersonalActionKind::CalendarCreate => {
            let enc_cal: String =
                url::form_urlencoded::byte_serialize(target.reconcile_scope.as_bytes()).collect();
            let prop = format!("afEffectId={}", target.effect_id);
            let enc_prop: String = url::form_urlencoded::byte_serialize(prop.as_bytes()).collect();
            format!(
                "{base}/calendar/v3/calendars/{enc_cal}/events?privateExtendedProperty={enc_prop}"
            )
        }
    };
    ProviderHttpRequest {
        method: "GET",
        url,
        headers,
        body: None,
    }
}

struct ReconcileFound {
    external_ref: String,
    external_link: Option<String>,
    confirmed_start: Option<String>,
    confirmed_end: Option<String>,
}

enum ReconcileVerdict {
    Found(ReconcileFound),
    ConfirmedAbsent,
    Inconclusive,
}

fn gmail_metadata_matches_effect(body: &Value, effect_id: &str) -> bool {
    let expected_msg_id = format!("<{effect_id}@agentflow.local>");
    let Some(headers) = body.pointer("/payload/headers").and_then(Value::as_array) else {
        return false;
    };
    headers.iter().any(|h| {
        let name = h.get("name").and_then(Value::as_str).unwrap_or("");
        let value = h
            .get("value")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        (name.eq_ignore_ascii_case("X-AgentFlow-Effect-Id") && value == effect_id)
            || (name.eq_ignore_ascii_case("Message-ID") && value == expected_msg_id)
    })
}

fn interpret_reconcile_response(
    target: &ReconcileTarget,
    status: u16,
    body: &Value,
    provider_result_id: Option<&str>,
) -> ReconcileVerdict {
    if !(200..300).contains(&status) {
        return ReconcileVerdict::Inconclusive;
    }
    match target.action_kind {
        PersonalActionKind::MailSend => {
            if let Some(pid) = provider_result_id {
                if body.get("id").and_then(Value::as_str) == Some(pid)
                    && gmail_metadata_matches_effect(body, &target.effect_id)
                {
                    return ReconcileVerdict::Found(ReconcileFound {
                        external_ref: pid.to_string(),
                        external_link: None,
                        confirmed_start: None,
                        confirmed_end: None,
                    });
                }
                return ReconcileVerdict::Inconclusive;
            }
            if let Some(messages) = body.get("messages").and_then(Value::as_array)
                && let Some(id) = messages
                    .first()
                    .and_then(|m| m.get("id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            {
                return ReconcileVerdict::Found(ReconcileFound {
                    external_ref: id.to_string(),
                    external_link: None,
                    confirmed_start: None,
                    confirmed_end: None,
                });
            }
            ReconcileVerdict::Inconclusive
        }
        PersonalActionKind::ChannelSend => {
            if body.get("ok").and_then(Value::as_bool) != Some(true) {
                return ReconcileVerdict::Inconclusive;
            }
            let Some(messages) = body.get("messages").and_then(Value::as_array) else {
                return ReconcileVerdict::Inconclusive;
            };
            for msg in messages {
                let matches_effect = msg
                    .pointer("/metadata/event_payload/effect_id")
                    .and_then(Value::as_str)
                    == Some(target.effect_id.as_str());
                if matches_effect
                    && let Some(ts) = msg.get("ts").and_then(Value::as_str)
                    && !ts.is_empty()
                {
                    return ReconcileVerdict::Found(ReconcileFound {
                        external_ref: ts.to_string(),
                        external_link: None,
                        confirmed_start: None,
                        confirmed_end: None,
                    });
                }
            }
            if provider_result_id.is_none()
                && body.get("has_more").and_then(Value::as_bool) == Some(false)
                && messages.len() < 20
            {
                return ReconcileVerdict::ConfirmedAbsent;
            }
            ReconcileVerdict::Inconclusive
        }
        PersonalActionKind::CalendarCreate => {
            let Some(items) = body.get("items").and_then(Value::as_array) else {
                return ReconcileVerdict::Inconclusive;
            };
            for item in items {
                let matches_effect = item
                    .pointer("/extendedProperties/private/afEffectId")
                    .and_then(Value::as_str)
                    == Some(target.effect_id.as_str());
                if matches_effect
                    && let Some(ev) = calendar::extract_calendar_event_result(item)
                    && provider_result_id.is_none_or(|pid| pid == ev.external_ref)
                {
                    return ReconcileVerdict::Found(ReconcileFound {
                        external_ref: ev.external_ref,
                        external_link: ev.external_link,
                        confirmed_start: ev.confirmed_start,
                        confirmed_end: ev.confirmed_end,
                    });
                }
            }
            if provider_result_id.is_none()
                && body.get("nextPageToken").and_then(Value::as_str).is_none()
                && items.is_empty()
            {
                return ReconcileVerdict::ConfirmedAbsent;
            }
            ReconcileVerdict::Inconclusive
        }
    }
}

async fn check_calendar_conflict_before_create(
    ctx: &Batch3Context<'_>,
    claimed: &ClaimedPersonalAction,
    auth: &ProviderAuth,
) -> Result<(), (StatusCode, &'static str, String)> {
    let payload: CalendarCreatePayload =
        serde_json::from_value(claimed.payload.clone()).map_err(|_| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_action_payload",
                "Invalid canonical calendar.create payload".to_string(),
            )
        })?;
    let (time_min, time_max) = calendar::calendar_create_window_utc(&payload).map_err(|msg| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_action_payload",
            msg,
        )
    })?;
    let base = auth.base_url.trim_end_matches('/');
    let url = format!("{base}/calendar/v3/freeBusy");
    let headers = [
        (
            "Authorization".to_string(),
            format!("Bearer {}", auth.bearer),
        ),
        ("Content-Type".to_string(), "application/json".to_string()),
    ];
    let body = json!({
        "timeMin": time_min,
        "timeMax": time_max,
        "timeZone": "UTC",
        "items": [{ "id": payload.calendar_id }],
        "calendarExpansionMax": 1,
    })
    .to_string();
    let resp = rt::safe_connector_http_request("POST", &url, &headers, Some(&body), ctx)
        .await
        .map_err(|_| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "Unable to verify calendar availability before event creation".to_string(),
            )
        })?;
    match resp.status {
        200 => match calendar::parse_freebusy_conflict(
            &payload.calendar_id,
            time_min,
            time_max,
            &resp.body,
        ) {
            Ok(false) => Ok(()),
            Ok(true) if payload.allow_conflicts => Ok(()),
            Ok(true) => Err((
                StatusCode::CONFLICT,
                "calendar_conflict_reconfirm_required",
                "Target calendar has a conflicting event; re-confirm with allowConflicts or choose another time"
                    .to_string(),
            )),
            Err(()) => Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "Calendar availability response was invalid or incomplete".to_string(),
            )),
        },
        401 => Err((
            StatusCode::CONFLICT,
            "reauth_required",
            "Calendar authorization expired before event creation".to_string(),
        )),
        403 if personal_oauth::quota_limited(&resp.body) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "source_unavailable",
            "Calendar availability check is temporarily rate limited".to_string(),
        )),
        403 => Err((
            StatusCode::FORBIDDEN,
            "insufficient_scope",
            "Calendar permission denied during pre-execution conflict check".to_string(),
        )),
        _ => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "source_unavailable",
            "Unable to verify calendar availability before event creation".to_string(),
        )),
    }
}

async fn handle_execute(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return resp;
    }
    let Ok(body) = serde_json::from_slice::<BoundDecisionBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "approvalId, canonicalPayloadSha256, permissionVersion, and effectId are required",
        );
    };
    let boot = match boot_id(ctx) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let exec_lock = ctx.state.card_commit_lock("personal_action", &action_id);
    let _exec_guard = exec_lock.lock().await;

    let lease_id = format!("pa_lease_{}", uuid::Uuid::new_v4());
    let _lease_guard = ActiveLeaseGuard::acquire(
        Arc::clone(&ctx.state.personal_action_leases),
        lease_id.clone(),
    );

    let actor_claim = actor.clone();
    let boot_claim = boot.clone();
    let aid_claim = action_id.clone();
    let leases = Arc::clone(&ctx.state.personal_action_leases);
    let (owner, claimed) = match run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        let claimed = db.claim_personal_action_lease(
            ClaimPersonalActionInput {
                owner: owner.clone(),
                actor: actor_claim,
                boot_id: boot_claim,
                lease_id,
                action_id: aid_claim,
                approval_id: body.approval_id,
                canonical_payload_sha256: body.canonical_payload_sha256,
                permission_version: body.permission_version,
                effect_id: body.effect_id,
            },
            active_lease_checker(leases),
        )?;
        Ok((owner, claimed))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => return action_db_error_response(err, ctx),
    };

    let auth = match resolve_provider_auth(
        ctx,
        &claimed.connection_id,
        &claimed.connector_id,
        claimed.is_oauth_source,
        &claimed.service_kind,
        &claimed.account_id,
        true,
    )
    .await
    {
        Ok(a) => a,
        Err((status, code, msg)) => {
            let o = owner.clone();
            let a = actor.clone();
            let aid = claimed.action_id.clone();
            let lid = claimed.lease_id.clone();
            if let Err(err) = run_db(ctx.db, move |db| {
                db.finalize_personal_action_outcome(FinalizePersonalActionInput {
                    owner: &o,
                    actor: &a,
                    action_id: &aid,
                    lease_id: &lid,
                    outcome: PersonalActionOutcome::FailedConfirmed,
                    outcome_code: code,
                    external_ref: None,
                    external_link: None,
                    confirmed_start: None,
                    confirmed_end: None,
                })
            })
            .await
            {
                return action_db_error_response(err, ctx);
            }
            return ctx.err(status, code, &msg);
        }
    };

    let spec = match build_dispatch_request(&claimed, &auth) {
        Ok(s) => s,
        Err(msg) => {
            let o = owner.clone();
            let a = actor.clone();
            let aid = claimed.action_id.clone();
            let lid = claimed.lease_id.clone();
            if let Err(err) = run_db(ctx.db, move |db| {
                db.finalize_personal_action_outcome(FinalizePersonalActionInput {
                    owner: &o,
                    actor: &a,
                    action_id: &aid,
                    lease_id: &lid,
                    outcome: PersonalActionOutcome::FailedConfirmed,
                    outcome_code: "invalid_action_payload",
                    external_ref: None,
                    external_link: None,
                    confirmed_start: None,
                    confirmed_end: None,
                })
            })
            .await
            {
                return action_db_error_response(err, ctx);
            }
            return ctx.err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_action_payload",
                &msg,
            );
        }
    };

    if claimed.action_kind == PersonalActionKind::CalendarCreate
        && let Err((status, code, msg)) =
            check_calendar_conflict_before_create(ctx, &claimed, &auth).await
    {
        let o = owner.clone();
        let a = actor.clone();
        let aid = claimed.action_id.clone();
        let lid = claimed.lease_id.clone();
        if let Err(err) = run_db(ctx.db, move |db| {
            db.finalize_personal_action_outcome(FinalizePersonalActionInput {
                owner: &o,
                actor: &a,
                action_id: &aid,
                lease_id: &lid,
                outcome: PersonalActionOutcome::FailedConfirmed,
                outcome_code: code,
                external_ref: None,
                external_link: None,
                confirmed_start: None,
                confirmed_end: None,
            })
        })
        .await
        {
            return action_db_error_response(err, ctx);
        }
        return ctx.err(status, code, &msg);
    }

    match rt::build_connector_gate_state(ctx).await {
        Ok(gate) if gate.get("blocked").and_then(Value::as_bool) == Some(true) => {
            let (code, msg) = match gate.get("code").and_then(Value::as_str) {
                Some("host_boot_hold") => (
                    "host_boot_hold",
                    "Host is in boot hold; connector mutations and deliveries are blocked",
                ),
                _ => (
                    "estop_active",
                    "Global E-Stop is active; connector mutations and deliveries are blocked",
                ),
            };
            let o = owner.clone();
            let a = actor.clone();
            let aid = claimed.action_id.clone();
            let lid = claimed.lease_id.clone();
            if let Err(err) = run_db(ctx.db, move |db| {
                db.finalize_personal_action_outcome(FinalizePersonalActionInput {
                    owner: &o,
                    actor: &a,
                    action_id: &aid,
                    lease_id: &lid,
                    outcome: PersonalActionOutcome::FailedConfirmed,
                    outcome_code: code,
                    external_ref: None,
                    external_link: None,
                    confirmed_start: None,
                    confirmed_end: None,
                })
            })
            .await
            {
                return action_db_error_response(err, ctx);
            }
            return ctx.err(StatusCode::CONFLICT, code, msg);
        }
        Err(resp) => {
            let o = owner.clone();
            let a = actor.clone();
            let aid = claimed.action_id.clone();
            let lid = claimed.lease_id.clone();
            let _ = run_db(ctx.db, move |db| {
                db.finalize_personal_action_outcome(FinalizePersonalActionInput {
                    owner: &o,
                    actor: &a,
                    action_id: &aid,
                    lease_id: &lid,
                    outcome: PersonalActionOutcome::FailedConfirmed,
                    outcome_code: "db_error",
                    external_ref: None,
                    external_link: None,
                    confirmed_start: None,
                    confirmed_end: None,
                })
            })
            .await;
            return resp;
        }
        Ok(_) => {}
    }

    let o_reval = owner.clone();
    let a_reval = actor.clone();
    let b_reval = boot.clone();
    let aid_reval = claimed.action_id.clone();
    let lid_reval = claimed.lease_id.clone();
    if let Err(err) = run_db(ctx.db, move |db| {
        db.revalidate_and_mark_dispatch_attempted(
            &o_reval, &a_reval, &b_reval, &aid_reval, &lid_reval,
        )
    })
    .await
    {
        return action_db_error_response(err, ctx);
    }

    let dispatch_result = rt::safe_connector_http_request(
        spec.method,
        &spec.url,
        &spec.headers,
        spec.body.as_deref(),
        ctx,
    )
    .await;

    let (
        outcome,
        outcome_code,
        external_ref,
        external_link,
        confirmed_start,
        confirmed_end,
        http_status,
    ) = match dispatch_result {
        Err(_) => (
            PersonalActionOutcome::OutcomeUncertain,
            "response_lost".to_string(),
            None,
            None,
            None,
            None,
            StatusCode::BAD_GATEWAY,
        ),
        Ok(resp) => {
            let status_u16 = resp.status;
            let parsed = serde_json::from_slice::<Value>(&resp.body).ok();
            if (200..300).contains(&status_u16) {
                match parsed {
                    Some(ref val)
                        if claimed.service_kind == "slack"
                            && val.get("ok").and_then(Value::as_bool) == Some(false) =>
                    {
                        (
                            PersonalActionOutcome::FailedConfirmed,
                            "provider_rejected".to_string(),
                            None,
                            None,
                            None,
                            None,
                            StatusCode::BAD_GATEWAY,
                        )
                    }
                    Some(ref val) if claimed.action_kind == PersonalActionKind::CalendarCreate => {
                        match calendar::extract_calendar_event_result(val) {
                            Some(ev) => (
                                PersonalActionOutcome::Succeeded,
                                "ok".to_string(),
                                Some(ev.external_ref),
                                ev.external_link,
                                ev.confirmed_start,
                                ev.confirmed_end,
                                StatusCode::OK,
                            ),
                            None => (
                                PersonalActionOutcome::OutcomeUncertain,
                                "provider_response_missing_id".to_string(),
                                None,
                                None,
                                None,
                                None,
                                StatusCode::BAD_GATEWAY,
                            ),
                        }
                    }
                    Some(ref val) => {
                        let ext = rt::extract_external_message_id(val);
                        (
                            PersonalActionOutcome::Succeeded,
                            "ok".to_string(),
                            ext,
                            None,
                            None,
                            None,
                            StatusCode::OK,
                        )
                    }
                    None => (
                        PersonalActionOutcome::OutcomeUncertain,
                        "provider_response_unparseable".to_string(),
                        None,
                        None,
                        None,
                        None,
                        StatusCode::BAD_GATEWAY,
                    ),
                }
            } else if matches!(status_u16, 400 | 401 | 403 | 404 | 422) {
                (
                    PersonalActionOutcome::FailedConfirmed,
                    format!("provider_http_{status_u16}"),
                    None,
                    None,
                    None,
                    None,
                    StatusCode::BAD_GATEWAY,
                )
            } else {
                (
                    PersonalActionOutcome::OutcomeUncertain,
                    format!("provider_http_{status_u16}"),
                    None,
                    None,
                    None,
                    None,
                    StatusCode::BAD_GATEWAY,
                )
            }
        }
    };

    let o_fin = owner.clone();
    let a_fin = actor.clone();
    let aid_fin = claimed.action_id.clone();
    let lid_fin = claimed.lease_id.clone();
    let code_fin = outcome_code.clone();
    let ext_fin = external_ref.clone();
    let link_fin = external_link.clone();
    let start_fin = confirmed_start.clone();
    let end_fin = confirmed_end.clone();
    let summary = match run_db(ctx.db, move |db| {
        db.finalize_personal_action_outcome(FinalizePersonalActionInput {
            owner: &o_fin,
            actor: &a_fin,
            action_id: &aid_fin,
            lease_id: &lid_fin,
            outcome,
            outcome_code: &code_fin,
            external_ref: ext_fin.as_deref(),
            external_link: link_fin.as_deref(),
            confirmed_start: start_fin.as_deref(),
            confirmed_end: end_fin.as_deref(),
        })
    })
    .await
    {
        Ok(s) => s,
        Err(err) => return action_db_error_response(err, ctx),
    };

    json_response_opts(
        http_status,
        &json!({
            "ok": outcome == PersonalActionOutcome::Succeeded,
            "state": summary.state,
            "actionId": summary.action_id,
            "effectId": summary.effect_id,
            "externalRef": summary.external_ref,
            "externalLink": summary.external_link,
            "confirmedStart": summary.confirmed_start,
            "confirmedEnd": summary.confirmed_end,
            "outcomeCode": summary.outcome_code,
            "reconcileRequired": outcome == PersonalActionOutcome::OutcomeUncertain,
            "action": summary,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_reconcile(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    action_id: String,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return resp;
    }
    let body = if ctx.body.is_empty() {
        ReconcileBody {
            provider_result_id: None,
        }
    } else {
        match serde_json::from_slice::<ReconcileBody>(ctx.body) {
            Ok(b) => b,
            Err(_) => {
                return ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "Invalid reconcile payload",
                );
            }
        }
    };
    if let Some(ref pid) = body.provider_result_id
        && (pid.trim().is_empty()
            || pid.len() > 128
            || !pid
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')))
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "providerResultId is invalid",
        );
    }
    let boot = match boot_id(ctx) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let exec_lock = ctx.state.card_commit_lock("personal_action", &action_id);
    let _exec_guard = exec_lock.lock().await;

    let a_load = actor.clone();
    let aid_load = action_id.clone();
    let leases = Arc::clone(&ctx.state.personal_action_leases);
    let (owner, target) = match run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        let target = db.load_personal_action_for_reconcile(
            &owner,
            &a_load,
            &boot,
            &aid_load,
            active_lease_checker(leases),
        )?;
        Ok((owner, target))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => return action_db_error_response(err, ctx),
    };

    let auth = match resolve_provider_auth(
        ctx,
        &target.connection_id,
        &target.connector_id,
        target.is_oauth_source,
        &target.service_kind,
        &target.account_id,
        false,
    )
    .await
    {
        Ok(a) => a,
        Err((status, code, msg)) => return ctx.err(status, code, &msg),
    };

    let pid_ref = body.provider_result_id.as_deref();
    let spec = build_reconcile_request(&target, &auth, pid_ref);
    let lookup_resp = rt::safe_connector_http_request(
        spec.method,
        &spec.url,
        &spec.headers,
        spec.body.as_deref(),
        ctx,
    )
    .await;

    let verdict = match lookup_resp {
        Ok(resp) => {
            let parsed = serde_json::from_slice::<Value>(&resp.body).unwrap_or(Value::Null);
            interpret_reconcile_response(&target, resp.status, &parsed, pid_ref)
        }
        Err(_) => ReconcileVerdict::Inconclusive,
    };

    let (
        outcome,
        outcome_code,
        external_ref,
        external_link,
        confirmed_start,
        confirmed_end,
        status,
    ) = match verdict {
        ReconcileVerdict::Found(found) => (
            PersonalActionOutcome::Succeeded,
            "reconciled_from_provider",
            Some(found.external_ref),
            found.external_link,
            found.confirmed_start,
            found.confirmed_end,
            StatusCode::OK,
        ),
        ReconcileVerdict::ConfirmedAbsent => (
            PersonalActionOutcome::FailedConfirmed,
            "confirmed_absent_at_provider",
            None,
            None,
            None,
            None,
            StatusCode::OK,
        ),
        ReconcileVerdict::Inconclusive => (
            PersonalActionOutcome::OutcomeUncertain,
            "reconcile_inconclusive",
            None,
            None,
            None,
            None,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    };

    let o_apply = owner.clone();
    let a_apply = actor.clone();
    let aid_apply = target.action_id.clone();
    let ext_apply = external_ref.clone();
    let link_apply = external_link.clone();
    let start_apply = confirmed_start.clone();
    let end_apply = confirmed_end.clone();
    let summary = match run_db(ctx.db, move |db| {
        db.apply_personal_action_reconcile(ApplyReconcilePersonalActionInput {
            owner: &o_apply,
            actor: &a_apply,
            action_id: &aid_apply,
            outcome,
            outcome_code,
            external_ref: ext_apply.as_deref(),
            external_link: link_apply.as_deref(),
            confirmed_start: start_apply.as_deref(),
            confirmed_end: end_apply.as_deref(),
        })
    })
    .await
    {
        Ok(s) => s,
        Err(err) => return action_db_error_response(err, ctx),
    };

    json_response_opts(
        status,
        &json!({
            "reconciled": outcome != PersonalActionOutcome::OutcomeUncertain,
            "state": summary.state,
            "actionId": summary.action_id,
            "effectId": summary.effect_id,
            "externalRef": summary.external_ref,
            "externalLink": summary.external_link,
            "confirmedStart": summary.confirmed_start,
            "confirmedEnd": summary.confirmed_end,
            "outcomeCode": summary.outcome_code,
            "action": summary,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}
