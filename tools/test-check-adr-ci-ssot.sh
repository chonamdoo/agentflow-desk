#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
CI_SCRIPT="$REPO_ROOT/tools/check-adr-ci.sh"

if [ ! -f "$CI_SCRIPT" ]; then
  echo "FAIL: missing $CI_SCRIPT" >&2
  exit 1
fi

RAW_TMP_BASE="${TMPDIR:-/tmp}"
TMP_DIR="$(CDPATH= cd -- "$(mktemp -d "${RAW_TMP_BASE%/}/af-check-adr-ci-ssot.XXXXXX")" && pwd -P)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT
mkdir "$TMP_DIR/tmpdir"
export TMPDIR="$TMP_DIR/tmpdir"

shells=(bash)
if ! [ "$(command -v bash)" -ef /bin/bash ]; then
  shells+=(/bin/bash)
fi

echo "==> [1/4] Declarative SSOT parity & live repo target check"
for shell_bin in "${shells[@]}"; do
  SSOT_OUT="$("$shell_bin" "$CI_SCRIPT" --print-ssot)"
  EXPECTED_SSOT=$(cat <<'EOF'
SSOT_TOTAL_STAGES=12
STAGE|1|af_adr_lint|run_stage_1|af-adr-lint Rust self-test suite|server-rs/Cargo.toml:af-adr-lint
STAGE|2|adr_diff_lint|run_stage_2|ADR diff + manifest lint|tools/lint-diff.sh
STAGE|3|rustfmt_changed|run_stage_3|rustfmt --edition 2024 --check on changed .rs files|rustfmt
STAGE|4|clippy_server_rs|run_stage_4|cargo clippy (server-rs workspace)|server-rs/Cargo.toml:--workspace
STAGE|5|clippy_desk_protocol|run_stage_5|cargo clippy (desk-protocol)|experiments/desk-gpui/Cargo.toml:desk-protocol
STAGE|6|gate_g1|run_stage_6|Gate G1: Rust release sizes, Rust < Bun/Node bench, and server budgets|server-rs/Cargo.toml:af-desk-server+af-desk-tools+af-journey-runner
STAGE|7|repo_guards|run_stage_7|Rust repo guards|tools/lint-diff.sh
STAGE|8|provider_conformance|run_stage_8|provider conformance + bot permission e2e suites|server-rs/Cargo.toml:af-desk-server::provider_conformance+agy_ro_failclosed_e2e+agy_review_home_e2e+agy_multi_login_e2e+bot_resume_reseed_e2e+bot_compaction_source_e2e+bot_write_scope_e2e+af_delegation_and_room_reply_target_e2e+af_delegation_completion_seal+fix_rust_sessions_audit+mcp_codemode_contract_e2e+pm_swarm_home_routing_e2e+pm_swarm_mcp_e2e+pm_work_tasks_e2e+room_skill_mcp_e2e+agy_pm_sandbox_e2e+dc3_grounding_wiring_e2e+dc4_session_turn_origin+project_agent_ci_env_e2e+dc4_decision_metrics_e2e+conversation_recall_cr1_e2e+mobile_project_scope_e2e+policy_shadow_e2e+policy_stop_enforce_e2e+policy_provider_model_enforce_e2e+policy_api_e2e+policy_autonomy_enforce_e2e+policy_reject_and_protected_path_e2e+session_git_permissions_e2e+qa_lease_evidence_session_approver_e2e+oncall_repro_class_b_off_claim_e2e+qa_node_report_evidence_real_node_e2e+af_projection_recovery_e2e+projection_hot_journal_e2e+response_style_redelivery_e2e+turn_error_retryable_e2e+chat_text_delivery_e2e+setup_status_auth_invalidation_e2e+mcp_filesystem_risk_tier_e2e+git_dir_isolation+git_status_provider_dirs_e2e+af_op_permissions_e2e+pr_merge_permissions_e2e+af_start_model_selection+af_cli_dynamic_capabilities_e2e+usage_af_run_breakdown_e2e+provider_cli_update_e2e+claude_multi_login_e2e+cli_auto_update_e2e+multi_account_session_retention_e2e+c51_todo_subagent_lifecycle+fork_started_by_contract_e2e+bot_upload_redesign_e2e+starter_issues_e2e+c37_usage_unknown_vs_zero_e2e+aborted_run_token_usage_e2e+session_role_policy_e2e+session_delete_e2e+provider_contract_n02_e2e+provider_contract_execution_e2e+room_n02_policy_order_e2e+direct_api_binding_gate_e2e+c48_project_agents_hooks_compaction_e2e+lsp_manager_ls1_e2e+lsp_manager_ls2_e2e+lsp_manager_ls3_e2e+lsp_manager_ls4_e2e+lsp_swarm_advisory_ls8_e2e+incidents_c36_e2e+bot_dashboard_n01_e2e+routine_boundaries_n03_e2e+c53_swarm_parallel_retry_e2e+review_quota_db_adapter+project_materials_e2e+review_entitlement_race+review_round_parallel_merge_gate+lsp_manager_ls7_e2e+personal_connector_read+personal_oauth_lifecycle+personal_gmail_read+personal_workflow_read+personal_chat_read+personal_calendar_availability+personal_management+personal_slack_read+personal_imap_read+personal_browser_read+personal_browser_handoff+personal_device_query+personal_action_approval+personal_calendar_create+personal_reply_send+personal_host_recovery+personal_assistant_e2e+personal_assist_e2e+personal_assist_release_e2e+bot_delete_resend_e2e+codex_multi_login_e2e+provider_headroom_e2e+cache_prefix_hygiene+decision_card_hostile_fixtures+ui_design_skill_e2e::creating_a_plan_closes_repro_requests+resolve_bot_turn_permission+resolved_permission_for_bot_turn+classify_bot_cwd+classify_executed_cwd+repo_cwd+turn_failover_history+ensure_provider_supports_permission+bot_workspace_write+decision_grounding+session_genui+file_line_check+owner_input+decision_metrics+conversation_grounding+prompt_compaction+routes_batch3::room_summary::tests::+room_runner::tests::summary_+room_runner::tests::shared_transcript_drops_pre_summary+room_runner::tests::repeated_compaction+policy_shadow+classify_cli_turn_error_auth_fixtures+parses_logged_out_claude_2_1_345+routes_personal_assist::tests::+worktree_identity+worktree_retirement+worktree_removal+retire_by_identity+every_registered_provider_declares_guardable_dirs_and_credential_env_vars+every_provider_settings_dir_is_protected_and_lookalikes_stay_allowed+every_provider_settings_dir_is_hidden_and_lookalikes_stay_visible+skill_probe_child_keeps_plain_env_and_drops_every_provider_credential+session_isolation_denies_every_other_provider_settings_dir_but_not_its_own+default_policy_refuses_a_turn_without_other_provider_dirs+external_mcp_env_cannot_redirect_any_provider_profile_dir+hard_deny_blocks_every_provider_credential_file_only+protected_scope_blocks_every_registered_provider_settings_dir_under_home+providers::tests::chat_text::+headless_worker_receives_the_first_input+legacy_subagent_pass_sends_chat_text_as_written+role_scope_wrap_keeps_the_turn_input+claude_prompt_is_delivered_once_by_stdin
STAGE|9|af_arch_lint|run_stage_9|af-arch-lint architecture boundary & meta-policy gate|server-rs/Cargo.toml:af-arch-lint,.agent-flow/arch-rules.toml
STAGE|10|desk_tools_and_zero_python|run_stage_10|af-desk-tools offline deterministic self-tests, contract parity, model drift & zero-python gate|git:zero-python,server-rs/Cargo.toml:af-desk-tools+af-journey-runner+af-policy+af-protocol+af-desk-db+af-vault+af-tamper-verdict+af-arch-lint+af-desk-server+af-review-gate+af-factory-core+af-redact+af-skills-sync+af-factory-eval+af-shadow-verifier+af-skill-bundle+af-skills-mcp+af-qa-node,server-rs/Cargo.toml:af-journey-runner::j09_fake_cost+journey_l1_core+journey_l1_sandbox,server-rs/Cargo.toml:af-desk-server::account_failover_bot_e2e+account_failover_session_e2e+af_abort_target+af_review_q2_e2e+agent_config_unified_api+agy_model_discovery+agy_usage_probe+artifact_security+automations_engine_g05_g59_e2e+automations_starter_templates_upcoming_e2e+batch1_reads+batch2_control_crud+batch3_sessions_bots+batch4_realtime_cutover+bot_approvals_g10_e2e+bot_browser_switch_e2e+bot_tool_approval_execute_e2e+bot_channel_owner_only+bot_genui_g66_e2e+bot_message_phase_e2e+bot_runner_mcp_4axis+bot_runtime_4axis_routes+bot_skill_health_api+bot_skills_g4_e2e+bot_skills_g67_e2e+bot_subagents_e2e+bot_templates_g15_e2e+bot_workflows_g11_g39_e2e+bots_backup_onboarding_e2e+bots_fail_closed+bots_library_integrity+browser_core_w14+browser_live_e2e+capability_contract+channel_pairings_security+channels_connectors_p3_e2e+channels_ops_tickets_inbound_g32_e2e+claude_session_isolation+login_dirs_read_deny_e2e+codebase_gardener_bot_e2e+codeden_678_685_http+codeden_679_provider_disable+codeden_684_project_config_http+completion_checks_e2e+combo_e2e_matrix+dark_factory_integration+decision_evidence_e2e+deep_drill_bot_e2e+derived_sessions_e2e+desk_doctor_cli+desk_ux_reliability_wave_b+everyday_think_sessions+external_mcp_installs_e2e+factory_admit_issue_key+factory_followups_set_type_e2e+factory_loop_e2e+fix_rust_agy_codex_audit+fix_rust_effort_validation+gap_closure_integration+github_cli_g34_g35_e2e+history_paging+host_boot_hold_and_adopt+host_cli+idle_compaction_e2e+leader_ro_pm_e2e+market_research_skill_e2e+mcp_endpoint_spec+mcp_p1_runtime_and_diff_e2e+mcp_png_boundary+mcp_security_p0+mobile_auth_surface+mobile_bot_chat_tailscale_e2e+mobile_pair_e2e+mobile_parity_e2e+mobile_qa_contract+model_switch_and_realtime_fixes+no_comment_policy_e2e+pm_session_perf_and_display+proc_profiles_hardening+progress_heartbeats_e2e+project_add_diagnostic+project_brief_mcp_e2e+project_settings_clone_e2e+projects_create_contract_e2e+provider_account_probe_e2e+publish_credential+qa_arm_b_synthetic_verdicts+qa_browser_cdp+qa_build_binding_regression+qa_commit_sha_and_artifact_g4+qa_evidence_strict_contract+qa_mobile_local_e2e+qa_node_lease_and_room_dedup+qa_node_security_and_artifacts+qa_summary_e2e+runtime_reliability_hardening+schedule_calendar+security_fs_cors_repairing+self_improvement_api+session_chat_runner+session_tool_approval_e2e+settings_g48_e2e+settings_g49_e2e+setup_onboarding_api+skills_auto_loader_e2e+slash_commands_g54_e2e+smalls_parity_e2e+ssh_attach_security+stream_drain_resilience+tailscale_desired+tailscale_serve_pairing+usage_initiator_kind_journey_e2e+usage_ledger_e2e+user_regression_cases+vault_crypto_opt_a+voice_g55_e2e+w7c_tier1_e2e+w8_ux_2b_e2e+wave0_integration+work_items_compaction_e2e+workbench_git_ahead_behind_and_turns+workbench_git_write_lease,experiments/desk-gpui/Cargo.toml:desk-protocol::property_client+bots_protocol+cloud_remote_qa+decision_card_hostile_fixtures+genui_protocol+health_studio_protocol+protocol_integration+protocol_unit+realtime_sync_regressions,app:vitest@codeden/web+@codeden/contracts,app/apps/web/e2e/property-marketplace.journey.ts,app/apps/web/e2e/bots-c55-memory-live.spec.ts,app/apps/web/src/generated/contracts,design/tokens/spacing.json,design/tokens/colors.json,design/tokens/primitives.json,design/model/Cargo.toml:check_model_drift
STAGE|11|release_wiring_ratchet|run_stage_11|Release wiring & audit ratchet (G1/G3/G5 --release) + desk-protocol real-server e2e|server-rs/Cargo.toml:af-desk-server::g1_wiring_gate+af-desk-tools,experiments/desk-gpui/Cargo.toml:desk-protocol::lib+bots_write_scope_real_server_e2e+setup_broken_real_server_e2e+provider_cli_update_real_server_e2e+c22_subagent_projection+personal_management_real_server+connectors_real_server_journey+github_sdk_real_server_e2e+project_add_real_server_e2e+routine_dry_run_server_e2e+think_session_real_server_e2e
STAGE|12|journeys_and_redlist|run_stage_12|Journeys (report-only) & red-list --expect-fail gate|server-rs/Cargo.toml:af-journey-runner+af-desk-server,tests/journeys,tests/journeys-redlist
EXPLICIT_STAGE|pinned-af|server-rs/Cargo.toml:af-desk-server::pinned_af_capability_contract
TEST|server-rs/Cargo.toml|af-adr-lint|flags:
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+provider_conformance+--test+agy_ro_failclosed_e2e+--test+agy_review_home_e2e+--test+agy_multi_login_e2e+--test+bot_resume_reseed_e2e+--test+bot_compaction_source_e2e+--test+bot_write_scope_e2e+--test+af_delegation_and_room_reply_target_e2e+--test+af_delegation_completion_seal+--test+fix_rust_sessions_audit+--test+mcp_codemode_contract_e2e+--test+pm_swarm_home_routing_e2e+--test+pm_swarm_mcp_e2e+--test+pm_work_tasks_e2e+--test+room_skill_mcp_e2e+--test+agy_pm_sandbox_e2e+--test+dc3_grounding_wiring_e2e+--test+dc4_session_turn_origin+--test+project_agent_ci_env_e2e+--test+dc4_decision_metrics_e2e+--test+conversation_recall_cr1_e2e+--test+mobile_project_scope_e2e+--test+policy_shadow_e2e+--test+policy_stop_enforce_e2e+--test+policy_provider_model_enforce_e2e+--test+policy_api_e2e+--test+policy_autonomy_enforce_e2e+--test+policy_reject_and_protected_path_e2e+--test+session_git_permissions_e2e+--test+qa_lease_evidence_session_approver_e2e+--test+oncall_repro_class_b_off_claim_e2e+--test+qa_node_report_evidence_real_node_e2e+--test+af_projection_recovery_e2e+--test+projection_hot_journal_e2e+--test+response_style_redelivery_e2e+--test+turn_error_retryable_e2e+--test+chat_text_delivery_e2e+--test+setup_status_auth_invalidation_e2e+--test+mcp_filesystem_risk_tier_e2e+--test+git_dir_isolation+--test+git_status_provider_dirs_e2e+--test+af_op_permissions_e2e+--test+pr_merge_permissions_e2e+--test+af_start_model_selection+--test+af_cli_dynamic_capabilities_e2e+--test+usage_af_run_breakdown_e2e+--test+provider_cli_update_e2e+--test+claude_multi_login_e2e+--test+cli_auto_update_e2e+--test+multi_account_session_retention_e2e+--test+c51_todo_subagent_lifecycle+--test+fork_started_by_contract_e2e+--test+bot_upload_redesign_e2e+--test+starter_issues_e2e+--test+c37_usage_unknown_vs_zero_e2e+--test+aborted_run_token_usage_e2e+--test+session_role_policy_e2e+--test+session_delete_e2e+--test+provider_contract_n02_e2e+--test+provider_contract_execution_e2e+--test+room_n02_policy_order_e2e+--test+direct_api_binding_gate_e2e+--test+c48_project_agents_hooks_compaction_e2e+--test+lsp_manager_ls1_e2e+--test+lsp_manager_ls2_e2e+--test+lsp_manager_ls3_e2e+--test+lsp_manager_ls4_e2e+--test+lsp_swarm_advisory_ls8_e2e+--test+incidents_c36_e2e+--test+bot_dashboard_n01_e2e+--test+routine_boundaries_n03_e2e+--test+c53_swarm_parallel_retry_e2e+--test+review_quota_db_adapter+--test+project_materials_e2e+--test+review_entitlement_race+--test+review_round_parallel_merge_gate+--test+lsp_manager_ls7_e2e+--test+personal_connector_read+--test+personal_oauth_lifecycle+--test+personal_gmail_read+--test+personal_workflow_read+--test+personal_chat_read+--test+personal_calendar_availability+--test+personal_management+--test+personal_slack_read+--test+personal_imap_read+--test+personal_browser_read+--test+personal_browser_handoff+--test+personal_device_query+--test+personal_action_approval+--test+personal_calendar_create+--test+personal_reply_send+--test+personal_host_recovery+--test+personal_assistant_e2e+--test+personal_assist_e2e+--test+personal_assist_release_e2e+--test+bot_delete_resend_e2e+--test+codex_multi_login_e2e+--test+provider_headroom_e2e+--test+cache_prefix_hygiene+--test+decision_card_hostile_fixtures+--test+ui_design_skill_e2e
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--lib+--+creating_a_plan_closes_repro_requests+resolve_bot_turn_permission+resolved_permission_for_bot_turn+classify_bot_cwd+classify_executed_cwd+repo_cwd+turn_failover_history+ensure_provider_supports_permission+bot_workspace_write+decision_grounding+session_genui+file_line_check+owner_input+decision_metrics+conversation_grounding+prompt_compaction+routes_batch3::room_summary::tests::+room_runner::tests::summary_+room_runner::tests::shared_transcript_drops_pre_summary+room_runner::tests::repeated_compaction+policy_shadow+classify_cli_turn_error_auth_fixtures+parses_logged_out_claude_2_1_345+routes_personal_assist::tests::+worktree_identity+worktree_retirement+worktree_removal+retire_by_identity+every_registered_provider_declares_guardable_dirs_and_credential_env_vars+every_provider_settings_dir_is_protected_and_lookalikes_stay_allowed+every_provider_settings_dir_is_hidden_and_lookalikes_stay_visible+skill_probe_child_keeps_plain_env_and_drops_every_provider_credential+session_isolation_denies_every_other_provider_settings_dir_but_not_its_own+default_policy_refuses_a_turn_without_other_provider_dirs+external_mcp_env_cannot_redirect_any_provider_profile_dir+hard_deny_blocks_every_provider_credential_file_only+protected_scope_blocks_every_registered_provider_settings_dir_under_home+providers::tests::chat_text::+headless_worker_receives_the_first_input+legacy_subagent_pass_sends_chat_text_as_written+role_scope_wrap_keeps_the_turn_input+claude_prompt_is_delivered_once_by_stdin
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--features+synthetic-provider+--test+fourth_provider_e2e
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+pinned_af_capability_contract
TEST|server-rs/Cargo.toml|af-desk-tools|flags:
TEST|server-rs/Cargo.toml|af-journey-runner|flags:--lib+--bins
TEST|server-rs/Cargo.toml|af-policy|flags:
TEST|server-rs/Cargo.toml|af-protocol|flags:
TEST|server-rs/Cargo.toml|af-desk-db|flags:--lib+--test+pm_swarm_db+--test+post_merge_watch_db+--test+af_delegate_tool_gate+--test+project_brief_read+--test+dc4_conversation_refs+--test+provider_allowlist_seed+--test+property_storage+--test+direct_api_harness_binding+--test+bot_answer_source+--test+qa_oncall_repro_db+--test+qa_cancel_ack_db+--test+provider_account_key_generation+--test+qa_report_evidence_db+--test+qa_oncall_repro_followups_db+--test+direct_api_owner_only_chat+--test+session_work_key_conflicts+--test+bot_genui_db+--test+bot_home_skills+--test+bot_message_phase+--test+bot_policy_decide+--test+bot_resume_reseed+--test+bot_runtime_4axis+--test+bot_skill_health+--test+bot_templates_db+--test+bot_turn_context+--test+channel_pairings_db+--test+codeden_678_685+--test+completion_checks_db+--test+db_batch2_writes+--test+db_batch3_sessions_bots+--test+db_migrations_and_reads+--test+desk_retention+--test+doctor_probe+--test+factory_schema+--test+global_search_pagination+--test+migrations_location+--test+no_comment_policy_db+--test+project_agent_ci_env_db+--test+project_config_684+--test+qa_lease_and_room_db+--test+qa_summary_skills_p0+--test+self_improvement_redaction+--test+tool_guardrails_and_computer_scope+--test+usage_cache_metrics+--test+usage_initiator_kind+--test+idle_compaction
TEST|server-rs/Cargo.toml|af-vault|flags:--test+keychain_file+--test+vault_opt_a
TEST|server-rs/Cargo.toml|af-tamper-verdict|flags:
TEST|server-rs/Cargo.toml|af-arch-lint|flags:--test+execution_sites_policy_matrix+--test+agy_terms_rules_matrix+--test+arch_lint+--test+routing_boundary+--test+rust_module_graph_adapter+--test+secret_prefix_ssot_matrix
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+room_runner_e2e+--test+room_summary_e2e+--test+triangulation_e2e+--test+qa_codemode_mcp_e2e+--test+property_suite+--test+provider_account_api_key+--bin+desk-doctor
TEST|server-rs/Cargo.toml|af-review-gate|flags:--lib+--bin+af-review-gate+--test+attribute+--test+calibrate+--test+shadow_and_breaker+--test+eval_b8+--test+golden_set+--test+metrics_breaker+--test+review_gate+--test+tier_eligibility
TEST|server-rs/Cargo.toml|af-factory-core|flags:--test+checks_limits_and_metrics+--test+regression+--test+state_machine_and_plan
TEST|server-rs/Cargo.toml|af-redact|flags:--lib+--test+corpus+--test+png_corpus
TEST|server-rs/Cargo.toml|af-skills-sync|flags:--lib+--test+list_pages+--test+sync_identity+--test+sync_matrix
TEST|server-rs/Cargo.toml|af-factory-eval|flags:--lib
TEST|server-rs/Cargo.toml|af-shadow-verifier|flags:--lib+--bin+af-shadow-verifier
TEST|server-rs/Cargo.toml|af-skill-bundle|flags:--lib+--test+auto_resolve_and_verify+--test+publish_gate+--test+signing+--test+skill_bundle+--test+store
TEST|server-rs/Cargo.toml|af-skills-mcp|flags:--test+auto_search_and_verify+--test+catalog_overlap+--test+local_http+--test+native_sep2640+--test+skills_mcp+--test+store
TEST|server-rs/Cargo.toml|af-qa-node|flags:--test+qa_node_cli_e2e
TEST|server-rs/Cargo.toml|af-journey-runner|flags:--test+j09_fake_cost+--test+journey_l1_core+--test+journey_l1_sandbox
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+account_failover_bot_e2e+--test+account_failover_session_e2e+--test+af_abort_target+--test+af_review_q2_e2e+--test+agent_config_unified_api+--test+agy_model_discovery+--test+agy_usage_probe+--test+artifact_security+--test+automations_engine_g05_g59_e2e+--test+automations_starter_templates_upcoming_e2e+--test+batch1_reads+--test+batch2_control_crud+--test+batch3_sessions_bots+--test+batch4_realtime_cutover+--test+bot_approvals_g10_e2e+--test+bot_browser_switch_e2e+--test+bot_tool_approval_execute_e2e+--test+bot_channel_owner_only+--test+bot_genui_g66_e2e+--test+bot_message_phase_e2e+--test+bot_runner_mcp_4axis+--test+bot_runtime_4axis_routes+--test+bot_skill_health_api+--test+bot_skills_g4_e2e+--test+bot_skills_g67_e2e+--test+bot_subagents_e2e+--test+bot_templates_g15_e2e+--test+bot_workflows_g11_g39_e2e+--test+bots_backup_onboarding_e2e+--test+bots_fail_closed+--test+bots_library_integrity+--test+browser_core_w14+--test+browser_live_e2e+--test+capability_contract+--test+channel_pairings_security+--test+channels_connectors_p3_e2e+--test+channels_ops_tickets_inbound_g32_e2e+--test+claude_session_isolation+--test+login_dirs_read_deny_e2e+--test+codebase_gardener_bot_e2e+--test+codeden_678_685_http+--test+codeden_679_provider_disable+--test+codeden_684_project_config_http+--test+completion_checks_e2e+--test+combo_e2e_matrix+--test+dark_factory_integration+--test+decision_evidence_e2e+--test+deep_drill_bot_e2e+--test+derived_sessions_e2e+--test+desk_doctor_cli+--test+desk_ux_reliability_wave_b+--test+everyday_think_sessions+--test+external_mcp_installs_e2e+--test+factory_admit_issue_key+--test+factory_followups_set_type_e2e+--test+factory_loop_e2e+--test+fix_rust_agy_codex_audit+--test+fix_rust_effort_validation+--test+gap_closure_integration+--test+github_cli_g34_g35_e2e+--test+history_paging+--test+host_boot_hold_and_adopt+--test+host_cli+--test+idle_compaction_e2e+--test+leader_ro_pm_e2e+--test+market_research_skill_e2e+--test+mcp_endpoint_spec+--test+mcp_p1_runtime_and_diff_e2e+--test+mcp_png_boundary+--test+mcp_security_p0+--test+mobile_auth_surface+--test+mobile_bot_chat_tailscale_e2e+--test+mobile_pair_e2e+--test+mobile_parity_e2e+--test+mobile_qa_contract+--test+model_switch_and_realtime_fixes+--test+no_comment_policy_e2e+--test+pm_session_perf_and_display+--test+proc_profiles_hardening+--test+progress_heartbeats_e2e+--test+project_add_diagnostic+--test+project_brief_mcp_e2e+--test+project_settings_clone_e2e+--test+projects_create_contract_e2e+--test+provider_account_probe_e2e+--test+publish_credential+--test+qa_arm_b_synthetic_verdicts+--test+qa_browser_cdp+--test+qa_build_binding_regression+--test+qa_commit_sha_and_artifact_g4+--test+qa_evidence_strict_contract+--test+qa_mobile_local_e2e+--test+qa_node_lease_and_room_dedup+--test+qa_node_security_and_artifacts+--test+qa_summary_e2e+--test+runtime_reliability_hardening+--test+schedule_calendar+--test+security_fs_cors_repairing+--test+self_improvement_api+--test+session_chat_runner+--test+session_tool_approval_e2e+--test+settings_g48_e2e+--test+settings_g49_e2e+--test+setup_onboarding_api+--test+skills_auto_loader_e2e+--test+slash_commands_g54_e2e+--test+smalls_parity_e2e+--test+ssh_attach_security+--test+stream_drain_resilience+--test+tailscale_desired+--test+tailscale_serve_pairing+--test+usage_initiator_kind_journey_e2e+--test+usage_ledger_e2e+--test+user_regression_cases+--test+vault_crypto_opt_a+--test+voice_g55_e2e+--test+w7c_tier1_e2e+--test+w8_ux_2b_e2e+--test+wave0_integration+--test+work_items_compaction_e2e+--test+workbench_git_ahead_behind_and_turns+--test+workbench_git_write_lease
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--test+property_client
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--test+bots_protocol+--test+cloud_remote_qa+--test+decision_card_hostile_fixtures+--test+genui_protocol+--test+health_studio_protocol+--test+protocol_integration+--test+protocol_unit+--test+realtime_sync_regressions
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+g1_wiring_gate
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--lib+--test+bots_write_scope_real_server_e2e+--test+setup_broken_real_server_e2e+--test+provider_cli_update_real_server_e2e+--test+c22_subagent_projection+--test+personal_management_real_server+--test+connectors_real_server_journey+--test+github_sdk_real_server_e2e+--test+project_add_real_server_e2e+--test+routine_dry_run_server_e2e+--test+think_session_real_server_e2e
EOF
)
  if [ "$SSOT_OUT" != "$EXPECTED_SSOT" ]; then
    echo "FAIL ($shell_bin): --print-ssot parity mismatch" >&2
    echo "--- expected ---" >&2
    printf '%s\n' "$EXPECTED_SSOT" >&2
    echo "--- actual ---" >&2
    printf '%s\n' "$SSOT_OUT" >&2
    exit 1
  fi
done

STAGE8_TARGET_SUMMARY="$(printf '%s\n' "$EXPECTED_SSOT" | awk -F'|' '$1 == "STAGE" && $2 == "8" { split($6, parts, "::"); print parts[2] }')"
if [ -z "$STAGE8_TARGET_SUMMARY" ]; then
  echo "FAIL: could not extract Stage 8 server test targets from EXPECTED_SSOT" >&2
  exit 1
fi
IFS='+' read -r -a STAGE8_SERVER_TEST_TARGETS <<< "$STAGE8_TARGET_SUMMARY"
if [ "${#STAGE8_SERVER_TEST_TARGETS[@]}" -eq 0 ]; then
  echo "FAIL: extracted empty Stage 8 server test target list" >&2
  exit 1
fi
for t in "${STAGE8_SERVER_TEST_TARGETS[@]}"; do
  case "$t" in
    ""|*[!A-Za-z0-9_]*)
      echo "FAIL: invalid Stage 8 server test target: $t" >&2
      exit 1
      ;;
  esac
done

for req_file in \
  "server-rs/Cargo.toml" \
  "experiments/desk-gpui/Cargo.toml" \
  "tools/lint-diff.sh" \
  "design/tokens/spacing.json" \
  "design/tokens/colors.json" \
  "design/tokens/primitives.json" \
  ".agent-flow/arch-rules.toml"; do
  if [ ! -f "$REPO_ROOT/$req_file" ]; then
    echo "FAIL: live repo missing declared target file: $req_file" >&2
    exit 1
  fi
done

if [ ! -d "$REPO_ROOT/app/apps/web/src/generated/contracts" ]; then
  echo "FAIL: live repo missing declared directory: app/apps/web/src/generated/contracts" >&2
  exit 1
fi

if ! grep -q -- '--check-repo-guards --repo-guards-base' "$CI_SCRIPT"; then
  echo "FAIL: check-adr-ci.sh missing --check-repo-guards --repo-guards-base" >&2
  exit 1
fi

if ! grep -q -- '--check-pending-zero' "$CI_SCRIPT"; then
  echo "FAIL: check-adr-ci.sh missing --check-pending-zero in Stage 2" >&2
  exit 1
fi
if ! grep -q -- '--check-dead-writes' "$CI_SCRIPT"; then
  echo "FAIL: check-adr-ci.sh missing --check-dead-writes in Stage 2" >&2
  exit 1
fi

if ! command -v node >/dev/null 2>&1; then
  echo "FAIL: node is required for live cargo metadata SSOT parity check" >&2
  exit 1
fi

SERVER_META="$(cargo metadata --no-deps --locked --format-version 1 --manifest-path "$REPO_ROOT/server-rs/Cargo.toml")"
GPUI_META="$(cargo metadata --no-deps --locked --format-version 1 --manifest-path "$REPO_ROOT/experiments/desk-gpui/Cargo.toml")"
printf '%s\n' "$SERVER_META" > "$TMP_DIR/server-meta.json"
MODEL_META="$(cargo metadata --no-deps --locked --format-version 1 --manifest-path "$REPO_ROOT/design/model/Cargo.toml")"
printf '%s\n' "$GPUI_META" > "$TMP_DIR/gpui-meta.json"
printf '%s\n' "$MODEL_META" > "$TMP_DIR/model-meta.json"

printf '%s\n' "$SSOT_OUT" > "$TMP_DIR/ssot-out.txt"
node -e '
  const fs = require("node:fs");
  const serverMeta = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
  const gpuiMeta = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
  const modelMeta = JSON.parse(fs.readFileSync(process.argv[3], "utf8"));
  const ssotLines = fs.readFileSync(process.argv[4], "utf8").split("\n").filter(Boolean);

  const metaByManifest = new Map([
    ["server-rs/Cargo.toml", serverMeta],
    ["experiments/desk-gpui/Cargo.toml", gpuiMeta],
    ["design/model/Cargo.toml", modelMeta],
  ]);

  const hasPkg = (meta, name) => meta.packages.some((p) => p.name === name);
  const hasTarget = (meta, pkgName, targetName, kind) => {
    const pkg = meta.packages.find((p) => p.name === pkgName);
    if (!pkg) return false;
    return pkg.targets.some((t) => t.name === targetName && t.kind.includes(kind));
  };

  const failures = [];
  let checkedTargets = 0;
  for (const line of ssotLines) {
    if (!line.startsWith("TEST|")) continue;
    const [, manifest, pkg, rawFlags] = line.split("|");
    const meta = metaByManifest.get(manifest);
    if (!meta) {
      failures.push(`unknown manifest in TEST line: ${manifest}`);
      continue;
    }
    if (!hasPkg(meta, pkg)) {
      failures.push(`${manifest} missing package ${pkg}`);
      continue;
    }
    const flags = (rawFlags || "").replace(/^flags:/, "").split("+").filter(Boolean);
    for (let i = 0; i < flags.length; i++) {
      if (flags[i] === "--") break;
      if (flags[i] === "--test" || flags[i] === "--bin") {
        const kind = flags[i] === "--test" ? "test" : "bin";
        const name = flags[i + 1];
        checkedTargets++;
        if (!name || !hasTarget(meta, pkg, name, kind)) {
          failures.push(`${pkg}::${name} (${kind}) missing from ${manifest}`);
        }
        i++;
      }
    }
  }
  for (const [meta, pkg, bin] of [
    [serverMeta, "af-desk-tools", "af-desk-tools"],
    [serverMeta, "af-arch-lint", "af-arch-lint"],
    [modelMeta, "af-design-model", "check_model_drift"],
  ]) {
    if (!hasTarget(meta, pkg, bin, "bin")) {
      failures.push(`${pkg}::${bin} (bin) missing`);
    }
  }
  if (checkedTargets < 100) {
    failures.push(`expected >= 100 declared cargo test/bin targets, saw ${checkedTargets}`);
  }
  if (failures.length > 0) {
    for (const msg of failures) console.error("FAIL: " + msg);
    process.exit(1);
  }
' "$TMP_DIR/server-meta.json" "$TMP_DIR/gpui-meta.json" "$TMP_DIR/model-meta.json" "$TMP_DIR/ssot-out.txt"

DEV_PYTHON_FILES=(
  deploy/vm/afdesk-release.py
  deploy/vm/test-release.py
  native/computer-use-macos/IntegrationTests/background_button.py
  native/computer-use-macos/IntegrationTests/replay_background.py
  tools/dev-check.py
  tools/generate-bot-profiles.py
  tools/reclaim-merged.py
  tools/run-android-shell-approvals-v9.py
  tools/test-dev-check.py
  tools/test-reclaim-merged.py
)

build_sandbox() {
  local box="$1"
  local dev_py
  rm -rf "$box"
  mkdir -p \
    "$box/deploy/vm" \
    "$box/native/computer-use-macos/IntegrationTests" \
    "$box/tools" \
    "$box/bin" \
    "$box/src" \
    "$box/server-rs/target/release" \
    "$box/.agent-flow" \
    "$box/app/apps/web/src/generated/contracts" \
    "$box/tests/journeys/smoke" \
    "$box/tests/journeys/regression" \
    "$box/tests/journeys-redlist"

  cp "$CI_SCRIPT" "$box/tools/check-adr-ci.sh"
  : > "$box/tracked-py.txt"
  for dev_py in "${DEV_PYTHON_FILES[@]}"; do
    : > "$box/$dev_py"
    printf '%s\n' "$dev_py" >> "$box/tracked-py.txt"
  done
  printf '// sample\n' > "$box/src/sample.rs"
  printf '# rules\n' > "$box/.agent-flow/arch-rules.toml"
  printf '{}\n' > "$box/tests/journeys/smoke/s01.journey.json"
  printf '{}\n' > "$box/tests/journeys/regression/x01.journey.json"
  printf '{}\n' > "$box/tests/journeys/TEMPLATE.journey.json"
  printf '{}\n' > "$box/tests/journeys-redlist/x01.journey.json"

  cat > "$box/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
set -eu
log="${MOCK_LOG:?}"
is_repo_guards=0
for arg in "$@"; do
  if [ "$arg" = "--check-repo-guards" ]; then
    is_repo_guards=1
    break
  fi
done
if [ "$is_repo_guards" -eq 1 ]; then
  echo "lint-diff-stage7:$*" >> "$log"
  if [ "${MOCK_FAIL_STAGE:-}" = "7_guards" ]; then
    exit 42
  fi
else
  echo "lint-diff-stage2:$*" >> "$log"
  if [ "${MOCK_FAIL_STAGE:-}" = "2" ]; then
    exit 42
  fi
fi
exit 0
EOF

  printf '#!/bin/sh\nexit 0\n' > "$box/server-rs/target/release/af-desk-server"
  chmod +x "$box/server-rs/target/release/af-desk-server"

  cat > "$box/server-rs/target/release/af-journey-runner" <<'EOF'
#!/bin/sh
set -eu
echo "journey-runner:$*" >> "${MOCK_LOG:?}"
case " $* " in
  *" --expect-fail "*)
    if [ "${MOCK_FAIL_STAGE:-}" = "12_redlist_pass" ]; then
      echo "ERROR: unexpected pass: mock" >&2
      exit 1
    fi
    if [ "${MOCK_FAIL_STAGE:-}" = "12_redlist_harness" ]; then
      echo "ERROR: harness error: mock" >&2
      exit 2
    fi
    echo "still red (expected): mock"
    exit 0
    ;;
  *)
    case " $* " in
      *" tests/journeys/regression/"*)
        if [ "${MOCK_FAIL_STAGE:-}" = "12_regression" ]; then
          echo "ERROR: mock regression journey failure" >&2
          exit 1
        fi
        ;;
      *)
        if [ "${MOCK_FAIL_STAGE:-}" = "12_journey" ]; then
          echo "ERROR: mock journey failure" >&2
          exit 1
        fi
        ;;
    esac
    echo '{"t0":"pass"}'
    exit 0
    ;;
esac
EOF
  chmod +x "$box/server-rs/target/release/af-journey-runner"

  cat > "$box/server-rs/target/release/af-desk-tools" <<'EOF'
#!/bin/sh
set -eu
echo "gate:$*" >> "${MOCK_LOG:?}"
if [ "${MOCK_FAIL_STAGE:-}" = "6" ]; then
  exit 42
fi
exit 0
EOF

  {
    printf '#!/bin/sh\nset -eu\nSTAGE8_MOCK_TARGETS="%s"\n' "${STAGE8_SERVER_TEST_TARGETS[*]}"
    cat <<'EOF'
log="${MOCK_LOG:?}"
cmd="$1"
case " $* " in
  " test "*" -p af-desk-server --features test-support "*) ;;
  " test "*" -p af-desk-server "*)
    echo "mock cargo: af-desk-server tests need --features test-support" >&2
    exit 101
    ;;
esac
echo "cargo:$*" >> "$log"
if [ -n "${AF_DESK_SERVER_BIN:-}" ]; then
  echo "env:AF_DESK_SERVER_BIN=$AF_DESK_SERVER_BIN" >> "$log"
fi
if [ -n "${AFDESK_SERVER_BIN:-}" ]; then
  echo "env:AFDESK_SERVER_BIN=$AFDESK_SERVER_BIN" >> "$log"
fi
case "$cmd" in
  build)
    case " $* " in
      *" --bin af-desk-server "*)
        [ "${MOCK_FAIL_STAGE:-}" != "10_server_build" ] || exit 42
        manifest_dir=$(dirname "$4")
        mkdir -p "$manifest_dir/target/debug"
        printf '#!/bin/sh\nexit 0\n' > "$manifest_dir/target/debug/af-desk-server"
        chmod +x "$manifest_dir/target/debug/af-desk-server"
        ;;
    esac
    exit 0
    ;;
  test)
    case " $* " in
      *" --test pinned_af_capability_contract "*)
        [ "${MOCK_FAIL_STAGE:-}" != "pinned-af" ] || exit 42
        ;;
      *" --list "*)
        [ "${MOCK_FAIL_STAGE:-}" = "8_empty_list" ] || echo "mock::listed_test: test"
        exit 0
        ;;
    esac
    for mock_target in $STAGE8_MOCK_TARGETS; do
      case " $* " in
        *" --test $mock_target "*)
          [ "${MOCK_FAIL_STAGE:-}" = "8_$mock_target" ] && exit 42
          ;;
      esac
    done
    case " $* " in
      *" -p af-adr-lint "*)
        [ "${MOCK_FAIL_STAGE:-}" = "1" ] && exit 42
        ;;
      *" -p af-desk-server --features test-support --lib "*)
        [ "${MOCK_FAIL_STAGE:-}" = "8_lib" ] && exit 42
        ;;
      *" --test fourth_provider_e2e "*)
        [ "${MOCK_FAIL_STAGE:-}" = "8_fourth_provider" ] && exit 42
        ;;
      *" -p desk-protocol --lib --test bots_write_scope_real_server_e2e "*)
        [ "${MOCK_FAIL_STAGE:-}" = "11_e2e" ] && exit 42
        ;;
      *" -p af-policy "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_policy" ] && exit 42
        ;;
      *" -p af-protocol "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_protocol" ] && exit 42
        ;;
      *" -p af-desk-db "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_desk_db" ] && exit 42
        ;;
      *" -p af-vault "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_vault" ] && exit 42
        ;;
      *" -p af-tamper-verdict "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_tamper" ] && exit 42
        ;;
      *" --test g1_wiring_gate "*)
        [ "${MOCK_FAIL_STAGE:-}" = "11_g1" ] && exit 42
        ;;
      *" -p af-desk-tools "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_desk_tools" ] && exit 42
        ;;
      *" -p af-journey-runner --test j09_fake_cost "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_journey_e2e" ] && exit 42
        ;;
      *" -p af-desk-server --features test-support "*" --test agent_config_unified_api "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_server_isolated_e2e" ] && exit 42
        ;;
      *" -p af-journey-runner "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_journey" ] && exit 42
        ;;
      *" -p af-qa-node "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_qa_node" ] && exit 42
        ;;
      *" -p af-arch-lint "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_arch_lint" ] && exit 42
        ;;
      *" -p af-review-gate "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_review_gate" ] && exit 42
        ;;
      *" -p af-factory-core "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_factory_core" ] && exit 42
        ;;
      *" -p af-redact "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_redact" ] && exit 42
        ;;
      *" -p af-skills-sync "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_skills_sync" ] && exit 42
        ;;
      *" -p af-factory-eval "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_factory_eval" ] && exit 42
        ;;
      *" -p af-shadow-verifier "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_shadow_verifier" ] && exit 42
        ;;
      *" -p af-skill-bundle "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_skill_bundle" ] && exit 42
        ;;
      *" -p af-skills-mcp "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_skills_mcp" ] && exit 42
        ;;
      *" -p desk-protocol --test bots_protocol "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_desk_protocol_unit" ] && exit 42
        ;;
    esac
    exit 0
    ;;
  clippy)
    case " $* " in
      *"/server-rs/Cargo.toml "*)
        [ "${MOCK_FAIL_STAGE:-}" = "4" ] && exit 42
        ;;
      *" -p desk-protocol "*)
        [ "${MOCK_FAIL_STAGE:-}" = "5" ] && exit 42
        ;;
    esac
    exit 0
    ;;
  run)
    case " $* " in
      *" -p af-arch-lint "*)
        [ "${MOCK_FAIL_STAGE:-}" = "9" ] && exit 42
        ;;
      *" gen-ts-contracts "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10" ] && exit 42
        ;;
      *" gen-spacing-tokens "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_spacing" ] && exit 42
        ;;
      *" gen-design-tokens "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_design_tokens" ] && exit 42
        ;;
      *" contract-parity-gate "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_parity" ] && exit 42
        ;;
      *" completion-report "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_completion_report" ] && exit 42
        ;;
      *" --bin af-feature-map-check "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_feature_map" ] && exit 42
        ;;
      *" --bin check_model_drift "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_drift" ] && exit 42
        ;;
      *" settings-effect-gate "*)
        [ "${MOCK_FAIL_STAGE:-}" = "11_g3" ] && exit 42
        ;;
      *" release-audit-gate "*)
        [ "${MOCK_FAIL_STAGE:-}" = "11_g5" ] && exit 42
        ;;
    esac
    exit 0
    ;;
esac
exit 0
EOF
  } > "$box/bin/cargo"

  cat > "$box/bin/rustfmt" <<'EOF'
#!/bin/sh
set -eu
echo "rustfmt:$*" >> "${MOCK_LOG:?}"
if [ "${MOCK_FAIL_STAGE:-}" = "3" ]; then
  echo "Diff in sample.rs at line 1:"
  exit 1
fi
exit 0
EOF

  cat > "$box/bin/node" <<'EOF'
#!/bin/sh
set -eu
echo "node:$*" >> "${MOCK_LOG:?}"
exit 0
EOF

  cat > "$box/bin/pnpm" <<'EOF'
#!/bin/sh
echo "pnpm:$*" >> "${MOCK_LOG:?}"
case " $* " in
  *" exec vitest "*) [ "${MOCK_FAIL_STAGE:-}" != "10_web_unit" ] || exit 42 ;;
  *" run build "*) [ "${MOCK_FAIL_STAGE:-}" != "10_web_build" ] || exit 42 ;;
  *" exec playwright install "*) [ "${MOCK_FAIL_STAGE:-}" != "10_web_browser" ] || exit 42 ;;
  *" exec playwright test "*)
    [ -x "${AFDESK_SERVER_BIN:?}" ] || exit 43
    [ "${MOCK_FAIL_STAGE:-}" != "10_web_e2e" ] || exit 42
    ;;
  *" exec tsx "*)
    [ -x "${AFDESK_SERVER_BIN:?}" ] || exit 43
    [ "${MOCK_FAIL_STAGE:-}" != "10_web_journey" ] || exit 42
    ;;
esac
exit 0
EOF

  cat > "$box/bin/bun" <<'EOF'
#!/bin/sh
exit 0
EOF

  cat > "$box/bin/git" <<'EOF'
#!/bin/sh
set -eu
echo "git:$*" >> "${MOCK_LOG:?}"
for a in "$@"; do
  case "$a" in
    merge-base)
      echo "deadbeef"
      exit 0
      ;;
    diff)
      if [ -n "${MOCK_CHANGED_FILES:-}" ]; then
        printf '%s\n' "$MOCK_CHANGED_FILES"
      else
        echo "src/sample.rs"
      fi
      exit 0
      ;;
    grep)
      exit "${MOCK_GREP_RC:-0}"
      ;;
    rev-parse)
      [ "${MOCK_FAIL_STAGE:-}" = "9_badref" ] && exit 1
      exit 0
      ;;
    status)
      if [ "${MOCK_GIT_STATUS_FAIL:-0}" = "1" ]; then
        echo "fatal: not a git repository" >&2
        exit 128
      fi
      if [ "${MOCK_DIRTY_TREE:-0}" = "1" ]; then
        echo " M docs/qa/desk-feature-map.md"
      fi
      exit 0
      ;;
    ls-files)
      case " $* " in
        *" *.py "*)
          cat "$(dirname "$0")/../tracked-py.txt"
          if [ "${MOCK_FAIL_STAGE:-}" = "10_py" ]; then
            echo "tools/rogue.py"
          fi
          exit 0
          ;;
        *" --others "*)
          if [ "${MOCK_FAIL_STAGE:-}" = "10_untracked" ]; then
            echo "app/apps/web/src/generated/contracts/extra.ts"
          fi
          exit 0
          ;;
      esac
      exit 0
      ;;
  esac
done
exit 0
EOF

  chmod +x \
    "$box/tools/check-adr-ci.sh" \
    "$box/tools/lint-diff.sh" \
    "$box/server-rs/target/release/af-desk-tools" \
    "$box/bin/cargo" \
    "$box/bin/rustfmt" \
    "$box/bin/node" \
    "$box/bin/pnpm" \
    "$box/bin/bun" \
    "$box/bin/git"
}

echo "==> [2/4] Full 12-stage mocked positive execution"
POS_BOX="$TMP_DIR/pos"
build_sandbox "$POS_BOX"
for shell_bin in "${shells[@]}"; do
  POS_LOG="$TMP_DIR/pos.log"
  : > "$POS_LOG"

  POS_OUT="$(
    PATH="$POS_BOX/bin:/usr/bin:/bin" \
    CI=true \
    MOCK_LOG="$POS_LOG" \
    env -u CARGO_TARGET_DIR \
    "$shell_bin" "$POS_BOX/tools/check-adr-ci.sh" --base main
  )"

  if grep -q pinned_af_capability_contract "$POS_LOG"; then
    echo "FAIL ($shell_bin): default stages invoked the pinned host binary test" >&2
    exit 1
  fi
  PINNED_LOG="$TMP_DIR/pinned.log"
  : > "$PINNED_LOG"
  PATH="$POS_BOX/bin:/usr/bin:/bin" MOCK_LOG="$PINNED_LOG" "$shell_bin" "$POS_BOX/tools/check-adr-ci.sh" --stage pinned-af
  grep -Fxq "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test pinned_af_capability_contract" "$PINNED_LOG"

  for s in 1 2 3 4 5 6 7 8 9 10 11 12; do
    case "$POS_OUT" in
      *"[stage ${s}/12]"*) ;;
      *)
        echo "FAIL ($shell_bin): positive run missing [stage ${s}/12]" >&2
        printf '%s\n' "$POS_OUT" >&2
        exit 1
        ;;
    esac
  done

  case "$POS_OUT" in
    *"check-adr-ci.sh: all 12 stages passed"*) ;;
    *)
      echo "FAIL ($shell_bin): positive run missing final pass banner" >&2
      printf '%s\n' "$POS_OUT" >&2
      exit 1
      ;;
  esac

  for expected_call in \
    "cargo:test --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-adr-lint" \
    "lint-diff-stage2:--base main --check-manifests --check-design-tokens --check-pending-zero --check-dead-writes --dead-write-mode ratchet" \
    "rustfmt:--edition 2024 --check" \
    "cargo:clippy --manifest-path $POS_BOX/server-rs/Cargo.toml --workspace --tests --features af-desk-server/test-support -- -D warnings" \
    "cargo:clippy --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --tests -- -D warnings" \
    "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server -p af-desk-tools -p af-journey-runner --release" \
    "gate:size-speed-gate --repo-root $POS_BOX --server-target-dir $POS_BOX/server-rs/target --strict" \
    "lint-diff-stage7:--repo-root $POS_BOX --check-repo-guards --repo-guards-base main" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- resolve_bot_turn_permission --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- resolved_permission_for_bot_turn --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- classify_bot_cwd --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- classify_executed_cwd --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- repo_cwd --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- turn_failover_history --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- ensure_provider_supports_permission --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- bot_workspace_write --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- worktree_identity --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- worktree_retirement --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- worktree_removal --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- retire_by_identity --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- every_registered_provider_declares_guardable_dirs_and_credential_env_vars --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- every_provider_settings_dir_is_protected_and_lookalikes_stay_allowed --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- every_provider_settings_dir_is_hidden_and_lookalikes_stay_visible --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- skill_probe_child_keeps_plain_env_and_drops_every_provider_credential --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- session_isolation_denies_every_other_provider_settings_dir_but_not_its_own --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- default_policy_refuses_a_turn_without_other_provider_dirs --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- external_mcp_env_cannot_redirect_any_provider_profile_dir --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- hard_deny_blocks_every_provider_credential_file_only --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- protected_scope_blocks_every_registered_provider_settings_dir_under_home --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- providers::tests::chat_text:: --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- headless_worker_receives_the_first_input --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- legacy_subagent_pass_sends_chat_text_as_written --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- role_scope_wrap_keeps_the_turn_input --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- claude_prompt_is_delivered_once_by_stdin --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test provider_conformance --test agy_ro_failclosed_e2e --test agy_review_home_e2e --test agy_multi_login_e2e --test bot_resume_reseed_e2e --test bot_compaction_source_e2e --test bot_write_scope_e2e --test af_delegation_and_room_reply_target_e2e --test af_delegation_completion_seal --test fix_rust_sessions_audit --test mcp_codemode_contract_e2e --test pm_swarm_home_routing_e2e --test pm_swarm_mcp_e2e --test pm_work_tasks_e2e --test room_skill_mcp_e2e --test agy_pm_sandbox_e2e --test dc3_grounding_wiring_e2e --test dc4_session_turn_origin --test project_agent_ci_env_e2e --test dc4_decision_metrics_e2e --test conversation_recall_cr1_e2e --test mobile_project_scope_e2e --test policy_shadow_e2e --test policy_stop_enforce_e2e --test policy_provider_model_enforce_e2e --test policy_api_e2e --test policy_autonomy_enforce_e2e --test policy_reject_and_protected_path_e2e --test session_git_permissions_e2e --test qa_lease_evidence_session_approver_e2e --test oncall_repro_class_b_off_claim_e2e --test qa_node_report_evidence_real_node_e2e --test af_projection_recovery_e2e --test projection_hot_journal_e2e --test response_style_redelivery_e2e --test turn_error_retryable_e2e --test chat_text_delivery_e2e --test setup_status_auth_invalidation_e2e --test mcp_filesystem_risk_tier_e2e --test git_dir_isolation --test git_status_provider_dirs_e2e --test af_op_permissions_e2e --test pr_merge_permissions_e2e --test af_start_model_selection --test af_cli_dynamic_capabilities_e2e --test usage_af_run_breakdown_e2e --test provider_cli_update_e2e --test claude_multi_login_e2e --test cli_auto_update_e2e --test multi_account_session_retention_e2e --test c51_todo_subagent_lifecycle --test fork_started_by_contract_e2e --test bot_upload_redesign_e2e --test starter_issues_e2e --test c37_usage_unknown_vs_zero_e2e --test aborted_run_token_usage_e2e --test session_role_policy_e2e --test session_delete_e2e --test provider_contract_n02_e2e --test provider_contract_execution_e2e --test room_n02_policy_order_e2e --test direct_api_binding_gate_e2e --test c48_project_agents_hooks_compaction_e2e --test lsp_manager_ls1_e2e --test lsp_manager_ls2_e2e --test lsp_manager_ls3_e2e --test lsp_manager_ls4_e2e --test lsp_swarm_advisory_ls8_e2e --test incidents_c36_e2e --test bot_dashboard_n01_e2e --test routine_boundaries_n03_e2e --test c53_swarm_parallel_retry_e2e --test review_quota_db_adapter --test project_materials_e2e --test review_entitlement_race --test review_round_parallel_merge_gate --test lsp_manager_ls7_e2e --test personal_connector_read --test personal_oauth_lifecycle --test personal_gmail_read --test personal_workflow_read --test personal_chat_read --test personal_calendar_availability --test personal_management --test personal_slack_read --test personal_imap_read --test personal_browser_read --test personal_browser_handoff --test personal_device_query --test personal_action_approval --test personal_calendar_create --test personal_reply_send --test personal_host_recovery --test personal_assistant_e2e --test personal_assist_e2e --test personal_assist_release_e2e --test bot_delete_resend_e2e --test codex_multi_login_e2e --test provider_headroom_e2e --test cache_prefix_hygiene --test decision_card_hostile_fixtures --test ui_design_skill_e2e" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- creating_a_plan_closes_repro_requests resolve_bot_turn_permission resolved_permission_for_bot_turn classify_bot_cwd classify_executed_cwd repo_cwd turn_failover_history ensure_provider_supports_permission bot_workspace_write decision_grounding session_genui file_line_check owner_input decision_metrics conversation_grounding prompt_compaction routes_batch3::room_summary::tests:: room_runner::tests::summary_ room_runner::tests::shared_transcript_drops_pre_summary room_runner::tests::repeated_compaction policy_shadow classify_cli_turn_error_auth_fixtures parses_logged_out_claude_2_1_345 routes_personal_assist::tests:: worktree_identity worktree_retirement worktree_removal retire_by_identity every_registered_provider_declares_guardable_dirs_and_credential_env_vars every_provider_settings_dir_is_protected_and_lookalikes_stay_allowed every_provider_settings_dir_is_hidden_and_lookalikes_stay_visible skill_probe_child_keeps_plain_env_and_drops_every_provider_credential session_isolation_denies_every_other_provider_settings_dir_but_not_its_own default_policy_refuses_a_turn_without_other_provider_dirs external_mcp_env_cannot_redirect_any_provider_profile_dir hard_deny_blocks_every_provider_credential_file_only protected_scope_blocks_every_registered_provider_settings_dir_under_home providers::tests::chat_text:: headless_worker_receives_the_first_input legacy_subagent_pass_sends_chat_text_as_written role_scope_wrap_keeps_the_turn_input claude_prompt_is_delivered_once_by_stdin" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --features synthetic-provider --test fourth_provider_e2e" \
    "cargo:run --quiet --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-arch-lint --bin af-arch-lint -- check --repo-root $POS_BOX --config $POS_BOX/.agent-flow/arch-rules.toml --base main" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-journey-runner --lib --bins" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-policy" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-protocol" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-db --lib --test pm_swarm_db --test post_merge_watch_db --test af_delegate_tool_gate --test project_brief_read --test dc4_conversation_refs --test provider_allowlist_seed --test property_storage --test direct_api_harness_binding --test bot_answer_source --test qa_oncall_repro_db --test qa_cancel_ack_db --test provider_account_key_generation --test qa_report_evidence_db --test qa_oncall_repro_followups_db --test direct_api_owner_only_chat --test session_work_key_conflicts --test bot_genui_db --test bot_home_skills --test bot_message_phase --test bot_policy_decide --test bot_resume_reseed --test bot_runtime_4axis --test bot_skill_health --test bot_templates_db --test bot_turn_context --test channel_pairings_db --test codeden_678_685 --test completion_checks_db --test db_batch2_writes --test db_batch3_sessions_bots --test db_migrations_and_reads --test desk_retention --test doctor_probe --test factory_schema --test global_search_pagination --test migrations_location --test no_comment_policy_db --test project_agent_ci_env_db --test project_config_684 --test qa_lease_and_room_db --test qa_summary_skills_p0 --test self_improvement_redaction --test tool_guardrails_and_computer_scope --test usage_cache_metrics --test usage_initiator_kind --test idle_compaction" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-vault --test keychain_file --test vault_opt_a" \
    "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --bin af-desk-server" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-journey-runner --test j09_fake_cost --test journey_l1_core --test journey_l1_sandbox" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test account_failover_bot_e2e --test account_failover_session_e2e --test af_abort_target --test af_review_q2_e2e --test agent_config_unified_api --test agy_model_discovery --test agy_usage_probe --test artifact_security --test automations_engine_g05_g59_e2e --test automations_starter_templates_upcoming_e2e --test batch1_reads --test batch2_control_crud --test batch3_sessions_bots --test batch4_realtime_cutover --test bot_approvals_g10_e2e --test bot_browser_switch_e2e --test bot_tool_approval_execute_e2e --test bot_channel_owner_only --test bot_genui_g66_e2e --test bot_message_phase_e2e --test bot_runner_mcp_4axis --test bot_runtime_4axis_routes --test bot_skill_health_api --test bot_skills_g4_e2e --test bot_skills_g67_e2e --test bot_subagents_e2e --test bot_templates_g15_e2e --test bot_workflows_g11_g39_e2e --test bots_backup_onboarding_e2e --test bots_fail_closed --test bots_library_integrity --test browser_core_w14 --test browser_live_e2e --test capability_contract --test channel_pairings_security --test channels_connectors_p3_e2e --test channels_ops_tickets_inbound_g32_e2e --test claude_session_isolation --test login_dirs_read_deny_e2e --test codebase_gardener_bot_e2e --test codeden_678_685_http --test codeden_679_provider_disable --test codeden_684_project_config_http --test completion_checks_e2e --test combo_e2e_matrix --test dark_factory_integration --test decision_evidence_e2e --test deep_drill_bot_e2e --test derived_sessions_e2e --test desk_doctor_cli --test desk_ux_reliability_wave_b --test everyday_think_sessions --test external_mcp_installs_e2e --test factory_admit_issue_key --test factory_followups_set_type_e2e --test factory_loop_e2e --test fix_rust_agy_codex_audit --test fix_rust_effort_validation --test gap_closure_integration --test github_cli_g34_g35_e2e --test history_paging --test host_boot_hold_and_adopt --test host_cli --test idle_compaction_e2e --test leader_ro_pm_e2e --test market_research_skill_e2e --test mcp_endpoint_spec --test mcp_p1_runtime_and_diff_e2e --test mcp_png_boundary --test mcp_security_p0 --test mobile_auth_surface --test mobile_bot_chat_tailscale_e2e --test mobile_pair_e2e --test mobile_parity_e2e --test mobile_qa_contract --test model_switch_and_realtime_fixes --test no_comment_policy_e2e --test pm_session_perf_and_display --test proc_profiles_hardening --test progress_heartbeats_e2e --test project_add_diagnostic --test project_brief_mcp_e2e --test project_settings_clone_e2e --test projects_create_contract_e2e --test provider_account_probe_e2e --test publish_credential --test qa_arm_b_synthetic_verdicts --test qa_browser_cdp --test qa_build_binding_regression --test qa_commit_sha_and_artifact_g4 --test qa_evidence_strict_contract --test qa_mobile_local_e2e --test qa_node_lease_and_room_dedup --test qa_node_security_and_artifacts --test qa_summary_e2e --test runtime_reliability_hardening --test schedule_calendar --test security_fs_cors_repairing --test self_improvement_api --test session_chat_runner --test session_tool_approval_e2e --test settings_g48_e2e --test settings_g49_e2e --test setup_onboarding_api --test skills_auto_loader_e2e --test slash_commands_g54_e2e --test smalls_parity_e2e --test ssh_attach_security --test stream_drain_resilience --test tailscale_desired --test tailscale_serve_pairing --test usage_initiator_kind_journey_e2e --test usage_ledger_e2e --test user_regression_cases --test vault_crypto_opt_a --test voice_g55_e2e --test w7c_tier1_e2e --test w8_ux_2b_e2e --test wave0_integration --test work_items_compaction_e2e --test workbench_git_ahead_behind_and_turns --test workbench_git_write_lease" \
    "cargo:test --locked --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --test property_client" \
    "cargo:test --locked --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --test bots_protocol --test cloud_remote_qa --test decision_card_hostile_fixtures --test genui_protocol --test health_studio_protocol --test protocol_integration --test protocol_unit --test realtime_sync_regressions" \
    "pnpm:--dir $POS_BOX/app exec vitest run --project @codeden/web --project @codeden/contracts" \
    "pnpm:--dir $POS_BOX/app/apps/web exec tsx e2e/property-marketplace.journey.ts" \
    "pnpm:--dir $POS_BOX/app/apps/web run build" \
    "pnpm:--dir $POS_BOX/app/apps/web exec playwright install chromium" \
    "pnpm:--dir $POS_BOX/app/apps/web exec playwright test e2e/bots-c55-memory-live.spec.ts" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-tamper-verdict" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-arch-lint --test execution_sites_policy_matrix --test agy_terms_rules_matrix --test arch_lint --test routing_boundary --test rust_module_graph_adapter --test secret_prefix_ssot_matrix" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test room_runner_e2e --test room_summary_e2e --test triangulation_e2e --test qa_codemode_mcp_e2e --test property_suite --test provider_account_api_key --bin desk-doctor" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-review-gate --lib --bin af-review-gate --test attribute --test calibrate --test shadow_and_breaker --test eval_b8 --test golden_set --test metrics_breaker --test review_gate --test tier_eligibility" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-factory-core --test checks_limits_and_metrics --test regression --test state_machine_and_plan" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-redact --lib --test corpus --test png_corpus" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-skills-sync --lib --test list_pages --test sync_identity --test sync_matrix" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-factory-eval --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-shadow-verifier --lib --bin af-shadow-verifier" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-skill-bundle --lib --test auto_resolve_and_verify --test publish_gate --test signing --test skill_bundle --test store" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-skills-mcp --test auto_search_and_verify --test catalog_overlap --test local_http --test native_sep2640 --test skills_mcp --test store" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-qa-node --test qa_node_cli_e2e" \
    "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- contract-parity-gate --repo-root $POS_BOX --base main" \
    "cargo:run --locked --manifest-path $POS_BOX/design/model/Cargo.toml --bin check_model_drift -- --repo-root $POS_BOX --strict" \
    "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-ts-contracts --out $POS_BOX/app/apps/web/src/generated/contracts --check" \
    "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-spacing-tokens --repo-root $POS_BOX --check" \
    "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-design-tokens --repo-root $POS_BOX --check --strict-wiring" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test g1_wiring_gate" \
    "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- settings-effect-gate --repo-root $POS_BOX" \
    "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- release-audit-gate --repo-root $POS_BOX --release" \
    "env:AF_DESK_SERVER_BIN=$POS_BOX/server-rs/target/release/af-desk-server" \
    "env:AFDESK_SERVER_BIN=$POS_BOX/server-rs/target/release/af-desk-server" \
    "cargo:test --locked --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --lib --test bots_write_scope_real_server_e2e --test setup_broken_real_server_e2e --test provider_cli_update_real_server_e2e --test c22_subagent_projection --test personal_management_real_server --test connectors_real_server_journey --test github_sdk_real_server_e2e --test project_add_real_server_e2e --test routine_dry_run_server_e2e --test think_session_real_server_e2e" \
    "journey-runner:run --tier fake --server-bin $POS_BOX/server-rs/target/release/af-desk-server --only tests/journeys/regression/x01.journey.json" \
    "journey-runner:run --tier fake --server-bin $POS_BOX/server-rs/target/release/af-desk-server --only tests/journeys/smoke/s01.journey.json" \
    "journey-runner:run --tier fake --server-bin $POS_BOX/server-rs/target/release/af-desk-server --expect-fail --only tests/journeys-redlist/x01.journey.json"; do
    if ! grep -Fqx "$expected_call" "$POS_LOG"; then
      echo "FAIL ($shell_bin): positive run missing expected target execution: $expected_call" >&2
      cat "$POS_LOG" >&2
      exit 1
    fi
  done
  if grep -q 'TEMPLATE.journey.json' "$POS_LOG"; then
    echo "FAIL ($shell_bin): Stage 12 unexpectedly executed TEMPLATE.journey.json" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi
  BUILD_LINE="$(grep -Fn "pnpm:--dir $POS_BOX/app/apps/web run build" "$POS_LOG" | head -n 1 | cut -d: -f1)"
  JOURNEY_LINE="$(grep -Fn "pnpm:--dir $POS_BOX/app/apps/web exec tsx e2e/property-marketplace.journey.ts" "$POS_LOG" | head -n 1 | cut -d: -f1)"
  PLAYWRIGHT_LINE="$(grep -Fn "pnpm:--dir $POS_BOX/app/apps/web exec playwright test e2e/bots-c55-memory-live.spec.ts" "$POS_LOG" | head -n 1 | cut -d: -f1)"
  if [ -z "$BUILD_LINE" ] || [ -z "$JOURNEY_LINE" ] || [ -z "$PLAYWRIGHT_LINE" ] || [ "$BUILD_LINE" -ge "$JOURNEY_LINE" ] || [ "$BUILD_LINE" -ge "$PLAYWRIGHT_LINE" ]; then
    echo "FAIL ($shell_bin): web_build must execute before web_server_e2e" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi

  EXPECTED_NODE_CALLS="node:$POS_BOX/docs/design/agentflow-1215/generate-tokens.mjs --check
node:$POS_BOX/tools/local-verification/check-fixture-list.mjs --check"
  if [ "$(grep '^node:' "$POS_LOG" || true)" != "$EXPECTED_NODE_CALLS" ]; then
    echo "FAIL ($shell_bin): expected exactly the Stage 10 design token check then the fixture-sensitive list check" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi

  STAGE10_REPORT_LINE="$(grep -F "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- completion-report --repo-root $POS_BOX --base main --out " "$POS_LOG" || true)"
  if [ -z "$STAGE10_REPORT_LINE" ]; then
    echo "FAIL ($shell_bin): Stage 10 did not generate completion-report" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi
  STAGE10_REPORT_PATH="${STAGE10_REPORT_LINE##*--out }"
  if [ -z "$STAGE10_REPORT_PATH" ]; then
    echo "FAIL ($shell_bin): Stage 10 completion-report --out path was empty" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi
  EXPECTED_FEATURE_MAP_CALL="cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-feature-map-check -- --repo-root $POS_BOX --ledger-mode warn --base main --completion-report $STAGE10_REPORT_PATH"
  if ! grep -Fqx "$EXPECTED_FEATURE_MAP_CALL" "$POS_LOG"; then
    echo "FAIL ($shell_bin): Stage 10 did not pass generated --completion-report to af-feature-map-check: expected '$EXPECTED_FEATURE_MAP_CALL'" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi
done

EXPLICIT_REPORT_LOG="$TMP_DIR/explicit-report.log"
: > "$EXPLICIT_REPORT_LOG"
EXPLICIT_REPORT_FILE="$TMP_DIR/precomputed-report.json"
printf '{}\n' > "$EXPLICIT_REPORT_FILE"
PATH="$POS_BOX/bin:/usr/bin:/bin" \
  CI=true \
  MOCK_LOG="$EXPLICIT_REPORT_LOG" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --base main --stage 10 --completion-report "$EXPLICIT_REPORT_FILE" >/dev/null
if grep -Fq " completion-report " "$EXPLICIT_REPORT_LOG"; then
  echo "FAIL: Stage 10 regenerated completion-report when --completion-report was explicitly supplied" >&2
  cat "$EXPLICIT_REPORT_LOG" >&2
  exit 1
fi
if ! grep -Fqx "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-feature-map-check -- --repo-root $POS_BOX --ledger-mode warn --base main --completion-report $EXPLICIT_REPORT_FILE" "$EXPLICIT_REPORT_LOG"; then
  echo "FAIL: Stage 10 did not forward explicit --completion-report path to af-feature-map-check" >&2
  cat "$EXPLICIT_REPORT_LOG" >&2
  exit 1
fi

DIRTY_LOCAL_LOG="$TMP_DIR/dirty-local.log"
: > "$DIRTY_LOCAL_LOG"
PATH="$POS_BOX/bin:/usr/bin:/bin" \
  CI=false \
  MOCK_DIRTY_TREE=1 \
  MOCK_LOG="$DIRTY_LOCAL_LOG" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --base main --stage 10 >/dev/null
if grep -Fq " completion-report " "$DIRTY_LOCAL_LOG"; then
  echo "FAIL: non-strict local dirty tree should skip auto completion-report generation" >&2
  cat "$DIRTY_LOCAL_LOG" >&2
  exit 1
fi
if ! grep -Fqx "cargo:run --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-feature-map-check -- --repo-root $POS_BOX --ledger-mode warn --base main" "$DIRTY_LOCAL_LOG"; then
  echo "FAIL: non-strict local dirty tree did not still run af-feature-map-check in warn mode" >&2
  cat "$DIRTY_LOCAL_LOG" >&2
  exit 1
fi

GITFAIL_LOCAL_LOG="$TMP_DIR/gitfail-local.log"
: > "$GITFAIL_LOCAL_LOG"
GITFAIL_LOCAL_OUT="$(
  PATH="$POS_BOX/bin:/usr/bin:/bin" \
    CI=false \
    MOCK_GIT_STATUS_FAIL=1 \
    MOCK_LOG="$GITFAIL_LOCAL_LOG" \
    env -u CARGO_TARGET_DIR \
    /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --base main --stage 10
)"
case "$GITFAIL_LOCAL_OUT" in
  *"git status failed; skipping auto completion-report generation"*) ;;
  *)
    echo "FAIL: git status failure must not be reported as a dirty working tree" >&2
    printf '%s\n' "$GITFAIL_LOCAL_OUT" >&2
    exit 1
    ;;
esac
case "$GITFAIL_LOCAL_OUT" in
  *"working tree is dirty"*)
    echo "FAIL: git status failure was mislabeled as dirty" >&2
    exit 1
    ;;
esac

TMPFILE_LEFTOVER_BEFORE="$(ls "${TMPDIR:-/tmp}" | grep -c '^af-stage10-completion-report\.' || true)"
PATH="$POS_BOX/bin:/usr/bin:/bin" \
  CI=true \
  MOCK_LOG="$TMP_DIR/tmpfile.log" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --base main --stage 10 >/dev/null
TMPFILE_LEFTOVER_AFTER="$(ls "${TMPDIR:-/tmp}" | grep -c '^af-stage10-completion-report\.' || true)"
if [ "$TMPFILE_LEFTOVER_BEFORE" != "$TMPFILE_LEFTOVER_AFTER" ]; then
  echo "FAIL: Stage 10 left a temporary completion report behind" >&2
  exit 1
fi

GENFAIL_LEFTOVER_BEFORE="$(ls "${TMPDIR:-/tmp}" | grep -c '^af-stage10-completion-report\.' || true)"
set +e
GENFAIL_OUT="$(
  PATH="$POS_BOX/bin:/usr/bin:/bin" \
    CI=true \
    MOCK_DIRTY_TREE=1 \
    MOCK_FAIL_STAGE=10_completion_report \
    MOCK_LOG="$TMP_DIR/genfail.log" \
    env -u CARGO_TARGET_DIR \
    /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --base main --stage 10 2>&1
)"
GENFAIL_RC=$?
set -e
GENFAIL_LEFTOVER_AFTER="$(ls "${TMPDIR:-/tmp}" | grep -c '^af-stage10-completion-report\.' || true)"
if [ "$GENFAIL_RC" -eq 0 ]; then
  echo "FAIL: Stage 10 completion-report generation failure must exit non-zero" >&2
  exit 1
fi
case "$GENFAIL_OUT" in
  *"git status --porcelain=v1 --untracked-files=all:"*" M docs/qa/desk-feature-map.md"*) ;;
  *)
    echo "FAIL: Stage 10 generation failure must print git status --porcelain=v1 --untracked-files=all output" >&2
    printf '%s\n' "$GENFAIL_OUT" >&2
    exit 1
    ;;
esac
if ! grep -Fq "git:-C $POS_BOX status --porcelain=v1 --untracked-files=all" "$TMP_DIR/genfail.log"; then
  echo "FAIL: Stage 10 generation failure did not run git status --porcelain=v1 --untracked-files=all" >&2
  exit 1
fi
if [ "$GENFAIL_LEFTOVER_BEFORE" != "$GENFAIL_LEFTOVER_AFTER" ]; then
  echo "FAIL: Stage 10 left a temporary completion report behind after generation failure" >&2
  exit 1
fi

REPORT_ONLY_LOG="$TMP_DIR/report-only.log"
: > "$REPORT_ONLY_LOG"
REPORT_ONLY_OUT="$(
  PATH="$POS_BOX/bin:/usr/bin:/bin" \
  CI=true \
  MOCK_LOG="$REPORT_ONLY_LOG" \
  MOCK_FAIL_STAGE="12_journey" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --stage 12
)"
case "$REPORT_ONLY_OUT" in
  *"[journey FAIL rc=1 (report-only)] tests/journeys/smoke/s01.journey.json"*"journeys summary: total=2 pass=1 fail=1 regression_fail=0"*"check-adr-ci.sh: stage 12 (journeys_and_redlist) passed"*) ;;
  *)
    echo "FAIL: Stage 12 should report regular journey failures without blocking" >&2
    printf '%s\n' "$REPORT_ONLY_OUT" >&2
    exit 1
    ;;
esac

echo "==> [3/4] Negative controls: SSOT mutations & missing targets"
NEG_COUNT=0

assert_fails() {
  local label="$1"
  local box="$2"
  local fail_stage="$3"
  local reached_stage="$4"
  local stop_before_stage="$5"
  local expected_substr="$6"
  shift 6

  local log="$TMP_DIR/${label}.log"
  : > "$log"
  set +e
  local out
  out="$(
    PATH="$box/bin:/usr/bin:/bin" \
    CI=true \
    MOCK_LOG="$log" \
    MOCK_FAIL_STAGE="$fail_stage" \
    env -u CARGO_TARGET_DIR \
    /bin/bash "$box/tools/check-adr-ci.sh" "$@" 2>&1
  )"
  local rc=$?
  set -e

  if [ "$rc" -eq 0 ]; then
    echo "FAIL ($label): expected non-zero exit, got 0" >&2
    printf '%s\n' "$out" >&2
    exit 1
  fi
  case "$out" in
    *"all 12 stages passed"*)
      echo "FAIL ($label): emitted success banner on failure" >&2
      printf '%s\n' "$out" >&2
      exit 1
      ;;
  esac
  if [ -n "$expected_substr" ]; then
    case "$out" in
      *"$expected_substr"*) ;;
      *)
        echo "FAIL ($label): expected diagnostic substring '$expected_substr'" >&2
        printf '%s\n' "$out" >&2
        exit 1
        ;;
    esac
  fi
  if [ -n "$reached_stage" ]; then
    case "$out" in
      *"[stage ${reached_stage}/12]"*) ;;
      *)
        echo "FAIL ($label): did not reach [stage ${reached_stage}/12]" >&2
        printf '%s\n' "$out" >&2
        exit 1
        ;;
    esac
  fi
  if [ -n "$stop_before_stage" ]; then
    case "$out" in
      *"[stage ${stop_before_stage}/12]"*)
        echo "FAIL ($label): did not stop before [stage ${stop_before_stage}/12]" >&2
        printf '%s\n' "$out" >&2
        exit 1
        ;;
    esac
  fi
  NEG_COUNT=$((NEG_COUNT + 1))
}

MUT_BOX="$TMP_DIR/mut"

build_sandbox "$MUT_BOX"
grep -v '"8|provider_conformance|' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_removed_stage_entry" "$MUT_BOX" "" "" "1" "expected stage 8, got 9" --print-ssot

build_sandbox "$MUT_BOX"
awk '{ print } /"1\|af_adr_lint\|/ { print }' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_duplicate_stage_entry" "$MUT_BOX" "" "" "1" "expected stage 2, got 1" --print-ssot

build_sandbox "$MUT_BOX"
awk '/^main "\$@"$/ { print "run_stage_13() {\n  :\n}" } { print }' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
printf '#!/bin/sh\nexit 127\n' > "$MUT_BOX/bin/awk"
chmod +x "$MUT_BOX/bin/awk"
assert_fails "neg_orphan_stage_fn_with_broken_awk" "$MUT_BOX" "" "" "1" "orphan stage function not in CI_STAGE_INVENTORY: run_stage_13" --print-ssot

build_sandbox "$MUT_BOX"
sed 's/|run_stage_5|/|run_stage_missing|/' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_missing_runner_fn" "$MUT_BOX" "" "" "1" "missing runner function: run_stage_missing" --print-ssot

build_sandbox "$MUT_BOX"
sed 's/|run_stage_5|/|custom_stage_5|/' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_non_prefix_runner_fn" "$MUT_BOX" "" "" "1" "runner_fn must start with run_stage_: custom_stage_5" --print-ssot

build_sandbox "$MUT_BOX"
awk '
  /^G1_SERVER_PKGS=\(/ { in_arr=1; print "G1_SERVER_PKGS=()"; next }
  in_arr && /^\)/ { in_arr=0; next }
  !in_arr { print }
' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_empty_g1_pkgs" "$MUT_BOX" "" "" "1" "SSOT validation failed (empty list: G1_SERVER_PKGS)" --print-ssot

build_sandbox "$MUT_BOX"
awk '
  /^STAGE10_CARGO_TEST_SPECS=\(/ { in_arr=1; print "STAGE10_CARGO_TEST_SPECS=()"; next }
  in_arr && /^\)/ { in_arr=0; next }
  !in_arr { print }
' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_empty_stage10_specs" "$MUT_BOX" "" "" "1" "SSOT validation failed (empty list: STAGE10_CARGO_TEST_SPECS)" --print-ssot

build_sandbox "$MUT_BOX"
grep -v 'JOURNEY_RUNNER_PKG|--lib --bins' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
MUT_SSOT_OUT="$(/bin/bash "$MUT_BOX/tools/check-adr-ci.sh" --print-ssot)"
if [ "$MUT_SSOT_OUT" = "$EXPECTED_SSOT" ]; then
  echo "FAIL (neg_removed_stage10_spec): --print-ssot still matched canonical SSOT after dropping Stage 10 target" >&2
  exit 1
fi
NEG_COUNT=$((NEG_COUNT + 1))

build_sandbox "$MUT_BOX"
sed 's/"\$JOURNEY_RUNNER_PKG|--lib --bins"/"|--lib --bins"/' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_empty_stage10_pkg" "$MUT_BOX" "" "" "1" "invalid Stage 10 package" --print-ssot

build_sandbox "$MUT_BOX"
sed 's/"\$DESK_TOOLS_PKG|"/"\$DESK_TOOLS_PKG|   "/' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
assert_fails "neg_whitespace_stage10_flags" "$MUT_BOX" "" "" "1" "whitespace-only flags" --print-ssot

build_sandbox "$MUT_BOX"
rm -f "$MUT_BOX/tools/lint-diff.sh"
assert_fails "neg_missing_lint_diff" "$MUT_BOX" "" "2" "3" "Stage 2 failed (missing" --base main

build_sandbox "$MUT_BOX"
rm -f "$MUT_BOX/server-rs/target/release/af-desk-server"
assert_fails "neg_missing_server_bin" "$MUT_BOX" "" "11" "" "Stage 11 failed (missing executable" --base main

for arr in SERVER_TEST_TARGETS SERVER_LIB_TEST_FILTERS STAGE10_JOURNEY_RUNNER_E2E_TARGETS STAGE10_DESK_PROTOCOL_UNIT_TARGETS STAGE10_SERVER_ISOLATED_E2E_TARGETS; do
  build_sandbox "$MUT_BOX"
  awk -v arr="$arr" '
    $0 ~ "^" arr "=\\(" { in_arr=1; print arr "=()"; next }
    in_arr && /^\)/ { in_arr=0; next }
    !in_arr { print }
  ' "$MUT_BOX/tools/check-adr-ci.sh" > "$MUT_BOX/tools/check-adr-ci.sh.tmp"
  mv "$MUT_BOX/tools/check-adr-ci.sh.tmp" "$MUT_BOX/tools/check-adr-ci.sh"
  assert_fails "neg_empty_$arr" "$MUT_BOX" "" "" "1" "SSOT validation failed (empty list: $arr)" --print-ssot
done

build_sandbox "$MUT_BOX"
rm -f "$MUT_BOX/server-rs/target/release/af-desk-tools"
assert_fails "neg_missing_gate_bin" "$MUT_BOX" "" "6" "7" "Stage 6 failed (missing executable" --base main

build_sandbox "$MUT_BOX"
rm -f "$MUT_BOX/server-rs/target/release/af-journey-runner"
assert_fails "neg_missing_journey_runner_bin" "$MUT_BOX" "" "12" "" "Stage 12 failed (missing executable" --base main

build_sandbox "$MUT_BOX"
assert_fails "neg_unknown_stage_selector" "$MUT_BOX" "" "" "1" "unknown stage selector: nonexistent" --stage nonexistent

echo "==> [4/4] Negative controls: per-stage failure propagation (stages 1..12)"
build_sandbox "$MUT_BOX"
assert_fails "neg_stage_1" "$MUT_BOX" "1" "1" "2" "[stage 1/12]" --base main
assert_fails "neg_stage_2" "$MUT_BOX" "2" "2" "3" "[stage 2/12]" --base main
assert_fails "neg_stage_3" "$MUT_BOX" "3" "3" "4" "Diff in sample.rs at line 1:" --base main
assert_fails "neg_stage_4" "$MUT_BOX" "4" "4" "5" "[stage 4/12]" --base main
assert_fails "neg_stage_5" "$MUT_BOX" "5" "5" "6" "[stage 5/12]" --base main
assert_fails "neg_stage_6_gate" "$MUT_BOX" "6" "6" "7" "[stage 6/12]" --base main
assert_fails "neg_stage_7_guards" "$MUT_BOX" "7_guards" "7" "8" "[stage 7/12]" --base main
for t in "${STAGE8_SERVER_TEST_TARGETS[0]}" "${STAGE8_SERVER_TEST_TARGETS[${#STAGE8_SERVER_TEST_TARGETS[@]}-1]}"; do
  assert_fails "neg_stage_8_$t" "$MUT_BOX" "8_$t" "8" "9" "[stage 8/12]" --base main
done
assert_fails "neg_pinned_af" "$MUT_BOX" "pinned-af" "" "" "[pinned-af]" --stage pinned-af
assert_fails "neg_stage_8_lib" "$MUT_BOX" "8_lib" "8" "9" "[stage 8/12]" --base main
assert_fails "neg_stage_8_fourth_provider" "$MUT_BOX" "8_fourth_provider" "8" "9" "[stage 8/12]" --base main
assert_fails "neg_stage_8_empty_list" "$MUT_BOX" "8_empty_list" "8" "9" "lib test filter matches no test" --base main
assert_fails "neg_stage_9" "$MUT_BOX" "9" "9" "10" "[stage 9/12]" --base main
assert_fails "neg_stage_9_badref" "$MUT_BOX" "9_badref" "9" "10" "Stage 9 failed (invalid --base ref" --base main
assert_fails "neg_stage_10_contracts" "$MUT_BOX" "10" "10" "11" "generated TS contracts drifted" --base main
assert_fails "neg_stage_10_spacing" "$MUT_BOX" "10_spacing" "10" "11" "generated spacing tokens drifted" --base main
assert_fails "neg_stage_10_design_tokens" "$MUT_BOX" "10_design_tokens" "10" "11" "generated design tokens drifted" --base main
assert_fails "neg_stage_10_desk_tools" "$MUT_BOX" "10_desk_tools" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_journey" "$MUT_BOX" "10_journey" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_journey_e2e" "$MUT_BOX" "10_journey_e2e" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_server_isolated_e2e" "$MUT_BOX" "10_server_isolated_e2e" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_qa_node" "$MUT_BOX" "10_qa_node" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_policy" "$MUT_BOX" "10_policy" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_protocol" "$MUT_BOX" "10_protocol" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_server_build" "$MUT_BOX" "10_server_build" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_web_journey" "$MUT_BOX" "10_web_journey" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_web_unit" "$MUT_BOX" "10_web_unit" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_web_build" "$MUT_BOX" "10_web_build" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_web_browser" "$MUT_BOX" "10_web_browser" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_web_e2e" "$MUT_BOX" "10_web_e2e" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_desk_db" "$MUT_BOX" "10_desk_db" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_vault" "$MUT_BOX" "10_vault" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_tamper" "$MUT_BOX" "10_tamper" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_arch_lint" "$MUT_BOX" "10_arch_lint" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_review_gate" "$MUT_BOX" "10_review_gate" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_factory_core" "$MUT_BOX" "10_factory_core" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_redact" "$MUT_BOX" "10_redact" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_skills_sync" "$MUT_BOX" "10_skills_sync" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_factory_eval" "$MUT_BOX" "10_factory_eval" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_shadow_verifier" "$MUT_BOX" "10_shadow_verifier" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_skill_bundle" "$MUT_BOX" "10_skill_bundle" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_skills_mcp" "$MUT_BOX" "10_skills_mcp" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_desk_protocol_unit" "$MUT_BOX" "10_desk_protocol_unit" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_parity" "$MUT_BOX" "10_parity" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_completion_report" "$MUT_BOX" "10_completion_report" "10" "11" "completion-report generation failed" --base main
assert_fails "neg_stage_10_feature_map" "$MUT_BOX" "10_feature_map" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_drift" "$MUT_BOX" "10_drift" "10" "11" "[stage 10/12]" --base main
assert_fails "neg_stage_10_python" "$MUT_BOX" "10_py" "10" "11" "tracked Python files found" --base main
build_sandbox "$MUT_BOX"
rm "$MUT_BOX/tools/dev-check.py"
grep -vx 'tools/dev-check.py' "$MUT_BOX/tracked-py.txt" > "$MUT_BOX/tracked-py.txt.tmp"
mv "$MUT_BOX/tracked-py.txt.tmp" "$MUT_BOX/tracked-py.txt"
assert_fails "neg_stage_10_python_listed_file_missing" "$MUT_BOX" "" "10" "11" "allowlist names missing files" --base main
build_sandbox "$MUT_BOX"
grep -vx 'tools/dev-check.py' "$MUT_BOX/tracked-py.txt" > "$MUT_BOX/tracked-py.txt.tmp"
mv "$MUT_BOX/tracked-py.txt.tmp" "$MUT_BOX/tracked-py.txt"
assert_fails "neg_stage_10_python_listed_file_untracked" "$MUT_BOX" "" "10" "11" "allowlist names missing files" --base main
build_sandbox "$MUT_BOX"
assert_fails "neg_stage_10_untracked" "$MUT_BOX" "10_untracked" "10" "11" "untracked generated contract files detected" --base main
assert_fails "neg_stage_11_g1" "$MUT_BOX" "11_g1" "11" "12" "[stage 11/12]" --base main
assert_fails "neg_stage_11_g3" "$MUT_BOX" "11_g3" "11" "12" "[stage 11/12]" --base main
assert_fails "neg_stage_11_g5" "$MUT_BOX" "11_g5" "11" "12" "[stage 11/12]" --base main
assert_fails "neg_stage_11_e2e" "$MUT_BOX" "11_e2e" "11" "12" "[stage 11/12]" --base main
assert_fails "neg_stage_12_redlist_pass" "$MUT_BOX" "12_redlist_pass" "12" "" "red-list unexpected pass" --base main
assert_fails "neg_stage_12_redlist_harness" "$MUT_BOX" "12_redlist_harness" "12" "" "red-list harness error" --base main
assert_fails "neg_stage_12_regression_fail" "$MUT_BOX" "12_regression" "12" "" "regression journey floor failure" --base main

echo "==> [5/5] Changed-only plan selection & fallback controls"
PLAN_BASE="$TMP_DIR/plan-base"
mkdir -p \
  "$PLAN_BASE/tools" \
  "$PLAN_BASE/server-rs/crates/af-desk-server/src" \
  "$PLAN_BASE/server-rs/crates/af-desk-server/tests/common" \
  "$PLAN_BASE/docs/evidence/w7c-tier2-live" \
  "$PLAN_BASE/docs/handoff" \
  "$PLAN_BASE/app/apps/web/src/components/composer" \
  "$PLAN_BASE/app/apps/web/src/generated/contracts" \
  "$PLAN_BASE/app/packages/contracts/src" \
  "$PLAN_BASE/mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api" \
  "$PLAN_BASE/mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme" \
  "$PLAN_BASE/mobile/android/feature/home" \
  "$PLAN_BASE/.agent-flow" \
  "$PLAN_BASE/tests/property" \
  "$PLAN_BASE/design/tokens" \
  "$PLAN_BASE/skills/desk/control-desk" \
  "$PLAN_BASE/deploy/vm" \
  "$PLAN_BASE/sub-with-rs"

cp "$CI_SCRIPT" "$PLAN_BASE/tools/check-adr-ci.sh"
chmod +x "$PLAN_BASE/tools/check-adr-ci.sh"
printf 'pub fn sample() {}\n' > "$PLAN_BASE/server-rs/crates/af-desk-server/src/sample.rs"
printf 'const API: &str = "mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt";\n' > "$PLAN_BASE/server-rs/crates/af-desk-server/tests/g1_wiring_gate.rs"
printf 'const PATH: &str = "../../../docs/evidence/w7c-tier2-live/agy-probe-measurement.json";\n' > "$PLAN_BASE/server-rs/crates/af-desk-server/tests/common/codemode.rs"
printf 'const DOC: &str = include_str!("../../../../docs/embedded-doc.md");\n' > "$PLAN_BASE/server-rs/crates/af-desk-server/src/doc_embed.rs"
printf '{"ok":true}\n' > "$PLAN_BASE/docs/evidence/w7c-tier2-live/agy-probe-measurement.json"
printf 'embedded\n' > "$PLAN_BASE/docs/embedded-doc.md"
printf 'isolated note\n' > "$PLAN_BASE/docs/handoff/isolated-note.md"
printf 'export const ComposerBox = () => null;\n' > "$PLAN_BASE/app/apps/web/src/components/composer/ComposerBox.tsx"
printf 'export type Sample = string;\n' > "$PLAN_BASE/app/apps/web/src/generated/contracts/sample.ts"
printf 'export const CAP = 1;\n' > "$PLAN_BASE/app/packages/contracts/src/capabilities.ts"
printf 'interface AgentFlowApiService {}\n' > "$PLAN_BASE/mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt"
printf 'object GeneratedAgentFlowTokens {}\n' > "$PLAN_BASE/mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowTokens.kt"
printf 'fun HomeScreen() {}\n' > "$PLAN_BASE/mobile/android/feature/home/HomeScreen.kt"
printf 'schema_version = "af-arch-rules/1"\n' > "$PLAN_BASE/.agent-flow/arch-rules.toml"
printf 'fn run() {}\n' > "$PLAN_BASE/tests/property/runner.rs"
printf '{"tokens":[]}\n' > "$PLAN_BASE/design/tokens/colors.json"
printf 'name: control-desk\n' > "$PLAN_BASE/skills/desk/control-desk/SKILL.md"
printf '#!/bin/sh\nexit 0\n' > "$PLAN_BASE/deploy/vm/afdesk-hostctl"
printf 'fn local_rs() {}\n' > "$PLAN_BASE/sub-with-rs/local.rs"

git -C "$PLAN_BASE" init -q -b main
git -C "$PLAN_BASE" config user.email "ci-test@example.com"
git -C "$PLAN_BASE" config user.name "CI Test"
git -C "$PLAN_BASE" add -A
git -C "$PLAN_BASE" commit -q -m "base"

PLAN_COUNT=0
PLAN_CASE_SEQ=0
PLAN_CASE_DIR=""

prepare_plan_case() {
  PLAN_CASE_SEQ=$((PLAN_CASE_SEQ + 1))
  PLAN_CASE_DIR="$TMP_DIR/plan-case-${PLAN_CASE_SEQ}"
  cp -R "$PLAN_BASE" "$PLAN_CASE_DIR"
}

assert_plan_has() {
  local label="$1" plan="$2" expected_line="$3"
  if ! grep -Fxq -- "$expected_line" <<< "$plan"; then
    echo "FAIL ($label): missing plan line '$expected_line'" >&2
    printf '%s\n' "$plan" >&2
    exit 1
  fi
}

assert_plan_csv_contains() {
  local label="$1" plan="$2" key="$3" token="$4"
  local line val
  line="$(grep -E "^${key}=" <<< "$plan" | head -n 1 || true)"
  val="${line#${key}=}"
  case ",${val}," in
    *",${token},"*) return 0 ;;
  esac
  if [ "$val" = "all" ]; then
    return 0
  fi
  echo "FAIL ($label): expected ${key} to contain '${token}', got '${val}'" >&2
  printf '%s\n' "$plan" >&2
  exit 1
}

run_plan_only() {
  local shell_bin="$1" case_dir="$2" base_ref="$3" run_cwd="$4"
  (cd "$run_cwd" && "$shell_bin" "$case_dir/tools/check-adr-ci.sh" --base "$base_ref" --changed-only --print-plan)
}

PLAN_CASES=(
  "server_only|edit|server-rs/crates/af-desk-server/src/sample.rs|main|full_run=true|||"
  "web_src_only|edit|app/apps/web/src/components/composer/ComposerBox.tsx|main|full_run=false;categories=web|stages:8,stages:11,stage10_substeps:web_build,stage10_substeps:web_server_e2e|sub-with-rs|"
  "web_generated|edit|app/apps/web/src/generated/contracts/sample.ts|main|full_run=true|||"
  "mobile_api_service|edit|mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt|main|full_run=true|stages:11||"
  "mobile_unreferenced|edit|mobile/android/feature/home/HomeScreen.kt|main|full_run=false;categories=mobile;need_pnpm=false|stages:11,stage10_substeps:gen_spacing_tokens,stage10_substeps:gen_design_tokens,stage10_substeps:gallery_tokens||"
  "mobile_generated|edit|mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowTokens.kt|main|full_run=true|||"
  "rename_server_to_docs|mv|server-rs/crates/af-desk-server/src/sample.rs|main|full_run=true|||docs/handoff/moved-sample.md"
  "rename_agent_flow_to_tools|mv|.agent-flow/arch-rules.toml|main|full_run=true|||tools/moved-rules.toml"
  "full_trigger:tests/property/runner.rs|edit|tests/property/runner.rs|main|full_run=true|||"
  "full_trigger:app/packages/contracts/src/capabilities.ts|edit|app/packages/contracts/src/capabilities.ts|main|full_run=true|||"
  "full_trigger:design/tokens/colors.json|edit|design/tokens/colors.json|main|full_run=true|||"
  "full_trigger:skills/desk/control-desk/SKILL.md|edit|skills/desk/control-desk/SKILL.md|main|full_run=true|||"
  "full_trigger:deploy/vm/afdesk-hostctl|edit|deploy/vm/afdesk-hostctl|main|full_run=true|||"
  "full_trigger:docs/evidence/w7c-tier2-live/agy-probe-measurement.json|edit|docs/evidence/w7c-tier2-live/agy-probe-measurement.json|main|full_run=true|||"
  "full_trigger:docs/embedded-doc.md|edit|docs/embedded-doc.md|main|full_run=true|||"
  "unreferenced_docs|edit|docs/handoff/isolated-note.md|main|full_run=false;categories=docs;stages=2,7,10;stage10_substeps=zero_python,fixture_list,feature_map;need_gpui_cache=false;need_pnpm=false;need_bun=false||sub-with-rs|"
  "missing_merge_base|edit|docs/handoff/isolated-note.md|missing-ref|full_run=true|||"
)

assert_plan_exact_list() {
  local label="$1" plan="$2" items="$3"
  local rest="$items" tok
  while [ -n "$rest" ]; do
    case "$rest" in
      *\;*) tok="${rest%%;*}"; rest="${rest#*;}" ;;
      *) tok="$rest"; rest="" ;;
    esac
    case "$tok" in
      *=*) assert_plan_has "$label" "$plan" "$tok" ;;
      *)
        echo "FAIL ($label): malformed exact assertion '$tok'" >&2
        exit 1
        ;;
    esac
  done
}

assert_plan_csv_list() {
  local label="$1" plan="$2" csv="$3"
  local rest="$csv" pair
  while [ -n "$rest" ]; do
    case "$rest" in
      *,*) pair="${rest%%,*}"; rest="${rest#*,}" ;;
      *) pair="$rest"; rest="" ;;
    esac
    [ -n "$pair" ] || continue
    assert_plan_csv_contains "$label" "$plan" "${pair%%:*}" "${pair#*:}"
  done
}

for shell_bin in "${shells[@]}"; do
  for row in "${PLAN_CASES[@]}"; do
    IFS='|' read -r label action path base_ref exact_csv contains_csv cwd_sub mv_dest <<< "$row"
    prepare_plan_case
    if [ "$action" = "mv" ]; then
      git -C "$PLAN_CASE_DIR" mv "$path" "$mv_dest"
    else
      printf '\nchange\n' >> "$PLAN_CASE_DIR/$path"
    fi
    plan="$(run_plan_only "$shell_bin" "$PLAN_CASE_DIR" "$base_ref" "$PLAN_CASE_DIR")"
    assert_plan_exact_list "${label}($shell_bin)" "$plan" "$exact_csv"
    if [ -n "$contains_csv" ]; then
      assert_plan_csv_list "${label}($shell_bin)" "$plan" "$contains_csv"
    fi
    PLAN_COUNT=$((PLAN_COUNT + 1))
    if [ -n "$cwd_sub" ]; then
      plan_from_sub="$(run_plan_only "$shell_bin" "$PLAN_CASE_DIR" "$base_ref" "$PLAN_CASE_DIR/$cwd_sub")"
      if [ "$plan" != "$plan_from_sub" ]; then
        echo "FAIL (cwd_${cwd_sub}:${label}:${shell_bin}): plan differed when run from subdir" >&2
        printf '%s\n---\n%s\n' "$plan" "$plan_from_sub" >&2
        exit 1
      fi
      PLAN_COUNT=$((PLAN_COUNT + 1))
    fi
  done

  DOCS_RUN_BOX="$TMP_DIR/changed-only-docs"
  build_sandbox "$DOCS_RUN_BOX"
  DOCS_RUN_LOG="$TMP_DIR/changed-only-docs.log"
  : > "$DOCS_RUN_LOG"
  DOCS_RUN_OUT="$(
    PATH="$DOCS_RUN_BOX/bin:/usr/bin:/bin" \
    CI=true \
    MOCK_LOG="$DOCS_RUN_LOG" \
    MOCK_CHANGED_FILES="docs/handoff/isolated-note.md" \
    MOCK_GREP_RC=1 \
    env -u CARGO_TARGET_DIR \
    "$shell_bin" "$DOCS_RUN_BOX/tools/check-adr-ci.sh" --base main --changed-only
  )"
  for expected_line in \
    "check-adr-ci.sh: changed-only mode active (base=main)" \
    "check-adr-ci.sh: changed-only passed (ran=3/12, skipped=9/12)" \
    "[stage 2/12] ADR diff + manifest lint (base=main)" \
    "[stage 7/12] Rust repo guards" \
    "[stage 10/12] af-desk-tools offline deterministic self-tests, contract parity, model drift & zero-python gate"; do
    if ! grep -Fq -- "$expected_line" <<< "$DOCS_RUN_OUT"; then
      echo "FAIL (changed_only_docs_exec:$shell_bin): missing stdout line '$expected_line'" >&2
      printf '%s\n' "$DOCS_RUN_OUT" >&2
      exit 1
    fi
  done
  for skipped_stage in 1 3 4 5 6 8 9 11 12; do
    if ! grep -Eq "^\[stage ${skipped_stage}/12\] skip " <<< "$DOCS_RUN_OUT"; then
      echo "FAIL (changed_only_docs_exec:$shell_bin): expected stage ${skipped_stage} to be skipped" >&2
      printf '%s\n' "$DOCS_RUN_OUT" >&2
      exit 1
    fi
  done
  for skipped_sub in \
    server_crates desk_protocol_unit web_unit web_build web_server_e2e \
    server_e2e gen_ts_contracts gen_spacing_tokens gen_design_tokens \
    gallery_tokens contract_parity model_drift; do
    if ! grep -Fq -- "[stage 10/12] skip substep ${skipped_sub} " <<< "$DOCS_RUN_OUT"; then
      echo "FAIL (changed_only_docs_exec:$shell_bin): expected stage 10 substep '${skipped_sub}' to be skipped" >&2
      printf '%s\n' "$DOCS_RUN_OUT" >&2
      exit 1
    fi
  done
  for expected_call in \
    "lint-diff-stage2:" \
    "lint-diff-stage7:" \
    "node:$DOCS_RUN_BOX/tools/local-verification/check-fixture-list.mjs --check" \
    "af-feature-map-check"; do
    if ! grep -Fq -- "$expected_call" "$DOCS_RUN_LOG"; then
      echo "FAIL (changed_only_docs_exec:$shell_bin): missing mock call '$expected_call'" >&2
      cat "$DOCS_RUN_LOG" >&2
      exit 1
    fi
  done
  for forbidden_call in \
    "pnpm:" \
    "rustfmt:" \
    "cargo:clippy" \
    "cargo:build" \
    "cargo:test" \
    "generate-tokens.mjs" \
    "check_model_drift" \
    "contract-parity-gate" \
    "gen-ts-contracts" \
    "gen-spacing-tokens" \
    "gen-design-tokens" \
    "journey-runner:" \
    "af-arch-lint" \
    "af-adr-lint"; do
    if grep -Fq -- "$forbidden_call" "$DOCS_RUN_LOG"; then
      echo "FAIL (changed_only_docs_exec:$shell_bin): unexpected mock call '$forbidden_call'" >&2
      cat "$DOCS_RUN_LOG" >&2
      exit 1
    fi
  done
  PLAN_COUNT=$((PLAN_COUNT + 1))
done

echo "check-adr-ci-ssot-test PASS: parity=12/12 positive=ok negative_controls=${NEG_COUNT} changed_only=${PLAN_COUNT}/${PLAN_COUNT}"
