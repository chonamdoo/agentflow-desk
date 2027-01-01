use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::limit_resume::{
    LimitFailureAction, LimitFailurePlan, LimitNotificationReason, LimitNotificationRequest,
    LimitPolicyAccess, LimitResumeMode, LimitResumeReason, LimitResumeRequest, LimitResumeTarget,
    LimitSessionViews,
};
use af_desk_db::settings::{EffectiveSessionsLimitPolicy, LimitResumeMode as SettingsLimitMode};
use af_desk_db::{DbError, DeskDb};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use crate::account_failover::extract_reset_hint;
use crate::fair_limits::{FairLimitsConfig, SharedFairScheduler};
use crate::fleet_projector::{
    FleetProjector, FleetProjectorConfig, FleetTriagePage, HOME_COUNTER_MAX_BYTES, HoldMode,
    SharedFleetProjector, TriageCategory, TriageCursorError, TriagePageRequest,
    truncate_utf8_with_ellipsis,
};
use crate::http_primitives::run_db;
use crate::policy_shadow::TurnProvenance;
use crate::turn_wake::TurnWake;
use crate::wake_coalesce::{SharedWakeCoalescer, WakeCoalesceConfig};

const LIMIT_RESUME_RESET_MARGIN: TimeDelta = TimeDelta::minutes(1);
const LIMIT_RESUME_MAX_RESET_AGE: TimeDelta = TimeDelta::seconds(5);
const LIMIT_RESUME_MAX_RESET_AHEAD: TimeDelta = TimeDelta::days(8);

pub struct PendingLimitResume {
    pub data_dir: PathBuf,
    pub is_excluded: bool,
    pub resets_at: Option<String>,
    pub target: LimitResumeTarget,
    pub provenance: TurnProvenance,
    pub turn_wake: Option<TurnWake>,
    pub test_delays: Option<Vec<Duration>>,
}

impl PendingLimitResume {
    pub fn into_plan(self, db: &DeskDb) -> LimitFailurePlan {
        let now = Utc::now();
        let resets_at = self.resets_at.clone();
        let mode = match effective_sessions_limit_policy(db, &self.data_dir) {
            EffectiveSessionsLimitPolicy::Active {
                limit_resume_mode, ..
            } => limit_resume_mode,
            EffectiveSessionsLimitPolicy::Withheld(_) => {
                return LimitFailurePlan {
                    resets_at,
                    action: LimitFailureAction::None,
                };
            }
        };
        let action = match mode {
            SettingsLimitMode::Manual => LimitFailureAction::None,
            SettingsLimitMode::Notify => {
                let notify_at = self.scheduled_at(now).map_err(|reason| match reason {
                    LimitResumeReason::PolicyDenied => LimitNotificationReason::PolicyDenied,
                    LimitResumeReason::ResetUnknown => LimitNotificationReason::ResetUnknown,
                    _ => LimitNotificationReason::SettingOff,
                });
                LimitFailureAction::Notify(LimitNotificationRequest {
                    notify_at,
                    provenance: self.provenance.encode(),
                    turn_wake: self.turn_wake.as_ref().and_then(TurnWake::encode),
                    target: self.target,
                })
            }
            SettingsLimitMode::AutoResume => LimitFailureAction::AutoResume(LimitResumeRequest {
                resume_at: self.scheduled_at(now),
                provenance: self.provenance.encode(),
                turn_wake: self.turn_wake.as_ref().and_then(TurnWake::encode),
                target: self.target,
            }),
        };
        LimitFailurePlan { resets_at, action }
    }

    fn scheduled_at(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>, LimitResumeReason> {
        if self.is_excluded {
            return Err(LimitResumeReason::PolicyDenied);
        }
        let reset = self
            .resets_at
            .as_deref()
            .and_then(|raw| DateTime::parse_from_rfc3339(raw.trim()).ok())
            .map(|at| at.with_timezone(&Utc))
            .filter(|at| {
                *at >= now - LIMIT_RESUME_MAX_RESET_AGE && *at <= now + LIMIT_RESUME_MAX_RESET_AHEAD
            })
            .ok_or(LimitResumeReason::ResetUnknown)?;
        match &self.test_delays {
            None => Ok((reset + LIMIT_RESUME_RESET_MARGIN).max(now)),
            Some(delays) => delays
                .first()
                .and_then(|delay| TimeDelta::from_std(*delay).ok())
                .map(|delay| now + delay)
                .ok_or(LimitResumeReason::SettingOff),
        }
    }
}

pub fn known_reset(resets_at: Option<&str>, message: &str) -> Option<String> {
    extract_reset_hint(resets_at, message)
        .filter(|reset| DateTime::parse_from_rfc3339(reset).is_ok())
}

pub fn effective_sessions_limit_policy(
    db: &DeskDb,
    data_dir: &Path,
) -> EffectiveSessionsLimitPolicy {
    db.resolve_effective_sessions_limit_policy(data_dir)
}

pub fn to_db_limit_resume_mode(mode: SettingsLimitMode) -> LimitResumeMode {
    match mode {
        SettingsLimitMode::Manual => LimitResumeMode::Manual,
        SettingsLimitMode::Notify => LimitResumeMode::Notify,
        SettingsLimitMode::AutoResume => LimitResumeMode::AutoResume,
    }
}

pub fn limit_policy_access(db: &DeskDb, data_dir: &Path) -> LimitPolicyAccess {
    match effective_sessions_limit_policy(db, data_dir) {
        EffectiveSessionsLimitPolicy::Active {
            limit_resume_mode, ..
        } => LimitPolicyAccess::Mode(to_db_limit_resume_mode(limit_resume_mode)),
        EffectiveSessionsLimitPolicy::Withheld(_) => LimitPolicyAccess::Unavailable,
    }
}

pub fn transient_auto_retry_enabled(db: &DeskDb, data_dir: &Path) -> bool {
    effective_sessions_limit_policy(db, data_dir).transient_auto_retry_enabled()
}

pub fn limit_session_views(
    db: &DeskDb,
    data_dir: &Path,
    session_id: &str,
) -> Result<LimitSessionViews, DbError> {
    db.limit_session_views(
        session_id,
        limit_policy_access(db, data_dir),
        crate::session_runner::next_turn_account,
    )
}

pub fn limit_resume_view(db: &DeskDb, data_dir: &Path, session_id: &str) -> Result<Value, DbError> {
    db.limit_resume_view_for_policy(
        session_id,
        limit_policy_access(db, data_dir),
        crate::session_runner::next_turn_account,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedRun {
    pub run: String,
    pub code: String,
    pub count: Option<u32>,
}

pub trait AfAttachNotifier: Send + Sync {
    fn notify_start(&self, cwd: Option<&Path>, host_id: Option<&str>);
    fn blocked_runs(&self) -> Vec<BlockedRun>;
}

/// Process-wide orchestration handles shared by session runners, PM tools, and the fleet poll loop.
#[derive(Debug, Clone)]
pub struct OrchestrationRuntime {
    /// Class B global fair scheduler (passthrough under `AFDESK_B_OFF=1`).
    pub fair: SharedFairScheduler,
    /// Class B per-project wake coalescer (passthrough under `AFDESK_B_OFF=1`).
    pub coalescer: SharedWakeCoalescer,
    /// Class A fleet projector that also owns the global hold gate.
    pub fleet: SharedFleetProjector,
    pub work_slot_gate: Arc<tokio::sync::Mutex<()>>,
}

impl OrchestrationRuntime {
    /// Builds the runtime from explicit component configurations.
    pub fn new(
        fair: FairLimitsConfig,
        coalesce: WakeCoalesceConfig,
        fleet: FleetProjectorConfig,
    ) -> Self {
        Self {
            fair: SharedFairScheduler::new(fair),
            coalescer: SharedWakeCoalescer::new(coalesce),
            fleet: SharedFleetProjector::new(fleet),
            work_slot_gate: Arc::default(),
        }
    }

    /// Builds the runtime reading `AFDESK_B_OFF` from the process environment.
    pub fn from_env() -> Self {
        Self::new(
            FairLimitsConfig::from_env(),
            WakeCoalesceConfig::from_env(),
            FleetProjectorConfig::default(),
        )
    }
}

impl Default for OrchestrationRuntime {
    fn default() -> Self {
        Self::from_env()
    }
}

impl crate::policy_shadow::GlobalHoldSync for crate::session_state::SessionRuntimeState {
    async fn sync_global_hold(&self, db: &Arc<DeskDb>) {
        sync_global_hold_with_estop(db, &self.orchestration().fleet).await;
    }
}

/// Mirrors the persisted E-STOP flag onto the Class A global hold gate as a `pause` hold.
pub async fn sync_global_hold_with_estop(db: &Arc<DeskDb>, fleet: &SharedFleetProjector) {
    let (active, _, epoch) = match run_db(db, |db| db.get_estop_state()).await {
        Ok(state) => state,
        Err(err) => {
            eprintln!("E-STOP hold sync could not read the flag: {err}");
            return;
        }
    };
    let epoch = u64::try_from(epoch).unwrap_or(0);
    fleet.with_projector(|projector| apply_estop_observation(projector, active, epoch));
}

/// Applies one observed `(active, estop_epoch)` E-STOP reading: stale epochs are ignored across both activations and releases, engaging under a newer epoch raises a fresh `pause` hold, and `cancel` holds keep their drain-verified clear.
pub fn apply_estop_observation(projector: &mut FleetProjector, active: bool, estop_epoch: u64) {
    if !projector.note_estop_observation(active, estop_epoch) {
        return;
    }
    let gate = projector.hold_gate();
    if !active {
        if matches!(gate.mode(), Some(HoldMode::Pause { .. })) {
            projector.release_pause_hold(estop_epoch).ok();
        }
        return;
    }
    match gate.mode() {
        Some(HoldMode::Cancel) => return,
        Some(HoldMode::Pause { estop_epoch: held }) if held >= estop_epoch => return,
        _ => {}
    }
    let generation = gate.last_generation().saturating_add(1);
    if let Err(err) = projector.activate_global_hold(generation, HoldMode::Pause { estop_epoch }) {
        eprintln!("E-STOP global hold activation failed: {err}");
    }
}

/// Returns one exception-first fleet triage page bounded to the projector byte and row budgets.
pub fn home_triage_page(
    rt: &OrchestrationRuntime,
    request: &TriagePageRequest,
) -> Result<FleetTriagePage, TriageCursorError> {
    rt.fleet.with_projector(|p| p.triage_page(request))
}

/// Returns the constant-size fleet counter line for the Home `[Turn Context]` naming the most severe triage row, or `None` when no project is tracked.
pub fn home_counter_line(rt: &OrchestrationRuntime) -> Option<String> {
    let counter = rt
        .fleet
        .with_projector(|p| (!p.projects().is_empty()).then(|| p.format_home_counter_line()))?;
    let request = TriagePageRequest {
        max_rows: 1,
        ..TriagePageRequest::default()
    };
    let top = home_triage_page(rt, &request)
        .ok()
        .and_then(|page| page.rows.into_iter().next());
    Some(match top {
        Some(row) => truncate_utf8_with_ellipsis(
            &format!(
                "{counter} top={}:{}",
                triage_label(row.category),
                row.project_id
            ),
            HOME_COUNTER_MAX_BYTES,
        ),
        None => counter,
    })
}

pub fn triage_label(category: TriageCategory) -> &'static str {
    match category {
        TriageCategory::Conflict => "conflict",
        TriageCategory::Blocked => "blocked",
        TriageCategory::NeedsYou => "needs_you",
        TriageCategory::ReadyToMerge => "ready_to_merge",
        TriageCategory::Stale => "stale",
        TriageCategory::LockStuck => "lock_stuck",
    }
}
