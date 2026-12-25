#[path = "../common/codemode.rs"]
mod support;

#[path = "../aborted_run_token_usage_e2e.rs"]
mod aborted_run_token_usage_e2e;
#[path = "../account_failover_bot_e2e.rs"]
mod account_failover_bot_e2e;
#[path = "../account_failover_session_e2e.rs"]
mod account_failover_session_e2e;
#[path = "../af_abort_target.rs"]
mod af_abort_target;
#[path = "../af_cli_dynamic_capabilities_e2e.rs"]
mod af_cli_dynamic_capabilities_e2e;
#[path = "../af_delegation_and_room_reply_target_e2e.rs"]
mod af_delegation_and_room_reply_target_e2e;
#[path = "../af_delegation_completion_seal.rs"]
mod af_delegation_completion_seal;
#[path = "../af_projection_recovery_e2e.rs"]
mod af_projection_recovery_e2e;
#[path = "../af_review_q2_e2e.rs"]
mod af_review_q2_e2e;
#[path = "../af_start_model_selection.rs"]
mod af_start_model_selection;
#[path = "../agy_model_discovery.rs"]
mod agy_model_discovery;
#[path = "../agy_multi_login_e2e.rs"]
mod agy_multi_login_e2e;
#[path = "../agy_review_home_e2e.rs"]
mod agy_review_home_e2e;
#[path = "../agy_ro_failclosed_e2e.rs"]
mod agy_ro_failclosed_e2e;
#[path = "../agy_usage_probe.rs"]
mod agy_usage_probe;
#[path = "../artifact_security.rs"]
mod artifact_security;
#[path = "../automations_engine_g05_g59_e2e.rs"]
mod automations_engine_g05_g59_e2e;
#[path = "../automations_starter_templates_upcoming_e2e.rs"]
mod automations_starter_templates_upcoming_e2e;
#[path = "../batch1_reads.rs"]
mod batch1_reads;
#[path = "../batch2_control_crud.rs"]
mod batch2_control_crud;
#[path = "../batch3_sessions_bots.rs"]
mod batch3_sessions_bots;
#[path = "../batch4_realtime_cutover.rs"]
mod batch4_realtime_cutover;
#[path = "../bot_approvals_g10_e2e.rs"]
mod bot_approvals_g10_e2e;
#[path = "../bot_browser_switch_e2e.rs"]
mod bot_browser_switch_e2e;
#[path = "../bot_channel_owner_only.rs"]
mod bot_channel_owner_only;
#[path = "../bot_compaction_source_e2e.rs"]
mod bot_compaction_source_e2e;
#[path = "../bot_delete_resend_e2e.rs"]
mod bot_delete_resend_e2e;
#[path = "../bot_genui_g66_e2e.rs"]
mod bot_genui_g66_e2e;
#[path = "../bot_message_phase_e2e.rs"]
mod bot_message_phase_e2e;
#[path = "../bot_resume_reseed_e2e.rs"]
mod bot_resume_reseed_e2e;
#[path = "../bot_runner_mcp_4axis.rs"]
mod bot_runner_mcp_4axis;
#[path = "../bot_runtime_4axis_routes.rs"]
mod bot_runtime_4axis_routes;
#[path = "../bot_skill_health_api.rs"]
mod bot_skill_health_api;
#[path = "../bot_skills_g4_e2e.rs"]
mod bot_skills_g4_e2e;
#[path = "../bot_skills_g67_e2e.rs"]
mod bot_skills_g67_e2e;
#[path = "../bot_subagents_e2e.rs"]
mod bot_subagents_e2e;
#[path = "../bot_templates_g15_e2e.rs"]
mod bot_templates_g15_e2e;
#[path = "../bot_tool_approval_execute_e2e.rs"]
mod bot_tool_approval_execute_e2e;
#[path = "../bot_upload_redesign_e2e.rs"]
mod bot_upload_redesign_e2e;
#[path = "../bot_workflows_g11_g39_e2e.rs"]
mod bot_workflows_g11_g39_e2e;
#[path = "../bot_write_scope_e2e.rs"]
mod bot_write_scope_e2e;
#[path = "../bots_backup_onboarding_e2e.rs"]
mod bots_backup_onboarding_e2e;
#[path = "../bots_fail_closed.rs"]
mod bots_fail_closed;
#[path = "../bots_library_integrity.rs"]
mod bots_library_integrity;
#[path = "../browser_core_w14.rs"]
mod browser_core_w14;
#[path = "../browser_live_e2e.rs"]
mod browser_live_e2e;
#[path = "../c37_usage_unknown_vs_zero_e2e.rs"]
mod c37_usage_unknown_vs_zero_e2e;
#[path = "../c48_project_agents_hooks_compaction_e2e.rs"]
mod c48_project_agents_hooks_compaction_e2e;
#[path = "../c51_todo_subagent_lifecycle.rs"]
mod c51_todo_subagent_lifecycle;
#[path = "../c53_swarm_parallel_retry_e2e.rs"]
mod c53_swarm_parallel_retry_e2e;
#[path = "../cache_prefix_hygiene.rs"]
mod cache_prefix_hygiene;
#[path = "../capability_contract.rs"]
mod capability_contract;
#[path = "../channel_pairings_security.rs"]
mod channel_pairings_security;
#[path = "../channels_connectors_p3_e2e.rs"]
mod channels_connectors_p3_e2e;
#[path = "../channels_ops_tickets_inbound_g32_e2e.rs"]
mod channels_ops_tickets_inbound_g32_e2e;
#[path = "../chat_text_delivery_e2e.rs"]
mod chat_text_delivery_e2e;
#[path = "../claude_multi_login_e2e.rs"]
mod claude_multi_login_e2e;
#[path = "../claude_session_isolation.rs"]
mod claude_session_isolation;
#[path = "../cli_auto_update_e2e.rs"]
mod cli_auto_update_e2e;
#[path = "../codebase_gardener_bot_e2e.rs"]
mod codebase_gardener_bot_e2e;
#[path = "../codeden_678_685_http.rs"]
mod codeden_678_685_http;
#[path = "../codeden_679_provider_disable.rs"]
mod codeden_679_provider_disable;
#[path = "../codeden_684_project_config_http.rs"]
mod codeden_684_project_config_http;
#[path = "../codex_multi_login_e2e.rs"]
mod codex_multi_login_e2e;
#[path = "../conversation_recall_cr1_e2e.rs"]
mod conversation_recall_cr1_e2e;
#[path = "../dark_factory_integration.rs"]
mod dark_factory_integration;
#[path = "../dc3_grounding_wiring_e2e.rs"]
mod dc3_grounding_wiring_e2e;
#[path = "../dc4_decision_metrics_e2e.rs"]
mod dc4_decision_metrics_e2e;
#[path = "../dc4_session_turn_origin.rs"]
mod dc4_session_turn_origin;
#[path = "../decision_card_hostile_fixtures.rs"]
mod decision_card_hostile_fixtures;
#[path = "../decision_evidence_e2e.rs"]
mod decision_evidence_e2e;
#[path = "../deep_drill_bot_e2e.rs"]
mod deep_drill_bot_e2e;
#[path = "../desk_doctor_cli.rs"]
mod desk_doctor_cli;
#[path = "../desk_ux_reliability_wave_b.rs"]
mod desk_ux_reliability_wave_b;
#[path = "../direct_api_binding_gate_e2e.rs"]
mod direct_api_binding_gate_e2e;
#[path = "../everyday_think_sessions.rs"]
mod everyday_think_sessions;
#[path = "../external_mcp_installs_e2e.rs"]
mod external_mcp_installs_e2e;
#[path = "../factory_admit_issue_key.rs"]
mod factory_admit_issue_key;
#[path = "../factory_followups_set_type_e2e.rs"]
mod factory_followups_set_type_e2e;
#[path = "../factory_loop_e2e.rs"]
mod factory_loop_e2e;
#[path = "../fix_rust_agy_codex_audit.rs"]
mod fix_rust_agy_codex_audit;
#[path = "../fix_rust_effort_validation.rs"]
mod fix_rust_effort_validation;
#[path = "../fix_rust_sessions_audit.rs"]
mod fix_rust_sessions_audit;
#[path = "../fork_started_by_contract_e2e.rs"]
mod fork_started_by_contract_e2e;
#[path = "../g1_wiring_gate.rs"]
mod g1_wiring_gate;
#[path = "../gap_closure_integration.rs"]
mod gap_closure_integration;
#[path = "../git_status_provider_dirs_e2e.rs"]
mod git_status_provider_dirs_e2e;
#[path = "../github_cli_g34_g35_e2e.rs"]
mod github_cli_g34_g35_e2e;
#[path = "../history_paging.rs"]
mod history_paging;
#[path = "../host_boot_hold_and_adopt.rs"]
mod host_boot_hold_and_adopt;
#[path = "../host_cli.rs"]
mod host_cli;
#[path = "../suite/human_checks_e2e.rs"]
mod human_checks_e2e;
#[path = "../incidents_c36_e2e.rs"]
mod incidents_c36_e2e;
#[path = "../leader_ro_pm_e2e.rs"]
mod leader_ro_pm_e2e;
#[path = "../login_dirs_read_deny_e2e.rs"]
mod login_dirs_read_deny_e2e;
#[path = "../lsp_manager_ls1_e2e.rs"]
mod lsp_manager_ls1_e2e;
#[path = "../lsp_manager_ls3_e2e.rs"]
mod lsp_manager_ls3_e2e;
#[path = "../lsp_manager_ls4_e2e.rs"]
mod lsp_manager_ls4_e2e;
#[path = "../lsp_manager_ls7_e2e.rs"]
mod lsp_manager_ls7_e2e;
#[path = "../market_research_skill_e2e.rs"]
mod market_research_skill_e2e;
#[path = "../mcp_codemode_contract_e2e.rs"]
mod mcp_codemode_contract_e2e;
#[path = "../mcp_endpoint_spec.rs"]
mod mcp_endpoint_spec;
#[path = "../mcp_filesystem_risk_tier_e2e.rs"]
mod mcp_filesystem_risk_tier_e2e;
#[path = "../mcp_p1_runtime_and_diff_e2e.rs"]
mod mcp_p1_runtime_and_diff_e2e;
#[path = "../mcp_png_boundary.rs"]
mod mcp_png_boundary;
#[path = "../mcp_security_p0.rs"]
mod mcp_security_p0;
#[path = "../mobile_auth_surface.rs"]
mod mobile_auth_surface;
#[path = "../mobile_bot_chat_tailscale_e2e.rs"]
mod mobile_bot_chat_tailscale_e2e;
#[path = "../mobile_pair_e2e.rs"]
mod mobile_pair_e2e;
#[path = "../mobile_parity_e2e.rs"]
mod mobile_parity_e2e;
#[path = "../mobile_project_scope_e2e.rs"]
mod mobile_project_scope_e2e;
#[path = "../mobile_qa_contract.rs"]
mod mobile_qa_contract;
#[path = "../model_switch_and_realtime_fixes.rs"]
mod model_switch_and_realtime_fixes;
#[path = "../multi_account_session_retention_e2e.rs"]
mod multi_account_session_retention_e2e;
#[path = "../no_comment_policy_e2e.rs"]
mod no_comment_policy_e2e;
#[path = "../oncall_repro_class_b_off_claim_e2e.rs"]
mod oncall_repro_class_b_off_claim_e2e;
#[path = "../oncall_repro_e2e.rs"]
mod oncall_repro_e2e;
#[path = "../personal_action_approval.rs"]
mod personal_action_approval;
#[path = "../personal_assist_e2e.rs"]
mod personal_assist_e2e;
#[path = "../personal_assist_release_e2e.rs"]
mod personal_assist_release_e2e;
#[path = "../personal_assistant_e2e.rs"]
mod personal_assistant_e2e;
#[path = "../personal_browser_handoff.rs"]
mod personal_browser_handoff;
#[path = "../personal_browser_read.rs"]
mod personal_browser_read;
#[path = "../personal_calendar_availability.rs"]
mod personal_calendar_availability;
#[path = "../personal_calendar_create.rs"]
mod personal_calendar_create;
#[path = "../personal_chat_read.rs"]
mod personal_chat_read;
#[path = "../personal_connector_read.rs"]
mod personal_connector_read;
#[path = "../personal_device_query.rs"]
mod personal_device_query;
#[path = "../personal_gmail_read.rs"]
mod personal_gmail_read;
#[path = "../personal_host_recovery.rs"]
mod personal_host_recovery;
#[path = "../personal_imap_read.rs"]
mod personal_imap_read;
#[path = "../personal_management.rs"]
mod personal_management;
#[path = "../personal_oauth_lifecycle.rs"]
mod personal_oauth_lifecycle;
#[path = "../personal_reply_send.rs"]
mod personal_reply_send;
#[path = "../personal_slack_read.rs"]
mod personal_slack_read;
#[path = "../personal_workflow_read.rs"]
mod personal_workflow_read;
#[path = "../pinned_af_capability_contract.rs"]
mod pinned_af_capability_contract;
#[path = "../pm_session_perf_and_display.rs"]
mod pm_session_perf_and_display;
#[path = "../pm_swarm_home_routing_e2e.rs"]
mod pm_swarm_home_routing_e2e;
#[path = "../pm_swarm_mcp_e2e.rs"]
mod pm_swarm_mcp_e2e;
#[path = "../policy_api_e2e.rs"]
mod policy_api_e2e;
#[path = "../policy_autonomy_enforce_e2e.rs"]
mod policy_autonomy_enforce_e2e;
#[path = "../policy_provider_model_enforce_e2e.rs"]
mod policy_provider_model_enforce_e2e;
#[path = "../policy_reject_and_protected_path_e2e.rs"]
mod policy_reject_and_protected_path_e2e;
#[path = "../policy_shadow_e2e.rs"]
mod policy_shadow_e2e;
#[path = "../policy_stop_enforce_e2e.rs"]
mod policy_stop_enforce_e2e;
#[path = "../pr_merge_permissions_e2e.rs"]
mod pr_merge_permissions_e2e;
#[path = "../proc_profiles_hardening.rs"]
mod proc_profiles_hardening;
#[path = "../progress_heartbeats_e2e.rs"]
mod progress_heartbeats_e2e;
#[path = "../project_add_diagnostic.rs"]
mod project_add_diagnostic;
#[path = "../project_agent_ci_env_e2e.rs"]
mod project_agent_ci_env_e2e;
#[path = "../project_brief_mcp_e2e.rs"]
mod project_brief_mcp_e2e;
#[path = "../project_materials_e2e.rs"]
mod project_materials_e2e;
#[path = "../project_settings_clone_e2e.rs"]
mod project_settings_clone_e2e;
#[path = "../projects_create_contract_e2e.rs"]
mod projects_create_contract_e2e;
#[path = "../property_suite.rs"]
mod property_suite;
#[path = "../provider_account_api_key.rs"]
mod provider_account_api_key;
#[path = "../provider_account_probe_e2e.rs"]
mod provider_account_probe_e2e;
#[path = "../provider_cli_update_e2e.rs"]
mod provider_cli_update_e2e;
#[path = "../provider_conformance.rs"]
mod provider_conformance;
#[path = "../provider_contract_execution_e2e.rs"]
mod provider_contract_execution_e2e;
#[path = "../provider_contract_n02_e2e.rs"]
mod provider_contract_n02_e2e;
#[path = "../provider_headroom_e2e.rs"]
mod provider_headroom_e2e;
#[path = "../qa_browser_cdp.rs"]
mod qa_browser_cdp;
#[path = "../qa_build_binding_regression.rs"]
mod qa_build_binding_regression;
#[path = "../qa_codemode_mcp_e2e.rs"]
mod qa_codemode_mcp_e2e;
#[path = "../qa_commit_sha_and_artifact_g4.rs"]
mod qa_commit_sha_and_artifact_g4;
#[path = "../qa_evidence_strict_contract.rs"]
mod qa_evidence_strict_contract;
#[path = "../qa_lease_evidence_session_approver_e2e.rs"]
mod qa_lease_evidence_session_approver_e2e;
#[path = "../qa_mobile_local_e2e.rs"]
mod qa_mobile_local_e2e;
#[path = "../qa_node_lease_and_room_dedup.rs"]
mod qa_node_lease_and_room_dedup;
#[path = "../qa_node_report_evidence_real_node_e2e.rs"]
mod qa_node_report_evidence_real_node_e2e;
#[path = "../qa_node_security_and_artifacts.rs"]
mod qa_node_security_and_artifacts;
#[path = "../qa_summary_e2e.rs"]
mod qa_summary_e2e;
#[path = "../response_style_redelivery_e2e.rs"]
mod response_style_redelivery_e2e;
#[path = "../review_entitlement_race.rs"]
mod review_entitlement_race;
#[path = "../review_quota_db_adapter.rs"]
mod review_quota_db_adapter;
#[path = "../review_round_parallel_merge_gate.rs"]
mod review_round_parallel_merge_gate;
#[path = "../room_n02_policy_order_e2e.rs"]
mod room_n02_policy_order_e2e;
#[path = "../room_runner_e2e.rs"]
mod room_runner_e2e;
#[path = "../room_skill_mcp_e2e.rs"]
mod room_skill_mcp_e2e;
#[path = "../room_summary_e2e.rs"]
mod room_summary_e2e;
#[path = "../routine_boundaries_n03_e2e.rs"]
mod routine_boundaries_n03_e2e;
#[path = "../schedule_calendar.rs"]
mod schedule_calendar;
#[path = "../security_fs_cors_repairing.rs"]
mod security_fs_cors_repairing;
#[path = "../session_chat_runner.rs"]
mod session_chat_runner;
#[path = "../session_delete_e2e.rs"]
mod session_delete_e2e;
#[path = "../session_git_permissions_e2e.rs"]
mod session_git_permissions_e2e;
#[path = "../session_role_policy_e2e.rs"]
mod session_role_policy_e2e;
#[path = "../session_tool_approval_e2e.rs"]
mod session_tool_approval_e2e;
#[path = "../settings_g48_e2e.rs"]
mod settings_g48_e2e;
#[path = "../settings_g49_e2e.rs"]
mod settings_g49_e2e;
#[path = "../setup_onboarding_api.rs"]
mod setup_onboarding_api;
#[path = "../setup_status_auth_invalidation_e2e.rs"]
mod setup_status_auth_invalidation_e2e;
#[path = "../skill_mcp_bridge_e2e.rs"]
mod skill_mcp_bridge_e2e;
#[path = "../skills_auto_loader_e2e.rs"]
mod skills_auto_loader_e2e;
#[path = "../slash_commands_g54_e2e.rs"]
mod slash_commands_g54_e2e;
#[path = "../smalls_parity_e2e.rs"]
mod smalls_parity_e2e;
#[path = "../ssh_attach_security.rs"]
mod ssh_attach_security;
#[path = "../starter_issues_e2e.rs"]
mod starter_issues_e2e;
#[path = "../stream_drain_resilience.rs"]
mod stream_drain_resilience;
#[path = "../tailscale_desired.rs"]
mod tailscale_desired;
#[path = "../tailscale_serve_pairing.rs"]
mod tailscale_serve_pairing;
#[path = "../triangulation_e2e.rs"]
mod triangulation_e2e;
#[path = "../turn_error_retryable_e2e.rs"]
mod turn_error_retryable_e2e;
#[path = "../suite/turn_results_e2e.rs"]
mod turn_results_e2e;
#[path = "../ui_design_skill_e2e.rs"]
mod ui_design_skill_e2e;
#[path = "../usage_af_run_breakdown_e2e.rs"]
mod usage_af_run_breakdown_e2e;
#[path = "../usage_initiator_kind_journey_e2e.rs"]
mod usage_initiator_kind_journey_e2e;
#[path = "../usage_ledger_e2e.rs"]
mod usage_ledger_e2e;
#[path = "../user_regression_cases.rs"]
mod user_regression_cases;
#[path = "../vault_crypto_opt_a.rs"]
mod vault_crypto_opt_a;
#[path = "../voice_g55_e2e.rs"]
mod voice_g55_e2e;
#[path = "../w7c_tier1_e2e.rs"]
mod w7c_tier1_e2e;
#[path = "../w8_ux_2b_e2e.rs"]
mod w8_ux_2b_e2e;
#[path = "../wave0_integration.rs"]
mod wave0_integration;
#[path = "../work_items_compaction_e2e.rs"]
mod work_items_compaction_e2e;
#[path = "../workbench_git_ahead_behind_and_turns.rs"]
mod workbench_git_ahead_behind_and_turns;
#[path = "../workbench_git_write_lease.rs"]
mod workbench_git_write_lease;
