# §10 개정 제안 — 워크플로 = Composition Graph (조립형 워크플로)

상태: **r0, 적대적 리뷰 전**. 정본(`docs/design/agent-flow-v2-design.md` v2.3)은 수정하지 않는다. 적대적 리뷰 2건 뒤 반영 여부를 정한다.
입력: 정본 §1·§2·§3·§4·§5·§6·§8–§9·§10–§11·§13·§15·§17·§18.2·§20, `AGENTS.md`, r2(`stage1-gaps-recommendation.md`; evidence 타입·`execution: ci`·D16/D17·G23 receipt/adoption 분리·C9 "필수 gate는 run 수준 완료 계약"), 대응표 `docs/regression-ledger/v2-mapping.md`의 `graph-invariant` 행(#38·#178·#224·#287·#406·#182·#55)과 workflow-pin·routing·gates 영역, v1 `workflows/*.yaml` 6종과 `tests/test_phase_workflow.py:455-560`·`test_runner_smoke.py:3399,4846`(읽기 전용). `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**사용자 요구(원문 취지)**: "프로덕트 레벨로 하네스를 구축·개발하려 한다. 확장성이 레고처럼, LangGraph처럼 조립 가능했으면 좋겠다. 구성이 자유롭게." → 노드(단계·스킬·gate·리뷰·사람 승인·서브그래프·병렬 분해)와 엣지(조건 라우팅·루프·병합)를 사용자가 조립하고, 조립한 워크플로를 공유·버전 관리·측정할 수 있어야 한다.

**이 제안이 바꾸는 것**: §10.1의 `core: [SPEC, PLAN, EXECUTE, INTEGRATE, VERIFY] + modifiers` 선형 모델을 **정적 유향 그래프**로 일반화한다. §4.1 run 상태 기계는 그 그래프 하나(`core-v2`)의 투영이 된다. 바꾸지 않는 것: INV-1~6, 원칙 1·2·6, §0.3(LangGraph·Temporal 비도입 — 개념만), `blocked` 복구 계약, lifecycle 면제 4동사, 사전 차단 2규칙, 자기 신고 증거 금지, 실행 파일 4등급, §10.2의 B/C/D arm(v1 그대로)과 L1/L2 정의(§17).

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 절 |
|---|---|---|
| K1 | composition = **정적 그래프**(노드·엣지·진입·단일 `done`). run 시작 시 그래프·subgraph·node type·skill 전체를 bundle로 복사해 원문 바이트 digest로 pin. 실행 중 구조 변경 없음. 런타임에 모양이 정해지는 것은 `fan_out`의 **인스턴스 수**(plan rev의 task 목록) 하나뿐 | §2·§4·#224 |
| K2 | `next()`는 **그래프 해석기**다. 입력은 ledger 바이트 + pin된 policy(그래프 포함). 엣지 조건은 ledger fact에 대한 **닫힌 문법의 순수 술어**(시계·env·git·LLM 없음; 시간은 ledger에 기록된 ts끼리만 비교) | §2.3·§7.1·INV-1 |
| K3 | 라우팅의 1차 수단은 노드 kind가 **고정 집합**으로 내는 route key(제어기가 fact에서 계산). 술어 엣지는 같은 key 안의 세분화이며 **순서 있는 first-match + 필수 default**로 전역성을 구성적으로 보장한다(배타성 증명 불필요) | §2.3 |
| K4 | 노드 kind는 닫힌 코어 집합(`spec·plan·agent_step·test_first·verify·review·spec_check·approval·fan_out·integrate·ci_watch·exec·subgraph·exit·done`). 확장은 (a) `exec` 플러그인 노드(실행 파일 4등급 중 하나, sandbox 안, 닫힌 receipt 스키마) (b) `subgraph`(digest pin, 타입 있는 비구조 파라미터) (c) `agent_step`에 붙는 skill. **in-process 코드 플러그인 없음**, 모델 CLI를 띄우는 kind는 `agent_step`·`review` 둘뿐(§16.2 비용 커버리지·#25 독립성) | §4.2·§4.4 |
| K5 | `done`의 전제 집합(필수 gate 전부 `evidence.verify` green ∧ `evidence.spec` ∀criteria ∧ 독립 reviewer 2+ approve ∧ integrity)은 **kind에 고정**되어 그래프가 편집할 수 없다. profile 필수 gate를 소비하는 `verify` 노드가 모든 경로에 없으면 validator 오류(r2 C9) | §2.5·§5 V09·V10 |
| K6 | 상태는 ledger뿐. 새 레코드 `node.entered`·`node.exited`·`edge.taken`(+ r2의 `node.adopted`). `node_invocation = (run, path, seq)`; 재진입(역방향·self-loop·attempt+1·subgraph 재호출)은 새 invocation, 이전 adoption 무효, receipt는 sha 결속 캐시로 조건부 재채택(G23 그대로) | §3 |
| K7 | 루프 상한은 v1 collector 규칙의 일반화: 모든 순환은 **rework 엣지**(kind가 정한 rework key로 collector 노드에 들어가는 엣지)를 지나야 하고 collector마다 `rounds_max`가 있다. 순차 전진(`default`·forward key)은 round가 아니다(#406). `ci_watch`의 event 루프만 cap 면제(#287 예외를 엣지 class `event`로 명시). 전역 안전망 `policy.max_node_invocations` | §2.4·§5 V07 |
| K8 | 측정 단위는 **그래프 digest**. `eval_status ∈ {candidate, measured, default, optional, retired, inconclusive}` + 프로젝트 로컬 그래프의 `custom`. `default`는 #409 사전등록 가설 통과만. `optional`·`custom`은 명시 `--composition`으로 실행 가능(배너·pin 기록), `candidate`는 harness principal만. L1-min/L1-crit는 그래프를 쓰지 않고(§17 "ledger 불필요") L2 = `core-v2@1` digest, B/C/D = v1 YAML 불변 | §6 |
| K9 | 1단계부터 `next()`를 해석기로 짓되 로드 가능한 그래프는 kit 내장 `core-stage1` 하나(사용자 그래프·registry·`exec`·subgraph는 5단계, `fan_out`은 3단계, `ci_watch`는 6단계). 이유: invocation id·`edge.taken`을 나중에 넣으면 ledger schema 변경(N-1 호환 §15)이 되고, #38·#178·#224 guard가 1단계 guard라 해석기 없이 "임의 그래프 검증만 5단계"가 성립하지 않는다 | §9 |
| K10 | v1 YAML은 1:1 변환이 아니라 **의미 보존 재작성**이다. phase·routes·`pause_after`·`multi_review`·skills·gates·fix collector·`completion_disposition`은 표현 가능, `required_markers`·marker gate·`worktree`/`run-start` phase·`merge` phase는 **의도적으로 불가**(자기 신고·제어기 흡수·DONE 후 표면). `pr-watch` 루프는 6단계 `ci_watch`. §10.2 "1:1 변환 철회"는 유지된다 | §8 |

---

## 1. 요구와 제약

### 1.1 조립형이 뜻하는 것 (사용자 요구 → 설계 요구)
| # | 요구 | 이 제안에서 |
|---|---|---|
| C1 | 노드 종류: 단계(에이전트 턴)·스킬·gate·리뷰·사람 승인·서브그래프·병렬 분해 | §2.2 kind 표. 스킬은 노드가 아니라 `agent_step`에 붙는 속성(실행 증거가 필요한 절차 스킬은 `test_first`처럼 kind가 됨) |
| C2 | 엣지: 조건 라우팅·루프·병합 | §2.3 route key + 술어, §2.4 루프 상한, `fan_out`(병합 포함) |
| C3 | 조립한 워크플로의 공유·버전·측정 | §4.1 선언형 YAML(digest·version), §4.3 subgraph 재사용, §6 그래프 단위 eval_status |
| C4 | 레고 — 조각의 규격이 맞으면 어디든 끼운다 | 노드의 `requires/produces`(evidence 타입)와 `emits`(route key 집합)가 규격. validator가 끼움 가능성을 정적으로 판정(§5 V08) |
| C5 | LangGraph — 상태 그래프·조건 엣지·서브그래프·체크포인트 | 개념만 차용(§0.3). 체크포인트 = ledger(§3), 상태 = ledger projection, 조건 엣지 = 닫힌 술어. 라이브러리 비도입 |

### 1.2 지키는 제약 (변경 불가)
- INV-1·INV-2: `next()` 입력 = ledger 바이트 + pin된 policy(그래프 정의 포함). 술어는 ledger fact만 읽는다. LLM 판단이 라우팅에 필요하면 **노드가 fact를 기록**(예: `review`의 verdict는 제어기가 reviewer subprocess 산출물을 파싱해 `evidence.review`로 기록 — #28·#34 규칙 그대로)하고 엣지는 그 fact를 읽는다.
- 원칙 1: gate 입력은 harness/profile이 고정한 것만. 그래프가 `exec` 노드를 아무리 붙여도 **profile `gates[]`에 선언되지 않은 실행 결과는 라우팅 전용**이지 gate 입력이 아니다(§4.2 T2). 에이전트 선언(criteria 문구·plan·spool)은 라우팅에만.
- 원칙 6·R8: 자유 조립은 허용, `default` 승격은 #409 통과만. 미측정 그래프는 실행 가능 여부를 상태로 명시(§6.3).
- §0.3: LangGraph·Temporal 비도입. 이 제안의 해석기는 §6 `af` 안의 순수 함수 + `continue`의 효과 실행이다.
- AGENTS.md "하지 않을 것": 사전 차단 2규칙·lifecycle 면제 4동사 불변(새 동사 `composition validate`는 일반 명령, §4.5). 자기 신고(marker·prose·`.finished`) 불인정 → v1 `required_markers`는 이관하지 않는다(§8.2). 실행 파일 4등급 → `exec` 노드는 등급 선언 필수(§4.2). 메모리 엔진 없음 → 노드 kind에 recall·memory 없음.
- 회귀 계약(대응표 `graph-invariant`): #224 pin·실행 중 교체 금지·무효 pin은 `blocked(bundle_invalid)`·승인 금지, #287·#178·#406 도달성·완료 도달·route key 일치·재작업 상한·순차 전진 비산입, #38·#55 진입점 간 판정 동일·단일 loader, #182 rejection route가 있으면 collector 집합이 비지 않음, #206·#324·#300 unknown key·route target·중복 키 거부, #3 재진입 artifact 무효(G23), #255·#130 gate는 all phase·CI 유예 없음(1단계).
- §17 arm 매핑: L1-min/L1-crit(그래프 없음)·L2·B/C/D 불변. 새 그래프는 R 메뉴 변경 = treatment 변경(에픽 D10)이라 R2로 별도 사전등록.

---

## 2. 그래프 모델

### 2.1 정의
`Graph = (id, version, nodes, edges, entry, policy_defaults)`. 노드는 `(name, kind, params, scope, phase)`, 엣지는 `(from, key, when?, to)`. `kind: graph`는 정확히 하나의 `done` 노드를 가진 run 수준 그래프, `kind: subgraph`는 `exit` 노드들로 끝나는 재사용 조각이다. 그래프는 **로드 시 정적으로 전개**된다(subgraph 인라인, 파라미터 치환) — `next()`가 보는 것은 전개된 그래프의 digest이며 bundle에는 원문과 전개본 둘 다 들어간다(`bundle.pinned.graph = {id, version, digest_source, digest_expanded, node_types{name: digest}, subgraphs{id@version: digest}, eval_status}`).

**실행 중 유일한 동적 형상**: `fan_out`이 pin된 plan rev의 task 목록만큼 task-scope subgraph 인스턴스를 만든다(R4 "병렬 분해 여부는 에이전트가 판단"은 **데이터**(plan)로 들어오고 **구조**(그래프)는 그대로다). 인스턴스 path는 `…/fan_out[<task_id>]/<node>`.

**스코프**: `run`(기본) | `task`(fan_out 안에서만). task-scope 노드는 run-scope fact를 읽을 수 있지만 run-scope fact를 만들지 못한다(validator V12). evidence는 scope 키 `(run, task?, node_invocation)`를 가진다.

### 2.2 노드 kind (코어, 닫힌 집합)
| kind | 실행 주체 | requires (현 scope) | produces | emits (route key, 고정) | rework key | 내부 blocked(엣지 아님) | 단계 |
|---|---|---|---|---|---|---|---|
| `spec` | 제어기(+에이전트 작성) | — | `spec.baselined` | `baselined` | — | — | 1 |
| `plan` | 제어기 validator(+에이전트 `plan submit`) | `spec.baselined` | `plan.validated(rev)` | `validated` | — | `max_submissions`(기본 5) 초과 → `rework_cap` | 1 (`max_tasks: 1`) · 3 (N) |
| `agent_step` | worker(모델 CLI) 또는 1단계 bound host 세션 | kind param으로 선언(기본 `spec.baselined`) | `worker.*`, `evidence.tree`, spool(untrusted) | `exited` | — | attempt 상한(`policy.max_attempts`) → `rework_cap`; budget·timeout·unknown은 §4.1 그대로 | 1 |
| `test_first` | 제어기 probe(§9 G3) | `evidence.tree` | `evidence.test_first` | `green` · `missing` | `missing` | `gate_unavailable` | 1 |
| `verify` | 제어기, verify Landlock profile, 대상 sha clean checkout | `evidence.tree` | `evidence.verify`(gate), run scope면 `evidence.integrity`도 | `green` · `fail` · `invalid` | `fail` · `invalid` | `gate_unavailable` | 1 |
| `review` | 제어기가 띄운 reviewer subprocess 2+ | `evidence.tree`(+ 그 sha의 `evidence.verify`) | `evidence.review` | `approve` · `request-changes` | `request-changes` | `review_unavailable`; verdict round 상한 `policy.review_rounds_max` → `review_cap`(#178, kind 내부) | 1 |
| `spec_check` | 제어기(`verify-done` 매핑) | `evidence.verify`, `evidence.spec` | `spec.checked` | `met` · `unmet` | `unmet` | — | 1 |
| `approval` | 사람 / harness / CI principal | param `display`(artifact ref) | `approval.<kind>` | `approve` · `reject` · `skipped` | `reject` | `approval_unavailable`(CI principal에서 `ci: block`, 또는 timeout fact) | 1 |
| `fan_out` | 제어기 dispatcher(`run-tasks`) + join | `plan.validated` | task별 `ws.allocated`·subgraph 산출, `integration.*`는 아님 | `joined` | — | task subgraph의 내부 blocked가 run을 block | 3 |
| `integrate` | 제어기, integration ws | `fan_out.joined` 직후만 | `integration.merged` · `integration.conflict` | `merged` · `conflict` | `conflict` | `io` | 3 |
| `ci_watch` | 제어기 관측(`continue`) | `integration.merged` 또는 run-scope `evidence.tree` | `evidence.ci` | `green` · `merged` · `comments` · `ci-failed` · `closed` · `error` · `skipped` | `comments` · `ci-failed`(**class event**) | `pending`은 wait(엣지 아님) | 6 |
| `exec` | 제어기가 띄운 분류된 실행 파일(§4.2 T1/T2), verify profile sandbox | node type 선언 | `evidence.exec {node_type, digest, exit, receipt}` | `ok` · `fail` (+ node type이 선언한 닫힌 `verdict` enum) · `unavailable`(선택 노드만) | `fail` | 필수 노드 `unavailable` → `gate_unavailable` | 5 |
| `subgraph` | (로드 시 전개) | 전개된 노드가 결정 | — | subgraph의 `exits[]` | — | — | 5 |
| `exit` | — (subgraph 종단) | — | — | — | — | — | 5 |
| `done` | 제어기 | **고정**: ∀ profile 필수 gate `evidence.verify(green)`@int HEAD ∧ ∀criterion `evidence.spec` ∧ `evidence.review` approve 2+ ∧ (`evidence.integrity.ok` ∨ `policy.integrity=warn`) ∧ `evidence.tree`(미커밋 0) | `run.done` | — | — | — | 1 |

- `blocked`·`aborted`는 **노드가 아니다**(§4.1의 overlay). `blocked`는 활성 invocation 위에 얹히고 `resume_to`는 그 invocation이다. 출구는 `continue`(관측 fact 기록 → `next()` 재계산) 하나, 모든 사유에서 복구 명령 통과(§6).
- 그래프가 선언한 차단: 엣지 target으로 의사 노드 `@blocked`를 허용한다(v1 `block` target 11곳의 이관 경로). 기록은 `run.blocked(reason=graph_declared, node, key)`, `approval_command` 없음, `continue`는 같은 invocation을 재평가(같은 key면 유지) → 사용자는 `abort`하거나 fact를 바꾼다. **D-G2**.
- `emits`는 kind에 고정된다. 노드 param으로 key를 늘리거나 줄일 수 없다(`exec`의 `verdict` enum만 node type 선언에서 온다). 제어기만 key를 계산하므로 worker의 `verdict:` 줄·spool은 key가 아니다(#102·#206). `review`의 verdict 파싱은 reviewer subprocess 산출물에 대한 v1 규칙(코드펜스 무시·fail marker 우선, #28·#34)이다.
- `agent_step.workspace ∈ {integration, task}`: 1단계는 `integration`(bound int ws, 단일 세션), 3단계 task-scope는 `task`. `agent_step.skills[]`(name@sha, prompt 주입)과 `prompt_ref`(bundle 안 파일)는 render 입력이다. `collector: true` + `rounds_max`는 §2.4.
- `verify`는 항상 profile `gates[]` **전부**(`--phase all`, #130·#138)를 대상 sha에서 돌린다. 노드가 gate 부분집합을 고를 수 없다(원칙 1·C9). `execution: ci` 필수 gate도 1단계 로컬 실행(r2 D4). task scope면 task HEAD, run scope면 int HEAD.

### 2.3 엣지와 조건 술어 (닫힌 문법)
```yaml
edges:
  - {from: verify_run, key: green, to: review_run}                       # 무조건
  - {from: plan, key: validated, when: "fact(plan.validated).task_count > 1", to: fan_out}
  - {from: plan, key: validated, to: single}                             # 같은 key의 마지막 = default(필수)
routes:            # 무조건 엣지의 sugar. 로더가 edges로 정규화한다
  review_run: {approve: spec_check, request-changes: plan}
```
- 같은 `(from, key)`의 엣지는 **선언 순서 first-match**이고 마지막은 `when` 없는 default여야 한다(V04). 전역성은 구성으로 보장되고 배타성은 필요 없다 → 결정성은 순서에서 나온다(INV-2). "배타성 증명" 대안은 술어 도메인이 열려 있어 일반적으로 판정 불가라 기각.
- 문법(EBNF):
  ```
  guard   := expr
  expr    := term | expr "and" term | expr "or" term | "not" term | "(" expr ")"
  term    := fact_ref op literal | fact_ref ".exists" | count_ref op INT | policy_ref op literal
  fact_ref:= "fact" "(" TYPE ")" [ "." FIELD ]          ; 현 scope·현 invocation 창(node.entered 이후)의 최신 trusted fact
  count_ref:= "count" "(" TYPE [ "," "since=" ("entry"|"run") ] ")"
  policy_ref:= "policy" "." KEY                          ; pin된 policy
  op      := "==" | "!=" | "<" | "<=" | ">" | ">="
  literal := INT | BOOL | STRING(enum 값만)
  ```
  - `TYPE`은 제어기가 쓰는 trusted 타입만(`spec.*`, `plan.*`, `evidence.verify|test_first|review|spec|integrity|ci|exec|tree`, `integration.*`, `approval.*`, `leader.observed`, `node.*`). **`evidence.command`(untrusted)·spool은 참조 불가**(#102·#326). `FIELD`는 레코드 스키마에 있는 스칼라만.
  - 창(freshness): 기본은 현 invocation 진입 이후 fact(#3). `since=run`은 명시 opt-in. 이전 invocation의 fact를 암묵으로 읽는 경로는 없다.
  - 시간: 문법에 `now`가 없다. 시간 조건은 ledger ts 비교만 — `approval` timeout은 `continue`가 기록하는 관측 레코드의 ts와 `node.entered.ts` 차이를 kind 내부에서 계산해 `approval.expired` fact를 남기고 그 fact로 block한다(INV-1 그대로; 시계는 `continue`가 읽고 `next()`는 읽지 않는다). **D-G9**.
  - 파싱·타입 검사는 로드 시(V13). 런타임 평가 오류는 존재하지 않는다(미지 타입·필드는 로드 거부).

### 2.4 루프 상한
- 엣지 class는 선언이 아니라 **도출**된다: `rework`(from kind의 rework key로 `collector: true` 노드에 들어감), `event`(`ci_watch`의 `comments|ci-failed`가 `ci_fix` 역할 노드로 들어감), `retry`(kind 내부 attempt 재시도, 엣지 아님), `forward`(그 외).
- 규칙(v1 #178·#287·#406 일반화): 전개된 그래프의 **모든 순환은 rework 엣지를 ≥1 포함**해야 한다. 예외는 `event` 엣지만으로 이루어진 순환뿐이며 그 순환은 `ci_watch`를 지나야 한다(#287 "pr-watch 예외는 comments·ci-failed edge에만"). `event` 순환에 다른 역방향 엣지가 섞이면 그 순환은 예외가 아니다(v1 `test_the_pr_event_loop_exemption_does_not_hide_other_cycles_through_pr_watch`).
- 카운터: `edge.taken {from, key, to, class, collector, scope, round}`. round = 같은 `(collector, scope)`로 들어간 rework 엣지 수(run 시작부터, 리셋 없음 — v1 "target별"). `round ≥ collector.rounds_max` → `blocked(<reason>)`: 엣지의 from kind가 `review`면 `review_cap`, `spec_check`면 `plan_revs_exhausted`, 그 외 `rework_cap`. `default`·forward key로 들어가는 진입은 세지 않는다(#406 F13).
- `review` kind 내부 verdict round(`policy.review_rounds_max`, `review_cap`)와 collector round는 별개 상한이다 — 전자는 §9의 kind 성질, 후자는 그래프 성질. 둘 다 blocked는 fix round·attempt를 소비하지 않는 사유(`gate_unavailable`·`leader_*`·`repo_metadata_tampered`)와 구분된다.
- 전역 안전망: `policy.max_node_invocations`(기본 200, task 인스턴스 합산) → `blocked(graph_fuel)`. 상한 도달은 차단이지 통과가 아니다(#178 "cap은 통과 조건이 아니다").
- 새 `blocked` 사유 4개(`rework_cap`·`graph_fuel`·`approval_unavailable`·`graph_declared`)는 §6·§12 고정 enum에 추가하며 **전부 복구 명령 통과**, approval_command 없음. **D-G8**.

### 2.5 종료
- `done` 하나, 나가는 엣지 없음(V06). 전제는 kind 고정(§2.2)이고 `disposition: handoff|pr`(v1 `completion_disposition`)만 param. `pr`은 DONE 후 int 브랜치 push(§7.4) — push·leader ff·merge는 **run 밖**이며 노드가 아니다(G14·#225, 6단계 재판정).
- subgraph의 종단은 `exit {name}`이고 부모가 `exits[]`를 key로 받는다.

### 2.6 §4.1 run 상태 기계 = 기본 그래프 하나
`core-v2@1`(3단계 이후 candidate):
```yaml
id: core-v2
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, collector: true, rounds_max: policy.max_plan_revs}
  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-core@1}}
  integrate:  {kind: integrate, phase: integrating}
  verify_run: {kind: verify, phase: verifying, scope: run}
  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: fan_out}
  fan_out:    {joined: integrate}
  integrate:  {merged: verify_run, conflict: fan_out}      # conflict: ready로 돌아간 task만 gen+1 새 ws
  verify_run: {green: review_run, fail: plan, invalid: plan}
  review_run: {approve: spec_check, request-changes: plan}
  spec_check: {met: done, unmet: plan}
```
```yaml
id: task-core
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
  verify: {green: ok, fail: work, invalid: work}
```
(`task-tdd@1` = `work → test_first → verify`; `missing → work`. 구조를 바꾸는 파라미터는 없으므로 TDD 여부는 subgraph 선택으로 표현한다, §4.3.)

| §4.1 상태/전이 | 그래프 요소 |
|---|---|
| `created → spec_pending` | `start` → `node.entered(spec)` |
| `spec_pending → planned` (criteria≥1 ∧ verifier 1개) | `spec.baselined` → `plan` |
| `planned → executing` (`plan.validated`) | `plan.validated` → `fan_out` |
| `executing → integrating` (∀task evidenced) | task subgraph 전부 `exit(evidenced)` → `fan_out.joined` → `integrate` |
| `integrating → executing` (conflict, 새 ws base=int HEAD) | `integrate.conflict` → `fan_out` 재진입(새 invocation; ready task만 재할당) |
| `integrating → verifying` (merged ∧ verify.rerun=0) | `integrate.merged` → `verify_run` |
| `verifying → done` | `verify_run.green → review_run.approve → spec_check.met → done`(done 전제는 kind 고정) |
| `verifying → planned` (unmet ∧ plan_rev < max_plan_revs) | `spec_check.unmet → plan`(collector round, cap → `plan_revs_exhausted`) |
| `verifying → blocked(review_cap)` | `review` kind 내부 |
| `* → blocked(...)`, `blocked → resume_to` | overlay; `resume_to` = invocation |
| `* → aborted` | `abort` 동사, 노드 아님 |

`status_json.current_phase`는 활성 run-scope invocation의 `phase` 라벨이다(v1 바이트 호환 §5 유지; task 인스턴스가 돌 때는 `executing`). 즉 §4.1은 이 그래프의 투영이며 정본 반영 시 §4.1은 "`core-v2`의 투영"으로 재서술한다.

**1단계 그래프 `core-stage1@1`**(§20 1단계 범위: int ws 단일 bound 세션, task ws 없음): `spec → plan(max_tasks: 1) → work(agent_step, workspace: integration, collector, rounds_max: policy.review_rounds_max) → verify(run) → review(run, 2+) → spec_check → done(disposition: pr)`; rework: `verify.fail|invalid → work`, `review.request-changes → work`, `spec_check.unmet → plan`. 1단계에 `plan` 노드를 두는 이유: §6 `plan submit`·`plan.validated`·`plan_rev` 무효화가 1단계 ledger 타입에 이미 있고, `max_tasks: 1`로 §4.2 task 상태를 1개로 고정하면 3단계 전환이 param 변경 + `fan_out` 삽입뿐이다. **D-G12**.

---

## 3. 상태·재진입 (R2·G23)

### 3.1 ledger가 유일한 checkpoint
새 레코드 타입(§5 집합에 추가, schema 1에 1단계부터 — **D-G10**):
- `node.entered {invocation, path, kind, scope, task?, cause: start|edge.taken(seq)|resume}` — `resume`는 crash 복구로 같은 invocation을 다시 활성화할 때(새 invocation 아님).
- `node.exited {invocation, key, facts[seq]}` — key 계산 근거 레코드 seq 열거(감사 I3).
- `edge.taken {from, key, to, class, collector?, round?, invocation_from, invocation_to}`.
- `node.adopted {node_invocation, receipt_ref, sha}`(r2 G23 그대로).
- `bundle.pinned.graph`(§2.1) — 새 타입이 아니라 기존 `bundle.pinned`의 필드.
projection(`status.json`)은 활성 invocation 집합·round 카운터·`resume_to`를 ledger에서 재계산한다. 프로세스 메모리·대화 이력에 있는 상태는 없다(원칙 3).

### 3.2 node invocation id
`invocation = (run_id, path, seq)`. `path`는 전개된 그래프의 정적 경로(`core-v2/fan_out[t3]/task-tdd/work`), `seq`는 그 path의 진입 횟수(단조). `agent_step`은 invocation ↔ attempt 1:1 — attempt+1은 같은 path의 새 invocation(`cause: retry`, collector round 아님, `policy.max_attempts`로 상한). 토큰은 `HMAC(run_secret, task, attempt, nonce)` 그대로이고 invocation은 토큰에 넣지 않는다(§4.2 fencing 불변).

### 3.3 evidence 재사용 경계
- receipt(§9 캐시 키 `(sha, argv, toolchain digest, env allowlist digest, profile digest)`)는 불변 캐시, adoption은 invocation별 fact. 재진입 = 새 invocation = 이전 adoption 무효(#3). 재채택 조건 = receipt sha == 현 invocation의 HEAD ∧ closure·plan_rev·profile digest 무효화에 안 걸림(G23). integration verify는 캐시 없음.
- `requires` 충족 판정은 **현 invocation 창 안의 adoption 또는 produces**로만 한다. 이전 invocation이 만든 `evidence.verify`가 ledger에 있어도 현 invocation이 adopt하지 않으면 미충족이다. 술어의 기본 창도 같다(§2.3).
- plan rev 변경은 downstream 전체(해당 rev의 task 인스턴스·그 adoption)를 무효화한다(§3 "변경은 새 rev + downstream 무효화"). `fan_out` 재진입은 plan rev가 같으면(conflict 경로) ready task만, 다르면 전부 새 인스턴스.
- 압축·세션 교체(R2): 프롬프트는 `render(ledger, invocation)` = 노드 `prompt_ref` + skills + 그 scope의 fact 요약 + 금지 사항. SessionStart·PreCompact 재주입은 §8.3 그대로(`af render --task <id>`, token 없으면 빈 출력). handoff(§8.3)는 invocation 단위로 `handoff.written{invocation}`이며 검증 결과·권한·gate 위치를 상속하지 않는다.

### 3.4 approval 노드의 token
진입 시 `node.entered` + pause. `status_json`: `next_command = af continue --worktree <int>`, `approval_command = next_command + ' --approve <token>'`, token = `(run, invocation, display artifact digest)` 결속(§5·#290·#291). `continue --approve` → `approval.<kind> {authorized_by, recorded_by, invocation, artifact_digest}` → key `approve`. artifact가 바뀌면 거부(새 invocation 필요). leader status 축 drift ack(`approval.leader_drift_ack`)는 노드가 아니라 §7.2 overlay 그대로다 — 그래프에 drift 노드를 두지 않는다.

---

## 4. 조립 단위와 확장 API

### 4.1 선언형 정의 포맷
- 파일: kit `src/agent_flow/compositions/<id>/<version>.yaml`(배포 자산, digest root, §10.3) 또는 프로젝트 로컬 `<leader>/.agent-flow/compositions/<id>.yaml`(**D-G3**). YAML만. 최상위 키(strict, #324): `id, version, kind, description, entry, exits(subgraph), scope(subgraph), params(subgraph), nodes, edges|routes, policy, requires_profile`. 중복 키·비문자열 키·merge 키는 파일·줄·키를 담은 오류(#300, 원문 바이트 규칙 — G15와 같은 로더). digest는 원문 바이트.
- 노드 공통 키: `kind, scope?, phase?, collector?, rounds_max?, requires?(추가분만; kind 기본에 더함)`. kind별 param은 §2.2.
- `policy`: 그래프가 **기본값만** 제안한다(`max_parallel, max_attempts, max_plan_revs, review_rounds_max, max_tasks, max_node_invocations, approvals, integrity, …`). `start`가 CLI·profile과 합쳐 pin하고 이후는 pin이 이긴다(§6 `policy.override`).
- `requires_profile`: `{test_paths: true, gates: [test]}`처럼 profile 선언 요구. `start`가 pin된 profile과 대조해 미충족이면 거부(r2 D11 "미선언 + test_first 요구 → start 거부"의 일반화).
- JSON Schema를 kit에 동봉(`compositions/_schema.json`, digest root). validator는 schema + §5 의미 검사.

### 4.2 노드 타입 레지스트리와 신뢰 등급
| 등급 | 무엇 | 실행 파일 등급(§13) | 실행 위치/sandbox | 출력의 지위 | 추가 방법 |
|---|---|---|---|---|---|
| **T0 코어** | §2.2 kind 전부 | kit 소유(i) | 제어기 프로세스(`spec·plan·spec_check·fan_out·integrate·approval·done`), verify profile(`verify·test_first`), reviewer profile(`review`), worker(`agent_step`) | gate/라우팅 — kind가 정함 | kit 릴리스만 |
| **T1 exec, kit 소유** | kit이 배포하는 판정기(예: architecture-lint를 노드로) | (i) sha256 pin + 실행 전 검증 | verify profile, 대상 sha checkout | profile `gates[]`에 있으면 gate, 아니면 라우팅 | kit 릴리스 |
| **T2 exec, 프로젝트 도구** | 프로젝트 lockfile로 provisioning되는 명령(예: `uv run my-check`) | (iii) lock@sha, lock 없는 필수는 선언 조건부 PATH + self-import | verify profile, 대상 sha checkout | **profile `gates[]`에 선언된 것만 gate**; 그 외 라우팅 전용(원칙 1). **D-G5** | 프로젝트 로컬 node type 선언(§4.4) |
| **T3 모델** | `agent_step`·`review` | provider CLI(iv) 경로 pin | worker/reviewer launcher | `agent_step`은 증거를 만들지 않음(spool untrusted); `review`는 `evidence.review` | 없음 — 플러그인이 모델을 직접 띄울 수 없다 |

- node type 선언(T1/T2): `compositions/node-types/<name>.yaml` = `{name, version, tier: kit|project, argv[] (등급 선언 포함), required: bool, receipt: {schema: closed JSON, verdict_enum[]}, produces: [evidence.exec], timeout_s}`. argv에 그래프 파라미터 치환 **없음**(§11 주입 차단). receipt는 stdout이 아니라 제어기가 지정한 경로의 JSON 파일(§9 `evidence.verify` receipt와 같은 조건: 선기록 `incomplete`·전후 tree hash·보안 digest bracket·timeout은 `error`).
- registry는 `compositions/registry.json`(배포 자산): `{graphs{id@version: digest}, subgraphs{...}, node_types{...}}`. `start`는 kit.json 기록 digest와 대조해 변조 거부(§10.3). 프로젝트 로컬 선언은 별도 파일이며 `custom` 등급이다.
- in-process Python 플러그인(제어기 안에서 import되는 노드 코드)은 **두지 않는다** — 제어기 uid로 임의 코드가 돌고(G21·D3 정신), INV-2 입력이 코드가 되며, 공급망 pin이 digest root 밖으로 샌다. 기각(§10).

### 4.3 subgraph: 재사용·버전·digest·파라미터
- `kind: subgraph`, `id@version`, 원문 digest로 pin. 부모 노드 `{kind: subgraph, ref: task-tdd@1, params: {...}}` 또는 `fan_out.each.subgraph`.
- 파라미터는 **비구조**만: `{type: int|bool|enum|path(bundle 상대, prompt_ref 전용), default}`. 치환 대상은 노드 param 값(예: `rounds_max`, `min_approvals`, `prompt_ref`, `skills[]`의 name@sha는 enum으로 열거). 노드/엣지의 존재를 바꾸는 파라미터(`enabled`, 조건부 엣지 생성)는 없다 — 구조 변형은 다른 subgraph를 쓴다. 이유: 구조 파라미터 = 전개 전에는 검증할 수 없는 그래프 = 동적 그래프(§10 기각).
- 전개: 깊이 상한 `policy.max_subgraph_depth`(기본 4), 자기·상호 재귀 거부(V16), 인스턴스 path 접두(`parent/<node>/<subgraph id>/`). 전개본 digest가 `bundle.pinned.graph.digest_expanded`.
- 버전: 같은 `id`의 새 `version`은 새 digest = 새 측정 대상. eval_status는 digest 단위(§6).

### 4.4 사용자 정의 노드·그래프 추가 절차
1. **그래프/subgraph**: `.agent-flow/compositions/<id>.yaml` 작성 → `af composition validate <path>`(§5 오류 형식) → `af start --composition <id>`(custom: 배너 + `bundle.pinned.graph.eval_status=custom`). kit 그래프로 올리려면 PR + #409 사전등록(§6).
2. **exec 노드 타입(T2)**: `.agent-flow/compositions/node-types/<name>.yaml` 선언(argv 등급 분류 필수, receipt 스키마 필수) → validator가 등급 미분류·PATH 탐색·`npx @latest`·절대 경로를 거부(`test_no_unpinned_executable_in_gate_path`의 네 등급 열거 그대로). gate 입력으로 쓰려면 profile `gates[]`에 같은 argv를 선언해야 한다(원칙 1; 노드 선언만으로는 라우팅 전용).
3. **skill**: §11 그대로(`manifest.yaml`의 `attach`는 kind 이름 — `agent_step` 또는 `review`의 angle). manifest `requires/produces`는 노드 계약 검사에 합산된다(V17).
4. **코어 kind 추가**: kit 릴리스 + 이 제안 §2.2 표 개정 + `emits`·rework key·blocked 사유 명시 + guard. 사용자 경로 없음.
5. 공유: 그래프 파일은 저장소에 커밋해 팀이 공유(`.agent-flow/compositions/`는 설치본 경로가 아니라 사용자 소유 경로 — install이 건드리지 않고 #242, worker 쓰기는 §7.2 보호 집합(leader working tree)에 포함돼 차단). 버전은 git + `version` 필드, 식별은 digest.

### 4.5 CLI
- `af composition validate <path|id>`·`af composition list`·`af composition show <id>`: 일반 명령(lifecycle 아님, `test_lifecycle_exemption_stays_narrow`), 쓰기 없음, checkout을 지정하는 옵션 없음(`--run`은 `export --graph`로 대신하고 그 옵션은 기존 분류 테스트에 등록). `af export --run <id>`에 전개 그래프·invocation trace(`node.*`·`edge.taken`)를 포함(§16).
- `af status`는 활성 invocation path·round·`resume_to`를 projection 줄로 보이되 `status_json` 키는 v1 집합 그대로(새 키 금지, §5).

---

## 5. Validator (정적, `composition validate` + `start`)

| 코드 | 검사 | 원장/근거 |
|---|---|---|
| V01 | strict schema: 미지 최상위·노드·엣지 키 거부, 중복·비문자열·merge 키 거부(파일·줄·키) | #300·#324·#206 |
| V02 | 모든 `kind`가 코어 집합 또는 registry node type에 있고 digest가 kit.json/로컬 선언과 일치; `exec` argv는 4등급 중 하나로 분류, 미분류·PATH·`npx @latest`·절대 경로 거부 | §13·G4 |
| V03 | 모든 route key ∈ from 노드의 `emits`(subgraph는 `exits`); 낼 수 없는 key는 엣지가 아니라 **오류**(도달성을 거짓으로 채우지 않음) | #287 `_unemittable_route_keys` |
| V04 | 전역성: 모든 노드의 모든 emit key에 엣지가 있고, 같은 `(from,key)`의 마지막 엣지는 `when` 없음; `when` 있는 엣지 뒤에 `when` 없는 엣지가 또 오면(unreachable) 오류 | §2.3 |
| V05 | 도달성: entry에서 모든 노드 도달; 모든 노드에서 `done`(subgraph는 어떤 `exit`) 도달 | #287 |
| V06 | `done` 정확히 1개, 나가는 엣지 없음; subgraph는 `exit` ≥1, `exits[]`와 일치; `entry` 존재 | — |
| V07 | 순환 상한: 모든 단순 순환에 rework 엣지 ≥1(collector에 `rounds_max` 있음) — 단 `event` 엣지만으로 된 `ci_watch` 경유 순환은 면제. 순차 진입만으로 collector에 닿는 순환은 상한 없음으로 **오류** | #178·#287·#406 |
| V08 | 계약 충족: 각 노드의 `requires`가 entry→그 노드의 **모든 경로**에서 produces됨(all-paths 지배), scope 호환(task 노드가 run fact를 produce하지 않음) | §10.1 requires/produces, C4 |
| V09 | profile 필수 gate 커버리지: run scope `verify` 노드가 entry→`done` 모든 경로에 있음(필수 gate 집합은 run 수준 완료 계약) | r2 C9·§9 |
| V10 | `done` 전제는 kind 고정 — 노드가 `requires`를 빼거나 `min_approvals < 2`를 선언하면 오류; run scope `review` 노드가 모든 경로에 있음; `spec_check`가 모든 경로에 있음 | #25·#28·#30·#118·#134 |
| V11 | `approval`: `authorized_by_allowed ⊆ {human, harness, ci}`(agent 없음), `ci ∈ {block, skip}` 선언 필수, `display` 참조 존재, `reject` 엣지 존재. 초기 SPEC에 approval 노드를 붙이면 경고(#162 — `approvals.SPEC` 기본 `none`) | §13·#162·#409 P4 |
| V12 | scope: task-scope 노드는 `fan_out.each` 안에만, `fan_out`은 중첩 불가(**D-G4**), `integrate`는 `fan_out.joined` 직후만, `workspace: task`는 task scope에서만, 3단계 이전 bundle에서 `fan_out` 사용은 capability 미충족 오류 | §7·§20 |
| V13 | 술어: 문법 파싱, TYPE이 trusted 집합, FIELD가 스키마에 있음, 타입 일치, untrusted 타입(`evidence.command`) 참조 거부 | INV-1·#102 |
| V14 | policy: 모든 collector에 `rounds_max`(상수 또는 `policy.<key>`), 값 범위, `max_node_invocations ≥ 노드 수` | §14.2 |
| V15 | eval_status: 그래프 digest의 상태가 `default|optional`이면 통과, `custom`은 `--composition` 명시 + 배너, `candidate`는 harness principal 또는 `--allow-candidate`(배너·pin 기록), `retired`는 거부. 부착 skill도 §10.1 규칙(`candidate` 거부) | 원칙 6·R8 |
| V16 | subgraph: ref digest 존재, params 타입·default·미지 param 거부, 깊이 ≤ 상한, 재귀 거부 | §4.3 |
| V17 | skill attach: `name@sha`가 registry에 있고 manifest `attach`가 그 kind와 호환, manifest `requires`가 V08에 합산 | §11 |
| V18 | 모델 spawn kind는 `agent_step`·`review`뿐(exec node type이 provider CLI를 argv로 지정하면 거부) | §16.2·#25 |
| V19 | 1단계 bundle: 로드 가능한 그래프 id가 내장 집합(`core-stage1`)뿐 — 사용자 그래프는 5단계 capability | §9 |

- 오류 형식: `{"code": "V07", "path": "nodes.review/edges[3]", "message": "...", "cycle": [...], "related": ["#287"]}` 목록, rc 2. `start`는 첫 오류에서 거부하고 run·claim·ws·bundle 잔류 없음(#81). "조용히 충족된 것으로 취급" 경로 없음(§10.1).
- guard(제안명): `test_graph_route_key_the_node_cannot_emit_is_an_error`, `test_graph_every_node_reachable_and_done_reachable`, `test_graph_cycle_without_rework_edge_is_rejected`, `test_event_loop_exemption_only_through_ci_watch`, `test_sequential_entry_into_collector_is_not_a_round`, `test_required_gate_consuming_verify_node_cannot_be_omitted`, `test_done_preconditions_are_fixed_by_kind`, `test_untrusted_fact_type_in_edge_guard_is_rejected`, `test_guard_edges_require_trailing_default`, `test_duplicate_or_merge_keys_in_composition_are_rejected_with_location`, `test_candidate_graph_is_refused_without_harness_principal`, `test_custom_graph_is_pinned_with_banner_and_never_default`, `test_exec_node_output_is_gate_input_only_when_profile_declares_it`, `test_fan_out_nesting_is_rejected`, `test_subgraph_recursion_and_depth_are_rejected`, `test_all_entry_points_agree_on_decision`(#38, 1단계), `test_every_packaged_composition_loads_identically_from_every_entrypoint`(#55), `test_bundle_digest_mismatch_blocks_and_refuses_new_approval`(#224), `test_rework_cycles_are_bounded`(#178), `test_reentered_node_needs_new_adoption_but_may_readopt_same_sha_receipt`(G23).

---

## 6. 측정·승격

### 6.1 상태와 파일
- `eval_status.json`(배포 자산, §10.3): `{"<digest>": {id, version, kind: graph|subgraph|node_type, status, measured: {harness, hypothesis_id, n, margin, result_sha256} | null, since}}`. 값 `candidate → measured → default | optional | retired | inconclusive`(§11과 동일). 프로젝트 로컬 정의는 파일에 없고 상태 `custom`(읽기 전용 고정값).
- `enabled.json`: `{"default": "<graph digest>", "optional": ["<digest>", ...]}`. `start`가 `--composition` 없이 쓰는 것은 `default` 하나. 3단계까지 `default = core-stage1@1`(측정 없이 — 1단계는 §17 L1이 그래프를 쓰지 않으므로 "default" 의미는 "유일한 내장"이며 정본에 그렇게 적는다; **D-G6**).
- 변경은 kit 릴리스(§10.3 "코드 변경 없음" 철회 유지). 실행 중 run은 bundle 사본으로 끝까지(§15).

### 6.2 #409 arm 연결
| arm | 그래프 | 비고 |
|---|---|---|
| L1-min / L1-crit | 없음 | §17 "ledger 불필요". verify 재실행 코드는 `verify` kind 핸들러와 같은 함수(원칙 7) |
| L2 | `core-v2@1` digest(3단계 후) | 사전등록 항목에 digest 명시. `task-core@1` 포함 |
| B/C/D | v1 YAML·v1 runner | 불변(§10.2) |
| R | 메뉴 = 그래프 digest 목록 | 메뉴 sha 변경 = treatment 변경(에픽 D10) → 새 그래프는 R2 |
| 새 사용자 그래프 | `custom`/`candidate` | 측정하려면 사전등록 + `candidate` 등록 + harness principal 실행 |

- 측정 단위는 전개 그래프 digest다. subgraph·node type 단독 측정은 두지 않는다(어느 그래프 안에서 쓰였는지에 따라 효과가 다름 — `default` 그래프 안에 들어간 subgraph도 다른 그래프에서는 `optional`일 뿐). **D-G6**.
- 지표는 R7 그대로 + "성공까지 시간"(병렬 이득, 사전등록 뒤에만, 에픽 L467). 비용은 `cost.call.node_invocation`로 노드별 귀속(§7.4).

### 6.3 실행 가능 여부
| 상태 | `start` | 표시 |
|---|---|---|
| `default` | `--composition` 생략 가능 | — |
| `optional` | 명시 필요 | status 한 줄 |
| `custom` | 명시 필요 | 배너 "미측정(프로젝트 로컬)", `bundle.pinned.graph.eval_status=custom` |
| `candidate` | harness principal 또는 `--allow-candidate` | 배너, pin 기록 |
| `inconclusive` | = `optional` | 측정 결과 링크 |
| `retired` | 거부 | — |

---

## 7. 실행 의미론

### 7.1 `next()` = 그래프 해석기
```
next(ledger, policy) -> Decision
  G      = policy.graph (전개본)
  P      = project(ledger)           # 활성 invocation 집합(entered ∧ ¬exited), round 카운터, blocked overlay, task 상태
  if P.blocked_unresolved: return Decision(blocked, reason, resume_to)   # continue가 관측 fact를 기록한 뒤에만 풀림
  if P.fuel >= policy.max_node_invocations: return blocked(graph_fuel)
  for inv in sorted(P.active, key=path):   # 결정적 순서
      h = handler[G.node(inv.path).kind]
      step = h.step(inv, ledger_view(inv.scope, inv.window), policy)
      # step ∈ {need(action), wait, emit(key), block(reason)}
      if step is need:  return Decision(action)      # spawn / verify / review / probe / merge / render / pause
      if step is block: return Decision(blocked, ...)
      if step is emit:  e = first_match(G.edges(inv.path, key), ledger_view)
                        if e.to == "@blocked": return blocked(graph_declared)
                        if e.class == rework and round(e.collector) >= rounds_max: return blocked(cap_reason(e))
                        return Decision(advance, e)   # continue가 node.exited + edge.taken + node.entered(to)를 append
  return Decision(wait)   # 예: fan_out의 task가 running, ci_watch pending
```
- `continue`는 Decision의 효과(spawn·verify·append)를 실행하고 `next`는 dry-run이다(§6). 같은 `(ledger, policy)`에서 같은 Decision(INV-2). `status`·`continue`·`next` 세 진입점이 같은 함수를 부른다(#38·#55).
- 핸들러는 fact만 읽는다. 시계·env·git은 `continue`의 관측이 fact로 넣는다(§4.3). `spawn`의 효과는 멱등(§14.1: `attempt.reserved` CAS 후 spawn).
- Decision 종류는 고정 enum: `spawn|verify|probe|review|merge|render|pause|advance|wait|done|blocked`.

### 7.2 병렬(`fan_out`)과 join
- `fan_out` 진입 → pin된 `plan.validated(rev)`의 task마다 subgraph 인스턴스 invocation(`…/fan_out[t]/<entry>`)을 `node.entered`. `run-tasks --max-parallel`이 ready task를 `policy.max_parallel`·디스크·포트 풀(§7.3) 안에서 spawn한다. 활성 인스턴스 순서는 `(depends_on 위상, task_id)`로 결정적.
- join은 **all** 뿐: 모든 인스턴스가 `exit(evidenced)`에 닿아야 `joined`. quorum·any는 두지 않는다(criteria 부분집합이 빠진 채 통합되면 `evidence.spec` 매핑과 INV-5 비교 대상이 흔들림 — 기각).
- 실패 전파: 인스턴스 내부 blocked(attempt 상한·gate_unavailable·budget)는 run-level `blocked`(단일 overlay, `resume_to`는 그 인스턴스 invocation). 다른 인스턴스의 running worker는 죽이지 않고 새 spawn만 멈춘다; `continue`가 collect한다. `abort`는 전부 종료.
- `integrate.conflict → fan_out`: 충돌 task만 `ready`로, `gen+1` 새 ws(base=int HEAD), 새 invocation. 나머지 인스턴스의 `exit` 사실은 그대로(plan rev 불변이므로 downstream 무효화 없음). 통합 verify는 캐시 없음(§9).

### 7.3 blocked 전파와 복귀
- `blocked`는 노드가 아니라 overlay이며 사유는 고정 enum(§6 + 4개 신설). `resume_to`는 invocation. `continue`가 관측 fact를 기록한 뒤 `next()`가 같은 invocation을 재평가한다 — 사유가 사라지면 그 invocation이 이어지고(새 invocation 아님, adoption 유지), 사라지지 않으면 유지.
- `gate_unavailable`·`leader_*_drift`·`repo_metadata_tampered`·`review_unavailable`은 attempt·round를 소비하지 않는다(r2 G2·G5). `rework_cap`·`review_cap`·`plan_revs_exhausted`·`graph_fuel`·`graph_declared`는 상한 도달이라 `continue`만으로 풀리지 않는다 — 사용자가 `abort`하거나 policy를 바꿀 수 없으므로(pin) 새 run이다(#178 "cap은 통과 조건이 아니다").

### 7.4 비용 귀속
- `cost.call`에 `node_invocation` 필드 추가(§16.2 필드 집합 확장, 선기록 시점에 알 수 있음). `agent_step`·`review`만 모델을 띄우므로 커버리지는 §16.2 그대로. `af cost --run <id> --by node|path|kind`. `exec`·`verify`는 모델 호출이 없어 `cost.call` 없음(wall time은 `node.entered/exited` ts).

### 7.5 approval 노드
§3.4. CI principal(`--no-approval`): `ci: skip` → key `skipped`(엣지 필수), `ci: block` → `blocked(approval_unavailable)` → exit 2(§14.2). timeout: **D-G9**.

### 7.6 `ci_watch`(6단계)
`continue` 관측이 PR check·review state를 `evidence.ci {repo, sha, check_id, conclusion, observed_by, observation_seq}`로 기록(r2 G3). `pending`은 wait. key `comments|ci-failed`는 class `event`로 `ci_fix` 역할의 `agent_step`에 들어가고 cap 면제(#287·#178). `merged`는 run 밖 사건의 관측이며 `done` 전제를 바꾸지 않는다(#322 "CI 승인이 완료 run을 되돌리지 않음" — `done` 뒤의 레코드는 run 상태를 바꾸지 않는다). CI 유예(`execution: ci` 필수 gate의 `evidence.ci` 대체)는 r2 G3의 6단계 문장 그대로이며 그래프는 `verify`의 param이 아니라 **policy**(`ci_deferral: never|behavior_preserving`)로 받는다 — 그래프 작성자가 gate를 약화할 수 없게(원칙 1).

---

## 8. 마이그레이션 (v1 YAML → 그래프)

### 8.1 표현 가능 범위
| v1 구성 | v2 그래프 | 비고 |
|---|---|---|
| `phases[]` 순서·암묵 다음 phase | 노드 + `default`(forward) 엣지 | `description`·`prompt`는 `agent_step.prompt_ref`(bundle 파일) |
| `routes: {key: target}` | `routes` sugar | key는 kind `emits`로 **재매핑**: gates `green/approve → verify.green`, `request-changes/error/default → verify.fail`, `blocked/pending → @blocked`; review `approve/request-changes` 동일; plan-review `approve/request-changes` → `review(scope: run, angle: plan)` |
| `block` target(11곳) | `@blocked`(`graph_declared`) | **D-G2** |
| `pause_after: true`(domain-grill·prd·slice-plan·merge-approval) | 뒤에 `approval {kind: custom, display: 그 노드 artifact}` 삽입 | #292 "새 상태·skip route 없음", #294 token 결속 |
| `multi_review: true` | `review` 노드 | `architecture_decision: required`는 review angle + 필수 gate(architecture-lint)로 |
| `skills.required/optional` | `agent_step.skills[]` | profile 기반 필수 skill 라우팅(#109·#95·#135·#227·#273)은 §10.1대로 **불변**(validator 밖) |
| `gates` phase(`--phase all`, `execution: ci` deferred) | `verify(scope: run)` + 6단계 `ci_watch` | 1단계는 ci gate 로컬 실행(r2 D4) |
| `fix-loop`·`refactor` collector | `agent_step {collector: true, rounds_max: policy.review_rounds_max}` | #178·#406 |
| `pr-watch`·`pr-comment-fix`·`pr-ci-fix` 루프 | `ci_watch` + `event` 엣지 + `ci_fix` agent_step | 6단계 |
| `merge-approval` | `approval {kind: merge}` | 6단계; #369 readiness는 `ci_watch`가 낸 fact를 `when`으로 |
| `completion_disposition` | `done.disposition` | `local-handoff → handoff`, 기본 → `pr` |
| `review` workflow(approve·request-changes 둘 다 handoff) | `review → done(disposition: handoff)` | run-level `done` 전제(2+ approve)와 충돌 — `review`-only 워크플로는 **`done`이 아니라 `exit`로 끝나는 subgraph**로 옮기거나 `done` 전제 완화가 필요. **D-G13** |

### 8.2 불가 범위(의도적)
| v1 구성 | 처분 | 이유 |
|---|---|---|
| `required_markers`·`required_markers_by_architecture`·`artifact:` gate | 이관하지 않음. 프롬프트 지시로만 남김 | 자기 신고 증거 금지(AGENTS.md). 의도는 `evidence.spec(kind=symbol|manual)`·`verify`로 |
| `default` 워크플로의 "implement 완료 marker가 gates를 강제" | 없음 | 위와 같음; v2는 `verify`가 항상 돈다 |
| `worktree`·`run-start` phase | 없음 | `start`가 흡수(§7.1) |
| `merge`·`cleanup` phase | 없음 | DONE 후 표면(§7.4·§7.5·G14) |
| v1 runner의 `phase_entered_at`·cursor·정수 카운터 | 없음 | invocation·`edge.taken`으로 대체(#178 "옛 정수 카운터 이관"은 v1잔류) |
| `description` 최상위 외 미지 키 | 거부 | #324 |

### 8.3 §10.2 "1:1 변환 철회"와의 관계
철회는 유지된다. full-feature(phase 24·routes 11·pause 3·pr-watch 루프)는 **core 5로 표현 불가**였고, 그래프로는 표현 **가능**하지만 marker gate·merge phase가 빠지므로 1:1이 아니다. 따라서 B/C/D arm은 #409 종료까지 v1 YAML·v1 runner 그대로이고, 그래프 재작성본은 새 digest = 새 composition(R2 사전등록)이다. "같은 워크플로"라고 주장하지 않는다.

### 8.4 6단계 계획(정본 §20 6단계의 세부)
1. (5단계) validator·loader·registry·`core-v2`·`task-core`·`task-tdd` 등록(`candidate`). v1 YAML 호환 로더는 §8.1 범위를 desugar하고 범위 밖 키가 있으면 `v1_only`로 표시해 v1 runner로 보낸다(B/C/D 불변).
2. (5단계) 배포 v1 워크플로 중 marker 없이 표현되는 것(`bugfix`·`development`·`diagnosing-bugs`)을 그래프로 재작성해 `optional`로 등록(측정 전까지 `default` 아님). `review`는 D-G13.
3. (6단계) `ci_watch`·`approval{merge}` 구현 → `default`·`full-feature` 재작성(`candidate`).
4. (6단계) 168 unit gate·parity 검사를 그래프 validator·해석기 테스트로 이관(§15) — 이관 완료 전 YAML 제거 금지.
5. (#409 종료) `enabled.json`·`eval_status.json` 릴리스.
6. (6단계 말) YAML·`phase_workflow.py`·marker gate·runner cursor 제거. 호환 로더 삭제.

---

## 9. 롤아웃 영향

### 9.1 1단계: `next()`는 그래프 해석기여야 하는가 — **예, 최소 범위로**
- 포함: §7.1 해석기 골격(핸들러 dispatch, first-match 엣지, collector round, fuel), `node.entered/exited`·`edge.taken`·`node.adopted` 레코드, `bundle.pinned.graph`(내장 `core-stage1@1` digest), `status_json.current_phase` = phase 라벨, validator V01–V07·V09·V10·V13·V14·V19를 **내장 그래프에 대해 CI에서** 실행(kit 자체 검사), `composition validate`는 내장 id만.
- 제외(5단계): 사용자 그래프 로드, registry·node type·`exec`·subgraph 전개·params, `custom`/`candidate` 상태, `edges.when`(1단계 내장 그래프는 무조건 엣지만 — 문법·V13은 구현하되 내장 그래프가 쓰지 않음). (3단계): `fan_out`·`integrate`·task scope. (6단계): `ci_watch`·`approval{merge}`·v1 이관.
- 근거: (a) G23의 `node_invocation`·`node.adopted`가 1단계 `evidence.test_first` 스키마에 이미 있다 — invocation 없는 1단계는 r2와 모순. (b) #38·#178·#224·#406은 1단계 guard이고 "진입점 간 판정 동일"은 해석기가 하나일 때만 자명하다. (c) 상태 기계를 손으로 짜고 5단계에 해석기로 바꾸면 ledger에 `node.*`가 없어 schema 2가 되고 N-1 호환(§15)·archive 재생이 복잡해진다. (d) 비용: 1단계 그래프는 7노드 선형 + rework 엣지 4개 — 해석기가 `if` 사다리보다 길지 않다.
- 1단계 guard 추가: `test_stage1_graph_is_the_only_loadable_composition`, `test_next_is_a_pure_function_of_ledger_and_pinned_graph`(INV-1·2 property, 100회), `test_node_invocation_is_recorded_before_any_node_effect`, `test_current_phase_projection_matches_v1_phase_names`.

### 9.2 단계별
| 단계 | 그래프 산출물 |
|---|---|
| 1 | 해석기 골격·`core-stage1`·레코드 4종·내장 validator·phase 투영 |
| 2 | (L1 arm은 그래프 미사용) |
| 3 | `fan_out`·`integrate`·task scope·`task-core`·`core-v2`(candidate) |
| 4 | L2 = `core-v2@1` digest 사전등록·측정 |
| 5 | registry·schema·`exec`·subgraph·params·`when`·`custom`·`candidate` 게이트·`composition` CLI·v1 호환 로더 |
| 6 | `ci_watch`·`approval{merge}`·v1 재작성·YAML 제거 |

---

## 10. 대안 비교와 기각

| 대안 | 기각 사유 |
|---|---|
| 코드 기반 DSL(Python builder, LangGraph `StateGraph`식) | 그래프를 얻으려면 코드를 실행해야 해 digest pin 대상이 코드가 되고(INV-2 입력 = 실행 결과), 정적 validator가 성립하지 않으며, 제어기 uid로 사용자 코드가 돈다(G21·D3). 오프라인에서 YAML을 **생성**하는 builder는 kit 밖 도구로 허용(비범위) |
| 동적 그래프(런타임에 노드·엣지 추가, 에이전트가 그래프 수정) | #224 pin·INV-1·자기 신고 금지와 정면 충돌. 허용하는 유일한 동적 형상은 `fan_out` 인스턴스 수(데이터) |
| 구조 파라미터(`enabled`, 조건부 엣지 생성) | 전개 전 검증 불가 = 동적 그래프. 구조 변형은 subgraph 선택으로 |
| 범용 술어 언어(CEL·JS·Python 식) | 결정성·종료·공급망. 닫힌 문법 + 로드 시 전수 검사 |
| 배타성 증명(같은 key의 술어 집합이 분할임을 검증) | 일반적으로 판정 불가. 순서 first-match + 필수 default로 전역성만 구성적으로 보장 |
| in-process 코드 플러그인 노드 | §4.2 — 제어기 안 임의 코드·digest root 밖·4등급 밖 |
| 플러그인이 모델 CLI를 직접 spawn | `cost.call` 커버리지(§16.2)·reviewer 독립성(#25·#232)·provider CLI 등급(iv) 우회 |
| quorum/any join·부분 통합 | criteria 커버리지·INV-5 비교 대상 불명 |
| 중첩 `fan_out` | 포트 풀·`max_parallel`·blocked 전파 의미가 2단 이상에서 미정의. 1단계·3단계 범위 밖(**D-G4**) |
| `blocked`를 노드로 | 복구 계약(§6 "출구는 `continue` 하나")이 그래프마다 달라짐·사유 enum이 열림 |
| 그래프 없는 §10.1 선형 모델 유지 + modifier만 | 루프·조건·서브그래프·승인 위치를 표현 못 함(사용자 요구 C1·C2). `core + modifiers`는 desugar sugar로 남길 수 있음(**D-G7**) |
| LangGraph/Temporal 채택 | §0.3. 체크포인터·스케줄러가 ledger 단일 writer·INV-6과 중복·충돌 |
| subgraph 단독 eval_status | §6.2 — 문맥 의존 효과 |
| 메뉴·그래프를 실시간 공유 root에서 로드 | §16·moru-core 반례(진행 중 run의 규칙이 바뀜) |

---

## 11. 공격면·잔여

| 면 | 통제 | 잔여 |
|---|---|---|
| 그래프·node type 파일 변조(run 중) | bundle 사본 + 원문·전개 digest pin; `continue` 관측이 사본 digest 대조 → `blocked(bundle_invalid)`, 승인 금지(#224) | kit 설치본 변조는 §15 install 차단·hook integrity |
| `exec` 노드 산출물 위조 | 제어기가 sandbox 안·대상 sha checkout에서 실행, receipt는 제어기 지정 경로·닫힌 스키마·`incomplete` 선기록·전후 hash/digest bracket; profile 미선언이면 라우팅 전용 | 1단계 worker 무강제(D15)에서는 verify checkout 건드림을 bracket으로만 탐지(G22) |
| 술어가 untrusted fact를 읽음 | 문법이 trusted TYPE만 허용(V13); spool·`evidence.command` 제외 | — |
| 파라미터 주입(프롬프트·argv) | 비구조 타입만, argv 치환 없음, `path`는 bundle 상대 + 존재 검사 | prompt_ref 내용 자체는 에이전트 지시문(gate 아님) |
| 루프·전개 폭발 | V07·fuel·`max_subgraph_depth`·재귀 거부·`policy.max_tasks`(plan validator)·`max_parallel` | — |
| approval 재사용·교차 invocation | token = `(run, invocation, artifact digest)`; 같은 artifact라도 invocation이 다르면 거부 | ack 거부는 best-effort(r2 D8) |
| route key 위조(worker가 `verdict:` 출력) | key는 제어기만 계산; `review` 파싱 대상은 제어기가 띄운 reviewer 산출물(격리) | — |
| 프로젝트 로컬 그래프를 이전 run의 에이전트가 작성 | `.agent-flow/compositions/`는 보호 집합(leader working tree) — worker 쓰기 차단; 1단계 host 세션은 OS 무강제(D15)라 tripwire 탐지 + `start`가 `custom` digest·배너 표시 + `start`는 leader에서 사용자만 | 사용자가 배너를 읽지 않는 경우. 완화: `custom` 그래프는 `start`에 `--composition-digest <sha>` 확인을 요구(**D-G3** 선택지) |
| R 메뉴 변경 | 메뉴 digest 기록·결정 동결(에픽 D10) | — |
| 해석기 자체의 결정성 | INV-2 property test + `edge.taken`에 결정 근거 seq 열거 → `fsck`가 재생 검증 | 핸들러가 fact 외 입력을 읽는 회귀 — `test_next_is_a_pure_function_of_ledger_and_pinned_graph`가 env·clock·git을 fault-inject |

---

## 12. 결정 필요 항목

| # | 항목 | 추천 | 대안 |
|---|---|---|---|
| D-G1 | 1단계 `next()`를 해석기로 짓는가 | **예, §9.1 최소 범위** | 손으로 짠 상태 기계 후 5단계 교체(schema 2·guard 재작성 비용) |
| D-G2 | 그래프 선언 차단 `@blocked`(사유 `graph_declared`) 허용 | **허용**(v1 `block` 11곳 이관·`ci_watch` `closed/error` 처리) | kind 내부 blocked만(표현력 손실, `closed`를 `ci_watch` 내부 사유로 추가) |
| D-G3 | 프로젝트 로컬 그래프(`custom`) 허용 | **허용**, 배너 + pin + 선택적 digest 확인 | kit 그래프만(사용자 조립 요구 C3 미충족) |
| D-G4 | `fan_out` 중첩 | **금지(깊이 1)** | 허용(5단계 이후 별도 제안) |
| D-G5 | T2 `exec` 산출물의 gate 지위 | **profile `gates[]` 선언 시만 gate** | 노드 `gate: true`(원칙 1 약화) |
| D-G6 | 측정·`default`의 단위 | **전개 그래프 digest만**; 3단계까지 `default = core-stage1`은 "유일한 내장"의 뜻 | subgraph별 eval_status |
| D-G7 | §10.1 `core + modifiers` 표기 | **sugar로 유지**(로더가 `core-v2` + 노드 삽입으로 desugar; L1/L2 정의 문장 불변) | 제거(§17 재서술 필요) |
| D-G8 | `blocked` 사유 4개 신설(`rework_cap`·`graph_fuel`·`approval_unavailable`·`graph_declared`) | **신설**, 전부 복구 통과·승인 불가 | 기존 사유에 포갬(`review_cap`을 일반 상한으로 — #178 guard 이름과 의미 충돌) |
| D-G9 | approval timeout(I12) | **`continue` 관측 ts − `node.entered.ts`로 `approval.expired` fact → `approval_unavailable`** | timeout 없음(CI principal은 `ci: block|skip`으로 충분) |
| D-G10 | `node.*`·`edge.taken`을 schema 1에 1단계부터 | **예**(run 0개 시점) | 5단계 schema 2 |
| D-G11 | 술어 문법 범위 | **`fact·count·policy` 3종, 비교·논리만** | `fact` 단독(가장 작음) / 산술 추가(불필요) |
| D-G12 | 1단계 그래프에 `plan(max_tasks: 1)` 포함 | **포함** | 제외(`spec → work`; 3단계에 `plan` 삽입 시 §4.1 `planned` 투영이 1단계에 없음) |
| D-G13 | `review`-only 워크플로의 종단 | **subgraph(`exit`)로 제공, run 그래프로는 미제공** | `done` 전제에 `disposition: review_only` 예외(#25·#30 완화 — 비추천) |

---

## 13. 회귀 원장 대조 (이 제안이 건드리는 항목)

| 원장 | 처분 | 근거 |
|---|---|---|
| #38 | 유지 | status/continue/next가 같은 해석기(§7.1), 1단계 guard |
| #55 | 유지 | 단일 loader·단일 전개(§4.1), 모든 진입점 같은 bundle 사본 |
| #178 | 유지 | collector round + `review` 내부 cap, cap=차단(§2.4) |
| #182 | 유지 | rework key가 있으면 collector 집합이 비지 않음(V07은 collector 없는 rework 엣지를 오류로) |
| #206 | 유지 | unknown key·route target 거부(V01·V03), marker 승격 없음 |
| #224 | 유지 | `bundle.pinned.graph` 원문+전개 digest, 불일치 `bundle_invalid`·승인 금지 |
| #287 | 유지 | V03·V05·V07, event 예외를 class로 명시 |
| #300·#324 | 유지 | 동일 로더 규칙(V01) |
| #406 | 유지 | forward 진입 비산입(F13), sandbox 없음 → `review_unavailable`(F1) |
| #3 | 유지 | invocation·adoption(G23) |
| #1 | 유지 | 진입 전 artifact는 창 밖(§3.3) |
| #25·#28·#30·#118·#134 | 유지 | `done` 전제 kind 고정(V10) |
| #162 | 유지 | 초기 SPEC approval 노드 없음(기본 `approvals.SPEC: none`), V11 경고 |
| #290·#291 | 유지 | approval token 결속(§3.4) |
| #130·#138 | 유지 | `verify`는 all phase 고정 |
| #255 | 유지 | CI 유예는 policy이며 그래프 param 아님(§7.6) |
| #102·#326 | 유지 | spool·`evidence.command`는 술어·key 입력 아님 |
| #109·#95·#135·#227·#273 | 유지 | profile 기반 skill 라우팅은 validator 밖(§8.1) |
| #292·#294·#322·#369 | v1잔류(6단계 이관 시 `approval`·`ci_watch` 노드) | §8.1 |
| #225 | 3단계(G14) | `done` 뒤 표면은 노드 아님 |
| #242 | 유지 | 프로젝트 로컬 compositions는 install이 건드리지 않음 |

---

## 14. 정본 반영 시 바뀌는 절(채택 시)
§3 개념 모델(Composition 행: "core 단계 + modifiers" → "정적 그래프 digest"; Node invocation 행 추가) · §4.1(`core-v2`의 투영으로 재서술, 전이표 §2.6) · §5(레코드 타입 4종·`bundle.pinned.graph`) · §6(`blocked` 사유 4종·`composition` 명령·Decision enum) · §9(`evidence.exec`, `done` 전제 명문화) · **§10 전면 교체**(이 제안 §2–§7) · §11(`attach`는 kind 이름, manifest requires가 V08에 합산) · §12(enum 추가) · §13(T0–T3 표, exec 노드 등급) · §14.2(`graph_fuel`) · §15(§8.4 6단계 세부) · §16.2(`cost.call.node_invocation`) · §17(L2 = `core-v2@1` digest) · §18.1·§18.2(G15 5단계 행 해소, 새 guard) · §20(단계표 §9.2) · AGENTS.md "하지 않을 것"에 "그래프·노드 정의는 run 중 교체 불가, in-process 노드 플러그인 없음, 술어는 trusted fact만" 1줄.
