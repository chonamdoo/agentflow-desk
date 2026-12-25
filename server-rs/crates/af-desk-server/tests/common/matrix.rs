use af_desk_server::features::af_cli::cli::WorkerAutonomyPreset;
use af_desk_server::providers::{BotWriteMode, SupportedProvider};
use af_factory_core::limits::AutonomyMode;

pub const TOTAL_PIN_ROWS: usize = 68;

macro_rules! axis_enums {
    ($($name:ident => [$($variant:ident),+ $(,)?];)+) => {
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            #[repr(usize)]
            pub enum $name { $($variant),+ }
            impl $name {
                pub const ALL: [Self; [$(stringify!($variant)),+].len()] = [$(Self::$variant),+];
            }
        )+
    };
}

axis_enums! {
    SessionRoleAxis => [Orchestrator, Task];
    SessionAutonomy => [ReadOnly, Supervised, Auto, Full];
    SessionTrigger => [Human, Unattended];
    WhenBusyMode => [Queue, Reject, Steer, Interrupt];
    BotOriginAxis => [Direct, Routine, SessionMention];
    RoomModeAxis => [Standup, Coordinator, Pipeline];
    RoomSendMode => [Steer, StopAndSend];
    D1Fault => [OkNormal, OkResume, CancelMidTurn, ProviderFail, ClassBOff];
    D2aFault => [OkNormal, OkResume, ProviderFail, EstopActive];
    D2bFault => [OkNormal, ProviderFail];
    D3aFault => [OkNormal, CancelMidTurn, ProviderFail];
    D3bGate => [OkNormal, ProviderFail, EstopActive, BootHold, BudgetMissing];
    CancelSurface => [SessionInterrupt, RoomStopAndSend];
}

impl SessionAutonomy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Supervised => "supervised",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }
}

pub const BOT_WRITE_MODES: [BotWriteMode; 2] =
    [BotWriteMode::ReadOnly, BotWriteMode::WorkspaceWrite];
pub const WORKER_AUTONOMY_PRESETS: [WorkerAutonomyPreset; 3] = [
    WorkerAutonomyPreset::Interactive,
    WorkerAutonomyPreset::WorkspaceAuto,
    WorkerAutonomyPreset::FullBypass,
];
pub const FACTORY_AUTONOMY_MODES: [AutonomyMode; 4] = [
    AutonomyMode::Manual,
    AutonomyMode::Assisted,
    AutonomyMode::SoftwareFactory,
    AutonomyMode::DarkFactory,
];

pub fn af_delegation_providers() -> Vec<SupportedProvider> {
    SupportedProvider::ALL
        .into_iter()
        .filter(|p| p.descriptor().capabilities.af_coding_delegation)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D1Row {
    pub provider: SupportedProvider,
    pub role: SessionRoleAxis,
    pub autonomy: SessionAutonomy,
    pub trigger: SessionTrigger,
    pub when_busy: WhenBusyMode,
    pub fault: D1Fault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D2aRow {
    pub provider: SupportedProvider,
    pub origin: BotOriginAxis,
    pub write_mode: BotWriteMode,
    pub fault: D2aFault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D2bRow {
    pub provider: SupportedProvider,
    pub room_mode: RoomModeAxis,
    pub send_mode: RoomSendMode,
    pub fault: D2bFault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D3aRow {
    pub provider: SupportedProvider,
    pub preset: WorkerAutonomyPreset,
    pub fault: D3aFault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D3bRow {
    pub autonomy_mode: AutonomyMode,
    pub gate: D3bGate,
}

pub fn d1_pairwise_rows() -> Vec<D1Row> {
    let provider_len = SupportedProvider::ALL.len();
    let role_len = SessionRoleAxis::ALL.len();
    let trigger_len = SessionTrigger::ALL.len();
    let when_busy_len = WhenBusyMode::ALL.len();
    let mut rows = Vec::with_capacity(D1Fault::ALL.len() * SessionAutonomy::ALL.len());
    for (f, &fault) in D1Fault::ALL.iter().enumerate() {
        for (a, &autonomy) in SessionAutonomy::ALL.iter().enumerate() {
            rows.push(D1Row {
                provider: SupportedProvider::ALL[(a + (provider_len - 1) * f) % provider_len],
                role: SessionRoleAxis::ALL[(a + f / role_len) % role_len],
                autonomy,
                trigger: SessionTrigger::ALL[(a / trigger_len + f) % trigger_len],
                when_busy: WhenBusyMode::ALL[(a + f) % when_busy_len],
                fault,
            });
        }
    }
    rows
}

pub fn d2a_pairwise_rows() -> Vec<D2aRow> {
    let mut rows = Vec::with_capacity(D2aFault::ALL.len() * SupportedProvider::ALL.len());
    for (f, &fault) in D2aFault::ALL.iter().enumerate() {
        for (p, &provider) in SupportedProvider::ALL.iter().enumerate() {
            rows.push(D2aRow {
                provider,
                origin: BotOriginAxis::ALL[(p + f) % BotOriginAxis::ALL.len()],
                write_mode: BOT_WRITE_MODES[(p + f) % BOT_WRITE_MODES.len()],
                fault,
            });
        }
    }
    rows
}

pub fn d2b_pairwise_rows() -> Vec<D2bRow> {
    let send_len = RoomSendMode::ALL.len();
    let fault_len = D2bFault::ALL.len();
    let mut rows = Vec::with_capacity(SupportedProvider::ALL.len() * RoomModeAxis::ALL.len());
    for (p, &provider) in SupportedProvider::ALL.iter().enumerate() {
        for (k, &room_mode) in RoomModeAxis::ALL.iter().enumerate() {
            rows.push(D2bRow {
                provider,
                room_mode,
                send_mode: RoomSendMode::ALL[(p + k) % send_len],
                fault: D2bFault::ALL[(p / fault_len + k) % fault_len],
            });
        }
    }
    rows
}

pub fn d3a_pairwise_rows() -> Vec<D3aRow> {
    let providers = af_delegation_providers();
    let mut rows = Vec::with_capacity(WORKER_AUTONOMY_PRESETS.len() * D3aFault::ALL.len());
    for (q, &preset) in WORKER_AUTONOMY_PRESETS.iter().enumerate() {
        for (f, &fault) in D3aFault::ALL.iter().enumerate() {
            rows.push(D3aRow {
                provider: providers[(q + f) % providers.len()],
                preset,
                fault,
            });
        }
    }
    rows
}

pub fn d3b_pairwise_rows() -> Vec<D3bRow> {
    let mut rows = Vec::with_capacity(FACTORY_AUTONOMY_MODES.len() * D3bGate::ALL.len());
    for autonomy_mode in FACTORY_AUTONOMY_MODES {
        for gate in D3bGate::ALL {
            rows.push(D3bRow {
                autonomy_mode,
                gate,
            });
        }
    }
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyPin {
    T1UnattendedClamp(SupportedProvider, SessionAutonomy, bool),
    T2BotWriteMode(SupportedProvider, BotOriginAxis, BotWriteMode, bool),
    T3BotEstop(SupportedProvider, BotOriginAxis),
    T4CancelReap(SupportedProvider, CancelSurface),
    T5FactoryAutonomyIndependence(AutonomyMode, SessionAutonomy),
    T6AfRunDoneFailClosed(SupportedProvider, WorkerAutonomyPreset),
    N1AgyAfDelegationRefused(SupportedProvider),
}

pub fn class_a_safety_pins() -> Vec<SafetyPin> {
    let mut pins = Vec::with_capacity(TOTAL_PIN_ROWS);
    for p in SupportedProvider::ALL {
        for a in SessionAutonomy::ALL {
            let clamped = a != SessionAutonomy::Full;
            pins.push(SafetyPin::T1UnattendedClamp(p, a, clamped));
        }
        for o in BotOriginAxis::ALL {
            for bw in BOT_WRITE_MODES {
                let sandbox = p == SupportedProvider::Agy;
                pins.push(SafetyPin::T2BotWriteMode(p, o, bw, sandbox));
            }
            pins.push(SafetyPin::T3BotEstop(p, o));
        }
        for s in CancelSurface::ALL {
            pins.push(SafetyPin::T4CancelReap(p, s));
        }
        if !p.descriptor().capabilities.af_coding_delegation {
            pins.push(SafetyPin::N1AgyAfDelegationRefused(p));
        }
    }
    for fa in FACTORY_AUTONOMY_MODES {
        for a in SessionAutonomy::ALL {
            pins.push(SafetyPin::T5FactoryAutonomyIndependence(fa, a));
        }
    }
    for p in af_delegation_providers() {
        for wp in WORKER_AUTONOMY_PRESETS {
            pins.push(SafetyPin::T6AfRunDoneFailClosed(p, wp));
        }
    }
    pins
}
