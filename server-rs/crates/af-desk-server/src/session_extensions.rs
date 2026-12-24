use std::path::Path;
use std::sync::Arc;

use af_desk_db::DeskDb;

use crate::fair_limits::{FairLimitsConfig, SharedFairScheduler};
use crate::fleet_projector::{
    FleetProjector, FleetProjectorConfig, HoldMode, SharedFleetProjector,
};
use crate::http_primitives::run_db;
use crate::wake_coalesce::{SharedWakeCoalescer, WakeCoalesceConfig};

pub trait AfAttachNotifier: Send + Sync {
    fn notify_start(&self, cwd: Option<&Path>, host_id: Option<&str>);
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
