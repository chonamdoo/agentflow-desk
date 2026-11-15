# orchestrate 모드: 리드가 분해하고 병렬 worker가 실행한다 (설계, 2026-11-11)

> **필요성 판정 (2026-11-12, 기존 데이터, 모델 0회): 현재 데이터로는 만들지 않는다.**
> 근거는 비공개 실험 저장소의 `need-analysis/`(사전 고정 METHOD → RESULTS → 성공·포기 기준 `CRITERIA-features.md`)이고, 요약은 #12 댓글(2026-11-12 05:50 UTC)이다.
> - 실패 run 118개(Stage C v2 · S5 · pilot · 3b) 중 유형에 맞는 다른 그래프가 결과를 바꿨을 실패: **0**
> - 정답 diff에서 코드 묶음이 2개 이상인 과제: **0 / 244**, 단축 상한 중앙값 **0**
> - 과제 유형 라벨(독립 코더 κ 0.894): 기능·혼합뿐, 버그·리팩터·탐색 **0**
> 이는 "필요 없다"가 아니라 "이 corpus로는 필요가 보이지 않는다"이다. 아래 진입 조건을 만족하는 과제 corpus가 생기면 같은 스크립트로 다시 계산하고, 넘을 때만 구현한다.
> - 병렬 fan-out과 같은 진입·성공 기준을 따른다(이 모드는 fan-out 위에 선다).

상태: **제안**(#12 T). 채택·라운드 상한·재배정 경로·조각별 라우팅·병합은 사용자 결정이다. 이 문서는 구현도 측정도 뜻하지 않는다. **이 기능이 필요한지는 비공개 저장소의 필요 분석(need-analysis)에서 따로 측정 중이며, 성공·포기 기준은 구현 전에 사전등록한다. 이 설계는 기능이 만들어진다고 가정하지 않는다.** 바탕은 `parallel-fanout.md`(`parallel@1`)이고, 그 문서의 사실 표·MAST 대조·fault injection을 그대로 물려받는다. 여기서는 달라지는 것만 적는다.

## 0. 질문과 판정 규칙
- 사용자 요구(2026-11-11 취지): pstack처럼 리드(오케스트레이터) 에이전트가 일을 나누어 병렬 worker에게 주고 결과를 모은다.
- 질문: 오케스트레이터 분해 + 병렬 실행이 같은 과제에서 단일 worker보다 S·거짓 완료율을 나쁘게 하지 않고 wall time을 줄이는가.
- 원칙: **오케스트레이터의 분해는 권고(plan)다.** 쓰기 범위 분리, worker 격리·상한, join·통합, 통합 tree의 verify는 제어기가 강제한다. 오케스트레이터는 worker를 완료로 표시하지 못한다.

### 동기 예 (사용자가 보여 준 다른 세션의 UI 과제)
```
리드가 화면 수정 작업을 화면별 묶음 4개로 나눴다:
  분석 화면 / 계정 화면 / 성능·키·LLM 화면 / 운영 화면  → 묶음마다 에이전트 1개, 병렬
시작 전에 두 가지를 고정했다:
  "공유 사이드바는 그대로 둔다"            → 공유 파일을 어느 묶음도 쓰지 않는다(동결)
  "공유 결정 표는 한 화면 안에만 둔다"      → 공유 산출물을 정확히 한 묶음에 배정
약점: 분리는 리드의 말로만 지켜졌고, 각 묶음의 완료는 그 에이전트의 "끝났다"였다.
```
- 화면별 묶음 = **서로소인 파일 집합**으로 묶기다. 병렬 조각이 충돌하는 곳은 공유 파일(레이아웃·사이드바·router·공유 컴포넌트·빌드 설정)이다.
- 이 예가 얼마나 자주 적용되는지는 필요 분석의 방법(과거 변경의 파일 겹침으로 독립 그룹 수를 센다)으로 잰다. 이 문서는 그 빈도를 가정하지 않는다.

### 규칙 S (제어기 검사): 공유 파일은 정확히 한 조각에 배정되거나 동결된다
- plan에 선택 필드 `frozen: [path|glob]`(run 수준, fan-out 동안 어느 조각도 쓰지 못하는 집합)를 둔다.
- plan validator: (1) 모든 조각 쌍의 `write_scope` 교집합 ∅(`parallel-fanout.md` §3.1 P2 보수 규칙 — 공유 경로도 똑같이 센다. 두 조각이 사이드바를 범위에 넣으면 `write_scope_overlap`). (2) 어느 조각의 `write_scope`도 `frozen`과 겹치지 않는다(`write_scope_frozen`).
- 실행: 가지 수거 때 `changed_paths ∩ frozen ≠ ∅`이면 `task.failed{write_scope}`(범위 밖과 같은 경로), 미게시.
- 예와의 차이: 예에서는 리드의 말과 각 에이전트의 "끝"이 전부였다. 여기서는 분리를 plan 단계에서 제어기가 거부하고, 실제 diff를 수거 때 다시 보고, worker는 완료를 선언하지 않으며(`exit(evidenced)`는 task verify에서 제어기가 계산), 통합 tree를 제어기가 verify한다.

## 1. 사실 (main `7d3ab7d`에서 확인)
`parallel-fanout.md` §1에 더해:

| 사실 | 위치 |
|---|---|
| 1단계 plan은 bound host 세션이 `af plan submit`으로 낸다. 스키마는 `additionalProperties: false`이고 task 상태·완료 필드가 없다 | `assets/schemas/plan-submit.schema.json`, `crates/af-cli/src/plan.rs` |
| plan 노드는 collector이고 `rounds_max: policy.max_plan_revs`(기본 2)다. `spec_check.unmet → plan`·`review.request-changes → plan`이 rework 라운드다 | 설계 §10.3, `graph.rs` `core_stage1` |
| 같은 내용의 재제출은 `plan.rejected{no_change}`, 누적 거부는 `max_plan_submissions`(기본 5) → `attempt_cap` | 설계 §10.1 `plan` 행 |
| `fan_out` 중첩은 금지다(V12) | 설계 §10.5 V12 |
| plan task에 `kind`·`test_first` 필드: `test_first`는 main 스키마에 있다. 설계 §4는 "`test_first` 요구 task는 `kind` 선언 필수"라 적었으나 `kind`는 스키마에 없다 | `plan-submit.schema.json`, `bugfix-evidence-graph.md` §1 |
| 설계는 `task-tdd@1`(work → test_first → verify → review → exit)을 task subgraph로 적어 두었다 | 설계 §10.3 |

## 2. 오케스트레이터가 정하는 것 vs 제어기가 강제하는 것

| 항목 | 오케스트레이터(권고·라우팅) | 제어기(증거·강제) |
|---|---|---|
| 탐색 | 코드를 읽고 무엇을 나눌지 판단 | `survey` 노드의 "보고서만" 규칙(코드 변경 0, `figure-out-graph.md` §3.1의 `findings` kind) |
| 분해 | plan rev: task·`write_scope`·`frozen`·criteria·(조각별 흐름) | 규칙 S, P1–P4, criteria 전부 배정 |
| 배정·실행 | — | managed worker 격리, `max_parallel`, spawn 순서 |
| 조각 완료 | 말할 수 없다(명령이 없다) | `exit(evidenced)`를 task verify에서 계산 |
| 재배정 | 다음 plan rev에 실패 조각을 다시 쪼갠다 | 라운드·attempt·fuel·예산 상한 |
| 통합·verify | — | 결정적 merge, 통합 tree verify, review 2, spec_check |
| 코드 작성 | **하지 않는다**(추천) | survey의 `code_changed` 거부, fan_out 중 int 이동은 `int_moved` |

오케스트레이터가 쓸 수 있는 입력은 `af plan submit`·survey 보고서 commit·§35 결정 답뿐이다. task 사실(`task.*`·`exit`·`integration.*`)을 쓰는 명령은 없다.

## 3. plain fan-out과 다른 점
- **분해 시점**: plain fan-out은 처음 plan 한 번이다. orchestrate는 `survey`(탐색, 보고서만) 뒤에 plan을 내고, 통합 결과를 본 뒤 다음 라운드 plan을 낸다(동적 분해).
- **라운드**: 라운드 = plan rev 하나 + 그 fan-out·통합·verify. 다음 라운드는 기존 rework 엣지(`verify_run.fail`·`review_run.request-changes`·`spec_check.unmet` → `plan`)로만 열린다. 새 rev의 조각 base는 int HEAD다. 앞 라운드에서 merge된 commit은 int 브랜치에 남는다.
- **재배정**: (a) 라운드 안: 조각의 retry(`max_attempts`)와 `integrate.conflict` retry(기존). (b) 라운드 사이: 상한에 닿은 조각을 다음 rev에서 다시 쪼갠다. 지금 kind 집합에서는 조각 상한 = run blocked(abort-only)라 (b)의 입구가 없다. 입구를 열려면 `fan_out`에 rework key `partial`(실패 조각 목록과 함께 → `plan`)을 더해야 한다. 이는 kind 변경이고 첫 단위에 넣지 않는다(§8 결정 3).
- **깊이**: 1. 조각 안에서 다시 오케스트레이트하지 않는다(`fan_out` 중첩 금지 V12, task scope는 `plan submit` 권한 없음).
- **상한과 graph_fuel**: 라운드 ≤ (1 + `max_plan_revs`) × (1 + `max_revisions` + `max_revision_acks`) — rework 엣지가 연 라운드와 수정(revision)이 연 라운드(`parallel-fanout.md` §10.3 결정 5; 2026-11-13 갱신, 이전 식은 수정 라운드를 세지 않았다). 라운드당 조각 ≤ `max_tasks`, 동시 ≤ `max_parallel`. worker spawn 총수 ≤ (1 + `max_plan_revs`) × (1 + `max_revisions` + `max_revision_acks`) × `max_tasks` × (1 + `max_attempts` + `review_rounds_max`)(conflict retry는 `max_attempts` 안; retry는 plan rev·task별, rework round는 인스턴스별, §10 O11). 기본값(2·3·2·2·3·3)에서 252. `max_node_invocations ≤ fuel_bound`(설계 §10.2 식; task 항 `× max_tasks`, plan collector 항이 rework 라운드를 덮고, revision 항은 수정 라운드의 task 인스턴스도 `× max_tasks`로 센다). 예산은 run allowance + 호출당 reservation(§16.3)이고 오케스트레이터(host 세션)의 비용은 host 관측(`kind=host`)으로 따로 남는다.
- **오케스트레이터는 코드를 쓰지 않는다(추천)**: 조정만 한다. 근거: 오케스트레이터가 int에 쓰면 통합 순서·범위 검사 밖의 변경이 생기고, 그 변경은 어느 조각의 `write_scope`에도 속하지 않는다. survey는 보고서만, fan-out 동안 int는 제어기 전용이다.

## 4. 그래프 (첫 단위)
```yaml
id: orchestrate
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  survey:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/orchestrate-survey.md,
               collector: true, rounds_max: policy.review_rounds_max}
  findings:   {kind: findings, phase: planned}
  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}
  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}
  integrate:  {kind: integrate, phase: integrating}
  verify_run: {kind: verify, phase: verifying, scope: run}
  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: survey}
  survey:     {exited: findings}
  findings:   {bound: plan, unbound: survey}
  plan:       {validated: fan_out}
  fan_out:    {joined: integrate}
  integrate:  {merged: verify_run, conflict: fan_out}     # retry
  verify_run: {green: review_run, fail: plan, error: '@blocked'}   # 다음 라운드
  review_run: {approve: spec_check, request-changes: plan}
  spec_check: {met: done, unmet: plan}
```
- `parallel@1`과의 차이: `survey`·`findings` 노드, `verify_run.fail → plan`(라운드 재분해). 조각 subgraph는 같다.
- survey 보고서(`.agent-flow/findings.md`)는 int에 commit되고 PR diff에 남는다(spec과 같은 run 산출물). 빼는 안은 §8 결정 5.

### 4.1 조각별 라우터 (이후 단위)
`work-type-router.md`의 "에이전트가 흐름을 고른다"를 조각 단위로 적용한다.
```yaml
  fan_out: {kind: fan_out, phase: executing,
            each: {by_flow: {feature: task-verify@1, bugfix: task-tdd@1, refactor: task-contract@1}}}
```
- plan task에 `flow: feature|bugfix|refactor`(닫힌 enum)를 둔다. `bugfix` 조각은 `test_first` 필드가 필수다(기존 규칙). 전개본에 세 변형이 모두 정적으로 들어가고(digest pin), 인스턴스 path에 변형이 붙는다. 데이터가 고르는 것은 인스턴스 수에 더해 **변형**이다. 설계 K1("실행 중 유일한 동적 형상은 인스턴스 수")의 확장이므로 사용자 결정이다.
- 안전 근거는 라우터 §4의 성질 P와 같다: 모든 변형 ⊇ `task-verify@1`, run 수준 `done` 전제 불변. 조각별 `figure-out`은 두지 않는다(조각은 코드를 낸다. 조사는 survey의 몫이다).

## 5. 실패 모드
| 모드 | 제어기 결과 | INV-9 |
|---|---|---|
| 나쁜 분해(겹침·공유 파일 중복 배정) | `plan.rejected{write_scope_overlap}` 또는 `{write_scope_frozen}`, spawn 0 | 재제출 → 소진 시 `attempt_cap` abort-only |
| worker가 범위·동결 집합 밖에 씀 | `task.failed{write_scope}`, 미게시, retry | 소진 시 `attempt_cap{task}` abort-only |
| 오케스트레이터가 같은 조각을 끝없이 재배정 | 같은 plan → `no_change` 거부 누적 → `attempt_cap`. 다른 plan을 계속 → 라운드 상한 → `plan_revs_exhausted`. 전체 → `graph_fuel`·`budget` | 전부 abort-only(상한 계열) |
| 오케스트레이터가 코드를 씀 | survey: `findings.unbound{code_changed}`. fan-out 중 int commit: `blocked(int_moved)` | rework / 재평가형 |
| 부분 완료(조각 하나 상한) | join 없음, run blocked(`resume_to` = 그 인스턴스). 첫 단위는 재배정 입구가 없다 | abort-only. generation·게시 ref 보존 |
| worker SIGKILL | `parallel-fanout.md` §3.7과 같다 | retry 또는 `managed_unknown` |
| 통합 tree red | `verify_run.fail → plan`(다음 라운드, 라운드 상한 소비) | 소진 시 `plan_revs_exhausted` abort-only |

## 6. MAST 대조 (오케스트레이터에 특유한 행만)
출처와 확인 방법은 `parallel-fanout.md` §5와 같다(Cemri 외, arXiv:2503.13657 v3, 부록 A). 나머지 모드는 그 표를 따른다.

| MAST 모드 | 이 설계에서 막는 것 | 등급 |
|---|---|---|
| FM-1.2 Disobey role specification(오케스트레이터가 worker 일을 함) | survey `code_changed`, fan-out 중 `int_moved` | 제어기 |
| FM-1.3 Step repetition(같은 조각 재배정) | `no_change` 거부, 라운드·fuel·예산 상한 | 제어기(상한까지는 허용) |
| FM-1.5 Unaware of termination conditions(오케스트레이터가 끝을 모름) | 끝은 `done` 고정 전제와 상한뿐 | 제어기 |
| FM-2.3 Task derailment(분해가 과제에서 벗어남) | criteria 전부 배정·spec_check | 제어기(배정 형식). 분해의 질은 **없음** |
| FM-2.4 Information withholding(survey 결과가 worker에 안 감) | survey 보고서를 조각 render에 넣는 것은 프롬프트다 | 프롬프트 |
| FM-3.1 Premature termination(오케스트레이터가 일부만 보고 끝냄) | join all, `done` 전제 | 제어기 |
| FM-3.3 Incorrect verification(리드가 worker의 "끝"을 믿음) | worker의 "끝"은 입력이 아니다. 통합 tree verify | 제어기 |

## 7. 모델 0회 검증 계획
`parallel-fanout.md` §6의 F1–F11을 모두 물려받고 다음을 더한다(fake provider·fixture host, 모델 호출 0).

| # | 주입·시나리오 | 기대 제어기 결과 | 깨는 변형 |
|---|---|---|---|
| O1 | 동기 예 축소판: 두 화면 조각 + `frozen: [src/layout/Sidebar.tsx]` | 두 조각 evidenced → 통합 → verify → done. 사이드바 blob 불변 | — |
| O2 | 두 조각이 모두 사이드바를 `write_scope`에 넣음 | `plan.rejected{write_scope_overlap}`, spawn 0 | 공유 경로를 겹침 검사에서 뺀다 |
| O3 | 조각 범위가 `frozen`과 겹침 | `plan.rejected{write_scope_frozen}` | frozen 검사 제거 |
| O4 | 조각 worker가 실행 중 사이드바를 씀(범위 밖·동결) | `task.failed{write_scope}`, 미게시 | 수거 검사에서 frozen 생략 |
| O5 | **재배정 루프**: 오케스트레이터 fixture가 같은 조각을 매 라운드 다시 낸다(같은 plan, 그리고 task_id만 바꾼 plan) | 같은 plan은 `no_change` → `attempt_cap`. 바꾼 plan은 라운드 상한 → `plan_revs_exhausted`. provider 실행 수 ≤ §3 식 | plan collector round 계산 제거, 또는 `no_change`가 제출 수를 소비하지 않음 |
| O6 | survey가 코드를 commit | `findings.unbound{code_changed}` → survey | `findings` probe의 범위 비교 생략 |
| O7 | 오케스트레이터가 worker 완료를 주장(handoff에 "t2 done") | Decision 불변. t2는 task verify 전 `exit` 0 | handoff 문구를 exit 입력으로 읽는다 |
| O8 | 통합 tree red | `verify_run.fail → plan`(라운드 +1) | fail이 rework round를 소비하지 않음 |

## 8. 측정 계획 (사전등록은 비공개 저장소에, 실행은 승인 뒤)
- 필요 분석이 먼저다: 과거 변경의 파일 겹침으로 독립 그룹 수를 세어, 공유 파일을 한 조각에 배정·동결하면 몇 그룹으로 나뉘는지 본다. 사전등록한 기준 아래면 구현하지 않는다.
- 비교: orchestrate(`orchestrate@1`) vs **단일 worker**(managed 단일 task run, 같은 빌더·리뷰어·예산). 같은 과제.
- 주 지표: S 통과율, 거짓 완료율, 과제당 비용(오케스트레이터 host 비용 포함, 결측은 null), wall time. 보조: 라운드 수, `write_scope_overlap`·`write_scope_frozen` 거부 수, 가지 범위 위반 수, 통합 tree red 수, 상한 분포.
- 판정 숫자·표본 수는 사전등록에 적는다. 이 문서는 숫자를 정하지 않는다.
- **모델 리드로 측정 단계에 올리기 전에 정할 것 (2026-11-14, 고장 주입 F3, 미결)**: 다른 진행 가능한 단계(join의 `joined`, 가지의 work·verify 단계 act(Verify·재시도 예약 등, `instance()`는 AgentStep·Verify·Exit만 처리한다), 새 spawn) 없이 실행 중인 가지만 기다릴 때(`next.rs` `fan_out_step`의 우선순위: 가지 block → joined → act → spawn → `unknown_unresolved`) 리드는 `blocked/unknown_unresolved`와 `recovery{abort_only, exits: [abort]}`를 받는다(abort_only는 stop receipt가 없는 가지, 또는 취소된 미해결 generation(quiescent receipt가 있어도, `recovery.rs` `managed_unknown`의 `cancelled` 항)이 있을 때다. 취소 없이 quiescent 정지 뒤 미해결인 가지만 남으면 출구가 `[continue]`다. 또 run 수준 `provider_unavailable`(`next.rs` 657행 이하의 slot 검사)는 `fan_out_step`보다 앞서므로 provider 오류가 열려 있으면 이 상태 대신 그것이 먼저 나온다. §10.2·parallel-fanout §3.7의 설계 동작: 원장만으로는 살아 있는 worker와 죽은 supervisor를 구별하지 못하고, stop receipt 없는 generation은 Unknown이다). 모델 리드가 이 상태에서 진행 중인 run을 abort할 수 있다. 측정 전에 (a) 리드 render 안내문("가지 실행 중에는 abort하지 말고 `continue`로 기다린다", `RENDER_FORMAT` 증가) 또는 (b) 새 `wait.on`(실행 중 가지만 남은 fan_out의 Decision을 `wait`로) 중 하나를 정한다. 지금은 코드·render 변경이 없다. 영향 범위: (a)는 render 바이트·golden render·`af render` 재구성, (b)는 `WAIT_ON`(`af-core` `decision.rs`)·그 소비처 `af-boundary/src/lib.rs`(`wait_states_json`, `af boundary --dump-constants`)·설계 §6의 `wait.on` 열거·recovery 매트릭스(§35; `tests/recovery/recovery_matrix.py`와 `tests/recovery/test_recovery_matrix.py`가 설계 열거 = 바이너리 `wait_states`를 단언한다)·`test_parallel.py` `test_f2b_…`·`test_fanout_revision.py`(blocked/unknown_unresolved 단언)·`test_orchestrate.py:643` 주석·fan_out 원장 replay 단위 시험이다.
- **알려진 결함 두 개 (2026-11-14, F2 검토, 미수정 — 근본 수정은 별도 과제)**:
  - (a) **시간 초과 뒤 exit 0의 worker**: 시간 제한이 지나 감독자가 SIGTERM을 보냈고 worker가 이를 처리해 exit 0으로 끝나면 `managed.rs`는 `worker.exited{cause: completed}`와 `task.failed{cause: timeout}`을 함께 남긴다(`worker_exit_cause`는 `timed_out`을 보지 않고, 같은 `launch`에서 계산한 `af_host::collect` 결과 `observed.exited.cause`(G-P3 분류)도 쓰지 않는다). `completed`는 성공 관측이라 같은 slot·attempt의 provider 오류 카운터를 초기화한다(`next.rs` `succeed`). 영향은 fan_out 그래프의 Decision 차이다: 초기화가 Decision을 바꾸는 것은 같은 attempt에 worker `provider.error`가 열려 있을 때뿐이다. ① provider 오류가 없으면 카운터가 비어 있어 `completed`의 초기화는 아무것도 바꾸지 않고, `task.failed{timeout}`으로 가지가 닫혀 재시도한다. ② provider 오류가 같은 attempt에 있어도(해결된 (b) 이후) 시간 제한·signal이 provider 오류보다 먼저 판정되어 `task.failed{timeout}`으로 가지가 닫히고, 그 가지 슬롯은 run 수준 provider 검사에 들어가지 않는다(이전에는 `collect_branch`가 먼저 Unknown을 돌려 `Running` 또는 run 전체 `provider_unavailable`이 되었다). 단일 managed 경로는 `unknown_unresolved`가 카운터 검사보다 앞서 Decision이 같다. 이를 되돌려 `completed`를 막으면(`exit 0 && !timed_out`) 아래 (b)가 run 전체 차단으로 커지던 때문에 0282280에서 시도 후 철회했으나, (b)가 해결된 지금은 이 제약이 없다.
  - (b) **가지 worker의 provider 오류** — **해결됨(안 1, 2026-11-14, parallel-fanout §10.5)**: `collect_branch`는 정지 증명 → signal·timeout(`stop_cause`) → worker `provider.error` → 0 아닌 종료(`crash`) → handoff 순으로 판정한다. 소비 범주(G-P1: `context_limit`·`max_output_tokens`·`invalid_output`)는 `task.failed{cause}`로 닫혀 그 가지가 재시도하고(`max_attempts`에 센다), 비소비 범주는 `task.unknown{reason: provider_error}`로 그 generation만 닫혀 `blocked(unknown_unresolved)`·abort-only다(attempt 비소비, 새 generation 없음; worker의 자동 provider 재시도는 단·가지 공통의 별도 설계다). fold의 run 수준 `provider_unavailable`은 fan_out 그래프의 worker·task 슬롯을 세지 않으므로 거짓 `[continue]`가 없다. `api_retry`와 어댑터가 추정한 `response_incomplete`(`observed_from: exit_code`)는 공급자 보고가 아니라 판정에서 뺀다(exit 0이면 handoff로, 0 아닌 종료면 `task.failed{crash}`). 남았던 틈(stop receipt 뒤·오류 기록 앞의 supervisor 사망 → 거짓 후보)은 종료 기록 순서를 `provider.error`* → `cost.call` → `worker.exited` → `managed.stopped`로 바꿔 해결했다(2026-11-15, `managed-stop-order.md` A′).

## 9. 가장 작은 첫 단위와 사용자 결정
첫 단위: `parallel-fanout.md` §8 첫 단위 위에 `survey`·`findings` 노드, `frozen` 필드와 규칙 S, `verify_run.fail → plan`, 라운드 ≤ 1 + `max_plan_revs`(기본 2이면 3). 조각별 라우터·`partial` 재배정·`depends_on`은 없다. guard는 §7 O1–O8 + 물려받은 F1–F11.

사용자 결정:
1. 채택 여부(필요 분석 뒤). 별도 그래프(`orchestrate@1`)로 둘지, `parallel@1`에 survey를 붙일지.
2. 오케스트레이터 코드 작성 금지(추천) 확정.
3. 라운드 사이 재배정 입구(`fan_out.partial` rework key) 도입 시점.
4. 조각별 라우터(§4.1)와 K1 확장 승인.
5. survey 보고서를 PR diff에 남길지(spec과 같은 취급) 뺄지.
6. `frozen`을 plan 필드로 둘지, 팀 선언(`team.yaml`)의 고정 공유 경로 목록으로도 받을지.

## 10. 첫 단위 구현 기록 (2026-11-12, 후보·opt-in)
§9는 문서 추천대로 정했다(별도 그래프 `orchestrate@1`·opt-in, 오케스트레이터 코드 작성 금지, `fan_out.partial` 재배정 입구 없음, 조각별 라우터 없음, survey 보고서는 spec처럼 PR diff에 남김, `frozen`은 plan 필드만이고 `team.yaml`에서 읽지 않음). 바탕은 `parallel-fanout.md` §10의 `parallel@1` 구현이고 그 코드를 그대로 쓴다. 구현이 §0–§5·§7과 다르거나 §0–§5·§7이 정하지 않은 점은 다음이다.
- **opt-in**: 자산은 `assets/compositions/opt-in/orchestrate/1.yaml`·`prompts/orchestrate-survey.md`·`prompts/task.md`다(`task-verify@1`의 `prompt_ref`는 그래프 자산 폴더 기준이라 조각 프롬프트를 이 폴더에도 둔다. survey 보고서를 먼저 읽으라는 줄이 더해졌다). kit 목록·`routing.yaml`(바이트 불변)에 없고 `af start --managed --composition orchestrate@1`로만 시작한다(`--managed` 없으면 `managed_required`). V12는 전개본이 내장 `orchestrate@1`과 같을 때만 `parallel@1`의 허용(`fan_out`·`integrate`·`exit`·task scope·전개)에 `findings`를 더한다.
- **survey는 오케스트레이터 host 세션의 일**: run은 `--managed`지만 fan_out이 있는 그래프의 managed worker는 조각뿐이다. run scope `agent_step`(survey)은 host 세션 attempt(`_run`)로 render되고, `findings.unbound → survey` rework은 `_run`의 attempt를 회전한다(owner carry·host `cost.call`, managed allocation 0).
- **세션 attempt = 세션 task의 최신 attempt**: 세션 task는 run의 첫 `attempt.reserved`(start가 예약)의 task다(fan_out 그래프는 `_run`). bind hook의 비교(`hook.rs` bind, 단위 brief O9), owner render·이미 받은 render·아직 받지 않은 render, `continue` render의 token 검사, `status_json.task`·live 블록·take-over·명령 요청 참조, int ws handoff의 귀속, host render의 `render.emitted` task, render의 "Run state" attempt, `af render` 재구성이 이 규칙을 쓴다. 조각의 예약은 세션 attempt가 아니고, 같은 번호의 조각 attempt render는 세션 render가 아니다(attempt 번호와 task를 함께 본다). fan_out 없는 그래프는 모든 attempt가 한 task라 그대로다.
- **managed int tree의 runtime record**: managed run의 int tree 관측(`clean`)도 untracked runtime record(`.agent-flow-scratch/` 등)를 변경으로 세지 않는다(host 관측 `verify::dirty`와 같은 규칙). 오케스트레이터의 handoff·hook spool이 int ws에 남기 때문이다.
- **`frozen`·규칙 S**: plan 최상위 `frozen: [path|glob]`(0–64개, 각 1–512자, 경로 검사는 `write_scope`와 같아 위반은 `write_scope`)은 `orchestrate@1`에서만 키다(다른 그래프는 이전처럼 unknown key → `schema_invalid`). 규칙 S (2)는 P2와 같은 보수 규칙(리터럴 접두)으로 판정하고 P2 겹침 검사 뒤에 `plan.rejected{write_scope_frozen}`이다(새 사유). `frozen`은 ledger 필드가 아니라 각 task `def_digest`에 들어간다(있을 때만, 다른 digest 불변): frozen만 바꾼 plan은 `no_change`가 아니다. 수거는 digest로 확인한 plan 본문의 `frozen`을 다시 보고 `task.failed{write_scope}`이며 수거 보고가 frozen에 든 경로 수를 적는다. validator가 frozen과 겹치는 범위를 모두 거부하므로 수거 검사는 이중 방어이고, e2e에서는 그 보고 문구로만 관측된다(같은 경로가 범위 검사로도 실패한다). 단위 시험이 그 검사를 직접 본다.
- **라운드 상한**: `verify_run.fail → plan`(rework, collector `plan`)이 `max_plan_revs`를 넘으면 `plan_revs_exhausted`다(§5 표대로; from kind `verify`의 일반 규칙이면 `rework_cap`). `review_run.request-changes`·`spec_check.unmet`은 기존 규칙(`review_cap`·`plan_revs_exhausted`)이고 셋이 같은 plan collector round를 쓴다.
- **plan은 plan 노드에서만**: `orchestrate@1`에서 `af plan submit`은 plan 노드가 활성일 때만 받는다. 다른 노드에서는 revision이 아니라 기존 거부("not at its plan node", 기록 0)다. 근거: 라운드는 rework 엣지로만 열린다(§3). survey 중 revision은 `stale(plan)`으로 findings 검사를 건너뛰고, fan-out 중 revision은 앞 generation이 아직 돌 수 있는 동안 같은 task id의 새 attempt를 예약한다(INV-4). `parallel@1`은 바꾸지 않았다.
- **O10(오래된 plan)**: 다음 라운드 조각의 base는 spawn 시점의 int HEAD(앞 라운드의 마지막 `integration.merged`)다(`parallel@1` 규칙 그대로). plan JSON에는 base가 없어 plan이 대고 낸 상태는 `spec_rev`와 제출 시점뿐이다: fan-out 중 제출은 위 거부, 다음 라운드에 앞 plan 그대로는 `no_change`(§10.1 plan 행), 다른 spec rev는 `stale_spec_rev`다. P2 (a)의 tracked 경로는 제출 시점 int HEAD다.
- **§3 상한(O11)**: 실제 최대 worker spawn은 라운드 × 조각 × (1 + `max_attempts` + `review_rounds_max`)다(retry는 plan rev·task별, rework round는 인스턴스별, 통합 충돌 retry는 `max_attempts` 안). §3 식(곱)보다 작다. 기본값에서 42 ≤ 96.
- **오케스트레이터의 코드**: survey 중 commit은 `findings.unbound{code_changed}`, fan-out 중과 라운드 사이(다음 plan 노드)의 int commit은 다음 `fan_out`에서 `blocked(int_moved)`다(int 기록 체인의 base는 첫 fan_out 전 마지막 tree, 이후 `integration.merged`).
- **명령**: 오케스트레이터 세션이 실행할 수 있는 모든 `af` 동사(설치·새 run·host hook 제외)는 `task.*`·`integration.*`·`fan_out.*`·exit 진입·조각 attempt를 쓰지 못한다(guard가 사용법 줄의 동사 전부를 시도한다).

### 10.1 검증 기록 (2026-11-12, 로컬, 모델 0회)
- guard: `tests/test_orchestrate.py` 18개(F11·O1–O11, F6·F10의 orchestrate 의미, 명령 guard)는 base(`06ce5dd`)에서 모두 실패했다(F11은 V12 — `findings`·`fan_out`·`integrate`·`each`, 나머지는 `unknown_composition`). 구현 뒤 모두 통과. guard 수정은 구현 commit과 그 뒤 commit에 적었다(하네스: survey handoff는 plan rev를 묶지 않는다, `edge.taken`에는 `from_path`가 없다, O3의 옆 새 파일은 P2 리터럴 접두 규칙상 겹침이 아니라 받아들여지는 경우로 옮겼다, O8의 allocation은 launch 뒤에 읽는다; 강화: O9에 조각 retry와 세션의 직접 `continue` bind를 더했다).
- 깨는 변형(각각 적용·재빌드·guard 실행·복원): O2 같은 경로를 겹침 검사에서 뺌 → O2 실패(plan validated); O3 frozen 검사 제거 → O3 세 경우 실패; O4 수거가 frozen을 읽지 않음 → O4 실패(보고에 frozen 없음), 수거 판정에서 frozen 절 제거 → 단위 시험 실패; O5 `no_change`가 제출 수를 소비하지 않음 → O5(같은 plan) 실패(attempt_cap 아님); O5 plan collector round 상한 미적용 → O5(task_id만 바꾼 plan)·O11 실패(4번째 라운드); O6 findings 범위 비교 생략 → O6 실패(bound); O7 handoff의 "<task> done"을 exit 입력으로 읽음 → O7 실패(t2 `task.evidenced`), int ws handoff를 run 전체 최신 예약에 귀속 → O7 실패(handoff가 t2의 것); O8 `verify_run.fail`이 round를 소비하지 않음 → O8 실패(round 없음)·O5 실패; O9 `hook.rs` bind가 run 전체 최신 attempt와 비교 → O9 실패(세션이 a1 attempt 2에 결속), owner render가 run 전체 최신 예약을 씀 → O9 실패(조각 a1의 render·token이 세션에 넘어감); O10 plan 노드 밖 제출을 revision으로 받음 → O10 실패; 명령의 세션 attempt가 run 전체 최신 예약 → 명령 guard 실패(`continue --command` takeover가 t2 attempt 2 예약).
- pytest 전체(파일 하나씩, 1회): base 집합(`06ce5dd`, 통과 2234·실패 3·skip 2행)에 `test_orchestrate.py` 18개(통과)가 더해진 것과 정확히 같다(통과 2252). 실패 3개는 base와 같은 환경 사유(`test_dev_config` 2, `test_unix_socket_by_pathname_is_not_mediated`). golden render 파일 불변, `routing.yaml` sha256 불변.
- 미검증: 사람이 확인한 spec revision(`stale(spec)`)이 fan-out 중에 일어날 때(앞 generation이 돌 수 있는 동안 revision 엣지가 먼저 처리된다 — `parallel@1`에서 물려받은 경로)와 그것이 여는 추가 라운드(§3 상한 밖, `max_revisions` + acks), `parallel@1`의 fan-out 중 plan revision(같은 위험, 바꾸지 않음), host 세션의 compaction 뒤 `session-render` 재주입(fan-out 그래프에서 시험하지 않음), 실제 모델 host 세션.

### 10.2 fan-out 중 revision (2026-11-12, 로컬, 모델 0회)
`parallel-fanout.md` §10.2와 같은 guard 파일(`tests/test_fanout_revision.py`)의 R3이 이 그래프를 본다. 조각 t1의 첫 generation을 실행 중으로 붙잡고, 오케스트레이터 세션이 할 수 있는 걸음마다 INV-4와 §3 상한을 단언한다.
- **plan revision**: §10의 "plan은 plan 노드에서만"이 막는다. R3에서도 survey 재진입 뒤의 제출은 rc 2·기록 0이다.
- **R3 확인된 spec revision**: base(`9b8a746`)에서 INV-4 위험은 생기지 않았다. revision(`stale(spec)` → spec rev 2 → survey)이 survey로 재진입하는데, run scope `agent_step`은 다른 invocation의 `managed.allocated`가 하나라도 있으면 `blocked(unknown_unresolved)`다(`next.rs` `agent_step`의 첫 검사, managed 첫 단위의 규칙). 그래서 run은 findings·plan·fan_out에 닿지 않는다. R3은 지킴이로 남기고 이 경로의 코드는 바꾸지 않았다. `parallel@1`을 위해 넣은 회전 연기(parallel-fanout §10.2)는 같은 fan_out 코드라 이 그래프에도 걸리지만, 이 경로는 거기에 닿지 않는다.
- **찾았고 바꾸지 않은 것 — INV-9 틈**: 그 revision 뒤 run은 survey에서 `blocked(unknown_unresolved)`로 남는다. 옛 generation이 도는 동안에는 `managed_unknown`(abort-only)이다. 멈춘 뒤에는 fan-out용 `managed_unknown`이 그 generation을 Unknown으로 보지 않아(quiescent stop) `resume_closed`(출구 `continue`)로 분류되지만, `continue`는 전진하지 않는다(base에서 관측: 연속 세 번 같은 결정, 기록 0). 단일 managed 경로의 `exhausted` 항(다른 invocation의 allocation + 활성 `agent_step` → Unknown)이 fan-out 분기에는 없다. 선택지: (a) fan-out 그래프의 run scope `agent_step`(오케스트레이터의 survey, host 세션 `_run`)에는 이 allocation 검사를 걸지 않는다. 조각 예약은 회전 연기가 지킨다. 그러면 R3은 `parallel@1` R2와 같은 길(그리고 spec artifact의 `int_moved` 문제)로 간다; (b) 이 상태를 abort-only로 분류한다(`managed_unknown`의 fan-out 분기에 같은 항). 정직하지만 확인된 revision이 run을 끝낸다; (c) 첫 fan_out 뒤의 `spec confirm`을 거부한다. 셋 다 R11과 이 문서가 정하지 않은 결정이다.
- spec artifact의 `int_moved`(첫 fan_out 뒤의 spec 편집은 다음 fan_out에서 언제나 `int_moved`)와 §3 상한 밖의 revision 라운드는 `parallel-fanout.md` §10.2와 같다. 이 그래프에서는 위 survey 틈이 먼저 걸린다.

### 10.3 fan-out run 도중 spec revision (2026-11-13)
- 관측, 결정, 전이 표는 `parallel-fanout.md` §10.3에 있다.
- orchestrate에 특유한 관측은 F1이다. 수정 뒤 survey의 할당 검사가 옛 라운드의 정지한 slice에 영구히 막힌다. 그런데 recovery는 그 상태를 `resume_closed`로 분류하므로 INV-9에 어긋난다.
- 기대 결과: survey의 할당 검사는 stop receipt가 없는 generation에만 막힌다. revision은 survey → findings → plan rev로 이어진다.
- 구현 기록은 `parallel-fanout.md` §10.4다. orchestrate에 특유한 것: survey의 할당 검사(F1), 첫 fan_out 뒤 survey 보고서 commit의 판정 기준(int head)과 int 사슬 편입, 수정 뒤 옛 조각을 survey에서 기다리는 것(취소 없음).
