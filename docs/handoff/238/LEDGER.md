# 회귀 원장 대조 — `fix/238-hook-delivery` (설계 §32.x `feat/238-hook-delivery`, v2.10.34)

절차: `references/v1@b421c977/README.md` 1–4. 변경 영역(`hooks-host`·`skills-prompt`·`evidence-recording`·`worktree-leader-isolation`)의 `regression-ledger/ledger.md` 항목 중 이 변경이 닿는 계약만 적는다. 이 변경에 새 사전 차단 규칙·lifecycle 면제·`next()` 입력·완료 조건은 없다.

## 이 변경이 닿는 계약

- 원장 #228 — 유지(변경 아님, 시험 표류 정정). "Stop hook은 시간 상한 안에서 부분 출력을 버린다·ledger fact만 읽는다"는 그대로다. 정정된 것은 "상태 루트에 쓰지 않는다"의 범위다: §37.4 (2)의 분리 진단 writer가 쓰는 `agent-flow/diagnostics/**`만 예외이고(설계 §37.4 (2) 쓰기 범위의 정본) 그 밖의 쓰기는 여전히 실패한다.
  v1 guard: `test_stop_guidance_times_out_and_kills_stalled_git_helper`·`…_discards_partial_worker_output`. v2 guard: `tests/test_stop_gate.py::test_stop_gate_blocks_once_when_the_controller_has_a_pending_step`·`::test_stop_gate_respects_time_cap_and_discards_partial_output`(진단 저장소만 제외한 스냅숏) + 신규 `::test_the_stop_gate_snapshot_prunes_only_the_diagnostics_store`.
- 원장 #181 — 유지. 스킬 렌더·제출은 관측이고 완료 증거·차단이 아니다. `render.submitted.scope`는 제출한 바이트를 과장하지 않는다 — SPEC 본문까지 뺀 제출은 `reasons_elided`가 아니라 새 값 `spec_elided`로 적는다(§33.1 "제출 관측"). `retention: observed`는 `full`만이다.
  v2 guard: `tests/test_render.py::test_a_render_over_the_host_context_limit_is_submitted_as_suffix_plus_pointer`(스킬 2개로 `suffix` 단계 유지)·신규 `::test_a_large_spec_does_not_push_a_small_skill_out_of_the_hook_context`.
- 원장 #223 — 유지. 필수 내용은 포인터로라도 도달 경로를 남긴다: `spec_elided`도 render 파일 포인터를 싣고 포인터가 가리키는 사본이 기록 digest와 다르면 hook은 포인터를 건네지 않는다(`copy_is_recorded`).
  v2 guard: `tests/test_render.py::test_a_pointer_render_is_not_handed_over_while_the_copy_it_names_is_not_the_recorded_bytes`(`spec_elided`·`suffix` 두 단계로 매개변수화).
- 원장 #203 — 유지(hook 오류는 fail-open·exit 0·stdout 0). 그 침묵이 `status`에서 보이도록 `hook_diagnostics`를 더했을 뿐 hook의 출력·exit code는 바뀌지 않는다.
  v2 guard: `tests/test_diag_read.py::test_a_malformed_hook_payload_shows_up_in_status_diagnostics`.
- 원장 #102 — 유지(관측 hook은 항상 exit 0, 주장자 자기 신고는 증거가 아니다). `hook_diagnostics`·`status --diagnostics`는 표시 전용이며 gate·`hook_silent`·`host_card`의 입력이 아니다.
- 원장 #295 — 유지(status의 host 연결 카드는 표시만 하고 run 허용을 바꾸지 않는다; `status_json` 한 줄·exit code 유지). `hook_diagnostics`는 run 행의 추가 필드이고 `status_json:` 줄 집합·exit code는 같다. `--diagnostics`는 `--all`·`--summary`·`--board`·`--watch`와 함께 못 쓴다.
  v2 guard: `tests/test_diag_read.py::test_status_row_names_the_hook_errors_of_the_run_and_the_latest_kind`(`next_command`·`waiting_on` 불변).
- 원장 #222 — 유지(세 번째 사전 차단·새 lifecycle 면제 없음; 신규 동사 금지 §37.4 6). 호출자가 요청한 `af diag show`는 §37.4 6과 충돌해 만들지 않고 `status --diagnostics`로 했다.
  v2 guard: `tests/test_diag_read.py::test_status_diagnostics_is_a_flag_of_status_not_a_verb`.
- 원장 #87·#89 — 유지(복구 명령 `status`는 어느 blocked 상태에서도 통과). `status --diagnostics`·`hook_diagnostics`는 저장소 부재·손상에서도 rc 0·표시만이고 Decision에 들어가지 않는다.
  v2 guard: `tests/test_diag_read.py::test_status_without_a_diagnostics_store_reports_none_and_creates_nothing`.
- 원장 #291 — 유지(`status_json`·`next_command` 한 줄 집합 닫힘). run 행 필드만 더했다.

## 변경하는 계약

- 원장 해당 없음 — 변경(§33.13 "상한을 넘는 render" 축소 순서): `full → reasons_elided → suffix → pointer`를 `full → reasons_elided → spec_elided → suffix → pointer`로 바꾼다. 사유: 4 KiB 이하 인라인 스킬 + 큰 SPEC의 render가 10,000 B를 넘으면 스킬 본문이 문맥에서 빠졌다(Core #238 실측). 설계 §33.13·§33.10·§33.1·§32.x `feat/238-hook-delivery`·§31 4행을 먼저 고쳤고, 기존 `suffix` 시험은 스킬 본문이 안 드는 입력(스킬 2개)으로 옮겨 단계를 유지했다.

## 이 변경이 닿지 않는 것

- INV-1..9 — `next()`는 진단 저장소를 읽지 않는다(읽는 곳은 `status` 경로 둘뿐). 새 ledger 레코드 타입 없음(`SubmitScope` 값 하나 추가는 기존 `render.submitted.scope` 필드 안). `confirmed_hook_not_invoked`는 생산 관측으로 올리지 않는다(§37.2 6 비고).
