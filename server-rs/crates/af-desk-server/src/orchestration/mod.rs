/// Class B global fair scheduler (1-commit Unship; pass-through under `AFDESK_B_OFF=1`).
pub mod fair_limits;

/// Class A hybrid N=50 incremental fleet projector, global hold gate owner, and exception-first triage paginator.
pub mod fleet_projector;

pub mod escalation;
pub mod fleet_runtime;
pub(crate) mod hold_gate_scalars;
pub mod home_binding;
pub mod pm_mcp;
pub mod pm_runtime;
pub(crate) mod pm_work;
pub mod pm_work_plan;
pub(crate) mod pm_work_tools;
pub(crate) mod pm_work_view;
pub(crate) mod pm_workflow;
pub mod role_wake;
pub mod run_start;
pub mod scope_runtime;
pub mod transport;

/// Class B 30s per-project transition-notice wake coalescer (1-commit Unship; pass-through under `AFDESK_B_OFF=1`).
pub mod wake_coalesce;

pub use fleet_projector::{GlobalHoldGate, HoldGateError};
