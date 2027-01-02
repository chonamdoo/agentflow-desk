use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{
    DbError, DeskDb, SessionRecord, read_account_failover_settings, read_blackbox_models,
    read_disabled_providers, read_owner_autonomy_cap, read_provider_allowlist,
    read_provider_default_model, read_settings_json, read_unattended_autonomy_cap,
};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::{
    AccountCandidate, AllowlistEntry, ApprovalAskPolicy, AutonomyInput, AutonomyLevel,
    ConfigWritePolicyInput, ConfigWriteRoot, ElevationGrant, ModelResolutionInput, PolicyDecision,
    PolicyDenyReason, PolicyInput, PolicyModelTarget, ProtectedPathInput, ProviderContractInput,
    ResolvedModel, StopInput, effective_autonomy, effective_policy, fold_path_case,
    has_protected_write_target, is_protected_config_write_target, normalize_provider_key,
    normalize_slash_path, resolve_path_for_policy_strict,
};
#[cfg(test)]
use http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};

pub use crate::stop_guard::{
    STOP_STATE_UNAVAILABLE_MESSAGE, StopEnforceError, enforce_stop_policy,
    enforce_stop_run_db_result, enforce_stop_with_input, log_stop_state_unavailable,
    read_estop_fail_closed, stop_deny_http_response, stop_deny_message,
};

pub const POLICY_SHADOW_MISMATCH_EVENT_TYPE: &str = "policy.shadow_mismatch";
pub use af_desk_db::{DefaultProviderKind, resolve_default_provider_for_kind};

pub const IMPLICIT_DEFAULT_ACCOUNT: &str = "__default_account__";
const MAX_PARENT_SESSION_HOPS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionAutonomyKind {
    SessionTurn,
    Automation,
    BotTurn,
    RoomTurn,
    Routine,
    WorkflowStep,
    BotOneShot,
    CodexTestImage,
    RoleWake,
    Triangulation,
}

#[derive(Debug, Clone, Copy)]
struct ExecutionAutonomyDefaults {
    kind: ExecutionAutonomyKind,
    default_requested: AutonomyLevel,
    default_shape_cap: AutonomyLevel,
    default_attended: bool,
}

const EXECUTION_AUTONOMY_DEFAULTS: &[ExecutionAutonomyDefaults] = &[
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::SessionTurn,
        default_requested: AutonomyLevel::WorkspaceAuto,
        default_shape_cap: AutonomyLevel::Full,
        default_attended: true,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::Automation,
        default_requested: AutonomyLevel::Supervised,
        default_shape_cap: AutonomyLevel::Full,
        default_attended: false,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::BotTurn,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: true,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::RoomTurn,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: true,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::Routine,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: false,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::WorkflowStep,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: false,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::BotOneShot,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: false,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::CodexTestImage,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: true,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::RoleWake,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: false,
    },
    ExecutionAutonomyDefaults {
        kind: ExecutionAutonomyKind::Triangulation,
        default_requested: AutonomyLevel::ReadOnly,
        default_shape_cap: AutonomyLevel::ReadOnly,
        default_attended: false,
    },
];

const NARROWEST_EXECUTION_AUTONOMY_DEFAULT: ExecutionAutonomyDefaults = ExecutionAutonomyDefaults {
    kind: ExecutionAutonomyKind::Routine,
    default_requested: AutonomyLevel::ReadOnly,
    default_shape_cap: AutonomyLevel::ReadOnly,
    default_attended: false,
};

pub fn autonomy_input_for_kind(
    kind: ExecutionAutonomyKind,
    settings: &Value,
    grant: ElevationGrant,
    is_blackbox: bool,
) -> AutonomyInput {
    let entry = EXECUTION_AUTONOMY_DEFAULTS
        .iter()
        .find(|row| row.kind == kind)
        .unwrap_or(&NARROWEST_EXECUTION_AUTONOMY_DEFAULT);
    AutonomyInput {
        requested: entry.default_requested,
        owner_cap: read_owner_cap_level(settings),
        unattended_cap: read_unattended_cap_level(settings),
        shape_cap: entry.default_shape_cap,
        parent_cap: AutonomyLevel::Full,
        grant,
        attended: entry.default_attended,
        is_blackbox,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnProvenance {
    pub grant: ElevationGrant,
    pub attended: bool,
}

impl TurnProvenance {
    pub fn for_actor(actor: &str) -> Self {
        let trimmed = actor.trim();
        let grant = elevation_grant_for_actor(trimmed);
        let attended = !trimmed.starts_with("bot:")
            && !trimmed.starts_with("system:")
            && !trimmed.starts_with("session:");
        Self { grant, attended }
    }

    pub const fn unattended(grant: ElevationGrant) -> Self {
        Self {
            grant,
            attended: false,
        }
    }

    pub const fn narrowest() -> Self {
        Self {
            grant: ElevationGrant::Absent,
            attended: false,
        }
    }

    pub fn encode(self) -> String {
        format!(
            "{}:{}",
            elevation_grant_as_str(self.grant),
            if self.attended { "1" } else { "0" }
        )
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (grant_str, attended_str) = raw.split_once(':')?;
        let grant = elevation_grant_from_str(Some(grant_str))?;
        let attended = match attended_str {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        Some(Self { grant, attended })
    }
}

pub fn elevation_grant_for_actor(actor: &str) -> ElevationGrant {
    let trimmed = actor.trim();
    if crate::http_primitives::is_owner_approval_actor(trimmed) {
        ElevationGrant::Owner
    } else if trimmed == "mobile:standard" || trimmed.starts_with("mobile:") {
        ElevationGrant::MobileStandard
    } else if trimmed.starts_with("bot:") || trimmed.starts_with("session:") {
        ElevationGrant::BotOrSessionToken
    } else {
        ElevationGrant::Absent
    }
}

pub const fn elevation_grant_as_str(grant: ElevationGrant) -> &'static str {
    match grant {
        ElevationGrant::Absent => "absent",
        ElevationGrant::RequestBody => "request_body",
        ElevationGrant::MobileStandard => "mobile_standard",
        ElevationGrant::BotOrSessionToken => "bot_or_session_token",
        ElevationGrant::Owner => "owner",
    }
}

pub fn elevation_grant_from_str(raw: Option<&str>) -> Option<ElevationGrant> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "absent" => Some(ElevationGrant::Absent),
        "request_body" => Some(ElevationGrant::RequestBody),
        "mobile_standard" => Some(ElevationGrant::MobileStandard),
        "bot_or_session_token" => Some(ElevationGrant::BotOrSessionToken),
        "owner" => Some(ElevationGrant::Owner),
        _ => None,
    }
}

pub const fn narrow_elevation_grant(a: ElevationGrant, b: ElevationGrant) -> ElevationGrant {
    let previous = matches!(a, ElevationGrant::Owner) as u8;
    let current = matches!(b, ElevationGrant::Owner) as u8;
    if af_protocol::swarm_scalars::narrow_elevation_grant_rank(previous, current) == previous {
        a
    } else {
        b
    }
}

pub fn read_owner_cap_level(settings: &Value) -> AutonomyLevel {
    AutonomyLevel::from_str_lossy(read_owner_autonomy_cap(settings)).unwrap_or(AutonomyLevel::Full)
}

pub fn read_unattended_cap_level(settings: &Value) -> AutonomyLevel {
    AutonomyLevel::from_str_lossy(read_unattended_autonomy_cap(settings))
        .unwrap_or(AutonomyLevel::Full)
}

pub fn resolve_model_for_blackbox(
    settings: &Value,
    provider: &str,
    model: Option<&str>,
) -> Option<String> {
    let norm_provider = normalize_provider_key(provider);
    normalize_requested_model(model).or_else(|| {
        read_provider_default_model(settings, &norm_provider)
            .and_then(|m| normalize_requested_model(Some(&m)))
    })
}

pub fn is_blackbox_model(settings: &Value, provider: &str, model: Option<&str>) -> bool {
    let Some(clean_model) = resolve_model_for_blackbox(settings, provider, model) else {
        return false;
    };
    let norm_provider = normalize_provider_key(provider);
    let qualified = format!("{norm_provider}:{clean_model}");
    read_blackbox_models(settings).iter().any(|entry| {
        let trimmed = entry.trim();
        trimmed.eq_ignore_ascii_case(&clean_model) || trimmed.eq_ignore_ascii_case(&qualified)
    })
}

pub fn is_blackbox_start_meta(start_meta: Option<&Value>) -> bool {
    let Some(obj) = start_meta.and_then(Value::as_object) else {
        return false;
    };
    if obj.get("blackbox").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    for key in ["nodeKind", "node_kind", "executionKind", "execution_kind"] {
        if obj
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("blackbox"))
        {
            return true;
        }
    }
    false
}

pub fn is_blackbox_session_fields(
    role: &str,
    start_meta: Option<&Value>,
    settings: &Value,
    provider: &str,
    model: Option<&str>,
) -> bool {
    role.trim().eq_ignore_ascii_case("blackbox")
        || is_blackbox_start_meta(start_meta)
        || is_blackbox_model(settings, provider, model)
}

const AUTOMATION_AUTONOMY_ACTOR_PREFIX: &str = "automation_autonomy_actor:";
const BOT_WRITE_MODE_ACTOR_PREFIX: &str = "bot_write_mode_actor:";
const QUEUED_TURN_PROVENANCE_PREFIX: &str = "queued_turn_prov:";
const LAST_TURN_PROVENANCE_PREFIX: &str = "last_turn_prov:";
const TURN_SENDER_PREFIX: &str = "turn_sender:";
const ROOM_QUEUE_GRANT_PREFIX: &str = "room_queue_grant:";
const ROOM_STEER_GRANT_PREFIX: &str = "room_steer_grant:";

pub const fn narrow_turn_provenance(a: TurnProvenance, b: TurnProvenance) -> TurnProvenance {
    TurnProvenance {
        grant: narrow_elevation_grant(a.grant, b.grant),
        attended: a.attended && b.attended,
    }
}

pub const fn derived_turn_provenance(
    actor: TurnProvenance,
    effective_grant: ElevationGrant,
    attended: bool,
) -> TurnProvenance {
    narrow_turn_provenance(
        actor,
        TurnProvenance {
            grant: effective_grant,
            attended,
        },
    )
}

pub fn strip_client_policy_start_meta(body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    obj.remove("headroomSelectionConfirmed");
    obj.remove("headroom_selection_confirmed");
    for key in ["startMeta", "start_meta"] {
        if let Some(meta) = obj.get_mut(key).and_then(Value::as_object_mut) {
            meta.remove("elevationGrant");
            meta.remove("elevation_grant");
            meta.remove("blackbox");
            meta.remove("headroomSelectionConfirmed");
            meta.remove("headroom_selection_confirmed");
        }
    }
}

fn is_legacy_row_before_actor_tracking(db: &DeskDb, row_created_ms: Option<i64>) -> bool {
    is_legacy_row_before_actor_tracking_with(AutonomyLookup::Db(db), row_created_ms)
}

fn is_legacy_row_before_actor_tracking_with(
    lookup: AutonomyLookup<'_>,
    row_created_ms: Option<i64>,
) -> bool {
    let Some(created_ms) = row_created_ms else {
        return false;
    };
    let tracking_since =
        match lookup.get_policy_flag(af_desk_db::write::POLICY_ACTOR_TRACKING_SINCE_KEY) {
            Ok(Some(raw)) => raw.trim().parse::<i64>().ok(),
            Ok(None) | Err(_) => return false,
        };
    tracking_since.is_some_and(|since_ms| created_ms < since_ms)
}

pub fn automation_stored_elevation_grant(db: &DeskDb, automation_id: &str) -> ElevationGrant {
    automation_stored_elevation_grant_with(AutonomyLookup::Db(db), automation_id)
}

fn automation_stored_elevation_grant_with(
    lookup: AutonomyLookup<'_>,
    automation_id: &str,
) -> ElevationGrant {
    let key = format!("{AUTOMATION_AUTONOMY_ACTOR_PREFIX}{automation_id}");
    match lookup.get_policy_flag(&key) {
        Ok(Some(actor)) => elevation_grant_for_actor(&actor),
        Ok(None) => {
            let created_ms = lookup
                .get_automation_created_at(automation_id)
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw.trim()).ok())
                .map(|dt| dt.timestamp_millis());
            if is_legacy_row_before_actor_tracking_with(lookup, created_ms) {
                ElevationGrant::Owner
            } else {
                ElevationGrant::Absent
            }
        }
        Err(_) => ElevationGrant::Absent,
    }
}

pub fn build_automation_autonomy_input(
    db: &DeskDb,
    settings: &Value,
    auto: &af_desk_db::AutomationRecord,
    caller_grant: ElevationGrant,
    resolved_provider: &str,
    requested_model: Option<&str>,
) -> (AutonomyInput, ElevationGrant) {
    let stored_grant = automation_stored_elevation_grant(db, &auto.id);
    let grant = narrow_elevation_grant(stored_grant, caller_grant);
    let requested = AutonomyLevel::from_str_lossy(auto.approved_autonomy.as_deref())
        .unwrap_or(AutonomyLevel::Supervised);
    let is_blackbox = is_blackbox_model(settings, resolved_provider, requested_model);
    let mut input = autonomy_input_for_kind(
        ExecutionAutonomyKind::Automation,
        settings,
        grant,
        is_blackbox,
    );
    input.requested = requested;
    (input, grant)
}

pub fn bot_write_mode_elevation_grant(db: &DeskDb, bot_id: &str) -> ElevationGrant {
    let key = format!("{BOT_WRITE_MODE_ACTOR_PREFIX}{bot_id}");
    match db.get_policy_flag(&key) {
        Ok(Some(actor)) => elevation_grant_for_actor(&actor),
        Ok(None) => {
            let created_ms = db.get_bot_created_at_ms(bot_id).ok().flatten();
            if is_legacy_row_before_actor_tracking(db, created_ms) {
                ElevationGrant::Owner
            } else {
                ElevationGrant::Absent
            }
        }
        Err(_) => ElevationGrant::Absent,
    }
}

pub const fn permission_policy_to_autonomy_level(
    policy: crate::session_runner::TurnPermissionPolicy,
) -> AutonomyLevel {
    use crate::session_runner::TurnPermissionPolicy;
    match policy {
        TurnPermissionPolicy::FullBypass => AutonomyLevel::Full,
        TurnPermissionPolicy::WorkspaceAutoEdit | TurnPermissionPolicy::BotWorkspaceWrite => {
            AutonomyLevel::WorkspaceAuto
        }
        TurnPermissionPolicy::Supervised => AutonomyLevel::Supervised,
        TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::UnattendedReject => {
            AutonomyLevel::ReadOnly
        }
    }
}

pub struct BotRoomAutonomyParams<'a> {
    pub db: &'a DeskDb,
    pub settings: &'a Value,
    pub bot_id: &'a str,
    pub provider: &'a str,
    pub model: Option<&'a str>,
    pub permission_policy: crate::session_runner::TurnPermissionPolicy,
    pub parent_policy: Option<crate::session_runner::TurnPermissionPolicy>,
    pub attended: bool,
    pub caller_grant: ElevationGrant,
}

pub fn build_bot_or_room_autonomy_input(params: BotRoomAutonomyParams<'_>) -> AutonomyInput {
    let requested = permission_policy_to_autonomy_level(params.permission_policy);
    let parent_cap = params
        .parent_policy
        .map(permission_policy_to_autonomy_level)
        .unwrap_or(AutonomyLevel::Full);
    let stored_grant = bot_write_mode_elevation_grant(params.db, params.bot_id);
    let effective_caller = if params.attended {
        params.caller_grant
    } else {
        ElevationGrant::Absent
    };
    let grant = narrow_elevation_grant(stored_grant, effective_caller);
    AutonomyInput {
        requested,
        owner_cap: read_owner_cap_level(params.settings),
        unattended_cap: read_unattended_cap_level(params.settings),
        shape_cap: requested,
        parent_cap,
        grant,
        attended: params.attended,
        is_blackbox: is_blackbox_model(params.settings, params.provider, params.model),
    }
}

pub fn park_queued_turn_provenance_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    provenance: TurnProvenance,
) -> Result<(), DbError> {
    let key = format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}");
    db.set_policy_flag(&key, &provenance.encode())
}

pub fn peek_queued_turn_provenance_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
) -> Option<TurnProvenance> {
    let key = format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}");
    db.get_policy_flag(&key)
        .ok()
        .flatten()
        .as_deref()
        .and_then(TurnProvenance::decode)
}

pub fn take_queued_turn_provenance_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
) -> Option<TurnProvenance> {
    let key = format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}");
    let raw = db.get_policy_flag(&key).ok().flatten();
    if let Err(err) = db.delete_policy_flag(&key) {
        eprintln!("policy_shadow: failed to delete queued turn provenance '{key}': {err}");
    }
    raw.as_deref().and_then(TurnProvenance::decode)
}

pub fn verified_sender_device(
    device: Option<&crate::auth::VerifiedMobileDevice>,
) -> Option<af_desk_db::held_queue::VerifiedSenderDevice> {
    device.map(|device| af_desk_db::held_queue::VerifiedSenderDevice {
        device_id: device.session_id.clone(),
        device_name: Some(device.label.clone()),
    })
}

pub fn clear_queued_turn_provenance_db(db: &DeskDb, session_id: &str) {
    if let Err(err) = db.clear_non_held_queued_turn_provenance(session_id) {
        eprintln!("policy_shadow: failed to clear queued turn provenance '{session_id}': {err}");
    }
}

pub fn record_last_turn_provenance_db(
    db: &DeskDb,
    session_id: &str,
    provenance: TurnProvenance,
) -> Result<(), DbError> {
    let key = format!("{LAST_TURN_PROVENANCE_PREFIX}{session_id}");
    db.set_policy_flag(&key, &provenance.encode())
}

pub fn queued_turn_provenance_key(session_id: &str, turn_id: &str) -> String {
    format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}")
}

pub fn last_turn_provenance_key(session_id: &str) -> String {
    format!("{LAST_TURN_PROVENANCE_PREFIX}{session_id}")
}

pub fn narrow_encoded_turn_provenance(previous: &str, current: TurnProvenance) -> Option<String> {
    TurnProvenance::decode(previous).map(|prev| narrow_turn_provenance(prev, current).encode())
}

pub fn get_last_turn_provenance_db(db: &DeskDb, session_id: &str) -> Option<TurnProvenance> {
    let key = format!("{LAST_TURN_PROVENANCE_PREFIX}{session_id}");
    db.get_policy_flag(&key)
        .ok()
        .flatten()
        .as_deref()
        .and_then(TurnProvenance::decode)
}

pub fn remember_turn_sender_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    sender: TurnProvenance,
) {
    let key = format!("{TURN_SENDER_PREFIX}{session_id}:{turn_id}");
    let kept = match db.get_policy_flag(&key) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => db.set_policy_flag(&key, &sender.encode()),
        Err(err) => Err(err),
    };
    if let Err(err) = kept {
        eprintln!("policy_shadow: failed to keep turn sender '{key}': {err}");
    }
}

fn kept_turn_sender_db(db: &DeskDb, session_id: &str, turn_id: &str) -> Option<TurnProvenance> {
    let key = format!("{TURN_SENDER_PREFIX}{session_id}:{turn_id}");
    db.get_policy_flag(&key)
        .ok()
        .flatten()
        .as_deref()
        .and_then(TurnProvenance::decode)
}

pub fn waiting_message_sender_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
) -> Option<TurnProvenance> {
    peek_queued_turn_provenance_db(db, session_id, turn_id)
        .or_else(|| kept_turn_sender_db(db, session_id, turn_id))
}

pub fn message_sender_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    received_last: bool,
) -> TurnProvenance {
    let kept = kept_turn_sender_db(db, session_id, turn_id);
    let sender = if kept.is_none() && received_last {
        get_last_turn_provenance_db(db, session_id)
    } else {
        kept
    };
    sender.unwrap_or_else(TurnProvenance::narrowest)
}

pub fn room_turn_grant_flags(
    room_id: &str,
    grant: ElevationGrant,
) -> af_desk_db::room_summary::RoomGrantFlags {
    af_desk_db::room_summary::RoomGrantFlags {
        queue_key_prefix: format!("{ROOM_QUEUE_GRANT_PREFIX}{room_id}:"),
        queue_value: elevation_grant_as_str(grant).to_string(),
        steer_key: format!("{ROOM_STEER_GRANT_PREFIX}{room_id}"),
        steer_value: Box::new(move |previous| narrow_encoded_room_steer_grant(previous, grant)),
    }
}

pub fn narrow_encoded_room_steer_grant(previous: Option<&str>, grant: ElevationGrant) -> String {
    let effective = match previous {
        Some(prev) => narrow_elevation_grant(
            elevation_grant_from_str(Some(prev)).unwrap_or(ElevationGrant::Absent),
            grant,
        ),
        None => grant,
    };
    elevation_grant_as_str(effective).to_string()
}

pub fn delete_room_queue_grant_db(db: &DeskDb, room_id: &str, queue_item_id: &str) {
    let key = format!("{ROOM_QUEUE_GRANT_PREFIX}{room_id}:{queue_item_id}");
    if let Err(err) = db.delete_policy_flag(&key) {
        eprintln!("policy_shadow: failed to delete room queue grant '{key}': {err}");
    }
}

pub fn room_queue_grant_db(
    db: &DeskDb,
    room_id: &str,
    queue_item_id: &str,
    pending_launch: bool,
) -> ElevationGrant {
    let key = format!("{ROOM_QUEUE_GRANT_PREFIX}{room_id}:{queue_item_id}");
    let raw = db.get_policy_flag(&key).ok().flatten();
    if !pending_launch {
        delete_room_queue_grant_db(db, room_id, queue_item_id);
    }
    raw.as_deref()
        .and_then(|s| elevation_grant_from_str(Some(s)))
        .unwrap_or(ElevationGrant::Absent)
}

pub fn take_room_steer_grant_db(db: &DeskDb, room_id: &str) -> ElevationGrant {
    let key = format!("{ROOM_STEER_GRANT_PREFIX}{room_id}");
    let raw = db.get_policy_flag(&key).ok().flatten();
    if let Err(err) = db.delete_policy_flag(&key) {
        eprintln!("policy_shadow: failed to delete room steer grant '{key}': {err}");
    }
    raw.as_deref()
        .and_then(|s| elevation_grant_from_str(Some(s)))
        .unwrap_or(ElevationGrant::Absent)
}

pub fn clear_room_turn_grants_db(db: &DeskDb, room_id: &str) {
    let prefix = format!("{ROOM_QUEUE_GRANT_PREFIX}{room_id}:");
    if let Err(err) = db.delete_policy_flags_by_prefix(&prefix) {
        eprintln!("policy_shadow: failed to clear room queue grants '{prefix}': {err}");
    }
    let steer_key = format!("{ROOM_STEER_GRANT_PREFIX}{room_id}");
    if let Err(err) = db.delete_policy_flag(&steer_key) {
        eprintln!("policy_shadow: failed to clear room steer grant '{steer_key}': {err}");
    }
}

pub fn is_unattended_session_on_db(db: &DeskDb, session: &SessionRecord) -> bool {
    is_unattended_session_with(AutonomyLookup::Db(db), session)
}

fn is_unattended_session_with(lookup: AutonomyLookup<'_>, session: &SessionRecord) -> bool {
    crate::session_runner::is_unattended_session(session)
        || match lookup.find_automation_id_for_session(&session.id) {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(_) => true,
        }
}

fn automation_id_for_session_with(
    lookup: AutonomyLookup<'_>,
    session: &SessionRecord,
) -> Option<String> {
    session
        .started_by
        .get("automationId")
        .or_else(|| session.started_by.get("automation_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            lookup
                .find_automation_id_for_session(&session.id)
                .ok()
                .flatten()
        })
}

pub fn session_stored_elevation_grant_on_db(
    db: &DeskDb,
    session: &SessionRecord,
) -> ElevationGrant {
    session_stored_elevation_grant_with(AutonomyLookup::Db(db), session)
}

fn session_stored_elevation_grant_with(
    lookup: AutonomyLookup<'_>,
    session: &SessionRecord,
) -> ElevationGrant {
    if let Some(raw_val) = session
        .start_meta
        .as_ref()
        .and_then(|meta| meta.get("elevationGrant"))
        .filter(|v| !v.is_null())
    {
        return elevation_grant_from_str(raw_val.as_str()).unwrap_or(ElevationGrant::Absent);
    }
    if let Some(auto_id) = automation_id_for_session_with(lookup, session) {
        return automation_stored_elevation_grant_with(lookup, &auto_id);
    }
    if crate::session_runner::is_unattended_session(session) {
        ElevationGrant::Absent
    } else {
        ElevationGrant::Owner
    }
}

fn parent_session_id_of(session: &SessionRecord) -> Option<&str> {
    session
        .parent_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn forked_from_session_id_of(session: &SessionRecord) -> Option<&str> {
    let val = session.forked_from.as_ref()?;
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        }
        Value::Object(_) => val
            .get("sessionId")
            .or_else(|| val.get("session_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        _ => None,
    }
}

fn parse_raw_forked_from_id(raw: &str) -> Option<String> {
    if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
        match parsed {
            Value::String(s) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            Value::Object(_) => parsed
                .get("sessionId")
                .or_else(|| parsed.get("session_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            _ => None,
        }
    } else {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
}

fn forked_from_session_id_with(
    lookup: AutonomyLookup<'_>,
    session: &SessionRecord,
) -> Option<String> {
    if let Some(id) = forked_from_session_id_of(session) {
        return Some(id.to_string());
    }
    let raw = lookup.get_session_raw_forked_from(&session.id)?;
    parse_raw_forked_from_id(&raw)
}

fn effective_parent_session_id_with(
    lookup: AutonomyLookup<'_>,
    session: &SessionRecord,
    grant: ElevationGrant,
) -> Option<String> {
    let pid = parent_session_id_of(session)?;
    let fork_src = forked_from_session_id_with(lookup, session);
    if grant == ElevationGrant::Owner && fork_src.as_deref() == Some(pid) {
        None
    } else {
        Some(pid.to_string())
    }
}

pub fn raises_read_only_chat(session: &SessionRecord, requested: Option<&str>) -> bool {
    af_desk_db::models::is_read_only_chat(session.forked_from.as_ref())
        && AutonomyLevel::from_str_lossy(af_desk_db::normalize_autonomy_level(requested))
            .is_some_and(|level| level > AutonomyLevel::ReadOnly)
}

fn session_shape_cap(role: &str, plan_mode: bool, forked_from: Option<&Value>) -> AutonomyLevel {
    if af_desk_db::models::is_read_only_chat(forked_from)
        || plan_mode
        || crate::session_runner::tool_profile_for_session_role(role)
            != crate::session_runner::ToolProfile::WriteWorker
    {
        AutonomyLevel::ReadOnly
    } else {
        AutonomyLevel::Full
    }
}

pub fn resolve_parent_cap_by_id(
    db: &DeskDb,
    settings: &Value,
    parent_id: Option<&str>,
) -> AutonomyLevel {
    resolve_parent_cap_by_id_with(AutonomyLookup::Db(db), settings, parent_id)
}

fn resolve_parent_cap_by_id_with(
    lookup: AutonomyLookup<'_>,
    settings: &Value,
    parent_id: Option<&str>,
) -> AutonomyLevel {
    let mut visited = std::collections::HashSet::new();
    let mut current_id = parent_id.map(ToString::to_string);
    let mut cap = AutonomyLevel::Full;
    for _ in 0..MAX_PARENT_SESSION_HOPS {
        let Some(pid) = current_id else {
            break;
        };
        if !visited.insert(pid.clone()) {
            break;
        }
        let Some(parent) = lookup.get_session_for_permission_cap(&pid) else {
            return AutonomyLevel::ReadOnly;
        };
        let parent_project = match parent.project_id.as_deref() {
            Some(project_id) => match lookup.get_project(project_id) {
                Ok(project) => project,
                Err(()) => return AutonomyLevel::ReadOnly,
            },
            None => None,
        };
        let parent_req = crate::session_runner::resolve_raw_session_autonomy_with(
            parent_project.as_ref(),
            settings,
            &parent,
        );
        let parent_grant = session_stored_elevation_grant_with(lookup, &parent);
        let parent_input = AutonomyInput {
            requested: AutonomyLevel::from_str_lossy(Some(&parent_req))
                .unwrap_or(AutonomyLevel::WorkspaceAuto),
            owner_cap: read_owner_cap_level(settings),
            unattended_cap: read_unattended_cap_level(settings),
            shape_cap: session_shape_cap(
                &parent.role,
                parent.plan_mode,
                parent.forked_from.as_ref(),
            ),
            parent_cap: AutonomyLevel::Full,
            grant: parent_grant,
            attended: !is_unattended_session_with(lookup, &parent),
            is_blackbox: is_blackbox_session_fields(
                &parent.role,
                parent.start_meta.as_ref(),
                settings,
                &parent.provider,
                parent.model.as_deref(),
            ),
        };
        let (parent_eff, _) = effective_autonomy(&parent_input);
        cap = cap.min(parent_eff);
        current_id = effective_parent_session_id_with(lookup, &parent, parent_grant);
    }
    cap
}

fn resolve_parent_cap_for_session_with(
    lookup: AutonomyLookup<'_>,
    settings: &Value,
    session: &SessionRecord,
    grant: ElevationGrant,
) -> AutonomyLevel {
    let eff_pid = effective_parent_session_id_with(lookup, session, grant);
    let mut cap = resolve_parent_cap_by_id_with(lookup, settings, eff_pid.as_deref());
    if grant != ElevationGrant::Owner
        && let Some(fork_src_id) = forked_from_session_id_with(lookup, session)
    {
        cap = cap.min(resolve_parent_cap_by_id_with(
            lookup,
            settings,
            Some(&fork_src_id),
        ));
    }
    cap
}

pub fn build_session_body_autonomy_input(
    db: &DeskDb,
    settings: &Value,
    body: &Value,
    default_role: &str,
    actor_grant: ElevationGrant,
    parent_id: Option<&str>,
) -> (AutonomyInput, ElevationGrant) {
    let role = body
        .get("role")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_role);
    let plan_mode = body
        .get("planMode")
        .or_else(|| body.get("plan_mode"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let unattended = crate::providers::is_unattended_session_body(body);
    let effective_grant = actor_grant;
    let req_provider = body
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let req_model = body.get("model").and_then(Value::as_str);
    let start_meta = body.get("startMeta").or_else(|| body.get("start_meta"));
    let top_blackbox = body.get("blackbox").and_then(Value::as_bool) == Some(true);
    let is_blackbox = top_blackbox
        || is_blackbox_session_fields(role, start_meta, settings, req_provider, req_model);
    let resolved_parent_id = parent_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            body.get("parentSessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let mut parent_cap = resolve_parent_cap_by_id(db, settings, resolved_parent_id);
    if effective_grant != ElevationGrant::Owner
        && let Some(fork_src) = body
            .get("forkedFrom")
            .and_then(|v| v.get("sessionId").or_else(|| v.get("session_id")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        parent_cap = parent_cap.min(resolve_parent_cap_by_id(db, settings, Some(fork_src)));
    }
    let requested = AutonomyLevel::from_str_lossy(body.get("autonomy").and_then(Value::as_str))
        .unwrap_or(if unattended {
            AutonomyLevel::Supervised
        } else {
            AutonomyLevel::WorkspaceAuto
        });
    let forked_from = body
        .get("forkedFrom")
        .and_then(af_desk_db::write_sessions::normalize_forked_from_value);
    let shape_cap = session_shape_cap(role, plan_mode, forked_from.as_ref());
    (
        AutonomyInput {
            requested,
            owner_cap: read_owner_cap_level(settings),
            unattended_cap: read_unattended_cap_level(settings),
            shape_cap,
            parent_cap,
            grant: effective_grant,
            attended: !unattended,
            is_blackbox,
        },
        effective_grant,
    )
}

pub fn build_fork_session_autonomy_input(
    db: &DeskDb,
    settings: &Value,
    source: &SessionRecord,
    body: &Value,
    resolved: &Value,
    next_role: &str,
    actor_grant: ElevationGrant,
) -> (AutonomyInput, ElevationGrant) {
    let parent_for_cap = (actor_grant != ElevationGrant::Owner).then_some(source.id.as_str());
    let (mut input, grant) = build_session_body_autonomy_input(
        db,
        settings,
        resolved,
        next_role,
        actor_grant,
        parent_for_cap,
    );
    if af_desk_db::settings::requested_autonomy(body).is_none() {
        let (source_eff, _) = evaluate_session_autonomy_on_db(db, settings, source, None, None);
        input.requested = source_eff;
    }
    (input, grant)
}

pub fn build_session_patch_autonomy_input(
    db: &DeskDb,
    settings: &Value,
    candidate: &SessionRecord,
    requested_raw: &str,
    req_model: Option<&str>,
    actor_grant: ElevationGrant,
) -> (AutonomyInput, ElevationGrant) {
    let stored_grant = session_stored_elevation_grant_on_db(db, candidate);
    let updated_grant = if actor_grant == ElevationGrant::Owner {
        ElevationGrant::Owner
    } else {
        narrow_elevation_grant(stored_grant, actor_grant)
    };
    let mut input = build_session_autonomy_input(
        db,
        settings,
        candidate,
        requested_raw,
        req_model,
        Some(TurnProvenance {
            grant: updated_grant,
            attended: !is_unattended_session_on_db(db, candidate),
        }),
    );
    input.grant = updated_grant;
    (input, updated_grant)
}

pub fn build_side_chat_autonomy_input(
    settings: &Value,
    actor_grant: ElevationGrant,
    provider: &str,
    model: Option<&str>,
) -> AutonomyInput {
    let mut input = autonomy_input_for_kind(
        ExecutionAutonomyKind::SessionTurn,
        settings,
        actor_grant,
        is_blackbox_model(settings, provider, model),
    );
    input.requested = AutonomyLevel::ReadOnly;
    input.shape_cap = AutonomyLevel::ReadOnly;
    input
}

#[derive(Clone, Copy)]
enum AutonomyLookup<'a> {
    Db(&'a DeskDb),
    Cache(&'a SessionAutonomyCache),
}

impl AutonomyLookup<'_> {
    fn get_project(&self, id: &str) -> Result<Option<af_desk_db::ProjectRecord>, ()> {
        match self {
            Self::Db(db) => match db.get_project(id) {
                Ok(project) => Ok(Some(project)),
                Err(DbError::NotFound { .. }) => Ok(None),
                Err(_) => Err(()),
            },
            Self::Cache(cache) => {
                if cache.projects_load_failed {
                    Err(())
                } else {
                    Ok(cache.projects.get(id).cloned())
                }
            }
        }
    }

    fn find_automation_id_for_session(&self, sid: &str) -> Result<Option<String>, ()> {
        match self {
            Self::Db(db) => db.find_automation_id_for_session(sid).map_err(|_| ()),
            Self::Cache(cache) => {
                if cache.automation_lookup_failed {
                    Err(())
                } else {
                    Ok(cache.automation_ids.get(sid).cloned())
                }
            }
        }
    }

    fn get_policy_flag(&self, key: &str) -> Result<Option<String>, ()> {
        match self {
            Self::Db(db) => db.get_policy_flag(key).map_err(|_| ()),
            Self::Cache(cache) => {
                if cache.policy_flag_lookup_failed {
                    Err(())
                } else {
                    Ok(cache.policy_flags.get(key).cloned())
                }
            }
        }
    }

    fn get_automation_created_at(&self, automation_id: &str) -> Option<String> {
        match self {
            Self::Db(db) => db.get_automation_created_at(automation_id).ok().flatten(),
            Self::Cache(cache) => cache.automation_created_at.get(automation_id).cloned(),
        }
    }

    fn get_session_raw_forked_from(&self, sid: &str) -> Option<String> {
        match self {
            Self::Db(db) => db.get_session_raw_forked_from(sid).ok().flatten(),
            Self::Cache(cache) => cache.raw_forked_from.get(sid).cloned(),
        }
    }

    fn get_session_for_permission_cap(&self, sid: &str) -> Option<SessionRecord> {
        match self {
            Self::Db(db) => db.get_session_for_permission_cap(sid).ok(),
            Self::Cache(cache) => cache.cap_sessions.get(sid).cloned(),
        }
    }

    fn running_auto_turn_origin_autonomy(&self, sid: &str) -> Result<Option<String>, ()> {
        match self {
            Self::Db(db) => db.running_auto_turn_origin_autonomy(sid).map_err(|_| ()),
            Self::Cache(cache) => {
                if cache.auto_origin_lookup_failed {
                    Err(())
                } else {
                    Ok(cache.running_auto_origins.get(sid).cloned())
                }
            }
        }
    }

    fn running_turn_id(&self, sid: &str) -> Result<Option<String>, ()> {
        match self {
            Self::Db(db) => db
                .list_running_turn_ids_for_sessions(&[sid.to_string()])
                .map(|rows| rows.into_iter().next().map(|(_, tid)| tid))
                .map_err(|_| ()),
            Self::Cache(cache) => {
                if cache.running_turn_lookup_failed {
                    Err(())
                } else {
                    Ok(cache.running_turn_ids.get(sid).cloned())
                }
            }
        }
    }
}

#[derive(Default)]
struct SessionAutonomyCache {
    projects: std::collections::HashMap<String, af_desk_db::ProjectRecord>,
    automation_ids: std::collections::HashMap<String, String>,
    policy_flags: std::collections::HashMap<String, String>,
    automation_created_at: std::collections::HashMap<String, String>,
    raw_forked_from: std::collections::HashMap<String, String>,
    cap_sessions: std::collections::HashMap<String, SessionRecord>,
    running_auto_origins: std::collections::HashMap<String, String>,
    running_turn_ids: std::collections::HashMap<String, String>,
    projects_load_failed: bool,
    parent_lookup_failed: bool,
    automation_lookup_failed: bool,
    policy_flag_lookup_failed: bool,
    auto_origin_lookup_failed: bool,
    running_turn_lookup_failed: bool,
}

impl SessionAutonomyCache {
    fn has_lookup_failure(&self) -> bool {
        self.projects_load_failed
            || self.parent_lookup_failed
            || self.automation_lookup_failed
            || self.policy_flag_lookup_failed
            || self.auto_origin_lookup_failed
            || self.running_turn_lookup_failed
    }

    fn load_with_host_login(
        db: &DeskDb,
        sessions: &[SessionRecord],
        include_host_login: bool,
    ) -> Self {
        let mut cache = Self::default();
        if sessions.is_empty() {
            return cache;
        }
        match db.list_projects(true) {
            Ok(projects) => {
                for project in projects {
                    cache.projects.insert(project.id.clone(), project);
                }
            }
            Err(_) => {
                cache.projects_load_failed = true;
            }
        }
        let mut root_ids: Vec<String> = Vec::with_capacity(sessions.len());
        let mut seen_sids = std::collections::HashSet::new();
        for session in sessions {
            if seen_sids.insert(session.id.clone()) {
                root_ids.push(session.id.clone());
            }
        }
        let mut frontier: Vec<SessionRecord> = sessions.to_vec();
        let mut loaded_cap_ids = std::collections::HashSet::new();
        let mut loaded_raw_ids = std::collections::HashSet::new();
        for _ in 0..=MAX_PARENT_SESSION_HOPS {
            let need_raw: Vec<String> = frontier
                .iter()
                .filter(|s| forked_from_session_id_of(s).is_none())
                .map(|s| s.id.clone())
                .filter(|id| loaded_raw_ids.insert(id.clone()))
                .collect();
            if !need_raw.is_empty() {
                match db.list_raw_forked_from(&need_raw) {
                    Ok(rows) => {
                        for (sid, raw) in rows {
                            cache.raw_forked_from.insert(sid, raw);
                        }
                    }
                    Err(_) => {
                        cache.parent_lookup_failed = true;
                    }
                }
            }
            let mut next_ids: Vec<String> = Vec::new();
            for session in &frontier {
                if let Some(pid) = parent_session_id_of(session)
                    && loaded_cap_ids.insert(pid.to_string())
                {
                    next_ids.push(pid.to_string());
                }
                let fork_id = forked_from_session_id_of(session)
                    .map(ToString::to_string)
                    .or_else(|| {
                        cache
                            .raw_forked_from
                            .get(&session.id)
                            .and_then(|raw| parse_raw_forked_from_id(raw))
                    });
                if let Some(fid) = fork_id
                    && loaded_cap_ids.insert(fid.clone())
                {
                    next_ids.push(fid);
                }
            }
            if next_ids.is_empty() {
                break;
            }
            let parents = match db.list_sessions_for_permission_cap(&next_ids) {
                Ok(rows) => rows,
                Err(_) => {
                    cache.parent_lookup_failed = true;
                    break;
                }
            };
            for parent in &parents {
                cache.cap_sessions.insert(parent.id.clone(), parent.clone());
            }
            frontier = parents;
        }
        let mut all_auto_check_ids = root_ids.clone();
        for sid in cache.cap_sessions.keys() {
            if seen_sids.insert(sid.clone()) {
                all_auto_check_ids.push(sid.clone());
            }
        }
        match db.list_automation_ids_for_sessions(&all_auto_check_ids) {
            Ok(rows) => {
                for (sid, auto_id) in rows {
                    cache.automation_ids.insert(sid, auto_id);
                }
            }
            Err(_) => {
                cache.automation_lookup_failed = true;
            }
        }
        let mut auto_id_set = std::collections::HashSet::new();
        for session in sessions.iter().chain(cache.cap_sessions.values()) {
            let from_started_by = session
                .started_by
                .get("automationId")
                .or_else(|| session.started_by.get("automation_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(auto_id) =
                from_started_by.or_else(|| cache.automation_ids.get(&session.id).cloned())
            {
                auto_id_set.insert(auto_id);
            }
        }
        let auto_ids: Vec<String> = auto_id_set.into_iter().collect();
        match db.list_running_turn_ids_for_sessions(&root_ids) {
            Ok(rows) => {
                for (sid, turn_id) in rows {
                    cache.running_turn_ids.insert(sid, turn_id);
                }
            }
            Err(_) => {
                cache.running_turn_lookup_failed = true;
            }
        }
        let mut host_login_keys = Vec::new();
        if include_host_login {
            let mut seen_login_keys = std::collections::HashSet::new();
            for session in sessions {
                if let Some(key) = host_login_flag_key(
                    &session.id,
                    &session.provider,
                    session.account_id.as_deref(),
                ) && seen_login_keys.insert(key.clone())
                {
                    host_login_keys.push(key);
                }
            }
        }
        let mut flag_keys: Vec<String> = Vec::with_capacity(
            auto_ids.len() + cache.running_turn_ids.len() * 2 + host_login_keys.len() + 1,
        );
        flag_keys.push(af_desk_db::write::POLICY_ACTOR_TRACKING_SINCE_KEY.to_string());
        for auto_id in &auto_ids {
            flag_keys.push(format!("{AUTOMATION_AUTONOMY_ACTOR_PREFIX}{auto_id}"));
        }
        for (sid, turn_id) in &cache.running_turn_ids {
            flag_keys.push(format!("{TURN_SENDER_PREFIX}{sid}:{turn_id}"));
            flag_keys.push(format!("{LAST_TURN_PROVENANCE_PREFIX}{sid}"));
        }
        flag_keys.extend(host_login_keys);
        match db.list_policy_flags_by_keys(&flag_keys) {
            Ok(rows) => {
                for (k, v) in rows {
                    cache.policy_flags.insert(k, v);
                }
            }
            Err(_) => {
                cache.policy_flag_lookup_failed = true;
            }
        }
        if !auto_ids.is_empty() {
            match db.list_automation_created_at(&auto_ids) {
                Ok(rows) => {
                    for (id, created_at) in rows {
                        cache.automation_created_at.insert(id, created_at);
                    }
                }
                Err(_) => {
                    cache.automation_lookup_failed = true;
                }
            }
        }
        match db.list_running_auto_turn_origins(&root_ids) {
            Ok(rows) => {
                for (sid, origin) in rows {
                    cache.running_auto_origins.insert(sid, origin);
                }
            }
            Err(_) => {
                cache.auto_origin_lookup_failed = true;
            }
        }
        cache
    }
}

pub const fn narrower_autonomy(a: AutonomyLevel, b: AutonomyLevel) -> AutonomyLevel {
    if b.rank() < a.rank() { b } else { a }
}

pub fn build_session_autonomy_input(
    db: &DeskDb,
    settings: &Value,
    session: &SessionRecord,
    requested_raw: &str,
    effective_model: Option<&str>,
    turn_provenance: Option<TurnProvenance>,
) -> AutonomyInput {
    build_session_autonomy_input_with(
        AutonomyLookup::Db(db),
        settings,
        session,
        requested_raw,
        effective_model,
        turn_provenance,
    )
}

fn build_session_autonomy_input_with(
    lookup: AutonomyLookup<'_>,
    settings: &Value,
    session: &SessionRecord,
    requested_raw: &str,
    effective_model: Option<&str>,
    turn_provenance: Option<TurnProvenance>,
) -> AutonomyInput {
    let stored_grant = session_stored_elevation_grant_with(lookup, session);
    let grant = match turn_provenance {
        Some(tp) => narrow_elevation_grant(stored_grant, tp.grant),
        None => stored_grant,
    };
    let attended = match turn_provenance {
        Some(tp) => tp.attended,
        None => !is_unattended_session_with(lookup, session),
    };
    let shape_cap = session_shape_cap(
        &session.role,
        session.plan_mode,
        session.forked_from.as_ref(),
    );
    let parent_cap = resolve_parent_cap_for_session_with(lookup, settings, session, grant);
    let model_for_bb = effective_model
        .and_then(|m| normalize_requested_model(Some(m)))
        .or_else(|| normalize_requested_model(session.model.as_deref()));
    let is_blackbox = is_blackbox_session_fields(
        &session.role,
        session.start_meta.as_ref(),
        settings,
        &session.provider,
        model_for_bb.as_deref(),
    );
    let requested =
        AutonomyLevel::from_str_lossy(Some(requested_raw)).unwrap_or(AutonomyLevel::WorkspaceAuto);
    let requested = match lookup.running_auto_turn_origin_autonomy(&session.id) {
        Ok(None) => requested,
        Ok(Some(origin)) => {
            let cap = crate::completion_checks::parse_autonomy_level_fail_closed(&origin);
            narrower_autonomy(requested, cap)
        }
        Err(_) => AutonomyLevel::ReadOnly,
    };
    AutonomyInput {
        requested,
        owner_cap: read_owner_cap_level(settings),
        unattended_cap: read_unattended_cap_level(settings),
        shape_cap,
        parent_cap,
        grant,
        attended,
        is_blackbox,
    }
}

pub fn evaluate_session_autonomy_on_db(
    db: &DeskDb,
    settings: &Value,
    session: &SessionRecord,
    effective_model: Option<&str>,
    turn_provenance: Option<TurnProvenance>,
) -> (AutonomyLevel, ApprovalAskPolicy) {
    evaluate_session_autonomy_with(
        AutonomyLookup::Db(db),
        settings,
        session,
        effective_model,
        turn_provenance,
    )
}

fn evaluate_session_autonomy_with(
    lookup: AutonomyLookup<'_>,
    settings: &Value,
    session: &SessionRecord,
    effective_model: Option<&str>,
    turn_provenance: Option<TurnProvenance>,
) -> (AutonomyLevel, ApprovalAskPolicy) {
    let project = match session.project_id.as_deref() {
        Some(pid) => match lookup.get_project(pid) {
            Ok(project) => project,
            Err(()) => return (AutonomyLevel::ReadOnly, ApprovalAskPolicy::Reject),
        },
        None => None,
    };
    let raw = crate::session_runner::resolve_raw_session_autonomy_with(
        project.as_ref(),
        settings,
        session,
    );
    let input = build_session_autonomy_input_with(
        lookup,
        settings,
        session,
        &raw,
        effective_model,
        turn_provenance,
    );
    effective_autonomy(&input)
}

fn load_settings_for_effective_autonomy(data_dir: &Path) -> Option<Value> {
    af_desk_db::settings::try_read_settings_json(data_dir).ok()
}

fn resolve_running_turn_provenance_with(
    lookup: AutonomyLookup<'_>,
    session_id: &str,
) -> Option<TurnProvenance> {
    let turn_id = match lookup.running_turn_id(session_id) {
        Ok(Some(tid)) => tid,
        Ok(None) => return None,
        Err(()) => return Some(TurnProvenance::narrowest()),
    };
    let sender_key = format!("{TURN_SENDER_PREFIX}{session_id}:{turn_id}");
    let sender = match lookup.get_policy_flag(&sender_key) {
        Ok(Some(raw)) => {
            Some(TurnProvenance::decode(&raw).unwrap_or_else(TurnProvenance::narrowest))
        }
        Ok(None) => None,
        Err(()) => return Some(TurnProvenance::narrowest()),
    };
    let last_key = format!("{LAST_TURN_PROVENANCE_PREFIX}{session_id}");
    let last = match lookup.get_policy_flag(&last_key) {
        Ok(Some(raw)) => {
            Some(TurnProvenance::decode(&raw).unwrap_or_else(TurnProvenance::narrowest))
        }
        Ok(None) => None,
        Err(()) => return Some(TurnProvenance::narrowest()),
    };
    match (sender, last) {
        (Some(s), Some(l)) => Some(narrow_turn_provenance(s, l)),
        (Some(s), None) => Some(s),
        (None, Some(l)) => Some(l),
        (None, None) => Some(TurnProvenance::narrowest()),
    }
}

pub fn populate_session_effective_autonomy_on_db(
    db: &DeskDb,
    data_dir: &Path,
    session: &mut SessionRecord,
) {
    let Some(settings) = load_settings_for_effective_autonomy(data_dir) else {
        session.effective_autonomy = Some(AutonomyLevel::ReadOnly.as_str().to_string());
        return;
    };
    let turn_prov = resolve_running_turn_provenance_with(AutonomyLookup::Db(db), &session.id);
    let (autonomy, _) = evaluate_session_autonomy_on_db(db, &settings, session, None, turn_prov);
    session.effective_autonomy = Some(autonomy.as_str().to_string());
}

pub fn populate_sessions_effective_autonomy_with_settings(
    db: &DeskDb,
    settings: &Value,
    sessions: &mut [SessionRecord],
) {
    if sessions.is_empty() {
        return;
    }
    let cache = SessionAutonomyCache::load_with_host_login(db, sessions, false);
    let lookup = AutonomyLookup::Cache(&cache);
    for session in sessions {
        let turn_prov = resolve_running_turn_provenance_with(lookup, &session.id);
        let (autonomy, _) =
            evaluate_session_autonomy_with(lookup, settings, session, None, turn_prov);
        session.effective_autonomy = Some(autonomy.as_str().to_string());
    }
}

pub fn populate_sessions_effective_autonomy_on_db(
    db: &DeskDb,
    data_dir: &Path,
    sessions: &mut [SessionRecord],
) {
    if sessions.is_empty() {
        return;
    }
    let Some(settings) = load_settings_for_effective_autonomy(data_dir) else {
        for session in sessions {
            session.effective_autonomy = Some(AutonomyLevel::ReadOnly.as_str().to_string());
        }
        return;
    };
    populate_sessions_effective_autonomy_with_settings(db, &settings, sessions);
}

fn set_event_effective_autonomy(event: &mut af_desk_db::models::EventRecord, level: &str) {
    if let Some(obj) = event
        .payload
        .get_mut("session")
        .and_then(Value::as_object_mut)
    {
        obj.insert(
            "effectiveAutonomy".to_string(),
            Value::String(level.to_string()),
        );
    }
}

fn host_login_flag_key(
    session_id: &str,
    provider: &str,
    account_id: Option<&str>,
) -> Option<String> {
    let provider = af_desk_db::settings::normalize_provider_id(provider);
    if account_id.is_some() || session_id.trim().is_empty() || provider.is_empty() {
        return None;
    }
    Some(af_desk_db::write_sessions::session_login_key(
        session_id, provider,
    ))
}

pub fn enrich_session_host_login_in_use_on_db(
    db: &DeskDb,
    session: &SessionRecord,
    value: &mut Value,
) {
    let Some(key) =
        host_login_flag_key(&session.id, &session.provider, session.account_id.as_deref())
    else {
        return;
    };
    let Ok(Some(raw)) = db.get_policy_flag(&key) else {
        return;
    };
    if af_desk_db::write_sessions::is_explicit_host_login_flag(&raw)
        && let Some(obj) = value.as_object_mut()
    {
        obj.insert("hostLoginInUse".to_string(), Value::Bool(true));
    }
}

pub fn enrich_sessions_host_login_in_use_on_db<'a>(
    db: &DeskDb,
    sessions: impl IntoIterator<Item = (&'a str, &'a str, Option<&'a str>)>,
    value: &mut Value,
) {
    let Some(rows) = value.as_array_mut() else {
        return;
    };
    let mut seen = std::collections::HashSet::new();
    let mut keys = Vec::new();
    let mut targets: Vec<(usize, &'a str, String)> = Vec::new();
    for (idx, (id, provider, account_id)) in sessions.into_iter().enumerate() {
        if let Some(key) = host_login_flag_key(id, provider, account_id) {
            if seen.insert(key.clone()) {
                keys.push(key.clone());
            }
            targets.push((idx, id, key));
        }
    }
    if keys.is_empty() {
        return;
    }
    let Ok(found) = db.list_policy_flags_by_keys(&keys) else {
        return;
    };
    let flags: std::collections::HashMap<String, String> = found.into_iter().collect();
    for (idx, id, key) in targets {
        if flags
            .get(&key)
            .is_some_and(|raw| af_desk_db::write_sessions::is_explicit_host_login_flag(raw))
            && let Some(obj) = rows.get_mut(idx).and_then(Value::as_object_mut)
            && obj.get("id").and_then(Value::as_str) == Some(id)
        {
            obj.insert("hostLoginInUse".to_string(), Value::Bool(true));
        }
    }
}

fn set_event_host_login_in_use(event: &mut af_desk_db::models::EventRecord) {
    if let Some(obj) = event
        .payload
        .get_mut("session")
        .and_then(Value::as_object_mut)
    {
        obj.insert("hostLoginInUse".to_string(), Value::Bool(true));
    }
}

pub fn enrich_session_events_effective_autonomy(
    db: &DeskDb,
    data_dir: &Path,
    events: &mut [af_desk_db::models::EventRecord],
    is_replay: bool,
) {
    if is_replay {
        return;
    }
    let mut targets: Vec<(usize, Option<String>, Option<SessionRecord>, bool)> = Vec::new();
    let mut unique_ids: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (idx, ev) in events.iter().enumerate() {
        if matches!(
            ev.event_type.as_str(),
            "session.created" | "session.updated" | "session.archived"
        ) && let Some(session_val) = ev.payload.get("session").filter(|v| v.is_object())
        {
            let payload_sid = session_val.get("id").and_then(Value::as_str);
            let ev_sid = ev.session_id.as_deref();
            let sid = match (payload_sid, ev_sid) {
                (Some(p), Some(e)) if p == e => p,
                (Some(p), None) => p,
                (None, Some(e)) => e,
                _ => {
                    targets.push((idx, None, None, false));
                    continue;
                }
            };
            if sid.is_empty() || sid.contains(char::is_whitespace) {
                targets.push((idx, None, None, false));
                continue;
            }
            let ev_account_explicit_null = session_val.get("accountId") == Some(&Value::Null);
            let parsed = serde_json::from_value::<SessionRecord>(session_val.clone())
                .ok()
                .filter(|snap| snap.id == sid);
            if parsed.is_some() && seen.insert(sid.to_string()) {
                unique_ids.push(sid.to_string());
            }
            targets.push((
                idx,
                Some(sid.to_string()),
                parsed,
                ev_account_explicit_null,
            ));
        }
    }
    if targets.is_empty() {
        return;
    }
    let read_only = AutonomyLevel::ReadOnly.as_str();
    let Some(settings) = load_settings_for_effective_autonomy(data_dir) else {
        for (idx, _, _, _) in targets {
            set_event_effective_autonomy(&mut events[idx], read_only);
        }
        return;
    };
    let db_by_id: std::collections::HashMap<String, SessionRecord> = if unique_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        let Ok(rows) = db.list_active_sessions_for_permission_cap(&unique_ids) else {
            for (idx, _, _, _) in targets {
                set_event_effective_autonomy(&mut events[idx], read_only);
            }
            return;
        };
        rows.into_iter().map(|s| (s.id.clone(), s)).collect()
    };
    let mut eval_sessions: Vec<SessionRecord> = Vec::with_capacity(targets.len());
    let mut resolved_idx: Vec<(usize, bool, bool)> = Vec::with_capacity(targets.len());
    for (ev_idx, sid, parsed, ev_account_explicit_null) in targets {
        match (sid.as_deref(), parsed) {
            (Some(sid_str), Some(mut snap)) => {
                if let Some(db_row) = db_by_id.get(sid_str) {
                    let host_login_eligible = ev_account_explicit_null
                        && db_row.account_id.is_none()
                        && snap.account_id.is_none()
                        && af_desk_db::settings::normalize_provider_id(&db_row.provider)
                            == af_desk_db::settings::normalize_provider_id(&snap.provider);
                    snap.start_meta = db_row.start_meta.clone();
                    resolved_idx.push((ev_idx, true, host_login_eligible));
                    eval_sessions.push(snap);
                } else {
                    resolved_idx.push((ev_idx, false, false));
                }
            }
            _ => {
                resolved_idx.push((ev_idx, false, false));
            }
        }
    }
    let cache = SessionAutonomyCache::load_with_host_login(db, &eval_sessions, true);
    if cache.has_lookup_failure() {
        for (ev_idx, _, _) in resolved_idx {
            set_event_effective_autonomy(&mut events[ev_idx], read_only);
        }
        return;
    }
    let lookup = AutonomyLookup::Cache(&cache);
    let mut eval_cursor = 0usize;
    for (ev_idx, has_session, host_login_eligible) in resolved_idx {
        let eff = if has_session {
            let sess = &eval_sessions[eval_cursor];
            eval_cursor += 1;
            let turn_prov = resolve_running_turn_provenance_with(lookup, &sess.id);
            let (autonomy, _) =
                evaluate_session_autonomy_with(lookup, &settings, sess, None, turn_prov);
            if host_login_eligible
                && let Some(key) =
                    host_login_flag_key(&sess.id, &sess.provider, sess.account_id.as_deref())
                && cache
                    .policy_flags
                    .get(&key)
                    .is_some_and(|raw| af_desk_db::write_sessions::is_explicit_host_login_flag(raw))
            {
                set_event_host_login_in_use(&mut events[ev_idx]);
            }
            autonomy.as_str()
        } else {
            read_only
        };
        set_event_effective_autonomy(&mut events[ev_idx], eff);
    }
}

#[derive(Debug, Clone, Default)]
pub struct ShadowContext {
    pub bot_id: Option<String>,
    pub project_id: Option<String>,
    pub reference_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActualExecution {
    pub will_start: bool,
    pub deny_reason: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub account: Option<String>,
    pub autonomy: Option<AutonomyLevel>,
    pub ask: Option<ApprovalAskPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowDiff {
    pub decision: PolicyDecision,
    pub mismatches: Vec<&'static str>,
}

pub fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn normalize_deny_code_for_compare(raw: &str) -> &str {
    match raw.trim() {
        "estop" => "estop_active",
        "paused" => "scope_paused",
        "host_mode_blocked" => "host_boot_hold",
        "forbidden_file" => "protected_path",
        other => other,
    }
}

pub fn compare_policy_vs_actual(
    decision: &PolicyDecision,
    actual: &ActualExecution,
) -> Vec<&'static str> {
    let mut mismatches = Vec::new();
    match decision {
        PolicyDecision::Deny(reason) => {
            if actual.will_start {
                mismatches.push("policy_deny_but_actual_start");
            } else if let Some(actual_code) = actual.deny_reason.as_deref()
                && normalize_deny_code_for_compare(actual_code) != reason.as_str()
            {
                mismatches.push("deny_reason_mismatch");
            }
        }
        PolicyDecision::Allow {
            resolved_model,
            autonomy,
            ask,
        } => {
            if !actual.will_start {
                mismatches.push("policy_allow_but_actual_deny");
                return mismatches;
            }
            if let Some(rm) = resolved_model {
                if let Some(actual_provider) = actual.provider.as_deref()
                    && normalize_provider_key(actual_provider) != rm.provider
                {
                    mismatches.push("provider_mismatch");
                }
                fn norm_shadow_model(raw: Option<&str>) -> &str {
                    match non_empty_trimmed(raw) {
                        None => af_desk_db::CLI_DEFAULT_MODEL_TOKEN,
                        Some(s) if s.eq_ignore_ascii_case(af_desk_db::CLI_DEFAULT_MODEL_TOKEN) => {
                            af_desk_db::CLI_DEFAULT_MODEL_TOKEN
                        }
                        Some(s) => s,
                    }
                }
                if norm_shadow_model(actual.model.as_deref())
                    != norm_shadow_model(Some(rm.model.as_str()))
                {
                    mismatches.push("model_mismatch");
                }
                if let Some(actual_account) = actual.account.as_deref() {
                    let norm_acc =
                        non_empty_trimmed(Some(actual_account)).unwrap_or(IMPLICIT_DEFAULT_ACCOUNT);
                    if norm_acc != rm.account {
                        mismatches.push("account_mismatch");
                    }
                }
            }
            if let Some(actual_autonomy) = actual.autonomy
                && actual_autonomy != *autonomy
            {
                mismatches.push("autonomy_mismatch");
            }
            if let Some(actual_ask) = actual.ask
                && actual_ask != *ask
            {
                mismatches.push("ask_policy_mismatch");
            }
        }
    }
    mismatches
}

fn build_mismatch_payload(
    site: &'static str,
    ctx: &ShadowContext,
    decision: &PolicyDecision,
    actual: &ActualExecution,
    mismatches: &[&'static str],
) -> Value {
    let (
        policy_decision,
        policy_deny_reason,
        policy_provider,
        policy_model,
        policy_account,
        policy_autonomy,
        policy_ask,
    ) = match decision {
        PolicyDecision::Deny(reason) => {
            ("deny", Some(reason.as_str()), None, None, None, None, None)
        }
        PolicyDecision::Allow {
            resolved_model,
            autonomy,
            ask,
        } => (
            "allow",
            None,
            resolved_model.as_ref().map(|m| m.provider.as_str()),
            resolved_model.as_ref().map(|m| m.model.as_str()),
            resolved_model.as_ref().map(|m| m.account.as_str()),
            Some(autonomy.as_str()),
            Some(match ask {
                ApprovalAskPolicy::Owner => "owner",
                ApprovalAskPolicy::Reject => "reject",
            }),
        ),
    };
    json!({
        "site": site,
        "mismatches": mismatches,
        "policyDecision": policy_decision,
        "policyDenyReason": policy_deny_reason,
        "policyProvider": policy_provider,
        "policyModel": policy_model,
        "policyAccount": policy_account,
        "policyAutonomy": policy_autonomy,
        "policyAsk": policy_ask,
        "actualWillStart": actual.will_start,
        "actualDenyReason": actual.deny_reason,
        "actualProvider": actual.provider,
        "actualModel": actual.model,
        "actualAccount": actual.account,
        "actualAutonomy": actual.autonomy.map(AutonomyLevel::as_str),
        "actualAsk": actual.ask.map(|a| match a {
            ApprovalAskPolicy::Owner => "owner",
            ApprovalAskPolicy::Reject => "reject",
        }),
        "botId": ctx.bot_id,
        "projectId": ctx.project_id,
        "referenceId": ctx.reference_id,
    })
}

pub fn evaluate_and_record_shadow(
    db: &DeskDb,
    site: &'static str,
    session_id: Option<&str>,
    ctx: ShadowContext,
    input: &PolicyInput,
    actual: &ActualExecution,
) -> Option<ShadowDiff> {
    let computed = catch_unwind(AssertUnwindSafe(|| {
        let decision = effective_policy(input);
        let mismatches = compare_policy_vs_actual(&decision, actual);
        let payload = (!mismatches.is_empty())
            .then(|| build_mismatch_payload(site, &ctx, &decision, actual, &mismatches));
        (
            ShadowDiff {
                decision,
                mismatches,
            },
            payload,
        )
    }));
    match computed {
        Ok((diff, Some(payload))) => {
            let _ = db.append_event(session_id, POLICY_SHADOW_MISMATCH_EVENT_TYPE, &payload);
            Some(diff)
        }
        Ok((diff, None)) => Some(diff),
        Err(_) => {
            eprintln!("policy shadow evaluation panicked at site={site}");
            None
        }
    }
}

pub fn run_shadow_guarded<F>(site: &'static str, f: F)
where
    F: FnOnce(),
{
    if catch_unwind(AssertUnwindSafe(f)).is_err() {
        eprintln!("policy shadow hook panicked at site={site}");
    }
}

pub fn spawn_shadow_task<F>(site: &'static str, f: F)
where
    F: FnOnce() + Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            drop(handle.spawn_blocking(move || {
                run_shadow_guarded(site, f);
            }));
        }
        Err(_) => {
            run_shadow_guarded(site, f);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteTargetsInput {
    Targets(Vec<PathBuf>),
    FailClosed,
}

impl Default for WriteTargetsInput {
    fn default() -> Self {
        Self::Targets(Vec::new())
    }
}

impl WriteTargetsInput {
    pub fn empty() -> Self {
        Self::Targets(Vec::new())
    }

    #[cfg(test)]
    pub fn from_paths(paths: Vec<PathBuf>) -> Self {
        Self::Targets(paths)
    }

    pub fn from_option(path: Option<&Path>) -> Self {
        Self::Targets(path.map(Path::to_path_buf).into_iter().collect())
    }

    pub fn from_db_result(res: Result<Vec<PathBuf>, DbError>) -> Self {
        match res {
            Ok(paths) => Self::Targets(paths),
            Err(err) => {
                eprintln!("policy_shadow: write target resolution failed, failing closed: {err}");
                Self::FailClosed
            }
        }
    }

    pub fn push_path(&mut self, path: PathBuf) {
        if let Self::Targets(paths) = self
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use crate::providers::login_dirs::is_protected_path_for_policy;
pub use crate::providers::login_dirs::{
    LoginGuard, collect_protected_login_dirs_with_home, login_name_key,
    registered_provider_home_env_vars,
};

pub fn build_protected_path_input(
    data_dir: &Path,
    write_targets: &WriteTargetsInput,
) -> ProtectedPathInput {
    let home = std::env::var("HOME").ok();
    build_protected_path_input_with_home(data_dir, home.as_deref(), write_targets)
}

fn build_protected_path_input_with_home(
    data_dir: &Path,
    home: Option<&str>,
    write_targets: &WriteTargetsInput,
) -> ProtectedPathInput {
    let paths = match write_targets {
        WriteTargetsInput::FailClosed => {
            return ProtectedPathInput {
                resolved_write_targets: Vec::new(),
                protected_login_dirs: Vec::new(),
                resolution_failed: true,
            };
        }
        WriteTargetsInput::Targets(paths) => paths,
    };
    if paths.is_empty() {
        return ProtectedPathInput::default();
    }
    let guard = LoginGuard::for_home(data_dir, home);
    let mut resolved_write_targets = Vec::with_capacity(paths.len());
    for target in paths {
        if let Some(name) = guard.login_store_name_over(target) {
            resolved_write_targets.push(name.to_string());
            continue;
        }
        let Some(resolved) = resolve_path_for_policy_strict(target) else {
            return ProtectedPathInput {
                resolved_write_targets: Vec::new(),
                protected_login_dirs: Vec::new(),
                resolution_failed: true,
            };
        };
        resolved_write_targets.push(resolved.to_string_lossy().to_string());
    }
    ProtectedPathInput {
        resolved_write_targets,
        protected_login_dirs: guard.into_dirs(),
        resolution_failed: false,
    }
}

const FORBIDDEN_READ_CONFIG_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws"];

pub fn is_forbidden_config_relative_path(rel: &Path) -> bool {
    for comp in rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            let lower = seg.to_string_lossy().to_lowercase();
            if FORBIDDEN_READ_CONFIG_DIR_SEGMENTS.contains(&lower.as_str()) {
                return true;
            }
        }
    }
    is_forbidden_config_filename(&rel.to_string_lossy())
}

pub fn is_forbidden_config_filename(path: &str) -> bool {
    let norm = normalize_slash_path(path);
    let name = fold_path_case(norm.rsplit('/').next().unwrap_or_default());
    af_protocol::policy::is_forbidden_config_filename(&norm)
        || crate::providers::registered_descriptors()
            .flat_map(crate::providers::ProviderDescriptor::credential_file_names)
            .any(|file| name == fold_path_case(file))
}

pub fn is_protected_config_write_target_for_policy(
    root: ConfigWriteRoot,
    base_dir: &Path,
    normalized_rel: &str,
    target_path: &Path,
    data_dir: &Path,
    home: Option<&str>,
) -> bool {
    let guard = LoginGuard::for_home(data_dir, home);
    if guard.blocks_by_name(target_path) {
        return true;
    }
    let Some(resolved_base) = resolve_path_for_policy_strict(base_dir) else {
        return true;
    };
    let Some(resolved_target) = resolve_path_for_policy_strict(target_path) else {
        return true;
    };
    let Some(resolved_data) = resolve_path_for_policy_strict(data_dir) else {
        return true;
    };
    let resolved_home = home
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|h| resolve_path_for_policy_strict(Path::new(h)))
        .map(|p| p.to_string_lossy().to_string());
    let base_str = resolved_base.to_string_lossy();
    let target_str = resolved_target.to_string_lossy();
    if is_forbidden_config_filename(normalized_rel) || is_forbidden_config_filename(&target_str) {
        return true;
    }
    let data_str = resolved_data.to_string_lossy();
    is_protected_config_write_target(&ConfigWritePolicyInput {
        root,
        resolved_base_dir: &base_str,
        normalized_rel,
        resolved_target: &target_str,
        resolved_data_dir: &data_str,
        resolved_home_dir: resolved_home.as_deref(),
        protected_login_dirs: &guard.into_dirs(),
    })
}

pub fn resolve_write_targets_on_db(
    db: &DeskDb,
    project_id: Option<&str>,
    worktree_path: Option<&str>,
    cwd: Option<&str>,
    autonomy: &AutonomyInput,
) -> Result<Vec<PathBuf>, DbError> {
    let (eff, _) = effective_autonomy(autonomy);
    if eff == AutonomyLevel::ReadOnly {
        return Ok(Vec::new());
    }
    let mut targets = Vec::new();
    if let Some(wt) = worktree_path
        .map(str::trim)
        .filter(|s| !s.is_empty() && !af_desk_db::is_placeholder_session_cwd(s))
    {
        targets.push(PathBuf::from(wt));
    }
    if let Some(c) = cwd
        .map(str::trim)
        .filter(|s| !s.is_empty() && !af_desk_db::is_placeholder_session_cwd(s))
    {
        let p = PathBuf::from(c);
        if !targets.contains(&p) {
            targets.push(p);
        }
    }
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        match db.get_project(pid) {
            Ok(proj) => {
                let trimmed = proj.path.trim();
                if !trimmed.is_empty() && !af_desk_db::is_placeholder_session_cwd(trimmed) {
                    let p = PathBuf::from(trimmed);
                    if !targets.contains(&p) {
                        targets.push(p);
                    }
                }
            }
            Err(DbError::NotFound { .. }) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(targets)
}

pub fn resolve_write_targets_input_on_db(
    db: &DeskDb,
    project_id: Option<&str>,
    worktree_path: Option<&str>,
    cwd: Option<&str>,
    autonomy: &AutonomyInput,
) -> WriteTargetsInput {
    WriteTargetsInput::from_db_result(resolve_write_targets_on_db(
        db,
        project_id,
        worktree_path,
        cwd,
        autonomy,
    ))
}

pub fn resolve_session_write_targets_on_db(
    db: &DeskDb,
    session: &SessionRecord,
    autonomy: &AutonomyInput,
) -> WriteTargetsInput {
    resolve_write_targets_input_on_db(
        db,
        session.project_id.as_deref(),
        session.worktree_path.as_deref(),
        Some(session.cwd.as_str()),
        autonomy,
    )
}

pub fn resolve_session_body_write_targets_on_db(
    db: &DeskDb,
    body: &Value,
    autonomy: &AutonomyInput,
) -> WriteTargetsInput {
    let project_id = body
        .get("projectId")
        .or_else(|| body.get("project_id"))
        .and_then(Value::as_str);
    let worktree_path = body
        .get("worktreePath")
        .or_else(|| body.get("worktree_path"))
        .and_then(Value::as_str);
    let cwd = body.get("cwd").and_then(Value::as_str);
    resolve_write_targets_input_on_db(db, project_id, worktree_path, cwd, autonomy)
}

pub fn read_automations_globally_paused(settings: &Value) -> bool {
    settings
        .get("automations")
        .and_then(|a| a.get("enabled"))
        .and_then(Value::as_bool)
        == Some(false)
}

pub fn normalize_requested_model(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| {
            !s.is_empty() && !s.eq_ignore_ascii_case("default") && !s.eq_ignore_ascii_case("auto")
        })
        .map(ToString::to_string)
}

pub fn normalize_policy_account_key(raw: Option<&str>) -> String {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => IMPLICIT_DEFAULT_ACCOUNT.to_string(),
        Some(s)
            if s.eq_ignore_ascii_case("default")
                || s.eq_ignore_ascii_case(IMPLICIT_DEFAULT_ACCOUNT) =>
        {
            IMPLICIT_DEFAULT_ACCOUNT.to_string()
        }
        Some(s) => s.to_string(),
    }
}

pub fn resolved_model_for_cli(resolved: &ResolvedModel) -> Option<String> {
    let trimmed = resolved.model.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(af_desk_db::CLI_DEFAULT_MODEL_TOKEN) {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn resolved_account_for_cli(resolved: &ResolvedModel) -> Option<String> {
    if resolved.account == IMPLICIT_DEFAULT_ACCOUNT || resolved.account.trim().is_empty() {
        None
    } else {
        Some(resolved.account.clone())
    }
}

pub fn build_model_resolution_input(
    settings: &Value,
    provider: &str,
    requested_model: Option<&str>,
    requested_account: Option<&str>,
    account_ready: bool,
    backup_accounts: Vec<AccountCandidate>,
) -> ModelResolutionInput {
    let norm_provider = normalize_provider_key(provider);
    let is_direct_api =
        crate::capability::Capability::for_direct_api_runtime(&norm_provider).is_some();
    let failover = read_account_failover_settings(settings);
    let backup_switch_enabled = !is_direct_api && failover.is_auto_switch_enabled(&norm_provider);
    let req_account = normalize_policy_account_key(requested_account);
    let req_model_clean = normalize_requested_model(requested_model);
    let default_model = if is_direct_api {
        None
    } else {
        read_provider_default_model(settings, &norm_provider)
            .or_else(|| Some(af_desk_db::CLI_DEFAULT_MODEL_TOKEN.to_string()))
    };
    let normalized_backups: Vec<AccountCandidate> = if is_direct_api {
        Vec::new()
    } else {
        backup_accounts
            .into_iter()
            .map(|candidate| AccountCandidate {
                account: normalize_policy_account_key(Some(&candidate.account)),
                ready: candidate.ready,
            })
            .collect()
    };
    let allowlist: Vec<AllowlistEntry> = read_provider_allowlist(settings)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| AllowlistEntry {
            provider: normalize_provider_key(&entry.provider),
            model: entry.model,
            account: normalize_policy_account_key(Some(&entry.account)),
        })
        .collect();

    ModelResolutionInput {
        provider: norm_provider,
        requested_model: req_model_clean,
        default_model,
        requested_account: AccountCandidate {
            account: req_account,
            ready: account_ready,
        },
        backup_switch_enabled,
        backup_accounts: normalized_backups,
        allowlist,
    }
}

pub struct ProviderShadowParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub site: &'static str,
    pub session_id: Option<&'a str>,
    pub ctx: ShadowContext,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub requested_provider: &'a str,
    pub requested_model: Option<&'a str>,
    pub requested_account: Option<&'a str>,
    pub account_ready: bool,
    pub backup_accounts: Vec<AccountCandidate>,
    pub write_target: Option<&'a Path>,
    pub requested_autonomy: AutonomyLevel,
    pub shape_cap: AutonomyLevel,
    pub parent_cap: AutonomyLevel,
    pub grant: ElevationGrant,
    pub attended: bool,
    pub is_blackbox: bool,
    pub actual: ActualExecution,
}

pub fn seed_provider_policy_logged(db: &DeskDb, data_dir: &Path, site: &str) -> Option<Value> {
    log_provider_policy_seed(
        site,
        db.seed_initial_provider_policy_for_server(data_dir, true),
    )
}

pub fn log_provider_policy_seed(
    site: &str,
    seeded: Result<af_desk_db::ProviderPolicySeed, DbError>,
) -> Option<Value> {
    match seeded {
        Ok(seed) => {
            log_provider_allowlist_truncation(site, &seed.truncated);
            Some(seed.settings)
        }
        Err(err) => {
            eprintln!("policy_shadow: provider allowlist seed failed at site={site}: {err}");
            None
        }
    }
}

pub fn log_provider_allowlist_truncation(
    site: &str,
    truncated: &[af_desk_db::ProviderAllowlistTruncation],
) {
    for cut in truncated {
        eprintln!(
            "policy_shadow: providers.allowlist reached {} entries at site={site}: provider={} kept={} dropped={}",
            af_desk_db::PROVIDER_ALLOWLIST_MAX_ENTRIES,
            cut.provider,
            cut.kept,
            cut.dropped
        );
    }
}

pub fn evaluate_provider_site_shadow(params: ProviderShadowParams<'_>) -> Option<ShadowDiff> {
    let site = params.site;
    let outcome = catch_unwind(AssertUnwindSafe(move || {
        let norm_provider = normalize_provider_key(params.requested_provider);
        if norm_provider.is_empty() {
            return None;
        }
        let settings = seed_provider_policy_logged(params.db, params.data_dir, site)
            .unwrap_or_else(|| read_settings_json(params.data_dir));
        let disabled = read_disabled_providers(params.data_dir);
        let estop = read_estop_fail_closed(params.db);
        let mut contract_accounts: Vec<Option<&str>> = vec![params.requested_account];
        contract_accounts.extend(
            params
                .backup_accounts
                .iter()
                .map(|candidate| Some(candidate.account.as_str())),
        );
        let provider_contract = provider_contract_input_for_accounts_on_db(
            params.db,
            &norm_provider,
            &contract_accounts,
            false,
        );
        let account_ready = params.account_ready
            && is_requested_account_ready_on_db(
                params.db,
                &norm_provider,
                params.requested_account,
            )
            .unwrap_or(false);
        let model_input = build_model_resolution_input(
            &settings,
            &norm_provider,
            params.requested_model,
            params.requested_account,
            account_ready,
            params.backup_accounts,
        );
        let protected_paths = build_protected_path_input(
            params.data_dir,
            &WriteTargetsInput::from_option(params.write_target),
        );
        let input = PolicyInput {
            stop: StopInput {
                host_mode: params.host_mode,
                estop,
                scope_paused: params.scope_paused,
                project_paused: params.project_paused,
            },
            disabled_providers: disabled,
            target: PolicyModelTarget::Provider(model_input),
            protected_paths,
            autonomy: AutonomyInput {
                requested: params.requested_autonomy,
                owner_cap: read_owner_cap_level(&settings),
                unattended_cap: read_unattended_cap_level(&settings),
                shape_cap: params.shape_cap,
                parent_cap: params.parent_cap,
                grant: params.grant,
                attended: params.attended,
                is_blackbox: params.is_blackbox,
            },
            provider_contract,
        };
        evaluate_and_record_shadow(
            params.db,
            params.site,
            params.session_id,
            params.ctx,
            &input,
            &params.actual,
        )
    }));
    match outcome {
        Ok(diff) => diff,
        Err(_) => {
            eprintln!("policy shadow provider evaluation panicked at site={site}");
            None
        }
    }
}

pub struct AfStartShadowParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub site: &'static str,
    pub ctx: ShadowContext,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub explicit_provider: Option<&'a str>,
    pub explicit_model: Option<&'a str>,
    pub write_target: Option<&'a Path>,
    pub autonomy: AfStartAutonomy,
    pub actual: ActualExecution,
}

pub(crate) fn read_af_start_settings_and_caps(
    data_dir: &Path,
) -> (Value, bool, AutonomyLevel, AutonomyLevel, bool) {
    match af_desk_db::settings::try_read_settings_json(data_dir) {
        Ok(settings) => {
            let owner_cap = read_owner_cap_level(&settings);
            let unattended_cap = read_unattended_cap_level(&settings);
            (
                settings,
                true,
                owner_cap,
                unattended_cap,
                owner_cap == AutonomyLevel::ReadOnly,
            )
        }
        Err(_) => (
            af_desk_db::settings::default_settings_json(),
            false,
            AutonomyLevel::Supervised,
            AutonomyLevel::Supervised,
            false,
        ),
    }
}

pub fn compute_af_start_interactive_cause(
    settings_readable: bool,
    requested: AutonomyLevel,
    owner_cap: AutonomyLevel,
    unattended_cap: AutonomyLevel,
    attended: bool,
) -> &'static str {
    if !settings_readable {
        return "settings_unreadable";
    }
    if owner_cap < requested
        && matches!(
            owner_cap,
            AutonomyLevel::ReadOnly | AutonomyLevel::Supervised
        )
    {
        return "owner_cap";
    }
    if !attended
        && unattended_cap < requested
        && matches!(
            unattended_cap,
            AutonomyLevel::ReadOnly | AutonomyLevel::Supervised
        )
    {
        return "unattended_cap";
    }
    "project_supervised"
}

const AF_START_ACTOR_PREFIX: &str = "af_start_actor:";
const AF_START_CAUSE_PREFIX: &str = "af_start_cause:";

pub fn record_af_start_actor_db(db: &DeskDb, request_id: &str, actor: &str) {
    let trimmed_req = request_id.trim();
    let trimmed_actor = actor.trim();
    if trimmed_req.is_empty() || trimmed_actor.is_empty() {
        return;
    }
    let key = format!("{AF_START_ACTOR_PREFIX}{trimmed_req}");
    if let Err(err) = db.set_policy_flag(&key, trimmed_actor) {
        eprintln!("policy_shadow: failed to record af start actor '{key}': {err}");
    }
}

pub fn record_af_start_cause_db(db: &DeskDb, request_id: &str, cause: &str) {
    let trimmed_req = request_id.trim();
    let trimmed_cause = cause.trim();
    if trimmed_req.is_empty() || trimmed_cause.is_empty() {
        return;
    }
    let key = format!("{AF_START_CAUSE_PREFIX}{trimmed_req}");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let res = db.with_write_tx(|tx| {
        tx.execute(
            "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
            af_desk_db::rusqlite::params![&key, trimmed_cause, now_ms],
        )?;
        Ok(())
    });
    if let Err(err) = res {
        eprintln!("policy_shadow: failed to record af start cause '{key}': {err}");
    }
}

pub fn list_af_start_flags_db(
    db: &DeskDb,
    request_ids: &[String],
) -> (
    std::collections::BTreeMap<String, String>,
    std::collections::BTreeMap<String, String>,
) {
    let mut actors = std::collections::BTreeMap::new();
    let mut causes = std::collections::BTreeMap::new();
    if request_ids.is_empty() {
        return (actors, causes);
    }
    let mut keys = Vec::with_capacity(request_ids.len() * 2);
    for rid in request_ids {
        let trimmed = rid.trim();
        if trimmed.is_empty() {
            continue;
        }
        keys.push(format!("{AF_START_ACTOR_PREFIX}{trimmed}"));
        keys.push(format!("{AF_START_CAUSE_PREFIX}{trimmed}"));
    }
    let Ok(rows) = db.list_policy_flags_by_keys(&keys) else {
        return (actors, causes);
    };
    for (key, value) in rows {
        if let Some(rid) = key.strip_prefix(AF_START_ACTOR_PREFIX) {
            actors.insert(rid.to_string(), value);
        } else if let Some(rid) = key.strip_prefix(AF_START_CAUSE_PREFIX) {
            causes.insert(rid.to_string(), value);
        }
    }
    (actors, causes)
}

pub fn evaluate_af_start_site_shadow(params: AfStartShadowParams<'_>) -> Option<ShadowDiff> {
    let site = params.site;
    let outcome = catch_unwind(AssertUnwindSafe(move || {
        let _ = seed_provider_policy_logged(params.db, params.data_dir, site);
        let (settings, _, owner_cap, unattended_cap, _) =
            read_af_start_settings_and_caps(params.data_dir);
        let disabled = read_disabled_providers(params.data_dir);
        let estop = read_estop_fail_closed(params.db);
        let explicit_provider =
            non_empty_trimmed(params.explicit_provider).map(normalize_provider_key);
        let explicit_model_str = non_empty_trimmed(params.explicit_model);
        let model = match (explicit_provider.as_deref(), explicit_model_str) {
            (Some(prov), Some(model_str)) if !prov.is_empty() => {
                Some(build_model_resolution_input(
                    &settings,
                    prov,
                    Some(model_str),
                    None,
                    true,
                    Vec::new(),
                ))
            }
            _ => None,
        };
        let protected_paths = build_protected_path_input(
            params.data_dir,
            &WriteTargetsInput::from_option(params.write_target),
        );
        let input = PolicyInput {
            stop: StopInput {
                host_mode: params.host_mode,
                estop,
                scope_paused: params.scope_paused,
                project_paused: params.project_paused,
            },
            disabled_providers: disabled,
            target: PolicyModelTarget::AfPinned {
                provider: explicit_provider.filter(|p| !p.is_empty()),
                model,
            },
            protected_paths,
            autonomy: AutonomyInput {
                requested: params.autonomy.requested,
                owner_cap,
                unattended_cap,
                shape_cap: AutonomyLevel::Full,
                parent_cap: AutonomyLevel::Full,
                grant: ElevationGrant::Owner,
                attended: params.autonomy.attended,
                is_blackbox: false,
            },
            provider_contract: Default::default(),
        };
        evaluate_and_record_shadow(
            params.db,
            params.site,
            None,
            params.ctx,
            &input,
            &params.actual,
        )
    }));
    match outcome {
        Ok(diff) => diff,
        Err(_) => {
            eprintln!("policy shadow af_start evaluation panicked at site={site}");
            None
        }
    }
}

pub fn evaluate_protected_path_shadow(
    db: &DeskDb,
    data_dir: &Path,
    site: &'static str,
    ctx: ShadowContext,
    write_target: &Path,
    actual_will_write: bool,
) -> Option<ShadowDiff> {
    let computed = catch_unwind(AssertUnwindSafe(|| {
        let protected_input = build_protected_path_input(
            data_dir,
            &WriteTargetsInput::from_option(Some(write_target)),
        );
        let decision = if has_protected_write_target(&protected_input) {
            PolicyDecision::Deny(PolicyDenyReason::ProtectedPath)
        } else {
            PolicyDecision::Allow {
                resolved_model: None,
                autonomy: AutonomyLevel::WorkspaceAuto,
                ask: ApprovalAskPolicy::Owner,
            }
        };
        let actual = ActualExecution {
            will_start: actual_will_write,
            deny_reason: (!actual_will_write).then(|| "forbidden_file".to_string()),
            provider: None,
            model: None,
            account: None,
            autonomy: None,
            ask: None,
        };
        let mismatches = compare_policy_vs_actual(&decision, &actual);
        let payload = (!mismatches.is_empty())
            .then(|| build_mismatch_payload(site, &ctx, &decision, &actual, &mismatches));
        (
            ShadowDiff {
                decision,
                mismatches,
            },
            payload,
        )
    }));
    match computed {
        Ok((diff, Some(payload))) => {
            let _ = db.append_event(None, POLICY_SHADOW_MISMATCH_EVENT_TYPE, &payload);
            Some(diff)
        }
        Ok((diff, None)) => Some(diff),
        Err(_) => {
            eprintln!("policy shadow protected_path evaluation panicked at site={site}");
            None
        }
    }
}

pub use crate::af_exec::extract_explicit_flag_value;

fn extract_exec_arg_values(argv: &[String]) -> Vec<&str> {
    let mut values = Vec::new();
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == "--exec-arg" {
            if let Some(val) = iter.next() {
                values.push(val.as_str());
            }
        } else if let Some(val) = arg.strip_prefix("--exec-arg=") {
            values.push(val);
        }
    }
    values
}

pub fn extract_explicit_worker_model(argv: &[String]) -> Option<String> {
    if let Some(raw) = extract_explicit_flag_value(argv, "--model") {
        let cleaned = raw.strip_prefix("worker=").unwrap_or(raw).trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    let exec_args = extract_exec_arg_values(argv);
    let mut idx = 0usize;
    while idx < exec_args.len() {
        let tok = exec_args[idx];
        if (tok == "--model" || tok == "-m") && idx + 1 < exec_args.len() {
            let cleaned = exec_args[idx + 1].trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
            idx += 2;
            continue;
        }
        if let Some(rest) = tok
            .strip_prefix("--model=")
            .or_else(|| tok.strip_prefix("-m="))
        {
            let cleaned = rest.trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
        if (tok == "-c" || tok == "--config")
            && idx + 1 < exec_args.len()
            && let Some(rest) = exec_args[idx + 1].strip_prefix("model=")
        {
            let cleaned = rest.trim().trim_matches('"');
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
            idx += 2;
            continue;
        }
        idx += 1;
    }
    None
}

pub fn is_bot_scope_paused(db: &DeskDb, bot_id: &str) -> bool {
    match db.get_bot(bot_id) {
        Ok(v) => v
            .get("state")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("paused")),
        Err(DbError::NotFound { .. }) => false,
        Err(_) => true,
    }
}

pub fn is_project_scope_paused(db: &DeskDb, project_id: &str) -> bool {
    let trimmed = project_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut storage_id = trimmed.to_string();
    let Ok(aliases) = crate::features::read_api::registry::Registry::aliases(db) else {
        return true;
    };
    aliases.storage_id(&mut storage_id);
    match db.get_project(&storage_id) {
        Ok(project) => project.kill_switch,
        Err(DbError::NotFound { .. }) => false,
        Err(_) => true,
    }
}

pub fn is_project_scope_paused_by_id_or_path(
    db: &DeskDb,
    project_id: Option<&str>,
    project_path: Option<&Path>,
) -> bool {
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut storage_id = pid.to_string();
        let Ok(aliases) = crate::features::read_api::registry::Registry::aliases(db) else {
            return true;
        };
        aliases.storage_id(&mut storage_id);
        match db.get_project(&storage_id) {
            Ok(project) => return project.kill_switch,
            Err(DbError::NotFound { .. }) => {}
            Err(_) => return true,
        }
    }
    let Some(path) = project_path else {
        return false;
    };
    match db.list_projects(true) {
        Ok(projects) => {
            let canon_target = std::fs::canonicalize(path).ok();
            projects.into_iter().any(|p| {
                if !p.kill_switch || p.path.trim().is_empty() {
                    return false;
                }
                let p_path = Path::new(&p.path);
                if path.starts_with(p_path) {
                    return true;
                }
                match (canon_target.as_deref(), std::fs::canonicalize(p_path).ok()) {
                    (Some(target), Some(root)) => target.starts_with(root),
                    _ => false,
                }
            })
        }
        Err(_) => true,
    }
}

pub fn resolve_unattended_automation_stop_flags(
    db: &DeskDb,
    data_dir: &Path,
    session: &SessionRecord,
    provenance: TurnProvenance,
) -> (bool, bool) {
    resolve_unattended_automation_stop_flags_inner(
        db,
        || read_automations_globally_paused(&read_settings_json(data_dir)),
        session,
        provenance,
        false,
    )
}

pub fn resolve_unattended_automation_retry_stop_flags(
    db: &DeskDb,
    data_dir: &Path,
    session: &SessionRecord,
    provenance: TurnProvenance,
) -> (bool, bool) {
    resolve_unattended_automation_stop_flags_inner(
        db,
        || read_automations_globally_paused(&read_settings_json(data_dir)),
        session,
        provenance,
        true,
    )
}

pub fn resolve_unattended_automation_retry_stop_flags_with_settings(
    db: &DeskDb,
    settings: &Value,
    session: &SessionRecord,
    provenance: TurnProvenance,
) -> (bool, bool) {
    resolve_unattended_automation_stop_flags_inner(
        db,
        || read_automations_globally_paused(settings),
        session,
        provenance,
        true,
    )
}

fn resolve_unattended_automation_stop_flags_inner(
    db: &DeskDb,
    read_paused: impl FnOnce() -> bool,
    session: &SessionRecord,
    provenance: TurnProvenance,
    is_auto_retry: bool,
) -> (bool, bool) {
    if provenance.attended {
        return (false, false);
    }
    let started_by_auto_id = session
        .started_by
        .get("automationId")
        .or_else(|| session.started_by.get("automation_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let (auto_id, is_manual_run) = match db.find_automation_run_for_session(&session.id) {
        Ok(Some((run_auto_id, triggered_by))) => (
            started_by_auto_id.unwrap_or(run_auto_id),
            triggered_by.eq_ignore_ascii_case("manual"),
        ),
        Ok(None) => match started_by_auto_id {
            Some(id) => (id, false),
            None => return (false, false),
        },
        Err(_) => return (true, false),
    };
    let auto_global_paused = if is_auto_retry || !is_manual_run {
        db.load_automation_schedule_snapshot()
            .map(|snap| {
                snap.schedules
                    .get(&(auto_id.clone(), "_global".to_string()))
                    .is_some_and(|r| r.paused)
            })
            .unwrap_or(true)
    } else {
        false
    };
    let scope_paused = read_paused() || auto_global_paused;
    let project_paused = match session
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(pid) => db
            .is_automation_project_paused(&auto_id, pid)
            .unwrap_or(true),
        None => match db.get_automation(&auto_id) {
            Ok(auto) => {
                match crate::automation_scope::resolve_effective_project_id(db, &auto, None) {
                    Some(pid) => db
                        .is_automation_project_paused(&auto_id, &pid)
                        .unwrap_or(true),
                    None => false,
                }
            }
            Err(DbError::NotFound { .. }) => false,
            Err(_) => true,
        },
    };
    (scope_paused, project_paused)
}

pub fn bot_requested_harness_and_model(
    db: &DeskDb,
    bot_id: &str,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    let bot_paused = is_bot_scope_paused(db, bot_id);
    match db.bot_answer_selection(bot_id) {
        Ok(answer) => {
            let pref = answer.into_installed_preference();
            (pref.harness, pref.model, pref.account_id, bot_paused)
        }
        Err(_) => (None, None, None, bot_paused),
    }
}

pub fn bot_requested_provider_target(
    db: &DeskDb,
    bot_id: Option<&str>,
) -> Result<(String, Option<String>, Option<String>, bool), DbError> {
    match bot_id {
        Some(bid) => {
            let bot_paused = is_bot_scope_paused(db, bid);
            let (provider, model, account) =
                crate::bot_chat_runner::resolve_bot_provider_target(db, bid)?;
            Ok((provider, model, account, bot_paused))
        }
        None => {
            let settings = db
                .data_dir()
                .map(read_settings_json)
                .unwrap_or_else(|| json!({}));
            Ok((
                resolve_default_provider_for_kind(DefaultProviderKind::Bot, &settings),
                None,
                None,
                false,
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnforcedProviderPolicy {
    pub resolved_model: ResolvedModel,
    pub autonomy: AutonomyLevel,
    pub ask: ApprovalAskPolicy,
}

pub struct ProviderPolicyParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub requested_provider: &'a str,
    pub requested_model: Option<&'a str>,
    pub requested_account: Option<&'a str>,
    pub account_ready: bool,
    pub backup_accounts: Vec<AccountCandidate>,
    pub write_targets: WriteTargetsInput,
    pub autonomy: AutonomyInput,
}

pub struct ProviderPolicyStopParams<'a> {
    pub stop: StopInput,
    pub provider_contract: ProviderContractInput,
    pub data_dir: &'a Path,
    pub requested_provider: &'a str,
    pub requested_model: Option<&'a str>,
    pub requested_account: Option<&'a str>,
    pub account_ready: bool,
    pub backup_accounts: Vec<AccountCandidate>,
    pub write_targets: WriteTargetsInput,
    pub autonomy: AutonomyInput,
}

pub fn enforce_provider_policy_with_stop(
    params: ProviderPolicyStopParams<'_>,
) -> Result<EnforcedProviderPolicy, PolicyDenyReason> {
    let settings = read_settings_json(params.data_dir);
    enforce_provider_policy_from_settings(&settings, params)
}

pub fn enforce_provider_policy_from_settings(
    settings: &Value,
    params: ProviderPolicyStopParams<'_>,
) -> Result<EnforcedProviderPolicy, PolicyDenyReason> {
    match effective_policy(&provider_policy_input(
        settings,
        params,
        PolicyModelTarget::Provider,
    )) {
        PolicyDecision::Allow {
            resolved_model: Some(resolved_model),
            autonomy,
            ask,
        } => Ok(EnforcedProviderPolicy {
            resolved_model,
            autonomy,
            ask,
        }),
        PolicyDecision::Deny(reason) => Err(reason),
        PolicyDecision::Allow {
            resolved_model: None,
            ..
        } => Err(PolicyDenyReason::ModelNotAllowed),
    }
}

pub fn provider_policy_input(
    settings: &Value,
    params: ProviderPolicyStopParams<'_>,
    target: fn(ModelResolutionInput) -> PolicyModelTarget,
) -> PolicyInput {
    let model_input = build_model_resolution_input(
        settings,
        params.requested_provider,
        params.requested_model,
        params.requested_account,
        params.account_ready,
        params.backup_accounts,
    );
    let enforced_autonomy = AutonomyInput {
        owner_cap: params
            .autonomy
            .owner_cap
            .min(read_owner_cap_level(settings)),
        unattended_cap: params
            .autonomy
            .unattended_cap
            .min(read_unattended_cap_level(settings)),
        is_blackbox: params.autonomy.is_blackbox
            || is_blackbox_model(
                settings,
                &model_input.provider,
                model_input
                    .requested_model
                    .as_deref()
                    .or(model_input.default_model.as_deref()),
            ),
        ..params.autonomy
    };
    let protected_paths = build_protected_path_input(params.data_dir, &params.write_targets);
    PolicyInput {
        stop: params.stop,
        disabled_providers: af_desk_db::settings::disabled_providers_from_settings(settings),
        target: target(model_input),
        protected_paths,
        autonomy: enforced_autonomy,
        provider_contract: params.provider_contract,
    }
}

fn account_provider_kind_on_db(db: &DeskDb, account_id: Option<&str>) -> AccountKindOnDb {
    let Some(id) = account_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return AccountKindOnDb::Absent;
    };
    match db.get_provider_account(id) {
        Ok(account) => account
            .get("providerKind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .map_or(AccountKindOnDb::Unreadable, |kind| {
                AccountKindOnDb::Known(kind.to_string())
            }),
        Err(af_desk_db::DbError::NotFound { .. }) => AccountKindOnDb::Absent,
        Err(_) => AccountKindOnDb::Unreadable,
    }
}

fn account_kind_belongs_to_other_provider(norm_provider: &str, kind: &AccountKindOnDb) -> bool {
    match kind {
        AccountKindOnDb::Absent => false,
        AccountKindOnDb::Unreadable => true,
        AccountKindOnDb::Known(owner) => {
            norm_provider.is_empty() || normalize_provider_key(owner) != norm_provider
        }
    }
}

enum AccountKindOnDb {
    Absent,
    Known(String),
    Unreadable,
}

impl AccountKindOnDb {
    fn as_contract_kind(&self) -> crate::providers::contract::AccountProviderKind<'_> {
        use crate::providers::contract::AccountProviderKind;
        match self {
            Self::Absent => AccountProviderKind::Absent,
            Self::Known(kind) => AccountProviderKind::Known(kind),
            Self::Unreadable => AccountProviderKind::Unreadable,
        }
    }
}

pub fn claimed_parent_differs(claimed_parent: Option<&str>, actual_parent: Option<&str>) -> bool {
    let claimed = claimed_parent.map(str::trim).filter(|s| !s.is_empty());
    let actual = actual_parent.map(str::trim).filter(|s| !s.is_empty());
    claimed.is_some_and(|claimed| actual != Some(claimed))
}

pub fn provider_contract_input_for_accounts_on_db(
    db: &DeskDb,
    requested_provider: &str,
    accounts: &[Option<&str>],
    cross_parent_control: bool,
) -> ProviderContractInput {
    let kinds: Vec<AccountKindOnDb> = accounts
        .iter()
        .map(|account| account_provider_kind_on_db(db, *account))
        .collect();
    let contract_kinds: Vec<_> = kinds
        .iter()
        .map(AccountKindOnDb::as_contract_kind)
        .collect();
    let mut input = crate::providers::contract::provider_contract_policy_input(
        requested_provider,
        &contract_kinds,
        cross_parent_control,
    );
    if !input.forwards_credentials {
        let norm_provider = normalize_provider_key(requested_provider);
        input.forwards_credentials = kinds
            .iter()
            .any(|kind| account_kind_belongs_to_other_provider(&norm_provider, kind));
    }
    input
}

pub fn provider_contract_input_on_db(
    db: &DeskDb,
    requested_provider: &str,
    requested_account: Option<&str>,
) -> ProviderContractInput {
    provider_contract_input_for_accounts_on_db(db, requested_provider, &[requested_account], false)
}

pub fn account_belongs_to_other_provider_on_db(
    db: &DeskDb,
    requested_provider: &str,
    requested_account: Option<&str>,
) -> bool {
    let norm_provider = normalize_provider_key(requested_provider);
    let kind = account_provider_kind_on_db(db, requested_account);
    account_kind_belongs_to_other_provider(&norm_provider, &kind)
}

fn is_host_login_alias(norm_provider: &str, id: &str) -> bool {
    id.eq_ignore_ascii_case("default")
        || (crate::capability::Capability::for_direct_api_runtime(norm_provider).is_none()
            && (id.strip_prefix("default:") == Some(norm_provider)
                || crate::providers::SupportedProvider::from_id(norm_provider)
                    .is_ok_and(|p| p.descriptor().setup.matches_legacy_account_alias(id))))
}

fn classify_account_auth_conflict(
    account: &Value,
    account_id: &str,
    norm_provider: &str,
) -> Option<(&'static str, &'static str)> {
    let availability =
        crate::bot_account_gate::check_bot_availability(Some(account), account_id, norm_provider)
            .ok()?;
    if matches!(
        availability,
        af_desk_db::bot_policy::ExternalBotAvailability::SubscriptionSuspended { .. }
    ) {
        return None;
    }
    let is_unsupported = account
        .get("verificationState")
        .and_then(Value::as_str)
        .is_some_and(|v| v.eq_ignore_ascii_case("unsupported"))
        || account
            .get("isolationStatus")
            .and_then(Value::as_str)
            .is_some_and(|v| v.eq_ignore_ascii_case("unsupported"));
    if is_unsupported {
        return Some((
            "account_multi_login_unsupported",
            "This account does not support isolated multi-account execution",
        ));
    }
    if !matches!(
        availability,
        af_desk_db::bot_policy::ExternalBotAvailability::AuthExpired
    ) {
        return None;
    }
    let failure_class = account
        .get("failureClass")
        .or_else(|| account.get("failure_class"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    match failure_class.as_deref() {
        Some("account_org_mismatch") => Some((
            "account_identity_unverified",
            "This account identity is not verified yet",
        )),
        Some("cli_auth_expired" | "auth_required") => Some((
            "account_login_required",
            "This account requires login before starting a turn",
        )),
        _ => None,
    }
}

pub fn is_requested_account_ready_on_db(
    db: &DeskDb,
    requested_provider: &str,
    requested_account: Option<&str>,
) -> Result<bool, DbError> {
    let norm_provider = normalize_provider_key(requested_provider);
    let Some(id) = requested_account.map(str::trim).filter(|s| !s.is_empty()) else {
        if norm_provider.is_empty() {
            return Ok(true);
        }
        if let Some(dir) = db.data_dir() {
            return Ok(
                crate::bot_account_gate::ensure_default_account_usable(dir, &norm_provider).is_ok(),
            );
        }
        return Ok(true);
    };
    if norm_provider.is_empty() {
        return Ok(false);
    }
    match crate::bot_account_gate::load_account_with_probe(db, db.data_dir(), id) {
        Ok(Some(account)) => {
            Ok(crate::bot_account_gate::usable_account(Some(&account), id, &norm_provider).is_ok())
        }
        Ok(None) => {
            let host_alias = is_host_login_alias(&norm_provider, id);
            if host_alias && let Some(dir) = db.data_dir() {
                return Ok(crate::bot_account_gate::ensure_default_account_usable(
                    dir,
                    &norm_provider,
                )
                .is_ok());
            }
            Ok(host_alias)
        }
        Err(crate::bot_account_gate::AccountGateError::Blocked(_)) => Ok(false),
        Err(crate::bot_account_gate::AccountGateError::Db(err)) => Err(err),
    }
}

pub fn session_account_auth_conflict_on_db(
    db: &DeskDb,
    requested_provider: &str,
    requested_account: Option<&str>,
) -> Option<(&'static str, &'static str)> {
    if crate::capability::misc::resolve_explicit_bool_setting(
        db.data_dir(),
        None,
        "/providers/multiAccountLogin",
    ) == Some(false)
    {
        return None;
    }
    let norm_provider = normalize_provider_key(requested_provider);
    if norm_provider.is_empty() {
        return None;
    }
    let trimmed = requested_account.map(str::trim).filter(|s| !s.is_empty());
    let (account, account_id) = match trimmed {
        None => {
            let dir = db.data_dir()?;
            let account =
                crate::bot_account_gate::load_default_account_with_probe(dir, &norm_provider)
                    .ok()?;
            let probe_id = crate::bot_account_gate::default_account_probe_id(&norm_provider);
            (account, probe_id)
        }
        Some(id) => match crate::bot_account_gate::load_account_with_probe(db, db.data_dir(), id) {
            Ok(Some(account)) => (account, id.to_string()),
            Ok(None) if is_host_login_alias(&norm_provider, id) => {
                let dir = db.data_dir()?;
                let account =
                    crate::bot_account_gate::load_default_account_with_probe(dir, &norm_provider)
                        .ok()?;
                let probe_id = crate::bot_account_gate::default_account_probe_id(&norm_provider);
                (account, probe_id)
            }
            Ok(None) | Err(_) => return None,
        },
    };
    classify_account_auth_conflict(&account, &account_id, &norm_provider)
}

pub const INSTALL_ORIGIN_UNKNOWN_CODE: &str = "install_origin_unknown";
pub const INSTALL_ORIGIN_UNKNOWN_MESSAGE: &str = "설치 출처를 확인할 수 없어 모델 허용 목록을 자동으로 채우지 않았습니다. 소유자가 `POST /api/settings/install-origin/recovery` 또는 `af-desk-host host confirm-install-origin --confirm`으로 확인 복구한 뒤 다시 시도하세요.";

pub fn install_origin_unknown_override(
    db: &DeskDb,
    data_dir: &Path,
    reason: PolicyDenyReason,
) -> Option<(&'static str, &'static str)> {
    if reason != PolicyDenyReason::ModelNotAllowed {
        return None;
    }
    if db.read_limit_resume_install_origin().ok()?
        != af_desk_db::settings::LimitResumeInstallOrigin::Unknown
    {
        return None;
    }
    let raw = af_desk_db::write::read_raw_settings_object_if_exists(data_dir).ok()?;
    let persisted = af_desk_db::settings::try_read_persisted_settings_json(data_dir).ok()?;
    af_desk_db::settings::validate_merged_settings(&persisted).ok()?;
    let allowlist_absent = raw
        .as_ref()
        .is_none_or(af_desk_db::settings::providers_allowlist_key_is_absent);
    allowlist_absent.then_some((INSTALL_ORIGIN_UNKNOWN_CODE, INSTALL_ORIGIN_UNKNOWN_MESSAGE))
}

pub fn stop_deny_db_error_for_account(
    db: &DeskDb,
    requested_provider: &str,
    requested_account: Option<&str>,
    reason: PolicyDenyReason,
) -> DbError {
    if reason == PolicyDenyReason::ModelNotAllowed
        && let Some(data_dir) = db.data_dir()
        && let Some((code, message)) = install_origin_unknown_override(db, data_dir, reason)
    {
        return DbError::Conflict {
            code,
            message: message.to_string(),
        };
    }
    if reason == PolicyDenyReason::AccountUnavailable
        && let Some((code, message)) =
            session_account_auth_conflict_on_db(db, requested_provider, requested_account)
    {
        return DbError::Conflict {
            code,
            message: message.to_string(),
        };
    }
    stop_deny_db_error(reason)
}

pub fn account_row_exists(db: &DeskDb, account_id: &str) -> bool {
    !matches!(
        db.get_provider_account(account_id),
        Err(af_desk_db::DbError::NotFound { .. })
    )
}

pub fn precheck_account<'a>(
    db: &DeskDb,
    provider: &str,
    account: Option<&'a str>,
) -> Option<&'a str> {
    precheck_account_with(|id| account_row_exists(db, id), provider, account)
}

pub fn precheck_account_with<'a>(
    is_stored: impl FnOnce(&str) -> bool,
    provider: &str,
    account: Option<&'a str>,
) -> Option<&'a str> {
    let provider = normalize_provider_key(provider);
    let names_host_login = account.is_some_and(|id| {
        id.strip_prefix("default:") == Some(provider.as_str())
            && crate::capability::Capability::for_direct_api_runtime(&provider).is_none()
            && !is_stored(id)
    });
    if names_host_login { None } else { account }
}

pub fn session_target_model_not_allowed(
    settings: &Value,
    provider: &str,
    model: Option<&str>,
    account: Option<&str>,
) -> bool {
    let input = build_model_resolution_input(settings, provider, model, account, true, Vec::new());
    matches!(
        af_protocol::policy::resolve_model(&input),
        Err(PolicyDenyReason::ModelNotAllowed)
    )
}

pub fn enforce_provider_policy(
    params: ProviderPolicyParams<'_>,
) -> Result<EnforcedProviderPolicy, PolicyDenyReason> {
    enforce_provider_policy_for_parent(params, false)
}

pub fn enforce_provider_policy_for_parent(
    params: ProviderPolicyParams<'_>,
    cross_parent_control: bool,
) -> Result<EnforcedProviderPolicy, PolicyDenyReason> {
    seed_provider_policy_logged(params.db, params.data_dir, "provider_policy");
    let mut accounts: Vec<Option<&str>> = vec![params.requested_account];
    accounts.extend(
        params
            .backup_accounts
            .iter()
            .map(|candidate| Some(candidate.account.as_str())),
    );
    let provider_contract = provider_contract_input_for_accounts_on_db(
        params.db,
        params.requested_provider,
        &accounts,
        cross_parent_control,
    );
    let account_ready = params.account_ready
        && is_requested_account_ready_on_db(
            params.db,
            params.requested_provider,
            params.requested_account,
        )
        .unwrap_or(false);
    enforce_provider_policy_with_stop(ProviderPolicyStopParams {
        provider_contract,
        stop: StopInput {
            host_mode: params.host_mode,
            estop: read_estop_fail_closed(params.db),
            scope_paused: params.scope_paused,
            project_paused: params.project_paused,
        },
        data_dir: params.data_dir,
        requested_provider: params.requested_provider,
        requested_model: params.requested_model,
        requested_account: params.requested_account,
        account_ready,
        backup_accounts: params.backup_accounts,
        write_targets: params.write_targets,
        autonomy: params.autonomy,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AfStartAutonomy {
    pub requested: AutonomyLevel,
    pub attended: bool,
}

impl Default for AfStartAutonomy {
    fn default() -> Self {
        Self {
            requested: AutonomyLevel::WorkspaceAuto,
            attended: true,
        }
    }
}

pub struct AfStartPolicyParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub explicit_provider: Option<&'a str>,
    pub explicit_model: Option<&'a str>,
    pub write_target: Option<&'a Path>,
    pub autonomy: AfStartAutonomy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfStartPolicyOutcome {
    pub resolved_model: Option<ResolvedModel>,
    pub effective_autonomy: AutonomyLevel,
    pub interactive_cause: &'static str,
}

pub fn enforce_af_start_policy_with_autonomy(
    stop: StopInput,
    data_dir: &Path,
    explicit_provider: Option<&str>,
    explicit_model: Option<&str>,
    write_target: Option<&Path>,
    autonomy: AfStartAutonomy,
) -> Result<AfStartPolicyOutcome, PolicyDenyReason> {
    let (settings, settings_readable, owner_cap, unattended_cap, persisted_read_only) =
        read_af_start_settings_and_caps(data_dir);
    let disabled = read_disabled_providers(data_dir);
    let norm_provider = non_empty_trimmed(explicit_provider)
        .map(normalize_provider_key)
        .filter(|p| !p.is_empty());
    let clean_model = normalize_requested_model(explicit_model);
    let model = match (norm_provider.as_deref(), clean_model.as_deref()) {
        (Some(prov), Some(model_str)) => Some(build_model_resolution_input(
            &settings,
            prov,
            Some(model_str),
            None,
            true,
            Vec::new(),
        )),
        _ => None,
    };
    let write_targets = WriteTargetsInput::from_option(write_target);
    let protected_paths = build_protected_path_input(data_dir, &write_targets);
    let input = PolicyInput {
        stop,
        disabled_providers: disabled,
        target: PolicyModelTarget::AfPinned {
            provider: norm_provider,
            model,
        },
        protected_paths,
        autonomy: AutonomyInput {
            requested: autonomy.requested,
            owner_cap,
            unattended_cap,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: autonomy.attended,
            is_blackbox: false,
        },
        provider_contract: Default::default(),
    };
    match effective_policy(&input) {
        PolicyDecision::Allow {
            resolved_model,
            autonomy,
            ..
        } => {
            if persisted_read_only {
                Err(PolicyDenyReason::OwnerAutonomyCapReadOnly)
            } else {
                let interactive_cause = compute_af_start_interactive_cause(
                    settings_readable,
                    input.autonomy.requested,
                    owner_cap,
                    unattended_cap,
                    input.autonomy.attended,
                );
                Ok(AfStartPolicyOutcome {
                    resolved_model,
                    effective_autonomy: autonomy,
                    interactive_cause,
                })
            }
        }
        PolicyDecision::Deny(reason) => Err(reason),
    }
}

pub fn enforce_af_start_policy(
    params: AfStartPolicyParams<'_>,
) -> Result<AfStartPolicyOutcome, PolicyDenyReason> {
    seed_provider_policy_logged(params.db, params.data_dir, "af_start_policy");
    enforce_af_start_policy_with_autonomy(
        StopInput {
            host_mode: params.host_mode,
            estop: read_estop_fail_closed(params.db),
            scope_paused: params.scope_paused,
            project_paused: params.project_paused,
        },
        params.data_dir,
        params.explicit_provider,
        params.explicit_model,
        params.write_target,
        params.autonomy,
    )
}

pub fn stop_deny_db_error(reason: PolicyDenyReason) -> DbError {
    match reason {
        _ if reason.http_status() == Some(403) => DbError::Forbidden {
            code: reason.as_str(),
            message: stop_deny_message(reason).to_string(),
        },
        _ => DbError::Conflict {
            code: reason.as_str(),
            message: stop_deny_message(reason).to_string(),
        },
    }
}

pub const ESTOP_TURN_FLUSH_GRACE: std::time::Duration = std::time::Duration::from_millis(600);
pub const ESTOP_TURN_EXIT_BUDGET_MAX: std::time::Duration = std::time::Duration::from_secs(5);

pub fn estop_turn_exit_budget(cancel_timeout: std::time::Duration) -> std::time::Duration {
    cancel_timeout
        .saturating_add(ESTOP_TURN_FLUSH_GRACE)
        .min(ESTOP_TURN_EXIT_BUDGET_MAX)
}

pub async fn await_cancelled_turn_exits(
    waiters: Vec<(String, tokio::sync::oneshot::Receiver<()>)>,
    budget: std::time::Duration,
) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + budget;
    let mut unfinished = Vec::new();
    for (sid, done_rx) in waiters {
        if tokio::time::timeout_at(deadline, done_rx).await.is_err() {
            unfinished.push(sid);
        }
    }
    unfinished
}

pub(crate) trait GlobalHoldSync {
    fn sync_global_hold(&self, db: &Arc<DeskDb>) -> impl Future<Output = ()> + Send;
}

pub async fn activate_estop_and_sweep(
    db: &Arc<DeskDb>,
    state: &crate::session_state::SessionRuntimeState,
    realtime: &Arc<crate::event_hub::Batch4State>,
) -> Result<Value, DbError> {
    let (res, expired_tool_approval_ids) =
        crate::http_primitives::run_db(db, |d| d.set_estop_with_expired_approvals(true)).await?;
    for aid in &expired_tool_approval_ids {
        state.tool_approvals.notify_decided(aid);
    }
    state.notify_estop_sweep();
    crate::completion_checks::abort_running_checks_if_stopped(db, state).await;
    let (cancelled_session_ids, done_waiters) =
        crate::session_runner::cancel_non_af_active_turns_on_estop(state);
    crate::bot_chat_runner::cancel_all_active_bot_turns(&state.bot);
    state.bot.cancel_all_active_room_runs();
    realtime.computer_use.terminate_all_helpers().await;
    state
        .env
        .provider_update
        .terminate_all_active_updates_for_estop()
        .await;
    let exit_budget = estop_turn_exit_budget(crate::session_runner::cancel_timeout_duration());
    for sid in await_cancelled_turn_exits(done_waiters, exit_budget).await {
        eprintln!(
            "policy_shadow: estop sweep interrupts session {sid} before its cancelled turn exited within {exit_budget:?}"
        );
    }

    state.sync_global_hold(db).await;

    let sweep_result = crate::http_primitives::run_db(db, move |d| {
        let mut first_err = None;
        let mut touched_ids = Vec::new();
        let mut cleared_wakes: Vec<(String, Vec<String>)> = Vec::new();
        let mut open_ids = d.list_non_af_sessions_with_open_turns()?;
        for cid in &cancelled_session_ids {
            if !open_ids.contains(cid) {
                open_ids.push(cid.clone());
            }
        }
        for id in open_ids {
            if let Ok(sess) = d.get_session(&id)
                && sess.is_af_bound()
            {
                continue;
            }
            let non_held_turn_ids = match d.list_non_held_queued_turn_ids(&id) {
                Ok(ids) => Some(ids),
                Err(err) => {
                    first_err.get_or_insert(err);
                    None
                }
            };
            touched_ids.push(id.clone());
            match d.append_session_turn_message(
                &id,
                "interrupt",
                &json!({
                    "reason": "estop_active",
                    "message": "Nara emergency stop is active"
                }),
                TurnOrigin::Host,
            ) {
                Ok(_) => {
                    if let Some(ids) = non_held_turn_ids {
                        cleared_wakes.push((id, ids));
                    }
                }
                Err(DbError::Conflict {
                    code: "role_session_archived" | "session_archived",
                    ..
                })
                | Err(DbError::NotFound { .. }) => {}
                Err(err) => {
                    first_err.get_or_insert(err);
                }
            }
        }
        for id in &touched_ids {
            clear_queued_turn_provenance_db(d, id);
        }
        if let Err(err) = d.cancel_active_automation_runs_for_estop() {
            first_err.get_or_insert(err);
        }
        first_err.map_or(Ok(cleared_wakes), Err)
    })
    .await;

    if let Ok(ref cleared_wakes) = sweep_result {
        for (id, turn_ids) in cleared_wakes {
            for turn_id in turn_ids {
                state.take_queued_turn_wake(id, turn_id);
            }
        }
    }
    crate::event_hub::sync_db_events_and_notify(db, realtime).await;
    sweep_result?;
    Ok(res)
}

#[cfg(any(test, feature = "test-support"))]
pub mod login_guard_consts {
    pub const CANARY: &str = "login-canary";

    pub const DENIED_LOGIN_PATHS: &[&str] = &[
        ".claude/settings.json",
        ".claude/.credentials.json",
        ".codex/config.toml",
        ".codex/auth.json",
        ".gemini/oauth_creds.json",
        ".gemini/antigravity-cli/settings.json",
        ".gemini/antigravity-cli/oauth_creds.json",
        ".config/agy/token",
        ".agy/token",
        ".synthetic/profile/token",
        ".synthetic/synthetic-login.json",
        ".synthetic-store/token",
        ".synthetic-store/synthetic-store.json",
        ".config/synthetic/token",
    ];

    pub const ALLOWED_PATHS: &[&str] = &[
        ".claude-notes/a.md",
        ".codex-notes/a.md",
        ".gemini/GEMINI.md",
        ".gemini/config/skills/a/SKILL.md",
        ".gemini-notes/a.md",
        ".config/agy-notes/a.md",
        ".config/other/a.md",
        ".agy-notes/a.md",
        ".synthetic-notes/a.md",
        ".synthetic-store-notes/a.md",
        ".config/synthetic-notes/a.md",
    ];
}

#[cfg(test)]
mod login_guard_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unstored_default_login_id_of_its_own_provider_is_checked_as_the_default_entry() {
        let allowing = |entries: &[(&str, &str, &str)]| {
            let entries: Vec<_> = entries
                .iter()
                .map(|(provider, model, account)| {
                    serde_json::json!({
                        "provider": provider, "model": model, "account": account
                    })
                })
                .collect();
            serde_json::json!({ "providers": { "allowlist": entries } })
        };
        for (provider, other) in [("claude", "codex"), ("codex", "agy"), ("agy", "claude")] {
            let own = format!("default:{provider}");
            let foreign = format!("default:{other}");
            assert_eq!(
                super::precheck_account_with(|_| false, provider, Some(&own)),
                None
            );
            assert_eq!(
                super::precheck_account_with(|_| false, provider, Some("default")),
                Some("default")
            );
            assert_eq!(
                super::precheck_account_with(|_| true, provider, Some(&own)),
                Some(own.as_str())
            );
            assert_eq!(
                super::precheck_account_with(|_| false, provider, Some(&foreign)),
                Some(foreign.as_str())
            );
            assert_eq!(
                super::precheck_account_with(|_| false, provider, Some("acc-a")),
                Some("acc-a")
            );
            assert_eq!(
                super::precheck_account_with(|_| false, provider, None),
                None
            );

            let denied = |settings: &serde_json::Value, model: &str, stored: bool| {
                super::session_target_model_not_allowed(
                    settings,
                    provider,
                    Some(model),
                    super::precheck_account_with(|_| stored, provider, Some(&own)),
                )
            };
            let one_model = allowing(&[(provider, "opus", "default")]);
            assert!(!denied(&one_model, "opus", false), "{provider}");
            assert!(denied(&one_model, "sonnet", false), "{provider}");
            assert!(denied(&one_model, "opus", true), "{provider}");
            let no_default_entry =
                allowing(&[(provider, "opus", "acc-a"), (other, "opus", "default")]);
            assert!(denied(&no_default_entry, "opus", false), "{provider}");
        }
        for direct in [
            "anthropic-messages",
            "openai-responses",
            "google-generate-content",
        ] {
            let own = format!("default:{direct}");
            assert_eq!(
                super::precheck_account_with(|_| false, direct, Some(&own)),
                Some(own.as_str())
            );
        }
    }

    #[test]
    fn claimed_parent_differs_only_when_body_names_another_parent() {
        assert!(!super::claimed_parent_differs(None, Some("p1")));
        assert!(!super::claimed_parent_differs(Some(" "), None));
        assert!(!super::claimed_parent_differs(Some("p1"), Some(" p1 ")));
        assert!(super::claimed_parent_differs(Some("p2"), Some("p1")));
        assert!(super::claimed_parent_differs(Some("p2"), None));
    }

    #[test]
    fn encoded_narrowing_keeps_the_narrower_previous_turn_and_skips_undecodable_records() {
        let owner = TurnProvenance {
            grant: ElevationGrant::Owner,
            attended: true,
        };
        let mobile = TurnProvenance {
            grant: ElevationGrant::MobileStandard,
            attended: true,
        };
        assert_eq!(
            narrow_encoded_turn_provenance(&mobile.encode(), owner),
            Some(mobile.encode())
        );
        assert_eq!(
            narrow_encoded_turn_provenance(&owner.encode(), mobile),
            Some(mobile.encode())
        );
        assert_eq!(narrow_encoded_turn_provenance("garbage", mobile), None);
        assert_eq!(
            last_turn_provenance_key("s-1"),
            format!("{LAST_TURN_PROVENANCE_PREFIX}s-1")
        );
    }

    #[test]
    fn narrowing_preserves_the_source_of_equal_non_owner_grants() {
        let non_owners = [
            ElevationGrant::Absent,
            ElevationGrant::RequestBody,
            ElevationGrant::MobileStandard,
            ElevationGrant::BotOrSessionToken,
        ];
        for previous in non_owners {
            for current in non_owners {
                assert_eq!(narrow_elevation_grant(previous, current), previous);
            }
            assert_eq!(
                narrow_elevation_grant(previous, ElevationGrant::Owner),
                previous
            );
            assert_eq!(
                narrow_elevation_grant(ElevationGrant::Owner, previous),
                previous
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn estop_sweep_waits_for_a_cancelled_turn_that_exits_within_its_cancel_timeout() {
        let cancel_timeout = std::time::Duration::from_millis(1500);
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let exited_task = Arc::clone(&exited);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1400)).await;
            exited_task.store(true, std::sync::atomic::Ordering::SeqCst);
            drop(done_tx);
        });
        let unfinished = await_cancelled_turn_exits(
            vec![("s-slow".to_string(), done_rx)],
            estop_turn_exit_budget(cancel_timeout),
        )
        .await;
        assert!(unfinished.is_empty(), "{unfinished:?}");
        assert!(exited.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test(start_paused = true)]
    async fn estop_sweep_reports_a_cancelled_turn_that_never_exits_after_the_budget() {
        let budget = estop_turn_exit_budget(std::time::Duration::from_millis(50));
        assert_eq!(
            budget,
            std::time::Duration::from_millis(50) + ESTOP_TURN_FLUSH_GRACE
        );
        assert_eq!(
            estop_turn_exit_budget(std::time::Duration::from_secs(30)),
            ESTOP_TURN_EXIT_BUDGET_MAX
        );
        let (_held_tx, stuck_rx) = tokio::sync::oneshot::channel::<()>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        drop(done_tx);
        let started = tokio::time::Instant::now();
        let unfinished = await_cancelled_turn_exits(
            vec![
                ("s-done".to_string(), done_rx),
                ("s-stuck".to_string(), stuck_rx),
            ],
            budget,
        )
        .await;
        let waited = started.elapsed();
        assert_eq!(unfinished, vec!["s-stuck".to_string()]);
        assert!(waited >= budget, "{waited:?}");
        assert!(
            waited < budget + std::time::Duration::from_millis(500),
            "{waited:?}"
        );
    }

    #[test]
    fn derived_sessions_created_by_bot_or_session_actors_record_unattended_provenance() {
        for actor in ["bot:bot-derived", "session:s-derived"] {
            let recorded = derived_turn_provenance(
                TurnProvenance::for_actor(actor),
                ElevationGrant::Owner,
                true,
            );
            assert!(
                recorded.encode().ends_with(":0"),
                "{actor} must record an unattended derived turn: {}",
                recorded.encode()
            );
        }
        let owner = derived_turn_provenance(
            TurnProvenance::for_actor("desktop_owner:local-human"),
            ElevationGrant::Owner,
            true,
        );
        assert_eq!(owner.encode(), "owner:1");
        let unattended_body = derived_turn_provenance(
            TurnProvenance::for_actor("desktop_owner:local-human"),
            ElevationGrant::Owner,
            false,
        );
        assert_eq!(unattended_body.encode(), "owner:0");
    }

    #[test]
    fn room_turn_grant_flags_key_queue_and_steer_by_room_and_narrow_the_steer_grant() {
        let flags = room_turn_grant_flags("room-1", ElevationGrant::MobileStandard);
        assert_eq!(
            flags.queue_key_prefix,
            format!("{ROOM_QUEUE_GRANT_PREFIX}room-1:")
        );
        assert_eq!(flags.queue_value, "mobile_standard");
        assert_eq!(flags.steer_key, format!("{ROOM_STEER_GRANT_PREFIX}room-1"));
        assert_eq!((flags.steer_value)(None), "mobile_standard");
        assert_eq!((flags.steer_value)(Some("owner")), "mobile_standard");
        assert_eq!(
            narrow_encoded_room_steer_grant(Some("mobile_standard"), ElevationGrant::Owner),
            "mobile_standard"
        );
        assert_eq!(
            narrow_encoded_room_steer_grant(Some("garbage"), ElevationGrant::Owner),
            "absent"
        );
        assert_eq!(
            narrow_encoded_room_steer_grant(None, ElevationGrant::Owner),
            "owner"
        );
    }

    fn temp_db() -> (tempfile_dir::TempDir, DeskDb) {
        let dir = tempfile_dir::TempDir::new("policy-shadow");
        let db = DeskDb::open(&dir.path.join("agentflow.db"), None).expect("open db");
        (dir, db)
    }

    #[test]
    fn account_belongs_to_other_provider_checks_registered_and_unseen_providers() {
        let dir = tempfile_dir::TempDir::new("other-provider-check");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.path.join("agentflow.db"), Some(&migrations)).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
                  profile_dir, created_at, updated_at, archived_at) \
                 VALUES ('acc-codex', 'codex', 'Codex', 'subscription_cli', 1, 'host_default', \
                         NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL)",
                [],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
                  profile_dir, created_at, updated_at, archived_at) \
                 VALUES ('acc-acme-off', 'acme-local', 'Acme', 'local_none', 0, 'host_default', \
                         NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL)",
                [],
            )?;
            Ok(())
        })
        .expect("seed accounts");

        assert!(super::account_belongs_to_other_provider_on_db(
            &db,
            "claude",
            Some("acc-codex")
        ));
        assert!(super::account_belongs_to_other_provider_on_db(
            &db,
            "acme-local",
            Some("acc-codex")
        ));
        assert!(!super::account_belongs_to_other_provider_on_db(
            &db,
            "acme-local",
            Some("acc-acme-off")
        ));
        assert!(!super::account_belongs_to_other_provider_on_db(
            &db,
            "acme-local",
            Some("acc-deleted")
        ));
        assert!(!super::account_belongs_to_other_provider_on_db(
            &db,
            "claude",
            Some("default")
        ));
        assert!(
            super::provider_contract_input_on_db(&db, "acme-local", Some("acc-codex"))
                .forwards_credentials
        );
        assert!(
            !super::provider_contract_input_on_db(&db, "acme-local", Some("acc-acme-off"))
                .forwards_credentials
        );

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
                  profile_dir, created_at, updated_at, archived_at) \
                 VALUES ('default', 'codex', 'Default Codex', 'subscription_cli', 0, 'host_default', \
                         NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL)",
                [],
            )?;
            Ok(())
        })
        .expect("seed stored default account");
        assert!(super::account_belongs_to_other_provider_on_db(
            &db,
            "claude",
            Some("default")
        ));
        assert!(
            super::provider_contract_input_on_db(&db, "claude", Some("default"))
                .forwards_credentials
        );
        assert!(
            !super::is_requested_account_ready_on_db(&db, "codex", Some("default"))
                .expect("stored disabled default")
        );
        assert!(
            !super::is_requested_account_ready_on_db(&db, "claude", Some("default"))
                .expect("stored foreign default")
        );
        assert!(
            super::is_requested_account_ready_on_db(&db, "claude", Some("default:claude"))
                .expect("unstored host login alias ignores stored default row")
        );
        assert!(
            !super::account_belongs_to_other_provider_on_db(&db, "claude", None),
            "implicit None ignores stored default row"
        );

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
                  profile_dir, created_at, updated_at, archived_at) \
                 VALUES ('__default_account__', 'codex', 'Sentinel Codex', 'subscription_cli', 0, 'host_default', \
                         NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL)",
                [],
            )?;
            Ok(())
        })
        .expect("seed stored sentinel account");
        assert!(super::account_belongs_to_other_provider_on_db(
            &db,
            "claude",
            Some(super::IMPLICIT_DEFAULT_ACCOUNT)
        ));
        assert!(
            super::provider_contract_input_on_db(
                &db,
                "claude",
                Some(super::IMPLICIT_DEFAULT_ACCOUNT)
            )
            .forwards_credentials
        );
        assert!(
            !super::is_requested_account_ready_on_db(
                &db,
                "codex",
                Some(super::IMPLICIT_DEFAULT_ACCOUNT)
            )
            .expect("stored disabled sentinel")
        );
        assert!(
            !super::is_requested_account_ready_on_db(
                &db,
                "claude",
                Some(super::IMPLICIT_DEFAULT_ACCOUNT)
            )
            .expect("stored foreign sentinel")
        );
    }

    #[test]
    fn session_account_auth_conflict_distinguishes_login_mismatch_and_unavailable() {
        let dir = tempfile_dir::TempDir::new("auth-conflict");
        let db_path = dir.path.join("agentflow.db");
        let db = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (id, enabled) in [
            ("acc-login", true),
            ("acc-mismatch", true),
            ("acc-unsupported", true),
            ("acc-iso-unsupported", true),
            ("acc-disabled", false),
            ("acc-archived", true),
            ("acc-billing", true),
            ("acc-stale", true),
        ] {
            db.create_provider_account(&json!({
                "id": id,
                "providerKind": "claude",
                "label": id,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "enabled": enabled,
            }))
            .expect("create account");
        }
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE provider_accounts SET archived_at = '2026-12-30T00:00:00Z' WHERE id = 'acc-archived'",
                [],
            )?;
            Ok(())
        })
        .expect("archive account");
        let probes = json!({
            "acc-login": {
                "authState": "needs_login",
                "verificationState": "needs_login",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "cli_auth_expired",
            },
            "acc-mismatch": {
                "authState": "error",
                "verificationState": "unverified",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "account_org_mismatch",
            },
            "acc-unsupported": {
                "authState": "needs_login",
                "verificationState": "unsupported",
                "isolationStatus": "unsupported",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "cli_auth_expired",
            },
            "acc-iso-unsupported": {
                "authState": "needs_login",
                "verificationState": "needs_login",
                "isolationStatus": "unsupported",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "cli_auth_expired",
            },
            "acc-disabled": {
                "authState": "needs_login",
                "verificationState": "needs_login",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "cli_auth_expired",
            },
            "acc-archived": {
                "authState": "error",
                "verificationState": "unverified",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "account_org_mismatch",
            },
            "acc-billing": {
                "authState": "error",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 1,
                "failureClass": "billing_inactive",
            },
            "acc-stale": {
                "authState": "needs_login",
                "verificationState": "needs_login",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 0,
                "failureClass": "cli_auth_expired",
            },
            "default:claude": {
                "authState": "needs_login",
                "verificationState": "needs_login",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 0,
                "failureClass": "cli_auth_expired",
            },
            "default:codex": {
                "authState": "error",
                "verificationState": "unverified",
                "lastCheckedAt": "2026-12-30T00:00:00Z",
                "authGeneration": 0,
                "failureClass": "account_org_mismatch",
            },
        });
        std::fs::write(
            dir.path.join("provider-account-probes.json"),
            serde_json::to_vec(&probes).expect("encode probes"),
        )
        .expect("write probes");

        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "claude", Some("acc-login"))
                .map(|(code, _)| code),
            Some("account_login_required")
        );
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "claude", Some("acc-mismatch"))
                .map(|(code, _)| code),
            Some("account_identity_unverified")
        );
        for id in ["acc-unsupported", "acc-iso-unsupported"] {
            assert_eq!(
                super::session_account_auth_conflict_on_db(&db, "claude", Some(id))
                    .map(|(code, _)| code),
                Some("account_multi_login_unsupported"),
                "id={id}"
            );
        }
        for id in [None, Some("default"), Some("default:claude")] {
            assert_eq!(
                super::session_account_auth_conflict_on_db(&db, "claude", id).map(|(code, _)| code),
                Some("account_login_required"),
                "host alias={id:?}"
            );
        }
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "codex", None).map(|(code, _)| code),
            Some("account_identity_unverified")
        );
        for id in ["acc-disabled", "acc-archived", "acc-billing", "acc-stale"] {
            assert_eq!(
                super::session_account_auth_conflict_on_db(&db, "claude", Some(id)),
                None,
                "id={id}"
            );
        }
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "claude", Some("acc-missing")),
            None
        );
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "codex", Some("acc-login")),
            None
        );

        std::fs::write(
            dir.path.join("settings.json"),
            serde_json::to_vec(&json!({ "providers": { "multiAccountLogin": false } }))
                .expect("encode settings"),
        )
        .expect("write settings");
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "claude", Some("acc-login")),
            None
        );
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "claude", Some("acc-unsupported")),
            None
        );
        assert_eq!(
            super::session_account_auth_conflict_on_db(&db, "claude", None),
            None
        );
        let _ = db.close();
    }

    mod tempfile_dir {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(1);

        pub struct TempDir {
            pub path: PathBuf,
        }

        impl TempDir {
            pub fn new(label: &str) -> Self {
                let n = SEQ.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "af-policy-shadow-test-{label}-{}-{n}",
                    std::process::id()
                ));
                std::fs::create_dir_all(&path).expect("create temp dir");
                Self { path }
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    #[test]
    fn records_mismatch_event_on_estop_and_stays_silent_when_matching() {
        let (dir, db) = temp_db();
        let actual_start = ActualExecution {
            will_start: true,
            deny_reason: None,
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            account: None,
            autonomy: Some(AutonomyLevel::Supervised),
            ask: Some(ApprovalAskPolicy::Owner),
        };
        let ok_diff = evaluate_provider_site_shadow(ProviderShadowParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            site: "session_turn",
            session_id: None,
            ctx: ShadowContext::default(),
            scope_paused: false,
            project_paused: false,
            requested_provider: "claude",
            requested_model: Some("claude-sonnet-4-6"),
            requested_account: None,
            account_ready: true,
            backup_accounts: Vec::new(),
            write_target: None,
            requested_autonomy: AutonomyLevel::Supervised,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
            actual: actual_start.clone(),
        })
        .expect("shadow diff");
        assert!(ok_diff.mismatches.is_empty());
        let events = db.list_events_after(0, 100).expect("list events");
        assert!(
            events
                .iter()
                .all(|e| e.event_type != POLICY_SHADOW_MISMATCH_EVENT_TYPE)
        );

        db.set_estop(true).expect("set estop");
        let bad_diff = evaluate_provider_site_shadow(ProviderShadowParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            site: "automation_run",
            session_id: None,
            ctx: ShadowContext {
                reference_id: Some("auto-1".to_string()),
                ..Default::default()
            },
            scope_paused: false,
            project_paused: false,
            requested_provider: "claude",
            requested_model: Some("claude-sonnet-4-6"),
            requested_account: None,
            account_ready: true,
            backup_accounts: Vec::new(),
            write_target: None,
            requested_autonomy: AutonomyLevel::Supervised,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Absent,
            attended: false,
            is_blackbox: false,
            actual: actual_start,
        })
        .expect("shadow diff under estop");
        assert_eq!(bad_diff.mismatches, vec!["policy_deny_but_actual_start"]);
        let events_after = db.list_events_after(0, 100).expect("list events");
        let shadow_events: Vec<_> = events_after
            .iter()
            .filter(|e| e.event_type == POLICY_SHADOW_MISMATCH_EVENT_TYPE)
            .collect();
        assert_eq!(shadow_events.len(), 1);
        assert_eq!(
            shadow_events[0].payload.get("policyDenyReason"),
            Some(&json!("estop_active"))
        );
        assert_eq!(
            shadow_events[0].payload.get("site"),
            Some(&json!("automation_run"))
        );
    }

    #[test]
    fn run_shadow_guarded_swallows_panics() {
        run_shadow_guarded("panic_test", || {
            panic!("simulated shadow bug");
        });
    }

    #[cfg(unix)]
    #[test]
    fn protected_path_shadow_follows_dangling_symlink_into_git_dir() {
        use std::os::unix::fs::symlink;

        let (dir, db) = temp_db();
        let link_path = dir.path.join("benign-link.txt");
        let dangling_git_target = dir.path.join(".git").join("config");
        symlink(&dangling_git_target, &link_path).expect("create dangling symlink");

        let diff = evaluate_protected_path_shadow(
            &db,
            &dir.path,
            "agent_config_write",
            ShadowContext::default(),
            &link_path,
            true,
        )
        .expect("protected path shadow diff");
        assert_eq!(
            diff.decision,
            PolicyDecision::Deny(PolicyDenyReason::ProtectedPath)
        );
        assert_eq!(diff.mismatches, vec!["policy_deny_but_actual_start"]);
    }

    #[test]
    fn enforce_stop_run_db_result_preserves_state_unavailable_without_misreporting_estop() {
        let err = enforce_stop_run_db_result(Err(DbError::Io(std::io::Error::other(
            "blocking pool panic",
        ))))
        .expect_err("must fail closed");
        assert!(matches!(err, StopEnforceError::StateUnavailable(_)));
        assert_eq!(
            err.code("estop_state_unavailable"),
            "estop_state_unavailable"
        );
        assert_ne!(err.code("internal_error"), "estop_active");
        let resp = err.http_response(None, true);
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn stop_state_unavailable_hides_raw_db_error_from_clients() {
        let raw = "sqlite error: disk I/O error at /private/agentflow.db";
        let err = enforce_stop_run_db_result(Err(DbError::Io(std::io::Error::other(raw))))
            .expect_err("must fail closed");
        assert_eq!(err.message(), STOP_STATE_UNAVAILABLE_MESSAGE);
        assert!(!err.message().contains("agentflow.db"));
        let resp = err.http_response(None, true);
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = http_body_util::BodyExt::collect(resp.into_body())
            .await
            .expect("collect body")
            .to_bytes();
        let parsed: Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(parsed["error"]["code"], "database_error");
        assert_eq!(parsed["error"]["message"], STOP_STATE_UNAVAILABLE_MESSAGE);
        assert!(!String::from_utf8_lossy(&body).contains("agentflow.db"));
    }

    #[test]
    fn protected_path_policy_blocks_dotdot_case_variants_and_credential_dirs() {
        let (dir, db) = temp_db();
        let repo = dir.path.join("repo");
        let fake_home = dir.path.join("home");
        std::fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        std::fs::create_dir_all(repo.join("a")).expect("mkdir a");
        std::fs::create_dir_all(fake_home.join(".claude")).expect("mkdir fake .claude");

        let home_str = fake_home.to_string_lossy().to_string();
        assert!(is_protected_path_for_policy(
            &repo.join("a/../.git/config"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &repo.join("nonexistent/../.git/config"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &repo.join(".GIT/config"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &repo.join(".Git/HEAD"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &repo.join(".Agent-Flow/ledger.jsonl"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &fake_home.join(".SSH/id_ed25519"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &fake_home.join(".AWS/credentials"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(is_protected_path_for_policy(
            &fake_home.join(".CLAUDE/settings.json"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(!is_protected_path_for_policy(
            &repo.join("src/main.rs"),
            &dir.path,
            Some(&home_str),
        ));
        assert!(!is_protected_path_for_policy(
            &repo.join(".gitignore"),
            &dir.path,
            Some(&home_str),
        ));

        let af_err = enforce_af_start_policy(AfStartPolicyParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            explicit_provider: None,
            explicit_model: None,
            write_target: Some(&repo.join("a/../.git")),
            autonomy: AfStartAutonomy::default(),
        })
        .expect_err("af start into a/../.git must be denied");
        assert_eq!(af_err, PolicyDenyReason::ProtectedPath);
        assert_eq!(af_err.http_status(), Some(403));

        let settings = read_settings_json(&dir.path);
        let prov_err = enforce_provider_policy(ProviderPolicyParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            requested_provider: "claude",
            requested_model: None,
            requested_account: None,
            account_ready: true,
            backup_accounts: Vec::new(),
            write_targets: WriteTargetsInput::from_paths(vec![repo.join(".GIT")]),
            autonomy: AutonomyInput {
                requested: AutonomyLevel::WorkspaceAuto,
                owner_cap: read_owner_cap_level(&settings),
                unattended_cap: read_unattended_cap_level(&settings),
                shape_cap: AutonomyLevel::Full,
                parent_cap: AutonomyLevel::Full,
                grant: ElevationGrant::Owner,
                attended: true,
                is_blackbox: false,
            },
        })
        .expect_err("provider execution targeting .GIT must be denied");
        assert_eq!(prov_err, PolicyDenyReason::ProtectedPath);
    }

    #[cfg(unix)]
    #[test]
    fn protected_path_policy_blocks_symlinks_into_git_and_symlink_loops() {
        use std::os::unix::fs::symlink;

        let (dir, db) = temp_db();
        let repo = dir.path.join("repo");
        std::fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        std::fs::write(repo.join(".git/config"), "[core]\n").expect("write .git/config");

        let dir_link = repo.join("git_dir_link");
        symlink(repo.join(".git"), &dir_link).expect("symlink dir to .git");
        let file_link = repo.join("git_file_link");
        symlink(repo.join(".git/config"), &file_link).expect("symlink file to .git/config");
        let loop_a = repo.join("loop_a");
        let loop_b = repo.join("loop_b");
        symlink(&loop_b, &loop_a).expect("symlink loop_a");
        symlink(&loop_a, &loop_b).expect("symlink loop_b");

        assert!(is_protected_path_for_policy(
            &dir_link.join("config"),
            &dir.path,
            None,
        ));
        assert!(is_protected_path_for_policy(&file_link, &dir.path, None));
        assert!(is_protected_path_for_policy(
            &loop_a.join("file"),
            &dir.path,
            None,
        ));

        let err = enforce_af_start_policy(AfStartPolicyParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            explicit_provider: None,
            explicit_model: None,
            write_target: Some(&dir_link),
            autonomy: AfStartAutonomy::default(),
        })
        .expect_err("af start into symlinked .git must be denied");
        assert_eq!(err, PolicyDenyReason::ProtectedPath);
    }

    #[test]
    fn af_start_policy_returns_clamped_autonomy_and_handles_corrupt_settings() {
        let (dir, db) = temp_db();
        let repo = dir.path.join("repo");
        std::fs::create_dir_all(&repo).expect("mkdir repo");
        let stop = StopInput {
            host_mode: HostMode::Normal,
            estop: false,
            scope_paused: false,
            project_paused: false,
        };
        std::fs::write(
            dir.path.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "supervised", "unattendedCap": "full" } })
                .to_string(),
        )
        .expect("write supervised settings");
        let out = enforce_af_start_policy_with_autonomy(
            stop,
            &dir.path,
            None,
            None,
            Some(&repo),
            AfStartAutonomy {
                requested: AutonomyLevel::Full,
                attended: true,
            },
        )
        .expect("supervised ownerCap allows start");
        assert_eq!(out.effective_autonomy, AutonomyLevel::Supervised);

        std::fs::write(
            dir.path.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full", "unattendedCap": "auto" } }).to_string(),
        )
        .expect("write unattended auto settings");
        let out = enforce_af_start_policy_with_autonomy(
            stop,
            &dir.path,
            None,
            None,
            Some(&repo),
            AfStartAutonomy {
                requested: AutonomyLevel::Full,
                attended: false,
            },
        )
        .expect("unattended auto allows start");
        assert_eq!(out.effective_autonomy, AutonomyLevel::WorkspaceAuto);

        std::fs::write(
            dir.path.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "read_only", "unattendedCap": "full" } }).to_string(),
        )
        .expect("write read_only settings");
        let err = enforce_af_start_policy(AfStartPolicyParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            explicit_provider: None,
            explicit_model: None,
            write_target: Some(&repo),
            autonomy: AfStartAutonomy {
                requested: AutonomyLevel::Full,
                attended: true,
            },
        })
        .expect_err("read_only ownerCap denies coding af start");
        assert_eq!(err, PolicyDenyReason::OwnerAutonomyCapReadOnly);
        assert_eq!(err.http_status(), Some(403));

        std::fs::write(dir.path.join("settings.json"), "{").expect("write corrupt settings");
        let corrupt = enforce_af_start_policy_with_autonomy(
            stop,
            &dir.path,
            None,
            None,
            Some(&repo),
            AfStartAutonomy {
                requested: AutonomyLevel::Full,
                attended: true,
            },
        )
        .expect("corrupt settings fails closed to supervised without denying");
        assert_eq!(corrupt.effective_autonomy, AutonomyLevel::Supervised);
    }

    #[test]
    fn record_af_start_cause_preserves_first_recorded_cause() {
        let (_dir, db) = temp_db();
        record_af_start_cause_db(&db, "req-retry", "owner_cap");
        record_af_start_cause_db(&db, "req-retry", "project_supervised");
        let (_, causes) = list_af_start_flags_db(&db, &["req-retry".to_string()]);
        assert_eq!(
            causes.get("req-retry").map(String::as_str),
            Some("owner_cap")
        );
    }

    #[test]
    fn db_project_read_error_fails_closed_as_protected_path_without_fs_fallback() {
        let (dir, db) = temp_db();
        let safe_repo = dir.path.join("safe-repo");
        std::fs::create_dir_all(&safe_repo).expect("mkdir safe repo");
        db.ensure_initial_provider_policy_seeded(&dir.path)
            .expect("seed allowlist");

        let autonomy = AutonomyInput {
            requested: AutonomyLevel::WorkspaceAuto,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Full,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        };

        db.with_conn(|conn| {
            conn.execute_batch("DROP TABLE projects;")?;
            Ok(())
        })
        .expect("drop projects table to force DB read error");

        let raw_res =
            resolve_write_targets_on_db(&db, Some("proj-any"), None, safe_repo.to_str(), &autonomy);
        assert!(raw_res.is_err(), "expected DB read error: {raw_res:?}");

        let write_targets = resolve_write_targets_input_on_db(
            &db,
            Some("proj-any"),
            None,
            safe_repo.to_str(),
            &autonomy,
        );
        assert_eq!(write_targets, WriteTargetsInput::FailClosed);

        let protected_input = build_protected_path_input(&dir.path, &write_targets);
        assert!(protected_input.resolution_failed);
        assert!(protected_input.resolved_write_targets.is_empty());

        let err = enforce_provider_policy(ProviderPolicyParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            requested_provider: "claude",
            requested_model: None,
            requested_account: None,
            account_ready: true,
            backup_accounts: Vec::new(),
            write_targets,
            autonomy,
        })
        .expect_err("DB read error during project path lookup must fail closed");
        assert_eq!(err, PolicyDenyReason::ProtectedPath);
        assert_eq!(err.http_status(), Some(403));
    }

    #[test]
    fn login_dirs_cover_every_provider_settings_dir_and_not_its_siblings() {
        let home = "/af-login-dirs-home";
        let login_dirs =
            collect_protected_login_dirs_with_home(Path::new("/af-login-dirs-data"), Some(home));
        let env_vars = registered_provider_home_env_vars();
        for descriptor in crate::providers::registered_descriptors() {
            let env_key = descriptor.account_env.profile_dir.env_var_name();
            assert_eq!(
                env_vars.iter().any(|(key, _)| *key == env_key),
                !env_key.is_empty(),
                "{} {env_key}: {env_vars:?}",
                descriptor.id
            );
            for file in descriptor.credential_files() {
                assert!(
                    af_protocol::policy::is_protected_write_target(
                        &format!("{home}/{file}"),
                        &login_dirs
                    ),
                    "{} {file}: {login_dirs:?}",
                    descriptor.id
                );
            }
            for dir in descriptor.private_home_dirs() {
                let root = format!("{home}/{dir}");
                let login = login_dirs
                    .iter()
                    .find(|login| **login == root || login.starts_with(&format!("{root}/")))
                    .unwrap_or_else(|| panic!("{} {root}: {login_dirs:?}", descriptor.id));
                assert!(af_protocol::policy::is_protected_write_target(
                    &format!("{login}/login"),
                    &login_dirs
                ));
                assert!(!af_protocol::policy::is_protected_write_target(
                    &format!("{root}-notes/login"),
                    &login_dirs
                ));
            }
        }
    }

    #[test]
    fn env_var_under_provider_settings_dir_does_not_suppress_provider_root_protection() {
        let home = "/af-login-dirs-env-home";
        let nested_profile = format!("{home}/.synthetic/profile-a");
        let nested_data = format!("{home}/.synthetic/nested-data");
        let login_dirs = LoginGuard::for_home_and_env(
            Path::new(&nested_data),
            Some(home),
            &[(&nested_profile, true)],
        )
        .into_dirs();
        let synthetic_root = format!("{home}/.synthetic");
        assert!(
            login_dirs.contains(&synthetic_root),
            "env var under settings dir must not suppress root: {login_dirs:?}"
        );
        assert!(af_protocol::policy::is_protected_write_target(
            &format!("{synthetic_root}/synthetic-login.json"),
            &login_dirs
        ));
        assert!(af_protocol::policy::is_protected_write_target(
            &format!("{synthetic_root}/profile-b/token"),
            &login_dirs
        ));
        assert!(!af_protocol::policy::is_protected_write_target(
            &format!("{synthetic_root}-notes/readme.md"),
            &login_dirs
        ));
        assert!(
            !login_dirs.contains(&format!("{home}/.gemini")),
            "base sub-granularity for .gemini/antigravity-cli must be preserved: {login_dirs:?}"
        );
        assert!(
            login_dirs.contains(&format!("{home}/.gemini/antigravity-cli")),
            "{login_dirs:?}"
        );
    }

    #[test]
    fn provider_home_env_vars_match_provider_descriptors() {
        let env_vars = registered_provider_home_env_vars();
        let actual: std::collections::BTreeMap<&str, bool> = env_vars.iter().copied().collect();
        assert_eq!(actual.len(), env_vars.len(), "{env_vars:?}");
        let expected = std::collections::BTreeMap::from([
            ("AGY_HOME", false),
            ("CLAUDE_CONFIG_DIR", true),
            ("CODEX_HOME", true),
            ("GROK_HOME", true),
            ("SYNTHETIC_HOME", false),
        ]);
        assert_eq!(actual, expected, "{env_vars:?}");

        let home = "/af-grok-home";
        let data_dir = Path::new("/af-grok-data");
        let ext_grok = "/af-grok-ext";
        let store_profile = "/af-synthetic-profile";
        let guard = LoginGuard::for_home_and_env(
            data_dir,
            Some(home),
            &[
                (ext_grok, actual["GROK_HOME"]),
                (store_profile, actual["SYNTHETIC_HOME"]),
            ],
        );
        assert!(
            guard
                .login_store_name_over(Path::new("/af-grok-home/.grok/auth.json"))
                .is_none()
        );
        assert!(
            guard
                .login_store_name_over(Path::new("/af-grok-ext/auth.json"))
                .is_none()
        );
        assert!(
            guard
                .login_store_name_over(Path::new("/af-synthetic-profile/token"))
                .is_some()
        );
        assert!(
            guard
                .login_store_name_over(Path::new("/af-grok-home/.agy/token"))
                .is_some()
        );

        let protected_dirs = guard.into_dirs();
        assert!(af_protocol::policy::is_protected_write_target(
            "/af-grok-ext/auth.json",
            &protected_dirs
        ));
        assert!(!af_protocol::policy::is_protected_write_target(
            "/af-grok-ext-notes/auth.json",
            &protected_dirs
        ));

        let acc_a = data_dir.join("profiles/grok-a");
        let acc_b = data_dir.join("profiles/grok-b");
        let turn_a = crate::providers::login_dirs::LoginDirs::for_turn(
            data_dir,
            &std::collections::BTreeMap::from([(
                "GROK_HOME".to_string(),
                acc_a.to_string_lossy().into_owned(),
            )]),
        );
        assert_eq!(turn_a.own(), std::slice::from_ref(&acc_a));
        assert!(!turn_a.blocks(&acc_a.join("auth.json")));
        assert!(turn_a.blocks(&data_dir.join("profiles/grok-a-notes/auth.json")));
        assert!(turn_a.blocks(&acc_b.join("auth.json")));
        assert!(turn_a.blocks(&data_dir.join("profiles/claude-a/.credentials.json")));
        assert!(!turn_a.blocks(&data_dir.join("profiles-notes/readme.md")));
    }

    #[test]
    fn is_unattended_session_on_db_fails_closed_on_db_read_error() {
        let (_dir, db) = temp_db();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": "/tmp",
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create attended session");

        assert!(
            !is_unattended_session_on_db(&db, &session),
            "normal attended session without automation_runs row must not be unattended"
        );

        db.with_conn(|conn| {
            conn.execute_batch("DROP TABLE automation_runs;")?;
            Ok(())
        })
        .expect("drop automation_runs table to force DB read error");

        let lookup_res = db.find_automation_id_for_session(&session.id);
        assert!(
            lookup_res.is_err(),
            "expected DB read error from find_automation_id_for_session: {lookup_res:?}"
        );
        assert!(
            is_unattended_session_on_db(&db, &session),
            "DB read error during automation_runs lookup must fail closed as unattended"
        );
    }

    fn create_stored_session(db: &DeskDb, body: &Value) -> SessionRecord {
        let provider = body["provider"].as_str().expect("provider");
        let mut input = body.clone();
        if crate::providers::SupportedProvider::from_id(provider).is_err() {
            input["provider"] = json!("claude");
        }
        let (session, _) = db
            .create_session(&input, af_desk_db::UsageInitiatorKind::Unknown)
            .expect("create session");
        db.with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![session.id, provider],
            )?)
        })
        .expect("store provider");
        db.get_session(&session.id).expect("read session")
    }

    #[test]
    fn a_new_chat_is_judged_by_the_origin_it_will_be_saved_with() {
        let (_dir, db) = temp_db();
        let settings = json!({});
        for provider in ["claude", "acme-local"] {
            for (origin, expected) in [
                (
                    json!({ "sessionId": "source", "kind": "review" }),
                    AutonomyLevel::ReadOnly,
                ),
                (
                    json!({ "session_id": "source", "kind": "side_chat" }),
                    AutonomyLevel::ReadOnly,
                ),
                (json!({ "kind": "review" }), AutonomyLevel::Full),
                (
                    json!({ "sessionId": " ", "kind": "side_chat" }),
                    AutonomyLevel::Full,
                ),
                (json!("source"), AutonomyLevel::Full),
            ] {
                let body = json!({
                    "provider": provider,
                    "role": "agent",
                    "cwd": "/tmp",
                    "autonomy": "full",
                    "forkedFrom": origin,
                });
                let (requested, _) = build_session_body_autonomy_input(
                    &db,
                    &settings,
                    &body,
                    "agent",
                    ElevationGrant::Owner,
                    None,
                );
                assert_eq!(
                    effective_autonomy(&requested).0,
                    expected,
                    "{provider} {origin}"
                );
                let saved = create_stored_session(&db, &body);
                assert_eq!(saved.provider, provider);
                assert_eq!(
                    evaluate_session_autonomy_on_db(&db, &settings, &saved, None, None).0,
                    expected,
                    "{provider} {origin}"
                );
            }
        }
    }

    #[test]
    fn only_a_review_or_side_chat_set_above_read_only_counts_as_a_raise() {
        let (_dir, db) = temp_db();
        let levels = ["read_only", "supervised", "auto", "full"];
        let providers = crate::providers::SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id())
            .chain(["acme-local"]);
        for provider in providers {
            for kind in ["review", "side_chat", "fork", "handoff"] {
                for saved in levels {
                    let chat = create_stored_session(
                        &db,
                        &json!({
                            "provider": provider,
                            "role": "agent",
                            "cwd": "/tmp",
                            "autonomy": saved,
                            "forkedFrom": { "sessionId": "source", "kind": kind },
                        }),
                    );
                    assert_eq!(chat.provider, provider);
                    assert_eq!(chat.autonomy, saved);
                    for requested in levels {
                        assert_eq!(
                            raises_read_only_chat(&chat, Some(requested)),
                            matches!(kind, "review" | "side_chat") && requested != "read_only",
                            "{provider} {kind} {saved} to {requested}"
                        );
                    }
                    assert!(!raises_read_only_chat(&chat, None));
                    assert!(!raises_read_only_chat(&chat, Some("not-a-level")));
                }
            }
        }
    }

    fn session_stored_as(db: &DeskDb, provider: &str, mut body: Value) -> SessionRecord {
        body["provider"] = json!(af_desk_db::KNOWN_PROVIDER_IDS[0]);
        let (created, _) = db
            .create_session(&body, af_desk_db::UsageInitiatorKind::Unknown)
            .expect("create session");
        db.with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                [created.id.as_str(), provider],
            )?)
        })
        .expect("store provider");
        let stored = db.get_session(&created.id).expect("read session");
        assert_eq!(stored.provider, provider);
        stored
    }

    #[test]
    fn a_fork_checks_and_stores_the_same_permission() {
        let (_dir, db) = temp_db();
        let settings = json!({});
        let providers = crate::providers::SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id())
            .chain(["acme-local"]);
        let actors = [
            ElevationGrant::Owner,
            ElevationGrant::MobileStandard,
            ElevationGrant::BotOrSessionToken,
        ];
        let mut different = Vec::new();
        for provider in providers {
            for saved in ["read_only", "supervised", "auto", "full"] {
                let source = session_stored_as(
                    &db,
                    provider,
                    json!({
                        "role": "agent",
                        "cwd": "/tmp",
                        "autonomy": saved,
                        "startMeta": { "autonomyExplicit": true },
                    }),
                );
                for mut body in [
                    json!({}),
                    json!({ "autonomy": "supervised" }),
                    json!({ "autonomy": "not-a-level" }),
                    json!({ "autonomy": "workspace_auto" }),
                ] {
                    if crate::providers::SupportedProvider::from_id(provider).is_err() {
                        body["provider"] = json!(af_desk_db::KNOWN_PROVIDER_IDS[0]);
                    }
                    let (fork, _) = db
                        .fork_session(&source.id, &body, af_desk_db::UsageInitiatorKind::Unknown)
                        .expect("fork");
                    assert_eq!(
                        db.get_session(&fork.id).expect("read fork").provider,
                        body["provider"].as_str().unwrap_or(provider)
                    );
                    let stored = AutonomyLevel::from_str_lossy(Some(&fork.autonomy));
                    for actor in actors {
                        let (input, _) = build_fork_session_autonomy_input(
                            &db, &settings, &source, &body, &body, "agent", actor,
                        );
                        if stored != Some(input.requested) {
                            different.push(format!(
                                "{provider} {saved} {body} {actor:?}: {:?} -> {stored:?}",
                                input.requested
                            ));
                        }
                    }
                }
            }
        }
        assert!(different.is_empty(), "{different:#?}");
    }

    #[test]
    fn only_the_owner_widens_who_approved_a_permission() {
        let (_dir, db) = temp_db();
        let settings = json!({});
        let providers = crate::providers::SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id())
            .chain(["acme-local"]);
        for provider in providers {
            for stored in ["absent", "mobile_standard", "bot_or_session_token"] {
                let chat = session_stored_as(
                    &db,
                    provider,
                    json!({
                        "role": "agent",
                        "cwd": "/tmp",
                        "autonomy": "full",
                        "startMeta": { "autonomyExplicit": true, "elevationGrant": stored },
                    }),
                );
                for actor in [
                    ElevationGrant::Absent,
                    ElevationGrant::RequestBody,
                    ElevationGrant::MobileStandard,
                    ElevationGrant::BotOrSessionToken,
                    ElevationGrant::Owner,
                ] {
                    let (input, grant) = build_session_patch_autonomy_input(
                        &db, &settings, &chat, "full", None, actor,
                    );
                    let is_owner = actor == ElevationGrant::Owner;
                    let label = format!("{provider} {stored} {actor:?}");
                    assert_eq!(grant == ElevationGrant::Owner, is_owner, "{label}");
                    assert_eq!(
                        effective_autonomy(&input).0 == AutonomyLevel::Full,
                        is_owner,
                        "{label}"
                    );
                }
            }
        }
    }

    #[test]
    fn review_and_side_chats_are_read_only_for_every_provider_and_saved_permission() {
        let (_dir, db) = temp_db();
        let settings = json!({});
        let open = |provider: &str, forked_from: Value, parent: Option<&str>| {
            create_stored_session(
                &db,
                &json!({
                    "provider": provider,
                    "role": "agent",
                    "cwd": "/tmp",
                    "autonomy": "full",
                    "parentSessionId": parent,
                    "forkedFrom": forked_from,
                }),
            )
        };
        let level = |session: &SessionRecord, grant: Option<ElevationGrant>| {
            let provenance = grant.map(|grant| TurnProvenance {
                grant,
                attended: true,
            });
            evaluate_session_autonomy_on_db(&db, &settings, session, None, provenance).0
        };
        let providers = crate::providers::SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id())
            .chain(["acme-local"]);
        for provider in providers {
            let source = open(provider, Value::Null, None);
            assert_eq!(source.autonomy, "full", "{provider}");
            assert_eq!(level(&source, None), AutonomyLevel::Full, "{provider}");
            assert_eq!(
                level(&source, Some(ElevationGrant::MobileStandard)),
                AutonomyLevel::Supervised,
                "{provider}"
            );
            for kind in ["review", "side_chat"] {
                let origin = json!({ "sessionId": source.id, "kind": kind });
                let chat = open(provider, origin.clone(), Some(&source.id));
                assert_eq!(chat.autonomy, "full", "{provider} {kind}");
                for grant in [
                    None,
                    Some(ElevationGrant::Owner),
                    Some(ElevationGrant::MobileStandard),
                ] {
                    assert_eq!(
                        level(&chat, grant),
                        AutonomyLevel::ReadOnly,
                        "{provider} {kind} {grant:?}"
                    );
                }
                let child = open(provider, Value::Null, Some(&chat.id));
                assert_eq!(
                    level(&child, None),
                    AutonomyLevel::ReadOnly,
                    "{provider} child of {kind}"
                );
                let (requested, _) = build_session_body_autonomy_input(
                    &db,
                    &settings,
                    &json!({ "provider": provider, "autonomy": "full", "forkedFrom": origin }),
                    "agent",
                    ElevationGrant::Owner,
                    None,
                );
                assert_eq!(
                    effective_autonomy(&requested).0,
                    AutonomyLevel::ReadOnly,
                    "{provider} new {kind}"
                );
                let fork = open(
                    provider,
                    json!({ "sessionId": chat.id, "kind": "fork" }),
                    Some(&chat.id),
                );
                assert_eq!(
                    level(&fork, None),
                    AutonomyLevel::Full,
                    "{provider} fork of {kind}"
                );
            }
        }
    }

    #[test]
    fn session_effective_autonomy_batch_matches_single_eval() {
        let dir =
            std::env::temp_dir().join(format!("af-eff-autonomy-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({
            "autonomy": { "ownerCap": "supervised" }
        });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&settings).unwrap(),
        )
        .unwrap();
        let (_db_dir, db) = temp_db();
        let parent = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let child = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "parentSessionId": parent.id,
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let read_only = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "planMode": true,
                "cwd": "/tmp"
            }),
        );
        let blackbox = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        db.with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE sessions SET start_meta = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![blackbox.id, r#"{"blackbox":true}"#],
            )?)
        })
        .unwrap();
        let blackbox = db.get_session(&blackbox.id).unwrap();
        let mut sessions = vec![
            parent.clone(),
            child.clone(),
            read_only.clone(),
            blackbox.clone(),
        ];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut sessions);
        for sess in &sessions {
            let (expected, _) = evaluate_session_autonomy_on_db(&db, &settings, sess, None, None);
            assert_eq!(sess.autonomy, "full");
            assert_eq!(sess.effective_autonomy.as_deref(), Some(expected.as_str()));
        }
        assert_eq!(
            sessions[0].effective_autonomy.as_deref(),
            Some("supervised")
        );
        assert_eq!(
            sessions[1].effective_autonomy.as_deref(),
            Some("supervised")
        );
        assert_eq!(sessions[2].effective_autonomy.as_deref(), Some("read_only"));
        assert_eq!(
            sessions[3].effective_autonomy.as_deref(),
            Some("supervised")
        );
        let full_settings = json!({
            "autonomy": { "ownerCap": "full" }
        });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&full_settings).unwrap(),
        )
        .unwrap();
        let mut bb_sessions = vec![blackbox.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut bb_sessions);
        assert_eq!(bb_sessions[0].effective_autonomy.as_deref(), Some("auto"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_settings_fails_closed_to_read_only_for_single_and_batch() {
        let dir =
            std::env::temp_dir().join(format!("af-eff-corrupt-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{not-valid-json").unwrap();
        let (_db_dir, db) = temp_db();
        let sess = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let mut single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut single);
        assert_eq!(single.effective_autonomy.as_deref(), Some("read_only"));

        let mut batch = vec![sess];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut batch);
        assert_eq!(batch[0].effective_autonomy.as_deref(), Some("read_only"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn running_turn_provenance_narrows_effective_autonomy_single_and_batch() {
        let dir = std::env::temp_dir().join(format!(
            "af-eff-running-turn-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({ "autonomy": { "ownerCap": "full" } });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&settings).unwrap(),
        )
        .unwrap();
        let (_db_dir, db) = temp_db();
        let sess = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let mut idle_sess = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut idle_sess);
        assert_eq!(idle_sess.effective_autonomy.as_deref(), Some("full"));

        let turn_owner = "turn-owner-1";
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'running', '2026-12-25T00:00:00Z')",
                af_desk_db::rusqlite::params![sess.id, turn_owner, sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        remember_turn_sender_db(
            &db,
            &sess.id,
            turn_owner,
            TurnProvenance {
                grant: ElevationGrant::Owner,
                attended: true,
            },
        );
        let mut owner_single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut owner_single);
        assert_eq!(owner_single.effective_autonomy.as_deref(), Some("full"));
        let mut owner_batch = vec![sess.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut owner_batch);
        assert_eq!(owner_batch[0].effective_autonomy.as_deref(), Some("full"));

        let turn_id = "turn-mobile-2";
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![sess.id, turn_owner],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'running', '2026-12-25T00:01:00Z')",
                af_desk_db::rusqlite::params![sess.id, turn_id, sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        remember_turn_sender_db(
            &db,
            &sess.id,
            turn_id,
            TurnProvenance {
                grant: ElevationGrant::MobileStandard,
                attended: true,
            },
        );
        let mut single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut single);
        assert_eq!(single.effective_autonomy.as_deref(), Some("supervised"));

        let mut batch = vec![sess.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut batch);
        assert_eq!(batch[0].effective_autonomy.as_deref(), Some("supervised"));

        let turn_fallback_owner = "turn-last-owner-3";
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![sess.id, turn_id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'running', '2026-12-25T00:02:00Z')",
                af_desk_db::rusqlite::params![sess.id, turn_fallback_owner, sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        record_last_turn_provenance_db(
            &db,
            &sess.id,
            TurnProvenance {
                grant: ElevationGrant::Owner,
                attended: true,
            },
        )
        .unwrap();
        let mut fallback_owner_single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut fallback_owner_single);
        assert_eq!(
            fallback_owner_single.effective_autonomy.as_deref(),
            Some("full")
        );
        let mut fallback_owner_batch = vec![sess.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut fallback_owner_batch);
        assert_eq!(
            fallback_owner_batch[0].effective_autonomy.as_deref(),
            Some("full")
        );

        record_last_turn_provenance_db(
            &db,
            &sess.id,
            TurnProvenance {
                grant: ElevationGrant::MobileStandard,
                attended: true,
            },
        )
        .unwrap();
        let mut fallback_mobile_single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut fallback_mobile_single);
        assert_eq!(
            fallback_mobile_single.effective_autonomy.as_deref(),
            Some("supervised")
        );
        let mut fallback_mobile_batch = vec![sess.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut fallback_mobile_batch);
        assert_eq!(
            fallback_mobile_batch[0].effective_autonomy.as_deref(),
            Some("supervised")
        );

        let last_key = last_turn_provenance_key(&sess.id);
        db.delete_policy_flags_by_prefix(&last_key).unwrap();
        let mut missing_single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut missing_single);
        assert_eq!(
            missing_single.effective_autonomy.as_deref(),
            Some("supervised")
        );
        let mut missing_batch = vec![sess];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut missing_batch);
        assert_eq!(
            missing_batch[0].effective_autonomy.as_deref(),
            Some("supervised")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queued_owner_turn_mobile_send_now_narrows_effective_autonomy_single_and_batch() {
        let dir =
            std::env::temp_dir().join(format!("af-eff-send-now-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({ "autonomy": { "ownerCap": "full" } });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&settings).unwrap(),
        )
        .unwrap();
        let (_db_dir, db) = temp_db();
        let sess = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let turn_id = "turn-queued-owner-1";
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'running', '2026-12-25T00:00:00Z')",
                af_desk_db::rusqlite::params![sess.id, turn_id, sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        remember_turn_sender_db(
            &db,
            &sess.id,
            turn_id,
            TurnProvenance {
                grant: ElevationGrant::Owner,
                attended: true,
            },
        );
        record_last_turn_provenance_db(
            &db,
            &sess.id,
            TurnProvenance {
                grant: ElevationGrant::MobileStandard,
                attended: true,
            },
        )
        .unwrap();
        let mut single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut single);
        assert_eq!(single.effective_autonomy.as_deref(), Some("supervised"));
        let mut batch = vec![sess.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut batch);
        assert_eq!(batch[0].effective_autonomy.as_deref(), Some("supervised"));

        let turn_reverse = "turn-mobile-sender-2";
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![sess.id, turn_id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'running', '2026-12-25T00:01:00Z')",
                af_desk_db::rusqlite::params![sess.id, turn_reverse, sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        remember_turn_sender_db(
            &db,
            &sess.id,
            turn_reverse,
            TurnProvenance {
                grant: ElevationGrant::MobileStandard,
                attended: true,
            },
        );
        record_last_turn_provenance_db(
            &db,
            &sess.id,
            TurnProvenance {
                grant: ElevationGrant::Owner,
                attended: true,
            },
        )
        .unwrap();
        let mut rev_single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut rev_single);
        assert_eq!(rev_single.effective_autonomy.as_deref(), Some("supervised"));
        let mut rev_batch = vec![sess];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut rev_batch);
        assert_eq!(
            rev_batch[0].effective_autonomy.as_deref(),
            Some("supervised")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_list_load_failure_fails_closed_to_read_only() {
        let dir = std::env::temp_dir().join(format!(
            "af-eff-proj-fail-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({
            "autonomy": { "default": "full", "ownerCap": "full" }
        });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&settings).unwrap(),
        )
        .unwrap();
        let (_db_dir, db) = temp_db();
        let (project, _) = db
            .create_project(&json!({
                "name": "ReadOnly Project",
                "path": dir.display().to_string(),
                "autonomy": "read_only"
            }))
            .unwrap();
        let sess = create_stored_session(
            &db,
            &json!({
                "projectId": project.id,
                "provider": "claude",
                "role": "agent",
                "cwd": dir.display().to_string()
            }),
        );
        let mut ok_batch = vec![sess.clone()];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut ok_batch);
        assert_eq!(ok_batch[0].effective_autonomy.as_deref(), Some("read_only"));

        let failed_cache = SessionAutonomyCache {
            projects_load_failed: true,
            ..Default::default()
        };
        let (eff_failed, _) = evaluate_session_autonomy_with(
            AutonomyLookup::Cache(&failed_cache),
            &settings,
            &sess,
            None,
            None,
        );
        assert_eq!(eff_failed, AutonomyLevel::ReadOnly);

        db.with_conn(|conn| {
            conn.execute_batch(
                "PRAGMA legacy_alter_table = ON; ALTER TABLE projects RENAME TO projects_hidden;",
            )?;
            Ok(())
        })
        .unwrap();
        let mut db_err_single = sess.clone();
        populate_session_effective_autonomy_on_db(&db, &dir, &mut db_err_single);
        assert_eq!(
            db_err_single.effective_autonomy.as_deref(),
            Some("read_only")
        );
        let mut db_err_batch = vec![sess];
        populate_sessions_effective_autonomy_on_db(&db, &dir, &mut db_err_batch);
        assert_eq!(
            db_err_batch[0].effective_autonomy.as_deref(),
            Some("read_only")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enrich_session_events_preserves_event_snapshot_and_fails_closed() {
        let dir =
            std::env::temp_dir().join(format!("af-eff-ev-snap-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({ "autonomy": { "ownerCap": "full" } });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&settings).unwrap(),
        )
        .unwrap();
        let (_db_dir, db) = temp_db();
        let sess_plan = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "planMode": true,
                "cwd": "/tmp"
            }),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET plan_mode = 0 WHERE id = ?1",
                af_desk_db::rusqlite::params![sess_plan.id],
            )?;
            Ok(())
        })
        .unwrap();
        let sess_now = db.get_session(&sess_plan.id).unwrap();
        assert!(!sess_now.plan_mode);

        let mut events = vec![
            af_desk_db::models::EventRecord {
                seq: 1,
                session_id: Some(sess_plan.id.clone()),
                event_type: "session.created".to_string(),
                payload: json!({ "session": af_desk_db::models::serialize_session_record_value(&sess_plan).unwrap() }),
                ts: "2026-12-25T00:00:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 2,
                session_id: Some(sess_plan.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({ "session": af_desk_db::models::serialize_session_record_value(&sess_now).unwrap() }),
                ts: "2026-12-25T00:01:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 3,
                session_id: Some(sess_plan.id.clone()),
                event_type: "session.archived".to_string(),
                payload: json!({ "session": af_desk_db::models::serialize_session_record_value(&sess_now).unwrap() }),
                ts: "2026-12-25T00:02:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 4,
                session_id: Some(sess_plan.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({ "session": { "id": sess_plan.id, "autonomy": "full" } }),
                ts: "2026-12-25T00:03:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 5,
                session_id: None,
                event_type: "session.updated".to_string(),
                payload: json!({ "session": { "effectiveAutonomy": "full" } }),
                ts: "2026-12-25T00:04:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 6,
                session_id: Some("missing-session".to_string()),
                event_type: "session.updated".to_string(),
                payload: json!({ "session": { "id": "missing-session", "effectiveAutonomy": "full" } }),
                ts: "2026-12-25T00:05:00Z".to_string(),
            },
        ];
        enrich_session_events_effective_autonomy(&db, &dir, &mut events, false);
        assert_eq!(
            events[0].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(events[1].payload["session"]["effectiveAutonomy"], "full");
        assert_eq!(events[2].payload["session"]["effectiveAutonomy"], "full");
        assert_eq!(
            events[3].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(
            events[4].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(
            events[5].payload["session"]["effectiveAutonomy"],
            "read_only"
        );

        let mut replay_events = vec![
            af_desk_db::models::EventRecord {
                seq: 10,
                session_id: Some(sess_plan.id.clone()),
                event_type: "session.created".to_string(),
                payload: json!({ "session": af_desk_db::models::serialize_session_record_value(&sess_plan).unwrap() }),
                ts: "2026-12-25T00:00:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 11,
                session_id: Some(sess_plan.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": {
                        "id": sess_plan.id,
                        "effectiveAutonomy": "supervised"
                    }
                }),
                ts: "2026-12-25T00:01:00Z".to_string(),
            },
        ];
        enrich_session_events_effective_autonomy(&db, &dir, &mut replay_events, true);
        assert!(
            replay_events[0].payload["session"]
                .get("effectiveAutonomy")
                .is_none()
        );
        assert_eq!(
            replay_events[1].payload["session"]["effectiveAutonomy"],
            "supervised"
        );

        std::fs::write(dir.join("settings.json"), "{invalid").unwrap();
        let mut corrupt_events = vec![af_desk_db::models::EventRecord {
            seq: 12,
            session_id: Some(sess_plan.id.clone()),
            event_type: "session.updated".to_string(),
            payload: json!({ "session": af_desk_db::models::serialize_session_record_value(&sess_now).unwrap() }),
            ts: "2026-12-25T00:06:00Z".to_string(),
        }];
        enrich_session_events_effective_autonomy(&db, &dir, &mut corrupt_events, false);
        assert_eq!(
            corrupt_events[0].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enrich_session_events_rejects_mismatched_ids_deleted_targets_and_db_errors() {
        let dir = std::env::temp_dir().join(format!(
            "af-eff-ev-guards-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({ "autonomy": { "ownerCap": "full" } });
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string(&settings).unwrap(),
        )
        .unwrap();
        let (_db_dir, db) = temp_db();
        let parent_ro = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "read_only",
                "cwd": "/tmp"
            }),
        );
        let child_of_deleted_parent = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "parentSessionId": parent_ro.id,
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let deleted_target = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        let active_full = create_stored_session(
            &db,
            &json!({
                "provider": "claude",
                "role": "agent",
                "autonomy": "full",
                "cwd": "/tmp"
            }),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET deleted_at = '2026-12-27T00:00:00Z' WHERE id IN (?1, ?2)",
                af_desk_db::rusqlite::params![parent_ro.id, deleted_target.id],
            )?;
            Ok(())
        })
        .unwrap();

        let mut padded_payload_val =
            af_desk_db::models::serialize_session_record_value(&active_full).unwrap();
        padded_payload_val["id"] = json!(format!(" {} ", active_full.id));
        let mut events = vec![
            af_desk_db::models::EventRecord {
                seq: 1,
                session_id: Some("other-session".to_string()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": af_desk_db::models::serialize_session_record_value(&active_full).unwrap()
                }),
                ts: "2026-12-27T00:00:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 2,
                session_id: Some(deleted_target.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": af_desk_db::models::serialize_session_record_value(&deleted_target).unwrap()
                }),
                ts: "2026-12-27T00:01:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 3,
                session_id: Some(child_of_deleted_parent.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": af_desk_db::models::serialize_session_record_value(&child_of_deleted_parent).unwrap()
                }),
                ts: "2026-12-27T00:02:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 4,
                session_id: Some(active_full.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": af_desk_db::models::serialize_session_record_value(&active_full).unwrap()
                }),
                ts: "2026-12-27T00:03:00Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 5,
                session_id: Some(" ".to_string()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": af_desk_db::models::serialize_session_record_value(&active_full).unwrap()
                }),
                ts: "2026-12-27T00:03:10Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 6,
                session_id: Some(active_full.id.clone()),
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": padded_payload_val.clone()
                }),
                ts: "2026-12-27T00:03:20Z".to_string(),
            },
            af_desk_db::models::EventRecord {
                seq: 7,
                session_id: None,
                event_type: "session.updated".to_string(),
                payload: json!({
                    "session": padded_payload_val
                }),
                ts: "2026-12-27T00:03:30Z".to_string(),
            },
        ];
        enrich_session_events_effective_autonomy(&db, &dir, &mut events, false);
        assert_eq!(
            events[0].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(
            events[1].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(
            events[2].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(events[3].payload["session"]["effectiveAutonomy"], "full");
        assert_eq!(
            events[4].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(
            events[5].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        assert_eq!(
            events[6].payload["session"]["effectiveAutonomy"],
            "read_only"
        );

        db.with_conn(|conn| {
            conn.execute_batch(
                "PRAGMA legacy_alter_table = ON; ALTER TABLE turns RENAME TO turns_hidden;",
            )?;
            Ok(())
        })
        .unwrap();
        let mut db_fail_events = vec![af_desk_db::models::EventRecord {
            seq: 5,
            session_id: Some(active_full.id.clone()),
            event_type: "session.updated".to_string(),
            payload: json!({
                "session": af_desk_db::models::serialize_session_record_value(&active_full).unwrap()
            }),
            ts: "2026-12-27T00:04:00Z".to_string(),
        }];
        enrich_session_events_effective_autonomy(&db, &dir, &mut db_fail_events, false);
        assert_eq!(
            db_fail_events[0].payload["session"]["effectiveAutonomy"],
            "read_only"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
