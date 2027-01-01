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
ONLY_STAGE10_SUBSTEPS=""
COMPLETION_REPORT=""
STAGE10_TMP_REPORT=""
STAGE12_TMP_DIR=""
STAGE12_WORKER_PIDS=()
CI_LINT_BIN=""
CI_LINT_BIN_CHECKED=0
stage12_kill_tree() {
  local root_pid="$1"
  local pids pid
  pids="$(ps -e -o pid= -o ppid= 2>/dev/null | awk -v root="$root_pid" '
    {
      if ($2 == "" || $1 == "") next
      if (children[$2] == "") {
        children[$2] = $1
      } else {
        children[$2] = children[$2] " " $1
      }
    }
    END {
      q[0] = root
      head = 0
      tail = 1
      while (head < tail) {
        cur = q[head++]
        if (cur in children) {
          n = split(children[cur], arr, " ")
          for (i = 1; i <= n; i++) {
            q[tail++] = arr[i]
          }
        }
      }
      for (i = tail - 1; i >= 0; i--) {
        print q[i]
      }
    }
  ' || true)"
  for pid in $pids; do
    kill -TERM "$pid" 2>/dev/null || true
  done
}
cleanup_ci_tmp() {
  trap '' INT TERM
  local pid
  if [ "${#STAGE12_WORKER_PIDS[@]}" -gt 0 ]; then
    for pid in "${STAGE12_WORKER_PIDS[@]}"; do
      kill -TERM "$pid" 2>/dev/null || true
    done
    for pid in "${STAGE12_WORKER_PIDS[@]}"; do
      wait "$pid" 2>/dev/null || true
    done
    STAGE12_WORKER_PIDS=()
  fi
  if [ -n "$STAGE10_TMP_REPORT" ]; then
    rm -f -- "$STAGE10_TMP_REPORT"
  fi
  if [ -n "$STAGE12_TMP_DIR" ]; then
    rm -rf -- "$STAGE12_TMP_DIR"
  fi
}
trap cleanup_ci_tmp EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
FULL_RUN=1
FULL_RUN_REASON=""
CHANGED_CATEGORIES=" "
SELECTED_STAGES=" "
SELECTED_STAGE10_SUBSTEPS=" "
DESK_TOOLS_BUILT=0
FEATURE_MAP_CHECK_BUILT=0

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
    --stage10-substeps)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "check-adr-ci.sh: --stage10-substeps requires a comma-separated list" >&2
        exit 2
      fi
      ONLY_STAGE10_SUBSTEPS="$2"
      shift 2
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
      echo "Usage: bash tools/check-adr-ci.sh [--base <git-ref>] [--allow-legacy-ts] [--allow-policy-update] [--strict] [--print-ssot] [--changed-only] [--print-plan] [--stage <num|id|pinned-af>] [--stage10-substeps <csv>] [--completion-report <file>]"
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
DESK_PROTOCOL_E2E_TEST_TARGETS=(bots_write_scope_real_server_e2e setup_broken_real_server_e2e provider_cli_update_real_server_e2e provider_login_remote_real_server_e2e c22_subagent_projection personal_management_real_server connectors_real_server_journey github_sdk_real_server_e2e project_add_real_server_e2e routine_dry_run_server_e2e think_session_real_server_e2e)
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
  "af_attach_loop_e2e"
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
  "idle_compaction_e2e"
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
  "oncall_repro_e2e"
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
  "skill_mcp_bridge_e2e"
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
  "agy_pm_sandbox_e2e"
  "git_dir_isolation"
  "af_op_permissions_e2e"
  "lsp_manager_ls2_e2e"
  "lsp_swarm_advisory_ls8_e2e"
  "s8_bundle_1"
  "s8_bundle_2"
  "s8_bundle_3"
  "s8_bundle_4"
  "s8_bundle_5"
)

SERVER_LIB_TEST_FILTERS=(
  "creating_a_plan_closes_repro_requests"
  "decision_metrics"
  "conversation_grounding"
  "policy_shadow"
  "worktree_retirement"
  "tests::core::empty_or_missing_quote_is_rejected"
  "tests::core::t_ref_corpus_server_side_matches_shared_fixture"
  "tests::routes3::real_http_router_returns_503_by_default"
  "tests::sessions::running_server_guards_every_provider_login_path"
  "tests::sessions::every_provider_keeps_sessions_out_of_the_home_folder"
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
  "af-desk-core|--lib"
  "af-desk-qa-browser|--lib"
  "af-desk-direct-api|--lib"
  "af-desk-providers|--lib"
  "af-desk-sessions|--lib"
  "af-desk-factory|--lib"
  "af-desk-bots|--lib"
  "af-desk-routes|--lib"
  "af-desk-db-core|--lib"
  "af-desk-db-base|--lib"
  "af-desk-db-sessions|--lib"
  "af-desk-db-bots|--lib"
  "af-desk-db-usage|--lib"
  "af-desk-db-access|--lib"
  "af-desk-db-delivery|--lib"
  "af-desk-db|--lib --test all --test db_bots --test db_sessions --test db_access_ops"
  "af-vault|--test keychain_file --test vault_opt_a"
  "af-remote-secure|--lib --test e2ee_adversarial --test enrollment_and_dpop --test adr0044_security_acceptance"
  "af-tamper-verdict|"
  "af-arch-lint|--test execution_sites_policy_matrix --test agy_terms_rules_matrix --test arch_lint --test routing_boundary --test rust_module_graph_adapter --test secret_prefix_ssot_matrix"
  "$DESK_SERVER_PKG|--lib --test room_runner_e2e --test room_summary_e2e --test triangulation_e2e --test qa_codemode_mcp_e2e --test property_suite --test provider_account_api_key --bin desk-doctor"
  "af-review-gate|--lib --bin af-review-gate --test attribute --test calibrate --test shadow_and_breaker --test eval_b8 --test golden_set --test metrics_breaker --test review_gate --test tier_eligibility"
  "af-factory-core|--test checks_limits_and_metrics --test regression --test state_machine_and_plan"
  "af-redact|--lib --test corpus --test png_corpus"
  "af-skills-sync|--lib --test list_pages --test sync_identity --test sync_matrix"
  "af-factory-eval|--lib"
  "af-shadow-verifier|--lib --bin af-shadow-verifier"
  "af-skill-bundle|--lib --test auto_resolve_and_verify --test publish_gate --test signing --test skill_bundle --test store"
  "af-skills-mcp|--test auto_search_and_verify --test catalog_overlap --test local_http --test native_sep2640 --test skills_mcp --test store"
  "af-qa-node|--lib --test qa_node_cli_e2e"
  "af-remote-relay|--lib --bin af-remote-relay --test relay_integration"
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
  SKILLS_SYNC_TEST_ARGS=(--features skills-sync --test skills_sync_e2e)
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
  ci_test_run "$SERVER_MANIFEST_REL" "$DESK_SERVER_PKG" "${SKILLS_SYNC_TEST_ARGS[@]}"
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
  "10|desk_tools_and_zero_python|run_stage_10|af-desk-tools offline deterministic self-tests, contract parity, model drift & zero-python gate|git:zero-python,${SERVER_MANIFEST_REL}:${STAGE10_PKGS_SUMMARY},${SERVER_MANIFEST_REL}:${JOURNEY_RUNNER_PKG}::${STAGE10_JOURNEY_RUNNER_E2E_SUMMARY},${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${STAGE10_SERVER_ISOLATED_E2E_SUMMARY},${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::skills_sync_e2e,${GPUI_MANIFEST_REL}:${DESK_PROTOCOL_PKG}::property_client+${STAGE10_DESK_PROTOCOL_UNIT_SUMMARY},app:vitest@codeden/web+@codeden/contracts,app/apps/web/e2e/property-marketplace.journey.ts,app/apps/web/e2e/bots-c55-memory-live.spec.ts,${GENERATED_CONTRACTS_REL},${SPACING_TOKENS_SPEC_REL},${COLORS_TOKENS_SPEC_REL},${PRIMITIVES_TOKENS_SPEC_REL},${MODEL_MANIFEST_REL}:check_model_drift"
  "11|release_wiring_ratchet|run_stage_11|Release wiring & audit ratchet (G1/G3/G5 --release) + desk-protocol real-server e2e|${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${G1_WIRING_TEST_TARGET}+${DESK_TOOLS_PKG},${GPUI_MANIFEST_REL}:${DESK_PROTOCOL_PKG}::lib+$(join_by '+' "${DESK_PROTOCOL_E2E_TEST_TARGETS[@]}")"
  "12|journeys_and_redlist|run_stage_12|Journeys (report-only) & red-list --expect-fail gate|${SERVER_MANIFEST_REL}:${JOURNEY_RUNNER_PKG}+${DESK_SERVER_PKG},tests/journeys,tests/journeys-redlist"
)

TOTAL_STAGES="${#CI_STAGE_INVENTORY[@]}"

CODE_REF_SEARCH_DIRS=("server-rs/" "experiments/" "tools/" "tests/" ".agent-flow/" "design/model/")
ALL_STAGE10_SUBSTEPS=(zero_python server_crates desk_protocol_unit web_unit web_build web_server_e2e server_e2e gen_ts_contracts gen_spacing_tokens gen_design_tokens gallery_tokens fixture_list contract_parity feature_map model_drift)
STATIC_STAGE10_SUBSTEPS=(zero_python gen_ts_contracts gen_spacing_tokens gen_design_tokens gallery_tokens fixture_list contract_parity model_drift)

has_token() {
  case "$1" in
    *" $2 "*) return 0 ;;
  esac
  return 1
}

is_known_stage10_substep() {
  local candidate="$1" item
  for item in "${ALL_STAGE10_SUBSTEPS[@]}"; do
    if [ "$candidate" = "$item" ]; then
      return 0
    fi
  done
  return 1
}

stage_is_selected() {
  [ "$FULL_RUN" -eq 1 ] || has_token "$SELECTED_STAGES" "$1"
}

stage10_substep_is_selected() {
  if [ -n "$ONLY_STAGE10_SUBSTEPS" ]; then
    has_token "$SELECTED_STAGE10_SUBSTEPS" "$1"
    return $?
  fi
  [ "$FULL_RUN" -eq 1 ] || has_token "$SELECTED_STAGE10_SUBSTEPS" "$1"
}

select_stages() {
  local s
  for s in "$@"; do
    has_token "$SELECTED_STAGES" "$s" || SELECTED_STAGES="${SELECTED_STAGES}${s} "
  done
}

select_stage10_substeps() {
  local sub
  for sub in "$@"; do
    has_token "$SELECTED_STAGE10_SUBSTEPS" "$sub" || SELECTED_STAGE10_SUBSTEPS="${SELECTED_STAGE10_SUBSTEPS}${sub} "
  done
}

parse_only_stage10_substeps() {
  local -a requested=()
  local sub
  IFS=',' read -r -a requested <<< "$ONLY_STAGE10_SUBSTEPS"
  if [ "${#requested[@]}" -eq 0 ]; then
    echo "check-adr-ci.sh: --stage10-substeps must not be empty" >&2
    exit 2
  fi
  SELECTED_STAGE10_SUBSTEPS=" "
  for sub in "${requested[@]}"; do
    if [ -z "$sub" ] || ! is_known_stage10_substep "$sub"; then
      echo "check-adr-ci.sh: unknown stage 10 substep: $sub" >&2
      exit 2
    fi
    select_stage10_substeps "$sub"
  done
}

classify_changed_path() {
  case "$1" in
    *.rs|*/generated|*/generated/*|*/generated-*|*/Generated*) return 1 ;;
    app/apps/web/src/*|app/apps/web/e2e/*) printf 'web' ;;
    mobile/android/*|mobile/ios/*) printf 'mobile' ;;
    docs/design/*|*.mjs|*.js|*.ts|*.sh|*.py|*.json|*.toml|*.yml|*.yaml) return 1 ;;
    docs/*|evidence/*) printf 'docs' ;;
    */*) return 1 ;;
    *.md) printf 'docs' ;;
    *) return 1 ;;
  esac
}

check_code_refs() {
  local scope="$1"
  shift
  local -a grep_args=()
  local -a search_dirs=("${CODE_REF_SEARCH_DIRS[@]}")
  local pat
  for pat in "$@"; do
    grep_args+=(-e "$pat")
  done
  [ "$scope" != "docs" ] || search_dirs+=("app/")
  local match_out="" rc=0
  if match_out="$(git -C "$REPO_ROOT" grep -F -l "${grep_args[@]}" -- "${search_dirs[@]}" 2>/dev/null)"; then
    rc=0
  else
    rc=$?
  fi
  if [ "$rc" -eq 0 ]; then
    FULL_RUN=1
    FULL_RUN_REASON="${scope} file referenced in code: ${match_out%%$'\n'*}"
    return 0
  fi
  if [ "$rc" -ne 1 ]; then
    FULL_RUN=1
    FULL_RUN_REASON="git grep failed (rc=${rc})"
    return 0
  fi
  return 1
}

compute_changed_plan() {
  FULL_RUN=0
  FULL_RUN_REASON=""
  CHANGED_CATEGORIES=" "
  SELECTED_STAGES=" "
  SELECTED_STAGE10_SUBSTEPS=" "

  local merge_base
  if ! merge_base="$(git -C "$REPO_ROOT" -c core.quotepath=false merge-base "$BASE_REF" HEAD 2>/dev/null)" || [ -z "$merge_base" ]; then
    FULL_RUN=1
    FULL_RUN_REASON="cannot resolve merge-base for $BASE_REF"
    return 0
  fi

  local changed_files_raw deleted_files_raw
  if ! changed_files_raw="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only --no-renames "$merge_base" 2>/dev/null)"; then
    FULL_RUN=1
    FULL_RUN_REASON="git diff failed from merge-base $merge_base"
    return 0
  fi
  if ! deleted_files_raw="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only --no-renames --diff-filter=D "$merge_base" 2>/dev/null)"; then
    FULL_RUN=1
    FULL_RUN_REASON="git diff delete check failed from merge-base $merge_base"
    return 0
  fi
  if [ -n "$deleted_files_raw" ]; then
    FULL_RUN=1
    FULL_RUN_REASON="deleted file detected: ${deleted_files_raw%%$'\n'*}"
    return 0
  fi

  local -a doc_patterns=() other_patterns=()
  local doc_seen=$'\n' other_seen=$'\n'
  local changed_count=0 rel_path cat base parent pat
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    changed_count=$((changed_count + 1))
    if ! cat="$(classify_changed_path "$rel_path")"; then
      FULL_RUN=1
      FULL_RUN_REASON="outside safe categories: ${rel_path}"
      return 0
    fi
    has_token "$CHANGED_CATEGORIES" "$cat" || CHANGED_CATEGORIES="${CHANGED_CATEGORIES}${cat} "
    base="${rel_path##*/}"
    parent=""
    case "$rel_path" in
      */*) parent="${rel_path%/*}" ;;
    esac
    for pat in "$rel_path" "$base" "$parent"; do
      [ -n "$pat" ] || continue
      if [ "$cat" = "docs" ]; then
        case "$doc_seen" in
          *$'\n'"$pat"$'\n'*) ;;
          *) doc_seen="${doc_seen}${pat}"$'\n'; doc_patterns+=("$pat") ;;
        esac
      else
        case "$other_seen" in
          *$'\n'"$pat"$'\n'*) ;;
          *) other_seen="${other_seen}${pat}"$'\n'; other_patterns+=("$pat") ;;
        esac
      fi
    done
  done <<EOF
$changed_files_raw
EOF

  if [ "$changed_count" -eq 0 ]; then
    FULL_RUN=1
    FULL_RUN_REASON="no changed files detected"
    return 0
  fi
  if [ "$(( ${#doc_patterns[@]} + ${#other_patterns[@]} ))" -gt 200 ]; then
    FULL_RUN=1
    FULL_RUN_REASON="too many reference patterns to scan safely"
    return 0
  fi
  if [ "${#doc_patterns[@]}" -gt 0 ] && check_code_refs docs "${doc_patterns[@]}"; then
    return 0
  fi
  if [ "${#other_patterns[@]}" -gt 0 ] && check_code_refs non_docs "${other_patterns[@]}"; then
    return 0
  fi

  select_stages 2 7 9 10
  select_stage10_substeps zero_python fixture_list
  if has_token "$CHANGED_CATEGORIES" web; then
    select_stages 1 8 11
    select_stage10_substeps web_unit web_build web_server_e2e contract_parity feature_map
  fi
  if has_token "$CHANGED_CATEGORIES" mobile; then
    select_stages 11
    select_stage10_substeps gen_spacing_tokens gen_design_tokens gallery_tokens feature_map
  fi
  if stage10_substep_is_selected web_server_e2e; then
    select_stage10_substeps web_build
  fi
  if stage_is_selected 11; then
    select_stages 6
  fi
}

print_changed_plan() {
  local full_run_str="false" need_rust_cache="false" need_gpui_cache="false"
  local need_node="false" need_pnpm="false" need_bun="false"
  local run_fast_checks="false" run_clippy_gpui="false" run_rust_crates="false"
  local run_rust_test_build="false" run_rust_test_shard="false" run_web_e2e="false"
  local run_release_journeys="false" run_stage8="false" run_stage10_e2e="false"
  local run_stage12="false" run_feature_map="false"
  local -a all_stages=()
  local entry stage_num _rest
  for entry in "${CI_STAGE_INVENTORY[@]}"; do
    IFS='|' read -r stage_num _rest <<< "$entry"
    all_stages+=("$stage_num")
  done
  local categories_out="all" stages_out
  stages_out="$(join_by ',' "${all_stages[@]}")"
  local substeps_out static_substeps_out
  substeps_out="$(join_by ',' "${ALL_STAGE10_SUBSTEPS[@]}")"
  static_substeps_out="$(join_by ',' "${STATIC_STAGE10_SUBSTEPS[@]}")"

  if [ "$FULL_RUN" -eq 1 ]; then
    full_run_str="true"
    need_rust_cache="true"
    need_gpui_cache="true"
    need_node="true"
    need_pnpm="true"
    need_bun="true"
    run_fast_checks="true"
    run_clippy_gpui="true"
    run_rust_crates="true"
    run_rust_test_build="true"
    run_rust_test_shard="true"
    run_web_e2e="true"
    run_release_journeys="true"
    run_stage8="true"
    run_stage10_e2e="true"
    run_stage12="true"
    run_feature_map="true"
  else
    local -a cats=() sel_stages=() sel_substeps=() sel_static_substeps=()
    local cat s sub
    for cat in docs web mobile; do
      if has_token "$CHANGED_CATEGORIES" "$cat"; then cats+=("$cat"); fi
    done
    categories_out="$(join_by ',' ${cats[@]+"${cats[@]}"})"
    for s in "${all_stages[@]}"; do
      if stage_is_selected "$s"; then sel_stages+=("$s"); fi
    done
    stages_out="$(join_by ',' ${sel_stages[@]+"${sel_stages[@]}"})"
    for sub in "${ALL_STAGE10_SUBSTEPS[@]}"; do
      if stage10_substep_is_selected "$sub"; then sel_substeps+=("$sub"); fi
    done
    substeps_out="$(join_by ',' ${sel_substeps[@]+"${sel_substeps[@]}"})"
    for sub in "${STATIC_STAGE10_SUBSTEPS[@]}"; do
      if stage10_substep_is_selected "$sub"; then sel_static_substeps+=("$sub"); fi
    done
    static_substeps_out="$(join_by ',' ${sel_static_substeps[@]+"${sel_static_substeps[@]}"})"

    for s in 1 2 3 7 9; do
      if stage_is_selected "$s"; then run_fast_checks="true"; break; fi
    done
    if [ -n "$static_substeps_out" ]; then run_fast_checks="true"; fi
    if stage_is_selected 4 || stage_is_selected 5 || stage10_substep_is_selected desk_protocol_unit; then
      run_clippy_gpui="true"
    fi
    if stage10_substep_is_selected server_crates; then run_rust_crates="true"; fi
    if stage_is_selected 8; then run_stage8="true"; fi
    if stage10_substep_is_selected server_e2e; then run_stage10_e2e="true"; fi
    if stage10_substep_is_selected web_unit || stage10_substep_is_selected web_build || stage10_substep_is_selected web_server_e2e; then
      run_web_e2e="true"
    fi
    if [ "$run_stage8" = "true" ] || [ "$run_stage10_e2e" = "true" ]; then
      run_rust_test_shard="true"
      run_rust_test_build="true"
    fi
    if stage10_substep_is_selected web_server_e2e; then
      run_rust_test_build="true"
    fi
    if stage10_substep_is_selected feature_map; then run_feature_map="true"; fi
    if stage_is_selected 6 || stage_is_selected 11 || stage_is_selected 12 || [ "$run_feature_map" = "true" ]; then
      run_release_journeys="true"
    fi
    if stage_is_selected 12; then run_stage12="true"; fi

    for s in 1 2 4 6 7 8 9 11 12; do
      if stage_is_selected "$s"; then need_rust_cache="true"; break; fi
    done
    for sub in server_crates web_server_e2e server_e2e gen_ts_contracts gen_spacing_tokens gen_design_tokens contract_parity feature_map model_drift; do
      if stage10_substep_is_selected "$sub"; then need_rust_cache="true"; break; fi
    done
    if stage_is_selected 5 || stage_is_selected 11 || stage10_substep_is_selected desk_protocol_unit; then
      need_gpui_cache="true"
    fi
    if stage_is_selected 6; then
      need_node="true"
      need_bun="true"
    fi
    for sub in web_unit web_build web_server_e2e gallery_tokens fixture_list; do
      if stage10_substep_is_selected "$sub"; then need_node="true"; break; fi
    done
    for sub in web_unit web_build web_server_e2e; do
      if stage10_substep_is_selected "$sub"; then need_pnpm="true"; break; fi
    done
  fi

  printf 'full_run=%s\ncategories=%s\nstages=%s\nstage10_substeps=%s\nstatic_stage10_substeps=%s\nneed_rust_cache=%s\nneed_gpui_cache=%s\nneed_node=%s\nneed_pnpm=%s\nneed_bun=%s\nrun_fast_checks=%s\nrun_clippy_gpui=%s\nrun_rust_crates=%s\nrun_rust_test_build=%s\nrun_rust_test_shard=%s\nrun_web_e2e=%s\nrun_release_journeys=%s\nrun_stage8=%s\nrun_stage10_e2e=%s\nrun_stage12=%s\nrun_feature_map=%s\n' \
    "$full_run_str" "$categories_out" "$stages_out" "$substeps_out" "$static_substeps_out" \
    "$need_rust_cache" "$need_gpui_cache" "$need_node" "$need_pnpm" "$need_bun" \
    "$run_fast_checks" "$run_clippy_gpui" "$run_rust_crates" "$run_rust_test_build" "$run_rust_test_shard" \
    "$run_web_e2e" "$run_release_journeys" "$run_stage8" "$run_stage10_e2e" "$run_stage12" "$run_feature_map"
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

ensure_desk_tools_bins() {
  local need_tools="$1"
  local need_feature_map="$2"
  local -a bin_args=()
  if [ "$need_tools" -eq 1 ] && [ "$DESK_TOOLS_BUILT" -eq 0 ]; then
    bin_args+=(--bin "$DESK_TOOLS_PKG")
  fi
  if [ "$need_feature_map" -eq 1 ] && [ "$FEATURE_MAP_CHECK_BUILT" -eq 0 ]; then
    bin_args+=(--bin af-feature-map-check)
  fi
  if [ "${#bin_args[@]}" -eq 0 ]; then
    return 0
  fi
  cargo build --locked --manifest-path "$SERVER_MANIFEST" -p "$DESK_TOOLS_PKG" "${bin_args[@]}"
  if [ "$need_tools" -eq 1 ]; then
    DESK_TOOLS_BUILT=1
  fi
  if [ "$need_feature_map" -eq 1 ]; then
    FEATURE_MAP_CHECK_BUILT=1
  fi
}

run_stage_1() {
  cargo test --manifest-path "$SERVER_MANIFEST" -p "$ADR_LINT_PKG"
}

resolve_ci_lint_bin() {
  if [ "$CI_LINT_BIN_CHECKED" -eq 1 ]; then
    return 0
  fi
  CI_LINT_BIN_CHECKED=1
  if [ "${AF_LINT_FAST_OFF:-0}" = "1" ] || [ "${AFDESK_B_OFF:-0}" = "1" ] || [ "${AF_B_OFF:-0}" = "1" ]; then
    return 0
  fi
  local cand=""
  cand="$(sh "$LINT_DIFF_SCRIPT" --print-bin-path --repo-root "$REPO_ROOT" 2>/dev/null || true)"
  case "$cand" in
    ""|*$'\n'*) return 0 ;;
  esac
  if [ -f "$cand" ] && [ ! -L "$cand" ] && [ -x "$cand" ] && [ -O "$cand" ]; then
    CI_LINT_BIN="$cand"
  fi
}

run_lint_diff_in_session() {
  resolve_ci_lint_bin
  if [ -n "$CI_LINT_BIN" ]; then
    local has_repo_root=0 arg
    for arg in "$@"; do
      if [ "$arg" = "--repo-root" ]; then
        has_repo_root=1
        break
      fi
    done
    if [ "$has_repo_root" -eq 1 ]; then
      "$CI_LINT_BIN" "$@"
    else
      "$CI_LINT_BIN" --repo-root "$REPO_ROOT" "$@"
    fi
  else
    sh "$LINT_DIFF_SCRIPT" "$@"
  fi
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
  run_lint_diff_in_session "${lint_args[@]}"
}

run_rustfmt_check() {
  case "$1" in
    "$REPO_ROOT"/core/*) (cd "$REPO_ROOT/core" && env -u RUSTUP_TOOLCHAIN rustfmt --edition 2024 --check < "$1") ;;
    *) rustfmt --edition 2024 --check < "$1" ;;
  esac
}

run_stage_3() {
  local merge_base
  merge_base="$(git -C "$REPO_ROOT" -c core.quotepath=false merge-base "$BASE_REF" HEAD)"
  if [ -z "$merge_base" ]; then
    echo "check-adr-ci.sh: git merge-base failed for $BASE_REF" >&2
    exit 2
  fi
  local changed_files_raw
  changed_files_raw="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only --no-renames --diff-filter=ACMR "$merge_base")"
  local -a changed_rs=()
  local rel_path
  while IFS= read -r rel_path; do
    case "$rel_path" in
      core/crates/*.rs) changed_rs+=("$REPO_ROOT/$rel_path") ;;
      core/*) ;;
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
      if ! fmt_out="$(run_rustfmt_check "$rs_file")"; then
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

core_changed_since_base() {
  local merge_base
  merge_base="$(git -C "$REPO_ROOT" merge-base "$BASE_REF" HEAD)" || return 0
  ! git -C "$REPO_ROOT" diff --quiet "$merge_base" -- .cargo/config.toml core/.cargo core/Cargo.toml core/Cargo.lock core/rust-toolchain.toml core/clippy.toml core/.clippy.toml core/crates core/assets core/tests/fixtures/harness
}

run_stage_4() {
  if core_changed_since_base; then
    (cd "$REPO_ROOT/core" && env -u RUSTUP_TOOLCHAIN cargo clippy --workspace --all-targets --locked -- -D warnings)
    (cd "$REPO_ROOT/core" && env -u RUSTUP_TOOLCHAIN cargo clippy -p af-cli --all-targets --locked --features test-seams -- -D warnings)
  fi
  cargo clippy --manifest-path "$SERVER_MANIFEST" --workspace --tests --features "$DESK_SERVER_PKG/test-support" -- -D warnings
}

run_stage_5() {
  cargo clippy --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" --tests -- -D warnings
}

resolve_release_profile() {
  local profile="${AF_CI_RELEASE_PROFILE:-dist}"
  case "$profile" in
    dist|release)
      printf '%s' "$profile"
      ;;
    *)
      echo "check-adr-ci.sh: AF_CI_RELEASE_PROFILE must be 'dist' or 'release', got '$profile'" >&2
      exit 2
      ;;
  esac
}

run_stage_6() {
  local server_profile
  server_profile="$(resolve_release_profile)"
  local -a profile_pkg_args=()
  local -a fast_pkg_args=()
  local pkg
  for pkg in "${G1_SERVER_PKGS[@]}"; do
    if [ "$pkg" = "$DESK_SERVER_PKG" ]; then
      profile_pkg_args+=(-p "$pkg")
    else
      fast_pkg_args+=(-p "$pkg" --bin "$pkg")
    fi
  done
  if [ "${#profile_pkg_args[@]}" -gt 0 ]; then
    if [ "$server_profile" = "dist" ]; then
      cargo build --locked --manifest-path "$SERVER_MANIFEST" "${profile_pkg_args[@]}" --profile dist
    else
      cargo build --locked --manifest-path "$SERVER_MANIFEST" "${profile_pkg_args[@]}" --release
    fi
  fi
  if [ "${#fast_pkg_args[@]}" -gt 0 ]; then
    cargo build --locked --manifest-path "$SERVER_MANIFEST" "${fast_pkg_args[@]}" --release
  fi

  local server_target_dir
  server_target_dir="$(resolve_server_target_dir)"
  local desk_tools_bin="$server_target_dir/release/$DESK_TOOLS_PKG"

  local -a gate_args=(size-speed-gate --repo-root "$REPO_ROOT" --server-target-dir "$server_target_dir" --server-profile "$server_profile")
  if [ "$server_profile" = "release" ]; then
    gate_args+=(--bench-only)
  fi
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
  run_lint_diff_in_session --repo-root "$REPO_ROOT" --check-repo-guards --repo-guards-base "$BASE_REF"
}

run_stage_8() {
  local listed test_names filter
  listed="$(desk_server_test --lib -- --list)"
  test_names="$(printf '%s\n' "$listed" | sed -n 's/: test$//p')"
  for filter in "${SERVER_LIB_TEST_FILTERS[@]}"; do
    if [[ "$test_names" != *"$filter"* ]]; then
      echo "check-adr-ci.sh: Stage 8 failed (lib test filter matches no test: $filter)" >&2
      exit 1
    fi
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
  tracked_py_files="$(git -C "$REPO_ROOT" ls-files '*.py' ':!core/')"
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
  if [ -n "$ONLY_STAGE10_SUBSTEPS" ] || { [ "$CHANGED_ONLY" -eq 1 ] && [ "$FULL_RUN" -eq 0 ]; }; then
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

  local need_server_bin=0
  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_server_e2e || stage10_substep_is_selected server_e2e; then
    need_server_bin=1
  fi
  local desk_server_bin=""
  if [ "$need_server_bin" -eq 1 ]; then
    if [ "${AF_CI_PREBUILT_SERVER_BIN:-0}" = "1" ] && [ -n "${AFDESK_SERVER_BIN:-}" ] && [ -x "${AFDESK_SERVER_BIN}" ]; then
      desk_server_bin="$AFDESK_SERVER_BIN"
    else
      cargo build --locked --manifest-path "$SERVER_MANIFEST" -p "$DESK_SERVER_PKG" --bin "$DESK_SERVER_PKG" || return 1
      desk_server_bin="$(resolve_server_target_dir)/debug/$DESK_SERVER_PKG"
    fi
    if [ ! -x "$desk_server_bin" ]; then
      echo "check-adr-ci.sh: Stage 10 failed (missing executable $desk_server_bin)" >&2
      return 1
    fi
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_server_e2e; then
    AFDESK_SERVER_BIN="$desk_server_bin" \
      pnpm --dir "$REPO_ROOT/app/apps/web" exec tsx e2e/property-marketplace.journey.ts || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep web_server_e2e (property-marketplace)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_build; then
    pnpm --dir "$REPO_ROOT/app/apps/web" run build || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep web_build (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected web_server_e2e; then
    if [ "${AF_CI_SKIP_PLAYWRIGHT_INSTALL:-0}" != "1" ]; then
      local pw_attempt=1 pw_rc=0
      while true; do
        pw_rc=0
        pnpm --dir "$REPO_ROOT/app/apps/web" exec playwright install chromium || pw_rc=$?
        if [ "$pw_rc" -eq 0 ]; then
          break
        fi
        if [ "$pw_attempt" -ge 3 ]; then
          return "$pw_rc"
        fi
        echo "[stage 10/${TOTAL_STAGES}] playwright install chromium failed (attempt ${pw_attempt}/3, exit ${pw_rc}); retrying..." >&2
        sleep $((pw_attempt * 5))
        pw_attempt=$((pw_attempt + 1))
      done
    fi
    AFDESK_SERVER_BIN="$desk_server_bin" \
      pnpm --dir "$REPO_ROOT/app/apps/web" exec playwright test e2e/bots-c55-memory-live.spec.ts || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep web_server_e2e (playwright)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected server_e2e; then
    AFDESK_SERVER_BIN="$desk_server_bin" \
      cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$JOURNEY_RUNNER_PKG" "${STAGE10_JOURNEY_RUNNER_E2E_ARGS[@]}" || return 1
    desk_server_test "${STAGE10_SERVER_ISOLATED_E2E_ARGS[@]}" || return 1
    desk_server_test "${SKILLS_SYNC_TEST_ARGS[@]}" || return 1
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep server_e2e (no changed files match inputs)"
  fi

  local need_desk_tools=0 need_feature_map_bin=0
  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_ts_contracts || stage10_substep_is_selected gen_spacing_tokens || stage10_substep_is_selected gen_design_tokens || stage10_substep_is_selected contract_parity || stage10_substep_is_selected feature_map; then
    need_desk_tools=1
  fi
  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected feature_map; then
    need_feature_map_bin=1
  fi
  local server_target_dir desk_tools_bin feature_map_bin
  server_target_dir="$(resolve_server_target_dir)"
  desk_tools_bin="$server_target_dir/debug/$DESK_TOOLS_PKG"
  feature_map_bin="$server_target_dir/debug/af-feature-map-check"
  ensure_desk_tools_bins "$need_desk_tools" "$need_feature_map_bin"

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_ts_contracts; then
    if ! "$desk_tools_bin" gen-ts-contracts --out "$GENERATED_CONTRACTS_DIR" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (generated TS contracts drifted; run af-desk-tools gen-ts-contracts --out $GENERATED_CONTRACTS_REL)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gen_ts_contracts (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_spacing_tokens; then
    if ! "$desk_tools_bin" gen-spacing-tokens --repo-root "$REPO_ROOT" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (generated spacing tokens drifted; run af-desk-tools gen-spacing-tokens --write)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gen_spacing_tokens (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gen_design_tokens; then
    if ! "$desk_tools_bin" gen-design-tokens --repo-root "$REPO_ROOT" --check --strict-wiring; then
      echo "check-adr-ci.sh: Stage 10 failed (generated design tokens drifted; run af-desk-tools gen-design-tokens --write)" >&2
      exit 1
    fi
  else
    echo "[stage 10/${TOTAL_STAGES}] skip substep gen_design_tokens (no changed files match inputs)"
  fi

  if [ "$run_all" -eq 1 ] || stage10_substep_is_selected gallery_tokens; then
    if ! node "$REPO_ROOT/tools/generate-mobile-tokens.mjs" --check; then
      echo "check-adr-ci.sh: Stage 10 failed (run node tools/generate-mobile-tokens.mjs)" >&2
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
    "$desk_tools_bin" contract-parity-gate --repo-root "$REPO_ROOT" --base "$BASE_REF"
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
        if ! "$desk_tools_bin" completion-report --repo-root "$REPO_ROOT" --base "$BASE_REF" --out "$STAGE10_TMP_REPORT"; then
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
    "$feature_map_bin" "${feature_map_args[@]}"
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
  ensure_desk_tools_bins 1 0
  local desk_tools_bin
  desk_tools_bin="$(resolve_server_target_dir)/debug/$DESK_TOOLS_PKG"
  "$desk_tools_bin" settings-effect-gate --repo-root "$REPO_ROOT"
  "$desk_tools_bin" release-audit-gate --repo-root "$REPO_ROOT" --release

  local server_profile desk_server_bin
  server_profile="$(resolve_release_profile)"
  desk_server_bin="$(resolve_server_target_dir)/$server_profile/$DESK_SERVER_PKG"
  if [ ! -x "$desk_server_bin" ]; then
    echo "check-adr-ci.sh: Stage 11 failed (missing executable $desk_server_bin; Stage 6 builds it)" >&2
    exit 1
  fi
  AF_DESK_SERVER_BIN="$desk_server_bin" \
  AFDESK_SERVER_BIN="$desk_server_bin" \
    cargo test --locked --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" --lib "${STAGE11_GPUI_TEST_ARGS[@]}"
}

stage12_worker_stop() {
  local sig_rc="$1"
  set +e
  if [ "${active_child_pid:-}" != "" ]; then
    stage12_kill_tree "$active_child_pid"
    wait "$active_child_pid" 2>/dev/null || true
    active_child_pid=""
  fi
  exit "$sig_rc"
}

stage12_run_batch() {
  local pool_dir="$1"
  local jobs="$2"
  local repo_root="$3"
  local runner_bin="$4"
  local server_bin="$5"
  local expect_fail="$6"
  shift 6
  [ "$#" -gt 0 ] || return 0
  local -a paths=("$@")
  local total="${#paths[@]}"
  local claim_dir="$pool_dir/claims"
  mkdir -p "$claim_dir"
  local workers="$jobs"
  if [ "$workers" -gt "$total" ]; then
    workers="$total"
  fi
  STAGE12_WORKER_PIDS=()
  local w=0 pid
  while [ "$w" -lt "$workers" ]; do
    (
      set -uo pipefail
      local i=0 rc rel_path
      local active_child_pid=""
      trap 'stage12_worker_stop 130' INT
      trap 'stage12_worker_stop 143' TERM
      while [ "$i" -lt "$total" ]; do
        if mkdir "$claim_dir/$i" 2>/dev/null; then
          rel_path="${paths[$i]}"
          set +e
          if [ "$expect_fail" -eq 1 ]; then
            (cd "$repo_root" && "$runner_bin" run --tier fake --server-bin "$server_bin" --expect-fail --only "$rel_path") >"$pool_dir/$i.out" 2>&1 &
          else
            (cd "$repo_root" && "$runner_bin" run --tier fake --server-bin "$server_bin" --only "$rel_path") >"$pool_dir/$i.out" 2>&1 &
          fi
          active_child_pid=$!
          wait "$active_child_pid"
          rc=$?
          active_child_pid=""
          set -e
          printf '%s\n' "$rc" >"$pool_dir/$i.rc"
        fi
        i=$((i + 1))
      done
    ) &
    STAGE12_WORKER_PIDS+=("$!")
    w=$((w + 1))
  done
  for pid in "${STAGE12_WORKER_PIDS[@]}"; do
    wait "$pid" || true
  done
  STAGE12_WORKER_PIDS=()
}

resolve_stage12_jobs() {
  local raw="2"
  if [ -n "${AF_STAGE12_JOBS+x}" ]; then
    raw="$AF_STAGE12_JOBS"
  fi
  case "$raw" in
    ""|*[!0-9]*|0*)
      echo "check-adr-ci.sh: Stage 12 failed (AF_STAGE12_JOBS must be a positive integer, got '$raw')" >&2
      exit 2
      ;;
  esac
  if [ "${#raw}" -gt 4 ] || [ "$raw" -gt 8 ]; then
    printf '8'
  else
    printf '%s' "$raw"
  fi
}

run_stage_12() {
  local target_dir server_profile desk_server_bin journey_runner_bin stage12_jobs
  target_dir="$(resolve_server_target_dir)"
  server_profile="$(resolve_release_profile)"
  desk_server_bin="$target_dir/$server_profile/$DESK_SERVER_PKG"
  journey_runner_bin="$target_dir/release/$JOURNEY_RUNNER_PKG"
  if [ ! -x "$desk_server_bin" ]; then
    echo "check-adr-ci.sh: Stage 12 failed (missing executable $desk_server_bin; Stage 6 builds it)" >&2
    exit 1
  fi
  if [ ! -x "$journey_runner_bin" ]; then
    echo "check-adr-ci.sh: Stage 12 failed (missing executable $journey_runner_bin; Stage 6 builds it)" >&2
    exit 1
  fi
  stage12_jobs="$(resolve_stage12_jobs)"

  local journeys_raw=""
  if [ -d "$REPO_ROOT/tests/journeys" ]; then
    journeys_raw="$(cd "$REPO_ROOT" && find tests/journeys -type f -name '*.journey.json' ! -name 'TEMPLATE.journey.json' | LC_ALL=C sort)"
  fi
  local -a journey_paths=()
  local rel_path
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    journey_paths+=("$rel_path")
  done <<EOF
$journeys_raw
EOF

  local redlist_raw=""
  if [ -d "$REPO_ROOT/tests/journeys-redlist" ]; then
    redlist_raw="$(cd "$REPO_ROOT" && find tests/journeys-redlist -type f -name '*.journey.json' ! -name 'TEMPLATE.journey.json' | LC_ALL=C sort)"
  fi
  local -a redlist_paths=()
  while IFS= read -r rel_path; do
    [ -n "$rel_path" ] || continue
    redlist_paths+=("$rel_path")
  done <<EOF
$redlist_raw
EOF

  STAGE12_TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-stage12.XXXXXX")"

  local journey_total=0
  local journey_pass=0
  local journey_fail=0
  local journey_harness_error=0
  local regression_fail=0
  local rc i
  if [ "${#journey_paths[@]}" -gt 0 ]; then
    local journeys_pool="$STAGE12_TMP_DIR/journeys"
    stage12_run_batch "$journeys_pool" "$stage12_jobs" "$REPO_ROOT" "$journey_runner_bin" "$desk_server_bin" 0 "${journey_paths[@]}"
    i=0
    while [ "$i" -lt "${#journey_paths[@]}" ]; do
      rel_path="${journey_paths[$i]}"
      journey_total=$((journey_total + 1))
      if [ ! -f "$journeys_pool/$i.rc" ]; then
        journey_fail=$((journey_fail + 1))
        journey_harness_error=$((journey_harness_error + 1))
        echo "  [journey FAIL rc=missing (harness-error)] $rel_path" >&2
        if [ -s "$journeys_pool/$i.out" ]; then
          sed 's/^/    /' "$journeys_pool/$i.out" >&2
        fi
        i=$((i + 1))
        continue
      fi
      rc="$(cat "$journeys_pool/$i.rc")"
      case "$rc" in
        ""|*[!0-9]*)
          journey_fail=$((journey_fail + 1))
          journey_harness_error=$((journey_harness_error + 1))
          echo "  [journey FAIL rc=invalid (harness-error)] $rel_path" >&2
          if [ -s "$journeys_pool/$i.out" ]; then
            sed 's/^/    /' "$journeys_pool/$i.out" >&2
          fi
          i=$((i + 1))
          continue
          ;;
      esac
      if [ "$rc" -eq 0 ]; then
        journey_pass=$((journey_pass + 1))
        echo "  [journey PASS rc=0] $rel_path"
      else
        journey_fail=$((journey_fail + 1))
        case "$rel_path" in
          tests/journeys/regression/*)
            regression_fail=$((regression_fail + 1))
            echo "  [journey FAIL rc=${rc} (regression-floor)] $rel_path" >&2
            if [ -s "$journeys_pool/$i.out" ]; then
              sed 's/^/    /' "$journeys_pool/$i.out" >&2
            fi
            ;;
          *)
            echo "  [journey FAIL rc=${rc} (report-only)] $rel_path"
            if [ -s "$journeys_pool/$i.out" ]; then
              sed 's/^/    /' "$journeys_pool/$i.out"
            fi
            ;;
        esac
      fi
      i=$((i + 1))
    done
  fi
  echo "[stage 12/${TOTAL_STAGES}] journeys summary: total=${journey_total} pass=${journey_pass} fail=${journey_fail} regression_fail=${regression_fail}"

  local redlist_total=0
  local redlist_still_red=0
  local redlist_unexpected_pass=0
  local redlist_harness_error=0
  if [ "${#redlist_paths[@]}" -gt 0 ]; then
    local redlist_pool="$STAGE12_TMP_DIR/redlist"
    stage12_run_batch "$redlist_pool" "$stage12_jobs" "$REPO_ROOT" "$journey_runner_bin" "$desk_server_bin" 1 "${redlist_paths[@]}"
    i=0
    while [ "$i" -lt "${#redlist_paths[@]}" ]; do
      rel_path="${redlist_paths[$i]}"
      redlist_total=$((redlist_total + 1))
      if [ ! -f "$redlist_pool/$i.rc" ]; then
        redlist_harness_error=$((redlist_harness_error + 1))
        echo "  [redlist HARNESS_ERROR rc=missing] $rel_path" >&2
        if [ -s "$redlist_pool/$i.out" ]; then
          sed 's/^/    /' "$redlist_pool/$i.out" >&2
        fi
        i=$((i + 1))
        continue
      fi
      rc="$(cat "$redlist_pool/$i.rc")"
      case "$rc" in
        ""|*[!0-9]*)
          redlist_harness_error=$((redlist_harness_error + 1))
          echo "  [redlist HARNESS_ERROR rc=invalid] $rel_path" >&2
          if [ -s "$redlist_pool/$i.out" ]; then
            sed 's/^/    /' "$redlist_pool/$i.out" >&2
          fi
          i=$((i + 1))
          continue
          ;;
      esac
      if [ "$rc" -eq 0 ]; then
        redlist_still_red=$((redlist_still_red + 1))
        echo "  [redlist STILL_RED rc=0] $rel_path"
      elif [ "$rc" -eq 1 ]; then
        redlist_unexpected_pass=$((redlist_unexpected_pass + 1))
        echo "  [redlist UNEXPECTED_PASS rc=1] $rel_path" >&2
        if [ -s "$redlist_pool/$i.out" ]; then
          sed 's/^/    /' "$redlist_pool/$i.out" >&2
        fi
      else
        redlist_harness_error=$((redlist_harness_error + 1))
        echo "  [redlist HARNESS_ERROR rc=${rc}] $rel_path" >&2
        if [ -s "$redlist_pool/$i.out" ]; then
          sed 's/^/    /' "$redlist_pool/$i.out" >&2
        fi
      fi
      i=$((i + 1))
    done
  fi
  echo "[stage 12/${TOTAL_STAGES}] redlist summary: total=${redlist_total} still_red=${redlist_still_red} unexpected_pass=${redlist_unexpected_pass} harness_error=${redlist_harness_error}"

  rm -rf -- "$STAGE12_TMP_DIR"
  STAGE12_TMP_DIR=""

  if [ "$journey_harness_error" -gt 0 ]; then
    echo "check-adr-ci.sh: Stage 12 failed (journey harness error count=${journey_harness_error})" >&2
    exit 2
  fi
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

  if [ -n "$ONLY_STAGE10_SUBSTEPS" ]; then
    parse_only_stage10_substeps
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
