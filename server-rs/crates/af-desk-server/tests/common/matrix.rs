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

pub const TOTAL_PAIRWISE_ROWS: usize = 70;
pub const TOTAL_EXPECTED_PAIRS: usize = 294;
pub const TOTAL_PIN_ROWS: usize = 68;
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
    ClassB,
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

impl D1Fault {
    pub const fn harness_class(self) -> HarnessClass {
        match self {
            Self::OkNormal | Self::OkResume | Self::CancelMidTurn | Self::ProviderFail => {
                HarnessClass::ClassA
            }
            Self::ClassBOff => HarnessClass::ClassB,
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

pub const fn bot_write_mode_index(mode: BotWriteMode) -> usize {
    match mode {
        BotWriteMode::ReadOnly => 0,
        BotWriteMode::WorkspaceWrite => 1,
    }
}

pub const fn worker_preset_index(preset: WorkerAutonomyPreset) -> usize {
    match preset {
        WorkerAutonomyPreset::Interactive => 0,
        WorkerAutonomyPreset::WorkspaceAuto => 1,
        WorkerAutonomyPreset::FullBypass => 2,
    }
}

pub const fn factory_autonomy_index(mode: AutonomyMode) -> usize {
    match mode {
        AutonomyMode::Manual => 0,
        AutonomyMode::Assisted => 1,
        AutonomyMode::SoftwareFactory => 2,
        AutonomyMode::DarkFactory => 3,
    }
}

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

impl D1Row {
    pub const fn indices(self) -> [usize; 6] {
        [
            self.provider.ordinal(),
            self.role as usize,
            self.autonomy as usize,
            self.trigger as usize,
            self.when_busy as usize,
            self.fault as usize,
        ]
    }
}

impl D2aRow {
    pub const fn indices(self) -> [usize; 4] {
        [
            self.provider.ordinal(),
            self.origin as usize,
            bot_write_mode_index(self.write_mode),
            self.fault as usize,
        ]
    }
}

impl D2bRow {
    pub const fn indices(self) -> [usize; 4] {
        [
            self.provider.ordinal(),
            self.room_mode as usize,
            self.send_mode as usize,
            self.fault as usize,
        ]
    }
}

impl D3aRow {
    pub fn indices(self) -> Option<[usize; 3]> {
        let p = af_delegation_providers()
            .into_iter()
            .position(|c| c == self.provider)?;
        Some([p, worker_preset_index(self.preset), self.fault as usize])
    }

    pub const fn is_valid(self) -> bool {
        self.provider.descriptor().capabilities.af_coding_delegation
    }
}

impl D3bRow {
    pub const fn indices(self) -> [usize; 2] {
        [
            factory_autonomy_index(self.autonomy_mode),
            self.gate as usize,
        ]
    }
}

pub const D1_SIZES: [usize; 6] = [
    SupportedProvider::ALL.len(),
    SessionRoleAxis::ALL.len(),
    SessionAutonomy::ALL.len(),
    SessionTrigger::ALL.len(),
    WhenBusyMode::ALL.len(),
    D1Fault::ALL.len(),
];
pub const D2A_SIZES: [usize; 4] = [
    SupportedProvider::ALL.len(),
    BotOriginAxis::ALL.len(),
    BOT_WRITE_MODES.len(),
    D2aFault::ALL.len(),
];
pub const D2B_SIZES: [usize; 4] = [
    SupportedProvider::ALL.len(),
    RoomModeAxis::ALL.len(),
    RoomSendMode::ALL.len(),
    D2bFault::ALL.len(),
];
pub const D3B_SIZES: [usize; 2] = [FACTORY_AUTONOMY_MODES.len(), D3bGate::ALL.len()];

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
pub struct CoverageReport {
    pub expected_pairs: usize,
    pub covered_pairs: usize,
    pub missing_pairs: usize,
}

impl CoverageReport {
    pub const fn is_complete(&self) -> bool {
        self.missing_pairs == 0 && self.covered_pairs == self.expected_pairs
    }
}

pub fn check_pairwise_coverage<const K: usize>(
    domain_sizes: [usize; K],
    rows: &[[usize; K]],
) -> CoverageReport {
    let mut expected = BTreeSet::new();
    for i in 0..K {
        for j in (i + 1)..K {
            for vi in 0..domain_sizes[i] {
                for vj in 0..domain_sizes[j] {
                    expected.insert((i, vi, j, vj));
                }
            }
        }
    }
    let mut covered = BTreeSet::new();
    for row in rows {
        for i in 0..K {
            assert!(row[i] < domain_sizes[i]);
            for j in (i + 1)..K {
                covered.insert((i, row[i], j, row[j]));
            }
        }
    }
    let covered_pairs = expected.intersection(&covered).count();
    let expected_pairs = expected.len();
    CoverageReport {
        expected_pairs,
        covered_pairs,
        missing_pairs: expected_pairs.saturating_sub(covered_pairs),
    }
}

pub fn invalid_pairwise_cells() -> Vec<String> {
    d3a_pairwise_rows()
        .iter()
        .enumerate()
        .filter(|(_, row)| !row.is_valid())
        .map(|(i, row)| format!("D3a row {i} invalid provider {}", row.provider.id()))
        .collect()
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

pub fn verify_production_enum_exhaustiveness() {
    for p in SupportedProvider::ALL {
        let can_delegate = match p {
            SupportedProvider::Claude | SupportedProvider::Codex => true,
            SupportedProvider::Agy => false,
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
