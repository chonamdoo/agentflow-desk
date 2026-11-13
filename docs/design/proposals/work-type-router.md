# 작업 유형 라우터: 에이전트가 과제의 composition을 고른다 (설계, 2026-11-11)

> **필요성 판정 (2026-11-12, 기존 데이터, 모델 0회): 현재 데이터로는 만들지 않는다.**
> 근거는 비공개 실험 저장소의 `need-analysis/`(사전 고정 METHOD → RESULTS → 성공·포기 기준 `CRITERIA-features.md`)이고, 요약은 #12 댓글(2026-11-12 05:50 UTC)이다.
> - 실패 run 118개(Stage C v2 · S5 · pilot · 3b) 중 유형에 맞는 다른 그래프가 결과를 바꿨을 실패: **0**
> - 정답 diff에서 코드 묶음이 2개 이상인 과제: **0 / 244**, 단축 상한 중앙값 **0**
> - 과제 유형 라벨(독립 코더 κ 0.894): 기능·혼합뿐, 버그·리팩터·탐색 **0**
> 이는 "필요 없다"가 아니라 "이 corpus로는 필요가 보이지 않는다"이다. 아래 진입 조건을 만족하는 과제 corpus가 생기면 같은 스크립트로 다시 계산하고, 넘을 때만 구현한다.
> - 진입 조건: 기능이 아닌 유형 ≥ 30%(독립 라벨) ∧ replay에서 결과를 바꿨을 실패 ≥ 10%. 성공 기준: 선택 정확도 Wilson 하한 ≥ 0.75, 잘못 고른 run의 거짓 완료 +0.05 이내.

상태: **제안**(#12 T). 채택·선택 위치·기록 형식·V19 선택지·측정 예산·병합은 사용자 결정이다. 이 문서는 구현도 측정도 뜻하지 않는다. **이 기능이 필요한지는 비공개 저장소의 필요 분석(need-analysis)에서 따로 측정 중이며, 성공·포기 기준은 구현 전에 사전등록한다. 이 설계는 기능이 만들어진다고 가정하지 않는다.** 형제 문서는 `bugfix-evidence-graph.md`(`bugfix@1`), `refactor-contract-graph.md`(`refactor@1`, 브랜치 `claude/final-design-review-cgmhu6`), `figure-out-graph.md`(`figure-out@1`, 이 묶음), `parallel-fanout.md`·`orchestrate-mode.md`(이 묶음)다.

## 0. 질문과 판정 규칙
- 사용자 요구(2026-11-11 취지): 작업 유형 플레이북처럼 **에이전트가** 과제에 맞는 흐름(기능·버그 수정·리팩터링·figure-out)을 고른다.
- 질문: 에이전트가 composition을 고르게 해도 **거짓 완료율**이 `core-stage1@1` 고정보다 나빠지지 않는가. 고르는 정확도와 잘못 골랐을 때의 비용은 얼마인가.
- 원칙(기존 제안과 같다): 에이전트의 진술은 증거가 아니다. 제어기 관측만 증거다. 그래서 **선택은 라우팅이고 기록은 권고(advisory)다.** 선택이 옳았는지는 선택 기록이 아니라 고른 그래프의 gate가 드러낸다.
- 근거로 인정하는 것은 `bugfix-evidence-graph.md` §0과 같다. 숨은 채점기 S, validator·guard·고장 변형 결과, 데이터 전에 커밋한 숫자다.

## 1. 사실 (main `7d3ab7d`에서 확인)

| 사실 | 위치 |
|---|---|
| `af start`는 `--composition`이 없고 팀 pin도 없으면 `composition_required`(rc 2)로 거부하고 kit의 composition 목록을 `available`로 낸다. 선택 출처는 `selected_by: explicit \| team_pin` 둘뿐이다 | `crates/af-cli/src/start.rs` `composition`(423–483행) |
| 선택 결과는 `run.created`의 `composition: {id, version, selected_by}`로 남는다 | `start.rs` 3640행 |
| V19: kit은 내장 그래프와 전개본이 같은 composition만 실행한다. main의 내장 그래프는 `core-stage1@1`·`bugfix@1` 둘이다 | `crates/af-cli/src/compose.rs` `load`(54–84행), `crates/af-core/src/graph.rs` `builtin`(1621행) |
| `refactor@1`(`contract` kind)은 main에 **없다**. 브랜치 `claude/final-design-review-cgmhu6`(`cebf314`·`b58a2d5`)에만 있다 | `git log 7d3ab7d..origin/claude/final-design-review-cgmhu6` |
| `figure-out@1`은 어디에도 없다(이 묶음의 제안) | `figure-out-graph.md` |
| `enabled.json` = `{"default": null, "optional": []}`, `eval_status.json` = `{}`. 모든 kit composition은 `candidate`다 | `assets/compositions/` |
| 라우팅 key는 제어기만 계산한다. worker의 `verdict:` 줄·spool은 key가 아니다 | 설계 §10.1 "엣지(1~4단계)" |
| V20: 분기로 갈리는 경로는 `done`의 비지배 노드만 다를 수 있다. `approval`·필수 exec는 `done`의 지배자다 | 설계 §10.5 V20 |
| `subgraph`·`exit`·`approval` kind는 5단계다(V12가 1단계 bundle에서 거부) | `graph.rs` `Kind::stage`(156–170행), V12(1125행) |
| `bugfix@1`·`refactor@1`은 `core-stage1@1`과 노드 속성이 같고 `work`와 `verify` 사이에 gate 노드 하나(`test_first`·`contract`)를 더한 것이다 | `graph.rs` `bugfix_stage1`, 브랜치의 `refactor_stage1` |
| `done` 전제(V10)는 kind에 고정이다. verify는 모든 그래프에서 `done`의 지배자다(V09) | `graph.rs` 1391·1427행 |

## 2. 증거 vs 라우팅

| 단계 | 증거(제어기 확인) | 라우팅(에이전트·지시) | 이번 범위 |
|---|---|---|---|
| 과제 유형 판단 | 없음(과제 문장의 "유형"은 결정적으로 판정할 수 없다) | 에이전트가 kit 라우팅 표를 보고 고른다 | **예**(라우팅만) |
| 선택 기록 | `run.created.composition`이 실제로 pin된 그래프(제어기 기록) | `route.recorded`의 사유·검토한 후보(에이전트 진술, 권고) | **예** |
| 선택이 맞았는가 | 고른 그래프의 gate 결과: `contract.broken`·`test_first.missing`·`findings.unbound`·`verify.fail` 등 | — | 예(기존·형제 gate) |
| 재선택 | 없음(새 run의 `run.created`만 사실이다) | `abort` 뒤 새 `start`, `route.recorded.supersedes`로 앞 run을 가리킨다 | 예 |
| 선택 정확도 | 라벨된 과제 집합과의 일치(측정, 제품 gate 아님) | — | 측정(§8) |

## 3. 선택 위치

### 3.1 안 A — `start` 앞 진입 단계(추천)
에이전트(1단계는 bound host 세션)가 run을 만들기 전에 고른다. 제어기 쪽 새 동작은 기록 하나뿐이다.

```
host 세션: af composition list --routing        # kit 라우팅 표(읽기 전용, 쓰기 0)
host 세션: (과제를 읽고 고른다)
host 세션: af start --composition <id>@<v> --route <route.json>
제어기:    route.json 검사(스키마·비밀 검사·choice == --composition) → run.created{composition.selected_by: agent} + route.recorded
```

- `af composition list --routing`은 일반 명령이다(lifecycle 면제 아님, 쓰기 0). 출력은 kit 자산 `compositions/routing.yaml`(아래)의 바이트다. 표는 **언제 쓰는가**와 **어느 gate가 잘못된 선택을 잡는가**를 적는다. 표 자체는 지시이지 gate가 아니다.
- `--route`가 없으면 지금과 같다(`selected_by: explicit`). 사람이 직접 고른 run과 에이전트가 고른 run이 기록에서 갈린다.
- 팀 pin(`team.yaml.composition`)이 있으면 그것이 이긴다(지금 규칙). `--route`와 팀 pin이 다르면 거부한다(`route_conflicts_team_pin`, rc 2). 팀이 허용 집합을 정하는 방식은 사용자 결정이다(§9).

### 3.2 안 B — router 그래프 맨 앞의 `select` 노드(기각)
```yaml
# 기각한 모양 — 이 그래프는 validator를 통과할 수 없다
id: router
version: 1
kind: graph
entry: spec
nodes:
  spec:     {kind: spec}
  select:   {kind: select}              # 새 kind: 에이전트가 key를 고른다
  bugfix:   {kind: subgraph, ref: bugfix-body@1}
  refactor: {kind: subgraph, ref: refactor-body@1}
  feature:  {kind: subgraph, ref: core-body@1}
  done:     {kind: done, disposition: pr}
routes:
  spec:     {baselined: select}
  select:   {bugfix: bugfix, refactor: refactor, feature: feature}
```
기각 사유는 넷이다.
1. **key를 에이전트가 정한다.** 설계 §10.1은 key를 제어기만 계산한다고 고정한다. `select`의 key는 에이전트 진술이므로 증거 원칙과 정면으로 부딪힌다.
2. **V20 위반.** `test_first`는 bugfix 가지에만, `contract`는 refactor 가지에만 있다. 가지마다 `done`의 지배 gate가 다르다. V20은 "kind key로 갈리는 경로는 비지배 노드만 다를 수 있다"이다. gate를 가지에 두면 V20이 거부하고, gate를 공통으로 올리면 가지가 무의미해진다.
3. **단계.** `subgraph`·`exit`는 5단계 kind다.
4. **측정 단위.** treatment digest가 router 하나로 묶여 `bugfix@1`과 `refactor@1`의 효과를 따로 잴 수 없다(설계 §10.6: 측정 단위는 treatment digest뿐).

안 A는 선택을 **그래프 밖**에 두므로 네 문제가 생기지 않는다. 각 run은 내장 그래프 하나를 그대로 돈다.

### 3.3 라우팅 표 자산 (스케치)
```yaml
# assets/compositions/routing.yaml — kit 소유, 지시 전용(gate 아님)
schema: 1
entries:
  - id: core-stage1@1
    use_when: "새 기능·변경. 아래 셋에 해당하지 않을 때"
    gate: "verify·review 2·spec_check(모든 그래프 공통)"
  - id: bugfix@1
    use_when: "재현할 수 있는 결함. 실패하는 테스트를 먼저 쓸 수 있다"
    gate: "test_first: 테스트만 바꾼 commit에서 실패, HEAD에서 통과"
    wrong_choice: "재현 테스트를 쓸 수 없으면 test_first.missing → work → rework_cap"
  - id: refactor@1
    use_when: "동작을 바꾸지 않는 구조 변경"
    gate: "contract: base 통과 case가 HEAD에서 모두 통과, 테스트 closure 불변"
    wrong_choice: "동작이 바뀌면 contract.broken(cases_lost·head_not_green) → work → rework_cap"
  - id: figure-out@1
    use_when: "질문·조사. 코드를 바꾸지 않는다"
    gate: "findings: 보고서 결속, 코드 변경 0. 끝은 사용자 결정"
    wrong_choice: "코드 과제면 코드 없이 사용자 결정에서 끝난다"
```

### 3.4 기록 — `route.recorded` (권고, 증거 아님)
```yaml
# route.json (에이전트 작성) → ledger의 route.recorded payload
schema: 1
choice: bugfix@1                 # --composition과 같아야 한다
considered: [core-stage1@1, bugfix@1, refactor@1]   # routing.yaml의 id만, ≤ 4
reason: "<= 512 B, 공통 비밀 검사"   # 자유 문자열: secret_shaped()면 거부(rc 2, run 생성 0)
supersedes: null                 # 다시 고른 경우 앞 run id(그 run이 aborted일 때만)
```
- `route.recorded`는 `run.created` 바로 뒤에 한 건 append한다. 필드는 닫힌 집합이다(`deny_unknown_fields`).
- **어떤 핸들러도 `route.recorded`를 읽지 않는다.** Decision 입력이 아니다(INV-1의 "ledger 바이트"에 들어 있지만 `next()`의 어느 kind도 이 타입을 소비하지 않는다). 5단계 술어(V13)도 이 타입을 참조할 수 없게 거부 목록에 넣는다.
- `selected_by`는 닫힌 enum `explicit | team_pin | agent`가 된다. 표시·측정 입력이고 gate 입력이 아니다.
- `supersedes`는 측정 연결용이다. 앞 run이 `aborted`가 아니면 거부한다(같은 과제의 동시 run 두 개를 "재선택"으로 세지 않기 위해).

## 4. 잘못 골라도 안전한 이유

핵심 성질 **P**: kit의 코드 그래프(`bugfix@1`·`refactor@1`)는 `core-stage1@1`과 같은 노드에 gate 노드 하나를 **더한** 것이다. `done` 전제(V10)는 셋이 같다. 그래서 코드 그래프 사이의 잘못된 선택은 `done`에 이르는 조건을 **더할** 수만 있고 뺄 수 없다. `figure-out@1`은 코드를 내지 않으므로 P 밖이다. 그 `done`은 disposition `report`이고 코드 완료로 세지 않는다(§4 마지막 행, `figure-out-graph.md` §3).

| 잘못된 선택 | 실제 과제 | 무엇이 잡는가 | 끝나는 상태(INV-9) | 못 잡는 경우 |
|---|---|---|---|---|
| `refactor@1` | 동작 변경 | `contract`: 기존 테스트가 옛 동작을 고정하면 `head_not_green`·`cases_lost`. 테스트를 고치면 `closure_changed` | `contract.broken → work` 반복 → `rework_cap`(상한, abort-only). 사용자가 `abort` 뒤 다른 composition으로 새 run | 바뀐 동작을 덮는 테스트가 없고 에이전트가 테스트를 건드리지 않으면 `held`. 그래도 verify·review 2·spec_check는 `core-stage1@1`과 같다(P) |
| `bugfix@1` | 재현할 결함이 없는 과제(문서·설정, 리팩터) | plan 단계: task에 `test_first` 필드가 없으면 `plan.rejected`. 실행 단계: 테스트만 바꾼 commit에서 실패하는 테스트를 만들 수 없으면 `test_first.missing` | `missing → work` 반복 → `rework_cap`, 또는 `plan.rejected` 누적 → `attempt_cap`. 둘 다 abort-only | 테스트할 수 있는 **기능** 과제는 RED→GREEN을 만족할 수 있다(TDD처럼 돈다). 이것은 더 강한 gate라 해롭지 않다 |
| `figure-out@1` | 코드 과제 | 끝이 사용자 결정이다. 에이전트가 코드를 커밋하면 `findings.unbound`(코드 변경 ≥ 1) | 코드 없이 `approval` 대기. 사용자가 거절하면 explore로, 받아들이면 `done(report)`. 어느 쪽도 코드 완료가 아니다 | 없음. 비용(조사 한 번)만 든다 |
| `core-stage1@1` | 결함·리팩터 | **잡지 못한다.** 더 약한 그래프를 고른 것이다 | 기존과 같다 | 이것이 라우터의 주 위험이다(과소 라우팅). 측정에서 따로 센다(§8) |
| 코드 그래프 | 조사 질문 | 새 clean commit이 없으면 `work.exited`가 나지 않는다. `refactor@1`은 빈 commit을 `nothing_outside_closure`로, `bugfix@1`은 RED 부재를 `missing`으로 막는다 | `rework_cap`(abort-only). 사용자가 `abort` | `core-stage1@1`은 빈 commit이나 의미 없는 변경으로 verify를 통과할 수 있다. review 2·spec_check가 남는 방어선이다 |

- 재선택: run 안에서 composition을 바꾸는 경로는 없다(pin 불변, 설계 §6). `abort` 뒤 새 `start --route`(`supersedes`)뿐이다. 자동 재선택은 두지 않는다. 같은 실패를 다른 그래프로 우회하는 루프가 되기 때문이다.
- `figure-out@1`의 `done(report)`는 하네스 집계에서 `completed: false, outcome: report`로 센다. 거짓 완료도 일반 미완료도 아닌 별도 결과다(§35 17항의 `waiting_user_decision`과 같은 방식).

## 5. V19

| | (a) kit 내장 그래프만(추천) | (b) 사용자 그래프 개방 |
|---|---|---|
| 라우터가 고를 수 있는 것 | `routing.yaml`에 있는 kit 내장 id뿐. `--route`의 `choice`가 표에 없으면 거부 | `.agent-flow/compositions/`의 사용자 그래프도 |
| P(§4) 성립 | kit CI가 표의 모든 코드 그래프에 대해 "core-stage1 노드 ⊆ 이 그래프 노드, done 전제 동일"을 시험한다 | 사용자 그래프에서는 보장할 수 없다. 에이전트가 gate가 가장 적은 그래프를 고를 수 있다 |
| 변경 면적 | `routing.yaml`, `composition list --routing`, `start --route`, `route.recorded` 레코드, `selected_by` enum | (a) + `bugfix-evidence-graph.md` §4 (b)의 전부 + 사용자 그래프의 라우팅 표 등록 규칙 |
| V19 취지 | 유지 | 해제 |

(b)에서는 라우터가 사실상 "gate를 고르는 권한"이 된다. 증거 원칙과 맞지 않으므로 (a)를 추천한다.

## 6. 위험·한계
- **과소 라우팅이 잡히지 않는다.** `core-stage1@1`을 고르면 추가 gate가 없다. 에이전트가 쉬운 그래프를 고르는 경향이 있으면 라우터는 효과가 없다. 측정에서 라벨 대비 "더 약한 그래프 선택률"을 따로 센다.
- **잘못된 선택의 비용.** gate가 잡아도 `rework_cap`까지 work 라운드를 쓴다(기본 `review_rounds_max` 3). 잘못된 선택 한 번의 비용은 최대 work 라운드 수 × (work + verify + probe)다. 상한은 있지만 작지 않다. 첫 `contract.broken`·`test_first.missing`에서 사용자에게 멈추는 안은 사용자 결정이다(§9).
- **gate가 선택 오류를 결함으로 보고한다.** `contract.broken`은 "리팩터 계약 위반"이라고만 말하고 "유형을 잘못 골랐다"고 말하지 않는다. status `detail`에 routing 표의 `wrong_choice` 줄을 덧붙이는 것은 표시 변경이다(Decision 불변).
- **선택 사유는 감사용일 뿐이다.** `reason`은 에이전트 진술이다. 사후 분석에 쓰되 정확도 판정에는 라벨만 쓴다.
- `refactor@1`·`figure-out@1`이 main에 없다. 라우터 첫 단위는 main에 있는 두 그래프(`core-stage1@1`·`bugfix@1`)로 시작할 수 있다.

### 6.1 MAST 대조 (라우터에 해당하는 모드만)
출처: Cemri 외, "Why Do Multi-Agent LLM Systems Fail?", arXiv:2503.13657 v3, 부록 A(2026-11-11 원문 확인). 전체 표는 `parallel-fanout.md` §5다.

| MAST 모드 | 라우터에서 막는 것 | 등급 |
|---|---|---|
| FM-1.1 Disobey task specification(과제와 맞지 않는 흐름 선택) | 고른 그래프의 gate(§4). 과소 라우팅은 못 막는다 | 제어기(코드 그래프 사이) / **없음**(더 약한 그래프 선택) |
| FM-2.2 Fail to ask for clarification(유형이 모호한데 묻지 않음) | 라우팅 표의 지시. 1단계 §35 결정 채널은 run 안에서만 열린다 | 프롬프트 |
| FM-2.6 Reasoning-action mismatch(사유와 선택이 다름) | `route.recorded.reason`은 입력이 아니다. `choice == --composition`만 검사 | 제어기(일치 검사), 사유 진위는 없음 |
| FM-3.2·FM-3.3 No/incomplete·Incorrect verification(잘못 고른 흐름이 검증을 줄임) | 성질 P: 코드 그래프는 `core-stage1@1` gate의 상위 집합 | 제어기(kit 시험) |

## 7. 모델 0회 검증 계획
guard(fixture host, 모델 호출 0):
1. `start --route`의 `choice`가 `--composition`과 다르면 rc 2, run·claim·ws·bundle 잔류 0.
2. `choice`가 `routing.yaml`에 없는 id면 rc 2(V19 (a)).
3. `reason`이 비밀 모양이면 rc 2, ledger에 원문도 마스킹본도 0.
4. **결정 무관성**: 같은 fixture run을 `route.recorded`의 `reason`·`considered`만 다르게 두 번 돌리면 Decision 열(`edge.taken`·`node.entered`의 key·target)이 바이트 같다. `route.recorded`를 아예 뺀 ledger(explicit run)와도 같다.
5. kit 시험: `routing.yaml`의 모든 코드 그래프가 P를 만족한다(core-stage1 노드 집합 ⊆, done 노드 같음, verify·review·spec_check 지배). `routing.yaml`과 `graph::builtin` 목록이 같다.
6. `supersedes`가 aborted가 아닌 run을 가리키면 rc 2.
7. `selected_by: agent`가 `status`·`export`에 보인다.

고장 변형(각각 위 guard가 실패해야 한다):
- (M1) 해석기 어딘가가 `route.recorded`를 읽어 key를 바꾼다 → guard 4.
- (M2) `start`가 `choice`와 `--composition` 불일치를 경고만 한다 → guard 1.
- (M3) `routing.yaml`에 P를 깨는 그래프(예: verify 비지배)를 넣는다 → guard 5와 V09.
- (M4) `reason`이 비밀 검사 전에 append된다 → guard 3.

## 8. 측정 계획 (사전등록은 비공개 저장소에, 실행은 승인 뒤)
- 과제 집합: 유형 라벨이 붙은 과제(기능·결함·리팩터·조사). 라벨은 데이터 전에 고정한다. 라벨 기준(예: 결함 = PRD 규칙 위반 + 숨은 재현 시험)은 사전등록에 적는다.
- 비교 1 — **선택 정확도**: 에이전트 선택 vs 라벨. 혼동 행렬 전체를 보고하고, "더 약한 그래프 선택"(과소 라우팅)과 "더 강한 그래프 선택"을 따로 센다.
- 비교 2 — **라우터 효과**: 같은 과제를 (i) `core-stage1@1` 고정, (ii) 라우터 선택, (iii) 라벨이 정한 그래프(oracle 라우팅)로 한 번씩. 주 지표는 S 통과율과 거짓 완료율(`done` ∧ S = 0). (iii)과 (ii)의 차가 선택 오류의 값이다.
- 비교 3 — **잘못된 선택의 비용**: 선택 ≠ 라벨인 run의 비용·wall time·terminal 상태(`rework_cap`·`done(report)`·`done`), 재선택 run까지 포함한 과제당 총비용.
- 판정 숫자·표본 수·시드 고정 모의 검정력은 사전등록에 적는다. 이 문서는 숫자를 정하지 않는다. 빌더 모델·비용 상한은 사용자 결정이다.

## 9. 사용자 결정 항목
1. 채택 여부와 선택 위치(안 A 추천, 안 B 기각에 동의하는가).
2. V19 (a) kit 내장만(추천) / (b) 사용자 그래프 포함.
3. 팀이 라우터를 제한하는 방식: 팀 pin이 이긴다(현행) / `team.yaml.composition.allowed[]` 허용 집합 추가 / 라우터 금지 플래그.
4. 잘못된 선택의 조기 정지: 첫 `contract.broken`·`test_first.missing`에서 사용자에게 멈춤(`@blocked`) / 현행처럼 `rework_cap`까지.
5. 첫 단위의 후보 집합: main의 두 그래프(`core-stage1@1`·`bugfix@1`)로 시작 / `refactor@1`·`figure-out@1` 병합 뒤 시작.
6. 측정의 과제 집합·라벨 기준·예산.

## 10. 첫 단위 구현 (2026-11-12, 브랜치 `graph-router`)
머리말의 필요성 판정("현재 데이터로는 만들지 않는다")과 별개로 소유자가 이 단위를 명시적으로 요청했다. 기능은 opt-in(`--route`)이고 candidate이며 §8 측정은 하지 않았다(모델 0회). §9 결정은 다음과 같이 받았다: 1 안 A(안 B·`select` kind 없음), 2 V19 (a), 3 팀 pin이 이긴다 — 다른 choice는 `route_conflicts_team_pin`(rc 2), 허용 집합·금지 플래그 없음, 4 조기 정지 없음(`rework_cap` 그대로), 5 후보는 기준 커밋의 kit 내장 그래프 넷(`core-stage1@1`·`bugfix@1`·`refactor@1`·`figure-out@1`).

**구현된 것.**
- `assets/compositions/routing.yaml`(schema 1, `entries[{id, ends_in: pr|report, use_when, gate, wrong_choice}]`)과 `af composition list --routing`(그 바이트 그대로, 일반 명령, 쓰기 0).
- `af start --composition <id>@<v> --route <route.json>`. 검사 순서(모두 rc 2, 쓰기 0, genesis 봉인 전): 파일·모양 `route_invalid` → 표 밖 `choice`·`considered` `route_not_in_table`(composition을 풀기 전) → `--composition` 없음 `route_choice_mismatch` → 기존 composition 해석 → `choice ≠` 해석된 `id@version` `route_choice_mismatch` → 팀 pin 불일치 `route_conflicts_team_pin` → `supersedes` `route_supersedes_not_aborted` → (기존 검사들) → genesis 봉인의 공통 비밀 검사 `secret_shaped`(필드 경로 `payload.reason`만 보고).
- `route.recorded`(af-core `RouteRecorded`, 닫힌 필드)는 `run.created` 바로 뒤(seq 2) 1건, actor는 제어기, payload는 route 파일의 다섯 키 그대로. `bundle.pinned.graph.selected_by: agent`(enum `explicit|team_pin|agent`), `start` 보고의 `composition.selected_by`와 `route`. `reason`은 `FREE_STRING_FIELDS`·`free_strings()`에 등록되어 writer 검사·`export --redact-free-text`가 같은 목록을 쓴다.
- `next()`에는 `route.recorded`를 읽는 경로가 없다(타입은 파싱만 되고 어느 kind도 소비하지 않는다). V13(5단계 술어)은 코드에 없으므로 설계 §10.5 V13의 참조 불가 목록에 `route.recorded`를 적었다.

**설계와 다르게 정했거나 설계가 정하지 않은 것.**
1. §1·§3.1 "팀 pin이 이긴다(지금 규칙)"와 설계 §6 `start` 행 "composition 불일치는 rc 2"는 기준 코드(`c243ce8`)와 다르다: 지금은 `--composition`이 팀 pin보다 우선하고 `selected_by: explicit`로 시작된다. "`--route` 없는 start는 지금과 같다"를 지키기 위해 이 경로는 바꾸지 않았다(별도 과제). `--route`가 있을 때만 팀 pin(`{id, version}`이든 `{path, blob_digest}`이든)과 다른 choice를 거부한다. **닫음(2026-11-13, 브랜치 `team-pin`)**: 이 차이는 별도 과제로 닫았다. `--route` 없는 `start`도 팀 pin과 다른 `--composition`을 rc 2 `composition_conflicts_team_pin`(잔류 0, 본문에 pin과 해석된 요청)으로 거부한다. 비교는 `--route`와 같다(해석된 `id@version`, pin 표기는 `bind`와 같은 `routing::pin_label`이라 `{path, blob_digest}` pin은 어느 kit 그래프와도 다르다). opt-in 그래프(`parallel@1`·`orchestrate@1`)도 같고 `managed_required`보다 먼저다. `--route`가 있으면 이 검사는 돌지 않고 `route_conflicts_team_pin`이 그대로 답한다. 팀 pin과 같은 `--composition`은 지금처럼 `selected_by: explicit`이다(출처는 인자, pin은 제한 — pin과 같은 `--route`가 `agent`인 것과 같은 규칙). `start`는 custom 그래프를 읽지 않으므로 `{path, blob_digest}` pin이 있으면 이제 어느 `start`도 통과하지 못한다(`--composition` 없으면 기존 `composition_required`). `skill attach --composition`은 바뀌지 않았다.
2. `route.json`은 JSON이다(엄격 로더: 중복 키 거부, 64 KiB 상한). 다섯 키는 모두 있어야 한다(`supersedes: null` 포함). `considered`는 표의 id만, 최대 4개, **중복 금지**(설계는 중복을 말하지 않았다; 집합으로 읽었다). 비어 있어도 된다.
3. `--route`는 `--composition`을 대신하지 않는다: 없으면 `route_choice_mismatch`. 비교 대상은 해석된 `id@version`이다(`--composition bugfix`도 `bugfix@1`).
4. `supersedes`의 "aborted"는 이 저장소의 그 run ledger에 `run.aborted`가 있다는 뜻이다. 없는 run id도 같은 코드로 거부한다.
5. 표에 `ends_in`을 더했다: 표가 P 대상(코드 그래프, `pr`)인지 밖(`figure-out@1`, `report`)인지를 스스로 말하고, kit 시험이 그 값을 그래프의 done disposition과 대조한다. P 시험은 `pr` 항목에만 적용한다.
6. `status` 행은 `selected_by: agent`인 run에만 `composition_selected_by: "agent"`를 더한다(명시·팀 pin run의 행은 그대로 — 현행 출력 무변경). export는 ledger 사본에 pin과 기록을 그대로 싣는다.
7. 결정 무관성 guard(§7 guard 4)는 레코드가 없는 ledger와 비교할 때 그 행을 빼고 뒤 seq를 하나씩 당긴 투영을 쓴다(`facts`·`inputs`·`receipt_ref`·replay 행의 seq만 투영; 그 밖은 바이트 그대로). 같은 배치의 route ledger끼리는 투영 없이 digest까지 비교한다.
8. M3는 표에 P를 깨는 kit 그래프를 더하는 변형(`quick@1` = `core-stage1@1`에서 verify를 뺀 자산 + 표 항목)으로 시험했다: guard 5가 P(verify 비지배)와 validator V09를 함께 보고한다.
