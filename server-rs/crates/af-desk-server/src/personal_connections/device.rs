use super::identifier;
use crate::batch1_context::db_error_response;
use crate::http_primitives::run_db;
use crate::{
    auth::IngressMode,
    bot_chat_runner::{
        BotChatRuntime, device_answer_rejection, prepare_device_answer_turn, spawn_bot_chat_turn,
    },
    capability::{Capability, Reason, unavailable_response_with_message},
    event_hub::sync_db_events_and_notify,
    http_primitives::SCOPE_MOBILE_STANDARD,
    providers::capability_error_response,
    routes_batch3::{Batch3Context, connectors_runtime::with_no_store},
    routes_wave0::json_response_opts,
};
use af_desk_db::{
    DbError,
    personal_connections::device::{
        DeviceQueryPermit, QUERY_KIND_CALENDAR_BUSY, QUERY_KIND_CONTACT_SELECTED,
        device_insert_message_id,
    },
};
use af_protocol::feature_discovery::{
    DEVICE_DISCOVERY_SCHEMA, DeviceDiscoveryRequest, DeviceDiscoveryResponse, DeviceQueryKind,
};
use bytes::Bytes;
use chrono::{DateTime, Duration as ChronoDuration, FixedOffset, Offset, SecondsFormat, Utc};
use chrono_tz::Tz;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub(crate) const PERMISSION: &str = "/api/personal-connections/device-permission";
pub(crate) const PRESENCE: &str = "/api/personal-connections/device-presence";
pub(crate) const QUERY: &str = "/api/personal-connections/device/query";
pub(crate) const DISCOVERY: &str = "/api/personal-connections/device/discovery";
pub const PENDING: &str = "/api/personal-connections/device/pending";
pub(crate) const RESPOND: &str = "/api/personal-connections/device/respond";
pub(crate) const INSERT: &str = "/api/personal-connections/device/insert";

const MAX_BODY: usize = 16 * 1024;
const MAX_PENDING: usize = 128;
const MAX_TOMBSTONES: usize = 1024;
const TOMBSTONE_TTL: Duration = Duration::from_secs(600);
const MAX_ANSWERED: usize = 1024;
const ANSWERED_TTL: Duration = Duration::from_secs(3600);
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const MIN_TIMEOUT_MS: u64 = 50;
const MAX_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_PRESENCE_TTL_SECS: u64 = 60;
const MIN_PRESENCE_TTL_SECS: u64 = 5;
const MAX_PRESENCE_TTL_SECS: u64 = 300;
const MAX_BUSY_INTERVALS: usize = 256;
const MAX_CONTACT_FIELD_LEN: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryKind {
    CalendarBusy,
    ContactSelected,
}

impl QueryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CalendarBusy => QUERY_KIND_CALENDAR_BUSY,
            Self::ContactSelected => QUERY_KIND_CONTACT_SELECTED,
        }
    }

    fn to_protocol_kind(self) -> DeviceQueryKind {
        match self {
            Self::CalendarBusy => DeviceQueryKind::CalendarBusy,
            Self::ContactSelected => DeviceQueryKind::ContactSelected,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ContactField {
    DisplayName,
    Phone,
    Email,
    Organization,
}

impl ContactField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DisplayName => "displayName",
            Self::Phone => "phone",
            Self::Email => "email",
            Self::Organization => "organization",
        }
    }
}

#[derive(Clone, Debug)]
enum ValidatedScope {
    CalendarBusy {
        time_zone: String,
        start: DateTime<FixedOffset>,
        end: DateTime<FixedOffset>,
    },
    ContactSelected {
        allowed_fields: Vec<ContactField>,
    },
}

impl ValidatedScope {
    fn to_json(&self) -> Value {
        match self {
            Self::CalendarBusy {
                time_zone,
                start,
                end,
            } => json!({
                "timeZone": time_zone,
                "start": start.to_rfc3339_opts(SecondsFormat::Secs, false),
                "end": end.to_rfc3339_opts(SecondsFormat::Secs, false),
            }),
            Self::ContactSelected { allowed_fields } => json!({
                "allowedFields": allowed_fields,
            }),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CalendarScopeInput {
    time_zone: String,
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ContactScopeInput {
    allowed_fields: Vec<ContactField>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PermissionInput {
    device_id: String,
    bot_id: String,
    conversation_id: String,
    query_kind: QueryKind,
    allow: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PresenceInput {
    device_id: Option<String>,
    online: bool,
    #[serde(default)]
    supported_kinds: Vec<QueryKind>,
    ttl_secs: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QueryInput {
    request_id: String,
    device_id: String,
    bot_id: String,
    conversation_id: String,
    query_kind: QueryKind,
    scope: Value,
    timeout_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DeviceDecision {
    Accepted,
    Denied,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RespondInput {
    request_id: String,
    device_id: String,
    permission_version: i64,
    decision: DeviceDecision,
    payload: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InsertInput {
    request_id: String,
    device_id: String,
    bot_id: String,
    conversation_id: String,
    query_kind: QueryKind,
    permission_version: i64,
    payload: Value,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BusyInterval {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CalendarBusyPayload {
    busy: Vec<BusyInterval>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContactSelectedPayload {
    contact: BTreeMap<String, String>,
}

#[derive(Debug)]
enum DeviceQueryOutcome {
    Accepted(Value),
    Denied,
    Revoked,
    Offline,
    TimedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TombstoneKind {
    Consumed,
    Expired,
    Revoked,
}

struct DevicePresence {
    supported_kinds: BTreeSet<QueryKind>,
    expires_at: Instant,
}

struct PendingEntry {
    request_id: String,
    permit: DeviceQueryPermit,
    query_kind: QueryKind,
    scope: ValidatedScope,
    expires_at: Instant,
    expires_at_iso: String,
    tx: oneshot::Sender<DeviceQueryOutcome>,
}

#[derive(Clone)]
struct AnsweredEntry {
    permit: DeviceQueryPermit,
    scope: ValidatedScope,
    inserted: bool,
    until: Instant,
}

#[derive(Default)]
struct Inner {
    answered: HashMap<String, AnsweredEntry>,
    presence: HashMap<String, DevicePresence>,
    pending: HashMap<String, PendingEntry>,
    tombstones: HashMap<String, (TombstoneKind, Instant)>,
}

impl Inner {
    fn prune(&mut self, now: Instant) {
        let offline_devices: Vec<String> = self
            .presence
            .iter()
            .filter_map(|(id, p)| (p.expires_at <= now).then_some(id.clone()))
            .collect();
        for dev_id in offline_devices {
            self.presence.remove(&dev_id);
            self.fail_device_offline(&dev_id, now);
        }
        self.tombstones.retain(|_, (_, until)| *until > now);
        self.answered.retain(|_, entry| entry.until > now);
        let expired: Vec<String> = self
            .pending
            .iter()
            .filter_map(|(id, entry)| (entry.expires_at <= now).then_some(id.clone()))
            .collect();
        for id in expired {
            if let Some(entry) = self.pending.remove(&id) {
                self.record_tombstone(id, TombstoneKind::Expired, now);
                let _ = entry.tx.send(DeviceQueryOutcome::TimedOut);
            }
        }
    }

    fn fail_device_offline(&mut self, device_id: &str, now: Instant) {
        let ids: Vec<String> = self
            .pending
            .iter()
            .filter_map(|(id, entry)| (entry.permit.device_id == device_id).then_some(id.clone()))
            .collect();
        for id in ids {
            if let Some(entry) = self.pending.remove(&id) {
                self.record_tombstone(id, TombstoneKind::Expired, now);
                let _ = entry.tx.send(DeviceQueryOutcome::Offline);
            }
        }
    }

    fn record_answered(&mut self, request_id: &str, entry: AnsweredEntry) {
        if self.answered.len() >= MAX_ANSWERED
            && let Some(oldest) = self
                .answered
                .iter()
                .min_by_key(|(_, entry)| entry.until)
                .map(|(id, _)| id.clone())
        {
            self.answered.remove(&oldest);
        }
        self.answered.insert(request_id.to_owned(), entry);
    }

    fn record_tombstone(&mut self, id: String, kind: TombstoneKind, now: Instant) {
        if self.tombstones.len() >= MAX_TOMBSTONES
            && let Some(oldest) = self
                .tombstones
                .iter()
                .min_by_key(|(_, (_, until))| *until)
                .map(|(k, _)| k.clone())
        {
            self.tombstones.remove(&oldest);
        }
        self.tombstones.insert(id, (kind, now + TOMBSTONE_TTL));
    }
}

#[derive(Default)]
pub struct DeviceQueryService {
    inner: Mutex<Inner>,
}

enum EnqueueError {
    Offline,
    UnsupportedDevice,
    DuplicateRequest,
    Overloaded,
}

enum RespondError {
    DuplicateResponse,
    Expired,
    Revoked,
    DeviceMismatch,
    PermissionChanged,
    InvalidPayload,
    NotFound,
}

struct PendingSummary {
    request_id: String,
    permit: DeviceQueryPermit,
    query_kind: QueryKind,
    scope: ValidatedScope,
    expires_at_iso: String,
}

struct CleanupGuard<'a> {
    service: &'a DeviceQueryService,
    request_id: String,
    armed: bool,
}

impl<'a> CleanupGuard<'a> {
    pub fn new(service: &'a DeviceQueryService, request_id: String) -> Self {
        Self {
            service,
            request_id,
            armed: true,
        }
    }

    pub fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CleanupGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.service.expire_request(&self.request_id);
        }
    }
}

impl DeviceQueryService {
    pub fn set_presence(
        &self,
        device_id: &str,
        online: bool,
        supported_kinds: BTreeSet<QueryKind>,
        ttl: Duration,
    ) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        if online {
            inner.presence.insert(
                device_id.to_owned(),
                DevicePresence {
                    supported_kinds,
                    expires_at: now + ttl,
                },
            );
        } else {
            inner.presence.remove(device_id);
            inner.fail_device_offline(device_id, now);
        }
    }

    pub fn revoke_stale_device_version(&self, device_id: &str, current_version: i64) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        let ids: Vec<String> = inner
            .pending
            .iter()
            .filter_map(|(id, entry)| {
                (entry.permit.device_id == device_id
                    && entry.permit.permission_version != current_version)
                    .then_some(id.clone())
            })
            .collect();
        for id in ids {
            if let Some(entry) = inner.pending.remove(&id) {
                inner.record_tombstone(id, TombstoneKind::Revoked, now);
                let _ = entry.tx.send(DeviceQueryOutcome::Revoked);
            }
        }
    }

    pub fn revoke_device(&self, device_id: &str) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        inner.presence.remove(device_id);
        let ids: Vec<String> = inner
            .pending
            .iter()
            .filter_map(|(id, entry)| (entry.permit.device_id == device_id).then_some(id.clone()))
            .collect();
        for id in ids {
            if let Some(entry) = inner.pending.remove(&id) {
                inner.record_tombstone(id, TombstoneKind::Revoked, now);
                let _ = entry.tx.send(DeviceQueryOutcome::Revoked);
            }
        }
    }

    pub fn revoke_scope(
        &self,
        device_id: &str,
        bot_id: &str,
        conversation_id: &str,
        query_kind: QueryKind,
    ) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        let ids: Vec<String> = inner
            .pending
            .iter()
            .filter_map(|(id, entry)| {
                (entry.permit.device_id == device_id
                    && entry.permit.bot_id == bot_id
                    && entry.permit.conversation_id == conversation_id
                    && entry.query_kind == query_kind)
                    .then_some(id.clone())
            })
            .collect();
        for id in ids {
            if let Some(entry) = inner.pending.remove(&id) {
                inner.record_tombstone(id, TombstoneKind::Revoked, now);
                let _ = entry.tx.send(DeviceQueryOutcome::Revoked);
            }
        }
    }

    pub fn revoke_all(&self) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        let entries: Vec<(String, PendingEntry)> = inner.pending.drain().collect();
        for (id, entry) in entries {
            inner.record_tombstone(id, TombstoneKind::Revoked, now);
            let _ = entry.tx.send(DeviceQueryOutcome::Revoked);
        }
    }

    fn enqueue(
        &self,
        request_id: String,
        permit: DeviceQueryPermit,
        query_kind: QueryKind,
        scope: ValidatedScope,
        timeout: Duration,
    ) -> Result<(oneshot::Receiver<DeviceQueryOutcome>, Instant), EnqueueError> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        if inner.pending.contains_key(&request_id)
            || inner.tombstones.contains_key(&request_id)
            || inner.answered.contains_key(&request_id)
        {
            return Err(EnqueueError::DuplicateRequest);
        }
        let Some(presence) = inner.presence.get(&permit.device_id) else {
            return Err(EnqueueError::Offline);
        };
        if !presence.supported_kinds.contains(&query_kind) {
            return Err(EnqueueError::UnsupportedDevice);
        }
        if inner.pending.len() >= MAX_PENDING {
            return Err(EnqueueError::Overloaded);
        }
        let expires_at = now + timeout;
        let expires_at_iso = (Utc::now()
            + ChronoDuration::from_std(timeout).unwrap_or_else(|_| ChronoDuration::seconds(10)))
        .to_rfc3339_opts(SecondsFormat::Secs, true);
        let (tx, rx) = oneshot::channel();
        inner.pending.insert(
            request_id.clone(),
            PendingEntry {
                request_id,
                permit,
                query_kind,
                scope,
                expires_at,
                expires_at_iso,
                tx,
            },
        );
        Ok((rx, expires_at))
    }

    fn prune_now(&self) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
    }

    fn discovery_for_device(&self, device_id: &str) -> Option<(BTreeSet<QueryKind>, Duration)> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        inner.presence.get(device_id).map(|presence| {
            (
                presence.supported_kinds.clone(),
                presence.expires_at.saturating_duration_since(now),
            )
        })
    }

    fn next_wake_deadline(&self, device_id: &str, expires_at: Instant) -> Instant {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .presence
            .get(device_id)
            .map(|p| p.expires_at.min(expires_at))
            .unwrap_or(expires_at)
    }

    fn expire_request(&self, request_id: &str) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.pending.remove(request_id).is_some() {
            inner.record_tombstone(request_id.to_owned(), TombstoneKind::Expired, now);
        }
    }

    fn revoke_request(&self, request_id: &str) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = inner.pending.remove(request_id) {
            inner.record_tombstone(request_id.to_owned(), TombstoneKind::Revoked, now);
            let _ = entry.tx.send(DeviceQueryOutcome::Revoked);
        }
    }

    fn list_pending_for_device(&self, device_id: &str) -> Vec<PendingSummary> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        inner
            .pending
            .values()
            .filter(|entry| entry.permit.device_id == device_id && entry.expires_at > now)
            .map(|entry| PendingSummary {
                request_id: entry.request_id.clone(),
                permit: entry.permit.clone(),
                query_kind: entry.query_kind,
                scope: entry.scope.clone(),
                expires_at_iso: entry.expires_at_iso.clone(),
            })
            .collect()
    }

    fn peek_for_response(
        &self,
        request_id: &str,
        caller_device_id: &str,
        permission_version: i64,
    ) -> Result<(DeviceQueryPermit, QueryKind, ValidatedScope), RespondError> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        if let Some((kind, _)) = inner.tombstones.get(request_id) {
            return Err(match kind {
                TombstoneKind::Consumed => RespondError::DuplicateResponse,
                TombstoneKind::Expired => RespondError::Expired,
                TombstoneKind::Revoked => RespondError::Revoked,
            });
        }
        let Some(entry) = inner.pending.get(request_id) else {
            return Err(RespondError::NotFound);
        };
        if entry.permit.device_id != caller_device_id {
            return Err(RespondError::DeviceMismatch);
        }
        if entry.permit.permission_version != permission_version {
            return Err(RespondError::PermissionChanged);
        }
        if entry.expires_at <= now {
            inner.pending.remove(request_id);
            inner.record_tombstone(request_id.to_owned(), TombstoneKind::Expired, now);
            return Err(RespondError::Expired);
        }
        Ok((entry.permit.clone(), entry.query_kind, entry.scope.clone()))
    }

    fn complete_response(
        &self,
        request_id: &str,
        caller_device_id: &str,
        permission_version: i64,
        outcome: DeviceQueryOutcome,
    ) -> Result<(), RespondError> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        if let Some((kind, _)) = inner.tombstones.get(request_id) {
            return Err(match kind {
                TombstoneKind::Consumed => RespondError::DuplicateResponse,
                TombstoneKind::Expired => RespondError::Expired,
                TombstoneKind::Revoked => RespondError::Revoked,
            });
        }
        let Some(entry) = inner.pending.get(request_id) else {
            return Err(RespondError::NotFound);
        };
        if entry.permit.device_id != caller_device_id {
            return Err(RespondError::DeviceMismatch);
        }
        if entry.permit.permission_version != permission_version {
            return Err(RespondError::PermissionChanged);
        }
        if entry.expires_at <= now {
            inner.pending.remove(request_id);
            inner.record_tombstone(request_id.to_owned(), TombstoneKind::Expired, now);
            return Err(RespondError::Expired);
        }
        let entry = inner
            .pending
            .remove(request_id)
            .ok_or(RespondError::NotFound)?;
        inner.record_tombstone(request_id.to_owned(), TombstoneKind::Consumed, now);
        let _ = entry.tx.send(outcome);
        Ok(())
    }

    fn record_delivered(&self, request_id: &str, permit: DeviceQueryPermit, scope: ValidatedScope) {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        let entry = AnsweredEntry {
            permit,
            scope,
            inserted: false,
            until: now + ANSWERED_TTL,
        };
        inner.record_answered(request_id, entry);
    }

    fn answered(&self, request_id: &str) -> Option<AnsweredEntry> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(Instant::now());
        inner.answered.get(request_id).cloned()
    }

    fn mark_inserted(&self, request_id: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = inner.answered.get_mut(request_id) {
            entry.inserted = true;
        }
    }
}

pub(crate) fn matches(method: &Method, path: &str) -> bool {
    (*method == Method::PUT && matches!(path, PERMISSION | PRESENCE))
        || (*method == Method::POST && matches!(path, QUERY | RESPOND | INSERT | DISCOVERY))
        || (matches!(*method, Method::GET | Method::HEAD) && path == PENDING)
}

pub(crate) async fn try_handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if !matches(method, path) {
        return None;
    }
    let response = match (method, path) {
        (&Method::PUT, PERMISSION) => handle_permission(ctx).await,
        (&Method::PUT, PRESENCE) => handle_presence(ctx).await,
        (&Method::POST, QUERY) => handle_query(ctx).await,
        (&Method::POST, DISCOVERY) => handle_discovery(ctx).await,
        (&Method::GET | &Method::HEAD, PENDING) => handle_pending(ctx).await,
        (&Method::POST, RESPOND) => handle_respond(ctx).await,
        (&Method::POST, INSERT) => handle_insert(ctx).await,
        _ => return None,
    };
    Some(with_no_store(response))
}

fn is_local_owner(ctx: &Batch3Context<'_>) -> bool {
    matches!(ctx.ingress_mode, IngressMode::Local)
        && crate::personal_access::is_install_owner(&ctx.as_batch2())
}

fn verified_standard_mobile(ctx: &Batch3Context<'_>) -> Result<String, Box<Response<Full<Bytes>>>> {
    let Some(token) = ctx.bearer_token.filter(|t| t.trim().starts_with("cds_")) else {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "mobile_device_required",
            "Paired standard mobile device required",
        )));
    };
    let Some(verified) = ctx.b2.verify_cds_token(token) else {
        return Err(Box::new(ctx.err(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Valid mobile session required",
        )));
    };
    if verified.scope != SCOPE_MOBILE_STANDARD {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "readonly_device_forbidden",
            "Standard paired mobile device required",
        )));
    }
    Ok(verified.session_id)
}

fn validate_scope(query_kind: QueryKind, raw: Value) -> Result<ValidatedScope, ()> {
    match query_kind {
        QueryKind::CalendarBusy => {
            let input: CalendarScopeInput = serde_json::from_value(raw).map_err(|_| ())?;
            let zone = input.time_zone.parse::<Tz>().map_err(|_| ())?;
            if input.start >= input.end
                || input.end - input.start > ChronoDuration::days(31)
                || [input.start, input.end].iter().any(|t| {
                    t.with_timezone(&zone).fixed_offset().offset() != t.offset()
                        || t.timestamp_subsec_nanos() != 0
                        || !(0..=253402214399).contains(&t.timestamp())
                })
            {
                return Err(());
            }
            Ok(ValidatedScope::CalendarBusy {
                time_zone: input.time_zone,
                start: input.start,
                end: input.end,
            })
        }
        QueryKind::ContactSelected => {
            let input: ContactScopeInput = serde_json::from_value(raw).map_err(|_| ())?;
            if input.allowed_fields.is_empty() || input.allowed_fields.len() > 4 {
                return Err(());
            }
            let mut seen = BTreeSet::new();
            for field in &input.allowed_fields {
                if !seen.insert(*field) {
                    return Err(());
                }
            }
            Ok(ValidatedScope::ContactSelected {
                allowed_fields: input.allowed_fields,
            })
        }
    }
}

fn validate_payload(scope: &ValidatedScope, raw: Value) -> Result<Value, RespondError> {
    match scope {
        ValidatedScope::CalendarBusy {
            time_zone,
            start,
            end,
        } => {
            let payload: CalendarBusyPayload =
                serde_json::from_value(raw).map_err(|_| RespondError::InvalidPayload)?;
            if payload.busy.len() > MAX_BUSY_INTERVALS {
                return Err(RespondError::InvalidPayload);
            }
            let win_start = start.with_timezone(&Utc);
            let win_end = end.with_timezone(&Utc);
            let mut intervals = Vec::with_capacity(payload.busy.len());
            for item in payload.busy {
                if item.start >= item.end || item.end <= win_start || item.start >= win_end {
                    return Err(RespondError::InvalidPayload);
                }
                intervals.push((item.start.max(win_start), item.end.min(win_end)));
            }
            intervals.sort_unstable();
            let busy: Vec<Value> = intervals
                .into_iter()
                .map(|(s, e)| {
                    json!({
                        "start": s.to_rfc3339_opts(SecondsFormat::Secs, true),
                        "end": e.to_rfc3339_opts(SecondsFormat::Secs, true),
                    })
                })
                .collect();
            Ok(json!({
                "timeZone": time_zone,
                "busy": busy,
            }))
        }
        ValidatedScope::ContactSelected { allowed_fields } => {
            let payload: ContactSelectedPayload =
                serde_json::from_value(raw).map_err(|_| RespondError::InvalidPayload)?;
            if payload.contact.is_empty() {
                return Err(RespondError::InvalidPayload);
            }
            let allowed: BTreeSet<&str> = allowed_fields.iter().map(|f| f.as_str()).collect();
            let mut sanitized = BTreeMap::new();
            for (k, v) in payload.contact {
                if !allowed.contains(k.as_str())
                    || v.is_empty()
                    || v.len() > MAX_CONTACT_FIELD_LEN
                    || v.chars().any(char::is_control)
                {
                    return Err(RespondError::InvalidPayload);
                }
                sanitized.insert(k, v);
            }
            Ok(json!({ "contact": sanitized }))
        }
    }
}

const INSERT_TIME_FORMAT: &str = "%Y-%m-%d %H:%M";

fn clock_changes(start: &DateTime<Tz>, end: &DateTime<Tz>) -> bool {
    start.offset().fix() != end.offset().fix()
}

fn time_range(start: DateTime<Tz>, end: DateTime<Tz>, with_offset: bool) -> String {
    let end_format = if start.date_naive() == end.date_naive() {
        "%H:%M"
    } else {
        INSERT_TIME_FORMAT
    };
    let offset = |at: &DateTime<Tz>| {
        if with_offset {
            format!(" (UTC{})", at.format("%:z"))
        } else {
            String::new()
        }
    };
    format!(
        "{}{} ~ {}{}",
        start.format(INSERT_TIME_FORMAT),
        offset(&start),
        end.format(end_format),
        offset(&end)
    )
}

fn inserted_text(scope: &ValidatedScope, mut raw: Value) -> Result<String, RespondError> {
    match scope {
        ValidatedScope::CalendarBusy {
            time_zone,
            start,
            end,
        } => {
            let shown_zone = raw.as_object_mut().and_then(|p| p.remove("timeZone"));
            if shown_zone.as_ref().and_then(Value::as_str) != Some(time_zone.as_str()) {
                return Err(RespondError::InvalidPayload);
            }
            let zone = time_zone
                .parse::<Tz>()
                .map_err(|_| RespondError::InvalidPayload)?;
            let shown = validate_payload(scope, raw)?;
            let busy: Vec<BusyInterval> = serde_json::from_value(shown["busy"].clone())
                .map_err(|_| RespondError::InvalidPayload)?;
            let (start, end) = (start.with_timezone(&zone), end.with_timezone(&zone));
            let with_offset = clock_changes(&start, &end);
            let asked = time_range(start, end, with_offset);
            let head = format!(
                "휴대폰에서 받은 일정이에요.\n- 물어본 시간: {asked}\n- 시간대: {time_zone}\n\n"
            );
            if busy.is_empty() {
                return Ok(format!("{head}바쁜 시간이 없어요."));
            }
            let lines: Vec<String> = busy
                .iter()
                .map(|slot| {
                    let range = time_range(
                        slot.start.with_timezone(&zone),
                        slot.end.with_timezone(&zone),
                        with_offset,
                    );
                    format!("- {range}")
                })
                .collect();
            Ok(format!("{head}바쁜 시간:\n{}", lines.join("\n")))
        }
        ValidatedScope::ContactSelected { .. } => {
            let shown = validate_payload(scope, raw)?;
            let lines: Vec<String> = [
                (ContactField::DisplayName, "이름"),
                (ContactField::Phone, "전화번호"),
                (ContactField::Email, "이메일"),
                (ContactField::Organization, "소속"),
            ]
            .iter()
            .filter_map(|(field, label)| {
                let value = shown["contact"][field.as_str()].as_str()?;
                Some(format!("- {label}: {value}"))
            })
            .collect();
            Ok(format!(
                "휴대폰에서 받은 연락처예요.\n\n{}",
                lines.join("\n")
            ))
        }
    }
}

struct QueryMeta<'a> {
    request_id: &'a str,
    device_id: &'a str,
    query_kind: QueryKind,
    permission_version: Option<i64>,
}

fn status_error_response(
    ctx: &Batch3Context<'_>,
    http_status: StatusCode,
    status_tag: &str,
    code: &str,
    message: &str,
    meta: QueryMeta<'_>,
) -> Response<Full<Bytes>> {
    json_response_opts(
        http_status,
        &json!({
            "status": status_tag,
            "requestId": meta.request_id,
            "deviceId": meta.device_id,
            "queryKind": meta.query_kind.as_str(),
            "permissionVersion": meta.permission_version,
            "error": {
                "code": code,
                "status": status_tag,
                "message": message,
            }
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_permission(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !is_local_owner(ctx) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        );
    }
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device permission request",
        );
    }
    let Ok(input) = serde_json::from_slice::<PermissionInput>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device permission request",
        );
    };
    if !identifier(&input.device_id)
        || !identifier(&input.bot_id)
        || !identifier(&input.conversation_id)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid identifier",
        );
    }
    if input.allow {
        let Some(session) = ctx.b2.verified_mobile_session_by_id(&input.device_id) else {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "device_not_found",
                "Paired device not found",
            );
        };
        if session.scope != SCOPE_MOBILE_STANDARD {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "readonly_device_forbidden",
                "Read-only devices cannot grant local data queries",
            );
        }
    }
    let device_id = input.device_id.clone();
    let bot_id = input.bot_id.clone();
    let conversation_id = input.conversation_id.clone();
    let query_kind = input.query_kind;
    let allow = input.allow;
    let result = run_db(ctx.db, move |db| {
        let (owner, _) = db
            .personal_install_owner(allow)?
            .ok_or_else(|| DbError::Forbidden {
                code: "personal_device_query_denied",
                message: "Install owner not configured".into(),
            })?;
        db.set_personal_device_permission(
            &owner,
            &device_id,
            &bot_id,
            &conversation_id,
            query_kind.as_str(),
            allow,
        )
    })
    .await;
    match result {
        Ok(version) => {
            if !input.allow {
                ctx.b2.personal_device_queries.revoke_scope(
                    &input.device_id,
                    &input.bot_id,
                    &input.conversation_id,
                    input.query_kind,
                );
            }
            ctx.b2
                .personal_device_queries
                .revoke_stale_device_version(&input.device_id, version);
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "allowed": input.allow,
                    "deviceId": input.device_id,
                    "queryKind": input.query_kind.as_str(),
                    "permissionVersion": version,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    }
}

async fn handle_presence(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let device_id = match verified_standard_mobile(ctx) {
        Ok(id) => id,
        Err(resp) => return *resp,
    };
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid presence payload",
        );
    }
    let Ok(input) = serde_json::from_slice::<PresenceInput>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid presence payload",
        );
    };
    if let Some(claimed) = input.device_id.as_deref()
        && claimed != device_id
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "device_id_mismatch",
            "Device identifier does not match authenticated session",
        );
    }
    let ttl_secs = input.ttl_secs.unwrap_or(DEFAULT_PRESENCE_TTL_SECS);
    if !(MIN_PRESENCE_TTL_SECS..=MAX_PRESENCE_TTL_SECS).contains(&ttl_secs) {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid presence TTL",
        );
    }
    let kinds: BTreeSet<QueryKind> = input.supported_kinds.into_iter().collect();
    ctx.b2.personal_device_queries.set_presence(
        &device_id,
        input.online,
        kinds.clone(),
        Duration::from_secs(ttl_secs),
    );
    json_response_opts(
        StatusCode::OK,
        &json!({
            "deviceId": device_id,
            "online": input.online,
            "supportedKinds": kinds,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_discovery(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !is_local_owner(ctx) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        );
    }
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device discovery request",
        );
    }
    let Ok(input) = serde_json::from_slice::<DeviceDiscoveryRequest>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device discovery request",
        );
    };
    if !identifier(&input.device_id)
        || !identifier(&input.bot_id)
        || !identifier(&input.conversation_id)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid identifier",
        );
    }
    let Some(session) = ctx.b2.verified_mobile_session_by_id(&input.device_id) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "device_not_found",
            "Paired device not found",
        );
    };
    if session.scope != SCOPE_MOBILE_STANDARD {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "readonly_device_forbidden",
            "Read-only devices cannot execute local data queries",
        );
    }
    let device_id = input.device_id.clone();
    let bot_id = input.bot_id.clone();
    let conversation_id = input.conversation_id.clone();
    let (owner, permits) = match run_db(ctx.db, move |db| {
        let (owner, _) = db
            .personal_install_owner(false)?
            .ok_or_else(|| DbError::Forbidden {
                code: "personal_device_query_denied",
                message: "Install owner not configured".into(),
            })?;
        let mut found = Vec::new();
        for kind in [QueryKind::CalendarBusy, QueryKind::ContactSelected] {
            match db.verify_personal_device_permit(
                &owner,
                &device_id,
                &bot_id,
                &conversation_id,
                kind.as_str(),
                None,
            ) {
                Ok(permit) => found.push((kind, permit)),
                Err(DbError::Forbidden {
                    code: "personal_device_query_denied" | "personal_read_denied",
                    ..
                })
                | Err(DbError::NotFound {
                    code: "bot_not_found",
                    ..
                }) => {}
                Err(err) => return Err(err),
            }
        }
        Ok((owner, found))
    })
    .await
    {
        Ok(found) => found,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    if permits.is_empty() {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "personal_device_query_denied",
            "Personal device query not allowed",
        );
    }
    let allowed_set: BTreeSet<DeviceQueryKind> = permits
        .iter()
        .map(|(kind, _)| kind.to_protocol_kind())
        .collect();
    let (online, supported_set, available_set, presence_expires_in_ms) = match ctx
        .b2
        .personal_device_queries
        .discovery_for_device(&input.device_id)
    {
        Some((supported, remaining)) => {
            let supported_set: BTreeSet<DeviceQueryKind> = supported
                .into_iter()
                .map(QueryKind::to_protocol_kind)
                .collect();
            let available_set: BTreeSet<DeviceQueryKind> =
                supported_set.intersection(&allowed_set).copied().collect();
            let ms = u32::try_from(remaining.as_millis()).unwrap_or(u32::MAX);
            (true, supported_set, available_set, ms)
        }
        None => (false, BTreeSet::new(), BTreeSet::new(), 0),
    };
    let b2 = std::sync::Arc::clone(ctx.b2);
    let device_id_check = input.device_id.clone();
    let expected_permits: Vec<DeviceQueryPermit> =
        permits.into_iter().map(|(_, permit)| permit).collect();
    let recheck = run_db(ctx.db, move |db| {
        b2.with_remote_access_lock(|| {
            let still_standard = b2
                .verified_mobile_session_by_id(&device_id_check)
                .is_some_and(|s| s.scope == SCOPE_MOBILE_STANDARD);
            recheck_discovery_permits(db, still_standard, &owner, &expected_permits)
        })
    })
    .await;
    if let Err(err) = recheck {
        return db_error_response(err, &ctx.as_batch1());
    }
    let body = DeviceDiscoveryResponse {
        schema: DEVICE_DISCOVERY_SCHEMA,
        device_id: input.device_id,
        online,
        supported_kinds: supported_set.into_iter().collect(),
        allowed_kinds: allowed_set.into_iter().collect(),
        available_kinds: available_set.into_iter().collect(),
        presence_expires_in_ms,
    };
    json_response_opts(StatusCode::OK, &body, ctx.csp_host, ctx.skip_csp)
}

fn recheck_discovery_permits(
    db: &af_desk_db::DeskDb,
    still_standard: bool,
    owner: &str,
    expected_permits: &[DeviceQueryPermit],
) -> Result<(), DbError> {
    if !still_standard {
        return Err(DbError::Conflict {
            code: "permission_changed",
            message: "Permission changed".into(),
        });
    }
    let (current_owner, _) =
        db.personal_install_owner(false)?
            .ok_or_else(|| DbError::Conflict {
                code: "permission_changed",
                message: "Permission changed".into(),
            })?;
    if current_owner != owner {
        return Err(DbError::Conflict {
            code: "permission_changed",
            message: "Permission changed".into(),
        });
    }
    for expected in expected_permits {
        db.verify_personal_device_permit(
            &expected.owner,
            &expected.device_id,
            &expected.bot_id,
            &expected.conversation_id,
            expected.query_kind.as_str(),
            Some(expected),
        )
        .map_err(|err| match err {
            DbError::Forbidden { .. }
            | DbError::NotFound {
                code: "bot_not_found",
                ..
            } => DbError::Conflict {
                code: "permission_changed",
                message: "Permission changed".into(),
            },
            other => other,
        })?;
    }
    Ok(())
}

async fn handle_query(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !is_local_owner(ctx) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        );
    }
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device query request",
        );
    }
    let Ok(input) = serde_json::from_slice::<QueryInput>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device query request",
        );
    };
    let timeout_ms = input.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    if !identifier(&input.request_id)
        || !identifier(&input.device_id)
        || !identifier(&input.bot_id)
        || !identifier(&input.conversation_id)
        || !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device query fields",
        );
    }
    let Ok(scope) = validate_scope(input.query_kind, input.scope) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid query scope",
        );
    };
    let Some(session) = ctx.b2.verified_mobile_session_by_id(&input.device_id) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "device_not_found",
            "Paired device not found",
        );
    };
    if session.scope != SCOPE_MOBILE_STANDARD {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "readonly_device_forbidden",
            "Read-only devices cannot execute local data queries",
        );
    }
    let live = ctx.b2.live_standard_mobile_device_ids();
    let cap_available = run_db(ctx.db, move |db| {
        db.personal_device_query_available_for_devices(&live)
    })
    .await;
    if !matches!(cap_available, Ok(true)) {
        return unavailable_response_with_message(
            Capability::PersonalDeviceQuery,
            Reason::Disabled,
            "Allow a device query permission first.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let device_id = input.device_id.clone();
    let bot_id = input.bot_id.clone();
    let conversation_id = input.conversation_id.clone();
    let query_kind = input.query_kind;
    let permit = match run_db(ctx.db, move |db| {
        let (owner, _) = db
            .personal_install_owner(false)?
            .ok_or_else(|| DbError::Forbidden {
                code: "personal_device_query_denied",
                message: "Install owner not configured".into(),
            })?;
        db.verify_personal_device_permit(
            &owner,
            &device_id,
            &bot_id,
            &conversation_id,
            query_kind.as_str(),
            None,
        )
    })
    .await
    {
        Ok(permit) => permit,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let permission_version = permit.permission_version;
    let meta = || QueryMeta {
        request_id: &input.request_id,
        device_id: &input.device_id,
        query_kind: input.query_kind,
        permission_version: Some(permission_version),
    };
    let (rx, expires_at) = match ctx.b2.personal_device_queries.enqueue(
        input.request_id.clone(),
        permit.clone(),
        input.query_kind,
        scope.clone(),
        Duration::from_millis(timeout_ms),
    ) {
        Ok(pair) => pair,
        Err(EnqueueError::Offline) => {
            return status_error_response(
                ctx,
                StatusCode::SERVICE_UNAVAILABLE,
                "offline",
                "source_unavailable",
                "Selected device is offline",
                meta(),
            );
        }
        Err(EnqueueError::UnsupportedDevice) => {
            return status_error_response(
                ctx,
                StatusCode::NOT_IMPLEMENTED,
                "unsupported_device",
                "unsupported_device",
                "Selected device does not support this query kind",
                meta(),
            );
        }
        Err(EnqueueError::DuplicateRequest) => {
            return ctx.err(
                StatusCode::CONFLICT,
                "duplicate_request",
                "Request ID was already used",
            );
        }
        Err(EnqueueError::Overloaded) => {
            return ctx.err(
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "Too many pending device queries",
            );
        }
    };

    let mut guard = CleanupGuard::new(&ctx.b2.personal_device_queries, input.request_id.clone());
    let mut rx = rx;
    let outcome = loop {
        let wake_at = ctx
            .b2
            .personal_device_queries
            .next_wake_deadline(&input.device_id, expires_at);
        match tokio::time::timeout_at(tokio::time::Instant::from_std(wake_at), &mut rx).await {
            Ok(Ok(outcome)) => {
                guard.disarm();
                break outcome;
            }
            Ok(Err(_)) => {
                guard.disarm();
                return status_error_response(
                    ctx,
                    StatusCode::CONFLICT,
                    "revoked",
                    "permission_changed",
                    "Device query was revoked",
                    meta(),
                );
            }
            Err(_) => {
                ctx.b2.personal_device_queries.prune_now();
                if let Ok(outcome) = rx.try_recv() {
                    guard.disarm();
                    break outcome;
                }
                if Instant::now() >= expires_at {
                    drop(guard);
                    return status_error_response(
                        ctx,
                        StatusCode::GATEWAY_TIMEOUT,
                        "timed_out",
                        "device_query_timed_out",
                        "Device query timed out",
                        meta(),
                    );
                }
            }
        }
    };

    match outcome {
        DeviceQueryOutcome::Denied => status_error_response(
            ctx,
            StatusCode::FORBIDDEN,
            "denied",
            "device_query_denied",
            "Device denied local data query",
            meta(),
        ),
        DeviceQueryOutcome::Revoked => status_error_response(
            ctx,
            StatusCode::CONFLICT,
            "revoked",
            "permission_changed",
            "Device query permission was revoked",
            meta(),
        ),
        DeviceQueryOutcome::Offline => status_error_response(
            ctx,
            StatusCode::SERVICE_UNAVAILABLE,
            "offline",
            "source_unavailable",
            "Selected device went offline",
            meta(),
        ),
        DeviceQueryOutcome::TimedOut => status_error_response(
            ctx,
            StatusCode::GATEWAY_TIMEOUT,
            "timed_out",
            "device_query_timed_out",
            "Device query timed out",
            meta(),
        ),
        DeviceQueryOutcome::Accepted(payload) => {
            let b2 = std::sync::Arc::clone(ctx.b2);
            let device_id_check = input.device_id.clone();
            let expected = permit.clone();
            let recheck = run_db(ctx.db, move |db| {
                b2.with_remote_access_lock(|| {
                    let still_standard = b2
                        .verified_mobile_session_by_id(&device_id_check)
                        .is_some_and(|s| s.scope == SCOPE_MOBILE_STANDARD);
                    if !still_standard || Instant::now() > expires_at {
                        return Err(DbError::Conflict {
                            code: "permission_changed",
                            message: "Permission changed".into(),
                        });
                    }
                    let (owner, _) =
                        db.personal_install_owner(false)?
                            .ok_or_else(|| DbError::Conflict {
                                code: "permission_changed",
                                message: "Permission changed".into(),
                            })?;
                    if owner != expected.owner {
                        return Err(DbError::Conflict {
                            code: "permission_changed",
                            message: "Permission changed".into(),
                        });
                    }
                    db.verify_personal_device_permit(
                        &expected.owner,
                        &expected.device_id,
                        &expected.bot_id,
                        &expected.conversation_id,
                        expected.query_kind.as_str(),
                        Some(&expected),
                    )
                })
            })
            .await;
            if recheck.is_err() {
                drop(payload);
                return status_error_response(
                    ctx,
                    StatusCode::CONFLICT,
                    "revoked",
                    "permission_changed",
                    "Permission changed before response delivery",
                    meta(),
                );
            }
            ctx.b2
                .personal_device_queries
                .record_delivered(&input.request_id, permit, scope);
            let response = json_response_opts(
                StatusCode::OK,
                &json!({
                    "status": "accepted",
                    "requestId": input.request_id,
                    "deviceId": input.device_id,
                    "botId": input.bot_id,
                    "conversationId": input.conversation_id,
                    "queryKind": input.query_kind.as_str(),
                    "permissionVersion": permission_version,
                    "observedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
                    "result": payload,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
            drop(payload);
            response
        }
    }
}

async fn handle_pending(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let device_id = match verified_standard_mobile(ctx) {
        Ok(id) => id,
        Err(resp) => return *resp,
    };
    if ctx.raw_query.is_some() || !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No query parameters or body expected",
        );
    }
    let candidates = ctx
        .b2
        .personal_device_queries
        .list_pending_for_device(&device_id);
    let mut active = Vec::new();
    for item in candidates {
        let expected = item.permit.clone();
        let valid = run_db(ctx.db, move |db| {
            let (owner, _) =
                db.personal_install_owner(false)?
                    .ok_or_else(|| DbError::Conflict {
                        code: "permission_changed",
                        message: "Permission changed".into(),
                    })?;
            if owner != expected.owner {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Permission changed".into(),
                });
            }
            db.verify_personal_device_permit(
                &expected.owner,
                &expected.device_id,
                &expected.bot_id,
                &expected.conversation_id,
                expected.query_kind.as_str(),
                Some(&expected),
            )
        })
        .await;
        if valid.is_ok() {
            active.push(json!({
                "requestId": item.request_id,
                "deviceId": item.permit.device_id,
                "botId": item.permit.bot_id,
                "conversationId": item.permit.conversation_id,
                "queryKind": item.query_kind.as_str(),
                "scope": item.scope.to_json(),
                "expiresAt": item.expires_at_iso,
                "permissionVersion": item.permit.permission_version,
            }));
        } else {
            ctx.b2
                .personal_device_queries
                .revoke_request(&item.request_id);
        }
    }
    json_response_opts(
        StatusCode::OK,
        &json!({
            "deviceId": device_id,
            "requests": active,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_respond(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let device_id = match verified_standard_mobile(ctx) {
        Ok(id) => id,
        Err(resp) => return *resp,
    };
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device response payload",
        );
    }
    let Ok(input) = serde_json::from_slice::<RespondInput>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device response payload",
        );
    };
    if !identifier(&input.request_id)
        || !identifier(&input.device_id)
        || input.permission_version <= 0
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device response identifiers",
        );
    }
    if input.device_id != device_id {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "device_id_mismatch",
            "Device identifier does not match authenticated session",
        );
    }
    let (permit, _kind, scope) = match ctx.b2.personal_device_queries.peek_for_response(
        &input.request_id,
        &device_id,
        input.permission_version,
    ) {
        Ok(found) => found,
        Err(err) => return respond_error_response(ctx, err),
    };
    let expected = permit.clone();
    let recheck = run_db(ctx.db, move |db| {
        let (owner, _) = db
            .personal_install_owner(false)?
            .ok_or_else(|| DbError::Conflict {
                code: "permission_changed",
                message: "Permission changed".into(),
            })?;
        if owner != expected.owner {
            return Err(DbError::Conflict {
                code: "permission_changed",
                message: "Permission changed".into(),
            });
        }
        db.verify_personal_device_permit(
            &expected.owner,
            &expected.device_id,
            &expected.bot_id,
            &expected.conversation_id,
            expected.query_kind.as_str(),
            Some(&expected),
        )
    })
    .await;
    if recheck.is_err() {
        ctx.b2
            .personal_device_queries
            .revoke_request(&input.request_id);
        return respond_error_response(ctx, RespondError::Revoked);
    }

    let (outcome, status_str) = match input.decision {
        DeviceDecision::Denied => {
            if input.payload.is_some() {
                return respond_error_response(ctx, RespondError::InvalidPayload);
            }
            (DeviceQueryOutcome::Denied, "denied")
        }
        DeviceDecision::Accepted => {
            let Some(raw_payload) = input.payload else {
                return respond_error_response(ctx, RespondError::InvalidPayload);
            };
            let validated = match validate_payload(&scope, raw_payload) {
                Ok(v) => v,
                Err(err) => return respond_error_response(ctx, err),
            };
            (DeviceQueryOutcome::Accepted(validated), "accepted")
        }
    };

    match ctx.b2.personal_device_queries.complete_response(
        &input.request_id,
        &device_id,
        input.permission_version,
        outcome,
    ) {
        Ok(()) => json_response_opts(
            StatusCode::OK,
            &json!({
                "recorded": true,
                "requestId": input.request_id,
                "status": status_str,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => respond_error_response(ctx, err),
    }
}

fn insert_not_allowed() -> DbError {
    DbError::Forbidden {
        code: "personal_device_query_denied",
        message: "Personal device query not allowed".into(),
    }
}

fn current_insert_permit(
    db: &af_desk_db::DeskDb,
    still_standard: bool,
    input: &InsertInput,
    expected: Option<&DeviceQueryPermit>,
) -> Result<DeviceQueryPermit, DbError> {
    if !still_standard {
        return Err(insert_not_allowed());
    }
    let (owner, _) = db
        .personal_install_owner(false)?
        .ok_or_else(insert_not_allowed)?;
    db.verify_personal_device_permit(
        &owner,
        &input.device_id,
        &input.bot_id,
        &input.conversation_id,
        input.query_kind.as_str(),
        expected,
    )
    .map_err(|err| match err {
        DbError::Forbidden { .. }
        | DbError::NotFound {
            code: "bot_not_found",
            ..
        } => insert_not_allowed(),
        other => other,
    })
}

async fn handle_insert(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !is_local_owner(ctx) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        );
    }
    let input = (ctx.raw_query.is_none() && ctx.body.len() <= MAX_BODY)
        .then(|| serde_json::from_slice::<InsertInput>(ctx.body).ok())
        .flatten()
        .filter(|input| {
            input.permission_version > 0
                && [
                    &input.request_id,
                    &input.device_id,
                    &input.bot_id,
                    &input.conversation_id,
                ]
                .iter()
                .all(|id| identifier(id))
        });
    let Some(input) = input else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid device insert request",
        );
    };
    let input = std::sync::Arc::new(input);
    let standard_device = |b2: &crate::batch2_state::Batch2State, device_id: &str| {
        b2.verified_mobile_session_by_id(device_id)
            .is_some_and(|s| s.scope == SCOPE_MOBILE_STANDARD)
    };
    let duplicate = || {
        ctx.err(
            StatusCode::CONFLICT,
            "duplicate_request",
            "This answer was already inserted",
        )
    };
    let still_standard = standard_device(ctx.b2, &input.device_id);
    let checked = std::sync::Arc::clone(&input);
    let (permit, stored) = match run_db(ctx.db, move |db| {
        let permit = current_insert_permit(db, still_standard, &checked, None)?;
        let stored = db.device_answer_inserted(&checked.bot_id, &checked.request_id)?;
        Ok((permit, stored))
    })
    .await
    {
        Ok(found) => found,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    if stored {
        return duplicate();
    }
    let answered = ctx.b2.personal_device_queries.answered(&input.request_id);
    if answered.as_ref().is_some_and(|entry| {
        entry.permit.device_id != permit.device_id
            || entry.permit.bot_id != permit.bot_id
            || entry.permit.conversation_id != permit.conversation_id
            || entry.permit.query_kind != permit.query_kind
    }) {
        return db_error_response(insert_not_allowed(), &ctx.as_batch1());
    }
    if answered.as_ref().is_some_and(|entry| entry.inserted) {
        return duplicate();
    }
    let Some(answered) = answered.filter(|entry| {
        entry.permit == permit && permit.permission_version == input.permission_version
    }) else {
        return respond_error_response(ctx, RespondError::PermissionChanged);
    };
    let text = match inserted_text(&answered.scope, input.payload.clone()) {
        Ok(text) => text,
        Err(err) => return respond_error_response(ctx, err),
    };
    let direct_api = std::sync::Arc::clone(&ctx.state.bot.direct_api);
    let data_dir = ctx.data_dir.to_path_buf();
    let checked = std::sync::Arc::clone(&input);
    match run_db(ctx.db, move |db| {
        let snapshot =
            direct_api.probe_snapshot(Some(db), Some(&data_dir), Some(direct_api.keystore()));
        let probe = crate::capability::ProbeCtx::default().with_direct_api(snapshot);
        device_answer_rejection(db, &checked.bot_id, &probe)
    })
    .await
    {
        Ok(None) => {}
        Ok(Some(err)) => {
            return capability_error_response(Some(ctx.data_dir), &err, ctx.csp_host, ctx.skip_csp);
        }
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    }
    let b2 = std::sync::Arc::clone(ctx.b2);
    let actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let inserting = std::sync::Arc::clone(&input);
    let prepared = run_db(ctx.db, move |db| {
        b2.with_remote_access_lock(|| {
            let still_standard = standard_device(&b2, &inserting.device_id);
            current_insert_permit(db, still_standard, &inserting, Some(&answered.permit))?;
            prepare_device_answer_turn(
                db,
                &inserting.bot_id,
                &json!({
                    "conversationId": inserting.conversation_id,
                    "content": text,
                    "clientMessageId": device_insert_message_id(&inserting.request_id),
                }),
                actor_grant,
            )
        })
    })
    .await;
    let (payload, turn) = match prepared {
        Ok(prepared) => prepared,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    ctx.b2
        .personal_device_queries
        .mark_inserted(&input.request_id);
    let Some(turn) = turn else {
        return duplicate();
    };
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    spawn_bot_chat_turn(
        BotChatRuntime {
            db: ctx.db.clone(),
            state: ctx.state.bot.clone(),
            realtime: ctx.realtime.clone(),
            data_dir: ctx.data_dir.to_path_buf(),
        },
        turn,
    );
    json_response_opts(StatusCode::CREATED, &payload, ctx.csp_host, ctx.skip_csp)
}

fn respond_error_response(ctx: &Batch3Context<'_>, err: RespondError) -> Response<Full<Bytes>> {
    match err {
        RespondError::DuplicateResponse => ctx.err(
            StatusCode::CONFLICT,
            "duplicate_response",
            "Response already submitted for this one-shot request",
        ),
        RespondError::Expired => ctx.err(
            StatusCode::GONE,
            "request_expired",
            "Device query request has expired",
        ),
        RespondError::Revoked | RespondError::PermissionChanged => ctx.err(
            StatusCode::CONFLICT,
            "permission_changed",
            "Device query permission was revoked or changed",
        ),
        RespondError::DeviceMismatch => ctx.err(
            StatusCode::FORBIDDEN,
            "device_id_mismatch",
            "Device is not the target of this request",
        ),
        RespondError::InvalidPayload => ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_device_payload",
            "Response payload does not match requested scope",
        ),
        RespondError::NotFound => ctx.err(
            StatusCode::NOT_FOUND,
            "request_not_found",
            "Pending device query request not found",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_never_reached_the_owner_cannot_be_inserted() {
        let service = DeviceQueryService::default();
        service.set_presence(
            "phone",
            true,
            BTreeSet::from([QueryKind::CalendarBusy]),
            Duration::from_secs(60),
        );
        let permit = DeviceQueryPermit {
            owner: "owner".into(),
            binding: "binding".into(),
            device_id: "phone".into(),
            bot_id: "bot".into(),
            conversation_id: "conversation".into(),
            query_kind: QUERY_KIND_CALENDAR_BUSY.into(),
            permission_version: 1,
            stop_epoch: 0,
        };
        let at = |text: &str| DateTime::parse_from_rfc3339(text).expect("time");
        let scope = ValidatedScope::CalendarBusy {
            time_zone: "Asia/Seoul".into(),
            start: at("2026-12-20T00:00:00+09:00"),
            end: at("2026-12-22T00:00:00+09:00"),
        };
        let (rx, _) = service
            .enqueue(
                "request".into(),
                permit.clone(),
                QueryKind::CalendarBusy,
                scope.clone(),
                Duration::from_secs(30),
            )
            .unwrap_or_else(|_| panic!("enqueue"));
        drop(rx);
        let outcome = DeviceQueryOutcome::Accepted(json!({ "busy": [] }));
        service
            .complete_response("request", "phone", 1, outcome)
            .unwrap_or_else(|_| panic!("respond"));
        assert!(service.answered("request").is_none());
        service.record_delivered("request", permit.clone(), scope.clone());
        assert!(service.answered("request").is_some());
        service.inner.lock().expect("inner").tombstones.clear();
        let again = service.enqueue(
            "request".into(),
            permit,
            QueryKind::CalendarBusy,
            scope,
            Duration::from_secs(30),
        );
        assert!(matches!(again, Err(EnqueueError::DuplicateRequest)));
    }

    #[test]
    fn inserted_times_show_the_offset_only_when_the_clock_changes() {
        let at = |text: &str| DateTime::parse_from_rfc3339(text).expect("time");
        let scope = |start: &str, end: &str| ValidatedScope::CalendarBusy {
            time_zone: "America/New_York".into(),
            start: at(start),
            end: at(end),
        };
        let busy = |start: &str, end: &str| {
            json!({
                "timeZone": "America/New_York",
                "busy": [{ "start": start, "end": end }],
            })
        };
        let changing = inserted_text(
            &scope("2026-11-01T00:00:00-04:00", "2026-11-03T00:00:00-05:00"),
            busy("2026-11-01T05:30:00Z", "2026-11-01T06:10:00Z"),
        )
        .unwrap_or_else(|_| panic!("clock change"));
        assert!(
            changing.contains("- 2026-11-01 01:30 (UTC-04:00) ~ 01:10 (UTC-05:00)"),
            "{changing}"
        );
        let steady = inserted_text(
            &scope("2026-12-01T00:00:00-05:00", "2026-12-03T00:00:00-05:00"),
            busy("2026-12-01T15:00:00Z", "2026-12-01T16:00:00Z"),
        )
        .unwrap_or_else(|_| panic!("steady clock"));
        assert!(steady.contains("- 2026-12-01 10:00 ~ 11:00"), "{steady}");
        assert!(!steady.contains("(UTC"), "{steady}");
    }

    #[test]
    fn recheck_discovery_permits_returns_permission_changed_on_races() {
        let root = std::env::temp_dir().join(format!("af-disc-recheck-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("mkdir");
        let db = af_desk_db::DeskDb::open(
            &root.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.create_bot(&json!({
            "botId": "bot-rc",
            "slug": "bot-rc",
            "displayName": "Recheck Bot",
            "agentHarness": "codex",
            "subagentConfig": {"mode": "off"}
        }))
        .expect("create bot");
        let (owner, _) = db.personal_install_owner(true).expect("owner").unwrap();
        db.set_personal_device_permission(
            &owner,
            "dev-rc",
            "bot-rc",
            "conv-bot-rc",
            QUERY_KIND_CALENDAR_BUSY,
            true,
        )
        .expect("grant cal");
        let permit = db
            .verify_personal_device_permit(
                &owner,
                "dev-rc",
                "bot-rc",
                "conv-bot-rc",
                QUERY_KIND_CALENDAR_BUSY,
                None,
            )
            .expect("permit");

        assert!(
            recheck_discovery_permits(&db, true, &owner, std::slice::from_ref(&permit)).is_ok()
        );

        let assert_changed = |res: Result<(), DbError>| match res {
            Err(DbError::Conflict {
                code: "permission_changed",
                ..
            }) => {}
            other => panic!("expected permission_changed, got {other:?}"),
        };

        assert_changed(recheck_discovery_permits(
            &db,
            false,
            &owner,
            std::slice::from_ref(&permit),
        ));
        assert_changed(recheck_discovery_permits(
            &db,
            true,
            "other-owner",
            std::slice::from_ref(&permit),
        ));

        db.set_personal_device_permission(
            &owner,
            "dev-rc",
            "bot-rc",
            "conv-bot-rc",
            QUERY_KIND_CONTACT_SELECTED,
            true,
        )
        .expect("bump version");
        assert_changed(recheck_discovery_permits(
            &db,
            true,
            &owner,
            std::slice::from_ref(&permit),
        ));

        let bumped = db
            .verify_personal_device_permit(
                &owner,
                "dev-rc",
                "bot-rc",
                "conv-bot-rc",
                QUERY_KIND_CALENDAR_BUSY,
                None,
            )
            .expect("bumped permit");
        db.set_personal_device_permission(
            &owner,
            "dev-rc",
            "bot-rc",
            "conv-bot-rc",
            QUERY_KIND_CALENDAR_BUSY,
            false,
        )
        .expect("revoke cal");
        assert_changed(recheck_discovery_permits(&db, true, &owner, &[bumped]));

        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }
}
