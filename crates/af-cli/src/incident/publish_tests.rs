#![cfg(test)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::model::{
    ContractId, EvidenceSource, IncidentInput, NormalizedReasonCode, ObservationPointId, OwnerRepo,
};
use super::publish::{
    DispatchErrorKind, DispatchState, IssueTransport, PublishAction, PublishRequest, PublishStore,
    RecurrenceProvenance, RemoteIssue, ReopenDecision, TransportError, evaluate_reopen,
};
use super::store::IncidentStore;

static PUB_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = PUB_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-incident-pub-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_input(occ_id: &str) -> IncidentInput {
    IncidentInput {
        occurrence_id: occ_id.into(),
        contract_id: ContractId::Inv9RecoveryExit,
        observation_point_id: ObservationPointId::RecoveryExitCheck,
        reason_code: NormalizedReasonCode::StalledRecovery,
        source: EvidenceSource::ContractReproduction,
        first_observed_repo: OwnerRepo::Core,
        cli_reproduced: true,
        core_snapshot_valid: false,
        desk_only_divergence: false,
        both_repos_confirmed: false,
        sensitive: false,
        version: "2.10.30".into(),
        kit_version: Some("2.0.0-alpha.1".into()),
        binary_sha256: Some("c".repeat(64)),
        observed_at: "2026-11-24T02:00:00Z".into(),
        run_alias: Some("run-180".into()),
        legacy_aliases: Vec::new(),
        raw_note_for_sensitivity_check: None,
    }
}

#[derive(Default)]
struct MockGitHubTransport {
    issues: Vec<RemoteIssue>,
    next_number: u64,
    search_lag: bool,
    lose_create_response: bool,
    force_error: Option<DispatchErrorKind>,
    create_calls: u64,
    comment_calls: u64,
    reopen_calls: u64,
}

impl MockGitHubTransport {
    fn new() -> Self {
        Self {
            next_number: 100,
            ..Self::default()
        }
    }
}

impl IssueTransport for MockGitHubTransport {
    fn search_by_terms(
        &mut self,
        _target_repo: &str,
        terms: &[String],
    ) -> Result<Option<RemoteIssue>, TransportError> {
        if let Some(kind) = self.force_error {
            return Err(TransportError {
                kind,
                message: "simulated error".into(),
            });
        }
        if self.search_lag {
            return Ok(None);
        }
        for issue in &self.issues {
            if terms.iter().any(|t| issue.body.contains(t)) {
                return Ok(Some(issue.clone()));
            }
        }
        Ok(None)
    }

    fn find_by_marker(
        &mut self,
        target_repo: &str,
        marker: &str,
    ) -> Result<Option<RemoteIssue>, TransportError> {
        self.search_by_terms(target_repo, &[marker.to_owned()])
    }

    fn create_issue(
        &mut self,
        _target_repo: &str,
        _title: &str,
        body: &str,
    ) -> Result<u64, TransportError> {
        if let Some(kind) = self.force_error {
            return Err(TransportError {
                kind,
                message: "simulated error".into(),
            });
        }
        self.create_calls += 1;
        let num = self.next_number;
        self.next_number += 1;
        self.issues.push(RemoteIssue {
            number: num,
            closed: false,
            body: body.to_owned(),
        });
        if self.lose_create_response {
            return Err(TransportError {
                kind: DispatchErrorKind::ResponseLost,
                message: "connection dropped after server write".into(),
            });
        }
        Ok(num)
    }

    fn comment_issue(
        &mut self,
        _target_repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), TransportError> {
        if let Some(kind) = self.force_error {
            return Err(TransportError {
                kind,
                message: "simulated error".into(),
            });
        }
        self.comment_calls += 1;
        if let Some(i) = self.issues.iter_mut().find(|i| i.number == issue_number) {
            i.body.push('\n');
            i.body.push_str(body);
        }
        Ok(())
    }

    fn reopen_issue(
        &mut self,
        _target_repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), TransportError> {
        if let Some(kind) = self.force_error {
            return Err(TransportError {
                kind,
                message: "simulated error".into(),
            });
        }
        self.reopen_calls += 1;
        if let Some(i) = self.issues.iter_mut().find(|i| i.number == issue_number) {
            i.closed = false;
            i.body.push('\n');
            i.body.push_str(body);
        }
        Ok(())
    }
}

#[test]
fn default_off_sends_zero_external_requests() {
    let root = temp_dir("default-off");
    let inc = IncidentStore::from_state_root(&root);
    let draft_id = inc
        .submit(&sample_input("occ-1"))
        .unwrap()
        .draft_id
        .unwrap();
    let pub_store = PublishStore::from_state_root(&root);
    let appr = pub_store
        .approve(
            &draft_id,
            "fixture-org/fixture-repo",
            PublishAction::Create,
            None,
            "2026-11-24T02:01:00Z",
        )
        .unwrap();
    let mut gh = MockGitHubTransport::new();
    let out = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: "fixture-org/fixture-repo",
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(out.outcome, "disabled_by_default");
    assert_eq!(out.external_requests_sent, 0);
    assert_eq!(gh.create_calls, 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn two_state_roots_enforce_single_writer_and_zero_duplicate_issues() {
    let root_a = temp_dir("writer-a");
    let root_b = temp_dir("writer-b");
    let registry_parent = temp_dir("writer-reg");
    let registry = registry_parent.join("reg");
    let target = "fixture-org/fixture-repo";

    let draft_a = IncidentStore::from_state_root(&root_a)
        .submit(&sample_input("occ-shared-1"))
        .unwrap()
        .draft_id
        .unwrap();
    let draft_b = IncidentStore::from_state_root(&root_b)
        .submit(&sample_input("occ-shared-1"))
        .unwrap()
        .draft_id
        .unwrap();

    let pub_a = PublishStore::from_state_root(&root_a);
    let pub_b = PublishStore::from_state_root(&root_b);
    pub_a
        .configure_target(target, "writer-a", Some(&registry), true)
        .unwrap();
    assert!(
        pub_b
            .configure_target(target, "writer-b", Some(&registry), true)
            .is_err()
    );
    pub_b
        .configure_target(target, "writer-b", None, true)
        .unwrap();
    let mut cfg_b = pub_b.read_config().unwrap();
    cfg_b.targets.get_mut(target).unwrap().writer_registry_dir =
        Some(registry.to_string_lossy().into_owned());
    fs::write(
        root_b.join("incidents").join("publish_config.json"),
        serde_json::to_vec_pretty(&cfg_b).unwrap(),
    )
    .unwrap();

    let appr_a = pub_a
        .approve(
            &draft_a,
            target,
            PublishAction::Create,
            None,
            "2026-11-24T02:01:00Z",
        )
        .unwrap();
    let appr_b = pub_b
        .approve(
            &draft_b,
            target,
            PublishAction::Create,
            None,
            "2026-11-24T02:01:00Z",
        )
        .unwrap();

    let mut gh = MockGitHubTransport::new();
    let out_b = pub_b
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_b,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr_b.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(out_b.outcome, "not_authoritative_writer");
    assert_eq!(out_b.external_requests_sent, 0);
    assert_eq!(gh.create_calls, 0);

    let out_a = pub_a
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_a,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr_a.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(out_a.outcome, "confirmed");
    assert_eq!(out_a.issue_number, Some(100));
    assert_eq!(gh.create_calls, 1);

    let _ = fs::remove_dir_all(&root_a);
    let _ = fs::remove_dir_all(&root_b);
    let _ = fs::remove_dir_all(&registry_parent);
}

#[test]
fn response_loss_restart_search_lag_and_retransmission_never_duplicate() {
    let root = temp_dir("crash-recovery");
    let target = "fixture-org/fixture-repo";
    let inc = IncidentStore::from_state_root(&root);
    let draft_id = inc
        .submit(&sample_input("occ-crash-1"))
        .unwrap()
        .draft_id
        .unwrap();
    let pub_store = PublishStore::from_state_root(&root);
    pub_store
        .configure_target(target, "writer-main", None, true)
        .unwrap();
    let appr = pub_store
        .approve(
            &draft_id,
            target,
            PublishAction::Create,
            None,
            "2026-11-24T02:01:00Z",
        )
        .unwrap();

    let mut gh = MockGitHubTransport::new();
    gh.lose_create_response = true;
    let first = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(first.outcome, "pending_confirmation");
    assert_eq!(first.state, Some(DispatchState::PendingConfirmation));
    assert_eq!(gh.create_calls, 1);

    gh.lose_create_response = false;
    gh.search_lag = true;
    let restarted = PublishStore::from_state_root(&root);
    let lagged = restarted
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:03:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(lagged.outcome, "pending_confirmation");
    assert_eq!(gh.create_calls, 1);

    gh.search_lag = false;
    let reconciled = restarted
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:04:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(reconciled.outcome, "confirmed_from_pending");
    assert_eq!(reconciled.issue_number, Some(100));
    assert_eq!(gh.create_calls, 1);

    inc.submit(&sample_input("occ-crash-1")).unwrap();
    let appr2 = restarted
        .approve(
            &draft_id,
            target,
            PublishAction::Create,
            None,
            "2026-11-24T02:05:00Z",
        )
        .unwrap();
    let retrans = restarted
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr2.approval_id,
                now_ts: "2026-11-24T02:06:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(retrans.outcome, "already_dispatched");
    assert_eq!(retrans.external_requests_sent, 0);
    assert_eq!(gh.create_calls, 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn tampered_draft_or_body_after_approval_sends_zero_external_requests() {
    let root = temp_dir("tamper");
    let target = "fixture-org/fixture-repo";
    let inc = IncidentStore::from_state_root(&root);
    let draft_id = inc
        .submit(&sample_input("occ-t1"))
        .unwrap()
        .draft_id
        .unwrap();
    let pub_store = PublishStore::from_state_root(&root);
    pub_store
        .configure_target(target, "writer-main", None, true)
        .unwrap();
    let appr = pub_store
        .approve(
            &draft_id,
            target,
            PublishAction::Create,
            None,
            "2026-11-24T02:01:00Z",
        )
        .unwrap();

    inc.submit(&sample_input("occ-t2")).unwrap();

    let mut gh = MockGitHubTransport::new();
    let err = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap_err();
    assert_eq!(err.1, 2);
    assert!(err.0.contains("approval_mismatch"));
    assert_eq!(gh.create_calls, 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn reopen_gate_distinguishes_old_kit_fix_included_new_cause_and_unverified() {
    let new_bin_old_kit = RecurrenceProvenance {
        binary_version: "2.11.0".into(),
        binary_sha256: Some("1".repeat(64)),
        kit_version: Some("2.0.0-alpha.0".into()),
        kit_sha256: Some("2".repeat(64)),
        desk_version: None,
        desk_sha256: None,
        provenance_verified: true,
        binary_fix_included: Some(true),
        kit_fix_included: Some(false),
        desk_fix_included: None,
        same_contract_violation: true,
    };
    assert_eq!(
        evaluate_reopen(&new_bin_old_kit),
        ReopenDecision::AggregateOnly
    );

    let verified_fix_included = RecurrenceProvenance {
        kit_fix_included: Some(true),
        ..new_bin_old_kit.clone()
    };
    assert_eq!(
        evaluate_reopen(&verified_fix_included),
        ReopenDecision::ReopenWithApproval
    );

    let different_cause = RecurrenceProvenance {
        same_contract_violation: false,
        ..verified_fix_included.clone()
    };
    assert_eq!(
        evaluate_reopen(&different_cause),
        ReopenDecision::LinkNewIssue
    );

    let unverified = RecurrenceProvenance {
        provenance_verified: false,
        ..verified_fix_included
    };
    assert_eq!(
        evaluate_reopen(&unverified),
        ReopenDecision::NeedsHumanTriage
    );
}

#[test]
fn approved_reopen_reopens_closed_issue_and_errors_are_typed_nonblocking() {
    let root = temp_dir("reopen-and-errors");
    let target = "fixture-org/fixture-repo";
    let inc = IncidentStore::from_state_root(&root);
    let draft_id = inc
        .submit(&sample_input("occ-r1"))
        .unwrap()
        .draft_id
        .unwrap();
    let pub_store = PublishStore::from_state_root(&root);
    pub_store
        .configure_target(target, "writer-main", None, true)
        .unwrap();

    let appr = pub_store
        .approve(
            &draft_id,
            target,
            PublishAction::Reopen,
            Some(42),
            "2026-11-24T02:01:00Z",
        )
        .unwrap();

    let mut gh = MockGitHubTransport::new();
    gh.issues.push(RemoteIssue {
        number: 42,
        closed: true,
        body: "prior closed issue".into(),
    });
    gh.force_error = Some(DispatchErrorKind::RateLimited);
    let rl = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Reopen,
                existing_issue_number: Some(42),
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(
        rl.state,
        Some(DispatchState::Failed(DispatchErrorKind::RateLimited))
    );
    assert_eq!(gh.reopen_calls, 0);

    gh.force_error = None;
    let ok = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Reopen,
                existing_issue_number: Some(42),
                approval_id: &appr.approval_id,
                now_ts: "2026-11-24T02:03:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(ok.outcome, "confirmed");
    assert_eq!(ok.issue_number, Some(42));
    assert_eq!(gh.reopen_calls, 1);
    assert!(!gh.issues[0].closed);

    let ledger = pub_store.read_ledger().unwrap();
    assert_eq!(ledger.error_counts.get("rate_limited"), Some(&1));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn approval_path_traversal_missing_issue_comment_flood_linked_issue_and_desk_triage() {
    let root = temp_dir("hardening");
    let target = "fixture-org/fixture-repo";
    let inc = IncidentStore::from_state_root(&root);
    let draft_id = inc
        .submit(&sample_input("occ-h1"))
        .unwrap()
        .draft_id
        .unwrap();
    let pub_store = PublishStore::from_state_root(&root);
    pub_store
        .configure_target(target, "writer-main", None, true)
        .unwrap();

    let mut gh = MockGitHubTransport::new();
    let trav = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: "../../../../tmp/forged",
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap_err();
    assert_eq!(trav.1, 2);
    assert!(trav.0.contains("invalid_approval_id"));
    assert_eq!(gh.create_calls, 0);

    assert!(
        pub_store
            .approve(
                &draft_id,
                target,
                PublishAction::Update,
                None,
                "2026-11-24T02:02:00Z",
            )
            .is_err()
    );
    assert!(pub_store.read_ledger().unwrap().records.is_empty());

    let appr_u1 = pub_store
        .approve(
            &draft_id,
            target,
            PublishAction::Update,
            Some(77),
            "2026-11-24T02:00:00Z",
        )
        .unwrap();
    gh.issues.push(RemoteIssue {
        number: 77,
        closed: false,
        body: "existing issue".into(),
    });
    let u1 = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Update,
                existing_issue_number: Some(77),
                approval_id: &appr_u1.approval_id,
                now_ts: "2026-11-24T02:00:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(u1.outcome, "confirmed");
    assert_eq!(gh.comment_calls, 1);

    inc.submit(&sample_input("occ-h2")).unwrap();
    let appr_u2 = pub_store
        .approve(
            &draft_id,
            target,
            PublishAction::Update,
            Some(77),
            "2026-11-24T02:01:00Z",
        )
        .unwrap();
    let throttled = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_id,
                target_repo: target,
                action: PublishAction::Update,
                existing_issue_number: Some(77),
                approval_id: &appr_u2.approval_id,
                now_ts: "2026-11-24T02:01:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(throttled.outcome, "comment_throttled");
    assert_eq!(throttled.external_requests_sent, 0);
    assert_eq!(gh.comment_calls, 1);

    let draft_linked = inc
        .submit(&IncidentInput {
            contract_id: ContractId::Inv1LedgerIntegrity,
            observation_point_id: ObservationPointId::LedgerReadCheck,
            reason_code: NormalizedReasonCode::IntegrityDamaged,
            ..sample_input("occ-linked")
        })
        .unwrap()
        .draft_id
        .unwrap();
    inc.link(&draft_linked, "fixture-org/fixture-repo#99")
        .unwrap();
    let appr_l = pub_store
        .approve(
            &draft_linked,
            target,
            PublishAction::Create,
            None,
            "2026-11-24T02:02:00Z",
        )
        .unwrap();
    let linked_out = pub_store
        .publish_with_transport(
            &PublishRequest {
                draft_id: &draft_linked,
                target_repo: target,
                action: PublishAction::Create,
                existing_issue_number: None,
                approval_id: &appr_l.approval_id,
                now_ts: "2026-11-24T02:02:00Z",
            },
            &mut gh,
        )
        .unwrap();
    assert_eq!(linked_out.outcome, "existing_issue_found");
    assert_eq!(linked_out.issue_number, Some(99));
    assert_eq!(linked_out.external_requests_sent, 0);

    let desk_unknown = RecurrenceProvenance {
        binary_version: "2.11.0".into(),
        binary_sha256: Some("1".repeat(64)),
        kit_version: Some("2.0.0-alpha.1".into()),
        kit_sha256: Some("2".repeat(64)),
        desk_version: Some("0.8.0".into()),
        desk_sha256: Some("3".repeat(64)),
        provenance_verified: true,
        binary_fix_included: Some(true),
        kit_fix_included: Some(true),
        desk_fix_included: None,
        same_contract_violation: true,
    };
    assert_eq!(
        evaluate_reopen(&desk_unknown),
        ReopenDecision::NeedsHumanTriage
    );
    let _ = fs::remove_dir_all(&root);
}
