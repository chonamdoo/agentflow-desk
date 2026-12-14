#![forbid(unsafe_code)]

use std::path::Path;

use af_desk_db::DeskDb;
use af_desk_server::capability::{ProbeCtx, snapshot_value};
use af_protocol::review_policy::{
    BackupSkipReason, BeginSlotAttemptInput, DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    DEFAULT_QUOTA_CACHE_MAX_AGE_MS, QueueSlotAttemptInput, ReviewAdoptionDecision,
    ReviewAdoptionRejection, ReviewAttemptDelivery, ReviewAttemptInvalidationReason,
    ReviewAttemptTransition, ReviewCandidate, ReviewCandidateAccessState,
    ReviewCandidateBillingMode, ReviewCandidateProbe, ReviewCandidateRuntimeSignal,
    ReviewEntitlementCheckInput, ReviewEntitlementCheckpoint, ReviewEntitlementRevocationReason,
    ReviewEntitlementSnapshot, ReviewEntitlementStatus, ReviewEntitlementUnknownReason,
    ReviewEntitlementVerdict, ReviewFallbackTrigger, ReviewFloor, ReviewModelSupport,
    ReviewPlanEligibility, ReviewProviderSupport, ReviewQuotaTelemetryState, ReviewRoundLedger,
    ReviewSlot, ReviewSupportCatalog, RoundRetentionEvalInput, RoundSlotAssignment,
    SlotRetentionStatus, SlotReviewOutcome, SlotReviewerDecision, SlotReviewerSelectionInput,
    canonical_account_key, evaluate_review_entitlement, select_slot_reviewer_candidate,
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

struct ProviderLiveEntitlement {
    owner_id: String,
    epoch: u64,
    status: ReviewEntitlementStatus,
    plan_eligibility: ReviewPlanEligibility,
    observed_at_ms: Option<i64>,
    stale: bool,
}

fn build_snapshot_from_db_and_provider(
    accounts: &[Value],
    provider: &str,
    account_id: &str,
    live: Option<&ProviderLiveEntitlement>,
) -> ReviewEntitlementSnapshot {
    let target_key = canonical_account_key(provider, account_id);
    let db_acc = accounts.iter().find(|acc| {
        let Some(p) = acc
            .get("providerKind")
            .or_else(|| acc.get("provider"))
            .and_then(Value::as_str)
        else {
            return false;
        };
        let Some(id) = acc.get("id").and_then(Value::as_str) else {
            return false;
        };
        canonical_account_key(p, id) == target_key
    });

    let Some(acc) = db_acc else {
        return ReviewEntitlementSnapshot {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            owner_id: live
                .map(|l| l.owner_id.clone())
                .unwrap_or_else(|| "owner-1".to_string()),
            entitlement_epoch: live.map(|l| l.epoch).unwrap_or(0),
            billing_mode: ReviewCandidateBillingMode::Unknown,
            status: ReviewEntitlementStatus::Revoked {
                reason: ReviewEntitlementRevocationReason::AccountDeleted,
            },
            plan_eligibility: ReviewPlanEligibility::Unsupported,
            observed_at_ms: live.and_then(|l| l.observed_at_ms),
            stale: false,
        };
    };

    let billing_mode = acc
        .get("authMode")
        .or_else(|| acc.get("auth_mode"))
        .and_then(Value::as_str)
        .map(ReviewCandidateBillingMode::from_auth_mode)
        .unwrap_or(ReviewCandidateBillingMode::Unknown);

    let disabled = acc.get("enabled").and_then(Value::as_bool) == Some(false);
    let archived = acc
        .get("archivedAt")
        .or_else(|| acc.get("archived_at"))
        .is_some_and(|v| match v {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Bool(b) => *b,
            _ => true,
        });

    if disabled || archived {
        return ReviewEntitlementSnapshot {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            owner_id: live
                .map(|l| l.owner_id.clone())
                .unwrap_or_else(|| "owner-1".to_string()),
            entitlement_epoch: live.map(|l| l.epoch).unwrap_or(1),
            billing_mode,
            status: ReviewEntitlementStatus::Revoked {
                reason: ReviewEntitlementRevocationReason::Disconnected,
            },
            plan_eligibility: live
                .map(|l| l.plan_eligibility)
                .unwrap_or(ReviewPlanEligibility::Allowed),
            observed_at_ms: live.and_then(|l| l.observed_at_ms),
            stale: false,
        };
    }

    match live {
        Some(l) => ReviewEntitlementSnapshot {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            owner_id: l.owner_id.clone(),
            entitlement_epoch: l.epoch,
            billing_mode,
            status: l.status,
            plan_eligibility: l.plan_eligibility,
            observed_at_ms: l.observed_at_ms,
            stale: l.stale,
        },
        None => ReviewEntitlementSnapshot {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            owner_id: "owner-1".to_string(),
            entitlement_epoch: 0,
            billing_mode,
            status: ReviewEntitlementStatus::Unknown {
                reason: ReviewEntitlementUnknownReason::Unverified,
            },
            plan_eligibility: ReviewPlanEligibility::Unknown,
            observed_at_ms: None,
            stale: true,
        },
    }
}

fn persist_round_ledger(db: &DeskDb, ledger: &ReviewRoundLedger) {
    let key = format!("review.round.{}.{}", ledger.run_id, ledger.round_number);
    let serialized = serde_json::to_string(ledger).expect("serialize round ledger");
    db.set_policy_flag(&key, &serialized)
        .expect("persist round ledger");
}

fn load_round_ledger(db: &DeskDb, run_id: &str, round_number: u8) -> ReviewRoundLedger {
    let key = format!("review.round.{run_id}.{round_number}");
    let raw = db
        .get_policy_flag(&key)
        .expect("read round ledger")
        .expect("persisted round ledger present");
    serde_json::from_str(&raw).expect("deserialize persisted round ledger")
}

fn seed_accounts(db: &DeskDb) -> Vec<Value> {
    let entries = [
        ("acc-c1", "claude", "Claude 1", "subscription_cli"),
        ("acc-c2", "claude", "Claude 2", "subscription_cli"),
        ("acc-x1", "codex", "Codex 1", "subscription_cli"),
        ("acc-x-api", "codex", "Codex Paid API", "api_key"),
        ("acc-g1", "agy", "Agy 1", "subscription_cli"),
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

fn catalog_all() -> ReviewSupportCatalog {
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
                    efforts: Some(vec!["high".to_string()]),
                }],
                enforce_model_catalog: true,
            },
            ReviewProviderSupport {
                provider: "codex".to_string(),
                usable: true,
                unusable_reason: None,
                supports_effort: true,
                allowed_accounts: vec!["acc-x1".to_string(), "acc-x-api".to_string()],
                models: vec![ReviewModelSupport {
                    id: "gpt-6-3-astra".to_string(),
                    resolved_id: None,
                    efforts: Some(vec!["high".to_string()]),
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

fn probe_from_entitlement(
    cand: &ReviewCandidate,
    snap: &ReviewEntitlementSnapshot,
    verdict: &ReviewEntitlementVerdict,
) -> ReviewCandidateProbe {
    ReviewCandidateProbe {
        provider: cand.provider.clone(),
        account_id: cand.account_id.clone(),
        model: cand.model.clone(),
        access: verdict.to_access_state(),
        billing_mode: snap.billing_mode,
        telemetry: ReviewQuotaTelemetryState::Supported,
        signal: ReviewCandidateRuntimeSignal::Ok,
        resolved_model: None,
    }
}

fn temp_db_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("af-rp3-{tag}-{}.sqlite", Uuid::new_v4()))
}

fn cleanup_db_files(path: &Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
}

#[test]
fn restart_persisted_ledger_blocks_late_approval_redelivery_and_reauth_resurrection() {
    let db_path = temp_db_path("restart-redelivery");
    {
        let db = DeskDb::open(&db_path, None).expect("open temp db");
        let accounts = seed_accounts(&db);

        let mut ledger =
            ReviewRoundLedger::new("run-restart-1", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("create ledger");
        let cand_a = ReviewCandidate {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            model: Some("claude-opus-5-5".to_string()),
            effort: Some("high".to_string()),
        };

        let live_ending = ProviderLiveEntitlement {
            owner_id: "owner-1".to_string(),
            epoch: 1,
            status: ReviewEntitlementStatus::EndingAtPeriodEnd {
                period_end_ms: Some(T0 + 5_000),
                period_end_invalid: false,
            },
            plan_eligibility: ReviewPlanEligibility::Allowed,
            observed_at_ms: Some(T0 - 500),
            stale: false,
        };
        let snap_ep1 =
            build_snapshot_from_db_and_provider(&accounts, "claude", "acc-c1", Some(&live_ending));

        assert_eq!(
            ledger
                .queue_slot_attempt(&QueueSlotAttemptInput {
                    slot_id: "slot-a",
                    attempt_id: "att-1",
                    candidate: &cand_a,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_ep1),
                    now_ms: T0,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue att-1"),
            ReviewAttemptTransition::Queued {
                attempt_id: "att-1".to_string(),
                entitlement_epoch: 1,
            }
        );

        assert_eq!(
            ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-1",
                snapshot: Some(&snap_ep1),
                now_ms: T0 + 1_000,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAttemptTransition::Started {
                attempt_id: "att-1".to_string(),
            }
        );

        db.update_provider_account("acc-c1", &json!({ "enabled": false }))
            .expect("disable acc-c1 in DB");
        let accounts_disabled = db.list_provider_accounts().expect("list after disable");
        let snap_disabled = build_snapshot_from_db_and_provider(
            &accounts_disabled,
            "claude",
            "acc-c1",
            Some(&live_ending),
        );

        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-restart-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-1",
                delivery_id: "del-1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_disabled),
                now_ms: T0 + 2_000,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption {
                    reason: ReviewEntitlementRevocationReason::Disconnected,
                },
            }
        );

        persist_round_ledger(&db, &ledger);
    }

    {
        let db_reopened = DeskDb::open(&db_path, None).expect("reopen temp db after restart");
        db_reopened
            .update_provider_account("acc-c1", &json!({ "enabled": true }))
            .expect("re-enable acc-c1 after reauth");
        let accounts_reauthed = db_reopened
            .list_provider_accounts()
            .expect("list after reauth");

        let live_reauthed = ProviderLiveEntitlement {
            owner_id: "owner-1".to_string(),
            epoch: 2,
            status: ReviewEntitlementStatus::Active {
                period_end_ms: None,
                period_end_invalid: false,
            },
            plan_eligibility: ReviewPlanEligibility::Allowed,
            observed_at_ms: Some(T0 + 2_500),
            stale: false,
        };
        let snap_ep2 = build_snapshot_from_db_and_provider(
            &accounts_reauthed,
            "claude",
            "acc-c1",
            Some(&live_reauthed),
        );

        let mut restored = load_round_ledger(&db_reopened, "run-restart-1", 1);

        assert_eq!(
            restored.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-restart-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-1",
                delivery_id: "del-1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_ep2),
                now_ms: T0 + 3_000,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::DuplicateRedelivery,
            }
        );

        assert_eq!(
            restored.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-restart-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-1",
                delivery_id: "del-replayed-after-restart",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_ep2),
                now_ms: T0 + 3_100,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated {
                    reason: ReviewAttemptInvalidationReason::EntitlementRevoked {
                        reason: ReviewEntitlementRevocationReason::Disconnected,
                    },
                },
            }
        );

        let eval_before_new_attempt =
            restored.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: std::slice::from_ref(&snap_ep2),
                now_ms: T0 + 3_200,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!eval_before_new_attempt.quorum.approved);

        let cand_a = ReviewCandidate {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            model: Some("claude-opus-5-5".to_string()),
            effort: Some("high".to_string()),
        };
        assert_eq!(
            restored
                .queue_slot_attempt(&QueueSlotAttemptInput {
                    slot_id: "slot-a",
                    attempt_id: "att-2",
                    candidate: &cand_a,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_ep2),
                    now_ms: T0 + 3_300,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue fresh attempt after reauth"),
            ReviewAttemptTransition::Queued {
                attempt_id: "att-2".to_string(),
                entitlement_epoch: 2,
            }
        );
        assert_eq!(
            restored.begin_slot_attempt_execution(&BeginSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-2",
                snapshot: Some(&snap_ep2),
                now_ms: T0 + 3_400,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAttemptTransition::Started {
                attempt_id: "att-2".to_string(),
            }
        );
        assert_eq!(
            restored.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-restart-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-2",
                delivery_id: "del-2",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_ep2),
                now_ms: T0 + 3_500,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "att-2".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        let eval_after_new_attempt =
            restored.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: std::slice::from_ref(&snap_ep2),
                now_ms: T0 + 3_600,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(eval_after_new_attempt.quorum.approved);
    }

    cleanup_db_files(&db_path);
}

#[test]
fn parallel_slot_race_retains_valid_same_sha_slot_during_entitlement_fallback_and_blocks_drift() {
    let db = DeskDb::open_in_memory(None).expect("open memory db");
    let accounts = seed_accounts(&db);
    let catalog = catalog_all();

    let cand_a = ReviewCandidate {
        provider: "claude".to_string(),
        account_id: "acc-c1".to_string(),
        model: Some("claude-opus-5-5".to_string()),
        effort: Some("high".to_string()),
    };
    let cand_b_primary = ReviewCandidate {
        provider: "codex".to_string(),
        account_id: "acc-x1".to_string(),
        model: Some("gpt-6-3-astra".to_string()),
        effort: Some("high".to_string()),
    };
    let cand_b_paid = ReviewCandidate {
        provider: "codex".to_string(),
        account_id: "acc-x-api".to_string(),
        model: Some("gpt-6-3-astra".to_string()),
        effort: Some("high".to_string()),
    };
    let cand_b_same_provider = ReviewCandidate {
        provider: "claude".to_string(),
        account_id: "acc-c2".to_string(),
        model: Some("claude-opus-5-5".to_string()),
        effort: Some("high".to_string()),
    };
    let cand_b_agy = ReviewCandidate {
        provider: "agy".to_string(),
        account_id: "acc-g1".to_string(),
        model: Some("gemini-4-neon".to_string()),
        effort: Some("high".to_string()),
    };

    let live_ok = ProviderLiveEntitlement {
        owner_id: "owner-1".to_string(),
        epoch: 1,
        status: ReviewEntitlementStatus::Active {
            period_end_ms: None,
            period_end_invalid: false,
        },
        plan_eligibility: ReviewPlanEligibility::Allowed,
        observed_at_ms: Some(T0 - 500),
        stale: false,
    };

    let snap_a = build_snapshot_from_db_and_provider(&accounts, "claude", "acc-c1", Some(&live_ok));
    let snap_b = build_snapshot_from_db_and_provider(&accounts, "codex", "acc-x1", Some(&live_ok));
    let snap_b_paid =
        build_snapshot_from_db_and_provider(&accounts, "codex", "acc-x-api", Some(&live_ok));
    let snap_c2 =
        build_snapshot_from_db_and_provider(&accounts, "claude", "acc-c2", Some(&live_ok));
    let snap_g = build_snapshot_from_db_and_provider(&accounts, "agy", "acc-g1", Some(&live_ok));

    let mut ledger = ReviewRoundLedger::new(
        "run-race-1",
        1,
        3,
        "owner-1",
        SHA_1,
        TREE_1,
        &["slot-a", "slot-b"],
    )
    .expect("create race ledger");

    ledger
        .queue_slot_attempt(&QueueSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "a-1",
            candidate: &cand_a,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_a),
            now_ms: T0,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue a-1");
    ledger
        .queue_slot_attempt(&QueueSlotAttemptInput {
            slot_id: "slot-b",
            attempt_id: "b-1",
            candidate: &cand_b_primary,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_b),
            now_ms: T0,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue b-1");

    ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
        slot_id: "slot-a",
        attempt_id: "a-1",
        snapshot: Some(&snap_a),
        now_ms: T0 + 100,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
        slot_id: "slot-b",
        attempt_id: "b-1",
        snapshot: Some(&snap_b),
        now_ms: T0 + 100,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });

    assert_eq!(
        ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-race-1",
            round_number: 1,
            slot_id: "slot-a",
            attempt_id: "a-1",
            delivery_id: "del-a1",
            delivered_sha: SHA_1,
            delivered_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_a),
            now_ms: T0 + 200,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Adopted {
            attempt_id: "a-1".to_string(),
            outcome: SlotReviewOutcome::Approve,
        }
    );

    db.delete_provider_account("acc-x1")
        .expect("delete acc-x1 mid-review");
    let accounts_after_delete = db.list_provider_accounts().expect("list after delete");
    let snap_b_deleted = build_snapshot_from_db_and_provider(
        &accounts_after_delete,
        "codex",
        "acc-x1",
        Some(&live_ok),
    );

    assert_eq!(
        ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-race-1",
            round_number: 1,
            slot_id: "slot-b",
            attempt_id: "b-1",
            delivery_id: "del-b1",
            delivered_sha: SHA_1,
            delivered_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_b_deleted),
            now_ms: T0 + 300,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Rejected {
            reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption {
                reason: ReviewEntitlementRevocationReason::AccountDeleted,
            },
        }
    );

    let verdict_b_deleted = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
        checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
        expected_owner_id: "owner-1",
        candidate: &cand_b_primary,
        expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
        bound_epoch: Some(1),
        snapshot: Some(&snap_b_deleted),
        now_ms: T0 + 300,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert_eq!(
        verdict_b_deleted.to_fallback_trigger(),
        Some(ReviewFallbackTrigger::EntitlementLost)
    );

    let verdict_paid = ReviewEntitlementVerdict::Valid {
        access_state: ReviewCandidateAccessState::Active,
        entitlement_epoch: 1,
        valid_until_ms: None,
    };
    let verdict_c2 = verdict_paid;
    let verdict_g = verdict_paid;

    let slot_b_def = ReviewSlot {
        id: "slot-b".to_string(),
        primary: cand_b_primary.clone(),
        backups: vec![
            cand_b_paid.clone(),
            cand_b_same_provider.clone(),
            cand_b_agy.clone(),
        ],
    };

    let probes = vec![
        ReviewCandidateProbe {
            provider: "codex".to_string(),
            account_id: "acc-x1".to_string(),
            model: cand_b_primary.model.clone(),
            access: ReviewCandidateAccessState::Revoked,
            billing_mode: ReviewCandidateBillingMode::Subscription,
            telemetry: ReviewQuotaTelemetryState::Supported,
            signal: ReviewCandidateRuntimeSignal::Ok,
            resolved_model: None,
        },
        probe_from_entitlement(&cand_b_paid, &snap_b_paid, &verdict_paid),
        probe_from_entitlement(&cand_b_same_provider, &snap_c2, &verdict_c2),
        probe_from_entitlement(&cand_b_agy, &snap_g, &verdict_g),
    ];

    let fallback_sel = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
        slot: &slot_b_def,
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        total_policy_slots: 2,
        catalog: &catalog,
        probes: &probes,
        windows: &[],
        attempted_candidates: std::slice::from_ref(&cand_b_primary),
        other_slot_assignments: &[RoundSlotAssignment {
            slot_id: "slot-a".to_string(),
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
        }],
        trigger: ReviewFallbackTrigger::EntitlementLost,
        now_ms: T0 + 350,
        max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
    });
    assert_eq!(
        fallback_sel.skipped_backups[0].reason,
        BackupSkipReason::UnauthorizedPaidSwitch
    );
    assert_eq!(
        fallback_sel.skipped_backups[1].reason,
        BackupSkipReason::CrossProviderCollapse
    );
    assert_eq!(
        fallback_sel.decision,
        SlotReviewerDecision::UseBackup {
            backup_index: 2,
            candidate: cand_b_agy.clone(),
        }
    );

    ledger
        .queue_slot_attempt(&QueueSlotAttemptInput {
            slot_id: "slot-b",
            attempt_id: "b-2",
            candidate: &cand_b_agy,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            snapshot: Some(&snap_g),
            now_ms: T0 + 400,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        })
        .expect("queue backup b-2");
    ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
        slot_id: "slot-b",
        attempt_id: "b-2",
        snapshot: Some(&snap_g),
        now_ms: T0 + 410,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert_eq!(
        ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-race-1",
            round_number: 1,
            slot_id: "slot-b",
            attempt_id: "b-2",
            delivery_id: "del-b2",
            delivered_sha: SHA_1,
            delivered_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_g),
            now_ms: T0 + 450,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        }),
        ReviewAdoptionDecision::Adopted {
            attempt_id: "b-2".to_string(),
            outcome: SlotReviewOutcome::Approve,
        }
    );

    let retained_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
        current_target_sha: SHA_1,
        current_target_tree_hash: TREE_1,
        current_owner_id: "owner-1",
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        snapshots: &[snap_a.clone(), snap_g.clone()],
        now_ms: T0 + 500,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert!(retained_eval.quorum.approved);
    assert_eq!(retained_eval.quorum.distinct_approved_providers, 2);
    assert_eq!(
        retained_eval.slots[0].status,
        SlotRetentionStatus::Retained {
            attempt_id: "a-1".to_string(),
            outcome: SlotReviewOutcome::Approve,
        }
    );

    let drifted_sha_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
        current_target_sha: SHA_2,
        current_target_tree_hash: TREE_2,
        current_owner_id: "owner-1",
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        snapshots: &[snap_a.clone(), snap_g.clone()],
        now_ms: T0 + 500,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert!(!drifted_sha_eval.quorum.approved);
    assert_eq!(
        drifted_sha_eval.slots[0].status,
        SlotRetentionStatus::DroppedTargetChanged {
            attempt_id: "a-1".to_string(),
        }
    );

    let owner_switched_eval =
        ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
            current_target_sha: SHA_1,
            current_target_tree_hash: TREE_1,
            current_owner_id: "owner-other",
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            snapshots: &[snap_a.clone(), snap_g.clone()],
            now_ms: T0 + 500,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
    assert!(!owner_switched_eval.quorum.approved);
    assert_eq!(
        owner_switched_eval.slots[0].status,
        SlotRetentionStatus::DroppedEntitlementRevoked {
            attempt_id: "a-1".to_string(),
            reason: ReviewEntitlementRevocationReason::OwnerChanged,
        }
    );

    let mut snap_a_transferred = snap_a;
    snap_a_transferred.owner_id = "owner-other".to_string();
    let mut snap_g_transferred = snap_g;
    snap_g_transferred.owner_id = "owner-other".to_string();
    let full_transfer_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
        current_target_sha: SHA_1,
        current_target_tree_hash: TREE_1,
        current_owner_id: "owner-other",
        floor: ReviewFloor::CrossProvider,
        min_approvals: 2,
        snapshots: &[snap_a_transferred, snap_g_transferred],
        now_ms: T0 + 500,
        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
    });
    assert!(!full_transfer_eval.quorum.approved);
    assert_eq!(
        full_transfer_eval.slots[0].status,
        SlotRetentionStatus::DroppedEntitlementRevoked {
            attempt_id: "a-1".to_string(),
            reason: ReviewEntitlementRevocationReason::OwnerChanged,
        }
    );
}

#[test]
fn zero_secret_exposure_and_parallel_review_capability_remains_disabled() {
    let db = DeskDb::open_in_memory(None).expect("open db");
    let accounts = seed_accounts(&db);

    let secret_candidates = [
        "Bearer sk-ant-api03-secret-value-99999",
        "token=ghp_secretTokenValue1234567890",
        "vault:AIzaSySecretGoogleKey123456789",
        "/home/user/.credentials/cookie.json",
    ];

    for secret in secret_candidates {
        let err = ReviewRoundLedger::new("run-sec", 1, 3, secret, SHA_1, TREE_1, &["slot-a"])
            .expect_err("secret owner rejected");
        let err_json = serde_json::to_string(&err).expect("serialize err");
        assert!(!err_json.contains(secret));
        assert!(!contains_known_plaintext_secret_prefix(&err_json));
        assert!(inspect_text_clean(&err_json).is_ok());
        assert_eq!(redact_sensitive_text_untruncated(&err.message), err.message);
    }

    let plaintext_prefixed_secrets = [
        "sk-ant-api03-secret-value-99999",
        "ghp_secretTokenValue1234567890",
        "AIzaSySecretGoogleKey123456789",
    ];
    for raw_secret in plaintext_prefixed_secrets {
        assert!(
            contains_known_plaintext_secret_prefix(raw_secret),
            "af-redact SSOT must detect secret prefix before acceptance"
        );
    }

    let ledger = ReviewRoundLedger::new("run-clean", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
        .expect("clean ledger");
    persist_round_ledger(&db, &ledger);
    let stored = db
        .get_policy_flag("review.round.run-clean.1")
        .expect("read stored")
        .expect("present");
    assert!(inspect_text_clean(&stored).is_ok());
    let stored_val: Value = serde_json::from_str(&stored).expect("parse stored json");
    let redacted_stored_val: Value =
        serde_json::from_str(&redact_sensitive_text_untruncated(&stored))
            .expect("parse redacted stored json");
    assert_eq!(redacted_stored_val, stored_val);
    for acc in &accounts {
        if let Some(vault_ref) = acc.get("vaultSecretRef").and_then(Value::as_str) {
            assert!(!stored.contains(vault_ref));
        }
    }

    let snap = snapshot_value(&ProbeCtx::default());
    assert_eq!(
        snap["items"]["af.parallel_review"],
        json!({ "state": "unavailable", "reason": "disabled" }),
        "af.parallel_review must remain disabled during RP3: {snap}"
    );
}
