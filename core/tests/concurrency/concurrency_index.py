"""Concurrency guards T1–T12 (design §19 동시성, multi r1 §6.1, §32.x PR 15).

The T guards were written by the PRs that own each surface and stay in
their modules; this index names them (``"<test module>::<test function>"``)
so ``test_concurrency_index.py`` can hold the set complete. T3 (the kill
seam) is this directory's own module. T11 needs `run-tasks` (stage 3).
"""

from __future__ import annotations

T_GUARDS: dict[str, dict] = {
    "T1": {"what": "spool ×32 동시·절단 경로", "stage": "1a", "guards": [
        "test_hooks::test_spool_concurrent_appends_never_interleave",
        "test_boundary_attacks::test_spool_truncation_terminates_and_leaves_no_secret"]},
    "T2": {"what": "continue ×16 CAS", "stage": "1a", "guards": [
        "test_ledger::test_concurrent_continues_append_one_consistent_record_set",
        "test_ledger::test_continue_recomputes_after_losing_the_cas_race"]},
    "T3": {"what": "kill 주입 seam (append 전후)", "stage": "1a", "guards": [
        "test_t3_kill_seam::test_t3_continue_killed_at_an_append_resumes_to_the_uninterrupted_columns",
        "test_t3_kill_seam::test_an_orphaned_reviewer_cost_call_is_confirmed_unobserved_once"]},
    "T4": {"what": "tripwire 병렬 ×6", "stage": "1a", "guards": [
        "test_hooks::test_parallel_tripwire_calls_yield_one_observation_and_one_token"]},
    "T5": {"what": "stamp cache cold/warm·crash tmp", "stage": "1a", "guards": [
        "test_hooks::test_tripwire_stamp_cache_never_reduces_detection",
        "test_hooks::test_stamp_cache_concurrent_writers_keep_detection"]},
    "T6": {"what": "int ws 동시 생성(M개)", "stage": "1a", "guards": [
        "test_start_fin::test_parallel_starts_on_a_damaged_repo_id_converge_on_one_id",
        "test_start_review::test_parallel_adopting_starts_adopt_a_checkout_once",
        # 1b M=4 with a barrier (design §32.x `feat/1b-multi` 6).
        "test_t6_four_int_ws::test_t6_four_concurrent_starts_get_unique_int_ws_and_leave_the_leader_clean"]},
    "T7": {"what": "take-over(U1)·crash 주입·반복", "stage": "1a", "guards": [
        "test_cli_lifecycle::test_takeover_is_an_attempt_rotation_with_a_single_commit_point",
        "test_start_rr::test_parallel_take_overs_rotate_the_attempt_once",
        "test_boundary_attacks::test_a_takeover_reply_reused_by_another_session_is_refused"]},
    "T8": {"what": "교차 run 손상·lock 점유", "stage": "1a", "guards": [
        "test_ledger::test_other_run_corruption_never_changes_this_runs_decision",
        "test_boundary_attacks::test_foreign_run_damage_never_changes_this_runs_judgement",
        "test_recovery_matrix::test_shared_staging_and_journal_changes_never_change_a_pinned_runs_decision"]},
    "T9": {"what": "selector·다중 run status", "stage": "1a", "guards": [
        "test_ledger::test_run_selector_accepts_only_a_full_uuidv7",
        "test_cli_lifecycle::test_leader_status_with_two_runs_emits_no_binding_line",
        "test_cli_lifecycle::test_implicit_selector_never_attaches_registered_worktree"]},
    "T10": {"what": "run M개 중 install", "stage": "1a", "guards": [
        "test_install::test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count"]},
    "T11": {"what": "두 supervisor(run-tasks ×2)", "stage": "3", "guards": []},
    "T12": {"what": "subagent 귀속", "stage": "1a", "guards": [
        "test_hooks::test_subagent_payloads_keep_one_binding_and_their_actor",
        "test_boundary_attacks::test_concurrent_binds_publish_one_live_binding"]},
}
