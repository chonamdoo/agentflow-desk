#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"

BASE_REF="main"
ALLOW_LEGACY_TS=0
ALLOW_POLICY_UPDATE=0
STRICT_MODE=0
PRINT_SSOT=0
CHANGED_ONLY=0
PRINT_PLAN=0
ONLY_STAGE=""
COMPLETION_REPORT=""
STAGE10_TMP_REPORT=""
FULL_RUN=1
FULL_RUN_REASON=""
CHANGED_FILES_RAW=""
SELECTED_STAGES=" "
SELECTED_STAGE10_SUBSTEPS=" "
MODEL_COVERAGE_FILES=""
MODEL_COVERAGE_LOADED=0

if [ "${CI:-}" = "true" ]; then
  STRICT_MODE=1
fi

while [ "$#" -gt 0 ]; do
  case "$1" in
    --base)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "check-adr-ci.sh: --base requires a git ref" >&2
        exit 2
      fi
      BASE_REF="$2"
      shift 2
      ;;
    --allow-legacy-ts)
      ALLOW_LEGACY_TS=1
      shift
      ;;
    --allow-policy-update)
      ALLOW_POLICY_UPDATE=1
      shift
      ;;
    --strict)
      STRICT_MODE=1
      shift
      ;;
    --print-ssot)
      PRINT_SSOT=1
      shift
      ;;
    --changed-only)
      CHANGED_ONLY=1
      shift
      ;;
    --print-plan)
      PRINT_PLAN=1
      shift
      ;;
    --stage)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "check-adr-ci.sh: --stage requires a stage number or id" >&2
        exit 2
      fi
      ONLY_STAGE="$2"
      shift 2
      ;;
    --completion-report)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "check-adr-ci.sh: --completion-report requires a file path" >&2
        exit 2
      fi
      COMPLETION_REPORT="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: bash tools/check-adr-ci.sh [--base <git-ref>] [--allow-legacy-ts] [--allow-policy-update] [--strict] [--print-ssot] [--changed-only] [--print-plan] [--stage <num|id|pinned-af>] [--completion-report <file>]"
      exit 0
      ;;
    *)
      echo "check-adr-ci.sh: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

join_by() {
  local sep="$1"
  shift
  local out=""
  local item
  for item in "$@"; do
    if [ -z "$out" ]; then
      out="$item"
    else
      out="${out}${sep}${item}"
    fi
  done
  printf '%s' "$out"
}

join_stage10_pkgs() {
  local out=""
  local spec pkg extra_flags extra
  for spec in "$@"; do
    extra=""
    IFS='|' read -r pkg extra_flags extra <<< "$spec"
    if [ -z "$out" ]; then
      out="$pkg"
    else
      out="${out}+${pkg}"
    fi
  done
  printf '%s' "$out"
}

SERVER_MANIFEST_REL="server-rs/Cargo.toml"
GPUI_MANIFEST_REL="experiments/desk-gpui/Cargo.toml"
LINT_DIFF_REL="tools/lint-diff.sh"
ARCH_RULES_REL=".agent-flow/arch-rules.toml"
GENERATED_CONTRACTS_REL="app/apps/web/src/generated/contracts"
SPACING_TOKENS_SPEC_REL="design/tokens/spacing.json"
COLORS_TOKENS_SPEC_REL="design/tokens/colors.json"
PRIMITIVES_TOKENS_SPEC_REL="design/tokens/primitives.json"

SERVER_MANIFEST="$REPO_ROOT/$SERVER_MANIFEST_REL"
GPUI_MANIFEST="$REPO_ROOT/$GPUI_MANIFEST_REL"
LINT_DIFF_SCRIPT="$REPO_ROOT/$LINT_DIFF_REL"
ARCH_RULES_CONFIG="$REPO_ROOT/$ARCH_RULES_REL"
GENERATED_CONTRACTS_DIR="$REPO_ROOT/$GENERATED_CONTRACTS_REL"

ADR_LINT_PKG="af-adr-lint"
DESK_PROTOCOL_PKG="desk-protocol"
DESK_SERVER_PKG="af-desk-server"
DESK_SERVER_TEST_FEATURES=(--features test-support)
PINNED_AF_TEST_TARGET="pinned_af_capability_contract"
G1_WIRING_TEST_TARGET="g1_wiring_gate"
ARCH_LINT_PKG="af-arch-lint"
DESK_TOOLS_PKG="af-desk-tools"
JOURNEY_RUNNER_PKG="af-journey-runner"
PROTOCOL_PKG="af-protocol"
POLICY_PKG="af-policy"
DESK_PROTOCOL_E2E_TEST_TARGETS=(bots_write_scope_real_server_e2e setup_broken_real_server_e2e provider_cli_update_real_server_e2e c22_subagent_projection personal_management_real_server connectors_real_server_journey github_sdk_real_server_e2e project_add_real_server_e2e routine_dry_run_server_e2e think_session_real_server_e2e)
STAGE10_JOURNEY_RUNNER_E2E_TARGETS=(
  "j09_fake_cost"
  "journey_l1_core"
  "journey_l1_sandbox"
)
STAGE10_DESK_PROTOCOL_UNIT_TARGETS=(
  "bots_protocol"
  "cloud_remote_qa"
  "decision_card_hostile_fixtures"
  "genui_protocol"
  "health_studio_protocol"
  "protocol_integration"
  "protocol_unit"
  "realtime_sync_regressions"
)
STAGE10_SERVER_ISOLATED_E2E_TARGETS=(
  "account_failover_bot_e2e"
  "account_failover_session_e2e"
  "af_abort_target"
  "af_review_q2_e2e"
  "agent_config_unified_api"
  "agy_model_discovery"
  "agy_usage_probe"
  "artifact_security"
  "automations_engine_g05_g59_e2e"
  "automations_starter_templates_upcoming_e2e"
  "batch1_reads"
  "batch2_control_crud"
  "batch3_sessions_bots"
  "batch4_realtime_cutover"
  "bot_approvals_g10_e2e"
  "bot_browser_switch_e2e"
  "bot_tool_approval_execute_e2e"
  "bot_channel_owner_only"
  "bot_genui_g66_e2e"
  "bot_message_phase_e2e"
  "bot_runner_mcp_4axis"
  "bot_runtime_4axis_routes"
  "bot_skill_health_api"
  "bot_skills_g4_e2e"
  "bot_skills_g67_e2e"
  "bot_subagents_e2e"
  "bot_templates_g15_e2e"
  "bot_workflows_g11_g39_e2e"
  "bots_backup_onboarding_e2e"
  "bots_fail_closed"
  "bots_library_integrity"
  "browser_core_w14"
  "browser_live_e2e"
  "capability_contract"
  "channel_pairings_security"
  "channels_connectors_p3_e2e"
  "channels_ops_tickets_inbound_g32_e2e"
  "claude_session_isolation"
  "login_dirs_read_deny_e2e"
  "codebase_gardener_bot_e2e"
  "codeden_678_685_http"
  "codeden_679_provider_disable"
  "codeden_684_project_config_http"
  "completion_checks_e2e"
  "combo_e2e_matrix"
  "dark_factory_integration"
  "decision_evidence_e2e"
  "deep_drill_bot_e2e"
  "derived_sessions_e2e"
  "desk_doctor_cli"
  "desk_ux_reliability_wave_b"
  "everyday_think_sessions"
  "external_mcp_installs_e2e"
  "factory_admit_issue_key"
  "factory_followups_set_type_e2e"
  "factory_loop_e2e"
  "fix_rust_agy_codex_audit"
  "fix_rust_effort_validation"
  "gap_closure_integration"
  "github_cli_g34_g35_e2e"
  "history_paging"
  "host_boot_hold_and_adopt"
  "host_cli"
  "leader_ro_pm_e2e"
  "market_research_skill_e2e"
  "mcp_endpoint_spec"
  "mcp_p1_runtime_and_diff_e2e"
  "mcp_png_boundary"
  "mcp_security_p0"
  "mobile_auth_surface"
  "mobile_bot_chat_tailscale_e2e"
  "mobile_pair_e2e"
  "mobile_parity_e2e"
  "mobile_qa_contract"
  "model_switch_and_realtime_fixes"
  "no_comment_policy_e2e"
  "pm_session_perf_and_display"
  "proc_profiles_hardening"
  "progress_heartbeats_e2e"
  "project_add_diagnostic"
  "project_brief_mcp_e2e"
  "project_settings_clone_e2e"
  "projects_create_contract_e2e"
  "provider_account_probe_e2e"
  "publish_credential"
  "qa_arm_b_synthetic_verdicts"
  "qa_browser_cdp"
  "qa_build_binding_regression"
  "qa_commit_sha_and_artifact_g4"
  "qa_evidence_strict_contract"
  "qa_mobile_local_e2e"
  "qa_node_lease_and_room_dedup"
  "qa_node_security_and_artifacts"
  "qa_summary_e2e"
  "runtime_reliability_hardening"
  "schedule_calendar"
  "security_fs_cors_repairing"
  "self_improvement_api"
  "session_chat_runner"
  "session_tool_approval_e2e"
  "settings_g48_e2e"
  "settings_g49_e2e"
  "setup_onboarding_api"
  "skills_auto_loader_e2e"
  "slash_commands_g54_e2e"
  "smalls_parity_e2e"
  "ssh_attach_security"
  "stream_drain_resilience"
  "tailscale_desired"
  "tailscale_serve_pairing"
  "usage_initiator_kind_journey_e2e"
  "usage_ledger_e2e"
  "user_regression_cases"
  "vault_crypto_opt_a"
  "voice_g55_e2e"
  "w7c_tier1_e2e"
  "w8_ux_2b_e2e"
  "wave0_integration"
  "work_items_compaction_e2e"
  "workbench_git_ahead_behind_and_turns"
  "workbench_git_write_lease"
)
MODEL_MANIFEST_REL="design/model/Cargo.toml"
MODEL_MANIFEST="$REPO_ROOT/$MODEL_MANIFEST_REL"

SERVER_TEST_TARGETS=(
  "provider_conformance"
  "agy_ro_failclosed_e2e"
  "agy_review_home_e2e"
  "agy_multi_login_e2e"
  "bot_resume_reseed_e2e"
  "bot_compaction_source_e2e"
  "bot_write_scope_e2e"
  "af_delegation_and_room_reply_target_e2e"
  "af_delegation_completion_seal"
  "fix_rust_sessions_audit"
  "mcp_codemode_contract_e2e"
  "pm_swarm_home_routing_e2e"
  "pm_swarm_mcp_e2e"
  "pm_work_tasks_e2e"
  "room_skill_mcp_e2e"
  "agy_pm_sandbox_e2e"
  "dc3_grounding_wiring_e2e"
  "dc4_session_turn_origin"
  "project_agent_ci_env_e2e"
  "dc4_decision_metrics_e2e"
  "conversation_recall_cr1_e2e"
  "mobile_project_scope_e2e"
  "policy_shadow_e2e"
  "policy_stop_enforce_e2e"
  "policy_provider_model_enforce_e2e"
  "policy_api_e2e"
  "policy_autonomy_enforce_e2e"
  "policy_reject_and_protected_path_e2e"
  "session_git_permissions_e2e"
  "qa_lease_evidence_session_approver_e2e"
  "oncall_repro_class_b_off_claim_e2e"
  "qa_node_report_evidence_real_node_e2e"
  "af_projection_recovery_e2e"
  "projection_hot_journal_e2e"
  "response_style_redelivery_e2e"
  "turn_error_retryable_e2e"
  "chat_text_delivery_e2e"
  "setup_status_auth_invalidation_e2e"
  "mcp_filesystem_risk_tier_e2e"
  "git_dir_isolation"
  "git_status_provider_dirs_e2e"
  "af_op_permissions_e2e"
  "pr_merge_permissions_e2e"
  "af_start_model_selection"
  "af_cli_dynamic_capabilities_e2e"
  "usage_af_run_breakdown_e2e"
  "provider_cli_update_e2e"
  "claude_multi_login_e2e"
  "cli_auto_update_e2e"
  "multi_account_session_retention_e2e"
  "c51_todo_subagent_lifecycle"
  "fork_started_by_contract_e2e"
  "bot_upload_redesign_e2e"
  "starter_issues_e2e"
  "c37_usage_unknown_vs_zero_e2e"
  "aborted_run_token_usage_e2e"
  "session_role_policy_e2e"
  "session_delete_e2e"
  "provider_contract_n02_e2e"
  "provider_contract_execution_e2e"
  "room_n02_policy_order_e2e"
  "direct_api_binding_gate_e2e"
  "c48_project_agents_hooks_compaction_e2e"
  "lsp_manager_ls1_e2e"
  "lsp_manager_ls2_e2e"
  "lsp_manager_ls3_e2e"
  "lsp_manager_ls4_e2e"
  "lsp_swarm_advisory_ls8_e2e"
  "incidents_c36_e2e"
  "bot_dashboard_n01_e2e"
  "routine_boundaries_n03_e2e"
  "c53_swarm_parallel_retry_e2e"
  "review_quota_db_adapter"
  "project_materials_e2e"
  "review_entitlement_race"
  "review_round_parallel_merge_gate"
  "lsp_manager_ls7_e2e"
  "personal_connector_read"
  "personal_oauth_lifecycle"
  "personal_gmail_read"
  "personal_workflow_read"
  "personal_chat_read"
  "personal_calendar_availability"
  "personal_management"
  "personal_slack_read"
  "personal_imap_read"
  "personal_browser_read"
  "personal_browser_handoff"
  "personal_device_query"
  "personal_action_approval"
  "personal_calendar_create"
  "personal_reply_send"
  "personal_host_recovery"
  "personal_assistant_e2e"
  "personal_assist_e2e"
  "personal_assist_release_e2e"
  "bot_delete_resend_e2e"
  "codex_multi_login_e2e"
  "provider_headroom_e2e"
  "cache_prefix_hygiene"
  "decision_card_hostile_fixtures"
  "ui_design_skill_e2e"
)

SERVER_LIB_TEST_FILTERS=(
  "creating_a_plan_closes_repro_requests"
  "resolve_bot_turn_permission"
  "resolved_permission_for_bot_turn"
  "classify_bot_cwd"
  "classify_executed_cwd"
  "repo_cwd"
  "turn_failover_history"
  "ensure_provider_supports_permission"
  "bot_workspace_write"
  "decision_grounding"
  "session_genui"
  "file_line_check"
  "owner_input"
  "decision_metrics"
  "conversation_grounding"
  "prompt_compaction"
  "routes_batch3::room_summary::tests::"
  "room_runner::tests::summary_"
  "room_runner::tests::shared_transcript_drops_pre_summary"
  "room_runner::tests::repeated_compaction"
  "policy_shadow"
  "classify_cli_turn_error_auth_fixtures"
  "parses_logged_out_claude_2_1_345"
  "routes_personal_assist::tests::"
  "worktree_identity"
  "worktree_retirement"
  "worktree_removal"
  "retire_by_identity"
  "every_registered_provider_declares_guardable_dirs_and_credential_env_vars"
  "every_provider_settings_dir_is_protected_and_lookalikes_stay_allowed"
  "every_provider_settings_dir_is_hidden_and_lookalikes_stay_visible"
  "skill_probe_child_keeps_plain_env_and_drops_every_provider_credential"
  "session_isolation_denies_every_other_provider_settings_dir_but_not_its_own"
  "default_policy_refuses_a_turn_without_other_provider_dirs"
  "external_mcp_env_cannot_redirect_any_provider_profile_dir"
  "hard_deny_blocks_every_provider_credential_file_only"
  "protected_scope_blocks_every_registered_provider_settings_dir_under_home"
  "providers::tests::chat_text::"
  "headless_worker_receives_the_first_input"
  "legacy_subagent_pass_sends_chat_text_as_written"
  "role_scope_wrap_keeps_the_turn_input"
  "claude_prompt_is_delivered_once_by_stdin"
)

G1_SERVER_PKGS=(
  "$DESK_SERVER_PKG"
  "$DESK_TOOLS_PKG"
  "$JOURNEY_RUNNER_PKG"
)

STAGE10_CARGO_TEST_SPECS=(
  "$DESK_TOOLS_PKG|"
  "$JOURNEY_RUNNER_PKG|--lib --bins"
  "$POLICY_PKG|"
  "$PROTOCOL_PKG|"
  "af-desk-db|--lib --test pm_swarm_db --test post_merge_watch_db --test af_delegate_tool_gate --test project_brief_read --test dc4_conversation_refs --test provider_allowlist_seed --test property_storage --test direct_api_harness_binding --test bot_answer_source --test qa_oncall_repro_db --test qa_cancel_ack_db --test provider_account_key_generation --test qa_report_evidence_db --test qa_oncall_repro_followups_db --test direct_api_owner_only_chat --test session_work_key_conflicts --test bot_genui_db --test bot_home_skills --test bot_message_phase --test bot_policy_decide --test bot_resume_reseed --test bot_runtime_4axis --test bot_skill_health --test bot_templates_db --test bot_turn_context --test channel_pairings_db --test codeden_678_685 --test completion_checks_db --test db_batch2_writes --test db_batch3_sessions_bots --test db_migrations_and_reads --test desk_retention --test doctor_probe --test factory_schema --test global_search_pagination --test migrations_location --test no_comment_policy_db --test project_agent_ci_env_db --test project_config_684 --test qa_lease_and_room_db --test qa_summary_skills_p0 --test self_improvement_redaction --test tool_guardrails_and_computer_scope --test usage_cache_metrics --test usage_initiator_kind"
  "af-vault|--test keychain_file --test vault_opt_a"
  "af-tamper-verdict|"
  "af-arch-lint|--test execution_sites_policy_matrix --test agy_terms_rules_matrix --test arch_lint --test routing_boundary --test rust_module_graph_adapter --test secret_prefix_ssot_matrix"
  "$DESK_SERVER_PKG|--test room_runner_e2e --test room_summary_e2e --test triangulation_e2e --test qa_codemode_mcp_e2e --test property_suite --test provider_account_api_key --bin desk-doctor"
  "af-review-gate|--lib --bin af-review-gate --test attribute --test calibrate --test shadow_and_breaker --test eval_b8 --test golden_set --test metrics_breaker --test review_gate --test tier_eligibility"
  "af-factory-core|--test checks_limits_and_metrics --test regression --test state_machine_and_plan"
  "af-redact|--lib --test corpus --test png_corpus"
  "af-skills-sync|--lib --test list_pages --test sync_identity --test sync_matrix"
  "af-factory-eval|--lib"
  "af-shadow-verifier|--lib --bin af-shadow-verifier"
  "af-skill-bundle|--lib --test auto_resolve_and_verify --test publish_gate --test signing --test skill_bundle --test store"
  "af-skills-mcp|--test auto_search_and_verify --test catalog_overlap --test local_http --test native_sep2640 --test skills_mcp --test store"
  "af-qa-node|--test qa_node_cli_e2e"
)

STAGE10_DEV_PYTHON_FILES=(
  "deploy/vm/afdesk-release.py"
  "deploy/vm/test-release.py"
  "native/computer-use-macos/IntegrationTests/background_button.py"
  "native/computer-use-macos/IntegrationTests/replay_background.py"
  "tools/dev-check.py"
  "tools/generate-bot-profiles.py"
  "tools/reclaim-merged.py"
  "tools/run-android-shell-approvals-v9.py"
  "tools/test-dev-check.py"
  "tools/test-reclaim-merged.py"
)

G1_SERVER_PKGS_SUMMARY="$(join_by '+' ${G1_SERVER_PKGS[@]+"${G1_SERVER_PKGS[@]}"})"
SERVER_TEST_TARGETS_SUMMARY="$(join_by '+' ${SERVER_TEST_TARGETS[@]+"${SERVER_TEST_TARGETS[@]}"})"
SERVER_LIB_TEST_FILTERS_SUMMARY="$(join_by '+' ${SERVER_LIB_TEST_FILTERS[@]+"${SERVER_LIB_TEST_FILTERS[@]}"})"
STAGE10_PKGS_SUMMARY="$(join_stage10_pkgs ${STAGE10_CARGO_TEST_SPECS[@]+"${STAGE10_CARGO_TEST_SPECS[@]}"})"
STAGE10_JOURNEY_RUNNER_E2E_SUMMARY="$(join_by '+' ${STAGE10_JOURNEY_RUNNER_E2E_TARGETS[@]+"${STAGE10_JOURNEY_RUNNER_E2E_TARGETS[@]}"})"
STAGE10_DESK_PROTOCOL_UNIT_SUMMARY="$(join_by '+' ${STAGE10_DESK_PROTOCOL_UNIT_TARGETS[@]+"${STAGE10_DESK_PROTOCOL_UNIT_TARGETS[@]}"})"
STAGE10_SERVER_ISOLATED_E2E_SUMMARY="$(join_by '+' ${STAGE10_SERVER_ISOLATED_E2E_TARGETS[@]+"${STAGE10_SERVER_ISOLATED_E2E_TARGETS[@]}"})"

ci_test_run() {
  local manifest="$1" pkg="$2"
  shift 2
  [ "$pkg" != "$DESK_SERVER_PKG" ] || set -- "${DESK_SERVER_TEST_FEATURES[@]}" ${1+"$@"}
  CI_TEST_RUNS+=("${manifest}|${pkg}|flags:$(join_by '+' ${1+"$@"})")
}

build_ci_test_args() {
  local target spec pkg extra_flags
  local -a flag_arr
  SERVER_TEST_ARGS=()
  for target in "${SERVER_TEST_TARGETS[@]}"; do
    SERVER_TEST_ARGS+=(--test "$target")
  done
  SERVER_LIB_TEST_ARGS=(--lib -- "${SERVER_LIB_TEST_FILTERS[@]}")
  FOURTH_PROVIDER_TEST_ARGS=(--features synthetic-provider --test fourth_provider_e2e)
  STAGE10_JOURNEY_RUNNER_E2E_ARGS=()
  for target in "${STAGE10_JOURNEY_RUNNER_E2E_TARGETS[@]}"; do
    STAGE10_JOURNEY_RUNNER_E2E_ARGS+=(--test "$target")
  done
  STAGE10_DESK_PROTOCOL_UNIT_ARGS=()
  for target in "${STAGE10_DESK_PROTOCOL_UNIT_TARGETS[@]}"; do
    STAGE10_DESK_PROTOCOL_UNIT_ARGS+=(--test "$target")
  done
  STAGE10_SERVER_ISOLATED_E2E_ARGS=()
  for target in "${STAGE10_SERVER_ISOLATED_E2E_TARGETS[@]}"; do
    STAGE10_SERVER_ISOLATED_E2E_ARGS+=(--test "$target")
  done
  STAGE11_SERVER_TEST_ARGS=(--test "$G1_WIRING_TEST_TARGET")
  STAGE11_GPUI_TEST_ARGS=()
  for target in "${DESK_PROTOCOL_E2E_TEST_TARGETS[@]}"; do
    STAGE11_GPUI_TEST_ARGS+=(--test "$target")
  done

  CI_TEST_RUNS=()
  ci_test_run "$SERVER_MANIFEST_REL" "$ADR_LINT_PKG"
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" "${SERVER_TEST_ARGS[@]}"
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" "${SERVER_LIB_TEST_ARGS[@]}"
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" "${FOURTH_PROVIDER_TEST_ARGS[@]}"
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" --test "$PINNED_AF_TEST_TARGET"
  for spec in "${STAGE10_CARGO_TEST_SPECS[@]}"; do
    IFS='|' read -r pkg extra_flags <<< "$spec"
    flag_arr=()
    read -r -a flag_arr <<< "$extra_flags"
    ci_test_run "$SERVER_MANIFEST_REL" "$pkg" ${flag_arr[@]+"${flag_arr[@]}"}
  done
  ci_test_run "$SERVER_MANIFEST_REL" "$JOURNEY_RUNNER_PKG" "${STAGE10_JOURNEY_RUNNER_E2E_ARGS[@]}"
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" "${STAGE10_SERVER_ISOLATED_E2E_ARGS[@]}"
  ci_test_run "$GPUI_MANIFEST_REL" "$DESK_PROTOCOL_PKG" --test property_client
  ci_test_run "$GPUI_MANIFEST_REL" "$DESK_PROTOCOL_PKG" "${STAGE10_DESK_PROTOCOL_UNIT_ARGS[@]}"
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" "${STAGE11_SERVER_TEST_ARGS[@]}"
  ci_test_run "$GPUI_MANIFEST_REL" "$DESK_PROTOCOL_PKG" --lib "${STAGE11_GPUI_TEST_ARGS[@]}"
}

CI_STAGE_INVENTORY=(
  "1|af_adr_lint|run_stage_1|af-adr-lint Rust self-test suite|${SERVER_MANIFEST_REL}:${ADR_LINT_PKG}"
  "2|adr_diff_lint|run_stage_2|ADR diff + manifest lint|${LINT_DIFF_REL}"
  "3|rustfmt_changed|run_stage_3|rustfmt --edition 2024 --check on changed .rs files|rustfmt"
  "4|clippy_server_rs|run_stage_4|cargo clippy (server-rs workspace)|${SERVER_MANIFEST_REL}:--workspace"
  "5|clippy_desk_protocol|run_stage_5|cargo clippy (desk-protocol)|${GPUI_MANIFEST_REL}:${DESK_PROTOCOL_PKG}"
  "6|gate_g1|run_stage_6|Gate G1: Rust release sizes, Rust < Bun/Node bench, and server budgets|${SERVER_MANIFEST_REL}:${G1_SERVER_PKGS_SUMMARY}"
  "7|repo_guards|run_stage_7|Rust repo guards|${LINT_DIFF_REL}"
  "8|provider_conformance|run_stage_8|provider conformance + bot permission e2e suites|${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${SERVER_TEST_TARGETS_SUMMARY}::${SERVER_LIB_TEST_FILTERS_SUMMARY}"
  "9|af_arch_lint|run_stage_9|af-arch-lint architecture boundary & meta-policy gate|${SERVER_MANIFEST_REL}:${ARCH_LINT_PKG},${ARCH_RULES_REL}"
  "10|desk_tools_and_zero_python|run_stage_10|af-desk-tools offline deterministic self-tests, contract parity, model drift & zero-python gate|git:zero-python,${SERVER_MANIFEST_REL}:${STAGE10_PKGS_SUMMARY},${SERVER_MANIFEST_REL}:${JOURNEY_RUNNER_PKG}::${STAGE10_JOURNEY_RUNNER_E2E_SUMMARY},${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${STAGE10_SERVER_ISOLATED_E2E_SUMMARY},${GPUI_MANIFEST_REL}:${DESK_PROTOCOL_PKG}::property_client+${STAGE10_DESK_PROTOCOL_UNIT_SUMMARY},app:vitest@codeden/web+@codeden/contracts,app/apps/web/e2e/property-marketplace.journey.ts,app/apps/web/e2e/bots-c55-memory-live.spec.ts,${GENERATED_CONTRACTS_REL},${SPACING_TOKENS_SPEC_REL},${COLORS_TOKENS_SPEC_REL},${PRIMITIVES_TOKENS_SPEC_REL},${MODEL_MANIFEST_REL}:check_model_drift"
  "11|release_wiring_ratchet|run_stage_11|Release wiring & audit ratchet (G1/G3/G5 --release) + desk-protocol real-server e2e|${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${G1_WIRING_TEST_TARGET}+${DESK_TOOLS_PKG},${GPUI_MANIFEST_REL}:${DESK_PROTOCOL_PKG}::lib+$(join_by '+' "${DESK_PROTOCOL_E2E_TEST_TARGETS[@]}")"
  "12|journeys_and_redlist|run_stage_12|Journeys (report-only) & red-list --expect-fail gate|${SERVER_MANIFEST_REL}:${JOURNEY_RUNNER_PKG}+${DESK_SERVER_PKG},tests/journeys,tests/journeys-redlist"
)

TOTAL_STAGES="${#CI_STAGE_INVENTORY[@]}"

CI_KNOWN_TOP_LEVEL_ENTRIES=(
  "app/"
  "deploy/"
  "design/"
  "docs/"
  "evidence/"
  "experiments/"
  "mobile/"
  "native/"
  "server-rs/"
  "skills/"
  "tests/"
  "tools/"
  ".agents/"
  ".claude/"
  ".codex/"
  "AGENTS.md"
  "CLAUDE.md"
  "README.md"
  "REVIEW.md"
  "THIRD_PARTY_NOTICES.md"
)

CI_GLOBAL_FULL_RUN_PATTERNS=(
  "tools/check-adr-ci.sh"
  "tools/test-check-adr-ci-ssot.sh"
  "tools/lint-diff.sh"
  ".github/workflows/"
  ".agent-flow/"
  "Cargo.lock"
  "*/Cargo.lock"
)

CI_STAGE_INPUT_RULES=(
  "1|af_adr_lint|server-rs/crates/af-adr-lint/,server-rs/Cargo.toml"
  "2|adr_diff_lint|always"
  "3|rustfmt_changed|*.rs"
  "4|clippy_server_rs|server-rs/"
  "5|clippy_desk_protocol|experiments/desk-gpui/crates/desk-protocol/,experiments/desk-gpui/Cargo.toml,server-rs/crates/af-protocol/"
  "6|gate_g1|server-rs/,app/packages/contracts/src/evidence-sha256.ts"
  "7|repo_guards|always"
  "8|provider_conformance|server-rs/"
  "9|af_arch_lint|server-rs/,experiments/desk-gpui/,app/apps/,skills/skills.lock.json,skills/desk/control-desk/,skills/desk/codebase-gardener/,docs/qa/desk-feature-map.md"
  "10|desk_tools_and_zero_python|substeps"
  "11|release_wiring_ratchet|server-rs/,experiments/desk-gpui/crates/desk-protocol/,experiments/desk-gpui/Cargo.toml,tools/g1-wiring-pending.txt,tools/g2-contract-pending.txt,tools/g3-settings-pending.txt,tools/g3-settings-registry.json,tools/g5-release-pending.txt,tools/g5-release-audit.json"
  "12|journeys_and_redlist|server-rs/,tests/journeys/,tests/journeys-redlist/"
)

CI_STAGE10_SUBSTEP_RULES=(
  "zero_python|always"
  "server_crates|server-rs/"
  "desk_protocol_unit|experiments/desk-gpui/crates/desk-protocol/,experiments/desk-gpui/Cargo.toml,server-rs/crates/af-protocol/,server-rs/crates/af-policy/"
  "web_unit|app/"
  "web_build|app/"
  "web_server_e2e|server-rs/,app/apps/web/e2e/,app/packages/contracts/"
  "server_e2e|server-rs/,tests/journeys/"
  "gen_ts_contracts|server-rs/crates/af-protocol/,server-rs/crates/af-policy/,server-rs/crates/af-desk-tools/,server-rs/Cargo.toml,app/apps/web/src/generated/contracts/"
  "gen_spacing_tokens|design/tokens/spacing.json,app/apps/web/src/styles/generated-spacing.css,app/apps/web/src/index.css,experiments/desk-gpui/crates/desk-gpui/src/generated_spacing.rs,experiments/desk-gpui/crates/desk-gpui/src/theme.rs,mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt,mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt,mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift,mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift,server-rs/crates/af-desk-tools/,server-rs/Cargo.toml"
  "gen_design_tokens|design/tokens/colors.json,design/tokens/primitives.json,app/apps/web/src/styles/generated-tokens.css,app/apps/web/src/index.css,experiments/desk-gpui/crates/desk-gpui/src/generated_tokens.rs,experiments/desk-gpui/crates/desk-gpui/src/theme.rs,mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowTokens.kt,mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt,mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowTokens.swift,mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift,server-rs/crates/af-desk-tools/,server-rs/Cargo.toml"
  "gallery_tokens|design/tokens/,design/ui/agentflow/,docs/design/agentflow-1215/,mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedMobileDepth.kt,mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedMobileDepth.swift,mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowShell.swift"
  "fixture_list|app/,design/,experiments/,mobile/,native/,server-rs/,tools/local-verification/,tools/verify-property-mutations.sh"
  "contract_parity|server-rs/crates/af-protocol/,server-rs/crates/af-policy/,server-rs/crates/af-desk-tools/,server-rs/Cargo.toml,app/apps/web/src/generated/contracts/,app/packages/contracts/src/,tools/g2-contract-pending.txt"
  "feature_map|docs/qa/desk-feature-map.md,skills/desk/control-desk/,app/apps/web/src/,experiments/desk-gpui/crates/desk-gpui/src/,mobile/ios/,mobile/android/,server-rs/crates/af-desk-server/src/,server-rs/crates/af-desk-tools/,server-rs/Cargo.toml,tools/feature-map-unmapped-web-controls-pending.txt,tools/ci-unrun-tests-pending.txt,tests/journeys/,tests/journeys-redlist/"
  "model_drift|design/model/,coverage-tsv"
)

path_matches_entry() {
  local path="$1" entry="$2"
  case "$entry" in
    always)
      return 0
      ;;
    \**)
      case "$path" in
        $entry) return 0 ;;
      esac
      ;;
    */)
      case "$path" in
        "${entry}"*) return 0 ;;
      esac
      ;;
    *)
      if [ "$path" = "$entry" ]; then
        return 0
      fi
      ;;
  esac
  return 1
}

path_is_known_top_level() {
  local path="$1" entry
  for entry in "${CI_KNOWN_TOP_LEVEL_ENTRIES[@]}"; do
    if path_matches_entry "$path" "$entry"; then
      return 0
    fi
  done
  return 1
}

path_matches_rule_csv() {
  local path="$1" csv="$2" entry
  local old_ifs="$IFS"
  IFS=','
  for entry in $csv; do
    IFS="$old_ifs"
    if [ "$entry" = "coverage-tsv" ]; then
      if path_in_model_coverage "$path"; then
        return 0
      fi
    elif path_matches_entry "$path" "$entry"; then
      return 0
    fi
    IFS=','
  done
  IFS="$old_ifs"
  return 1
}

load_model_coverage_files() {
  if [ "$MODEL_COVERAGE_LOADED" -eq 1 ]; then
    return 0
  fi
  if [ "$MODEL_COVERAGE_LOADED" -eq 2 ]; then
    return 1
  fi
  local cov_path="$REPO_ROOT/design/model/coverage.tsv"
  if [ ! -f "$cov_path" ]; then
    MODEL_COVERAGE_LOADED=2
    return 1
  fi
  MODEL_COVERAGE_FILES="$(awk -F'\t' 'NR>1 && $3!="-" && $3!="" { n=split($3, a, ","); for (i=1; i<=n; i++) { gsub(/^[[:space:]]+|[[:space:]]+$/, "", a[i]); if (a[i] != "") print a[i] } }' "$cov_path")"
  MODEL_COVERAGE_LOADED=1
  return 0
}

path_in_model_coverage() {
  local path="$1"
  if ! load_model_coverage_files; then
    return 0
  fi
  grep -Fxq -- "$path" <<< "$MODEL_COVERAGE_FILES"
}

stage_is_selected() {
  local stage_num="$1"
  [ "$FULL_RUN" -eq 1 ] && return 0
  case "$SELECTED_STAGES" in
    *" ${stage_num} "*) return 0 ;;
  esac
  return 1
}

stage10_substep_is_selected() {
  local substep_id="$1"
  [ "$FULL_RUN" -eq 1 ] && return 0
  case "$SELECTED_STAGE10_SUBSTEPS" in
    *" ${substep_id} "*) return 0 ;;
  esac
  return 1
}

changed_files_match_rule() {
  local csv="$1" rel_path
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    if path_matches_rule_csv "$rel_path" "$csv"; then
      printf '%s' "$rel_path"
      return 0
    fi
  done <<EOF
$CHANGED_FILES_RAW
EOF
  return 1
}

select_stage() {
  local stage_num="$1"
  case "$SELECTED_STAGES" in
    *" ${stage_num} "*) return 0 ;;
  esac
  SELECTED_STAGES="${SELECTED_STAGES}${stage_num} "
}

select_stage10_substep() {
  local substep_id="$1"
  case "$SELECTED_STAGE10_SUBSTEPS" in
    *" ${substep_id} "*) return 0 ;;
  esac
  SELECTED_STAGE10_SUBSTEPS="${SELECTED_STAGE10_SUBSTEPS}${substep_id} "
}

compute_changed_plan() {
  FULL_RUN=0
  FULL_RUN_REASON=""
  SELECTED_STAGES=" "
  SELECTED_STAGE10_SUBSTEPS=" "

  local merge_base
  if ! merge_base="$(git -C "$REPO_ROOT" -c core.quotepath=false merge-base "$BASE_REF" HEAD 2>/dev/null)" || [ -z "$merge_base" ]; then
    FULL_RUN=1
    FULL_RUN_REASON="cannot resolve merge-base for $BASE_REF"
    return 0
  fi

  if ! CHANGED_FILES_RAW="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only "$merge_base" 2>/dev/null)"; then
    FULL_RUN=1
    FULL_RUN_REASON="git diff failed from merge-base $merge_base"
    return 0
  fi

  local rel_path trigger
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    for trigger in "${CI_GLOBAL_FULL_RUN_PATTERNS[@]}"; do
      if path_matches_entry "$rel_path" "$trigger"; then
        FULL_RUN=1
        FULL_RUN_REASON="global trigger changed: $rel_path"
        return 0
      fi
    done
    if ! path_is_known_top_level "$rel_path"; then
      FULL_RUN=1
      FULL_RUN_REASON="unknown path or top-level entry: $rel_path"
      return 0
    fi
  done <<EOF
$CHANGED_FILES_RAW
EOF

  local rule substep_id csv
  for rule in "${CI_STAGE10_SUBSTEP_RULES[@]}"; do
    IFS='|' read -r substep_id csv <<< "$rule"
    if [ "$csv" = "always" ] || changed_files_match_rule "$csv" >/dev/null; then
      select_stage10_substep "$substep_id"
    fi
  done

  local stage_num stage_id
  for rule in "${CI_STAGE_INPUT_RULES[@]}"; do
    IFS='|' read -r stage_num stage_id csv <<< "$rule"
    if [ "$csv" = "always" ]; then
      select_stage "$stage_num"
    elif [ "$csv" = "substeps" ]; then
      if [ "$SELECTED_STAGE10_SUBSTEPS" != " " ]; then
        select_stage "$stage_num"
      fi
    elif changed_files_match_rule "$csv" >/dev/null; then
      select_stage "$stage_num"
    fi
  done

  if stage_is_selected 11 && ! stage_is_selected 6; then
    select_stage 6
  fi
  if stage_is_selected 12 && ! stage_is_selected 6; then
    select_stage 6
  fi
}

print_changed_plan() {
  local need_rust_cache=0 need_gpui_cache=0 need_node=0 need_pnpm=0 need_bun=0
  if [ "$FULL_RUN" -eq 1 ]; then
    need_rust_cache=1
    need_gpui_cache=1
    need_node=1
    need_pnpm=1
    need_bun=1
  else
    local s
    for s in 1 4 6 8 9 11 12; do
      if stage_is_selected "$s"; then
        need_rust_cache=1
        break
      fi
    done
    local sub
    for sub in server_crates web_server_e2e server_e2e gen_ts_contracts gen_spacing_tokens gen_design_tokens contract_parity feature_map model_drift; do
      if stage10_substep_is_selected "$sub"; then
        need_rust_cache=1
        break
      fi
    done
    if stage_is_selected 5 || stage_is_selected 11 || stage10_substep_is_selected desk_protocol_unit; then
      need_gpui_cache=1
    fi
    if stage_is_selected 6; then
      need_node=1
      need_bun=1
    fi
    for sub in web_unit web_build web_server_e2e gallery_tokens fixture_list; do
      if stage10_substep_is_selected "$sub"; then
        need_node=1
        break
      fi
    done
    for sub in web_unit web_build web_server_e2e; do
      if stage10_substep_is_selected "$sub"; then
        need_pnpm=1
        break
      fi
    done
  fi
  echo "full_run=${FULL_RUN}"
  echo "need_rust_cache=${need_rust_cache}"
  echo "need_gpui_cache=${need_gpui_cache}"
  echo "need_node=${need_node}"
  echo "need_pnpm=${need_pnpm}"
  echo "need_bun=${need_bun}"
}

require_nonempty_unique_list() {
  local label="$1"
  shift
  if [ "$#" -eq 0 ]; then
    echo "check-adr-ci.sh: SSOT validation failed (empty list: $label)" >&2
    exit 1
  fi
  local seen=$'\n'
  local item
  for item in "$@"; do
    if [ -z "$item" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (empty item in $label)" >&2
      exit 1
    fi
    case "$seen" in
      *$'\n'"$item"$'\n'*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate '$item' in $label)" >&2
        exit 1
        ;;
    esac
    seen="${seen}${item}"$'\n'
  done
}

resolve_server_target_dir() {
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    printf '%s' "$CARGO_TARGET_DIR"
  else
    printf '%s' "$REPO_ROOT/server-rs/target"
  fi
}

run_stage_1() {
  cargo test --manifest-path "$SERVER_MANIFEST" -p "$ADR_LINT_PKG"
}

run_stage_2() {
  if [ ! -f "$LINT_DIFF_SCRIPT" ]; then
    echo "check-adr-ci.sh: Stage 2 failed (missing $LINT_DIFF_SCRIPT)" >&2
    exit 1
  fi
  local -a lint_args
  lint_args=(--base "$BASE_REF" --check-manifests --check-design-tokens --check-pending-zero --check-dead-writes --dead-write-mode ratchet)
  if [ "$ALLOW_LEGACY_TS" -eq 1 ]; then
    lint_args+=(--allow-legacy-ts)
  fi
  sh "$LINT_DIFF_SCRIPT" "${lint_args[@]}"
}

run_stage_3() {
  local merge_base
  merge_base="$(git -C "$REPO_ROOT" -c core.quotepath=false merge-base "$BASE_REF" HEAD)"
  if [ -z "$merge_base" ]; then
    echo "check-adr-ci.sh: git merge-base failed for $BASE_REF" >&2
    exit 2
  fi
  local changed_files_raw
  changed_files_raw="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only --diff-filter=ACMR "$merge_base")"
  local -a changed_rs=()
  local rel_path
  while IFS= read -r rel_path; do
    case "$rel_path" in
      *.rs)
        if [ -f "$REPO_ROOT/$rel_path" ]; then
          changed_rs+=("$REPO_ROOT/$rel_path")
        fi
        ;;
    esac
  done <<EOF
$changed_files_raw
EOF

  if [ "${#changed_rs[@]}" -gt 0 ]; then
    local rustfmt_failed=0
    local rs_file
    local fmt_out
    for rs_file in "${changed_rs[@]}"; do
      fmt_out=""
      if ! fmt_out="$(rustfmt --edition 2024 --check < "$rs_file")"; then
        rustfmt_failed=1
      fi
      if [ -n "$fmt_out" ]; then
        echo "Diff in $rs_file:"
        printf '%s\n' "$fmt_out"
        rustfmt_failed=1
      fi
    done
    if [ "$rustfmt_failed" -ne 0 ]; then
      exit 1
    fi
  else
    echo "[stage 3/${TOTAL_STAGES}] no changed .rs files"
  fi
}

desk_server_test() {
  cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$DESK_SERVER_PKG" "${DESK_SERVER_TEST_FEATURES[@]}" "$@"
}

run_stage_4() {
  cargo clippy --manifest-path "$SERVER_MANIFEST" --workspace --tests --features "$DESK_SERVER_PKG/test-support" -- -D warnings
}

run_stage_5() {
  cargo clippy --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" --tests -- -D warnings
}

run_stage_6() {
  local -a server_pkg_args=()
  local pkg
  for pkg in "${G1_SERVER_PKGS[@]}"; do
    server_pkg_args+=(-p "$pkg")
  done
  cargo build --locked --manifest-path "$SERVER_MANIFEST" "${server_pkg_args[@]}" --release

  local server_target_dir
  server_target_dir="$(resolve_server_target_dir)"
  local desk_tools_bin="$server_target_dir/release/$DESK_TOOLS_PKG"

  local -a gate_args=(size-speed-gate --repo-root "$REPO_ROOT" --server-target-dir "$server_target_dir")
  if [ "$STRICT_MODE" -eq 1 ]; then
    gate_args+=(--strict)
  else
    if ! command -v bun >/dev/null 2>&1; then
      gate_args+=(--allow-missing-bun)
    fi
    if ! command -v node >/dev/null 2>&1; then
      gate_args+=(--allow-missing-node)
    fi
  fi

  if [ ! -x "$desk_tools_bin" ]; then
    echo "check-adr-ci.sh: Stage 6 failed (missing executable $desk_tools_bin)" >&2
    exit 1
  fi

  "$desk_tools_bin" "${gate_args[@]}"
}

run_stage_7() {
  if [ ! -f "$LINT_DIFF_SCRIPT" ]; then
    echo "check-adr-ci.sh: Stage 7 failed (missing $LINT_DIFF_SCRIPT)" >&2
    exit 1
  fi
  sh "$LINT_DIFF_SCRIPT" --repo-root "$REPO_ROOT" --check-repo-guards --repo-guards-base "$BASE_REF"
}

run_stage_8() {
  local filter listed
  for filter in "${SERVER_LIB_TEST_FILTERS[@]}"; do
    listed="$(desk_server_test --lib -- "$filter" --list)"
    case "$listed" in
      *": test"*) ;;
      *)
        echo "check-adr-ci.sh: Stage 8 failed (lib test filter matches no test: $filter)" >&2
        exit 1
        ;;
    esac
  done
  desk_server_test "${SERVER_TEST_ARGS[@]}"
  desk_server_test "${SERVER_LIB_TEST_ARGS[@]}"
  desk_server_test "${FOURTH_PROVIDER_TEST_ARGS[@]}"
}

run_stage_9() {
  local -a arch_lint_args=(check --repo-root "$REPO_ROOT" --config "$ARCH_RULES_CONFIG")
  if [ -n "$BASE_REF" ]; then
    if ! git -C "$REPO_ROOT" rev-parse --verify "${BASE_REF}^{commit}" >/dev/null 2>&1; then
      echo "check-adr-ci.sh: Stage 9 failed (invalid --base ref: $BASE_REF)" >&2
      exit 2
    fi
    arch_lint_args+=(--base "$BASE_REF")
  fi
  if [ "$ALLOW_POLICY_UPDATE" -eq 1 ]; then
    arch_lint_args+=(--allow-policy-update)
  fi
  cargo run --quiet --manifest-path "$SERVER_MANIFEST" -p "$ARCH_LINT_PKG" --bin "$ARCH_LINT_PKG" -- "${arch_lint_args[@]}"
}

stage10_is_dev_python_file() {
  local candidate="$1" allowed
  for allowed in ${STAGE10_DEV_PYTHON_FILES[@]+"${STAGE10_DEV_PYTHON_FILES[@]}"}; do
    if [ "$candidate" = "$allowed" ]; then
      return 0
    fi
  done
  return 1
}

check_stage10_dev_python_files() {
  local tracked_py_files py_file
  local unlisted_py_files="" missing_py_files=""
  tracked_py_files="$(git -C "$REPO_ROOT" ls-files '*.py')"
  while IFS= read -r py_file; do
    if [ -n "$py_file" ] && ! stage10_is_dev_python_file "$py_file"; then
      unlisted_py_files="${unlisted_py_files}${py_file}"$'\n'
    fi
  done <<< "$tracked_py_files"
  for py_file in ${STAGE10_DEV_PYTHON_FILES[@]+"${STAGE10_DEV_PYTHON_FILES[@]}"}; do
    if ! grep -Fxq -- "$py_file" <<< "$tracked_py_files" || [ ! -f "$REPO_ROOT/$py_file" ]; then
      missing_py_files="${missing_py_files}${py_file}"$'\n'
    fi
  done
  if [ -n "$unlisted_py_files" ]; then
    echo "check-adr-ci.sh: Stage 10 failed (tracked Python files found outside the ADR-0019 development allowlist):" >&2
    printf '%s' "$unlisted_py_files" >&2
    exit 1
  fi
  if [ -n "$missing_py_files" ]; then
    echo "check-adr-ci.sh: Stage 10 failed (ADR-0019 development Python allowlist names missing files, untracked or absent):" >&2
    printf '%s' "$missing_py_files" >&2
    exit 1
  fi
}

run_stage_10() {
  local run_all=1
  if [ "$CHANGED_ONLY" -eq 1 ] && [ "$FULL_RUN" -eq 0 ]; then
    run_all=0
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected zero_python; then
    check_stage10_dev_python_files
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep zero_python (no changed files match inputs)"
  fi

  local spec pkg extra_flags
  local -a flag_arr
  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected server_crates; then
    for spec in "${STAGE10_CARGO_TEST_SPECS[@]}"; do
      IFS='|' read -r pkg extra_flags <<< "$spec"
      if [ -z "$pkg" ]; then
        echo "check-adr-ci.sh: Stage 10 failed (empty cargo test package spec)" >&2
        exit 1
      fi
      if [ -n "$extra_flags" ]; then
        flag_arr=()
        read -r -a flag_arr <<< "$extra_flags"
        if [ "$pkg" = "$DESK_SERVER_PKG" ]; then
          desk_server_test "${flag_arr[@]}"
        elif [ "${#flag_arr[@]}" -gt 0 ]; then
          cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$pkg" "${flag_arr[@]}"
        else
          cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$pkg"
        fi
      else
        cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$pkg"
      fi
    done
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep server_crates (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected desk_protocol_unit; then
    cargo test --locked --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" --test property_client || return 1
    cargo test --locked --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" "${STAGE10_DESK_PROTOCOL_UNIT_ARGS[@]}" || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep desk_protocol_unit (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_unit; then
    pnpm --dir "$REPO_ROOT/app" exec vitest run --project @codeden/web --project @codeden/contracts || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep web_unit (no changed files match inputs)"
  fi

  local need_web_server_e2e=0
  local need_server_e2e=0
  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_server_e2e; then
    need_web_server_e2e=1
  fi
  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected server_e2e; then
    need_server_e2e=1
  fi

  local desk_server_bin=""
  if [ "$need_web_server_e2e" -eq 1 ] || [ "$need_server_e2e" -eq 1 ]; then
    cargo build --locked --manifest-path "$SERVER_MANIFEST" -p "$DESK_SERVER_PKG" --bin "$DESK_SERVER_PKG" || return 1
    desk_server_bin="$(resolve_server_target_dir)/debug/$DESK_SERVER_PKG"
    if [ ! -x "$desk_server_bin" ]; then
      echo "check-adr-ci.sh: Stage 10 failed (missing executable $desk_server_bin)" >&2
      return 1
    fi
  fi

  if [ "$need_web_server_e2e" -eq 1 ]; then
    AFDESK_SERVER_BIN="$desk_server_bin" \
      pnpm --dir "$REPO_ROOT/app/apps/web" exec tsx e2e/property-marketplace.journey.ts || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep web_server_e2e (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_build; then
    pnpm --dir "$REPO_ROOT/app/apps/web" run build || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep web_build (no changed files match inputs)"
  fi

  if [ "$need_web_server_e2e" -eq 1 ]; then
    pnpm --dir "$REPO_ROOT/app/apps/web" exec playwright install chromium || return 1
    AFDESK_SERVER_BIN="$desk_server_bin" \
      pnpm --dir "$REPO_ROOT/app/apps/web" exec playwright test e2e/bots-c55-memory-live.spec.ts || return 1
  fi

  if [ "$need_server_e2e" -eq 1 ]; then
    AFDESK_SERVER_BIN="$desk_server_bin" \
      cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$JOURNEY_RUNNER_PKG" "${STAGE10_JOURNEY_RUNNER_E2E_ARGS[@]}" || return 1
    desk_server_test "${STAGE10_SERVER_ISOLATED_E2E_ARGS[@]}" || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep server_e2e (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_ts_contracts; then
    if ! cargo run --locked --manifest-path "$SERVER_MANIFEST" \
      -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- gen-ts-contracts \
      --out "$GENERATED_CONTRACTS_DIR" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (generated TS contracts drifted; run af-desk-tools gen-ts-contracts --out $GENERATED_CONTRACTS_REL)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gen_ts_contracts (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_spacing_tokens; then
    if ! cargo run --locked --manifest-path "$SERVER_MANIFEST" \
      -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- gen-spacing-tokens \
      --repo-root "$REPO_ROOT" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (generated spacing tokens drifted; run af-desk-tools gen-spacing-tokens --write)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gen_spacing_tokens (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_design_tokens; then
    if ! cargo run --locked --manifest-path "$SERVER_MANIFEST" \
      -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- gen-design-tokens \
      --repo-root "$REPO_ROOT" --check --strict-wiring; then
      echo "check-adr-ci.sh: Stage 10 failed (generated design tokens drifted; run af-desk-tools gen-design-tokens --write)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gen_design_tokens (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gallery_tokens; then
    if ! node "$REPO_ROOT/docs/design/agentflow-1215/generate-tokens.mjs" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (run node docs/design/agentflow-1215/generate-tokens.mjs)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gallery_tokens (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected fixture_list; then
    if ! node "$REPO_ROOT/tools/local-verification/check-fixture-list.mjs" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (fixture-sensitive list drifted; run node tools/local-verification/check-fixture-list.mjs --write)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep fixture_list (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected contract_parity; then
    cargo run --locked --manifest-path "$SERVER_MANIFEST" \
      -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- contract-parity-gate --repo-root "$REPO_ROOT" --base "$BASE_REF"
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep contract_parity (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected feature_map; then
    local feature_map_report="$COMPLETION_REPORT"
    if [ -z "$feature_map_report" ]; then
      local can_generate_report=0
      local git_state=""
      if [ "$STRICT_MODE" -eq 1 ]; then
        can_generate_report=1
      elif ! git_state="$(git -C "$REPO_ROOT" status --porcelain=v1 --untracked-files=all 2>&1)"; then
        echo "[stage 10/${TOTAL_STAGES}] git status failed; skipping auto completion-report generation (pass --completion-report <file> or --strict): $git_state"
      elif [ -n "$git_state" ]; then
        echo "[stage 10/${TOTAL_STAGES}] working tree is dirty; skipping auto completion-report generation (pass --completion-report <file> or --strict)"
      else
        can_generate_report=1
      fi
      if [ "$can_generate_report" -eq 1 ]; then
        local tmp_base="${TMPDIR:-/tmp}"
        STAGE10_TMP_REPORT="$(mktemp "${tmp_base%/}/af-stage10-completion-report.XXXXXX")"
        trap 'rm -f "$STAGE10_TMP_REPORT"' EXIT
        if ! cargo run --locked --manifest-path "$SERVER_MANIFEST" \
          -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- completion-report \
          --repo-root "$REPO_ROOT" --base "$BASE_REF" --out "$STAGE10_TMP_REPORT"; then
          echo "check-adr-ci.sh: Stage 10 failed (completion-report generation failed); git status --porcelain=v1 --untracked-files=all:" >&2
          git -C "$REPO_ROOT" status --porcelain=v1 --untracked-files=all >&2 || true
          exit 1
        fi
        feature_map_report="$STAGE10_TMP_REPORT"
      fi
    fi

    local -a feature_map_args=(--repo-root "$REPO_ROOT" --ledger-mode warn)
    if [ -n "$BASE_REF" ]; then
      feature_map_args+=(--base "$BASE_REF")
    fi
    if [ -n "$feature_map_report" ]; then
      feature_map_args+=(--completion-report "$feature_map_report")
    fi
    cargo run --locked --manifest-path "$SERVER_MANIFEST" \
      -p "$DESK_TOOLS_PKG" --bin af-feature-map-check -- "${feature_map_args[@]}"
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep feature_map (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected model_drift; then
    cargo run --locked --manifest-path "$MODEL_MANIFEST" --bin check_model_drift -- --repo-root "$REPO_ROOT" --strict
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep model_drift (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_ts_contracts; then
    local untracked_contracts
    untracked_contracts="$(git -C "$REPO_ROOT" ls-files --others --exclude-standard -- "$GENERATED_CONTRACTS_REL")"
    if [ -n "$untracked_contracts" ]; then
      echo "check-adr-ci.sh: Stage 10 failed (untracked generated contract files detected):" >&2
      printf '%s\n' "$untracked_contracts" >&2
      exit 1
    fi
  fi
}

run_stage_11() {
  desk_server_test "${STAGE11_SERVER_TEST_ARGS[@]}"
  cargo run --locked --manifest-path "$SERVER_MANIFEST" \
    -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- settings-effect-gate --repo-root "$REPO_ROOT"
  cargo run --locked --manifest-path "$SERVER_MANIFEST" \
    -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- release-audit-gate --repo-root "$REPO_ROOT" --release

  local desk_server_bin
  desk_server_bin="$(resolve_server_target_dir)/release/$DESK_SERVER_PKG"
  if [ ! -x "$desk_server_bin" ]; then
    echo "check-adr-ci.sh: Stage 11 failed (missing executable $desk_server_bin; Stage 6 builds it)" >&2
    exit 1
  fi
  AF_DESK_SERVER_BIN="$desk_server_bin" \
  AFDESK_SERVER_BIN="$desk_server_bin" \
    cargo test --locked --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" --lib "${STAGE11_GPUI_TEST_ARGS[@]}"
}

run_stage_12() {
  local target_dir desk_server_bin journey_runner_bin
  target_dir="$(resolve_server_target_dir)"
  desk_server_bin="$target_dir/release/$DESK_SERVER_PKG"
  journey_runner_bin="$target_dir/release/$JOURNEY_RUNNER_PKG"
  if [ ! -x "$desk_server_bin" ]; then
    echo "check-adr-ci.sh: Stage 12 failed (missing executable $desk_server_bin; Stage 6 builds it)" >&2
    exit 1
  fi
  if [ ! -x "$journey_runner_bin" ]; then
    echo "check-adr-ci.sh: Stage 12 failed (missing executable $journey_runner_bin; Stage 6 builds it)" >&2
    exit 1
  fi

  local journeys_raw=""
  if [ -d "$REPO_ROOT/tests/journeys" ]; then
    journeys_raw="$(cd "$REPO_ROOT" && find tests/journeys -type f -name '*.journey.json' ! -name 'TEMPLATE.journey.json' | LC_ALL=C sort)"
  fi

  local journey_total=0
  local journey_pass=0
  local journey_fail=0
  local regression_fail=0
  local rel_path out rc
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    journey_total=$((journey_total + 1))
    set +e
    out="$(cd "$REPO_ROOT" && "$journey_runner_bin" run --tier fake --server-bin "$desk_server_bin" --only "$rel_path" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -eq 0 ]; then
      journey_pass=$((journey_pass + 1))
      echo "  [journey PASS rc=0] $rel_path"
    else
      journey_fail=$((journey_fail + 1))
      case "$rel_path" in
        tests/journeys/regression/*)
          regression_fail=$((regression_fail + 1))
          echo "  [journey FAIL rc=${rc} (regression-floor)] $rel_path" >&2
          if [ -n "$out" ]; then
            printf '%s\n' "$out" | sed 's/^/    /' >&2
          fi
          ;;
        *)
          echo "  [journey FAIL rc=${rc} (report-only)] $rel_path"
          if [ -n "$out" ]; then
            printf '%s\n' "$out" | sed 's/^/    /'
          fi
          ;;
      esac
    fi
  done <<EOF
$journeys_raw
EOF
  echo "[stage 12/${TOTAL_STAGES}] journeys summary: total=${journey_total} pass=${journey_pass} fail=${journey_fail} regression_fail=${regression_fail}"

  local redlist_raw=""
  if [ -d "$REPO_ROOT/tests/journeys-redlist" ]; then
    redlist_raw="$(cd "$REPO_ROOT" && find tests/journeys-redlist -type f -name '*.journey.json' ! -name 'TEMPLATE.journey.json' | LC_ALL=C sort)"
  fi

  local redlist_total=0
  local redlist_still_red=0
  local redlist_unexpected_pass=0
  local redlist_harness_error=0
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    redlist_total=$((redlist_total + 1))
    set +e
    out="$(cd "$REPO_ROOT" && "$journey_runner_bin" run --tier fake --server-bin "$desk_server_bin" --expect-fail --only "$rel_path" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -eq 0 ]; then
      redlist_still_red=$((redlist_still_red + 1))
      echo "  [redlist STILL_RED rc=0] $rel_path"
    elif [ "$rc" -eq 1 ]; then
      redlist_unexpected_pass=$((redlist_unexpected_pass + 1))
      echo "  [redlist UNEXPECTED_PASS rc=1] $rel_path" >&2
      if [ -n "$out" ]; then
        printf '%s\n' "$out" | sed 's/^/    /' >&2
      fi
    else
      redlist_harness_error=$((redlist_harness_error + 1))
      echo "  [redlist HARNESS_ERROR rc=${rc}] $rel_path" >&2
      if [ -n "$out" ]; then
        printf '%s\n' "$out" | sed 's/^/    /' >&2
      fi
    fi
  done <<EOF
$redlist_raw
EOF
  echo "[stage 12/${TOTAL_STAGES}] redlist summary: total=${redlist_total} still_red=${redlist_still_red} unexpected_pass=${redlist_unexpected_pass} harness_error=${redlist_harness_error}"

  if [ "$redlist_harness_error" -gt 0 ]; then
    echo "check-adr-ci.sh: Stage 12 failed (red-list harness error count=${redlist_harness_error})" >&2
    exit 2
  fi
  if [ "$redlist_unexpected_pass" -gt 0 ]; then
    echo "check-adr-ci.sh: Stage 12 failed (red-list unexpected pass count=${redlist_unexpected_pass}; move passing red-list journeys to tests/journeys/regression/)" >&2
    exit 1
  fi
  if [ "$regression_fail" -gt 0 ]; then
    echo "check-adr-ci.sh: Stage 12 failed (regression journey floor failure count=${regression_fail})" >&2
    exit 1
  fi
}

validate_ssot_inventory() {
  if [ "$TOTAL_STAGES" -eq 0 ]; then
    echo "check-adr-ci.sh: SSOT validation failed (CI_STAGE_INVENTORY is empty)" >&2
    exit 1
  fi
  require_nonempty_unique_list "G1_SERVER_PKGS" ${G1_SERVER_PKGS[@]+"${G1_SERVER_PKGS[@]}"}
  require_nonempty_unique_list "SERVER_TEST_TARGETS" ${SERVER_TEST_TARGETS[@]+"${SERVER_TEST_TARGETS[@]}"}
  require_nonempty_unique_list "SERVER_LIB_TEST_FILTERS" ${SERVER_LIB_TEST_FILTERS[@]+"${SERVER_LIB_TEST_FILTERS[@]}"}
  require_nonempty_unique_list "STAGE10_CARGO_TEST_SPECS" ${STAGE10_CARGO_TEST_SPECS[@]+"${STAGE10_CARGO_TEST_SPECS[@]}"}
  require_nonempty_unique_list "STAGE10_JOURNEY_RUNNER_E2E_TARGETS" ${STAGE10_JOURNEY_RUNNER_E2E_TARGETS[@]+"${STAGE10_JOURNEY_RUNNER_E2E_TARGETS[@]}"}
  require_nonempty_unique_list "STAGE10_DESK_PROTOCOL_UNIT_TARGETS" ${STAGE10_DESK_PROTOCOL_UNIT_TARGETS[@]+"${STAGE10_DESK_PROTOCOL_UNIT_TARGETS[@]}"}
  require_nonempty_unique_list "STAGE10_SERVER_ISOLATED_E2E_TARGETS" ${STAGE10_SERVER_ISOLATED_E2E_TARGETS[@]+"${STAGE10_SERVER_ISOLATED_E2E_TARGETS[@]}"}

  local seen_stage10_pkgs=" "
  local spec pkg extra_flags spec_extra
  local -a parsed_flags
  for spec in "${STAGE10_CARGO_TEST_SPECS[@]}"; do
    spec_extra=""
    IFS='|' read -r pkg extra_flags spec_extra <<< "$spec"
    if [ -n "$spec_extra" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (malformed STAGE10_CARGO_TEST_SPECS entry: $spec)" >&2
      exit 1
    fi
    case "$pkg" in
      ""|*[[:space:]]*)
        echo "check-adr-ci.sh: SSOT validation failed (invalid Stage 10 package in '$spec')" >&2
        exit 1
        ;;
    esac
    case "$seen_stage10_pkgs" in
      *" $pkg "*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate Stage 10 package: $pkg)" >&2
        exit 1
        ;;
    esac
    seen_stage10_pkgs="${seen_stage10_pkgs}${pkg} "
    if [ -n "$extra_flags" ]; then
      parsed_flags=()
      read -r -a parsed_flags <<< "$extra_flags" || true
      if [ "${#parsed_flags[@]}" -eq 0 ]; then
        echo "check-adr-ci.sh: SSOT validation failed (whitespace-only flags in '$spec')" >&2
        exit 1
      fi
    fi
  done

  local expected_num=1
  local seen_ids=" "
  local seen_runners=" "
  local entry stage_num stage_id runner_fn stage_title stage_targets extra
  for entry in "${CI_STAGE_INVENTORY[@]}"; do
    extra=""
    IFS='|' read -r stage_num stage_id runner_fn stage_title stage_targets extra <<< "$entry"
    if [ -n "$extra" ] || [ -z "$stage_num" ] || [ -z "$stage_id" ] || [ -z "$runner_fn" ] || [ -z "$stage_title" ] || [ -z "$stage_targets" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (malformed entry: $entry)" >&2
      exit 1
    fi
    if [ "$stage_num" != "$expected_num" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (expected stage $expected_num, got $stage_num)" >&2
      exit 1
    fi
    case "$runner_fn" in
      run_stage_*) ;;
      *)
        echo "check-adr-ci.sh: SSOT validation failed (runner_fn must start with run_stage_: $runner_fn)" >&2
        exit 1
        ;;
    esac
    case "$seen_ids" in
      *" $stage_id "*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate stage_id: $stage_id)" >&2
        exit 1
        ;;
    esac
    case "$seen_runners" in
      *" $runner_fn "*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate runner_fn: $runner_fn)" >&2
        exit 1
        ;;
    esac
    if ! declare -F "$runner_fn" >/dev/null 2>&1; then
      echo "check-adr-ci.sh: SSOT validation failed (missing runner function: $runner_fn)" >&2
      exit 1
    fi
    seen_ids="${seen_ids}${stage_id} "
    seen_runners="${seen_runners}${runner_fn} "
    expected_num=$((expected_num + 1))
  done

  if [ "${#CI_STAGE_INPUT_RULES[@]}" -ne "$TOTAL_STAGES" ]; then
    echo "check-adr-ci.sh: SSOT validation failed (CI_STAGE_INPUT_RULES count mismatch: ${#CI_STAGE_INPUT_RULES[@]} != ${TOTAL_STAGES})" >&2
    exit 1
  fi
  local rule_idx=1
  local rule rule_num rule_id rule_csv rule_extra
  for rule in "${CI_STAGE_INPUT_RULES[@]}"; do
    rule_extra=""
    IFS='|' read -r rule_num rule_id rule_csv rule_extra <<< "$rule"
    if [ -n "$rule_extra" ] || [ "$rule_num" != "$rule_idx" ] || [ -z "$rule_id" ] || [ -z "$rule_csv" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (malformed CI_STAGE_INPUT_RULES entry: $rule)" >&2
      exit 1
    fi
    rule_idx=$((rule_idx + 1))
  done
  require_nonempty_unique_list "CI_STAGE10_SUBSTEP_RULES" ${CI_STAGE10_SUBSTEP_RULES[@]+"${CI_STAGE10_SUBSTEP_RULES[@]}"}

  local declared_raw
  declared_raw="$(declare -F)"
  local decl_line _decl_kw _flag_kw declared_fn
  while IFS= read -r decl_line; do
    [ -n "$decl_line" ] || continue
    _decl_kw=""
    _flag_kw=""
    declared_fn=""
    read -r _decl_kw _flag_kw declared_fn <<< "$decl_line"
    case "$declared_fn" in
      run_stage_*)
        case "$seen_runners" in
          *" $declared_fn "*) ;;
          *)
            echo "check-adr-ci.sh: SSOT validation failed (orphan stage function not in CI_STAGE_INVENTORY: $declared_fn)" >&2
            exit 1
            ;;
        esac
        ;;
    esac
  done <<EOF
$declared_raw
EOF
}

main() {
  validate_ssot_inventory
  build_ci_test_args

  if [ "$PRINT_SSOT" -eq 1 ]; then
    echo "SSOT_TOTAL_STAGES=${TOTAL_STAGES}"
    local entry
    for entry in "${CI_STAGE_INVENTORY[@]}"; do
      echo "STAGE|${entry}"
    done
    echo "EXPLICIT_STAGE|pinned-af|${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${PINNED_AF_TEST_TARGET}"
    local run
    for run in "${CI_TEST_RUNS[@]}"; do
      echo "TEST|${run}"
    done
    exit 0
  fi

  if [ "$CHANGED_ONLY" -eq 1 ]; then
    compute_changed_plan
  fi

  if [ "$PRINT_PLAN" -eq 1 ]; then
    print_changed_plan
    exit 0
  fi

  if [ "$ONLY_STAGE" = "pinned-af" ]; then
    echo "[pinned-af] Verifying the pinned host binary"
    desk_server_test --test "$PINNED_AF_TEST_TARGET"
    return
  fi

  if [ "$CHANGED_ONLY" -eq 1 ]; then
    if [ "$FULL_RUN" -eq 1 ]; then
      echo "check-adr-ci.sh: changed-only fallback to full run (${FULL_RUN_REASON})"
    else
      echo "check-adr-ci.sh: changed-only mode active (base=${BASE_REF})"
    fi
  fi

  local executed_stages=0
  local skipped_stages=0
  local matched_only=0
  local entry stage_num stage_id runner_fn stage_title stage_targets rendered_title
  for entry in "${CI_STAGE_INVENTORY[@]}"; do
    IFS='|' read -r stage_num stage_id runner_fn stage_title stage_targets <<< "$entry"
    if [ -n "$ONLY_STAGE" ] && [ "$ONLY_STAGE" != "$stage_num" ] && [ "$ONLY_STAGE" != "$stage_id" ]; then
      continue
    fi
    matched_only=1
    if [ "$CHANGED_ONLY" -eq 1 ] && [ -z "$ONLY_STAGE" ] && ! stage_is_selected "$stage_num"; then
      skipped_stages=$((skipped_stages + 1))
      echo "[stage ${stage_num}/${TOTAL_STAGES}] skip ${stage_id} (no changed files match inputs)"
      continue
    fi
    rendered_title="$stage_title"
    case "$stage_id" in
      adr_diff_lint|af_arch_lint)
        rendered_title="${stage_title} (base=${BASE_REF})"
        ;;
    esac
    echo "[stage ${stage_num}/${TOTAL_STAGES}] ${rendered_title}"
    "$runner_fn"
    executed_stages=$((executed_stages + 1))
    if [ -n "$ONLY_STAGE" ]; then
      echo "check-adr-ci.sh: stage ${stage_num} (${stage_id}) passed"
      return 0
    fi
  done

  if [ -n "$ONLY_STAGE" ] && [ "$matched_only" -eq 0 ]; then
    echo "check-adr-ci.sh: unknown stage selector: ${ONLY_STAGE}" >&2
    exit 2
  fi

  if [ "$CHANGED_ONLY" -eq 1 ] && [ "$FULL_RUN" -eq 0 ]; then
    echo "check-adr-ci.sh: changed-only passed (ran=${executed_stages}/${TOTAL_STAGES}, skipped=${skipped_stages}/${TOTAL_STAGES})"
    return 0
  fi

  if [ "$executed_stages" -ne "$TOTAL_STAGES" ]; then
    echo "check-adr-ci.sh: stage execution mismatch (executed=${executed_stages}, expected=${TOTAL_STAGES})" >&2
    exit 1
  fi

  echo "check-adr-ci.sh: all ${TOTAL_STAGES} stages passed"
}

main "$@"
