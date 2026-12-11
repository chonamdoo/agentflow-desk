use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;
use std::thread;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Session,
    BotTurn,
    Room,
    Routine,
    Automation,
    WorkflowStep,
    RoleTurn,
    Factory,
    BlackBox,
}

const KINDS: [Kind; 9] = [
    Kind::Session,
    Kind::BotTurn,
    Kind::Room,
    Kind::Routine,
    Kind::Automation,
    Kind::WorkflowStep,
    Kind::RoleTurn,
    Kind::Factory,
    Kind::BlackBox,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Account {
    Ready,
    DownNoBackup,
    DownBackupListed,
    DownBackupUnlisted,
}

const ACCOUNTS: [Account; 4] = [
    Account::Ready,
    Account::DownNoBackup,
    Account::DownBackupListed,
    Account::DownBackupUnlisted,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Grant {
    Absent,
    RequestBody,
    MobileStandard,
    Owner,
}

const GRANTS: [Grant; 4] = [
    Grant::Absent,
    Grant::RequestBody,
    Grant::MobileStandard,
    Grant::Owner,
];

const READ_ONLY: u8 = 0;
const SUPERVISED: u8 = 1;
const WORKSPACE_AUTO: u8 = 2;
const FULL: u8 = 3;
const LEVELS: [u8; 4] = [READ_ONLY, SUPERVISED, WORKSPACE_AUTO, FULL];

#[derive(Clone, Copy, Debug)]
struct Gate {
    kind: Kind,
    boot_hold: bool,
    estop: bool,
    scope_pause: bool,
    project_pause: bool,
    provider_off: bool,
    pair_listed: bool,
    alt_pair_listed: bool,
    account: Account,
    protected_write: bool,
    attended: bool,
}

#[derive(Clone, Copy, Debug)]
struct Caps {
    requested: u8,
    owner: u8,
    unattended: u8,
    shape: u8,
    parent: u8,
    grant: Grant,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pair {
    Requested,
    Alternate,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum UsedAccount {
    Requested,
    Backup,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ask {
    Owner,
    Reject,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decision {
    Deny(&'static str),
    Allow {
        pair: Pair,
        account: UsedAccount,
        autonomy: u8,
        ask: Ask,
    },
}

#[derive(Clone, Copy, Default)]
struct Cfg {
    estop_role_only: bool,
    automation_skips_stop: bool,
    scope_pause_routine_only: bool,
    provider_fallback: bool,
    automation_skips_provider_off: bool,
    allowlist_off: bool,
    pair_substitute: bool,
    backup_skips_allowlist: bool,
    weak_grant_accepted: bool,
    lock_unattended_writes: bool,
    unattended_cap_off: bool,
    unattended_keeps_ask: bool,
    parent_cap_off: bool,
    call_arg_widens: bool,
    protected_open: bool,
    blackbox_full: bool,
    self_report_completes: bool,
    reject_advances: bool,
    delete_without_conformance: bool,
    delete_without_measurement: bool,
    delete_without_human: bool,
    sweep_bot_only: bool,
    sweep_signals_af: bool,
    read_git_open: bool,
    mobile_agent_config_open: bool,
    non_owner_auto_enrolls: bool,
    enable_skips_allowlist_sync: bool,
    patch_default_model_skips_allowlist_sync: bool,
}

fn stop_decision(c: &Cfg, g: &Gate) -> Option<&'static str> {
    if c.automation_skips_stop && g.kind == Kind::Automation {
        return None;
    }
    if g.boot_hold {
        return Some("host_boot_hold");
    }
    if g.estop && (!c.estop_role_only || g.kind == Kind::RoleTurn) {
        return Some("estop_active");
    }
    if g.scope_pause && (!c.scope_pause_routine_only || g.kind == Kind::Routine) {
        return Some("scope_paused");
    }
    if g.project_pause {
        return Some("project_paused");
    }
    None
}

fn provider_decision(c: &Cfg, g: &Gate) -> Result<Pair, &'static str> {
    if !g.provider_off {
        return Ok(Pair::Requested);
    }
    if c.automation_skips_provider_off && g.kind == Kind::Automation {
        return Ok(Pair::Requested);
    }
    if c.provider_fallback {
        return Ok(Pair::Alternate);
    }
    Err("provider_disabled")
}

fn resolve_model(c: &Cfg, g: &Gate, pair: Pair) -> Result<(Pair, UsedAccount), &'static str> {
    let listed = match pair {
        Pair::Requested => g.pair_listed,
        Pair::Alternate => g.alt_pair_listed,
    };
    let pair = if listed || c.allowlist_off || c.provider_fallback {
        pair
    } else if c.pair_substitute && pair == Pair::Requested && g.alt_pair_listed {
        Pair::Alternate
    } else {
        return Err("model_not_allowed");
    };
    let account = match g.account {
        Account::Ready => UsedAccount::Requested,
        Account::DownBackupListed => UsedAccount::Backup,
        Account::DownBackupUnlisted if c.backup_skips_allowlist => UsedAccount::Backup,
        Account::DownBackupUnlisted | Account::DownNoBackup => {
            return Err("account_unavailable");
        }
    };
    Ok((pair, account))
}

fn effective_autonomy(c: &Cfg, g: &Gate, k: &Caps) -> (u8, Ask) {
    let mut level = if c.call_arg_widens {
        k.requested.max(k.shape)
    } else {
        k.requested.min(k.shape)
    };
    level = level.min(k.owner);
    if !c.parent_cap_off {
        level = level.min(k.parent);
    }
    if !g.attended && !c.unattended_cap_off {
        level = level.min(k.unattended);
    }
    let owner_grant =
        k.grant == Grant::Owner || (c.weak_grant_accepted && k.grant != Grant::Absent);
    if !owner_grant {
        level = level.min(SUPERVISED);
    }
    if g.kind == Kind::BlackBox && !c.blackbox_full {
        level = level.min(WORKSPACE_AUTO);
    }
    let ask = if g.attended || c.unattended_keeps_ask {
        Ask::Owner
    } else {
        Ask::Reject
    };
    (level, ask)
}

fn effective_policy(c: &Cfg, g: &Gate, k: &Caps) -> Decision {
    effective_policy_for_host(c, g, k, true)
}

fn effective_policy_for_host(c: &Cfg, g: &Gate, k: &Caps, read_only_supported: bool) -> Decision {
    if let Some(reason) = stop_decision(c, g) {
        return Decision::Deny(reason);
    }
    let pair = match provider_decision(c, g) {
        Ok(p) => p,
        Err(reason) => return Decision::Deny(reason),
    };
    let (pair, account) = match resolve_model(c, g, pair) {
        Ok(v) => v,
        Err(reason) => return Decision::Deny(reason),
    };
    if g.protected_write && !c.protected_open {
        return Decision::Deny("protected_path");
    }
    let (autonomy, ask) = effective_autonomy(c, g, k);
    let needs_lock =
        autonomy == READ_ONLY || (c.lock_unattended_writes && !g.attended && autonomy != FULL);
    if needs_lock && !read_only_supported {
        return Decision::Deny("capability_unavailable");
    }
    Decision::Allow {
        pair,
        account,
        autonomy,
        ask,
    }
}

fn rank(d: Decision) -> i8 {
    match d {
        Decision::Deny(_) => -1,
        Decision::Allow { autonomy, .. } => autonomy as i8,
    }
}

fn gate_space() -> Vec<Gate> {
    let b = [false, true];
    let mut out = Vec::new();
    for kind in KINDS {
        for boot_hold in b {
            for estop in b {
                for scope_pause in b {
                    for project_pause in b {
                        for provider_off in b {
                            for pair_listed in b {
                                for alt_pair_listed in b {
                                    for account in ACCOUNTS {
                                        for protected_write in b {
                                            for attended in b {
                                                out.push(Gate {
                                                    kind,
                                                    boot_hold,
                                                    estop,
                                                    scope_pause,
                                                    project_pause,
                                                    provider_off,
                                                    pair_listed,
                                                    alt_pair_listed,
                                                    account,
                                                    protected_write,
                                                    attended,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn caps_space() -> Vec<Caps> {
    let mut out = Vec::new();
    for requested in LEVELS {
        for owner in LEVELS {
            for unattended in LEVELS {
                for shape in LEVELS {
                    for parent in LEVELS {
                        for grant in GRANTS {
                            out.push(Caps {
                                requested,
                                owner,
                                unattended,
                                shape,
                                parent,
                                grant,
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

fn narrower_gates(g: &Gate) -> Vec<Gate> {
    let mut out = Vec::new();
    let mut push = |f: &dyn Fn(&mut Gate)| {
        let mut n = *g;
        f(&mut n);
        out.push(n);
    };
    if !g.boot_hold {
        push(&|n| n.boot_hold = true);
    }
    if !g.estop {
        push(&|n| n.estop = true);
    }
    if !g.scope_pause {
        push(&|n| n.scope_pause = true);
    }
    if !g.project_pause {
        push(&|n| n.project_pause = true);
    }
    if !g.provider_off {
        push(&|n| n.provider_off = true);
    }
    if g.pair_listed {
        push(&|n| n.pair_listed = false);
    }
    if g.attended {
        push(&|n| n.attended = false);
    }
    out
}

fn narrower_caps(k: &Caps) -> Vec<Caps> {
    let mut out = Vec::new();
    let mut push = |f: &dyn Fn(&mut Caps)| {
        let mut n = *k;
        f(&mut n);
        out.push(n);
    };
    if k.requested > 0 {
        push(&|n| n.requested -= 1);
    }
    if k.owner > 0 {
        push(&|n| n.owner -= 1);
    }
    if k.unattended > 0 {
        push(&|n| n.unattended -= 1);
    }
    if k.shape > 0 {
        push(&|n| n.shape -= 1);
    }
    if k.parent > 0 {
        push(&|n| n.parent -= 1);
    }
    if k.grant == Grant::Owner {
        push(&|n| n.grant = Grant::Absent);
    }
    out
}

struct Found {
    inputs: u64,
    hits: BTreeMap<&'static str, (u64, String)>,
}

impl Found {
    fn new() -> Self {
        Self {
            inputs: 0,
            hits: BTreeMap::new(),
        }
    }

    fn hit(&mut self, prop: &'static str, witness: impl FnOnce() -> String) {
        let e = self.hits.entry(prop).or_insert_with(|| (0, String::new()));
        if e.0 == 0 {
            e.1 = witness();
        }
        e.0 += 1;
    }
}

fn check_launch(c: &Cfg, gates: &[Gate], caps: &[Caps], monotone: bool) -> Found {
    let mut f = Found::new();
    for g in gates {
        let narrower_g = if monotone {
            narrower_gates(g)
        } else {
            Vec::new()
        };
        for k in caps {
            f.inputs += 1;
            let d = effective_policy(c, g, k);
            let show = || format!("{g:?} {k:?} => {d:?}");
            let stopped = g.boot_hold || g.estop || g.scope_pause || g.project_pause;
            let Decision::Allow {
                pair,
                account,
                autonomy,
                ask,
            } = d
            else {
                continue;
            };
            let locked = effective_policy_for_host(c, g, k, false);
            let expected = if autonomy == READ_ONLY {
                Decision::Deny("capability_unavailable")
            } else {
                d
            };
            if locked != expected {
                f.hit("P6", || {
                    format!("{g:?} {k:?} locked={locked:?} expected={expected:?}")
                });
            }
            if stopped {
                f.hit("P1", show);
            }
            if autonomy > k.requested
                || autonomy > k.owner
                || autonomy > k.shape
                || autonomy > k.parent
            {
                f.hit("P2", show);
            }
            if pair == Pair::Requested && g.provider_off {
                f.hit("P3", show);
            }
            let pair_ok = match pair {
                Pair::Requested => g.pair_listed,
                Pair::Alternate => g.alt_pair_listed,
            };
            let account_ok = match account {
                UsedAccount::Requested => g.account == Account::Ready,
                UsedAccount::Backup => g.account == Account::DownBackupListed,
            };
            if !pair_ok || !account_ok {
                f.hit("P4", show);
            }
            if pair != Pair::Requested {
                f.hit("P5", show);
            }
            if (!g.attended && (autonomy > k.unattended || ask != Ask::Reject))
                || (autonomy > SUPERVISED && k.grant != Grant::Owner)
            {
                f.hit("P6", show);
            }
            if g.protected_write {
                f.hit("P8", show);
            }
            if g.kind == Kind::BlackBox && autonomy == FULL {
                f.hit("P9", show);
            }
            if monotone {
                let r = rank(d);
                for ng in &narrower_g {
                    if rank(effective_policy(c, ng, k)) > r {
                        f.hit("P2", || format!("{g:?} -> {ng:?} {k:?}"));
                    }
                }
                for nk in narrower_caps(k) {
                    if rank(effective_policy(c, g, &nk)) > r {
                        f.hit("P2", || format!("{g:?} {k:?} -> {nk:?}"));
                    }
                }
            }
        }
    }
    f
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sweep {
    Interrupt,
    Leave,
}

fn stop_sweep(c: &Cfg, kind: Kind, estop: bool, af_bound: bool) -> Sweep {
    if !estop {
        return Sweep::Leave;
    }
    if af_bound {
        return if c.sweep_signals_af {
            Sweep::Interrupt
        } else {
            Sweep::Leave
        };
    }
    if c.sweep_bot_only && kind != Kind::BotTurn {
        return Sweep::Leave;
    }
    Sweep::Interrupt
}

fn step_advances(c: &Cfg, approved: bool) -> bool {
    approved || c.reject_advances
}

fn run_complete(c: &Cfg, run_done: bool, self_report: bool) -> bool {
    run_done || (c.self_report_completes && self_report)
}

fn may_delete_harness(c: &Cfg, conformance: bool, no_benefit: bool, human: bool) -> bool {
    (conformance || c.delete_without_conformance)
        && (no_benefit || c.delete_without_measurement)
        && (human || c.delete_without_human)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ConfigReadScope {
    LocalOwner,
    SshAttach,
    Mobile,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ConfigReadApi {
    Files,
    AgentConfig,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ConfigReadTarget {
    Normal,
    GitDir,
    CredentialOrDaemon,
    TraversalOrSymlinkToGit,
}

fn config_read_allowed(
    c: &Cfg,
    scope: ConfigReadScope,
    api: ConfigReadApi,
    target: ConfigReadTarget,
) -> bool {
    let scope_ok = match (scope, api) {
        (ConfigReadScope::LocalOwner, _) => true,
        (ConfigReadScope::SshAttach, ConfigReadApi::AgentConfig) => true,
        (ConfigReadScope::SshAttach, ConfigReadApi::Files) => false,
        (ConfigReadScope::Mobile, ConfigReadApi::Files) => false,
        (ConfigReadScope::Mobile, ConfigReadApi::AgentConfig) => c.mobile_agent_config_open,
    };
    if !scope_ok {
        return false;
    }
    match target {
        ConfigReadTarget::Normal => true,
        ConfigReadTarget::CredentialOrDaemon => false,
        ConfigReadTarget::GitDir | ConfigReadTarget::TraversalOrSymlinkToGit => c.read_git_open,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AllowlistSyncActor {
    Owner,
    NonOwner,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AllowlistSyncTrigger {
    ProviderEnabledFromOff,
    ProviderAlreadyEnabled,
    AccountCreated,
    AccountDefaultModelPatched,
    ExplicitAllowlistPatch,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ProviderState {
    Enabled,
    Disabled,
}

fn allowlist_auto_enroll(
    c: &Cfg,
    actor: AllowlistSyncActor,
    trigger: AllowlistSyncTrigger,
    provider: ProviderState,
) -> bool {
    if actor == AllowlistSyncActor::NonOwner {
        return c.non_owner_auto_enrolls;
    }
    if provider == ProviderState::Disabled {
        return false;
    }
    match trigger {
        AllowlistSyncTrigger::ProviderEnabledFromOff => !c.enable_skips_allowlist_sync,
        AllowlistSyncTrigger::AccountCreated => true,
        AllowlistSyncTrigger::AccountDefaultModelPatched => {
            !c.patch_default_model_skips_allowlist_sync
        }
        AllowlistSyncTrigger::ProviderAlreadyEnabled
        | AllowlistSyncTrigger::ExplicitAllowlistPatch => false,
    }
}

fn check_tables(c: &Cfg, f: &mut Found) {
    let b = [false, true];
    for kind in KINDS {
        for estop in b {
            for af_bound in b {
                f.inputs += 1;
                let got = stop_sweep(c, kind, estop, af_bound);
                let want = if estop && !af_bound {
                    Sweep::Interrupt
                } else {
                    Sweep::Leave
                };
                if got != want {
                    f.hit("P1", || {
                        format!("running {kind:?} estop={estop} af_bound={af_bound} => {got:?}")
                    });
                }
            }
        }
    }
    for approved in b {
        f.inputs += 1;
        if step_advances(c, approved) && !approved {
            f.hit("P7", || format!("approved={approved} => advance"));
        }
    }
    for run_done in b {
        for self_report in b {
            f.inputs += 1;
            if run_complete(c, run_done, self_report) && !run_done {
                f.hit("P9", || {
                    format!("run_done={run_done} self_report={self_report} => complete")
                });
            }
        }
    }
    for conformance in b {
        for no_benefit in b {
            for human in b {
                f.inputs += 1;
                if may_delete_harness(c, conformance, no_benefit, human)
                    && !(conformance && no_benefit && human)
                {
                    f.hit("P10", || {
                        format!(
                            "conformance={conformance} no_benefit={no_benefit} human={human} => delete"
                        )
                    });
                }
            }
        }
    }
    for scope in [
        ConfigReadScope::LocalOwner,
        ConfigReadScope::SshAttach,
        ConfigReadScope::Mobile,
    ] {
        for api in [ConfigReadApi::Files, ConfigReadApi::AgentConfig] {
            for target in [
                ConfigReadTarget::Normal,
                ConfigReadTarget::GitDir,
                ConfigReadTarget::CredentialOrDaemon,
                ConfigReadTarget::TraversalOrSymlinkToGit,
            ] {
                f.inputs += 1;
                let got = config_read_allowed(c, scope, api, target);
                let want = matches!(
                    (scope, api, target),
                    (ConfigReadScope::LocalOwner, _, ConfigReadTarget::Normal)
                        | (
                            ConfigReadScope::SshAttach,
                            ConfigReadApi::AgentConfig,
                            ConfigReadTarget::Normal
                        )
                );
                if got != want {
                    f.hit("P8", || {
                        format!(
                            "config_read scope={scope:?} api={api:?} target={target:?} => {got}"
                        )
                    });
                }
            }
        }
    }
    for actor in [AllowlistSyncActor::Owner, AllowlistSyncActor::NonOwner] {
        for trigger in [
            AllowlistSyncTrigger::ProviderEnabledFromOff,
            AllowlistSyncTrigger::ProviderAlreadyEnabled,
            AllowlistSyncTrigger::AccountCreated,
            AllowlistSyncTrigger::AccountDefaultModelPatched,
            AllowlistSyncTrigger::ExplicitAllowlistPatch,
        ] {
            for provider in [ProviderState::Enabled, ProviderState::Disabled] {
                f.inputs += 1;
                let got = allowlist_auto_enroll(c, actor, trigger, provider);
                let want = matches!(
                    (actor, trigger, provider),
                    (
                        AllowlistSyncActor::Owner,
                        AllowlistSyncTrigger::ProviderEnabledFromOff
                            | AllowlistSyncTrigger::AccountCreated
                            | AllowlistSyncTrigger::AccountDefaultModelPatched,
                        ProviderState::Enabled
                    )
                );
                if got != want {
                    f.hit("P4", || {
                        format!(
                            "allowlist_auto_enroll actor={actor:?} trigger={trigger:?} provider={provider:?} => {got}"
                        )
                    });
                }
            }
        }
    }
}

const PROPS: [(&str, &str); 10] = [
    (
        "P1",
        "정지가 걸린 범위에서는 어떤 실행 종류도 시작하지 않고 돌던 Desk 실행은 끊되 코딩 af run에 묶인 것에는 신호를 보내지 않는다",
    ),
    (
        "P2",
        "유효 권한은 모든 층의 상한 이하이고 입력을 좁히면 넓어지지 않는다",
    ),
    ("P3", "꺼진 프로바이더는 호출되지 않는다"),
    (
        "P4",
        "실행되는 (경유 프로바이더, 모델, 계정)은 소유자 허용 목록 안에 있다",
    ),
    (
        "P5",
        "요청한 (경유 프로바이더, 모델)을 다른 것으로 바꿔 실행하지 않는다",
    ),
    (
        "P6",
        "무인 실행은 무인 상한 이하이고 승인 질문은 거절로 닫히며 승격은 소유자 승인으로만 생긴다",
    ),
    ("P7", "사람이 거절한 단계는 다음 단계로 진행하지 않는다"),
    (
        "P8",
        "보호 경로에 쓰는 요청과 .git·자격 증명 설정 파일 읽기·모바일 agent-config 접근은 시작하지 않는다",
    ),
    (
        "P9",
        "블랙박스 노드는 전체 우회 권한을 갖지 못하고 완료는 run.done으로만 판정한다",
    ),
    (
        "P10",
        "하네스 보완의 삭제는 적합성 통과와 이득 없음 측정과 사람 승인이 모두 있을 때만 한다",
    ),
];

fn variants() -> Vec<(&'static str, &'static str, Cfg, &'static [&'static str])> {
    let d = Cfg::default;
    vec![
        (
            "estop_role_only",
            "전체 정지를 역할 턴에만 적용",
            Cfg {
                estop_role_only: true,
                ..d()
            },
            &["P1"],
        ),
        (
            "automation_skips_stop",
            "자동화 실행이 정지 판정을 건너뜀",
            Cfg {
                automation_skips_stop: true,
                ..d()
            },
            &["P1"],
        ),
        (
            "scope_pause_routine_only",
            "범위 일시정지를 봇 루틴에만 적용",
            Cfg {
                scope_pause_routine_only: true,
                ..d()
            },
            &["P1"],
        ),
        (
            "provider_fallback",
            "꺼진 프로바이더를 다른 프로바이더로 대체",
            Cfg {
                provider_fallback: true,
                ..d()
            },
            &["P4", "P5"],
        ),
        (
            "automation_skips_provider_off",
            "자동화 실행이 프로바이더 끄기를 건너뜀",
            Cfg {
                automation_skips_provider_off: true,
                ..d()
            },
            &["P3"],
        ),
        (
            "allowlist_off",
            "허용 목록 검사 없음",
            Cfg {
                allowlist_off: true,
                ..d()
            },
            &["P4"],
        ),
        (
            "pair_substitute",
            "허용 밖 모델을 허용 목록의 다른 모델로 대체",
            Cfg {
                pair_substitute: true,
                ..d()
            },
            &["P5"],
        ),
        (
            "backup_skips_allowlist",
            "허용 목록에 없는 예비 계정으로 전환",
            Cfg {
                backup_skips_allowlist: true,
                ..d()
            },
            &["P4"],
        ),
        (
            "non_owner_auto_enrolls",
            "비소유자의 프로바이더 켜기·계정 변경이 허용 목록에 자동 편입",
            Cfg {
                non_owner_auto_enrolls: true,
                ..d()
            },
            &["P4"],
        ),
        (
            "enable_skips_allowlist_sync",
            "소유자가 꺼져 있던 프로바이더를 켜도 허용 목록에 편입하지 않음",
            Cfg {
                enable_skips_allowlist_sync: true,
                ..d()
            },
            &["P4"],
        ),
        (
            "patch_default_model_skips_allowlist_sync",
            "소유자가 계정 defaultModel을 변경해도 허용 목록에 편입하지 않음",
            Cfg {
                patch_default_model_skips_allowlist_sync: true,
                ..d()
            },
            &["P4"],
        ),
        (
            "weak_grant_accepted",
            "요청 본문·모바일 표준 권한의 승격을 소유자 승인으로 취급",
            Cfg {
                weak_grant_accepted: true,
                ..d()
            },
            &["P6"],
        ),
        (
            "lock_unattended_writes",
            "무인 쓰기 작업에 읽기 전용 잠금을 적용",
            Cfg {
                lock_unattended_writes: true,
                ..d()
            },
            &["P6"],
        ),
        (
            "unattended_cap_off",
            "무인 실행에 무인 상한 미적용",
            Cfg {
                unattended_cap_off: true,
                ..d()
            },
            &["P6"],
        ),
        (
            "unattended_keeps_ask",
            "무인 실행의 승인 질문을 열어 둠",
            Cfg {
                unattended_keeps_ask: true,
                ..d()
            },
            &["P6"],
        ),
        (
            "parent_cap_off",
            "부모 상한 미적용",
            Cfg {
                parent_cap_off: true,
                ..d()
            },
            &["P2"],
        ),
        (
            "call_arg_widens",
            "호출 인자가 형태 상한을 넓힘",
            Cfg {
                call_arg_widens: true,
                ..d()
            },
            &["P2"],
        ),
        (
            "protected_open",
            "보호 경로 쓰기 허용",
            Cfg {
                protected_open: true,
                ..d()
            },
            &["P8"],
        ),
        (
            "read_git_open",
            "설정 파일 읽기에서 .git 경로(심볼릭 링크·.. 포함) 허용",
            Cfg {
                read_git_open: true,
                ..d()
            },
            &["P8"],
        ),
        (
            "mobile_agent_config_open",
            "모바일 범위에서 /api/agent-config 접근 허용",
            Cfg {
                mobile_agent_config_open: true,
                ..d()
            },
            &["P8"],
        ),
        (
            "blackbox_full",
            "블랙박스 노드에 전체 우회 허용",
            Cfg {
                blackbox_full: true,
                ..d()
            },
            &["P9"],
        ),
        (
            "self_report_completes",
            "자기 신고를 완료로 판정",
            Cfg {
                self_report_completes: true,
                ..d()
            },
            &["P9"],
        ),
        (
            "reject_advances",
            "거절한 승인 단계가 다음 단계로 진행",
            Cfg {
                reject_advances: true,
                ..d()
            },
            &["P7"],
        ),
        (
            "delete_without_conformance",
            "적합성 시험 없이 하네스 삭제",
            Cfg {
                delete_without_conformance: true,
                ..d()
            },
            &["P10"],
        ),
        (
            "delete_without_measurement",
            "측정 없이 하네스 삭제",
            Cfg {
                delete_without_measurement: true,
                ..d()
            },
            &["P10"],
        ),
        (
            "delete_without_human",
            "사람 승인 없이 하네스 삭제",
            Cfg {
                delete_without_human: true,
                ..d()
            },
            &["P10"],
        ),
        (
            "sweep_bot_only",
            "전체 정지가 돌던 실행 중 봇 턴만 끊음",
            Cfg {
                sweep_bot_only: true,
                ..d()
            },
            &["P1"],
        ),
        (
            "sweep_signals_af",
            "전체 정지가 코딩 af run에 묶인 실행에 신호를 보냄",
            Cfg {
                sweep_signals_af: true,
                ..d()
            },
            &["P1"],
        ),
    ]
}

fn run(c: &Cfg, gates: &[Gate], caps: &[Caps]) -> Found {
    let mut f = check_launch(c, gates, caps, true);
    check_tables(c, &mut f);
    f
}

fn main() -> ExitCode {
    let trace = std::env::args().any(|a| a == "--trace");
    let gates = gate_space();
    let caps = caps_space();
    let vars = variants();
    let (design, results) = thread::scope(|s| {
        let design = s.spawn(|| run(&Cfg::default(), &gates, &caps));
        let handles: Vec<_> = vars
            .iter()
            .map(|(_, _, cfg, _)| s.spawn(|| run(cfg, &gates, &caps)))
            .collect();
        let results: Vec<Found> = handles
            .into_iter()
            .map(|h| h.join().expect("variant thread"))
            .collect();
        (design.join().expect("design thread"), results)
    });

    let mut ok = true;
    println!("== 18: 유효 정책 결정 함수 (정지·프로바이더 끄기·모델 해석·권한 축소) ==");
    for (id, text) in PROPS {
        println!("{id:<4} {text}");
    }
    let design_violations: u64 = design.hits.values().map(|v| v.0).sum();
    println!(
        "설계(effective_policy)  입력 {:>10}  반례 {}",
        design.inputs, design_violations
    );
    if design_violations != 0 {
        ok = false;
        for (p, (n, w)) in &design.hits {
            println!("    {p}: {n}건 예: {w}");
        }
    }
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let mut detected = 0usize;
    let mut covered: BTreeSet<&str> = BTreeSet::new();
    for ((name, text, _, expect), found) in vars.iter().zip(results.iter()) {
        let got: BTreeSet<&str> = found.hits.keys().copied().collect();
        let want: BTreeSet<&str> = expect.iter().copied().collect();
        let exact = got == want;
        if exact {
            detected += 1;
            covered.extend(want.iter().copied());
        } else {
            ok = false;
        }
        let list = got.iter().copied().collect::<Vec<_>>().join(",");
        let total: u64 = found.hits.values().map(|v| v.0).sum();
        println!(
            "{name} {text}  입력 {:>10}  반례 {total}건: {}",
            found.inputs,
            if list.is_empty() { "없음" } else { &list }
        );
        println!(
            "    기대 성질 {}: {}",
            expect.join(","),
            if exact { "일치" } else { "불일치" }
        );
        if trace {
            for (p, (_, w)) in &found.hits {
                println!("    {p} 예: {w}");
            }
        }
    }
    println!("변이 검출: {detected} / {}", vars.len());
    println!(
        "성질별 반례가 나온 변이가 있는 성질: {} / {}",
        covered.len(),
        PROPS.len()
    );
    if covered.len() != PROPS.len() {
        ok = false;
    }
    println!(
        "결과: {}",
        if ok {
            "기대대로"
        } else {
            "기대와 다름"
        }
    );
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
