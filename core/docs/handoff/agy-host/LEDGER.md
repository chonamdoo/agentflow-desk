# 회귀 원장 대조 — `design/agy-host-adapter` (설계 §8.1·§8.2·§8.3·§13·§16.2·§27·§31·§33.8·§33.15·§37, v2.10.32)

절차: `references/v1@b421c977/README.md` 1–4. 변경 영역(`hooks-host`·`installer`·`worktree-leader-isolation`·`evidence-recording`·`skills-prompt`·`review-independence`)의 `regression-ledger/ledger.md` 항목을 읽고, 이 변경이 닿는 계약만 적는다. 번호·문구는 `ledger.md`의 각 줄과 `guards-index.md`(인용된 v1 guard 전부 인덱스에 실재)로 대조했다. "v1 guard"는 `guards-index.md`의 원문 이름이고, "v2 guard"는 `docs/regression-ledger/v2-mapping.jsonl`의 제안 이름 중 **현재 `tests/`·`crates/`에 실재하는 것**만 적었다(존재 확인함). 이 PR은 설계만 바꾸므로 guard 작성은 P-b1·P-b2(구현 PR)가 RED로 먼저 한다 — 아래 "구현 PR이 추가할 guard"가 그 목록이다.

대조 중 조사 문서(`PROPOSAL.md` §7.3)의 처분표를 고친 곳: #223은 매핑이 약하다(아래), #181·#326의 v2 대응표 처분은 `변경`이라 같은 줄에 그 사실을 적었다, #295의 "세 host 동일 동작" guard는 agy에 binding·tripwire·명시 재개 열이 성립하지 않는다(결속 불가), 조사 문서가 빠뜨린 #87·#88·#89·#42·#164·#44·#62·#197·#200·#228·#321·#344를 더했다.

## 이 변경이 닿는 계약

- 원장 #295 — 유지. host 연결 카드·등급은 표시 전용이고 run 허용을 바꾸지 않으며 session host를 거부하는 등급은 없다(agy session 역할 available·degraded). host 설정은 읽기 전용: af는 agy의 `trustedWorkspaces`·`~/.gemini/**` 설정을 읽지도 쓰지도 않는다(§8.2). v1 matrix guard의 "every host"(pre-block·tripwire·binding·명시 재개)는 agy에 **pre-block 열만** 성립하고 나머지 열은 `degraded_delta`로 표시한다(generic과 같은 처분; 결속 불가는 설계 §33.8 (1)이 정한 표시이지 완화가 아니다).
  v1 guard: `tests/test_host_protection_matrix.py::test_pre_block_refuses_a_leader_write_for_every_host`, `tests/test_host_protection_matrix.py::test_binding_records_the_session_for_every_host`, `tests/test_host_connection_status.py::test_status_prints_the_host_connection_card_after_status_json`, `tests/test_host_connection_status.py::test_host_trust_is_read_only_and_reports_unknown_on_unreadable_config`. v2 guard: `tests/test_hooks.py::test_host_connection_card_is_display_only_and_keeps_status_exit_code`, `tests/test_conformance.py::test_conformance_grades_follow_the_derivation_rule`, `tests/test_host_adapter.py::test_binding_capabilities_gate_only_the_worker_role`, `tests/test_codex_omp_adapters.py::test_registration_tampering_is_an_integrity_violation_on_every_host`.

- 원장 #203 — 유지. agy PreToolUse 판정기의 예외·시간 초과·판정 불가는 allow(`{"decision":"allow"}`)이고 hook은 비정상 종료로 죽지 않는다(agy의 hook 실패는 세션을 끝내지 않는다 `[문서]·[moru 관측]`). 닫히지 않은 인용은 차단이 아니라 판정 불가다. 조사 문서의 "판정기 오류 = allow" 문구는 원장 본문의 후반(예외로 죽지 않아야 함)과 §7.2 대응표 비고가 근거다.
  v1 guard: `tests/test_host_write_boundary.py::test_shell_path_candidates_come_from_path_text_not_shell_syntax`, `tests/test_host_write_boundary.py::test_quoted_and_escaped_path_words_stay_whole`, `tests/test_host_write_boundary.py::test_dynamic_words_keep_their_static_prefix`. v2 guard: `tests/test_boundary.py::test_reads_and_quoted_paths_stay_allowed`, `tests/test_hooks.py::test_host_event_is_the_only_entry_and_exit_code_is_untrusted`.

- 원장 #195 — 유지(미측정 한계 명시). matcher는 tool 이름 정확 일치 alternation `run_command`·`write_file`·`edit_file`·`read_file`이고 확장은 정확 일치로만 한다(구형 이름은 matcher가 다시 쓰지 않는다 `[문서]`). agy matcher가 정규식이라 앵커가 필요한지와 agy가 실제로 쓰는 셸 도구 이름 전부는 M-4·M-5 캡처 전까지 `[추정]`이다 — "무발화 hook 침묵" 교차 검증(hook silent)은 결속 전제라 1단계 agy에는 없고 발견은 `/hooks` probe(M-2)·발화는 PreToolUse 차단 관측(M-9)이 맡는다.
  v1 guard: `tests/test_record_command_run_hook.py::test_hook_accepts_host_specific_command_tool_names`. v2 guard: `tests/test_hooks.py::test_hook_accepts_host_specific_command_tool_names`, `tests/test_hooks.py::test_host_payload_fixtures_normalize_to_the_same_partial_fact`.

- 원장 #319 — 유지 + 확장. agy 어휘에만 명령 키 단일 `CommandLine`·경로 키 `Path`(구형 `AbsolutePath`·`TargetFile`)를 어휘별 상수로 둔다. 기존 host의 우선순위는 불변이다.
  v1 guard: `tests/test_host_write_boundary.py::test_command_key_priority_is_independent_of_hash_seed`. v2 guard: `tests/test_hooks.py::test_command_key_priority_is_independent_of_hash_seed`.

- 원장 #196 — 유지. agy PostToolUse는 `error`가 비어 있으면 `exit_code: null` + `host_reported_success: true`이고(성공 신호를 0으로 접지 않는다), `error`가 정확히 `exit status N` 형태일 때만 `exit_code: N, exit_source: failure_error`다(형태는 M-5 전까지 `[추정]`). 부재는 `null`이다. 1단계 agy는 PostToolUse를 등록하지 않으므로(결속 불가) 이 규칙은 adapter 정규화·fixture 수준에서만 고정된다.
  v1 guard: `tests/test_record_command_run_hook.py::test_missing_exit_code_is_null_not_zero`. v2 guard: `tests/test_hooks.py::test_hook_exit_code_absent_is_null`, `tests/test_hooks.py::test_spool_missing_exit_code_is_null_not_zero`.

- 원장 #326 — 유지(v2 대응표 처분은 `변경`: gate는 제어기 verify만). 이 변경이 닿는 부분은 `host_reported_success`·`exit_source: failure_error`가 라우팅 전용이고 `exit_code=0`·완료 evidence로 승격하지 않는다는 것뿐이다(대응표 행 그대로). ACP 3단계의 `evidence.command{source: host_stream, exit_source: stream}`도 untrusted·라우팅 전용이다.
  v1 guard: `tests/test_test_evidence_gate.py::test_red_requires_a_reported_exit_code`, `tests/test_command_runner.py::test_unknown_host_observation_does_not_override_a_runner_result`. v2 guard: `tests/test_hooks.py::test_host_event_is_the_only_entry_and_exit_code_is_untrusted`.

- 원장 #291 — 유지. agy는 결속 줄을 낼 도구 출력이 없다 → worker(1단계) unavailable. 세션 binding은 줄 머리 `next_command:`만 읽는다는 규칙을 agy용으로 완화하지 않고, `approval_command`·`binding_takeover:` 줄 규칙도 그대로다.
  v1 guard: `tests/test_approval_status.py::test_next_command_can_approve_only_the_displayed_artifact`. v2 guard: `tests/test_cli_lifecycle.py::test_a_wrapped_lifecycle_command_never_leaves_the_session_silently_unbound`.

- 원장 #327 — 유지. agy에 `continue_receipt:`류 결속·guidance 우회 채널을 만들지 않는다 — 도구 출력 부수 파일은 읽지 않고(소유자 결정 Q1) transcript 판독도 결속·guidance 입력으로 쓰지 않는다. 3단계 `PreInvocation`이 transcript를 읽는 것은 상태 주입 채널이 아니라 "이미 낸 render를 한 번 더 넘길지"의 크기 상한 있는 읽기 전용 판정이다: 기본 출력 `{}`, 압축 단계를 긍정적으로 식별하고 그 뒤 af 표지 단계가 없을 때만 1회, attempt당 상한, 실패·모호하면 `{}`, M-7 전 기본 OFF; `transcriptPath`는 hook payload 공통 입력으로 문서에 있는 필드(`[문서]`)이고 부수 파일은 payload가 가리키지 않는 미문서 경로라는 점이 Q1과의 구분이다. receipt가 없으면 guidance를 열지 않고 `continue`는 정상 실행된다.
  v1 guard: `tests/test_host_continue_receipt.py::test_continue_without_a_provable_hook_request_runs_without_receipt`, `tests/test_host_continue_receipt.py::test_codex_continue_without_runner_receipt_stays_ineligible`. v2 guard: `tests/test_codex_omp_adapters.py::test_lifecycle_success_receipt_gates_codex_binding`(의미만 — agy 입구는 없음).

- 원장 #181 — 유지(v2 대응표 처분은 `변경`: skill 읽기 관측 게이트 폐지, 1단계 모델 도달은 등급 표시). 닿는 부분: hook 없는·결속 없는 세션을 관측 부재로 교착시키지 않는다 — 1단계 agy는 degraded 정식 상태이고 render 전달은 `offered`, `retention: unknown`이며 차단 0이다(§8.3 agy 항).
  v1 guard: `tests/test_skill_use_evidence.py::test_hookless_session_passes_by_reporting_unavailable`, `tests/test_marker_and_prompt_honesty.py::test_enforced_phase_prompt_does_not_claim_observed_reads_are_enforced`. v2 guard: `tests/test_skill_index.py::test_a_host_read_of_a_pinned_skill_file_is_an_observation_only`.

- 원장 #102 — 유지. agy 공통 입력(`conversationId`·`modelName`·`transcriptPath`·`error`)은 untrusted·표시·라우팅 전용이고, 관측 hook의 PostToolUse 출력은 `{}`·exit 0이다. 에이전트 자기 신고·Stop은 완료 증거가 아니다.
  v1 guard: `tests/test_record_command_run_hook.py::test_hook_never_blocks_on_garbage_input`, `tests/test_gate_provenance.py::test_hand_written_green_does_not_route_green`. v2 guard: `tests/test_evidence.py::test_agent_written_gate_result_never_routes_green`, `tests/test_hooks.py::test_host_event_is_the_only_entry_and_exit_code_is_untrusted`.

- 원장 #162 — 유지. 사용자 발화를 판정·저장하는 hook 경로를 만들지 않는다: agy 공통 입력의 `lastUserInput`은 정규화 결과에 싣지 않고 어떤 hook도 읽어 판정·저장하지 않는다. `PreInvocation`은 매 호출 상태 주입에 쓰지 않는다(R11 (5)·#327 경계 — 미전달 render 1회, 3단계만). `input`·`before_agent_start`류 승인 라우팅 이벤트는 쓰지 않는다.
  v1 guard: `tests/test_design_ledger.py::test_initial_spec_set_is_baselined_without_separate_confirmation`. v2 guard: `tests/test_hooks.py::test_installed_registrations_have_no_user_prompt_submit_hook`.

- 원장 #223 — 유지(매핑이 약하다는 점을 명시). 원장 항목의 중심은 architecture 계약 바이트의 author·reviewer 전달이다. 닿는 것은 "제어기가 산출한 render(attach 스킬 본문 포함)를 모델에 반드시 넣는다"는 의미뿐이며 agy에서는 render 산출이 host 무관이고 전달 등급만 정직하게 `offered`(1단계)·`guaranteed`(3단계 첫 턴)로 표시된다. 새 처분 없음.
  v1 guard: `tests/test_architecture_skill_contract.py::test_author_and_each_reviewer_receive_complete_bound_contract`. v2 guard: `tests/test_review.py::test_render_is_empty_without_attempt_token`(3단계 `PreInvocation` 재주입이 attempt token 없으면 출력 0이라는 점에서만 닿는다).

- 원장 #87·#88·#89 — 유지. agy PreToolUse guard는 사전 차단 두 규칙(보호 경로 리터럴·파괴 명령 도달)만 구현하고 명령별 write-target 표를 만들지 않는다. 3단계 ACP 권한 응답도 같은 순수 두 규칙 판정(통과 `allow_once`, 걸림 `reject_once`)이고 write_scope 안인지로 승인하지 않으며 쓰기 격납은 Landlock의 몫이다; 사용자 자신의 agy 권한 규칙이 이미 허용·거부한 동작은 클라이언트에 묻지 않으므로 자동 응답은 경계가 아니다. `BypassSandbox`·`schedule`·`invoke_subagent`(`Subagents[]` 원소의 `Workspace`)·`manage_task` 거절은 launcher 능력 제한이지 셋째 사전 차단 규칙이 아니다. 복구 명령(`status`·`continue`·`abort`)은 어떤 blocked 상태에서도 통과한다. agy sandbox가 `.git` 쓰기를 막아 af 명령이 실패하는 경우(M-13)도 새 사전 차단 규칙이 아니라 정직한 오류·복구 안내(C23)로 처리한다.
  v1 guard: `tests/test_host_write_boundary.py::test_recovery_command_passes_in_every_blocked_state`, `tests/test_host_write_boundary.py::test_pre_block_surface_stays_two_rules`. v2 guard: `tests/test_cli_lifecycle.py::test_recovery_command_passes_in_every_blocked_state`.

- 원장 #42·#164 — 유지. 등록은 `<checkout>/.agents/hooks.json` 한 파일의 이름 그룹 `agent-flow` 하나(host당 1회·cwd 독립 절대 경로 명령·사용자 그룹 보존)이고 사용자 전역 `~/.gemini/config/hooks.json`으로 중앙화하지 않는다(프로젝트 비한정 — moru가 택한 길을 기각).
  v1 guard: `tests/test_cli.py::CliTest::test_node_installer_writes_cwd_independent_hook_commands`. v2 guard: `tests/test_hooks.py::test_managed_hooks_register_once_cwd_independent_and_keep_custom_hooks`, `tests/test_install.py::test_hook_runtime_stays_repo_local_not_user_global`.

- 원장 #44·#62 — 유지. af는 agy의 workspace trust(`trustedWorkspaces`)를 어떤 형태로도 쓰지 않는다(HOME·`~/.gemini` 쓰기 0, trust는 사용자가 agy에서 부여하고 `doctor`가 안내 1줄을 낸다). ACP로 오는 `authenticate`·터미널 로그인·trust 요청에도 응답하지 않는다(거절·취소).
  v1 guard: `tests/test_installer_single_source.py::test_installer_never_launders_managed_hook_approval`. v2 guard: `tests/test_codex_omp_adapters.py::test_install_never_writes_codex_trust_or_home`(agy 행은 구현 PR이 같은 형태로 추가).

- 원장 #197·#321 — 유지(확장: provider 쓰기 deny 목록 상수에 agy 상태 경로 추가, `JSON_REGISTRATION_FILES`는 불변). `.agents`가 symlink이거나 `.agents/hooks.json`이 tracked이면 repository-supplied라 등록하지 않는다.
  v1 guard: `tests/test_isolation_fail_closed.py::test_provider_sandbox_writes_only_to_the_verified_worktree`, `tests/test_isolation_fail_closed.py::test_provider_sandbox_denies_host_state_symlink_names_and_targets`. v2 guard: `tests/test_boundary.py::test_worker_sandbox_denies_host_config_dirs_under_home_leader_and_worktree`, `tests/test_boundary.py::test_provider_sandbox_protects_host_symlink_names_and_resolved_targets`.

- 원장 #200 — 유지. `agy`는 설치 시 절대 경로 pin이고 대상 checkout·등록 worktree·runtime root·`node_modules/` 아래 후보는 배제하며 bare 이름 PATH 탐색·`npx @latest`류는 없다(§13 (iv)).
  v1 guard: `tests/test_cli_install_shorthand.py::test_a_node_inside_the_install_target_is_refused`. v2 guard: `tests/test_install.py::test_toolchain_probe_never_picks_an_executable_inside_the_target_or_managed_roots`.

- 원장 #228 — 유지. agy의 Stop 출력 규칙(알림 전용, `fullyIdle`·`continuationActive`면 0)도 시간 상한 안에서 부분 출력을 버리고 읽기 전용이다. 1단계 agy는 stop-gate 대상(결속 세션)이 아니라 미등록이다.
  v1 guard: `tests/test_host_write_boundary.py::test_stop_guidance_discards_partial_worker_output`. v2 guard: `tests/test_stop_gate.py::test_stop_gate_respects_time_cap_and_discards_partial_output`, `tests/test_stop_gate.py::test_stop_gate_cap_records_blocked_without_eval_status`.

- 원장 #344·#232 — 유지(닿지 않는 쪽으로). reviewer는 격리 플래그가 있는 provider만 pool에 든다 — agy는 `--bare`·`--safe-mode` 대응이 없어 pool 밖이다(reviewer 2 미만이면 `done` 불가 표시는 불변). 격리 없는 reviewer를 만들지 않고 reviewer 독립성 규칙을 agy용으로 완화하지 않는다.
  v1 guard: `tests/test_reviewer_launch_policy.py::test_codex_reviewer_disables_checkout_project_instructions`. v2 guard: `tests/test_review.py::test_codex_reviewer_disables_checkout_project_instructions`.

- (원장 없음) placement 검증표 값 `system_message` 추가 — v1에는 같은 값이 없어 대조할 항목이 없다. 레코드 필드·`next()`·완료 판정은 불변이고 §5 `render.emitted.placement` 열거의 값 집합만 한 개 늘어난다(코드의 닫힌 `Placement` enum 두 곳이 P-b1에서 따라온다).

## PR 본문용 한 줄 목록

```
원장 #295 — 유지(agy session available·degraded; matrix guard는 pre-block 열만 agy에 성립)
원장 #203 — 유지
원장 #195 — 유지(agy 도구 이름·matcher 앵커는 M-4·M-5 전까지 [추정])
원장 #319 — 유지(agy 어휘에만 CommandLine 단일 키 추가)
원장 #196 — 유지
원장 #326 — 유지(v2 대응표 처분은 변경 — 라우팅 전용 부분만 닿음)
원장 #291 — 유지
원장 #327 — 유지
원장 #181 — 유지(v2 대응표 처분은 변경 — 비결속 세션 교착 금지만 닿음)
원장 #102 — 유지
원장 #162 — 유지
원장 #223 — 유지(매핑 약함)
원장 #87 — 유지
원장 #88 — 유지
원장 #89 — 유지
원장 #42 — 유지
원장 #164 — 유지
원장 #44 — 유지
원장 #62 — 유지
원장 #197 — 유지(deny 목록 상수 확장)
원장 #321 — 유지
원장 #200 — 유지
원장 #228 — 유지
원장 #344 — 유지(agy pool 밖)
원장 #232 — 유지(agy pool 밖)
```

`변경` 처분은 없다. 코어 계약을 약화한 곳이 없고, agy가 성립시키지 못하는 부분(결속·tripwire·spool·재주입·Stop 안내)은 설계 §8.2 `degraded_delta`와 §33.8 agy 칸이 표시로 정직하게 남긴다.

## 구현 PR guard 현황 (장치를 끄면 실패하는 것만)

### P-b1 구현 완료 (`feat/agy-host-adapter-b1`, P-b2에서 26개 순수 Rust 통합 guard `crates/af-cli/tests/agy_host.rs`로 이관 완료)

- 선언 = 등록 사실: `crates/af-cli/tests/agy_host.rs::test_agy_declared_registered_events_are_exactly_the_installed_hooks`·`test_agy_adapter_declaration_is_unmeasured_and_degraded`·`crates/af-host/src/caps.rs::agy_declares_what_it_registers_and_no_more` (`events.registered = {pre_tool}`; PostToolUse·Stop 등록 시 실패).
- agy PreToolUse 출력·fail-open(#203): `crates/af-cli/tests/agy_host.rs::test_agy_pre_tool_guard_answers_decision_json`·`test_agy_judge_failure_is_allow_with_the_required_decision_field`·`crates/af-host/src/agy.rs::decisions_carry_the_required_decision_field_and_nothing_else`·`the_fallback_answers_allow_for_pre_tool_hooks_and_empty_otherwise` (`decision`은 `allow`·`deny` 둘뿐, 무판정 경로에서도 JSON 응답, `auto_approve`·`overwrite`·`permissionOverrides` 0).
- `lastUserInput` 비수집(#162): `crates/af-cli/tests/agy_host.rs::test_agy_user_turn_is_never_read_stored_or_logged`·`test_agy_adapter_normalizes_documented_payloads` (정규화·spool·진단·ledger 어디에도 미노출).
- PostToolUse·Stop·PreInvocation·재주입 OFF(#102·#228·#291·#327): `crates/af-cli/tests/agy_host.rs::test_agy_non_pre_tool_hooks_answer_empty_json_and_bind_nothing`·`test_agy_stop_is_notice_only_and_never_blocks`·`test_agy_pre_invocation_reinjection_stays_off_and_fails_closed`·`test_agy_session_has_no_binding_and_usage_is_unobserved`·`test_system_message_placement_belongs_to_agy_alone`.
- agy 등록·무결성·제거·trust 비접근(#42·#44·#62·#164·#197·#321): `crates/af-cli/tests/agy_host.rs::test_install_registers_one_named_group_untracked`·`test_agy_group_merge_keeps_other_groups`·`test_tracked_or_symlinked_agents_leaves_agy_unregistered`·`test_install_never_writes_agy_trust_or_home`·`test_no_source_reads_or_writes_agy_trust_or_settings`·`test_agy_registration_tampering_is_an_integrity_violation`·`test_uninstall_removes_only_the_agent_flow_group`·`test_registered_agy_command_blocks_a_leader_write_as_the_host_runs_it`·`test_doctor_says_agy_trust_is_not_read_and_warns_about_codex_skill_copies`·`crates/af-sandbox/src/protect.rs::host_config_tests` + `every_host_config_name_including_agy_state_conflicts_with_a_link_into_the_writable_set`.
- `conformance.json` agy 행·완료 경로 독립성(#295·#326): `crates/af-cli/tests/agy_host.rs::test_agy_conformance_row_is_unmeasured_and_degraded`·`test_agy_payload_fixtures_are_documented_examples_for_every_event_and_decision`·`test_start_records_agy_as_a_degraded_session_host`·`test_agy_completion_path_is_host_independent` (`measured: false`·`last_verified_version: null`·모든 `lh: unmeasured`, C01–C24, C11 `none`·C05·C20 `degraded`).
- 빌드 게이트·provider 닫힌 집합(§8.1·§31): `crates/af-cli/tests/agy_host.rs::test_agy_spawn_gate_and_provider_set_are_unchanged`·`crates/af-cli/src/control.rs::the_provider_set_is_closed_to_claude_and_codex_while_agy_spawn_is_off`·`crates/af-host/src/agy.rs::the_spawn_gate_and_reinjection_are_off` (`AGY_SPAWN_ENABLED = false`, `af start --provider agy` 및 `af run-tasks --provider agy` 거부).
- 5-host → 6-host 열거 갱신: `tests/test_host_adapter.py::KNOWN_HOSTS`·`tests/conformance_ld.py::HOSTS`·`tests/test_conformance_graphs.py::HOSTS`·`tests/test_managed_worker.py`·`tests/test_parallel.py`·`tests/test_orchestrate.py`·`tests/test_review.py`·`tools/conformance-regen.py`.

### P-b2 구현 완료 (`feat/agy-host-adapter-b2`, macOS Seatbelt + Linux Landlock ACP launcher & 호스트 동등성 계약)

- 빌드 게이트·닫힌 `ManagedHost` 단일 원천(§8.1·§8.2·§31): `crates/af-host/src/agy_acp.rs::spawn_gate_is_false_by_default`·`crates/af-host/src/launcher.rs::every_supported_host_shares_the_uniform_launcher_and_capability_contract`·`crates/af-cli/src/agy_launcher.rs::launch_managed_rejects_while_spawn_gate_is_false`·`crates/af-cli/tests/agy_host.rs::test_agy_spawn_gate_and_provider_set_are_unchanged` (`AGY_SPAWN_ENABLED = false`, `REINJECT_ENABLED = false`, `af start --provider agy` 및 `af run-tasks --provider agy` 거부).
- ACP 프로토콜 계약·argv/env 위생·고정 거절·권한 fail-closed·비밀 출력 드롭·`usd: null` usage(§8.1·§8.3·§13·§16.2): `crates/af-host/src/agy_acp.rs::initialize_and_session_new_fix_acp_contract`·`argv_validation_rejects_forbidden_flags_and_core_tool_disabling`·`env_builder_strips_parent_markers_and_dbus_and_sets_auto_update_off`·`permissions_select_only_allow_once_reject_four_fixed_tools_and_never_allow_always`·`permissions_fail_closed_on_title_only_unknown_tool_and_malformed_bypass_or_subagents`·`tool_call_evidence_drops_secret_shaped_command_or_output`·`prompt_usage_keeps_usd_null_and_separates_unmapped_fields`, 및 가짜 stdio ACP 피어 통합 시험 `crates/af-cli/src/agy_launcher.rs::acp_session_enforces_handshake_two_rule_boundary_fixed_rejections_secrets_and_usage`·`ask_question_auth_trust_session_mismatch_and_secret_error_redaction`·`large_stderr_drains_to_eof_and_stalled_stdin_honors_deadline`.
- macOS Seatbelt + `groups_macos` 프로세스 그룹 취소·후손 정지 확인·`session/cancel` 뒤 후손 잔류 시 `worker.exited` 비기록(`may_record_worker_exited() == false`, `exit_code() == 2`)(§8.1·§31·INV-4·C24): `crates/af-sandbox/src/lib.rs::agy_managed_profile_rejects_config_settings_and_unlisted_home_writes`·`seatbelt_enforces_agy_home_exception_rules`·`terminate_pgrp_quiescent_reaps_child_and_background_grandchild`, `crates/af-cli/src/agy_launcher.rs::timeout_terminates_process_group_and_grandchild_and_never_fakes_quiescence`·`confined_seatbelt_acp_session_runs_handshake_checks_env_and_blocks_protected_writes`.
- 단일 루프 호스트 동등성(Claude·Codex·agy) & §37 진단·sandbox 보호·Stop·fail-closed(§8.2·§37.4): `crates/af-cli/tests/agy_host.rs::test_supported_hosts_share_uniform_diagnostics_and_parity_contract`·`test_no_source_reads_or_writes_agy_trust_or_settings`.
