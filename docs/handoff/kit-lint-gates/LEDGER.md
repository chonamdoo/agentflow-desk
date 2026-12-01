# 회귀 원장 대조 — `feat/kit-lint-gates` (설계 §32.x, v2.10.35)

절차: `references/v1@b421c977/README.md` 1–4. 변경 영역(`gates`·`evidence-recording`·`installer`의 profile 스키마 항목)의 `regression-ledger/ledger.md` 항목을 읽고 이 변경이 닿는 계약만 적는다. 유지 항목의 "v1 guard"는 `guards-index.md`의 원문이고 같은 의미의 v2 시험은 `docs/regression-ledger/v2-mapping.md`에 이미 있다 — 이 변경은 새 gate 원천(`lint:`)이 같은 계약을 깨지 않는다는 것을 `tests/test_kit_lint_gates.py`로 먼저(RED) 고정했다. 변경 항목은 없다.

## 이 변경이 닿는 계약

- 원장 #96 — 유지. gate는 활성 profile의 선언에서만 온다 — lint gate도 profile `lint:` 선언과 `start`가 pin한 bundle 사본에서만 오고, 선언이 없으면 배포 profile 11개를 포함해 아무것도 돌지 않는다(§32.x 1·6). 에이전트·env·task 산문으로 gate를 더하거나 바꾸는 길이 없다.
  v1 guard: 없음(원장 표기 `guard: 없음`). v2 guard: `tests/test_evidence.py::test_verify_commands_come_from_pinned_profile_gates_only` + 신규 `test_lint_gates_are_off_unless_a_profile_declares_them`, `test_the_declared_parameters_are_pinned_at_start_and_a_later_edit_does_not_change_the_run`.
- 원장 #102 — 유지. 주장자가 쓴 gate 결과는 green 증거가 아니다: lint 판정은 제어기가 pin된 sha의 diff에서 계산하고 worker가 커밋한 "결과 파일"(`lint-result.json`·위조 receipt)은 입력이 아니다.
  v1 guard: `tests/test_gate_provenance.py::test_hand_written_green_does_not_route_green`, `tests/test_gate_provenance.py::test_runner_run_gates_overwrite_a_model_authored_result`. v2 guard: `tests/test_evidence.py::test_agent_written_gate_result_never_routes_green` + 신규 `test_a_required_lint_failure_blocks_the_run_like_a_failing_command_gate`(위조 결과 파일을 함께 커밋해도 `fail`).
- 원장 #193 — 유지. 모델이 쓴·선배치한 gate 결과 파일은 입력이 아니고 제어기가 gate를 직접 돌려 덮는다 — lint receipt는 제어기가 쓰는 `runs/<run>/verify/<seq>.json`뿐이다.
  v1 guard: `tests/test_gate_provenance.py::test_a_gate_result_written_before_the_phase_is_replaced_by_the_runner`. v2 guard: `tests/test_evidence.py::test_model_authored_gate_result_is_never_gate_input` + 신규 `test_diff_check_passes_clean_lines_and_reports_every_rule_with_path_and_line`.
- 원장 #378 — 유지. 자기 신고로 완료에 닿지 않는다: 필수 lint gate의 `fail`은 스택 `fail`이고 `done`·review로 가지 않는다(필수 command gate의 `fail`과 같은 결정).
  v1 guard: `tests/test_feedback_evidence_gate.py::test_a_hand_written_green_qa_without_the_observed_command_is_rejected`. v2 guard: `tests/test_stop_gate.py::test_self_reported_green_without_controller_verify_never_advances` + 신규 `test_a_required_lint_failure_blocks_the_run_like_a_failing_command_gate`.
- 원장 #119·#127 — 유지. gate가 입력을 못 읽거나 timeout이면 green이 아니라 error다: lint 입력(base·diff·파일)을 못 읽으면 `error`(고정 사유 `base_unavailable`·`diff_unavailable`·`file_unreadable`)이고 스택은 통과가 아니다. 입력 오류 문구(git stderr)는 receipt에 실리지 않는다.
  v1 guard: `tests/test_gate_provenance.py::test_timed_out_gate_routes_to_error`. v2 guard: `tests/test_stop_gate.py::test_verify_timeout_is_failure_not_green` + 신규 `test_an_unreadable_diff_is_an_error_with_a_fixed_reason_and_never_a_pass`, Rust `lint_gate::tests::an_unreadable_input_is_an_error_with_a_fixed_reason_never_a_pass`.
- 원장 #130 — 유지. profile gate의 phase 기본값·전 phase verify: lint gate는 `phase: pre-commit`(기본)으로 기록되고 verify의 전 phase 패스에서 돈다. 새 phase 키·값을 만들지 않는다.
  v1 guard: `tests/test_gate_provenance.py::test_pre_commit_gate_phase_does_not_route_green`. v2 guard: `tests/test_stop_gate.py::test_partial_gate_phase_never_routes_green`(불변).
- 원장 #14·#131·#133 — 유지. gate 출력·artifact에 로컬 절대 경로가 남지 않는다: lint receipt의 경로는 저장소 상대이고(`path:line`), `stdout`은 같은 형태의 줄뿐이다. 경로 자체가 비밀 모양이면 `<redacted:secret_shaped>`다.
  v1 guard: `tests/test_artifact_path_lint.py::test_gate_output_absolute_paths_become_repo_relative`. v2 guard: `tests/test_evidence.py::test_verify_output_paths_are_checkout_relative` + 신규 `test_secret_scan_names_path_line_and_rule_and_the_secret_text_reaches_no_record_or_output`(경로·줄만).
- 원장 #300·#325 — 유지. 선언 파일은 닫힌 스키마다: `lint:`의 모르는 종류·키·규칙·0 한계·limit 없는 `size-limits`는 파일·줄·키를 담은 오류이고 `start` rc 2·run 잔류 0이다. gate mapping의 키 집합(`GATE_KEYS`)은 늘지 않는다.
  v1 guard: `tests/test_profiles.py::test_gate_mappings_reject_unknown_keys`, `tests/test_profiles.py::test_profile_override_with_a_duplicate_key_stops_profile_loading`. v2 guard: `tests/test_stop_gate.py::test_gate_mapping_rejects_unknown_keys`, `tests/test_composition.py::test_yaml_with_duplicate_or_merge_keys_is_rejected_with_location` + 신규 `test_a_profile_with_unknown_lint_keys_is_refused_before_a_run_exists`, Rust `profile::tests::lint_is_closed_unknown_kinds_keys_rules_and_bad_limits_are_refused`.
- 원장 #57·#320 — 유지(의미 이관). gate 실행 경로는 설치된 kit 소유 경로이고 조상·HOME·worker 사본·PATH에 의존하지 않는다: lint gate는 `af` 바이너리 안의 순수 함수라 실행 파일 해석 자체가 없고(argv `[]`), 외부 호출은 pin된 git의 고정 옵션 diff 읽기 하나뿐이다(`git diff --check`·스캐너·`npx` 없음, §13 (i)·(ii)).
  v1 guard: `tests/test_cli.py::CliTest::test_node_gates_accepts_worktree_argument`, `tests/test_gate_provenance.py::test_gate_pythonpath_respects_install_root_boundary`. v2 guard: `tests/test_stop_gate.py::test_profile_gate_resolves_to_installed_kit_path`, `tests/test_stop_gate.py::test_gate_runtime_never_resolves_from_worker_copy_or_ancestor` + 신규 `test_the_gates_read_one_pinned_git_diff_and_never_run_git_diff_check`, `test_verdicts_are_deterministic_across_the_rerun_and_need_no_network`.
- 원장 #222 — 유지. 사전 차단 규칙은 둘 밖으로 늘지 않고 lifecycle 면제에 새 명령이 들어가지 않는다 — lint gate는 verify 시점의 증거 gate이고 hook의 사전 차단이 아니며 새 CLI 동사·면제·비활성화 스위치가 없다. 새 gate 종류는 profile 선언이 있을 때만 동작이 바뀌므로(선언 없는 run은 바이트 동일) "승인 밖 행동 변경"이 아니다.
  v1 guard: `tests/test_host_write_boundary.py::test_pre_block_surface_stays_two_rules`. v2 guard: `tests/test_boundary.py::test_pre_block_surface_stays_two_rules`(불변).
- 원장 #236 — 변경 없음(기존 v2 처분 그대로). run의 gate 집합은 `start`가 pin한 profile 사본이다 — `lint:`도 그 사본의 일부이며 status·continue·verify-done은 env·탐지를 재해석하지 않는다.
  v2 guard: `tests/test_cli_lifecycle.py::test_status_and_verify_done_use_the_profile_pinned_at_start`(불변) + 신규 pin 시험.

원장을 읽고 닿지 않는다고 판단한 영역: `routing`·`approval-spec`·`worktree-leader-isolation`·`hooks-host`·`review-independence`·`workflow-pin`·`skills-prompt`(이 변경은 hook·승인·worktree·composition·스킬을 만지지 않는다).
