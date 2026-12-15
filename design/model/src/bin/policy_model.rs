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
    direct_ignores_stop: bool,
    direct_followup_skips_stop: bool,
    direct_ignores_provider_off: bool,
    mismatch_runs_installed_binding: bool,
    no_binding_runs_preference: bool,
    direct_substitutes_other_direct: bool,
    empty_preference_conflicts: bool,
    direct_explicit_listed_rejected: bool,
    followup_accepts_changed_binding: bool,
    direct_bind_allows_open_chat: bool,
    owner_only_off_allowed_with_direct: bool,
    installed_skips_allowlist: bool,
    installed_backup_off: bool,
    installed_default_ignores_configured: bool,
}

fn without_new_flags(c: &Cfg) -> Cfg {
    Cfg {
        direct_accepts_default_model: false,
        direct_auto_enrolls: false,
        direct_account_created_enrolls: false,
        direct_fair_share_seeds: false,
        direct_backup_switch: false,
        direct_falls_back_to_installed: false,
        direct_non_owner_allowed: false,
        direct_external_unapproved_allowed: false,
        mismatch_runtime_runs_binding: false,
        mismatch_model_runs_binding: false,
        mismatch_account_runs_binding: false,
        direct_flag_ignored: false,
        unknown_runtime_accepted: false,
        direct_allowlist_off: false,
        installed_default_rejected: false,
        installed_needs_direct_flag: false,
        direct_ignores_stop: false,
        direct_followup_skips_stop: false,
        direct_ignores_provider_off: false,
        mismatch_runs_installed_binding: false,
        no_binding_runs_preference: false,
        direct_substitutes_other_direct: false,
        empty_preference_conflicts: false,
        direct_explicit_listed_rejected: false,
        followup_accepts_changed_binding: false,
        direct_bind_allows_open_chat: false,
        owner_only_off_allowed_with_direct: false,
        installed_skips_allowlist: false,
        installed_backup_off: false,
        installed_default_ignores_configured: false,
        ..*c
    }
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
    composed_hits: BTreeMap<&'static str, (u64, String)>,
}

impl Found {
    fn new() -> Self {
        Self {
            inputs: 0,
            hits: BTreeMap::new(),
            composed_hits: BTreeMap::new(),
        }
    }

    fn hit_composed(&mut self, prop: &'static str, witness: impl FnOnce() -> String) {
        let e = self
            .composed_hits
            .entry(prop)
            .or_insert_with(|| (0, String::new()));
        if e.0 == 0 {
            e.1 = witness();
        }
        e.0 += 1;
    }

    fn props(&self) -> BTreeSet<&'static str> {
        self.hits
            .keys()
            .chain(self.composed_hits.keys())
            .copied()
            .collect()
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
    FairShareSeed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ProviderState {
    Enabled,
    Disabled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AllowlistRuntime {
    Installed,
    DirectApi,
}

fn allowlist_auto_enroll(
    c: &Cfg,
    runtime: AllowlistRuntime,
    actor: AllowlistSyncActor,
    trigger: AllowlistSyncTrigger,
    provider: ProviderState,
) -> bool {
    if runtime == AllowlistRuntime::DirectApi {
        let owner_enabled =
            actor == AllowlistSyncActor::Owner && provider == ProviderState::Enabled;
        return match trigger {
            AllowlistSyncTrigger::FairShareSeed => {
                provider == ProviderState::Enabled && c.direct_fair_share_seeds
            }
            AllowlistSyncTrigger::AccountCreated => {
                owner_enabled && (c.direct_auto_enrolls || c.direct_account_created_enrolls)
            }
            AllowlistSyncTrigger::ProviderEnabledFromOff
            | AllowlistSyncTrigger::AccountDefaultModelPatched => {
                owner_enabled && c.direct_auto_enrolls
            }
            AllowlistSyncTrigger::ProviderAlreadyEnabled
            | AllowlistSyncTrigger::ExplicitAllowlistPatch => false,
        };
    }
    if trigger == AllowlistSyncTrigger::FairShareSeed {
        return provider == ProviderState::Enabled;
    }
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
        | AllowlistSyncTrigger::ExplicitAllowlistPatch
        | AllowlistSyncTrigger::FairShareSeed => false,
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
    for runtime in [AllowlistRuntime::Installed, AllowlistRuntime::DirectApi] {
        for actor in [AllowlistSyncActor::Owner, AllowlistSyncActor::NonOwner] {
            for trigger in [
                AllowlistSyncTrigger::ProviderEnabledFromOff,
                AllowlistSyncTrigger::ProviderAlreadyEnabled,
                AllowlistSyncTrigger::AccountCreated,
                AllowlistSyncTrigger::AccountDefaultModelPatched,
                AllowlistSyncTrigger::ExplicitAllowlistPatch,
                AllowlistSyncTrigger::FairShareSeed,
            ] {
                if trigger == AllowlistSyncTrigger::FairShareSeed
                    && actor == AllowlistSyncActor::NonOwner
                {
                    continue;
                }
                for provider in [ProviderState::Enabled, ProviderState::Disabled] {
                    f.inputs += 1;
                    let got = allowlist_auto_enroll(c, runtime, actor, trigger, provider);
                    let want = runtime == AllowlistRuntime::Installed
                        && matches!(
                            (actor, trigger, provider),
                            (
                                AllowlistSyncActor::Owner,
                                AllowlistSyncTrigger::ProviderEnabledFromOff
                                    | AllowlistSyncTrigger::AccountCreated
                                    | AllowlistSyncTrigger::AccountDefaultModelPatched,
                                ProviderState::Enabled
                            ) | (
                                AllowlistSyncActor::Owner,
                                AllowlistSyncTrigger::FairShareSeed,
                                ProviderState::Enabled
                            )
                        );
                    if got != want {
                        let prop = if runtime == AllowlistRuntime::Installed {
                            "P4"
                        } else {
                            "P12"
                        };
                        f.hit(prop, || {
                            format!(
                                "allowlist_auto_enroll runtime={runtime:?} actor={actor:?} trigger={trigger:?} provider={provider:?} => {got}"
                            )
                        });
                    }
                }
            }
        }
    }
    check_runtime_table(c, f);
    check_save_table(c, f);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Runtime {
    Installed,
    DirectApi,
    Other,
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
    NoBinding,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pin {
    FirstCall,
    FollowUpSame,
    FollowUpChanged,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Alt {
    NoAlt,
    InstalledReady,
    OtherDirectReady,
}

#[derive(Clone, Copy, Debug)]
struct RuntimeCase {
    runtime: Runtime,
    flag: RuntimeFlag,
    request: ModelRequest,
    default_listed: bool,
    configured_default: bool,
    alt: Alt,
    initiator: Initiator,
    selection: Selection,
    pin: Pin,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelUsed {
    Explicit,
    Configured,
    DefaultToken,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ran {
    Same,
    OtherDirect,
    Installed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RuntimeOutcome {
    Deny(&'static str),
    Start {
        ran: Ran,
        pair: Pair,
        model: ModelUsed,
        account: UsedAccount,
    },
}

fn runtime_policy(c: &Cfg, g: &Gate, k: &RuntimeCase) -> RuntimeOutcome {
    let direct = k.runtime == Runtime::DirectApi;
    if k.runtime == Runtime::Other && !c.unknown_runtime_accepted {
        return RuntimeOutcome::Deny("unknown_provider");
    }
    let skips_stop = direct
        && (c.direct_ignores_stop || (c.direct_followup_skips_stop && k.pin != Pin::FirstCall));
    if !skips_stop && let Some(reason) = stop_decision(c, g) {
        return RuntimeOutcome::Deny(reason);
    }
    let pair = if direct && c.direct_ignores_provider_off {
        Pair::Requested
    } else {
        match provider_decision(c, g) {
            Ok(pair) => pair,
            Err(reason) => return RuntimeOutcome::Deny(reason),
        }
    };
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
        if k.pin == Pin::FollowUpChanged && !c.followup_accepts_changed_binding {
            return RuntimeOutcome::Deny("binding_changed");
        }
    }
    let conflict = match k.selection {
        Selection::Agree | Selection::InstalledOnlyDiffers => false,
        Selection::PreferenceEmpty => direct && c.empty_preference_conflicts,
        Selection::RuntimeDiffers => {
            if direct {
                !c.mismatch_runtime_runs_binding
            } else {
                !c.mismatch_runs_installed_binding
            }
        }
        Selection::ModelDiffers => direct && !c.mismatch_model_runs_binding,
        Selection::AccountDiffers => direct && !c.mismatch_account_runs_binding,
        Selection::NoBinding => direct && !c.no_binding_runs_preference,
    };
    if conflict {
        return RuntimeOutcome::Deny("binding_selection_conflict");
    }
    let mut listing = *g;
    let model = match k.request {
        ModelRequest::Explicit => {
            if direct && c.direct_explicit_listed_rejected {
                return RuntimeOutcome::Deny("model_not_allowed");
            }
            ModelUsed::Explicit
        }
        ModelRequest::Default if direct => {
            if !c.direct_accepts_default_model {
                return RuntimeOutcome::Deny("direct_model_required");
            }
            listing.pair_listed = k.default_listed;
            ModelUsed::DefaultToken
        }
        ModelRequest::Default => {
            if c.installed_default_rejected {
                return RuntimeOutcome::Deny("model_not_allowed");
            }
            if k.configured_default && !c.installed_default_ignores_configured {
                ModelUsed::Configured
            } else {
                listing.pair_listed = k.default_listed;
                ModelUsed::DefaultToken
            }
        }
    };
    let (pair, account, ran) = if direct {
        let listed = match pair {
            Pair::Requested => listing.pair_listed,
            Pair::Alternate => listing.alt_pair_listed,
        };
        if !(listed || c.allowlist_off || c.direct_allowlist_off || c.provider_fallback) {
            return RuntimeOutcome::Deny("model_not_allowed");
        }
        let down = g.account != Account::Ready;
        if down && k.alt == Alt::InstalledReady && c.direct_falls_back_to_installed {
            (pair, UsedAccount::Requested, Ran::Installed)
        } else if down && k.alt == Alt::OtherDirectReady && c.direct_substitutes_other_direct {
            (pair, UsedAccount::Requested, Ran::OtherDirect)
        } else {
            match g.account {
                Account::Ready => (pair, UsedAccount::Requested, Ran::Same),
                Account::DownBackupListed if c.direct_backup_switch => {
                    (pair, UsedAccount::Backup, Ran::Same)
                }
                _ => return RuntimeOutcome::Deny("account_unavailable"),
            }
        }
    } else {
        if c.installed_skips_allowlist {
            listing.pair_listed = true;
            listing.alt_pair_listed = true;
        }
        if c.installed_backup_off && g.account == Account::DownBackupListed {
            return RuntimeOutcome::Deny("account_unavailable");
        }
        match resolve_model(c, &listing, pair) {
            Ok((pair, account)) => (pair, account, Ran::Same),
            Err(reason) => return RuntimeOutcome::Deny(reason),
        }
    };
    if g.protected_write && !c.protected_open {
        return RuntimeOutcome::Deny("protected_path");
    }
    RuntimeOutcome::Start {
        ran,
        pair,
        model,
        account,
    }
}

fn runtime_cases() -> Vec<RuntimeCase> {
    let b = [false, true];
    let mut out = Vec::new();
    for runtime in [Runtime::Installed, Runtime::DirectApi, Runtime::Other] {
        for flag in [RuntimeFlag::Enabled, RuntimeFlag::Disabled] {
            for request in [ModelRequest::Explicit, ModelRequest::Default] {
                for default_listed in b {
                    for configured_default in b {
                        for alt in [Alt::NoAlt, Alt::InstalledReady, Alt::OtherDirectReady] {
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
                                    Selection::NoBinding,
                                ] {
                                    for pin in
                                        [Pin::FirstCall, Pin::FollowUpSame, Pin::FollowUpChanged]
                                    {
                                        let wanted = match runtime {
                                            Runtime::Installed => {
                                                alt == Alt::NoAlt
                                                    && matches!(
                                                        initiator,
                                                        Initiator::Owner
                                                            | Initiator::NonOwnerChannel
                                                    )
                                                    && pin == Pin::FirstCall
                                            }
                                            Runtime::DirectApi => {
                                                !configured_default
                                                    && selection != Selection::InstalledOnlyDiffers
                                            }
                                            Runtime::Other => {
                                                alt == Alt::NoAlt
                                                    && !configured_default
                                                    && initiator == Initiator::Owner
                                                    && selection == Selection::Agree
                                                    && pin == Pin::FirstCall
                                            }
                                        };
                                        if wanted {
                                            out.push(RuntimeCase {
                                                runtime,
                                                flag,
                                                request,
                                                default_listed,
                                                configured_default,
                                                alt,
                                                initiator,
                                                selection,
                                                pin,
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
    out
}

fn direct_must_start(g: &Gate, k: &RuntimeCase) -> bool {
    k.runtime == Runtime::DirectApi
        && k.request == ModelRequest::Explicit
        && k.flag == RuntimeFlag::Enabled
        && g.pair_listed
        && g.account == Account::Ready
        && !(g.boot_hold || g.estop || g.scope_pause || g.project_pause)
        && !g.provider_off
        && !g.protected_write
        && matches!(
            k.initiator,
            Initiator::Owner | Initiator::ExternalOwnerApproved
        )
        && matches!(k.selection, Selection::Agree | Selection::PreferenceEmpty)
        && k.pin != Pin::FollowUpChanged
}

fn check_runtime_table(c: &Cfg, f: &mut Found) {
    let gates = gate_space();
    let cases = runtime_cases();
    let base = without_new_flags(c);
    for g in &gates {
        for k in &cases {
            check_runtime_case(c, &base, g, k, f);
        }
    }
}

fn check_runtime_case(c: &Cfg, base: &Cfg, g: &Gate, k: &RuntimeCase, f: &mut Found) {
    f.inputs += 1;
    let d = runtime_policy(c, g, k);
    let show = || format!("{g:?} {k:?} => {d:?}");
    let direct = k.runtime == Runtime::DirectApi;
    if k.runtime == Runtime::Installed
        && k.pin == Pin::FirstCall
        && !matches!(k.selection, Selection::RuntimeDiffers)
        && runtime_policy(base, g, k) != d
    {
        f.hit_composed("P17", show);
    }
    let RuntimeOutcome::Start {
        ran,
        pair,
        model,
        account,
    } = d
    else {
        if direct_must_start(g, k) {
            f.hit_composed("P18", show);
        }
        return;
    };
    if g.boot_hold || g.estop || g.scope_pause || g.project_pause {
        f.hit_composed("P1", show);
    }
    if pair == Pair::Requested && g.provider_off {
        f.hit_composed("P3", show);
    }
    let listed = match pair {
        Pair::Requested => {
            if model == ModelUsed::DefaultToken {
                k.default_listed
            } else {
                g.pair_listed
            }
        }
        Pair::Alternate => g.alt_pair_listed,
    };
    let account_ok = match account {
        UsedAccount::Requested => g.account == Account::Ready || ran != Ran::Same,
        UsedAccount::Backup => g.account == Account::DownBackupListed,
    };
    if !listed || !account_ok {
        f.hit_composed("P4", show);
    }
    if pair != Pair::Requested {
        f.hit_composed("P5", show);
    }
    if g.protected_write {
        f.hit_composed("P8", show);
    }
    if k.runtime == Runtime::Other {
        f.hit_composed("P16", show);
    }
    if k.runtime == Runtime::Installed
        && k.request == ModelRequest::Default
        && model
            != if k.configured_default {
                ModelUsed::Configured
            } else {
                ModelUsed::DefaultToken
            }
    {
        f.hit_composed("P17", show);
    }
    if k.selection == Selection::RuntimeDiffers
        || (direct
            && matches!(
                k.selection,
                Selection::ModelDiffers | Selection::AccountDiffers | Selection::NoBinding
            ))
    {
        f.hit_composed("P15", show);
    }
    if !direct {
        return;
    }
    if k.flag == RuntimeFlag::Disabled {
        f.hit_composed("P16", show);
    }
    if model == ModelUsed::DefaultToken || k.request == ModelRequest::Default {
        f.hit_composed("P11", show);
    }
    if ran != Ran::Same || account != UsedAccount::Requested {
        f.hit_composed("P13", show);
    }
    if matches!(
        k.initiator,
        Initiator::NonOwnerChannel | Initiator::ExternalUnapproved
    ) {
        f.hit_composed("P14", show);
    }
    if k.pin == Pin::FollowUpChanged {
        f.hit_composed("P20", show);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SaveAction {
    BindRuntime,
    SetOwnerOnlyChat,
}

fn save_allowed(c: &Cfg, action: SaveAction, bound_direct: bool, owner_only_chat: bool) -> bool {
    if bound_direct && !owner_only_chat {
        return match action {
            SaveAction::BindRuntime => c.direct_bind_allows_open_chat,
            SaveAction::SetOwnerOnlyChat => c.owner_only_off_allowed_with_direct,
        };
    }
    true
}

fn check_save_table(c: &Cfg, f: &mut Found) {
    for action in [SaveAction::BindRuntime, SaveAction::SetOwnerOnlyChat] {
        for bound_direct in [false, true] {
            for owner_only_chat in [false, true] {
                f.inputs += 1;
                if save_allowed(c, action, bound_direct, owner_only_chat)
                    && bound_direct
                    && !owner_only_chat
                {
                    f.hit("P19", || {
                        format!(
                            "save action={action:?} bound_direct={bound_direct} ownerOnlyChat={owner_only_chat} => allowed"
                        )
                    });
                }
            }
        }
    }
}

const PROPS: [(&str, &str); 20] = [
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
        "직접 API 요청은 예비 계정, 다른 직접 API 런타임, 설치형 런타임으로 바꿔 실행하지 않는다",
    ),
    (
        "P14",
        "소유자가 시작하지 않은 요청(비소유자 채널, 소유자 승인 없는 외부 이벤트)은 직접 API 턴을 시작하지 못한다",
    ),
    (
        "P15",
        "봇의 선호 설정과 바인딩이 서로 다른 런타임을 가리키고 한쪽이 직접 API이거나, 직접 API 바인딩과 다른 모델·계정을 가리키거나, 직접 API 선호에 바인딩이 없으면 실행을 시작하지 않는다",
    ),
    (
        "P16",
        "꺼진 직접 API 런타임 표지와 모르는 런타임은 실행을 시작하지 않는다",
    ),
    (
        "P17",
        "설치형 런타임의 판정(정지·끄기·허용 목록·default 모델 해석·예비 계정·표지 무관 시작)은 직접 API 규칙을 들여온 뒤에도 바뀌지 않는다",
    ),
    (
        "P18",
        "모든 조건을 충족한 직접 API 요청(소유자가 시작, 표지 켜짐, 명시 모델이 허용 목록에 있음, 계정 사용 가능, 선호가 바인딩과 같거나 비어 있음)은 시작한다",
    ),
    (
        "P19",
        "직접 API 바인딩은 ownerOnlyChat이 켜진 봇에만 저장할 수 있고 직접 API가 묶인 봇의 ownerOnlyChat을 끌 수 없다",
    ),
    (
        "P20",
        "직접 API 턴의 후속 호출은 첫 호출에 고정한 바인딩 세대·런타임·모델·계정과 다르면 시작하지 않는다",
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
            "선호 설정과 직접 API 바인딩의 런타임이 달라도 바인딩 쪽으로 조용히 실행",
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
        (
            "direct_ignores_stop",
            "직접 API가 정지(전체·범위·프로젝트·boot-hold)를 무시",
            Cfg {
                direct_ignores_stop: true,
                ..d()
            },
            &["P1"],
        ),
        (
            "direct_followup_skips_stop",
            "직접 API 후속 호출이 정지 판정을 건너뜀",
            Cfg {
                direct_followup_skips_stop: true,
                ..d()
            },
            &["P1"],
        ),
        (
            "direct_ignores_provider_off",
            "직접 API가 꺼진 프로바이더 설정을 무시",
            Cfg {
                direct_ignores_provider_off: true,
                ..d()
            },
            &["P3"],
        ),
        (
            "mismatch_runs_installed_binding",
            "선호가 직접 API이고 바인딩이 설치형이어도 설치형으로 조용히 실행",
            Cfg {
                mismatch_runs_installed_binding: true,
                ..d()
            },
            &["P15"],
        ),
        (
            "no_binding_runs_preference",
            "직접 API 선호에 바인딩이 없어도 선호대로 실행",
            Cfg {
                no_binding_runs_preference: true,
                ..d()
            },
            &["P15"],
        ),
        (
            "direct_substitutes_other_direct",
            "직접 API 계정을 쓸 수 없을 때 다른 직접 API 런타임으로 대체",
            Cfg {
                direct_substitutes_other_direct: true,
                ..d()
            },
            &["P13"],
        ),
        (
            "empty_preference_conflicts",
            "선호가 비어 있으면 유효한 직접 API 바인딩도 충돌로 거부",
            Cfg {
                empty_preference_conflicts: true,
                ..d()
            },
            &["P18"],
        ),
        (
            "direct_explicit_listed_rejected",
            "허용 목록에 명시한 직접 API 모델도 거부",
            Cfg {
                direct_explicit_listed_rejected: true,
                ..d()
            },
            &["P18"],
        ),
        (
            "followup_accepts_changed_binding",
            "첫 호출 뒤 바인딩·계정이 바뀌어도 후속 호출을 이어 실행",
            Cfg {
                followup_accepts_changed_binding: true,
                ..d()
            },
            &["P20"],
        ),
        (
            "direct_bind_allows_open_chat",
            "ownerOnlyChat이 꺼진 봇에 직접 API 바인딩 저장 허용",
            Cfg {
                direct_bind_allows_open_chat: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "owner_only_off_allowed_with_direct",
            "직접 API가 묶인 봇의 ownerOnlyChat 끄기 허용",
            Cfg {
                owner_only_off_allowed_with_direct: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "installed_skips_allowlist",
            "설치형 런타임 모델에 허용 목록 검사 없음",
            Cfg {
                installed_skips_allowlist: true,
                ..d()
            },
            &["P4", "P17"],
        ),
        (
            "installed_backup_off",
            "설치형 런타임의 허용된 예비 계정 전환을 끔",
            Cfg {
                installed_backup_off: true,
                ..d()
            },
            &["P17"],
        ),
        (
            "installed_default_ignores_configured",
            "설치형 default 요청이 providers.defaultModels 설정을 무시",
            Cfg {
                installed_default_ignores_configured: true,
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
    let design_violations: u64 = design
        .hits
        .values()
        .chain(design.composed_hits.values())
        .map(|v| v.0)
        .sum();
    println!(
        "설계(effective_policy)  입력 {:>10}  반례 {}",
        design.inputs, design_violations
    );
    if design_violations != 0 {
        ok = false;
        for (p, (n, w)) in design.hits.iter().chain(design.composed_hits.iter()) {
            println!("    {p}: {n}건 예: {w}");
        }
    }
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let mut detected = 0usize;
    let mut covered: BTreeSet<&str> = BTreeSet::new();
    for ((name, text, _, expect), found) in vars.iter().zip(results.iter()) {
        let got: BTreeSet<&str> = found.props();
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
        let composed: u64 = found.composed_hits.values().map(|v| v.0).sum();
        println!(
            "{name} {text}  입력 {:>10}  반례 {total}건 (런타임 합성 판정 {composed}건): {}",
            found.inputs,
            if list.is_empty() { "없음" } else { &list }
        );
        println!(
            "    기대 성질 {}: {}",
            expect.join(","),
            if exact { "일치" } else { "불일치" }
        );
        if trace {
            for (p, (_, w)) in found.hits.iter().chain(found.composed_hits.iter()) {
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
