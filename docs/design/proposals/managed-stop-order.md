# 설계 메모: supervisor crash 뒤 거짓 후보 — managed worker 종료 기록 순서 (2026-11-15, 코드보다 먼저)

- 상태: **결정됨 (2026-11-15, 사용자)**. 1) A′를 구현한다. 2) B는 하지 않는다(4절 운영 규칙). 3) 재부팅·PID namespace
  변경 뒤 미수거 generation 정지(8절)는 별도 항목으로 연다 — A′ 다음에 e2e 재현·영향 측정·수정안 메모, 구현 전 결정은 따로.
  구현은 같은 브랜치에서 이 메모 커밋 뒤에 한다.
- 범위: parallel-fanout §10.5의 "남은 틈"과, 같은 틈이 있는 단일 managed 경로.
- 근거 자료:
  - `crates/af-core/src/next/HARNESS-PREREG.md` §5.7(반례·재현)과 §5.10(실원장)
  - `tests/fixtures/harness/known_gap_supervisor_crash.ledger.jsonl`(+ README)
  - `tests/test_fanout_provider_error.py`의 RED 가드(xfail strict; A′ 구현 때 긍정 단언 시험으로 대체, 원문은 `e73d505`)
  - 하니스 시나리오 E(`crates/af-core/src/next/revision_interleavings/exhaustive_ext.rs`)

## 1. 문제

### 1.1 지금의 쓰기 순서

managed worker가 끝나면 supervisor는 run lock을 쥔 채 다음을 **레코드 하나씩 따로** 덧붙인다
(`crates/af-cli/src/managed.rs`, worker 종료 처리).

1. `managed.stopped`(quiescent·exit_code·signal…)
2. worker stdout에서 읽은 `provider.error` 0개 이상(`af_host::collect::collect`)
3. `cost.call`
4. `worker.exited`

append는 레코드마다 `cx.append` → `verify::append_held` → `append_locked`로 이루어진다. `append_locked`는 매번 원장 파일
전체를 새로 쓰고 교체한다(임시 파일, fsync, rename, 디렉터리 fsync; `crates/af-cli/src/store.rs` `replace_ledger`). 그래서
각 append는 다음 append가 시작되기 전에 이미 영속돼 있다. **영속 순서가 곧 쓰기 순서**이고, crash(전원 손실 포함)가 남기는
원장은 언제나 위 순서의 레코드 경계 prefix다.

그다음 같은 프로세스가 수거한다. fan-out은 `collect_branch`, 단일 경로는 `collect`다. 두 수거기 모두 원장만 보고, stop
receipt를 요구한 **뒤에** 같은 attempt의 worker `provider.error`를 찾는다.

- fan-out(`collect_branch`): 공급자 보고(`provider_reported`) worker 오류가 있으면 후보가 아니다. 소비 category면
  `task.failed{category}`, 아니면 `task.unknown{provider_error}`.
- 단일(`collect`): 그 attempt에 worker `provider.error`가 **하나라도** 있으면(`api_retry` 포함, task 필터 없음) 아무 기록 없이
  `Err(unknown())`이다. `task.failed`·`task.unknown`을 쓰지 않는다. `status`는 recovery의 `invalidated`로 abort-only가 된다.

### 1.2 틈

1과 2 사이에 다음 중 하나가 일어나면, 원장에는 quiescent exit 0 `managed.stopped`만 남고 오류가 없다.

- supervisor가 죽는다(SIGKILL, OOM).
- 2–4의 append가 `?`로 실패해 돌아간다(append I/O 오류, `to_value` 오류). 이 경우 수거하지 않고 반환한다.

(지금 순서에서 두 오류 레코드 사이에서 끊기면 오류가 일부만 남는다. 남은 레코드에 공급자 보고 오류가 있으면 그것으로 닫힌다.
이때 소비 오류가 빠졌으면 재시도 대신 `task.unknown`이 된다(보수적이지만 틀린 분류). 남은 것이 `api_retry`·`exit_code` 관측뿐이면
수거기가 그것들을 제외하므로(`provider_reported`가 아님) 거짓 후보가 될 수 있다. A·A′는 둘 다 닫는다.)

다음 `continue`(또는 `run-tasks --collect`)가 그 generation을 수거하면 오류 worker의 handoff가 **후보로 게시되고
통합된다**. fan-out은 PF §10.5 규칙 1("공급자 오류를 낸 worker는 후보가 아니다")을 어기고, 단일 경로는 결과를 적용한다.

재현 원장(fan-out)에서 t1은 다음과 같이 이어지고, 같은 attempt에 `provider.error`·`worker.exited`가 없다.
seq 35 `managed.stopped` → 36 `managed.collected` → 37 `task.published` → 41 `task.evidenced` → 50 `integration.merged`

### 1.3 거짓 후보가 생기는 조건

다음을 모두 만족할 때만 생긴다.

- worker exit 0이다.
  - exit ≠ 0이면 fan-out은 `task.failed{crash}`가 된다. 이것도 틀린 결과다: 소비하지 않는 오류가 소비되는 재시도로 바뀐다.
  - 단일 경로는 Unknown이다.
- 같은 boot·namespace다. 재부팅 뒤에는 두 수거기 모두 boot_epoch·namespace 불일치로 오류를 보기 전에 Unknown을 낸다. 그래서
  전원 손실 뒤 재부팅은 이 틈을 일으키지 않고 가린다.
- worker가 claude host다. `af_host::collect`는 `Host::Claude`만 파싱한다. codex worker는 worker `provider.error`를 만들지
  않으며, stderr에만 나온 오류도 보이지 않는다(이 틈과 별개의 한계다).

### 1.4 원장 수준 검사의 한계

씨앗 S10 같은 원장 수준 검사로는 이 틈을 볼 수 없다. 오류가 원장에 없기 때문이다.

## 2. 수거 규칙만 바꾸면 안 되는 이유 (INV-9)

먼저 떠오르는 고침은 "`worker.exited`가 있어야 수거한다"(supervisor가 끝까지 썼다는 표지)이다. 하니스는 이것만으로는
INV-9가 깨진다는 것을 보였다(`scenario_e_collect_requires_worker_exited`, 순서 `[End1(ErrCrash), End2(Ok)]`).

1. crash 뒤 t1은 수거되지 않는다.
2. af-core는 이 run을 `blocked(unknown_unresolved)` + `ResumeClosed[continue]`로 분류한다. stop은 증명됐고 provider_closed도
   아니기 때문이다.
3. 그러나 `continue`는 수거를 다시 거부할 뿐이라, 어떤 Σ′ 사건도 Decision을 바꾸지 못한다. 이름 없는 정지다.

그래서 이 방향을 택하면 recovery 판정도 함께 바꿔, 이 상태를 Unknown/AbortOnly로 보여야 한다(대안 B).

## 3. 대안

### A. `provider.error`를 `managed.stopped` 앞에 쓴다

오류는 worker 출력에서 나오고, 출력은 stop receipt를 쓰기 전에 이미 손에 있다(같은 `outcome`). 순서는
`provider.error`* → `managed.stopped` → `cost.call` → `worker.exited`가 된다.

crash prefix별 결과(1.1의 "영속 순서 = 쓰기 순서"에 기댄다. run lock은 종료 기록 전체를 덮는다). "stop이 없다"는 그
generation의 정지가 미증명이라는 뜻이다. recovery가 AbortOnly를 보이는 것은 Decision이 `unknown_unresolved`일 때뿐이다
(`recovery::of_decision`).

- **stop이 없다**(오류 0개 이상만 있다)
  - fan-out: `instance_work`는 Running이고 `managed_unknown_unproven`이 참이다. INV-4에 따라 그 task의 새 attempt는
    미룬다. Decision이 `unknown_unresolved`이면 AbortOnly다. 기존의 "supervisor가 stop 전에 죽음"과 같다.
  - 단일: `!stopped`이므로 미증명이다(오류가 있으면 `invalidated`도 참). Decision이 `unknown_unresolved`이면 AbortOnly다.
- **stop과 오류가 있고 `worker.exited`가 없다**
  - fan-out: `ResumeClosed[continue]`이고, `continue`의 수거가 `task.unknown`/`task.failed`로 닫는다. 하니스의 기존 Err/Fail
    prefix와 같으므로 INV-9가 성립한다.
  - 단일: `invalidated`로 AbortOnly이고, `continue`는 기록 없이 Unknown 오류를 낸다.
- **오류 레코드 사이에서 끊김**: stop이 없으므로 Unknown이다.

변경 범위:

- af-core(`next`·`recovery`) 변경 0, 원장 형식 변경 0(같은 레코드, 순서만 바뀜). 단일·fan-out을 한 번에 고친다.
- `?` 실패 경로(1.2)도 닫는다. 오류를 쓰는 데 실패하면 stop이 없다.
- 순서에 기대는 읽기는 확인한 범위에서 없다.
  - 예산 `calls()`는 call_id별 마지막 레코드를 본다.
  - ProviderError fold의 소유자 조회는 launch 전에 쓰인 미완 `cost.call`을 찾는다.
  - 수거기의 오류 수집은 같은 task·attempt 필터다.
  - 씨앗 S10은 두 순서 모두 잡는다.
  - `observe_for_managed`·`status`는 core 함수만 부른다.
  - e2e 순서 단언은 모두 A·A′에서도 성립한다.
    - test_parallel: 모든 `managed.started`가 모든 `managed.stopped`보다 앞.
    - test_worktree: `started < stopped < collected < applied`.
    - stop seq와 예약 seq를 비교하는 INV-4 검사: test_spec_revision_fanout, test_fanout_revision.
    - test_managed_worker의 `AF_TEST_MANAGED_PAUSE=stopped`는 `pause("stopped")`가 stop 레코드 뒤에 있어야 한다. A′에서
      stop은 마지막 레코드이므로 pause도 그 뒤에 둔다.
  - 구현 PR에서 이 목록을 다시 확인한다.

### A′. `managed.stopped`를 맨 마지막에 쓴다 (stop receipt = 커밋 표지)

순서는 `provider.error`* → `cost.call` → `worker.exited` → `managed.stopped`다. A의 성질을 모두 갖는 데 더해, 새 binary가
쓴 generation에서 "stop이 있으면 `worker.exited`도 있다"가 늘 참이 된다(한 run에 구·새 binary의 generation이 섞일 수 있다).

- 그래서 나중에 B의 `worker.exited` 요구를 넣어도 영향을 받는 것은 구 binary가 쓴 원장뿐이다. B의 단점인 "정상 run에서
  `worker.exited` 앞 창의 오도 표시"가 새 run에서는 사라진다.
- `worker.exited`가 stop 뒤에 오는 것을 가정하는 읽기는 없다. 소비자는 `succeed`(next.rs, 순서 무관)와 graph의
  `produces` 목록뿐이다.
- 비용은 의미 쪽이다. 비용·종료 코드가 quiescence 증명보다 먼저 기록된다. 하지만 그 사실들은 이미 관측된 것이고, stop이 없으면
  어차피 Unknown이다.

### B. 수거에 `worker.exited` 요구 + recovery 판정 변경

규칙:

- 수거: 같은 attempt의 `worker.exited`가 없으면 수거하지 않는다.
- recovery: stop은 증명됐지만 `worker.exited`가 없고 해결 기록이 없는 generation을 Unknown(AbortOnly)으로 분류한다
  (`managed_unknown_unproven`에 조건 추가).
- 다른 방식: 수거기가 그런 generation을 새 사유(예: `task.unknown{supervisor_lost}`)로 닫는다. 이것은 원장 형식 확장이고,
  `instance_work`·`provider_closed`가 그 사유를 어떻게 볼지도 정해야 한다.

장단점:

- 장점: 새 수거기가 읽는 미수거 구 generation(구 binary가 틈 상태로 남긴 것)을 막는다. 이미 게시·통합된 거짓 후보는
  되돌리지 못한다(수거가 끝난 generation은 `already_collected`).
- 단점:
  - af-core가 바뀐다.
  - 옛 원장 prefix의 recovery class가 바뀐다(5절).
  - A 없이 B만 하면 정상 run의 stop–`worker.exited` 창에서 `status`가 AbortOnly를 보인다(PREREG §6.3의 "실행 중 worker =
    abort_only" 표시와 같은 종류의 오도).

### C. stop receipt에 오류 요약을 넣는다

`managed.stopped` payload에 `provider_error_categories`(또는 개수)를 더한다. 원장 형식이 바뀌고(새 선택 필드), 옛 원장에
필드가 없을 때 "오류 없음"과 "모름"을 구별하는 규칙이 필요하다. A/A′가 형식 변경 없이 같은 효과를 낸다.

### D. 묶음 원자 append

원장 쓰기는 파일 전체 교체라 부분 영속이 없고, 원자 묶음 API `append_batch_locked`(1–4 레코드)도 이미 있다. 그래서 stop·
오류·비용·종료를 한 묶음으로 쓰면 틈이 닫힌다. 비용은 다음과 같다.

- 4레코드 상한: worker 오류 수에는 상한이 없다(`api_retry` 줄마다 레코드 하나).
- `append_held`를 우회한다.
- 묶음 API의 규칙("외부 프로세스·파일시스템 효과를 넣지 않는다")에 맞는지 검토해야 한다.

A/A′보다 변경이 크고 상한 문제가 있다.

변형 D′: 오류는 지금처럼 하나씩 append하고, `cost.call` + `worker.exited` + `managed.stopped` 세 레코드만 원자 묶음으로 쓴다
(4레코드 상한 안). 오류가 stop보다 먼저 영속되므로 A′와 같은 폐쇄를 주고, 종료 세 사실이 한 커밋점에 모인다. 비용은
`append_held` 우회와 묶음 API 규칙 검토다.

### E. 수거기가 worker 출력을 다시 읽는다

수거할 때 generation 디렉터리에 남은 stdout을 다시 파싱한다. 비용: worker 출력의 영속 보존(지금 `outcome.stdout`은 메모리에만
있다)과 그 귀속·무결성 설계가 새로 필요하고, 구 run에는 보존된 출력이 없다. A/A′보다 크다. 기각한다.

## 4. 권고

**A′를 구현한다.** 최소안이 필요하면 A다.

A′는 새로 쓰이는 원장에서 틈을 없애고, 같은 경로의 `?` 실패도 닫는다. 기존 `exit ≠ 0`에서 비소비 오류가 `crash`로 바뀌던
결과도 바로잡는다. af-core·원장 형식·재생에는 손대지 않는다. 또 stop receipt를 커밋 표지로 만들어, B가 필요해질 때 B의 영향을
구 binary 원장으로 한정한다.

**잔여 위험**: 정상 설치 경로에서는 binary 혼용이 막힌다. active run 중 install은 거부되고, kit VERSION이 다르면 managed
실행이 거부되며, launcher는 검증된 binary로 relay한다. 그래서 실제 잔여 위험은 다음이다.

- 업그레이드 전에 시작해 **기존 binary로 계속 수거하는 run**(옛 순서로 쓰고 옛 수거기로 읽는다).
- kit 비교가 버전 문자열이라, 같은 버전 문자열의 다른 빌드는 구별되지 않는다.

B는 새 수거기가 읽는 미수거 구 generation만 보호하고, 이미 게시·통합된 거짓 후보는 되돌리지 못한다.

**결정: B는 하지 않는다.** 이유: (1) 정상 설치 경로가 binary 혼용을 막아 B가 보호할 대상은 업그레이드 시점에 진행 중이던
run으로 좁다. (2) B는 af-core 판정을 바꾸고 옛 원장의 recovery class를 바꾸며, 이미 게시된 거짓 후보는 되돌리지 못한다.
(3) 같은 효과를 운영 규칙으로 얻을 수 있다.

**운영 규칙: (1) 업그레이드 전에 진행 중인 run을 끝낸다(done 또는 abort). (2) 같은 VERSION의 다른 빌드를 설치하지 않는다.**
(kit 비교는 버전 문자열이라 같은 VERSION의 다른 빌드를 구별하지 못한다.)

빈도는 알 수 없다. 실원장 95개에는 공급자 보고 worker 오류가 0건이어서, 실원장은 빈도의 근거가 되지 못한다(PREREG §5.10).

## 5. 원장 형식·재생 호환성

- **A/A′**
  - 레코드 종류·필드 변경 없음, af-core 코드 변경 없음. 옛 원장의 Decision 열(`column`)과 recovery 분류는 그대로다.
  - 새 원장은 같은 attempt 안에서 순서만 다르다.
  - 하니스의 supervisor 모형(`XWorld::end`·`stop_clean`)과 재현 fixture는 옛 순서다. fixture는 옛 원장의 예로 남기고, 모형은
    새 순서로 바꾼다(7절).
- **B**
  - Blocked 사유는 같으므로 Decision은 그대로일 수 있다.
  - recovery class는 바뀐다: stop 뒤·`worker.exited` 앞 prefix에서 ResumeClosed가 AbortOnly가 된다.
  - 옛 원장을 재생하면 `status`의 recovery 표시는 달라진다. 재생 해시(`decisions_digest`)는 recovery를 포함하지 않으므로,
    B가 recovery만 바꾸면 digest 고정값은 바뀌지 않는다.
- **C**: schema 확장(새 선택 필드)이고, 옛 원장 호환 규칙이 필요하다.

## 6. 실원장 영향

- 조정 세션의 실원장 95개(3b-on 60, m1 24, m1-repro 6, pilot-on 5)
  - 공급자 보고 worker 오류 0, unproven stop abort-only 0.
  - 이 틈이 일어난 흔적은 없다. 다만 원장만으로는 볼 수 없다는 한계가 있고, 오류 0건이라 빈도의 근거도 아니다.
- A/A′는 실원장 재생에 영향이 없다(af-core 불변). 새 run에서만 순서가 바뀐다.

## 7. 검증 계획

1. **RED 가드를 다시 쓴다** (`tests/test_fanout_provider_error.py`)
   - A′ 뒤 지금 시험은 XPASS가 아니라 선행 검사("`provider.error` 없음")의 일반 AssertionError로 실패한다(strict xfail의
     `raises`에 맞지 않으므로 오류). 그래서 다시 쓴다.
   - 고쳐 쓴 시험은 attempt 1이 **어떻게 닫혔는지 긍정으로 단언**한다(PREREG §5.8: 지금 가드는 `continue`가 고장 나도
     XPASS다). 단언할 것: worker 오류 전체가 기록됨, 정확한 종료 사유(`task.unknown{provider_error}` 또는
     `task.failed{category}`), 소비 오류면 attempt 2 예약.
   - crash 지점마다 seam을 둔다. 오류 두 개를 내는 worker(`error("overloaded"); error("context_limit")`)도 쓴다.

   | seam | 기대 |
   |---|---|
   | `AF_TEST_KILL_AFTER=provider.error` (첫 오류 뒤, 두 오류 사이) | stop 없음 → 게시 없음, `status` abort-only |
   | `AF_TEST_KILL_AFTER=worker.exited` (A′) | stop 없음 → 같음 |
   | `AF_TEST_KILL_BEFORE=managed.stopped` (A′: stop만 빼고 다 쓰임) | stop 없음 → 같음 |
   | `AF_TEST_KILL_AFTER=managed.stopped` (A′에서는 마지막 레코드) | `task.unknown{provider_error}`, 오류 두 개면 `task.failed{context_limit}`, 게시 없음 |

   - kill seam은 그 프로세스가 그 종류를 **처음** append할 때 발화한다. 그래서 launch 때도 쓰이는 종류는 종료 순서의 seam으로
     쓸 수 없다. 예: `cost.call`은 launch 전 `status: incomplete`로 먼저 쓰이므로 `AF_TEST_KILL_AFTER=cost.call`은 launch
     직후에 죽어 종료 순서를 시험하지 않는다(fan-out은 launch 전). 최종 `cost.call` 경계를 시험하려면 seam에 occurrence
     선택(예: 두 번째 append)이 필요하다. 5번도 같다.
   - 옛 fixture(`known_gap_supervisor_crash.ledger.jsonl`)는 구 순서의 증거로 남긴다.
2. **하니스 시나리오 E**
   - 모형 supervisor(`XWorld::end`와 `stop_clean`)의 쓰기 순서를 새 순서로 바꾼다. 모형 `end`는 `cost.call`을 쓰지 않는다
     (무해하지만 적어 둔다). `ErrCrash`는 각 레코드 경계에서 끊기는 경우가 된다.
   - 모든 경우가 S10·INV-9를 지켜야 한다.
   - `scenario_e_supervisor_crash_known_gap`(should_panic)은 통과 시험으로 바뀐다.
   - 고정값(상태 수)은 다시 정하되, 예측을 사전등록에 먼저 적는다.
   - 모형 보강: 지금 모형의 `implicit()`는 죽은 supervisor가 나중에 stop을 쓰는 것을 허용한다. A′ 모형에는 supervisor 생존
     여부를 상태(와 중복 제거 키)에 넣고, 죽은 뒤에는 stop을 쓰지 못하게 한다.
3. **절단된 세계에서의 복구 탐색**: 지금 prefix 검사는 절단 직후 상태의 성질만 보고, 그 세계에서 복구를 탐색하지 않는다.
   A′ 검증에서는 각 종료 레코드 경계에서 supervisor를 죽인 세계를 시작점으로, 수거·`continue`·abort를 사건으로 하는 BFS를
   돌려 S10(오류 worker 미게시)과 INV-9가 끝까지 성립하는지 본다.
4. **변이**
   - af-cli 쪽(쓰기 순서를 옛 순서로 되돌림, 수동 변이 하나): 1번과 5번 e2e가 잡아야 한다. 하니스는 자체 모형을 쓰므로 이
     변이를 볼 수 없다.
   - 하니스 쪽: 모형 `end`의 순서를 되돌린 변이에서 E가 다시 S10으로 실패해야 한다.
5. **단일 경로 e2e**: 단일 managed run에 같은 seam을 둔다. 기대는 기록 추가 없음, `managed.applied` 없음, `status`
   abort-only(`invalidated`/`!stopped`).
6. **문서**: 구현 PR에서 parallel-fanout.md §10.5와 orchestrate-mode.md의 "남은 틈" 문단을 고친다.
7. **회귀**
   - 기존 e2e(test_parallel, fanout_*, managed_worker, provider 관련) 통과.
   - `cargo test --workspace`와 `cargo test -p af-cli --example harness_seeds`(workspace에 들어가지 않는다) 통과.
   - 무인자 `tools/harness/seed-check.sh` 통과.

## 8. 별도 알려진 항목 (이 메모의 대안과 무관, 코드 추적만 함)

재부팅이나 namespace 변경 뒤, stop은 있지만 수거되지 않은 generation은 수거가 기록 없이 `Err(unknown())`이 된다.

- recovery는 boot epoch를 보지 않는다(core는 순수 함수). 그래서 그 generation이 오류 없이 stop exit 0이면
  `ResumeClosed[continue]`를 보인다.
- fan-out: `continue`는 수거 오류를 삼킨다(`let _ = collect_branch`). 아무것도 바뀌지 않는다.
- 단일: `collect_for_continue`가 오류를 그대로 올려 `continue`가 매번 Unknown 오류로 실패한다. 단, 그 attempt에 worker
  provider 오류가 있으면 `invalidated`로 AbortOnly이므로 이 정지에 해당하지 않는다.
- 위 조건(오류 없음, stop exit 0)에서 INV-9의 "이름 없는 정지"다. 코드 추적으로 확인했고(Codex 검토도 실재 확인), e2e로는
  재현하지 않았다. 별도 항목으로 추적할 것을 제안한다.

## 9. 결정 요청

1. A′(권고) 또는 A를 구현할지.
2. 잔여 위험(업그레이드 중 진행 run)을 B로 막을지, 받아들일지.
3. 8절의 재부팅 뒤 정지를 별도 항목으로 열지.
