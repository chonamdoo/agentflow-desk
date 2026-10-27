## 1. 핵심 판정

**Request Changes.** §18은 계약 보존표가 아니라 일부 보존 의도의 요약이다. 승인·복구·workflow pin·review evidence에서 실제 원장 계약보다 약한 명세를 “유지”로 묶었다.  
`next()`의 순수성은 성립할 수 있다. 그러나 현재 명세만으로는 blocked 상태의 복구, 구 run의 재개, 설치본의 composition 검증을 끝까지 구현할 수 없다.  
L1은 유효한 비교 후보지만, 현재 처치로는 “ledger 효과”와 더 엄격한 Stop 검사 효과를 구별할 수 없다.

## 2. 원장 충돌 표

경로 약칭: **D** = `docs/design/agent-flow-v2-design.md`, **T** = `references/v1@b421c977/tests/`, **V1** = `/tmp/af468/repo/`. 아래 guard는 실제 assertion을 읽었으며 실행하지 않았다. `[추정]`은 제안된 구현에서의 실패 시나리오다.

| 원장 #N | 계약 요지 | 설계 § | 깨지는 방식 | guard·반박 근거 | 대안 |
|---|---|---|---|---|---|
| **high · S1 — #87, #89, #165, #371, #372** | 복구 통로는 차단 상태에서도 열리지만 lifecycle 면제는 네 동사로 좁다. drift 전 abort 특권은 검증된 설치 launcher의 자기 run에만 있다. | §6, §18 | **“`reconcile`/`abort`는 항상 통과”와 “기존 판정 함수 유지”가 양립하지 않는다.** 기존 guard는 일반 명령 전에 leader drift를 검사하므로 새 `reconcile`은 그대로 가져오면 막힌다. 반대로 무조건 면제하면 프로세스를 종료하는 새 우회 통로가 된다. bare `af abort`를 항상 허용하는 것도 canonical launcher·cwd·bytes 증명 계약과 다르다. `af next`, `af render`는 복구·재주입에 사용하면서 명령표와 경계 분류에는 없다. | D:181–194, 256, 411, 427. `tests/test_host_write_boundary.py::test_lifecycle_exemption_stays_narrow`, T `test_host_write_boundary.py:2282`; `::test_recovery_command_passes_in_every_blocked_state`, 같은 파일:2314. `tests/test_bound_abort_recovery.py::test_packaged_canonical_abort_recovers_only_its_bound_run`, T:132; `::test_packa…
| **high · S2 — #291, #216** | token은 `approval_command`에만 노출된다. token 없는 `next_command` 재실행은 같은 pause를 유지한다. 승인은 표시된 artifact와 run·attempt·bytes에 결속한다. | §5–§6, §18 | **호환 키 이름만으로 세 계약을 보존하지 못한다.** D는 `run.status` 등을 열거하지만 기존 binding은 문자열 `run`과 `next_command`에서 `--worktree`를 얻는다. 출력의 줄 머리 `next_command:`도 필요하다. `[추정]` 열거된 projection만 구현하면 새 세션이 status를 읽어도 binding하지 못한다. `approval.*`라는 이벤트 이름에는 artifact bytes·attempt 결속이 없다. §18의 token-only 선언은 맞지만 출력 스키마와 검증 규칙이 빠졌다. | D:168, 182–183, 426. `tests/test_approval_status.py::test_next_command_can_approve_only_the_displayed_artifact`, T:23, 특히 53–85. `tests/test_run_cursor_and_transitions.py::test_phase_approval_is_bound_to_artifact_and_attempt`, T:1298. binding 소비: V1 `src/agent_flow/core/host_write_boundary.…
| **high · S3 — #118, #134** | SPEC마다 정확히 하나의 `test:`·`symbol:`·`manual` verifier가 필요하며 종류별 증명 조건이 다르다. | §3–§5, §6, §18 | **criteria와 `evidence.*` 사이에 verifier 의미가 사라졌다.** 성공한 전체 verify 명령은 특정 named test가 실행됐다는 증거가 아니다. clean tree·HEAD hash는 특정 symbol을 가진 변경 파일에 요구한 value가 추가됐다는 증거가 아니다. 초기 `spec.approved`는 개별 manual SPEC 승인도 아니다. `criteria⊆evidence`만으로는 이 차이를 판정할 수 없다. | D:109–113, 126, 130, 166, 187, 426; evidence 종류 설명 D:263–266. `tests/test_design_ledger.py::test_source_spec_items_require_one_valid_verifier`, T:543. `tests/test_design_value_check.py::test_test_spec_requires_observed_passing_named_test`, T:140; `::test_symbol_spec_scopes_value_to_changed_symbol_file`, T:257; `::test_manual_spec_requires_external_approval_record`, T:337. | criterion에 원문·안…
| **high · S4 — #162, #370** | 초기 SPEC은 별도 승인 없이 baseline한다. 이후 delta는 채팅 승인 뒤 agent가 run-local recorder를 호출한다. 사람의 터미널 실행을 요구하지 않는다. | §4, §12, §15와 연결되는 승인 모델 | **권한 주체와 기록 실행자를 혼동했다.** 상태 기계는 최초 진행에 `spec.approved(by=human\|harness)`를 요구하고, §13은 agent의 `spec approve`/`spec confirm` 실행 금지를 “기존 계약”이라고 쓴다. 실제 v1은 사람이 채팅으로 승인하고 agent가 명령을 실행한다. 따라서 이는 보존이 아니라 승인 UX·recorder 계약 변경이다. | D:126, 331, 341. `tests/test_design_ledger.py::test_initial_spec_set_is_baselined_without_separate_confirmation`, T:154; `::test_modified_and_deleted_items_require_only_delta_confirmation`, T:219. v1 정본 지침: `references/v1@b421c977/skills/agent-flow/SKILL.md:48–58`. 원장 #162: `ledger.md:284`. | `authorized_by`와 `recorded_by`를 분리한다. chat 승인 뒤 신뢰된 recorder 호출은 허용하되 agent의 독자 승인은 금지한…
| **high · S5 — #224, #237, #239; #180의 후속 계약** | run은 원래 YAML bytes와 검증된 pin으로만 재개한다. 복구 불가 정의를 최신 YAML로 대체하거나 새 승인을 받지 않는다. | §10, §15 | **bundle pin은 YAML 원문 pin의 자동 대체물이 아니다.** YAML→composition 1:1 변환과 composition 사본만 명시돼 있다. 기존 `source_text`, 정의 digest, cursor·approval binding을 어떤 상태로 보존하는지 없다. `[추정]` 변환기가 현재 YAML을 읽거나 원문을 버리면, bundle digest가 정상이어도 기존 승인과 다른 실행 계약이 된다. | D:297, 307, 367–370. `tests/test_t6_run_pin.py::test_runner_constructor_keeps_pinned_phases_after_kit_changes`, T:276; `::test_runner_constructor_rejects_changed_legacy_definition_without_rewriting_evidence`, T:314; `::test_invalid_pin_cannot_record_pending_approval`, T:433. 실제 원문 보관·검증: V1 `src/agent_flow/core/workflow_pin.py:28–52,100–139`. | 구 run은 검증된 원문과 binding을 그대로 보존한다. 변환 결과에 원…
| **high · S6 — #216, #368** | active run과 설치 변경은 상호배제한다. 기존 launcher 갱신은 active run 종료 후 leader에서 수행한다. | §15 | **활성 run 중 install 허용은 명시적 회귀다.** bundle 사본이 있다는 조건만으로 현재 host 설정·launcher·Python runtime·integrity 기준까지 보존되지는 않는다. §10의 bundle 범위는 composition과 skill 본문이며, 기존 hook과 새 executable을 동시에 선택하는 규약은 없다. `[추정]` 진행 중 세션은 새 hook으로 구 ledger를 읽거나 launcher 검증에 실패할 수 있다. | D:297, 367–370. `tests/test_custom_skill_install.py::test_active_run_blocks_install_before_any_project_write`, T:4598; `::test_install_and_run_creation_are_mutually_exclusive`, T:4630. #368 계약: 원장 `ledger.md:375`. | 실행 runtime·hook·profile·launcher를 버전별로 보관하고 기존 세션의 선택까지 pin하기 전에는 설치 차단을 유지한다. 완화하려면 #216/#368을 변경 계약으로 명시하고 active install 중 crash·rollback까지 다룬다. |
| **high · S7 — #28, #30, #206, #216, #232** | 독립 subprocess 수뿐 아니라 runner가 봉인한 per-angle 결과·artifact/prompt/argv digest·nonce가 승인 근거다. 실제 `request-changes`는 승인으로 집계되지 않는다. | §4, §10, §17 | **2+ 수량은 수정됐지만 완료 계약은 약해졌다.** `review.rounds≤cap`은 0회도 만족하며 unresolved `request-changes`를 금지하지 않는다. verdict advisory는 v1의 hard review routing을 의도적으로 바꾼다. 또한 `multi_review` “격리” 재사용만으로 seal을 보존하지 못한다. v1의 results·nonce 결속 writer는 launcher 밖 `hosted.py`에 있다. | D:130, 266, 284–285, 397, 460. `tests/test_reviewer_launch_policy.py::test_review_outcome_artifact_records_launch_and_content_digests`, T:327–440은 digest 검증과 `request-changes` route를 단정한다. `tests/test_runner_smoke.py::test_multi_review_artifact_with_missing_evidence_is_regenerated`, T:2732. seal writer: V1 `src/agent_…
| **medium · S8 — #232, #258, #273, #344** | reviewer 입력은 역할·host별로 구성하고, author 실행 지시·controller 자기신고를 reviewer의 권위로 승격하지 않는다. | §3, §10–§11; `render` 연결부 | **공용 `render(ledger, step)`의 역할별 투영이 없다.** handoff의 검증·권한 비상속은 수정됐지만 `decisions: accepted`, evidence 요약, 이전 reviewer 결과를 누가 받는지는 없다. `[추정]` reviewer에게 author용 재개 prompt를 재사용하면 “accepted” 결론이나 완료 지시가 현재 검토의 전제가 된다. 모든 author 정보를 금지하라는 뜻이 아니라 원본 증거와 지시 권위를 구분해야 한다. | D:49, 255–257, 296, 319. `tests/test_reviewer_launch_policy.py::test_codex_reviewer_disables_checkout_project_instructions`, T:144. `tests/test_skill_scope.py::test_multi_review_controller_skill_evidence_is_the_recorded_reviewer_delivery`, T:503. 역할 분리 구현: V1 `src/agent_flow/adapters/base.py:136–231`. | `render(..., role=author\|reviewer\|con…
| **high · S9 — #102, #255, #130, #138, #193** | feature/bugfix는 RED-first를 유지한다. 최종 QA는 profile의 전체 gate 범위를 실제 실행한 결과여야 한다. | §10, §15 | **optional modifier가 기존 필수 검증까지 optional로 만든다.** `tdd` 없는 composition을 거부하는 조건이 없고, task verify는 고정 목록에서 선택한다. 목록 선택의 안전성과 전체 필수 gate 실행은 다르다. `[추정]` test-first 증거 없이 최종 green만 얻거나 pre-commit 검사만 골라도 일반 `criteria⊆evidence`를 채울 수 있다. | D:109, 278–296, 369; 재실행 설명 D:264. `tests/test_test_evidence_gate.py::test_undeclared_and_feature_changes_still_require_red`, 실제 선언 T:386. `tests/test_gate_provenance.py::test_pre_commit_gate_phase_does_not_route_green`, T:139; `::test_runner_run_gates_overwrite_a_model_authored_result`, T:688. | feature/bugfix의 RED 의무와 최종 전체 gate 집합을 profile 정책으로 고정한다. modifier는 구현 방식이어야지 의무 제거 스위치가 되어서는 안 …
| **medium · S10 — #109, #273, #223** | 선언 없는 project-local skill도 배치로 활성화한다. author는 계획 파일, reviewer는 실제 변경 범위로 필수 skill·규범을 선택한다. | §3, §10–§11 | **registry/manifest 중심 모델에 기존 local 규범의 자리가 없다.** 모든 skill에 manifest와 registry 평가 상태를 요구하는 것으로 구현하면 선언 없는 local skill이 사라진다. Task `write_scope`만으로 계획 파일 선택을 대체하면 reviewer에게 미구현 계획의 규범까지 요구할 수 있다. 현재 명세는 예외·선택 우선순위를 정의하지 않았다. | D:109, 115, 296, 319–320. `tests/test_skill_catalog.py::test_project_local_skill_without_declarations_still_activates`, T:253. `tests/test_planned_skill_scope.py::test_other_phases_use_actual_changes_only`, T:46; `::test_local_contract_documents_use_planned_paths_only_for_authors`, T:103. | 측정 대상 procedure modifier와 프로젝트가 소유한 필수 규범을 분리한다. local skill의 배치 활성화·현재 bytes·필수 references 전달을 유지하고 …

## 3. 설계 내부 결함 표

| severity / 설계 § | 주장 | 반박 근거·실패 시나리오 | 대안 |
|---|---|---|---|
| **high · I1 / §4–§6, §16** | CI는 `start && run-tasks && verify-done`으로 완료된다. | D:126은 human/harness 승인만 허용하지만 D:290과 377은 `none`/`--no-approval`을 제공한다. pipeline에는 `plan submit`도 없다. `run-tasks`의 효과는 ready task 실행·수집, `verify-done`은 매핑 계산·누락 반환뿐이다(D:184–187). **누가 무승인 SPEC을 baseline하고 plan을 만들며 integration·verify·done을 commit하는지 없다.** | 각 명령의 전제·발행 event·외부 효과·종료 코드를 정의한다. `none`의 합법적 SPEC 전이와 자동 단일-task plan 생성 여부를 명시하고 실제 end-to-end CI 호출을 한 경로로 고정한다. |
| **high · I2 / §4–§5, §15** | blocked 상태는 `af reconcile`으로 executing에 복귀한다. | D:133의 전이는 이유를 구분하지 않는다. 하지만 `schema_ahead`·bundle drift·`cross_repo_scope`는 프로세스나 git을 재관측해서 해결되지 않는다(D:143,169,370,376). **롤백 뒤에도 재개 가능하다는 문장과 상위 schema를 읽지 못해 blocked라는 문장이 충돌한다.** | blocked에 원래 상태와 해제 predicate를 보존한다. `schema_ahead`는 호환 reader/runtime 복원 전에는 조회·진단·안전한 종료만 허용한다. 실행 중인 구 run 보존과 임의 downgrade 재개 보장을 구분한다. |
| **high · I3 / §4–§5** | INV-1/2와 ledger CAS가 결정론을 보장한다. | reducer 순수성 자체는 모순이 아니다(D:148–149). **다만 관측 시점의 외부 상태까지 결정적이라는 보장은 아니다.** git 관측은 lock 밖이고 CAS는 ledger tail만 검사한다(D:167). `[추정]` HEAD A 관측 후 HEAD B로 이동하되 ledger가 안 바뀌면 낡은 fact의 append는 성공한다. timeout·budget·retention의 clock 입력을 어떤 fact로 동결하는지도 없다. | “기록된 입력의 결정적 재생”으로 보장 범위를 제한한다. 관측 generation·대상 SHA·관측 종료·유효 범위와 clock fact를 저장하고, 완료 commit에는 대상 identity 최신성 조건을 둔다. live 관측 재실행을 replay와 혼동하지 않는다. |
| **high · I4 / §3, §5–§6** | attempt token으로 여러 fact를 제출하며 모든 명령은 멱등이다. | token은 attempt별 HMAC(D:110), `af record`마다 요구된다(D:186). 그러나 D:339는 token을 단일 사용으로 선언한다. **첫 command fact 뒤 나머지 fact를 어떻게 승인하는가?** 또한 `start`에는 request id가 없고 run ID는 새 UUIDv7이므로 동일 호출 재전송과 새 과제를 구별할 기준이 없다(D:107,177,181). | attempt capability와 일회성 record nonce를 분리한다. record에 안정 `command_id/event_id`를 두고 재전송을 deduplicate한다. `start`도 명시적 request identity를 갖거나 “모든 명령 멱등” 주장을 좁힌다. |
| **high · I5 / §5, §10, §12, §16–§17** | 닫힌 event 집합에서 상태·비용·완료를 재구성한다. | D:166의 타입 집합에는 뒤에서 사용하는 `worker.turn_started/turn_ended`, `evidence.integrity`, `cost.call`, `integration.conflict`, `ws.released`가 없다(D:216,223,263,267,388). L1의 핵심 `spec.criteria`와 Stop 차단 횟수의 저장 규칙도 없다(D:397–398). strict reader라면 거부하고 permissive reader라면 schema·replay 의미가 미정이다. | event schema를 실제 소비자 기준으로 완성한다. 각 fact의 writer·중복 identity·projection 규칙·지원 schema를 명시한다. Stop cap과 비용 계산도 process memory가 아니라 같은 재생 계약에 포함한다. |
| **high · I6 / §10–§11** | 설치본 validator는 `eval_status`를 검사하지만 평가 이력은 배포 밖에 둔다. | D:296은 `default/optional` 상태를 runtime 입력으로 요구하고 D:320은 유일한 상태 파일을 설치 자산 밖 `maintainer/.../skills.json`에 둔다. **설치본이 읽을 승인 상태가 없다.** 새 `compositions/`·`enabled.json`의 설치 위치·digest coverage도 없다(D:311). 기존 root 목록은 `skills`, `src/agent_flow` 등이며 top-level `compositions`는 없다(V1 `core/kit_digest.py:19–30`, `lib/installer-shared.mjs:630–638`). | maintainer 이력을 배포하지 말고, 검증된 배포용 승인 manifest를 생성해 설치·digest·bundle pin에 포함한다. `enabled.json`의 정본과 사용자 override 소유권을 정한다. Python/JS digest parity와 두 installer의 공통 자산 목록에 함께 연결한다. `maintainer/` 배포로 해결하면 원장 #230/#339와 충돌한다. |
| **high · I7 / §10, §15** | core 5단계는 생략 불가이고 기존 YAML을 1:1 변환한다. | D:278은 고정 core를 선언하지만 D:303의 V는 PLAN·INTEGRATE를 생략하며, 문장 자체는 PLAN 생략 불가라고 한다. 기존 `review`는 read-only explore→review→handoff다(`references/.../workflows/review.yaml:1–43`). 이를 고정 EXECUTE·INTEGRATE에 끼워 넣는 의미 보존 규칙이 없다. | 일반 core와 arm별 최소 contract를 분리하거나 생략 가능한 단계를 정식 schema로 만든다. 임의 phase graph의 호환 실행과 새 composition을 구별하고 read-only/local-handoff 의미를 보존한다. |
| **medium · I8 / §5, §12, §16** | audit는 삭제 불가이며 run은 기본 90일 뒤 GC한다. | 승인·abort·bundle pin은 같은 ledger에 있고 audit는 삭제 불가다(D:166,330). 그러나 종료 run archive·retention 삭제를 허용한다(D:170–171). archive 삭제까지 허용하면 audit도 삭제되고, 영구 보존이면 retention 약속이 달라진다. `false block`도 외부 판정이 아니라 차단 횟수·7일 재발로 정의돼 있다(D:329). | audit archive의 별도 보존·삭제 권한과 evidence 참조 수명을 정한다. 단순 차단 카운터는 `block_count`로 부르고 외부 정상성 판정과 대조한 경우만 `false_block`으로 집계한다. |

## 4. §18 대응표 감사

**누락된 것은 항목 수보다 계약의 축이다.** §18은 적용 범위를 worktree·hooks·approval 세 영역으로 한정하지만, 설계는 workflow·skill·installer·gate를 교체한다(D:406,369). 이 범위 선언으로 R10을 충족할 수는 없다.

- **workflow-pin #224/#237/#239 누락:** #180 행은 ambient git·손상 로그 처리만 요약한다(D:423). 원장이 명시한 #180→#224 역전, 원문 pin, 동일 snapshot의 cursor·approval 검증은 대응하지 않는다.
- **승인 #162/#216 누락:** #118/#291을 한 행으로 합쳐 verifier 의미, 최초 baseline, delta recorder, 표시 artifact·attempt 결속을 `approval.*`와 키 호환으로 축약했다(D:426). S2–S4는 서로 다른 계약이므로 별도 행이 필요하다.
- **review #28/#30/#206/#216/#232/#258/#344 누락:** “2+ 유지”는 숫자만 보존한다. per-angle artifact·성공 stderr·nonce·독립 입력·runner seal과 hard routing은 별도 계약이다. 특히 launcher만 재사용하겠다는 D:460으로 seal writer 이관을 대체할 수 없다.
- **gates #102/#130/#138/#193/#255 누락:** 재실행은 강화됐지만 RED-first, 전체 gate 범위, provenance와 CI-only 유예의 의미 보존이 없다.
- **skills/installer #109/#223/#273/#230/#339 누락:** local 규범, planned/actual scope, maintainer 비배포, 신규 registry의 설치·digest 경로를 다루지 않는다.
- **#87/#89의 “유지”는 과장:** D:411은 원래 복구 명령인 `worktree list/remove`를 생략하고 새 `reconcile`을 넣었다. 하위 CLI 복구 허용과 host shell 면제를 구분해야 한다. v1 guard도 두 층을 따로 검사한다(T `test_worktree_isolation.py:1973–2045`, `test_host_write_boundary.py:2314`).
- **#371/#372의 “동일 판정 함수”는 충분하지 않음:** 기존 함수는 정확한 설치 경로와 `agent-flow` 이름을 해석한다(V1 `host_write_boundary.py:799–825,2527–2539`). executable을 `af`로 바꾸는 순간 이름·launcher·root 선택 계약을 명시적으로 이관해야 한다.

반대로, 이전 리뷰의 **daemon/turn 수명, R 메뉴 변경, 최종 checkout 부재, verifier 명령 자기선택, handoff의 권한 상속** 지적은 각각 D:192,308,202,264,257에 반영됐다. 이를 그대로 재발견한 finding으로 세지 않았다. 남은 문제는 그 수정과 원장 전체의 연결이다.

## 5. 우선순위

### 반드시 고칠 것

1. **복구·binding·승인을 하나의 외부 계약으로 먼저 고정한다.** 정상 새 세션은 `status`로 자기 run에 결속하고, pause 재조회는 token을 소비하지 않으며, dirty leader에서도 canonical 자기 abort와 진단은 열린다는 것을 명세해야 한다. unbound·위장 launcher·foreign run·복합 shell 요청은 복구 특권을 얻지 않아야 한다. 근거: S1–S2.
2. **criterion과 evidence를 typed 계약으로 만든다.** 정상 named-test 성공, 실패/unknown 종료 코드, 다른 checkout 실행, 다른 symbol 파일의 value, 변경된 manual SPEC을 각각 다르게 판정해야 한다. 전체 test suite green을 모든 SPEC의 증명으로 간주해서는 안 된다. 근거: S3.
3. **구 run 보존과 실행 중 설치 완화를 분리한다.** 원문 pin·승인 bytes를 먼저 보존하고, runtime 선택·schema 호환을 정의하기 전에는 active install 차단을 풀지 않는다. rollback에서 `schema_ahead`가 나오면 “재개 가능”이 아니라 “증거를 보존한 안전한 차단”이다. 근거: S5–S6, I2.
4. **review seal·역할 투영·실패 처분을 이관한다.** 두 프로세스 성공만 아니라 결과 변조·누락 artifact·판독 불가 출력·한 reviewer의 request-changes·중단된 동료 결과를 다룬다. 근거: S7–S8.
5. **composition의 배포 입력을 닫는다.** `enabled.json` 위치, 승인 manifest, local skill 예외, 사용자 수정 보존, installer/digest parity가 결정돼야 실제 설치본을 구현할 수 있다. 근거: S10, I6–I7.

### L1의 최소 반증 가능한 차이

현재 V도 case verify와 독립 read-only review를 수행하고 차단 상한 뒤 통과한다(`/tmp/af468/arm/arm_compare.py:71–77,654–700`). L1은 여기에 committed-clean 재실행, 미커밋 거부, criteria 결속, cap 이후 완료 금지를 추가한다(D:397). **이 검사들은 전체 event-sourced ledger 없이도 구현할 수 있다.** 따라서 L1이 이겨도 ledger의 필요성을 곧바로 입증하지 못한다.

최소 비교는 **V / V+동일 강화 검사 / 동일 검사+지속 criterion ledger·render**다. 마지막 두 조건은 verifier·reviewer 수·cap 처분·모델·비용 계측을 같게 두고, 재진입 후 승인된 criterion·증거·pending 상태를 ledger에서 복구하는 차이만 남긴다. 정상 재진입은 같은 다음 결정을 내리고, 누락·변조·stale tree에서는 완료하지 않아야 한다. 실제 kill-resume은 D:400의 장애 주입 sub-arm으로 분리하고, chain의 새 과제와 동일시하지 않는다.

또한 L1의 V 상속 reviewer는 1명인데 제품 계약은 2+라고 적었다. L1도 2명으로 바꾸면 비용·품질 처치가 추가되고, 1명을 유지하면 제품과 같은 코드·정책이라는 주장에 명시적 예외가 필요하다(D:53,266,397).

### 명시적 기각 후보

- **#162:** 최초 SPEC 별도 승인 및 agent recorder 금지를 정말 원한다면 UX 변경으로 승인받는다.
- **#216/#368:** active install 허용은 기존 상호배제 계약의 변경으로 승인받는다.
- **#30/#216:** review verdict advisory는 성능 실험 후보일 수 있지만 “유지”라고 쓰지 않는다.
- **#255:** TDD를 완전히 optional로 만들려면 feature/bugfix RED-first 계약을 명시적으로 기각한다.

위 선택은 기술적으로 가능하지만, 승인 전에는 R10의 “회귀 금지”와 동시에 충족했다고 선언할 수 없다.

## 6. 미검증

- 읽기 전용 검토다. 저장소 수정·git 상태 변경·설치·빌드·테스트·native reviewer 호출·인증 API 호출은 하지 않았다. assertion 존재를 통과 증거로 사용하지 않았다.
- v2 controller·projection·bundle·composition 구현은 이번 입력에 없었다. `[추정]` 시나리오는 설계상 반례이며 실행 재현 결과가 아니다.
- headless hook 실행, SessionStart/PreCompact 재주입, Landlock 강제 범위, 고아 프로세스 회수, N=32 지연과 실제 비용은 확인하지 않았다. D:467–472도 이를 미검증으로 남긴다.
- `guards-index.md`의 줄 번호 일부는 실제 test 선언과 어긋난다. 예를 들어 RED-first guard는 index의 384가 아니라 제공된 test 파일의 386에 있었다. 본문은 실제 읽은 assertion 위치를 인용했다.
- §18 전체 worktree·cleanup·publication 계약의 완전 감사는 이 Slice S의 판정 범위가 아니다. 본 보고서의 누락 목록은 지정된 상태·승인·pin·gate·skill·review·installer 영역에서 확인한 목록이다.

[Some lines truncated to 768 chars. Use agent://V2StateSol:raw:13-13 to read line 13 whole; cut lines run to line 22, each read the same way]