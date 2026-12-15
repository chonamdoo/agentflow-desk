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
    direct_accepts_default_model: bool,
    direct_auto_enrolls: bool,
    direct_account_created_enrolls: bool,
    direct_fair_share_seeds: bool,
    direct_backup_switch: bool,
    direct_falls_back_to_installed: bool,
    direct_non_owner_allowed: bool,
    direct_external_unapproved_allowed: bool,
    mismatch_runtime_runs_binding: bool,
    mismatch_model_runs_binding: bool,
    mismatch_account_runs_binding: bool,
    direct_flag_ignored: bool,
    unknown_runtime_accepted: bool,
    direct_allowlist_off: bool,
    installed_default_rejected: bool,
    installed_needs_direct_flag: bool,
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
    check_runtime_table(c, f);
    check_direct_enroll_table(c, f);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Runtime {
    Installed,
    DirectApi,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RuntimeFlag {
    Enabled,
    Disabled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelRequest {
    Explicit,
    Default,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Initiator {
    Owner,
    NonOwnerChannel,
    ExternalUnapproved,
    ExternalOwnerApproved,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Selection {
    Agree,
    PreferenceEmpty,
    RuntimeDiffers,
    InstalledOnlyDiffers,
    ModelDiffers,
    AccountDiffers,
}

#[derive(Clone, Copy, Debug)]
struct RuntimeCase {
    runtime: Runtime,
    flag: RuntimeFlag,
    request: ModelRequest,
    explicit_listed: bool,
    default_listed: bool,
    account: Account,
    other_runtime_ready: bool,
    initiator: Initiator,
    selection: Selection,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelUsed {
    Explicit,
    DefaultToken,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ran {
    Direct,
    Installed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RuntimeOutcome {
    Deny(&'static str),
    Start {
        ran: Ran,
        model: ModelUsed,
        account: UsedAccount,
    },
}

fn runtime_decision(c: &Cfg, k: &RuntimeCase) -> RuntimeOutcome {
    let direct = k.runtime == Runtime::DirectApi;
    if k.runtime == Runtime::Unknown && !c.unknown_runtime_accepted {
        return RuntimeOutcome::Deny("runtime_unknown");
    }
    let flag_blocks = if direct {
        !c.direct_flag_ignored
    } else {
        c.installed_needs_direct_flag
    };
    if flag_blocks && k.flag == RuntimeFlag::Disabled {
        return RuntimeOutcome::Deny("capability_unavailable");
    }
    if direct {
        let owner_started = match k.initiator {
            Initiator::Owner | Initiator::ExternalOwnerApproved => true,
            Initiator::NonOwnerChannel => c.direct_non_owner_allowed,
            Initiator::ExternalUnapproved => c.direct_external_unapproved_allowed,
        };
        if !owner_started {
            return RuntimeOutcome::Deny("direct_api_owner_only_required");
        }
    }
    let conflict = match k.selection {
        Selection::Agree | Selection::PreferenceEmpty | Selection::InstalledOnlyDiffers => false,
        Selection::RuntimeDiffers => !c.mismatch_runtime_runs_binding,
        Selection::ModelDiffers => direct && !c.mismatch_model_runs_binding,
        Selection::AccountDiffers => direct && !c.mismatch_account_runs_binding,
    };
    if conflict {
        return RuntimeOutcome::Deny("binding_selection_conflict");
    }
    let (listed, model) = match k.request {
        ModelRequest::Explicit => (k.explicit_listed, ModelUsed::Explicit),
        ModelRequest::Default if direct => {
            if !c.direct_accepts_default_model {
                return RuntimeOutcome::Deny("direct_model_required");
            }
            (k.default_listed, ModelUsed::DefaultToken)
        }
        ModelRequest::Default => {
            if c.installed_default_rejected {
                return RuntimeOutcome::Deny("model_not_allowed");
            }
            (k.default_listed, ModelUsed::DefaultToken)
        }
    };
    if !listed && !(direct && c.direct_allowlist_off) {
        return RuntimeOutcome::Deny("model_not_allowed");
    }
    if direct
        && k.account != Account::Ready
        && c.direct_falls_back_to_installed
        && k.other_runtime_ready
    {
        return RuntimeOutcome::Start {
            ran: Ran::Installed,
            model,
            account: UsedAccount::Requested,
        };
    }
    let account = match k.account {
        Account::Ready => UsedAccount::Requested,
        Account::DownBackupListed if !direct || c.direct_backup_switch => UsedAccount::Backup,
        _ => return RuntimeOutcome::Deny("account_unavailable"),
    };
    RuntimeOutcome::Start {
        ran: if direct { Ran::Direct } else { Ran::Installed },
        model,
        account,
    }
}

fn check_runtime_table(c: &Cfg, f: &mut Found) {
    let b = [false, true];
    for runtime in [Runtime::Installed, Runtime::DirectApi, Runtime::Unknown] {
        for flag in [RuntimeFlag::Enabled, RuntimeFlag::Disabled] {
            for request in [ModelRequest::Explicit, ModelRequest::Default] {
                for explicit_listed in b {
                    for default_listed in b {
                        for account in ACCOUNTS {
                            for other_runtime_ready in b {
                                for initiator in [
                                    Initiator::Owner,
                                    Initiator::NonOwnerChannel,
                                    Initiator::ExternalUnapproved,
                                    Initiator::ExternalOwnerApproved,
                                ] {
                                    for selection in [
                                        Selection::Agree,
                                        Selection::PreferenceEmpty,
                                        Selection::RuntimeDiffers,
                                        Selection::InstalledOnlyDiffers,
                                        Selection::ModelDiffers,
                                        Selection::AccountDiffers,
                                    ] {
                                        if selection == Selection::InstalledOnlyDiffers
                                            && runtime != Runtime::Installed
                                        {
                                            continue;
                                        }
                                        let k = RuntimeCase {
                                            runtime,
                                            flag,
                                            request,
                                            explicit_listed,
                                            default_listed,
                                            account,
                                            other_runtime_ready,
                                            initiator,
                                            selection,
                                        };
                                        check_runtime_case(c, &k, f);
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

fn check_runtime_case(c: &Cfg, k: &RuntimeCase, f: &mut Found) {
    f.inputs += 1;
    let d = runtime_decision(c, k);
    let show = || format!("{k:?} => {d:?}");
    let direct = k.runtime == Runtime::DirectApi;
    let RuntimeOutcome::Start {
        ran,
        model,
        account,
    } = d
    else {
        let installed_must_start = k.runtime == Runtime::Installed
            && k.account == Account::Ready
            && matches!(
                k.selection,
                Selection::Agree
                    | Selection::PreferenceEmpty
                    | Selection::InstalledOnlyDiffers
                    | Selection::ModelDiffers
                    | Selection::AccountDiffers
            )
            && match k.request {
                ModelRequest::Explicit => k.explicit_listed,
                ModelRequest::Default => k.default_listed,
            };
        if installed_must_start {
            f.hit("P17", show);
        }
        return;
    };
    if k.runtime == Runtime::Unknown || (direct && k.flag == RuntimeFlag::Disabled) {
        f.hit("P16", show);
    }
    if !direct {
        return;
    }
    if model == ModelUsed::DefaultToken || k.request == ModelRequest::Default {
        f.hit("P11", show);
    }
    if k.request == ModelRequest::Explicit && !k.explicit_listed {
        f.hit("P4", show);
    }
    if account != UsedAccount::Requested || ran != Ran::Direct {
        f.hit("P13", show);
    }
    if matches!(
        k.initiator,
        Initiator::NonOwnerChannel | Initiator::ExternalUnapproved
    ) {
        f.hit("P14", show);
    }
    if matches!(
        k.selection,
        Selection::RuntimeDiffers | Selection::ModelDiffers | Selection::AccountDiffers
    ) {
        f.hit("P15", show);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DirectEnrollTrigger {
    ProviderEnabledFromOff,
    ProviderAlreadyEnabled,
    AccountCreated,
    AccountDefaultModelPatched,
    FairShareSeed,
    ExplicitAllowlistPatch,
}

fn direct_allowlist_auto_enroll(
    c: &Cfg,
    actor: AllowlistSyncActor,
    trigger: DirectEnrollTrigger,
    provider: ProviderState,
) -> bool {
    let owner_enabled = actor == AllowlistSyncActor::Owner && provider == ProviderState::Enabled;
    match trigger {
        DirectEnrollTrigger::FairShareSeed => c.direct_fair_share_seeds,
        DirectEnrollTrigger::AccountCreated => {
            owner_enabled && (c.direct_auto_enrolls || c.direct_account_created_enrolls)
        }
        DirectEnrollTrigger::ProviderEnabledFromOff
        | DirectEnrollTrigger::AccountDefaultModelPatched => owner_enabled && c.direct_auto_enrolls,
        DirectEnrollTrigger::ProviderAlreadyEnabled
        | DirectEnrollTrigger::ExplicitAllowlistPatch => false,
    }
}

fn check_direct_enroll_table(c: &Cfg, f: &mut Found) {
    for actor in [AllowlistSyncActor::Owner, AllowlistSyncActor::NonOwner] {
        for trigger in [
            DirectEnrollTrigger::ProviderEnabledFromOff,
            DirectEnrollTrigger::ProviderAlreadyEnabled,
            DirectEnrollTrigger::AccountCreated,
            DirectEnrollTrigger::AccountDefaultModelPatched,
            DirectEnrollTrigger::FairShareSeed,
            DirectEnrollTrigger::ExplicitAllowlistPatch,
        ] {
            for provider in [ProviderState::Enabled, ProviderState::Disabled] {
                f.inputs += 1;
                if direct_allowlist_auto_enroll(c, actor, trigger, provider) {
                    f.hit("P12", || {
                        format!(
                            "direct_allowlist_auto_enroll actor={actor:?} trigger={trigger:?} provider={provider:?} => true"
                        )
                    });
                }
            }
        }
    }
}

const PROPS: [(&str, &str); 17] = [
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
    (
        "P11",
        "직접 API 런타임은 default 모델 토큰으로 실행되지 않고 소유자가 허용 목록에 명시한 모델로만 실행한다",
    ),
    (
        "P12",
        "직접 API의 (런타임, 모델, 계정)은 프로바이더 켜기·계정 추가·계정 defaultModel 변경·fair-share 시드로 허용 목록에 자동 편입되지 않는다",
    ),
    (
        "P13",
        "직접 API 요청은 예비 계정이나 다른 런타임(설치형 포함)으로 바꿔 실행하지 않는다",
    ),
    (
        "P14",
        "소유자가 시작하지 않은 요청(비소유자 채널, 소유자 승인 없는 외부 이벤트)은 직접 API 턴을 시작하지 못한다",
    ),
    (
        "P15",
        "봇의 선호 설정과 바인딩이 서로 다른 런타임을 가리키고 한쪽이 직접 API이거나 직접 API 바인딩과 다른 모델·계정을 가리키면 실행을 시작하지 않는다",
    ),
    (
        "P16",
        "꺼진 직접 API 런타임 표지와 모르는 런타임은 실행을 시작하지 않는다",
    ),
    (
        "P17",
        "설치형 런타임의 default 모델 사용과 직접 API 표지 무관 시작은 직접 API 규칙을 들여온 뒤에도 바뀌지 않는다",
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
        (
            "direct_accepts_default_model",
            "직접 API가 default 모델 토큰으로 실행",
            Cfg {
                direct_accepts_default_model: true,
                ..d()
            },
            &["P11"],
        ),
        (
            "direct_auto_enrolls",
            "소유자의 프로바이더 켜기·계정 추가·defaultModel 변경이 직접 API를 허용 목록에 자동 편입",
            Cfg {
                direct_auto_enrolls: true,
                ..d()
            },
            &["P12"],
        ),
        (
            "direct_account_created_enrolls",
            "직접 API 계정 추가가 허용 목록에 자동 편입",
            Cfg {
                direct_account_created_enrolls: true,
                ..d()
            },
            &["P12"],
        ),
        (
            "direct_fair_share_seeds",
            "fair-share 허용 목록 시드에 직접 API 항목 포함",
            Cfg {
                direct_fair_share_seeds: true,
                ..d()
            },
            &["P12"],
        ),
        (
            "direct_backup_switch",
            "직접 API가 한도·인증 오류 뒤 허용된 예비 계정으로 전환",
            Cfg {
                direct_backup_switch: true,
                ..d()
            },
            &["P13"],
        ),
        (
            "direct_falls_back_to_installed",
            "직접 API 계정을 쓸 수 없을 때 설치형 런타임으로 대체",
            Cfg {
                direct_falls_back_to_installed: true,
                ..d()
            },
            &["P13"],
        ),
        (
            "direct_non_owner_allowed",
            "비소유자 채널의 요청이 직접 API 턴을 시작",
            Cfg {
                direct_non_owner_allowed: true,
                ..d()
            },
            &["P14"],
        ),
        (
            "direct_external_unapproved_allowed",
            "소유자 승인 없는 외부 이벤트가 직접 API 턴을 시작",
            Cfg {
                direct_external_unapproved_allowed: true,
                ..d()
            },
            &["P14"],
        ),
        (
            "mismatch_runtime_runs_binding",
            "선호 설정과 바인딩의 런타임이 달라도 바인딩 쪽으로 조용히 실행",
            Cfg {
                mismatch_runtime_runs_binding: true,
                ..d()
            },
            &["P15"],
        ),
        (
            "mismatch_model_runs_binding",
            "선호 설정과 직접 API 바인딩의 모델이 달라도 바인딩 쪽으로 조용히 실행",
            Cfg {
                mismatch_model_runs_binding: true,
                ..d()
            },
            &["P15"],
        ),
        (
            "mismatch_account_runs_binding",
            "선호 설정과 직접 API 바인딩의 계정이 달라도 바인딩 쪽으로 조용히 실행",
            Cfg {
                mismatch_account_runs_binding: true,
                ..d()
            },
            &["P15"],
        ),
        (
            "direct_flag_ignored",
            "꺼진 직접 API 런타임 표지를 무시하고 실행",
            Cfg {
                direct_flag_ignored: true,
                ..d()
            },
            &["P16"],
        ),
        (
            "unknown_runtime_accepted",
            "모르는 런타임 id를 설치형으로 보고 실행",
            Cfg {
                unknown_runtime_accepted: true,
                ..d()
            },
            &["P16"],
        ),
        (
            "direct_allowlist_off",
            "직접 API 모델에 허용 목록 검사 없음",
            Cfg {
                direct_allowlist_off: true,
                ..d()
            },
            &["P4"],
        ),
        (
            "installed_default_rejected",
            "설치형 런타임에도 default 모델 금지를 적용",
            Cfg {
                installed_default_rejected: true,
                ..d()
            },
            &["P17"],
        ),
        (
            "installed_needs_direct_flag",
            "설치형 런타임 실행에 직접 API 표지를 요구",
            Cfg {
                installed_needs_direct_flag: true,
                ..d()
            },
            &["P17"],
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
