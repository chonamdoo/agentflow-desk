# §10 개정 제안 — 워크플로 = Composition Graph (조립형 워크플로)

상태: **r1 (r0 + 리뷰 E·F 반영, 채택)**. 사용자 승인("추천대로 진행")에 따라 정본(`docs/design/agent-flow-v2-design.md`) §2·§3·§4·§5·§6·§9·§10·§11·§12·§13·§14·§15·§16.2·§17·§18·§20에 반영했고(설계 v2.4), 대응표(`docs/regression-ledger/v2-mapping.*`)의 graph-invariant·workflow-pin·routing 행을 맞췄다. 이 문서는 근거 기록으로 남는다. 사용자가 아직 정하지 않은 것은 **D-G14**(PR lifecycle 경계) 한 건이며 잠정 기본값을 적용했다(§12).
입력: r0, 적대적 리뷰 E(GPT-6.1-sol, 13건 + 부기 2건, `docs/reviews/composition-graph-r0-gpt61-sol.md`)·F(Fable 5.1, C1·H1–H6·M1–M11·L1–L10 + 빠진 결정 5건, `docs/reviews/composition-graph-r0-fable51.md`), 정본 v2.3, r2(`stage1-gaps-recommendation.md`), 대응표, `AGENTS.md`, v1 `workflows/*.yaml`·guard 원문(`references/v1@b421c977/`, 읽기 전용). 리뷰 지적은 전부 원문(guard 소스·원장 줄·정본 줄·YAML 줄)으로 다시 확인했고 처분표는 §15에 있다. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**사용자 요구(원문 취지)**: "프로덕트 레벨로 하네스를 구축·개발하려 한다. 확장성이 레고처럼, LangGraph처럼 조립 가능했으면 좋겠다. 구성이 자유롭게." → 노드(단계·스킬·gate·리뷰·사람 승인·서브그래프·병렬 분해)와 엣지(라우팅·루프·병합)를 사용자가 조립하고, 조립한 워크플로를 공유·버전 관리·측정할 수 있어야 한다.

**이 제안이 바꾸는 것**: §10.1의 `core: [SPEC, PLAN, EXECUTE, INTEGRATE, VERIFY] + modifiers` 선형 모델을 **정적 유향 그래프**로 일반화한다. §4.1 run 상태 기계는 내장 그래프(`core-stage1`·`core-v2`)의 투영이 된다. 바꾸지 않는 것: INV-1~6, 원칙 1·2·6, §0.3(LangGraph·Temporal 비도입 — 개념만), `blocked` 복구 계약, lifecycle 면제 4동사, 사전 차단 2규칙, 자기 신고 증거 금지, 실행 파일 4등급, §10.2의 B/C/D arm(v1 그대로)과 L1/L2 정의(§17), DONE = 로컬 완료 계약이고 push·merge는 run 밖(§7.4·G14·#225 — D-G14 잠정).

**r1에서 r0로부터 바뀐 것(요약)**: ① 전이 레코드를 `edge.taken` 하나로 원자화(E4) ② fact를 상태 fact·receipt·관측으로 나누고 입력을 진입 시 seq로 결속(E1) ③ 엣지 class에 `retry`(통합 충돌) 추가, V07을 "잔여 그래프 DAG"로 재정의, 순차 진입 비산입 문장을 forward key로 고침(E2·E3·F-C1·H3·M2) ④ `verify`의 `invalid`는 key가 아니라 내부 blocked, emits에 `error` 추가(F-C1·M7) ⑤ attempt는 retry에서만 증가, collector round와 분리, review 내부 verdict counter 삭제(H6·M5) ⑥ 내장 그래프 3개를 재작성하고 자기 validator 통과를 손으로 검증(§2.6) ⑦ `when` 술어는 1~4단계에 없음, 5단계 최소 문법으로 재제안(E10·F §3-1·M1·L1·L6) ⑧ `approval`·필수 exec는 `done`의 지배자, `done` 신선도·미충족 Decision 추가(H1·M3) ⑨ T2 exec 실행 계약(네트워크 차단·자격증명 비전달·축소 읽기 집합) 신설(E5·E6) ⑩ `default = null`(#409 전), `--allow-candidate` 삭제, treatment digest(E7·E8·H5·M6·M9) ⑪ `.agent-flow/compositions/**` 변경 integrity flag + 출처 기록(H2·M11) ⑫ blocked 해소 규칙 표, `next()` 의사코드 재작성(H4·L10) ⑬ approval timeout 없음(M10) ⑭ v1 자동 fallback 삭제(E12) ⑮ 1단계 범위 축소(E13·M8) ⑯ PR lifecycle 경계를 D-G14로 분리(E9).

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 절 |
|---|---|---|
| K1 | composition = **정적 그래프**(노드·엣지·진입·단일 `done`). run 시작 시 그래프·subgraph·node type·prompt·skill 전체를 bundle로 복사해 원문 바이트 digest로 pin. 실행 중 구조 변경 없음. 런타임에 모양이 정해지는 것은 `fan_out`의 **인스턴스 수**(plan rev의 task 목록) 하나뿐. 측정 단위는 **treatment digest**(원문 digest 집합 + loader 포맷 버전 + 사전등록 policy 범위의 canonical digest) | §2.1·§6·#224 |
| K2 | `next()`는 **그래프 해석기**다. 입력은 ledger 바이트 + pin된 policy(그래프 포함). **1~4단계 엣지는 조건이 없다**(kind가 내는 key당 엣지 정확히 1개). 조건 술어 `when`은 5단계에 닫힌 최소 문법(§2.3.1)으로 재제안한다 | §2.3·§7.1·INV-1 |
| K3 | 라우팅의 수단은 노드 kind가 **고정 집합**으로 내는 route key(제어기가 fact에서 계산)뿐. 술어가 들어와도 같은 key 안의 세분화이며 순서 있는 first-match + 필수 default로 전역성을 구성적으로 보장한다 | §2.3 |
| K4 | 노드 kind는 닫힌 코어 집합(`spec·plan·agent_step·test_first·verify·review·spec_check·approval·fan_out·integrate·ci_watch·exec·subgraph·exit·done`). 확장은 (a) `exec`(실행 파일 4등급 중 하나, **exec profile** 안: 네트워크 차단·자격증명 비전달·읽기 집합 축소, 닫힌 receipt 스키마) (b) `subgraph`(digest pin, 비구조 파라미터) (c) `agent_step`·`review`에 붙는 skill. **in-process 코드 플러그인 없음**, 모델 CLI를 띄우는 kind는 `agent_step`·`review` 둘뿐이며 그 보장은 exec profile의 네트워크 차단에 의존한다(미지원 환경은 T2 거부) | §4.2·§4.4 |
| K5 | `done`의 전제 집합은 **kind에 고정**되어 그래프가 편집할 수 없다. run scope `verify`·`review`·`spec_check`와 **그래프가 선언한 모든 `approval`·`required: true` exec**는 `done`의 지배자(entry→done 모든 경로)여야 하고(V09·V10·V20), 마지막 run scope `verify` 뒤에 HEAD를 움직이는 kind가 없어야 하며(V09′), 전제 미충족은 `blocked(done_unmet, missing[])`(비소비) | §2.5·§5 |
| K6 | 상태는 ledger뿐. 레코드 3종 `node.entered`·`edge.taken`(**exit+entry 원자 전이**, 입력 seq 결속)·`node.adopted`(r2 G23). `invocation = (run, path, seq)`; 재진입(rework·retry·subgraph 재호출)은 새 invocation, 이전 adoption 무효, receipt는 sha 결속 캐시로 조건부 재채택. **attempt는 `cause: retry`에서만 증가**하고 collector round와 별개 | §3 |
| K7 | 엣지 class는 도출된다: `rework`(from kind의 rework key → `collector: true` 노드), `retry`(`integrate.conflict` → 직전 `fan_out`; 충돌 task attempt 소비), `event`(`ci_watch.comments\|ci-failed`; `ci_repair_rounds_max`는 kind 내부), `forward`(그 외). **V07 = 전개 그래프에서 rework·retry·event 엣지를 뺀 잔여 그래프가 DAG**(v1 `_uncapped_cycle_phases`와 같은 형식). round는 `(collector, scope 인스턴스)`별 rework 엣지 수(forward key 진입 비산입, #406 F13), 상한 도달 사유는 from kind별(`review_cap`·`plan_revs_exhausted`·`rework_cap`). 전역 안전망 `policy.max_node_invocations`(로더가 구조 상한을 계산) | §2.4·§5 V07 |
| K8 | 측정 단위는 treatment digest. `eval_status ∈ {candidate, measured, default, optional, retired, inconclusive}` + 프로젝트 로컬 `custom`. **`enabled.json.default`는 #409 판정 전까지 `null`** — `start`는 `--composition` 없이 돌지 않는다(목록 출력 + rc 2). kit 내장 `candidate`는 `--composition <id>` 명시 + 배너로 실행 가능(별도 플래그 없음), skill `candidate`는 §10.1대로 거부. L1-min/L1-crit는 그래프를 쓰지 않고(§17), L2 = `core-v2@1` treatment digest, B/C/D = v1 YAML 불변 | §6 |
| K9 | 1단계부터 `next()`를 해석기로 짓되 **최소 범위**: 핸들러 dispatch·key당 단일 엣지·collector round·fuel·레코드 3종·`bundle.pinned.graph`·phase 투영. 로드 가능한 그래프는 kit 내장 `core-stage1@1` 하나이고 validator는 내장 그래프에 대해 CI에서 V03·V04·V05·V06·V07·V08·V09·V09′·V10·V12·V14·V20만 돈다. 술어 문법·V01/V02/V04/V13/V19·registry·`exec`·subgraph·`custom`·`composition` CLI는 5단계, `fan_out`·`integrate`는 3단계, `ci_watch`는 6단계 | §9 |
| K10 | v1 YAML은 1:1 변환이 아니라 **의미 보존 재작성**이다. `error`는 `verify`의 별도 key(v1 `error → block`과 `error → fix-loop`를 둘 다 표현). **지원 범위 밖 정의를 v1 runner로 보내는 자동 fallback은 없다**(B/C/D는 v1 CLI로 명시 실행). `required_markers`·marker gate·`worktree`/`run-start`·`merge` phase는 의도적으로 불가 | §8 |
| K11 | DONE은 로컬 완료 계약이고 push·PR·merge는 run 밖(정본 §7.4)이다. `ci_watch`·`approval{merge}`·PR 수리 루프는 **PR run**(이전 run의 `run.done` 산출물과 PR 번호를 입력으로 받는 별도 그래프 kind)으로 6단계에 설계한다 — **D-G14 사용자 확인 필요, 잠정**. 한 run 안에 publish 노드를 두는 대안은 §7.4·G14·#225·#322 개정이 필요 | §7.6·§12 |

---

## 1. 요구와 제약

### 1.1 조립형이 뜻하는 것 (사용자 요구 → 설계 요구)
| # | 요구 | 이 제안에서 |
|---|---|---|
| C1 | 노드 종류: 단계(에이전트 턴)·스킬·gate·리뷰·사람 승인·서브그래프·병렬 분해 | §2.2 kind 표. 스킬은 노드가 아니라 `agent_step`·`review`에 붙는 속성(실행 증거가 필요한 절차 스킬은 `test_first`처럼 kind가 됨) |
| C2 | 엣지: 조건 라우팅·루프·병합 | §2.3 route key(1~4단계) + §2.3.1 술어(5단계), §2.4 루프 상한, `fan_out`(병합 포함) |
| C3 | 조립한 워크플로의 공유·버전·측정 | §4.1 선언형 YAML(digest·version·출처 기록), §4.3 subgraph 재사용, §6 treatment digest 단위 eval_status |
| C4 | 레고 — 조각의 규격이 맞으면 어디든 끼운다 | 노드의 `requires/produces`(fact 타입)와 `emits`(route key 집합)가 규격. validator가 끼움 가능성을 정적으로 판정(§5 V08) |
| C5 | LangGraph — 상태 그래프·조건 엣지·서브그래프·체크포인트 | 개념만 차용(§0.3). 체크포인트 = ledger(§3), 상태 = ledger projection, 조건 엣지 = kind key(+5단계 닫힌 술어). 라이브러리 비도입 |

### 1.2 지키는 제약 (변경 불가)
- INV-1·INV-2: `next()` 입력 = ledger 바이트 + pin된 policy(그래프 정의 포함). 핸들러·술어는 ledger fact만 읽는다. LLM 판단이 라우팅에 필요하면 **노드가 fact를 기록**(예: `review`의 verdict는 제어기가 reviewer subprocess 산출물을 파싱해 `evidence.review`로 기록 — #28·#34 규칙 그대로)하고 엣지는 그 fact를 읽는다.
- 원칙 1: gate 입력은 harness/profile이 고정한 것만. 그래프가 `exec` 노드를 아무리 붙여도 **profile `gates[]`에 선언되지 않은 실행 결과는 라우팅 전용**이지 gate 입력이 아니다(§4.2 T2). 라우팅 전용이 사람 승인·gate를 건너뛰는 분기를 만들지 못하게 `approval`·필수 exec·run scope `verify`/`review`/`spec_check`는 `done`의 지배자여야 한다(V09·V10·V20 — 리뷰 F H1). 에이전트 선언(criteria 문구·plan·spool)은 라우팅에만.
- 원칙 6·R8: 자유 조립은 허용, `default` 승격은 #409 통과만. 미측정 그래프는 명시 선택 + 배너 + pin 기록(§6.3). **측정 전 자동 default 없음**(리뷰 E7·F H5).
- §0.3: LangGraph·Temporal 비도입. 이 제안의 해석기는 §6 `af` 안의 순수 함수 + `continue`의 효과 실행이다.
- AGENTS.md "하지 않을 것": 사전 차단 2규칙·lifecycle 면제 4동사 불변(새 동사 `composition validate`는 일반 명령, §4.5). 자기 신고(marker·prose·`.finished`) 불인정 → v1 `required_markers`는 이관하지 않는다(§8.2). 실행 파일 4등급 → `exec` 노드는 등급 선언 필수(§4.2). 메모리 엔진 없음 → 노드 kind에 recall·memory 없음.
- 회귀 계약(대응표 `graph-invariant`): #224 pin·실행 중 교체 금지·무효 pin은 `blocked(bundle_invalid)`·승인 금지·fallback 금지, #287·#178·#406 도달성·완료 도달·route key 일치·재작업 상한·forward 진입 비산입, #38·#55 진입점 간 판정 동일·단일 loader, #182 순환 위 rework key 엣지의 target은 collector, #206·#324·#300 unknown key·route target·중복 키 거부, #3 재진입 artifact 무효(G23), #255·#130·#138 gate는 all phase·CI 유예 없음(1단계).
- §17 arm 매핑: L1-min/L1-crit(그래프 없음)·L2·B/C/D 불변. 새 그래프는 R 메뉴 변경 = treatment 변경(에픽 D10)이라 R2로 별도 사전등록.

---

## 2. 그래프 모델

### 2.1 정의
`Graph = (id, version, nodes, edges, entry, policy_defaults)`. 노드는 `(name, kind, params, scope, phase)`, 엣지는 `(from, key, to)`(5단계부터 `when?`). `kind: graph`는 정확히 하나의 `done` 노드를 가진 run 수준 그래프, `kind: subgraph`는 `exit` 노드들로 끝나는 재사용 조각이다. 그래프는 **로드 시 정적으로 전개**된다(subgraph 인라인, 파라미터 치환) — `next()`가 보는 것은 전개된 그래프이며 bundle에는 원문과 전개본 둘 다 들어간다(`bundle.pinned.graph`, §3.1).

**실행 중 유일한 동적 형상**: `fan_out`이 pin된 plan rev의 task 목록만큼 task-scope subgraph 인스턴스를 만든다(R4 "병렬 분해 여부는 에이전트가 판단"은 **데이터**(plan)로 들어오고 **구조**(그래프)는 그대로다). 인스턴스 path는 `…/fan_out[<task_id>]/<subgraph id>/<node>`.

**스코프**: `run`(기본) | `task`(fan_out 안에서만). task-scope 노드는 run-scope fact를 읽을 수 있지만 run-scope fact를 만들지 못한다(V12). receipt는 scope 키 `(run, task?, node_invocation)`을 가진다.

### 2.2 노드 kind (코어, 닫힌 집합)
emits는 kind에 고정되고 **forward key**와 **rework key**로 나뉜다. `retry`·`event` key는 §2.4의 특수 class다. 내부 blocked는 엣지가 아니라 kind 핸들러가 돌려주는 `block(reason)`이다.

| kind | 실행 주체 | requires (현 scope) | produces | forward key | rework key | 특수 key | 내부 blocked | 단계 |
|---|---|---|---|---|---|---|---|---|
| `spec` | 제어기(+에이전트 작성) | — | `spec.baselined(rev)` | `baselined` | — | — | — | 1 |
| `plan` | 제어기 validator(+에이전트 `plan submit`) | `spec.baselined` | `plan.validated(rev)` | `validated` | — | — | `plan.rejected` 누적 ≥ `policy.max_plan_submissions`(기본 5) → `attempt_cap` | 1(`max_tasks: 1`) · 3(N) |
| `agent_step` | worker(모델 CLI) 또는 1단계 bound host 세션 | kind param으로 선언(기본 `spec.baselined`) | `worker.*`, `evidence.tree`, spool(untrusted) | `exited` | — | — | retry 횟수 ≥ `policy.max_attempts` → `attempt_cap`; budget·timeout·unknown은 §4.1 그대로 | 1 |
| `test_first` | 제어기 probe(§9 G3) | `evidence.tree` | `evidence.test_first` | `green` | `missing` | — | `gate_unavailable` | 1 |
| `verify` | 제어기, verify Landlock profile, 대상 sha clean checkout | `evidence.tree` | `evidence.verify`(gate), run scope면 `evidence.integrity`도 | `green` | `fail` · `error` | — | `gate_unavailable`; `invalid(checkout_changed)` → `verify_invalid`(비소비, `continue`가 재실행); `invalid(metadata_changed)` → `repo_metadata_tampered` | 1 |
| `review` | 제어기가 띄운 reviewer subprocess 2+ | `evidence.tree`(+ 그 sha의 `evidence.verify`) | `evidence.review` | `approve` | `request-changes` | — | 판정 불능 재시도 1회 → `review_unavailable`. **verdict round counter는 kind 안에 없다**(round는 collector 성질, §2.4) | 1 |
| `spec_check` | 제어기(`verify-done` 매핑) | `evidence.verify`, `evidence.spec` | `spec.checked` | `met` | `unmet` | — | — | 1 |
| `approval` | 사람 / harness / CI principal | param `display`(artifact ref) | `approval.<kind>` | `approve` · `skipped` | `reject` | — | `approval_unavailable`(CI principal에서 `ci: block`). **timeout 없음**(D-G9) | 5 (`merge`는 6) |
| `fan_out` | 제어기 dispatcher(`run-tasks`) + join | `plan.validated` | task별 인스턴스·`ws.allocated`, `fan_out.joined` | `joined` | — | — | 인스턴스 내부 blocked가 run을 block | 3 |
| `integrate` | 제어기, integration ws | `fan_out.joined` 직후만 | `integration.merged` · `integration.conflict` | `merged` | — | `conflict`(**retry**: 대상은 직전 `fan_out`, 충돌 task attempt+1·gen+1) | `io` | 3 |
| `ci_watch` | 제어기 관측(`continue`) | PR run 입력(`publication`) | `evidence.ci` | `green` · `merged` · `skipped` | `closed` · `error` | `comments` · `ci-failed`(**event**) | `pending`은 wait; `ci-failed` 누적 ≥ `policy.ci_repair_rounds_max`(기본 3, v1 `CI_REPAIR_MAX_ROUNDS`) → `ci_repair_cap` | 6 |
| `exec` | 제어기가 띄운 분류된 실행 파일(§4.2 T1/T2), **exec profile** | node type 선언 | `evidence.exec {node_type, node_type_digest, sha, exit, verdict\|null, receipt_ref}` | `ok` + node type이 forward로 선언한 verdict + `unavailable`(선택 노드만) | `fail` + node type이 rework로 선언한 verdict | — | `required: true` 노드 unavailable → `exec_unavailable`(비소비). verdict ∉ enum → `fail` | 5 |
| `subgraph` | (로드 시 전개) | 전개된 노드가 결정 | — | subgraph의 `exits[]`(각각 forward\|rework 선언) | | | — | 5 |
| `exit` | — (subgraph 종단) | — | — | — | — | — | — | 5 |
| `done` | 제어기 | **고정**: ∀ profile 필수 gate `evidence.verify(green, tree_hash=int HEAD)` ∧ ∀criterion `evidence.spec` ∧ `evidence.review(approve, tree_hash=int HEAD)` 독립 2+ ∧ (`evidence.integrity.ok` ∨ `policy.integrity=warn`) ∧ `evidence.tree`(미커밋 0) ∧ 결속된 spec rev·plan rev가 최신 | `run.done` | — | — | — | 미충족 → `done_unmet{missing[]}`(비소비, 재평가형) | 1 |

- `blocked`·`aborted`는 **노드가 아니다**(§4.1의 overlay). 출구는 `continue`(관측 fact 기록 → `next()` 재계산) 하나, 모든 사유에서 복구 명령 통과(§6). 해소 규칙은 §7.3 표.
- 그래프가 선언한 차단: 엣지 target으로 의사 노드 `@blocked`를 허용한다(v1 `block` target 11곳의 이관 경로, **D-G2**). 기록은 `run.blocked(reason=graph_declared, node, key)`, `approval_command` 없음(approval 노드의 `reject`는 예외 — token 재발급). 의미는 v1 `block`과 같다: **제자리 정지 후 재판정** — `continue`가 같은 invocation을 재평가하고(관측 kind는 재관측·재실행, `approval`은 새 `approval.*` fact), 같은 key가 나오면 유지(`run.blocked` 재기록 없음). 사용자는 fact를 바꾸거나 `abort`한다. §4.1의 `verify_fail`은 이 사유의 한 경우(`graph_declared{node: verify_run, key: fail\|error}`)로 흡수된다.
- `emits`는 kind에 고정된다. 노드 param으로 key를 늘리거나 줄일 수 없다(`exec`의 verdict enum과 forward/rework 분류만 node type 선언에서 온다). 제어기만 key를 계산하므로 worker의 `verdict:` 줄·spool은 key가 아니다(#102·#206). `review`의 verdict 파싱은 reviewer subprocess 산출물에 대한 v1 규칙(코드펜스 무시·fail marker 우선, #28·#34)이다.
- `agent_step.workspace ∈ {integration, task}`: 1단계는 `integration`(bound int ws, 단일 세션), 3단계 task-scope는 `task`. `agent_step.skills[]`(name@sha, prompt 주입)과 `prompt_ref`(bundle 안 파일)는 render 입력이다. `collector: true` + `rounds_max`는 §2.4.
- `verify`는 항상 profile `gates[]` **전부**(`--phase all`, #130·#138)를 대상 sha에서 돌린다. 노드가 gate 부분집합을 고를 수 없다(원칙 1·C9). `execution: ci` 필수 gate도 1단계 로컬 실행(r2 D4). task scope면 task HEAD, run scope면 int HEAD. `error`는 §9 (4)(timeout·receipt 부재), `fail`은 exit≠0·테스트 0건.

### 2.3 엣지 (1~4단계: 조건 없음)
```yaml
edges:
  - {from: verify, key: green, to: review}
  - {from: verify, key: fail,  to: work}
  - {from: verify, key: error, to: "@blocked"}
routes:            # 무조건 엣지의 sugar. 로더가 edges로 정규화한다
  review: {approve: spec_check, request-changes: work}
```
- 모든 `(from, key)`에 엣지가 **정확히 하나** 있다(V04). 낼 수 없는 key의 엣지는 오류(V03). 따라서 결정성은 자명하다(INV-2).
- `@blocked`는 어느 key에서나 target이 될 수 있고 `done`·`exit`는 나가는 엣지가 없다.

#### 2.3.1 조건 술어 `when` (5단계 재제안, 잠정 사양)
r0는 `fact·count·policy` 3종 문법을 1단계부터 구현하자고 했으나 1~4단계 내장 그래프에 사용처가 없고(F §3-1·M8), 술어가 있으면 `leader.observed`·`node.*`로 해석기 내부 상태에 라우팅을 거는 길(F M1)과 부재 값·우선순위 미정의(E10·F L6)를 닫아야 한다. 5단계 착수 시 **실제 요구 사례 목록**과 함께 아래 최소 사양으로 재제안한다.
- 문법: `guard := disj; disj := conj ("or" conj)*; conj := atom ("and" atom)*; atom := "not" atom | "(" disj ")" | fact_ref ".exists" | fact_ref "." FIELD ("==" | "!=") ENUM | count_ref ("==" | "<" | "<=" | ">" | ">=") INT`. 우선순위 `not > and > or`. 산술·문자열·시간 없음.
- `fact(TYPE)`의 TYPE은 **from 노드의 `produces`** ∪ 진입 시 결속된 상태 fact(`spec.*`·`plan.*`) ∪ (from이 `approval`이면 그 `approval.<kind>`)만. `leader.observed`·`node.*`·`edge.taken`·`policy.pinned`·`cost.*`·`evidence.command`·spool은 참조 불가(V13). FIELD는 스키마의 enum·bool·int 스칼라만.
- 창: 현 invocation(from)에서 produce·adopt된 fact. 부재는 **거짓**(`.exists`만 존재 검사). `count(TYPE)`는 같은 창.
- 같은 `(from, key)`의 엣지는 선언 순서 first-match, 마지막은 `when` 없는 default, `when` 없는 엣지 **뒤에** 같은 `(from, key)`의 엣지가 또 오면 unreachable 오류(V04′). 파싱·타입 검사는 로드 시. "배타성 증명"은 기각(판정 불가).
- 분기가 지배자 집합을 바꾸지 못한다는 V20은 술어 유무와 무관하게 적용된다.

### 2.4 루프 상한과 엣지 class
- class 도출(선언 아님): `rework` = from kind의 **rework key**로 `collector: true` 노드에 들어가는 엣지. `retry` = `integrate.conflict` → 직전 `fan_out`(충돌 task의 attempt+1·gen+1, `policy.max_attempts`로 상한). `event` = `ci_watch`의 `comments`·`ci-failed` 엣지(v1 `_PR_EVENT_ROUTE_KEYS`). `forward` = 그 외(forward key 엣지, 그리고 순환 위에 있지 않은 rework key 엣지 — 예: `verify.fail → @blocked`, subgraph의 `verify.fail → exit(abandoned)`).
- **V07(v1 `_uncapped_cycle_phases`의 형식)**: 전개 그래프 G에서 rework·retry·event 엣지를 뺀 잔여 G′가 **DAG**여야 한다. G′의 순환은 전부 오류로 보고하고, 그 순환 위에 있는 rework key 엣지 중 target이 collector가 아닌 것을 이름으로 함께 보고한다(#182: 순환 위의 rework key 엣지는 target이 collector여야 한다 — 순환 밖 rework key 엣지는 허용, F M2). "순차(forward key) 진입만으로 collector에 닿는 순환"은 G′에 남으므로 자동으로 오류다. 모든 단순 순환을 열거할 필요가 없다(E3).
- **round**: `edge.taken{class: rework}`마다 `round` = 같은 `(collector, scope 인스턴스)`로 들어간 rework 엣지 수(run 시작부터, 리셋 없음 — v1 target별). `round > collector.rounds_max`가 되는 엣지는 밟지 않고 `blocked(<reason>)`: from kind가 `review`면 `review_cap`, `spec_check`면 `plan_revs_exhausted`, 그 외 `rework_cap`. **forward key로 collector에 들어가는 진입은 세지 않는다**(#406 F13의 v2 대응: v1이 세지 않는 것은 route 없는 phase의 fallthrough `none`뿐이고 v2에서 그 역할은 forward key가 한다; `when` 유무는 산입과 무관). 상한 도달은 차단이지 통과가 아니다(#178).
- `event` 순환은 상한 밖이지만 각 event 엣지는 새 `evidence.ci.observation_seq`가 있어야 밟을 수 있고(외부 이벤트 없이 되돌지 않음), `ci-failed`는 kind 내부 `ci_repair_rounds_max`로 막는다(v1 `test_ci_repair_blocks_after_third_completed_repair`). `retry`는 attempt 상한으로 막힌다.
- attempt와 round는 별개다(F H6): `cause: retry`(crash·timeout·unknown·`task.failed`)만 attempt를 올리고 `policy.max_attempts`에 걸리며(`attempt_cap`), rework 재진입은 attempt를 올리지 않는다(새 invocation·새 nonce·token 갱신 — fencing 유지, §3.2).
- 전역 안전망: `policy.max_node_invocations` → `blocked(graph_fuel)`. 기본값은 로더가 계산한 구조 상한 `fuel_bound = Σ_{node}(1 + Σ_{collector c} rounds_max(c)) × (kind=agent_step ? 1+max_attempts : 1)`(task-scope 노드는 `× policy.max_tasks`) — V07이 성립하면 invocation 수가 이 값을 넘지 않는다 `[추정: 상한의 타이트함은 구현에서 property test]`. policy는 낮출 수만 있다(V14).
- 새 `blocked` 사유: `attempt_cap`·`rework_cap`·`graph_fuel`·`graph_declared`·`approval_unavailable`·`done_unmet`·`verify_invalid`(1단계), `exec_unavailable`(5), `ci_repair_cap`(6). `verify_fail`은 `graph_declared`로 흡수. 전부 §6·§12 고정 enum, 복구 명령 통과, approval_command 없음(**D-G8**).

### 2.5 종료
- `done` 하나, 나가는 엣지 없음(V06). 전제는 kind 고정(§2.2)이고 `disposition: handoff|pr`(v1 `completion_disposition`)만 param. `pr`은 DONE 후 int 브랜치 push(§7.4) — push·leader ff·merge는 **run 밖**이며 노드가 아니다(G14·#225). `done` 핸들러는 전제에 쓰는 receipt를 자기 invocation에서 adopt하고(`node.adopted`), 전부 충족될 때만 `run.done`; 아니면 `block(done_unmet, missing[])`.
- subgraph의 종단은 `exit {name}`이고 부모가 `exits[]`를 key로 받는다. `fan_out.each.subgraph`의 exits는 정확히 `[evidenced]`(V12, F L4).

### 2.6 내장 그래프와 §4.1 투영 — validator 자기 검증
`policy` 기본값: `max_plan_revs: 2`, `review_rounds_max: 3`, `max_attempts: 3`, `max_plan_submissions: 5`.

**`core-stage1@1`(1단계)**
```yaml
id: core-stage1
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md,
               collector: true, rounds_max: policy.review_rounds_max}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: work}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
```
엣지 표(10):

| # | from | key | to | class | collector |
|---|---|---|---|---|---|
| e1 | spec | baselined | plan | forward | — |
| e2 | plan | validated | work | forward | —(forward key → collector, 비산입) |
| e3 | work | exited | verify | forward | — |
| e4 | verify | green | review | forward | — |
| e5 | verify | fail | work | rework | work |
| e6 | verify | error | work | rework | work |
| e7 | review | approve | spec_check | forward | — |
| e8 | review | request-changes | work | rework | work |
| e9 | spec_check | met | done | forward | — |
| e10 | spec_check | unmet | plan | rework | plan |

단순 순환(4)과 끊는 엣지: C1 `work→verify→work` {e3,e5}: e5 · C2 {e3,e6}: e6 · C3 `work→verify→review→work` {e3,e4,e8}: e8 · C4 `plan→work→verify→review→spec_check→plan` {e2,e3,e4,e7,e10}: e10. 잔여 G′ = {e1,e2,e3,e4,e7,e9} = 선형 사슬 → DAG ✓(V07). V03 ✓(모든 key가 §2.2 emits), V04 ✓(key당 1개: spec 1·plan 1·work 1·verify 3·review 2·spec_check 2), V05 ✓(entry에서 7노드 도달, 7노드에서 done 도달), V06 ✓, V08 ✓(`plan`←`spec.baselined`, `verify`←`evidence.tree`(work), `review`←`evidence.tree`+`evidence.verify`, `spec_check`←`evidence.verify`·`evidence.spec`(spec/work), 모두 entry→노드 전 경로 지배), V09 ✓(`verify`는 done 지배자), V09′ ✓(`verify` 뒤 경로 `review→spec_check→done`에 HEAD 이동 kind 없음), V10 ✓(`review(run, 2)`·`spec_check` 지배자), V12 ✓(task scope 없음, `workspace: integration`은 run scope), V14 ✓(collector `plan`·`work`에 rounds_max), V20 ✓(approval·exec 없음). fuel_bound = 6 노드 × (1+2+3) + `work` 6×(1+3) = 36 + 24 = **60**.

**`core-v2@1`(3단계, candidate)**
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
  integrate:  {merged: verify_run, conflict: fan_out}      # retry: 충돌 task만 gen+1 새 ws, attempt+1
  verify_run: {green: review_run, fail: "@blocked", error: "@blocked"}   # §4.1 verify_fail 그대로(F C1(2))
  review_run: {approve: spec_check, request-changes: plan}              # 새 plan rev(fix task), §4.1 verifying→planned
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
  review: {kind: review, scope: task, min_approvals: 2}
  ok:     {kind: exit, name: evidenced}
routes:
  work:   {exited: verify}
  verify: {green: review, fail: work, error: work}
  review: {approve: ok, request-changes: work}
```
(`task-tdd@1` = `work → test_first → verify → review → ok`; `test_first.missing → work`, `verify.fail|error → work`, `review.request-changes → work`. 5노드·8엣지, 순환 4개 모두 rework 엣지로 끊김, 잔여 선형. 구조를 바꾸는 파라미터는 없으므로 TDD 여부는 subgraph 선택으로 표현한다, §4.3.)

run 엣지 표(12) + task-core 엣지 표(6, 인스턴스 path `fan_out[t]/task-core/…`):

| # | from | key | to | class | collector |
|---|---|---|---|---|---|
| r1 | spec | baselined | plan | forward | — |
| r2 | plan | validated | fan_out | forward | — |
| r3 | fan_out | joined | integrate | forward | — |
| r4 | integrate | merged | verify_run | forward | — |
| r5 | integrate | conflict | fan_out | **retry** | —(attempt 상한) |
| r6 | verify_run | green | review_run | forward | — |
| r7 | verify_run | fail | @blocked | — | — |
| r8 | verify_run | error | @blocked | — | — |
| r9 | review_run | approve | spec_check | forward | — |
| r10 | review_run | request-changes | plan | rework | plan |
| r11 | spec_check | met | done | forward | — |
| r12 | spec_check | unmet | plan | rework | plan |
| t1 | work | exited | verify | forward | — |
| t2 | verify | green | review | forward | — |
| t3 | verify | fail | work | rework | work |
| t4 | verify | error | work | rework | work |
| t5 | review | approve | ok(exit evidenced) | forward | — |
| t6 | review | request-changes | work | rework | work |

단순 순환(6)과 끊는 엣지: R1 `fan_out→integrate→fan_out` {r3,r5}: r5(retry) · R2 `plan→fan_out→integrate→verify_run→review_run→plan` {r2,r3,r4,r6,r10}: r10 · R3 `plan→…→spec_check→plan` {r2,r3,r4,r6,r9,r12}: r12 · T1 {t1,t3}: t3 · T2 {t1,t4}: t4 · T3 {t1,t2,t6}: t6. 잔여 G′: run {r1,r2,r3,r4,r6,r9,r11} 선형, task {t1,t2,t5} 선형 → DAG ✓(V07; r0의 `conflict → fan_out`이 V07을 깨던 문제는 class `retry`로 해소, E2·F C1(1)). V03 ✓, V04 ✓(integrate 2·verify_run 3·review_run 2·spec_check 2), V05 ✓(`@blocked`는 노드가 아니고 `verify_run`은 `green`으로 done에 닿음), V06 ✓, V08 ✓(`integrate`←`fan_out.joined`, `verify_run`←`evidence.tree`(integrate가 int HEAD로 기록), task `verify`←`evidence.tree`(work)), V09 ✓(`verify_run` 지배자), V09′ ✓(`verify_run` 뒤 `review_run→spec_check→done`), V10 ✓, V12 ✓(task-scope 노드는 `fan_out.each` 안에만; `integrate`는 `fan_out.joined` 직후; `conflict` target = 직전 `fan_out`; `exits == [evidenced]`; `workspace: task`는 task scope), V14 ✓(collector `plan`·`work`), V20 ✓. fuel_bound = run 8×(1+2+3)=48 + task 인스턴스당 (verify·review·ok 3×6 + work 6×4 = 42) × `max_tasks`(32) = 1344 → **1392**.

| §4.1 상태/전이 | 그래프 요소(`core-v2`; 1단계는 `core-stage1`의 같은 라벨) |
|---|---|
| `created → spec_pending` | `start` → `node.entered(spec, cause: start)` |
| `spec_pending → planned` (criteria≥1 ∧ verifier 1개) | `spec.baselined` → r1 |
| `planned → executing` (`plan.validated`) | r2(1단계: e2) |
| `executing → integrating` (∀task evidenced) | 모든 인스턴스 `exit(evidenced)` → `fan_out.joined` → r3 |
| `integrating → executing` (conflict, 새 ws base=int HEAD) | r5(retry; ready task만 재할당) |
| `integrating → verifying` (merged ∧ verify.rerun=0) | r4 |
| `verifying → done` | r6 → r9 → r11(done 전제는 kind 고정) |
| `verifying → planned` (unmet ∨ request-changes, plan_rev < max_plan_revs) | r10·r12(collector `plan` round) |
| `verifying → blocked(review_cap \| plan_revs_exhausted)` | r10·r12 상한 도달(from kind별 사유) |
| `verifying → blocked(verify_fail)` | r7·r8 = `graph_declared{verify_run, fail\|error}`(1단계는 e5·e6 rework — 단일 worker가 고친다, v1 `default.yaml` gates → fix-loop) |
| `* → blocked(...)`, `blocked → resume_to` | overlay; `resume_to` = invocation(§7.3) |
| `* → aborted` | `abort` 동사, 노드 아님 |

`status_json.current_phase`는 활성 run-scope invocation의 `phase` 라벨이다(v1 바이트 호환 §5 유지; task 인스턴스가 돌 때는 `executing`). 즉 §4.1은 이 그래프의 투영이며 정본 §4.1은 "내장 그래프의 투영"으로 재서술한다. 1단계에 `plan` 노드를 두는 이유(**D-G12**): §6 `plan submit`·`plan.validated`·`plan_rev` 무효화가 1단계 ledger 타입에 이미 있고, `max_tasks: 1`로 §4.2 task 상태를 1개로 고정하면 3단계 전환이 param 변경 + `fan_out`·`integrate` 삽입뿐이다.

---

## 3. 상태·재진입 (R2·G23)

### 3.1 ledger가 유일한 checkpoint
새 레코드 타입(§5 집합에 추가, schema 1에 1단계부터 — **D-G10**):
- `node.entered {invocation, path, kind, scope, task?, cause: start|instance(fan_out seq)|retry(attempt), inputs{type: seq}}` — 엣지가 아닌 진입만(그래프 진입, `fan_out` 인스턴스 생성, `agent_step` retry). crash 복구는 레코드를 만들지 않는다(`resume_to`는 projection, F L3).
- `edge.taken {from_invocation, key, facts[seq], to_path, to_invocation, class, collector?, round?, inputs{type: seq}}` — **from의 exit와 to의 entry를 한 레코드로** 기록한다. 세 레코드 사이에서 제어기가 죽는 부분 기록은 존재하지 않는다(E4): append 전 사망 → 다음 `next()`가 같은 Decision(INV-2), append 후 효과 전 사망 → 효과는 멱등(§14.1; spawn은 `attempt.reserved` CAS 선행). `facts[]`는 key 계산 근거(감사 I3), `inputs{}`는 to 노드가 결속하는 상태 fact의 seq(§3.3).
- `node.adopted {node_invocation, receipt_ref, sha}`(r2 G23 그대로).
- `bundle.pinned.graph = {id, version, digest_source, digest_expanded, treatment_digest, subgraphs{id@version: digest}, node_types{name@version: digest}, prompts{ref: digest}, loader_format, source: {path, blob_oid, last_commit, author} | null(kit), eval_status}` — 새 타입이 아니라 기존 `bundle.pinned`의 필드. `source`는 `start`가 leader에서 1회 관측(`git log -1 -- <path>`, F M11).
projection(`status.json`)은 활성 invocation 집합(`node.entered` ∪ `edge.taken.to` − `edge.taken.from` − retry로 대체된 것 − 종단), round 카운터, fuel, `resume_to`를 ledger에서 재계산한다. 프로세스 메모리·대화 이력에 있는 상태는 없다(원칙 3).

### 3.2 node invocation id와 attempt
`invocation = (run_id, path, seq)`. `path`는 전개 그래프의 정적 경로(`core-v2/fan_out[t3]/task-tdd/work`), `seq`는 그 path의 진입 횟수(단조). **attempt**는 §3 개념 모델대로 task당 단조 식별자이며 `agent_step` invocation마다 새 `attempt.reserved{nonce}`가 생긴다(token = `HMAC(run_secret, task, attempt, nonce)` 그대로, invocation은 token에 넣지 않음, §4.2 fencing 불변). **상한은 둘이다**: `policy.max_attempts`는 **한 invocation 안의 retry 횟수**(`cause: retry` — crash·timeout·unknown·`task.failed`)에 걸리고(`attempt_cap`), rework 재진입은 collector `rounds_max`에 걸린다(§2.4). 정본 §4.2의 "`failed → ready`는 attempt+1, 상한 `max_attempts`"는 이 retry 상한이다(F H6).

### 3.3 fact 분류·입력 결속·receipt 재사용
fact는 세 부류이고 `requires`·술어·`done`이 읽는 규칙이 다르다(E1):
- **상태 fact**(`spec.baselined(rev)`·`spec.delta_confirmed`·`plan.validated(rev)`·`plan.rejected`·`task.*`·`ws.allocated`·`integration.merged|conflict`·`fan_out.joined`·`approval.*`): 기록 seq부터 유효하고 새 rev·무효화로 대체된다. 노드 진입 시 `edge.taken.inputs`/`node.entered.inputs`에 **최신 유효 seq를 결속**하고 핸들러·render는 결속된 것만 읽는다. 이전 invocation이 만들었어도 유효하면 읽는다(`spec → plan`의 `spec.baselined`가 창 밖이라 막히던 r0 모순 해소).
- **receipt**(`evidence.verify|test_first|exec|review|spec|integrity|tree`): sha 결속 불변 캐시(§9 캐시 키 `(sha, argv, toolchain digest, env allowlist digest, profile digest)` ⊕ exec는 `node_type_digest`). 노드가 쓰려면 **현 invocation의 `node.adopted`** 가 있어야 한다. 재진입 = 새 invocation = 이전 adoption 무효(#3). 재채택 조건 = receipt sha == 현 invocation의 HEAD ∧ closure·plan_rev·profile digest 무효화에 안 걸림(G23). integration verify는 캐시 없음.
- **관측**(`leader.observed`·`evidence.ci`·`worker.*`·`toolchain.observed`): 활성 invocation의 핸들러만 자기 창(진입 seq 이후)에서 읽는다. 술어·`requires`의 대상이 아니다.
- V08(정적)은 `requires`의 각 타입이 entry→그 노드의 모든 경로에서 produce됨(지배)을 검사하고, 런타임은 상태 fact는 결속·receipt는 adoption으로 충족을 판정한다 — 같은 입력 결속 규칙의 정적/동적 면이다.
- plan rev 변경은 downstream 전체(해당 rev의 task 인스턴스·그 adoption)를 무효화한다(§3 "변경은 새 rev + downstream 무효화"). `fan_out` 재진입은 plan rev가 같으면(retry 경로) ready task만, 다르면 전부 새 인스턴스.
- `done`은 receipt의 sha == int HEAD, 결속된 spec rev·plan rev == 최신을 함께 확인한다(E1 대안 그대로).
- 압축·세션 교체(R2): 프롬프트는 `render(ledger, invocation)` = 노드 `prompt_ref` + skills + 결속된 상태 fact·그 scope의 receipt 요약 + 금지 사항. SessionStart·PreCompact 재주입은 §8.3 그대로. handoff(§8.3)는 invocation 단위로 `handoff.written{invocation}`이며 검증 결과·권한·gate 위치를 상속하지 않는다.

### 3.4 approval 노드의 token
진입 시 `node.entered`/`edge.taken` + pause. `status_json`: `next_command = af continue --worktree <int>`, `approval_command = next_command + ' --approve <token>'`, token = `(run, invocation, display artifact digest)` 결속(§5·#290·#291). `continue --approve` → `approval.<kind> {authorized_by, recorded_by, invocation, artifact_digest}` → key `approve`. artifact가 바뀌면 거부(새 invocation 필요). leader status 축 drift ack(`approval.leader_drift_ack`)는 노드가 아니라 §7.2 overlay 그대로 — 그래프에 drift 노드를 두지 않는다. **timeout 없음**(D-G9): I12 "무한 대기 방지"는 CI principal의 `ci: block|skip`으로 충족되고 `status`가 대기 경과를 표시한다. `approval`은 run scope만(V12, F L9 — `status_json.approval_command`는 키 1개).

---

## 4. 조립 단위와 확장 API

### 4.1 선언형 정의 포맷
- 파일: kit `src/agent_flow/compositions/<id>/<version>.yaml`(배포 자산, digest root, §10.3) 또는 프로젝트 로컬 `<leader>/.agent-flow/compositions/<id>.yaml`(**D-G3**). YAML만. 최상위 키(strict, #324): `id, version, kind, description, entry, exits(subgraph), scope(subgraph), params(subgraph), nodes, edges|routes, policy, requires_profile`. 중복 키·비문자열 키·merge 키는 파일·줄·키를 담은 오류(#300, 원문 바이트 규칙 — G15와 같은 로더; node type·subgraph·manifest에도 동일 적용, 배포 YAML CI 검사 포함 — E 부기). digest는 원문 바이트.
- 노드 공통 키: `kind, scope?, phase?, collector?, rounds_max?, requires?(추가분만; kind 기본에 더함)`. kind별 param은 §2.2.
- `policy`: 그래프가 **기본값만** 제안한다(`max_parallel, max_attempts, max_plan_revs, max_plan_submissions, review_rounds_max, ci_repair_rounds_max, max_tasks, max_node_invocations, approvals, integrity, …`). `start`가 CLI·profile과 합쳐 pin하고 이후는 pin이 이긴다(§6 `policy.override`). treatment digest가 고정하는 policy 키는 사전등록 범위(§6.1)에 들어간다.
- `requires_profile`: `{test_paths: true, gates: [test]}`처럼 profile 선언 요구. `start`가 pin된 profile과 대조해 미충족이면 거부(r2 D11의 일반화).
- JSON Schema를 kit에 동봉(`compositions/_schema.json`, digest root). validator는 schema + §5 의미 검사.
- **저장소 안 그래프 파일의 지위(F H2)**: `.agent-flow/compositions/**`·`node-types/**`는 사용자 소유 경로(install 불간섭 #242, leader 보호 집합 포함)이지만 worker의 task ws·1단계 int ws에는 사본이 있다. 따라서 `evidence.integrity`에 flag **`composition_changed`**(`base_oid..HEAD`/`integration_base_oid..int HEAD` diff가 그 경로를 건드림)를 신설하고 기본 `block`으로 둔다. 해제는 task `write_scope`에 그 경로를 명시 포함 + `approval.spec_item(authorized_by=human)`. `custom` 그래프의 `start`는 `bundle.pinned.graph.source`를 기록·표시하고, 같은 id의 직전 run과 digest가 다르면 `--composition-digest <sha>` 확인을 **요구**한다(첫 run은 배너만).

### 4.2 노드 타입 레지스트리와 신뢰 등급
| 등급 | 무엇 | 실행 파일 등급(§13) | 실행 위치/sandbox | 출력의 지위 | 추가 방법 |
|---|---|---|---|---|---|
| **T0 코어** | §2.2 kind 전부 | kit 소유(i) | 제어기 프로세스(`spec·plan·spec_check·fan_out·integrate·approval·done`), verify profile(`verify·test_first`), reviewer profile(`review`), worker(`agent_step`) | gate/라우팅 — kind가 정함 | kit 릴리스만 |
| **T1 exec, kit 소유** | kit이 배포하는 판정기(예: architecture-lint를 노드로) | (i) sha256 pin + 실행 전 검증 | exec profile(아래), 대상 sha checkout | profile `gates[]`에 있으면 gate, 아니면 라우팅; `required: true`면 done 지배자(V20) | kit 릴리스 |
| **T2 exec, 프로젝트 도구** | 프로젝트 lockfile로 provisioning되는 명령(예: `uv run my-check`) | (iii) lock@sha, lock 없는 필수는 선언 조건부 PATH + self-import | exec profile, 대상 sha checkout | **profile `gates[]`에 선언된 것만 gate**; 그 외 라우팅 전용(원칙 1, **D-G5**). 분기는 비지배 노드 사이에서만(V20) | 프로젝트 로컬 node type 선언(§4.4) |
| **T3 모델** | `agent_step`·`review` | provider CLI(iv) 경로 pin | worker/reviewer launcher | `agent_step`은 증거를 만들지 않음(spool untrusted); `review`는 `evidence.review` | 없음 — 플러그인이 모델을 직접 띄울 수 없다 |

- **exec profile(E5·E6, D-G15)**: T1·T2 exec는 verify profile이 아니라 더 좁은 Landlock/seatbelt allow-list에서 돈다 — 읽기 = 대상 sha checkout + (ii) pin 경로의 toolchain 디렉터리 + run scratch, 쓰기 = run scratch + 제어기가 지정한 receipt 경로. HOME·`/`·자격증명 디렉터리 없음. env = `{PATH(pin 디렉터리), TMPDIR, AF_RECEIPT_PATH}`뿐(provider env·`worker_env_allowlist` 비전달). **네트워크는 항상 차단**(`unshare -n` 또는 seatbelt `(deny network*)`, policy로 열 수 없음) `[추정: Landlock + 네트워크 namespace 조합은 이 컨테이너의 `unshare -rn` 실측으로 가능, macOS는 seatbelt 문자열]`. backend가 이를 못 주면 **T2 노드를 가진 그래프는 `start`가 거부**한다(capability 미충족, V02). 이 조건 아래에서만 "모델을 띄우는 kind는 둘뿐"(§16.2 비용 커버리지·#25 reviewer 독립성)이 성립한다; T1은 kit 코드라 릴리스 리뷰가 담당한다. 명령별 사전 차단표는 만들지 않는다(AGENTS.md).
- node type 선언(T1/T2): `compositions/node-types/<name>.yaml` = `{name, version, tier: kit|project, argv[] (등급 선언 포함), required: bool, receipt: {schema: closed JSON, verdict_enum: {forward: [...], rework: [...]}}, produces: [evidence.exec], timeout_s}`. argv에 그래프 파라미터 치환 **없음**(§11 주입 차단). receipt는 stdout이 아니라 제어기가 지정한 경로의 JSON 파일(§9 `evidence.verify` receipt와 같은 조건: 선기록 `incomplete`·전후 tree hash·보안 digest bracket·timeout은 `fail`). `evidence.exec`에 `sha`·`node_type_digest`가 있어 INV-5 비교와 캐시 키가 성립한다(F M4).
- registry는 `compositions/registry.json`(배포 자산): `{graphs{id@version: digest}, subgraphs{...}, node_types{...}}`. `start`는 kit.json 기록 digest와 대조해 변조 거부(§10.3). 프로젝트 로컬 선언은 별도 파일이며 `custom` 등급이다.
- in-process Python 플러그인(제어기 안에서 import되는 노드 코드)은 **두지 않는다** — 제어기 uid로 임의 코드가 돌고(G21·D3 정신), INV-2 입력이 코드가 되며, 공급망 pin이 digest root 밖으로 샌다. 기각(§10).

### 4.3 subgraph: 재사용·버전·digest·파라미터
- `kind: subgraph`, `id@version`, 원문 digest로 pin. 부모 노드 `{kind: subgraph, ref: task-tdd@1, params: {...}}` 또는 `fan_out.each.subgraph`.
- 파라미터는 **비구조**만: `{type: int|bool|enum|path(bundle 상대, prompt_ref 전용), default}`. 치환 대상은 노드 param 값(예: `rounds_max`, `min_approvals`, `prompt_ref`, `skills[]`의 name@sha는 enum으로 열거). 노드/엣지의 존재를 바꾸는 파라미터(`enabled`, 조건부 엣지 생성)는 없다 — 구조 변형은 다른 subgraph를 쓴다. 이유: 구조 파라미터 = 전개 전에는 검증할 수 없는 그래프 = 동적 그래프(§10 기각). 같은 이유로 r0 D-G7의 "`core + modifiers` sugar(로더가 노드를 삽입)"는 철회한다 — 로더의 구조 변환이기 때문이다.
- 전개: 깊이 상한 `policy.max_subgraph_depth`(기본 4), 자기·상호 재귀 거부(V16), 인스턴스 path 접두(`parent/<node>/<subgraph id>/`). 전개본 digest가 `bundle.pinned.graph.digest_expanded`(INV-2 입력 pin 전용; 측정 키가 아님, F M6).
- 버전: 같은 `id`의 새 `version`은 새 digest = 새 측정 대상. eval_status는 treatment digest 단위(§6).

### 4.4 사용자 정의 노드·그래프 추가 절차
1. **그래프/subgraph**: `.agent-flow/compositions/<id>.yaml` 작성 → `af composition validate <id>`(§5 오류 형식) → `af start --composition <id>`(custom: 배너 + `bundle.pinned.graph.eval_status=custom` + `source` 기록; digest 변경 시 `--composition-digest` 확인). kit 그래프로 올리려면 PR + #409 사전등록(§6).
2. **exec 노드 타입(T2)**: `.agent-flow/compositions/node-types/<name>.yaml` 선언(argv 등급 분류 필수, receipt 스키마·verdict 분류 필수) → validator가 등급 미분류·PATH 탐색·`npx @latest`·절대 경로를 거부(`test_no_unpinned_executable_in_gate_path`의 네 등급 열거 그대로). gate 입력으로 쓰려면 profile `gates[]`에 같은 argv를 선언해야 한다(원칙 1; 노드 선언만으로는 라우팅 전용).
3. **skill**: §11 그대로(`manifest.yaml`의 `attach`는 kind 이름 — `agent_step` 또는 `review`의 angle). manifest `requires/produces`는 노드 계약 검사에 합산된다(V17). profile 기반 필수 skill 라우팅(#109·#95·#135·#227·#273)은 §10.1대로 **불변**(validator 밖).
4. **코어 kind 추가**: kit 릴리스 + §2.2 표 개정 + forward/rework key·blocked 사유 명시 + guard. 사용자 경로 없음.
5. 공유: 그래프 파일은 저장소에 커밋해 팀이 공유한다. 버전은 git + `version` 필드, 식별은 digest, 출처는 `bundle.pinned.graph.source`(I3). 에이전트가 PR로 그래프를 바꾸는 경로는 `composition_changed` integrity flag(§4.1)와 `--composition-digest` 확인이 막는다.

### 4.5 CLI
- `af composition validate <id|path>`·`af composition list`·`af composition show <id>`: 일반 명령(lifecycle 아님, `test_lifecycle_exemption_stays_narrow`), 쓰기 없음. `<path>`는 checkout을 지정할 수 있는 옵션이므로 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류하고 linked worktree 안에서는 `id`만 허용(F L2). `af export --run <id>`에 전개 그래프·invocation trace(`node.*`·`edge.taken`)를 포함(§16).
- `af start`는 `--composition` 없이 돌지 않는다(`default = null`인 동안 사용 가능 목록 + rc 2). `af status`는 활성 invocation path·round·`resume_to`를 projection 줄로 보이되 `status_json` 키는 v1 집합 그대로(새 키 금지, §5).

---

## 5. Validator (정적, `composition validate` + `start`)

| 코드 | 검사 | 원장/근거 | 단계 |
|---|---|---|---|
| V01 | strict schema: 미지 최상위·노드·엣지 키 거부, 중복·비문자열·merge 키 거부(파일·줄·키) | #300·#324·#206 | 5 |
| V02 | 모든 `kind`가 코어 집합 또는 registry node type에 있고 digest가 kit.json/로컬 선언과 일치; `exec` argv는 4등급 중 하나로 분류, 미분류·PATH·`npx @latest`·절대 경로 거부; exec profile capability 없으면 T2 거부 | §13·G4·D-G15 | 5 |
| V03 | 모든 route key ∈ from 노드의 `emits`(subgraph는 `exits`); 낼 수 없는 key는 엣지가 아니라 **오류**(도달성을 거짓으로 채우지 않음) | #287 `_unemittable_route_keys` | 1(내장) |
| V04 | 전역성: 모든 노드의 모든 emit key에 엣지가 **정확히 하나**(1~4단계). 5단계 V04′: 같은 `(from,key)`는 first-match, 마지막은 `when` 없음, `when` 없는 엣지 뒤에 같은 `(from,key)`의 엣지가 또 오면 unreachable 오류(E11·F L1) | §2.3 | 1 / 5 |
| V05 | 도달성: entry에서 모든 노드 도달; 모든 노드에서 `done`(subgraph는 어떤 `exit`) 도달(`@blocked`는 노드가 아님) | #287 | 1(내장) |
| V06 | `done` 정확히 1개, 나가는 엣지 없음; subgraph는 `exit` ≥1, `exits[]`와 일치; `entry` 존재 | — | 1(내장) |
| V07 | 순환 상한: 전개 그래프 − rework − retry − event 엣지 = DAG. 잔여 순환과 그 위의 collector 아닌 rework key target을 보고 | #178·#287·#406·#182 | 1(내장) |
| V08 | 계약 충족: 각 노드의 `requires`가 entry→그 노드의 **모든 경로**에서 produces됨(지배), scope 호환(task 노드가 run fact를 produce하지 않음) | §10.1 requires/produces, C4 | 1(내장) |
| V09 | profile 필수 gate 커버리지: run scope `verify`가 `done`의 지배자(필수 gate 집합은 run 수준 완료 계약) | r2 C9·§9 | 1(내장) |
| V09′ | 신선도: 모든 경로에서 마지막 run scope `verify` 뒤에 HEAD를 움직이는 kind(`agent_step`·`integrate`·`fan_out`)가 없음 | F M3 | 1(내장) |
| V10 | `done` 전제는 kind 고정 — 노드가 `requires`를 빼거나 `min_approvals < 2`를 선언하면 오류; run scope `review`·`spec_check`가 `done`의 지배자 | #25·#28·#30·#118·#134 | 1(내장) |
| V11 | `approval`: `authorized_by_allowed ⊆ {human, harness, ci}`(agent 없음), `ci ∈ {block, skip}` 선언 필수, `display` 참조 존재, `reject` 엣지 존재, run scope만. 초기 SPEC에 approval 노드를 붙이면 경고(#162) | §13·#162·#409 P4 | 5 |
| V12 | scope: task-scope 노드는 `fan_out.each` 안에만, `fan_out` 중첩 불가(**D-G4**), `integrate`는 `fan_out.joined` 직후만, `integrate.conflict`의 target은 그 직전 `fan_out`, `fan_out.each.subgraph.exits == [evidenced]`, `workspace: task`는 task scope에서만, `approval`은 run scope만, 3단계 이전 bundle에서 `fan_out` 사용은 capability 미충족 오류 | §7·§20 | 1(내장)·3 |
| V13 | 술어(5단계): 문법 파싱, TYPE이 from 노드 produces ∪ 결속 상태 fact, FIELD가 스키마에 있음, 타입 일치, untrusted·관측·해석기 내부 타입 참조 거부 | INV-1·#102·F M1 | 5 |
| V14 | policy: 모든 collector에 `rounds_max`(상수 또는 `policy.<key>`), 값 범위, `max_node_invocations ≤ fuel_bound`(policy는 낮출 수만) | §14.2 | 1(내장) |
| V15 | eval_status: treatment digest의 상태가 `default\|optional\|candidate(kit)\|inconclusive`면 명시 선택 가능(`default`만 생략 가능), `custom`은 `--composition` 명시 + 배너(+digest 변경 시 확인), `retired`는 거부. 부착 skill은 §10.1 규칙(`candidate` 거부). `--allow-candidate` 플래그 없음 | 원칙 6·R8·E 부기·F M9 | 5 |
| V16 | subgraph: ref digest 존재, params 타입·default·미지 param 거부, 깊이 ≤ 상한, 재귀 거부 | §4.3 | 5 |
| V17 | skill attach: `name@sha`가 registry에 있고 manifest `attach`가 그 kind와 호환, manifest `requires`가 V08에 합산 | §11 | 5 |
| V18 | 모델 spawn kind는 `agent_step`·`review`뿐(exec node type이 provider CLI를 argv로 지정하면 거부; 간접 호출은 exec profile 네트워크 차단이 막음) | §16.2·#25 | 5 |
| V19 | 1단계 bundle: 로드 가능한 그래프 id가 내장 집합(`core-stage1`)뿐 — 사용자 그래프는 5단계 capability | §9 | 1 |
| V20 | 분기 지배: 그래프의 모든 `approval` 노드와 `required: true` exec 노드는 `done`의 지배자(entry→done 모든 경로). 라우팅 전용 exec·술어·kind key로 갈리는 경로는 비지배 노드(`agent_step`·skill·subgraph 선택·라우팅 전용 exec)만 다를 수 있다 | 원칙 1·F H1 | 1(내장)·5 |

- 오류 형식: `{"code": "V07", "path": "nodes.review/edges[3]", "message": "...", "cycle": [...], "related": ["#287"]}` 목록, rc 2. `start`는 첫 오류에서 거부하고 run·claim·ws·bundle 잔류 없음(#81). "조용히 충족된 것으로 취급" 경로 없음(§10.1). **v1 runner로의 fallback 없음**(E12).
- guard(제안명): `test_graph_route_key_the_node_cannot_emit_is_an_error`, `test_graph_every_node_reachable_and_done_reachable`, `test_residual_graph_without_rework_and_event_edges_is_acyclic`, `test_rework_key_edge_on_a_cycle_requires_a_collector_target`(#182), `test_forward_key_entry_into_collector_is_not_a_round`(#406), `test_rework_cycles_are_bounded`(#178, 1단계), `test_integration_conflict_retry_consumes_attempts_not_rounds`, `test_required_gate_consuming_verify_node_cannot_be_omitted`, `test_done_preconditions_are_fixed_by_kind`, `test_no_head_moving_node_after_last_run_verify`, `test_approval_and_required_exec_nodes_dominate_done`, `test_transition_is_a_single_ledger_record`, `test_state_facts_are_bound_at_entry_and_receipts_need_adoption`, `test_rework_reentry_does_not_consume_attempts`, `test_builtin_graphs_pass_their_own_validator`, `test_guard_edges_require_trailing_default`(5), `test_untrusted_or_observation_fact_type_in_edge_guard_is_rejected`(5), `test_duplicate_or_merge_keys_in_composition_are_rejected_with_location`(5), `test_start_without_composition_lists_and_exits_2_while_default_is_null`, `test_custom_graph_is_pinned_with_source_and_banner_and_never_default`, `test_composition_change_in_diff_raises_integrity_flag`, `test_exec_node_output_is_gate_input_only_when_profile_declares_it`, `test_exec_profile_denies_network_and_credentials`, `test_fan_out_nesting_is_rejected`, `test_subgraph_recursion_and_depth_are_rejected`, `test_all_entry_points_agree_on_decision`(#38, 1단계), `test_every_packaged_composition_loads_identically_from_every_entrypoint`(#55), `test_bundle_digest_mismatch_blocks_and_refuses_new_approval`(#224), `test_reentered_node_needs_new_adoption_but_may_readopt_same_sha_receipt`(G23).

---

## 6. 측정·승격

### 6.1 상태와 파일
- **treatment digest** `T = sha256(canonical{graph: digest_source, subgraphs{id@ver: digest_source}, node_types{name@ver: digest}, prompts{ref: digest}, skills{name: sha}, loader_format, policy_envelope})`. `policy_envelope`는 사전등록이 고정한 policy 키와 값(예: `integrity: block`, `max_attempts: 3`); 그 밖의 policy는 run마다 달라도 같은 treatment다(E8). `digest_expanded`는 INV-2 pin에만 쓰고 측정 키에 넣지 않는다 — loader 전개 규칙이 바뀌어도 `eval_status.json`이 고아가 되지 않는다(F M6; `loader_format`이 바뀌면 재측정).
- `eval_status.json`(배포 자산, §10.3): `{"<T>": {id, version, kind: graph, status, measured: {harness, hypothesis_id, n, margin, result_sha256} | null, since}}`. 값 `candidate → measured → default | optional | retired | inconclusive`(§11과 동일). 프로젝트 로컬 정의는 파일에 없고 상태 `custom`(읽기 전용 고정값).
- `enabled.json`: `{"default": null | "<T>", "optional": ["<T>", ...]}`. **`default`는 #409 판정이 나오기 전까지 `null`**이다(원칙 6·AGENTS.md; E7·F H5). `start`가 `--composition` 없이 쓰는 것은 `default` 하나이고, `null`이면 사용 가능 목록을 출력하고 rc 2. 1~4단계 제품은 v1 runner와 병행(§20)하므로 v2에 자동 default가 필요하지 않다. "유일한 내장"이라는 재정의는 하지 않는다.
- kit 내장 그래프(`core-stage1`·`core-v2`·`task-core`·`task-tdd`)는 `candidate`로 등록한다. `candidate`는 **명시 `--composition <id>`** 로 실행 가능하고(배너 "미측정", `bundle.pinned.graph.eval_status=candidate` 기록) 별도 플래그는 없다(r0 `--allow-candidate` 삭제). F M9의 "harness principal만"은 **부분 기각** — 1~4단계에 `custom` 경로가 없어 kit candidate를 막으면 v2 제품이 실행 불가가 되고, `default`가 아닌 한 R8(이긴 것만 **붙이기**)은 유지된다. skill `candidate`는 §10.1대로 거부(측정된 그래프 안에 미측정 조각이 섞이는 것을 막는 규칙이고, 그래프 자체는 treatment 전체라 같은 문제가 없다).
- 변경은 kit 릴리스(§10.3 "코드 변경 없음" 철회 유지). 실행 중 run은 bundle 사본으로 끝까지(§15).

### 6.2 #409 arm 연결
| arm | 그래프 | 비고 |
|---|---|---|
| L1-min / L1-crit | 없음 | §17 "ledger 불필요". verify 재실행 코드는 `verify` kind 핸들러와 같은 함수(원칙 7) |
| L2 | `core-v2@1`(`task-core@1` 포함) treatment digest(3단계 후) | 사전등록 항목에 T와 policy_envelope 명시 |
| B/C/D | v1 YAML·v1 runner | 불변(§10.2) |
| R | 메뉴 = treatment digest 목록 | 메뉴 sha 변경 = treatment 변경(에픽 D10) → 새 그래프는 R2 |
| 새 사용자 그래프 | `custom` | 측정하려면 kit PR + 사전등록 + `candidate` 등록 + harness 실행 |

- 측정 단위는 treatment digest다. subgraph·node type 단독 측정은 두지 않는다(어느 그래프 안에서 쓰였는지에 따라 효과가 다름 — `default` 그래프 안의 subgraph도 다른 그래프에서는 `optional`일 뿐). **D-G6**.
- 지표는 R7 그대로 + "성공까지 시간"(병렬 이득, 사전등록 뒤에만, 에픽 L467). 비용은 `cost.call.node_invocation`로 노드별 귀속(§7.4).

### 6.3 실행 가능 여부
| 상태 | `start` | 표시 |
|---|---|---|
| `default` | `--composition` 생략 가능 | — |
| `optional` | 명시 필요 | status 한 줄 |
| `candidate`(kit) | 명시 필요 | 배너 "미측정", pin 기록 |
| `custom` | 명시 필요(+digest 변경 시 `--composition-digest`) | 배너 "미측정(프로젝트 로컬)", `source` 표시, pin 기록 |
| `inconclusive` | = `optional` | 측정 결과 링크 |
| `retired` | 거부 | — |
| (`default` = `null`, 미지정) | 목록 출력 + rc 2 | — |

---

## 7. 실행 의미론

### 7.1 `next()` = 그래프 해석기
```
next(ledger, policy) -> Decision
  G = policy.graph (전개본);  P = project(ledger)
  if P.terminal:                       return Decision(done | aborted)
  if P.global_block:                   return Decision(blocked, reason)   # schema_ahead·ledger_corrupt·bundle_invalid·
                                                                          # repo_metadata_tampered·leader_*_drift·hook_integrity·claim_missing (§6)
  if P.fuel >= policy.max_node_invocations: return Decision(blocked, graph_fuel)
  for inv in P.active in G.order:      # 전개 그래프 위상 순서; fan_out 인스턴스는 (depends_on 위상, task_id) — 한 규칙(F L10)
      h    = handler[G.node(inv.path).kind]
      step = h.step(inv, view(inv), policy)    # view = 결속 입력 + 현 invocation 창의 receipt/관측
      # step ∈ need(action) | wait | block(reason, payload) | emit(key, facts[])
      if step is need:  return Decision(action, inv)          # spawn / verify / review / probe / merge / render / pause
      if step is block: return Decision(blocked, reason, resume_to=inv, payload)
      if step is emit:
          e = G.edge(inv.path, key)                              # 1~4단계: 정확히 하나. 5단계: first_match(edges, view)
          if e.to == "@blocked":    return Decision(blocked, graph_declared, resume_to=inv, {node, key})
          if e.class == rework and round(e.collector, inv.scope) + 1 > rounds_max(e.collector):
                                    return Decision(blocked, cap_reason(G.node(inv.path).kind), resume_to=inv)
          return Decision(advance, e, facts)   # continue가 edge.taken 1건을 append
  return Decision(wait)   # 예: fan_out의 task가 running, ci_watch pending, approval 대기
```
- **blocked는 저장된 flag가 아니라 핸들러가 매번 돌려주는 결과**다(F H4): `run.blocked` 레코드는 `status` 표시·감사용이고 `next()`는 그것을 조건으로 읽지 않는다. `continue`가 관측·재실행 fact를 기록한 뒤 핸들러가 `block`을 돌려주지 않으면 같은 invocation이 이어진다(adoption 유지). 같은 Decision이 반복되면 `run.blocked`를 다시 쓰지 않는다(멱등).
- `continue`는 Decision의 효과(spawn·verify·append)를 실행하고 `next`는 dry-run이다(§6). 같은 `(ledger, policy)`에서 같은 Decision(INV-2). `status`·`continue`·`next` 세 진입점이 같은 함수를 부른다(#38·#55).
- 핸들러는 fact만 읽는다. 시계·env·git은 `continue`의 관측이 fact로 넣는다(§4.3). `spawn`의 효과는 멱등(§14.1: `attempt.reserved` CAS 후 spawn).
- Decision 종류는 고정 enum: `spawn|verify|probe|review|merge|render|pause|advance|wait|done|blocked`.

### 7.2 병렬(`fan_out`)과 join
- `fan_out` 진입 → pin된 `plan.validated(rev)`의 task마다 subgraph 인스턴스 invocation(`…/fan_out[t]/<entry>`)을 `node.entered(cause: instance)`. `run-tasks --max-parallel`이 ready task를 `policy.max_parallel`·디스크·포트 풀(§7.3) 안에서 spawn한다. 활성 인스턴스 순서는 `(depends_on 위상, task_id)`로 결정적(§7.1과 같은 규칙).
- join은 **all** 뿐: 모든 인스턴스가 `exit(evidenced)`에 닿아야 `joined`. quorum·any는 두지 않는다(criteria 부분집합이 빠진 채 통합되면 `evidence.spec` 매핑과 INV-5 비교 대상이 흔들림 — 기각).
- 실패 전파: 인스턴스 내부 blocked(attempt 상한·gate_unavailable·budget)는 run-level `blocked`(단일 overlay, `resume_to`는 그 인스턴스 invocation). 다른 인스턴스의 running worker는 죽이지 않고 새 spawn만 멈춘다; `continue`가 collect한다. `abort`는 전부 종료.
- `integrate.conflict → fan_out`(retry): 충돌 task만 `ready`로, `gen+1` 새 ws(base=int HEAD), 새 invocation, attempt+1(`attempt_cap` 상한). 나머지 인스턴스의 `exit` 사실은 그대로(plan rev 불변이므로 downstream 무효화 없음). 통합 verify는 캐시 없음(§9).

### 7.3 blocked 전파와 복귀 — 사유별 해소 규칙
`blocked`는 노드가 아니라 overlay이며 사유는 고정 enum(§6 + §2.4 신설). `resume_to`는 invocation. 모든 사유에서 복구 명령 통과.

| 계열 | 사유 | 해소 | attempt·round 소비 | approval_command |
|---|---|---|---|---|
| 상한(단조) | `attempt_cap`·`rework_cap`·`review_cap`·`plan_revs_exhausted`·`graph_fuel`·`ci_repair_cap`·`budget` | 없음 — policy는 pin이라 `abort` 또는 새 run(#178 "cap은 통과 조건이 아니다") | 이미 소비됨 | 없음 |
| 재평가형(환경·관측) | `gate_unavailable`·`verify_invalid`·`review_unavailable`·`exec_unavailable`·`io`·`drift_unmeasured`·`unknown_unresolved`·`leader_head_drift`·`repo_metadata_tampered`·`hook_integrity`·`claim_missing`·`budget_unknown` | `continue`가 관측·재실행 fact를 기록 → 핸들러가 block을 돌려주지 않으면 같은 invocation 계속 | 비소비(r2 G2·G5) | 없음 |
| 재평가형(사용자 승인) | `leader_status_drift` | `continue --approve <token>`(§7.2 ack) | 비소비 | 있음 |
| 그래프 선언(재평가형) | `graph_declared{node, key}` | `continue`가 같은 invocation 재평가: 관측 kind(`verify`·`ci_watch`·`exec`)는 재관측·재실행, `approval`은 새 `approval.*` fact | 비소비 | `approval` 노드의 `reject`에서만 token 재발급 |
| done 전제 | `done_unmet{missing[]}` | 재평가형(= `verify-done` 출력) | 비소비 | 없음 |
| pause(blocked 아님) | `approval` 노드 진입 | `continue --approve <token>`(§3.4) | — | 있음 |

### 7.4 비용 귀속
- `cost.call`에 `node_invocation` 필드 추가(§16.2 필드 집합 확장, 선기록 시점에 알 수 있음). `agent_step`·`review`만 모델을 띄우므로 커버리지는 §16.2 그대로(T2는 exec profile의 네트워크 차단 아래, §4.2). `af cost --run <id> --by node|path|kind`. `exec`·`verify`는 모델 호출이 없어 `cost.call` 없음(wall time은 `node.entered`/`edge.taken` ts).

### 7.5 approval 노드
§3.4. CI principal(`--no-approval`): `ci: skip` → key `skipped`(엣지 필수), `ci: block` → `blocked(approval_unavailable)` → exit 2(§14.2). timeout 없음(D-G9; F M10 — 늦게 온 사람이 run을 잃지 않는다).

### 7.6 `ci_watch`(6단계)와 PR lifecycle 경계(D-G14)
- 정본 §7.4는 push를 DONE 뒤에 둔다. 그러면 같은 run의 `ci_watch`는 보일 PR이 없고, DONE 뒤에 두면 "`done` 뒤의 레코드는 run 상태를 바꾸지 않는다"(#322)와 충돌한다(E9). **잠정(D-G14)**: `ci_watch`·`approval{merge}`·`ci_fix`는 **PR run**(`kind: graph, input: pr` — 입력은 이전 run의 `run.done`이 pin한 int 브랜치 OID·PR 번호; 시작 조건은 `publication.observed`)의 노드로 설계하고 로컬 run의 DONE 경계는 바꾸지 않는다. 이 선택의 비용: `execution: ci` 필수 gate의 CI 유예(r2 G3 6단계 문장)는 로컬 run 안에서는 영원히 불가(로컬 실행 유지)이고, PR run의 `ci_fix` 산출물은 다시 로컬 run의 완료 계약(verify·review 2+·spec_check)을 지나야 한다 — PR run 그래프가 `done` 전제를 그대로 가진다. 대안(한 run 안의 `publish` 노드)은 §7.4·G14·#225·#322·`leader_ff` 계약 개정이 필요하므로 **사용자 확인 뒤** 6단계 착수 시 결정.
- `continue` 관측이 PR check·review state를 `evidence.ci {repo, sha, check_id, conclusion, observed_by, observation_seq}`로 기록(r2 G3). `pending`은 wait. `comments|ci-failed`는 class `event`로 `ci_fix` 역할의 `agent_step`에 들어가고 V07 밖이지만, 각 event 엣지는 새 `observation_seq`를 요구하고 `ci-failed`는 `policy.ci_repair_rounds_max`(기본 3) → `ci_repair_cap`(v1 `CI_REPAIR_MAX_ROUNDS`). `merged`·`closed`는 run 밖 사건의 관측. CI 유예(`execution: ci` 필수 gate의 `evidence.ci` 대체)는 그래프 param이 아니라 **policy**(`ci_deferral: never|behavior_preserving`)로 받는다 — 그래프 작성자가 gate를 약화할 수 없게(원칙 1, #255).
- `gh`(또는 HTTP 클라이언트)는 host toolchain 등급 (ii)로 분류해 경로 pin + digest 관측(F L7); 6단계 착수 시 §13 목록에 추가.

---

## 8. 마이그레이션 (v1 YAML → 그래프)

### 8.1 표현 가능 범위
| v1 구성 | v2 그래프 | 비고 |
|---|---|---|
| `phases[]` 순서·암묵 다음 phase | 노드 + forward key 엣지 | `description`·`prompt`는 `agent_step.prompt_ref`(bundle 파일) |
| `routes: {key: target}` | `routes` sugar | key는 kind `emits`로 **재매핑**: gates `green/approve → verify.green`, `request-changes/default → verify.fail`, `error → verify.error`, `blocked/pending → @blocked`; review `approve/request-changes` 동일; plan-review `approve/request-changes` → `review(scope: run, angle: plan)`. `error`가 별도 key라 `default.yaml`(error → fix-loop)과 `development.yaml`·`bugfix.yaml`(error → block)이 둘 다 표현된다(F M7) |
| `block` target(11곳) | `@blocked`(`graph_declared`, 제자리 재판정) | **D-G2** |
| `pause_after: true`(domain-grill·prd·slice-plan·merge-approval) | 뒤에 `approval {kind: custom, display: 그 노드 artifact}` 삽입 | #292 "새 상태·skip route 없음", #294 token 결속; V20으로 모든 경로에 있어야 함 |
| `multi_review: true` | `review` 노드 | `architecture_decision: required`는 review angle + 필수 gate(architecture-lint)로 |
| `skills.required/optional` | `agent_step.skills[]` | profile 기반 필수 skill 라우팅(#109·#95·#135·#227·#273)은 §10.1대로 **불변**(validator 밖) |
| `gates` phase(`--phase all`, `execution: ci` deferred) | `verify(scope: run)` + 6단계 `ci_watch`(PR run) | 1단계는 ci gate 로컬 실행(r2 D4) |
| `fix-loop`·`refactor` collector | `agent_step {collector: true, rounds_max: policy.review_rounds_max}` | #178·#406 |
| `pr-watch`·`pr-comment-fix`·`pr-ci-fix` 루프 | PR run의 `ci_watch` + `event` 엣지 + `ci_fix` agent_step(`ci_repair_rounds_max`) | 6단계, D-G14 |
| `merge-approval` | PR run의 `approval {kind: merge}` | 6단계; #369 readiness는 `ci_watch`가 낸 fact를 key/술어로 |
| `completion_disposition` | `done.disposition` | `local-handoff → handoff`, 기본 → `pr` |
| `review` workflow(approve·request-changes 둘 다 handoff) | **v2 비범위**(B/C/D 불변) | run-level `done` 전제(2+ approve·필수 gate)와 충돌. subgraph로는 `start`할 수 없으므로 "제공"이라 적지 않는다. **D-G13**(F L8) |

### 8.2 불가 범위(의도적)
| v1 구성 | 처분 | 이유 |
|---|---|---|
| `required_markers`·`required_markers_by_architecture`·`artifact:` gate | 이관하지 않음. 프롬프트 지시로만 남김 | 자기 신고 증거 금지(AGENTS.md). 의도는 `evidence.spec(kind=symbol\|manual)`·`verify`로. 배포 6종 전부가 marker를 선언한다(`bugfix.yaml:16,47,74`·`development.yaml:26,53`·`diagnosing-bugs.yaml:7,83,120,148,170` 등) — "marker 없이 표현되는 워크플로"는 없다(F M7) |
| `default` 워크플로의 "implement 완료 marker가 gates를 강제" | 없음 | 위와 같음; v2는 `verify`가 항상 돈다 |
| `worktree`·`run-start` phase | 없음 | `start`가 흡수(§7.1) |
| `merge`·`cleanup` phase | 없음 | DONE 후 표면(§7.4·§7.5·G14) |
| v1 runner의 `phase_entered_at`·cursor·정수 카운터 | 없음 | invocation·`edge.taken`으로 대체(#178 "옛 정수 카운터 이관"은 v1잔류) |
| `description` 최상위 외 미지 키 | 거부 | #324 |
| 지원 범위 밖 정의의 v1 runner 자동 fallback | **없음** | 거부해야 할 v2 정의와 명시 legacy 실행을 구별하지 못해 고정 DONE 계약·자기 신고 금지를 우회한다(E12; #224 `test_invalid_pin_never_falls_back_or_mutates_old_evidence`). B/C/D는 v1 CLI로 명시 실행 |

### 8.3 §10.2 "1:1 변환 철회"와의 관계
철회는 유지된다. full-feature(phase 24·routes 11·pause 3·pr-watch 루프)는 **core 5로 표현 불가**였고, 그래프로는 표현 **가능**하지만 marker gate·merge phase가 빠지고 PR 루프가 별도 run(D-G14 잠정)이므로 1:1이 아니다. 따라서 B/C/D arm은 #409 종료까지 v1 YAML·v1 runner 그대로이고, 그래프 재작성본은 새 treatment digest = 새 composition(R2 사전등록)이다. "같은 워크플로"라고 주장하지 않는다.

### 8.4 5·6단계 계획(정본 §20의 세부)
1. (5단계) validator·loader·registry·exec profile·`core-v2`·`task-core`·`task-tdd` 등록(`candidate`). v1 YAML 호환 로더는 §8.1 범위를 desugar하고 범위 밖 키는 **오류**(fallback 없음).
2. (5단계) 배포 v1 워크플로 중 marker gate를 제외하면 표현되는 것(`bugfix`·`development`·`diagnosing-bugs`)을 그래프로 재작성해 `candidate`로 등록(측정 전까지 `default` 아님). `review`는 비범위(D-G13).
3. (6단계) D-G14 결정 → PR run 그래프(`ci_watch`·`approval{merge}`·`ci_fix`) 구현 → `default`·`full-feature` 재작성(`candidate`).
4. (6단계) 168 unit gate·parity 검사를 그래프 validator·해석기 테스트로 이관(§15) — 이관 완료 전 YAML 제거 금지.
5. (#409 종료) `enabled.json`·`eval_status.json` 릴리스(`default` 최초 지정).
6. (6단계 말) YAML·`phase_workflow.py`·marker gate·runner cursor 제거. 호환 로더 삭제.

---

## 9. 롤아웃 영향

### 9.1 1단계: `next()`는 그래프 해석기여야 하는가 — **예, 최소 범위로**(E13·F M8 반영)
- 포함: §7.1 해석기 골격(핸들러 dispatch, key당 단일 엣지, collector round·cap 사유, fuel, `@blocked`), 레코드 3종(`node.entered`·`edge.taken`·`node.adopted`) + `bundle.pinned.graph`(내장 `core-stage1@1` digest·treatment digest), `status_json.current_phase` = phase 라벨, §7.3 해소 규칙, 입력 결속(§3.3). validator는 **내장 그래프에 대해 CI에서**(`test_builtin_graphs_pass_their_own_validator`: V03·V04·V05·V06·V07·V08·V09·V09′·V10·V12·V14·V20) 돈다 — 1단계 코드가 아니라 kit 자체 검사다. `start --composition core-stage1` 명시 필수(`default = null`).
- 제외(5단계): 사용자 그래프 로드·`composition` CLI·registry·node type·`exec`·exec profile·subgraph 전개·params·`custom`·`when` 문법·V01/V02/V04′/V11/V13/V15–V19. (3단계): `fan_out`·`integrate`·retry class·task scope. (6단계): `ci_watch`·`approval{merge}`·PR run·v1 이관.
- 근거: (a) G23의 `node_invocation`·`node.adopted`가 1단계 `evidence.test_first` 스키마에 이미 있다 — invocation 없는 1단계는 r2와 모순. (b) #38·#178·#224·#406은 1단계 guard이고 "진입점 간 판정 동일"은 해석기가 하나일 때 자명하다. (c) `edge.taken`을 나중에 넣으면 같은 schema 안의 새 레코드 타입이 되는데 §5는 그 reader 규칙을 정하지 않았다 — "schema 2가 된다"는 r0 단정은 철회하고, 대신 G23 레코드와 함께 1단계에 넣는 것이 ledger 설계를 한 번에 닫는다. (d) 비용: 1단계 그래프는 7노드·10엣지 — 내장 전이표를 읽는 해석기가 손으로 짠 상태 기계보다 길지 않다(E13의 "범용 해석기 필수" 비판은 수용: 1단계 해석기는 범용이 아니라 내장 전이표의 실행기이며, 전이표 = 그래프다).
- 1단계 guard 추가: `test_stage1_graph_is_the_only_loadable_composition`, `test_next_is_a_pure_function_of_ledger_and_pinned_graph`(INV-1·2 property, 100회), `test_node_invocation_is_recorded_before_any_node_effect`, `test_current_phase_projection_matches_v1_phase_names`, `test_transition_is_a_single_ledger_record`, `test_blocked_is_recomputed_by_handlers_not_read_from_a_flag`.

### 9.2 단계별
| 단계 | 그래프 산출물 |
|---|---|
| 1 | 해석기 골격·`core-stage1`·레코드 3종·내장 validator(CI)·phase 투영·`default = null` |
| 2 | (L1 arm은 그래프 미사용) |
| 3 | `fan_out`·`integrate`(retry)·task scope·`task-core`·`core-v2`(candidate) |
| 4 | L2 = `core-v2@1` treatment digest 사전등록·측정 |
| 5 | registry·schema·`exec`·exec profile·subgraph·params·`when`·`custom`·`composition` CLI·v1 호환 로더(fallback 없음) |
| 6 | D-G14 결정·PR run(`ci_watch`·`approval{merge}`)·v1 재작성·YAML 제거 |

---

## 10. 대안 비교와 기각

| 대안 | 기각 사유 |
|---|---|
| 코드 기반 DSL(Python builder, LangGraph `StateGraph`식) | 그래프를 얻으려면 코드를 실행해야 해 digest pin 대상이 코드가 되고(INV-2 입력 = 실행 결과), 정적 validator가 성립하지 않으며, 제어기 uid로 사용자 코드가 돈다(G21·D3). 오프라인에서 YAML을 **생성**하는 builder는 kit 밖 도구로 허용(비범위) |
| 동적 그래프(런타임에 노드·엣지 추가, 에이전트가 그래프 수정) | #224 pin·INV-1·자기 신고 금지와 정면 충돌. 허용하는 유일한 동적 형상은 `fan_out` 인스턴스 수(데이터) |
| 구조 파라미터(`enabled`, 조건부 엣지 생성), `core + modifiers` 로더 삽입 | 전개 전 검증 불가 = 동적 그래프. 구조 변형은 subgraph 선택으로 |
| 범용 술어 언어(CEL·JS·Python 식) | 결정성·종료·공급망. 닫힌 문법 + 로드 시 전수 검사(5단계) |
| 1단계부터 술어 문법 | 사용처 없는 코드·테스트 대상 없음(F §3-1·M8). 분기는 kind key로 충분 |
| 배타성 증명(같은 key의 술어 집합이 분할임을 검증) | 일반적으로 판정 불가. 순서 first-match + 필수 default로 전역성만 구성적으로 보장 |
| 손으로 짠 선형 상태 기계 + invocation id, 5단계에 해석기 교체(E13) | invocation·`edge.taken`·cap·pin을 갖춘 선형 실행기는 곧 7노드 전이표의 실행기다 — 두 번 짓는 비용만 추가. 범위는 E13대로 축소(§9.1) |
| in-process 코드 플러그인 노드 | §4.2 — 제어기 안 임의 코드·digest root 밖·4등급 밖 |
| 플러그인이 모델 CLI를 직접·간접 spawn | `cost.call` 커버리지(§16.2)·reviewer 독립성(#25·#232)·provider CLI 등급(iv) 우회. exec profile 네트워크 차단으로 간접 호출까지 막고, 못 막는 환경은 T2 거부 |
| 제어기 broker를 통한 플러그인 모델 호출(E5 대안) | 새 모델 spawn kind가 생겨 §16.2 분류·reviewer 독립성 규칙을 넓힌다. 필요가 입증되면 코어 kind 추가 절차(§4.4 4)로 |
| quorum/any join·부분 통합 | criteria 커버리지·INV-5 비교 대상 불명 |
| 중첩 `fan_out` | 포트 풀·`max_parallel`·blocked 전파 의미가 2단 이상에서 미정의. 1단계·3단계 범위 밖(**D-G4**) |
| `blocked`를 노드로 | 복구 계약(§6 "출구는 `continue` 하나")이 그래프마다 달라짐·사유 enum이 열림 |
| blocked를 ledger flag로 저장하고 `next()`가 읽음(r0 §7.1) | 환경 사유가 영원히 안 풀림(F H4). 핸들러 재계산으로 |
| 전이 3레코드(`node.exited`·`edge.taken`·`node.entered`) | 부분 기록 복구 미정의(E4). 단일 `edge.taken` |
| `review` kind 내부 verdict counter + collector counter | 같은 값을 두 번 셈(F M5). collector만 |
| 전개본 digest를 측정 키로 | loader 포맷 변경마다 eval_status 고아(F M6). treatment digest |
| 측정 전 `default = 내장`(r0 D-G6) | 원칙 6 위반(E7·F H5). `null` |
| approval timeout → 새 run(r0 D-G9) | 늦은 승인자가 run을 잃음(F M10). timeout 없음 |
| 그래프 없는 §10.1 선형 모델 유지 + modifier만 | 루프·조건·서브그래프·승인 위치를 표현 못 함(사용자 요구 C1·C2) |
| LangGraph/Temporal 채택 | §0.3. 체크포인터·스케줄러가 ledger 단일 writer·INV-6과 중복·충돌 |
| subgraph 단독 eval_status | §6.2 — 문맥 의존 효과 |
| 메뉴·그래프를 실시간 공유 root에서 로드 | §16·moru-core 반례(진행 중 run의 규칙이 바뀜) |
| 지원 범위 밖 v1 정의 자동 fallback(r0 §8.4) | E12. 명시 legacy 실행만 |

---

## 11. 공격면·잔여

| 면 | 통제 | 잔여 |
|---|---|---|
| 그래프·node type 파일 변조(run 중) | bundle 사본 + 원문·전개·treatment digest pin; `continue` 관측이 사본 digest 대조 → `blocked(bundle_invalid)`, 승인 금지(#224) | kit 설치본 변조는 §15 install 차단·hook integrity |
| `exec` 노드 산출물 위조 | 제어기가 exec profile 안·대상 sha checkout에서 실행, receipt는 제어기 지정 경로·닫힌 스키마·`incomplete` 선기록·전후 hash/digest bracket·`sha`·`node_type_digest` 기록; profile 미선언이면 라우팅 전용; 분기는 비지배 노드 사이에서만(V20) | 1단계 worker 무강제(D15)에서는 verify checkout 건드림을 bracket으로만 탐지(G22). T2 실행 파일 자체는 대상 sha의 프로젝트 코드다 — 그래서 라우팅 전용이며 지배자를 건너뛸 수 없다 |
| `exec`(T2)의 읽기·유출·간접 모델 호출(E5·E6) | exec profile: 읽기 집합 = checkout + pin toolchain + scratch, HOME·자격증명 없음, env 3종, 네트워크 차단(policy 불가), 미지원 backend는 T2 거부 | T1(kit 소유)은 kit 릴리스 신뢰. 네트워크 차단 구현은 `[추정]`(§4.2) |
| 술어가 untrusted·관측 fact를 읽음(5단계) | 문법이 from 노드 produces + 결속 상태 fact만 허용(V13); spool·`evidence.command`·`leader.observed`·`node.*` 제외 | — |
| 파라미터 주입(프롬프트·argv) | 비구조 타입만, argv 치환 없음, `path`는 bundle 상대 + 존재 검사 | prompt_ref 내용 자체는 에이전트 지시문(gate 아님) |
| 루프·전개 폭발 | V07·fuel(구조 상한)·`max_subgraph_depth`·재귀 거부·`policy.max_tasks`(plan validator)·`max_parallel` | — |
| approval 재사용·교차 invocation | token = `(run, invocation, artifact digest)`; 같은 artifact라도 invocation이 다르면 거부 | ack 거부는 best-effort(r2 D8) |
| route key 위조(worker가 `verdict:` 출력) | key는 제어기만 계산; `review` 파싱 대상은 제어기가 띄운 reviewer 산출물(격리) | — |
| 프로젝트 로컬 그래프를 이전 run의 에이전트가 PR로 작성(F H2) | `evidence.integrity.composition_changed`(기본 block; 해제는 write_scope 명시 + human approval), `custom` start의 `source` 기록·표시, 같은 id의 digest 변경 시 `--composition-digest` 확인 요구, `start`는 leader에서 사용자만 | 사용자가 digest 확인을 습관적으로 넘기는 경우. 1단계 int ws diff에도 같은 flag |
| R 메뉴 변경 | 메뉴 digest 기록·결정 동결(에픽 D10) | — |
| 해석기 자체의 결정성 | INV-2 property test + `edge.taken`에 결정 근거 seq 열거 → `fsck`가 재생 검증 | 핸들러가 fact 외 입력을 읽는 회귀 — `test_next_is_a_pure_function_of_ledger_and_pinned_graph`가 env·clock·git을 fault-inject |

---

## 12. 결정 항목

| # | 항목 | 확정 | 비고 |
|---|---|---|---|
| D-G1 | 1단계 `next()`를 해석기로 짓는가 | **예, §9.1 최소 범위**(내장 전이표 실행기) | E13·M8로 범위 축소; "schema 2" 근거 철회 |
| D-G2 | 그래프 선언 차단 `@blocked`(사유 `graph_declared`) | **허용**, 의미는 v1 `block`(제자리 재판정) | H4로 해소 규칙 명시 |
| D-G3 | 프로젝트 로컬 그래프(`custom`) | **허용**: 배너 + pin + `source` 기록 + `composition_changed` integrity flag + digest 변경 시 `--composition-digest` 필수 | H2·M11 |
| D-G4 | `fan_out` 중첩 | **금지(깊이 1)** | — |
| D-G5 | T2 `exec` 산출물의 gate 지위 | **profile `gates[]` 선언 시만 gate**; 라우팅 전용이라도 지배자 우회 불가(V20) | H1 |
| D-G6 | 측정·`default`의 단위 | **treatment digest**; `default = null`(#409 전); subgraph 단독 상태 없음 | E7·E8·H5·M6 — r0의 "유일한 내장" 철회 |
| D-G7 | §10.1 `core + modifiers` 표기 | **제거**(sugar 아님 — 로더의 구조 변환). §17 L1/L2 문장은 composition 문법을 참조하지 않으므로 불변 | §4.3 |
| D-G8 | `blocked` 사유 신설 | `attempt_cap`·`rework_cap`·`graph_fuel`·`graph_declared`·`approval_unavailable`·`done_unmet`·`verify_invalid`(1) / `exec_unavailable`(5) / `ci_repair_cap`(6); `verify_fail` 흡수. 전부 복구 통과·승인 불가 | C1·M3·M4·H6 |
| D-G9 | approval timeout(I12) | **없음**. CI principal `ci: block\|skip`이 무한 대기를 막고 `status`가 경과를 표시 | M10(r0 대안 채택) |
| D-G10 | `node.entered`·`edge.taken`·`node.adopted`를 schema 1에 1단계부터 | **예**(run 0개 시점) | E4·L3 |
| D-G11 | 술어 문법 범위 | **1~4단계 없음**; 5단계에 §2.3.1 최소 문법(from produces·결속 fact, enum 비교·exists·count, 부재=거짓, 우선순위 고정)을 사례 목록과 함께 재제안 | E10·M1·L6·F §3-1 |
| D-G12 | 1단계 그래프에 `plan(max_tasks: 1)` 포함 | **포함** | — |
| D-G13 | `review`-only 워크플로 | **v2 비범위**(B/C/D 불변). subgraph "제공" 문구 삭제 | L8 |
| D-G14 | PR lifecycle 경계(`ci_watch`·merge approval·PR 수리를 어디에 두나) | **사용자 확인 필요** — 잠정: DONE = 로컬 완료 계약 유지, PR 루프는 입력(이전 done 산출물·PR 번호)을 받는 **PR run** 그래프(6단계). 대안: 한 run 안 `publish` 노드(§7.4·G14·#225·#322 개정 필요). 잠정안의 비용: 로컬 run의 CI 유예 불가 | E9 |
| D-G15 | T2 exec 실행 계약 | **exec profile**: 읽기 축소·자격증명 비전달·네트워크 차단(policy 불가), 미지원 backend는 T2 거부 | E5·E6 |
| D-G16 | `candidate` 그래프 실행 | **kit candidate는 `--composition <id>` 명시로 실행**(배너·pin), `--allow-candidate` 없음, skill candidate는 거부 유지 | E 부기·M9 부분 기각 |
| D-G17 | 엣지 class·상한 모델 | rework/retry/event/forward 도출, V07 = 잔여 DAG, 사유는 from kind별, attempt는 retry만, `review` 내부 counter 없음, `ci-failed`는 `ci_repair_rounds_max` | C1·H3·H6·M2·M5·E2·E3 |

---

## 13. 회귀 원장 대조 (이 제안이 건드리는 항목)

| 원장 | 처분 | 근거 |
|---|---|---|
| #38 | 유지 | status/continue/next가 같은 해석기(§7.1), blocked는 핸들러 재계산이라 진입점 간 예외 처리 차이 없음, 1단계 guard |
| #55 | 유지 | 단일 loader·단일 전개(§4.1), 모든 진입점 같은 bundle 사본 |
| #178 | 유지 | collector round(target별, 리셋 없음)·cap=차단(§2.4); attempt 상한과 분리(H6); `review` 내부 counter 없음(M5) |
| #182 | 유지 | 순환 위의 rework key 엣지는 target이 collector여야 함(V07 보고), 순환 밖은 허용(M2) |
| #206 | 유지 | unknown key·route target 거부(V01·V03), marker 승격 없음 |
| #224 | 유지 | `bundle.pinned.graph` 원문+전개+treatment digest, 불일치 `bundle_invalid`·승인 금지, **fallback 없음**(E12) |
| #287 | 유지 | V03·V05·V07(잔여 DAG = v1 `_uncapped_cycle_phases` 형식, event 엣지는 `ci_watch`의 `comments·ci-failed`만) |
| #300·#324 | 유지 | 동일 로더 규칙(V01), node type·subgraph·manifest·배포 YAML CI 검사 포함 |
| #406 | 유지 | forward key 진입 비산입(F13의 v2 대응, 문장 정정), sandbox 없음 → `review_unavailable`(F1) |
| #3 | 유지 | invocation·adoption(G23), 상태 fact는 결속으로 읽음(§3.3) |
| #1 | 유지 | 진입 전 receipt는 adoption 없이 쓰이지 않음(§3.3) |
| #25·#28·#30·#118·#134 | 유지 | `done` 전제 kind 고정(V10)·지배자(V09·V10·V20)·신선도(V09′) |
| #162 | 유지 | 초기 SPEC approval 노드 없음(기본 `approvals.SPEC: none`), V11 경고 |
| #290·#291 | 유지 | approval token 결속(§3.4), timeout 없음 |
| #130·#138 | 유지 | `verify`는 all phase 고정 |
| #255 | 유지 | CI 유예는 policy이며 그래프 param 아님(§7.6); 로컬 run은 유예 없음(D-G14 잠정) |
| #102·#326 | 유지 | spool·`evidence.command`는 술어·key 입력 아님 |
| #109·#95·#135·#227·#273 | 유지 | profile 기반 skill 라우팅은 validator 밖(§8.1) |
| #292·#294·#322·#369 | v1잔류(6단계 — PR run, D-G14) | §8.1 |
| #225 | 3단계(G14) | `done` 뒤 표면은 노드 아님; D-G14 잠정이 이 경계를 유지 |
| #242 | 유지 | 프로젝트 로컬 compositions는 install이 건드리지 않음; worker 변경은 `composition_changed` flag |

---

## 14. 정본 반영 절(적용됨, v2.4)
§2(Ext plane 계약: 그래프 pin·treatment digest) · §3 개념 모델(Composition 행 → "정적 그래프, treatment digest"; Node invocation·Edge 행 추가; Attempt 정의) · §4.1(내장 그래프의 투영으로 재서술, 전이표 §2.6) · §4.2(attempt = retry 상한) · §5(레코드 3종·`bundle.pinned.graph`) · §6(`start --composition` 필수·`blocked` 사유 신설·`verify_fail` 흡수·`composition` 명령 5단계·Decision enum) · §9(`evidence.exec`, `verify.invalid` 내부 blocked, `composition_changed` integrity flag, `done` 전제·신선도 명문화, exec profile) · **§10 전면 교체**(이 제안 §2–§7) · §11(`attach`는 kind 이름, manifest requires가 V08에 합산) · §12(enum 추가) · §13(T0–T3 표·exec profile) · §14.1(전이 원자성 행) · §14.2(`graph_fuel`) · §15(§8.4 세부) · §16.2(`cost.call.node_invocation`) · §17(L2 = `core-v2@1` treatment digest; L1/L2 문장 불변) · §18(집계 불변, 새 guard) · §18.2(G15 5단계 행, G23 행, G25 PR lifecycle 신설) · §20(단계표 §9.2) · §21(exec profile 네트워크 차단 미검증). AGENTS.md는 수정하지 않는다(정면 충돌 문구 없음 — INV-1~6·사전 차단·면제·자기 신고·4등급·메모리·측정 문장이 그대로 성립).

---

## 15. 리뷰 지적 처분표

E = `composition-graph-r0-gpt61-sol.md`(GPT-6.1-sol), F = `composition-graph-r0-fable51.md`(Fable 5.1). "검증" 열은 원문 줄로 직접 확인한 것.

| 리뷰 | # | sev | 대상 | 처분 | 검증·근거 한 줄 |
|---|---|---|---|---|---|
| E | 1 | high | §3.3·V08 창 | 수용 | r0 L199-201 "현 invocation 창의 adoption 또는 produces만"이면 `spec.baselined`가 `plan` 창 밖 — 논리 성립. r2 L180은 receipt/adoption 분리만. fact 3부류·진입 시 seq 결속(§3.3) |
| E | 2 | high | `core-v2` V07 자체 거부 | 수용 | r0 L112·L133·L143·L260 확인 + v1 guard L429 "route로 collector 진입만 순환을 끊음". `conflict`를 class `retry`(attempt 소비)로, 내장 그래프 자체 검증을 채택 조건으로(§2.6) |
| E | 3 | high | event 예외 형식 | 수용 | v1 `_uncapped_cycle_phases`(L438-446)는 지정 이벤트 **출발** 엣지만 제거 후 잔여 검사; `full-feature.yaml:762-786`은 `comments`로 들어가 `default`로 복귀. V07 = 잔여 DAG, `ci_repair_rounds_max`·fuel 명시 |
| E | 4 | high | 전이 3레코드 부분 기록 | 수용 | 정본 L181 append 단위 CAS·L381 재생 확인. `edge.taken` 단일 레코드로 exit+entry, 효과는 멱등 |
| E | 5 | high | argv 검사로 간접 모델 호출 못 막음 | 수용 | 정본 L371 `network: inherit` 기본, AGENTS L29 비용 계약 확인. exec profile 네트워크 차단(policy 불가)·자격증명 비전달, 미지원은 T2 거부; broker 대안은 기각(§10) |
| E | 6 | high | T2 읽기·유출 경계 | 수용 | r2 L91 reviewer/verify profile `/` read 확인. exec profile 읽기 집합 축소(§4.2), 잔여 `[추정]` 명시 |
| E | 7 | high | 미측정 `core-stage1` 자동 default | 수용 | 정본 L52 원칙 6·AGENTS L30 확인. `default = null`, `start`는 명시 필수 |
| E | 8 | high | 측정 식별자 불충분 | 수용 | r0 L54 node type map 분리·L215 policy 병합 확인. treatment digest(정의 closure + loader_format + policy_envelope) |
| E | 9 | high | DONE 전 ci_watch vs DONE 후 push | 수용 → D-G14 | 정본 L251 push는 DONE 뒤, #322 "CI 승인이 완료 run을 되돌리지 않음" 확인. 잠정: 별도 PR run, 사용자 확인 |
| E | 10 | medium | 술어 부재 값·우선순위·창 | 수용(5단계로 이연) | r0 L98-109에 부재 값·우선순위 없음 확인. §2.3.1 최소 문법에 부재=거짓·`not>and>or`·창 명시; 1~4단계 술어 없음 |
| E | 11 | medium | V04 문장 모순 | 수용 | r0 L257 확인. 1~4단계는 key당 정확히 1개; 5단계 V04′ "`when` 없는 엣지 뒤에 또 오면 오류" |
| E | 12 | high | v1 runner 자동 fallback | 수용 | r0 L388 확인; v1 `test_invalid_pin_never_falls_back_or_mutates_old_evidence`(L171) fallback 금지. 자동 fallback 삭제, B/C/D는 명시 v1 실행 |
| E | 13 | medium | 1단계 범용 해석기 논거 과도 | 부분 수용 | 대응표 L201·L209 1단계/5단계 분리 확인. 범위를 내장 전이표 실행기 + 레코드 3종 + CI 자체 검사로 축소, 술어·registry·CLI는 5단계. "손으로 짠 뒤 교체"는 기각(두 번 짓는 비용, §10) |
| E | 부기1 | — | `candidate` K8 vs V15 | 수용 → D-G16 | `--allow-candidate` 삭제, kit candidate는 명시 id로 |
| E | 부기2 | — | node type·subgraph·manifest 원문 로더·배포 YAML 검사 | 수용 | `test_yaml_keys.py:63,94` 확인. §4.1에 명시 |
| F | C1 | critical | 내장 그래프 V07 거부·`verify_fail` 변경·`invalid` rework | 수용 | (1) = E2. (2) 정본 L133 `verifying → blocked: verify_fail` 확인 → `core-v2`는 `verify_run.fail\|error → @blocked`(`graph_declared`로 흡수), `core-stage1`은 단일 worker 재작업(v1 `default.yaml:474-481` gates → fix-loop와 같은 의미) — 투영표에 명시. (3) 정본 L290 (3)·r2 L165·L173 확인 → `invalid`는 key가 아니라 `verify_invalid`(비소비)/`repo_metadata_tampered`, emits `green·fail·error` |
| F | H1 | high | 라우팅 전용 exec·술어가 승인·gate 우회 | 수용(형식 변경) | r0 L262-263에 approval 강제 없음 확인. "다중집합 등가" 대신 **지배자 규칙** V20(approval·required exec는 done 지배자) — 같은 효과를 all-paths 지배로 검사 |
| F | H2 | high | 저장소 안 그래프를 worker가 PR로 수정 | 수용 | 정본 L232 보호 집합은 leader 경로, L297 integrity flag에 composition 없음 확인. `composition_changed` flag(block)·`source` 기록·digest 변경 시 `--composition-digest` 필수 |
| F | H3 | high | #406 F13 역독 | 부분 수용 | 원장 L437·`test_cli.py:1693-1736`(request-changes·blocked·default 각 1라운드) 확인 — v1이 세지 않는 것은 fallthrough `none`뿐. r0 "default·forward key 비산입"의 `default`는 삭제, guard 이름 변경. 단 v2 규칙은 "forward key 진입 비산입"으로 유지: v1의 `default`·`blocked`·`error`는 v2의 rework key(`fail`·`error`·`@blocked`)이고 forward key 진입은 v1 fallthrough의 대응이다. `approval.skipped → collector`·`exec.ok → collector`를 세지 않는 차이는 의도(순차 전진) |
| F | H4 | high | blocked 해소 규칙 3곳 불일치·의사코드 영구 blocked | 수용 | r0 L317 vs L80 vs L343 확인; `test_runner_smoke.py:4835-4844` `block`은 제자리 유지. 핸들러 선평가·flag 삭제·§7.3 사유별 표·`@blocked` = 재평가형 |
| F | H5 | high | "측정 없이 default" 단어 재정의 | 수용 | = E7 |
| F | H6 | high | invocation↔attempt 1:1이 rework를 2회로 자름 | 수용 | 정본 L158 `max_attempts`는 `failed → ready` 상한 확인. attempt는 `cause: retry`에서만, collector round 분리, `attempt_cap` 신설 |
| F | M1 | medium | 술어 TYPE에 `leader.observed`·`node.*` | 수용 | r2 L30·L44 확인. TYPE = from produces ∪ 결속 상태 fact(§2.3.1), 1~4단계 술어 없음 |
| F | M2 | medium | #182 행 vs §2.4·V07 모순 | 수용 | `test_run_cursor_and_transitions.py:717-738` 확인. "순환 위의 rework key 엣지만 collector 요구" |
| F | M3 | medium | `done` 미충족 Decision·신선도 | 수용 | V09′ + `done_unmet{missing[]}` |
| F | M4 | medium | `evidence.exec` sha·캐시 키·unavailable 사유 | 수용 | 필드 추가, 캐시 키 ⊕ node_type_digest, verdict ∉ enum → `fail`, `exec_unavailable` |
| F | M5 | medium | `review` 내부 counter 중복 | 수용 | 원장 #178 collector target별 단일 counter 확인. 내부 counter 삭제 |
| F | M6 | medium | 전개본 digest 측정 키 | 수용 | treatment digest + loader_format |
| F | M7 | medium | `error` key·marker 문장 | 수용 | `default.yaml:474-481`·`development.yaml:58-64`·`bugfix.yaml:79-85`·marker grep 확인. `verify` emits `error` 추가, §8.2 문장 정정 |
| F | M8 | medium | 1단계 사용처 없는 코드·"schema 2" 근거 | 수용 | = E13. (c) 단정 철회 |
| F | M9 | medium | `--allow-candidate` | 부분 수용 | 플래그 삭제. "harness principal만"은 기각 — 1~4단계에 custom 경로가 없어 제품 실행 불가(§6.1) |
| F | M10 | medium | approval timeout = 새 run | 수용 | D-G9 대안("없음") 채택 |
| F | M11 | medium | custom 그래프 출처 미기록 | 수용 | `bundle.pinned.graph.source` |
| F | L1 | low | V04 문장 | 수용 | = E11 |
| F | L2 | low | `composition validate <path>` 분류 | 수용 | §4.5 |
| F | L3 | low | `cause: resume` 중복 레코드 | 수용 | 삭제 |
| F | L4 | low | join 정의 `exits == [evidenced]` | 수용 | V12 |
| F | L5 | low | fuel 기본 200 | 수용 | 로더가 구조 상한 계산(§2.4), V14 |
| F | L6 | low | 부재 fact 값 | 수용 | 거짓 고정(§2.3.1) |
| F | L7 | low | `gh` 등급 | 수용 | (ii), 6단계 착수 시 §13 목록 |
| F | L8 | low | D-G13 문구 | 수용 | 비범위로 정직하게 |
| F | L9 | low | task scope `approval` | 수용 | run scope만(V11·V12) |
| F | L10 | low | 활성 invocation 순서 2가지 | 수용 | 한 규칙(§7.1) |
| F | §3-1 | — | `when` 5단계까지 없음 | 수용 → D-G11 | §2.3.1 |
| F | §3-2 | — | 원칙 1 그래프 버전 한 줄 | 수용(지배자 형식) | V20 |
| F | §3-3 | — | `.agent-flow/compositions/**` 지위 | 수용 | §4.1·정본 §9 |
| F | §3-4 | — | attempt vs rework round | 수용 | §3.2 |
| F | §3-5 | — | blocked 해소 표 | 수용 | §7.3 |
| F | 확인 | — | `ci_fix` 상한 | 수용 | `ci_repair_rounds_max`(v1 `test_ci_repair_blocks_after_third_completed_repair` 3회) |
