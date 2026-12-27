use af_desk_db::{
    DbError, DeskDb,
    personal_connections::{ReadPermit, ReadPrincipal},
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

use crate::http_primitives::run_db;
use crate::{auth::IngressMode, routes_batch3::Batch3Context, routes_wave0::json_response_opts};

pub(crate) mod actions;
pub(crate) mod calendar;
pub(crate) mod chat;
pub mod device;
pub mod gmail;
pub mod imap;
pub(crate) mod reply_drafts;
pub(crate) mod slack;

const ROOT: &str = "/api/personal-connections/";
pub(crate) const WORKFLOW_PERMISSION: &str = "/api/personal-connections/workflow-permission";
pub(crate) const READ: &str = "/api/personal-connections/read";
pub(crate) const WEB_READ: &str = "/api/personal-connections/web";
pub(crate) const HANDOFF_START: &str = "/api/personal-connections/handoff/start";
pub(crate) const HANDOFF_CLAIM: &str = "/api/personal-connections/handoff/claim";
pub(crate) const HANDOFF_INPUT: &str = "/api/personal-connections/handoff/input";
pub(crate) const HANDOFF_COMPLETE: &str = "/api/personal-connections/handoff/complete";
pub(crate) const HANDOFF_CANCEL: &str = "/api/personal-connections/handoff/cancel";
pub(crate) const HANDOFF_READ: &str = "/api/personal-connections/handoff/read";
pub(crate) const HANDOFF_END_TASK: &str = "/api/personal-connections/handoff/end-task";
pub(crate) const HANDOFF_LOGOUT: &str = "/api/personal-connections/handoff/logout";
const MAX_BODY: usize = 64 * 1024;

pub const MANAGEMENT: &str = "/api/personal-connections/management";
pub(crate) const ALIAS: &str = "/api/personal-connections/alias";

pub(crate) fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn revoke_id<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    if *method != Method::DELETE {
        return None;
    }
    let id = path.strip_prefix(ROOT)?.strip_prefix("revoke/")?;
    identifier(id).then_some(id)
}

pub fn handoff_session_id<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    if *method != Method::GET {
        return None;
    }
    let id = path.strip_prefix(ROOT)?.strip_prefix("handoff/sessions/")?;
    identifier(id).then_some(id)
}

pub fn reject_path(method: &Method, raw: &str, path: &str) -> bool {
    (raw.starts_with(ROOT) || path.starts_with(ROOT))
        && (raw != path
            || !((*method == Method::POST
                && matches!(
                    path,
                    READ | slack::LINK
                        | imap::LINK
                        | WEB_READ
                        | HANDOFF_START
                        | HANDOFF_CLAIM
                        | HANDOFF_INPUT
                        | HANDOFF_COMPLETE
                        | HANDOFF_CANCEL
                        | HANDOFF_READ
                        | HANDOFF_END_TASK
                        | HANDOFF_LOGOUT
                ))
                || (*method == Method::PUT && matches!(path, WORKFLOW_PERMISSION | chat::GRANT))
                || device::matches(method, path)
                || actions::matches_known_path(method, path)
                || reply_drafts::matches_known_path(method, path)
                || crate::personal_host::matches(method, path)
                || crate::routes_batch3::personal_management::matches(method, path)
                || handoff_session_id(method, path).is_some()
                || revoke_id(method, path).is_some()))
}

pub(crate) async fn revoke(id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        );
    }
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let state = ctx.state.clone();
    let id_for_web = id.to_owned();
    let id = id.to_owned();
    let vault = ctx.state.vault();
    let result = run_db(ctx.db, move |db| {
        let (owner, _) = db
            .personal_install_owner(false)?
            .ok_or_else(|| DbError::NotFound {
                code: "personal_connection_not_found",
                message: "Connection not found".into(),
            })?;
        if let Some(web_row) =
            db.mark_personal_web_session_status(&owner, &id_for_web, "revoked")?
        {
            return Ok(RevokeOutcome::WebSession(Box::new(web_row)));
        }
        let mut imap_source = db.personal_connection_imap_source(&owner, &id)?;
        if db.revoke_personal_connection(&owner, &id)? {
            state.personal_reads.clear_connection(&id);
            if let Some((ref connector_id, _)) = imap_source {
                state.personal_reads.clear_connector(connector_id);
            }
            state.personal_oauth.retire(&id);
            let vault = vault
                .filter(|vault| vault.personal_cleanup_available())
                .ok_or(DbError::Poisoned)?;
            if let Some((ref connector_id, ref mut imap_host)) = imap_source
                && imap_host.is_empty()
                && let Some(secrets) =
                    crate::routes_batch3::connectors_runtime::load_connector_secrets(
                        &vault,
                        connector_id,
                    )
                && let Some(host) = secrets.get("imapHost").and_then(serde_json::Value::as_str)
            {
                *imap_host = host.to_owned();
            }
            vault
                .delete_secret(&format!("personal.{id}"))
                .map_err(|_| DbError::Poisoned)?;
            if let Some((ref connector_id, _)) = imap_source {
                crate::routes_batch3::connectors_runtime::delete_connector_secrets_checked(
                    &vault,
                    connector_id,
                )
                .map_err(|_| DbError::Poisoned)?;
            }
            db.finish_personal_cleanup(&owner, &id)?;
        }
        Ok(RevokeOutcome::Connector(imap_source))
    })
    .await;
    match result {
        Ok(RevokeOutcome::WebSession(web_row)) => {
            if let Some(manager) = ctx.state.live_browser() {
                manager
                    .invalidate_active_handoffs_for_account(
                        &web_row.owner,
                        &web_row.origin,
                        &web_row.account_id,
                    )
                    .await;
                manager.wipe_web_session_runtime(&web_row.session_id).await;
            }
            json_response_opts(
                StatusCode::OK,
                &serde_json::json!({
                    "revoked": true,
                    "localSessionWiped": true,
                    "profileDeleted": true,
                    "remoteLogoutSupported": false,
                    "remoteLoggedOut": false,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Ok(RevokeOutcome::Connector(Some((_, imap_host)))) => json_response_opts(
            StatusCode::OK,
            &serde_json::json!({
                "revoked": true,
                "providerRevoked": false,
                "appPasswordRevocationGuidance": imap::app_password_revocation_guidance(&imap_host),
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(RevokeOutcome::Connector(None)) => json_response_opts(
            StatusCode::OK,
            &serde_json::json!({"revoked":true}),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(DbError::NotFound { .. }) => ctx.err(
            StatusCode::NOT_FOUND,
            "personal_connection_not_found",
            "Connection not found",
        ),
        Err(_) => ctx.err(
            StatusCode::SERVICE_UNAVAILABLE,
            "revocation_unconfirmed",
            "Retry connection cleanup",
        ),
    }
}

enum RevokeOutcome {
    WebSession(Box<af_desk_db::personal_web_sessions::PersonalWebSessionRow>),
    Connector(Option<(String, String)>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    connector_id: String,
    request_id: String,
    operation: Operation,
    args: Arguments,
}

#[derive(Clone, Copy, Deserialize)]
enum Operation {
    #[serde(rename = "mail.list")]
    MailList,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::MailList => "mail.list",
        }
    }

    fn accepts(self, kind: &str) -> bool {
        match self {
            Self::MailList => matches!(kind, "gmail" | "imap_smtp"),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    limit: u8,
    cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ReadError {
    Disabled,
    Invalid,
    Denied,
    NotFound,
    Changed,
    Reauthenticate,
    Unavailable,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MailHeader {
    pub subject: String,
    pub sender: String,
    pub received_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderPage {
    items: Vec<MailHeader>,
    next: Option<String>,
    missing: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<MailHeader>,
    pub source: String,
    pub observed_at: chrono::DateTime<chrono::Utc>,
    pub time_zone: &'static str,
    pub status: &'static str,
    pub missing: u16,
    pub next_cursor: Option<String>,
}

pub struct Query {
    pub permit: ReadPermit,
    pub limit: u8,
    pub cursor: Option<String>,
}

struct PageReference {
    who: ReadPrincipal,
    permit: ReadPermit,
    created: Instant,
    next: Option<(String, String)>,
    limit: u8,
    operation: &'static str,
}

#[derive(Default)]
pub struct ReadService {
    gmail: gmail::Cache,
    imap: imap::Cache,
    pub(crate) slack: slack::State,
    references: Mutex<HashMap<String, PageReference>>,
}

impl ReadService {
    pub(crate) fn clear_connection(&self, id: &str) {
        self.gmail.clear(|permit| permit.connection == id);
        self.imap.clear(|permit| permit.connection == id);
        self.imap.clear_connection_id(id);
        self.slack.clear_connection(id);
        self.references
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, entry| entry.permit.connection != id);
    }

    pub(crate) fn clear_connector(&self, id: &str) {
        self.gmail.clear(|permit| permit.connector == id);
        self.imap.clear(|permit| permit.connector == id);
        self.imap.clear_connection_id(id);
        self.slack.clear_connector(id);
        self.references
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, entry| entry.permit.connector != id);
    }

    pub fn source_matches(
        &self,
        source: &str,
        who: &ReadPrincipal,
        query: &Query,
        operation: &str,
    ) -> bool {
        self.references.lock().is_ok_and(|references| {
            references.get(source).is_some_and(|entry| {
                entry.created.elapsed() < Duration::from_secs(120)
                    && &entry.who == who
                    && entry.permit == query.permit
                    && entry.operation == operation
                    && entry.limit == query.limit
            })
        })
    }

    pub fn start(
        &self,
        request: &Request,
        who: &ReadPrincipal,
        permit: ReadPermit,
    ) -> Result<Query, ReadError> {
        if !request.operation.accepts(&permit.kind) {
            return Err(ReadError::Denied);
        }
        let cursor = if let Some(key) = &request.args.cursor {
            let mut references = self.references.lock().map_err(|_| ReadError::Unavailable)?;
            let item = references
                .values_mut()
                .find(|item| item.next.as_ref().is_some_and(|(cursor, _)| cursor == key))
                .ok_or(ReadError::Changed)?;
            if item.created.elapsed() >= Duration::from_secs(120)
                || item.permit != permit
                || &item.who != who
                || item.limit != request.args.limit
                || item.operation != request.operation.name()
            {
                return Err(ReadError::Changed);
            }
            item.next.take().map(|(_, position)| position)
        } else {
            None
        };
        Ok(Query {
            permit,
            limit: request.args.limit,
            cursor,
        })
    }

    fn page(
        &self,
        who: &ReadPrincipal,
        permit: ReadPermit,
        request: &Request,
        raw: Bytes,
    ) -> Result<Page, ReadError> {
        if raw.len() > MAX_BODY {
            return Err(ReadError::Unavailable);
        }
        let data: ProviderPage =
            serde_json::from_slice(&raw).map_err(|_| ReadError::Unavailable)?;
        if data.items.len() > usize::from(request.args.limit)
            || data.items.iter().any(|item| {
                item.subject.len() > 512
                    || item.sender.len() > 320
                    || item
                        .subject
                        .chars()
                        .chain(item.sender.chars())
                        .any(char::is_control)
            })
            || data
                .next
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 2048)
        {
            return Err(ReadError::Unavailable);
        }
        let source = Uuid::new_v4().to_string();
        let mut references = self.references.lock().map_err(|_| ReadError::Unavailable)?;
        references.retain(|_, entry| entry.created.elapsed() < Duration::from_secs(120));
        if references.len() >= 256
            && let Some(key) = references
                .iter()
                .min_by_key(|(_, item)| item.created)
                .map(|(key, _)| key.clone())
        {
            references.remove(&key);
        }
        let next = data
            .next
            .map(|position| (Uuid::new_v4().to_string(), position));
        let next_cursor = next.as_ref().map(|(cursor, _)| cursor.clone());
        references.insert(
            source.clone(),
            PageReference {
                who: who.clone(),
                permit,
                next,
                created: Instant::now(),
                limit: request.args.limit,
                operation: request.operation.name(),
            },
        );
        Ok(Page {
            items: data.items,
            source,
            observed_at: chrono::Utc::now(),
            time_zone: "UTC",
            status: if data.missing == 0 { "ok" } else { "partial" },
            missing: data.missing,
            next_cursor,
        })
    }

    pub async fn execute<T>(
        &self,
        db: &DeskDb,
        who: &ReadPrincipal,
        enabled: impl Fn() -> bool,
        body: &[u8],
        dispatch: impl FnOnce(Query) -> tokio::sync::oneshot::Receiver<Result<Bytes, ReadError>>,
        publish: impl FnOnce(Page) -> T,
    ) -> Result<T, ReadError> {
        if !enabled() {
            return Err(ReadError::Disabled);
        }
        if body.len() > 4096 {
            return Err(ReadError::Invalid);
        }
        let r: Request = serde_json::from_slice(body).map_err(|_| ReadError::Invalid)?;
        if !identifier(&r.connector_id)
            || !identifier(&r.request_id)
            || !(1..=20).contains(&r.args.limit)
        {
            return Err(ReadError::Invalid);
        }
        let op = r.operation.name();
        let (permit, pending) = db
            .with_personal_read(&r.connector_id, who, op, None, |permit| {
                if !enabled() {
                    return Err(ReadError::Disabled);
                }
                let query = self.start(&r, who, permit.clone())?;
                Ok((permit, dispatch(query)))
            })
            .map_err(|error| match error {
                DbError::NotFound { .. } => ReadError::NotFound,
                DbError::Forbidden { .. } => ReadError::Denied,
                _ => ReadError::Unavailable,
            })??;
        let response = tokio::time::timeout(Duration::from_secs(10), pending)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(Err(ReadError::Unavailable));
        db.with_personal_read(&r.connector_id, who, op, Some(&permit), |current| {
            if !enabled() {
                return Err(ReadError::Disabled);
            }
            self.page(who, current, &r, response?).map(publish)
        })
        .map_err(|_| ReadError::Changed)?
    }
}
