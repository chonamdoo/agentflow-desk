# 병렬 실행: plan task의 fan-out/join (설계, 2026-11-11)

> **필요성 판정 (2026-11-12, 기존 데이터, 모델 0회): 현재 데이터로는 만들지 않는다.**
> 근거는 비공개 실험 저장소의 `need-analysis/`(사전 고정 METHOD → RESULTS → 성공·포기 기준 `CRITERIA-features.md`)이고, 요약은 #12 댓글(2026-11-12 05:50 UTC)이다.
> - 실패 run 118개(Stage C v2 · S5 · pilot · 3b) 중 유형에 맞는 다른 그래프가 결과를 바꿨을 실패: **0**
> - 정답 diff에서 코드 묶음이 2개 이상인 과제: **0 / 244**, 단축 상한 중앙값 **0**
> - 과제 유형 라벨(독립 코더 κ 0.894): 기능·혼합뿐, 버그·리팩터·탐색 **0**
> 이는 "필요 없다"가 아니라 "이 corpus로는 필요가 보이지 않는다"이다. 아래 진입 조건을 만족하는 과제 corpus가 생기면 같은 스크립트로 다시 계산하고, 넘을 때만 구현한다.
> - 진입 조건: 코드 묶음 ≥ 2인 과제 ≥ 30% ∧ 모델 0회 단축 상한 중앙값 ≥ 25%. 성공 기준(짝 비교): S 차이 Newcombe 하한 ≥ −0.10, 거짓 완료 차이 상한 ≤ +0.10, 벽시계 단축 중앙값 ≥ 20%. 모델 0회 장애 주입 guard(작업자 강제 종료 → join `@blocked`, 범위 겹침 → 시작 거부, 합치는 순서 바꿔도 tree 해시 동일 또는 충돌 시 `@blocked`)는 측정 전에 모두 통과해야 한다.

상태: **제안**(#12 T). 채택·첫 단위 범위·verify 실패 경로·예산 분배·병합은 사용자 결정이다. 이 문서는 구현도 측정도 뜻하지 않는다. **이 기능이 필요한지는 비공개 저장소의 필요 분석(need-analysis)에서 따로 측정 중이며, 성공·포기 기준은 구현 전에 사전등록한다. 이 설계는 기능이 만들어진다고 가정하지 않는다.** 오케스트레이터가 분해·재배정하는 모드는 형제 문서 `orchestrate-mode.md`다.

## 0. 질문과 판정 규칙
- 사용자 요구(2026-11-11 취지): 독립적인 plan task를 병렬로 실행한다. 설계 §0.1 R4("병렬 분해 여부는 에이전트가 판단. 각 작업은 별도 공간, 메인은 merge 전까지 무영향, 1..N")의 3단계 구현이다.
- 질문: 병렬 실행이 같은 과제에서 S 통과율·거짓 완료율을 나빠지게 하지 않고 wall time을 줄이는가. 비용은 얼마나 늘어나는가.
- 원칙: 분해(plan)는 에이전트의 진술이고 라우팅이다. 병렬로 돌려도 되는지(쓰기 범위 분리), 각 가지의 결과, join, 통합, 통합 tree의 verify는 **제어기가** 확인한다. 어떤 에이전트도 task를 완료로 표시하지 못한다.
- 근거로 인정하는 것은 `bugfix-evidence-graph.md` §0과 같다.

## 1. 사실 (main `7d3ab7d`에서 확인)

| 사실 | 위치 |
|---|---|
| `fan_out`·`integrate` kind는 enum에 있다. 단계는 **3**이다. emits: `fan_out` forward `joined`, `integrate` forward `merged`·retry `conflict`. requires: `fan_out` ← `plan.validated`, `integrate` ← `fan_out.joined`. 둘 다 HEAD를 움직이는 kind다(V09′) | `crates/af-core/src/graph.rs` 48–64·100–140·156–175·177–210행 |
| V12가 1단계 bundle에서 단계 > 1 kind와 `scope: task`를 capability 오류로 거부한다. `agent_step.workspace`는 `integration`만 허용한다 | `graph.rs` 1125–1156행 |
| `fan_out`의 `each`(task subgraph) 파라미터를 받는 곳이 없다. `kind_params`는 `max_tasks`·`workspace`·`prompt_ref`·`skills`·`min_approvals`·`disposition`뿐이라 `each`는 V01 오류다 | `graph.rs` `kind_params`(384행) |
| `subgraph`·`exit` kind는 **5단계**다. 설계의 3단계 `core-v2@1`은 `fan_out.each: {subgraph: task-core@1}`(exits `[evidenced]`)을 쓴다. 3단계에 task subgraph 전개가 필요한데 kind 단계표와 맞지 않는다 | `graph.rs` 167행, 설계 §10.3 `core-v2@1` |
| 해석기는 `fan_out`·`integrate`에 핸들러가 없다(`wait{no_handler}`) | `crates/af-core/src/next.rs` 1052행 |
| managed CLI는 run당 task 1·generation 1·child 1이다. 다른 invocation의 `managed.allocated`가 있으면 `agent_step`이 `unknown_unresolved`로 막는다 | `crates/af-cli/src/managed.rs` 머리말, `next.rs` 1309–1315행, 설계 §7.1a |
| managed 통합은 task ref 게시 + expected int HEAD CAS 뒤 **FF**만 한다. 제어기 merge(`--no-ff`)는 구현이 없다 | 설계 §7.1a "Managed CLI 첫 단위", `crates/af-git/src/task.rs`, `grep 'no-ff' crates` = 0건 |
| plan validator는 `max_tasks`·`write_scope` 경로 형식(절대·탈출 거부)만 본다. task 쌍의 `write_scope` 교집합 검사(설계 V35 (i) `write_scope_overlap`)는 구현이 없다 | `crates/af-cli/src/plan.rs` 15–16·484–575행 |
| `write_scope_violation`은 1단계에서 **기록만** 한다(`enforcement: none`, kit 규칙 warn). 검사 대상은 모든 task `write_scope`의 합집합이다 | `crates/af-evidence/src/write_scope.rs` 1–5행, `next.rs` 1831행, `crates/af-core/src/render.rs` 159행 |
| `policy.max_parallel`(설계 §7.3 기본 8)은 코드에 없다 | `grep max_parallel crates` = 0건 |
| 설계는 join을 **all**만 둔다(quorum·any 기각). 인스턴스 blocked는 run blocked로 전파되고, 다른 인스턴스의 running worker는 죽이지 않고 새 spawn만 멈춘다. `integrate.conflict → fan_out`은 retry(충돌 task만 gen+1·base=int HEAD·attempt+1) | 설계 composition-graph §7.2, 설계 §7.4 |
| 통합 verify는 캐시를 쓰지 않는다(새 sha에서 profile gates 전부) | 설계 §7.4·§9 |
| 예산 admission은 run lock 안의 durable 선예약이라 동시 launch가 같은 잔액을 두 번 쓰지 못한다 | 설계 §16.3 |

## 2. 증거 vs 라우팅

| 단계 | 증거(제어기 확인) | 라우팅(에이전트·지시) | 이번 범위 |
|---|---|---|---|
| 분해 | 없음(분해가 좋은지는 판정 불가) | 에이전트가 plan에 task·`write_scope`·criteria를 적는다 | 예(라우팅) |
| 병렬 가능 | plan validator: task 쌍 `write_scope` 교집합 ∅(보수 규칙 §3.1), wildcard 없음, task 수 ≤ `max_tasks` | — | **예** |
| 가지 격리 | managed generation별 독립 저장소·Landlock(§7.1a) | — | 예(기존 기반) |
| 가지 범위 | 수거 시 base..candidate `changed_paths` ⊆ 그 task의 `write_scope` | "자기 범위 밖을 바꾸지 마라" | **예** |
| 가지 결과 | task scope verify receipt(그 가지 sha) | — | **예** |
| 완료 표시 | `exit(evidenced)`는 제어기가 task verify green에서 계산 | 에이전트의 handoff·"끝났다"는 입력이 아니다 | 예 |
| join | 모든 인스턴스 `exit(evidenced)` → `fan_out.joined` | — | **예** |
| 통합 | 제어기 merge(결정적 순서), CAS, 충돌은 `integration.conflict` | — | **예** |
| 통합 결과 | run scope verify(int HEAD, 캐시 없음)·integrity·review 2·spec_check | — | 예(기존 노드) |

## 3. 설계

### 3.1 병렬 전제조건 (plan validator, `fan_out`이 있는 그래프만)
- **P1** task 수 ≤ 노드 `max_tasks`(첫 단위 2).
- **P2 쓰기 범위 분리(V35 (i) 구현)**: `depends_on` 관계가 없는 모든 task 쌍에서 겹침이 없어야 한다. 글롭 교집합은 일반적으로 정확히 판정할 수 없으므로 **보수 규칙**을 쓴다. 겹침 = (a) base sha의 tracked 경로 중 두 패턴에 모두 맞는 것이 있다, 또는 (b) 두 패턴의 리터럴 접두(첫 글롭 문자 앞까지의 디렉터리)가 같거나 한쪽이 다른 쪽의 접두다. (b)는 base에 없는 새 파일의 충돌을 막는다. 거짓 양성(실제로는 안 겹치는데 거부)은 허용한다. 거부: `plan.rejected{write_scope_overlap, pair: [t1, t2]}`.
- **P2′ 공유 파일**: 레이아웃·router·공유 컴포넌트·빌드 설정 같은 공유 경로도 P2에서 똑같이 센다. 공유 파일은 정확히 한 task에 배정되거나 plan의 `frozen[]`에 들어가 어느 task도 쓰지 못한다(규칙 S, `orchestrate-mode.md` §0).
- **P3** `write_scope`에 `**`·`**/*`(전체)가 있으면 병렬 plan에서 거부한다(`write_scope_wildcard`). 1단계의 배너 규칙(`is_wildcard`)을 거부로 올린다.
- **P4** 첫 단위는 `depends_on`을 받지 않는다(`depends_on_unsupported`). 의존 task는 중간 통합이 필요하다(앞 task 결과가 뒤 task base에 있어야 한다). 순차 작업은 `core-stage1@1`로 한다. 이후 단위에서 위상 순 실행 + 단계별 통합을 연다.
- 입력은 plan JSON과 base sha의 tracked 경로 목록뿐이다(INV-1). "독립적인가" 같은 산문 판단은 넣지 않는다.

### 3.2 가지 실행과 격리
- 가지마다 managed worker 하나: generation별 독립 Git 저장소(base = run 시작의 int HEAD), 사적 HEAD·index·objects, Landlock 쓰기 경계, 깨끗한 HOME(설계 §7.1a, `managed-task-git.md`). leader·int·다른 가지 저장소에 쓰기 권한이 없다.
- 동시 실행 수 ≤ `policy.max_parallel`(첫 단위 2, pin). spawn 순서는 `task_id` 사전 순(결정적).
- 가지 안의 task verify는 run 수준 **verify lock**으로 한 번에 하나씩 돈다(포트·캐시·Gradle home 공유 충돌 회피, 설계 §7.3의 resources 선언은 이후). wall time 일부를 잃는 대신 verify 결과가 동시성에 의존하지 않는다.
- 가지 범위 검사: 수거(collect) 뒤, task ref 게시 **전에** 제어기가 base..candidate의 `changed_paths`를 그 task `write_scope`(+ 암묵 `.agent-flow/spec.md`는 가지에서 제외 — spec은 run 수준 산출물이다)와 비교한다. 밖의 경로가 있으면 `task.failed{reason: write_scope}`, 후보 미게시, generation 보존. retry(attempt+1, 새 generation)는 `max_attempts` 안에서. task scope에서는 `write_scope_violation`이 **차단**이다(1단계 run scope의 warn은 그대로).

### 3.3 join과 통합
- join은 all: 모든 인스턴스가 `exit(evidenced)`일 때만 `fan_out.joined`.
- 통합 순서: `task_id` 사전 순(P4로 `depends_on`이 없으므로 위상 순 = 사전 순). 완료 시각은 입력이 아니다.
- 첫 가지: int HEAD == base이면 FF(기존 managed 경로). 다음 가지: 제어기가 int ws에서 `merge --no-ff`. 제어기 소유 sterile Git 설정(hooks·rerere·사용자 merge driver·`.gitattributes`의 사용자 정의 driver 실행 없음, 설정되지 않은 driver는 기본 text merge)으로, merge commit 메시지·author는 고정 템플릿(`af integrate <run> <task>`). 각 merge 전후 expected int HEAD CAS.
- 충돌: `integration.conflict{task}` → retry 엣지 → `fan_out`. 충돌 task만 새 generation(base = 현재 int HEAD)·attempt+1. 이미 merge된 가지는 다시 돌지 않는다. `max_attempts` 소진은 `attempt_cap`(abort-only). P2·가지 범위 검사가 맞으면 텍스트 충돌은 생기지 않아야 한다. 충돌 발생은 그 자체로 P2나 범위 검사의 결함 신호이며 guard가 센다(§6 F3).
- **verify는 통합 tree에서**: `verify_run`(run scope)이 int HEAD에서 profile gates 전부를 캐시 없이 돈다. 가지 verify receipt는 다른 sha라 쓰지 않는다(INV-5). integrity·spec·review·spec_check도 int HEAD 기준이다.

### 3.4 review와 spec_check
- 첫 단위는 **task scope review를 두지 않는다.** run scope review(2명)가 base..int HEAD 전체 diff를 본다. V10은 run review만 요구한다. task review(가지마다 2명)는 비용이 가지 수에 비례하고, 통합 뒤 상호작용을 보지 못한다. 설계 §10.3 `task-core@1`의 task review는 이후 비교 대상으로 남긴다.
- spec_check: plan이 모든 criterion을 task에 배정한다(기존 validator `unassigned_criteria`). 판정은 int HEAD의 `evidence.spec`으로 run 수준에서 한다.
- `review_run.request-changes`·`spec_check.unmet` → `plan`(새 plan rev, 수정 task). 새 rev의 task base는 int HEAD다. 앞 rev의 인스턴스 사실은 무효화되지만 int 브랜치의 merge된 commit은 그대로다.

### 3.5 예산과 상한 (가지별)
| 상한 | 값의 출처 | 도달 시 |
|---|---|---|
| 가지당 retry | `policy.max_attempts`(task invocation마다) | `attempt_cap{task}` abort-only |
| 가지당 rework 라운드 | task `work` collector `rounds_max`(`review_rounds_max`) | `rework_cap{task}` abort-only |
| 동시 가지 | `policy.max_parallel`(신규 pin 키) | 대기(차단 아님) |
| 가지 wall time | managed worker timeout(기존) | `task.failed(timeout)` → retry |
| run 전체 노드 진입 | `max_node_invocations ≤ fuel_bound`, task 노드 항 `× max_tasks`(설계 §10.2 식 그대로) | `graph_fuel` abort-only |
| 모델 비용 | run allowance + 호출당 reservation(§16.3). 가지별 USD 분할은 첫 단위에 없음 | `blocked(budget)` abort-only. 이미 도는 가지는 죽이지 않는다 |
- 비용 귀속: `cost.call.node_invocation`이 인스턴스 path(`…/fan_out[t1]/task-verify/work`)를 가진다. 가지별 비용은 집계로 본다.

### 3.6 그래프 (첫 단위)
```yaml
id: parallel
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}
  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}
  integrate:  {kind: integrate, phase: integrating}
  verify_run: {kind: verify, phase: verifying, scope: run}
  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: fan_out}
  fan_out:    {joined: integrate}
  integrate:  {merged: verify_run, conflict: fan_out}     # retry
  verify_run: {green: review_run, fail: '@blocked', error: '@blocked'}
  review_run: {approve: spec_check, request-changes: plan}
  spec_check: {met: done, unmet: plan}
```
```yaml
id: task-verify
version: 1
kind: subgraph
scope: task
entry: work
exits: [evidenced]
nodes:
  work:   {kind: agent_step, workspace: task, prompt_ref: prompts/task.md, collector: true, rounds_max: policy.review_rounds_max}
  verify: {kind: verify, scope: task}
  ok:     {kind: exit, name: evidenced}
routes:
  work:   {exited: verify}
  verify: {green: ok, fail: work, error: '@blocked'}
```
- `verify.error`는 가지에서도 `@blocked`다(G-P10: 환경 사유는 rework가 아니다). 설계 §10.3 `task-core@1`의 `error: work`와 다르다.
- `verify_run.fail`(각 가지는 green인데 합치면 red — 의미 충돌)은 첫 단위에서 `@blocked`(사용자 결정)다. 대안은 `fail: plan`(수정 task를 담은 새 plan rev, `max_plan_revs` 상한)이다. §9 결정 4.
- 순환: run `fan_out → integrate → fan_out`(retry), `plan → … → plan`(rework 2), task `work → verify → work`(rework). 모두 rework·retry 엣지로 끊기고 잔여는 선형이다(V07).

### 3.7 실패 모드와 INV-9 복구 닫힘
| 모드 | 제어기 결과 | 상태 계열(INV-9) |
|---|---|---|
| plan의 쓰기 범위 겹침 | `plan.rejected{write_scope_overlap}`, spawn 0 | 재제출(resume). `max_plan_submissions` 소진은 `attempt_cap` abort-only |
| 가지가 범위 밖에 씀 | `task.failed{write_scope}`, 미게시, generation 보존 → retry | 소진 시 `attempt_cap{task}` abort-only |
| 가지 하나 red | 그 가지만 `verify.fail → work` | 소진 시 `rework_cap{task}` abort-only. 다른 가지는 끝까지 돌고 join에서 대기 |
| 가지 worker 사망(SIGKILL) | supervisor가 살아 있으면 정지 확인 뒤 `managed.stopped(quiescent)` + handoff 없음 → `task.failed` → retry. supervisor도 죽으면 stop receipt 없음 → `managed_unknown` | retry는 resume, `managed_unknown`은 기존 abort-only. 어느 쪽도 부분 산출물을 채택하지 않는다 |
| 부분 완료(한 가지 evidenced, 다른 가지 상한) | join 없음. run blocked(상한 사유, `resume_to` = 그 인스턴스) | abort-only. abort는 모든 generation·게시된 task ref를 보존한다(#91·#140). int는 움직이지 않았다 |
| 텍스트 충돌 | `integration.conflict → fan_out`(retry) | 소진 시 `attempt_cap` abort-only |
| merge CAS 실패·결과 불명 | 재관측(`PublicationError::Unknown`과 같은 규칙) | resume(`continue`) |
| 통합 tree red | `verify_run.fail → @blocked`(graph_declared) | 재평가형(`continue`가 다시 verify). 코드가 그대로면 같은 결과라 실질은 사용자 `abort` |
| host 세션이 fan_out 중 int에 commit | int HEAD가 제어기 기록과 다름 → `blocked(int_moved)`(신규, 재평가형) | 사용자의 자기 git 동작(int를 기록된 HEAD로)으로 resume 또는 `abort` |
- 새 blocked 사유는 `int_moved` 하나다. 상한 사유는 기존 것을 쓰되 `task` 필드를 단다. recovery matrix(`tests/recovery/`)에 행을 더한다.

## 4. 바뀌는 불변식·V 규칙
| 항목 | 변경 |
|---|---|
| V12 | kit 내장 그래프 `parallel@1`에 한해 `fan_out`·`integrate`·`scope: task`·`workspace: task`·`fan_out.each`의 task subgraph(`exit` 포함) 전개를 허용(3단계 capability). 사용자 그래프의 `subgraph` 일반 전개는 5단계 그대로 |
| V01 | `fan_out.each: {subgraph: <id>@<v>}` 파라미터 추가. 대상은 kit 내장 subgraph뿐 |
| V19 | 유지(내장 그래프만). `graph::builtin`에 `parallel@1`, subgraph 내장 목록에 `task-verify@1` |
| V35 (i) | plan validator에 구현(§3.1 P2 보수 규칙). P3·P4 추가 |
| `write_scope_violation` | task scope에서 차단(수거 시 미게시). run scope 1단계 warn 불변 |
| §7.1a managed | task 1·child 1 → task ≤ `max_tasks`, 동시 child ≤ `max_parallel`. `next.rs`의 "다른 invocation의 allocation이면 `unknown_unresolved`" 규칙을 task·invocation별로 일반화 |
| INV-4·INV-7 | 문장 불변. task당 running attempt ≤ 1, ws당 running attempt ≤ 1. fan_out 중 int ws에는 worker binding이 없다(제어기 전용) |
| INV-8 | 불변. 가지는 같은 run 안이다 |
| INV-9 | 문장 불변. 새 상태(`int_moved`·task 필드 붙은 상한)를 resume-closed / abort-only로 열거 |
| V09′ | 불변(`fan_out`·`integrate`는 이미 HEAD 이동 kind). `verify_run`이 `integrate` 뒤에 있다 |
| V14 | 불변(식에 task 항이 이미 있다). `max_parallel`은 fuel과 무관 |

## 5. MAST 실패 분류와의 대조
출처: Cemri 외, "Why Do Multi-Agent LLM Systems Fail?", arXiv:2503.13657 v3(2025-10-26 개정), 부록 A의 MAST(3범주 14모드). 2026-11-11 원문(arxiv.org/html/2503.13657v3)에서 범주·모드 이름을 확인했다. 정의 요약은 원문을 옮긴 것이고 우리 해석이 아니다. "막는 것" 열은 우리 설계의 기구이며 MAST 저자의 주장이 아니다.

| MAST 모드 | 이 설계에서 막는 것 | 등급 |
|---|---|---|
| FC1 System Design Issues — FM-1.1 Disobey task specification | criteria 배정(validator), int HEAD의 `evidence.spec`·spec_check, verify | 제어기(형식·gate). criteria의 의미 충족은 review(모델) |
| FM-1.2 Disobey role specification | 가지는 Landlock·독립 저장소로 자기 generation 밖에 쓰지 못하고, 범위 밖 변경은 미게시. 가지는 plan·통합 권한이 없다 | 제어기(OS·수거 검사) |
| FM-1.3 Step repetition | retry·rework 라운드 상한, `graph_fuel` | 제어기(상한). 상한 안의 반복은 막지 않는다 |
| FM-1.4 Loss of conversation history | 상태는 ledger뿐(INV-6). worker 대화가 잘려도 다음 render가 ledger에서 재구성 | 제어기(상태). 모델 내부 손실 자체는 못 막음 |
| FM-1.5 Unaware of termination conditions | 종료는 제어기가 계산(`exit(evidenced)`·`joined`·`done`). worker의 "끝" 선언은 입력이 아니다 | 제어기 |
| FC2 Inter-Agent Misalignment — FM-2.1 Conversation reset | 가지 사이 대화가 없다. 진행은 ledger 사실이라 재시작이 진행을 잃지 않는다 | 제어기(구조) |
| FM-2.2 Fail to ask for clarification | §35 open decision 채널(1b, run scope). task scope worker의 결정 채널은 미설계 | 프롬프트 + run scope 한정 제어기. 가지는 **없음** |
| FM-2.3 Task derailment | 가지 범위 검사(`write_scope`), 통합 review | 제어기(경로 범위). 범위 안의 엉뚱한 작업은 review(모델) |
| FM-2.4 Information withholding | 가지 사이 정보 교환을 설계상 두지 않는다(분리가 전제). 분해가 정보를 빠뜨리면 통합 verify·review에서 드러난다 | 없음(예방). 사후 탐지만 |
| FM-2.5 Ignored other agent's input | 해당 경로 없음(가지는 서로의 입력을 받지 않는다). reviewer 사유는 §34 Rework reasons로 전달 | 프롬프트 |
| FM-2.6 Reasoning-action mismatch | 행동(diff)만 증거다. 추론 서술은 입력이 아니다 | 제어기(서술 무시). 불일치 탐지는 없음 |
| FC3 Task Verification — FM-3.1 Premature termination | join all, `done` 고정 전제(V10), 부분 완료는 차단 | 제어기 |
| FM-3.2 No or incomplete verification | 가지 verify + 통합 tree verify(캐시 없음), run review 2 | 제어기(verify 실행). 테스트가 덮지 않는 부분은 막지 못함 |
| FM-3.3 Incorrect verification | verify gate는 profile 고정(원칙 1), integrity(테스트 삭제·skip·assert 약화) | 제어기 일부. 테스트 자체가 틀린 경우는 못 막음 |

## 6. 모델 0회 검증 계획 (fault injection 포함)
fake provider(정해진 commit을 만드는 스크립트 worker)와 fixture reviewer로 돈다. 모델 호출 0.

| # | 주입·시나리오 | 기대 제어기 결과 | 깨는 변형(이 변형에서 guard가 실패해야 한다) |
|---|---|---|---|
| F1 | 정상 2가지(분리 범위) | 두 가지 evidenced → FF + 제어기 merge → `verify_run` receipt sha == int HEAD → review → `done`. leader 불변 | 통합 verify가 가지 receipt를 재사용(캐시) |
| F2 | **worker SIGKILL**(가지 t2가 파일 절반을 쓰고 commit 하나를 만든 뒤 child를 SIGKILL) | supervisor 생존: `managed.stopped(quiescent=true)`, handoff 없음 → `task.failed` → 새 generation retry. 죽은 generation의 commit은 어느 ref에도 게시되지 않고 디렉터리는 보존. `continue`로 run 전진(INV-9 resume) | 수거가 stop receipt·유효 handoff 없이 후보를 import한다 |
| F2′ | supervisor까지 SIGKILL | stop receipt 없음 → `managed_unknown`(abort-only), import 0, 같은 generation 재spawn 0. `abort` 뒤 generation 보존 | PID 소멸을 정지 증거로 읽어 수거한다 |
| F3a | **plan의 쓰기 범위 겹침**(`src/a/**`와 `src/a/b.rs`) | `plan.rejected{write_scope_overlap, pair}`, fake provider 실행 수 0 | 겹침 검사 제거, 또는 (b) 접두 규칙 제거(새 파일 겹침 fixture로) |
| F3b | **실행 중 겹침**: plan은 분리, worker t1이 t2 범위 파일을 씀 | 수거 시 `task.failed{write_scope}`, 후보 미게시, retry. 소진 시 `attempt_cap{task}` | task scope 범위 검사를 warn으로 둔다 |
| F4 | **merge 순서 property test**: 분리 범위 k가지(k ≤ 4)의 모든 순열로 통합 | 모든 순열의 최종 `tree_hash`가 같다. 충돌 fixture(검사를 우회해 주입한 겹침)에서는 모든 순열이 **같은 task에서 같은 `integration.conflict`**를 낸다. 실제 순서는 항상 `task_id` 순이며 완료 시각을 뒤섞어도 Decision 열이 같다 | 완료 시각 순 merge, 또는 겹침 경로에서 "ours"를 고르는 merge 전략 |
| F5 | 가지 하나 red | 그 가지만 rework, 다른 가지 재spawn 0, join 대기 | join이 첫 evidenced에서 `joined` |
| F6 | 각 가지 green, 합치면 red(의미 충돌 fixture) | `verify_run.fail → @blocked`, `done` 0 | verify_run 생략·가지 receipt 채택 |
| F7 | 텍스트 충돌(fixture ledger 주입) | `integration.conflict` → 충돌 task만 gen+1·attempt+1, base = int HEAD. 반복 시 `attempt_cap` | retry가 attempt를 소비하지 않음(무한 루프) |
| F8 | 제어기 crash: 첫 merge 뒤·두 번째 merge 전 | `continue`가 같은 결과로 재개, 같은 가지 이중 merge 0 | CAS 없는 merge |
| F9 | 예산이 launch 하나분 | 둘째 launch `blocked(budget)`, provider 실행 1 | 예약 없이 동시 launch |
| F10 | fan_out 중 host 세션이 int에 commit | `blocked(int_moved)` | int HEAD 관측 생략 |
| F11 | `af composition validate parallel` | 발견 0. `verify_run` 비지배·`integrate` 생략 변형은 V09·V12로 거부 | — |

## 7. 측정 계획 (사전등록은 비공개 저장소에, 실행은 승인 뒤)
- 필요 분석(비공개)이 병렬화 가능한 과제의 비율과 기대 이득을 먼저 낸다. 이득이 사전등록한 포기 기준 아래면 구현하지 않는다.
- 과제: 분리된 두 하위 작업으로 나눌 수 있는 과제 + 숨은 채점기 S.
- 비교: `parallel@1`(2가지) vs **managed 단일 task run**(같은 worker launch 경로, 같은 빌더·리뷰어·예산). host 세션 `core-stage1@1`과 비교하면 병렬 효과와 managed 경로 효과가 섞인다.
- 주 지표: S 통과율, 거짓 완료율, 과제당 비용, wall time. 보조: `write_scope_overlap` 거부율, 가지 범위 위반 수, `integration.conflict` 수, 통합 verify 실패율(가지는 green), 상한 도달 분포.
- 판정 숫자·표본 수·시드 고정 모의 검정력은 사전등록에 적는다. 이 문서는 숫자를 정하지 않는다.

## 8. 가장 작은 첫 단위
`parallel@1` + `task-verify@1`, `max_tasks: 2`, `max_parallel: 2`, `depends_on` 거부, task review 없음, task verify 직렬, Linux Landlock ABI ≥ 6의 managed worker만(§7.1a 지원 조건 그대로). 필요한 구현: V12·V01 확장과 subgraph 내장 전개(kit 한정), plan validator P2–P4, `fan_out`·`integrate` 핸들러, managed N ≤ 2 스케줄러, 수거 시 범위 검사, 제어기 merge, `int_moved`. guard는 §6의 F1–F11, 깨는 변형은 각 행의 마지막 열이다.

## 9. 사용자 결정 항목
1. 채택 여부(필요 분석 결과를 본 뒤).
2. 첫 단위 범위(§8)와 `max_parallel` 기본값.
3. `depends_on` 지원 시점(첫 단위 거부 추천).
4. 통합 tree red의 경로: `@blocked`(첫 단위 추천) / `fail: plan`(수정 task를 담은 새 plan rev).
5. task scope review를 둘지(첫 단위 없음 추천, 이후 비교).
6. 가지별 USD 분할 상한을 둘지(첫 단위 없음, run allowance + 호출당 reservation만).
7. task verify 직렬화 유지 / profile `resources` 선언 뒤 병렬화.
8. P2 보수 규칙의 거짓 양성(실제로 안 겹치는 plan의 거부)을 받아들이는가.

## 10. 첫 단위 구현 기록 (2026-11-12, 후보·opt-in)
§9는 문서 추천대로 정했다(`max_tasks: 2`·`max_parallel: 2`, `depends_on` 거부, 통합 red → `@blocked`, task review 없음, 가지별 USD 분할 없음, task verify 직렬, P2 보수 규칙의 거짓 양성 수용). 구현이 §3–§6과 다르거나 §3–§6이 정하지 않은 점은 다음이다.
- **opt-in**: 자산은 `assets/compositions/opt-in/parallel/1.yaml`·`opt-in/task-verify/1.yaml`·`opt-in/parallel/prompts/task.md`다. kit composition 목록(`available`)·라우팅 표(`routing.yaml`, 평가 corpus용으로 동결)에 없고 팀 pin·기본값이 될 수 없다. `af start --composition parallel@1 --managed`로만 시작하며 `--managed`가 없으면 `managed_required`로 거부한다. 라우팅 표 항목을 더하는 것은 별도 기록된 결정이다.
- **인스턴스**: task 인스턴스의 invocation 경로는 `fan_out[<task>]/<node>`이고 `node.entered{scope: task, task, cause: instance|retry}`·`edge.taken`(envelope `task`)으로 기록한다. 인스턴스 invocation은 run의 active invocation이 되지 않는다(fan_out 동안 run의 active는 `fan_out`). invocation id·fuel은 run·인스턴스 invocation을 함께 센다(fan_out 없는 그래프는 그대로).
- **세션 attempt(P1)**: fan_out이 있는 그래프에서 `start`가 예약하는 run 수준 세션 attempt의 task id는 plan task id가 될 수 없는 `_run`이다. binding의 생존은 그 binding nonce가 가리키는 task의 최신 attempt로 판정한다(`binding::latest_for`; hook의 비교 5곳도 같다). 다른 task의 예약은 binding을 죽이지 않는다. fan_out 중 host 세션의 새 bind는 다루지 않는다.
- **게시 사실**: 수거한 가지 후보는 새 기록 `task.published{generation, invocation, attempt, candidate, tree_hash, base_oid, task_ref, changed_paths…}`다(후보이지 완료가 아니다). task ref는 attempt마다 `refs/heads/af/<run>/<task>-a<n>/head`다. 범위 밖 경로·**gitlink**(중첩 저장소 내용은 reviewer diff에 없다)·잘린 경로 목록은 `task.failed{cause: write_scope}`, 후보가 base와 같으면(바깥 diff 없음) `task.failed{cause: invalid_output}`, 둘 다 미게시·generation 보존이다.
- **가지 worker 사망**: 원래 supervisor의 quiescent stop receipt가 있고 signal·timeout·0 아닌 종료면 `task.failed{signal|timeout|crash}` → retry(새 attempt·generation). stop receipt 없음·비quiescent·escaped·취소는 그 가지의 Unknown(abort-only `managed_unknown`). 단일 managed 경로(task 1·child 1)는 바뀌지 않았다.
- **rework·retry 기반**: rework round와 retry의 새 generation은 그 시점의 int HEAD에서 시작한다(앞 후보 위가 아니다). round는 인스턴스 collector(`fan_out[<task>]/work`)로 세고(P8), retry는 그 plan rev에서 그 task의 `cause: retry` 예약 수로 `max_attempts`에 건다.
- **task verify**: 후보 `(sha, tree_hash)`의 receipt(envelope `task`)만 본다. task verify receipt는 같은 내용이면 재사용될 수 있다(통합 verify만 캐시가 없다, §3.3). pin된 stack이 없으면 `gate_unavailable`이다(receipt 없는 evidenced 0). run 수준 verify lock(`runs/<run>/task-verify.lock`)으로 한 번에 하나다.
- **통합**: 후보의 base가 현재 int HEAD면 FF(첫 가지 FF의 일반화), 아니면 제어기 merge(무균 bare view·빈 config에서 `merge-tree --write-tree`·`commit-tree`, 작성자 `agent-flow`, 메시지 `af integrate <run> <task>`, 시각은 실행 시각). 순서는 ledger 먼저: `integration.merged{sha}` 기록 → int ref CAS(`update-ref <new> <expected>`) → 이전 tree에서만 checkout. 재개는 기록된 merge의 미이동 ref를 완료하고 이동된 ref를 채택하며 다시 merge하지 않는다. 그 밖의 int 상태는 `int_moved`다. 충돌 경로(`integration.conflict`)는 P2·범위 검사가 맞으면 생길 수 없어 e2e guard는 실패 전용 seam `AF_TEST_INTEGRATE_CONFLICT=<task>`로 주입한다(§6 F7의 "fixture ledger 주입"은 af-core 단위 시험).
- **P2 (a)·(b)**: 리터럴 접두는 첫 글롭 문자(`*`·`?`·`[`)가 있는 segment 앞까지의 segment열이고 (b)는 한쪽이 다른 쪽의 접두일 때다. 이 정의에서 (a)는 (b)에 포함된다(두 패턴에 맞는 경로가 있으면 두 리터럴 접두가 그 경로의 앞부분이다). 둘 다 구현했다.
- **상한의 task**: 가지가 막은 `run.blocked`(`attempt_cap`·`rework_cap`·`graph_declared{fan_out[<task>]/verify, error}` 등)는 envelope `task`에 그 task를 단다. payload 형태는 바꾸지 않았다.
- **`policy.max_parallel`**: fan_out이 있는 그래프에서만 pin(2)한다. launcher 쪽 admission이고 `next()`의 입력이 아니다. `af run-tasks --run <id> --provider <p>`(--task 없음)는 기다리는 가지를 `task_id` 순으로 각자의 `run-tasks --task` supervisor 프로세스로 띄운다.
- **`int_moved`**: 재평가형(출구 `git`, `continue`). 설계 §6 열거가 34가 된다.

### 10.1 검증 기록 (2026-11-12, 로컬, 모델 0회)
- guard: `tests/test_parallel.py` 27개(F1–F11, P1·P4·P8, 완료 표시 금지)는 base(`36cfa19`)에서 모두 실패(F11은 `each` V01, 나머지는 `unknown_composition`), 구현 뒤 모두 통과. af-boundary P1 단위 guard는 base에서 자기 이유("attempt 1 … is no longer the latest")로 실패.
- 깨는 변형(각각 적용·재빌드·guard 실행·복원): F1 통합 verify가 가지 receipt 채택(통합 verify job 없음) → F1·F6 실패; F2 stop receipt·유효 handoff 없이 import → F2 실패; F2′ PID 소멸을 정지로 읽음 → F2′ 실패; F3a 겹침 검사 제거 → 두 겹침 fixture 실패, (b) 접두 규칙 제거 → 새 파일 fixture 실패; F3b 범위 검사 warn → F3b 실패; F4 완료 순 → af-core 순서 시험 실패, 입력 순 merge·`-X ours` → 충돌 permutation 시험 실패; F5 첫 evidenced에서 join → F5 실패; F7 retry가 attempt를 쓰지 않음 → F7 실패; F8 CAS 없음 → `recorded:*` 두 cut 실패(`moved:*`는 CAS와 무관); F9 선예약 없음 → 두 launch 모두 실행되어 F9 실패; F10 int HEAD 관측 생략 → F10 실패; P1 run 전체 latest attempt → P1 e2e·단위 실패; P8 공유 round → P8 e2e·단위 실패; P4 gitlink 허용 → P4 실패; receipt 결과 무시 exit → 완료 표시 금지 guard 실패.
- pytest 전체(파일 하나씩): base 집합 2212행과 같고 `test_parallel.py` 27개가 더해졌다. 실패 3개는 base와 같은 환경 사유(`test_dev_config` 2, `test_unix_socket_by_pathname_is_not_mediated`).

### 10.2 fan-out 중 revision (2026-11-12, 로컬, 모델 0회)
§10.1이 미검증으로 남긴 두 경로 — fan-out 중 `af plan submit`(R11 C2)과 사람이 확인한 spec revision(`stale(spec)`) — 을 가지 worker 하나를 실행 중으로 붙잡고(가지 t1의 첫 generation이 테스트가 쓰는 파일을 기다린다) 시험했다. guard는 `tests/test_fanout_revision.py`다. 걸음마다 그 worker 프로세스가 살아 있는 동안 t1의 더 새 `attempt.reserved`·launch가 없고 t1의 최신 token이 도는 attempt의 것인지(INV-4), worker spawn 총수가 `orchestrate-mode.md` §3 상한 안인지 본다.
- **R1 fan-out 중 plan revision**: base(`9b8a746`)에서 실재했다. 제출은 revision으로 받아지고(`plan.validated{rev 2, cause: revision}`), 다음 `continue`가 `stale(plan)` → plan(rev 2 소비) → 새 fan_out에서 t1 attempt 2를 곧바로 예약했다. attempt 1의 worker는 아직 돌고 있었다.
- **R2 확인된 spec revision**: base에서 실재했다. spec artifact를 고치면 int ws가 더러워져 fan_out은 먼저 `int_moved`다. 확인(`spec.delta_confirmed{rev 2}`) → `stale(spec)` → spec rev 2 → plan rev 2 → 새 fan_out도 `int_moved`에서 멈춘다(spec을 commit해도 같다). `int_moved`의 자체 재개(§3.7: 사용자의 git이 int ws를 기록된 HEAD로 되돌림)를 하면 새 fan_out이 t1 attempt 2를 예약했다. 이때도 attempt 1이 돌고 있었다.
- **처리 — 회전 연기**: 거부가 아니라 연기를 골랐다. R11은 `plan submit`을 언제나 받고(§5.1) 확인된 delta를 기록하며(§4.1), 3단계의 진행 중 attempt는 "정지 뒤 새 인스턴스 attempt"다(§5.5). 거부는 확인된 revision을 ledger 밖에 남긴다. 구현: 가지 인스턴스가 attempt를 예약하기 전에, 그 task의 launch된 generation 가운데 원래 supervisor의 quiescent stop receipt(`managed.stopped{quiescent: true}`)가 없는 것이 있으면 예약하지 않고 기다린다(`next.rs` `Inst::Deferred`). revision 자체는 전처럼 처리된다(revision 엣지, 새 plan rev·spec rev, 다른 가지의 예약·launch). 기다리는 가지는 `spawn` 대상이 아니고(`run-tasks --task`는 rc 2), stop receipt가 기록되면 다음 `continue`가 새 attempt를 예약한다. stop receipt가 없는 generation(supervisor 사망)은 전처럼 Unknown(`managed_unknown`, abort-only)이고 그 후계는 예약되지 않는다. revision이 없는 흐름에서는 앞 generation이 언제나 멈춘 뒤에 다음 예약이 오므로 바뀌는 것이 없다. fan_out 없는 그래프는 이 코드에 닿지 않는다.
- **pending 표시**: fan-out에 할 일이 없어 run이 `blocked(unknown_unresolved)`인 동안 `status_json.detail`이 기다리는 가지와 그 가지가 기다리는 attempt를 적는다("branch t1: its new attempt waits until attempt 1 has stopped — …"). 필드는 더하지 않았다.
- **사용자에게 보이는 변화**: `plan submit`·`spec confirm`의 응답과 기록은 같다. 바뀌는 것은 두 가지다. revision 뒤 영향 가지의 새 attempt가 옛 worker가 멈출 때까지 예약·launch되지 않고, 그동안 detail 문구가 보인다. 옛 generation은 스스로 끝날 때까지 돈다(drain; §5.5의 `cancel`은 구현하지 않았다). 그 결과는 채택되지 않는다(launch 뒤 revision이 있으면 수거는 Unknown, 기존 `check_current_task`). `unchanged_from_rev`인 task도 base처럼 새 인스턴스를 받는다(§5.5의 "유지"는 구현되지 않았다).
- 깨는 변형(적용·재빌드·guard 실행·복원): 연기 제거 → R1(`continue: the revision`)·R2(`continue: the int ws at its recorded HEAD`)가 INV-4 단언으로 실패(t1 `attempt.reserved` attempt 2); detail 제거 → R1·R2가 detail 단언으로 실패. R3은 두 변형 모두 통과(`orchestrate-mode.md` §10.2).
- pytest 전체(파일 하나씩, 1회, `9982fd1` 바이너리): base 집합(통과 2252·실패 3·skip 2행)에 `test_fanout_revision.py` 3개(통과)가 더해진 것과 정확히 같다(통과 2255). 실패 3개는 base와 같은 환경 사유(`test_dev_config` 2, `test_unix_socket_by_pathname_is_not_mediated`). golden render 파일 불변, `routing.yaml` sha256 불변, `cargo fmt --check`·`cargo clippy -D warnings`(af-core·af-cli, all targets) 깨끗.
- **남은 것(바꾸지 않음, 설계 결정이 필요하다)**:
  - *fan-out 그래프의 spec revision은 끝까지 가지 못한다.* spec artifact(R11 D-R14)는 int ws 트리에 있는데, 첫 fan_out 뒤의 int는 제어기 전용이다(int 기록 체인의 base는 첫 fan_out 전 tree, 이후 `integration.merged`). 그래서 첫 fan_out 뒤의 spec 편집은 다음 fan_out에서 언제나 `int_moved`다. 유일한 재개(되돌림)는 artifact를 rev 1 내용으로 돌려 rev 2 대비 새 pending delta를 만든다(`fan_out.joined`·`done` 보류, 그것을 확인하면 revision이 하나 더). 확인된 revision은 기록에 남아 조용히 사라지지는 않지만, 그 spec으로 run을 끝낼 길은 없다. 선택지: (a) spec 노드의 revision 재기준(`spec.baselined{cause: revision}`)이 spec artifact만 바꾼 int commit을 기록 체인에 받아들인다(`int_moved` 규칙의 예외 하나, 그 commit이 다른 경로를 건드리지 않는지 제어기가 확인); (b) fan-out 그래프의 spec artifact를 int 트리 밖(run 기록)에 둔다(D-R14 변경, PR diff에서 spec이 빠진다); (c) 첫 fan_out 뒤의 `spec confirm`을 거부하고 새 run을 안내한다(가장 작지만 fan-out 그래프에서 R11의 "대화로 바꾼다"를 포기한다).
  - *§3 spawn 상한 밖의 라운드.* revision은 plan collector round를 쓰지 않으므로(R11 §5.1 round 비산입), revision이 연 plan rev마다 새 fan-out 라운드가 상한 식 `(1 + max_plan_revs) × …` 밖에서 열린다(최대 `max_revisions + max_revision_acks`개 더). `fuel_bound`의 revision 항도 run scope 노드만 세고 그 라운드의 task 인스턴스는 세지 않는다(구조 항의 여유가 덮을 뿐이다). 이것은 fan-out 중인지와 무관하다(어느 노드에서 낸 revision이든 같다). R1–R3의 spawn은 4·3·2로 상한 96 안이고, revision 하나짜리 시험으로는 넘지 않는다. 선택지: (a) 식을 `(1 + max_plan_revs + max_revisions + max_revision_acks) × …`로 고친다(문서만, 상한이 커진다); (b) fan-out 그래프에서 revision을 plan collector round로 센다(이 그래프에서 R11 §5.1의 비산입을 바꾼다, `plan_revs_exhausted`가 빨라진다); (c) fan-out 그래프에서 revision을 막는다.
  - 미검증: supervisor가 죽은 옛 generation 뒤의 revision(후계 연기 → `managed_unknown`), 연기 중 `af cancel`·`af abort`, 연이은 두 revision, 두 가지가 모두 연기되는 경우.

### 10.3 fan-out run 도중 spec revision: 관측과 전이 표 (2026-11-13, 코드보다 먼저 커밋)
**사용자 요구**: fan-out run 도중 spec이 바뀌면 run은 그 수정을 받아들이고, 바뀐 spec에 맞게 이어 간다. 바뀐 spec인데 옛 spec 작업이 계속되면 안 된다. 이 요구로 §10.2의 "첫 fan-out 뒤 거부" 안은 버렸다.
**기준**: `midrun-conversation.md` §5.1–§5.5의 3단계 행이다. 그 설계가 정하지 않은 다섯 칸은 아래 "결정"으로 정했고, 사용자가 추천안 일괄 승인으로 확정했다.

#### 관측 (바이너리 `d054d01`, 모델 0회)
- **방법**: parallel@1과 orchestrate@1에서 11개 도착 시점마다 수정을 실제 사용자 경로로 넣었다. 경로는 int ws의 spec 편집 → recorder 확인 → `af continue`다. 수정 형태는 두 가지다. R-a는 t1의 기준만 바꾸고, R-b는 두 task를 모두 바꾼다.
- **규모**: 40칸이고 모두 기록됐다. 칸마다 원장, 명령, 종료 코드, status_json, attempt, 살아 있는 worker를 남겼다. 원기록은 조정 세션의 scratch `specrev/cells/`에 있고, 비공개다.
- **조정 세션의 확인**: 두 칸(parallel A1 R-a, orchestrate A1 R-a)은 원장을 직접 열어 확인했다.

| 도착 시점 | parallel@1 (관측) | orchestrate@1 (관측) |
|---|---|---|
| A0a spec 단계 · A0b plan 확정 뒤 · O1 survey 중 | 새 spec으로 `done` | 새 spec으로 `done` |
| A1 두 가지 실행 중 · A2 한 가지 게시 | **옛 spec 내용으로 `done`**(F2) | **survey에서 막혀 나갈 길 없음**(F1) |
| A3 한 가지 통합 · A4 통합 기록만, ref 미이동 | 옛 spec 내용으로 `done`(F2) | survey에서 막힘(F1) |
| A5 통합 verify green · A6 리뷰 진행 중 | 옛 spec 내용으로 `done`(F2). 대기 구간에 verify와 리뷰가 실행됨(F7) | survey에서 막힘(F1, F7) |
| A7 `spec_check` met, `run.done` 전 | `blocked(rework_cap)`가 abort-only로 분류됐는데 수정은 진행됨(F9). 옛 spec 내용으로 `done` | survey에서 막힘 |
| O2 2라운드 plan | — | survey에서 막힘(F1) |

- **F2, 수정이 사라짐**: 첫 fan-out 뒤에 int ws를 편집하거나 commit하면 모두 `int_moved`가 된다. 문서화된 복구(기록된 head로 reset)를 하면 옛 spec 내용이 돌아오고, 그것이 새 delta가 된다. 결국 run은 rev 3, 곧 옛 내용으로 `done`에 도달한다.
  - 코드: `crates/af-core/src/next.rs` `int_chain`·`int_moved`, `crates/af-cli/src/recorder.rs` `observe_spec`.
- **F1, survey 막힘**: survey의 `agent_step`은 다른 invocation의 `managed.allocated`가 하나라도 있으면 `Block(UnknownUnresolved)`를 낸다. 원장은 추가만 하므로 이 조건은 영영 풀리지 않는다. 그런데 recovery는 이 상태를 `resume_closed[continue]`로 분류하므로 INV-9에 어긋난다.
  - 코드: `next.rs` `agent_step`, `crates/af-core/src/recovery.rs` fan-out 분기.
- **F3, 확인 명령이 안 보임**: `int_moved`나 `review`로 막힌 상태에서는 status에 recorder 명령이 나오지 않는다. 대기 상세는 `wait`에만 붙는다(`crates/af-cli/src/project.rs` `detail`).
- **F4, INV-4는 지켜짐**: 40칸 모두 지켜졌다. §10.2의 지연 수정이 작동한 결과다.
- **F5, 정의가 안 바뀐 task도 다시 실행됨**: `unchanged_from_rev` task도 새 인스턴스와 새 attempt를 받는다. 이 필드는 af-core 어디에서도 읽지 않는다. §5.4 위반이다.
- **F6, 실행 중 attempt가 취소되지 않음**: 정의가 바뀐 task의 실행 중 attempt를 취소하지 않고 지연만 한다. `revision.running` 정책이 없다. §5.5 위반이다.
- **F7, 대기 구간에 job이 실행됨**: 대기 구간에 run-scope verify와 review job이 실행된다. forward key는 막지만 job과 그 비용은 막지 않는다. rework 엣지도 진행된다. §5.2 위반이다.
- **F8, 리뷰 중 대기 상세 없음**: 리뷰 진행 중에는 status에 대기 상세가 없다. §5.2 위반이다.
- **F10, 무엇이 남는가**: 옛 리뷰 결과는 채택되지 않고 orphaned로 남는다. 옛 spec으로 통합된 commit은 int 사슬에 남는다.

#### 결정 (설계가 정하지 않은 칸, 사용자 승인)
1. **정의가 안 바뀐 task는 그대로 진행한다.** 새 인스턴스는 정의 digest가 바뀐 task와 그 `depends_on` 하류만 받는다(§5.4 D-R11 그대로).
2. **확인 전 대기 구간**: worker는 계속 돈다. 새 run-scope verify·review job과 rework 엣지는 시작하지 않는다(§5.2 보류를 job 시작까지 넓힌다). 확인되면 영향받는 task의 실행 중 worker를 즉시 취소한다. 취소된 worker의 늦은 산출물은 채택하지 않는다. 새 attempt는 그 worker의 stop receipt 뒤에만 예약한다(§10.2 지연 유지, INV-4).
3. **이미 통합된 옛 spec commit은 되돌리지 않는다.** int HEAD 위에서 다시 계획한다. 새 spec 기준의 `spec_check`, 통합 verify, review가 결과를 판정한다.
4. **spec 편집이 제어기 전용 int ws에 들어가는 길**:
   - 기록된 int head 대비 변경이 spec artifact 경로 하나뿐이면 `int_moved`가 아니라 `spec.observed`다. commit이든 작업 트리 변경이든 마찬가지다.
   - 수정이 확인되면 제어기가 그 내용을 직접 commit한다. 작성자는 `agent-flow`이고, 원장 먼저 쓰고 그다음 ref를 CAS로 옮긴다. 그 sha는 int 사슬에 들어간다.
   - 다른 경로가 섞이면 지금처럼 `int_moved`다.
5. **상한**:
   - 수정 횟수는 기존 `max_revisions` + `max_revision_acks`다.
   - 실행 수 상한 공식에 수정으로 열리는 라운드를 넣는다. 항은 (1 + `max_revisions` + `max_revision_acks`) × `max_tasks` × (1 + `max_attempts` + `review_rounds_max`)이고, orchestrate는 plan 라운드 항을 곱한다.
   - fuel의 revision 항은 task-scope 인스턴스도 센다.

#### 전이 표 (기대 결과와 시험 이름; 시험은 구현 전에 기준에서 실패해야 한다)
| 시점 | 기대 제어기 결과 | 시험 |
|---|---|---|
| 대기 구간 (A1–A7, O2, 편집 뒤 확인 전) | spec-only 편집이면 `int_moved`가 아니다. Decision은 `wait(spec_delta_pending)`이고, detail에 recorder 명령이 나온다. 새 verify·review job, rework 엣지, 새 attempt가 0개다. 실행 중 worker는 계속 돈다. | `test_rv_pending_spec_edit_is_observed_not_int_moved`, `test_rv_pending_window_starts_no_job_and_shows_the_recorder_command` |
| A1·A2 확인 | revision 엣지를 1건 탄다. 제어기가 spec commit을 하고 그 sha를 사슬에 넣는다. plan rev 다음에 바뀐 task만 새 인스턴스를 받는다. 실행 중 attempt는 취소 기록을 남기고 pgid를 종료한다. 새 attempt는 stop receipt 뒤에만 예약한다. 바뀌지 않은 task의 attempt, 게시, evidence는 유지된다. | `test_rv_confirm_cancels_only_changed_running_tasks_and_keeps_unchanged_ones`, `test_rv_cancelled_late_output_is_never_adopted` |
| A3·A4 확인 | 통합된 commit은 유지된다. A4는 기록된 merge의 ref 이동을 먼저 끝낸다(기존 복구). 그다음 spec commit을 하고, 바뀐 task의 새 인스턴스는 그 HEAD에서 시작한다. 이미 통합됐고 바뀌지 않은 task는 다시 실행하지 않는다. | `test_rv_after_partial_integration_keeps_merged_commits_and_reruns_only_changed_tasks` |
| A5·A6 확인 | 옛 verify·review receipt는 채택되지 않는다(이미 그렇다). 새 verify·review는 새 HEAD에서만 실행된다. | `test_rv_old_verify_and_review_are_not_adopted_after_confirm` |
| A7 확인 | `stale > block`이므로 revision을 탄다. recovery 분류는 그 상태를 abort-only로 보고하지 않는다. | `test_rv_pending_revision_at_done_is_resumable_not_abort_only` |
| `run.done` 뒤 | 수정 확인은 rc 2로 거부하고 아무것도 기록하지 않는다. 안내는 새 run이다(§2.1 C8). | `test_rv_confirm_after_run_done_is_refused` |
| orchestrate 확인 (A1–A7, O2) | revision → spec → survey로 간다. survey의 할당 검사는 stop receipt가 없는 generation에만 막힌다. 그 뒤 findings → plan rev → 위와 같은 바뀐/안 바뀐 분리를 거쳐 새 spec으로 `done`에 간다. | `test_rv_orchestrate_survey_is_not_blocked_by_quiescent_old_slices`, `test_rv_orchestrate_revision_reaches_done_under_the_new_spec` |
| 모든 막힌 상태 | `resume_closed`로 분류한 상태에는 Decision을 바꾸는 출구가 실제로 있다(INV-9). | 아래 전수 열거 시험의 단언 |
| 상한 | `max_revisions` + acks를 모두 쓴 run에서 `worker.started` 수가 공식 상한 이하다. | `test_rv_spawn_bound_holds_with_every_revision_used` |
| 회귀 | A0a, A0b, O1은 지금처럼 새 spec으로 `done`에 간다. fan-out이 없는 그래프의 기존 원장은 `af replay`로 Decision이 바이트 같다. | `test_rv_pre_fan_out_revisions_unchanged`, 재실행 비교 |

**전수 열거 시험** (`next()` 직접 호출, 모델 0회):
- **사건**: task 2개에 대해 다음 사건의 모든 순서를 넣는다. 깊이는 사건당 1회다.
  - 편집 관측, 확인
  - t1·t2 worker 정지
  - t1·t2 게시
  - 통합 기록, ref 이동
  - 제어기 spec commit의 원장 기록과 ref 이동
- **단언** (매 단계):
  - 한 task의 실행 중 attempt는 1개 이하다(INV-4).
  - 취소된 attempt의 산출물은 채택되지 않는다.
  - 확인 뒤 `done`의 spec rev는 확인된 rev 이상이고, 그 내용이 run.done sha의 artifact와 같다.
  - `resume_closed` 상태에는 Decision을 바꾸는 사건이 있다.
  - 실행 수는 상한 이하다.
- **중단 주입**: 새 commit 지점마다 넣는다. 지점은 제어기 spec commit의 기록 뒤 ref 이동 전, ref 이동 뒤 checkout 전, 취소 기록 뒤 pgid 종료 전이다.
- **고장 변형**: 수정마다 하나씩 넣고, 각각 겨냥한 가드가 실패해야 한다.

### 10.4 구현 기록 (2026-11-13, 로컬, 모델 0회)
§10.3의 결정 1–5를 구현했다. 기준 `48043fe`, 시험 commit `a4c1dfd`(구현 전, 기준에서 실패), 구현 commit `8bf640a`. 구현이 §10.3과 다르거나 §10.3이 정하지 않은 점은 다음이다.
- **결정 1(안 바뀐 task 유지)**: task 인스턴스가 속한 plan rev를 task마다 계산한다(`next.rs` `task_base`). SPEC revision이 연 plan rev(`cause: revision`이고 `unchanged_from_rev`가 가리키는 rev보다 `spec_rev`가 크다)는 정의가 같은 task의 인스턴스 — attempt, 게시, evidence, 통합 — 를 거슬러 이어 쓴다. 같은 SPEC rev의 plan revision(C2, §10.2 R1)과 rework 라운드는 지금처럼 모든 task에 새 인스턴스를 준다(R1·O5·O8 불변). 수거(`check_current_task`)도 같은 규칙(`State::generation_kept`)이다. launch 뒤의 revision이 그 task를 유지하는 SPEC revision뿐이면 그 generation은 현재 작업이고, 확인된 SPEC rev의 plan이 아직 없으면 판정을 미룬다(기록 0, 다음 수거에서 다시). 유지된 generation의 handoff는 launch 때의 binding(spec·plan rev)으로 검사하고, 게시는 지금 기록된 int head를 CAS로 확인한다(그 사이 제어기 SPEC commit이 int를 옮겼다). `depends_on` 하류는 첫 단위가 `depends_on`을 거부하므로(P4) 해당이 없다.
- **결정 2(대기 구간과 취소)**:
  - fan_out이 있는 그래프에서 pending delta는 새 시작을 모두 보류한다. 핸들러의 `need`(task·run verify, review, launch, 제어기 int 단계), forward·rework 엣지(`@blocked` 엣지는 제외), `wait`, 그리고 worker나 확인을 기다리는 `unknown_unresolved`·`done_unmet`은 `wait(spec_delta_pending)`이다. 자기 사유가 있는 block(상한, 다른 경로가 섞인 `int_moved`)은 그대로다. fan_out이 없는 그래프는 R11 §5.2 그대로다.
  - 취소는 확인 직후가 아니라 새 plan rev의 첫 fan_out에서 일어난다. 바뀐 task가 무엇인지는 그 plan이 정하기 때문이다. 새 인스턴스의 회전이 연기된(INV-4) task 가운데 generation이 마지막 확인 전에 launch된 것을 `continue`가 취소한다(`State::cancel_due`). 원장에 `attempt.cancelled`를 먼저 쓰고, 그다음 원래 supervisor에 정지를 요청한다(기존 `cancel_branches`의 `signal_supervisor`). supervisor가 process group을 끝내고 stop receipt를 쓴다. stop receipt가 기록될 때까지 매 `continue`가 정지를 다시 요청한다(`observed.cancelled`).
  - stop receipt 뒤 그 generation은 `task.unknown{reason: cancelled}`로 닫힌다. 그 산출물(유효한 final handoff까지)은 읽지 않고, generation 디렉터리는 남는다. task의 새 attempt는 그 stop receipt 뒤에만 예약된다(§10.2 연기 그대로).
  - orchestrate는 survey가 plan보다 앞서서 확인 시점에 바뀐 task를 모른다. survey는 stop receipt가 없는 옛 조각을 기다린다(취소하지 않고 drain).
- **결정 3**: 되돌리지 않는다. 기록됐지만 ref가 옮겨지지 않은 merge(A4)는 SPEC commit 전에 기존 복구 규칙(직전 head에서만 CAS)으로 끝낸다.
- **결정 4(SPEC이 int에 들어가는 길)**:
  - 관측: managed int 관측(`managed::observe_tree`)은 첫 fan_out 뒤에 int ws가 기록된 head와 SPEC artifact 경로에서만 다른지 본다. 비교하는 head는 마지막 head와, 기록되고 아직 옮겨지지 않은 단계가 있으면 그 직전 head다. 다른 곳이 작업 트리·index·untracked뿐이거나, 그 head 위에 SPEC만 바꾼 host commit 하나뿐이면 그 head의 `evidence.tree`를 `clean: true, spec_overlay: true`로 기록한다(새 bool 필드, 없으면 생략). `int_moved`가 아니고, run은 `spec.observed`가 연 대기다.
  - commit: revision으로 다시 들어온 spec 노드는 baseline 뒤 `merge` Decision으로 제어기 SPEC commit을 요구한다(`spec_commit_step`; 그 뒤의 확인은 commit을 하나 더 요구한다). `continue`(`integrate::spec_commit`)는 무균 view에서 int ws의 artifact 바이트로 기록된 head 위에 commit을 만든다. 바이트는 최신 확인 rev 항목과 정확히 같을 때만 쓰고, 아니면 대기다. 작성자는 `agent-flow`, 메시지는 `af spec <run> rev <n>`이다.
  - 순서: `integration.merged{sha}`를 task envelope 없이 원장에 먼저 기록 → int ref CAS → index만 그 commit으로(`read-tree --reset`, worktree는 건드리지 않는다) → 관측. 새 레코드 타입은 만들지 않았다(task 없는 `integration.merged` = 제어기 SPEC commit, 사슬에 들어간다).
  - host가 head 위에 SPEC만 commit해 두었으면 ref를 그 head로 되돌리고(내용은 index·worktree에 남는다) 제어기 commit이 대신한다. host commit은 사슬에 들어가지 않는다.
  - 중단 seam: `AF_TEST_INTEGRATE_PAUSE=recorded:spec|moved:spec`(실패 전용, 기존 seam과 같은 규칙).
- **결정 5**: fuel의 revision 항(`graph.rs`)은 `(max_revisions + max_revision_acks) × Σ_node 가중치`이고 task 노드는 `× max_tasks`다. fan_out 없는 그래프는 값이 같다. af-core 단위 시험의 핀(`max_attempts` 3, `max_plan_revs` 2, `review_rounds_max` 3, `max_revisions` 3, `max_revision_acks` 2)에서 parallel 160 → 220, orchestrate 290 → 350이다(af-core 단위 시험 두 값을 갱신했다). spawn 식은 `orchestrate-mode.md` §3이다. 라운드 항은 (1 + `max_plan_revs`) × (1 + `max_revisions` + `max_revision_acks`)이고, `parallel@1`도 같은 plan collector 라운드가 있어 같은 식이다.
- **orchestrate (F1과 표가 정하지 않은 칸)**:
  - F1: survey(`agent_step`)의 할당 검사는 fan_out 그래프에서 원래 supervisor의 quiescent stop receipt가 없는 generation에만 막힌다.
  - 첫 fan_out 뒤의 survey 보고서 commit: findings probe는 base가 아니라 기록된 int head 대비로 판정한다(병합된 가지는 제어기의 것이다). bound 보고서 commit은 int 사슬에 들어간다. 이것이 없으면 수정 뒤 survey는 `code_changed`나 다음 fan_out의 `int_moved`로 끝난다.
- **표시**: F3·F8 — delta가 pending이면 `status_json.detail`은 어느 Decision이든 recorder 명령을 덧붙인다(모든 그래프). C8 — 끝난 run에 대한 recorder 거부 문구가 새 run(`af start`)을 안내한다(rc 2·기록 0은 원래대로).
- **recovery**: fan-out 분기에서 `task.unknown`도 generation을 닫는다(취소된 generation이 stop 뒤에 Unknown으로 남지 않는다).
- **검증 (2026-11-13, 로컬, 모델 0회)**:
  - guard: 표의 12개 시험(`tests/test_spec_revision_fanout.py`, 매개변수 포함 15개)은 `48043fe`에서 11개가 자기 이유로 실패했고 회귀 guard(A0a·A0b·O1)는 기준에서도 통과한다(바뀌지 않는 동작을 고정한다). 구현 뒤 모두 통과. 중단 e2e 3개(`recorded:spec`·`moved:spec`·`attempt.cancelled`)는 구현 뒤에 더했고 기준에서 모두 실패, `8bf640a`에서 `moved:spec`이 실패해(index가 옛 SPEC blob으로 남음) `a976cdf`가 index를 ref보다 먼저 옮기게 고쳤다. R2·R3는 옛 손실 경로 단언을 새 경로로 바꾸고 INV-4 단언은 남겼다(기준에서 실패, 구현 뒤 통과). R1은 그대로 통과.
  - 전수 열거(`next/revision_interleavings.rs`, parallel@1·task 2개·사건 10개): 순서 160개, 상태 834개, 확인이 든 순서 154개, `resume_closed` 상태 60개를 탐색해 단언 5개 모두 성립. 실행 8.4 s. 기준에서는 "run.done … SPEC artifact rev 1"로 실패.
  - 깨는 변형(af-core): 연기 제거 → 전수 시험 INV-4 실패; SPEC commit 제거 → 전수 시험 done rev 실패; fuel 항 되돌림 → graph 단위 시험 두 값 실패; `task.unknown` recovery 해소 제거 → 전수 시험의 고정 개수만 실패(`resume_closed` 60 → 53, 불변식 단언은 아님).
  - 재실행 비교: fan_out 없는 그래프 원장 122개(core-stage1 101, figure-out 12, bugfix 3, refactor 6; 기준 바이너리가 만든 것)를 `af replay`로 기준·구현 바이너리에서 돌린 Decision 열(rows·checked·edges·final·decisions_sha256·verdict)이 122개 모두 바이트 같다.
  - `cargo fmt --check`, `cargo clippy -D warnings`(af-core·af-cli·af-boundary, all targets) 깨끗. 단위 시험 af-core 86·af-boundary 27·af-cli 71 통과.
  - pytest 전체(`8bf640a`): 기준 집합에서 빠진 것은 `test_session_render`의 live-state 1개(구현이 detail에 pending을 넣어 생김)뿐이었고 `a976cdf`가 고쳤다(그 파일 23개 통과). 실패 3개는 기준과 같은 환경 사유.
  - 미검증: `a976cdf` 바이너리로 한 pytest 전체 1회와 af-cli 쪽 깨는 변형(pytest guard)은 이 기록 시점에 끝나지 않았다. 실제 모델 host 세션, Mac, 한 fan-out 안의 연이은 두 수정, supervisor가 취소 뒤 죽는 경우(e2e), 전수 열거의 orchestrate·R-b.

### 10.5 가지 worker의 provider 오류 닫기 (2026-11-14, 코드보다 먼저 커밋)

**문제**: 가지 worker의 결과에 `provider.error{kind: worker}`가 있으면 `collect_branch`가 시간 초과·종료 원인 검사보다 먼저 아무 기록 없이 Unknown을 냈다. 그래서 `task.failed`가 없고, `instance_work`는 quiescent 정지 + 미해결이라 그 가지를 영구히 Running으로 읽었다. 비소비 범주(`rate_limit`·`overloaded` 등)는 run 수준 provider 오류 슬롯이 `blocked(provider_unavailable)`를 내서 상태가 `[continue]`로 표시되지만, 새 attempt가 없어 슬롯이 풀리지 않고 `continue`의 수거·`instance_spawn`이 모두 거부한다. 실제로 남는 것은 abort뿐이다. 소비 범주(G-P1: `context_limit`·`max_output_tokens`·`invalid_output`)도 같은 지점에서 `task.failed`가 남지 않았다.

**규칙** (사용자 결정, 2026-11-14):
- `collect_branch` 순서: 원래 supervisor의 정지 증명(quiescent) → `signal`·`timeout`(제어기가 죽인 것이 provider 오류보다 우선; timeout이 signal보다 우선) → `provider.error{worker}` → 0 아닌 종료(`crash`) → handoff. boot epoch·namespace 검사는 handoff를 읽기 전 권한 검사다. boot epoch가 다르게 관측되면(2026-11-15, `managed-host-change-stall.md` F5′) 위의 원장 판정을 그대로 하고, 그 밖(깨끗한 exit 0·공급자 보고 오류 없음)은 handoff를 읽지 않고 `task.failed{unknown}`으로 닫는다. namespace만 다르면 아무것도 기록하지 않는다(원래 namespace에서 수거하거나 abort). `provider.error`가 있는 attempt는 exit 0이어도 handoff를 읽지 않고 후보도 만들지 않는다.
- 소비 범주(G-P1): `task.failed{cause: context_limit|max_output_tokens|invalid_output}` → 그 가지가 새 attempt·generation으로 재시도하고 `max_attempts`(`attempt_cap`)에 센다. 한 attempt에 소비 범주 오류가 있으면 비소비 오류가 함께 있어도 소비가 우선한다.
- 비소비 범주: `task.unknown{reason: provider_error}`로 그 generation만 닫는다(attempt 비소비, 새 generation 없음, 산출물 미독). `instance_work`는 이를 `blocked(unknown_unresolved)`(abort-only)로 읽는다. 원인(범주)은 같은 attempt의 `provider.error` 레코드에 남는다.
- fold의 provider 오류 슬롯(run 수준 `provider_unavailable`)은 fan_out 그래프의 worker·task 슬롯을 세지 않는다. 가지의 provider 오류는 가지 자신의 기록(`task.failed`·`task.unknown`)으로 판정한다. fan_out 없는 그래프의 슬롯(단일 managed·reviewer·planner)은 그대로다.
- `task.unknown.reason`에 `provider_error`를 더한다(닫힌 enum 확장: 기존 원장은 그대로 읽히고, 옛 바이너리는 `provider_error`를 담은 새 원장을 `ledger_corrupt`로 닫는다 — fail-closed). recovery의 가지 해소(`task.unknown`이 generation을 닫는다)는 이미 있다.
- 단일 managed 경로(task 1·child 1)는 provider 오류에 대해 바뀌지 않는다(provider 오류 → 그대로 Unknown, abort-only). boot epoch가 다르게 관측된 깨끗한 exit 0 stop은 `task.failed{unknown}`으로 닫는다(2026-11-15, F5′; AbortOnly).
- 판정에 쓰는 오류는 공급자가 직접 보고한 것(`provider_reported`: `observed_from ∈ {result, transcript, stderr}`)뿐이다. CLI가 스스로 재시도해 성공한 호출의 `api_retry` 관측은 worker를 끝낸 것이 아니다. 어댑터가 "응답을 시작했는데 결과 없이 비정상 종료"로 추정한 `response_incomplete`(`observed_from: exit_code`, §5 규칙 (iv))는 공급자 보고가 아니라 worker가 죽은 것이다(사용자 결정, 2026-11-14). 두 관측은 판정·범주 표시에 넣지 않고, 그 attempt는 exit 0이면 handoff로, 0 아닌 종료면 `task.failed{cause: crash}`(재시도, `max_attempts`에 센다)로 간다. 공급자가 직접 보고한 비소비 오류는 위 규칙대로 `task.unknown{provider_error}`다.
- 복구 안내: 닫힌 가지는 복구 class·exits를 덮어쓰지 않는다. class·exits는 언제나 지금 Decision 자신의 것이다(blocked 사유는 한 번에 하나씩 보인다). `unknown_unresolved`는 stop 증명이 없는 generation이 있거나 닫힌 가지가 그 자리에서 run을 막으면 abort-only `[abort]`다. 닫힌 가지를 푸는 것은 확정된 SPEC 또는 plan 개정(새 fan_out invocation이 그 task에 새 attempt를 주거나 plan에서 뺀다) 하나뿐이고, 다른 사유(`leader_status_drift`·`int_moved`·`decision_cap`·`gate_unavailable` 등)의 출구가 그 개정으로 이어질 수 있어서 덮어쓰지 않는다. 덮어쓰는 규칙은 차수마다 반례가 나왔다(예: t1 닫힘 → t1을 바꾸는 SPEC delta를 이미 confirm → `continue` 전 leader 편집 → `leader_status_drift`: `continue --approve`가 drift를 풀면 기록된 delta가 stale(spec) 개정을 일으켜 t1이 풀린다. `[approve, git]`가 맞는데 `[abort]`로 지웠다. `int_moved`+미확정 delta도 git 복원→confirm→개정으로 풀린다). 닫힌 가지는 detail로만 알린다: `status`의 `recovery.detail`·`status_json.detail`·live `detail:`이 막은 사유의 안내 뒤에 "branch <t>: its worker's provider error (<category>) closed attempt <n> as unknown … unless a SPEC or plan revision gives it a new attempt (or drops it), the run ends at unknown_unresolved, where abort is the only exit"를 붙인다. live의 `pending:` 줄·확인 안내는 닫힌 가지 문장이 대신하지 않는다(own detail이 이미 delta의 recorder 명령인 `approval_unavailable`·delta 대기는 그대로 중복을 피한다). `recovery.state: managed_unknown` 태그는 stop 증명이 없는 generation이면 main처럼 막은 사유와 무관하게 붙고(단일 managed 경로 불변), 닫힌 가지만 있으면 abort-only일 때만 붙는다. 닫힌 가지 판정(`State::provider_closed`)은 `instance()`와 같은 인스턴스 정체성(그 task의 task_base, 마지막 인스턴스 시작, work 노드의 최신 예약)으로 한정한다: task id만 보면 개정으로 새 인스턴스를 받은 task의 옛 generation을 계속 닫힌 가지로 본다.
- abort-only는 Decision이 `unknown_unresolved`일 때만이다. 닫힘 판정(`State::provider_closed`)은 `instance()`와 같은 현재 인스턴스 정체성(그 task의 task_base, 마지막 인스턴스 시작, work 노드의 최신 attempt)으로 한정한다. `instance_work`와 같은 기준을 별도로 구현한 것이라 둘이 어긋나면 안 된다(개정이 task를 바꾸거나 빼서 새 인스턴스·attempt가 생기면 풀리고, 개정 뒤 유지된 인스턴스(`unchanged_from_rev`)는 계속 닫힘이다). recovery·status detail은 `provider_closed`를, `instance_work`는 같은 기준의 자기 판정을 쓴다.
- **replay**: 이 변경은 kit 버전 안에서 "같은 원장 → 같은 Decision"을 한 경우에서 바꾼다 — fan_out 그래프에서 가지 worker의 비소비 provider 오류가 있고 아직 닫히지 않은 옛 원장(이 저장소의 시험·golden에는 없다)은 `blocked(provider_unavailable)` 대신 `unknown_unresolved`/`spawn`을 낸다. 거짓 `[continue]`를 없애는 방향의 의도된 변경이다.
- **남은 틈 → 해결(2026-11-15, `docs/design/proposals/managed-stop-order.md` A′)**: 예전에는 `managed.stopped`를 먼저 쓰고 `provider.error`·`worker.exited`를 개별 append로 뒤에 써서, 그 사이에 supervisor가 죽으면 quiescent 영수증만 남고 오류 기록이 없었다. 그러면 `collect_branch`가 **exit 0과 provider 오류가 함께인 worker의 handoff를 후보로 게시**할 수 있었다(하니스 시나리오 E와 재현 원장 `tests/fixtures/harness/known_gap_supervisor_crash.ledger.jsonl`, 구 순서의 증거). 이제 supervisor는 `provider.error`* → `cost.call` → `worker.exited` → `managed.stopped` 순으로 쓴다(stop receipt = 커밋 표지, 단일 경로도 같다). 각 append는 다음 append 전에 영속되므로 어느 crash prefix든 stop이 없거나(미증명, Unknown) 오류·종료가 모두 있다. af-core·원장 형식 변경 없음. 업그레이드 전에 진행 중인 run은 끝낸다(운영 규칙; `worker.exited` 요구 + recovery 변경안 B는 하지 않음).

**넘긴 것(별도 설계, 안 2)**: 비소비 worker 오류의 자동 재시도(`attempt.reserved{cause: provider_retry}`, `provider_retry.max`·backoff, 슬롯 attempt 이동)는 단일 managed 경로와 가지에 공통으로 한 번에 설계한다. 지금 worker용 provider 재spawn은 코드에 없다(reviewer만 있다). 그때까지 비소비 worker 오류는 abort-only이고 상태 표시가 그것을 거짓 `[continue]` 없이 말해야 한다.

**guard 계획**: af-core 단위(소비→`task.failed` 뒤 새 attempt, `max_attempts` 소진 시 `attempt_cap`; 비소비→`task.unknown` + `unknown_unresolved`·abort-only 분류·`provider_unavailable` 아님; fan_out 밖 슬롯 불변), af-cli e2e(`claude` fixture worker가 error result를 출력: 소비·비소비·timeout 우선·exit 0 + error의 후보 없음·`continue` 수거 멱등). 기존 원장 replay 불변은 이 저장소 시험의 fixture·golden 전체로 확인한다.
- **후속(기존 불일치, 이번 범위 밖)**: 단일 managed 경로에서 stop 증명이 없는 generation 옆에 `leader_status_drift`가 먼저 골라지면 `recovery`에 `state: managed_unknown`과 abort 문구가 붙지만 `exits`는 그 사유의 `[approve, git]`로 어긋난다(main부터의 동작이다. 3차에서 고쳤다가 단일 경로 불변이 우선이라 되돌렸다).
- **후속(기록만)**: 개정으로 닫힌 가지가 풀리는 길의 종단 e2e(`spec confirm` → 새 fan_out → attempt 2)가 없다(단위는 새 인스턴스·plan에서 빠짐·새 attempt를 각각 고정한다). live의 `pending:` 줄 보존은 단위만 있고, owner 세션 바인딩과 미확정 delta·`int_moved`를 한 fan-out run에 만드는 e2e fixture가 없다. 비원자 append 틈은 위 항목에서 해결됐다(A′).
