# 작업 유형 플레이북 → 증거 gate 그래프: 두 번째 대상 리팩터링 (설계, 2026-11-09)

상태: **제안**(#12 T). 채택·빌더 모델·비용 상한·병합은 사용자 결정이다. 이 문서는 측정 완료를 뜻하지 않는다. 형제 문서는 `bugfix-evidence-graph.md`(`bugfix@1`)다.

## 0. 질문과 판정 규칙
- 질문: "기존 테스트 집합이 base와 HEAD에서 모두 green, 테스트 closure 불변" gate가 리팩터링 과제의 **거짓 완료율**(동작이 바뀐 `done`)과 **정답률(숨은 채점기 S)**을 바꾸는가.
- 근거로 인정하는 것은 `bugfix-evidence-graph.md` §0과 같다. 숨은 채점기 S, validator·guard·고장 변형 결과, 데이터 전에 커밋한 숫자다. 외부 플레이북의 서술은 근거가 아니다.

## 1. 출발점 (main `7d3ab7d`에서 확인)

| 사실 | 위치 |
|---|---|
| V19: kit은 내장 그래프와 전개본이 같은 composition만 실행한다. 내장 그래프는 `core-stage1@1`·`bugfix@1` 둘이다 | `crates/af-cli/src/compose.rs` `load`, `crates/af-core/src/graph.rs` `builtin` |
| 제어기 probe 배선이 있다: `continue`가 증거 노드의 `wait{no_handler}`에서 `verify::probe`로 base·HEAD를 검증하고 레코드 한 건을 쓴다 | `crates/af-cli/src/test_first.rs`, `lifecycle.rs` |
| `test_closure` = profile `test_paths[]` ∪ `test_config_paths[]`. 미선언이면 kit 기본값이다. 기본값은 Python 배치이므로, `test_first`·`contract` 노드가 있는 그래프에서 JVM 스택(`provision.gradle`)이 둘 중 하나라도 선언하지 않으면 `start`가 `test_closure_undeclared`로 거부한다(결정 2026-11-10, #12 W; `start.rs` `closure_declared`). Python 스택은 기본값을 쓴다 | `verify.rs` `test_closure` |
| JUnit case는 `classname`과 `name`을 가진다. 판정은 이 둘로 case를 식별한다 | `af_evidence::junit::Case` |
| `done` 전제(V10)는 고정이다. verify는 모든 그래프에서 `done` 지배 노드다(V09) | `graph.rs` validator |

## 2. 플레이북 단계: 리팩터링

`bugfix-evidence-graph.md` §2 표의 "리팩터링" 행을 이번 범위로 옮긴다.

| 단계 | 증거(제어기 확인) | 라우팅(지시) | 이번 범위 |
|---|---|---|---|
| 계약 고정 | base receipt가 필수 gate green, base 통과 case ≥ 1 | "출발점이 green인지 확인하라" | **예** |
| 구조 변경 | HEAD receipt가 필수 gate green, base 통과 case가 HEAD에서 모두 통과, closure blob 불변, closure 밖 변경 ≥ 1: **contract** | "동작을 바꾸지 마라, 테스트·build script를 고치지 마라" | **예** |
| 회귀 | 기존 run 범위 verify(필수 gate green) | — | 예(기존 verify 노드) |
| 설계 의도 | 없음(의도 서술은 확인 불가) | "무엇을 왜 옮겼는지 handoff에 적어라" | 아니오 |

## 3. 리팩터링 그래프 `refactor@1`

```
spec → plan → work → contract → verify → review → spec_check → done
```

```yaml
id: refactor
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
  contract:   {kind: contract, phase: verifying}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: contract}
  contract:   {held: verify, broken: work, base_red: '@blocked'}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
```

- `bugfix@1`과 노드 속성이 같다. `test_first` 노드 자리에 `contract` 노드가 있다.
- **새 kind `contract`**(설계 §10.1 표에 행 추가): 실행 주체 제어기 probe, requires `evidence.tree`, produces `evidence.contract`, forward `held`, rework `broken`, 1단계.
- `contract`는 이 그래프에서 `done`의 지배자다. `done` 전제(V10)에는 `evidence.contract`가 없다. 그래서 이 gate는 **그래프 위치로만** 강제된다. V19가 내장 그래프와 같은 전개본만 받으므로 우회 경로를 만들 수 없다.
- plan 스키마는 바꾸지 않는다. 계약은 기존 테스트 집합 전체다. 에이전트가 고르는 test id가 없다.
- 라우팅 문구(`prompts/work.md`의 refactor판): 동작을 바꾸지 마라. 테스트를 고치거나 더하거나 지우거나 건너뛰지 마라. 테스트 설정·build script를 고치지 마라. 제어기가 base와 HEAD를 같은 테스트로 돌린다.

### 3.1 `evidence.contract` 스키마
`{task, node_invocation, closure_digest, base: {sha, verify_seq}, head: {sha, verify_seq}, base_cases, cases_lost, broken: [base_not_green|head_not_green|no_base_cases|cases_lost|closure_changed|nothing_outside_closure]}`.
- `broken`은 닫힌 enum이다. 자유 문자열이 없다. case id·경로는 기록하지 않고 수만 센다.
- 해석기: `broken`이 비었고 `head.sha`가 최신 `evidence.tree`의 sha일 때만 `held`. 그 밖은 `broken`(rework → `work`).

### 3.2 제어기 contract probe (배선 범위)
`af continue`에서 활성 invocation이 `contract`이고 결속된 `evidence.contract`가 없을 때(`wait{no_handler}`) 제어기가 한 번에 다음을 한다. 모든 입력은 제어기 관측이다.
1. **base**: task의 `base_oid`를 `verify::probe`로 검증한다(같은 sha·tree의 비-flaky `green|fail` receipt가 있으면 재사용). 필수 gate가 green이 아니면 `base_not_green`. 리팩터 계약은 green 출발점이 필요하다.
2. **HEAD**: HEAD를 같은 경로로 검증한다. green이 아니면 `head_not_green`.
3. **closure**: `test_closure`(test_first와 같은 함수) blob이 base와 HEAD에서 같아야 한다. 다르면 `closure_changed`.
4. **case 보존**: base에서 통과한 case(`classname::name`, 그 id의 모든 보고가 passed)가 HEAD에서 모두 통과해야 한다. 지워짐·skip·실패는 `cases_lost`. base 통과 case가 0이면 `no_base_cases`.
5. **변경**: base..HEAD에서 closure 밖 변경이 ≥ 1이어야 한다. 0이면 `nothing_outside_closure`.
- 판정 함수는 `af_evidence::contract`(순수 함수, 조건별 양·음 단위 시험)다. probe는 `crates/af-cli/src/contract.rs`다.
- 판정과 무관하게 `evidence.contract`를 한 건 append한다. 실패 조건은 `broken`에 모두 남는다. `continue` 출력 `observed.contract`는 `held` 또는 `broken:<코드,…>`다.
- rework render의 `Rework reasons`에 `- contract seq N: broken — <코드>` 한 줄과 HEAD의 실패 verify receipt가 들어간다. base의 실패 receipt는 넣지 않는다. 이 render 바이트 변경으로 `RENDER_FORMAT`은 `two-layer/8`이다(golden 코퍼스 갱신).
- run의 spec artifact(`.agent-flow/spec.md`)는 "closure 밖 변경"에서 뺀다(`bugfix-evidence-graph.md` §3.2 (i)와 같은 이유).
- probe는 `evidence.spec`·`evidence.integrity`를 만들지 않는다. HEAD는 verify 노드에서 한 번 더 돈다.

### 3.3 실패 모드
| 모드 | 예 | 처리 |
|---|---|---|
| 테스트가 동작을 덮지 않음 | 바뀐 동작에 테스트가 없음 | 이 gate는 막지 못한다. 계약은 "기존 테스트 집합"뿐이다. review가 남는 방어선이다. 측정에서 S로 드러난다 |
| 테스트 약화 | assert 삭제, skip 추가 | closure blob 불변이 막는다(`closure_changed`). gate 결과에서 case가 빠지면 `cases_lost` |
| closure 밖 테스트 조작 | build script로 테스트 집합을 줄임 | `test_config_paths`를 선언한 프로필(JVM 셋)은 `closure_changed`. 선언이 없는 프로필은 kit 기본값만 본다. 그래도 사라진 case는 `cases_lost`로 걸린다 |
| red 출발점 | base에서 이미 실패하는 테스트 | `base_not_green` → `contract.base_red → @blocked`(`graph_declared{node: contract, key: base_red}`). work가 고쳐서 성립시킬 수 없으므로 rework round를 쓰지 않고 사용자에게 멈춘다(결정 2026-11-10, #12 W). 사용자가 base를 고치거나 다른 composition을 고른다 |
| flaky | 순서 의존 테스트 | flaky receipt는 정상 종료가 아니다(`run_of`). base 또는 HEAD가 not green이 된다 |
| 빈 변경 | 빈 commit | `nothing_outside_closure` |

## 4. V19
`bugfix-evidence-graph.md` §4 (a)와 같다. `graph::builtin`에 `refactor@1` 한 개, `assets/compositions/refactor/1.yaml`·prompt를 더한다. 내장 YAML과 데이터의 동일성은 kit 시험이 고정한다.

## 5. 모델 0회 검증(이 변경에서 수행)
1. `refactor@1` validator 발견 0건(`graph.rs` `the_builtin_refactor_graph_passes_its_own_validator`, `compose.rs` `the_shipped_refactor_asset_is_the_builtin_graph_and_validates`). `work → verify` 변형과 `broken → verify` 변형은 내장과 달라 `load`에서 거부된다.
2. fixture host smoke(`tests/test_refactor_contract.py`): (a) 순수 리팩터 → `held` → verify → `done`, (b) 테스트 파일 수정 → `closure_changed`, (c) base 통과 테스트 실패 → `head_not_green`·`cases_lost`, 보고에서 삭제 → `cases_lost`, (d) red base → `base_not_green` → `@blocked`(두 번째 `continue`도 같은 차단, probe 1회, work 재진입 없음), (e) 빈 commit → `nothing_outside_closure`. (b)·(c)·(e)는 `work`로 돌아가고, (b)–(e) 모두 review·`done`에 닿지 않는다.
3. 고장 변형: (M1) 판정이 closure 비교를 건너뜀, (M2) 해석기가 `broken`도 `held`로 라우팅, (M3) 그래프 YAML이 `work → verify` 직행 — 각각 guard가 실패해야 한다. 결과는 변경 기록에 남긴다.

## 6. 측정 설계(사전등록은 비공개 저장소에, 실행은 승인 뒤)
- 과제: 리팩터 과제 + 숨은 채점기 S(동작 보존 시험, 저장소의 테스트와 별개).
- 짝: 같은 과제를 `core-stage1@1`과 `refactor@1`로 한 번씩(같은 빌더·같은 리뷰어·같은 예산).
- 주 지표: S 통과율, 거짓 완료율(`done` ∧ S = 0).
- 판정 숫자는 사전등록에 적는다. 빌더 모델·비용 상한은 사용자 결정으로 비워 둔다.
