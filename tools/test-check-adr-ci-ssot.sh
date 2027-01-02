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
kill_tree() {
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

WORKER_PIDS=()
cleanup() {
  trap '' INT TERM
  local pid
  if [ "${#WORKER_PIDS[@]}" -gt 0 ]; then
    for pid in "${WORKER_PIDS[@]}"; do
      kill -TERM "$pid" 2>/dev/null || true
    done
    for pid in "${WORKER_PIDS[@]}"; do
      wait "$pid" 2>/dev/null || true
    done
    WORKER_PIDS=()
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$TMP_DIR/tmpdir"
export TMPDIR="$TMP_DIR/tmpdir"

detect_jobs() {
  local ncpu=""
  if command -v nproc >/dev/null 2>&1; then
    ncpu="$(nproc 2>/dev/null || true)"
  fi
  case "$ncpu" in
    ""|*[!0-9]*|0*)
      ncpu=""
      if command -v sysctl >/dev/null 2>&1; then
        ncpu="$(sysctl -n hw.ncpu 2>/dev/null || true)"
      fi
      ;;
  esac
  case "$ncpu" in
    ""|*[!0-9]*|0*) ncpu=4 ;;
  esac
  if [ "${#ncpu}" -gt 4 ] || [ "$ncpu" -gt 8 ]; then
    echo 8
  else
    echo "$ncpu"
  fi
}

SSOT_TEST_JOBS="${SSOT_TEST_JOBS:-$(detect_jobs)}"
case "$SSOT_TEST_JOBS" in
  ""|*[!0-9]*|0*)
    echo "FAIL: SSOT_TEST_JOBS must be a positive integer (1..1024), got '$SSOT_TEST_JOBS'" >&2
    exit 1
    ;;
esac
if [ "${#SSOT_TEST_JOBS}" -gt 4 ] || [ "$SSOT_TEST_JOBS" -gt 1024 ]; then
  echo "FAIL: SSOT_TEST_JOBS must be a positive integer (1..1024), got '$SSOT_TEST_JOBS'" >&2
  exit 1
fi

USE_CP_CLONE=0
mkdir "$TMP_DIR/.clone-src"
printf 'ok\n' > "$TMP_DIR/.clone-src/f"
if cp -cR "$TMP_DIR/.clone-src" "$TMP_DIR/.clone-dst" 2>/dev/null; then
  USE_CP_CLONE=1
fi
rm -rf "$TMP_DIR/.clone-src" "$TMP_DIR/.clone-dst"

copy_tree() {
  local src="$1"
  local dst="$2"
  rm -rf "$dst"
  if [ "$USE_CP_CLONE" -eq 1 ]; then
    cp -cR "$src" "$dst"
  else
    cp -R "$src" "$dst"
  fi
}

worker_stop() {
  local sig_rc="$1"
  set +e
  if [ "${active_child_pid:-}" != "" ]; then
    kill_tree "$active_child_pid"
    wait "$active_child_pid" 2>/dev/null || true
    active_child_pid=""
  fi
  exit "$sig_rc"
}

worker_loop() {
  local claim_dir="$1"
  local pool_dir="$2"
  local total="$3"
  local worker_fn="$4"
  local i rc
  local active_child_pid=""
  trap 'worker_stop 130' INT
  trap 'worker_stop 143' TERM
  i=0
  while [ "$i" -lt "$total" ]; do
    if mkdir "$claim_dir/$i" 2>/dev/null; then
      set +e
      (
        set -euo pipefail
        "$worker_fn" "$i" "$pool_dir/$i"
      ) >"$pool_dir/$i.out" 2>&1 &
      active_child_pid=$!
      wait "$active_child_pid"
      rc=$?
      active_child_pid=""
      set -e
      printf '%s\n' "$rc" > "$pool_dir/$i.rc"
    fi
    i=$((i + 1))
  done
}

run_job_pool() {
  local pool_name="$1"
  local total="$2"
  local worker_fn="$3"
  local pool_dir="$TMP_DIR/pool-${pool_name}"
  local claim_dir="$pool_dir/claims"
  local workers="$SSOT_TEST_JOBS"
  local i w pid rc label fail_count pass_count

  rm -rf "$pool_dir"
  mkdir -p "$claim_dir"

  if [ "$workers" -gt "$total" ]; then
    workers="$total"
  fi

  WORKER_PIDS=()
  w=0
  while [ "$w" -lt "$workers" ]; do
    worker_loop "$claim_dir" "$pool_dir" "$total" "$worker_fn" &
    WORKER_PIDS+=("$!")
    w=$((w + 1))
  done
  for pid in "${WORKER_PIDS[@]}"; do
    wait "$pid" || true
  done
  WORKER_PIDS=()

  fail_count=0
  pass_count=0
  i=0
  while [ "$i" -lt "$total" ]; do
    label="case_${i}"
    if [ -f "$pool_dir/$i.label" ]; then
      label="$(cat "$pool_dir/$i.label")"
    fi
    if [ ! -f "$pool_dir/$i.rc" ]; then
      echo "FAIL ($label): worker exited without recording status" >&2
      if [ -f "$pool_dir/$i.out" ]; then
        cat "$pool_dir/$i.out" >&2
      fi
      fail_count=$((fail_count + 1))
    else
      rc="$(cat "$pool_dir/$i.rc")"
      if [ "$rc" -ne 0 ]; then
        echo "FAIL ($label): exit=$rc" >&2
        if [ -f "$pool_dir/$i.out" ]; then
          cat "$pool_dir/$i.out" >&2
        fi
        fail_count=$((fail_count + 1))
      elif [ ! -f "$pool_dir/$i.pass" ]; then
        echo "FAIL ($label): worker exited 0 without recording pass marker" >&2
        fail_count=$((fail_count + 1))
      else
        pass_count=$((pass_count + 1))
      fi
    fi
    i=$((i + 1))
  done

  if [ "$fail_count" -ne 0 ]; then
    echo "FAIL: ${pool_name} failed (${fail_count}/${total} cases)" >&2
    exit 1
  fi
  POOL_PASS_COUNT="$pass_count"
}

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
STAGE|8|provider_conformance|run_stage_8|provider conformance + bot permission e2e suites|server-rs/Cargo.toml:af-desk-server::agy_pm_sandbox_e2e+git_dir_isolation+af_op_permissions_e2e+lsp_manager_ls2_e2e+lsp_swarm_advisory_ls8_e2e+s8_bundle_1+s8_bundle_2+s8_bundle_3+s8_bundle_4+s8_bundle_5::creating_a_plan_closes_repro_requests+decision_metrics+conversation_grounding+policy_shadow+worktree_retirement+tests::core::empty_or_missing_quote_is_rejected+tests::core::t_ref_corpus_server_side_matches_shared_fixture+tests::routes3::real_http_router_returns_503_by_default+tests::sessions::running_server_guards_every_provider_login_path+tests::sessions::every_provider_keeps_sessions_out_of_the_home_folder
STAGE|9|af_arch_lint|run_stage_9|af-arch-lint architecture boundary & meta-policy gate|server-rs/Cargo.toml:af-arch-lint,.agent-flow/arch-rules.toml
STAGE|10|desk_tools_and_zero_python|run_stage_10|af-desk-tools offline deterministic self-tests, contract parity, model drift & zero-python gate|git:zero-python,server-rs/Cargo.toml:af-desk-tools+af-journey-runner+af-policy+af-protocol+af-desk-core+af-desk-qa-browser+af-desk-direct-api+af-desk-providers+af-desk-sessions+af-desk-factory+af-desk-bots+af-desk-routes+af-desk-db-core+af-desk-db-base+af-desk-db-sessions+af-desk-db-bots+af-desk-db-usage+af-desk-db-access+af-desk-db-delivery+af-desk-db+af-vault+af-remote-secure+af-tamper-verdict+af-arch-lint+af-desk-server+af-review-gate+af-factory-core+af-redact+af-skills-sync+af-factory-eval+af-shadow-verifier+af-skill-bundle+af-skills-mcp+af-qa-node+af-remote-relay,server-rs/Cargo.toml:af-journey-runner::j09_fake_cost+journey_l1_core+journey_l1_sandbox,server-rs/Cargo.toml:af-desk-server::account_failover_bot_e2e+account_failover_session_e2e+af_abort_target+af_attach_loop_e2e+af_review_q2_e2e+agent_config_unified_api+agy_model_discovery+agy_usage_probe+artifact_security+automations_engine_g05_g59_e2e+automations_starter_templates_upcoming_e2e+batch1_reads+batch2_control_crud+batch3_sessions_bots+batch4_realtime_cutover+bot_approvals_g10_e2e+bot_browser_switch_e2e+bot_tool_approval_execute_e2e+bot_channel_owner_only+bot_genui_g66_e2e+bot_message_phase_e2e+bot_runner_mcp_4axis+bot_runtime_4axis_routes+bot_skill_health_api+bot_skills_g4_e2e+bot_skills_g67_e2e+bot_subagents_e2e+bot_templates_g15_e2e+bot_workflows_g11_g39_e2e+bots_backup_onboarding_e2e+bots_fail_closed+bots_library_integrity+browser_core_w14+browser_live_e2e+capability_contract+channel_pairings_security+channels_connectors_p3_e2e+channels_ops_tickets_inbound_g32_e2e+claude_session_isolation+login_dirs_read_deny_e2e+codebase_gardener_bot_e2e+codeden_678_685_http+codeden_679_provider_disable+codeden_684_project_config_http+completion_checks_e2e+combo_e2e_matrix+dark_factory_integration+decision_evidence_e2e+deep_drill_bot_e2e+derived_sessions_e2e+desk_doctor_cli+desk_ux_reliability_wave_b+everyday_think_sessions+external_mcp_installs_e2e+factory_admit_issue_key+factory_followups_set_type_e2e+factory_loop_e2e+fix_rust_agy_codex_audit+fix_rust_effort_validation+gap_closure_integration+github_cli_g34_g35_e2e+history_paging+host_boot_hold_and_adopt+host_cli+idle_compaction_e2e+leader_ro_pm_e2e+market_research_skill_e2e+mcp_endpoint_spec+mcp_p1_runtime_and_diff_e2e+mcp_png_boundary+mcp_security_p0+mobile_auth_surface+mobile_bot_chat_tailscale_e2e+mobile_pair_e2e+mobile_parity_e2e+mobile_qa_contract+model_switch_and_realtime_fixes+no_comment_policy_e2e+oncall_repro_e2e+pm_session_perf_and_display+proc_profiles_hardening+progress_heartbeats_e2e+project_add_diagnostic+project_brief_mcp_e2e+project_settings_clone_e2e+projects_create_contract_e2e+provider_account_probe_e2e+publish_credential+qa_arm_b_synthetic_verdicts+qa_browser_cdp+qa_build_binding_regression+qa_commit_sha_and_artifact_g4+qa_evidence_strict_contract+qa_mobile_local_e2e+qa_node_lease_and_room_dedup+qa_node_security_and_artifacts+qa_summary_e2e+runtime_reliability_hardening+schedule_calendar+security_fs_cors_repairing+self_improvement_api+session_chat_runner+session_tool_approval_e2e+settings_g48_e2e+settings_g49_e2e+setup_onboarding_api+skill_mcp_bridge_e2e+skills_auto_loader_e2e+slash_commands_g54_e2e+smalls_parity_e2e+ssh_attach_security+stream_drain_resilience+tailscale_desired+tailscale_serve_pairing+usage_initiator_kind_journey_e2e+usage_ledger_e2e+user_regression_cases+vault_crypto_opt_a+voice_g55_e2e+w7c_tier1_e2e+w8_ux_2b_e2e+wave0_integration+work_items_compaction_e2e+workbench_git_ahead_behind_and_turns+workbench_git_write_lease,server-rs/Cargo.toml:af-desk-server::skills_sync_e2e,experiments/desk-gpui/Cargo.toml:desk-protocol::property_client+bots_protocol+cloud_remote_qa+decision_card_hostile_fixtures+genui_protocol+health_studio_protocol+protocol_integration+protocol_unit+realtime_sync_regressions,app:vitest@codeden/web+@codeden/contracts,app/apps/web/e2e/property-marketplace.journey.ts,app/apps/web/e2e/bots-c55-memory-live.spec.ts,app/apps/web/src/generated/contracts,design/tokens/spacing.json,design/tokens/colors.json,design/tokens/primitives.json,design/model/Cargo.toml:check_model_drift
STAGE|11|release_wiring_ratchet|run_stage_11|Release wiring & audit ratchet (G1/G3/G5 --release) + desk-protocol real-server e2e|server-rs/Cargo.toml:af-desk-server::g1_wiring_gate+af-desk-tools,experiments/desk-gpui/Cargo.toml:desk-protocol::lib+bots_write_scope_real_server_e2e+setup_broken_real_server_e2e+provider_cli_update_real_server_e2e+provider_login_remote_real_server_e2e+c22_subagent_projection+personal_management_real_server+connectors_real_server_journey+github_sdk_real_server_e2e+project_add_real_server_e2e+routine_dry_run_server_e2e+think_session_real_server_e2e
STAGE|12|journeys_and_redlist|run_stage_12|Journeys (report-only) & red-list --expect-fail gate|server-rs/Cargo.toml:af-journey-runner+af-desk-server,tests/journeys,tests/journeys-redlist
EXPLICIT_STAGE|pinned-af|server-rs/Cargo.toml:af-desk-server::pinned_af_capability_contract
TEST|server-rs/Cargo.toml|af-adr-lint|flags:
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+agy_pm_sandbox_e2e+--test+git_dir_isolation+--test+af_op_permissions_e2e+--test+lsp_manager_ls2_e2e+--test+lsp_swarm_advisory_ls8_e2e+--test+s8_bundle_1+--test+s8_bundle_2+--test+s8_bundle_3+--test+s8_bundle_4+--test+s8_bundle_5
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--lib+--+creating_a_plan_closes_repro_requests+decision_metrics+conversation_grounding+policy_shadow+worktree_retirement+tests::core::empty_or_missing_quote_is_rejected+tests::core::t_ref_corpus_server_side_matches_shared_fixture+tests::routes3::real_http_router_returns_503_by_default+tests::sessions::running_server_guards_every_provider_login_path+tests::sessions::every_provider_keeps_sessions_out_of_the_home_folder
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--features+synthetic-provider+--test+fourth_provider_e2e
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+pinned_af_capability_contract
TEST|server-rs/Cargo.toml|af-desk-tools|flags:
TEST|server-rs/Cargo.toml|af-journey-runner|flags:--lib+--bins
TEST|server-rs/Cargo.toml|af-policy|flags:
TEST|server-rs/Cargo.toml|af-protocol|flags:
TEST|server-rs/Cargo.toml|af-desk-core|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-qa-browser|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-direct-api|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-providers|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-sessions|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-factory|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-bots|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-routes|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-core|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-base|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-sessions|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-bots|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-usage|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-access|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db-delivery|flags:--lib
TEST|server-rs/Cargo.toml|af-desk-db|flags:--lib+--test+all+--test+db_bots+--test+db_sessions+--test+db_access_ops
TEST|server-rs/Cargo.toml|af-vault|flags:--test+keychain_file+--test+vault_opt_a
TEST|server-rs/Cargo.toml|af-remote-secure|flags:--lib+--test+e2ee_adversarial
TEST|server-rs/Cargo.toml|af-tamper-verdict|flags:
TEST|server-rs/Cargo.toml|af-arch-lint|flags:--test+execution_sites_policy_matrix+--test+agy_terms_rules_matrix+--test+arch_lint+--test+routing_boundary+--test+rust_module_graph_adapter+--test+secret_prefix_ssot_matrix
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--lib+--test+room_runner_e2e+--test+room_summary_e2e+--test+triangulation_e2e+--test+qa_codemode_mcp_e2e+--test+property_suite+--test+provider_account_api_key+--bin+desk-doctor
TEST|server-rs/Cargo.toml|af-review-gate|flags:--lib+--bin+af-review-gate+--test+attribute+--test+calibrate+--test+shadow_and_breaker+--test+eval_b8+--test+golden_set+--test+metrics_breaker+--test+review_gate+--test+tier_eligibility
TEST|server-rs/Cargo.toml|af-factory-core|flags:--test+checks_limits_and_metrics+--test+regression+--test+state_machine_and_plan
TEST|server-rs/Cargo.toml|af-redact|flags:--lib+--test+corpus+--test+png_corpus
TEST|server-rs/Cargo.toml|af-skills-sync|flags:--lib+--test+list_pages+--test+sync_identity+--test+sync_matrix
TEST|server-rs/Cargo.toml|af-factory-eval|flags:--lib
TEST|server-rs/Cargo.toml|af-shadow-verifier|flags:--lib+--bin+af-shadow-verifier
TEST|server-rs/Cargo.toml|af-skill-bundle|flags:--lib+--test+auto_resolve_and_verify+--test+publish_gate+--test+signing+--test+skill_bundle+--test+store
TEST|server-rs/Cargo.toml|af-skills-mcp|flags:--test+auto_search_and_verify+--test+catalog_overlap+--test+local_http+--test+native_sep2640+--test+skills_mcp+--test+store
TEST|server-rs/Cargo.toml|af-qa-node|flags:--lib+--test+qa_node_cli_e2e
TEST|server-rs/Cargo.toml|af-remote-relay|flags:--lib+--bin+af-remote-relay+--test+relay_integration
TEST|server-rs/Cargo.toml|af-journey-runner|flags:--test+j09_fake_cost+--test+journey_l1_core+--test+journey_l1_sandbox
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+account_failover_bot_e2e+--test+account_failover_session_e2e+--test+af_abort_target+--test+af_attach_loop_e2e+--test+af_review_q2_e2e+--test+agent_config_unified_api+--test+agy_model_discovery+--test+agy_usage_probe+--test+artifact_security+--test+automations_engine_g05_g59_e2e+--test+automations_starter_templates_upcoming_e2e+--test+batch1_reads+--test+batch2_control_crud+--test+batch3_sessions_bots+--test+batch4_realtime_cutover+--test+bot_approvals_g10_e2e+--test+bot_browser_switch_e2e+--test+bot_tool_approval_execute_e2e+--test+bot_channel_owner_only+--test+bot_genui_g66_e2e+--test+bot_message_phase_e2e+--test+bot_runner_mcp_4axis+--test+bot_runtime_4axis_routes+--test+bot_skill_health_api+--test+bot_skills_g4_e2e+--test+bot_skills_g67_e2e+--test+bot_subagents_e2e+--test+bot_templates_g15_e2e+--test+bot_workflows_g11_g39_e2e+--test+bots_backup_onboarding_e2e+--test+bots_fail_closed+--test+bots_library_integrity+--test+browser_core_w14+--test+browser_live_e2e+--test+capability_contract+--test+channel_pairings_security+--test+channels_connectors_p3_e2e+--test+channels_ops_tickets_inbound_g32_e2e+--test+claude_session_isolation+--test+login_dirs_read_deny_e2e+--test+codebase_gardener_bot_e2e+--test+codeden_678_685_http+--test+codeden_679_provider_disable+--test+codeden_684_project_config_http+--test+completion_checks_e2e+--test+combo_e2e_matrix+--test+dark_factory_integration+--test+decision_evidence_e2e+--test+deep_drill_bot_e2e+--test+derived_sessions_e2e+--test+desk_doctor_cli+--test+desk_ux_reliability_wave_b+--test+everyday_think_sessions+--test+external_mcp_installs_e2e+--test+factory_admit_issue_key+--test+factory_followups_set_type_e2e+--test+factory_loop_e2e+--test+fix_rust_agy_codex_audit+--test+fix_rust_effort_validation+--test+gap_closure_integration+--test+github_cli_g34_g35_e2e+--test+history_paging+--test+host_boot_hold_and_adopt+--test+host_cli+--test+idle_compaction_e2e+--test+leader_ro_pm_e2e+--test+market_research_skill_e2e+--test+mcp_endpoint_spec+--test+mcp_p1_runtime_and_diff_e2e+--test+mcp_png_boundary+--test+mcp_security_p0+--test+mobile_auth_surface+--test+mobile_bot_chat_tailscale_e2e+--test+mobile_pair_e2e+--test+mobile_parity_e2e+--test+mobile_qa_contract+--test+model_switch_and_realtime_fixes+--test+no_comment_policy_e2e+--test+oncall_repro_e2e+--test+pm_session_perf_and_display+--test+proc_profiles_hardening+--test+progress_heartbeats_e2e+--test+project_add_diagnostic+--test+project_brief_mcp_e2e+--test+project_settings_clone_e2e+--test+projects_create_contract_e2e+--test+provider_account_probe_e2e+--test+publish_credential+--test+qa_arm_b_synthetic_verdicts+--test+qa_browser_cdp+--test+qa_build_binding_regression+--test+qa_commit_sha_and_artifact_g4+--test+qa_evidence_strict_contract+--test+qa_mobile_local_e2e+--test+qa_node_lease_and_room_dedup+--test+qa_node_security_and_artifacts+--test+qa_summary_e2e+--test+runtime_reliability_hardening+--test+schedule_calendar+--test+security_fs_cors_repairing+--test+self_improvement_api+--test+session_chat_runner+--test+session_tool_approval_e2e+--test+settings_g48_e2e+--test+settings_g49_e2e+--test+setup_onboarding_api+--test+skill_mcp_bridge_e2e+--test+skills_auto_loader_e2e+--test+slash_commands_g54_e2e+--test+smalls_parity_e2e+--test+ssh_attach_security+--test+stream_drain_resilience+--test+tailscale_desired+--test+tailscale_serve_pairing+--test+usage_initiator_kind_journey_e2e+--test+usage_ledger_e2e+--test+user_regression_cases+--test+vault_crypto_opt_a+--test+voice_g55_e2e+--test+w7c_tier1_e2e+--test+w8_ux_2b_e2e+--test+wave0_integration+--test+work_items_compaction_e2e+--test+workbench_git_ahead_behind_and_turns+--test+workbench_git_write_lease
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--features+skills-sync+--test+skills_sync_e2e
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--test+property_client
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--test+bots_protocol+--test+cloud_remote_qa+--test+decision_card_hostile_fixtures+--test+genui_protocol+--test+health_studio_protocol+--test+protocol_integration+--test+protocol_unit+--test+realtime_sync_regressions
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+g1_wiring_gate
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--lib+--test+bots_write_scope_real_server_e2e+--test+setup_broken_real_server_e2e+--test+provider_cli_update_real_server_e2e+--test+provider_login_remote_real_server_e2e+--test+c22_subagent_projection+--test+personal_management_real_server+--test+connectors_real_server_journey+--test+github_sdk_real_server_e2e+--test+project_add_real_server_e2e+--test+routine_dry_run_server_e2e+--test+think_session_real_server_e2e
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
STAGE8_LIB_FILTER_SUMMARY="$(printf '%s\n' "$EXPECTED_SSOT" | awk -F'|' '$1 == "TEST" && $3 == "af-desk-server" && index($4, "--lib+--+") > 0 { s=$4; sub(/^.*--lib+--\+/, "", s); print s }')"
if [ -z "$STAGE8_TARGET_SUMMARY" ]; then
  echo "FAIL: could not extract Stage 8 server test targets from EXPECTED_SSOT" >&2
  exit 1
fi
IFS='+' read -r -a STAGE8_SERVER_TEST_TARGETS <<< "$STAGE8_TARGET_SUMMARY"
IFS='+' read -r -a STAGE8_LIB_TEST_FILTERS <<< "$STAGE8_LIB_FILTER_SUMMARY"
if [ "${#STAGE8_SERVER_TEST_TARGETS[@]}" -eq 0 ]; then
  echo "FAIL: extracted empty Stage 8 server test target list" >&2
  exit 1
fi
if [ "${#STAGE8_LIB_TEST_FILTERS[@]}" -eq 0 ]; then
  echo "FAIL: extracted empty Stage 8 lib test filter list" >&2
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
  "tools/arch-lint.sh" \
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
    "$box/server-rs/target/dist" \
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

  cat > "$box/tools/arch-lint.sh" <<'EOF'
#!/bin/sh
set -eu
echo "arch-lint:$*" >> "${MOCK_LOG:?}"
if [ "${MOCK_FAIL_STAGE:-}" = "9" ]; then
  exit 42
fi
exit 0
EOF
  chmod +x "$box/tools/arch-lint.sh"

  printf '#!/bin/sh\nexit 0\n' > "$box/server-rs/target/dist/af-desk-server"
  chmod +x "$box/server-rs/target/dist/af-desk-server"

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
    printf '#!/bin/sh\nset -eu\nSTAGE8_MOCK_TARGETS="%s"\nSTAGE8_MOCK_FILTERS="%s"\n' "${STAGE8_SERVER_TEST_TARGETS[*]}" "${STAGE8_LIB_TEST_FILTERS[*]}"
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
      *" --release "*)
        ;;
      *" -p af-desk-tools "*)
        manifest_dir=$(dirname "$4")
        mkdir -p "$manifest_dir/target/debug"
        case " $* " in
          *" --bin af-desk-tools "*)
            cat > "$manifest_dir/target/debug/af-desk-tools" <<'TOOL_EOF'
#!/bin/sh
set -eu
echo "desk-tools:$*" >> "${MOCK_LOG:?}"
case " $* " in
  *" gen-ts-contracts "*) [ "${MOCK_FAIL_STAGE:-}" != "10" ] || exit 42 ;;
  *" gen-spacing-tokens "*) [ "${MOCK_FAIL_STAGE:-}" != "10_spacing" ] || exit 42 ;;
  *" gen-design-tokens "*) [ "${MOCK_FAIL_STAGE:-}" != "10_design_tokens" ] || exit 42 ;;
  *" contract-parity-gate "*) [ "${MOCK_FAIL_STAGE:-}" != "10_parity" ] || exit 42 ;;
  *" completion-report "*) [ "${MOCK_FAIL_STAGE:-}" != "10_completion_report" ] || exit 42 ;;
  *" settings-effect-gate "*) [ "${MOCK_FAIL_STAGE:-}" != "11_g3" ] || exit 42 ;;
  *" release-audit-gate "*) [ "${MOCK_FAIL_STAGE:-}" != "11_g5" ] || exit 42 ;;
esac
exit 0
TOOL_EOF
            chmod +x "$manifest_dir/target/debug/af-desk-tools"
            ;;
        esac
        case " $* " in
          *" --bin af-feature-map-check "*)
            cat > "$manifest_dir/target/debug/af-feature-map-check" <<'FM_EOF'
#!/bin/sh
set -eu
echo "feature-map-check:$*" >> "${MOCK_LOG:?}"
[ "${MOCK_FAIL_STAGE:-}" != "10_feature_map" ] || exit 42
exit 0
FM_EOF
            chmod +x "$manifest_dir/target/debug/af-feature-map-check"
            ;;
        esac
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
        if [ "${MOCK_FAIL_STAGE:-}" != "8_empty_list" ]; then
          for mock_filter in $STAGE8_MOCK_FILTERS; do
            echo "mock::${mock_filter}: test"
          done
        fi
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
      *" --test skills_sync_e2e "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_skills_sync_e2e" ] && exit 42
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
      *" -p af-remote-secure "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_remote_secure" ] && exit 42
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
      *" -p af-remote-relay "*)
        [ "${MOCK_FAIL_STAGE:-}" = "10_remote_relay" ] && exit 42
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

  cat > "$box/bin/sleep" <<'EOF'
#!/usr/bin/env bash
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
      echo "src/sample.rs"
      exit 0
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
    "$box/bin/sleep" \
    "$box/bin/git"
}

echo "==> [2/4] Full 12-stage mocked positive execution"
TEMPLATE_BOX="$TMP_DIR/template"
build_sandbox "$TEMPLATE_BOX"
POS_BOX="$TMP_DIR/pos"
copy_tree "$TEMPLATE_BOX" "$POS_BOX"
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
    "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --profile dist" \
    "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -p af-journey-runner --bin af-journey-runner --release" \
    "gate:size-speed-gate --repo-root $POS_BOX --server-target-dir $POS_BOX/server-rs/target --server-profile dist --strict" \
    "lint-diff-stage7:--repo-root $POS_BOX --check-repo-guards --repo-guards-base main" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- --list" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test agy_pm_sandbox_e2e --test git_dir_isolation --test af_op_permissions_e2e --test lsp_manager_ls2_e2e --test lsp_swarm_advisory_ls8_e2e --test s8_bundle_1 --test s8_bundle_2 --test s8_bundle_3 --test s8_bundle_4 --test s8_bundle_5" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib -- creating_a_plan_closes_repro_requests decision_metrics conversation_grounding policy_shadow worktree_retirement tests::core::empty_or_missing_quote_is_rejected tests::core::t_ref_corpus_server_side_matches_shared_fixture tests::routes3::real_http_router_returns_503_by_default tests::sessions::running_server_guards_every_provider_login_path tests::sessions::every_provider_keeps_sessions_out_of_the_home_folder" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --features synthetic-provider --test fourth_provider_e2e" \
    "arch-lint:check --repo-root $POS_BOX --config $POS_BOX/.agent-flow/arch-rules.toml --base main" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-journey-runner --lib --bins" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-policy" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-protocol" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-core --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-qa-browser --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-direct-api --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-providers --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-sessions --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-factory --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-bots --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-routes --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-db --lib --test all --test db_bots --test db_sessions --test db_access_ops" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-vault --test keychain_file --test vault_opt_a" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-remote-secure --lib --test e2ee_adversarial" \
    "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --bin af-desk-server" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-journey-runner --test j09_fake_cost --test journey_l1_core --test journey_l1_sandbox" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test account_failover_bot_e2e --test account_failover_session_e2e --test af_abort_target --test af_attach_loop_e2e --test af_review_q2_e2e --test agent_config_unified_api --test agy_model_discovery --test agy_usage_probe --test artifact_security --test automations_engine_g05_g59_e2e --test automations_starter_templates_upcoming_e2e --test batch1_reads --test batch2_control_crud --test batch3_sessions_bots --test batch4_realtime_cutover --test bot_approvals_g10_e2e --test bot_browser_switch_e2e --test bot_tool_approval_execute_e2e --test bot_channel_owner_only --test bot_genui_g66_e2e --test bot_message_phase_e2e --test bot_runner_mcp_4axis --test bot_runtime_4axis_routes --test bot_skill_health_api --test bot_skills_g4_e2e --test bot_skills_g67_e2e --test bot_subagents_e2e --test bot_templates_g15_e2e --test bot_workflows_g11_g39_e2e --test bots_backup_onboarding_e2e --test bots_fail_closed --test bots_library_integrity --test browser_core_w14 --test browser_live_e2e --test capability_contract --test channel_pairings_security --test channels_connectors_p3_e2e --test channels_ops_tickets_inbound_g32_e2e --test claude_session_isolation --test login_dirs_read_deny_e2e --test codebase_gardener_bot_e2e --test codeden_678_685_http --test codeden_679_provider_disable --test codeden_684_project_config_http --test completion_checks_e2e --test combo_e2e_matrix --test dark_factory_integration --test decision_evidence_e2e --test deep_drill_bot_e2e --test derived_sessions_e2e --test desk_doctor_cli --test desk_ux_reliability_wave_b --test everyday_think_sessions --test external_mcp_installs_e2e --test factory_admit_issue_key --test factory_followups_set_type_e2e --test factory_loop_e2e --test fix_rust_agy_codex_audit --test fix_rust_effort_validation --test gap_closure_integration --test github_cli_g34_g35_e2e --test history_paging --test host_boot_hold_and_adopt --test host_cli --test idle_compaction_e2e --test leader_ro_pm_e2e --test market_research_skill_e2e --test mcp_endpoint_spec --test mcp_p1_runtime_and_diff_e2e --test mcp_png_boundary --test mcp_security_p0 --test mobile_auth_surface --test mobile_bot_chat_tailscale_e2e --test mobile_pair_e2e --test mobile_parity_e2e --test mobile_qa_contract --test model_switch_and_realtime_fixes --test no_comment_policy_e2e --test oncall_repro_e2e --test pm_session_perf_and_display --test proc_profiles_hardening --test progress_heartbeats_e2e --test project_add_diagnostic --test project_brief_mcp_e2e --test project_settings_clone_e2e --test projects_create_contract_e2e --test provider_account_probe_e2e --test publish_credential --test qa_arm_b_synthetic_verdicts --test qa_browser_cdp --test qa_build_binding_regression --test qa_commit_sha_and_artifact_g4 --test qa_evidence_strict_contract --test qa_mobile_local_e2e --test qa_node_lease_and_room_dedup --test qa_node_security_and_artifacts --test qa_summary_e2e --test runtime_reliability_hardening --test schedule_calendar --test security_fs_cors_repairing --test self_improvement_api --test session_chat_runner --test session_tool_approval_e2e --test settings_g48_e2e --test settings_g49_e2e --test setup_onboarding_api --test skill_mcp_bridge_e2e --test skills_auto_loader_e2e --test slash_commands_g54_e2e --test smalls_parity_e2e --test ssh_attach_security --test stream_drain_resilience --test tailscale_desired --test tailscale_serve_pairing --test usage_initiator_kind_journey_e2e --test usage_ledger_e2e --test user_regression_cases --test vault_crypto_opt_a --test voice_g55_e2e --test w7c_tier1_e2e --test w8_ux_2b_e2e --test wave0_integration --test work_items_compaction_e2e --test workbench_git_ahead_behind_and_turns --test workbench_git_write_lease" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --features skills-sync --test skills_sync_e2e" \
    "cargo:test --locked --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --test property_client" \
    "cargo:test --locked --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --test bots_protocol --test cloud_remote_qa --test decision_card_hostile_fixtures --test genui_protocol --test health_studio_protocol --test protocol_integration --test protocol_unit --test realtime_sync_regressions" \
    "pnpm:--dir $POS_BOX/app exec vitest run --project @codeden/web --project @codeden/contracts" \
    "pnpm:--dir $POS_BOX/app/apps/web exec tsx e2e/property-marketplace.journey.ts" \
    "pnpm:--dir $POS_BOX/app/apps/web run build" \
    "pnpm:--dir $POS_BOX/app/apps/web exec playwright install chromium" \
    "pnpm:--dir $POS_BOX/app/apps/web exec playwright test e2e/bots-c55-memory-live.spec.ts" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-tamper-verdict" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-arch-lint --test execution_sites_policy_matrix --test agy_terms_rules_matrix --test arch_lint --test routing_boundary --test rust_module_graph_adapter --test secret_prefix_ssot_matrix" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --lib --test room_runner_e2e --test room_summary_e2e --test triangulation_e2e --test qa_codemode_mcp_e2e --test property_suite --test provider_account_api_key --bin desk-doctor" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-review-gate --lib --bin af-review-gate --test attribute --test calibrate --test shadow_and_breaker --test eval_b8 --test golden_set --test metrics_breaker --test review_gate --test tier_eligibility" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-factory-core --test checks_limits_and_metrics --test regression --test state_machine_and_plan" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-redact --lib --test corpus --test png_corpus" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-skills-sync --lib --test list_pages --test sync_identity --test sync_matrix" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-factory-eval --lib" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-shadow-verifier --lib --bin af-shadow-verifier" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-skill-bundle --lib --test auto_resolve_and_verify --test publish_gate --test signing --test skill_bundle --test store" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-skills-mcp --test auto_search_and_verify --test catalog_overlap --test local_http --test native_sep2640 --test skills_mcp --test store" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-qa-node --lib --test qa_node_cli_e2e" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-remote-relay --lib --bin af-remote-relay --test relay_integration" \
    "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools --bin af-feature-map-check" \
    "desk-tools:contract-parity-gate --repo-root $POS_BOX --base main" \
    "cargo:run --locked --manifest-path $POS_BOX/design/model/Cargo.toml --bin check_model_drift -- --repo-root $POS_BOX --strict" \
    "desk-tools:gen-ts-contracts --out $POS_BOX/app/apps/web/src/generated/contracts --check" \
    "desk-tools:gen-spacing-tokens --repo-root $POS_BOX --check" \
    "desk-tools:gen-design-tokens --repo-root $POS_BOX --check --strict-wiring" \
    "cargo:test --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --features test-support --test g1_wiring_gate" \
    "desk-tools:settings-effect-gate --repo-root $POS_BOX" \
    "desk-tools:release-audit-gate --repo-root $POS_BOX --release" \
    "env:AF_DESK_SERVER_BIN=$POS_BOX/server-rs/target/dist/af-desk-server" \
    "env:AFDESK_SERVER_BIN=$POS_BOX/server-rs/target/dist/af-desk-server" \
    "cargo:test --locked --manifest-path $POS_BOX/experiments/desk-gpui/Cargo.toml -p desk-protocol --lib --test bots_write_scope_real_server_e2e --test setup_broken_real_server_e2e --test provider_cli_update_real_server_e2e --test provider_login_remote_real_server_e2e --test c22_subagent_projection --test personal_management_real_server --test connectors_real_server_journey --test github_sdk_real_server_e2e --test project_add_real_server_e2e --test routine_dry_run_server_e2e --test think_session_real_server_e2e" \
    "journey-runner:run --tier fake --server-bin $POS_BOX/server-rs/target/dist/af-desk-server --only tests/journeys/regression/x01.journey.json" \
    "journey-runner:run --tier fake --server-bin $POS_BOX/server-rs/target/dist/af-desk-server --only tests/journeys/smoke/s01.journey.json" \
    "journey-runner:run --tier fake --server-bin $POS_BOX/server-rs/target/dist/af-desk-server --expect-fail --only tests/journeys-redlist/x01.journey.json"; do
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
  EXPECTED_NODE_CALLS="node:$POS_BOX/tools/generate-mobile-tokens.mjs --check
node:$POS_BOX/tools/local-verification/check-fixture-list.mjs --check"
  if [ "$(grep '^node:' "$POS_LOG" || true)" != "$EXPECTED_NODE_CALLS" ]; then
    echo "FAIL ($shell_bin): expected exactly the Stage 10 design token check then the fixture-sensitive list check" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi

  LIST_COUNT="$(grep -Fc -- " --list" "$POS_LOG" || true)"
  if [ "$LIST_COUNT" != "1" ]; then
    echo "FAIL ($shell_bin): expected exactly 1 --list call in Stage 8, got $LIST_COUNT" >&2
    exit 1
  fi
  TOOLS_BUILD_COUNT="$(awk '/ -p af-desk-tools --bin / && !/ --release$/ { c++ } END { print c + 0 }' "$POS_LOG")"
  if [ "$TOOLS_BUILD_COUNT" != "1" ]; then
    echo "FAIL ($shell_bin): expected exactly 1 af-desk-tools build across all stages, got $TOOLS_BUILD_COUNT" >&2
    exit 1
  fi
  STAGE10_REPORT_LINE="$(grep -F "desk-tools:completion-report --repo-root $POS_BOX --base main --out " "$POS_LOG" || true)"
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
  EXPECTED_FEATURE_MAP_CALL="feature-map-check:--repo-root $POS_BOX --ledger-mode warn --base main --completion-report $STAGE10_REPORT_PATH"
  if ! grep -Fqx "$EXPECTED_FEATURE_MAP_CALL" "$POS_LOG"; then
    echo "FAIL ($shell_bin): Stage 10 did not pass generated --completion-report to af-feature-map-check: expected '$EXPECTED_FEATURE_MAP_CALL'" >&2
    cat "$POS_LOG" >&2
    exit 1
  fi
done

SUBSTEPS_LOG="$TMP_DIR/substeps.log"
: > "$SUBSTEPS_LOG"
PATH="$POS_BOX/bin:/usr/bin:/bin" \
  CI=true \
  MOCK_LOG="$SUBSTEPS_LOG" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --base main --stage 10 --stage10-substeps zero_python,fixture_list >/dev/null
if ! grep -Fqx "node:$POS_BOX/tools/local-verification/check-fixture-list.mjs --check" "$SUBSTEPS_LOG"; then
  echo "FAIL: --stage10-substeps did not run fixture_list" >&2
  cat "$SUBSTEPS_LOG" >&2
  exit 1
fi
if grep -Fq "cargo:" "$SUBSTEPS_LOG" || grep -Fq "pnpm:" "$SUBSTEPS_LOG"; then
  echo "FAIL: --stage10-substeps zero_python,fixture_list unexpectedly invoked cargo or pnpm" >&2
  cat "$SUBSTEPS_LOG" >&2
  exit 1
fi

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
if ! grep -Fqx "feature-map-check:--repo-root $POS_BOX --ledger-mode warn --base main --completion-report $EXPLICIT_REPORT_FILE" "$EXPLICIT_REPORT_LOG"; then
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
if ! grep -Fqx "feature-map-check:--repo-root $POS_BOX --ledger-mode warn --base main" "$DIRTY_LOCAL_LOG"; then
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
  local log="$3"
  local case_tmpdir="$4"
  local fail_stage="$5"
  local reached_stage="$6"
  local stop_before_stage="$7"
  local expected_substr="$8"
  shift 8

  : > "$log"
  set +e
  local out
  out="$(
    PATH="$box/bin:/usr/bin:/bin" \
    TMPDIR="$case_tmpdir" \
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
}

apply_neg_mutation() {
  local mut_kind="$1"
  local box="$2"
  local arr
  case "$mut_kind" in
    none)
      ;;
    removed_stage_entry)
      grep -v '"8|provider_conformance|' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    duplicate_stage_entry)
      awk '{ print } /"1\|af_adr_lint\|/ { print }' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    orphan_stage_fn_with_broken_awk)
      awk '/^main "\$@"$/ { print "run_stage_13() {\n  :\n}" } { print }' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      printf '#!/bin/sh\nexit 127\n' > "$box/bin/awk"
      chmod +x "$box/bin/awk"
      ;;
    missing_runner_fn)
      sed 's/|run_stage_5|/|run_stage_missing|/' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    non_prefix_runner_fn)
      sed 's/|run_stage_5|/|custom_stage_5|/' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    empty_list:*)
      arr="${mut_kind#empty_list:}"
      awk -v arr="$arr" '
        $0 ~ "^" arr "=\\(" { in_arr=1; print arr "=()"; next }
        in_arr && /^\)/ { in_arr=0; next }
        !in_arr { print }
      ' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    removed_stage10_spec)
      grep -v 'JOURNEY_RUNNER_PKG|--lib --bins' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    empty_stage10_pkg)
      sed 's/"\$JOURNEY_RUNNER_PKG|--lib --bins"/"|--lib --bins"/' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    whitespace_stage10_flags)
      sed 's/"\$DESK_TOOLS_PKG|"/"\$DESK_TOOLS_PKG|   "/' "$box/tools/check-adr-ci.sh" > "$box/tools/check-adr-ci.sh.tmp"
      mv "$box/tools/check-adr-ci.sh.tmp" "$box/tools/check-adr-ci.sh"
      ;;
    missing_lint_diff)
      rm -f "$box/tools/lint-diff.sh"
      ;;
    missing_server_bin)
      rm -f "$box/server-rs/target/dist/af-desk-server"
      ;;
    missing_gate_bin)
      rm -f "$box/server-rs/target/release/af-desk-tools"
      ;;
    missing_journey_runner_bin)
      rm -f "$box/server-rs/target/release/af-journey-runner"
      ;;
    python_listed_file_missing)
      rm "$box/tools/dev-check.py"
      grep -vx 'tools/dev-check.py' "$box/tracked-py.txt" > "$box/tracked-py.txt.tmp"
      mv "$box/tracked-py.txt.tmp" "$box/tracked-py.txt"
      ;;
    python_listed_file_untracked)
      grep -vx 'tools/dev-check.py' "$box/tracked-py.txt" > "$box/tracked-py.txt.tmp"
      mv "$box/tracked-py.txt.tmp" "$box/tracked-py.txt"
      ;;
    *)
      echo "FAIL: unknown negative control mutation '$mut_kind'" >&2
      exit 1
      ;;
  esac
}

run_neg_spec() {
  local spec="$1"
  local prefix="$2"
  local label mut_kind fail_stage reached_stage stop_before_stage expected_substr raw_args
  local case_dir case_box case_log case_tmpdir mut_ssot_out pw_calls
  local -a cli_args

  IFS='|' read -r label mut_kind fail_stage reached_stage stop_before_stage expected_substr raw_args <<< "$spec"
  printf '%s\n' "$label" > "${prefix}.label"

  case_dir="${prefix}.work"
  case_box="$case_dir/box"
  case_log="$case_dir/mock.log"
  case_tmpdir="$case_dir/tmpdir"
  mkdir -p "$case_tmpdir"
  copy_tree "$TEMPLATE_BOX" "$case_box"
  apply_neg_mutation "$mut_kind" "$case_box"

  if [ "$mut_kind" = "removed_stage10_spec" ]; then
    mut_ssot_out="$(TMPDIR="$case_tmpdir" /bin/bash "$case_box/tools/check-adr-ci.sh" --print-ssot)"
    if [ "$mut_ssot_out" = "$EXPECTED_SSOT" ]; then
      echo "FAIL ($label): --print-ssot still matched canonical SSOT after dropping Stage 10 target" >&2
      rm -rf "$case_dir"
      exit 1
    fi
  else
    read -r -a cli_args <<< "$raw_args"
    assert_fails "$label" "$case_box" "$case_log" "$case_tmpdir" "$fail_stage" "$reached_stage" "$stop_before_stage" "$expected_substr" "${cli_args[@]}"
    if [ "$label" = "neg_stage_10_web_browser" ]; then
      pw_calls="$(grep -c 'exec playwright install chromium' "$case_log" || true)"
      if [ "$pw_calls" -ne 3 ]; then
        echo "FAIL ($label): expected 3 playwright install attempts, got ${pw_calls}" >&2
        rm -rf "$case_dir"
        exit 1
      fi
    fi
  fi

  rm -rf "$case_dir"
  printf 'ok\n' > "${prefix}.pass"
}

run_neg_s3_case() {
  run_neg_spec "${NEG_S3_SPECS[$1]}" "$2"
}

run_neg_s4_case() {
  run_neg_spec "${NEG_S4_SPECS[$1]}" "$2"
}

NEG_S3_SPECS=(
  "neg_removed_stage_entry|removed_stage_entry|||1|expected stage 8, got 9|--print-ssot"
  "neg_duplicate_stage_entry|duplicate_stage_entry|||1|expected stage 2, got 1|--print-ssot"
  "neg_orphan_stage_fn_with_broken_awk|orphan_stage_fn_with_broken_awk|||1|orphan stage function not in CI_STAGE_INVENTORY: run_stage_13|--print-ssot"
  "neg_missing_runner_fn|missing_runner_fn|||1|missing runner function: run_stage_missing|--print-ssot"
  "neg_non_prefix_runner_fn|non_prefix_runner_fn|||1|runner_fn must start with run_stage_: custom_stage_5|--print-ssot"
  "neg_empty_g1_pkgs|empty_list:G1_SERVER_PKGS|||1|SSOT validation failed (empty list: G1_SERVER_PKGS)|--print-ssot"
  "neg_empty_stage10_specs|empty_list:STAGE10_CARGO_TEST_SPECS|||1|SSOT validation failed (empty list: STAGE10_CARGO_TEST_SPECS)|--print-ssot"
  "neg_removed_stage10_spec|removed_stage10_spec|||||--print-ssot"
  "neg_empty_stage10_pkg|empty_stage10_pkg|||1|invalid Stage 10 package|--print-ssot"
  "neg_whitespace_stage10_flags|whitespace_stage10_flags|||1|whitespace-only flags|--print-ssot"
  "neg_missing_lint_diff|missing_lint_diff||2|3|Stage 2 failed (missing|--base main"
  "neg_missing_server_bin|missing_server_bin||11||Stage 11 failed (missing executable|--base main"
)
for arr in SERVER_TEST_TARGETS SERVER_LIB_TEST_FILTERS STAGE10_JOURNEY_RUNNER_E2E_TARGETS STAGE10_DESK_PROTOCOL_UNIT_TARGETS STAGE10_SERVER_ISOLATED_E2E_TARGETS; do
  NEG_S3_SPECS+=("neg_empty_${arr}|empty_list:${arr}|||1|SSOT validation failed (empty list: ${arr})|--print-ssot")
done
NEG_S3_SPECS+=(
  "neg_missing_gate_bin|missing_gate_bin||6|7|Stage 6 failed (missing executable|--base main"
  "neg_missing_journey_runner_bin|missing_journey_runner_bin||12||Stage 12 failed (missing executable|--base main"
  "neg_unknown_stage_selector|none|||1|unknown stage selector: nonexistent|--stage nonexistent"
  "neg_unknown_stage10_substep|none|||1|unknown stage 10 substep: bogus|--stage 10 --stage10-substeps bogus"
)

run_job_pool "neg_s3" "${#NEG_S3_SPECS[@]}" run_neg_s3_case
NEG_COUNT=$((NEG_COUNT + POOL_PASS_COUNT))

echo "==> [4/4] Negative controls: per-stage failure propagation (stages 1..12)"
NEG_S4_SPECS=(
  "neg_stage_1|none|1|1|2|[stage 1/12]|--base main"
  "neg_stage_2|none|2|2|3|[stage 2/12]|--base main"
  "neg_stage_3|none|3|3|4|Diff in sample.rs at line 1:|--base main"
  "neg_stage_4|none|4|4|5|[stage 4/12]|--base main"
  "neg_stage_5|none|5|5|6|[stage 5/12]|--base main"
  "neg_stage_6_gate|none|6|6|7|[stage 6/12]|--base main"
  "neg_stage_7_guards|none|7_guards|7|8|[stage 7/12]|--base main"
)
for t in "${STAGE8_SERVER_TEST_TARGETS[0]}" "${STAGE8_SERVER_TEST_TARGETS[${#STAGE8_SERVER_TEST_TARGETS[@]}-1]}"; do
  NEG_S4_SPECS+=("neg_stage_8_${t}|none|8_${t}|8|9|[stage 8/12]|--base main")
done
NEG_S4_SPECS+=(
  "neg_pinned_af|none|pinned-af|||[pinned-af]|--stage pinned-af"
  "neg_stage_8_lib|none|8_lib|8|9|[stage 8/12]|--base main"
  "neg_stage_8_fourth_provider|none|8_fourth_provider|8|9|[stage 8/12]|--base main"
  "neg_stage_8_empty_list|none|8_empty_list|8|9|lib test filter matches no test|--base main"
  "neg_stage_9|none|9|9|10|[stage 9/12]|--base main"
  "neg_stage_9_badref|none|9_badref|9|10|Stage 9 failed (invalid --base ref|--base main"
  "neg_stage_10_contracts|none|10|10|11|generated TS contracts drifted|--base main"
  "neg_stage_10_spacing|none|10_spacing|10|11|generated spacing tokens drifted|--base main"
  "neg_stage_10_design_tokens|none|10_design_tokens|10|11|generated design tokens drifted|--base main"
  "neg_stage_10_desk_tools|none|10_desk_tools|10|11|[stage 10/12]|--base main"
  "neg_stage_10_journey|none|10_journey|10|11|[stage 10/12]|--base main"
  "neg_stage_10_journey_e2e|none|10_journey_e2e|10|11|[stage 10/12]|--base main"
  "neg_stage_10_server_isolated_e2e|none|10_server_isolated_e2e|10|11|[stage 10/12]|--base main"
  "neg_stage_10_skills_sync_e2e|none|10_skills_sync_e2e|10|11|[stage 10/12]|--base main"
  "neg_stage_10_qa_node|none|10_qa_node|10|11|[stage 10/12]|--base main"
  "neg_stage_10_remote_relay|none|10_remote_relay|10|11|[stage 10/12]|--base main"
  "neg_stage_10_policy|none|10_policy|10|11|[stage 10/12]|--base main"
  "neg_stage_10_protocol|none|10_protocol|10|11|[stage 10/12]|--base main"
  "neg_stage_10_server_build|none|10_server_build|10|11|[stage 10/12]|--base main"
  "neg_stage_10_web_journey|none|10_web_journey|10|11|[stage 10/12]|--base main"
  "neg_stage_10_web_unit|none|10_web_unit|10|11|[stage 10/12]|--base main"
  "neg_stage_10_web_build|none|10_web_build|10|11|[stage 10/12]|--base main"
  "neg_stage_10_web_browser|none|10_web_browser|10|11|[stage 10/12]|--base main"
  "neg_stage_10_web_e2e|none|10_web_e2e|10|11|[stage 10/12]|--base main"
  "neg_stage_10_desk_db|none|10_desk_db|10|11|[stage 10/12]|--base main"
  "neg_stage_10_vault|none|10_vault|10|11|[stage 10/12]|--base main"
  "neg_stage_10_tamper|none|10_tamper|10|11|[stage 10/12]|--base main"
  "neg_stage_10_arch_lint|none|10_arch_lint|10|11|[stage 10/12]|--base main"
  "neg_stage_10_review_gate|none|10_review_gate|10|11|[stage 10/12]|--base main"
  "neg_stage_10_factory_core|none|10_factory_core|10|11|[stage 10/12]|--base main"
  "neg_stage_10_redact|none|10_redact|10|11|[stage 10/12]|--base main"
  "neg_stage_10_skills_sync|none|10_skills_sync|10|11|[stage 10/12]|--base main"
  "neg_stage_10_factory_eval|none|10_factory_eval|10|11|[stage 10/12]|--base main"
  "neg_stage_10_shadow_verifier|none|10_shadow_verifier|10|11|[stage 10/12]|--base main"
  "neg_stage_10_skill_bundle|none|10_skill_bundle|10|11|[stage 10/12]|--base main"
  "neg_stage_10_skills_mcp|none|10_skills_mcp|10|11|[stage 10/12]|--base main"
  "neg_stage_10_desk_protocol_unit|none|10_desk_protocol_unit|10|11|[stage 10/12]|--base main"
  "neg_stage_10_parity|none|10_parity|10|11|[stage 10/12]|--base main"
  "neg_stage_10_completion_report|none|10_completion_report|10|11|completion-report generation failed|--base main"
  "neg_stage_10_feature_map|none|10_feature_map|10|11|[stage 10/12]|--base main"
  "neg_stage_10_drift|none|10_drift|10|11|[stage 10/12]|--base main"
  "neg_stage_10_python|none|10_py|10|11|tracked Python files found|--base main"
  "neg_stage_10_python_listed_file_missing|python_listed_file_missing||10|11|allowlist names missing files|--base main"
  "neg_stage_10_python_listed_file_untracked|python_listed_file_untracked||10|11|allowlist names missing files|--base main"
  "neg_stage_10_untracked|none|10_untracked|10|11|untracked generated contract files detected|--base main"
  "neg_stage_11_g1|none|11_g1|11|12|[stage 11/12]|--base main"
  "neg_stage_11_g3|none|11_g3|11|12|[stage 11/12]|--base main"
  "neg_stage_11_g5|none|11_g5|11|12|[stage 11/12]|--base main"
  "neg_stage_11_e2e|none|11_e2e|11|12|[stage 11/12]|--base main"
  "neg_stage_12_redlist_pass|none|12_redlist_pass|12||red-list unexpected pass|--base main"
  "neg_stage_12_redlist_harness|none|12_redlist_harness|12||red-list harness error|--base main"
  "neg_stage_12_regression_fail|none|12_regression|12||regression journey floor failure|--base main"
)

run_job_pool "neg_s4" "${#NEG_S4_SPECS[@]}" run_neg_s4_case
NEG_COUNT=$((NEG_COUNT + POOL_PASS_COUNT))

echo "==> [5/5] Workflow SSOT stage union & changed-only planner regression check"
PLAN_JSON="$("$CI_SCRIPT" --print-plan)"
WORKFLOW_ADR="$REPO_ROOT/.github/workflows/adr-dev-guide-ci.yml"
WORKFLOW_SKILLS="$REPO_ROOT/.github/workflows/skills-overlap-ci.yml"
node -e '
  const fs = require("node:fs");
  const ssotText = process.argv[1];
  const planText = process.argv[2];
  const adrYml = fs.readFileSync(process.argv[3], "utf8");
  const skillsYml = fs.readFileSync(process.argv[4], "utf8");

  const ssotStages = ssotText
    .split("\n")
    .filter((l) => l.startsWith("STAGE|"))
    .map((l) => l.split("|")[1]);
  const planMap = {};
  for (const line of planText.split("\n")) {
    const idx = line.indexOf("=");
    if (idx > 0) planMap[line.slice(0, idx)] = line.slice(idx + 1);
  }
  const planStages = planMap.stages.split(",");
  if (JSON.stringify(ssotStages) !== JSON.stringify(planStages)) {
    console.error("FAIL: --print-plan stages mismatch SSOT:", ssotStages, planStages);
    process.exit(1);
  }

  const covered = new Set();
  for (const m of adrYml.matchAll(/for s in ([0-9 ]+); do/g)) {
    for (const s of m[1].trim().split(/\s+/)) covered.add(s);
  }
  for (const m of adrYml.matchAll(/--stage ([0-9]+)/g)) {
    covered.add(m[1]);
  }
  for (const m of adrYml.matchAll(/has_stage ([0-9]+)/g)) {
    covered.add(m[1]);
  }
  if (adrYml.includes("RUN_STAGE8")) covered.add("8");
  if (adrYml.includes("RUN_STAGE12")) covered.add("12");
  for (const s of ssotStages) {
    if (!covered.has(s)) {
      console.error("FAIL: workflow does not cover SSOT stage", s);
      process.exit(1);
    }
  }

  const allSubsteps = planMap.stage10_substeps.split(",");
  const staticSubsteps = planMap.static_stage10_substeps.split(",");
  if (staticSubsteps.includes("feature_map")) {
    console.error("FAIL: feature_map must not be in static_stage10_substeps");
    process.exit(1);
  }
  const coveredSubsteps = new Set(staticSubsteps);
  if (adrYml.includes("run_rust_crates")) coveredSubsteps.add("server_crates");
  if (adrYml.includes("desk_protocol_unit")) coveredSubsteps.add("desk_protocol_unit");
  if (adrYml.includes("web_unit,web_build,web_server_e2e")) {
    coveredSubsteps.add("web_unit");
    coveredSubsteps.add("web_build");
    coveredSubsteps.add("web_server_e2e");
  }
  if (adrYml.includes("RUN_STAGE10_E2E")) coveredSubsteps.add("server_e2e");
  if (adrYml.includes("RUN_FEATURE_MAP") && adrYml.includes("--stage10-substeps feature_map")) {
    coveredSubsteps.add("feature_map");
  }
  for (const sub of allSubsteps) {
    if (!coveredSubsteps.has(sub)) {
      console.error("FAIL: workflow does not cover Stage 10 substep", sub);
      process.exit(1);
    }
  }

  if (adrYml.includes("property_routes::")) {
    console.error("FAIL: dead property_routes:: branch still present");
    process.exit(1);
  }
  const requiredAdrSnippets = [
    "fs.mkdirSync(extractDir, { recursive: true })",
    "--extract-to server-rs",
    "--extract-overwrite",
    "--no-tests fail",
    "af-desk-server-default",
    "filterset.txt is missing or empty",
    "!cancelled()",
    "needs.plan.result == \x27success\x27",
  ];
  for (const snippet of requiredAdrSnippets) {
    if (!adrYml.includes(snippet)) {
      console.error("FAIL: adr-dev-guide-ci.yml missing required safeguard:", snippet);
      process.exit(1);
    }
  }
  const cratesSection = adrYml.split("rust-crates:")[1]?.split("rust-test-build:")[0] || "";
  if (!cratesSection.includes("components: rustfmt")) {
    console.error("FAIL: rust-crates missing components: rustfmt");
    process.exit(1);
  }
  const assertRetryStep = (label, stepText, cmd, extra = []) => {
    const required = [
      cmd,
      "|| rc=$?",
      "[ \"$attempt\" -ge 3 ]",
      "exit \"$rc\"",
      "sleep $((attempt * 5))",
      ...extra,
    ];
    for (const token of required) {
      if (!stepText.includes(token)) {
        console.error(`FAIL: ${label} missing required retry/fail-closed clause: ${token}`);
        process.exit(1);
      }
    }
  };
  const webSection = adrYml.split("web-and-e2e:")[1]?.split("release-and-journeys:")[0] || "";
  for (const [name, sec] of [["rust-crates", cratesSection], ["web-and-e2e", webSection]]) {
    const steps = sec.split(/\n\s*-\s+name:\s*/);
    const cacheStep = steps.find((s) => s.startsWith("Setup pnpm cache")) || "";
    const installStep = steps.find((s) => s.startsWith("Install app dependencies")) || "";
    assertRetryStep(`${name} Setup pnpm cache`, cacheStep, "pnpm --dir app store path --silent", [
      "shell: bash",
      "[ -n \"$store_dir\" ]",
      "rc=1\n",
    ]);
    assertRetryStep(`${name} Install app dependencies`, installStep, "pnpm install --frozen-lockfile", [
      "shell: bash",
    ]);
  }
  const shardSection = adrYml.split("rust-test-shard:")[1]?.split("web-and-e2e:")[0] || "";
  if (!shardSection.includes("dtolnay/rust-toolchain@")) {
    console.error("FAIL: rust-test-shard missing dtolnay/rust-toolchain");
    process.exit(1);
  }
  if (!shardSection.includes("AFDESK_JOURNEY_RUNNER_BIN") || !shardSection.includes("AFDESK_QA_NODE_BIN")) {
    console.error("FAIL: rust-test-shard missing helper bin env vars");
    process.exit(1);
  }
  if (!skillsYml.includes("~/.local/share/uv/python")) {
    console.error("FAIL: skills-overlap-ci.yml missing ~/.local/share/uv/python cache path");
    process.exit(1);
  }
  if (!skillsYml.includes("skillevaluator\" --version")) {
    console.error("FAIL: skills-overlap-ci.yml missing skillevaluator --version guard");
    process.exit(1);
  }
  const skillsSteps = skillsYml.split(/\n\s*-\s+name:\s*/);
  const gitleaksStep = skillsSteps.find((s) => s.startsWith("Install Gitleaks")) || "";
  if (!gitleaksStep.includes("curl -fsSL --retry 3 --retry-delay 2 --retry-all-errors --connect-timeout 15 --max-time 120") || !gitleaksStep.includes("sha256sum -c -")) {
    console.error("FAIL: skills-overlap-ci.yml gitleaks step missing retry flags or sha256sum verification");
    process.exit(1);
  }
  const skillEvalStep = skillsSteps.find((s) => s.startsWith("Install pinned NVIDIA SkillEvaluator CLI")) || "";
  assertRetryStep("skills-overlap-ci.yml SkillEvaluator", skillEvalStep, "uv tool install --python 3.13 --force \"skillevaluator==1.2.1\"", [
    "skillevaluator\" --version",
  ]);
  const ciSh = fs.readFileSync(process.argv[5], "utf8");
  for (const token of [
    "playwright install chromium",
    "|| pw_rc=$?",
    "[ \"$pw_attempt\" -ge 3 ]",
    "return \"$pw_rc\"",
    "sleep $((pw_attempt * 5))",
  ]) {
    if (!ciSh.includes(token)) {
      console.error(`FAIL: check-adr-ci.sh missing playwright retry/fail-closed clause: ${token}`);
      process.exit(1);
    }
  }
' "$EXPECTED_SSOT" "$PLAN_JSON" "$WORKFLOW_ADR" "$WORKFLOW_SKILLS" "$CI_SCRIPT"

PLAN_BOX="$TMP_DIR/plan-box"
mkdir -p \
  "$PLAN_BOX/tools" \
  "$PLAN_BOX/.github/workflows" \
  "$PLAN_BOX/docs/handoff" \
  "$PLAN_BOX/docs/design" \
  "$PLAN_BOX/app/apps/web/src/components" \
  "$PLAN_BOX/mobile/android/app" \
  "$PLAN_BOX/server-rs/src" \
  "$PLAN_BOX/experiments" \
  "$PLAN_BOX/tests" \
  "$PLAN_BOX/.agent-flow" \
  "$PLAN_BOX/design/model"
cp "$CI_SCRIPT" "$PLAN_BOX/tools/check-adr-ci.sh"
echo "base" > "$PLAN_BOX/tools/helper.sh"
echo "base" > "$PLAN_BOX/.github/workflows/adr-dev-guide-ci.yml"
echo "base" > "$PLAN_BOX/docs/handoff/isolated-note-zz.md"
echo "base" > "$PLAN_BOX/docs/handoff/ref-note-zz.md"
echo "base" > "$PLAN_BOX/docs/design/sample.md"
echo "base" > "$PLAN_BOX/app/apps/web/src/components/IsolatedZz.tsx"
echo "base" > "$PLAN_BOX/mobile/android/app/IsolatedZz.kt"
echo "fn main() { let _ = \"ref-note-zz.md\"; }" > "$PLAN_BOX/server-rs/src/main.rs"
echo "ok" > "$PLAN_BOX/experiments/.keep"
echo "ok" > "$PLAN_BOX/tests/.keep"
echo "ok" > "$PLAN_BOX/.agent-flow/.keep"
echo "ok" > "$PLAN_BOX/design/model/.keep"
git -C "$PLAN_BOX" init -q -b main
git -C "$PLAN_BOX" add -A
git -C "$PLAN_BOX" -c user.email=t@t -c user.name=t commit -q -m init

plan_val() {
  local plan="$1" key="$2"
  printf '%s\n' "$plan" | awk -F= -v k="$key" '$1 == k { print $2; exit }'
}

assert_plan_field() {
  local label="$1" plan="$2" key="$3" expected="$4"
  local actual
  actual="$(plan_val "$plan" "$key")"
  if [ "$actual" != "$expected" ]; then
    echo "FAIL ($label): expected ${key}=${expected}, got '${actual}'" >&2
    printf '%s\n' "$plan" >&2
    exit 1
  fi
}

run_plan_case() {
  local idx="$1"
  local prefix="$2"
  local spec="${PLAN_SPECS[$idx]}"
  local case_dir case_box case_tmpdir plan fallback_path
  case_dir="${prefix}.work"
  case_box="$case_dir/plan-box"
  case_tmpdir="$case_dir/tmpdir"
  mkdir -p "$case_tmpdir"
  copy_tree "$PLAN_TEMPLATE" "$case_box"

  case "$spec" in
    docs_only)
      printf '%s\n' "docs_only" > "${prefix}.label"
      echo "change" >> "$case_box/docs/handoff/isolated-note-zz.md"
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "docs_only" "$plan" "full_run" "false"
      assert_plan_field "docs_only" "$plan" "categories" "docs"
      assert_plan_field "docs_only" "$plan" "stages" "2,7,9,10"
      assert_plan_field "docs_only" "$plan" "static_stage10_substeps" "zero_python,fixture_list"
      assert_plan_field "docs_only" "$plan" "run_feature_map" "false"
      assert_plan_field "docs_only" "$plan" "run_release_journeys" "false"
      assert_plan_field "docs_only" "$plan" "run_rust_test_build" "false"
      assert_plan_field "docs_only" "$plan" "run_rust_test_shard" "false"
      assert_plan_field "docs_only" "$plan" "run_web_e2e" "false"
      assert_plan_field "docs_only" "$plan" "run_clippy_gpui" "false"
      assert_plan_field "docs_only" "$plan" "run_rust_crates" "false"
      ;;
    web_only)
      printf '%s\n' "web_only" > "${prefix}.label"
      echo "change" >> "$case_box/app/apps/web/src/components/IsolatedZz.tsx"
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "web_only" "$plan" "full_run" "false"
      assert_plan_field "web_only" "$plan" "categories" "web"
      assert_plan_field "web_only" "$plan" "stages" "1,2,6,7,8,9,10,11"
      assert_plan_field "web_only" "$plan" "run_feature_map" "true"
      assert_plan_field "web_only" "$plan" "run_web_e2e" "true"
      assert_plan_field "web_only" "$plan" "run_stage8" "true"
      assert_plan_field "web_only" "$plan" "run_stage10_e2e" "false"
      assert_plan_field "web_only" "$plan" "run_stage12" "false"
      ;;
    mobile_only)
      printf '%s\n' "mobile_only" > "${prefix}.label"
      echo "change" >> "$case_box/mobile/android/app/IsolatedZz.kt"
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "mobile_only" "$plan" "full_run" "false"
      assert_plan_field "mobile_only" "$plan" "categories" "mobile"
      assert_plan_field "mobile_only" "$plan" "stages" "2,6,7,9,10,11"
      assert_plan_field "mobile_only" "$plan" "run_feature_map" "true"
      assert_plan_field "mobile_only" "$plan" "run_release_journeys" "true"
      assert_plan_field "mobile_only" "$plan" "run_web_e2e" "false"
      assert_plan_field "mobile_only" "$plan" "run_rust_test_build" "false"
      ;;
    web_ts)
      printf '%s\n' "web_ts" > "${prefix}.label"
      mkdir -p "$case_box/app/apps/web/src/components"
      echo "export const x = 1;" > "$case_box/app/apps/web/src/components/example.ts"
      git -C "$case_box" add app/apps/web/src/components/example.ts
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "web_ts" "$plan" "full_run" "false"
      assert_plan_field "web_ts" "$plan" "categories" "web"
      ;;
    fallback:*)
      fallback_path="${spec#fallback:}"
      printf '%s\n' "fallback_${fallback_path}" > "${prefix}.label"
      if [ -f "$case_box/$fallback_path" ]; then
        echo "change" >> "$case_box/$fallback_path"
      else
        mkdir -p "$(dirname "$case_box/$fallback_path")"
        echo "new" > "$case_box/$fallback_path"
        git -C "$case_box" add "$fallback_path"
      fi
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "fallback_${fallback_path}" "$plan" "full_run" "true"
      ;;
    fallback_delete)
      printf '%s\n' "fallback_delete" > "${prefix}.label"
      git -C "$case_box" rm -q docs/handoff/isolated-note-zz.md
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "fallback_delete" "$plan" "full_run" "true"
      ;;
    fallback_rename_to_tools)
      printf '%s\n' "fallback_rename_to_tools" > "${prefix}.label"
      git -C "$case_box" mv docs/handoff/isolated-note-zz.md tools/moved-note-zz.md
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "fallback_rename_to_tools" "$plan" "full_run" "true"
      ;;
    fallback_rename_referenced_doc)
      printf '%s\n' "fallback_rename_referenced_doc" > "${prefix}.label"
      git -C "$case_box" mv docs/handoff/ref-note-zz.md docs/handoff/moved-ref-note-zz.md
      plan="$(TMPDIR="$case_tmpdir" bash "$case_box/tools/check-adr-ci.sh" --base main --changed-only --print-plan)"
      assert_plan_field "fallback_rename_referenced_doc" "$plan" "full_run" "true"
      ;;
    *)
      echo "FAIL: unknown plan case '$spec'" >&2
      rm -rf "$case_dir"
      exit 1
      ;;
  esac

  rm -rf "$case_dir"
  printf 'ok\n' > "${prefix}.pass"
}

PLAN_TEMPLATE="$PLAN_BOX"
PLAN_SPECS=(
  "docs_only"
  "web_only"
  "mobile_only"
  "web_ts"
  "fallback:tools/helper.sh"
  "fallback:.github/workflows/adr-dev-guide-ci.yml"
  "fallback:docs/design/sample.md"
  "fallback:docs/design/a/b.mjs"
  "fallback:docs/sub/script.ts"
  "fallback:docs/handoff/new.mjs"
  "fallback:docs/handoff/new.js"
  "fallback:docs/handoff/new.ts"
  "fallback:docs/handoff/new.sh"
  "fallback:docs/handoff/new.py"
  "fallback:docs/handoff/new.json"
  "fallback:docs/handoff/new.toml"
  "fallback:docs/handoff/new.yml"
  "fallback:docs/handoff/new.yaml"
  "fallback_delete"
  "fallback_rename_to_tools"
  "fallback_rename_referenced_doc"
)

run_job_pool "plan_cases" "${#PLAN_SPECS[@]}" run_plan_case
PLAN_CASES="$POOL_PASS_COUNT"

REUSE_BOX="$TMP_DIR/reuse"
copy_tree "$TEMPLATE_BOX" "$REUSE_BOX"
cat > "$REUSE_BOX/af-adr-lint-cached" <<'EOF'
#!/bin/sh
set -eu
echo "cached-bin:$*" >> "${MOCK_LOG:?}"
exit 0
EOF
chmod +x "$REUSE_BOX/af-adr-lint-cached"
cat > "$REUSE_BOX/tools/lint-diff.sh" <<EOF
#!/bin/sh
set -eu
log="\${MOCK_LOG:?}"
if [ "\${1:-}" = "--print-bin-path" ]; then
  echo "print-bin-path:\$*" >> "\$log"
  printf '%s\n' "\${MOCK_CACHED_BIN:-$REUSE_BOX/af-adr-lint-cached}"
  exit 0
fi
echo "fallback-lint-diff:\$*" >> "\$log"
exit 0
EOF
chmod +x "$REUSE_BOX/tools/lint-diff.sh"

REUSE_LOG="$TMP_DIR/reuse.log"
: > "$REUSE_LOG"
PATH="$REUSE_BOX/bin:/usr/bin:/bin" CI=true MOCK_LOG="$REUSE_LOG" env -u CARGO_TARGET_DIR \
  bash "$REUSE_BOX/tools/check-adr-ci.sh" --base main >/dev/null
PRINT_COUNT="$(grep -c '^print-bin-path:' "$REUSE_LOG" || true)"
if [ "$PRINT_COUNT" -ne 1 ]; then
  echo "FAIL: expected exactly 1 --print-bin-path call across Stage 2 and Stage 7, got $PRINT_COUNT" >&2
  cat "$REUSE_LOG" >&2
  exit 1
fi
if grep -q '^fallback-lint-diff:' "$REUSE_LOG"; then
  echo "FAIL: expected Stage 2 and Stage 7 to reuse cached binary without fallback" >&2
  cat "$REUSE_LOG" >&2
  exit 1
fi
grep -Fxq "cached-bin:--repo-root $REUSE_BOX --base main --check-manifests --check-design-tokens --check-pending-zero --check-dead-writes --dead-write-mode ratchet" "$REUSE_LOG"
grep -Fxq "cached-bin:--repo-root $REUSE_BOX --check-repo-guards --repo-guards-base main" "$REUSE_LOG"

ln -sf "$REUSE_BOX/af-adr-lint-cached" "$REUSE_BOX/af-adr-lint-symlink"
SYM_LOG="$TMP_DIR/reuse-sym.log"
: > "$SYM_LOG"
PATH="$REUSE_BOX/bin:/usr/bin:/bin" CI=true MOCK_LOG="$SYM_LOG" MOCK_CACHED_BIN="$REUSE_BOX/af-adr-lint-symlink" env -u CARGO_TARGET_DIR \
  bash "$REUSE_BOX/tools/check-adr-ci.sh" --base main >/dev/null
if grep -q '^cached-bin:' "$SYM_LOG"; then
  echo "FAIL: symlink binary from --print-bin-path must be rejected" >&2
  cat "$SYM_LOG" >&2
  exit 1
fi
FALLBACK_SYM="$(grep -c '^fallback-lint-diff:' "$SYM_LOG" || true)"
if [ "$FALLBACK_SYM" -ne 2 ]; then
  echo "FAIL: expected 2 fallback lint-diff calls when symlink rejected, got $FALLBACK_SYM" >&2
  cat "$SYM_LOG" >&2
  exit 1
fi

OFF_LOG="$TMP_DIR/reuse-off.log"
: > "$OFF_LOG"
PATH="$REUSE_BOX/bin:/usr/bin:/bin" CI=true AF_LINT_FAST_OFF=1 MOCK_LOG="$OFF_LOG" env -u CARGO_TARGET_DIR \
  bash "$REUSE_BOX/tools/check-adr-ci.sh" --base main >/dev/null
if grep -q '^print-bin-path:\|^cached-bin:' "$OFF_LOG"; then
  echo "FAIL: AF_LINT_FAST_OFF=1 must bypass --print-bin-path and cached binary reuse" >&2
  cat "$OFF_LOG" >&2
  exit 1
fi
FALLBACK_OFF="$(grep -c '^fallback-lint-diff:' "$OFF_LOG" || true)"
if [ "$FALLBACK_OFF" -ne 2 ]; then
  echo "FAIL: expected 2 fallback lint-diff calls under AF_LINT_FAST_OFF=1, got $FALLBACK_OFF" >&2
  cat "$OFF_LOG" >&2
  exit 1
fi

for bad_jobs in "" "0" "04" "-1" "abc"; do
  set +e
  BAD_OUT="$(
    PATH="$POS_BOX/bin:/usr/bin:/bin" \
    TMPDIR="$TMP_DIR/tmpdir" \
    CI=true \
    MOCK_LOG="$TMP_DIR/stage12-bad.log" \
    AF_STAGE12_JOBS="$bad_jobs" \
    env -u CARGO_TARGET_DIR \
    /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --stage 12 2>&1
  )"
  BAD_RC=$?
  set -e
  if [ "$BAD_RC" -ne 2 ]; then
    echo "FAIL: expected exit 2 for AF_STAGE12_JOBS='${bad_jobs}', got ${BAD_RC}" >&2
    printf '%s\n' "$BAD_OUT" >&2
    exit 1
  fi
  case "$BAD_OUT" in
    *"AF_STAGE12_JOBS must be a positive integer"*) ;;
    *)
      echo "FAIL: missing diagnostic for AF_STAGE12_JOBS='${bad_jobs}'" >&2
      printf '%s\n' "$BAD_OUT" >&2
      exit 1
      ;;
  esac
done

for ok_jobs in "1" "2" "99"; do
  OK_LOG="$TMP_DIR/stage12-ok-${ok_jobs}.log"
  : > "$OK_LOG"
  OK_OUT="$(
    PATH="$POS_BOX/bin:/usr/bin:/bin" \
    TMPDIR="$TMP_DIR/tmpdir" \
    CI=true \
    MOCK_LOG="$OK_LOG" \
    AF_STAGE12_JOBS="$ok_jobs" \
    env -u CARGO_TARGET_DIR \
    /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --stage 12
  )"
  case "$OK_OUT" in
    *"[journey PASS rc=0] tests/journeys/regression/x01.journey.json"*"[journey PASS rc=0] tests/journeys/smoke/s01.journey.json"*"journeys summary: total=2 pass=2 fail=0 regression_fail=0"*"[redlist STILL_RED rc=0] tests/journeys-redlist/x01.journey.json"*"redlist summary: total=1 still_red=1 unexpected_pass=0 harness_error=0"*) ;;
    *)
      echo "FAIL: unexpected Stage 12 output order/summary for AF_STAGE12_JOBS=${ok_jobs}" >&2
      printf '%s\n' "$OK_OUT" >&2
      exit 1
      ;;
  esac
done

RC_MISSING_BOX="$TMP_DIR/stage12-rc-missing"
copy_tree "$POS_BOX" "$RC_MISSING_BOX"
sed 's|printf '\''%s\\n'\'' "$rc" >"$pool_dir/$i.rc"|true|' "$POS_BOX/tools/check-adr-ci.sh" > "$RC_MISSING_BOX/tools/check-adr-ci.sh"
set +e
MISS_RC_OUT="$(
  PATH="$RC_MISSING_BOX/bin:/usr/bin:/bin" \
  TMPDIR="$TMP_DIR/tmpdir" \
  CI=true \
  MOCK_LOG="$TMP_DIR/stage12-rc-missing.log" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$RC_MISSING_BOX/tools/check-adr-ci.sh" --stage 12 2>&1
)"
MISS_RC_EC=$?
set -e
if [ "$MISS_RC_EC" -ne 2 ]; then
  echo "FAIL: expected exit 2 for missing Stage 12 rc file, got ${MISS_RC_EC}" >&2
  printf '%s\n' "$MISS_RC_OUT" >&2
  exit 1
fi
case "$MISS_RC_OUT" in
  *"[journey FAIL rc=missing (harness-error)]"*"journey harness error count="*) ;;
  *)
    echo "FAIL: missing diagnostic for missing Stage 12 rc file" >&2
    printf '%s\n' "$MISS_RC_OUT" >&2
    exit 1
    ;;
esac

RC_CORRUPT_BOX="$TMP_DIR/stage12-rc-corrupt"
copy_tree "$POS_BOX" "$RC_CORRUPT_BOX"
sed 's|printf '\''%s\\n'\'' "$rc" >"$pool_dir/$i.rc"|printf '\''corrupt\\n'\'' >"$pool_dir/$i.rc"|' "$POS_BOX/tools/check-adr-ci.sh" > "$RC_CORRUPT_BOX/tools/check-adr-ci.sh"
set +e
BAD_RC_OUT="$(
  PATH="$RC_CORRUPT_BOX/bin:/usr/bin:/bin" \
  TMPDIR="$TMP_DIR/tmpdir" \
  CI=true \
  MOCK_LOG="$TMP_DIR/stage12-rc-corrupt.log" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$RC_CORRUPT_BOX/tools/check-adr-ci.sh" --stage 12 2>&1
)"
BAD_RC_EC=$?
set -e
if [ "$BAD_RC_EC" -ne 2 ]; then
  echo "FAIL: expected exit 2 for corrupt Stage 12 rc file, got ${BAD_RC_EC}" >&2
  printf '%s\n' "$BAD_RC_OUT" >&2
  exit 1
fi
case "$BAD_RC_OUT" in
  *"[journey FAIL rc=invalid (harness-error)]"*"journey harness error count="*) ;;
  *)
    echo "FAIL: missing diagnostic for corrupt Stage 12 rc file" >&2
    printf '%s\n' "$BAD_RC_OUT" >&2
    exit 1
    ;;
esac

for bad_profile in "bogus" "debug"; do
  set +e
  BAD_PROFILE_OUT="$(
    PATH="$POS_BOX/bin:/usr/bin:/bin" \
    TMPDIR="$TMP_DIR/tmpdir" \
    CI=true \
    MOCK_LOG="$TMP_DIR/stage6-bad.log" \
    AF_CI_RELEASE_PROFILE="$bad_profile" \
    env -u CARGO_TARGET_DIR \
    /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --stage 6 2>&1
  )"
  BAD_PROFILE_RC=$?
  set -e
  if [ "$BAD_PROFILE_RC" -ne 2 ]; then
    echo "FAIL: expected exit 2 for AF_CI_RELEASE_PROFILE='${bad_profile}', got ${BAD_PROFILE_RC}" >&2
    printf '%s\n' "$BAD_PROFILE_OUT" >&2
    exit 1
  fi
  case "$BAD_PROFILE_OUT" in
    *"AF_CI_RELEASE_PROFILE must be 'dist' or 'release', got '${bad_profile}'"*) ;;
    *)
      echo "FAIL: missing diagnostic for AF_CI_RELEASE_PROFILE='${bad_profile}'" >&2
      printf '%s\n' "$BAD_PROFILE_OUT" >&2
      exit 1
      ;;
  esac
done

REL_PROFILE_LOG="$TMP_DIR/stage6-release.log"
: > "$REL_PROFILE_LOG"
PATH="$POS_BOX/bin:/usr/bin:/bin" \
  TMPDIR="$TMP_DIR/tmpdir" \
  CI=true \
  MOCK_LOG="$REL_PROFILE_LOG" \
  AF_CI_RELEASE_PROFILE="release" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --stage 6 >/dev/null
grep -Fqx "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --release" "$REL_PROFILE_LOG"
grep -Fqx "gate:size-speed-gate --repo-root $POS_BOX --server-target-dir $POS_BOX/server-rs/target --server-profile release --bench-only --strict" "$REL_PROFILE_LOG"

DIST_PROFILE_LOG="$TMP_DIR/stage6-dist.log"
: > "$DIST_PROFILE_LOG"
PATH="$POS_BOX/bin:/usr/bin:/bin" \
  TMPDIR="$TMP_DIR/tmpdir" \
  CI=true \
  MOCK_LOG="$DIST_PROFILE_LOG" \
  AF_CI_RELEASE_PROFILE="dist" \
  env -u CARGO_TARGET_DIR \
  /bin/bash "$POS_BOX/tools/check-adr-ci.sh" --stage 6 >/dev/null
grep -Fqx "cargo:build --locked --manifest-path $POS_BOX/server-rs/Cargo.toml -p af-desk-server --profile dist" "$DIST_PROFILE_LOG"
grep -Fqx "gate:size-speed-gate --repo-root $POS_BOX --server-target-dir $POS_BOX/server-rs/target --server-profile dist --strict" "$DIST_PROFILE_LOG"

echo "check-adr-ci-ssot-test PASS: parity=12/12 positive=ok negative_controls=${NEG_COUNT} changed_only_cases=${PLAN_CASES}"
