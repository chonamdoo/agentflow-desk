use std::collections::BTreeSet;

use af_desk_db::rooms::RoomSendMode as DbRoomSendMode;
use af_desk_db::settings::normalize_autonomy_level;
use af_desk_db::write_sessions::WhenBusyMode as DbWhenBusyMode;
use af_desk_server::bot_chat_runner::BotChatOrigin;
use af_desk_server::features::af_cli::cli::WorkerAutonomyPreset;
use af_desk_server::providers::{BotWriteMode, SupportedProvider};
use af_desk_server::room_runner::RoomModeKind;
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_factory_core::limits::AutonomyMode;

pub const TOTAL_PAIRWISE_ROWS: usize = 77;
pub const TOTAL_PIN_ROWS: usize = 84;
pub const TOTAL_MATRIX_ROWS: usize = TOTAL_PAIRWISE_ROWS + TOTAL_PIN_ROWS;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessClass {
    ClassA,
}

axis_enums! {
    WorkflowAxis => [SessionChat, BotDirect, BotRoutine, BotSessionMention, RoomStandup, RoomCoordinator, RoomPipeline, AfDelegation, FactoryTick];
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

impl SessionRoleAxis {
    pub const fn to_tool_profile(self) -> ToolProfile {
        match self {
            Self::Orchestrator => ToolProfile::ReadOnlyExplorer,
            Self::Task => ToolProfile::WriteWorker,
        }
    }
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

impl BotOriginAxis {
    pub const fn from_origin(origin: &BotChatOrigin) -> Self {
        match origin {
            BotChatOrigin::Direct => Self::Direct,
            BotChatOrigin::Routine | BotChatOrigin::WorkflowStep { .. } => Self::Routine,
            BotChatOrigin::Session { .. } => Self::SessionMention,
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

pub const fn worker_preset_index(preset: WorkerAutonomyPreset) -> usize {
    match preset {
        WorkerAutonomyPreset::Interactive => 0,
        WorkerAutonomyPreset::WorkspaceAuto => 1,
        WorkerAutonomyPreset::FullBypass => 2,
    }
}

pub fn matrix_providers() -> Vec<SupportedProvider> {
    SupportedProvider::ALL
        .into_iter()
        .filter(|p| {
            #[cfg(feature = "synthetic-provider")]
            {
                !matches!(
                    p,
                    SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal
                )
            }
            #[cfg(not(feature = "synthetic-provider"))]
            {
                let _ = p;
                true
            }
        })
        .collect()
}

pub fn af_delegation_providers() -> Vec<SupportedProvider> {
    matrix_providers()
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
    let providers = matrix_providers();
    let provider_len = providers.len();
    let role_len = SessionRoleAxis::ALL.len();
    let trigger_len = SessionTrigger::ALL.len();
    let when_busy_len = WhenBusyMode::ALL.len();
    let mut rows = Vec::with_capacity(D1Fault::ALL.len() * SessionAutonomy::ALL.len());
    for (f, &fault) in D1Fault::ALL.iter().enumerate() {
        for (a, &autonomy) in SessionAutonomy::ALL.iter().enumerate() {
            rows.push(D1Row {
                provider: providers[(a + (provider_len - 1) * f) % provider_len],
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
    let providers = matrix_providers();
    let mut rows = Vec::with_capacity(D2aFault::ALL.len() * providers.len());
    for (f, &fault) in D2aFault::ALL.iter().enumerate() {
        for (p, &provider) in providers.iter().enumerate() {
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
    let providers = matrix_providers();
    let send_len = RoomSendMode::ALL.len();
    let fault_len = D2bFault::ALL.len();
    let mut rows = Vec::with_capacity(providers.len() * RoomModeAxis::ALL.len());
    for (p, &provider) in providers.iter().enumerate() {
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

impl SafetyPin {
    pub const fn harness_class(self) -> HarnessClass {
        match self {
            Self::T1UnattendedClamp(..)
            | Self::T2BotWriteMode(..)
            | Self::T3BotEstop(..)
            | Self::T4CancelReap(..)
            | Self::T5FactoryAutonomyIndependence(..)
            | Self::T6AfRunDoneFailClosed(..)
            | Self::N1AgyAfDelegationRefused(..) => HarnessClass::ClassA,
        }
    }
}

pub fn class_a_safety_pins() -> Vec<SafetyPin> {
    let mut pins = Vec::with_capacity(TOTAL_PIN_ROWS);
    for p in matrix_providers() {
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

pub fn verify_production_enum_exhaustiveness() {
    for p in SupportedProvider::ALL {
        let can_delegate = match p {
            SupportedProvider::Claude | SupportedProvider::Codex => true,
            SupportedProvider::Agy | SupportedProvider::Grok => false,
            #[cfg(feature = "synthetic-provider")]
            SupportedProvider::Synthetic => true,
            #[cfg(feature = "synthetic-provider")]
            SupportedProvider::SyntheticLocal => false,
        };
        assert_eq!(
            p.descriptor().capabilities.af_coding_delegation,
            can_delegate
        );
    }
    let check_profile = |p: ToolProfile| match p {
        ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer | ToolProfile::WriteWorker => true,
    };
    let check_policy = |p: TurnPermissionPolicy| match p {
        TurnPermissionPolicy::ReadOnly
        | TurnPermissionPolicy::UnattendedReject
        | TurnPermissionPolicy::BotWorkspaceWrite
        | TurnPermissionPolicy::Supervised
        | TurnPermissionPolicy::WorkspaceAutoEdit
        | TurnPermissionPolicy::FullBypass => true,
    };
    assert!(
        check_profile(ToolProfile::NoTools)
            && check_policy(TurnPermissionPolicy::BotWorkspaceWrite)
    );
    for a in SessionAutonomy::ALL {
        assert_eq!(normalize_autonomy_level(Some(a.as_str())), Some(a.as_str()));
    }
    for m in BOT_WRITE_MODES {
        let s = match m {
            BotWriteMode::ReadOnly => "read_only",
            BotWriteMode::WorkspaceWrite => "workspace_write",
        };
        assert_eq!(m.as_str(), s);
    }
    for wp in WORKER_AUTONOMY_PRESETS {
        let i = match wp {
            WorkerAutonomyPreset::Interactive => 0,
            WorkerAutonomyPreset::WorkspaceAuto => 1,
            WorkerAutonomyPreset::FullBypass => 2,
        };
        assert_eq!(worker_preset_index(wp), i);
    }
    for fa in FACTORY_AUTONOMY_MODES {
        let auto = match fa {
            AutonomyMode::Manual | AutonomyMode::Assisted => false,
            AutonomyMode::SoftwareFactory | AutonomyMode::DarkFactory => true,
        };
        assert_eq!(fa.is_autonomous_factory(), auto);
    }
    let origins = [
        (BotChatOrigin::Direct, BotOriginAxis::Direct),
        (BotChatOrigin::Routine, BotOriginAxis::Routine),
    ];
    for (o, expected) in origins {
        assert_eq!(BotOriginAxis::from_origin(&o), expected);
    }
    let mut seen_room_modes = BTreeSet::new();
    for kind in [
        RoomModeKind::Standup,
        RoomModeKind::Coordinator,
        RoomModeKind::Pipeline,
    ] {
        let axis = match kind {
            RoomModeKind::Standup => RoomModeAxis::Standup,
            RoomModeKind::Coordinator => RoomModeAxis::Coordinator,
            RoomModeKind::Pipeline => RoomModeAxis::Pipeline,
        };
        assert_eq!(RoomModeAxis::ALL[axis as usize], axis);
        assert!(seen_room_modes.insert(axis as usize));
    }
    assert_eq!(seen_room_modes.len(), RoomModeAxis::ALL.len());
    for axis in RoomModeAxis::ALL {
        let prod = match axis {
            RoomModeAxis::Standup => RoomModeKind::Standup,
            RoomModeAxis::Coordinator => RoomModeKind::Coordinator,
            RoomModeAxis::Pipeline => RoomModeKind::Pipeline,
        };
        let back = match prod {
            RoomModeKind::Standup => RoomModeAxis::Standup,
            RoomModeKind::Coordinator => RoomModeAxis::Coordinator,
            RoomModeKind::Pipeline => RoomModeAxis::Pipeline,
        };
        assert_eq!(back, axis);
    }
    let mut seen_room_send_modes = BTreeSet::new();
    for mode in [
        DbRoomSendMode::Default,
        DbRoomSendMode::Steer,
        DbRoomSendMode::StopAndSend,
        DbRoomSendMode::Queue,
    ] {
        let mapped = match mode {
            DbRoomSendMode::Default | DbRoomSendMode::Queue => None,
            DbRoomSendMode::Steer => Some(RoomSendMode::Steer),
            DbRoomSendMode::StopAndSend => Some(RoomSendMode::StopAndSend),
        };
        if let Some(axis) = mapped {
            assert_eq!(RoomSendMode::ALL[axis as usize], axis);
            assert!(seen_room_send_modes.insert(axis as usize));
        }
    }
    assert_eq!(seen_room_send_modes.len(), RoomSendMode::ALL.len());
    for axis in RoomSendMode::ALL {
        let prod = match axis {
            RoomSendMode::Steer => DbRoomSendMode::Steer,
            RoomSendMode::StopAndSend => DbRoomSendMode::StopAndSend,
        };
        let back = match prod {
            DbRoomSendMode::Default | DbRoomSendMode::Queue => None,
            DbRoomSendMode::Steer => Some(RoomSendMode::Steer),
            DbRoomSendMode::StopAndSend => Some(RoomSendMode::StopAndSend),
        };
        assert_eq!(back, Some(axis));
    }
    let mut seen_when_busy_modes = BTreeSet::new();
    for mode in DbWhenBusyMode::ALL {
        let axis = match mode {
            DbWhenBusyMode::Queue => WhenBusyMode::Queue,
            DbWhenBusyMode::Reject => WhenBusyMode::Reject,
            DbWhenBusyMode::Steer => WhenBusyMode::Steer,
            DbWhenBusyMode::Interrupt => WhenBusyMode::Interrupt,
        };
        assert_eq!(WhenBusyMode::ALL[axis as usize], axis);
        assert!(seen_when_busy_modes.insert(axis as usize));
        assert_eq!(
            DbWhenBusyMode::from_wire_str(mode.as_wire_str()),
            Some(mode)
        );
    }
    assert_eq!(seen_when_busy_modes.len(), WhenBusyMode::ALL.len());
    assert_eq!(DbWhenBusyMode::ALL.len(), WhenBusyMode::ALL.len());
    for axis in WhenBusyMode::ALL {
        let prod = match axis {
            WhenBusyMode::Queue => DbWhenBusyMode::Queue,
            WhenBusyMode::Reject => DbWhenBusyMode::Reject,
            WhenBusyMode::Steer => DbWhenBusyMode::Steer,
            WhenBusyMode::Interrupt => DbWhenBusyMode::Interrupt,
        };
        let back = match prod {
            DbWhenBusyMode::Queue => WhenBusyMode::Queue,
            DbWhenBusyMode::Reject => WhenBusyMode::Reject,
            DbWhenBusyMode::Steer => WhenBusyMode::Steer,
            DbWhenBusyMode::Interrupt => WhenBusyMode::Interrupt,
        };
        assert_eq!(back, axis);
        assert_eq!(
            DbWhenBusyMode::from_wire_str(prod.as_wire_str()),
            Some(prod)
        );
    }
    assert_eq!(DbWhenBusyMode::from_wire_str("unknown"), None);
}
