use std::sync::Arc;

use af_desk_db::pm_swarm::RoleTurnGuard;
use af_desk_db::{DbError, DeskDb};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::routes_batch1::run_db;

pub const MAX_TURNS_PER_USER_MESSAGE: i64 = 3;
pub const ESTOP_ACTIVE_CODE: &str = "estop_active";

/// Authorization carried with one role turn: the grant minted at wake time and the user turn it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnWake {
    pub grant: WakeGrant,
    pub user_turn_id: String,
}

impl TurnWake {
    pub(crate) fn encode(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }

    pub(crate) fn decode(raw: &str) -> Option<Self> {
        serde_json::from_str(raw).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoleTarget {
    Orchestrator,
    Pm(String),
}

impl RoleTarget {
    pub fn role(&self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Pm(_) => "pm",
        }
    }

    pub fn project_id(&self) -> Option<&str> {
        match self {
            Self::Orchestrator => None,
            Self::Pm(project_id) => Some(project_id),
        }
    }

    pub fn from_session(role: &str, project_id: Option<&str>) -> Option<Self> {
        match role.trim().to_ascii_lowercase().as_str() {
            "orchestrator" => Some(Self::Orchestrator),
            "pm" => project_id
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| Self::Pm(id.to_string())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WakeProvenance {
    User,
    TransitionNotice,
    Relay,
}

impl WakeProvenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::TransitionNotice => "transition_notice",
            Self::Relay => "relay",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeOrigin<'a> {
    Direct,
    HomeBinding {
        binding_id: &'a str,
        raw_sha256: &'a str,
    },
    SharedTurn {
        binding_id: &'a str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeGrant {
    home_relay: Option<af_desk_db::pm_swarm::HomeRelay>,
    target: RoleTarget,
    provenance: WakeProvenance,
    estop_epoch: i64,
    binding_id: Option<String>,
    pending_consume: Option<String>,
    turn_index: i64,
    may_start_sessions: bool,
}

impl WakeGrant {
    pub fn target(&self) -> &RoleTarget {
        &self.target
    }

    pub fn provenance(&self) -> WakeProvenance {
        self.provenance
    }

    pub fn estop_epoch(&self) -> i64 {
        self.estop_epoch
    }

    pub fn binding_id(&self) -> Option<&str> {
        self.binding_id.as_deref()
    }

    pub fn turn_index(&self) -> i64 {
        self.turn_index
    }

    pub fn may_start_sessions(&self) -> bool {
        self.may_start_sessions
    }

    pub fn user_turn_id<'a>(&'a self, local_turn: &'a str) -> &'a str {
        self.home_relay
            .as_ref()
            .map_or(local_turn, |relay| &relay.home_turn)
    }

    pub fn turn_guard(&self) -> RoleTurnGuard {
        RoleTurnGuard {
            home_relay: self.home_relay.clone(),
            estop_epoch: self.estop_epoch,
            binding: self.binding_id.clone().zip(self.pending_consume.clone()),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "role": self.target.role(),
            "projectId": self.target.project_id(),
            "provenance": self.provenance.as_str(),
            "estopEpoch": self.estop_epoch,
            "bindingId": self.binding_id,
            "turnIndex": self.turn_index,
            "mayStartSessions": self.may_start_sessions,
        })
    }
}

fn current_estop_epoch(db: &DeskDb, host_mode: crate::config::HostMode) -> Result<i64, DbError> {
    if let Err(reason) = crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false) {
        return Err(crate::policy_shadow::stop_deny_db_error(reason));
    }
    let (_, _, epoch) = db.get_estop_state()?;
    Ok(epoch)
}

#[cfg(test)]
pub fn authorize_role_wake(
    db: &DeskDb,
    target: RoleTarget,
    provenance: WakeProvenance,
    origin: WakeOrigin<'_>,
) -> Result<WakeGrant, DbError> {
    authorize_role_wake_with_host_mode(
        db,
        crate::config::HostMode::Normal,
        target,
        provenance,
        origin,
    )
}

pub fn authorize_role_wake_with_host_mode(
    db: &DeskDb,
    host_mode: crate::config::HostMode,
    target: RoleTarget,
    provenance: WakeProvenance,
    origin: WakeOrigin<'_>,
) -> Result<WakeGrant, DbError> {
    let (estop_epoch, binding_id, pending_consume, turn_index) = match origin {
        WakeOrigin::Direct => (current_estop_epoch(db, host_mode)?, None, None, 1),
        WakeOrigin::HomeBinding {
            binding_id,
            raw_sha256,
        } => {
            let binding = db.check_home_target_binding_deliverable(binding_id, raw_sha256)?;
            if binding.target_project_id.as_deref() != target.project_id()
                || !matches!(target, RoleTarget::Pm(_))
            {
                return Err(DbError::Conflict {
                    code: "binding_target_mismatch",
                    message: "Home target binding is bound to a different project.".to_string(),
                });
            }
            (
                current_estop_epoch(db, host_mode)?,
                Some(binding_id.to_string()),
                Some(raw_sha256.to_string()),
                1,
            )
        }
        WakeOrigin::SharedTurn { binding_id } => {
            let epoch = current_estop_epoch(db, host_mode)?;
            let turn = db.reserve_home_binding_turn(binding_id, MAX_TURNS_PER_USER_MESSAGE)?;
            (epoch, Some(binding_id.to_string()), None, turn)
        }
    };
    let may_start_sessions =
        provenance == WakeProvenance::User && !matches!(origin, WakeOrigin::SharedTurn { .. });
    Ok(WakeGrant {
        home_relay: None,
        target,
        provenance,
        estop_epoch,
        binding_id,
        pending_consume,
        turn_index,
        may_start_sessions,
    })
}

#[cfg(test)]
pub fn authorize_session_turn(
    db: &DeskDb,
    role: &str,
    project_id: Option<&str>,
) -> Result<Option<RoleTurnGuard>, DbError> {
    authorize_session_turn_with_host_mode(db, crate::config::HostMode::Normal, role, project_id)
}

pub fn authorize_session_turn_with_host_mode(
    db: &DeskDb,
    host_mode: crate::config::HostMode,
    role: &str,
    project_id: Option<&str>,
) -> Result<Option<RoleTurnGuard>, DbError> {
    if let Some(target) = RoleTarget::from_session(role, project_id) {
        return authorize_role_wake_with_host_mode(
            db,
            host_mode,
            target,
            WakeProvenance::User,
            WakeOrigin::Direct,
        )
        .map(|grant| Some(grant.turn_guard()));
    }
    if !matches!(
        role.trim().to_ascii_lowercase().as_str(),
        "pm" | "orchestrator"
    ) {
        return Ok(None);
    }
    Ok(Some(RoleTurnGuard {
        home_relay: None,
        estop_epoch: current_estop_epoch(db, host_mode)?,
        binding: None,
    }))
}

pub trait RoleWakePort {
    type Error: From<DbError>;

    fn ensure_role_session(
        &self,
        target: &RoleTarget,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send;

    fn deliver_wake(
        &self,
        session_id: String,
        grant: &WakeGrant,
        body: Value,
    ) -> impl Future<Output = Result<Value, Self::Error>> + Send;

    fn host_mode(&self) -> af_protocol::host_mode::HostMode;

    fn provider_update(&self) -> Option<&crate::provider_update::ProviderUpdateManager> {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WakeOutcome {
    pub session_id: String,
    pub grant: WakeGrant,
    pub delivery: Value,
}

pub struct WakeRequest {
    pub target: RoleTarget,
    pub session_id: Option<String>,
    pub provenance: WakeProvenance,
    pub binding_id: Option<String>,
    pub raw_sha256: Option<String>,
    pub shared_turn: bool,
    pub body: Value,
}

pub async fn wake_role<P: RoleWakePort + Sync>(
    port: &P,
    db: &Arc<DeskDb>,
    request: WakeRequest,
) -> Result<WakeOutcome, P::Error> {
    let WakeRequest {
        target,
        session_id,
        provenance,
        binding_id,
        raw_sha256,
        shared_turn,
        body,
    } = request;
    let wake_host_mode = port.host_mode();
    let (grant, resolved_session_id) = run_db(db, move |db| {
        if let Err(reason) =
            crate::policy_shadow::enforce_stop_policy(db, wake_host_mode, false, false)
        {
            return Err(crate::policy_shadow::stop_deny_db_error(reason));
        }
        let origin = match (binding_id.as_deref(), raw_sha256.as_deref(), shared_turn) {
            (Some(binding_id), _, true) => WakeOrigin::SharedTurn { binding_id },
            (Some(binding_id), Some(raw_sha256), false) => WakeOrigin::HomeBinding {
                binding_id,
                raw_sha256,
            },
            _ => WakeOrigin::Direct,
        };
        let grant =
            authorize_role_wake_with_host_mode(db, wake_host_mode, target, provenance, origin)?;
        let resolved_session_id = match session_id {
            Some(sid) => {
                let session = db.get_session(&sid)?;
                if session.archived_at.is_some()
                    || RoleTarget::from_session(&session.role, session.project_id.as_deref())
                        .as_ref()
                        != Some(grant.target())
                {
                    return Err(DbError::Conflict {
                        code: "role_session_mismatch",
                        message: "Target session is not an open session for this role".to_string(),
                    });
                }
                Some(sid)
            }
            None => None,
        };
        Ok((grant, resolved_session_id))
    })
    .await?;
    let session_id = match resolved_session_id {
        Some(session_id) => session_id,
        None => port.ensure_role_session(grant.target()).await?,
    };
    deliver_granted_role(port, db, session_id, grant, body).await
}

pub(crate) async fn relay_to_existing_pm<P: RoleWakePort + Sync>(
    port: &P,
    db: &Arc<DeskDb>,
    parent: &TurnWake,
    home_session: String,
    project_id: String,
    message: String,
) -> Result<WakeOutcome, P::Error> {
    if parent.grant.target != RoleTarget::Orchestrator || !parent.grant.may_start_sessions {
        return Err(DbError::Forbidden {
            code: "provenance_not_user",
            message: "Only a user Home turn can relay a request".into(),
        }
        .into());
    }
    let project = project_id.clone();
    let home_turn = parent.user_turn_id.clone();
    let epoch = parent.grant.estop_epoch;
    let (session_id, turn_no) = run_db(db, move |db| {
        db.recheck_estop_epoch(epoch)?;
        let sid = db
            .active_role_session_id("pm", Some(&project))?
            .ok_or_else(|| DbError::Conflict {
                code: "pm_not_running",
                message: "This project has no active PM".into(),
            })?;
        let next = db.home_relay_count(&home_turn, MAX_TURNS_PER_USER_MESSAGE)? + 2;
        if next > MAX_TURNS_PER_USER_MESSAGE {
            return Err(DbError::Conflict {
                code: "turn_budget_exhausted",
                message: "Shared Home and PM turn limit reached".into(),
            });
        }
        Ok((sid, next))
    })
    .await?;
    let grant = WakeGrant {
        home_relay: Some(af_desk_db::pm_swarm::HomeRelay {
            home_session,
            home_turn: parent.user_turn_id.clone(),
            project_id: project_id.clone(),
            turn_no,
            original_message: message.clone(),
        }),
        target: RoleTarget::Pm(project_id),
        provenance: parent.grant.provenance,
        estop_epoch: epoch,
        binding_id: None,
        pending_consume: None,
        turn_index: turn_no,
        may_start_sessions: false,
    };
    deliver_granted_role(
        port,
        db,
        session_id,
        grant,
        json!({"input":{"text":message}}),
    )
    .await
}

async fn deliver_granted_role<P: RoleWakePort + Sync>(
    port: &P,
    db: &Arc<DeskDb>,
    session_id: String,
    grant: WakeGrant,
    body: Value,
) -> Result<WakeOutcome, P::Error> {
    let wake_host_mode = port.host_mode();
    let gate_sid = session_id.clone();
    let wake_provider = run_db(db, move |db| {
        let data_dir = db
            .data_dir()
            .map(std::path::Path::to_path_buf)
            .ok_or_else(|| af_desk_db::DbError::Conflict {
                code: "data_dir_unavailable",
                message: "Desk data directory unavailable".to_string(),
            })?;
        let session = db.get_session(&gate_sid)?;
        let wake_settings = af_desk_db::read_settings_json(&data_dir);
        let wake_autonomy = crate::policy_shadow::autonomy_input_for_kind(
            crate::policy_shadow::ExecutionAutonomyKind::RoleWake,
            &wake_settings,
            af_protocol::policy::ElevationGrant::Absent,
            crate::policy_shadow::is_blackbox_session_fields(
                &session.role,
                session.start_meta.as_ref(),
                &wake_settings,
                &session.provider,
                session.model.as_deref(),
            ),
        );
        let enforced = crate::policy_shadow::enforce_provider_policy(
            crate::policy_shadow::ProviderPolicyParams {
                db,
                data_dir: &data_dir,
                host_mode: wake_host_mode,
                scope_paused: false,
                project_paused: false,
                requested_provider: &session.provider,
                requested_model: session.model.as_deref(),
                requested_account: crate::policy_shadow::precheck_account(
                    db,
                    &session.provider,
                    session.account_id.as_deref(),
                ),
                account_ready: true,
                backup_accounts: Vec::new(),
                write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                autonomy: wake_autonomy,
            },
        )
        .map_err(crate::policy_shadow::stop_deny_db_error)?;
        Ok(enforced.resolved_model.provider)
    })
    .await?;
    if port
        .provider_update()
        .is_some_and(|mgr| mgr.is_provider_id_updating(&wake_provider))
    {
        return Err(crate::provider_update::provider_update_in_progress_db_error().into());
    }
    let shadow_db = Arc::clone(db);
    let shadow_sid = session_id.clone();
    let shadow_host_mode = port.host_mode();
    crate::policy_shadow::spawn_shadow_task("role_wake", move || {
        let Some(data_dir) = shadow_db.data_dir().map(std::path::Path::to_path_buf) else {
            return;
        };
        let Ok(session) = shadow_db.get_session(&shadow_sid) else {
            return;
        };
        let _ = crate::policy_shadow::evaluate_provider_site_shadow(
            crate::policy_shadow::ProviderShadowParams {
                db: &shadow_db,
                data_dir: &data_dir,
                host_mode: shadow_host_mode,
                site: "role_wake",
                session_id: Some(&session.id),
                ctx: crate::policy_shadow::ShadowContext {
                    bot_id: None,
                    project_id: session.project_id.clone(),
                    reference_id: Some(session.role.clone()),
                },
                scope_paused: false,
                project_paused: false,
                requested_provider: &session.provider,
                requested_model: session.model.as_deref(),
                requested_account: crate::policy_shadow::precheck_account(
                    &shadow_db,
                    &session.provider,
                    session.account_id.as_deref(),
                ),
                account_ready: true,
                backup_accounts: Vec::new(),
                write_target: None,
                requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                parent_cap: af_protocol::policy::AutonomyLevel::Full,
                grant: af_protocol::policy::ElevationGrant::Owner,
                attended: true,
                is_blackbox: false,
                actual: crate::policy_shadow::ActualExecution {
                    will_start: true,
                    deny_reason: None,
                    provider: Some(session.provider.clone()),
                    model: session.model.clone(),
                    account: session.account_id.clone(),
                    autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                    ask: Some(af_protocol::policy::ApprovalAskPolicy::Owner),
                },
            },
        );
    });
    let delivery = port.deliver_wake(session_id.clone(), &grant, body).await?;
    Ok(WakeOutcome {
        session_id,
        grant,
        delivery,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_desk_db::pm_swarm::NewHomeTargetBinding;

    fn db() -> DeskDb {
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db")
    }

    fn project(db: &DeskDb, name: &str) -> (String, String) {
        let dir = std::env::temp_dir().join(format!("af-role-wake-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (record, _) = db
            .create_project(&json!({ "name": name, "path": dir.to_string_lossy() }))
            .expect("project");
        (record.id, record.created_at)
    }

    fn conflict_code(err: DbError) -> &'static str {
        match err {
            DbError::Conflict { code, .. } => code,
            other => panic!("unexpected error {other:?}"),
        }
    }

    fn forbidden_code(err: DbError) -> &'static str {
        match err {
            DbError::Forbidden { code, .. } => code,
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[test]
    fn direct_wake_is_refused_while_estop_is_active_and_captures_epoch_after_release() {
        let db = db();
        db.set_estop(true).expect("estop on");
        let err = authorize_role_wake(
            &db,
            RoleTarget::Orchestrator,
            WakeProvenance::User,
            WakeOrigin::Direct,
        )
        .expect_err("refused");
        assert_eq!(forbidden_code(err), ESTOP_ACTIVE_CODE);
        db.set_estop(false).expect("estop off");
        let (_, _, epoch) = db.get_estop_state().expect("state");
        let grant = authorize_role_wake(
            &db,
            RoleTarget::Orchestrator,
            WakeProvenance::User,
            WakeOrigin::Direct,
        )
        .expect("grant");
        assert_eq!(grant.estop_epoch, epoch);
        assert!(grant.may_start_sessions);
    }

    #[test]
    fn only_user_provenance_may_start_sessions() {
        let db = db();
        for (provenance, expected) in [
            (WakeProvenance::User, true),
            (WakeProvenance::TransitionNotice, false),
            (WakeProvenance::Relay, false),
        ] {
            let grant = authorize_role_wake(
                &db,
                RoleTarget::Pm("p".to_string()),
                provenance,
                WakeOrigin::Direct,
            )
            .expect("grant");
            assert_eq!(grant.may_start_sessions(), expected, "{provenance:?}");
        }
    }

    #[test]
    fn home_binding_wake_defers_consume_to_delivery_and_shared_turns_cap_at_three() {
        let db = db();
        let (pid, epoch) = project(&db, "alpha");
        let sha = crate::orchestration::home_binding::raw_message_sha256("do it");
        let binding = db
            .create_home_target_binding(NewHomeTargetBinding {
                home_message_id: "hm-1".to_string(),
                request_id: "rq-1".to_string(),
                raw_sha256: sha.clone(),
                target: Some((pid.clone(), epoch)),
                candidates: Vec::new(),
            })
            .expect("binding");
        let wrong = authorize_role_wake(
            &db,
            RoleTarget::Pm("other".to_string()),
            WakeProvenance::User,
            WakeOrigin::HomeBinding {
                binding_id: &binding.binding_id,
                raw_sha256: &sha,
            },
        )
        .expect_err("mismatch");
        assert_eq!(conflict_code(wrong), "binding_target_mismatch");
        let grant = authorize_role_wake(
            &db,
            RoleTarget::Pm(pid.clone()),
            WakeProvenance::User,
            WakeOrigin::HomeBinding {
                binding_id: &binding.binding_id,
                raw_sha256: &sha,
            },
        )
        .expect("grant");
        assert_eq!(grant.turn_index(), 1);
        assert!(grant.may_start_sessions());
        let guard = grant.turn_guard();
        assert_eq!(
            guard.binding,
            Some((binding.binding_id.clone(), sha.clone()))
        );
        let still_bound = db
            .get_home_target_binding(&binding.binding_id)
            .expect("read")
            .expect("binding");
        assert_eq!(
            still_bound.status,
            af_desk_db::pm_swarm::BindingStatus::Bound
        );
        db.consume_home_target_binding(&binding.binding_id, &sha)
            .expect("delivery consumes");
        let again = authorize_role_wake(
            &db,
            RoleTarget::Pm(pid.clone()),
            WakeProvenance::User,
            WakeOrigin::HomeBinding {
                binding_id: &binding.binding_id,
                raw_sha256: &sha,
            },
        )
        .expect_err("second consume");
        assert_eq!(conflict_code(again), "binding_already_consumed");
        let mut turns = Vec::new();
        for _ in 0..2 {
            let shared = authorize_role_wake(
                &db,
                RoleTarget::Orchestrator,
                WakeProvenance::Relay,
                WakeOrigin::SharedTurn {
                    binding_id: &binding.binding_id,
                },
            )
            .expect("shared turn");
            assert!(!shared.may_start_sessions);
            turns.push(shared.turn_index);
        }
        assert_eq!(turns, [2, 3]);
        let over = authorize_role_wake(
            &db,
            RoleTarget::Orchestrator,
            WakeProvenance::Relay,
            WakeOrigin::SharedTurn {
                binding_id: &binding.binding_id,
            },
        )
        .expect_err("cap");
        assert_eq!(conflict_code(over), "turn_budget_exhausted");
    }

    #[test]
    fn role_target_from_session_requires_project_for_pm() {
        assert_eq!(
            RoleTarget::from_session("PM", Some(" p1 ")),
            Some(RoleTarget::Pm("p1".to_string()))
        );
        assert_eq!(RoleTarget::from_session("pm", None), None);
        assert_eq!(
            RoleTarget::from_session("orchestrator", None),
            Some(RoleTarget::Orchestrator)
        );
        assert_eq!(RoleTarget::from_session("worker", Some("p1")), None);
    }

    #[test]
    fn session_turn_gate_covers_projectless_pm_sessions() {
        let db = db();
        assert_eq!(
            authorize_session_turn(&db, "worker", None).expect("worker"),
            None
        );
        db.set_estop(true).expect("estop on");
        let err = authorize_session_turn(&db, " PM ", None).expect_err("refused");
        assert_eq!(forbidden_code(err), ESTOP_ACTIVE_CODE);
        db.set_estop(false).expect("estop off");
        let (_, _, epoch) = db.get_estop_state().expect("state");
        let guard = authorize_session_turn(&db, "pm", None)
            .expect("gate")
            .expect("role guard");
        assert_eq!(guard.estop_epoch, epoch);
        assert_eq!(guard.binding, None);
    }
}
