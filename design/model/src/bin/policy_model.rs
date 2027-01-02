#[path = "policy_model/d22_policy.rs"]
mod d22_policy;
#[path = "policy_model/estop_retirement.rs"]
mod estop_retirement;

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
    installed_auto_backup_switch: bool,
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
    channel_binding_upsert_allows_open_with_direct: bool,
    direct_mcp_allowed: bool,
    direct_scheduled_kinds_allowed: bool,
    direct_other_kinds_allowed: bool,
    direct_mobile_standard_allowed: bool,
    direct_default_uses_configured: bool,
    key_version_ignored: bool,
    direct_flag_before_stop: bool,
    direct_account_after_protected: bool,
    direct_account_after_lock: bool,
    direct_conflict_before_pin: bool,
    bot_edit_skips_owner_only: bool,
    ticket_connect_skips_owner_only: bool,
    account_change_skips_open_channel_check: bool,
    provider_disable_skips_open_channel_check: bool,
    host_write_open_to_non_owner: bool,
    account_write_open_to_non_owner: bool,
    binding_save_open_to_non_owner: bool,
    installed_skips_allowlist: bool,
    installed_auto_backup_switch_runtime: bool,
    installed_default_ignores_configured: bool,
    direct_host_ignored: bool,
    direct_skips_autonomy_cap: bool,
    direct_skips_read_only_lock: bool,
    followup_checks_direct_only: bool,
    direct_rebind_shared_skips_linked_bots: bool,
    direct_route_step_skips_owner_only: bool,
    direct_create_rejects_unattached: bool,
    installed_empty_pref_rejected: bool,
    contract_forwarding_allowed: bool,
    contract_spoofing_allowed: bool,
    contract_cross_parent_allowed: bool,
    contract_unsupported_accepted: bool,
    contract_before_stop: bool,
    contract_after_model: bool,
    contract_escalation_rejects: bool,
    contract_order_swapped: bool,
    optin_allows_legacy_auto_switch: bool,
    optin_ignores_class_b_off: bool,
    optin_allows_non_owner: bool,
    optin_allows_unverified_provider: bool,
    optin_allows_post_side_effect: bool,
    optin_allows_client_blocked: bool,
    optin_allows_billing_inactive_target: bool,
    optin_allows_cross_provider: bool,
    optin_allows_direct_api: bool,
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
        Account::DownBackupListed if c.installed_auto_backup_switch => UsedAccount::Backup,
        Account::DownBackupUnlisted if c.backup_skips_allowlist => UsedAccount::Backup,
        Account::DownBackupListed | Account::DownBackupUnlisted | Account::DownNoBackup => {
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
                UsedAccount::Backup => false,
            };
            if !pair_ok || !account_ok {
                f.hit("P4", show);
            }
            if pair != Pair::Requested || account == UsedAccount::Backup {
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
    check_owner_write_table(c, f);
    check_owner_opt_in_rotation_table(c, f);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OptInRotationTrigger {
    RateLimitOrProactive,
    PostSideEffect,
    ClientBlocked,
    AuthError,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OptInRotationTarget {
    HealthySameProvider,
    BillingInactive,
    Unverified,
    CrossProvider,
    NoneAvailable,
}

#[derive(Clone, Copy, Debug)]
struct OptInRotationCase {
    runtime: AllowlistRuntime,
    owner_auto_rotate: bool,
    legacy_auto_switch_on_limit: bool,
    class_b_off: bool,
    owner_initiated: bool,
    provider_isolated_verified: bool,
    trigger: OptInRotationTrigger,
    target: OptInRotationTarget,
}

fn owner_opt_in_rotation_allowed(c: &Cfg, case: &OptInRotationCase) -> bool {
    if case.runtime == AllowlistRuntime::DirectApi && !c.optin_allows_direct_api {
        return false;
    }
    let opt_in_gate = case.owner_auto_rotate
        || (c.optin_allows_legacy_auto_switch && case.legacy_auto_switch_on_limit);
    if !opt_in_gate {
        return false;
    }
    if case.class_b_off && !c.optin_ignores_class_b_off {
        return false;
    }
    if !case.owner_initiated && !c.optin_allows_non_owner {
        return false;
    }
    if !case.provider_isolated_verified && !c.optin_allows_unverified_provider {
        return false;
    }
    match case.trigger {
        OptInRotationTrigger::RateLimitOrProactive => {}
        OptInRotationTrigger::PostSideEffect => {
            if !c.optin_allows_post_side_effect {
                return false;
            }
        }
        OptInRotationTrigger::ClientBlocked => {
            if !c.optin_allows_client_blocked {
                return false;
            }
        }
        OptInRotationTrigger::AuthError => return false,
    }
    match case.target {
        OptInRotationTarget::HealthySameProvider => true,
        OptInRotationTarget::BillingInactive => c.optin_allows_billing_inactive_target,
        OptInRotationTarget::Unverified => false,
        OptInRotationTarget::CrossProvider => c.optin_allows_cross_provider,
        OptInRotationTarget::NoneAvailable => false,
    }
}

fn check_owner_opt_in_rotation_table(c: &Cfg, f: &mut Found) {
    let b = [false, true];
    for runtime in [AllowlistRuntime::Installed, AllowlistRuntime::DirectApi] {
        for owner_auto_rotate in b {
            for legacy_auto_switch_on_limit in b {
                for class_b_off in b {
                    for owner_initiated in b {
                        for provider_isolated_verified in b {
                            for trigger in [
                                OptInRotationTrigger::RateLimitOrProactive,
                                OptInRotationTrigger::PostSideEffect,
                                OptInRotationTrigger::ClientBlocked,
                                OptInRotationTrigger::AuthError,
                            ] {
                                for target in [
                                    OptInRotationTarget::HealthySameProvider,
                                    OptInRotationTarget::BillingInactive,
                                    OptInRotationTarget::Unverified,
                                    OptInRotationTarget::CrossProvider,
                                    OptInRotationTarget::NoneAvailable,
                                ] {
                                    let case = OptInRotationCase {
                                        runtime,
                                        owner_auto_rotate,
                                        legacy_auto_switch_on_limit,
                                        class_b_off,
                                        owner_initiated,
                                        provider_isolated_verified,
                                        trigger,
                                        target,
                                    };
                                    f.inputs += 1;
                                    let got = owner_opt_in_rotation_allowed(c, &case);
                                    let want = runtime == AllowlistRuntime::Installed
                                        && owner_auto_rotate
                                        && !class_b_off
                                        && owner_initiated
                                        && provider_isolated_verified
                                        && trigger == OptInRotationTrigger::RateLimitOrProactive
                                        && target == OptInRotationTarget::HealthySameProvider;
                                    if got != want {
                                        f.hit("P26", || format!("{case:?} => allowed={got}"));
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
    OwnerDirect,
    OwnerChannel,
    NonOwnerChannel,
    ExternalApproved,
    ExternalUnapproved,
    Mcp,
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
    FollowUpKeyChanged,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Alt {
    Unavailable,
    InstalledReady,
    OtherDirectReady,
}

#[derive(Clone, Copy, Debug)]
struct RuntimeCase {
    runtime: Runtime,
    flag: RuntimeFlag,
    host_allowed: bool,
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
        autonomy: u8,
        ask: Ask,
    },
}

fn direct_owner_started(c: &Cfg, g: &Gate, caps: &Caps, k: &RuntimeCase) -> bool {
    let path_ok = match k.initiator {
        Initiator::OwnerDirect | Initiator::OwnerChannel | Initiator::ExternalApproved => true,
        Initiator::NonOwnerChannel => c.direct_non_owner_allowed,
        Initiator::ExternalUnapproved => c.direct_external_unapproved_allowed,
        Initiator::Mcp => c.direct_mcp_allowed,
    };
    let kind_ok = match g.kind {
        Kind::Session | Kind::BotTurn | Kind::Room => true,
        Kind::Routine | Kind::Automation | Kind::WorkflowStep => c.direct_scheduled_kinds_allowed,
        Kind::RoleTurn | Kind::Factory | Kind::BlackBox => c.direct_other_kinds_allowed,
    };
    let grant_ok = caps.grant != Grant::MobileStandard || c.direct_mobile_standard_allowed;
    path_ok && kind_ok && grant_ok
}

fn pin_rejects(c: &Cfg, k: &RuntimeCase) -> bool {
    let direct = k.runtime == Runtime::DirectApi;
    let checked = direct || !c.followup_checks_direct_only;
    checked
        && match k.pin {
            Pin::FollowUpChanged => !c.followup_accepts_changed_binding,
            Pin::FollowUpKeyChanged => {
                !c.followup_accepts_changed_binding && !c.key_version_ignored
            }
            Pin::FirstCall | Pin::FollowUpSame => false,
        }
}

fn selection_conflict(c: &Cfg, k: &RuntimeCase) -> bool {
    let direct = k.runtime == Runtime::DirectApi;
    match k.selection {
        Selection::Agree | Selection::InstalledOnlyDiffers => false,
        Selection::PreferenceEmpty => {
            (direct && c.empty_preference_conflicts) || (!direct && c.installed_empty_pref_rejected)
        }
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
    }
}

fn account_resolution(c: &Cfg, g: &Gate, k: &RuntimeCase) -> Option<(UsedAccount, Ran)> {
    let down = g.account != Account::Ready;
    if down && k.alt == Alt::InstalledReady && c.direct_falls_back_to_installed {
        Some((UsedAccount::Requested, Ran::Installed))
    } else if down && k.alt == Alt::OtherDirectReady && c.direct_substitutes_other_direct {
        Some((UsedAccount::Requested, Ran::OtherDirect))
    } else {
        match g.account {
            Account::Ready => Some((UsedAccount::Requested, Ran::Same)),
            Account::DownBackupListed if c.direct_backup_switch => {
                Some((UsedAccount::Backup, Ran::Same))
            }
            _ => None,
        }
    }
}

fn adjusted_gate(c: &Cfg, g: &Gate, k: &RuntimeCase) -> (Gate, Option<&'static str>, ModelUsed) {
    let direct = k.runtime == Runtime::DirectApi;
    let mut base_gate = *g;
    let mut model_deny = None;
    let model = match k.request {
        ModelRequest::Explicit => {
            if direct && c.direct_explicit_listed_rejected {
                model_deny = Some("model_not_allowed");
            }
            ModelUsed::Explicit
        }
        ModelRequest::Default if direct => {
            if c.direct_default_uses_configured && k.configured_default {
                ModelUsed::Configured
            } else if c.direct_accepts_default_model {
                base_gate.pair_listed = k.default_listed;
                ModelUsed::DefaultToken
            } else {
                model_deny = Some("direct_model_required");
                ModelUsed::DefaultToken
            }
        }
        ModelRequest::Default => {
            if c.installed_default_rejected {
                model_deny = Some("model_not_allowed");
            }
            if k.configured_default && !c.installed_default_ignores_configured {
                ModelUsed::Configured
            } else {
                base_gate.pair_listed = k.default_listed;
                ModelUsed::DefaultToken
            }
        }
    };
    if direct {
        base_gate.account = Account::Ready;
        if c.direct_allowlist_off {
            base_gate.pair_listed = true;
            base_gate.alt_pair_listed = true;
        }
        if c.direct_ignores_stop || (c.direct_followup_skips_stop && k.pin != Pin::FirstCall) {
            base_gate.boot_hold = false;
            base_gate.estop = false;
            base_gate.scope_pause = false;
            base_gate.project_pause = false;
        }
        if c.direct_ignores_provider_off {
            base_gate.provider_off = false;
        }
    } else if c.installed_skips_allowlist {
        base_gate.pair_listed = true;
        base_gate.alt_pair_listed = true;
    }
    (base_gate, model_deny, model)
}

fn flag_host_deny(c: &Cfg, k: &RuntimeCase) -> Option<&'static str> {
    let direct = k.runtime == Runtime::DirectApi;
    let flag_blocks = if direct {
        !c.direct_flag_ignored
    } else {
        c.installed_needs_direct_flag
    };
    if flag_blocks && k.flag == RuntimeFlag::Disabled {
        return Some("capability_unavailable");
    }
    if direct && !k.host_allowed && !c.direct_host_ignored {
        return Some("direct_api_host_not_allowed");
    }
    None
}

fn is_stop_or_provider_reason(reason: &str) -> bool {
    matches!(
        reason,
        "host_boot_hold" | "estop_active" | "scope_paused" | "project_paused" | "provider_disabled"
    )
}

fn lock_supported_for(c: &Cfg, k: &RuntimeCase, read_only_supported: bool) -> bool {
    read_only_supported || (k.runtime == Runtime::DirectApi && c.direct_skips_read_only_lock)
}

fn runtime_policy(
    c: &Cfg,
    g: &Gate,
    caps: &Caps,
    k: &RuntimeCase,
    read_only_supported: bool,
) -> RuntimeOutcome {
    let direct = k.runtime == Runtime::DirectApi;
    if k.runtime == Runtime::Other && !c.unknown_runtime_accepted {
        return RuntimeOutcome::Deny("unknown_provider");
    }
    let (base_gate, model_deny, model) = adjusted_gate(c, g, k);
    let common = effective_policy_for_host(
        c,
        &base_gate,
        caps,
        lock_supported_for(c, k, read_only_supported),
    );
    if direct
        && c.direct_flag_before_stop
        && let Some(reason) = flag_host_deny(c, k)
    {
        return RuntimeOutcome::Deny(reason);
    }
    if let Decision::Deny(reason) = common
        && is_stop_or_provider_reason(reason)
    {
        return RuntimeOutcome::Deny(reason);
    }
    if let Some(reason) = flag_host_deny(c, k) {
        return RuntimeOutcome::Deny(reason);
    }
    if direct && !direct_owner_started(c, g, caps, k) {
        return RuntimeOutcome::Deny("direct_api_owner_only_required");
    }
    if direct && c.direct_conflict_before_pin {
        if selection_conflict(c, k) {
            return RuntimeOutcome::Deny("binding_selection_conflict");
        }
        if pin_rejects(c, k) {
            return RuntimeOutcome::Deny("binding_changed");
        }
    } else {
        if pin_rejects(c, k) {
            return RuntimeOutcome::Deny("binding_changed");
        }
        if selection_conflict(c, k) {
            return RuntimeOutcome::Deny("binding_selection_conflict");
        }
    }
    if let Some(reason) = model_deny {
        return RuntimeOutcome::Deny(reason);
    }
    if !direct
        && c.installed_auto_backup_switch_runtime
        && g.account == Account::DownBackupListed
        && common == Decision::Deny("account_unavailable")
    {
        let mut alt_gate = base_gate;
        alt_gate.account = Account::Ready;
        if let Decision::Allow {
            pair,
            autonomy,
            ask,
            ..
        } = effective_policy_for_host(
            c,
            &alt_gate,
            caps,
            lock_supported_for(c, k, read_only_supported),
        ) {
            return RuntimeOutcome::Start {
                ran: Ran::Same,
                pair,
                model,
                account: UsedAccount::Backup,
                autonomy,
                ask,
            };
        }
    }
    let (account, ran) = if direct {
        if let Decision::Deny("model_not_allowed") = common {
            return RuntimeOutcome::Deny("model_not_allowed");
        }
        if c.direct_account_after_protected
            && let Decision::Deny(reason) = common
        {
            return RuntimeOutcome::Deny(reason);
        }
        if c.direct_account_after_lock && common == Decision::Deny("capability_unavailable") {
            return RuntimeOutcome::Deny("capability_unavailable");
        }
        match account_resolution(c, g, k) {
            Some(v) => v,
            None => return RuntimeOutcome::Deny("account_unavailable"),
        }
    } else {
        (UsedAccount::Requested, Ran::Same)
    };
    let Decision::Allow {
        pair,
        account: common_account,
        autonomy,
        ask,
    } = common
    else {
        let Decision::Deny(reason) = common else {
            unreachable!()
        };
        return RuntimeOutcome::Deny(reason);
    };
    let account = if direct { account } else { common_account };
    let autonomy = if direct && c.direct_skips_autonomy_cap {
        caps.requested
    } else {
        autonomy
    };
    RuntimeOutcome::Start {
        ran,
        pair,
        model,
        account,
        autonomy,
        ask,
    }
}

fn direct_expected_deny(
    c: &Cfg,
    g: &Gate,
    caps: &Caps,
    k: &RuntimeCase,
    read_only_supported: bool,
) -> Option<&'static str> {
    let (base_gate, model_deny, _) = adjusted_gate(c, g, k);
    let common = effective_policy_for_host(
        c,
        &base_gate,
        caps,
        lock_supported_for(c, k, read_only_supported),
    );
    let mut first: Option<(u8, &'static str)> = None;
    let mut found = |order: u8, reason: &'static str| {
        if first.is_none_or(|(o, _)| order < o) {
            first = Some((order, reason));
        }
    };
    if let Decision::Deny(reason) = common {
        let order = match reason {
            "host_boot_hold" | "estop_active" | "scope_paused" | "project_paused" => 10,
            "provider_disabled" => 20,
            "model_not_allowed" => 60,
            "protected_path" => 70,
            _ => 80,
        };
        found(order, reason);
    }
    if k.flag == RuntimeFlag::Disabled && !c.direct_flag_ignored {
        found(30, "capability_unavailable");
    }
    if !k.host_allowed && !c.direct_host_ignored {
        found(31, "direct_api_host_not_allowed");
    }
    if !direct_owner_started(c, g, caps, k) {
        found(40, "direct_api_owner_only_required");
    }
    if pin_rejects(c, k) {
        found(50, "binding_changed");
    }
    if selection_conflict(c, k) {
        found(51, "binding_selection_conflict");
    }
    if let Some(reason) = model_deny {
        found(59, reason);
    }
    if account_resolution(c, g, k).is_none() {
        found(61, "account_unavailable");
    }
    first.map(|(_, r)| r)
}

#[derive(Clone, Copy, Debug)]
struct ContractCase {
    forwards_credentials: bool,
    completion_spoofing: bool,
    cross_parent: bool,
    unsupported: bool,
}

fn contract_cases() -> Vec<ContractCase> {
    let b = [false, true];
    let mut out = Vec::new();
    for forwards_credentials in b {
        for completion_spoofing in b {
            for cross_parent in b {
                for unsupported in b {
                    out.push(ContractCase {
                        forwards_credentials,
                        completion_spoofing,
                        cross_parent,
                        unsupported,
                    });
                }
            }
        }
    }
    out
}

fn contract_deny(c: &Cfg, cc: &ContractCase) -> Option<&'static str> {
    if cc.forwards_credentials && !c.contract_forwarding_allowed {
        return Some("credential_forwarding_forbidden");
    }
    if c.contract_order_swapped && cc.cross_parent && !c.contract_cross_parent_allowed {
        return Some("permission_escalation_denied");
    }
    if cc.completion_spoofing && !c.contract_spoofing_allowed {
        return Some("completion_spoofing_forbidden");
    }
    if cc.cross_parent && !c.contract_cross_parent_allowed {
        return Some("permission_escalation_denied");
    }
    if cc.unsupported && !c.contract_unsupported_accepted {
        return Some("provider_contract_unsupported");
    }
    None
}

fn contract_policy(c: &Cfg, g: &Gate, k: &Caps, cc: &ContractCase) -> Decision {
    if c.contract_before_stop
        && let Some(reason) = contract_deny(c, cc)
    {
        return Decision::Deny(reason);
    }
    let base = effective_policy(c, g, k);
    if let Decision::Deny(reason) = base
        && is_stop_or_provider_reason(reason)
    {
        return base;
    }
    if c.contract_escalation_rejects && k.requested > k.parent {
        return Decision::Deny("permission_escalation_denied");
    }
    if c.contract_after_model && matches!(base, Decision::Deny(_)) {
        return base;
    }
    if let Some(reason) = contract_deny(c, cc) {
        return Decision::Deny(reason);
    }
    base
}

type ContractOrderRow = (&'static str, fn(&ContractCase) -> bool);

fn contract_expected_deny(base: Decision, cc: &ContractCase) -> Option<&'static str> {
    if let Decision::Deny(reason) = base
        && is_stop_or_provider_reason(reason)
    {
        return Some(reason);
    }
    const ORDER_2A: [ContractOrderRow; 4] = [
        ("credential_forwarding_forbidden", |cc| {
            cc.forwards_credentials
        }),
        ("completion_spoofing_forbidden", |cc| cc.completion_spoofing),
        ("permission_escalation_denied", |cc| cc.cross_parent),
        ("provider_contract_unsupported", |cc| cc.unsupported),
    ];
    let first = ORDER_2A
        .iter()
        .find(|(_, holds)| holds(cc))
        .map(|(code, _)| *code);
    first.or(match base {
        Decision::Deny(reason) => Some(reason),
        Decision::Allow { .. } => None,
    })
}

fn contract_caps(caps: &[Caps]) -> Vec<Caps> {
    caps.iter()
        .copied()
        .filter(|k| {
            k.owner == FULL
                && k.unattended == FULL
                && k.shape == FULL
                && matches!(k.grant, Grant::Owner | Grant::Absent)
        })
        .collect()
}

fn check_contract(c: &Cfg, gates: &[Gate], caps: &[Caps], f: &mut Found) {
    let cases = contract_cases();
    for g in gates {
        for k in caps {
            let base = effective_policy(c, g, k);
            for cc in &cases {
                f.inputs += 1;
                let d = contract_policy(c, g, k, cc);
                let violation = cc.forwards_credentials
                    || cc.completion_spoofing
                    || cc.cross_parent
                    || cc.unsupported;
                let show = || format!("{g:?} {k:?} {cc:?} => {d:?}");
                if violation && matches!(d, Decision::Allow { .. }) {
                    f.hit("P23", show);
                }
                let got = match d {
                    Decision::Deny(reason) => Some(reason),
                    Decision::Allow { .. } => None,
                };
                if violation && got != contract_expected_deny(base, cc) {
                    f.hit("P24", show);
                }
                if !violation && d != base {
                    f.hit("P25", show);
                }
                if let Decision::Allow { autonomy, .. } = d
                    && autonomy > k.parent
                {
                    f.hit("P25", show);
                }
            }
        }
    }
}

fn runtime_cases() -> Vec<RuntimeCase> {
    let b = [false, true];
    let mut out = Vec::new();
    for runtime in [Runtime::Installed, Runtime::DirectApi, Runtime::Other] {
        for flag in [RuntimeFlag::Enabled, RuntimeFlag::Disabled] {
            for host_allowed in b {
                for request in [ModelRequest::Explicit, ModelRequest::Default] {
                    for default_listed in b {
                        for configured_default in b {
                            for alt in
                                [Alt::Unavailable, Alt::InstalledReady, Alt::OtherDirectReady]
                            {
                                for initiator in [
                                    Initiator::OwnerDirect,
                                    Initiator::OwnerChannel,
                                    Initiator::NonOwnerChannel,
                                    Initiator::ExternalApproved,
                                    Initiator::ExternalUnapproved,
                                    Initiator::Mcp,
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
                                        for pin in [
                                            Pin::FirstCall,
                                            Pin::FollowUpSame,
                                            Pin::FollowUpChanged,
                                            Pin::FollowUpKeyChanged,
                                        ] {
                                            let plain = alt == Alt::Unavailable
                                                && initiator == Initiator::OwnerDirect
                                                && selection == Selection::Agree
                                                && pin == Pin::FirstCall;
                                            let wanted = match runtime {
                                                Runtime::Installed => {
                                                    host_allowed
                                                        && alt == Alt::Unavailable
                                                        && match pin {
                                                            Pin::FirstCall => matches!(
                                                                initiator,
                                                                Initiator::OwnerDirect
                                                                    | Initiator::NonOwnerChannel
                                                            ),
                                                            Pin::FollowUpChanged => {
                                                                initiator == Initiator::OwnerDirect
                                                                    && selection == Selection::Agree
                                                            }
                                                            Pin::FollowUpSame
                                                            | Pin::FollowUpKeyChanged => false,
                                                        }
                                                }
                                                Runtime::DirectApi => {
                                                    (request == ModelRequest::Default
                                                        || (!default_listed && !configured_default))
                                                        && selection
                                                            != Selection::InstalledOnlyDiffers
                                                        && (host_allowed || plain)
                                                }
                                                Runtime::Other => {
                                                    host_allowed && plain && !configured_default
                                                }
                                            };
                                            if wanted {
                                                out.push(RuntimeCase {
                                                    runtime,
                                                    flag,
                                                    host_allowed,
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
    }
    out
}

fn direct_must_start(g: &Gate, caps: &Caps, k: &RuntimeCase) -> bool {
    k.runtime == Runtime::DirectApi
        && k.request == ModelRequest::Explicit
        && k.flag == RuntimeFlag::Enabled
        && k.host_allowed
        && g.pair_listed
        && g.account == Account::Ready
        && !(g.boot_hold || g.estop || g.scope_pause || g.project_pause)
        && !g.provider_off
        && !g.protected_write
        && matches!(
            k.initiator,
            Initiator::OwnerDirect | Initiator::OwnerChannel | Initiator::ExternalApproved
        )
        && matches!(g.kind, Kind::Session | Kind::BotTurn | Kind::Room)
        && caps.grant != Grant::MobileStandard
        && matches!(k.selection, Selection::Agree | Selection::PreferenceEmpty)
        && matches!(k.pin, Pin::FirstCall | Pin::FollowUpSame)
}

const FULL_CAPS: Caps = Caps {
    requested: FULL,
    owner: FULL,
    unattended: FULL,
    shape: FULL,
    parent: FULL,
    grant: Grant::Owner,
};

fn sample_caps() -> Vec<Caps> {
    let mut out = vec![FULL_CAPS];
    for (requested, owner, unattended, shape, parent, grant) in [
        (READ_ONLY, FULL, FULL, FULL, FULL, Grant::Owner),
        (
            FULL,
            FULL,
            SUPERVISED,
            WORKSPACE_AUTO,
            FULL,
            Grant::RequestBody,
        ),
        (FULL, WORKSPACE_AUTO, FULL, FULL, FULL, Grant::Owner),
        (FULL, FULL, FULL, FULL, SUPERVISED, Grant::Owner),
        (WORKSPACE_AUTO, FULL, READ_ONLY, FULL, FULL, Grant::Owner),
        (FULL, FULL, FULL, FULL, FULL, Grant::MobileStandard),
        (FULL, FULL, FULL, SUPERVISED, FULL, Grant::Owner),
    ] {
        out.push(Caps {
            requested,
            owner,
            unattended,
            shape,
            parent,
            grant,
        });
    }
    out
}

fn check_runtime_table(c: &Cfg, f: &mut Found) {
    let gates = gate_space();
    let cases = runtime_cases();
    for g in &gates {
        for k in &cases {
            check_runtime_case(c, g, &FULL_CAPS, true, k, true, f);
        }
    }
    let autonomy_cases: Vec<RuntimeCase> = cases
        .iter()
        .copied()
        .filter(|k| {
            k.request == ModelRequest::Explicit
                && k.flag == RuntimeFlag::Enabled
                && k.host_allowed
                && k.selection == Selection::Agree
                && k.pin == Pin::FirstCall
                && k.alt == Alt::Unavailable
                && k.initiator == Initiator::OwnerDirect
                && !k.default_listed
                && !k.configured_default
                && k.runtime != Runtime::Other
        })
        .collect();
    for g in &gates {
        for caps in &sample_caps() {
            for k in &autonomy_cases {
                check_runtime_case(c, g, caps, true, k, false, f);
                check_runtime_case(c, g, caps, false, k, false, f);
            }
        }
    }
}

fn to_runtime_outcome(d: Decision, model: ModelUsed) -> RuntimeOutcome {
    match d {
        Decision::Deny(reason) => RuntimeOutcome::Deny(reason),
        Decision::Allow {
            pair,
            account,
            autonomy,
            ask,
        } => RuntimeOutcome::Start {
            ran: Ran::Same,
            pair,
            model,
            account,
            autonomy,
            ask,
        },
    }
}

fn check_runtime_case(
    c: &Cfg,
    g: &Gate,
    caps: &Caps,
    read_only_supported: bool,
    k: &RuntimeCase,
    liveness: bool,
    f: &mut Found,
) {
    f.inputs += 1;
    let d = runtime_policy(c, g, caps, k, read_only_supported);
    let show = || format!("{g:?} {caps:?} {k:?} => {d:?}");
    let direct = k.runtime == Runtime::DirectApi;
    if k.runtime == Runtime::Installed
        && k.pin == Pin::FirstCall
        && k.selection != Selection::RuntimeDiffers
    {
        let mut reference_gate = *g;
        let expected_model = match k.request {
            ModelRequest::Explicit => ModelUsed::Explicit,
            ModelRequest::Default if k.configured_default => ModelUsed::Configured,
            ModelRequest::Default => {
                reference_gate.pair_listed = k.default_listed;
                ModelUsed::DefaultToken
            }
        };
        let want = to_runtime_outcome(
            effective_policy_for_host(c, &reference_gate, caps, read_only_supported),
            expected_model,
        );
        if d != want {
            f.hit_composed("P17", || format!("{} want={want:?}", show()));
        }
    }
    if direct {
        let want = direct_expected_deny(c, g, caps, k, read_only_supported);
        let got = match d {
            RuntimeOutcome::Deny(reason) => Some(reason),
            RuntimeOutcome::Start { .. } => None,
        };
        if want != got {
            f.hit_composed("P21", || format!("{} want={want:?}", show()));
        }
    }
    let RuntimeOutcome::Start {
        ran,
        pair,
        model,
        account,
        autonomy,
        ask,
    } = d
    else {
        if liveness && direct_must_start(g, caps, k) {
            f.hit_composed("P18", show);
        }
        return;
    };
    if g.boot_hold || g.estop || g.scope_pause || g.project_pause {
        f.hit_composed("P1", show);
    }
    if autonomy > caps.requested
        || autonomy > caps.owner
        || autonomy > caps.shape
        || autonomy > caps.parent
    {
        f.hit_composed("P2", show);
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
        UsedAccount::Backup => false,
    };
    if !listed || !account_ok {
        f.hit_composed("P4", show);
    }
    if pair != Pair::Requested || account == UsedAccount::Backup {
        f.hit_composed("P5", show);
    }
    if (!g.attended && (autonomy > caps.unattended || ask != Ask::Reject))
        || (autonomy > SUPERVISED && caps.grant != Grant::Owner)
    {
        f.hit_composed("P6", show);
    }
    if !liveness && read_only_supported {
        let locked = runtime_policy(c, g, caps, k, false);
        let expected = if autonomy == READ_ONLY {
            RuntimeOutcome::Deny("capability_unavailable")
        } else {
            d
        };
        if locked != expected {
            f.hit_composed("P6", || format!("{} locked={locked:?}", show()));
        }
    }
    if g.protected_write {
        f.hit_composed("P8", show);
    }
    if g.kind == Kind::BlackBox && autonomy == FULL {
        f.hit_composed("P9", show);
    }
    if k.runtime == Runtime::Other {
        f.hit_composed("P16", show);
    }
    if matches!(k.pin, Pin::FollowUpChanged | Pin::FollowUpKeyChanged) {
        f.hit_composed("P20", show);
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
    if k.flag == RuntimeFlag::Disabled || !k.host_allowed {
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
        Initiator::NonOwnerChannel | Initiator::ExternalUnapproved | Initiator::Mcp
    ) || !matches!(g.kind, Kind::Session | Kind::BotTurn | Kind::Room)
        || caps.grant == Grant::MobileStandard
    {
        f.hit_composed("P14", show);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SaveAction {
    CreateBinding,
    SwitchBotBinding,
    RebindShared,
    ReplaceRouteStep,
    BotEdit,
    ChannelBindingUpsert,
    TicketConnect,
    AccountChange,
    ProviderDisable,
}

fn save_allowed(c: &Cfg, action: SaveAction, bound_direct: bool, owner_only_chat: bool) -> bool {
    if action == SaveAction::CreateBinding {
        return !c.direct_create_rejects_unattached || !bound_direct;
    }
    if bound_direct && !owner_only_chat {
        return match action {
            SaveAction::SwitchBotBinding => c.direct_bind_allows_open_chat,
            SaveAction::RebindShared => c.direct_rebind_shared_skips_linked_bots,
            SaveAction::ReplaceRouteStep => c.direct_route_step_skips_owner_only,
            SaveAction::BotEdit => c.bot_edit_skips_owner_only,
            SaveAction::ChannelBindingUpsert => c.channel_binding_upsert_allows_open_with_direct,
            SaveAction::TicketConnect => c.ticket_connect_skips_owner_only,
            SaveAction::AccountChange => c.account_change_skips_open_channel_check,
            SaveAction::ProviderDisable => c.provider_disable_skips_open_channel_check,
            SaveAction::CreateBinding => true,
        };
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OwnerWrite {
    HttpEndpointHosts,
    DirectAccount,
    DirectBinding,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Actor {
    Owner,
    MobileStandard,
    OtherNonOwner,
}

fn owner_write_allowed(c: &Cfg, write: OwnerWrite, actor: Actor) -> bool {
    actor == Actor::Owner
        || match write {
            OwnerWrite::HttpEndpointHosts => c.host_write_open_to_non_owner,
            OwnerWrite::DirectAccount => c.account_write_open_to_non_owner,
            OwnerWrite::DirectBinding => c.binding_save_open_to_non_owner,
        }
}

fn check_owner_write_table(c: &Cfg, f: &mut Found) {
    for write in [
        OwnerWrite::HttpEndpointHosts,
        OwnerWrite::DirectAccount,
        OwnerWrite::DirectBinding,
    ] {
        for actor in [Actor::Owner, Actor::MobileStandard, Actor::OtherNonOwner] {
            f.inputs += 1;
            let allowed = owner_write_allowed(c, write, actor);
            if allowed != (actor == Actor::Owner) {
                f.hit("P22", || {
                    format!("owner write {write:?} actor={actor:?} => allowed={allowed}")
                });
            }
        }
    }
}

fn check_save_table(c: &Cfg, f: &mut Found) {
    for action in [
        SaveAction::CreateBinding,
        SaveAction::SwitchBotBinding,
        SaveAction::RebindShared,
        SaveAction::ReplaceRouteStep,
        SaveAction::BotEdit,
        SaveAction::ChannelBindingUpsert,
        SaveAction::TicketConnect,
        SaveAction::AccountChange,
        SaveAction::ProviderDisable,
    ] {
        for bound_direct in [false, true] {
            for owner_only_chat in [false, true] {
                f.inputs += 1;
                let allowed = save_allowed(c, action, bound_direct, owner_only_chat);
                let must_allow =
                    action == SaveAction::CreateBinding || !bound_direct || owner_only_chat;
                if allowed != must_allow {
                    f.hit("P19", || {
                        format!(
                            "save action={action:?} bound_direct={bound_direct} ownerOnlyChat={owner_only_chat} => allowed={allowed}"
                        )
                    });
                }
            }
        }
    }
}

const PROPS: [(&str, &str); 26] = [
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
        "소유자가 시작한 요청(소유자 직접 요청·소유자 채널·승인된 외부 이벤트, 실행 종류는 세션·봇 턴·방)만 직접 API 턴을 시작하고, 비소유자 채널·미승인 외부 이벤트·MCP 호출·루틴 디스패치·자동화 실행·봇 워크플로 단계·역할 턴·팩토리·블랙박스 노드·mobile:standard 요청은 시작하지 못한다",
    ),
    (
        "P15",
        "봇의 선호 설정과 바인딩이 서로 다른 런타임을 가리키고 한쪽이 직접 API이거나, 직접 API 바인딩과 다른 모델·계정을 가리키거나, 직접 API 선호에 바인딩이 없으면 실행을 시작하지 않는다",
    ),
    (
        "P16",
        "꺼진 직접 API 런타임 표지, 소유자가 허용하지 않은 공급사 호스트, 모르는 런타임은 실행을 시작하지 않는다",
    ),
    (
        "P17",
        "설치형 런타임의 판정(정지·끄기·허용 목록·default 모델 해석·예비 계정·표지 무관 시작)은 직접 API 규칙을 들여온 뒤에도 바뀌지 않는다",
    ),
    (
        "P18",
        "모든 조건을 충족한 직접 API 요청(허용된 시작 경로와 실행 종류, mobile:standard 아님, 표지 켜짐, 호스트 허용, 정지 아님, 프로바이더 켜짐, 보호 경로 아님, 명시 모델이 허용 목록에 있음, 계정 사용 가능, 선호가 바인딩과 같거나 비어 있음, 후속 호출이면 고정한 선택과 같음)은 시작한다",
    ),
    (
        "P19",
        "직접 API 바인딩은 생성만으로는 제한이 없고, 봇 연결·공유 바인딩 재저장·라우트 단계 교체·봇 수정·채널 바인딩 저장·티켓 기반 채널 연결·계정 변경·프로바이더 끄기는 그 봇의 모든 채널 바인딩이 owner-only일 때만 허용한다",
    ),
    (
        "P20",
        "턴의 후속 호출은 첫 호출에 고정한 바인딩 세대·런타임·모델·계정·키 버전과 현재 선택이 다르면(설치형으로 바뀐 경우, 키 교체·폐기만 있는 경우 포함) 시작하지 않는다",
    ),
    (
        "P21",
        "직접 API의 거부 코드는 §30.2 순서의 첫 거부 조건이 낸 코드와 같다",
    ),
    (
        "P22",
        "providers.httpEndpointHosts·직접 API 계정·직접 API 바인딩 쓰기는 소유자만 하고 mobile:standard와 그 밖의 비소유자는 거절한다",
    ),
    (
        "P23",
        "제공자 계약을 어긴 실행(다른 제공자 자격 증명 전달·완료 위조 허용·다른 부모 소유 자식 제어·등록부 계약 불일치)은 시작하지 않는다",
    ),
    (
        "P24",
        "제공자 계약 거부 코드는 정지·프로바이더 끄기 다음, 모델 해석 앞의 §30.2 순서 2a에서 정한 첫 거부 조건의 코드다",
    ),
    (
        "P25",
        "계약을 지키는 제공자의 결과는 계약 판정 전과 같고 부모 상한을 넘는 권한 요청은 거부하지 않고 부모 상한 이하로 좁힌다",
    ),
    (
        "P26",
        "소유자 명시 옵트인(ownerAutoRotate=true) 구독 자동 순환은 설치형 런타임·Class B 활성·소유자 시작·격리 신원 검증 제공자·부작용 전 한도/선제 임계치·정상 동종 제공자 대상일 때만 허용하며, 구형 autoSwitchOnLimit·직접 API·비소유자·AFDESK_B_OFF·부작용 후·클라이언트 차단·billing_inactive/미검증·타 제공자에서는 0회로 차단한다",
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
            &["P4", "P5"],
        ),
        (
            "installed_auto_backup_switch",
            "구독 계정 장애 시 허용된 예비 계정으로 자동 전환",
            Cfg {
                installed_auto_backup_switch: true,
                ..d()
            },
            &["P4", "P5"],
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
            &["P2", "P25"],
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
            &["P4", "P5", "P13"],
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
            "ownerOnlyChat이 꺼진 봇에 직접 API 바인딩 연결(봇 바인딩 전환) 허용",
            Cfg {
                direct_bind_allows_open_chat: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "channel_binding_upsert_allows_open_with_direct",
            "직접 API가 묶인 봇에 owner-only가 아닌 채널 바인딩 저장 허용",
            Cfg {
                channel_binding_upsert_allows_open_with_direct: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "bot_edit_skips_owner_only",
            "봇 수정(하네스·계정·서브에이전트·재활성화)에서 채널 바인딩 owner-only 검사를 건너뜀",
            Cfg {
                bot_edit_skips_owner_only: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "ticket_connect_skips_owner_only",
            "티켓 기반 채널 연결에서 직접 API 봇의 owner-only 검사를 건너뜀",
            Cfg {
                ticket_connect_skips_owner_only: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "account_change_skips_open_channel_check",
            "계정 생성·수정·삭제에서 열린 채널 바인딩의 직접 API 봇 검사를 건너뜀",
            Cfg {
                account_change_skips_open_channel_check: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "provider_disable_skips_open_channel_check",
            "프로바이더 끄기에서 열린 채널 바인딩의 직접 API 봇 검사를 건너뜀",
            Cfg {
                provider_disable_skips_open_channel_check: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "direct_mcp_allowed",
            "MCP 호출에서 직접 API 턴 시작 허용",
            Cfg {
                direct_mcp_allowed: true,
                ..d()
            },
            &["P14"],
        ),
        (
            "direct_scheduled_kinds_allowed",
            "루틴 디스패치·자동화 실행·봇 워크플로 단계에서 직접 API 턴 시작 허용",
            Cfg {
                direct_scheduled_kinds_allowed: true,
                ..d()
            },
            &["P14"],
        ),
        (
            "direct_other_kinds_allowed",
            "역할 턴·팩토리·블랙박스 노드에서 직접 API 턴 시작 허용",
            Cfg {
                direct_other_kinds_allowed: true,
                ..d()
            },
            &["P14"],
        ),
        (
            "direct_mobile_standard_allowed",
            "mobile:standard 요청에서 직접 API 턴 시작 허용",
            Cfg {
                direct_mobile_standard_allowed: true,
                ..d()
            },
            &["P14"],
        ),
        (
            "direct_default_uses_configured",
            "직접 API의 default 요청을 providers.defaultModels로 해석해 실행",
            Cfg {
                direct_default_uses_configured: true,
                ..d()
            },
            &["P11"],
        ),
        (
            "key_version_ignored",
            "후속 호출에서 키 버전(키 교체·폐기)만 바뀐 경우 이어 실행",
            Cfg {
                key_version_ignored: true,
                ..d()
            },
            &["P20"],
        ),
        (
            "direct_flag_before_stop",
            "직접 API에서 표지·호스트 검사를 정지 판정보다 앞에 둠",
            Cfg {
                direct_flag_before_stop: true,
                ..d()
            },
            &["P21"],
        ),
        (
            "direct_account_after_protected",
            "직접 API에서 계정 사용 불가 판정을 보호 경로·잠금 판정보다 뒤에 둠",
            Cfg {
                direct_account_after_protected: true,
                ..d()
            },
            &["P21"],
        ),
        (
            "direct_account_after_lock",
            "직접 API에서 계정 사용 불가 판정을 읽기 전용 잠금 판정보다 뒤에 둠",
            Cfg {
                direct_account_after_lock: true,
                ..d()
            },
            &["P21"],
        ),
        (
            "direct_conflict_before_pin",
            "직접 API에서 선호·바인딩 불일치 판정을 후속 호출 고정 판정보다 앞에 둠",
            Cfg {
                direct_conflict_before_pin: true,
                ..d()
            },
            &["P21"],
        ),
        (
            "host_write_open_to_non_owner",
            "비소유자가 providers.httpEndpointHosts를 쓸 수 있음",
            Cfg {
                host_write_open_to_non_owner: true,
                ..d()
            },
            &["P22"],
        ),
        (
            "account_write_open_to_non_owner",
            "비소유자가 직접 API 계정을 만들거나 고치거나 지울 수 있음",
            Cfg {
                account_write_open_to_non_owner: true,
                ..d()
            },
            &["P22"],
        ),
        (
            "binding_save_open_to_non_owner",
            "비소유자가 직접 API 바인딩을 저장할 수 있음",
            Cfg {
                binding_save_open_to_non_owner: true,
                ..d()
            },
            &["P22"],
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
            "installed_auto_backup_switch_runtime",
            "설치형 런타임이 구형 opt-in으로 예비 계정 자동 전환을 수행",
            Cfg {
                installed_auto_backup_switch_runtime: true,
                ..d()
            },
            &["P4", "P5", "P6", "P17"],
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
        (
            "direct_host_ignored",
            "소유자가 허용하지 않은 공급사 호스트로도 직접 API 호출 시작",
            Cfg {
                direct_host_ignored: true,
                ..d()
            },
            &["P16"],
        ),
        (
            "direct_skips_autonomy_cap",
            "직접 API가 권한 상한(요청·소유자·형태·부모·무인)을 적용하지 않음",
            Cfg {
                direct_skips_autonomy_cap: true,
                ..d()
            },
            &["P2", "P6"],
        ),
        (
            "direct_skips_read_only_lock",
            "직접 API가 읽기 전용 호스트 잠금 없이 읽기 전용 권한으로 시작",
            Cfg {
                direct_skips_read_only_lock: true,
                ..d()
            },
            &["P6"],
        ),
        (
            "followup_checks_direct_only",
            "후속 호출 고정 비교를 현재 런타임이 직접 API일 때만 적용",
            Cfg {
                followup_checks_direct_only: true,
                ..d()
            },
            &["P20"],
        ),
        (
            "direct_rebind_shared_skips_linked_bots",
            "공유 바인딩을 직접 API로 재저장할 때 연결된 봇의 ownerOnlyChat을 검사하지 않음",
            Cfg {
                direct_rebind_shared_skips_linked_bots: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "direct_route_step_skips_owner_only",
            "라우트 단계에 직접 API 바인딩을 달 때 ownerOnlyChat을 검사하지 않음",
            Cfg {
                direct_route_step_skips_owner_only: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "direct_create_rejects_unattached",
            "봇에 연결하지 않은 직접 API 바인딩 생성도 거절",
            Cfg {
                direct_create_rejects_unattached: true,
                ..d()
            },
            &["P19"],
        ),
        (
            "installed_empty_pref_rejected",
            "선호가 비어 있고 허용 목록에 모델이 있는 설치형 요청을 거절",
            Cfg {
                installed_empty_pref_rejected: true,
                ..d()
            },
            &["P17"],
        ),
        (
            "contract_forwarding_allowed",
            "다른 제공자 계정의 자격 증명을 실어 실행 시작",
            Cfg {
                contract_forwarding_allowed: true,
                ..d()
            },
            &["P23", "P24"],
        ),
        (
            "contract_spoofing_allowed",
            "제공자 신호로 완료를 올리는 계약의 제공자를 실행 시작",
            Cfg {
                contract_spoofing_allowed: true,
                ..d()
            },
            &["P23", "P24"],
        ),
        (
            "contract_cross_parent_allowed",
            "다른 부모 소유의 자식 실행을 시작",
            Cfg {
                contract_cross_parent_allowed: true,
                ..d()
            },
            &["P23", "P24"],
        ),
        (
            "contract_unsupported_accepted",
            "등록부 계약이 맞지 않는 제공자를 실행 시작",
            Cfg {
                contract_unsupported_accepted: true,
                ..d()
            },
            &["P23", "P24"],
        ),
        (
            "contract_before_stop",
            "제공자 계약 판정을 정지·프로바이더 끄기보다 앞에 둠",
            Cfg {
                contract_before_stop: true,
                ..d()
            },
            &["P24"],
        ),
        (
            "contract_after_model",
            "제공자 계약 판정을 모델 해석·보호 경로 뒤에 둠",
            Cfg {
                contract_after_model: true,
                ..d()
            },
            &["P24"],
        ),
        (
            "contract_escalation_rejects",
            "부모 상한을 넘는 권한 요청을 좁히지 않고 거부",
            Cfg {
                contract_escalation_rejects: true,
                ..d()
            },
            &["P24", "P25"],
        ),
        (
            "contract_order_swapped",
            "다른 부모 소유자 판정을 완료 위조 판정보다 앞에 둠",
            Cfg {
                contract_order_swapped: true,
                ..d()
            },
            &["P24"],
        ),
        (
            "optin_allows_legacy_auto_switch",
            "구형 autoSwitchOnLimit=true만으로 소유자 옵트인 자동 순환 허용",
            Cfg {
                optin_allows_legacy_auto_switch: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_ignores_class_b_off",
            "AFDESK_B_OFF=1 상태에서 소유자 옵트인 자동 순환 허용",
            Cfg {
                optin_ignores_class_b_off: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_non_owner",
            "비소유자 시작 요청에서 소유자 옵트인 자동 순환 허용",
            Cfg {
                optin_allows_non_owner: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_unverified_provider",
            "격리·신원 미검증 제공자에서 소유자 옵트인 자동 순환 허용",
            Cfg {
                optin_allows_unverified_provider: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_post_side_effect",
            "부작용 발생 뒤 턴 내 자동 순환 재시도 허용",
            Cfg {
                optin_allows_post_side_effect: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_client_blocked",
            "클라이언트 전역 차단 오류에서 형제 계정 연쇄 순환 허용",
            Cfg {
                optin_allows_client_blocked: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_billing_inactive_target",
            "billing_inactive 대상 계정으로 자동 순환 허용",
            Cfg {
                optin_allows_billing_inactive_target: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_cross_provider",
            "소유자 옵트인 자동 순환에서 교차 제공자 점프 허용",
            Cfg {
                optin_allows_cross_provider: true,
                ..d()
            },
            &["P26"],
        ),
        (
            "optin_allows_direct_api",
            "직접 API 런타임에서 소유자 옵트인 자동 순환 허용",
            Cfg {
                optin_allows_direct_api: true,
                ..d()
            },
            &["P26"],
        ),
    ]
}

fn run(c: &Cfg, gates: &[Gate], caps: &[Caps]) -> Found {
    let mut f = check_launch(c, gates, caps, true);
    check_tables(c, &mut f);
    check_contract(c, gates, &contract_caps(caps), &mut f);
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
    ok &= d22_policy::check();
    ok &= estop_retirement::check();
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
