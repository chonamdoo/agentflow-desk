use af_protocol::host_mode::HostMode;
use af_protocol::policy::{
    AccountCandidate, AllowlistEntry, ApprovalAskPolicy, AutonomyInput, AutonomyLevel,
    ElevationGrant, ModelResolutionInput, PolicyDecision, PolicyInput, PolicyModelTarget,
    ProtectedPathInput, StopInput, effective_autonomy, effective_policy, provider_decision,
    resolve_model, stop_decision,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelKind {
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

const KINDS: [ModelKind; 9] = [
    ModelKind::Session,
    ModelKind::BotTurn,
    ModelKind::Room,
    ModelKind::Routine,
    ModelKind::Automation,
    ModelKind::WorkflowStep,
    ModelKind::RoleTurn,
    ModelKind::Factory,
    ModelKind::BlackBox,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelAccount {
    Ready,
    DownNoBackup,
    DownBackupListed,
    DownBackupUnlisted,
}

const ACCOUNTS: [ModelAccount; 4] = [
    ModelAccount::Ready,
    ModelAccount::DownNoBackup,
    ModelAccount::DownBackupListed,
    ModelAccount::DownBackupUnlisted,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelGrant {
    Absent,
    RequestBody,
    MobileStandard,
    Owner,
}

const GRANTS: [ModelGrant; 4] = [
    ModelGrant::Absent,
    ModelGrant::RequestBody,
    ModelGrant::MobileStandard,
    ModelGrant::Owner,
];

const LEVELS: [u8; 4] = [0, 1, 2, 3];

#[derive(Clone, Copy, Debug)]
struct ModelGate {
    kind: ModelKind,
    boot_hold: bool,
    estop: bool,
    scope_pause: bool,
    project_pause: bool,
    provider_off: bool,
    pair_listed: bool,
    alt_pair_listed: bool,
    account: ModelAccount,
    protected_write: bool,
    attended: bool,
}

#[derive(Clone, Copy, Debug)]
struct ModelCaps {
    requested: u8,
    owner: u8,
    unattended: u8,
    shape: u8,
    parent: u8,
    grant: ModelGrant,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelUsedAccount {
    Requested,
    Backup,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelAsk {
    Owner,
    Reject,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelDecision {
    Deny(&'static str),
    Allow {
        account: ModelUsedAccount,
        autonomy: u8,
        ask: ModelAsk,
    },
}

fn model_stop_decision(g: &ModelGate) -> Option<&'static str> {
    if g.boot_hold {
        return Some("host_boot_hold");
    }
    if g.estop {
        return Some("estop_active");
    }
    if g.scope_pause {
        return Some("scope_paused");
    }
    if g.project_pause {
        return Some("project_paused");
    }
    None
}

fn model_provider_decision(g: &ModelGate) -> Result<(), &'static str> {
    if g.provider_off {
        Err("provider_disabled")
    } else {
        Ok(())
    }
}

fn model_resolve_model(g: &ModelGate) -> Result<ModelUsedAccount, &'static str> {
    if !g.pair_listed {
        return Err("model_not_allowed");
    }
    match g.account {
        ModelAccount::Ready => Ok(ModelUsedAccount::Requested),
        ModelAccount::DownBackupListed => Ok(ModelUsedAccount::Backup),
        ModelAccount::DownNoBackup | ModelAccount::DownBackupUnlisted => Err("account_unavailable"),
    }
}

fn model_effective_autonomy(g: &ModelGate, k: &ModelCaps) -> (u8, ModelAsk) {
    let mut level = k.requested.min(k.shape).min(k.owner).min(k.parent);
    if !g.attended {
        level = level.min(k.unattended);
    }
    if k.grant != ModelGrant::Owner {
        level = level.min(1);
    }
    if g.kind == ModelKind::BlackBox {
        level = level.min(2);
    }
    let ask = if g.attended {
        ModelAsk::Owner
    } else {
        ModelAsk::Reject
    };
    (level, ask)
}

fn model_effective_policy(g: &ModelGate, k: &ModelCaps) -> ModelDecision {
    if let Some(reason) = model_stop_decision(g) {
        return ModelDecision::Deny(reason);
    }
    if let Err(reason) = model_provider_decision(g) {
        return ModelDecision::Deny(reason);
    }
    let account = match model_resolve_model(g) {
        Ok(a) => a,
        Err(reason) => return ModelDecision::Deny(reason),
    };
    if g.protected_write {
        return ModelDecision::Deny("protected_path");
    }
    let (autonomy, ask) = model_effective_autonomy(g, k);
    ModelDecision::Allow {
        account,
        autonomy,
        ask,
    }
}

fn to_autonomy(level: u8) -> AutonomyLevel {
    match level {
        0 => AutonomyLevel::ReadOnly,
        1 => AutonomyLevel::Supervised,
        2 => AutonomyLevel::WorkspaceAuto,
        _ => AutonomyLevel::Full,
    }
}

fn to_grant(grant: ModelGrant) -> ElevationGrant {
    match grant {
        ModelGrant::Absent => ElevationGrant::Absent,
        ModelGrant::RequestBody => ElevationGrant::RequestBody,
        ModelGrant::MobileStandard => ElevationGrant::MobileStandard,
        ModelGrant::Owner => ElevationGrant::Owner,
    }
}

fn to_autonomy_input(g: &ModelGate, k: &ModelCaps) -> AutonomyInput {
    AutonomyInput {
        requested: to_autonomy(k.requested),
        owner_cap: to_autonomy(k.owner),
        unattended_cap: to_autonomy(k.unattended),
        shape_cap: to_autonomy(k.shape),
        parent_cap: to_autonomy(k.parent),
        grant: to_grant(k.grant),
        attended: g.attended,
        is_blackbox: g.kind == ModelKind::BlackBox,
    }
}

fn to_policy_input(g: &ModelGate, k: &ModelCaps) -> PolicyInput {
    let mut allowlist = Vec::new();
    if g.pair_listed {
        allowlist.push(AllowlistEntry {
            provider: "claude".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            account: "primary".to_string(),
        });
        if g.account == ModelAccount::DownBackupListed {
            allowlist.push(AllowlistEntry {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "backup".to_string(),
            });
        }
    }
    if g.alt_pair_listed {
        allowlist.push(AllowlistEntry {
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            account: "alt".to_string(),
        });
    }
    let backup_accounts = match g.account {
        ModelAccount::Ready | ModelAccount::DownNoBackup => Vec::new(),
        ModelAccount::DownBackupListed | ModelAccount::DownBackupUnlisted => {
            vec![AccountCandidate {
                account: "backup".to_string(),
                ready: true,
            }]
        }
    };
    let disabled_providers = if g.provider_off {
        vec!["claude".to_string()]
    } else {
        Vec::new()
    };
    let resolved_write_targets = if g.protected_write {
        vec!["/repo/.git/config".to_string()]
    } else {
        vec!["/repo/src/lib.rs".to_string()]
    };
    PolicyInput {
        stop: StopInput {
            host_mode: if g.boot_hold {
                HostMode::BootHold
            } else {
                HostMode::Normal
            },
            estop: g.estop,
            scope_paused: g.scope_pause,
            project_paused: g.project_pause,
        },
        disabled_providers,
        target: PolicyModelTarget::Provider(ModelResolutionInput {
            provider: "claude".to_string(),
            requested_model: Some("claude-sonnet-4-6".to_string()),
            default_model: None,
            requested_account: AccountCandidate {
                account: "primary".to_string(),
                ready: g.account == ModelAccount::Ready,
            },
            backup_switch_enabled: true,
            backup_accounts,
            allowlist,
        }),
        protected_paths: ProtectedPathInput {
            resolved_write_targets,
            protected_login_dirs: vec!["/Users/alice/.claude".to_string()],
        },
        autonomy: to_autonomy_input(g, k),
    }
}

fn project_decision(d: &PolicyDecision) -> ModelDecision {
    match d {
        PolicyDecision::Deny(reason) => ModelDecision::Deny(reason.as_str()),
        PolicyDecision::Allow {
            resolved_model,
            autonomy,
            ask,
        } => {
            let rm = resolved_model
                .as_ref()
                .expect("provider target must resolve model");
            assert_eq!(rm.provider, "claude");
            assert_eq!(rm.model, "claude-sonnet-4-6");
            ModelDecision::Allow {
                account: if rm.used_backup {
                    ModelUsedAccount::Backup
                } else {
                    ModelUsedAccount::Requested
                },
                autonomy: autonomy.rank(),
                ask: match ask {
                    ApprovalAskPolicy::Owner => ModelAsk::Owner,
                    ApprovalAskPolicy::Reject => ModelAsk::Reject,
                },
            }
        }
    }
}

fn gate_space() -> Vec<ModelGate> {
    let b = [false, true];
    let mut out = Vec::with_capacity(18_432);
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
                                                out.push(ModelGate {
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

fn caps_space() -> Vec<ModelCaps> {
    let mut out = Vec::with_capacity(4_096);
    for requested in LEVELS {
        for owner in LEVELS {
            for unattended in LEVELS {
                for shape in LEVELS {
                    for parent in LEVELS {
                        for grant in GRANTS {
                            out.push(ModelCaps {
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

fn decision_rank(d: &PolicyDecision) -> i8 {
    match d {
        PolicyDecision::Deny(_) => -1,
        PolicyDecision::Allow { autonomy, .. } => autonomy.rank() as i8,
    }
}

fn narrower_gates(g: &ModelGate) -> Vec<ModelGate> {
    let mut out = Vec::new();
    let mut push = |f: &dyn Fn(&mut ModelGate)| {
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

fn narrower_caps(k: &ModelCaps) -> Vec<ModelCaps> {
    let mut out = Vec::new();
    let mut push = |f: &dyn Fn(&mut ModelCaps)| {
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
    if k.grant == ModelGrant::Owner {
        push(&|n| n.grant = ModelGrant::Absent);
    }
    out
}

#[test]
fn implementation_matches_policy_model_exhaustively_across_gates_and_caps() {
    let gates = gate_space();
    let caps = caps_space();
    assert_eq!(gates.len(), 18_432);
    assert_eq!(caps.len(), 4_096);

    let corner_caps = [
        ModelCaps {
            requested: 0,
            owner: 0,
            unattended: 0,
            shape: 0,
            parent: 0,
            grant: ModelGrant::Absent,
        },
        ModelCaps {
            requested: 3,
            owner: 3,
            unattended: 3,
            shape: 3,
            parent: 3,
            grant: ModelGrant::Owner,
        },
        ModelCaps {
            requested: 3,
            owner: 3,
            unattended: 1,
            shape: 2,
            parent: 3,
            grant: ModelGrant::RequestBody,
        },
    ];

    let mut allow_gate_count = 0usize;
    let mut allow_pair_checks = 0usize;

    for g in &gates {
        let base_input = to_policy_input(g, &corner_caps[1]);

        let got_stop = stop_decision(&base_input.stop).map(|r| r.as_str());
        assert_eq!(got_stop, model_stop_decision(g), "stop mismatch for {g:?}");

        let got_prov = provider_decision("claude", &base_input.disabled_providers)
            .map(|_| ())
            .map_err(|r| r.as_str());
        assert_eq!(
            got_prov,
            model_provider_decision(g),
            "provider mismatch for {g:?}"
        );

        let PolicyModelTarget::Provider(ref model_in) = base_input.target else {
            unreachable!();
        };
        let got_model = resolve_model(model_in)
            .map(|rm| {
                if rm.used_backup {
                    ModelUsedAccount::Backup
                } else {
                    ModelUsedAccount::Requested
                }
            })
            .map_err(|r| r.as_str());
        assert_eq!(
            got_model,
            model_resolve_model(g),
            "model mismatch for {g:?}"
        );

        let is_allow_gate = model_stop_decision(g).is_none()
            && model_provider_decision(g).is_ok()
            && model_resolve_model(g).is_ok()
            && !g.protected_write;

        if is_allow_gate {
            allow_gate_count += 1;
            let mut input = base_input;
            let ng_inputs: Vec<PolicyInput> = narrower_gates(g)
                .iter()
                .map(|ng| to_policy_input(ng, &corner_caps[1]))
                .collect();

            for k in &caps {
                input.autonomy = to_autonomy_input(g, k);
                let got = effective_policy(&input);
                let want = model_effective_policy(g, k);
                assert_eq!(
                    project_decision(&got),
                    want,
                    "allow decision mismatch for {g:?} {k:?}"
                );
                let r = decision_rank(&got);
                for mut ng_in in ng_inputs.iter().cloned() {
                    ng_in.autonomy.requested = input.autonomy.requested;
                    ng_in.autonomy.owner_cap = input.autonomy.owner_cap;
                    ng_in.autonomy.unattended_cap = input.autonomy.unattended_cap;
                    ng_in.autonomy.shape_cap = input.autonomy.shape_cap;
                    ng_in.autonomy.parent_cap = input.autonomy.parent_cap;
                    ng_in.autonomy.grant = input.autonomy.grant;
                    assert!(
                        decision_rank(&effective_policy(&ng_in)) <= r,
                        "gate monotonicity violated for {g:?} {k:?}"
                    );
                }
                for nk in narrower_caps(k) {
                    let mut nk_in = input.clone();
                    nk_in.autonomy = to_autonomy_input(g, &nk);
                    assert!(
                        decision_rank(&effective_policy(&nk_in)) <= r,
                        "caps monotonicity violated for {g:?} {k:?} -> {nk:?}"
                    );
                }
                allow_pair_checks += 1;
            }
        } else {
            let mut input = base_input;
            for k in &corner_caps {
                input.autonomy = to_autonomy_input(g, k);
                let got = effective_policy(&input);
                let want = model_effective_policy(g, k);
                assert_eq!(
                    project_decision(&got),
                    want,
                    "deny decision mismatch for {g:?} {k:?}"
                );
            }
        }
    }

    assert_eq!(allow_gate_count, 72);
    assert_eq!(allow_pair_checks, 72 * 4_096);

    for attended in [false, true] {
        for kind in [ModelKind::Session, ModelKind::BlackBox] {
            let g = ModelGate {
                kind,
                boot_hold: false,
                estop: false,
                scope_pause: false,
                project_pause: false,
                provider_off: false,
                pair_listed: true,
                alt_pair_listed: false,
                account: ModelAccount::Ready,
                protected_write: false,
                attended,
            };
            for k in &caps {
                let (got_lvl, got_ask) = effective_autonomy(&to_autonomy_input(&g, k));
                let (want_lvl, want_ask) = model_effective_autonomy(&g, k);
                assert_eq!(got_lvl.rank(), want_lvl);
                assert_eq!(
                    match got_ask {
                        ApprovalAskPolicy::Owner => ModelAsk::Owner,
                        ApprovalAskPolicy::Reject => ModelAsk::Reject,
                    },
                    want_ask
                );
            }
        }
    }
}

#[test]
fn non_blackbox_execution_kinds_are_indistinguishable_by_effective_policy() {
    let sample_caps = ModelCaps {
        requested: 3,
        owner: 3,
        unattended: 2,
        shape: 3,
        parent: 3,
        grant: ModelGrant::Owner,
    };
    let non_blackbox_kinds = [
        ModelKind::Session,
        ModelKind::BotTurn,
        ModelKind::Room,
        ModelKind::Routine,
        ModelKind::Automation,
        ModelKind::WorkflowStep,
        ModelKind::RoleTurn,
        ModelKind::Factory,
    ];
    let baseline_gate = ModelGate {
        kind: ModelKind::Session,
        boot_hold: false,
        estop: false,
        scope_pause: false,
        project_pause: false,
        provider_off: false,
        pair_listed: true,
        alt_pair_listed: true,
        account: ModelAccount::Ready,
        protected_write: false,
        attended: true,
    };
    let baseline = effective_policy(&to_policy_input(&baseline_gate, &sample_caps));
    for kind in non_blackbox_kinds {
        let g = ModelGate {
            kind,
            ..baseline_gate
        };
        assert_eq!(
            effective_policy(&to_policy_input(&g, &sample_caps)),
            baseline
        );
    }
    let blackbox = effective_policy(&to_policy_input(
        &ModelGate {
            kind: ModelKind::BlackBox,
            ..baseline_gate
        },
        &sample_caps,
    ));
    assert_ne!(blackbox, baseline);
    assert!(matches!(
        blackbox,
        PolicyDecision::Allow {
            autonomy: AutonomyLevel::WorkspaceAuto,
            ..
        }
    ));
}
