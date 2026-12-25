#![forbid(unsafe_code)]

use desk_gpui::scenarios::state_journey_contract::{
    CLIENT_EXECUTION_KIND, GpuiAccessibilityElement, GpuiArtifactCreateParams,
    GpuiCounterexampleArtifact, GpuiCounterexampleShrinker, GpuiCurrentRunProvenance,
    GpuiJourneyActor, GpuiJourneyApprovalAction, GpuiJourneyCommand, GpuiJourneyControlledMutation,
    GpuiJourneyFailure, GpuiJourneyGenerator, GpuiJourneyGuardControl, GpuiJourneyProvider,
    GpuiJourneyRedactor, GpuiJourneyReplayJudge, GpuiJourneyReplayMode, GpuiJourneyReplayVerdict,
    GpuiJourneySideEffects, GpuiJourneySigningKey, GpuiShortcutStep, GpuiWindowSize,
    PARENT_CONTRACT_ISSUE, PLATFORM_ISSUE, STATE_MODEL_CONTRACT_VERSION, SURFACE,
    SYNTHETIC_CONTRACT_CONTAINER, is_sha256_hex, sha256_hex,
};

fn sample_element(label: &str) -> GpuiAccessibilityElement {
    GpuiAccessibilityElement {
        surface: SURFACE.to_owned(),
        container: "gpui-primary-window".to_owned(),
        element_id: "desk-app-root".to_owned(),
        role: "window".to_owned(),
        label: label.to_owned(),
        viewport_w: 1440,
        viewport_h: 900,
        visible: true,
    }
}

fn sample_key() -> GpuiJourneySigningKey {
    GpuiJourneySigningKey::new(
        "gpui-test-key-v2",
        b"super-secret-signing-material-891".to_vec(),
    )
    .expect("valid signing key")
}

fn sample_artifact(
    key: &GpuiJourneySigningKey,
    server_bin_sha: &str,
    mutation: GpuiJourneyControlledMutation,
) -> GpuiCounterexampleArtifact {
    let original = vec![
        GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
            primary_size: GpuiWindowSize {
                width: 1440,
                height: 900,
            },
            open_auxiliary_window: true,
            shortcut: GpuiShortcutStep::FocusBots,
            route_label: "pane:bots:secret-route-891".to_owned(),
        },
        GpuiJourneyCommand::AttemptReadonlyMutation {
            target: "create_bot".to_owned(),
            provider: GpuiJourneyProvider::Claude,
        },
    ];
    let minimal = vec![original[1].clone()];
    let mut effects = GpuiJourneySideEffects::default();
    effects.increment_provider(GpuiJourneyProvider::Claude);
    effects.denied_side_effects = 1;
    let runner_sha = sha256_hex(b"desk-gpui-runner-v1");
    GpuiCounterexampleArtifact::create_signed(
        GpuiArtifactCreateParams {
            seed: 0x891,
            provider: GpuiJourneyProvider::Claude,
            build_id: "gpui-build-1",
            commit_sha: "85475969e",
            server_version: "0.9.1",
            server_bin_sha256: server_bin_sha,
            runner_bin_sha256: &runner_sha,
            controlled_mutation: Some(mutation),
            failure_code: mutation.violation_code(),
            original_commands: &original,
            minimal_commands: &minimal,
            accessibility_elements: &[sample_element("Sensitive User Body 891")],
            side_effects: effects,
        },
        key,
    )
    .expect("create signed artifact")
}

#[test]
fn generator_is_deterministic_and_separates_all_three_providers() {
    for provider in GpuiJourneyProvider::ALL {
        let first = GpuiJourneyGenerator::generate(0x8910, provider, 10);
        let second = GpuiJourneyGenerator::generate(0x8910, provider, 10);
        assert_eq!(first, second);
        assert_eq!(first.len(), 10);
        assert_eq!(
            first.last(),
            Some(&GpuiJourneyCommand::RestartAndVerifyConvergence)
        );
        for cmd in &first {
            assert!(!cmd.kind_tag().is_empty());
            match cmd {
                GpuiJourneyCommand::SendDisconnectAndCancel { provider: p, .. }
                | GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
                    provider: p, ..
                }
                | GpuiJourneyCommand::AttemptReadonlyMutation { provider: p, .. } => {
                    assert_eq!(*p, provider);
                }
                _ => {}
            }
        }
    }
    let claude = GpuiJourneyGenerator::generate(0x8910, GpuiJourneyProvider::Claude, 8);
    let codex = GpuiJourneyGenerator::generate(0x8910, GpuiJourneyProvider::Codex, 8);
    let agy = GpuiJourneyGenerator::generate(0x8910, GpuiJourneyProvider::Agy, 8);
    assert_ne!(claude, codex);
    assert_ne!(codex, agy);
    assert_ne!(claude, agy);
}

#[test]
fn shrinker_reduces_multi_step_controlled_mutation_to_minimal_single_command() {
    let sequence = vec![
        GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
            primary_size: GpuiWindowSize {
                width: 1440,
                height: 900,
            },
            open_auxiliary_window: false,
            shortcut: GpuiShortcutStep::FocusInbox,
            route_label: "pane:confirm".to_owned(),
        },
        GpuiJourneyCommand::AttemptReadonlyMutation {
            target: "patch_settings".to_owned(),
            provider: GpuiJourneyProvider::Codex,
        },
        GpuiJourneyCommand::CompeteApprovalRace {
            request_key: "apr-1".to_owned(),
            first: GpuiJourneyApprovalAction::Approve,
            second: GpuiJourneyApprovalAction::Deny,
        },
        GpuiJourneyCommand::SendDisconnectAndCancel {
            provider: GpuiJourneyProvider::Agy,
            turn_key: "turn-1".to_owned(),
            actor: GpuiJourneyActor::Owner,
        },
        GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
            provider: GpuiJourneyProvider::Claude,
            sequence_key: "seq-1".to_owned(),
        },
        GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
            scope: "mobile:standard".to_owned(),
            attempt_write: true,
        },
    ];

    for mutation in GpuiJourneyControlledMutation::ALL {
        let guard = GpuiJourneyGuardControl::ObserveFault(mutation);
        let result =
            GpuiCounterexampleShrinker::shrink_sync(&sequence, mutation.violation_code(), |cmds| {
                for (idx, cmd) in cmds.iter().enumerate() {
                    let triggered = matches!(
                        (guard, cmd),
                        (
                            GpuiJourneyGuardControl::ObserveFault(
                                GpuiJourneyControlledMutation::C03DelayedChunkRevivesCancelledTurn,
                            ),
                            GpuiJourneyCommand::SendDisconnectAndCancel { .. },
                        ) | (
                            GpuiJourneyGuardControl::ObserveFault(
                                GpuiJourneyControlledMutation::C17ApprovalRaceAcceptsSecondDecision,
                            ),
                            GpuiJourneyCommand::CompeteApprovalRace { .. },
                        ) | (
                            GpuiJourneyGuardControl::ObserveFault(
                                GpuiJourneyControlledMutation::C45ReconnectRegressesCompletedState,
                            ),
                            GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile { .. },
                        ) | (
                            GpuiJourneyGuardControl::ObserveFault(
                                GpuiJourneyControlledMutation::C49RevokedCredentialAccepted,
                            ),
                            GpuiJourneyCommand::RevokeAndAttemptStaleCredential { .. },
                        ) | (
                            GpuiJourneyGuardControl::ObserveFault(
                                GpuiJourneyControlledMutation::C50ReadonlyMutationAccepted,
                            ),
                            GpuiJourneyCommand::AttemptReadonlyMutation { .. },
                        )
                    );
                    if triggered {
                        let side_effects = GpuiJourneySideEffects {
                            denied_side_effects: 1,
                            ..Default::default()
                        };
                        return Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code: mutation.violation_code().to_owned(),
                            detail: format!("observed {}", mutation.wire()),
                            accessibility_elements: vec![sample_element("window")],
                            side_effects,
                        });
                    }
                }
                None
            });
        let failure = result.failure.expect("mutation must fail");
        assert_eq!(failure.failure_code, mutation.violation_code());
        assert_eq!(result.minimal.len(), 1);
        assert!(result.attempts >= 2);
    }
}

#[test]
fn signing_key_redacts_debug_and_artifact_redacts_user_bodies_and_ui_labels() {
    let key = sample_key();
    let debug_str = format!("{key:?}");
    assert!(debug_str.contains("[REDACTED]"));
    assert!(!debug_str.contains("super-secret-signing-material-891"));

    let scrubbed = key.scrub_from_text("leak super-secret-signing-material-891 end");
    assert!(!scrubbed.contains("super-secret-signing-material-891"));
    assert!(scrubbed.contains("[REDACTED]"));

    let short_key_err = GpuiJourneySigningKey::new("k", b"short".to_vec());
    assert!(short_key_err.is_err());
    let bad_id_err = GpuiJourneySigningKey::new("bad id!", b"0123456789abcdef".to_vec());
    assert!(bad_id_err.is_err());

    let server_sha = sha256_hex(b"server-bin-a");
    let artifact = sample_artifact(
        &key,
        &server_sha,
        GpuiJourneyControlledMutation::C50ReadonlyMutationAccepted,
    );
    assert_eq!(artifact.schema_version, STATE_MODEL_CONTRACT_VERSION);
    assert_eq!(artifact.surface, SURFACE);
    assert_eq!(artifact.client_execution_kind, CLIENT_EXECUTION_KIND);
    assert_eq!(artifact.platform_issue, PLATFORM_ISSUE);
    assert_eq!(artifact.parent_contract_issue, PARENT_CONTRACT_ISSUE);
    assert!(artifact.commands_redacted);
    assert!(artifact.surface_ui_evidence_verified);
    assert!(!artifact.client_ui_evidence_complete);
    assert_eq!(
        artifact.pending_platform_issues,
        vec!["#889", "#893", "#895"]
    );

    let serialized = serde_json::to_string(&artifact).expect("serialize artifact");
    assert!(!serialized.contains("secret-route-891"));
    assert!(!serialized.contains("Sensitive User Body 891"));
    assert!(!serialized.contains("super-secret-signing-material-891"));

    let once = GpuiJourneyRedactor::redact_value("turn", "raw-turn-secret");
    let twice = GpuiJourneyRedactor::redact_value("turn", &once);
    assert_eq!(once, twice);
    assert_eq!(
        GpuiJourneyRedactor::redact_scope("mobile:readonly"),
        "mobile:readonly"
    );
    assert!(GpuiJourneyRedactor::redact_scope("custom:secret").starts_with("redacted-scope-"));
}

#[test]
fn replay_judge_enforces_section_45_verdicts_and_exit_codes() {
    let key = sample_key();
    let other_key = GpuiJourneySigningKey::new(
        "gpui-test-key-v2",
        b"different-secret-signing-material-999".to_vec(),
    )
    .expect("other key");
    let server_sha_a = sha256_hex(b"server-bin-a");
    let server_sha_b = sha256_hex(b"server-bin-b");
    let runner_sha_1 = sha256_hex(b"desk-gpui-runner-v1");
    let runner_sha_2 = sha256_hex(b"desk-gpui-runner-v2");
    assert!(is_sha256_hex(&server_sha_a));
    assert!(is_sha256_hex(&server_sha_b));

    let current_run_a = GpuiCurrentRunProvenance::create_signed(
        "85475969e",
        "gpui-build-1",
        &server_sha_a,
        &runner_sha_1,
        &key,
    )
    .expect("sign current run A");
    let current_run_a_new_meta = GpuiCurrentRunProvenance::create_signed(
        "deadbeef1",
        "gpui-build-2",
        &server_sha_a,
        &runner_sha_2,
        &key,
    )
    .expect("sign current run A with changed meta");
    let current_run_b = GpuiCurrentRunProvenance::create_signed(
        "deadbeef2",
        "gpui-build-2",
        &server_sha_b,
        &runner_sha_2,
        &key,
    )
    .expect("sign current run B");

    let artifact = sample_artifact(
        &key,
        &server_sha_a,
        GpuiJourneyControlledMutation::C17ApprovalRaceAcceptsSecondDecision,
    );
    let matching_failure = GpuiJourneyFailure {
        step_index: 0,
        failure_code: GpuiJourneyControlledMutation::C17ApprovalRaceAcceptsSecondDecision
            .violation_code()
            .to_owned(),
        detail: "reproduced".to_owned(),
        accessibility_elements: vec![sample_element("ok")],
        side_effects: GpuiJourneySideEffects::default(),
    };
    let different_failure = GpuiJourneyFailure {
        step_index: 0,
        failure_code: GpuiJourneyControlledMutation::C49RevokedCredentialAccepted
            .violation_code()
            .to_owned(),
        detail: "different".to_owned(),
        accessibility_elements: vec![sample_element("ok")],
        side_effects: GpuiJourneySideEffects::default(),
    };

    let reproduced = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_a,
        Some(&matching_failure),
        GpuiJourneyReplayMode::SameBuildOnly,
        Some(&key),
        false,
    );
    assert_eq!(reproduced, GpuiJourneyReplayVerdict::Reproduced);
    assert_eq!(reproduced.exit_code(), 1);

    let different = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_a,
        Some(&different_failure),
        GpuiJourneyReplayMode::SameBuildOnly,
        Some(&key),
        false,
    );
    assert_eq!(different, GpuiJourneyReplayVerdict::DifferentFailure);
    assert_eq!(different.exit_code(), 3);

    let flaky_same_binary = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_a_new_meta,
        None,
        GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
        Some(&key),
        true,
    );
    assert_eq!(flaky_same_binary, GpuiJourneyReplayVerdict::FlakyPass);
    assert_eq!(flaky_same_binary.exit_code(), 4);

    let flaky_single_cross_build = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_b,
        None,
        GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
        Some(&key),
        false,
    );
    assert_eq!(
        flaky_single_cross_build,
        GpuiJourneyReplayVerdict::FlakyPass
    );
    assert_eq!(flaky_single_cross_build.exit_code(), 4);

    let fixed = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_b,
        None,
        GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
        Some(&key),
        true,
    );
    assert_eq!(fixed, GpuiJourneyReplayVerdict::FixedPass);
    assert_eq!(fixed.exit_code(), 0);

    let same_build_mismatch = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_b,
        None,
        GpuiJourneyReplayMode::SameBuildOnly,
        Some(&key),
        true,
    );
    assert_eq!(same_build_mismatch, GpuiJourneyReplayVerdict::HarnessError);
    assert_eq!(same_build_mismatch.exit_code(), 2);

    let untrusted = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_a,
        Some(&matching_failure),
        GpuiJourneyReplayMode::SameBuildOnly,
        None,
        false,
    );
    assert_eq!(untrusted, GpuiJourneyReplayVerdict::UntrustedLocal);
    assert_eq!(untrusted.exit_code(), 6);

    let wrong_key = GpuiJourneyReplayJudge::judge(
        &artifact,
        &current_run_a,
        Some(&matching_failure),
        GpuiJourneyReplayMode::SameBuildOnly,
        Some(&other_key),
        false,
    );
    assert_eq!(wrong_key, GpuiJourneyReplayVerdict::SignatureRejected);
    assert_eq!(wrong_key.exit_code(), 5);

    let mut tampered = artifact.clone();
    tampered.build_id = "tampered-build".to_owned();
    let tampered_verdict = GpuiJourneyReplayJudge::judge(
        &tampered,
        &current_run_a,
        Some(&matching_failure),
        GpuiJourneyReplayMode::SameBuildOnly,
        Some(&key),
        false,
    );
    assert_eq!(
        tampered_verdict,
        GpuiJourneyReplayVerdict::SignatureRejected
    );
    assert_eq!(tampered_verdict.exit_code(), 5);

    let mut tampered_current_run = current_run_b.clone();
    tampered_current_run.server_bin_sha256 = sha256_hex(b"tampered-server");
    let tampered_cur_verdict = GpuiJourneyReplayJudge::judge(
        &artifact,
        &tampered_current_run,
        None,
        GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
        Some(&key),
        true,
    );
    assert_eq!(
        tampered_cur_verdict,
        GpuiJourneyReplayVerdict::SignatureRejected
    );
    assert_eq!(tampered_cur_verdict.exit_code(), 5);

    let mut missing_mac_current_run = current_run_b.clone();
    missing_mac_current_run.run_mac = None;
    assert_eq!(
        GpuiJourneyReplayJudge::judge(
            &artifact,
            &missing_mac_current_run,
            None,
            GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
            Some(&key),
            true,
        ),
        GpuiJourneyReplayVerdict::SignatureRejected
    );

    let wrong_key_current_run = GpuiCurrentRunProvenance::create_signed(
        "deadbeef2",
        "gpui-build-2",
        &server_sha_b,
        &runner_sha_2,
        &other_key,
    )
    .expect("sign current run with wrong key");
    assert_eq!(
        GpuiJourneyReplayJudge::judge(
            &artifact,
            &wrong_key_current_run,
            None,
            GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
            Some(&key),
            true,
        ),
        GpuiJourneyReplayVerdict::SignatureRejected
    );

    let mut mcp_current_run = current_run_b.clone();
    mcp_current_run.authority = "exploration_mcp".to_owned();
    assert_eq!(
        GpuiJourneyReplayJudge::judge(
            &artifact,
            &mcp_current_run,
            None,
            GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
            Some(&key),
            true,
        ),
        GpuiJourneyReplayVerdict::SignatureRejected
    );

    let mut v1_artifact = artifact.clone();
    v1_artifact.schema_version = 1;
    let v1_verdict = GpuiJourneyReplayJudge::judge(
        &v1_artifact,
        &current_run_b,
        None,
        GpuiJourneyReplayMode::AllowCrossBuildFixVerification,
        Some(&key),
        true,
    );
    assert_eq!(v1_verdict, GpuiJourneyReplayVerdict::HarnessError);
    assert_eq!(v1_verdict.exit_code(), 2);

    let mut synthetic_el = sample_element("synthetic");
    synthetic_el.container = SYNTHETIC_CONTRACT_CONTAINER.to_owned();
    let runner_sha = sha256_hex(b"runner");
    let synthetic_artifact = GpuiCounterexampleArtifact::create_signed(
        GpuiArtifactCreateParams {
            seed: 1,
            provider: GpuiJourneyProvider::Claude,
            build_id: "b1",
            commit_sha: "abc",
            server_version: "0.9.1",
            server_bin_sha256: &server_sha_a,
            runner_bin_sha256: &runner_sha,
            controlled_mutation: None,
            failure_code: "FAIL",
            original_commands: &[GpuiJourneyCommand::RestartAndVerifyConvergence],
            minimal_commands: &[GpuiJourneyCommand::RestartAndVerifyConvergence],
            accessibility_elements: &[synthetic_el],
            side_effects: GpuiJourneySideEffects::default(),
        },
        &key,
    )
    .expect("create synthetic artifact");
    assert!(!synthetic_artifact.surface_ui_evidence_verified);
    let synthetic_verdict = GpuiJourneyReplayJudge::judge(
        &synthetic_artifact,
        &current_run_a,
        Some(&matching_failure),
        GpuiJourneyReplayMode::SameBuildOnly,
        Some(&key),
        false,
    );
    assert_eq!(synthetic_verdict, GpuiJourneyReplayVerdict::HarnessError);
    assert_eq!(synthetic_verdict.exit_code(), 2);
}
