/// Class B global fair scheduler (1-commit Unship; pass-through under `AFDESK_B_OFF=1`).
pub mod fair_limits;

/// Class A hybrid N=50 incremental fleet projector and exception-first triage paginator.
pub mod fleet_projector;

pub mod home_binding;
pub mod role_wake;

/// Class B 30s per-project transition-notice wake coalescer (1-commit Unship; pass-through under `AFDESK_B_OFF=1`).
pub mod wake_coalesce;
