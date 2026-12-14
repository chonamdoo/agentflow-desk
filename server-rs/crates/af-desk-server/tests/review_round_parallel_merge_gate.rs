#![forbid(unsafe_code)]

use std::path::Path;

use af_desk_db::DeskDb;
use af_desk_server::capability::{ProbeCtx, snapshot_value};
use af_protocol::review_policy::{
    AutoMergeDecision, DEFAULT_ENTITLEMENT_MAX_AGE_MS, ExecutionMismatchReason, MergeBlockReason,
    MergeGateEvaluationInput, NewReviewRunSessionInput, OpenReviewRoundInput, QueueRoundSlotInput,
    ReviewCandidate, ReviewCandidateBillingMode, ReviewEntitlementSnapshot,
    ReviewEntitlementStatus, ReviewFinding, ReviewFindingSeverity, ReviewFloor, ReviewModelSupport,
    ReviewObservedExecution, ReviewPlanEligibility, ReviewPolicy, ReviewProviderSupport,
    ReviewRoundErrorCode, ReviewRunSession, ReviewSlot, ReviewSupportCatalog, RoundNextAction,
    SlotReviewOutcome, SlotSubmissionOutcome, SubmitSlotResultInput, canonical_account_key,
};
use af_redact::{
    contains_known_plaintext_secret_prefix, inspect_text_clean, redact_sensitive_text_untruncated,
};
use serde_json::{Value, json};
use uuid::Uuid;

const T0: i64 = 1_765_000_000_000;
const SHA_1: &str = "1111111111111111111111111111111111111111";
const TREE_1: &str = "2222222222222222222222222222222222222222";
const SHA_2: &str = "3333333333333333333333333333333333333333";
const TREE_2: &str = "4444444444444444444444444444444444444444";
const SHA_3: &str = "5555555555555555555555555555555555555555";
const TREE_3: &str = "6666666666666666666666666666666666666666";
const SHA_4: &str = "7777777777777777777777777777777777777777";
const TREE_4: &str = "8888888888888888888888888888888888888888";

fn seed_accounts(db: &DeskDb) -> Vec<Value> {
    let entries = [
        ("acc-c1", "claude", "Claude 1", "subscription_cli"),
        ("acc-c2", "claude", "Claude 2", "subscription_cli"),
        ("acc-x1", "codex", "Codex 1", "subscription_cli"),
        ("acc-x-api", "codex", "Codex Paid API", "api_key"),
    ];
    for (id, provider_kind, label, auth_mode) in entries {
        db.create_provider_account(&json!({
            "id": id,
            "providerKind": provider_kind,
            "label": label,
            "authMode": auth_mode,
            "enabled": true,
            "profileIsolation": if auth_mode == "api_key" { "host_default" } else { "isolated_dir" },
            "profileDir": if auth_mode == "api_key" { Value::Null } else { json!(format!("profiles/{id}")) },
            "vaultSecretRef": if auth_mode == "api_key" { json!(format!("vault:{id}")) } else { Value::Null }
        }))
        .expect("seed provider account");
    }
    db.list_provider_accounts().expect("list provider accounts")
}

fn active_snapshot_from_db(
    accounts: &[Value],
    provider: &str,
    account_id: &str,
    epoch: u64,
    observed_at_ms: i64,
) -> ReviewEntitlementSnapshot {
    let key = canonical_account_key(provider, account_id);
    let acc = accounts
        .iter()
        .find(|row| {
            let p = row
                .get("providerKind")
                .or_else(|| row.get("provider"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let id = row.get("id").and_then(Value::as_str).unwrap_or("");
            canonical_account_key(p, id) == key
        })
        .expect("seeded account exists");
    let billing_mode = acc
        .get("authMode")
        .or_else(|| acc.get("auth_mode"))
        .and_then(Value::as_str)
        .map(ReviewCandidateBillingMode::from_auth_mode)
        .unwrap_or(ReviewCandidateBillingMode::Unknown);

    ReviewEntitlementSnapshot {
        provider: provider.to_string(),
        account_id: account_id.to_string(),
        owner_id: "owner-1".to_string(),
        entitlement_epoch: epoch,
        billing_mode,
        status: ReviewEntitlementStatus::Active {
            period_end_ms: Some(observed_at_ms + 86_400_000),
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(observed_at_ms),
        stale: false,
    }
}

fn catalog_rp4() -> ReviewSupportCatalog {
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
                    efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                }],
                enforce_model_catalog: true,
            },
            ReviewProviderSupport {
                provider: "codex".to_string(),
                usable: true,
                unusable_reason: None,
                supports_effort: true,
                allowed_accounts: vec!["acc-x1".to_string()],
                models: vec![ReviewModelSupport {
                    id: "gpt-6-3-astra".to_string(),
                    resolved_id: Some("gpt-6-3-astra-202612".to_string()),
                    efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                }],
                enforce_model_catalog: true,
            },
        ],
        allow_agy_review: false,
        runner_parallel_cap: 3,
    }
}

fn cross_provider_policy(max_rounds: u8, parallel: bool) -> ReviewPolicy {
    ReviewPolicy {
        revision: Some("rev-rp4-1".to_string()),
        parallel,
        max_rounds,
        slots: vec![
            ReviewSlot {
                id: "slot-claude".to_string(),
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
                id: "slot-codex".to_string(),
                primary: ReviewCandidate {
                    provider: "codex".to_string(),
                    account_id: "acc-x1".to_string(),
                    model: Some("gpt-6-3-astra".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![],
            },
        ],
    }
}

fn persist_session(db: &DeskDb, session: &ReviewRunSession) {
    let key = format!("review.session.{}", session.run_id);
    let raw = serde_json::to_string(session).expect("serialize review session");
    db.set_policy_flag(&key, &raw)
        .expect("persist review session");
}

fn load_session(db: &DeskDb, run_id: &str) -> ReviewRunSession {
    let key = format!("review.session.{run_id}");
    let raw = db
        .get_policy_flag(&key)
        .expect("read review session")
        .expect("persisted review session present");
    serde_json::from_str(&raw).expect("deserialize review session")
}

fn temp_db_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("af-rp4-{tag}-{}.sqlite", Uuid::new_v4()))
}

fn cleanup_db_files(path: &Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
}

#[test]
fn parallel_same_sha_dispatch_provenance_aggregation_re_review_and_restart_persistence() {
    let db_path = temp_db_path("restart-merge-gate");
    let catalog = catalog_rp4();
    let policy = cross_provider_policy(3, true);
    let spec_c1_key;
    let spec_x1_key;

    {
        let db = DeskDb::open(&db_path, None).expect("open temp db");
        let accounts = seed_accounts(&db);
        let snap_c = active_snapshot_from_db(&accounts, "claude", "acc-c1", 1, T0);
        let snap_x = active_snapshot_from_db(&accounts, "codex", "acc-x1", 2, T0);

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-rp4-main",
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
                    round_id: "r1",
                    target_sha: SHA_1,
                    target_tree_hash: TREE_1,
                    now_ms: T0,
                })
                .expect("open round 1"),
            1
        );

        let (_, spec_c1) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-claude",
                attempt_id: "c-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_c),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue c-1");
        let spec_c1 = spec_c1.expect("spec c-1");
        let (_, spec_x1) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-codex",
                attempt_id: "x-1",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_x),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue x-1");
        let spec_x1 = spec_x1.expect("spec x-1");
        assert_ne!(spec_c1.worktree_key, spec_x1.worktree_key);
        assert_eq!(spec_c1.target_sha, SHA_1);
        assert_eq!(spec_x1.target_sha, SHA_1);
        spec_c1_key = spec_c1.worktree_key.clone();
        spec_x1_key = spec_x1.worktree_key.clone();

        session
            .begin_slot_attempt_execution(
                "slot-claude",
                "c-1",
                Some(&snap_c),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .expect("begin c-1");
        session
            .begin_slot_attempt_execution(
                "slot-codex",
                "x-1",
                Some(&snap_x),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .expect("begin x-1");

        let shared_c = ReviewFinding {
            finding_key: Some("merge-race-sha".to_string()),
            file_path: "server-rs/crates/af-policy/src/review_round.rs".to_string(),
            line: Some(120),
            severity: ReviewFindingSeverity::Major,
            summary: "Check head SHA right before merge".to_string(),
        };
        let sub_c = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-r1-c1",
                slot_id: "slot-claude",
                attempt_id: "c-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5-202612".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_c1_key.clone(),
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::RequestChanges,
                findings: core::slice::from_ref(&shared_c),
                snapshot: Some(&snap_c),
                now_ms: T0 + 100,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("submit c-1");
        assert!(matches!(sub_c, SlotSubmissionOutcome::Adopted { .. }));

        let partial = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_c.clone(), snap_x.clone()],
                now_ms: T0 + 110,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("partial gate");
        assert!(!partial.all_slots_settled);
        assert!(partial.aggregated_findings.is_empty());
        assert_eq!(
            partial.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::RequiredSlotIncompleteOrFailed,
            }
        );

        let shared_x = ReviewFinding {
            finding_key: Some("MERGE-RACE-SHA".to_string()),
            file_path: "server-rs/crates/af-policy/src/review_round.rs".to_string(),
            line: Some(120),
            severity: ReviewFindingSeverity::Blocking,
            summary: "Check head SHA right before merge".to_string(),
        };
        let sub_x = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-r1-x1",
                slot_id: "slot-codex",
                attempt_id: "x-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "codex".to_string(),
                    account_id: "acc-x1".to_string(),
                    model: Some("gpt-6-3-astra-202612".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_x1_key.clone(),
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: core::slice::from_ref(&shared_x),
                snapshot: Some(&snap_x),
                now_ms: T0 + 120,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("submit x-1");
        assert!(matches!(sub_x, SlotSubmissionOutcome::Adopted { .. }));

        let r1_gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_c, snap_x],
                now_ms: T0 + 130,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("round 1 gate");
        assert!(r1_gate.all_slots_settled);
        assert_eq!(
            r1_gate.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::RequestChangesPresent,
            }
        );
        assert_eq!(
            r1_gate.next_action,
            RoundNextAction::ReReviewOnNewCommit {
                next_round: 2,
                max_rounds: 3,
            }
        );
        assert_eq!(r1_gate.aggregated_findings.len(), 1);
        assert_eq!(
            r1_gate.aggregated_findings[0].severity,
            ReviewFindingSeverity::Blocking
        );
        assert_eq!(r1_gate.aggregated_findings[0].sources.len(), 2);
        assert_eq!(
            r1_gate.aggregated_findings[0].sources[0].slot_id,
            "slot-claude"
        );
        assert_eq!(
            r1_gate.aggregated_findings[0].sources[1].slot_id,
            "slot-codex"
        );

        persist_session(&db, &session);
    }

    {
        let db = DeskDb::open(&db_path, None).expect("reopen temp db after restart");
        let accounts = db.list_provider_accounts().expect("list seeded accounts");
        let snap_c = active_snapshot_from_db(&accounts, "claude", "acc-c1", 1, T0 + 500);
        let snap_x = active_snapshot_from_db(&accounts, "codex", "acc-x1", 2, T0 + 500);
        let mut restored = load_session(&db, "run-rp4-main");
        assert_eq!(restored.rounds_used(), 1);

        let dup = restored
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-r1-c1",
                slot_id: "slot-claude",
                attempt_id: "c-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_c1_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_c),
                now_ms: T0 + 510,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("duplicate delivery after restart");
        assert_eq!(
            dup,
            SlotSubmissionOutcome::DuplicateDelivery {
                attempt_id: "c-1".to_string(),
            }
        );

        let same_sha_err = restored
            .open_round(&OpenReviewRoundInput {
                round_id: "r2-same",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0 + 520,
            })
            .expect_err("cannot re-review unchanged SHA");
        assert_eq!(
            same_sha_err.code,
            ReviewRoundErrorCode::UnchangedTargetAfterRequestChanges
        );

        assert_eq!(
            restored
                .open_round(&OpenReviewRoundInput {
                    round_id: "r2",
                    target_sha: SHA_2,
                    target_tree_hash: TREE_2,
                    now_ms: T0 + 530,
                })
                .expect("open round 2 on new sha"),
            2
        );
        assert!(restored.rounds[0].ledger.invalidated_reason.is_some());

        let (_, spec_c2) = restored
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-claude",
                attempt_id: "c-2",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_c),
                now_ms: T0 + 540,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue c-2");
        let spec_c2 = spec_c2.expect("spec c-2");
        let (_, spec_x2) = restored
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-codex",
                attempt_id: "x-2",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_x),
                now_ms: T0 + 540,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue x-2");
        let spec_x2 = spec_x2.expect("spec x-2");

        restored
            .begin_slot_attempt_execution(
                "slot-claude",
                "c-2",
                Some(&snap_c),
                T0 + 550,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .expect("begin c-2");
        restored
            .begin_slot_attempt_execution(
                "slot-codex",
                "x-2",
                Some(&snap_x),
                T0 + 550,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .expect("begin x-2");

        restored
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-r2-c2",
                slot_id: "slot-claude",
                attempt_id: "c-2",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_c2.worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_2,
                target_tree_hash: TREE_2,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_c),
                now_ms: T0 + 600,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("submit c-2");
        restored
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-r2-x2",
                slot_id: "slot-codex",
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
                target_sha: SHA_2,
                target_tree_hash: TREE_2,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_x),
                now_ms: T0 + 600,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("submit x-2");

        let allowed = restored
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_2,
                current_head_tree_hash: TREE_2,
                current_owner_id: "owner-1",
                snapshots: &[snap_c.clone(), snap_x.clone()],
                now_ms: T0 + 610,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("round 2 merge gate");
        assert_eq!(
            allowed.auto_merge,
            AutoMergeDecision::Allowed {
                round: 2,
                approved_sha: SHA_2.to_string(),
                approved_tree_hash: TREE_2.to_string(),
                distinct_approved_providers: 2,
                required_approvals: 2,
            }
        );
        assert_eq!(allowed.next_action, RoundNextAction::ReadyToMerge);

        let last_second_commit = restored
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_3,
                current_head_tree_hash: TREE_3,
                current_owner_id: "owner-1",
                snapshots: &[snap_c.clone(), snap_x.clone()],
                now_ms: T0 + 620,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("last second commit blocks merge");
        assert_eq!(
            last_second_commit.auto_merge,
            AutoMergeDecision::Blocked {
                round: 2,
                reason: MergeBlockReason::TargetHeadChanged,
            }
        );
        assert_eq!(
            last_second_commit.next_action,
            RoundNextAction::ReReviewOnNewCommit {
                next_round: 3,
                max_rounds: 3,
            }
        );

        let invalidated = restored
            .invalidate_active_round_on_new_commit(SHA_3, TREE_3, T0 + 630)
            .expect("invalidate round 2");
        assert_eq!(invalidated, 2);
        let after_invalidation = restored
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_2,
                current_head_tree_hash: TREE_2,
                current_owner_id: "owner-1",
                snapshots: &[snap_c, snap_x],
                now_ms: T0 + 640,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("invalidated round stays blocked");
        assert_eq!(
            after_invalidation.auto_merge,
            AutoMergeDecision::Blocked {
                round: 2,
                reason: MergeBlockReason::RoundInvalidated,
            }
        );

        persist_session(&db, &restored);
    }

    cleanup_db_files(&db_path);
}

#[test]
fn round_caps_one_two_three_required_slot_failure_and_same_provider_independence() {
    let db = DeskDb::open_in_memory(None).expect("open db");
    let accounts = seed_accounts(&db);
    let catalog = catalog_rp4();
    let snap_c1 = active_snapshot_from_db(&accounts, "claude", "acc-c1", 1, T0);
    let snap_c2 = active_snapshot_from_db(&accounts, "claude", "acc-c2", 2, T0);
    let snap_x1 = active_snapshot_from_db(&accounts, "codex", "acc-x1", 3, T0);
    let targets = [(SHA_1, TREE_1), (SHA_2, TREE_2), (SHA_3, TREE_3)];

    for max_rounds in 1u8..=3u8 {
        let policy = cross_provider_policy(max_rounds, true);
        let run_id = format!("run-cap-{max_rounds}");
        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: &run_id,
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .expect("create session");

        for round in 1u8..=max_rounds {
            let (sha, tree) = targets[usize::from(round - 1)];
            let round_id = format!("r-{round}");
            assert_eq!(
                session
                    .open_round(&OpenReviewRoundInput {
                        round_id: &round_id,
                        target_sha: sha,
                        target_tree_hash: tree,
                        now_ms: T0 + i64::from(round) * 100,
                    })
                    .expect("open round"),
                round
            );
            let c_id = format!("c-{round}");
            let x_id = format!("x-{round}");
            let (_, spec_c) = session
                .queue_slot_attempt(&QueueRoundSlotInput {
                    slot_id: "slot-claude",
                    attempt_id: &c_id,
                    candidate: &policy.slots[0].primary,
                    catalog: Some(&catalog),
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_c1),
                    now_ms: T0 + i64::from(round) * 100 + 5,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue c");
            let (_, spec_x) = session
                .queue_slot_attempt(&QueueRoundSlotInput {
                    slot_id: "slot-codex",
                    attempt_id: &x_id,
                    candidate: &policy.slots[1].primary,
                    catalog: Some(&catalog),
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_x1),
                    now_ms: T0 + i64::from(round) * 100 + 5,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue x");
            session
                .begin_slot_attempt_execution(
                    "slot-claude",
                    &c_id,
                    Some(&snap_c1),
                    T0 + i64::from(round) * 100 + 10,
                    DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                )
                .expect("begin c");
            session
                .begin_slot_attempt_execution(
                    "slot-codex",
                    &x_id,
                    Some(&snap_x1),
                    T0 + i64::from(round) * 100 + 10,
                    DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                )
                .expect("begin x");
            let dc = format!("dc-{round}");
            let dx = format!("dx-{round}");
            session
                .submit_slot_result(&SubmitSlotResultInput {
                    delivery_id: &dc,
                    slot_id: "slot-claude",
                    attempt_id: &c_id,
                    observed_execution: &ReviewObservedExecution {
                        provider: "claude".to_string(),
                        account_id: "acc-c1".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        model_resolved: None,
                        effort: Some("high".to_string()),
                        worktree_key: spec_c.expect("spec c").worktree_key,
                    },
                    catalog: Some(&catalog),
                    target_sha: sha,
                    target_tree_hash: tree,
                    outcome: SlotReviewOutcome::RequestChanges,
                    findings: &[],
                    snapshot: Some(&snap_c1),
                    now_ms: T0 + i64::from(round) * 100 + 20,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("submit c");
            session
                .submit_slot_result(&SubmitSlotResultInput {
                    delivery_id: &dx,
                    slot_id: "slot-codex",
                    attempt_id: &x_id,
                    observed_execution: &ReviewObservedExecution {
                        provider: "codex".to_string(),
                        account_id: "acc-x1".to_string(),
                        model: Some("gpt-6-3-astra".to_string()),
                        model_resolved: None,
                        effort: Some("high".to_string()),
                        worktree_key: spec_x.expect("spec x").worktree_key,
                    },
                    catalog: Some(&catalog),
                    target_sha: sha,
                    target_tree_hash: tree,
                    outcome: SlotReviewOutcome::Approve,
                    findings: &[],
                    snapshot: Some(&snap_x1),
                    now_ms: T0 + i64::from(round) * 100 + 20,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("submit x");

            persist_session(&db, &session);
            session = load_session(&db, &run_id);

            let gate = session
                .evaluate_merge_gate(&MergeGateEvaluationInput {
                    current_head_sha: sha,
                    current_head_tree_hash: tree,
                    current_owner_id: "owner-1",
                    snapshots: &[snap_c1.clone(), snap_x1.clone()],
                    now_ms: T0 + i64::from(round) * 100 + 30,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("evaluate gate");

            if round < max_rounds {
                assert_eq!(
                    gate.next_action,
                    RoundNextAction::ReReviewOnNewCommit {
                        next_round: round + 1,
                        max_rounds,
                    }
                );
            } else {
                assert_eq!(
                    gate.next_action,
                    RoundNextAction::NeedsHuman {
                        reason: MergeBlockReason::RequestChangesPresent,
                    }
                );
                let overflow = session
                    .open_round(&OpenReviewRoundInput {
                        round_id: "r-over",
                        target_sha: SHA_4,
                        target_tree_hash: TREE_4,
                        now_ms: T0 + 999,
                    })
                    .expect_err("cap reached");
                assert_eq!(overflow.code, ReviewRoundErrorCode::RoundCapReached);
            }
        }
    }

    let policy_fail = cross_provider_policy(2, true);
    let mut fail_session = ReviewRunSession::new(&NewReviewRunSessionInput {
        run_id: "run-slot-failure",
        owner_id: "owner-1",
        policy: &policy_fail,
        catalog: &catalog,
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
    })
    .expect("create fail session");
    fail_session
        .open_round(&OpenReviewRoundInput {
            round_id: "rf-1",
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            now_ms: T0,
        })
        .expect("open rf-1");
    let (_, sc) = fail_session
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-claude",
            attempt_id: "fc-1",
            candidate: &policy_fail.slots[0].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_c1),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue fc-1");
    let (_, sx) = fail_session
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-codex",
            attempt_id: "fx-1",
            candidate: &policy_fail.slots[1].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_x1),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue fx-1");
    fail_session
        .begin_slot_attempt_execution(
            "slot-claude",
            "fc-1",
            Some(&snap_c1),
            T0 + 20,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin fc-1");
    fail_session
        .begin_slot_attempt_execution(
            "slot-codex",
            "fx-1",
            Some(&snap_x1),
            T0 + 20,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin fx-1");
    let bad_model = fail_session
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "del-bad-model",
            slot_id: "slot-claude",
            attempt_id: "fc-1",
            observed_execution: &ReviewObservedExecution {
                provider: "claude".to_string(),
                account_id: "acc-c1".to_string(),
                model: Some("claude-sonnet-4".to_string()),
                model_resolved: None,
                effort: Some("high".to_string()),
                worktree_key: sc.expect("sc").worktree_key,
            },
            catalog: Some(&catalog),
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            findings: &[],
            snapshot: Some(&snap_c1),
            now_ms: T0 + 30,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit bad model");
    assert_eq!(
        bad_model,
        SlotSubmissionOutcome::RejectedExecutionMismatch {
            attempt_id: "fc-1".to_string(),
            reason: ExecutionMismatchReason::ModelMismatch,
        }
    );
    let failed_x = fail_session
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "del-fx-fail",
            slot_id: "slot-codex",
            attempt_id: "fx-1",
            observed_execution: &ReviewObservedExecution {
                provider: "codex".to_string(),
                account_id: "acc-x1".to_string(),
                model: Some("gpt-6-3-astra".to_string()),
                model_resolved: None,
                effort: Some("high".to_string()),
                worktree_key: sx.expect("sx").worktree_key,
            },
            catalog: Some(&catalog),
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Failed,
            findings: &[],
            snapshot: Some(&snap_x1),
            now_ms: T0 + 35,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit failed x");
    assert_eq!(
        failed_x,
        SlotSubmissionOutcome::RecordedNonApprovalOutcome {
            attempt_id: "fx-1".to_string(),
            outcome: SlotReviewOutcome::Failed,
        }
    );
    let fail_gate = fail_session
        .evaluate_merge_gate(&MergeGateEvaluationInput {
            current_head_sha: SHA_1,
            current_head_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            snapshots: &[snap_c1.clone(), snap_x1],
            now_ms: T0 + 40,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("evaluate fail gate");
    assert_eq!(
        fail_gate.auto_merge,
        AutoMergeDecision::Blocked {
            round: 1,
            reason: MergeBlockReason::RequiredSlotIncompleteOrFailed,
        }
    );

    let same_provider_policy = ReviewPolicy {
        revision: Some("rev-same-prov".to_string()),
        parallel: true,
        max_rounds: 3,
        slots: vec![
            ReviewSlot {
                id: "slot-c1".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![],
            },
            ReviewSlot {
                id: "slot-c2".to_string(),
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
    let mut same_prov_session = ReviewRunSession::new(&NewReviewRunSessionInput {
        run_id: "run-same-prov-db",
        owner_id: "owner-1",
        policy: &same_provider_policy,
        catalog: &catalog,
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
    })
    .expect("create same provider session");
    same_prov_session
        .open_round(&OpenReviewRoundInput {
            round_id: "sp-1",
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            now_ms: T0,
        })
        .expect("open sp-1");
    let (_, sp1) = same_prov_session
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-c1",
            attempt_id: "sp-a1",
            candidate: &same_provider_policy.slots[0].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_c1),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue sp-a1");
    let (_, sp2) = same_prov_session
        .queue_slot_attempt(&QueueRoundSlotInput {
            slot_id: "slot-c2",
            attempt_id: "sp-a2",
            candidate: &same_provider_policy.slots[1].primary,
            catalog: Some(&catalog),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_c2),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue sp-a2");
    same_prov_session
        .begin_slot_attempt_execution(
            "slot-c1",
            "sp-a1",
            Some(&snap_c1),
            T0 + 20,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin sp-a1");
    same_prov_session
        .begin_slot_attempt_execution(
            "slot-c2",
            "sp-a2",
            Some(&snap_c2),
            T0 + 20,
            DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        )
        .expect("begin sp-a2");
    same_prov_session
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "d-sp1",
            slot_id: "slot-c1",
            attempt_id: "sp-a1",
            observed_execution: &ReviewObservedExecution {
                provider: "claude".to_string(),
                account_id: "acc-c1".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                model_resolved: None,
                effort: Some("high".to_string()),
                worktree_key: sp1.expect("sp1").worktree_key,
            },
            catalog: Some(&catalog),
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            findings: &[],
            snapshot: Some(&snap_c1),
            now_ms: T0 + 30,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit sp-a1");
    same_prov_session
        .submit_slot_result(&SubmitSlotResultInput {
            delivery_id: "d-sp2",
            slot_id: "slot-c2",
            attempt_id: "sp-a2",
            observed_execution: &ReviewObservedExecution {
                provider: "claude".to_string(),
                account_id: "acc-c2".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                model_resolved: None,
                effort: Some("high".to_string()),
                worktree_key: sp2.expect("sp2").worktree_key,
            },
            catalog: Some(&catalog),
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            findings: &[],
            snapshot: Some(&snap_c2),
            now_ms: T0 + 30,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("submit sp-a2");
    let same_prov_gate = same_prov_session
        .evaluate_merge_gate(&MergeGateEvaluationInput {
            current_head_sha: SHA_1,
            current_head_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            snapshots: &[snap_c1, snap_c2],
            now_ms: T0 + 40,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("evaluate same provider gate");
    assert_eq!(same_prov_gate.quorum.distinct_approved_providers, 1);
    assert_eq!(same_prov_gate.quorum.required_approvals, 2);
    assert!(!same_prov_gate.quorum.approved);
    assert_eq!(
        same_prov_gate.auto_merge,
        AutoMergeDecision::Blocked {
            round: 1,
            reason: MergeBlockReason::QuorumNotMet,
        }
    );
}

#[test]
fn zero_secret_exposure_and_parallel_review_capability_remains_disabled() {
    let db = DeskDb::open_in_memory(None).expect("open db");
    let accounts = seed_accounts(&db);
    let catalog = catalog_rp4();
    let policy = cross_provider_policy(3, true);

    let secret_candidates = [
        "Bearer sk-ant-api03-secret-value-99999",
        "token=ghp_secretTokenValue1234567890",
        "vault:AIzaSySecretGoogleKey123456789",
    ];
    for secret in secret_candidates {
        let err = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-sec",
            owner_id: secret,
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .expect_err("secret owner rejected");
        let err_json = serde_json::to_string(&err).expect("serialize err");
        assert!(!err_json.contains(secret));
        assert!(!contains_known_plaintext_secret_prefix(&err_json));
        assert!(inspect_text_clean(&err_json).is_ok());
        assert_eq!(redact_sensitive_text_untruncated(&err.message), err.message);
    }

    let mut clean_session = ReviewRunSession::new(&NewReviewRunSessionInput {
        run_id: "run-clean-rp4",
        owner_id: "owner-1",
        policy: &policy,
        catalog: &catalog,
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
    })
    .expect("clean session");
    clean_session
        .open_round(&OpenReviewRoundInput {
            round_id: "rc-1",
            target_sha: SHA_1,
            target_tree_hash: TREE_1,
            now_ms: T0,
        })
        .expect("open clean round");
    persist_session(&db, &clean_session);
    let stored = db
        .get_policy_flag("review.session.run-clean-rp4")
        .expect("read stored session")
        .expect("stored session present");
    assert!(inspect_text_clean(&stored).is_ok());
    assert!(!contains_known_plaintext_secret_prefix(&stored));
    let stored_val: Value = serde_json::from_str(&stored).expect("parse stored");
    let rounds_json = serde_json::to_string(&stored_val["rounds"]).expect("serialize rounds");
    let redacted_rounds_val: Value =
        serde_json::from_str(&redact_sensitive_text_untruncated(&rounds_json))
            .expect("parse redacted rounds");
    assert_eq!(redacted_rounds_val, stored_val["rounds"]);
    for acc in &accounts {
        if let Some(vault_ref) = acc.get("vaultSecretRef").and_then(Value::as_str) {
            assert!(!stored.contains(vault_ref));
        }
    }

    let snap = snapshot_value(&ProbeCtx::default());
    assert_eq!(
        snap["items"]["af.parallel_review"],
        json!({ "state": "unavailable", "reason": "disabled" }),
        "af.parallel_review must remain disabled until full runner/kit integration (#1123): {snap}"
    );
}
