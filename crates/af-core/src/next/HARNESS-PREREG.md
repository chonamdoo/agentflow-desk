# 전수 열거 하니스 확장 — 사전등록 (2026-11-15, 구현 전 커밋)

이 문서는 `next/revision_interleavings.rs`의 전수 열거 하니스를 넓히는 작업(작업 1)과 원장 prefix 절단 검사(작업 2)의
**예측과 판정 규칙**을 하니스 코드보다 먼저 고정한다. 결과는 구현·실행 뒤 이 파일 끝의 "결과" 절에만 덧붙이고, 위의
예측·규칙은 고치지 않는다(고쳐야 하면 고친 이유와 함께 "사후 변경" 항목으로 따로 적는다).

기준 코드: main `fa1211a`(#137 병합). 제품 코드(`af-core` `next()`·`recovery`, `af-cli`)·설계 정본·builder render는
바꾸지 않는다. 시험만 더한다. 시험이 제품 결함을 드러내면 고치지 않고 RED로 남겨 보고한다.

## 1. 하니스 (작업 1)

- 위치: `next/revision_interleavings/exhaustive_ext.rs`(`revision_interleavings`의 하위 시험 모듈, `World`를 재사용).
  기존 `every_ordering_…` 시험과 그 고정값 `(160, 834, 154, 60)`은 그대로 두고 따로 돈다.
- 시작 상태: 기존 `World::start()`(두 가지 모두 launch·running) + leader 기준 관측 `leader.observed{report R1}` 1건.
- 사건(각 1회): 기존 `Edit`·`Confirm` 외에
  - `End1`/`End2`: 가지의 첫 worker 종료. 결과를 **변형**으로 고른다(서로 배타): `ok`(exit 0) ·
    `err`(비소비 `provider.error{worker, overloaded, result}` + exit 1) · `fail`(소비 `provider.error{context_limit}` + exit 1).
    기록 순서는 supervisor와 같다: `managed.stopped` → `provider.error`. 취소된 generation은 기존대로 signal 9.
  - `Pub1`/`Pub2`(시나리오 A만): 수거. 규칙은 `collect_branch` 순서를 따른다: 취소 → `task.unknown{cancelled}`,
    현재 작업 아님 → 기록 없음, 확인 rev의 plan 없음 → 보류, `err` → `task.unknown{provider_error}`,
    `fail` → `task.failed{context_limit}`, 그 밖 → `task.published`. 시나리오 B·C는 수거를 제어기(`drive`)가 가능해지는
    즉시 한다.
  - `LeaderEdit`·`LeaderAck`(시나리오 B): leader 편집 관측(`leader.observed{R2}` → `leader_status_drift`)과
    `continue --approve`(`approval.leader_drift_ack{R2}`, drift가 보일 때만).
  - `IntDrift`·`IntRestore`(시나리오 C): 사용자가 int ws를 기록된 head 밖으로 옮김(`evidence.tree{sha: u1}`, active가
    fan_out이고 미이동 merge가 없을 때만) → `int_moved`, 그리고 git 복원(기록된 head의 `evidence.tree`).
  - SPEC commit·통합 단계의 기록/이동 분리(crash 주입)는 기존 시험이 이미 덮으므로 새 시나리오에서는 제어기가 한 번에
    한다(사건이 아님).
- 시나리오:
  - **A (provider × revision)**: `Edit, Confirm, End1∈{ok,err,fail}, End2∈{ok,err}, Pub1, Pub2`.
  - **B (leader drift)**: `Edit, Confirm, End1∈{ok,err}, End2=ok, LeaderEdit, LeaderAck`.
  - **C (int moved)**: `Edit, Confirm, End1∈{ok,err}, End2=ok, IntDrift, IntRestore`.
- 상태 폭발 관리(결정적 축소): 사건 1회씩, 시나리오별 사건 부분집합, crash 분리 사건은 새 시나리오에서 제외, B·C의 수거는
  제어기 몫. 시나리오마다 (순서 수, 상태 수, …)를 고정값으로 단언하고 실행 시간·최대 RSS를 기록한다.
- **SPEC/plan 개정 confirm**: SPEC 개정 confirm(`Confirm`)만 넣는다. plan만의 개정(같은 SPEC rev의 C2)은 이번 범위 밖(한계로 보고).

## 2. 성질

모든 탐색 상태(사건 + 제어기 진행 뒤)에서:

- 기존 유지: INV-4, 취소된 attempt 미채택, 확인 뒤 `run.done` tree의 SPEC rev, launch 상한, INV-9(`resume_closed`면
  Decision을 바꾸는 사건이 있다).
- **P1 (abort-only 표시의 건전성)**: `recovery::of_decision`이 `AbortOnly`이면, 그 상태에서 시작하는 어떤 이후 사건열로도
  `run.done`에 닿지 않는다. 이후 사건열의 알파벳 = 남은 사건 전부(이미 관측된 delta의 `Confirm`, `LeaderAck`,
  `IntRestore`, worker 종료·수거 포함) **단, 새 `Edit`는 뺀다** — 새 요구 변경은 복구 동작이 아니라 새 입력이다(INV-9
  Σ′에 SPEC 편집은 없다; §10.5 반례는 이미 관측된 delta의 confirm과 approve·git 복원만 쓴다). `AbortOnly`인데 그
  알파벳으로 `run.done`에 닿는 경로가 하나라도 있으면 반례(= "전진 가능한데 abort-only 표시")다. 도달 여부는 DFS가
  하위 트리를 이미 전부 도므로 후위 순서로 계산한다(추가 탐색 없음).
  - 참고 집계(실패 아님): 새 `Edit`까지 허용하면 `run.done`에 닿는 `AbortOnly` 상태 수, `ResumeClosed`인데 새 `Edit` 없이
    `run.done`에 못 닿는 상태 수(사유가 하나씩 보이는 설계 §10.5에서 예상되는 경우).
- **P2 (차등)**: active가 fan_out인 모든 상태에서, bound plan의 각 task t에 대해
  `State::provider_closed()`가 `(t, n)`을 내면 `instance(t)`(곧 `instance_work`)는 `Blocked(UnknownUnresolved)`이고,
  역으로 `instance(t)`가 `Blocked(UnknownUnresolved)`이며 t의 최신 예약 attempt n이 `task.unknown{provider_error}`로
  닫혔고(게시·실패 없음) 취소되지 않았으면 `provider_closed()`에 `(t, n)`이 있다. active가 fan_out이 아니면
  `provider_closed()`는 비어 있다.
- **끝 상태**: 사건을 모두 쓴 뒤(worker 종료·수거 포함) run은 `done`이거나, Decision이 `AbortOnly`로 분류된
  `unknown_unresolved`다(이 시나리오들에서 다른 abort-only 원인은 없다).

## 3. 사전등록 예측 (작업 1)

변이는 `recovery::of_decision`에 #137의 옛 override 규칙을 되살린 것이다(실행 뒤 원복):

| 변이 | 출처 | 규칙 | 예측 |
|---|---|---|---|
| M-ac8 | `ac8cba1` | `(unknown_unresolved ∧ managed_unknown_unproven) ∨ provider_closed` → AbortOnly | **실패**(P1): B의 `leader_status_drift`(+관측/확인된 delta)와 C의 `int_moved`(+관측된 delta) |
| M-988 | `9884d43` | `provider_closed ∧ ResumeClosed ∧ exits ⊆ {continue, env, git}` → AbortOnly | **실패**(P1): C의 `int_moved`+관측된 delta(`IntRestore`→`Confirm`→개정이 닫힌 t1을 푼다). B는 `[approve, git]`이라 안 걸린다 |
| M-139 | `13997f5` | `provider_closed ∧ ¬(revision_cap ∧ acks 남음)` → AbortOnly | **실패**(P1): B와 C 모두 |

- 예측 3/3 검출. 현재 코드(`fa1211a`)는 세 시나리오 모두 **통과**.
- 판정 규칙: 변이마다 새 하니스 시험(A·B·C)을 돌려 하나라도 P1 단언으로 실패하면 "검출". 다른 단언(고정 개수 등)만으로
  실패하면 "검출(개수만)"으로 따로 적고 검출로 세지 않는다. 기존 `every_ordering` 결과도 참고로 적는다.
- 참고 예측: 새 `Edit`를 허용하면 `run.done`에 닿는 `AbortOnly` 상태가 A에 1개 이상 있다(닫힌 t1을 바꾸는 새 SPEC 개정이
  푼다 — §10.5가 "푸는 것은 개정뿐"이라 한 그대로이고, 반례로 세지 않는다).

## 4. 작업 2: 원장 prefix 절단

- 시나리오 A의 모든 끝 원장(그리고 B·C의 끝 원장)을 레코드 경계마다 자른다(k = 1..len, crash 직후 상태). 각 prefix에서:
  - 결정성: `fold(prefix).decide()`를 두 번, 그리고 `recovery::of_decision`을 두 번 — 같다. prefix를 한 레코드씩
    `apply`한 상태의 Decision과 `fold(prefix)`의 Decision이 같다.
  - P2와 INV-4가 성립한다.
  - 원장 성질: 같은 `(task, attempt)`에 공급자 보고 worker `provider.error`와 `task.published`가 함께 있지 않다.
- **RED 가드(§10.5 남은 틈)**: supervisor가 `managed.stopped`를 쓴 직후 죽어 `provider.error`·`worker.exited`가 없는
  경우. 이것은 af-cli `collect_branch`의 수거 전제 문제라 af-core 하니스 안에서는 제품 코드로 판정할 수 없다(하니스의 수거
  규칙은 모형이다). 그래서 제품 코드를 직접 치는 e2e로 둔다: `tests/test_fanout_provider_error.py`에 t1 첫 worker가
  handoff를 끝내고 `error("overloaded")`를 출력한 뒤 **exit 0**, t1의 `run-tasks`에 `AF_TEST_KILL_AFTER=managed.stopped`
  (기존 T3 kill seam) → `continue`가 수거. 단언: t1 attempt 1의 `task.published`가 없다.
  - **예측: 현재 코드에서 실패한다**(`task.published`가 생긴다 — 거짓 후보).
  - 표지는 조정 세션에 묻는다(제안: `pytest.mark.xfail(strict=True, reason=…)` — 기본 실행에 포함되고 XFAIL로 보이며,
    틈이 고쳐져 통과하면 XPASS가 실패가 되어 표지 제거를 강제한다. `#[ignore]`·skip은 쓰지 않는다).
  - 모형 쪽 보조(af-core): 하니스 수거 모형에 같은 절단을 넣으면 거짓 후보가 생김을 보이고, "같은 attempt의
    `worker.exited`를 수거 전제로 요구"하는 수정만으로는 그 generation이 af-core에서 `Running`·`unknown_unresolved`
    (`ResumeClosed [continue]`)로 남아 INV-9를 깨는지 확인한다(예측: 깬다 — 수정은 af-core 복구 판정도 함께 바꿔야 한다).
    이 보조는 보고용이며 제품 결함 판정에 쓰지 않는다.

## 6. 사후 변경 v2 — 과제 교체 (2026-11-15, 하니스 결과를 보기 전에 커밋)

조정 세션이 사용자 결정으로 과제를 "더 넓게가 아니라 더 믿을 수 있게"로 바꿨다. 위 1–4절(v1)은 그대로 두고 아래로 넓힌다.
이 커밋 시점에 하니스 코드는 작성 중이었고(하위 에이전트, DFS 판), 나는 그 실행 결과를 하나도 보지 않았다. 명세는
`HARNESS-SPEC.md`(성질 S1–S12와 출처).

### 6.1 탐색: 정규화·해시 상태의 명시적 BFS

- 상태 키 = sha256(정규화 직렬화): 레코드마다 (kind, task, attempt, payload JSON)을 순서대로, 그리고 쓰지 않은 사건 집합·
  worker 결과 표·int 이동 여부. `seq`는 위치와 같아(1..n 조밀) 빼도 정보 손실이 없고, `ts`는 하니스에서 상수, `hash`는
  비어 있다. INV-1(`next()`는 원장만 읽는다)에 따라 키가 같은 두 상태의 미래는 같다 — 이것이 유일한 축소이며 건전하다.
- 그래프(간선 = 사건)를 다 만든 뒤 S8의 도달성(`run.done`까지, A ∪ 환경)을 역방향 고정점으로 계산한다.
- 시나리오: v1의 A·B·C에 **D (연이은 두 개정)**: `Edit, Confirm, End1∈{ok,err}, End2=ok, Edit2, Confirm2`
  (`Edit2` = S2를 바꾸는 두 번째 delta, rev 3; 첫 확인 뒤에만). SPEC 개정 confirm만 있고 plan만의 개정은 여전히 범위 밖.
- 보고: 시나리오별 고유 상태·간선·중복 도달·잎·최대 큐, Decision 변형별(Blocked는 사유별, recovery class별) 도달 표, 도달하지
  못한 Blocked 사유 목록, 실행 시간·최대 RSS.

### 6.2 예측

**(b) #137 override 규칙 3종**: v1 3절 그대로 — 3/3 검출(S8), 현재 코드 통과. D에서도 M-ac8·M-139는 검출될 수 있으나
판정에는 A·B·C만 쓴다.

**(a) 과거 버그 수정 되돌림 변이**. 목록(고정, `git log --no-merges -- next.rs recovery.rs`에서 제목이 수정·리뷰 반영·
차수인 커밋, 시험·문서만 바꾼 커밋은 제외):

| id | 커밋 | 내용 | 영역 | 예측 |
|---|---|---|---|---|
| R-bcc | `bccfc32` | 5차: override 제거, 닫힌 가지를 현재 인스턴스로 | fan-out | 검출(S8 또는 S9) |
| R-139 | `13997f5` | 4차 | fan-out | 적용 불가 가능성 큼(뒤 커밋이 같은 줄), 적용되면 검출 |
| R-988 | `9884d43` | 3차 | fan-out | 같음 |
| R-ac8 | `ac8cba1` | exit_code·abort-only 일치 | fan-out | 같음 |
| R-6e5 | `6e5618e` | api_retry 제외·plan 소속 통일 | fan-out | 부분 검출(plan 소속은 S9가 볼 수 있음, api_retry는 모형에 없음) — 미탐 예측 |
| R-e38 | `e385ccc` | 가지 provider.error 닫기 | fan-out | 적용되면 검출(S7·S9), 컴파일 실패로 적용 불가일 수 있음 |
| R-998 | `9982fd1` | fan-out 새 attempt 연기(INV-4) | fan-out | 검출(S2) |
| R-8bf | `8bf640a` | fan-out 중 확인된 SPEC 개정 | fan-out | 검출(S4·S7) |
| R-028 | `0282280` | 시간 초과 worker의 worker.exited | 단일 managed | 미탐 |
| R-d5b | `d5b7047` | budget 장애 소유자 결속 | 예산 | 미탐/적용 불가 |
| R-a13 | `a13e717` | provider 성공은 같은 attempt | provider 슬롯 | 미탐 |
| R-daa | `daa8bab` | PR 2 리뷰(INV-4/5, slots) | 핵심 | 적용 불가 |
| R-d84 | `d849129` | PR 9 리뷰(관측 fact, CAS) | leader 축 | 적용 불가 예측; 적용되면 B가 검출할 수 있음 |
| R-007 | `007c43d` | PR 13 리뷰 | recorder | 적용 불가 |
| R-af0 | `af01596` | PR 11 리뷰 2 | 그래프 | 적용 불가 |
| R-9ee | `9ee903a` | PR 11 수정 1 | 그래프 | 적용 불가 |
| R-c2c | `c2cd011` | 첫 work 라운드 창 | 라운드 | 미탐 |

- 방법: 그 커밋의 `next.rs`·`recovery.rs` 비시험 hunk를 HEAD에 역적용(전체가 안 되면 hunk마다 `--reject`로 되는 것만,
  하나도 안 되거나 컴파일이 안 되면 "적용 불가"). 새 하니스 시험(A–D와 prefix)만 돌려 하나라도 실패하면 검출. 기존 시험의
  실패는 참고로 적는다.
- 예측 수치: 적용 가능 ≤ 9/17. 적용된 fan-out 영역 변이의 검출률 ≥ 80%, 영역 밖 검출률 ≤ 30%.

**(c) cargo-mutants**: 범위 = `next.rs`의 `State::{provider_closed, instance_work, instance, fan_out_step, int_moved,
instance_spawn, spawnable, deferred_rotations, generation_kept, cancel_due, task_base, running_generation}`,
`LeaderAxes::blocked`, 그리고 `recovery.rs` 전부. 시험 = `cargo test -p af-core --lib`(새 하니스 포함). 예측: 생존(missed)
≤ 35%(timeout·unviable 제외한 caught+missed 중). 하니스 시험만으로 돌린 생존 ≤ 60%. 실행 시간 추정이 6시간을 넘으면
범위·시간 상한을 조정 세션에 먼저 보고하고 부분집합만 돈다.

**(d) RED 가드**: v1 4절 그대로 — supervisor crash e2e는 현재 코드에서 실패(거짓 후보 생성).

**커버리지**: `cargo llvm-cov`(stable은 line·region만, branch는 nightly `-Z coverage-options=branch` 필요 — 가능 여부를
보고). 예측: 새 하니스 시험만으로 `next.rs` line 커버리지 35–60%.

**실제 원장 씨앗**: 이 저장소의 e2e(parallel·fan-out revision·provider 오류 pytest)가 만든 원장과 조정 세션의 3b·M1 원장에
공개 API로 검사 가능한 성질(S1·S2·S3·S10·S11·S12, 그리고 "어느 prefix에서 `AbortOnly`였는데 abort 없이 뒤에 `run.done`"
= S8의 실측 반례)을 돌리는 실행 도구를 넘긴다. 예측: 거짓 경보 0, 실측 S8 반례 0. 원장 원문은 커밋하지 않는다.

### 6.3 사후 변경 (2026-11-15, 씨앗 검사 결과를 보고, 하니스 결과는 보기 전)

- **S8 적용 범위 좁힘**: 이 저장소 e2e 원장 95개에 S8을 그대로 돌리자 43개가 "abort-only였다가 abort 없이 `run.done`"으로
  걸렸다. 40개는 fan-out에서 worker가 **그냥 실행 중**인 prefix다: generation이 launch되고 stop receipt가 아직 없으면
  `managed_unknown_unproven`이 참이고, Decision이 `unknown_unresolved`이면 `of_decision`은 AbortOnly다. 살아 있는
  supervisor의 stop receipt가 오면 풀린다. 이것은 설계가 정한 보수적 분류다(D §7.1a "stop fact가 없거나 quiescent=false인
  세대는 Unknown"; af-core는 supervisor가 살았는지 볼 수 없다). 3개는 `start`가 `bundle.pinned`를 쓰기 전의 prefix다.
  그래서 S8(하니스 P1·씨앗 S8-real 모두)은 **`managed_unknown_unproven`이 거짓이고 `bundle.pinned`가 있는 AbortOnly 상태**에만
  적용한다. 빠진 상태는 따로 센다(실패 아님).
- 이 좁힘이 3절 예측에 미치는 영향: #137 변이 3종의 반례는 `provider_closed`(stop이 증명된 닫힌 가지) 상태다. 다른 가지가
  아직 실행 중인 순서에서는 빠지지만, 다른 가지가 끝난 순서가 열거에 들어 있으므로 예측(3/3 검출)은 바꾸지 않는다.
- 별도 보고 사항(제품 결함 판정 아님): 정상 실행 중인 fan-out run의 `status`가 `recovery: abort_only [abort],
  state: managed_unknown`을 보인다(`af-install` `status.rs` `recovery()`). 사용자가 건강한 run을 abort하도록 오도할 수
  있는 표시다.

### 6.4 사후 변경 (2026-11-15, cargo-mutants 전체 lib 결과를 보고)

cargo-mutants(전체 af-core lib, §6.2 (c) 사전등록 실행) 결과를 본 뒤 하니스에 대조 검사 4개를 더했다. (c)의 사전등록 수치는
더하기 전 실행의 값으로 판정하고(§5.1), 아래 검사를 더한 뒤의 값은 따로 적는다(§5.9). 모든 상태와 모든 prefix에서 돈다.

- **P3** `State::generation_kept(task, alloc)` = 하니스 사본(`World::kept`/`task_base`의 rows 판). 출처 PF §10.3 결정 1(§10.4
  구현 기록). 사본 대조라 두 사본이 함께 틀린 규칙은 통과한다(변이·회귀 고정).
- **P4** `State::cancel_due()` = (확인이 있으면) 최신 확인 전에 할당된 연기 회전. 출처 PF §10.3 결정 2(§10.4). 도달 상태에서
  연기 회전은 모두 최신 확인 전에 할당돼 있어 확인 필터는 시험되지 않는다 — 사실상 "확인이 있으면 cancel_due =
  deferred_rotations(제품)"를 고정한다.
- **P2 category**: `provider_closed()`의 category = 같은 attempt의 첫 `provider_reported` worker `provider.error`, 없으면
  Unknown. 사본 대조. 도달 상태에서 오류는 attempt마다 하나뿐이고 Unknown 대체는 나오지 않는다.
- **S13** Decision이 `unknown_unresolved`가 아닌 Blocked이면 `of_decision` = 그 사유 자신의 class·exits(`classify`). 출처 PF
  §10.5 "class·exits는 언제나 지금 Decision 자신의 것… abort-only는 Decision이 unknown_unresolved일 때만". `classify` 표를
  믿으며, 모형이 닿는 사유(leader_status_drift, int_moved)는 설계 문서의 exits로 따로 고정한다.

## 7. 사전등록 v3 — A′ 구현에 따른 모형 변경 (2026-11-15, 모형을 바꾸기 전에 커밋)

사용자 결정(`docs/design/proposals/managed-stop-order.md`): supervisor 종료 기록 순서를 `provider.error`* → `cost.call` →
`worker.exited` → `managed.stopped`로 바꾼다(A′). 하니스 모형을 다음처럼 바꾼다.

- 모형 supervisor(`XWorld::end`, `stop_clean`)의 순서를 A′로: 오류 → `worker.exited` → `managed.stopped`(모형은
  `cost.call`을 쓰지 않는다).
- supervisor 생존 여부를 상태(와 중복 제거 키)에 넣는다. 죽은 supervisor의 generation에는 이후 어떤 사건도 stop을 쓰지 않는다
  (지금 `implicit()`가 허용하는 "나중의 stop"을 금지).
- 시나리오 E의 crash를 종료 순서의 모든 경계로 넓힌다: 오류 결과(Err: 비소비 1개, Fail: 소비 1개) × crash 지점(종료 기록 0, 1,
  2, 3개를 쓴 뒤 죽음; 3 = stop까지 쓴 뒤 죽음, 이후 다음 `continue`가 수거). 그리고 옛 순서 모형(변이 대조용 스위치).

예측(모형을 바꾸기 전):

1. A′ 모형에서 E의 모든 crash 지점이 S10(오류 worker 미게시)·INV-9·S7을 지킨다. stop 전 crash는 끝 상태가 AbortOnly
   `unknown_unresolved`(stop 미증명), stop 뒤 crash는 Err → `task.unknown{provider_error}`, Fail → `task.failed{context_limit}`.
   `scenario_e_supervisor_crash_known_gap`(should_panic)은 통과 시험으로 바뀐다.
2. `needs_exited` 수거기도 A′ 모형에서 통과한다(stop이 있으면 `worker.exited`도 있으므로 두 수거기가 같다).
   `scenario_e_collect_requires_worker_exited`(should_panic)도 통과 시험으로 바뀐다.
3. 옛 순서 스위치를 켠 모형(= af-cli 순서 되돌림의 모형판 변이)은 stop 뒤 crash에서 S10으로 실패한다(지금 E와 같은 반례).
4. A–D의 상태 수·간선·잎·class 집계(`PIN_A`–`PIN_D`)와 prefix 수는 바뀌지 않는다(사건 구조는 같고 한 사건 안의 레코드 순서만
   바뀐다). 바뀌면 원인을 적는다. E 새 공간의 상태 수는 수치로 예측하지 않는다(처음 실행 값으로 고정).
5. af-cli e2e: 새 seam 시험(KILL_AFTER=provider.error·worker.exited, KILL_BEFORE=managed.stopped, KILL_AFTER=managed.stopped,
   단일 경로 포함)은 현재 코드에서 RED, A′ 구현 뒤 GREEN. af-cli 순서를 옛 순서로 되돌린 수동 변이에서 다시 RED.

### 7.1 결과 (모형 변경 뒤)

| 예측 | 결과 |
|---|---|
| 1. E 모든 crash 지점이 S10·INV-9·S7을 지킨다 | 성립. E(A′): 상태 192, 간선 199, 중복 8, 잎 74(`PIN_E`). 끝 상태 `done` 36, AbortOnly `unknown_unresolved` 38. resume_closed 0. unproven stop AbortOnly 83(죽은 supervisor의 stop 전 crash 포함). `scenario_e_every_supervisor_crash_point_is_safe` 통과 |
| 2. `needs_exited` 수거기도 통과 | 성립. 같은 walk·같은 수(`PIN_E`). 두 수거기가 A′에서 일치 |
| 3. 옛 순서 스위치는 stop 뒤 crash에서 S10 실패 | 성립. `[End1(CrashErr(1))]`(옛 순서에서 stop만 쓰고 죽음)에서 "worker hit a provider error … yet its generation is task.published"(`scenario_e_old_order_is_caught`, should_panic) |
| 4. A–D 고정값·prefix 수 불변 | 성립. `PIN_A`–`PIN_D`, `*_PREFIXES`, 부가 고정값 모두 그대로. `PIN_E_CLEAN` 그대로 |

- E prefix 절단(`scenario_e_prefixes`): 2236 prefix(`PIN_E_PREFIXES`), 새 순서의 모든 레코드 경계(오류+`worker.exited`만 있고 stop 없는
  prefix 포함)에서 prefix 검사 통과.
- 모형에서 죽은 supervisor의 generation은 이후 stop을 받지 않는다(`dead`가 상태 키에 들어간다). 그래서 crash 뒤의 세계에서 수거·
  `continue`·다른 가지 진행을 사건으로 하는 BFS가 끝까지 돈다(절단된 세계에서의 복구 탐색).
- 예측 5(e2e): 성립. 새 seam 시험 9개(fan-out 7: KILL_AFTER=provider.error 두 오류 사이, KILL_AFTER=worker.exited W1·W2,
  KILL_BEFORE=managed.stopped W1·W2, KILL_AFTER=managed.stopped W1·W2; 단일 경로 2)는 A′ 전 코드에서 9/9 RED, A′ 뒤 9/9 GREEN,
  af-cli를 A′ 전 순서로 되돌린 수동 변이에서 다시 9/9 RED. 긍정 단언: W1은 `task.unknown{provider_error}`로, W2는
  `task.failed{context_limit}`과 attempt 2 예약으로 닫히고, 어느 경우도 게시 없음. 단일 경로는 기록 추가·`managed.applied` 없이
  `continue`가 `unknown_unresolved`로 실패.
- 기존 RED 가드(`…_known_gap`, xfail strict)와 `KnownGapFalseCandidate`는 제거했다(위 KILL_AFTER=managed.stopped W1 시험이 같은
  seam을 긍정 단언으로 대신한다). 원문은 `e73d505`의 `tests/test_fanout_provider_error.py`에 있다. 재현 원장은 구 순서의 증거로
  남긴다(fixture README).

## 8. 사전등록 v4 — host 변경 사건 (2026-11-15, 모형을 바꾸기 전에 커밋)

사용자 결정(`docs/design/proposals/managed-host-change-stall.md`): F5′ + F3을 구현한다. 하니스 모형에 다음을 더한다.

- 새 시나리오 H(fan-out, t1·t2): t1의 supervisor가 stop receipt까지 쓰고 수거 전에 죽는 crash 변형(결과: 깨끗한 exit 0, 비소비
  오류, 소비 오류, signal, timeout+signal, crash; 각각 A′ 순서로 stop receipt까지 기록)과, 그 뒤의 환경 사건 `HostBoot`(boot
  epoch 변경)·`HostNs`(같은 boot의 PID namespace 변경, 영구). t2는 정상(Ok).
- 수거기 모형 두 판: (a) **지금 동작** — host 변경 뒤에는 기록 없이 거부, (b) **F5′** — boot 변경이면 원장 판정 순서(timeout >
  signal > 공급자 보고 오류(첫 소비 범주 / 비소비만이면 `task.unknown{provider_error}`) > crash > `task.failed{unknown}`)로 닫고,
  namespace만 다르면 기록 없이 거부.
- `max_attempts` 여유가 있으면 `task.failed` 뒤 새 attempt, 없으면 `attempt_cap`.

예측(모형을 바꾸기 전):

1. (a) 지금 동작 모형: `HostBoot` 뒤 stop·미수거 t1에서 INV-9 위반("a resume_closed state no event moves"). 첫 반례 순서는 깨끗한
   exit 0 변형 + `HostBoot`. (should_panic으로 고정)
2. (b) F5′ 모형 + `HostBoot`: 모든 변형이 S10·INV-9·S7을 지킨다. 끝 상태는 `done`(재배정된 attempt가 통과) 또는 AbortOnly
   `blocked`(비소비 오류 → `unknown_unresolved`, 또는 `attempt_cap`). 각 변형의 닫힘 기록은 정확히 하나다.
3. (b) F5′ 모형 + `HostNs`(영구): INV-9 위반이 **남는다**(부분 해결의 확인; F2′ + F7은 다음 항목). should_panic으로 고정한다.
4. A–E의 고정값(`PIN_A`–`PIN_E`, prefix 수, `PIN_E_CLEAN`)은 바뀌지 않는다(새 사건은 H에만 연다).
5. e2e(af-cli): RED 시험(`tests/test_host_change_stall.py`)은 현재 main에서 RED이고 구현 뒤 GREEN이다. af-cli를 "boot 변경이면
   기록 없이 거부"로 되돌린 수동 변이에서 다시 RED.


### 8.1 결과 (모형 변경 뒤)

| 예측 | 결과 |
|---|---|
| 1. 지금 동작 모형은 `HostBoot` 뒤 INV-9 위반 | 성립. 첫 반례 순서는 `[End1(CrashOk), End2(Ok), HostBoot]`(예측은 t2 종료 전 순서였다 — t2가 아직 돌면 그 암묵적 stop이 Decision을 움직여 INV-9가 성립하므로, 위반은 t2가 끝난 뒤에 나온다). `scenario_h_current_collector_stalls_after_a_boot_change`(should_panic) |
| 2. F5′ 모형 + `HostBoot`는 S10·INV-9·S7을 지키고 닫힘은 1회 | 성립. `PIN_H` = (114, 113, 49, 7, 35, 0, 5). 잎 49: `done` 42, AbortOnly `unknown_unresolved` 7(비소비 오류 변형 → `task.unknown{provider_error}`). `attempt_cap` 끝은 0(`max_attempts` 2에서 실패 하나 뒤의 attempt 2가 늘 통과하므로 도달하지 않음 — 이 경우는 e2e로 본다). 닫힘 기록: 모든 시나리오에서 (task, attempt)마다 최대 1개, H의 잎에서는 stop 된 generation마다 정확히 1개이고 변형의 기대 닫힘(ground truth)과 일치 |
| 3. F5′ + `HostNs`(영구)는 INV-9 위반 잔존 | 성립. `[End1(CrashOk), End2(Ok), HostNs]`(should_panic). 부분 해결의 확인 |
| 4. A–E 고정값 불변 | 성립(`PIN_A`–`PIN_E`, `PIN_E_CLEAN`, 모든 prefix 수, 부가 고정값) |

- H prefix 절단: 1414(`PIN_H_PREFIXES`; 처음 1492, 검토 뒤 살아 있는 supervisor의 generation을 stale로 보지 않고 `HostBoot`가 stop
  전 supervisor를 죽이게 고쳐 1414. `PIN_H`와 should_panic 순서는 그대로).
- 판정 순서 변이: 공급자 오류를 signal보다 먼저 보는 모형 스위치에서 "t1/1 was closed task.unknown{ProviderError}, its ground truth
  says task.failed{Signal}"로 실패(`scenario_h_f5_order_matters`, should_panic). S10만으로는 이 순서를 볼 수 없고, 닫힘 기록의
  ground truth 검사가 잡는다(t1 변형에 signal + 비소비 오류 `CrashSigErr`를 더했다).
- 모형 변경: 수거기 모형의 판정을 timeout > signal > 공급자 오류 > crash > 게시로 맞췄다(예전 모형은 signal을 crash로 다뤘다;
  A–E에는 영향 없음). 상태 키에 host 상태와 stale(host 사건 전에 launch된 generation) 집합을 넣었다(A–E에서는 상수).
- **결과 정정 (Codex 검토, 모형 결함 수정 후 재산출)**: 처음 판의 H 모형은 `HostBoot`가 stop 전 supervisor를 죽인 뒤에도 그
  generation의 종료 사건(`End2` 등)을 막지 않았다. 그래서 `[End1(CrashOk), HostBoot, End2(Ok)]`처럼 죽은 supervisor가 뒤늦게 stop
  receipt를 쓰고 게시되는, 실제로는 불가능한 경로가 열거에 섞였다. 죽은 generation의 종료 사건을 금지하고, "죽은 supervisor의
  generation에 죽은 뒤 stop receipt가 생기지 않는다"를 독립 검사로 더했다(`scenario_h_a_dead_supervisor_never_writes_a_stop_receipt`,
  그 금지를 끈 스위치에서 should_panic). 위 표의 예측 판정(1–4)은 그대로 성립한다. 값만 바뀐다.

  | | 수정 전 | 수정 후 |
  |---|---|---|
  | `PIN_H` | (114, 113, 49, 7, 35, 0, 5) | (93, 92, 42, 5, 28, 0, 4) |
  | `PIN_H_PREFIXES` | 1414 | 1049 |
  | 잎(끝 상태) | 49 = `done` 42 + AbortOnly 7 | 42 = `done` 30 + AbortOnly 12 |

  should_panic 세 개(지금 동작의 boot 정지, namespace 정지, 판정 순서 변이)의 순서·문구는 그대로다.
- 예측 5(e2e): 성립. `tests/test_host_change_stall.py` 59개 — 현재 main에서 36 RED·23 guard, F5′+F3 구현 뒤 59/59 GREEN. 수동
  변이: boot 변경에서 기록 없이 거부(지금 동작)로 되돌리면 33개 RED(나머지는 guard와 F3 반환 계약만 필요한 시험), 판정 순서를
  공급자 오류 먼저로 바꾸면 4개 RED(`signal_beats_error`, `signal_beats_consuming_error`, `timeout_beats_error`,
  `test_fanout_provider_error::test_a_signal_the_controller_sees_outranks_a_provider_error`).

## 5. 결과 (2026-11-15)

하니스 코드는 `revision_interleavings/exhaustive_ext.rs`, 씨앗 도구는 `crates/af-cli/examples/harness_seeds.rs` +
`tools/harness/seed-check.sh`, RED 가드는 `tests/test_fanout_provider_error.py`, 재현 원장은
`tests/fixtures/harness/known_gap_supervisor_crash.ledger.jsonl`(+ `README.md`)이다. 제품 코드는 바꾸지 않았다. (이 절은 당시
기록이다. 그 뒤 A′ 구현으로 RED 가드는 긍정 단언 시험으로 바뀌고 제품 코드가 바뀌었다 — §7·§7.1 참조.)

### 5.1 사전등록 대 결과

| 항목 | 예측 | 결과 | 판정 |
|---|---|---|---|
| (b) #137 override 3종 | 3/3 검출, 현재 코드 통과 | 3/3 검출(모두 P1=S8). M-ac8: B·C, M-988: C만(`[Edit, End1(Err), End2(Ok), IntDrift]`), M-139: B·C. 현재 코드 통과 | 적중 |
| (a) 적용 가능 수 | ≤ 9/17 | 6/17 (bccfc32, d5b7047, a13e717, 007c43d, af01596, c2cd011). 4개 hunk 적용 실패, 6개 빌드 실패(ac8cba1·e385ccc·9982fd1·8bf640a·daa8bab·9ee903a — 부분 역적용이 뒤 코드와 안 맞음), 0282280은 제품 hunk 없음 | 적중 |
| (a) fan-out 영역 검출률 | ≥ 80% | 1/1 (R-bcc: P1 2건 + P2 5건, 9개 시험 실패) | 적중(표본 1) |
| (a) 영역 밖 검출률 | ≤ 30% | 0/5 | 적중 |
| (c) cargo-mutants 생존(전체 af-core lib) | ≤ 35% | 54/175 = 30.9% (caught 121, missed 54, unviable 15, timeout 0; 190개, 80분, -j 2) | 적중 |
| (c) 하니스 시험만 생존 | ≤ 60% | 80/175 = 45.7% (caught 95, missed 80, unviable 15; 2시간, `exhaustive_ext` 필터) | 적중 |
| (d) RED 가드(당시, §7.1 참조) | 현재 코드에서 실패 | 실패 확인(거짓 후보: t1 attempt 1이 `task.published`→`task.evidenced`→`integration.merged`). `xfail(strict=True, raises=KnownGapFalseCandidate)`로 표지 | 적중 |
| 커버리지(line, 새 하니스만) | 35–60% | next.rs 제품 줄(`#[cfg(test)]` 앞) 1667/2749 = 60.6% | 경계 바로 위(빗나감, +0.6pp) |
| 씨앗 거짓 경보(사전등록 기준 S8) | 0 | 95개 원장 중 43개가 S8-real에 걸렸다(40개 실행 중 worker의 unproven stop prefix, 3개 `bundle.pinned` 전 prefix) | 빗나감 |
| 씨앗 거짓 경보(§6.3 사후 좁힘 기준) | — | 95개, 위반 0 | 판정 아님(결과를 본 뒤 고친 기준) |
| 씨앗 실측 S8 반례 | 0 | 좁힌 기준에서 0. 사전등록 기준의 43건은 반례가 아니라 설계상 보수적 Unknown(§6.3) | 사전등록 기준으로는 판정 불가, 좁힌 기준 0 |
| 보조 예측(조정 세션): `worker.exited` 요구만으로는 INV-9가 깨진다 | — | 확인: `needs_exited` 수거 모형에서 `[End1(ErrCrash), End2(Ok)]` 끝 상태가 `ResumeClosed[continue]`이고 어떤 사건도 움직이지 않는다(INV-9 위반, `scenario_e_collect_requires_worker_exited`) | 확인 |

### 5.2 탐색 규모(BFS)

| 시나리오 | 상태 | 간선 | 중복 | 잎 | 최대 큐 | AbortOnly 전체 | 그중 S8 대상 | 그중 unproven stop(제외) | ResumeClosed | prefix |
|---|---|---|---|---|---|---|---|---|---|---|
| A provider 오류 + 개정 | 1082 | 1081 | 0 | 426 | 414 | 317 | 255 | 62 | 181 | 11494 |
| B leader 편집 + approve | 791 | 790 | 0 | 302 | 273 | 125 | 14 | 111 | 204 | 12707 |
| C int 이동 + 복원 | 791 | 790 | 0 | 302 | 273 | 125 | 14 | 111 | 204 | 12631 |
| D 연이은 두 개정 | 108 | 107 | 0 | 42 | 32 | 28 | 2 | 26 | 0 | 1898 |
| E supervisor crash(무crash 대조) | 52 | 51 | 0 | 20 | — | — | 2 | — | 0 | — |

시간·메모리(사후 검사 포함 최종 코드, `CARGO_PROFILE_TEST_OPT_LEVEL=2`, 시험 하나씩, 단일 스레드): A 7.6 s / 43 MiB, A prefix
25.5 s / 45 MiB, B 5.7 s / 40 MiB, B prefix 23.5 s / 43 MiB, C 5.5 s / 39 MiB, C prefix 24.4 s / 43 MiB, D 0.8 s / 10 MiB,
D prefix 3.4 s / 10 MiB(최대 RSS). `next::revision_interleavings` 27개 전체는 -j 2·2스레드에서 약 60 s(사후 검사 전 45 s).
**CI 기본 프로필**(opt-level 0, `cargo test -p af-core --lib -j 2 next::revision_interleavings -- --test-threads 2`, S1(b) 모든
prefix 판 `82755a8`): 27개 354.6 s, 최대 RSS 120 MiB. CI 시간 근거는 이 값이다(위의 opt-level 2 값이 아니다).

중복 도달이 0이다. 사건 집합이 상태 키에 들어 있고 같은 사건 두 개가 원장에 남기는 레코드 순서가 다르면 키가 다르므로, 이
모형의 상태 그래프는 나무다. 해시 상태 BFS의 축소 효과는 없었다(건전성은 그대로, 비용은 순서 열거와 같다).

### 5.3 Decision 도달 표(사건 뒤 정지 상태)

| Decision | A | B | C | D |
|---|---|---|---|---|
| `done` | 210 | 302 | 302 | 42 |
| `wait` | 374 | 160 | 160 | 38 |
| `blocked:unknown_unresolved` | 498 | 125 | 125 | 28 |
| `blocked:leader_status_drift` | — | 204 | — | — |
| `blocked:int_moved` | — | — | 204 | — |
| 끝 상태 = `done` | 210 | 302 | 302 | 42 |
| 끝 상태 = AbortOnly `unknown_unresolved` | 216 | 0 | 0 | 0 |

- 도달하지 못한 Blocked 사유: 34개 중 31–33개(시나리오마다 다름): budget, budget_unknown, timeout, schema_ahead,
  bundle_invalid, io, ledger_corrupt(사건 뒤 상태에서; prefix 절단에서는 S11이 따로 본다), drift_unmeasured, review_cap,
  review_unavailable, plan_revs_exhausted, gate_unavailable, leader_head_drift, repo_metadata_tampered, hook_integrity,
  claim_missing, cross_repo_scope, attempt_cap, rework_cap, graph_fuel, graph_declared, approval_unavailable, done_unmet,
  verify_invalid, revision_cap, render_overflow, provider_unavailable, schema_error_cap, decision_cap, exec_unavailable,
  ci_repair_cap (+ 해당 시나리오가 만들지 않는 leader_status_drift·int_moved).
- `spawn`·`advance`·`verify`·`merge` 같은 진행 Decision은 사건 사이의 `continue` 구동 안에서 지나가므로 이 표(사건 뒤 정지
  상태)에 없다. 그 상태들은 prefix 절단 검사(S1·S2·S9·S10·S12)로만 덮인다.

### 5.4 S8·INV-9 세부(STRICT_INV9 = false의 완화 2개)

이 절의 INV-9 결과는 아래 두 완화를 허용한 상태의 것이다. S6(INV-9)을 문자 그대로 만족한다는 증거로 쓰지 않는다 — 문자 그대로는 A에서 95건(91 + 4)이 위반이다.


- A에서 AbortOnly는 317개, 그중 S8 대상(stop 증명·pinned) 255개에서 반례 0, unproven stop으로 제외된 62개 중 38개가 뒤에 `done`에 닿는다. (`abort_only` 보고값은 이미 제외 뒤의 수다 — 처음 판에서 255 − 62로 잘못 셌다.) B·C: AbortOnly 14 전부 새 SPEC 편집으로만
  풀린다(`released_by_new_edit` 14, A 밖이므로 반례 아님). unproven stop AbortOnly(적용 제외) B·C 111개 중 107개가 뒤에
  `done`에 닿는다 — §6.3의 "실행 중 worker = abort-only 표시"와 같은 현상.
- **완화 1 `inv9_resume_to_abort_by_collection`(A 91)**: `ResumeClosed` 상태인데 움직이는 사건이 수거(환경 사건) 하나뿐이고, 그
  수거가 Decision(`unknown_unresolved`)은 그대로 둔 채 recovery class만 AbortOnly로 바꾸는 경우. INV-9를 "Decision이
  바뀐다"로 엄격히 읽으면 91건 위반이다. 수거는 언젠가 반드시 오는 환경 사건이고 그 뒤 표시는 S8을 지키므로 완화해서 셌다. 첫
  예의 경로는 `[End1(Ok), End2(Ok)]`(하니스가 기록한 그대로, 해석은 따로 확인하지 않았다).
- **완화 2 `inv9_collection_progress`(A 4)**: 수거가 Decision 대신 해결된 generation 수만 늘리는 전진. 같은 이유로 셌다.
- 이 두 완화를 끄면(`STRICT_INV9 = true`) A가 실패한다. 설계 판단(제품 결함인지)은 사용자 몫으로 남긴다.

### 5.5 생존 변이 분류(전체 af-core lib, 54개)

| 묶음 | 수 | 변이(줄) | 분류 | 근거 |
|---|---|---|---|---|
| `generation_kept` | 12 | 2701 ×3(본문 None/Some(true)/Some(false)), 2702 ×3, 2703, 2708, 2715, 2718 ×3 | 미탐 | 소비자는 af-cli(`managed.rs:418,446`)뿐이고 af-core 하니스는 같은 규칙을 `World::kept`로 따로 구현해 쓰며 제품 함수와 대조하지 않았다 → 사후 P3(§6.4) |
| `cancel_due` | 11 | 2728 ×5(본문), 2737 ×3, 2738 ×2, 2739 | 미탐 | 소비자는 af-cli(`lifecycle.rs:1423`); 하니스 `cancel_replaced`가 따로 구현 → 사후 P4(§6.4) |
| `task_base` | 3 | 2684 guard→true, 2685 `&&`→`\|\|`, 2685 `>`→`>=` | 미탐(모형 밖) | `cause ≠ revision`인 plan rev(plan만의 개정·rework)와 같은 SPEC rev에 묶인 revision plan이 모형에 없다. 2685 `>=`는 동치일 수 있으나 증명하지 않았다 |
| `running_generation`·`instance_work` | 2 | 2636 guard `s.quiescent`→true, 3106 `ManagedStopped` arm 삭제 | 미탐(모형 밖) | 모형의 stop receipt는 늘 `quiescent: true`(`exhaustive_ext.rs` `XWorld::end`·`stop_clean`이 쓰는 `managed.stopped`). quiescent=false stop을 모형에 넣으면 잡힐 것 |
| `int_moved` | 8 | 2850 ×3, 2851 ×5 | 미탐(모형 밖) | `integrating` 예외(관측 뒤 merge, 아직 이동 안 된 merge)는 merge와 그 관측 사이에 int 이동이 끼어야 닿는다. 모형에서 merge와 관측은 한 `continue` 구동 안에서 일어난다 |
| `instance` fuel | 1 | 2943 `>`→`>=` | 미탐(모형 밖) | graph_fuel 경계에 닿지 않는다(도달 표) |
| 같은 seq 비교 | 3 | 2940 `>`→`>=`, 2997 `<`→`<=`, 3628 `>`→`>=` | 동치 | 비교하는 두 seq는 서로 다른 레코드(`node.entered` 대 `plan.validated`/`task.evidenced`)의 seq라 같을 수 없다 |
| `instance_spawn` | 4 | 3486 `UnknownUnresolved` arm 삭제, 3491 `\|\|`→`&&`, 3491 `==`→`!=`, 3500 `Inst::Blocked` arm 삭제 | 3491 ×2 동치, 3486 동치 추정, 3500 미탐(모형 밖) | 3491: 그 guard는 뒤 루프(`t == task`가 없으면 None)와 앞 `decide()` match(int_moved면 None)가 이미 막는 중복 조건. 3486: `unknown_unresolved` Decision이면 어느 가지가 Blocked여서 뒤 루프가 None을 낸다(추론, 증명 안 함). 3500: "한 가지는 막혔고 다른 가지가 launch를 기다리는" 상태가 모형에 없다(두 가지가 함께 launch되고, 개정은 닫힌 가지 자신에게 새 instance를 준다) |
| `provider_closed` category | 2 | 3677 guard→false, 3677 `==`→`!=` | 미탐 | P2가 (task, attempt)만 대조하고 category는 보지 않았다 → 사후 P2 확장(§6.4) |
| `managed_unknown_unproven` 선형 경로 | 7 | 165 `==`→`!=`, 196 ×2, 217, 223 ×3 | 미탐(영역 밖) | 165: fan-out 그래프에서는 `any(kind != FanOut)`도 참이라 동치, 선형 그래프에서만 다르다. 나머지는 선형(단일 managed) 분기다. 하니스는 fan-out만 돌고 기존 lib 시험도 이 분기를 가르지 못한다 |
| `of_decision` | 1 | 241 `&&`→`\|\|`(`acks_left`) | 미탐(모형 밖) | `revision_cap`에서만 쓰이는 값이다(`classify`). 모형은 revision_cap에 닿지 않고, lib 시험은 ack가 남은 경우만 본다. (분류할 때 처음에는 237행 `managed_unknown` 조건으로 잘못 읽었다 — 237행 변이 2개는 처음부터 잡혔다) |

합: 동치 5(+추정 1), 모형·영역 밖 미탐 23, 하니스 대조 부재 미탐 25.

### 5.6 커버리지

| 시험 집합 | next.rs 제품 줄 | 비고 |
|---|---|---|
| 새 하니스만(`exhaustive_ext`) | 1667/2749 = 60.6% | |
| af-core lib에서 새 하니스 뺌 | 1939/2749 = 70.5% | |
| af-core lib 전부 | 1951/2749 = 71.0% | 새 하니스가 더한 줄은 12줄(+0.5pp) |
| recovery.rs(lib 전부 / 새 하니스만) | 99.0% / 35.1% | |

(stable `cargo llvm-cov` 0.9.1, 사후 검사 전 코드 `38dc041`.)

branch 커버리지(nightly `cargo +nightly llvm-cov --branch`, cargo 1.102.0-nightly 2026-11-11; nightly 계측의 줄 수는 stable과
다르다):

| 시험 집합 | next.rs 제품 branch | next.rs 제품 줄(nightly) | recovery.rs branch |
|---|---|---|---|
| 새 하니스만 | 347/798 = 43.5% | 1627/2613 = 62.3% | 25/60 = 41.7% |
| lib에서 새 하니스 뺌 | 416/798 = 52.1% | 1840/2613 = 70.4% | 34/60 = 56.7% |
| lib 전부 | 437/798 = 54.8% | 1884/2613 = 72.1% | 34/60 = 56.7% |

새 하니스가 더한 것: branch 21개(+2.7pp), 줄 44개(+1.7pp). 이 줄·branch 수치는 사후 검사를 넣은 최종 코드의 것이다.

line 커버리지로는 새 하니스가 거의 아무것도 더하지 않는다. 하니스의 값은 줄이 아니라 순서·조합에 있다(#137 3종은 기존
단위 시험 하나도 잡지만, R-bcc의 P2 5건과 M-988의 경로 `[Edit, End1(Err), End2(Ok), IntDrift]`는 열거가 찾았다).

### 5.7 발견한 반례와 재현

1. **supervisor crash 뒤 거짓 후보(§10.5 남은 틈, 알려진 틈의 실측)** — 2026-11-15 A′로 해결(§7.1; 아래 시험 이름은 당시의 것). 모형: `scenario_e_supervisor_crash_known_gap`
   (should_panic, 순서 `[End1(ErrCrash)]`, S10 "generation is task.published"). e2e: `tests/test_fanout_provider_error.py::
   test_a_supervisor_that_dies_after_the_stop_receipt_leaves_no_false_candidate_known_gap`(xfail strict). 재현 원장:
   `tests/fixtures/harness/known_gap_supervisor_crash.ledger.jsonl` — t1: seq 35 `managed.stopped`(quiescent, exit 0), 36
   `managed.collected`, 37 `task.published`, 41 `task.evidenced`, 50 `integration.merged`; 같은 attempt에 `provider.error`·
   `worker.exited` 없음. 절차는 fixture README. 씨앗 도구는 이 원장을 깨끗하다고 본다(오류가 원장에 없으니 원장만으로는 볼
   수 없다) — 이 틈은 원장 수준 검사의 한계 밖이다.
2. **보조 예측 확인**: 수거에 `worker.exited`만 요구하면(모형 `needs_exited`) 같은 crash에서 t1이 수거되지 않고, af-core는
   `ResumeClosed[continue]`를 보이지만 `continue`가 아무것도 바꾸지 못한다(INV-9 위반, `[End1(ErrCrash), End2(Ok)]`). 고치려면
   수거 규칙과 함께 recovery 판정(이 상태를 Unknown/AbortOnly로)도 바꿔야 한다.
3. 제품 결함 판정이 아닌 표시 관찰 2개: (a) 정상 실행 중 fan-out의 `status`가 `abort_only/managed_unknown`(§6.3), (b) 수거
   전 오류 worker는 `ResumeClosed[continue]`, 수거 뒤 AbortOnly(5.4 완화 1).

### 5.8 한계

- 상태 그래프가 나무라 중복 제거가 0이다. 규모가 커지면 순서 열거와 같은 비용이다.
- 도달 표는 사건 뒤 정지 상태만 센다. 진행 Decision은 prefix 검사로만 덮인다.
- 모형 밖: quiescent=false stop, plan만의 개정, rework, review request-changes, verify red, 통합 충돌, merge 중 int 이동,
  fuel·cap 경계, 선형 그래프, orchestrate. 34개 Blocked 사유 중 31–33개에 닿지 않는다. 생존 변이 23개가 이 밖에서 나왔다(§5.5 합계).
- S1(a) "두 번 같다"는 순수 함수라 자명하게 참이다. (b)(c)(d)가 실질이다.
- 원장 수준 씨앗 검사는 원장에 기록되지 않은 사실(supervisor가 죽기 전에 본 오류)을 볼 수 없다.
- (a) 되돌림 변이는 표본이 작다(적용 6, fan-out 1).
- S1(b)(증분 apply 대 새 fold)는 처음 판에서 4번째 prefix마다와 간선 끝에서만 돌았다(명세는 모든 prefix). `82755a8`부터
  모든 prefix에서 돈다(opt-level 2 시험 시간 58 s → 61–63 s). 그 앞의 수치(§5.1–5.9)는 표본 판으로 잰 것이다.
- 씨앗 도구는 1500레코드가 넘는 원장에서 prefix를 표본으로 고른다(10의 배수 + 마지막 50개). 원장 줄마다
  `prefixes_sampled`, totals에 `ledgers_prefixes_sampled`로 보인다. 이 저장소의 e2e 원장 95개는 모두 1500 이하(표본 0).
- 씨앗 도구의 자체 시험(`cargo test -p af-cli --example harness_seeds`)은 `cargo test --workspace`에 들어가지 않는다. 따로
  돌린다.
- 씨앗 도구에 `ledger.jsonl`이 아닌 파일을 직접 주면 run id는 `--run-id`, 없으면 첫 레코드의 `run`이다. 그래서 그 경우 "다른
  run의 원장"은 손상으로 잡지 않는다(디렉터리 안의 `ledger.jsonl`은 여전히 디렉터리 이름과 결속한다).
- RED 가드(known-gap e2e)는 거짓 게시가 없으면 후속 응답을 보지 않는다. 그래서 `continue`·`--collect`가 고장 나 아무것도
  수거하지 않아도 XPASS(strict 실패, "틈이 고쳐짐"으로 읽힘)가 된다. 실패 신호는 남지만 이름이 오도할 수 있다. 특정 닫기
  방식(`task.unknown` 등)을 요구하면 제품 수정 방향을 시험이 정하게 되므로 넣지 않았다. XPASS가 나면 attempt 1이 어떻게
  닫혔는지 원장으로 확인한다.
- RED 가드가 쓰는 공용 준비 도우미(`setup`, `start_helpers.ok_start`, `test_parallel.to_spawn`)에는 실패 시 CLI 출력을
  싣는 bare `assert`가 남아 있다(이번 변경 전부터, 다른 시험과 공용). 이 출력은 fixture run의 CLI 보고이고 seam 앞이다.
- 씨앗 도구의 레코드 귀속(task·attempt)은 제품과 "정확히 같다"가 아니다. 제품 안에서도 곳마다 다르다(task별 예약 조회와
  `published()`는 envelope task + payload attempt, `instance_work`·`provider_closed`의 `mine()`은 envelope task + envelope attempt, `running_generation`·`stopped_quiescent`는
  envelope task + payload attempt, `instance_work`의 `attempt.cancelled`는 payload task + payload attempt).
  도구의 귀속은 envelope와 payload가 같은 입력에서 이들 모두와 동등하다. 다르거나 envelope가 payload의 값을 빠뜨린 원장은
  `inconsistent`로 판정하지 않고 거부한다(rc 2). 그래서 core reader는 받지만 이 도구는 거부하는 원장이 있다(의도된 분류).
- `HARNESS_DEBUG` 출력(레코드 kind 등)은 디버그 전용이다. 비공개 원장 결과를 공유할 때는 쓰지 않는다.
- (A′ 뒤) 모형은 취소된 generation의 supervisor crash를 탐색하지 않는다: 취소된 generation에는 비정상 종료 사건이 열리지 않고
  `end`가 `stop_clean`을 쓴다(A′ 전부터의 범위 한계). 기대 결과는 abort-only다.
- (A′ 뒤) kit VERSION을 올리지 않았으므로 구 binary로 진행 중이던 run을 새 binary가 이어받을 수 있다. 결정대로 "업그레이드
  전에 진행 중 run을 끝낸다"는 운영 규칙만이 막는다(managed-stop-order.md 4절).
- 3b·M1 원장 씨앗은 조정 세션이 돌린다(`tools/harness/seed-check.sh <ledger...>`, 출력은 색인·run id·위반 id만).

### 5.10 실제 비공개 원장 씨앗 (조정 세션이 실행)

조정 세션이 씨앗 도구(`e099e4f`의 `harness_seeds`)를 실원장 95개(3b-on 60, m1 24, m1-repro 6, pilot-on 5)에 명시 경로로
실행했다. 원장별 줄은 비공개라 받지 않았고 집계만 받았다: rc 0, status ok, ledgers 95, records = prefixes 7474(표본 0),
violations 0, inconsistent 0, unreadable 0, walk_errors 0, abort_only_prefixes 233(그중 pre_bundle 190, unproven_stop 0,
released_by_revision 0), ledgers_done_after_pre_bundle 40, provider_reported_worker_errors 0.

- 판정: 사전등록 예측(거짓 경보 0, 실측 S8 반례 0)과 맞는다. 단, 이 집합에는 공급자 보고 worker 오류가 0이고 unproven stop
  abort-only prefix도 0이라, S10과 S8의 "실행 중 worker" 갈래는 실원장에서 사실상 시험되지 않았다. 실원장이 시험한 것은 주로
  S1·S2·S3·S11·S12와 pre_bundle abort-only의 제외 규칙이다.

### 5.9 사후 검사(§6.4) 뒤 재측정

대상 함수만(`generation_kept`·`cancel_due`·`provider_closed`·`of_decision`, 49개, 전체 af-core lib, 39분): caught 34, missed 10,
unviable 5. 이 묶음의 원래 생존 27개 중 17개를 새로 잡았다(`generation_kept` 8, `cancel_due` 7, `provider_closed` category 2).
범위 전체로 환산한 생존은 54 → 37, 37/175 = 21.1%(사후 수치, 사전등록 판정에는 쓰지 않는다).

남은 10개:

| 변이 | 분류 | 근거 |
|---|---|---|
| `generation_kept` 2702 `>`→`>=` | 동치 | `launched` seq의 레코드는 `managed.allocated`이지 plan·확인이 아니다 |
| `generation_kept` 2718 `<`→`<=` | 동치 | `task_base`가 내는 plan seq와 할당 seq는 같을 수 없다 |
| `generation_kept` 2702 `>`→`<`, 2703 `&&`→`\|\|` | 동치 추정 | `revised`가 거의 늘 참이 되지만, 개정이 없으면 최신 plan이 launch 앞에 있어 뒤 판정도 `Some(true)`다(추론, 증명 안 함) |
| `cancel_due` 2737 `<`→`<=` | 동치 | 확인 seq의 레코드는 `spec.delta_confirmed`다 |
| `cancel_due` 2738 `&&`→`\|\|` ×1, 2739 `&&`→`\|\|`, 2738 `==`→`!=` | 미탐(모형 밖) | 필터를 약하게 하는 변이다. 도달 상태의 연기 회전은 모두 최신 확인 전에 할당돼 있어 필터가 시험되지 않는다(§6.4 P4) |
| `provider_closed` 3628 `>`→`>=` | 동치 | 5.5의 같은 seq 비교 |
| `of_decision` 241 `&&`→`\|\|` | 미탐(모형 밖) | revision_cap 미도달(5.5) |

S13은 사전등록 실행의 생존을 하나도 새로 잡지 않았다(겨냥한 237행 변이는 이미 잡혀 있었다 — 5.5의 잘못 읽음). S13의 몫은
설계 문서가 고정한 exits(leader_status_drift → [approve, git], int_moved → [git, continue])를 `classify`와 따로 지키는 것이다
(`classify`의 leader_status_drift exits 순서를 바꾼 수동 변이를 S13만 잡았다).

### 5.11 수거 대기 표시 수정 뒤 고정값 이동 (2026-11-16, 사후 기록 — 사전등록 아님)

`recovery::managed_unknown_unproven`의 fan-out 분기가 "SPEC 개정으로 대체된 취소(`next::replaced_and_cancelled`, 수거기와
같은 술어) + 원래 supervisor의 quiescent stop receipt + 미수거" generation을 미증명이 아닌 **수거 대기**로 본다(설계 §14.1 행).
표시만 바뀌고 `next()`·사건 구조는 같다. 수정 전후 `cargo test -p af-core --lib next::revision_interleavings`(기준 `7089398`
36 passed, rc 0; 수정 뒤 고정값 갱신 전 3개만 고정값 단언으로 실패, 불변식 패닉 0).

| 고정값 | 전 | 후 | 바뀐 이유 |
|---|---|---|---|
| 원 전수 시험 `resume_closed states probed` | 60 | 66 | 대체된 취소 + stop + 미수거 상태가 `ResumeClosed[continue]`가 되어 INV-9 탐침 대상이 됨(모두 출구 찾음) |
| `PIN_A` abort_only(S8 대상) | 255 | 262 | unproven stop 제외 15개 중 7개가 제외에서 빠져 S8 대상이 됨 — 다른 가지가 provider로 닫혀(`provider_closed`) 여전히 AbortOnly. S8 반례 0 그대로 |
| `PIN_A` resume_closed | 181 | 189 | 나머지 8개가 `ResumeClosed[continue]` |
| `PIN_A` resume_closed_without_done = 완화 1 | 91 | 95 | 새 4개는 기존 91개와 같은 꼴: 수거(t2의 provider 오류 generation)가 Decision은 두고 class만 AbortOnly로 바꿈 |
| A unproven stop 제외 / 그중 done 도달 | 62 / 38 | 47 / 34 | 위 15개가 빠짐 |

바뀌지 않은 것: A 상태 1082·간선 1081·잎 426·`released_by_new_edit` 9·완화 2 4, `PIN_A_PREFIXES` 11494, `PIN_B`–`PIN_E`,
`PIN_E_CLEAN`, `PIN_H`, 모든 prefix 수, 원 전수 시험의 순서 160·상태 834·확인 순서 154. S3(취소 산출물 비채택)·INV-4·S8(현재
제외 규칙 그대로) 위반 0.

검토 뒤 보강(수거기가 거절하는 receipt): 면제를 "다른 미해결 가지 generation에 수거기가 거절하는 quiescent receipt가 없을 때"로 좁혔다
(`ManagedStopped::collector_accepts`, 수거기와 같은 술어). 이 모형의 stop은 취소된 generation에만 `interrupted`를 쓰고 가지의 나머지
receipt는 깨끗하므로 전수 고정값은 움직이지 않았다(`cargo test -p af-core --lib next::revision_interleavings` 전 46 passed → 후 52
passed, 새 시험 6개, 위 고정값 전부 그대로, 불변식 패닉 0). 새 시험은 전수 탐색 밖의 손으로 만든 ledger다.

두 번째 검토 보강(현재 generation만 셈): 수거기가 거절하는 receipt 검사를 각 task의 현재 generation으로 좁혔다. 그 generation이 task의
최신 `ManagedAllocated`이고 `generation_kept != Some(false)`일 때만 거절로 센다(수거기는 최신 할당만 읽고 `check_current_task`가
대체된 것을 거절). 뒤의 할당이나 두 번째 SPEC 개정이 대체한 옛 가지의 receipt가 새 가지의 수거를 막는 거짓 abort-only를 없앤다.
전수 고정값은 움직이지 않았다(`cargo test -p af-core --lib next::revision_interleavings` 52 → 55 passed, 새 시험 3개, 위 고정값 전부
그대로, 불변식 패닉 0). 새 시험 셋은 전수 탐색 밖의 손으로 만든 ledger다(두 번째 개정은 `World`가 표현하지 못해 레코드를 직접 붙였고,
`World::uncollected`는 그 시험이 한 attempt의 수거를 미루는 데만 쓴다).

세 번째 검토 보강(수거할 것이 없을 때만 abort-only): 수거기가 거절하는 receipt가 있어도 어느 task의 최신 generation이 수거 가능하면
(`continue`가 수거해 `next()`가 앞으로 감) 거짓 abort-only였다. 거절을 abort-only로 세는 조건에 "수거 가능한 최신 generation 없음"을
더했다. 수거 가능은 최신 할당 + 미해결 + quiescent receipt + `collector_accepts` + `generation_kept == Some(true)`다. (이 문단의 "대체·취소됨" 항은 틀렸다. 네 번째 검토 보강에서 뺐다.)
거절 검사의 `generation_kept` 조건도 `!= Some(false)`에서 수거기와 같은 `== Some(true)`로 바꿨다(면제가 있는 동안 `None`은 생기지
않아 동치). 전수 고정값은 움직이지 않았다(`cargo test -p af-core --lib next::revision_interleavings` 55 → 57 passed, 새 시험 2개, 위
고정값 전부 그대로, 불변식 패닉 0). 같은 검토에서 한 시험(`..._with_no_new_generation_yet_is_not_refused`)을 판정 시험으로 고쳤고(그 ledger의
`decide()`는 `Spawn`), 비최신 시험에 `attempt.reserved`를 더하고 t2/2를 닫은 변형을 더했다(수거 가능한 t2/2가 "최신" 조건을 가리지
않도록). 그 변형은 처음에 t2/2를 `task.unknown{cancelled}`로 닫았는데, 취소되지 않은 유지 generation에는 CLI가 쓰지 않는 레코드라 다음 보강에서 `task.published`로 바꿨다.

네 번째 검토 보강(대체된 취소 generation은 수거 가능이 아니다): 세 번째 보강의 "대체·취소됨" 항을 뺐다. 수거기는 그 generation을 `task.unknown{cancelled}`로
닫지만 `next()`는 `TaskUnknown`을 provider 오류에서만 읽으므로 그 닫힘은 판정을 움직이지 않는다. 개정된 계획이 그 task를 뺐으면 `continue`는 아무것도
옮기지 못한다. 그래서 `collectible |= latest` 줄을 지웠다. 새 시험 `a_dropped_replaced_task_with_a_refused_receipt_beside_it_is_abort_only`는
t1/1 대체·취소, 두 번째 편집으로 t1/2 시작 보류, t1/1 정지, t2/1 거절 receipt, rev 3이 t1을 뺌의 순서이고 `Blocked(UnknownUnresolved)`와 AbortOnly를
고정한다. 이 줄을 되살리면 그 시험만 실패한다. 판정이 `Spawn`이라 표시가 쓰이지 않던 시험
`a_refused_receipt_beside_the_replaced_latest_generation_is_not_abort_only`는 지웠다(새 시험이 같은 술어를 World 모형에서 닿는 입력으로 고정한다. CLI에서는 supervisor가 receipt 직후 대체·취소된 자기 가지를 닫으므로, 닫기 전 원장은 그 사이에 supervisor가 죽어야 생긴다).
t2/2 변형은 `task.published`로 닫는다. `..._beside_a_collectible_generation_...`은 t1/2를 수거하면 t1의 edge가 나아감을 단언한다.
`cargo test -p af-core --lib next::revision_interleavings` 57 passed → 57 passed(시험 하나 추가, 하나 삭제), 고정값 전부 그대로, 불변식 패닉 0.

이 고정값은 `STRICT_INV9=false`이고 수거 모형이 CLI가 아니다. 그러므로 엄격한 INV-9의 보증도, CLI의 모든 입력(예: 수거기가
거절하는 receipt, task의 최신 할당만 수거하는 동작)에 대한 보증도 아니다. 위 수가 같다는 것은 이 모형의 사건 집합에서 표시가
그대로라는 뜻일 뿐이다.
