mod canonical_model {
    include!("../../../../design/model/src/bin/policy_model.rs");

    mod correspondence_tests {
        use af_protocol::host_mode::HostMode;
        use af_protocol::policy::{
            AccountCandidate, AllowlistEntry, ApprovalAskPolicy, AutonomyInput, AutonomyLevel,
            ElevationGrant, ModelResolutionInput, PolicyDecision, PolicyInput, PolicyModelTarget,
            ProtectedPathInput, ProviderContractInput, StopInput,
        };

        use super::*;

        fn consume_unused_canonical_model_items() {
            let main_fn: fn() -> ExitCode = super::main;
            let _ = main_fn;
            let _ = PROPS.len();
            let _ = KINDS.len();
            let _ = ACCOUNTS.len();
            let _ = GRANTS.len();
            let _ = LEVELS.len();
            let _ = (READ_ONLY, SUPERVISED, WORKSPACE_AUTO, FULL);
            let _ = variants as fn() -> Vec<_>;
            let _ = check_launch as fn(&Cfg, &[Gate], &[Caps], bool) -> Found;
            let _ = check_tables as fn(&Cfg, &mut Found);
            let _ = rank as fn(Decision) -> i8;
            let _ = stop_sweep as fn(&Cfg, Kind, bool, bool) -> Sweep;
            let _ = step_advances as fn(&Cfg, bool) -> bool;
            let _ = run_complete as fn(&Cfg, bool, bool) -> bool;
            let _ = may_delete_harness as fn(&Cfg, bool, bool, bool) -> bool;
            let _ = (Sweep::Interrupt, Sweep::Leave);
            let _ = (Pair::Requested, Pair::Alternate);
        }

        fn to_autonomy(level: u8) -> AutonomyLevel {
            match level {
                0 => AutonomyLevel::ReadOnly,
                1 => AutonomyLevel::Supervised,
                2 => AutonomyLevel::WorkspaceAuto,
                _ => AutonomyLevel::Full,
            }
        }

        fn to_grant(grant: Grant) -> ElevationGrant {
            match grant {
                Grant::Absent => ElevationGrant::Absent,
                Grant::RequestBody => ElevationGrant::RequestBody,
                Grant::MobileStandard => ElevationGrant::MobileStandard,
                Grant::Owner => ElevationGrant::Owner,
            }
        }

        fn to_autonomy_input(g: &Gate, k: &Caps) -> AutonomyInput {
            AutonomyInput {
                requested: to_autonomy(k.requested),
                owner_cap: to_autonomy(k.owner),
                unattended_cap: to_autonomy(k.unattended),
                shape_cap: to_autonomy(k.shape),
                parent_cap: to_autonomy(k.parent),
                grant: to_grant(k.grant),
                attended: g.attended,
                is_blackbox: g.kind == Kind::BlackBox,
            }
        }

        fn to_policy_input(g: &Gate, k: &Caps) -> PolicyInput {
            let mut allowlist = Vec::new();
            if g.pair_listed {
                allowlist.push(AllowlistEntry {
                    provider: "claude".to_string(),
                    model: "claude-sonnet-4-6".to_string(),
                    account: "primary".to_string(),
                });
                if g.account == Account::DownBackupListed {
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
                Account::Ready | Account::DownNoBackup => Vec::new(),
                Account::DownBackupListed | Account::DownBackupUnlisted => {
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
                        ready: g.account == Account::Ready,
                    },
                    backup_switch_enabled: true,
                    backup_accounts,
                    allowlist,
                }),
                protected_paths: ProtectedPathInput {
                    resolved_write_targets,
                    protected_login_dirs: vec!["/Users/alice/.claude".to_string()],
                    resolution_failed: false,
                },
                autonomy: to_autonomy_input(g, k),
                provider_contract: Default::default(),
            }
        }

        fn project_decision(d: &PolicyDecision) -> Decision {
            match d {
                PolicyDecision::Deny(reason) => Decision::Deny(reason.as_str()),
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
                    Decision::Allow {
                        pair: Pair::Requested,
                        account: if rm.used_backup {
                            UsedAccount::Backup
                        } else {
                            UsedAccount::Requested
                        },
                        autonomy: autonomy.rank(),
                        ask: match ask {
                            ApprovalAskPolicy::Owner => Ask::Owner,
                            ApprovalAskPolicy::Reject => Ask::Reject,
                        },
                    }
                }
            }
        }

        fn decision_rank(d: &PolicyDecision) -> i8 {
            match d {
                PolicyDecision::Deny(_) => -1,
                PolicyDecision::Allow { autonomy, .. } => autonomy.rank() as i8,
            }
        }

        #[test]
        fn implementation_matches_canonical_policy_model_exhaustively() {
            consume_unused_canonical_model_items();
            let cfg = Cfg::default();
            let gates = gate_space();
            let caps = caps_space();
            assert_eq!(gates.len(), 18_432);
            assert_eq!(caps.len(), 4_096);

            let corner_caps = [
                Caps {
                    requested: 0,
                    owner: 0,
                    unattended: 0,
                    shape: 0,
                    parent: 0,
                    grant: Grant::Absent,
                },
                Caps {
                    requested: 3,
                    owner: 3,
                    unattended: 3,
                    shape: 3,
                    parent: 3,
                    grant: Grant::Owner,
                },
                Caps {
                    requested: 3,
                    owner: 3,
                    unattended: 1,
                    shape: 2,
                    parent: 3,
                    grant: Grant::RequestBody,
                },
            ];

            let mut allow_gate_count = 0usize;
            let mut allow_pair_checks = 0usize;

            for g in &gates {
                let base_input = to_policy_input(g, &corner_caps[1]);

                let got_stop =
                    af_protocol::policy::stop_decision(&base_input.stop).map(|r| r.as_str());
                assert_eq!(
                    got_stop,
                    super::stop_decision(&cfg, g),
                    "stop mismatch for {g:?}"
                );

                let got_prov = af_protocol::policy::provider_decision(
                    "claude",
                    &base_input.disabled_providers,
                )
                .map(|_| Pair::Requested)
                .map_err(|r| r.as_str());
                assert_eq!(
                    got_prov,
                    super::provider_decision(&cfg, g),
                    "provider mismatch for {g:?}"
                );

                let PolicyModelTarget::Provider(ref model_in) = base_input.target else {
                    unreachable!();
                };
                let got_model = af_protocol::policy::resolve_model(model_in)
                    .map(|rm| {
                        (
                            Pair::Requested,
                            if rm.used_backup {
                                UsedAccount::Backup
                            } else {
                                UsedAccount::Requested
                            },
                        )
                    })
                    .map_err(|r| r.as_str());
                assert_eq!(
                    got_model,
                    super::resolve_model(&cfg, g, Pair::Requested),
                    "model mismatch for {g:?}"
                );

                let mut locked = base_input.clone();
                locked.target = PolicyModelTarget::ProviderWithoutReadOnly(model_in.clone());
                for k in &corner_caps {
                    locked.autonomy = to_autonomy_input(g, k);
                    assert_eq!(
                        project_decision(&af_protocol::policy::effective_policy(&locked)),
                        super::effective_policy_for_host(&cfg, g, k, false),
                        "host capability mismatch for {g:?} {k:?}"
                    );
                }

                let is_allow_gate = super::stop_decision(&cfg, g).is_none()
                    && super::provider_decision(&cfg, g).is_ok()
                    && super::resolve_model(&cfg, g, Pair::Requested).is_ok()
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
                        let got = af_protocol::policy::effective_policy(&input);
                        let want = super::effective_policy(&cfg, g, k);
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
                                decision_rank(&af_protocol::policy::effective_policy(&ng_in)) <= r,
                                "gate monotonicity violated for {g:?} {k:?}"
                            );
                        }
                        for nk in narrower_caps(k) {
                            let mut nk_in = input.clone();
                            nk_in.autonomy = to_autonomy_input(g, &nk);
                            assert!(
                                decision_rank(&af_protocol::policy::effective_policy(&nk_in)) <= r,
                                "caps monotonicity violated for {g:?} {k:?} -> {nk:?}"
                            );
                        }
                        allow_pair_checks += 1;
                    }
                } else {
                    let mut input = base_input;
                    for k in &corner_caps {
                        input.autonomy = to_autonomy_input(g, k);
                        let got = af_protocol::policy::effective_policy(&input);
                        let want = super::effective_policy(&cfg, g, k);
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
                for kind in [Kind::Session, Kind::BlackBox] {
                    let g = Gate {
                        kind,
                        boot_hold: false,
                        estop: false,
                        scope_pause: false,
                        project_pause: false,
                        provider_off: false,
                        pair_listed: true,
                        alt_pair_listed: false,
                        account: Account::Ready,
                        protected_write: false,
                        attended,
                    };
                    for k in &caps {
                        let (got_lvl, got_ask) =
                            af_protocol::policy::effective_autonomy(&to_autonomy_input(&g, k));
                        let (want_lvl, want_ask) = super::effective_autonomy(&cfg, &g, k);
                        assert_eq!(got_lvl.rank(), want_lvl);
                        assert_eq!(
                            match got_ask {
                                ApprovalAskPolicy::Owner => Ask::Owner,
                                ApprovalAskPolicy::Reject => Ask::Reject,
                            },
                            want_ask
                        );
                    }
                }
            }
        }

        #[test]
        fn non_blackbox_execution_kinds_are_indistinguishable_by_effective_policy() {
            let sample_caps = Caps {
                requested: 3,
                owner: 3,
                unattended: 2,
                shape: 3,
                parent: 3,
                grant: Grant::Owner,
            };
            let non_blackbox_kinds = [
                Kind::Session,
                Kind::BotTurn,
                Kind::Room,
                Kind::Routine,
                Kind::Automation,
                Kind::WorkflowStep,
                Kind::RoleTurn,
                Kind::Factory,
            ];
            let baseline_gate = Gate {
                kind: Kind::Session,
                boot_hold: false,
                estop: false,
                scope_pause: false,
                project_pause: false,
                provider_off: false,
                pair_listed: true,
                alt_pair_listed: true,
                account: Account::Ready,
                protected_write: false,
                attended: true,
            };
            let baseline = af_protocol::policy::effective_policy(&to_policy_input(
                &baseline_gate,
                &sample_caps,
            ));
            for kind in non_blackbox_kinds {
                let g = Gate {
                    kind,
                    ..baseline_gate
                };
                assert_eq!(
                    af_protocol::policy::effective_policy(&to_policy_input(&g, &sample_caps)),
                    baseline
                );
            }
            let blackbox = af_protocol::policy::effective_policy(&to_policy_input(
                &Gate {
                    kind: Kind::BlackBox,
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

        #[test]
        fn stop_sweep_matches_policy_model_across_all_kinds_and_flags() {
            let cfg = Cfg::default();
            for kind in KINDS {
                for estop in [false, true] {
                    for af_bound in [false, true] {
                        let model_res = super::stop_sweep(&cfg, kind, estop, af_bound);
                        let prod_res = af_protocol::policy::stop_sweep(estop, af_bound);
                        let expected = match model_res {
                            Sweep::Interrupt => af_protocol::policy::StopSweepDecision::Interrupt,
                            Sweep::Leave => af_protocol::policy::StopSweepDecision::Leave,
                        };
                        assert_eq!(
                            prod_res, expected,
                            "mismatch for kind={kind:?} estop={estop} af_bound={af_bound}"
                        );
                    }
                }
            }
        }

        #[test]
        fn provider_contract_order_matches_policy_model_exhaustively() {
            let cfg = Cfg::default();
            let gates = gate_space();
            let caps = contract_caps(&caps_space());
            let cases = contract_cases();
            assert_eq!(caps.len(), 32);
            assert_eq!(cases.len(), 16);
            let mut checked = 0usize;
            for g in &gates {
                for k in caps
                    .iter()
                    .filter(|k| k.requested == 3 && matches!(k.parent, 1 | 3))
                {
                    let mut input = to_policy_input(g, k);
                    for cc in &cases {
                        input.provider_contract = ProviderContractInput {
                            forwards_credentials: cc.forwards_credentials,
                            completion_spoofing: cc.completion_spoofing,
                            cross_parent_control: cc.cross_parent,
                            unsupported: cc.unsupported,
                        };
                        assert_eq!(
                            project_decision(&af_protocol::policy::effective_policy(&input)),
                            super::contract_policy(&cfg, g, k, cc),
                            "provider contract mismatch for {g:?} {k:?} {cc:?}"
                        );
                        checked += 1;
                    }
                }
            }
            assert_eq!(checked, gates.len() * 4 * cases.len());
        }

        #[test]
        fn step_approval_decision_matches_policy_model() {
            let cfg = Cfg::default();
            for approved in [false, true] {
                let model_advances = super::step_advances(&cfg, approved);
                let prod_decision = af_protocol::policy::step_approval_decision(approved);
                assert_eq!(
                    prod_decision.advances(),
                    model_advances,
                    "P7 mismatch for approved={approved}"
                );
                assert_eq!(
                    prod_decision.step_status(),
                    if approved { "succeeded" } else { "rejected" }
                );
            }
        }
    }
}
