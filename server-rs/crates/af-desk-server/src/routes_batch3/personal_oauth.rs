use super::{
    Batch3Context,
    connectors_runtime::{self as rt, safe_connector_http_request, with_no_store},
};
use crate::{
    auth::IngressMode,
    routes_wave0::json_response_opts,
    vault::{ServerVault, Zeroizing},
};
use af_desk_db::{
    DbError,
    personal_oauth::{Impact, Link, Owner},
    write::now_millis,
};
use af_vault::Zeroize;
use bytes::Bytes;
use http::{Method, Response, StatusCode};
use http_body_util::Full;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};
use url::Url;

type Reply = Response<Full<Bytes>>;
type ResultOf<T> = Result<T, Error>;
use crate::personal_connections::calendar;
use rt::GMAIL_READ_SCOPE as READ;
const TTL: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
pub enum Error {
    Invalid,
    Missing,
    Changed,
    Storage,
    Temporary,
    Expired,
    Scope,
    Denied,
    NoRefresh,
    Revoked,
    AccountMismatch,
}

impl Error {
    fn response(self, ctx: &Batch3Context<'_>) -> Reply {
        let (status, code) = match self {
            Self::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_oauth_input"),
            Self::Missing => (StatusCode::NOT_FOUND, "personal_connection_not_found"),
            Self::Changed => (StatusCode::CONFLICT, "permission_changed"),
            Self::Storage => (
                StatusCode::SERVICE_UNAVAILABLE,
                "protected_storage_unavailable",
            ),
            Self::Temporary => (StatusCode::SERVICE_UNAVAILABLE, "source_unavailable"),
            Self::Expired => (StatusCode::CONFLICT, "reauth_required"),
            Self::Scope => (StatusCode::FORBIDDEN, "insufficient_scope"),
            Self::Denied => (StatusCode::FORBIDDEN, "owner_required"),
            Self::NoRefresh => (StatusCode::CONFLICT, "refresh_missing"),
            Self::AccountMismatch => (StatusCode::CONFLICT, "account_mismatch"),
            Self::Revoked => (StatusCode::CONFLICT, "grant_revoked"),
        };
        ctx.err(status, code, "Personal account request failed")
    }
}

type PendingRefresh = std::sync::Weak<tokio::sync::watch::Receiver<Option<ResultOf<Value>>>>;

#[derive(Default)]
pub(crate) struct State {
    observations: Mutex<HashMap<String, (i64, Observation)>>,
    refreshes: Mutex<HashMap<Link, PendingRefresh>>,
    logins: Mutex<HashMap<String, Login>>,
    previews: Mutex<HashMap<String, Preview>>,
}
#[derive(Clone, Default)]
pub(crate) struct Observation(Arc<std::sync::atomic::AtomicU8>);

impl Observation {
    pub(crate) fn note(&self, status: u16) {
        if status == 401 {
            self.0.store(2, Ordering::Release);
        }
        if status == 200 {
            let _ = self
                .0
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire);
        }
    }
    fn label(&self) -> &'static str {
        match self.0.load(Ordering::Acquire) {
            1 => "verified",
            2 => "reauth_required",
            _ => "unknown",
        }
    }
}

impl State {
    fn observation(&self, id: &str, version: i64) -> ResultOf<Observation> {
        let mut map = self.observations.lock().map_err(|_| Error::Temporary)?;
        let record = map
            .entry(id.to_owned())
            .or_insert_with(|| (version, Observation::default()));
        if record.0 > version {
            return Err(Error::Changed);
        }
        if record.0 < version {
            record.0 = version;
        }
        Ok(record.1.clone())
    }

    pub(crate) fn retire(&self, id: &str) {
        if let Ok(mut map) = self.observations.lock() {
            map.remove(id);
        }
    }
}
struct Preview {
    impact: Impact,
    expires: Instant,
}
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

struct Login {
    kind: String,
    write_scope: bool,
    target_connection: Option<Link>,
    instance: Option<String>,
    cancelled: Arc<AtomicBool>,
    owner: Owner,
    connector: String,
    session: Zeroizing<String>,
    expires: Instant,
    callback: oneshot::Receiver<Option<Zeroizing<String>>>,
    task: JoinHandle<()>,
    verifier: Zeroizing<String>,
    redirect: String,
    client: String,
    secret: Option<Zeroizing<String>>,
    remember: bool,
}
impl Drop for Login {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl State {
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn expire(&self) {
        self.logins.lock().unwrap().clear();
        self.previews.lock().unwrap().clear();
    }
}

fn parse_return(
    req: &http::Request<hyper::body::Incoming>,
    host: &str,
    state: &str,
) -> Option<Option<Zeroizing<String>>> {
    if req.method() != Method::GET
        || req.uri().path() != "/oauth/callback"
        || req.uri().authority().is_some()
        || req.headers().get_all("host").iter().count() != 1
        || req.headers().get("host")?.to_str().ok()? != host
        || req.headers().contains_key("origin")
        || req.headers().contains_key("transfer-encoding")
        || req.headers().contains_key("content-length")
    {
        return None;
    }
    let mut matched = false;
    let mut result = None;
    for (key, value) in url::form_urlencoded::parse(req.uri().query()?.as_bytes()) {
        match key.as_ref() {
            "state" if !matched && bool::from(value.as_bytes().ct_eq(state.as_bytes())) => {
                matched = true
            }
            "code"
                if result.is_none()
                    && !value.is_empty()
                    && value.len() <= 2048
                    && !value.chars().any(char::is_control) =>
            {
                result = Some(Some(Zeroizing::new(value.into_owned())))
            }
            "error" if result.is_none() => result = Some(None),
            "state" | "code" | "error" => return None,
            _ => {}
        }
    }
    if matched { result } else { None }
}

async fn receive(
    listener: TcpListener,
    host: String,
    state: String,
    tx: oneshot::Sender<Option<Zeroizing<String>>>,
    cancelled: Arc<AtomicBool>,
) {
    let sender = Mutex::new(Some(tx));
    while sender.lock().is_ok_and(|s| s.is_some()) {
        let Ok((socket, peer)) = listener.accept().await else {
            return;
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let service = hyper::service::service_fn(|req| {
            let result = parse_return(&req, &host, &state);
            let mut response = Response::new(Full::new(Bytes::from_static(b"Return to Desk.")));
            if let Some(value) = result {
                if let Some(tx) = sender.lock().unwrap().take() {
                    cancelled.store(value.is_none(), Ordering::Release);
                    let _ = tx.send(value);
                }
            } else {
                *response.status_mut() = StatusCode::BAD_REQUEST;
            }
            response.headers_mut().insert(
                "referrer-policy",
                http::HeaderValue::from_static("no-referrer"),
            );
            std::future::ready(Ok::<_, std::convert::Infallible>(with_no_store(response)))
        });
        let mut builder = hyper::server::conn::http1::Builder::new();
        builder.keep_alive(false).max_buf_size(8192);
        let _ = tokio::time::timeout(
            Duration::from_secs(3),
            builder.serve_connection(hyper_util::rt::TokioIo::new(socket), service),
        )
        .await;
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    personal: bool,
    kind: String,
    client_id: Option<String>,
    client_secret: Option<String>,
    #[serde(default)]
    remember_secrets: bool,
    #[serde(default)]
    write_scope: bool,
    #[serde(default)]
    connection_id: Option<String>,
}

pub async fn start(ctx: &Batch3Context<'_>, cid: &str, owner: Owner) -> ResultOf<Value> {
    let input: Start = serde_json::from_slice(ctx.body).map_err(|_| Error::Invalid)?;
    if !input.personal {
        return Err(Error::Invalid);
    }
    let scopes = required_scopes(&input.kind, input.write_scope)?;
    let target_connection = match input.connection_id.as_deref() {
        Some(conn_id) => {
            if !input.write_scope
                || input.kind != "google_calendar"
                || !crate::personal_connections::identifier(conn_id)
            {
                return Err(Error::Invalid);
            }
            let link = ctx
                .db
                .oauth_link(&owner, cid, conn_id)
                .map_err(|_| Error::Missing)?;
            if link.kind != "google_calendar" {
                return Err(Error::Invalid);
            }
            Some(link)
        }
        None => None,
    };
    let instance = ctx
        .db
        .google_source(&owner, cid, &input.kind)
        .map_err(|_| Error::Changed)?;
    let (client, secret) = rt::env_oauth_client_pair("gmail");
    let (client, secret) = match input.client_id {
        Some(id) => (id, input.client_secret),
        None if input.client_secret.is_none() => (client.ok_or(Error::Invalid)?, secret),
        _ => return Err(Error::Invalid),
    };
    if !(4..=512).contains(&client.len())
        || !client
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        || secret
            .as_ref()
            .is_some_and(|v| v.is_empty() || v.len() > 1024)
    {
        return Err(Error::Invalid);
    }
    let (auth, _, _) = rt::oauth_provider_defaults("gmail", false).ok_or(Error::Invalid)?;
    let nonce = rt::random_hex(24).map_err(|_| Error::Temporary)?;
    let session = Zeroizing::new(rt::random_hex(32).map_err(|_| Error::Temporary)?);
    let (verifier, challenge) = rt::pkce().map_err(|_| Error::Temporary)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| Error::Temporary)?;
    let host = listener
        .local_addr()
        .map_err(|_| Error::Temporary)?
        .to_string();
    let redirect = format!("http://{host}/oauth/callback");
    let scope_param = scopes.join(" ");
    let mut url = Url::parse(auth).map_err(|_| Error::Invalid)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client)
        .append_pair("redirect_uri", &redirect)
        .append_pair("scope", &scope_param)
        .append_pair("include_granted_scopes", "false")
        .append_pair("state", &nonce)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent select_account")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    let now = Instant::now();
    let mut map = ctx
        .state
        .personal_oauth
        .logins
        .lock()
        .map_err(|_| Error::Temporary)?;
    map.retain(|_, v| v.expires > now && !v.cancelled.load(Ordering::Acquire));
    if map.values().any(|v| v.connector == cid) {
        return Err(Error::Changed);
    }
    if map.len() >= 64 {
        return Err(Error::Temporary);
    }
    let response = json!({"state":nonce,"session":session.as_str(),"redirectUri":redirect,"authorizeUrl":url.as_str(),"expiresAt":now_millis()+600000,"scopes":scopes,"mode":"loopback"});
    let (tx, callback) = oneshot::channel();
    let state = nonce.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let signal = cancelled.clone();
    let weak = Arc::downgrade(ctx.state);
    let task = tokio::spawn(async move {
        let deadline = tokio::time::Instant::from_std(now + TTL);
        let _ =
            tokio::time::timeout_at(deadline, receive(listener, host, state.clone(), tx, signal))
                .await;
        tokio::time::sleep_until(deadline).await;
        if let Some(runtime) = weak.upgrade()
            && let Ok(mut map) = runtime.personal_oauth.logins.lock()
        {
            map.remove(&state);
        }
    });
    map.insert(
        nonce,
        Login {
            kind: input.kind,
            write_scope: input.write_scope,
            target_connection,
            instance,
            cancelled,
            owner,
            connector: cid.into(),
            session,
            expires: now + TTL,
            callback,
            task,
            verifier,
            redirect,
            client,
            secret: secret.map(Zeroizing::new),
            remember: input.remember_secrets,
        },
    );
    Ok(response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Complete {
    personal: bool,
    state: String,
    session: String,
}

fn consume(
    ctx: &Batch3Context<'_>,
    owner: &Owner,
    cid: &str,
) -> ResultOf<Option<(Login, Zeroizing<String>)>> {
    let input: Complete = serde_json::from_slice(ctx.body).map_err(|_| Error::Invalid)?;
    let mut map = ctx
        .state
        .personal_oauth
        .logins
        .lock()
        .map_err(|_| Error::Temporary)?;
    let pending = map.get_mut(&input.state).ok_or(Error::Changed)?;
    if !input.personal
        || pending.owner != *owner
        || pending.connector != cid
        || !bool::from(pending.session.as_bytes().ct_eq(input.session.as_bytes()))
    {
        return Err(Error::Invalid);
    }
    if pending.expires <= Instant::now() {
        map.remove(&input.state);
        return Err(Error::Expired);
    }
    let code = match pending.callback.try_recv() {
        Err(oneshot::error::TryRecvError::Empty) => return Ok(None),
        Ok(Some(code)) => code,
        _ => {
            map.remove(&input.state);
            return Err(Error::Expired);
        }
    };
    Ok(Some((
        map.remove(&input.state).ok_or(Error::Invalid)?,
        code,
    )))
}

fn cancel_login(ctx: &Batch3Context<'_>, owner: &Owner, cid: &str) -> ResultOf<Value> {
    let input: Complete = serde_json::from_slice(ctx.body).map_err(|_| Error::Invalid)?;
    let mut map = ctx
        .state
        .personal_oauth
        .logins
        .lock()
        .map_err(|_| Error::Temporary)?;
    let pending = map.get(&input.state).ok_or(Error::Changed)?;
    if !input.personal
        || pending.owner != *owner
        || pending.connector != cid
        || !bool::from(pending.session.as_bytes().ct_eq(input.session.as_bytes()))
    {
        return Err(Error::Invalid);
    }
    if let Some(login) = map.remove(&input.state) {
        login.cancelled.store(true, Ordering::Release);
        login.task.abort();
    }
    Ok(json!({"cancelled": true}))
}
#[derive(Serialize, Deserialize)]
struct Grant {
    #[serde(default = "legacy_kind")]
    kind: String,
    subject: String,
    client: String,
    secret: Option<String>,
    access: String,
    refresh: Option<String>,
    expires: i64,
    scopes: Vec<String>,
    remember: bool,
}

impl Drop for Grant {
    fn drop(&mut self) {
        self.secret.zeroize();
        self.access.zeroize();
        self.refresh.zeroize();
    }
}

pub(crate) fn endpoint(ctx: &Batch3Context<'_>, url: &str) -> String {
    #[cfg(any(test, feature = "test-support"))]
    if ctx
        .state
        .connector_egress_override("connector.test.example:80")
        .is_some()
    {
        return format!(
            "http://connector.test.example{}",
            Url::parse(url).unwrap().path()
        );
    }
    let _ = ctx;
    url.into()
}

fn form(fields: &[(&str, &str)]) -> Zeroizing<String> {
    Zeroizing::new(
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields.iter().copied())
            .finish(),
    )
}

async fn token(
    ctx: &Batch3Context<'_>,
    fields: &[(&str, &str)],
    client: &str,
    secret: Option<&str>,
) -> ResultOf<Value> {
    let mut fields = fields.to_vec();
    fields.push(("client_id", client));
    if let Some(value) = secret {
        fields.push(("client_secret", value));
    }
    let body = form(&fields);
    let res = safe_connector_http_request(
        "POST",
        &endpoint(ctx, rt::GOOGLE_TOKEN_URL),
        &[(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        Some(&body),
        ctx,
    )
    .await
    .map_err(|_| Error::Temporary)?;
    if res.body.len() > 32768 {
        return Err(Error::Temporary);
    }
    let value: Value = serde_json::from_slice(&res.body).map_err(|_| Error::Temporary)?;
    match res.status {
        200 => Ok(value),
        400 | 401 if value["error"] == "invalid_grant" => Err(Error::Revoked),
        _ => Err(Error::Temporary),
    }
}

fn token_text(value: &Value) -> ResultOf<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 8192 && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or(Error::Temporary)
}

fn legacy_kind() -> String {
    "gmail".into()
}

fn required_scopes(kind: &str, write_scope: bool) -> ResultOf<&'static [&'static str]> {
    match (kind, write_scope) {
        ("gmail", false) => Ok(&["openid", READ]),
        ("google_calendar", false) => Ok(&["openid", calendar::SCOPE]),
        ("google_calendar", true) => Ok(&["openid", calendar::SCOPE, calendar::WRITE_SCOPE]),
        _ => Err(Error::Invalid),
    }
}

fn valid_exact_scopes(scopes: &[String], expected: &[&str]) -> bool {
    scopes.len() == expected.len()
        && expected
            .iter()
            .all(|required| scopes.iter().any(|v| v == required))
}

fn valid_scopes(grant: &Grant) -> bool {
    match grant.kind.as_str() {
        "gmail" => ["openid", READ]
            .iter()
            .all(|required| grant.scopes.iter().any(|v| v == required)),
        "google_calendar" => {
            valid_exact_scopes(&grant.scopes, &["openid", calendar::SCOPE])
                || valid_exact_scopes(
                    &grant.scopes,
                    &["openid", calendar::SCOPE, calendar::WRITE_SCOPE],
                )
        }
        _ => false,
    }
}

async fn update(
    ctx: &Batch3Context<'_>,
    mut grant: Grant,
    data: Value,
    write_scope: bool,
) -> ResultOf<Grant> {
    if !data["token_type"]
        .as_str()
        .is_some_and(|v| v.eq_ignore_ascii_case("bearer"))
    {
        return Err(Error::Temporary);
    }
    grant.access.zeroize();
    grant.access = token_text(&data["access_token"])?.into();
    if let Some(value) = data.get("refresh_token") {
        grant.refresh.zeroize();
        grant.refresh = Some(token_text(value)?.into());
    }
    let ttl = data["expires_in"]
        .as_i64()
        .filter(|n| (1..=86400).contains(n))
        .ok_or(Error::Temporary)?;
    grant.expires = now_millis() + ttl * 1000;
    if let Some(scopes) = data.get("scope") {
        grant.scopes = scopes
            .as_str()
            .ok_or(Error::Scope)?
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect();
    }
    let expected = required_scopes(&grant.kind, write_scope)?;
    let scopes_ok = if grant.kind == "google_calendar" {
        valid_exact_scopes(&grant.scopes, expected)
    } else {
        valid_scopes(&grant)
    };
    if !scopes_ok {
        return Err(Error::Scope);
    }
    let url = endpoint(ctx, "https://openidconnect.googleapis.com/v1/userinfo");
    let headers = [("Authorization".into(), format!("Bearer {}", grant.access))];
    let reply = safe_connector_http_request("GET", &url, &headers, None, ctx)
        .await
        .map_err(|_| Error::Temporary)?;
    if reply.status == 401 {
        return Err(Error::Expired);
    }
    if reply.status != 200 || reply.body.len() > 16384 {
        return Err(Error::Temporary);
    }
    let identity: Value = serde_json::from_slice(&reply.body).map_err(|_| Error::Temporary)?;
    let subject = token_text(&identity["sub"])?;
    if subject.len() > 255 || (!grant.subject.is_empty() && grant.subject != subject) {
        return Err(Error::AccountMismatch);
    }
    grant.subject = subject.into();
    Ok(grant)
}

impl Grant {
    fn save(&self, vault: &ServerVault, id: &str) -> ResultOf<()> {
        let raw = Zeroizing::new(serde_json::to_string(self).map_err(|_| Error::Storage)?);
        vault
            .store_personal_grant(id, &raw, self.remember)
            .map_err(|_| Error::Storage)
    }
    fn load(vault: &ServerVault, link: &Link) -> ResultOf<Self> {
        let raw = vault
            .get_secret(&format!("personal.{}", link.id))
            .ok_or(Error::Expired)?;
        let grant: Self = serde_json::from_str(&raw).map_err(|_| Error::Storage)?;
        if grant.kind != link.kind || grant.subject != link.subject || !valid_scopes(&grant) {
            return Err(Error::Changed);
        }
        Ok(grant)
    }
    fn public(&self, id: &str) -> Value {
        json!({"connectionId":id,"scopes":self.scopes,"expiresAt":self.expires,"remembered":self.remember,"canRefresh":self.refresh.is_some()})
    }
}

pub(crate) fn quota_limited(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body).ok().is_some_and(|v| {
        v["error"]["errors"].as_array().is_some_and(|e| {
            e.iter().any(|item| {
                matches!(
                    item["reason"].as_str(),
                    Some(
                        "quotaExceeded"
                            | "rateLimitExceeded"
                            | "userRateLimitExceeded"
                            | "dailyLimitExceeded"
                    )
                )
            })
        })
    })
}

pub(super) fn connection_status(
    state: &State,
    vault: Option<&ServerVault>,
    link: &Link,
    suspended: bool,
) -> Value {
    let mut v = local_status(vault, link, suspended);
    let label = state
        .observations
        .lock()
        .ok()
        .and_then(|map| {
            map.get(&link.id)
                .filter(|(version, _)| *version <= link.version)
                .map(|(_, obs)| obs.label())
        })
        .unwrap_or("unknown");
    v["providerStatus"] = json!(label);
    if label == "reauth_required" {
        v["status"] = json!(label);
    }
    v
}

fn local_status(vault: Option<&ServerVault>, link: &Link, suspended: bool) -> Value {
    if suspended {
        return json!({"status":"insufficient_scope"});
    }
    let Some(vault) = vault else {
        return json!({"status":"source_unavailable"});
    };
    match Grant::load(vault, link) {
        Ok(grant) => {
            let mut v = grant.public(&link.id);
            v["status"] = json!(if grant.expires > now_millis() + 30000 {
                "connected"
            } else if grant.refresh.is_some() {
                "refresh_required"
            } else {
                "reauth_required"
            });
            v
        }
        Err(Error::Expired | Error::Changed) => json!({"status":"reauth_required"}),
        Err(_) => json!({"status":"source_unavailable"}),
    }
}

pub(crate) fn google_access(
    ctx: &Batch3Context<'_>,
    permit: &af_desk_db::personal_connections::ReadPermit,
) -> Result<(Zeroizing<String>, Observation), crate::personal_connections::ReadError> {
    use crate::personal_connections::ReadError;
    let vault = ctx.state.vault().ok_or(ReadError::Unavailable)?;
    let raw = vault
        .get_secret(&format!("personal.{}", permit.connection))
        .ok_or(ReadError::Reauthenticate)?;
    let grant: Grant = serde_json::from_str(&raw).map_err(|_| ReadError::Unavailable)?;
    if grant.subject != permit.account || grant.kind != permit.kind || !valid_scopes(&grant) {
        return Err(ReadError::Denied);
    }
    if grant.expires <= now_millis() {
        return Err(ReadError::Reauthenticate);
    }
    let observed = ctx
        .state
        .personal_oauth
        .observation(&permit.connection, permit.permission_version())
        .map_err(|_| ReadError::Unavailable)?;
    Ok((Zeroizing::new(grant.access.clone()), observed))
}

pub(crate) fn google_calendar_write_access(
    ctx: &Batch3Context<'_>,
    connection_id: &str,
    expected_account: Option<&str>,
) -> Result<Zeroizing<String>, (StatusCode, &'static str, String)> {
    let vault = ctx.state.vault().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "protected_storage_unavailable",
            "Protected storage unavailable".to_string(),
        )
    })?;
    let raw = vault
        .get_secret(&format!("personal.{connection_id}"))
        .ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                "reauth_required",
                "Personal calendar credentials are missing".to_string(),
            )
        })?;
    let grant: Grant = serde_json::from_str(&raw).map_err(|_| {
        (
            StatusCode::CONFLICT,
            "reauth_required",
            "Personal calendar credentials are unreadable".to_string(),
        )
    })?;
    if grant.kind != "google_calendar" {
        return Err((
            StatusCode::FORBIDDEN,
            "insufficient_scope",
            "Calendar write OAuth scope is required".to_string(),
        ));
    }
    if let Some(acct) = expected_account
        && grant.subject != acct
    {
        return Err((
            StatusCode::CONFLICT,
            "permission_changed",
            "Personal calendar account does not match approved action".to_string(),
        ));
    }
    if !valid_exact_scopes(
        &grant.scopes,
        &["openid", calendar::SCOPE, calendar::WRITE_SCOPE],
    ) {
        return Err((
            StatusCode::FORBIDDEN,
            "insufficient_scope",
            "Explicit calendar write OAuth scope is required".to_string(),
        ));
    }
    if grant.expires <= now_millis() || grant.access.trim().is_empty() {
        return Err((
            StatusCode::CONFLICT,
            "reauth_required",
            "Personal calendar OAuth token expired".to_string(),
        ));
    }
    Ok(Zeroizing::new(grant.access.clone()))
}

async fn complete(
    ctx: &Batch3Context<'_>,
    owner: &Owner,
    cid: &str,
    vault: &ServerVault,
) -> ResultOf<Option<Value>> {
    let Some((login, code)) = consume(ctx, owner, cid)? else {
        return Ok(None);
    };
    if ctx
        .db
        .google_source(owner, cid, &login.kind)
        .map_err(|_| Error::Changed)?
        != login.instance
    {
        return Err(Error::Changed);
    }
    let secret = login.secret.as_ref().map(|v| v.as_str());
    let fields = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", login.redirect.as_str()),
        ("code_verifier", login.verifier.as_str()),
    ];
    let response = token(ctx, &fields, &login.client, secret).await?;
    let grant = update(
        ctx,
        Grant {
            kind: login.kind.clone(),
            subject: login
                .target_connection
                .as_ref()
                .map(|link| link.subject.clone())
                .unwrap_or_default(),
            client: login.client.clone(),
            secret: secret.map(str::to_owned),
            access: String::new(),
            refresh: None,
            expires: 0,
            scopes: vec![],
            remember: login.remember,
        },
        response,
        login.write_scope,
    )
    .await?;
    if login.expires <= Instant::now() {
        return Err(Error::Expired);
    }
    if let Some(ref link) = login.target_connection {
        let result = ctx
            .db
            .upgrade_google_oauth_connection(link, &grant.subject, || {
                grant.save(vault, &link.id).map_err(|_| DbError::Poisoned)?;
                ctx.state.personal_oauth.retire(&link.id);
                Ok(())
            });
        return match result {
            Ok(()) => Ok(Some(grant.public(&link.id))),
            Err(DbError::Conflict { .. }) => Err(Error::Changed),
            Err(_) => Err(Error::Storage),
        };
    }
    let mut saved = None;
    let result = ctx.db.link_google_service(
        owner,
        cid,
        &login.kind,
        &grant.subject,
        login.instance.as_deref(),
        |id| {
            grant.save(vault, id).map_err(|_| DbError::Poisoned)?;
            saved = Some(id.to_owned());
            Ok(())
        },
    );
    match result {
        Ok(id) => Ok(Some(grant.public(&id))),
        Err(error) => {
            if let Some(id) = saved {
                vault
                    .delete_secret(&format!("personal.{id}"))
                    .map_err(|_| Error::Storage)?;
            }
            Err(if matches!(error, DbError::Conflict { .. }) {
                Error::Changed
            } else {
                Error::Storage
            })
        }
    }
}

async fn refresh(ctx: &Batch3Context<'_>, link: &Link, vault: &ServerVault) -> ResultOf<Value> {
    let (shared, leader) = {
        let mut pending = ctx
            .state
            .personal_oauth
            .refreshes
            .lock()
            .map_err(|_| Error::Temporary)?;
        pending.retain(|_, v| v.strong_count() > 0);
        if let Some(current) = pending.get(link).and_then(std::sync::Weak::upgrade) {
            (current, None)
        } else {
            let (tx, rx) = tokio::sync::watch::channel(None);
            let current = Arc::new(rx);
            pending.insert(link.clone(), Arc::downgrade(&current));
            (current, Some(tx))
        }
    };
    let result = if let Some(tx) = leader {
        let result = refresh_once(ctx, link, vault).await;
        tx.send_replace(Some(result.clone()));
        result?
    } else {
        let mut waiter = shared.as_ref().clone();
        let reply = waiter
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Error::Temporary)?;
        reply.clone().ok_or(Error::Temporary)??
    };
    ctx.db
        .with_current_oauth(link, || result)
        .map_err(|_| Error::Changed)
}

fn disable(ctx: &Batch3Context<'_>, link: &Link, vault: &ServerVault) -> ResultOf<()> {
    if ctx
        .db
        .revoke_personal_connection(&link.owner.account, &link.id)
        .map_err(|_| Error::Changed)?
    {
        ctx.state.personal_reads.clear_connection(&link.id);
        ctx.state.personal_oauth.retire(&link.id);
        if !vault.personal_cleanup_available() {
            return Err(Error::Storage);
        }
        vault
            .delete_secret(&format!("personal.{}", link.id))
            .map_err(|_| Error::Storage)?;
        ctx.db
            .finish_personal_cleanup(&link.owner.account, &link.id)
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

async fn refresh_once(
    ctx: &Batch3Context<'_>,
    link: &Link,
    vault: &ServerVault,
) -> ResultOf<Value> {
    let guard = ctx
        .state
        .card_commit_lock("personal_oauth_refresh", &link.id);
    let _lock = guard.lock().await;
    let grant = ctx
        .db
        .with_current_oauth(link, || Grant::load(vault, link))
        .map_err(|_| Error::Changed)??;
    let rejected = ctx
        .db
        .with_current_oauth(link, || {
            ctx.state.personal_oauth.observation(&link.id, link.version)
        })
        .map_err(|_| Error::Changed)??
        .label()
        == "reauth_required";
    if !rejected && grant.expires > now_millis() + 30000 {
        return Ok(grant.public(&link.id));
    }
    let refresh = grant.refresh.as_deref().ok_or(Error::NoRefresh)?;
    let response = token(
        ctx,
        &[("grant_type", "refresh_token"), ("refresh_token", refresh)],
        &grant.client,
        grant.secret.as_deref(),
    )
    .await;
    ctx.db
        .with_current_oauth(link, || ())
        .map_err(|_| Error::Changed)?;
    let response = match response {
        Err(Error::Revoked) => {
            disable(ctx, link, vault)?;
            return Err(Error::Revoked);
        }
        result => result?,
    };
    let had_write =
        grant.kind == "google_calendar" && grant.scopes.iter().any(|s| s == calendar::WRITE_SCOPE);
    let grant = match update(ctx, grant, response, had_write).await {
        Err(error @ (Error::Scope | Error::Expired)) => {
            ctx.db
                .suspend_personal_oauth(link)
                .map_err(|_| Error::Changed)?;
            ctx.state.personal_reads.clear_connection(&link.id);
            return Err(error);
        }
        Err(error @ Error::AccountMismatch) => {
            disable(ctx, link, vault)?;
            return Err(error);
        }
        result => result?,
    };
    ctx.db
        .with_current_oauth(link, || {
            grant.save(vault, &link.id)?;
            ctx.state.personal_oauth.retire(&link.id);
            Ok::<(), Error>(())
        })
        .map_err(|_| Error::Changed)??;
    Ok(grant.public(&link.id))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    connection_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Confirm {
    connection_id: String,
    preview_id: String,
    confirm: bool,
}

fn preview(ctx: &Batch3Context<'_>, owner: &Owner, cid: &str, id: &str) -> ResultOf<Value> {
    let impact = ctx
        .db
        .oauth_impact(owner, cid, id)
        .map_err(|_| Error::Missing)?;
    let key = rt::random_hex(24).map_err(|_| Error::Temporary)?;
    let mut map = ctx
        .state
        .personal_oauth
        .previews
        .lock()
        .map_err(|_| Error::Temporary)?;
    let now = Instant::now();
    map.retain(|_, entry| entry.expires > now);
    if map.len() >= 128 {
        return Err(Error::Temporary);
    }
    let value = json!({"previewId":key,"expiresInSeconds":60,"affected":impact.related.iter().map(|(id,cid,_)|json!({"connectionId":id,"connectorId":cid})).collect::<Vec<_>>(),"possiblyShared":impact.legacy,"otherProjectClientsMayRequireReauthentication":true});
    map.insert(
        key,
        Preview {
            impact,
            expires: now + Duration::from_secs(60),
        },
    );
    Ok(value)
}

async fn revoke(
    ctx: &Batch3Context<'_>,
    owner: &Owner,
    cid: &str,
    vault: &ServerVault,
) -> ResultOf<Value> {
    let request: Confirm = serde_json::from_slice(ctx.body).map_err(|_| Error::Invalid)?;
    let preview = ctx
        .state
        .personal_oauth
        .previews
        .lock()
        .map_err(|_| Error::Temporary)?
        .remove(&request.preview_id)
        .ok_or(Error::Changed)?;
    let link = &preview.impact.target;
    if !request.confirm
        || preview.expires <= Instant::now()
        || link.connector != cid
        || link.id != request.connection_id
        || &link.owner != owner
    {
        return Err(Error::Changed);
    }
    let guard = ctx
        .state
        .card_commit_lock("personal_oauth_refresh", &link.id);
    let lock = guard.try_lock();
    ctx.db
        .confirm_oauth_revoke(&preview.impact)
        .map_err(|_| Error::Changed)?;
    ctx.state.personal_reads.clear_connection(&link.id);
    ctx.state.personal_oauth.retire(&link.id);
    let grant = lock
        .is_ok()
        .then(|| Grant::load(vault, link).ok())
        .flatten();
    let cleaned = vault.personal_cleanup_available()
        && vault
            .delete_secret(&format!("personal.{}", link.id))
            .is_ok()
        && ctx
            .db
            .finish_personal_cleanup(&owner.account, &link.id)
            .is_ok();
    let remote = if let Some(grant) = grant {
        let body = form(&[("token", grant.refresh.as_deref().unwrap_or(&grant.access))]);
        let url = endpoint(ctx, "https://oauth2.googleapis.com/revoke");
        match safe_connector_http_request(
            "POST",
            &url,
            &[(
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            )],
            Some(&body),
            ctx,
        )
        .await
        {
            Ok(r) if r.status == 200 => "accepted",
            Ok(r) if (400..500).contains(&r.status) => "failed",
            _ => "unknown",
        }
    } else {
        "unknown"
    };
    Ok(
        json!({"accessBlocked":true,"localDeleted":cleaned,"remote":remote,"providerSettings":"https://myaccount.google.com/connections","otherProjectClientsMayRequireReauthentication":true}),
    )
}

async fn route(ctx: &Batch3Context<'_>, cid: &str, action: &str) -> ResultOf<Option<Value>> {
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return Err(Error::Denied);
    }
    if !af_desk_db::is_valid_connector_id(cid) || ctx.raw_query.is_some() || ctx.body.len() > 8192 {
        return Err(Error::Invalid);
    }
    let owner = ctx
        .db
        .oauth_owner(action == "oauth/start")
        .map_err(|_| Error::Missing)?;
    let vault = ctx.state.vault().ok_or(Error::Storage)?;
    let value = match action {
        "oauth/start" | "oauth/complete" | "oauth/cancel" => {
            let gate = ctx.state.card_commit_lock("personal_oauth_login", cid);
            let _login = gate.try_lock().map_err(|_| Error::Changed)?;
            if action == "oauth/start" {
                start(ctx, cid, owner).await?
            } else if action == "oauth/cancel" {
                cancel_login(ctx, &owner, cid)?
            } else {
                return complete(ctx, &owner, cid, &vault).await;
            }
        }
        "oauth/revoke" => revoke(ctx, &owner, cid, &vault).await?,
        "oauth/revoke-preview" | "oauth/refresh" => {
            let target: Target = serde_json::from_slice(ctx.body).map_err(|_| Error::Invalid)?;
            if action == "oauth/revoke-preview" {
                preview(ctx, &owner, cid, &target.connection_id)?
            } else {
                let link = ctx
                    .db
                    .oauth_link(&owner, cid, &target.connection_id)
                    .map_err(|_| Error::Missing)?;
                refresh(ctx, &link, &vault).await?
            }
        }
        _ => return Err(Error::Invalid),
    };
    Ok(Some(value))
}

pub(super) async fn handle(ctx: &Batch3Context<'_>, cid: &str, action: &str) -> Reply {
    if let Err(response) = rt::require_connector_gate_open(ctx).await {
        return with_no_store(response);
    }
    with_no_store(match route(ctx, cid, action).await {
        Ok(value) => json_response_opts(
            if value.is_none() {
                StatusCode::ACCEPTED
            } else {
                StatusCode::OK
            },
            &value.unwrap_or_else(|| json!({"waiting":true})),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(error) => error.response(ctx),
    })
}
