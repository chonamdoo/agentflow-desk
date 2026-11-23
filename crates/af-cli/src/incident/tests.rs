#![cfg(test)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use super::model::{
    ContractId, DraftStatus, EvidenceSource, IncidentInput, NormalizedReasonCode,
    ObservationPointId, OwnerRepo, Visibility, compute_fingerprint, contains_disallowed_leak,
};
use super::require_outside_scope_with;
use super::store::IncidentStore;
use crate::principal::ScopeClass;

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-incident-test-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn base_input(occ_id: &str) -> IncidentInput {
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
        version: "2.10.29".into(),
        kit_version: Some("2.0.0-alpha.0".into()),
        binary_sha256: Some("a".repeat(64)),
        observed_at: "2026-11-24T01:00:00Z".into(),
        run_alias: Some("run-001".into()),
        legacy_aliases: Vec::new(),
        raw_note_for_sensitivity_check: None,
    }
}

#[test]
fn acceptance_two_runs_one_retransmission_one_unobserved() {
    let root = temp_dir("dedup");
    let store = IncidentStore::from_state_root(&root);

    let mut run1 = base_input("occ-run-1");
    run1.run_alias = Some("run-a".into());
    let r1 = store.submit(&run1).unwrap();
    assert_eq!(r1.outcome, "draft_created");
    assert_eq!(r1.unique_occurrence_count, Some(1));
    assert_eq!(r1.network_requests, 0);

    let mut run2 = base_input("occ-run-2");
    run2.run_alias = Some("run-b".into());
    run2.observed_at = "2026-11-24T01:05:00Z".into();
    let r2 = store.submit(&run2).unwrap();
    assert_eq!(r2.outcome, "draft_updated");
    assert_eq!(r2.draft_id, r1.draft_id);
    assert_eq!(r2.unique_occurrence_count, Some(2));

    let r1_dup = store.submit(&run1).unwrap();
    assert_eq!(r1_dup.outcome, "deduplicated");
    assert!(r1_dup.deduplicated_retransmission);
    assert_eq!(r1_dup.draft_id, r1.draft_id);
    assert_eq!(r1_dup.unique_occurrence_count, Some(2));

    let mut unobs = base_input("occ-unobs-1");
    unobs.source = EvidenceSource::UnobservedGap;
    unobs.reason_code = NormalizedReasonCode::HostUnobserved;
    let ru = store.submit(&unobs).unwrap();
    assert_eq!(ru.outcome, "unobserved_recorded");
    assert!(ru.draft_id.is_none());

    let listed = store.list(false).unwrap();
    assert_eq!(listed["drafts"].as_array().unwrap().len(), 1);
    assert_eq!(listed["drafts"][0]["unique_occurrence_count"], 2);
    assert_eq!(listed["unobserved"].as_array().unwrap().len(), 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn desk_first_observed_reassigned_to_core_across_builds_keeps_same_draft_and_fingerprint() {
    let root = temp_dir("desk-to-core");
    let store = IncidentStore::from_state_root(&root);

    let mut desk_obs = base_input("occ-desk-1");
    desk_obs.source = EvidenceSource::DeskObservation;
    desk_obs.first_observed_repo = OwnerRepo::Desk;
    desk_obs.cli_reproduced = false;
    desk_obs.version = "2.10.29".into();
    desk_obs.observed_at = "2026-11-24T01:00:00Z".into();

    let first = store.submit(&desk_obs).unwrap();
    assert_eq!(first.owner_repo, Some(OwnerRepo::Desk));
    assert_eq!(first.status, Some(DraftStatus::Investigating));

    let mut cli_obs = base_input("occ-cli-2");
    cli_obs.source = EvidenceSource::ContractReproduction;
    cli_obs.first_observed_repo = OwnerRepo::Core;
    cli_obs.cli_reproduced = true;
    cli_obs.version = "2.10.30".into();
    cli_obs.observed_at = "2026-11-24T02:00:00Z".into();

    let second = store.submit(&cli_obs).unwrap();
    assert_eq!(second.draft_id, first.draft_id);
    assert_eq!(second.fingerprint, first.fingerprint);
    assert_eq!(second.owner_repo, Some(OwnerRepo::Core));
    assert_eq!(second.status, Some(DraftStatus::Confirmed));
    assert_eq!(second.unique_occurrence_count, Some(2));

    let draft = store.show(first.draft_id.as_deref().unwrap()).unwrap();
    assert_eq!(draft.versions.len(), 2);
    assert_eq!(draft.versions["2.10.29"].unique_occurrences, 1);
    assert_eq!(draft.versions["2.10.30"].unique_occurrences, 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn desk_only_with_valid_core_snapshot_routes_to_desk_confirmed() {
    let root = temp_dir("desk-only");
    let store = IncidentStore::from_state_root(&root);

    let mut desk_only = base_input("occ-desk-surface-1");
    desk_only.contract_id = ContractId::DeskProjectionParity;
    desk_only.observation_point_id = ObservationPointId::DeskSurfaceParityCheck;
    desk_only.reason_code = NormalizedReasonCode::DeskSurfaceMismatch;
    desk_only.source = EvidenceSource::ConfirmedUserImpact;
    desk_only.first_observed_repo = OwnerRepo::Desk;
    desk_only.cli_reproduced = false;
    desk_only.core_snapshot_valid = true;
    desk_only.desk_only_divergence = true;

    let res = store.submit(&desk_only).unwrap();
    assert_eq!(res.owner_repo, Some(OwnerRepo::Desk));
    assert_eq!(res.status, Some(DraftStatus::Confirmed));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn same_reason_under_different_contracts_separates_and_unclassified_never_auto_merges() {
    let root = temp_dir("contract-sep");
    let store = IncidentStore::from_state_root(&root);

    let mut c1 = base_input("occ-c1");
    c1.contract_id = ContractId::Inv1LedgerIntegrity;
    c1.observation_point_id = ObservationPointId::LedgerReadCheck;
    c1.reason_code = NormalizedReasonCode::IntegrityDamaged;

    let mut c2 = base_input("occ-c2");
    c2.contract_id = ContractId::VerifyJudgeIntegrity;
    c2.observation_point_id = ObservationPointId::LedgerReadCheck;
    c2.reason_code = NormalizedReasonCode::IntegrityDamaged;

    let r1 = store.submit(&c1).unwrap();
    let r2 = store.submit(&c2).unwrap();
    assert_ne!(r1.draft_id, r2.draft_id);
    assert_ne!(r1.fingerprint, r2.fingerprint);

    let mut u1 = base_input("occ-u1");
    u1.contract_id = ContractId::Unclassified;
    u1.observation_point_id = ObservationPointId::UserReportedUnclassified;
    u1.reason_code = NormalizedReasonCode::UserImpact;
    u1.source = EvidenceSource::UserReport;
    u1.cli_reproduced = false;

    let mut u2 = u1.clone();
    u2.occurrence_id = "occ-u2".into();

    let ru1 = store.submit(&u1).unwrap();
    let ru2 = store.submit(&u2).unwrap();
    assert!(ru1.fingerprint.is_none());
    assert!(ru2.fingerprint.is_none());
    assert_ne!(ru1.draft_id, ru2.draft_id);
    assert_eq!(ru1.status, Some(DraftStatus::Unclassified));
    assert_eq!(ru1.unique_occurrence_count, Some(1));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn worker_evidence_and_env_only_never_create_product_defects_and_hook_is_never_approval() {
    let root = temp_dir("eligibility");
    let store = IncidentStore::from_state_root(&root);

    let mut worker = base_input("occ-worker");
    worker.source = EvidenceSource::WorkerEvidence;
    let err = store.submit(&worker).unwrap_err();
    assert_eq!(err.1, 2);

    let mut env_only = base_input("occ-env");
    env_only.source = EvidenceSource::EnvFailure;
    env_only.reason_code = NormalizedReasonCode::EnvUnavailable;
    let re = store.submit(&env_only).unwrap();
    assert_eq!(re.outcome, "env_only_recorded");
    assert!(re.draft_id.is_none());

    let mut hook = base_input("occ-hook");
    hook.source = EvidenceSource::HookObservation;
    hook.cli_reproduced = false;
    let rh = store.submit(&hook).unwrap();
    let draft = store.show(rh.draft_id.as_deref().unwrap()).unwrap();
    assert!(draft.sources.contains(&EvidenceSource::HookObservation));
    assert!(draft.occurrences.iter().all(|o| !o.approved));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn allowlist_blocks_tokens_conversations_paths_filenames_and_routes_sensitive_private() {
    let root = temp_dir("allowlist");
    let store = IncidentStore::from_state_root(&root);

    let mut leaky = base_input("occ-secret-1");
    leaky.raw_note_for_sensitivity_check = Some(
        "user: please check /Users/alice/secret/acme-payroll.csv with ghp_1234567890abcdef1234567890abcdef1234 and sk-secret999".into(),
    );
    let res = store.submit(&leaky).unwrap();
    assert_eq!(res.visibility, Some(Visibility::Private));

    let draft = store.show(res.draft_id.as_deref().unwrap()).unwrap();
    assert!(!contains_disallowed_leak(&draft.body), "{}", draft.body);
    assert!(!draft.body.contains("ghp_"));
    assert!(!draft.body.contains("sk-secret999"));
    assert!(!draft.body.contains("/Users/alice"));
    assert!(!draft.body.contains("acme-payroll.csv"));
    assert!(!draft.body.contains("user:"));
    if let Some(fp) = &draft.fingerprint {
        assert!(!contains_disallowed_leak(fp));
    }

    let shareable_list = store.list(false).unwrap();
    assert_eq!(shareable_list["drafts"].as_array().unwrap().len(), 0);
    assert_eq!(
        shareable_list["private_drafts"].as_array().unwrap().len(),
        0
    );

    let with_private = store.list(true).unwrap();
    assert_eq!(with_private["private_drafts"].as_array().unwrap().len(), 1);

    let mut leaky_alias = base_input("occ-leaky-alias");
    leaky_alias.legacy_aliases = vec![
        "ghp_1234567890abcdef1234567890abcdef1234".into(),
        "/Users/alice/secret.csv".into(),
    ];
    let res_alias = store.submit(&leaky_alias).unwrap();
    assert_eq!(res_alias.visibility, Some(Visibility::Private));
    let alias_draft = store.show(res_alias.draft_id.as_deref().unwrap()).unwrap();
    assert!(alias_draft.aliases.is_empty());
    assert!(!alias_draft.body.contains("ghp_"));
    assert!(!alias_draft.body.contains("secret.csv"));
    assert!(!contains_disallowed_leak(&alias_draft.body));

    assert!(
        store
            .show_scoped(res_alias.draft_id.as_deref().unwrap(), false)
            .is_err()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn private_directory_rejects_world_or_group_permissions_and_now_is_rfc3339() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("perm-hardening");
    let bad_priv = root.join("incidents").join("private");
    fs::create_dir_all(&bad_priv).unwrap();
    fs::set_permissions(&bad_priv, fs::Permissions::from_mode(0o755)).unwrap();

    let store = IncidentStore::from_state_root(&root);
    let err = store.submit(&base_input("occ-perm")).unwrap_err();
    assert_eq!(err.1, 1);
    assert!(err.0.contains("unsafe incident directory permissions"));

    let ts = super::now_rfc3339_utc();
    assert!(
        ts.ends_with('Z') && ts.contains('T') && !ts.starts_with("epoch-"),
        "{ts}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alias_preservation_and_human_merge_split_link_reassign() {
    let root = temp_dir("curation");
    let store = IncidentStore::from_state_root(&root);

    let mut first = base_input("occ-a1");
    first.legacy_aliases = vec!["fp-v0:legacy-alias-1".into()];
    let r1 = store.submit(&first).unwrap();
    let id1 = r1.draft_id.unwrap();

    let mut second = base_input("occ-a2");
    second.contract_id = ContractId::StateTransition;
    second.legacy_aliases = vec!["fp-v0:legacy-alias-1".into()];
    let r2 = store.submit(&second).unwrap();
    assert_eq!(r2.draft_id.as_deref(), Some(id1.as_str()));
    assert_eq!(r2.unique_occurrence_count, Some(2));

    let linked = store.link(&id1, "chonamdoo/agentflow-core#148").unwrap();
    assert_eq!(
        linked.linked_issue.as_deref(),
        Some("chonamdoo/agentflow-core#148")
    );

    let reassigned = store
        .reassign(&id1, OwnerRepo::Desk, Some(DraftStatus::Investigating))
        .unwrap();
    assert_eq!(reassigned.owner_repo, OwnerRepo::Desk);
    assert_eq!(reassigned.status, DraftStatus::Investigating);

    let (kept, split_out) = store.split(&id1, &["occ-a2".into()]).unwrap();
    assert_eq!(kept.unique_occurrence_count, 1);
    assert_eq!(split_out.unique_occurrence_count, 1);
    assert_ne!(kept.draft_id, split_out.draft_id);

    let merged = store.merge(&kept.draft_id, &split_out.draft_id).unwrap();
    assert_eq!(merged.unique_occurrence_count, 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn in_scope_callers_cannot_invoke_incident_write_verbs() {
    for cls in [
        ScopeClass::WorkerLeaf,
        ScopeClass::ControlOrTaskLeaf,
        ScopeClass::RoleScope,
        ScopeClass::StartScope,
        ScopeClass::Error,
    ] {
        let err = require_outside_scope_with("incident report", || (cls, None)).unwrap_err();
        assert_eq!(err.1, 2, "{cls:?}");
    }
    assert!(require_outside_scope_with("incident report", || (ScopeClass::Outside, None)).is_ok());
}

#[test]
fn fingerprint_excludes_repo_build_timestamp_and_free_text() {
    let fp1 = compute_fingerprint(
        ContractId::Inv9RecoveryExit,
        ObservationPointId::RecoveryExitCheck,
        NormalizedReasonCode::StalledRecovery,
    );
    let fp2 = compute_fingerprint(
        ContractId::Inv9RecoveryExit,
        ObservationPointId::RecoveryExitCheck,
        NormalizedReasonCode::StalledRecovery,
    );
    assert_eq!(fp1, fp2);
    assert!(fp1.unwrap().starts_with("fp-v1:"));
    assert!(
        compute_fingerprint(
            ContractId::Unclassified,
            ObservationPointId::UserReportedUnclassified,
            NormalizedReasonCode::UserImpact,
        )
        .is_none()
    );
}

#[test]
fn ingest_diagnostics_separates_stalled_recovery_from_normal_unobserved_and_env() {
    let root = temp_dir("ingest");
    let diag_dir = root.join("diag");
    let run_dir = diag_dir
        .join("runs")
        .join("019352e4-1234-789a-bcde-f0123456789a");
    fs::create_dir_all(&run_dir).unwrap();

    let events = [
        json!({
            "schema": 1,
            "event_seq": 1,
            "ts": "2026-11-24T01:00:00Z",
            "run_alias": "019352e4-1234-789a-bcde-f0123456789a",
            "verdict_category": "observed",
            "reason_code": "state_transition_diagnosed",
            "runtime": {"binary_version": "2.10.29", "binary_sha256": "b".repeat(64)},
            "state_diagnosis": {
                "diagnostic_classification": "replay_consistent_contract_pending",
                "recovery_classification": "stalled_recovery",
                "confirmed_root_cause": "code_defect"
            }
        }),
        json!({
            "schema": 1,
            "event_seq": 2,
            "ts": "2026-11-24T01:01:00Z",
            "run_alias": "019352e4-1234-789a-bcde-f0123456789a",
            "verdict_category": "observed",
            "reason_code": "state_transition_diagnosed",
            "runtime": {"binary_version": "2.10.29", "binary_sha256": "b".repeat(64)},
            "state_diagnosis": {
                "diagnostic_classification": "replay_consistent_contract_satisfied",
                "recovery_classification": "normal_recovery",
                "confirmed_root_cause": "unknown"
            }
        }),
        json!({
            "schema": 1,
            "event_seq": 3,
            "ts": "2026-11-24T01:02:00Z",
            "run_alias": null,
            "verdict_category": "host_unobserved",
            "reason_code": "no_host_activity",
            "runtime": {"binary_version": "2.10.29", "binary_sha256": null}
        }),
        json!({
            "schema": 1,
            "event_seq": 4,
            "ts": "2026-11-24T01:03:00Z",
            "run_alias": "019352e4-1234-789a-bcde-f0123456789a",
            "verdict_category": "observed",
            "reason_code": "state_transition_diagnosed",
            "runtime": {"binary_version": "2.10.29", "binary_sha256": "b".repeat(64)},
            "state_diagnosis": {
                "diagnostic_classification": "env_unavailable",
                "recovery_classification": "not_applicable",
                "confirmed_root_cause": "env_unavailable"
            }
        }),
    ];
    let text = events
        .iter()
        .map(|e| serde_json::to_string(e).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(run_dir.join("events.jsonl"), text).unwrap();

    let store = IncidentStore::from_state_root(&root);
    let s1 = store.ingest_diagnostics(&diag_dir).unwrap();
    assert_eq!(s1.scanned_events, 4);
    assert_eq!(s1.drafted, 1);
    assert_eq!(s1.unobserved, 1);
    assert_eq!(s1.env_only, 1);
    assert_eq!(s1.skipped_normal, 1);
    assert_eq!(s1.network_requests, 0);

    let s2 = store.ingest_diagnostics(&diag_dir).unwrap();
    assert_eq!(s2.drafted, 0);
    assert_eq!(s2.deduplicated, 1);

    let listed = store.list(false).unwrap();
    assert_eq!(listed["drafts"].as_array().unwrap().len(), 1);
    assert_eq!(listed["drafts"][0]["contract_id"], "inv9_recovery_exit");
    assert_eq!(listed["unobserved"].as_array().unwrap().len(), 1);
    assert_eq!(listed["env_only"].as_array().unwrap().len(), 1);
    let _ = fs::remove_dir_all(&root);
}
