#![forbid(unsafe_code)]

use af_protocol::review_policy::{
    DEFAULT_REVIEW_ROUNDS, MAX_REVIEW_ROUNDS, MIN_REVIEW_ROUNDS, ReviewCandidate, ReviewFloor,
    ReviewModelSupport, ReviewPolicy, ReviewPolicyErrorCode, ReviewProviderSupport, ReviewSlot,
    ReviewSupportCatalog, SlotQuorumReceipt, SlotReviewOutcome, count_distinct_primary_providers,
    effective_max_parallel, evaluate_review_quorum, is_review_round_cap_reached,
    is_review_round_exceeded, next_review_round, next_review_round_within,
    parse_af_review_refusal_code, serialize_review_policy_stdin, validate_review_max_rounds,
    validate_review_policy,
};

fn full_catalog() -> ReviewSupportCatalog {
    ReviewSupportCatalog {
        providers: vec![
            ReviewProviderSupport {
                provider: "claude".to_string(),
                usable: true,
                unusable_reason: None,
                supports_effort: true,
                allowed_accounts: vec!["acc-c1".to_string(), "acc-c2".to_string()],
                models: vec![ReviewModelSupport {
                    id: "claude-opus-5-5".to_string(),
                    resolved_id: Some("claude-opus-5-5-202612".to_string()),
                    efforts: Some(vec![
                        "low".to_string(),
                        "medium".to_string(),
                        "high".to_string(),
                    ]),
                }],
                enforce_model_catalog: true,
            },
            ReviewProviderSupport {
                provider: "codex".to_string(),
                usable: true,
                unusable_reason: None,
                supports_effort: true,
                allowed_accounts: vec!["acc-x1".to_string(), "acc-x2".to_string()],
                models: vec![ReviewModelSupport {
                    id: "gpt-6-3-astra".to_string(),
                    resolved_id: None,
                    efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                }],
                enforce_model_catalog: true,
            },
            ReviewProviderSupport {
                provider: "agy".to_string(),
                usable: true,
                unusable_reason: None,
                supports_effort: true,
                allowed_accounts: vec!["acc-g1".to_string()],
                models: vec![ReviewModelSupport {
                    id: "gemini-4-neon".to_string(),
                    resolved_id: None,
                    efforts: Some(vec!["high".to_string()]),
                }],
                enforce_model_catalog: true,
            },
        ],
        allow_agy_review: true,
        runner_parallel_cap: 3,
    }
}

#[test]
fn four_axes_remain_orthogonal_across_all_boundaries() {
    assert_eq!(MIN_REVIEW_ROUNDS, 1);
    assert_eq!(MAX_REVIEW_ROUNDS, 3);
    assert_eq!(DEFAULT_REVIEW_ROUNDS, 3);

    for rounds in 1..=3 {
        assert_eq!(validate_review_max_rounds(rounds), Ok(rounds));
        assert_eq!(next_review_round_within(0, rounds), Some(1));
        assert_eq!(
            next_review_round_within(usize::from(rounds - 1), rounds),
            Some(rounds)
        );
        assert_eq!(next_review_round_within(usize::from(rounds), rounds), None);
        assert!(!is_review_round_cap_reached(rounds - 1, rounds));
        assert!(is_review_round_cap_reached(rounds, rounds));
        assert!(!is_review_round_exceeded(rounds, rounds));
        assert!(is_review_round_exceeded(rounds + 1, rounds));
    }
    for invalid in [0u8, 4, 5, 255] {
        assert_eq!(
            validate_review_max_rounds(invalid).unwrap_err().code,
            ReviewPolicyErrorCode::InvalidMaxRounds
        );
        assert_eq!(next_review_round_within(0, invalid), None);
        assert!(is_review_round_cap_reached(1, invalid));
        assert!(is_review_round_exceeded(1, invalid));
    }
    assert_eq!(next_review_round(2), Some(3));
    assert_eq!(next_review_round(3), None);

    assert_eq!(effective_max_parallel(false, 1, 3), 1);
    assert_eq!(effective_max_parallel(false, 3, 3), 1);
    assert_eq!(effective_max_parallel(true, 1, 3), 1);
    assert_eq!(effective_max_parallel(true, 2, 3), 2);
    assert_eq!(effective_max_parallel(true, 4, 3), 3);
    assert_eq!(effective_max_parallel(true, 3, 1), 1);

    assert_eq!(ReviewFloor::parse("single"), Ok(ReviewFloor::Single));
    assert_eq!(
        ReviewFloor::parse("cross_provider"),
        Ok(ReviewFloor::CrossProvider)
    );
    assert_eq!(
        ReviewFloor::parse("none").unwrap_err().code,
        ReviewPolicyErrorCode::InvalidFloor
    );
    assert_eq!(ReviewFloor::Single.required_approvals(2), 1);
    assert_eq!(ReviewFloor::CrossProvider.required_approvals(1), 2);
    assert_eq!(ReviewFloor::CrossProvider.required_approvals(2), 2);
    assert_eq!(ReviewFloor::CrossProvider.required_approvals(3), 3);
}

#[test]
fn canonical_policy_distinguishes_account_backup_order_rounds_and_parallel() {
    let catalog = full_catalog();
    let base = ReviewPolicy {
        revision: Some("rev-10".to_string()),
        parallel: true,
        max_rounds: 3,
        slots: vec![ReviewSlot {
            id: "slot-1".to_string(),
            primary: ReviewCandidate {
                provider: "codex".to_string(),
                account_id: "acc-x1".to_string(),
                model: Some("gpt-6-3-astra".to_string()),
                effort: Some("high".to_string()),
            },
            backups: vec![
                ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                ReviewCandidate {
                    provider: "agy".to_string(),
                    account_id: "acc-g1".to_string(),
                    model: Some("gemini-4-neon".to_string()),
                    effort: Some("high".to_string()),
                },
            ],
        }],
    };
    let base_wire =
        serialize_review_policy_stdin(&validate_review_policy(&base, &catalog).expect("base"))
            .expect("encode base");

    let mut diff_account = base.clone();
    diff_account.slots[0].primary.account_id = "acc-x2".to_string();

    let mut diff_backup_order = base.clone();
    diff_backup_order.slots[0].backups.reverse();

    let mut diff_rounds = base.clone();
    diff_rounds.max_rounds = 1;

    let mut diff_parallel = base.clone();
    diff_parallel.parallel = false;

    for variant in [diff_account, diff_backup_order, diff_rounds, diff_parallel] {
        let valid = validate_review_policy(&variant, &catalog).expect("variant valid");
        let wire = serialize_review_policy_stdin(&valid).expect("encode variant");
        assert_ne!(wire, base_wire);
    }
}

#[test]
fn validation_rejects_secret_like_account_paths_and_unknown_combinations() {
    let catalog = full_catalog();
    let bad_acct_policy = ReviewPolicy {
        revision: Some("rev-1".to_string()),
        parallel: false,
        max_rounds: 2,
        slots: vec![ReviewSlot {
            id: "slot-a".to_string(),
            primary: ReviewCandidate {
                provider: "claude".to_string(),
                account_id: "../.credentials.json".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                effort: Some("high".to_string()),
            },
            backups: vec![],
        }],
    };
    assert_eq!(
        validate_review_policy(&bad_acct_policy, &catalog)
            .unwrap_err()
            .code,
        ReviewPolicyErrorCode::InvalidAccountId
    );

    let mut no_agy = catalog.clone();
    no_agy.allow_agy_review = false;
    let agy_policy = ReviewPolicy {
        revision: None,
        parallel: true,
        max_rounds: 3,
        slots: vec![ReviewSlot {
            id: "slot-g".to_string(),
            primary: ReviewCandidate {
                provider: "agy".to_string(),
                account_id: "acc-g1".to_string(),
                model: Some("gemini-4-neon".to_string()),
                effort: Some("high".to_string()),
            },
            backups: vec![],
        }],
    };
    assert_eq!(
        validate_review_policy(&agy_policy, &no_agy)
            .unwrap_err()
            .code,
        ReviewPolicyErrorCode::InvalidProvider
    );

    let same_provider_distinct = ReviewPolicy {
        revision: Some("rev-2".to_string()),
        parallel: true,
        max_rounds: 3,
        slots: vec![
            ReviewSlot {
                id: "slot-a".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![],
            },
            ReviewSlot {
                id: "slot-b".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c2".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![],
            },
        ],
    };
    let ok = validate_review_policy(&same_provider_distinct, &catalog).expect("valid");
    assert_eq!(count_distinct_primary_providers(&ok.slots), 1);
}

#[test]
fn quorum_and_error_code_roundtrip_match_contract() {
    let cross_ok = evaluate_review_quorum(
        ReviewFloor::CrossProvider,
        2,
        &["slot-a", "slot-b"],
        &[
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-b".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ],
    );
    assert!(cross_ok.approved);
    assert_eq!(cross_ok.distinct_approved_providers, 2);

    let mismatched_slots = evaluate_review_quorum(
        ReviewFloor::CrossProvider,
        2,
        &["slot-a", "slot-b"],
        &[
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-c".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ],
    );
    assert!(!mismatched_slots.approved);
    assert!(mismatched_slots.has_incomplete_or_invalid);
    assert_eq!(mismatched_slots.completed_slots, 1);
    assert_eq!(mismatched_slots.distinct_approved_providers, 1);

    let extra_undeclared_slot = evaluate_review_quorum(
        ReviewFloor::CrossProvider,
        2,
        &["slot-a", "slot-b"],
        &[
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-b".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-c".to_string(),
                provider: "agy".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ],
    );
    assert!(!extra_undeclared_slot.approved);
    assert!(extra_undeclared_slot.has_incomplete_or_invalid);

    let missing_slot = evaluate_review_quorum(
        ReviewFloor::Single,
        1,
        &["slot-a", "slot-b"],
        &[SlotQuorumReceipt {
            slot_id: "slot-a".to_string(),
            provider: "claude".to_string(),
            outcome: SlotReviewOutcome::Approve,
            current_head: true,
            valid_entitlement: true,
        }],
    );
    assert!(!missing_slot.approved);
    assert!(missing_slot.has_incomplete_or_invalid);

    let all_codes = [
        ReviewPolicyErrorCode::InvalidRequest,
        ReviewPolicyErrorCode::EmptySlots,
        ReviewPolicyErrorCode::InvalidMaxRounds,
        ReviewPolicyErrorCode::InvalidSlotId,
        ReviewPolicyErrorCode::DuplicateSlotId,
        ReviewPolicyErrorCode::DuplicatePrimaryCandidate,
        ReviewPolicyErrorCode::DuplicateSlotCandidate,
        ReviewPolicyErrorCode::InvalidProvider,
        ReviewPolicyErrorCode::DuplicateProvider,
        ReviewPolicyErrorCode::InvalidAccountId,
        ReviewPolicyErrorCode::UnauthorizedAccount,
        ReviewPolicyErrorCode::InvalidModel,
        ReviewPolicyErrorCode::InvalidEffort,
        ReviewPolicyErrorCode::UnsupportedCombination,
        ReviewPolicyErrorCode::ProviderUnusable,
        ReviewPolicyErrorCode::InvalidMaxParallel,
        ReviewPolicyErrorCode::InvalidFloor,
        ReviewPolicyErrorCode::InvalidRevision,
        ReviewPolicyErrorCode::ReviewRevisionConflict,
        ReviewPolicyErrorCode::ReviewPolicyRequired,
        ReviewPolicyErrorCode::StackConflict,
        ReviewPolicyErrorCode::KitTooOld,
    ];
    for code in all_codes {
        assert_eq!(
            ReviewPolicyErrorCode::from_code_str(code.as_str()),
            Some(code)
        );
        let stderr = format!("af: {}: detail message\n", code.as_str());
        assert_eq!(
            parse_af_review_refusal_code(&stderr),
            Some((code, "detail message".to_string()))
        );
    }

    let empty_rev_and_bad_rounds = ReviewPolicy {
        revision: Some("   ".to_string()),
        parallel: false,
        max_rounds: 4,
        slots: vec![],
    };
    assert_eq!(
        validate_review_policy(&empty_rev_and_bad_rounds, &full_catalog())
            .unwrap_err()
            .code,
        ReviewPolicyErrorCode::InvalidRevision
    );

    let mut unusable_no_accounts = full_catalog();
    unusable_no_accounts.providers[0].usable = false;
    unusable_no_accounts.providers[0].unusable_reason = Some("logged_out".to_string());
    unusable_no_accounts.providers[0].allowed_accounts.clear();
    unusable_no_accounts.providers[0].models.clear();
    let logged_out_policy = ReviewPolicy {
        revision: Some("rev-1".to_string()),
        parallel: false,
        max_rounds: 2,
        slots: vec![ReviewSlot {
            id: "s1".to_string(),
            primary: ReviewCandidate {
                provider: "claude".to_string(),
                account_id: "default".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                effort: Some("high".to_string()),
            },
            backups: vec![],
        }],
    };
    let unusable_err =
        validate_review_policy(&logged_out_policy, &unusable_no_accounts).unwrap_err();
    assert_eq!(unusable_err.code, ReviewPolicyErrorCode::ProviderUnusable);
    assert_eq!(unusable_err.reason.as_deref(), Some("logged_out"));
}

#[test]
fn quota_overlap_and_fallback_selection_contract_roundtrips_and_enforces_quorum() {
    use af_protocol::review_policy::{
        BackupSkipReason, CandidateAvailability, CandidateQuotaInput,
        DEFAULT_QUOTA_CACHE_MAX_AGE_MS, ReviewCandidateAccessState, ReviewCandidateBillingMode,
        ReviewCandidateProbe, ReviewCandidateRuntimeSignal, ReviewFallbackTrigger,
        ReviewQuotaHoldReason, ReviewQuotaTelemetryState, ReviewQuotaWindow, ReviewQuotaWindowKind,
        ReviewQuotaWindowStatus, RoundSlotAssignment, SlotReviewerDecision,
        SlotReviewerSelectionInput, evaluate_candidate_quota, select_slot_reviewer_candidate,
    };

    let catalog = full_catalog();
    let now = 1_765_000_000_000i64;
    let reset_5h = now + 18_000_000;
    let reset_weekly = now + 604_800_000;

    let slot_a = ReviewSlot {
        id: "slot-a".to_string(),
        primary: ReviewCandidate {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            model: Some("claude-opus-5-5".to_string()),
            effort: Some("high".to_string()),
        },
        backups: vec![
            ReviewCandidate {
                provider: "codex".to_string(),
                account_id: "acc-x1".to_string(),
                model: Some("gpt-6-3-astra".to_string()),
                effort: Some("high".to_string()),
            },
            ReviewCandidate {
                provider: "agy".to_string(),
                account_id: "acc-g1".to_string(),
                model: Some("gemini-4-neon".to_string()),
                effort: Some("high".to_string()),
            },
        ],
    };

    let probe = |provider: &str, account_id: &str| ReviewCandidateProbe {
        provider: provider.to_string(),
        account_id: account_id.to_string(),
        model: None,
        access: ReviewCandidateAccessState::Active,
        billing_mode: ReviewCandidateBillingMode::Subscription,
        telemetry: ReviewQuotaTelemetryState::Supported,
        signal: ReviewCandidateRuntimeSignal::Ok,
        resolved_model: None,
    };
    let probes = vec![
        probe("claude", "acc-c1"),
        probe("codex", "acc-x1"),
        probe("agy", "acc-g1"),
    ];

    let windows = vec![
        ReviewQuotaWindow {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            window_id: "5h".to_string(),
            kind: ReviewQuotaWindowKind::FiveHour,
            model_scope: None,
            status: ReviewQuotaWindowStatus::Exhausted,
            resets_at_ms: Some(reset_5h),
            resets_at_raw: Some("2026-12-13T17:00:00Z".to_string()),
            resets_at_invalid: false,
            observed_at_ms: Some(now - 500),
            stale: false,
        },
        ReviewQuotaWindow {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            window_id: "weekly".to_string(),
            kind: ReviewQuotaWindowKind::Weekly,
            model_scope: None,
            status: ReviewQuotaWindowStatus::Exhausted,
            resets_at_ms: Some(reset_weekly),
            resets_at_raw: Some("2026-12-20T00:00:00Z".to_string()),
            resets_at_invalid: false,
            observed_at_ms: Some(now - 500),
            stale: false,
        },
    ];

    let primary_eval = evaluate_candidate_quota(&CandidateQuotaInput {
        candidate: &slot_a.primary,
        probe: Some(&probes[0]),
        windows: &windows,
        now_ms: now,
        max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
    });
    assert_eq!(
        primary_eval.availability,
        CandidateAvailability::BlockedConfirmedExhausted
    );
    assert_eq!(primary_eval.earliest_recheck_at_ms, Some(reset_5h));
    assert!(!primary_eval.recheck_confirms_availability);

    let selection = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
        slot: &slot_a,
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        total_policy_slots: 2,
        catalog: &catalog,
        probes: &probes,
        windows: &windows,
        attempted_candidates: &[],
        other_slot_assignments: &[RoundSlotAssignment {
            slot_id: "slot-b".to_string(),
            provider: "codex".to_string(),
            account_id: "acc-x1".to_string(),
        }],
        trigger: ReviewFallbackTrigger::Initial,
        now_ms: now,
        max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
    });

    assert_eq!(
        selection.skipped_backups[0].reason,
        BackupSkipReason::DuplicateReviewerAccount
    );
    let chosen = match &selection.decision {
        SlotReviewerDecision::UseBackup {
            backup_index,
            candidate,
        } => {
            assert_eq!(*backup_index, 1);
            candidate.clone()
        }
        other => panic!("expected UseBackup(agy), got {other:?}"),
    };
    assert_eq!(chosen.provider, "agy");

    let encoded = serde_json::to_string(&selection).expect("serialize selection");
    let decoded: af_protocol::review_policy::SlotReviewerSelection =
        serde_json::from_str(&encoded).expect("deserialize selection");
    assert_eq!(decoded, selection);

    let quorum = evaluate_review_quorum(
        ReviewFloor::CrossProvider,
        2,
        &["slot-a", "slot-b"],
        &[
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: chosen.provider,
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-b".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ],
    );
    assert!(quorum.approved);
    assert_eq!(quorum.distinct_approved_providers, 2);

    let at_5h_reset_unrechecked = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
        slot: &ReviewSlot {
            id: "slot-single".to_string(),
            primary: slot_a.primary.clone(),
            backups: vec![slot_a.backups[1].clone()],
        },
        floor: ReviewFloor::Single,
        min_approvals: 1,
        total_policy_slots: 1,
        catalog: &catalog,
        probes: &probes,
        windows: &[windows[0].clone()],
        attempted_candidates: &[],
        other_slot_assignments: &[],
        trigger: ReviewFallbackTrigger::Initial,
        now_ms: reset_5h,
        max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
    });
    assert_eq!(
        at_5h_reset_unrechecked.decision,
        SlotReviewerDecision::Hold {
            reason: ReviewQuotaHoldReason::ResetRecheckRequired
        }
    );
}

#[test]
fn entitlement_lifecycle_late_approval_and_parallel_retention_contract_roundtrip() {
    use af_protocol::review_policy::{
        BeginSlotAttemptInput, DEFAULT_ENTITLEMENT_MAX_AGE_MS, QueueSlotAttemptInput,
        ReviewAdoptionDecision, ReviewAdoptionRejection, ReviewAttemptDelivery,
        ReviewAttemptInvalidationReason, ReviewAttemptTransition, ReviewCandidateAccessState,
        ReviewCandidateBillingMode, ReviewEntitlementCheckpoint, ReviewEntitlementRevocationReason,
        ReviewEntitlementSnapshot, ReviewEntitlementStatus, ReviewEntitlementUnknownReason,
        ReviewPlanEligibility, ReviewRoundLedger, RoundRetentionEvalInput, SlotRetentionStatus,
    };

    let now = 1_765_000_000_000i64;
    let sha_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let tree_a = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let sha_b = "cccccccccccccccccccccccccccccccccccccccc";
    let tree_b = "dddddddddddddddddddddddddddddddddddddddd";

    let mut ledger = ReviewRoundLedger::new(
        "run-rp3-1",
        1,
        3,
        "owner-1",
        sha_a,
        tree_a,
        &["slot-a", "slot-b"],
    )
    .expect("create round ledger");

    let cand_a = ReviewCandidate {
        provider: "claude".to_string(),
        account_id: "acc-c1".to_string(),
        model: Some("claude-opus-5-5".to_string()),
        effort: Some("high".to_string()),
    };
    let cand_b = ReviewCandidate {
        provider: "codex".to_string(),
        account_id: "acc-x1".to_string(),
        model: Some("gpt-6-3-astra".to_string()),
        effort: Some("high".to_string()),
    };
    let cand_b_backup = ReviewCandidate {
        provider: "agy".to_string(),
        account_id: "acc-g1".to_string(),
        model: Some("gemini-4-neon".to_string()),
        effort: Some("high".to_string()),
    };

    let snap_a_ending = ReviewEntitlementSnapshot {
        provider: "claude".to_string(),
        account_id: "acc-c1".to_string(),
        owner_id: "owner-1".to_string(),
        entitlement_epoch: 1,
        billing_mode: ReviewCandidateBillingMode::Subscription,
        status: ReviewEntitlementStatus::EndingAtPeriodEnd {
            period_end_ms: Some(now + 60_000),
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(now - 500),
        stale: false,
    };
    let snap_b_active = ReviewEntitlementSnapshot {
        provider: "codex".to_string(),
        account_id: "acc-x1".to_string(),
        owner_id: "owner-1".to_string(),
        entitlement_epoch: 1,
        billing_mode: ReviewCandidateBillingMode::Subscription,
        status: ReviewEntitlementStatus::Active {
            period_end_ms: None,
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(now - 500),
        stale: false,
    };
    let snap_g_active = ReviewEntitlementSnapshot {
        provider: "agy".to_string(),
        account_id: "acc-g1".to_string(),
        owner_id: "owner-1".to_string(),
        entitlement_epoch: 1,
        billing_mode: ReviewCandidateBillingMode::Subscription,
        status: ReviewEntitlementStatus::Active {
            period_end_ms: None,
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(now - 500),
        stale: false,
    };

    assert_eq!(
        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-a1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a_ending),
                now_ms: now,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue a1"),
        ReviewAttemptTransition::Queued {
            attempt_id: "att-a1".to_string(),
            entitlement_epoch: 1,
        }
    );
    assert_eq!(
        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-b",
                attempt_id: "att-b1",
                candidate: &cand_b,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b_active),
                now_ms: now,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue b1"),
        ReviewAttemptTransition::Queued {
            attempt_id: "att-b1".to_string(),
            entitlement_epoch: 1,
        }
    );

    assert_eq!(
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-a1",
            snapshot: Some(&snap_a_ending),
            now_ms: now + 100,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAttemptTransition::Started {
            attempt_id: "att-a1".to_string(),
        }
    );
    assert_eq!(
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-b",
            attempt_id: "att-b1",
            snapshot: Some(&snap_b_active),
            now_ms: now + 100,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAttemptTransition::Started {
            attempt_id: "att-b1".to_string(),
        }
    );

    assert_eq!(
        ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-rp3-1",
            round_number: 1,
            slot_id: "slot-a",
            attempt_id: "att-a1",
            delivery_id: "del-a1",
            delivered_sha: sha_a,
            delivered_tree_hash: tree_a,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_a_ending),
            now_ms: now + 200,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Adopted {
            attempt_id: "att-a1".to_string(),
            outcome: SlotReviewOutcome::Approve,
        }
    );

    let mut snap_b_revoked = snap_b_active.clone();
    snap_b_revoked.status = ReviewEntitlementStatus::Revoked {
        reason: ReviewEntitlementRevocationReason::TokenRefreshFailed,
    };
    assert_eq!(
        ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-rp3-1",
            round_number: 1,
            slot_id: "slot-b",
            attempt_id: "att-b1",
            delivery_id: "del-b1",
            delivered_sha: sha_a,
            delivered_tree_hash: tree_a,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_b_revoked),
            now_ms: now + 300,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Rejected {
            reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption {
                reason: ReviewEntitlementRevocationReason::TokenRefreshFailed,
            },
        }
    );

    let wire = serde_json::to_string(&ledger).expect("serialize ledger");
    let mut restored: ReviewRoundLedger = serde_json::from_str(&wire).expect("deserialize ledger");
    assert_eq!(restored, ledger);

    let mut snap_b_reauthed = snap_b_active;
    snap_b_reauthed.entitlement_epoch = 2;
    assert_eq!(
        restored.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-rp3-1",
            round_number: 1,
            slot_id: "slot-b",
            attempt_id: "att-b1",
            delivery_id: "del-b1-late",
            delivered_sha: sha_a,
            delivered_tree_hash: tree_a,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_b_reauthed),
            now_ms: now + 350,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Rejected {
            reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated {
                reason: ReviewAttemptInvalidationReason::EntitlementRevoked {
                    reason: ReviewEntitlementRevocationReason::TokenRefreshFailed,
                },
            },
        }
    );

    restored
        .queue_slot_attempt(&QueueSlotAttemptInput {
            slot_id: "slot-b",
            attempt_id: "att-b2",
            candidate: &cand_b_backup,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_g_active),
            now_ms: now + 400,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue backup b2");
    restored.begin_slot_attempt_execution(&BeginSlotAttemptInput {
        slot_id: "slot-b",
        attempt_id: "att-b2",
        snapshot: Some(&snap_g_active),
        now_ms: now + 410,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert_eq!(
        restored.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-rp3-1",
            round_number: 1,
            slot_id: "slot-b",
            attempt_id: "att-b2",
            delivery_id: "del-b2",
            delivered_sha: sha_a,
            delivered_tree_hash: tree_a,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_g_active),
            now_ms: now + 450,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Adopted {
            attempt_id: "att-b2".to_string(),
            outcome: SlotReviewOutcome::Approve,
        }
    );

    let summary = restored.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
        current_target_sha: sha_a,
        current_target_tree_hash: tree_a,
        current_owner_id: "owner-1",
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        snapshots: &[snap_a_ending.clone(), snap_g_active.clone()],
        now_ms: now + 500,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    let summary_json = serde_json::to_string(&summary).expect("serialize summary");
    let summary_decoded: af_protocol::review_policy::RoundRetentionSummary =
        serde_json::from_str(&summary_json).expect("deserialize summary");
    assert_eq!(summary_decoded, summary);
    assert!(summary.quorum.approved);
    assert_eq!(
        summary.slots[0].status,
        SlotRetentionStatus::Retained {
            attempt_id: "att-a1".to_string(),
            outcome: SlotReviewOutcome::Approve,
        }
    );

    let after_expiry = restored.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
        current_target_sha: sha_a,
        current_target_tree_hash: tree_a,
        current_owner_id: "owner-1",
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        snapshots: &[snap_a_ending.clone(), snap_g_active.clone()],
        now_ms: now + 60_000,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert!(!after_expiry.quorum.approved);
    assert_eq!(
        after_expiry.slots[0].status,
        SlotRetentionStatus::DroppedEntitlementRevoked {
            attempt_id: "att-a1".to_string(),
            reason: ReviewEntitlementRevocationReason::PeriodExpired,
        }
    );

    let on_new_sha = restored.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
        current_target_sha: sha_b,
        current_target_tree_hash: tree_b,
        current_owner_id: "owner-1",
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        snapshots: &[snap_a_ending, snap_g_active],
        now_ms: now + 500,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert!(!on_new_sha.quorum.approved);
    assert_eq!(
        on_new_sha.slots[0].status,
        SlotRetentionStatus::DroppedTargetChanged {
            attempt_id: "att-a1".to_string(),
        }
    );

    let unknown_verdict = af_protocol::review_policy::evaluate_review_entitlement(
        &af_protocol::review_policy::ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
            expected_owner_id: "owner-1",
            candidate: &cand_a,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            bound_epoch: Some(1),
            snapshot: None,
            now_ms: now,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        },
    );
    assert_eq!(
        unknown_verdict.to_access_state(),
        ReviewCandidateAccessState::Unknown
    );
    assert_eq!(
        unknown_verdict,
        af_protocol::review_policy::ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::Unverified,
        }
    );
}

#[test]
fn parallel_round_aggregation_merge_gate_and_restart_contract_roundtrip() {
    use af_protocol::review_policy::{
        AutoMergeDecision, DEFAULT_ENTITLEMENT_MAX_AGE_MS, ExecutionMismatchReason,
        MergeBlockReason, MergeGateEvaluationInput, NewReviewRunSessionInput, OpenReviewRoundInput,
        QueueRoundSlotInput, ReviewCandidateBillingMode, ReviewEntitlementSnapshot,
        ReviewEntitlementStatus, ReviewFinding, ReviewFindingSeverity, ReviewMergeGateDecision,
        ReviewObservedExecution, ReviewPlanEligibility, ReviewRunSession, RoundNextAction,
        SlotSubmissionOutcome, SubmitSlotResultInput,
    };

    let catalog = full_catalog();
    let now = 1_765_000_000_000i64;
    let sha_1 = "1111111111111111111111111111111111111111";
    let tree_1 = "2222222222222222222222222222222222222222";
    let sha_2 = "3333333333333333333333333333333333333333";
    let tree_2 = "4444444444444444444444444444444444444444";

    let policy = ReviewPolicy {
        revision: Some("rev-rp4".to_string()),
        parallel: true,
        max_rounds: 2,
        slots: vec![
            ReviewSlot {
                id: "slot-c".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c2".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                }],
            },
            ReviewSlot {
                id: "slot-x".to_string(),
                primary: ReviewCandidate {
                    provider: "codex".to_string(),
                    account_id: "acc-x1".to_string(),
                    model: Some("gpt-6-3-astra".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![],
            },
        ],
    };

    let snap_c = ReviewEntitlementSnapshot {
        provider: "claude".to_string(),
        account_id: "acc-c1".to_string(),
        owner_id: "owner-1".to_string(),
        entitlement_epoch: 1,
        billing_mode: ReviewCandidateBillingMode::Subscription,
        status: ReviewEntitlementStatus::Active {
            period_end_ms: Some(now + 86_400_000),
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(now),
        stale: false,
    };
    let snap_x = ReviewEntitlementSnapshot {
        provider: "codex".to_string(),
        account_id: "acc-x1".to_string(),
        owner_id: "owner-1".to_string(),
        entitlement_epoch: 2,
        billing_mode: ReviewCandidateBillingMode::Subscription,
        status: ReviewEntitlementStatus::Active {
            period_end_ms: Some(now + 86_400_000),
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(now),
        stale: false,
    };

    let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
        run_id: "run-rp4-contract",
        owner_id: "owner-1",
        policy: &policy,
        catalog: &catalog,
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
    })
    .expect("create session");
    assert_eq!(session.effective_max_parallel, 2);

    assert_eq!(
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "round-1",
                target_sha: sha_1,
                target_tree_hash: tree_1,
                now_ms: now,
            })
            .expect("open round 1"),
        1
    );

    let (_, spec_c) = session
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-c",
            attempt_id: "c-1",
            candidate: &policy.slots[0].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_c),
            now_ms: now + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue slot-c");
    let spec_c = spec_c.expect("spec-c");
    let (_, spec_x) = session
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-x",
            attempt_id: "x-1",
            candidate: &policy.slots[1].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_x),
            now_ms: now + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue slot-x");
    let spec_x = spec_x.expect("spec-x");

    session
        .begin_slot_attempt_execution(
            "slot-c",
            "c-1",
            Some(&snap_c),
            now + 20,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin c-1");
    session
        .begin_slot_attempt_execution(
            "slot-x",
            "x-1",
            Some(&snap_x),
            now + 20,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin x-1");

    let mismatch = session
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "del-bad-effort",
            slot_id: "slot-x",
            attempt_id: "x-1",
            observed_execution: &ReviewObservedExecution {
                provider: "codex".to_string(),
                account_id: "acc-x1".to_string(),
                model: Some("gpt-6-3-astra".to_string()),
                model_resolved: None,
                effort: Some("medium".to_string()),
                worktree_key: spec_x.worktree_key.clone(),
            },
            catalog: Some(&catalog),
            target_sha: sha_1,
            target_tree_hash: tree_1,
            outcome: SlotReviewOutcome::Approve,
            findings: &[],
            snapshot: Some(&snap_x),
            now_ms: now + 30,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit mismatch");
    assert_eq!(
        mismatch,
        SlotSubmissionOutcome::RejectedExecutionMismatch {
            attempt_id: "x-1".to_string(),
            reason: ExecutionMismatchReason::EffortMismatch,
        }
    );

    let session_json = serde_json::to_string(&session).expect("serialize session");
    let mut restored: ReviewRunSession =
        serde_json::from_str(&session_json).expect("deserialize session");
    assert_eq!(restored, session);
    assert_eq!(restored.rounds_used(), 1);

    assert_eq!(
        restored
            .open_round(&OpenReviewRoundInput {
                round_id: "round-2",
                target_sha: sha_2,
                target_tree_hash: tree_2,
                now_ms: now + 100,
            })
            .expect("open round 2"),
        2
    );

    let (_, spec_c2) = restored
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-c",
            attempt_id: "c-2",
            candidate: &policy.slots[0].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_c),
            now_ms: now + 110,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue c-2");
    let spec_c2 = spec_c2.expect("spec c-2");
    let (_, spec_x2) = restored
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-x",
            attempt_id: "x-2",
            candidate: &policy.slots[1].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_x),
            now_ms: now + 110,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue x-2");
    let spec_x2 = spec_x2.expect("spec x-2");

    restored
        .begin_slot_attempt_execution(
            "slot-c",
            "c-2",
            Some(&snap_c),
            now + 120,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin c-2");
    restored
        .begin_slot_attempt_execution(
            "slot-x",
            "x-2",
            Some(&snap_x),
            now + 120,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin x-2");

    let shared_note = ReviewFinding {
        finding_key: Some("merge-gate-note".to_string()),
        file_path: "src/merge.rs".to_string(),
        line: Some(15),
        severity: ReviewFindingSeverity::Info,
        summary: "Verified merge gate guard".to_string(),
    };
    restored
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "del-c2",
            slot_id: "slot-c",
            attempt_id: "c-2",
            observed_execution: &ReviewObservedExecution {
                provider: "claude".to_string(),
                account_id: "acc-c1".to_string(),
                model: Some("claude-opus-5-5-202612".to_string()),
                model_resolved: None,
                effort: Some("high".to_string()),
                worktree_key: spec_c2.worktree_key,
            },
            catalog: Some(&catalog),
            target_sha: sha_2,
            target_tree_hash: tree_2,
            outcome: SlotReviewOutcome::Approve,
            findings: core::slice::from_ref(&shared_note),
            snapshot: Some(&snap_c),
            now_ms: now + 150,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit c-2");
    restored
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "del-x2",
            slot_id: "slot-x",
            attempt_id: "x-2",
            observed_execution: &ReviewObservedExecution {
                provider: "codex".to_string(),
                account_id: "acc-x1".to_string(),
                model: Some("gpt-6-3-astra".to_string()),
                model_resolved: None,
                effort: Some("high".to_string()),
                worktree_key: spec_x2.worktree_key,
            },
            catalog: Some(&catalog),
            target_sha: sha_2,
            target_tree_hash: tree_2,
            outcome: SlotReviewOutcome::Approve,
            findings: core::slice::from_ref(&shared_note),
            snapshot: Some(&snap_x),
            now_ms: now + 150,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit x-2");

    let gate = restored
        .evaluate_merge_gate(&MergeGateEvaluationInput {
            current_head_sha: sha_2,
            current_head_tree_hash: tree_2,
            current_owner_id: "owner-1",
            snapshots: &[snap_c, snap_x],
            now_ms: now + 160,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("evaluate merge gate");

    let gate_json = serde_json::to_string(&gate).expect("serialize gate");
    let gate_decoded: ReviewMergeGateDecision =
        serde_json::from_str(&gate_json).expect("deserialize gate");
    assert_eq!(gate_decoded, gate);
    assert_eq!(
        gate.auto_merge,
        AutoMergeDecision::Allowed {
            round: 2,
            approved_sha: sha_2.to_string(),
            approved_tree_hash: tree_2.to_string(),
            distinct_approved_providers: 2,
            required_approvals: 2,
        }
    );
    assert_eq!(gate.next_action, RoundNextAction::ReadyToMerge);
    assert_eq!(gate.aggregated_findings.len(), 1);
    assert_eq!(gate.aggregated_findings[0].sources.len(), 2);
    assert_ne!(spec_c.worktree_key, spec_x.worktree_key);

    let last_second_drift = restored
        .evaluate_merge_gate(&MergeGateEvaluationInput {
            current_head_sha: sha_1,
            current_head_tree_hash: tree_1,
            current_owner_id: "owner-1",
            snapshots: &[],
            now_ms: now + 170,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("evaluate drift");
    assert_eq!(
        last_second_drift.auto_merge,
        AutoMergeDecision::Blocked {
            round: 2,
            reason: MergeBlockReason::TargetHeadChanged,
        }
    );
    assert_eq!(
        last_second_drift.next_action,
        RoundNextAction::NeedsHuman {
            reason: MergeBlockReason::TargetHeadChanged,
        }
    );
}
