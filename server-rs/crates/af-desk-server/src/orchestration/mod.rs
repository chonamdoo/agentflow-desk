/// Class B global fair scheduler (1-commit Unship; pass-through under `AFDESK_B_OFF=1`).
pub use crate::fair_limits;

/// Class A hybrid N=50 incremental fleet projector, global hold gate owner, and exception-first triage paginator.
pub use crate::fleet_projector;

pub mod escalation;
pub mod fleet_runtime;
pub mod home_binding;
pub mod pm_mcp;
pub mod pm_runtime;
mod pm_spec;
pub mod pm_work;
pub mod pm_work_block;
pub mod pm_work_plan;
pub mod pm_work_tools;
pub mod pm_work_view;
mod pm_work_wake;
pub mod pm_workflow;
pub mod role_wake;
pub mod run_start;
pub mod scope_runtime;
pub mod session_agents;
pub mod transport;

/// Class B 30s per-project transition-notice wake coalescer (1-commit Unship; pass-through under `AFDESK_B_OFF=1`).
pub use crate::wake_coalesce;

pub use crate::fleet_projector::{GlobalHoldGate, HoldGateError};
