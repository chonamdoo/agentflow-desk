use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use af_desk_db::personal_assist::validate_opaque_id;
use af_desk_db::personal_drafts::DraftScope;
use af_desk_db::personal_safety::{
    BootFeatureVerdict, PersonalViolation, SafetyAccessVerdict, SafetyPolicyBlock, is_safety_error,
    observed_violation, reply_style_unavailable,
};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{HeaderValue, Method, StatusCode, header::CACHE_CONTROL};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::auth::IngressMode;
use crate::batch2_state::Batch2State;
use crate::capability::{Capability, Reason, State, unavailable_response};
use crate::event_hub::Batch4State;
use crate::personal_release::{ReleaseGate, unavailable};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::ssh_attach::SshAttachManager;

pub const LOCAL: &str = "desktop_owner:local-human";

#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAssistContext {
    pub account_id: String,
    pub device_id: String,
}

#[derive(Clone, PartialEq, Eq)]
enum Principal {
    Local,
    Attach(String),
    Mobile(String),
}

impl Principal {
    fn from_session(
        state: &Batch2State,
        mode: &IngressMode,
        actor: &str,
        bearer: Option<&str>,
        ticket_session: Option<&str>,
    ) -> Option<Self> {
        if let Some(id) = ticket_session {
            return Some(Self::Mobile(id.to_owned()));
        }
        if actor == LOCAL && matches!(mode, IngressMode::Local) {
            return Some(Self::Local);
        }
        if let IngressMode::SshAttach { .. } = mode {
            let id = actor.strip_prefix("ssh_attach:")?;
            return Some(Self::Attach(id.to_owned()));
        }
        if actor == "mobile:standard" {
            let verified = state.verify_cds_token(bearer?)?;
            if verified.scope == actor {
                return Some(Self::Mobile(verified.session_id));
            }
        }
        None
    }

    fn device_id(&self) -> String {
        match self {
            Self::Local => LOCAL.to_owned(),
            Self::Attach(id) => format!("ssh_attach:{id}"),
            Self::Mobile(id) => id.clone(),
        }
    }

    fn generation(&self, b2: &Batch2State, account: &str) -> Option<Uuid> {
        match self {
            Self::Local => Some(Uuid::nil()),
            Self::Attach(id) => b2
                .personal
                .attach
                .get()?
                .upgrade()?
                .session_subscription(id)?
                .is_active()
                .then_some(Uuid::nil()),
            Self::Mobile(id) => b2.personal_mobile(id, account, None)?.0,
        }
    }
}

#[derive(Default)]
pub struct PersonalAccess {
    pub attach: OnceLock<Weak<SshAttachManager>>,
    pub realtime: OnceLock<Weak<Batch4State>>,
    listeners: Mutex<Vec<Listener>>,
    binding: Mutex<Option<String>>,
    feature: Mutex<Option<Uuid>>,
    pub enabled: AtomicBool,
    pub release: ReleaseGate,
}

#[derive(Clone, Copy)]
pub struct PersonalConnection(pub Uuid);

#[derive(Clone)]
pub struct PersonalAssistGrant {
    pub context: PersonalAssistContext,
    principal: Principal,
    generation: Uuid,
    binding: String,
    feature: Uuid,
    connection: Option<PersonalConnection>,
    pub b2: Arc<Batch2State>,
    pub db: Arc<DeskDb>,
}

tokio::task_local! {
    pub static REQUEST_GRANT: Option<PersonalAssistGrant>;
}

fn denied() -> DbError {
    DbError::Forbidden {
        code: "owner_required",
        message: "Personal assist access required".into(),
    }
}

impl PersonalAssistGrant {
    fn issue(
        db: &Arc<DeskDb>,
        b2: &Arc<Batch2State>,
        principal: Principal,
    ) -> Result<Self, DbError> {
        b2.with_remote_access_lock(|| {
            b2.personal.ensure_released(db)?;
            if matches!(principal, Principal::Attach(_)) && principal.generation(b2, "").is_none() {
                return Err(denied());
            }
            let (account_id, binding) =
                b2.personal
                    .identity(db, b2, !matches!(principal, Principal::Mobile(_)))?;
            let generation = principal.generation(b2, &binding).ok_or_else(denied)?;
            Ok(Self {
                context: PersonalAssistContext {
                    account_id,
                    device_id: principal.device_id(),
                },
                principal,
                generation,
                binding,
                feature: b2.personal.feature_generation()?,
                connection: None,
                b2: Arc::clone(b2),
                db: Arc::clone(db),
            })
        })
    }

    pub fn confirm<T>(&self, action: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
        self.b2.with_remote_access_lock(|| {
            self.b2.personal.ensure_released(&self.db)?;
            let account = &self.context.account_id;
            if self.b2.personal.identity(&self.db, &self.b2, false)?
                != (account.clone(), self.binding.clone())
                || self.principal.generation(&self.b2, &self.binding) != Some(self.generation)
                || self.b2.personal.feature_generation()? != self.feature
            {
                return Err(denied());
            }
            self.b2.personal.settle_action(&self.db, action())
        })
    }

    pub fn draft_identity(&self) -> Result<(String, String, String, String), DbError> {
        let session = match &self.principal {
            Principal::Local => format!("local:{}", self.connection.ok_or_else(denied)?.0),
            Principal::Attach(id) => format!("attach:{id}"),
            Principal::Mobile(id) => format!("mobile:{id}"),
        };
        Ok((
            session,
            self.generation.to_string(),
            self.binding.clone(),
            self.feature.to_string(),
        ))
    }

    pub fn is_current(&self) -> bool {
        self.confirm(|| Ok(())).is_ok()
    }

    pub(crate) fn style_changed_locked(&self) {
        self.b2.personal.notify(&self.b2, &self.binding, None);
    }

    fn decision(&self, id: &str, decision: Option<bool>) -> Result<bool, DbError> {
        if self.principal != Principal::Local {
            return Err(denied());
        }
        let id = validate_opaque_id(id, "invalid_device_id")?;
        self.confirm(|| {
            let account = &self.binding;
            let (generation, revoked) = self
                .b2
                .personal_mobile(&id, account, decision)
                .ok_or_else(|| DbError::NotFound {
                    code: "device_not_found",
                    message: "Device not found".into(),
                })?;
            if revoked {
                let purge = self.db.purge_personal_draft_session(
                    &self.context.account_id,
                    &format!("mobile:{id}"),
                );
                self.b2.personal.notify(&self.b2, account, Some(&id));
                if let Err(error) = purge
                    && is_safety_error(&error)
                {
                    return Err(error);
                }
            }
            Ok(generation.is_some())
        })
    }
}

pub trait InstallOwnerContext {
    fn personal_state(&self) -> &Arc<Batch2State>;
    fn ingress_mode(&self) -> &crate::auth::IngressMode;
    fn actor(&self) -> &str;
}

pub fn is_install_owner(ctx: &impl InstallOwnerContext) -> bool {
    let state = ctx.personal_state();
    match Principal::from_session(state, ctx.ingress_mode(), ctx.actor(), None, None) {
        Some(Principal::Local) => true,
        Some(principal @ Principal::Attach(_)) => principal.generation(state, "").is_some(),
        _ => false,
    }
}

pub fn change_owner_settings(
    db: &DeskDb,
    b2: &Batch2State,
    data_dir: &Path,
    patch: &serde_json::Value,
    writer: af_desk_db::SettingsWriter,
) -> Result<serde_json::Value, DbError> {
    change_owner_settings_with_project_skill_pins(db, b2, data_dir, patch, writer, None)
}

pub fn change_owner_settings_with_project_skill_pins(
    db: &DeskDb,
    b2: &Batch2State,
    data_dir: &Path,
    patch: &serde_json::Value,
    writer: af_desk_db::SettingsWriter,
    project_skill_pins: Option<&std::collections::BTreeMap<String, serde_json::Value>>,
) -> Result<serde_json::Value, DbError> {
    let is_owner = writer != af_desk_db::SettingsWriter::Other;
    if project_skill_pins.is_some() && !is_owner {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: "Only the owner can approve project skills.".into(),
        });
    }
    b2.with_remote_access_lock(|| {
        let Some(target) = af_desk_db::settings::parse_reply_style_patch(patch, is_owner)? else {
            let reply_style_available =
                b2.personal.reply_style_state_locked(db) == State::Available;
            return db.patch_settings_json_for_server_with_project_skill_pins(
                data_dir,
                patch,
                writer,
                reply_style_available,
                project_skill_pins,
            );
        };
        if project_skill_pins.is_some() {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "Change reply style separately.".into(),
            });
        }
        if !target {
            let was_enabled = b2.personal.enabled.swap(false, Ordering::AcqRel);
            b2.personal.retire_feature_generation();
            match db.disable_personal_feature_state_only() {
                Ok(()) => b2.personal.release.clear_unsaved_disable(),
                Err(_) => {
                    b2.personal.release.mark_unsaved_disable();
                    b2.personal.release.mark_cleanup_due();
                }
            }
            let result =
                db.patch_settings_json_for_server_with_reply_style(data_dir, patch, writer, false);
            match &result {
                Ok(_) => b2.personal.release.clear_cleanup_due(),
                Err(error) => {
                    b2.personal.release.mark_cleanup_due();
                    if is_safety_error(error) {
                        b2.personal.stop(db, observed_violation(error));
                    }
                }
            }
            if was_enabled {
                b2.personal.notify_capability_changed();
            }
            return result;
        }
        let Some(evidence) = b2.personal.release.evidence().cloned() else {
            return Err(reply_style_unavailable());
        };
        if !b2.personal.release.is_open() || !db.personal_boot_cleanup_done() {
            return Err(reply_style_unavailable());
        }
        if b2.personal.release.has_unsaved_disable() {
            match db.disable_personal_feature_state_only() {
                Ok(()) => b2.personal.release.clear_unsaved_disable(),
                Err(_) => return Err(reply_style_unavailable()),
            }
        }
        if b2.personal.release.has_cleanup_due() {
            match db.disable_personal_assist_work() {
                Ok(()) => b2.personal.release.clear_cleanup_due(),
                Err(error) => {
                    if is_safety_error(&error) {
                        b2.personal.stop(db, observed_violation(&error));
                    }
                    return Err(reply_style_unavailable());
                }
            }
        }
        if b2.personal.enabled.load(Ordering::Acquire) {
            match b2.personal.release.verify_live(db) {
                Ok(SafetyAccessVerdict::Allowed) => {
                    return db
                        .try_read_settings_json_for_limit_resume(data_dir, true)
                        .inspect_err(|_| {
                            b2.personal.stop(db, None);
                        });
                }
                Ok(SafetyAccessVerdict::Blocked(block)) => {
                    b2.personal
                        .deactivate_on_policy_block(db, Some(data_dir), block);
                    return Err(reply_style_unavailable());
                }
                Err(_) => {
                    b2.personal.stop(db, None);
                    return Err(reply_style_unavailable());
                }
            }
        }
        match db.enable_personal_reply_style(data_dir, &evidence, b2.personal.release.session()) {
            Ok(projected) => {
                b2.personal.retire_feature_generation();
                b2.personal.enabled.store(true, Ordering::Release);
                b2.personal.notify_capability_changed();
                Ok(projected)
            }
            Err(err)
                if matches!(
                    &err,
                    DbError::Conflict {
                        code: "reply_style_unavailable",
                        ..
                    }
                ) =>
            {
                Err(err)
            }
            Err(err) => {
                b2.personal.stop(db, observed_violation(&err));
                if is_safety_error(&err) {
                    Err(reply_style_unavailable())
                } else {
                    Err(err)
                }
            }
        }
    })
}

pub fn capture(
    db: &Arc<DeskDb>,
    b2: &Arc<Batch2State>,
    mode: &IngressMode,
    actor: &str,
    bearer: Option<&str>,
) -> Result<PersonalAssistGrant, DbError> {
    let principal = Principal::from_session(b2, mode, actor, bearer, None).ok_or_else(denied)?;
    PersonalAssistGrant::issue(db, b2, principal)
}

pub fn authorize(ctx: &Batch3Context<'_>) -> Result<PersonalAssistGrant, DbError> {
    let grant = match REQUEST_GRANT.try_with(Clone::clone) {
        Ok(grant) => grant.ok_or_else(denied)?,
        Err(_) => capture(
            ctx.db,
            ctx.b2,
            ctx.ingress_mode,
            ctx.actor,
            ctx.bearer_token,
        )?,
    };
    if !grant.is_current() {
        return Err(denied());
    }
    Ok(grant)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Decision {
    account_id: String,
    allowed: bool,
}

type Reply = Response<Full<Bytes>>;

fn error(err: DbError, host: Option<&str>, skip: bool) -> Reply {
    let (status, code) = match err {
        DbError::Forbidden { code, .. } => (StatusCode::FORBIDDEN, code),
        DbError::NotFound { code, .. } => (StatusCode::NOT_FOUND, code),
        DbError::InvalidInput {
            code: "invalid_request",
            ..
        } => (StatusCode::BAD_REQUEST, "invalid_request"),
        DbError::InvalidInput { code, .. } => (StatusCode::UNPROCESSABLE_ENTITY, code),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "capability_unavailable"),
    };
    json_error_opts(status, code, code, host, skip)
}

fn invalid() -> DbError {
    DbError::InvalidInput {
        code: "invalid_request",
        message: "Invalid request".into(),
    }
}

pub fn resolve(
    grant: &PersonalAssistGrant,
    method: &Method,
    device: Option<&str>,
    raw_query: Option<&str>,
    body: &[u8],
) -> Result<serde_json::Value, DbError> {
    if device.is_some() && grant.principal != Principal::Local {
        return Err(denied());
    }
    if raw_query.is_some() || *method == Method::GET && !body.is_empty() {
        return Err(invalid());
    }
    let Some(id) = device else {
        return grant.confirm(|| Ok(json!(grant.context)));
    };
    let decision = if *method == Method::PUT {
        let change: Decision = serde_json::from_slice(body).map_err(|_| invalid())?;
        let account = validate_opaque_id(&change.account_id, "invalid_account_id")?;
        validate_opaque_id(id, "invalid_device_id")?;
        if account != grant.context.account_id {
            return Err(denied());
        }
        Some(change.allowed)
    } else {
        None
    };
    let allowed = grant.decision(id, decision)?;
    Ok(json!({"allowed":allowed}))
}

pub(crate) fn handle(method: &Method, path: &str, ctx: &Batch3Context<'_>) -> Option<Reply> {
    let route = path
        .strip_prefix("/personal-assist/")?
        .trim_end_matches('/');
    let device = if method == Method::GET && route == "context" {
        None
    } else if matches!(*method, Method::GET | Method::PUT) {
        let id = route.strip_prefix("devices/")?.strip_suffix("/access")?;
        if id.contains('/') {
            return None;
        }
        Some(id)
    } else {
        return None;
    };
    let host = ctx.csp_host;
    let skip = ctx.skip_csp;
    let mut reply = match ctx.b2.personal.reply_style_state(ctx.db, ctx.b2) {
        State::Unavailable(reason) => {
            unavailable_response(Capability::PersonalAssistReplyStyle, reason, host, skip)
        }
        State::Available => {
            let result = authorize(ctx).and_then(|grant| {
                let payload = resolve(&grant, method, device, ctx.raw_query, ctx.body)?;
                grant.confirm(|| Ok(json_response_opts(StatusCode::OK, &payload, host, skip)))
            });
            result.unwrap_or_else(|err| error(err, host, skip))
        }
    };
    reply
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Some(reply)
}

pub fn admit(
    grant: Result<PersonalAssistGrant, DbError>,
    parts: &mut http::request::Parts,
    path: &str,
    has_body: bool,
    host: Option<&str>,
    skip: bool,
) -> Option<Reply> {
    let result = grant.and_then(|mut grant| {
        grant.connection = parts.extensions.get::<PersonalConnection>().copied();
        let manages = path.starts_with("/personal-assist/devices/");
        if manages && grant.principal != Principal::Local {
            return Err(denied());
        }
        if parts.method == Method::GET
            && has_body
            && (manages || path.trim_end_matches('/') == "/personal-assist/context")
        {
            return Err(invalid());
        }
        parts.extensions.insert(grant);
        Ok(())
    });
    result.err().map(|err| {
        let mut reply = error(err, host, skip);
        reply
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        reply
    })
}

#[derive(Clone)]
struct Listener {
    principal: Principal,
    tx: mpsc::Sender<Notice>,
}

pub enum Notice {
    Revoked,
    Changed(String, Uuid),
}

pub struct PersonalSocket {
    principal: Principal,
    b2: Arc<Batch2State>,
    rx: mpsc::Receiver<Notice>,
}

impl PersonalAccess {
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_release_manifest_for_test(&mut self, raw: &str) {
        self.release = ReleaseGate::from_manifest(raw);
    }

    pub fn initialize_on_boot(&self, db: &DeskDb, data_dir: &Path) {
        match db.consume_personal_boot_state(
            data_dir,
            self.release.evidence(),
            self.release.session(),
        ) {
            Ok(BootFeatureVerdict::EnabledAndArmed) => {
                self.release.mark_armed_on_boot();
                self.retire_feature_generation();
                self.enabled.store(true, Ordering::Release);
            }
            Ok(BootFeatureVerdict::Disabled) => {
                self.enabled.store(false, Ordering::Release);
            }
            Err(_) => {
                self.release.trip(None);
                let _ = db.set_personal_feature_disabled(Some(data_dir));
                self.enabled.store(false, Ordering::Release);
            }
        }
    }

    pub fn reply_style_state(&self, db: &DeskDb, b2: &Batch2State) -> State {
        if !self.enabled.load(Ordering::Acquire) {
            return State::Unavailable(Reason::Disabled);
        }
        b2.with_remote_access_lock(|| self.reply_style_state_locked(db))
    }

    fn reply_style_state_locked(&self, db: &DeskDb) -> State {
        if !self.enabled.load(Ordering::Acquire) {
            return State::Unavailable(Reason::Disabled);
        }
        if !db.personal_assist_ready() {
            self.stop(db, None);
            return State::Unavailable(Reason::Disabled);
        }
        match self.release.verify_live(db) {
            Ok(SafetyAccessVerdict::Allowed) => State::Available,
            Ok(SafetyAccessVerdict::Blocked(block)) => {
                self.deactivate_on_policy_block(db, None, block);
                State::Unavailable(Reason::Disabled)
            }
            Err(_) => {
                self.stop(db, None);
                State::Unavailable(Reason::Disabled)
            }
        }
    }

    fn notify_capability_changed(&self) {
        if let Some(realtime) = self.realtime.get().and_then(Weak::upgrade) {
            realtime.publish_personal_capability_changed();
        }
    }

    fn feature_generation(&self) -> Result<Uuid, DbError> {
        let mut feature = self.feature.lock().map_err(|_| DbError::Poisoned)?;
        Ok(*feature.get_or_insert_with(Uuid::new_v4))
    }

    fn retire_feature_generation(&self) {
        *self.feature.lock().unwrap_or_else(PoisonError::into_inner) = Some(Uuid::new_v4());
    }

    fn ensure_released(&self, db: &DeskDb) -> Result<(), DbError> {
        if !self.enabled.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        if !db.personal_assist_ready() {
            return Err(self.stop(db, None));
        }
        match self.release.check_live(db) {
            Ok(SafetyAccessVerdict::Allowed) => Ok(()),
            Ok(SafetyAccessVerdict::Blocked(block)) => {
                self.deactivate_on_policy_block(db, None, block);
                Err(unavailable())
            }
            Err(_) => Err(self.stop(db, None)),
        }
    }

    fn deactivate_on_policy_block(
        &self,
        db: &DeskDb,
        data_dir: Option<&Path>,
        block: SafetyPolicyBlock,
    ) {
        let was_enabled = self.enabled.swap(false, Ordering::AcqRel);
        self.retire_feature_generation();
        if db.set_personal_feature_disabled(data_dir).is_err() {
            self.release.mark_unsaved_disable();
        }
        if block != SafetyPolicyBlock::ResidualRecovery
            && let Some(evidence) = self.release.evidence()
        {
            match db.cleanup_personal_safety_work(&evidence.deployment_id, self.release.session()) {
                Ok(()) => {}
                Err(error) if is_safety_error(&error) => {
                    self.release.trip(observed_violation(&error));
                    self.release.settle(db);
                }
                Err(_) => {
                    self.release.mark_cleanup_due();
                }
            }
        }
        if was_enabled {
            self.notify_capability_changed();
        }
    }

    fn stop(&self, db: &DeskDb, violation: Option<PersonalViolation>) -> DbError {
        let was_enabled = self.enabled.swap(false, Ordering::AcqRel);
        self.release.trip(violation);
        self.retire_feature_generation();
        self.release.settle(db);
        if was_enabled {
            self.notify_capability_changed();
        }
        unavailable()
    }

    fn settle_action<T>(&self, db: &DeskDb, result: Result<T, DbError>) -> Result<T, DbError> {
        if let Err(error) = &result
            && is_safety_error(error)
        {
            return Err(self.stop(db, observed_violation(error)));
        }
        self.ensure_released(db)?;
        result
    }

    pub fn finish(&self, b2: &Batch2State, db: &DeskDb, data_dir: Option<&Path>) {
        b2.with_remote_access_lock(|| {
            let was_enabled = self.enabled.swap(false, Ordering::AcqRel);
            let plan = self.release.begin_shutdown_with_state(was_enabled);
            self.retire_feature_generation();
            self.release
                .finish_shutdown_with_settings(db, data_dir, plan);
            if was_enabled {
                self.notify_capability_changed();
            }
        });
    }

    fn identity(
        &self,
        db: &DeskDb,
        b2: &Batch2State,
        provision: bool,
    ) -> Result<(String, String), DbError> {
        let identity = db.personal_install_owner(provision)?.ok_or_else(denied)?;
        let mut binding = self.binding.lock().map_err(|_| DbError::Poisoned)?;
        if let Some(previous) = binding.as_deref()
            && previous != identity.1
        {
            let mut listeners = self.listeners.lock().map_err(|_| DbError::Poisoned)?;
            listeners.retain(|peer| {
                if peer.tx.is_closed() {
                    return false;
                }
                peer.principal.generation(b2, previous).is_none()
                    || peer.tx.try_send(Notice::Revoked).is_ok()
            });
        }
        *binding = Some(identity.1.clone());
        Ok(identity)
    }

    fn notify(&self, b2: &Batch2State, account: &str, revoked: Option<&str>) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.retain(|peer| {
                if peer.tx.is_closed() {
                    return false;
                }
                let event = match revoked {
                    Some(id) if matches!(&peer.principal,Principal::Mobile(device) if device==id) => Notice::Revoked,
                    Some(_) => return true,
                    None => {
                        let Some(generation) = peer.principal.generation(b2,account) else {
                            return true;
                        };
                        Notice::Changed(account.to_owned(),generation)
                    }
                };
                peer.tx.try_send(event).is_ok()
            });
        }
    }
}

impl PersonalSocket {
    pub fn register(
        b2: &Arc<Batch2State>,
        mode: &IngressMode,
        actor: &str,
        bearer: Option<&str>,
        ticket: Option<&str>,
    ) -> Option<Self> {
        b2.personal.release.evidence()?;
        let principal = Principal::from_session(b2, mode, actor, bearer, ticket)?;
        Self::listen(b2, principal)
    }

    fn listen(b2: &Arc<Batch2State>, principal: Principal) -> Option<Self> {
        let (tx, rx) = mpsc::channel(32);
        let mut listeners = b2.personal.listeners.lock().ok()?;
        listeners.retain(|peer| !peer.tx.is_closed());
        listeners.push(Listener {
            principal: principal.clone(),
            tx,
        });
        Some(Self {
            principal,
            b2: Arc::clone(b2),
            rx,
        })
    }

    pub async fn receive(socket: &mut Option<Self>) -> Option<Notice> {
        match socket {
            Some(socket) => socket.rx.recv().await,
            None => std::future::pending().await,
        }
    }

    pub fn deliver<T>(
        &self,
        db: &DeskDb,
        notice: Notice,
        send: impl FnOnce(&str) -> T,
    ) -> Option<T> {
        self.b2.with_remote_access_lock(|| {
            let event = match notice {
                Notice::Revoked => "personal_assist.access_revoked",
                Notice::Changed(account, generation) => {
                    if self.b2.personal.ensure_released(db).is_err()
                        || self.principal.generation(&self.b2, &account) != Some(generation)
                        || self
                            .b2
                            .personal
                            .identity(db, &self.b2, false)
                            .ok()
                            .map(|(_, binding)| binding)
                            != Some(account)
                    {
                        return None;
                    }
                    "personal_assist.style_changed"
                }
            };
            Some(send(event))
        })
    }
}

#[derive(Clone)]
pub(crate) struct DraftGrant {
    grant: PersonalAssistGrant,
    capability: fn() -> State,
}

impl PersonalAssistGrant {
    pub(crate) fn for_draft(self) -> DraftGrant {
        DraftGrant {
            grant: self,
            capability: || State::Available,
        }
    }
}

fn session_lost() -> DbError {
    DbError::Forbidden {
        code: "session_expired",
        message: "Session ended".into(),
    }
}

impl crate::personal_drafts::DraftAccess for DraftGrant {
    fn scope(&self) -> Result<DraftScope, DbError> {
        let issued = &self.grant;
        let generation = issued.principal.generation(&issued.b2, &issued.binding);
        let missing = match &issued.principal {
            Principal::Mobile(id) => {
                generation.is_none() && !issued.b2.live_cds_mobile_device_ids().contains(id)
            }
            Principal::Attach(_) => generation.is_none(),
            Principal::Local => false,
        };
        if missing {
            return Err(session_lost());
        }
        if (self.capability)() != State::Available
            || !issued.b2.personal.enabled.load(Ordering::Acquire)
            || !issued.b2.personal.release.is_open()
        {
            return Err(unavailable());
        }
        if generation != Some(issued.generation)
            || issued.b2.personal.feature_generation()? != issued.feature
        {
            return Err(denied());
        }
        let (session_id, grant_generation, account_generation, feature_generation) =
            issued.draft_identity()?;
        Ok(DraftScope {
            account_id: issued.context.account_id.clone(),
            session_id,
            grant_generation,
            account_generation,
            feature_generation,
        })
    }

    fn confirm<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
        let issued = &self.grant;
        issued.b2.with_remote_access_lock(|| {
            let (owner, binding) = issued
                .db
                .personal_install_owner(false)?
                .ok_or_else(session_lost)?;
            self.available_locked()?;
            if owner != issued.context.account_id || binding != issued.binding {
                return Err(denied());
            }
            issued.b2.personal.settle_action(&issued.db, f())
        })
    }

    fn available(&self) -> Result<DraftScope, DbError> {
        self.grant
            .b2
            .with_remote_access_lock(|| self.available_locked())
    }

    fn observe_error(&self, error: &DbError) {
        if is_safety_error(error) {
            let issued = &self.grant;
            issued.b2.with_remote_access_lock(|| {
                issued
                    .b2
                    .personal
                    .stop(&issued.db, observed_violation(error));
            });
        }
    }

    fn on_background_error(&self) -> crate::personal_drafts::BackgroundErrorObserver {
        let b2 = Arc::downgrade(&self.grant.b2);
        Arc::new(move |db, error| {
            if is_safety_error(error)
                && let Some(b2) = b2.upgrade()
            {
                b2.with_remote_access_lock(|| {
                    b2.personal.stop(db, observed_violation(error));
                });
            }
        })
    }
}

impl DraftGrant {
    fn available_locked(&self) -> Result<DraftScope, DbError> {
        let issued = &self.grant;
        let scope = crate::personal_drafts::DraftAccess::scope(self);
        if !matches!(
            scope,
            Err(DbError::Forbidden {
                code: "session_expired",
                ..
            })
        ) {
            issued.b2.personal.ensure_released(&issued.db)?;
        }
        scope
    }
}

#[cfg(test)]
mod tests;
