"""Recovery matrix v0 (design §4.3 INV-9, §6 해소 규칙 표, §14.1, §19, §32.x PR 15).

A pre-registered table, written from the design and independent of the
implementation: every ``blocked`` reason and every named failure state with
its INV-9 class, its exits and the guards that drive the state and take the
exit. The coverage guards in ``test_recovery_matrix.py`` keep it complete
(every reason of the design and of the binary has a row) and honest (every
guard named here exists; a row without a 1a producer says why).

Classes: ``resume_closed`` — Σ′ (``status``, ``continue [--approve]
[--take-over] [--run] [--clear-stale-lock]``, the user's own git actions)
brings the same run forward; ``abort_only`` — the fixed enumeration, whose
only exit is ``abort`` (then a new run). ``revision_cap`` is the one
conditional row: resume-closed while acks are left, abort-only after.

Exit words (design §32.x PR 15): ``continue`` · ``approve`` · ``git`` ·
``override`` (recorder ``af policy override``) · ``env`` (an environment
action — never a file deletion) · ``abort``.

A guard is ``"<test module>::<test function>"`` under ``tests/`` (any
depth). ``producer`` is ``None`` when 1a can produce the state, else the
reason it cannot (the row is still classified).
"""

from __future__ import annotations

RESUME = "resume_closed"
ABORT = "abort_only"

# The fixed abort-only enumeration (design §4.3 INV-9, §32.x PR 15).
ABORT_ONLY_REASONS = frozenset({
    "attempt_cap", "budget", "bundle_invalid", "ci_repair_cap", "claim_missing", "graph_fuel",
    "hook_integrity", "ledger_corrupt", "plan_revs_exhausted", "review_cap", "rework_cap",
    "schema_ahead", "timeout",
})
ABORT_ONLY_CONDITIONAL = {"revision_cap": "acks_exhausted"}
ABORT_ONLY_STATES = frozenset({"git_missing", "managed_unknown", "runtime_replaced"})


def row(cls: str, exits: list[str], guards: list[str], producer: str | None = None) -> dict:
    return {"class": cls, "exits": exits, "guards": guards, "producer": producer}


def _abort(guards: list[str], producer: str | None = None) -> dict:
    return row(ABORT, ["abort"], guards, producer)


# --- the 34 blocked reasons (design §6; §35 added decision_cap; parallel-fanout §3.7 int_moved) ------------------------------------------------

REASONS: dict[str, dict] = {
    # 상한 계열 (abort-only)
    "attempt_cap": _abort(["test_plan::test_schema_errors_and_semantic_rejections_have_different_terminals",
                           "test_plan::test_valid_plan_after_an_abort_only_cap_is_refused_and_nothing_is_recorded"]),
    "rework_cap": _abort(["test_composition::test_rework_cycles_are_bounded"]),
    "review_cap": _abort(["test_composition::test_rework_cycles_are_bounded"]),
    "plan_revs_exhausted": _abort(
        ["test_plan::test_valid_plan_after_an_abort_only_cap_is_refused_and_nothing_is_recorded"]),
    "graph_fuel": _abort(["test_revision::test_revision_edge_targets_the_pinned_spec_node_and_counts_fuel",
                          "test_recovery_matrix::test_abort_only_states_never_advance_and_abort_ends_them"]),
    "ci_repair_cap": _abort([], producer="6단계 (ci_fix 노드) — 1a 그래프에 CI repair round가 없다"),
    "budget": _abort([], producer="run USD 상한 강제는 3단계 spawn (--max-budget-usd); 1a host 세션 비용은 관측만"),
    "timeout": _abort([], producer="wall time 상한(active_execution)은 1a policy.pinned 키가 아니다 (§14.2·G-P12)"),
    # 고정 열거 (abort-only)
    "claim_missing": _abort(
        ["test_cli_lifecycle::test_continue_regenerates_a_lost_claim_and_int_ws_loss_is_claim_missing",
         "test_recovery_matrix::test_abort_only_states_never_advance_and_abort_ends_them"]),
    "ledger_corrupt": _abort(["test_ledger::test_ledger_corruption_never_reads_as_empty",
                              "test_recovery_matrix::test_a_damaged_ledger_ends_with_its_terminal_marker_everywhere",
                              "test_recovery_matrix::test_a_ledger_path_that_is_not_a_regular_file_has_an_exit_that_works"]),
    "bundle_invalid": _abort(["test_ledger::test_missing_or_duplicate_pins_block_as_bundle_invalid",
                              "test_composition::test_bundle_digest_mismatch_blocks_and_refuses_new_approval",
                              "test_recovery_matrix::test_abort_only_states_never_advance_and_abort_ends_them"]),
    "schema_ahead": _abort(["test_ledger::test_unsupported_schema_is_schema_ahead_and_never_empty",
                            "test_recovery_matrix::test_abort_only_states_never_advance_and_abort_ends_them"]),
    "hook_integrity": _abort(["test_hooks::test_recovery_commands_survive_a_hook_integrity_violation",
                              "test_install_integrity::test_a_damaged_binary_alone_is_restored_by_recover"]),
    # 조건부: ack 잔여 = resume-closed(approve), 소진 = abort-only
    "revision_cap": row(RESUME, ["approve"], [
        "test_revision::test_revision_cap_is_blocked_and_resolved_only_by_user_ack_until_acks_run_out",
        "test_revision::test_recovery_matrix_revision_cap_row"]),
    # 재평가형(환경·관측)
    "io": row(RESUME, ["env", "continue"], [
        "test_ledger::test_an_unreadable_bundle_copy_is_io_and_the_same_run_resumes",
        "test_recovery_matrix::test_an_unreadable_regular_ledger_is_io_and_resumes_after_env_fix"]),
    "drift_unmeasured": row(RESUME, ["env", "continue"], [
        "test_start_review::test_unmeasured_leader_is_a_ledger_fact_that_replay_reproduces",
        "test_worktree::test_git_failure_is_fail_closed_not_an_empty_fact"]),
    "review_unavailable": row(RESUME, ["env", "continue"], [
        "test_review::test_no_sandbox_backend_means_no_launchable_reviewer_and_review_unavailable"]),
    "gate_unavailable": row(RESUME, ["env", "continue"], [
        "test_stop_gate::test_unavailable_required_gate_blocks_without_consuming_attempt",
        "test_verify_jvm::test_a_toolchain_reading_outside_the_verify_set_is_unavailable_not_fail",
        "test_verify_jvm::test_a_wrapper_distribution_the_declaration_lacks_is_unavailable_not_fail"]),
    "exec_unavailable": row(RESUME, ["env", "continue"], [], producer="5단계 exec 노드"),
    "budget_unknown": row(RESUME, ["continue"], [], producer="run USD 상한이 1a에 없다 (budget 행과 같음)"),
    "unknown_unresolved": row(RESUME, ["continue"], [],
                              producer="1a attempt는 host 세션 — 제어기 spawn worker의 task.unknown 해소는 3단계"),
    "verify_invalid": row(RESUME, ["continue"], [
        "test_verify_review::test_untracked_content_injected_during_verify_is_checkout_changed"]),
    "cross_repo_scope": row(RESUME, ["continue"], [],
                            producer="1a plan validator는 repo 밖 write_scope를 plan.rejected{write_scope}로 끝낸다"),
    "leader_head_drift": row(RESUME, ["git", "continue"], [
        "test_cli_lifecycle::test_continue_classifies_leader_changes_on_three_axes"]),
    "repo_metadata_tampered": row(RESUME, ["git", "continue"], [
        "test_cli_lifecycle::test_continue_classifies_leader_changes_on_three_axes"]),
    "provider_unavailable": row(RESUME, ["continue"], [
        "test_provider_recovery::test_fixture_provider_529_twice_then_done_on_attempt_1",
        "test_midrun::test_exhausted_provider_retry_resumes_only_after_an_effective_override_fact"]),
    "schema_error_cap": row(RESUME, ["override", "continue"], [
        "test_plan::test_schema_errors_and_semantic_rejections_have_different_terminals"]),
    "decision_cap": row(RESUME, ["override", "continue"], [
        "test_review_loop::test_blocking_decisions_over_the_cap_block_as_decision_cap_never_silently"]),
    "render_overflow": row(RESUME, ["override", "continue"], [
        "test_render::test_render_overflow_blocks_instead_of_truncating_and_is_resume_closed"]),
    # 재평가형(사용자 승인)
    "leader_status_drift": row(RESUME, ["approve", "git"], [
        "test_cli_lifecycle::test_continue_classifies_leader_changes_on_three_axes",
        "test_start_review::test_after_an_ack_the_original_baseline_no_longer_passes_the_tripwire"]),
    # 그래프 선언·done 전제
    "graph_declared": row(RESUME, ["continue"], [
        "test_composition::test_verify_error_in_core_stage1_is_blocked_not_rework"]),
    "done_unmet": row(RESUME, ["git", "continue"], [
        "test_evidence::test_a_new_commit_at_done_unmet_routes_back_through_verify"]),
    "approval_unavailable": row(RESUME, ["git", "continue"], [
        "test_midrun::test_ci_principal_pending_delta_is_blocked_approval_unavailable"]),
    # 제안 parallel-fanout §3.7: fan_out·integrate 중 int HEAD가 제어기 기록과 다르다(재평가형) — 사용자의 자기 git
    # 동작(int를 기록된 HEAD로)으로 resume.
    "int_moved": row(RESUME, ["git", "continue"], [
        "test_parallel::test_f10_a_host_commit_to_the_integration_workspace_during_fan_out_is_int_moved"]),
}

# The exits of `provider_unavailable` when its retries are used up.
EXHAUSTED_PROVIDER_EXITS = ["override", "continue"]

# --- named states (§14.1 rows, the formerly unnamed states, R13/R14/product-gaps) -------

STATES: dict[str, dict] = {
    "stale_claim": row(RESUME, ["continue", "abort"], [
        "test_cli_lifecycle::test_ended_run_stale_claim_is_removed_by_continue_and_abort"]),
    "stale_index_lock": row(RESUME, ["continue"], [
        "test_cli_lifecycle::test_clear_stale_lock_removes_only_this_runs_index_lock_under_the_ledger_lock_and_records_a_fact"]),
    "hook_silent": row(RESUME, ["env"], [
        "test_session_render::test_hook_silent_is_shown_when_the_worker_changed_the_tree_without_any_spooled_command"]),
    "provider_exhausted": row(RESUME, EXHAUSTED_PROVIDER_EXITS, [
        "test_midrun::test_exhausted_provider_retry_resumes_only_after_an_effective_override_fact"]),
    "provider_backoff": row(RESUME, ["continue"], [
        "test_provider_recovery::test_reviewer_respawn_waits_for_the_backoff_and_launches_nothing_before_it"]),
    "provider_retry_generation": row(RESUME, ["continue"], [
        "test_ledger::test_provider_error_does_not_consume_attempt_or_round_and_generation_is_ledger_derived",
        "test_provider_recovery::test_provider_retry_generation_matches_the_oracle_on_random_ledgers"]),
    "flaky_verify": row(RESUME, ["git", "continue"], [
        "test_verify::test_flaky_verify_keeps_fail_and_is_never_readopted"]),
    "verify_error": row(RESUME, ["continue"], [
        "test_composition::test_verify_error_in_core_stage1_is_blocked_not_rework"]),
    "stale_run": row(RESUME, ["continue"], [
        "test_cli_lifecycle::test_status_shows_last_progress_waiting_on_and_stale_without_writing",
        "test_install::test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count"]),
    "ledger_corrupt_marker": _abort([
        "test_recovery_matrix::test_a_damaged_ledger_ends_with_its_terminal_marker_everywhere",
        "test_install_integrity::test_abort_of_a_damaged_ledger_archives_it_and_writes_the_terminal_marker",
        "test_recovery_matrix::test_a_ledger_path_that_is_not_a_regular_file_has_an_exit_that_works",
        "test_recovery_matrix::test_aborting_a_run_whose_ledger_is_not_a_regular_file_twice_keeps_the_first_marker",
        "test_recovery_matrix::test_a_marker_for_a_ledger_that_is_not_a_regular_file_ends_the_run_everywhere",
        "test_recovery_matrix::test_abort_of_a_ledger_that_is_not_a_regular_file_says_it_did_not_confirm_the_workers",
        "test_recovery_matrix::test_abort_of_a_ledger_that_is_not_a_regular_file_removes_only_the_verify_dirs_whose_owner_ended",
        "test_recovery_matrix::test_abort_of_a_ledger_that_is_not_a_regular_file_ends_a_live_reviewer_before_its_receipt_goes"]),
    "runtime_replaced": _abort([
        "test_ledger::test_replaced_run_lock_is_never_trusted",
        "test_recovery_matrix::test_a_replaced_run_lock_is_abort_only_and_abort_archives_the_run",
        "test_recovery_matrix::test_a_replaced_run_lock_with_a_ledger_that_is_not_a_regular_file_is_archived_without_a_worker_check",
        "test_recovery_matrix::test_a_replaced_run_lock_with_a_ledger_that_is_not_a_regular_file_ends_a_live_reviewer_before_the_run_moves",
        "test_recovery_matrix::test_a_replaced_run_lock_with_a_ledger_that_is_not_a_regular_file_keeps_the_run_when_a_reviewer_cannot_be_ended",
        "test_recovery_matrix::test_a_replaced_run_lock_with_a_regular_ledger_that_cannot_be_read_still_fails",
        "test_ledger::test_run_lock_parent_swapped_for_a_symlink_is_never_followed",
        "test_recovery_matrix::test_a_run_path_swapped_for_a_symlink_is_abort_only_and_abort_archives_the_link",
        "test_recovery_matrix::test_a_shared_runtime_link_is_archived_only_by_the_last_claimed_runs_abort"]),
    "git_missing": _abort([], producer="run 상태가 .git 안에 있어 소실되면 af가 run을 찾지 못한다 — 분류·안내만"),
    "interrupted_lock_init": row(RESUME, ["continue"], [
        "test_ledger::test_interrupted_lock_initialization_is_resume_closed"]),
    "interrupted_start": row(RESUME, ["continue"], [
        "test_start_rr::test_a_start_killed_after_genesis_is_a_run_recovery_never_deletes",
        "test_start_rr2::test_abort_closes_a_start_killed_after_its_run_dir_before_genesis"]),
    "interrupted_verify": row(RESUME, ["continue"], [
        "test_verify_review::test_an_interrupted_verify_is_cleaned_by_the_next_continue_and_registers_no_worktree"]),
    "interrupted_review": row(RESUME, ["continue"], [
        "test_review::test_an_interrupted_continue_kills_its_reviewers_and_the_next_job_confirms_they_are_gone"]),
    "controller_killed": row(RESUME, ["continue"], [
        "test_t3_kill_seam::test_t3_continue_killed_at_an_append_resumes_to_the_uninterrupted_columns"]),
    "orphaned_reviewer_call": row(RESUME, ["continue"], [
        "test_t3_kill_seam::test_an_orphaned_reviewer_cost_call_is_confirmed_unobserved_once"]),
    "second_session": row(RESUME, ["continue"], [
        "test_cli_lifecycle::test_takeover_is_an_attempt_rotation_with_a_single_commit_point",
        "test_boundary::test_takeover_option_requires_unbound_caller_and_explicit_worktree"]),
    "interrupted_install": row(RESUME, ["continue"], [
        "test_install::test_interrupted_install_is_resumed_in_the_same_generation_and_reported"]),
    "installation_damaged": _abort([
        "test_install_integrity::test_a_damaged_binary_alone_is_restored_by_recover"]),
    "leader_moved": _abort([
        "test_install::test_moved_leader_is_reported_and_reinstall_repins_without_file_edits"]),
    "git_lock_contention": row(RESUME, ["env"], [
        "test_worktree::test_only_lock_contention_is_retried_per_snapshot"]),
    "other_run_damage": row(RESUME, ["continue"], [
        "test_ledger::test_other_run_corruption_never_changes_this_runs_decision",
        "test_boundary_attacks::test_foreign_run_damage_never_changes_this_runs_judgement"]),
    "shared_staging_and_journal": row(RESUME, ["continue"], [
        "test_recovery_matrix::test_shared_staging_and_journal_changes_never_change_a_pinned_runs_decision"]),
}


# --- the wait states (design §6 `wait.on`, §35 r1 — review H4) ---------------------------
# Not `blocked`: no recovery class, but every one has its exit and a guard.

WAIT_STATES: dict[str, dict] = {
    "spec_delta_pending": {"exits": ["approve", "git", "abort"], "guards": [
        "test_midrun::test_pending_spec_delta_withholds_run_scope_forward_transitions"], "producer": None},
    "user_decision_pending": {"exits": ["approve", "abort"], "guards": [
        "test_review_loop::test_blocking_open_decision_withholds_run_scope_forward_edges_until_answered",
        "test_review_loop::test_user_decision_pending_has_reason_detail_next_command_and_human_wait"],
        "producer": None},
    "handoff_pending": {"exits": ["continue", "abort"], "guards": [
        "test_review_loop::test_exited_waits_for_a_handoff_that_states_open_decisions_explicitly"],
        "producer": None},
    "run_aborted": {"exits": [], "guards": [
        "test_recovery_matrix::test_abort_only_states_never_advance_and_abort_ends_them"], "producer": None},
    "no_handler": {"exits": [], "guards": [],
                   "producer": "a handler-less kind of a later stage — the 1a graph has none"},
}

STATES["managed_unknown"] = _abort(["test_managed_worker::test_dead_supervisor_does_not_authorize_collection_or_relaunch"])
