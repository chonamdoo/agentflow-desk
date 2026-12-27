use super::identifier;
use crate::batch1_context::db_error_response;
use crate::http_primitives::run_db;
use crate::{
    auth::IngressMode,
    routes_batch3::{Batch3Context, connectors_runtime as rt, personal_oauth},
    routes_wave0::json_response_opts,
    vault::ServerVault,
};
use af_desk_db::{
    DbError,
    personal_connections::{ReadPermit, ReadPrincipal},
    personal_oauth::Link,
};
use af_vault::Zeroize;
use bytes::Bytes;
use chrono::{DateTime, Duration as ChronoDuration, FixedOffset, SecondsFormat, Utc};
use http::{Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(crate) const OP: &str = "channel.history";
pub(crate) const LINK: &str = "/api/personal-connections/slack-link";
const MAX_ITEMS: usize = 20;
const MAX_TEXT_CHARS: usize = 2000;
const MAX_LIST_PAGES: usize = 5;
const TTL: Duration = Duration::from_secs(120);

const REMEDIATION_SCOPE: &str = "Grant channels:history (or groups:history for private channels) to the Slack bot token and invite the bot to the allowlisted channel.";
const REMEDIATION_MEMBER: &str =
    "Invite the Slack bot to the allowlisted channel before reading messages.";
const REMEDIATION_ALLOWLIST: &str =
    "Add at least one Slack channel ID to the connector allowlist and invite the bot to it.";
const REMEDIATION_REAUTH: &str =
    "Save a valid Slack bot token in the connector vault and test the connection.";
const REMEDIATION_RATE_LIMIT: &str = "Slack rate limit reached. Wait before trying again.";

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum SlackError {
    Invalid,
    Denied,
    InsufficientScope {
        missing: Vec<String>,
        remediation: String,
    },
    Changed,
    Reauthenticate,
    RateLimited,
    Unavailable,
}

#[derive(Clone)]
enum Observation {
    Verified {
        scopes: Vec<String>,
    },
    InsufficientScope {
        missing: Vec<String>,
        remediation: String,
    },
    ReauthRequired,
    RateLimited,
}

#[derive(Clone, PartialEq, Eq)]
struct CursorBinding {
    owner: String,
    device: String,
    bot: String,
    context_kind: &'static str,
    context_id: String,
    permit: ReadPermit,
    workspace_id: String,
    channel_id: String,
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
    limit: usize,
    thread_ts: Option<String>,
}

struct CursorEntry {
    used: Arc<AtomicBool>,
    binding: CursorBinding,
    created: Instant,
    next_slack_cursor: Option<String>,
    seen_ts: HashSet<String>,
    used_cursors: HashSet<String>,
}

struct Lease {
    used: Arc<AtomicBool>,
    committed: bool,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if !self.committed {
            self.used.store(false, Ordering::Release);
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    cursors: Mutex<HashMap<String, CursorEntry>>,
    sources: Mutex<HashMap<String, (CursorBinding, Instant)>>,
    observations: Mutex<HashMap<String, (i64, Observation)>>,
}

impl State {
    pub(crate) fn clear_connection(&self, id: &str) {
        self.cursors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, entry| entry.binding.permit.connection != id);
        self.sources
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, (binding, _)| binding.permit.connection != id);
        self.observations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    pub(crate) fn clear_connector(&self, id: &str) {
        let mut stale_connections = HashSet::new();
        self.cursors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, entry| {
                let drop_it = entry.binding.permit.connector == id;
                if drop_it {
                    stale_connections.insert(entry.binding.permit.connection.clone());
                }
                !drop_it
            });
        self.sources
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, (binding, _)| {
                let drop_it = binding.permit.connector == id;
                if drop_it {
                    stale_connections.insert(binding.permit.connection.clone());
                }
                !drop_it
            });
        let mut obs = self.observations.lock().unwrap_or_else(|e| e.into_inner());
        for conn_id in stale_connections {
            obs.remove(&conn_id);
        }
    }

    fn note(&self, connection_id: &str, version: i64, observation: Observation) {
        let mut obs = self.observations.lock().unwrap_or_else(|e| e.into_inner());
        match obs.get(connection_id) {
            Some((existing_version, _)) if *existing_version > version => {}
            _ => {
                obs.insert(connection_id.to_owned(), (version, observation));
            }
        }
    }

    fn latest(&self, connection_id: &str, version: i64) -> Option<Observation> {
        let map = self.observations.lock().unwrap_or_else(|e| e.into_inner());
        map.get(connection_id)
            .filter(|(v, _)| *v <= version)
            .map(|(_, o)| o.clone())
    }

    fn reserve(
        &self,
        cursor_key: &str,
        binding: &CursorBinding,
    ) -> Result<(String, HashSet<String>, HashSet<String>, Lease), SlackError> {
        let mut cursors = self.cursors.lock().map_err(|_| SlackError::Unavailable)?;
        cursors.retain(|_, entry| entry.created.elapsed() < TTL);
        let entry = cursors.get(cursor_key).ok_or(SlackError::Changed)?;
        if entry.created.elapsed() >= TTL || entry.binding != *binding {
            return Err(SlackError::Changed);
        }
        let slack_cursor = entry.next_slack_cursor.clone().ok_or(SlackError::Changed)?;
        if entry.used.swap(true, Ordering::AcqRel) {
            return Err(SlackError::Changed);
        }
        Ok((
            slack_cursor,
            entry.seen_ts.clone(),
            entry.used_cursors.clone(),
            Lease {
                used: entry.used.clone(),
                committed: false,
            },
        ))
    }

    fn store(
        &self,
        binding: CursorBinding,
        next_slack_cursor: Option<String>,
        seen_ts: HashSet<String>,
        used_cursors: HashSet<String>,
    ) -> Result<(String, Option<String>), SlackError> {
        let now = Instant::now();
        let source = Uuid::new_v4().to_string();
        {
            let mut sources = self.sources.lock().map_err(|_| SlackError::Unavailable)?;
            sources.retain(|_, (_, created)| created.elapsed() < TTL);
            if sources.len() >= 256
                && let Some(oldest) = sources
                    .iter()
                    .min_by_key(|(_, (_, created))| *created)
                    .map(|(k, _)| k.clone())
            {
                sources.remove(&oldest);
            }
            sources.insert(source.clone(), (binding.clone(), now));
        }
        let mut cursors = self.cursors.lock().map_err(|_| SlackError::Unavailable)?;
        cursors.retain(|_, entry| entry.created.elapsed() < TTL);
        if cursors.len() >= 256
            && let Some(oldest) = cursors
                .iter()
                .min_by_key(|(_, entry)| entry.created)
                .map(|(k, _)| k.clone())
        {
            cursors.remove(&oldest);
        }
        let next_token = next_slack_cursor
            .as_ref()
            .map(|_| Uuid::new_v4().to_string());
        if let Some(ref token) = next_token {
            cursors.insert(
                token.clone(),
                CursorEntry {
                    used: Arc::new(AtomicBool::new(false)),
                    binding,
                    created: now,
                    next_slack_cursor,
                    seen_ts,
                    used_cursors,
                },
            );
        }
        Ok((source, next_token))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LinkRequest {
    connector_id: String,
}

pub(crate) async fn link_connector(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(response) = rt::require_connector_gate_open(ctx).await {
        return rt::with_no_store(*response);
    }
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return rt::with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        ));
    }
    if ctx.raw_query.is_some() || ctx.body.len() > 4096 {
        return rt::with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check Slack link request",
        ));
    }
    let Ok(req) = serde_json::from_slice::<LinkRequest>(ctx.body) else {
        return rt::with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check Slack link request",
        ));
    };
    if !identifier(&req.connector_id) {
        return rt::with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check Slack link request",
        ));
    }
    let cid = req.connector_id.clone();
    let rec = match run_db(ctx.db, move |db| db.get_connector_runtime_record(&cid)).await {
        Ok(Some(r)) if r.kind == "slack" && r.state == "connected" => r,
        Ok(_) => {
            return rt::with_no_store(ctx.err(
                StatusCode::NOT_FOUND,
                "personal_connection_not_found",
                "Connected Slack bot connector not found",
            ));
        }
        Err(e) => return rt::with_no_store(db_error_response(e, &ctx.as_batch1())),
    };
    let vault = rt::resolve_vault(ctx);
    let Some(token) = rt::slack_bot_token(&vault, &rec.id) else {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    };
    let base = resolve_slack_base(ctx, &rec);
    let mut headers = vec![(
        "Authorization".to_owned(),
        format!("Bearer {}", token.as_str()),
    )];
    let resp =
        rt::safe_connector_http_request("POST", &format!("{base}/auth.test"), &headers, None, ctx)
            .await;
    headers[0].1.zeroize();
    let resp = match resp {
        Ok(r) => r,
        Err(_) => {
            return rt::with_no_store(ctx.err(
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "Could not verify Slack bot token",
            ));
        }
    };
    if resp.status == 429 {
        return rt::with_no_store(ctx.err(
            StatusCode::SERVICE_UNAVAILABLE,
            "source_unavailable",
            REMEDIATION_RATE_LIMIT,
        ));
    }
    if resp.status == 401 {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    }
    if !(200..300).contains(&resp.status) {
        return rt::with_no_store(ctx.err(
            StatusCode::SERVICE_UNAVAILABLE,
            "source_unavailable",
            "Could not verify Slack bot token",
        ));
    }
    let body: Value = match serde_json::from_slice(&resp.body) {
        Ok(v) => v,
        Err(_) => {
            return rt::with_no_store(ctx.err(
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "Could not verify Slack bot token",
            ));
        }
    };
    if body.get("ok") != Some(&Value::Bool(true)) {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    }
    let Some(team_id) = body
        .get("team_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| identifier(s))
        .map(str::to_owned)
    else {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    };
    let has_bot_id = body
        .get("bot_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !has_bot_id {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    }
    let connector_id = rec.id.clone();
    let linked = run_db(ctx.db, move |db| {
        let (owner, _) = db.personal_install_owner(true)?.ok_or(DbError::Forbidden {
            code: "owner_required",
            message: "Local owner required".into(),
        })?;
        db.link_verified_personal_account(&owner, &connector_id, &team_id)
    })
    .await;
    rt::with_no_store(match linked {
        Ok(connection_id) => json_response_opts(
            StatusCode::OK,
            &json!({
                "connectionId": connection_id,
                "authMode": "bot_token",
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QueryArgs {
    workspace_id: String,
    channel_id: String,
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
    limit: usize,
    cursor: Option<String>,
    thread_ts: Option<String>,
}

fn valid_slack_ts(ts: &str) -> bool {
    if ts.is_empty() || ts.len() > 32 {
        return false;
    }
    let mut parts = ts.split('.');
    let Some(secs) = parts.next() else {
        return false;
    };
    if secs.is_empty() || !secs.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(frac) => {
            !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) && parts.next().is_none()
        }
    }
}

fn parse_slack_ts_epoch(ts: &str) -> Option<i64> {
    if !valid_slack_ts(ts) {
        return None;
    }
    let secs = ts.split('.').next()?;
    secs.parse::<i64>().ok()
}

impl QueryArgs {
    fn validate(&self) -> Result<(), SlackError> {
        if !identifier(&self.workspace_id)
            || !identifier(&self.channel_id)
            || !(1..=MAX_ITEMS).contains(&self.limit)
            || self.end <= self.start
            || self.end - self.start > ChronoDuration::days(31)
            || [self.start, self.end].iter().any(|t| {
                t.timestamp() < 946684800
                    || t.timestamp_subsec_nanos() != 0
                    || t.timestamp() > 253402214399
            })
            || self
                .thread_ts
                .as_deref()
                .is_some_and(|ts| !valid_slack_ts(ts))
            || self.cursor.as_deref().is_some_and(|c| !identifier(c))
        {
            return Err(SlackError::Invalid);
        }
        Ok(())
    }
}

fn parse_oauth_scopes(headers: &HashMap<String, String>) -> Option<BTreeSet<String>> {
    let raw = headers.get("x-oauth-scopes")?;
    let scopes: BTreeSet<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Some(scopes)
}

fn allowlisted_channels(allowlist: &Value) -> Vec<String> {
    allowlist
        .get("allowlistedChannels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn configured_scopes(config: &Value) -> Vec<String> {
    config
        .get("scopes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn safe_scope_name(needed: Option<&str>, fallback: &str) -> String {
    match needed {
        Some(s @ ("channels:history" | "groups:history" | "channels:read" | "groups:read")) => {
            s.to_owned()
        }
        _ => fallback.to_owned(),
    }
}

fn is_unsafe_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
    )
}

fn sanitize_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| (!c.is_control() || matches!(c, '\n' | '\t')) && !is_unsafe_format_char(*c))
        .take(MAX_TEXT_CHARS)
        .collect()
}

fn sanitize_sender(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && !is_unsafe_format_char(*c))
        .take(128)
        .collect();
    if cleaned.trim().is_empty() {
        "unknown".to_owned()
    } else {
        cleaned
    }
}

fn resolve_slack_base(
    ctx: &Batch3Context<'_>,
    rec: &af_desk_db::connectors::ConnectorRuntimeRecord,
) -> String {
    if let Some(custom) = rec
        .config_nonsecret
        .get("apiBaseUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return custom.trim_end_matches('/').to_owned();
    }
    let default_base = rt::connector_api_base(rec);
    personal_oauth::endpoint(ctx, &default_base)
}

async fn slack_request(
    ctx: &Batch3Context<'_>,
    id: &str,
    who: &ReadPrincipal,
    permit: &ReadPermit,
    method: &str,
    url: &str,
    token: &str,
) -> Result<(Value, HashMap<String, String>), SlackError> {
    let mut headers = [("Authorization".to_owned(), format!("Bearer {token}"))];
    let mut changed = false;
    let resp = rt::guarded_connector_request(method, url, &headers, None, ctx, |cmd| {
        let child = ctx
            .db
            .with_personal_read(id, who, OP, Some(permit), |_| cmd.spawn());
        changed = child.is_err();
        child
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| rt::ConnectorHttpFailure {
                status: http::StatusCode::FORBIDDEN,
                code: "read_not_sent",
                message: "Read not sent".into(),
            })
    })
    .await;
    headers[0].1.zeroize();
    let resp = resp.map_err(|_| {
        if changed {
            SlackError::Changed
        } else {
            SlackError::Unavailable
        }
    })?;
    if resp.status == 429 {
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::RateLimited,
        );
        return Err(SlackError::RateLimited);
    }
    if resp.status == 401 {
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::ReauthRequired,
        );
        return Err(SlackError::Reauthenticate);
    }
    if !(200..300).contains(&resp.status) {
        return Err(SlackError::Unavailable);
    }
    let body: Value = serde_json::from_slice(&resp.body).map_err(|_| SlackError::Unavailable)?;
    Ok((body, resp.headers))
}

fn classify_slack_api_error(
    ctx: &Batch3Context<'_>,
    permit: &ReadPermit,
    body: &Value,
    required_scope: &str,
) -> SlackError {
    let err = body.get("error").and_then(Value::as_str).unwrap_or("");
    match err {
        "ratelimited" => {
            ctx.state.personal_reads.slack.note(
                &permit.connection,
                permit.permission_version(),
                Observation::RateLimited,
            );
            SlackError::RateLimited
        }
        "invalid_auth" | "token_revoked" | "token_expired" | "account_inactive" | "not_authed" => {
            ctx.state.personal_reads.slack.note(
                &permit.connection,
                permit.permission_version(),
                Observation::ReauthRequired,
            );
            SlackError::Reauthenticate
        }
        "missing_scope" => {
            let scope = safe_scope_name(body.get("needed").and_then(Value::as_str), required_scope);
            let missing = vec![scope];
            let remediation = REMEDIATION_SCOPE.to_owned();
            ctx.state.personal_reads.slack.note(
                &permit.connection,
                permit.permission_version(),
                Observation::InsufficientScope {
                    missing: missing.clone(),
                    remediation: remediation.clone(),
                },
            );
            SlackError::InsufficientScope {
                missing,
                remediation,
            }
        }
        "not_in_channel" => {
            let missing = vec!["bot_channel_membership".to_owned()];
            let remediation = REMEDIATION_MEMBER.to_owned();
            ctx.state.personal_reads.slack.note(
                &permit.connection,
                permit.permission_version(),
                Observation::InsufficientScope {
                    missing: missing.clone(),
                    remediation: remediation.clone(),
                },
            );
            SlackError::InsufficientScope {
                missing,
                remediation,
            }
        }
        "channel_not_found" | "is_archived" | "restricted_action" => SlackError::Denied,
        _ => SlackError::Unavailable,
    }
}

struct SlackCall<'a> {
    ctx: &'a Batch3Context<'a>,
    id: &'a str,
    who: &'a ReadPrincipal,
    permit: &'a ReadPermit,
    base: &'a str,
    token: &'a str,
}

async fn find_channel_in_list(
    call: &SlackCall<'_>,
    channel_id: &str,
    types: &str,
    header_scopes: &mut Option<BTreeSet<String>>,
) -> Result<Option<Value>, SlackError> {
    let mut list_cursor: Option<String> = None;
    let mut seen_list_cursors: HashSet<String> = HashSet::new();
    for _ in 0..MAX_LIST_PAGES {
        let mut list_url = format!(
            "{}/conversations.list?types={types}&exclude_archived=true&limit=200",
            call.base
        );
        if let Some(ref cur) = list_cursor {
            let enc: String = url::form_urlencoded::byte_serialize(cur.as_bytes()).collect();
            list_url.push_str("&cursor=");
            list_url.push_str(&enc);
        }
        let (list_body, list_headers) = slack_request(
            call.ctx,
            call.id,
            call.who,
            call.permit,
            "GET",
            &list_url,
            call.token,
        )
        .await?;
        if let Some(more_scopes) = parse_oauth_scopes(&list_headers) {
            header_scopes
                .get_or_insert_with(BTreeSet::new)
                .extend(more_scopes);
        }
        if list_body.get("ok") != Some(&Value::Bool(true)) {
            if types != "public_channel"
                && list_body.get("error").and_then(Value::as_str) == Some("missing_scope")
                && list_body.get("needed").and_then(Value::as_str) == Some("groups:read")
            {
                return Box::pin(find_channel_in_list(
                    call,
                    channel_id,
                    "public_channel",
                    header_scopes,
                ))
                .await;
            }
            return Err(classify_slack_api_error(
                call.ctx,
                call.permit,
                &list_body,
                "channels:read",
            ));
        }
        if let Some(channels) = list_body.get("channels").and_then(Value::as_array)
            && let Some(ch) = channels
                .iter()
                .find(|c| c.get("id").and_then(Value::as_str) == Some(channel_id))
        {
            return Ok(Some(ch.clone()));
        }
        let next = list_body
            .get("response_metadata")
            .and_then(|m| m.get("next_cursor"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        match next {
            Some(c) if seen_list_cursors.insert(c.clone()) => list_cursor = Some(c),
            _ => break,
        }
    }
    Ok(None)
}

pub(super) async fn execute(
    ctx: &Batch3Context<'_>,
    who: &ReadPrincipal,
    id: &str,
    raw_args: Value,
) -> Result<Value, SlackError> {
    let args: QueryArgs = serde_json::from_value(raw_args).map_err(|_| SlackError::Invalid)?;
    args.validate()?;
    if args.channel_id.starts_with('D') {
        return Err(SlackError::Denied);
    }

    let vault = rt::resolve_vault(ctx);
    let permit = ctx
        .db
        .with_personal_read(id, who, OP, None, |permit: ReadPermit| {
            if permit.kind != "slack" || permit.account != args.workspace_id {
                return Err(SlackError::Denied);
            }
            Ok(permit)
        })
        .map_err(|_| SlackError::Changed)??;

    let Some(rec) = ctx
        .db
        .get_connector_runtime_record(&permit.connector)
        .map_err(|_| SlackError::Unavailable)?
        .filter(|r| r.kind == "slack" && r.state == "connected")
    else {
        return Err(SlackError::Changed);
    };

    let allowed = allowlisted_channels(&rec.allowlist);
    if !allowed.iter().any(|c| c == &args.channel_id) {
        return Err(SlackError::Denied);
    }

    let Some(token) = rt::slack_bot_token(&vault, &rec.id) else {
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::ReauthRequired,
        );
        return Err(SlackError::Reauthenticate);
    };

    let (context_kind, context_id) = who.context.parts();
    let binding = CursorBinding {
        owner: who.owner.clone(),
        device: who.device.clone(),
        bot: who.bot.clone(),
        context_kind,
        context_id: context_id.to_owned(),
        permit: permit.clone(),
        workspace_id: args.workspace_id.clone(),
        channel_id: args.channel_id.clone(),
        start: args.start,
        end: args.end,
        limit: args.limit,
        thread_ts: args.thread_ts.clone(),
    };

    let (slack_cursor, mut seen_ts, mut used_cursors, mut lease) =
        if let Some(ref cursor_key) = args.cursor {
            let (sc, seen, used, l) = ctx
                .state
                .personal_reads
                .slack
                .reserve(cursor_key, &binding)?;
            (Some(sc), seen, used, Some(l))
        } else {
            (None, HashSet::new(), HashSet::new(), None)
        };

    let base = resolve_slack_base(ctx, &rec);
    let (auth_body, auth_headers) = slack_request(
        ctx,
        id,
        who,
        &permit,
        "POST",
        &format!("{base}/auth.test"),
        token.as_str(),
    )
    .await?;

    if auth_body.get("ok") != Some(&Value::Bool(true)) {
        return Err(classify_slack_api_error(
            ctx,
            &permit,
            &auth_body,
            "channels:history",
        ));
    }

    let verified_team_id = auth_body
        .get("team_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SlackError::Denied)?;
    if verified_team_id != args.workspace_id || verified_team_id != permit.account {
        return Err(SlackError::Denied);
    }
    let bot_id = auth_body
        .get("bot_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SlackError::Reauthenticate)?
        .to_owned();
    let bot_user_id = auth_body
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut header_scopes = parse_oauth_scopes(&auth_headers);
    let initial_types = if header_scopes
        .as_ref()
        .is_some_and(|s| !s.contains("groups:read"))
    {
        "public_channel"
    } else {
        "public_channel,private_channel"
    };

    let call = SlackCall {
        ctx,
        id,
        who,
        permit: &permit,
        base: &base,
        token: token.as_str(),
    };
    let Some(channel_obj) =
        find_channel_in_list(&call, &args.channel_id, initial_types, &mut header_scopes).await?
    else {
        let missing = vec!["bot_channel_membership".to_owned()];
        let remediation = REMEDIATION_MEMBER.to_owned();
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::InsufficientScope {
                missing: missing.clone(),
                remediation: remediation.clone(),
            },
        );
        return Err(SlackError::InsufficientScope {
            missing,
            remediation,
        });
    };

    if channel_obj.get("is_im").and_then(Value::as_bool) == Some(true)
        || channel_obj.get("is_mpim").and_then(Value::as_bool) == Some(true)
        || channel_obj.get("is_archived").and_then(Value::as_bool) == Some(true)
    {
        return Err(SlackError::Denied);
    }
    if channel_obj.get("is_member").and_then(Value::as_bool) != Some(true) {
        let missing = vec!["bot_channel_membership".to_owned()];
        let remediation = REMEDIATION_MEMBER.to_owned();
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::InsufficientScope {
                missing: missing.clone(),
                remediation: remediation.clone(),
            },
        );
        return Err(SlackError::InsufficientScope {
            missing,
            remediation,
        });
    }

    let is_private = channel_obj.get("is_private").and_then(Value::as_bool) == Some(true);
    let required_scope = if is_private {
        "groups:history"
    } else {
        "channels:history"
    };

    if let Some(ref scopes) = header_scopes
        && !scopes.contains(required_scope)
    {
        let missing = vec![required_scope.to_owned()];
        let remediation = REMEDIATION_SCOPE.to_owned();
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::InsufficientScope {
                missing: missing.clone(),
                remediation: remediation.clone(),
            },
        );
        return Err(SlackError::InsufficientScope {
            missing,
            remediation,
        });
    }

    let cfg_scopes = configured_scopes(&rec.config_nonsecret);
    if header_scopes.is_none()
        && !cfg_scopes.is_empty()
        && !cfg_scopes.iter().any(|s| s == required_scope)
    {
        let missing = vec![required_scope.to_owned()];
        let remediation = REMEDIATION_SCOPE.to_owned();
        ctx.state.personal_reads.slack.note(
            &permit.connection,
            permit.permission_version(),
            Observation::InsufficientScope {
                missing: missing.clone(),
                remediation: remediation.clone(),
            },
        );
        return Err(SlackError::InsufficientScope {
            missing,
            remediation,
        });
    }

    let enc_channel: String =
        url::form_urlencoded::byte_serialize(args.channel_id.as_bytes()).collect();
    let mut history_url = if let Some(ref thread_ts) = args.thread_ts {
        let enc_ts: String = url::form_urlencoded::byte_serialize(thread_ts.as_bytes()).collect();
        format!(
            "{base}/conversations.replies?channel={enc_channel}&ts={enc_ts}&oldest={}&latest={}&inclusive=true&limit={}",
            args.start.timestamp(),
            args.end.timestamp(),
            args.limit
        )
    } else {
        format!(
            "{base}/conversations.history?channel={enc_channel}&oldest={}&latest={}&inclusive=true&limit={}",
            args.start.timestamp(),
            args.end.timestamp(),
            args.limit
        )
    };
    if let Some(ref cur) = slack_cursor {
        let enc_cur: String = url::form_urlencoded::byte_serialize(cur.as_bytes()).collect();
        history_url.push_str("&cursor=");
        history_url.push_str(&enc_cur);
        used_cursors.insert(cur.clone());
    }

    let (hist_body, hist_headers) =
        slack_request(ctx, id, who, &permit, "GET", &history_url, token.as_str()).await?;
    if let Some(more_scopes) = parse_oauth_scopes(&hist_headers) {
        header_scopes
            .get_or_insert_with(BTreeSet::new)
            .extend(more_scopes);
    }
    if hist_body.get("ok") != Some(&Value::Bool(true)) {
        return Err(classify_slack_api_error(
            ctx,
            &permit,
            &hist_body,
            required_scope,
        ));
    }

    let raw_messages = hist_body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or(SlackError::Unavailable)?;

    let start_epoch = args.start.timestamp();
    let end_epoch = args.end.timestamp();
    let mut items = Vec::new();
    let mut deleted_count: u64 = 0;

    for msg in raw_messages {
        let subtype = msg.get("subtype").and_then(Value::as_str);
        let ts_opt = msg.get("ts").and_then(Value::as_str);
        let ts_epoch_opt = ts_opt.and_then(parse_slack_ts_epoch);
        if matches!(subtype, Some("message_deleted" | "tombstone")) {
            let in_window = ts_epoch_opt.is_none_or(|e| e >= start_epoch && e < end_epoch);
            if in_window {
                deleted_count += 1;
            }
            continue;
        }
        let Some(ts) = ts_opt else {
            continue;
        };
        let Some(ts_epoch) = ts_epoch_opt else {
            continue;
        };
        if ts_epoch < start_epoch || ts_epoch >= end_epoch {
            continue;
        }
        if !seen_ts.insert(ts.to_owned()) {
            continue;
        }
        let thread_ts_opt = msg
            .get("thread_ts")
            .and_then(Value::as_str)
            .filter(|s| valid_slack_ts(s));
        let is_reply = thread_ts_opt.is_some_and(|tts| tts != ts);
        let kind = if is_reply { "reply" } else { "root" };
        let parent_ts = if is_reply { thread_ts_opt } else { None };
        let reply_count = if !is_reply {
            msg.get("reply_count").and_then(Value::as_u64).unwrap_or(0)
        } else {
            0
        };
        let sender = msg
            .get("user")
            .or_else(|| msg.get("bot_id"))
            .and_then(Value::as_str)
            .map(sanitize_sender)
            .unwrap_or_else(|| "unknown".to_owned());
        let text = msg
            .get("text")
            .and_then(Value::as_str)
            .map(sanitize_text)
            .unwrap_or_default();
        let sent_at = DateTime::<Utc>::from_timestamp(ts_epoch, 0)
            .ok_or(SlackError::Unavailable)?
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let ts_digits = ts.replace('.', "");
        let source_link = if let Some(parent) = parent_ts {
            format!(
                "https://slack.com/archives/{}/p{}?team={}&thread_ts={}&cid={}",
                args.channel_id, ts_digits, args.workspace_id, parent, args.channel_id
            )
        } else {
            format!(
                "https://slack.com/archives/{}/p{}?team={}",
                args.channel_id, ts_digits, args.workspace_id
            )
        };
        items.push(json!({
            "ts": ts,
            "kind": kind,
            "threadTs": thread_ts_opt,
            "parentTs": parent_ts,
            "replyCount": reply_count,
            "sender": sender,
            "text": text,
            "sentAt": sent_at,
            "sourceLink": source_link,
        }));
        if items.len() >= args.limit {
            break;
        }
    }

    let has_more = hist_body
        .get("has_more")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let next_slack_cursor = if has_more {
        hist_body
            .get("response_metadata")
            .and_then(|m| m.get("next_cursor"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 2048 && !used_cursors.contains(*s))
            .map(str::to_owned)
    } else {
        None
    };

    let effective_scopes: Vec<String> = if let Some(scopes) = header_scopes {
        scopes.into_iter().collect()
    } else if !cfg_scopes.is_empty() {
        cfg_scopes
    } else {
        vec![required_scope.to_owned()]
    };

    let latest_rec = ctx
        .db
        .get_connector_runtime_record(&permit.connector)
        .map_err(|_| SlackError::Unavailable)?
        .filter(|r| r.kind == "slack" && r.state == "connected")
        .ok_or(SlackError::Changed)?;
    if !allowlisted_channels(&latest_rec.allowlist)
        .iter()
        .any(|c| c == &args.channel_id)
    {
        return Err(SlackError::Changed);
    }
    let current_token = rt::slack_bot_token(&vault, &latest_rec.id).ok_or(SlackError::Changed)?;
    if current_token.as_str() != token.as_str() {
        return Err(SlackError::Changed);
    }

    let (source, next_cursor) = ctx
        .db
        .with_personal_read(id, who, OP, Some(&permit), |_| {
            ctx.state.personal_reads.slack.note(
                &permit.connection,
                permit.permission_version(),
                Observation::Verified {
                    scopes: effective_scopes.clone(),
                },
            );
            ctx.state
                .personal_reads
                .slack
                .store(binding, next_slack_cursor, seen_ts, used_cursors)
        })
        .map_err(|_| SlackError::Changed)??;

    if let Some(ref mut l) = lease {
        l.committed = true;
    }

    let empty_reason = if items.is_empty() {
        if deleted_count > 0 {
            Some("deleted_only")
        } else {
            Some("no_messages")
        }
    } else {
        None
    };

    let result = json!({
        "status": "ok",
        "items": items,
        "deletedCount": deleted_count,
        "emptyReason": empty_reason,
        "source": source,
        "observedAt": Utc::now(),
        "timeZone": "UTC",
        "missing": 0,
        "nextCursor": next_cursor,
        "untrusted": true,
        "authMode": "bot_token",
        "bot": {
            "workspaceId": args.workspace_id,
            "botId": bot_id,
            "botUserId": bot_user_id,
            "scopes": effective_scopes,
        },
        "channel": {
            "id": args.channel_id,
        },
    });
    if serde_json::to_vec(&result)
        .map_err(|_| SlackError::Unavailable)?
        .len()
        > super::MAX_BODY
    {
        return Err(SlackError::Unavailable);
    }
    Ok(result)
}

pub(crate) fn management_status(
    state: &State,
    vault: Option<&ServerVault>,
    link: &Link,
    ext_meta: Option<(Value, Value)>,
) -> Value {
    let has_bot_token = vault
        .and_then(|v| rt::slack_bot_token(v, &link.connector))
        .is_some();
    let (cfg, allowlist) = ext_meta.unwrap_or((Value::Null, Value::Null));
    let scopes = configured_scopes(&cfg);
    let channels = allowlisted_channels(&allowlist);

    if !has_bot_token {
        return json!({
            "authMode": "bot_token",
            "status": "reauth_required",
            "providerStatus": "reauth_required",
            "scopes": scopes,
            "allowlistedChannelCount": channels.len(),
            "missingPermissions": ["bot_token"],
            "remediation": REMEDIATION_REAUTH,
        });
    }

    if let Some(obs) = state.latest(&link.id, link.version) {
        return match obs {
            Observation::Verified {
                scopes: verified_scopes,
            } => json!({
                "authMode": "bot_token",
                "status": "connected",
                "providerStatus": "verified",
                "scopes": verified_scopes,
                "allowlistedChannelCount": channels.len(),
            }),
            Observation::InsufficientScope {
                missing,
                remediation,
            } => json!({
                "authMode": "bot_token",
                "status": "insufficient_scope",
                "providerStatus": "insufficient_scope",
                "scopes": scopes,
                "allowlistedChannelCount": channels.len(),
                "missingPermissions": missing,
                "remediation": remediation,
            }),
            Observation::ReauthRequired => json!({
                "authMode": "bot_token",
                "status": "reauth_required",
                "providerStatus": "reauth_required",
                "scopes": scopes,
                "allowlistedChannelCount": channels.len(),
                "missingPermissions": ["bot_token"],
                "remediation": REMEDIATION_REAUTH,
            }),
            Observation::RateLimited => json!({
                "authMode": "bot_token",
                "status": "source_unavailable",
                "providerStatus": "source_unavailable",
                "scopes": scopes,
                "allowlistedChannelCount": channels.len(),
                "remediation": REMEDIATION_RATE_LIMIT,
            }),
        };
    }

    if channels.is_empty() {
        return json!({
            "authMode": "bot_token",
            "status": "insufficient_scope",
            "providerStatus": "unknown",
            "scopes": scopes,
            "allowlistedChannelCount": 0,
            "missingPermissions": ["allowlisted_channel"],
            "remediation": REMEDIATION_ALLOWLIST,
        });
    }

    let has_history_scope = scopes
        .iter()
        .any(|s| matches!(s.as_str(), "channels:history" | "groups:history"));
    if !has_history_scope {
        return json!({
            "authMode": "bot_token",
            "status": "insufficient_scope",
            "providerStatus": "unknown",
            "scopes": scopes,
            "allowlistedChannelCount": channels.len(),
            "missingPermissions": ["channels:history"],
            "remediation": REMEDIATION_SCOPE,
        });
    }

    json!({
        "authMode": "bot_token",
        "status": "connected",
        "providerStatus": "unknown",
        "scopes": scopes,
        "allowlistedChannelCount": channels.len(),
    })
}
