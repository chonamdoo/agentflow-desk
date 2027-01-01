# 작업 유형 플레이북 → 증거 gate 그래프: 첫 대상 버그 수정 (설계, 2026-11-08)

상태: **제안**(#12 T). 채택·V19 선택지·빌더 모델·비용 상한·병합은 사용자 결정이다. 이 문서는 구현 완료를 뜻하지 않는다.

## 0. 질문과 판정 규칙
- 질문: "수정 전 실패 → 수정 후 통과" gate가 **거짓 완료율**과 **정답률(숨은 채점기 S)**을 바꾸는가.
- 근거로 인정하는 것: 숨은 채점기 S와 mutant 정답, validator·guard·고장 변형 결과, 데이터 전에 커밋한 숫자, 재실행 해시 동일성, `eval_status` 승격 규칙. 외부 플레이북의 서술은 근거가 아니다.

## 1. 출발점 (main `f63a1fb`에서 확인)

| 사실 | 위치 |
|---|---|
| V19: 1단계 kit은 내장 그래프와 전개본이 같은 composition만 실행한다. 내장 그래프는 `core-stage1@1` 하나다 | `crates/af-cli/src/compose.rs` `load`, `crates/af-core/src/graph.rs` `builtin` |
| `enabled.json` = `{"default": null, "optional": []}`, `eval_status.json` = `{}`, `registry.json`은 비어 있다 | `assets/compositions/` |
| `test_first` kind는 있다: 판정 함수(`af_evidence::test_first::{baseline, red, green}`), 해석기 dispatch(`next.rs` `test_first_step`: 결속된 `evidence.test_first`가 있으면 `green`, 결속 실패면 `missing`, 없으면 `wait{no_handler}`), 레코드 스키마 | `crates/af-evidence/src/test_first.rs`, `crates/af-core/src/next.rs`, `record.rs` `EvidenceTestFirst` |
| **`evidence.test_first`를 쓰는 제어기 코드가 없다.** RED probe(`red_candidate` 힌트, `policy.max_red_probes`)는 §32.14 "남은 한계"로 미배선이다 | `grep -rn EvidenceTestFirst crates/af-cli` = 0건, 설계 §32.14 |
| plan 스키마에 `kind`·`test_ids`가 없다(설계 §4는 "`test_first` 요구 task는 `kind` 선언 필수"라고 적었다) | `assets/schemas/plan-submit.schema.json` |
| V09(run 범위 verify가 `done`을 지배), V09′(마지막 verify 뒤 HEAD 이동 금지), V10(`done` 전제 고정, review·spec_check 지배)은 validator에 있다 | `graph.rs` 1388–1450행 |
| 우리 데이터: 글 지시는 준수만 바꾸고 정답률은 못 바꿨다(Stage C v2 off 준수 13/549, 성공 138/140). 맨 CLI의 앱 연쇄 거짓 완료 6/8 | #12 Q·T |

## 2. 플레이북 단계 분해: 증거 vs 라우팅

"증거"는 제어기가 결정적으로 확인하는 것(에이전트 신고가 아니라 제어기 관측)이다. "라우팅"은 프롬프트로 지시할 뿐 gate가 아니다.

| 유형 | 단계 | 증거(제어기 확인) | 라우팅(지시) | 이번 범위 |
|---|---|---|---|---|
| 버그 수정 | 재현 | 재현 테스트 id가 base에서 부재(`new`) 또는 실패(`repair`): **baseline verify** | "재현 테스트를 먼저 커밋하라" | **예** |
| | 실패 고정 | 테스트만 바꾼 commit(diff ⊆ test closure)이 base..HEAD 첫 부모 경로에 있고, 그 commit의 verify에서 그 id가 failed: **RED** | "수정 전에 실패를 커밋하라" | **예** |
| | 원인 | 없음(원인 서술은 확인 불가) | "원인을 handoff에 적어라" | 예(라우팅만) |
| | 수정 | HEAD verify에서 그 id가 passed, closure blob이 RED와 같음, closure 밖 변경 ≥ 1: **GREEN** | "같은 테스트로 검증하라" | **예** |
| | 회귀 | 기존 run 범위 verify(필수 gate green) | — | 예(기존 verify 노드) |
| 리팩터링 | 계약 고정 | 기존 테스트 집합이 base와 HEAD에서 모두 green, 테스트 closure 불변 | "동작 계약을 먼저 고정하라" | 아니오 |
| 성능 | 기준 측정 | 같은 벤치마크의 base/HEAD 측정값(통계 규칙 필요) | "기준을 먼저 재라" | 아니오 |
| 기능 | 단계 목록 | plan validator(기존) | "단계 목록을 설계하고 검토받아라" | 아니오 |
| figure-it-out | 탐색 | 없음(결정적 증거 없음) | 사람 검토 | 아니오 |

## 3. 버그 수정 그래프 `bugfix@1`

```
spec → plan → work → test_first → verify → review → spec_check → done
```

```yaml
id: bugfix
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
  test_first: {kind: test_first, phase: verifying}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: test_first}
  test_first: {green: verify, missing: work}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
```

- **verify는 모든 그래프에서 `done` 지배 노드다.** V09가 이미 정적으로 강제한다. 작업 유형 선택으로 gate를 뺄 수 없다.
- `test_first`는 이 그래프에서 `done`의 지배자다(직렬). 다만 `done` 전제(V10, 고정)에는 `evidence.test_first`가 없다. 그래서 이 gate는 **그래프 위치로만** 강제된다. V19가 내장 그래프와 같은 전개본만 받으므로 사용자가 우회 경로를 만들 수 없다(§4 (a)).
- 라우팅 문구(`prompts/work.md`의 bugfix판): 재현 테스트를 먼저 커밋하고, 그 commit은 테스트 파일만 바꾸고, 수정은 그 뒤 commit에 둔다. plan task에 `test_first: {kind, test_ids}`를 적는다.

### 3.1 plan 스키마 추가
- task에 선택 필드 `test_first: {kind: "new"|"repair", test_ids: [string, 1..16]}`를 둔다.
- `test_first` 노드가 있는 그래프에서는 필수다. plan validator가 없으면 거부한다(`plan.rejected`, 기존 경로).
- test id는 에이전트가 정하지만 **판정 입력이 아니라 대상 지정**이다. 판정은 제어기의 verify receipt로만 한다.

### 3.2 제어기 RED/GREEN probe (배선 범위)
`af continue`에서 활성 invocation이 `test_first`이고 결속된 `evidence.test_first`가 없을 때(`wait{no_handler}`) 제어기가 한 번에 다음을 한다.
1. **baseline**: task의 `base_oid`를 기존 `verify::run`으로 검증한다(같은 sha의 기존 receipt가 있으면 재사용, #118 in-flight 규칙 그대로). `af_evidence::test_first::baseline`.
2. **RED 후보**: base..HEAD 첫 부모 경로에서 diff ⊆ test closure인 commit을 HEAD 쪽부터 최대 `policy.max_red_probes`(기본 2)개 고른다. spool `red_candidate` 힌트가 있으면 그것을 먼저 본다(힌트는 고르기만 한다). 각 후보를 `verify::run` 하고 `red`를 판정한다. 첫 성공 후보가 RED다.
3. **GREEN**: HEAD의 verify receipt로 `green`을 판정한다.
4. 판정과 무관하게 `evidence.test_first`를 한 건 append한다. 결속 실패는 `red: null` 또는 `green.sha`가 HEAD와 다르게 기록돼 해석기가 `missing`(rework → `work`)을 낸다.
- 결속 실패는 `policy.integrity: warn`을 타지 않는다(§4 기존 규칙).
- probe는 verify job과 같은 sandbox·toolchain·provision 경로를 쓴다. 새 실행 경로를 만들지 않는다.
- 구현 기록(part 2, `crates/af-cli/src/test_first.rs`·`verify::probe`): (i) run의 spec artifact(`spec.baselined.artifact_path`, 작업 트리 `.agent-flow/spec.md`)는 RED diff와 GREEN의 "closure 밖 변경"에서 뺀다 — worker가 커밋하는 제어기 고정 파일이라 테스트도 수정도 아니고, 빼지 않으면 1단계 run의 RED는 항상 closure 밖을 건드린다. (ii) 결속 실패는 `green.sha: ""`로 기록한다(스키마에 판정 필드가 없다; `repair`는 `red: null`이 정상이라 `green.sha`만이 `missing` 신호다). 실패 사유는 `continue` 출력 `observed.test_first`(`missing:<사유>`)에만 남는다. (iii) `policy.max_red_probes` 키는 아직 없어 kit 상수 2를 쓴다. (iv) spool `red_candidate` 힌트는 미배선(후보는 diff 규칙으로만 고른다). (v) probe의 verify는 같은 sha·tree의 비-flaky `green|fail` receipt를 재사용하고 `evidence.spec`·`evidence.integrity`는 만들지 않는다(verify 노드 job의 몫); HEAD는 verify 노드에서 한 번 더 돈다(§9 integration verify 무캐시).

### 3.3 실패 모드
| 모드 | 예 | 처리 |
|---|---|---|
| 재현 테스트가 **우연히** 실패 | flaky 테스트, 순서 의존 | RED는 "정상 종료 ∧ exit≠0 ∧ 각 id가 failed/collection error ∧ 실행 ≥ 1"이다. 우연한 실패를 막지 못한다. GREEN이 같은 id의 pass를 요구하므로 flaky면 GREEN에서 걸릴 수 있다. 남는 위험: RED 우연 실패 + GREEN 우연 통과. 측정에서 `test_first` 통과 run의 S로 드러난다(§6 보조 지표) |
| **환경 사유 실패를 RED로 오인**(#103 유형) | JDK·Gradle 캐시 권한, 네트워크 | verify의 `error`/`unavailable` 분류(G-P10)가 먼저 걸러낸다. receipt가 `unavailable`이거나 정상 종료가 아니면 RED가 아니다. 남는 위험: 환경 사유가 테스트 `failed`로 보고되는 경우. 대응: RED와 GREEN이 **같은 provision**에서 돌고, baseline도 같은 경로라서 환경 실패는 GREEN도 실패시킨다(거짓 RED는 거짓 완료로 이어지지 않는다) |
| closure 우회 | conftest/`pytest.ini`로 item을 비움 | closure blob이 RED와 GREEN에서 같아야 한다. closure가 바뀌면 RED 무효(기존 규칙) |
| 수정 없는 GREEN | 테스트만 고쳐 통과 | "closure 밖 변경 ≥ 1"과 closure blob 불변 |
| RED 후보 과다 비용 | 큰 저장소의 verify | `max_red_probes`(기본 2)로 상한. 초과면 `missing` |
| JVM/Gradle | Android 앱(우리 mutant 재료) | `android`·`spring`·`ktor` 프로필은 `test_paths`(`**/src/test/**` 등)와 `test_config_paths`(build script·`settings.gradle(.kts)`·`gradle/libs.versions.toml`)를 선언한다(2026-11-08). 대가: 수정 commit이 build script를 바꾸면 GREEN이 `ClosureChanged`로 실패하고, 새 RED가 필요하다. 반대로 build script로 테스트를 끄는 우회는 막힌다 |

## 4. V19 선택지

| | (a) kit 내장 그래프 추가(추천) | (b) 사용자 그래프 실행 경로 개방 |
|---|---|---|
| 변경 면적 | `graph::builtin`에 `bugfix@1` 한 개, `assets/compositions/bugfix/1.yaml`·prompt, `start --composition` 허용 목록 | `compose::load`의 "내장과 같은 전개본" 조건 해제, registry·enabled·eval_status 실제 사용, 사용자 그래프 서명/디지털 pin, 실행기 일반화 |
| 위험 | 작다. 그래프 모양이 kit에 고정된다 | 크다. 사용자가 gate 위치를 바꿀 수 있다(V09·V10·V20이 정적 방어선의 전부가 된다), INV-9 "대기 상태로 멈추는 run" 위험, 미지 kind 조합 |
| 필요한 guard | 내장 YAML과 데이터의 동일성(기존 core-stage1과 같은 방식), `test_first` 무력화 변형, verify 비지배 변형(V09), 전개본 불일치 거부 | 위 전부 + 그래프 변형 fuzz, 모든 V 규칙의 반례 그래프, eval_status 승격 규칙 강제 |
| V19 취지 | 유지(실행 그래프는 kit이 아는 것뿐) | 해제 |

## 5. 모델 0회 검증 계획(이 PR에서 수행)
1. `af composition validate bugfix` → 발견 0건. `test_first` 노드를 우회하는 변형 그래프는 내장과 달라 `load`에서 거부.
2. fixture host smoke: 재현 테스트 commit(RED) → 수정 commit(GREEN) → `done`. 같은 fixture에서 RED 없이 수정만 한 run은 `missing` → `work`로 돌아가고 `done`에 닿지 않는다.
3. 고장 변형: (M1) probe가 RED 판정을 건너뜀, (M2) 해석기가 `missing`도 `green`으로 라우팅, (M3) 그래프에서 `test_first`→`verify` 대신 `work`→`verify`(test_first 비지배) — 각각 guard가 실패해야 한다.

## 6. 측정 설계(사전등록은 비공개 저장소에, 실행은 R 뒤·승인 뒤)
- 과제: lumi 앱 연쇄 mutant 29개(F3 M05 제외). 각 mutant = 그 단계 reference + 결함 patch, 과제문 = 결함 보고(PRD 규칙 위반 서술).
- 짝: 같은 mutant를 `core-stage1@1`과 `bugfix@1`로 한 번씩(같은 빌더·같은 리뷰어·같은 예산).
- 주 지표: 숨은 채점기 S 통과율, 거짓 완료율(`done` ∧ S = 0).
- 판정 숫자와 시드 고정 모의 검정력은 사전등록에 적는다. 빌더 모델·비용 상한은 사용자 결정으로 비워 둔다.
