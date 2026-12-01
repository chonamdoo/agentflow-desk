# PR 초안 — fix: 훅 전달 정리 — 스킬 본문 보존(`spec_elided`)·진단 읽기(`status --diagnostics`)·시험 표류 (설계 v2.10.34, §32.x `feat/238-hook-delivery`)

이 파일은 초안이다. PR은 열지 않았다(푸시도 없음). 열기 전 `AGENTS.md` 절대 규칙: `gh api repos/chonamdoo/agentflow-core/actions/workflows --jq '.workflows[].state'`의 결과가 전부 `disabled_manually`인지 확인하고, 아니면 PR을 열지 않고 사람에게 묻는다. 이슈: `chonamdoo/agentflow-core#238`(관련 `agentflow-desk#174`·`#178`). 브랜치 `fix/238-hook-delivery`(기준 `origin/main` `3aebc3c2`, rebase 완료). 모델 호출 0 — 전부 합성 hook JSON·fixture.

## 제목

`fix(hooks): 상한 초과 render에서 스킬 본문 보존(spec_elided)·진단 읽기 status --diagnostics·stop-gate/golden 시험 표류 정정 (설계 §33.13·§37.4, #238)`

## 변경한 설계 §번호

`docs/design/agent-flow-v2-design.md`(설계를 먼저 고쳤다 — 커밋 순서가 설계 → 시험·코드).

| § | 변경 |
|---|---|
| 헤더 | v2.10.34 항목 추가(직전 v2.10.33 P2·v2.10.32 agy 설계·v2.10.31 이력 보존, 타 줄 비재정렬) |
| §6 동사 표 | `status` 행에 run 행 `hook_diagnostics`, 새 행 `status --diagnostics [--run\|--worktree]` |
| §31 | `238-hook-delivery` 잠정 결정 4행(축소 순서·`SubmitScope` 6값·진단 읽기 표면·훅 미호출) |
| §32.x `feat/238-hook-delivery`(신규) | 8항 — 항목별 처분 |
| §32.x `feat/1b-hooks-3`(1744·2366행·stop-gate 쓰기) | 단계 목록에 `spec_elided`, stop-gate "쓰기 0"에서 진단 저장소 예외 |
| §33.1 | `render.submitted.scope` 닫힌 값 6개를 기록 필드에 명시 |
| §33.10 | `session-render` 재주입도 같은 축소를 지난다 |
| §33.13 | "스킬 본문 보존 — `spec_elided`" 신규 항목, "두 상한은 다른 것이다" 순서 갱신, scope 값 집합 열거 |
| §37.2 6 | `confirmed_hook_not_invoked`는 생산 관측이 아니다(사유) |
| §37.2 표 `invalid_submit_scope` | "규정된 5종" → 6종 |
| §37.4 (2)·6 | hook의 쓰기 범위 정본(= `diagnostics/**`뿐), 읽기 경로 = `status --diagnostics`·`hook_diagnostics`(새 동사 없음 유지) |

## 요약

1. **계약 표류(시험)** — `test_stop_gate_blocks_once_when_the_controller_has_a_pending_step`·`…_respects_time_cap_and_discards_partial_output`: §37.4 (2)의 분리 진단 writer가 hook 종료 뒤에도 `diagnostics/.meta.json`·`.lock`·tmp를 만든다. §37이 새 계약이라 시험을 고쳤다: `install_helpers.tree_state(skip=…)`는 제외 하위 트리를 **나열 전에** 제외하고(tmp 파일 경합 `FileNotFoundError`의 뿌리), stop-gate 시험은 `diagnostics`만 제외한 스냅숏을 쓴다 — 그 밖의 쓰기는 여전히 실패(음성 대조 시험 + 변이 확인).
2. **golden corpus 시험** — `tests/test_render.py` scratch 복사본이 repo `Cargo.toml`을 잇지 않아 `ledger_fixture.py:31`에서 실패한 하네스 결함. `assets`·`tools`와 같이 symlink로 이었다(digest 검사 불변).
3. **스킬 본문 미전달** — `bounded`(hook.rs)는 `reasons_elided`로도 안 맞으면 곧장 `suffix`(포인터 + suffix)로 가서 인라인 스킬 본문이 문맥에서 빠졌다. 새 단계 `spec_elided`: prefix에 `<<<skill …>>>` 블록이 있고 `prefix 전문 + 포인터 줄 + <spec-item>·리뷰 본문을 생략한 suffix`가 `max_bytes`에 들면 그것을 낸다. 스킬 본문이 안 들면 기존 `suffix`·`pointer`. `SubmitScope` 6값(`spec_elided` 추가, 수집기 허용). 스킬 없음·index 형식은 기존 동작 그대로.
4. **진단 읽기** — 호출자 요청의 `af diag show`는 §37.4 6("새로운 `af` CLI 동사를 추가하지 않는다")과 충돌해 만들지 않았다. `af status --diagnostics [--run <id>|--worktree <ws>]`가 선택한 run 스트림 + `unassociated` 스트림의 최신 50건을 읽는다(JSON 한 줄이 기본 출력이라 `--json` 없음). 읽기 전용(락·쓰기·퇴출 0), 저장소 없으면 `message: "no diagnostics"` rc 0, host session id 비노출.
5. **status의 hook 오류** — 끝나지 않은 run과 선택한 run의 행에 `hook_diagnostics{store, events, hook_errors, last_hook_error{reason_code, ts, hook_name, event_seq}, lost_count, lost_count_unknown, corrupt_lines}`. 표시 전용. `next()`는 진단 저장소를 읽지 않는다(INV-1).
6. **훅 미호출** — `classify_host_absence`는 `#[cfg(test)]` 유지: 입력(호스트 독립 감사 로그) 어댑터가 코어에 없고 훅은 자신의 미호출을 기록할 수 없다(§37.2 6 비고).
7. **문서** — scope 값 6개를 §33.1·§33.13·§37.2 표에 맞췄다(코드 5값 + `spec_elided`).

## guard (먼저 RED로 쓰고 코드를 고쳤다)

- `tests/test_render.py::test_a_large_spec_does_not_push_a_small_skill_out_of_the_hook_context` — 작은 스킬 + 큰 SPEC(render > 10,000 B)에서 `additionalContext`에 `<<<skill big …>>>`·본문 표지가 있고 ≤ 10,000 B, `scope: spec_elided`, `retention: unknown`. 기존 `…_as_suffix_plus_pointer`는 스킬 2개로 `suffix` 단계 유지, 포인터 사본 시험은 두 단계로 매개변수화.
- `hook.rs` 단위: `bounded_keeps_the_skill_bodies_before_the_criteria`·`bounded_falls_back_to_the_pointer_when_the_skill_bodies_do_not_fit`·`bounded_skips_the_spec_stage_without_an_inline_skill`·`bounded_spec_stage_also_elides_the_review_bodies`·`the_spec_stage_keeps_the_tag_lines_and_drops_the_bodies`.
- `tests/test_diag_read.py`(5건) — 저장소 부재, run 행 요약(`hook_errors`·마지막 사유), 목록 50건·session id 비노출·저장소 바이트 불변, 동사 아님·플래그 충돌, 실제 hook 오류의 end-to-end.
- `tests/test_stop_gate.py::test_the_stop_gate_snapshot_prunes_only_the_diagnostics_store` + 정정된 두 시험.

## 수락 명령과 결과

`origin/main` (`31627745`) 위로 rebase 후 macOS arm64에서 재검증(병행 기준선 대조: `core-baseline` `31627745`):

- `cargo build --release --locked` → **PASS** (exit 0)
- `cargo fmt --all --check` → **PASS** (exit 0)
- `cargo clippy --locked --all-targets -- -D warnings` → **PASS** (0 warnings, exit 0)
- `cargo clippy -p af-cli --all-targets --locked --features test-seams -- -D warnings` → **PASS** (0 warnings, exit 0)
- `sh tools/lint-diff.sh --staged` / `sh tools/lint-diff.sh origin/main..HEAD` → **PASS** (exit 0)
- `uv run --python 3.13 --project tests --locked pytest -q -p no:cacheprovider tests/test_lint_gates.py` → **156 passed, 0 failed**
- `cargo test --locked`:
  - `af-cli` (`--test-threads=2`): **533 passed, 0 failed, 1 ignored** (`af` unit 522 + `core_kit_skills` 4 + `diag_e2e` 2 + `registry_cli` 3 + `s3_skip_when_playbooks` 2). 참고: 고부하 병렬 실행 시 `diag_tests::*`·`scope::tests::intent_publication_and_nonterminal_cleanup_share_commit_gate` 50ms/즉시 만료 타이밍 경합이 날 수 있으나 단독/`--test-threads=2`에서 전부 통과.
  - `af-cli --features test-seams` (`--test-threads=2`): **534 passed, 0 failed, 1 ignored** (`af` unit 521 + `core_kit_skills` 4 + `diag_e2e` 3 + `registry_cli` 3 + `resume_durability` 1 + `s3_skip_when_playbooks` 2).
  - `af-core` **181**, `af-boundary` **33**, `af-decl` **47** (43+4), `af-evidence` **63** (56+2+5), `af-host` **44**, `af-review` **35** (33+2), `af-sandbox` **48** (38+7+1+2, 4 ignored), `af-git --lib` **2** — 전부 **0 failed**.
  - macOS 기존 기준선 실패(`core-baseline` `31627745`와 100% 동일, 이 브랜치 무관): `af-git` 35건(`task_git` 23, `task_journal` 6, `task_launch` 6 — `Os { code: 20, kind: NotADirectory }`), `af-install --lib` 6건(`install::tests::every_*` 4, `uninstall::tests::every_*` 2 — `probe exited exit status: 127`).
- 훅·렌더·진단 pytest 7파일 (`tests/test_session_render.py`, `tests/test_prompt_context.py`, `tests/test_stop_gate.py`, `tests/test_observability.py`, `tests/test_render.py`, `tests/test_hooks.py`, `tests/test_diag_read.py`, 총 217건):
  - `test_hooks.py` **88/88**, `test_session_render.py` **23/23**, `test_prompt_context.py` **6/6**, `test_diag_read.py` **5/5** — 전부 **PASS**.
  - 이 브랜치가 고친 3건(`test_render.py::test_the_golden_corpus_digest_is_pinned_to_the_render_format`, `test_stop_gate.py::test_stop_gate_blocks_once_when_the_controller_has_a_pending_step`, `test_stop_gate.py::test_stop_gate_respects_time_cap_and_discards_partial_output`)은 `core-baseline` `31627745`에서 **3/3 FAIL**, 이 브랜치에서 **3/3 PASS**.
  - 나머지 18건 실패(`test_stop_gate.py` 11, `test_observability.py` 5, `test_render.py` 2)는 모두 macOS Seatbelt의 `/usr/bin/python3` 차단(`gate_unavailable` / `unavailable`)으로 `core-baseline` `31627745`에서도 **18/18 동일 실패** 확인.
- 넓은 회귀 대조(`test_cli`, `test_cli_lifecycle`, `test_status_summary`, `test_ledger`, `test_host_adapter`, `test_codex_omp_adapters`, `test_test_seams`, `test_rework_delivery`, `test_rework_reasons`, `test_skill_index`, `test_skills`, `test_boundary`): 이 브랜치로 인한 회귀 **0건** — 발생한 실패는 모두 `core-baseline` `31627745`와 동일(macOS Seatbelt `gate_unavailable`, Linux `/proc`·`prctl`, 기존 `test_skills.py` 18 kit skills, 기존 `test_ledger.py` `diagnostics/.meta.json` mtime).
- 이전 Linux 환경 검증 기록(`e2fc2c8` 기준): 훅·렌더·진단 7파일 **216 passed, 1 skipped**, 변이 확인 4건(① `spec_elided` 끄기 → 새 render guard 실패 ② run 행 `hook_diagnostics` 제거 → 행 guard 실패 ③ `status --diagnostics` 디렉터리 생성 → 부재 guard 실패 ④ stop-gate stray 파일 쓰기 → 정정된 두 stop-gate guard 실패).

## 회귀 원장

`docs/handoff/238/LEDGER.md` 참조.

원장 #228 — 유지(시험 표류 정정: 진단 저장소만 쓰기 예외)
원장 #181 — 유지
원장 #223 — 유지
원장 #203 — 유지
원장 #102 — 유지
원장 #295 — 유지
원장 #222 — 유지(새 동사 없음)
원장 #87 — 유지
원장 #89 — 유지
원장 #291 — 유지
원장 해당 없음 — 변경(§33.13 상한 초과 축소 순서에 `spec_elided` 추가; 설계 먼저 수정)

## 열린 질문 (사람 결정)

1. **`af diag show` 동사** — 이슈·요청은 동사를 제안했으나 §37.4 6이 금지한다. 이 PR은 `status --diagnostics`로 했다. 동사를 원하면 §37.4 6·§6 표·lifecycle 면제 검토를 바꾸는 별도 결정이다.
2. **새 `SubmitScope` 값** — `spec_elided`를 새로 두었다(`reasons_elided`에 얹으면 SPEC까지 뺀 제출이 "리뷰만 뺐다"로 표시되는 과장). 옛 kit 바이너리는 새 값을 거부한다(`invalid_submit_scope`) — 같은 run을 두 버전이 번갈아 수집하지 않는다는 전제.
3. **범위의 한계** — 규칙 P1 약 3.6 KB + 스킬 본문 + 생략 뒤 suffix(약 2.4 KB)가 10,000 B에 들어야 한다: 스킬 약 3.9 KB(4 KiB 인라인 상한 근처)는 SPEC이 커서 여전히 `suffix`로 간다(본문은 render 파일). 더 키우려면 argv 채널(host 종류별 코드 경로라 AGENTS 위반 소지)이거나 P1 규칙 축소(`render_format` 상승·골든 갱신)가 필요하다.
4. **SPEC 본문 생략의 비용** — `spec_elided`는 criteria 본문을 모델이 파일에서 읽게 한다(머리·id·verifier·포인터는 인라인). 스킬 규칙을 SPEC보다 우선한 선택이며 실측 효과(스킬 준수 vs. 기준 누락)는 이 PR에서 재지 않았다(모델 호출 금지) — Stage P 류 측정이 필요하면 별도.
5. **`hook_diagnostics` 읽기 비용** — 끝나지 않은 run마다 스트림 파일(≤ 10 MiB)을 읽는다. 활성 run이 많은 저장소에서 `status` 지연이 문제가 되면 선택한 run으로 한정할 수 있다.
6. **`confirmed_hook_not_invoked`** — 생산 관측으로 올리지 않았다. 독립 감사 로그(예: host `--debug` hook 로그) 어댑터를 측정한 뒤 승격 여부를 정한다.
