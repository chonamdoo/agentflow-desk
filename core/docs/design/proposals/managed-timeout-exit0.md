# 설계 메모: 시간 제한으로 멈춘 managed worker가 exit 0이면 `worker.exited{completed}`가 남는다 (2026-11-15, 코드보다 먼저)

- 상태: **결정됨 (2026-11-15, 사용자, 조정 세션 경유)**. 1) A1을 구현한다(이 브랜치, 이 메모 커밋 뒤). PR 생성까지는
  승인 범위이고 병합은 따로 여쭙는다. 2) 시험 seam은 **기본 비활성 Cargo feature**(4.2.1의 S2) 안에서만 env를 읽는다.
  운영 빌드에는 reader가 없다. e2e는 그 feature로 빌드한 바이너리로 돌리고, 기본 빌드가 env를 무시하는지 지키는 guard를
  하나 둔다. 3) A5는 보류한다(후보로만 남김).
- 이 결정 전까지의 커밋은 메모, RED e2e 시험(`tests/test_managed_timeout_exit0.py`), 실원장 스캐너
  (`tools/harness/timeout-exit0-scan.py`)와 그 단위 시험뿐이고 제품 코드는 바꾸지 않았다.
- 기준: main `3016208`(A′, #141 병합 뒤).
- 출처: 외부 코드 검토 지적, `orchestrate-mode.md` §8 알려진 결함 (a), `managed.rs`의 `KNOWN DEFECT` 주석,
  앞선 시도 `0282280`과 철회 `74583c7`.

## 0. 요약

- **결함**: supervisor가 시간 제한(3600초)이 지나 worker 그룹에 SIGTERM을 보냈고, worker가 그것을 처리해 exit 0으로 끝나면
  `managed.stopped{timed_out: true, exit_code: 0}` 옆에 `worker.exited{cause: completed}`가 기록된다. `completed`는 성공
  관측이다.
- **지금의 영향**: 원장 사실 하나가 틀린다. Decision은 바뀌지 않는다(2절 증명). 부분 산출물은 단일·fan-out 모두 후보가 되지
  않는다. 게시·적용·통합도 없다.
- **잠재 영향**: `completed`는 같은 attempt의 provider 오류 카운터를 초기화한다(`next.rs` `succeed`). 지금은 이 초기화가
  Decision에 닿는 길이 없다. 그러나 `worker.exited.cause`를 읽는 새 소비처(지표, 재시도 규칙 등)가 생기면 이 값이 그대로
  거짓 완료로 셈해진다. 또 `worker.exited`를 쓰는 새 writer가 생기면(예: G-P3 host 경로가 non-fan·non-managed run에
  기록) 2절의 전제가 깨져 초기화가 Decision에 닿을 수 있다. 이것은 A1만으로 막을 수 없다.
- **결정**: 안 A1을 구현한다(seam은 기본 비활성 feature). 처음 추천도 안 A1이었다.
- **추천(결정 전)**: 안 A1. `timed_out`을 `completed`보다 먼저 판정해 `unknown`으로 기록한다. 원장 형식(닫힌 enum)은 그대로이고,
  옛 원장의 Decision도 그대로다. fail-only 시험 seam `AF_TEST_MANAGED_TIMEOUT_S`를 함께 넣는다. G-P3 분류
  (`observed.exited.cause`) 연결은 동작 범위가 더 넓어 별도 항목으로 둔다(안 A5).

## 1. 코드 추적 (main `3016208`)

### 1.1 timeout 판정

`crates/af-sandbox/src/supervise.rs` 952–1052행, 감독 루프와 `Outcome`.

- `Running` 단계에서 `group.status.is_some() || now - started >= limits.timeout`이면 `timed_out = group.status.is_none()`으로
  두고 SIGTERM을 보낸 뒤 `Terminating`으로 넘어간다. 그래서 `timed_out`은 "제한 시각에 worker가 아직 살아 있었다"는 뜻이다.
- `Terminating`에서 grace(managed는 1초)가 지나면 SIGKILL을 보낸다. 그 전에 worker가 SIGTERM을 처리해 `exit(0)`하면
  `WIFEXITED`이므로 `exit_code = Some(0)`, `signal = None`, `timed_out = true`가 된다. 이것이 이 결함의 입력이다.
- `interrupted`(Ctrl-C 경로)는 `Running`에서만 판정한다. `timed_out`은 `Running`에서 `Terminating`으로 넘어갈 때만 세워진다.
  그래서 두 값은 함께 참이 될 수 없다.
- 경계 경합: worker가 제한 시각에 맞춰 스스로 exit 0하고 그것이 `reap` 뒤·판정 앞에 일어나면, 정상 종료도 `timed_out:
  true`가 될 수 있다. 이것은 보수 쪽 오분류(실패로 봄)다. 두 수거기는 이미 이렇게 처리한다.

### 1.2 종료 기록 (A′ 순서)

`crates/af-cli/src/managed.rs` `launch` 916–975행. supervisor는 run lock을 쥔 채 다음 순서로 레코드를 하나씩 durable하게
쓴다.

1. `provider.error`*: `af_host::collect::collect`가 stdout에서 읽은 오류.
2. `cost.call`: 최종 비용.
3. `worker.exited{cause: worker_exit_cause(outcome.interrupted, outcome.exit_code)}`.
4. `managed.stopped{…, timed_out, …}`: commit marker.

`worker_exit_cause`(1398행)는 `interrupted`이면 `cancelled`, `exit_code == Some(0)`이면 `completed`, 나머지는 `unknown`이다.
**`timed_out`을 받지 않는다.** 같은 함수에서 계산한 `observed.exited.cause`(G-P3: result `success` ∧ 관측 exit 0일 때만
`completed`)도 쓰지 않는다. 결함은 3번 레코드 하나에 있다. 4번 stop receipt에는 `timed_out: true`가 정확히 남는다.

### 1.3 수거 (언제 후보가 되는가)

**단일 경로** `collect`(999행).

- stop receipt에 대해 `!quiescent || exit_code != Some(0) || signal || interrupted || timed_out || escaped ||
  output_truncated || spawn_errno` 가운데 하나라도 참이면 레코드 없이 `Err(unknown())`을 돌려준다(1033–1043행).
- 그래서 시간 초과된 generation의 handoff는 **읽지도 않는다**. `managed.applied`가 없고, run은 `blocked(unknown_unresolved)`,
  abort-only로 남는다.
- `has_collectible`(2484행)과 `recovery.rs` `managed_unknown`(206행)도 `!timed_out`을 요구한다. `continue`로 수거되는 일도,
  recovery가 `[continue]`를 주는 일도 없다.

**fan-out** `collect_branch`(1448행). §10.5 판정 순서는 다음과 같다. 그 앞에 세 분기가 먼저 온다. 이미 수거됨
(`resolved`, `already_collected`), SPEC/plan revision으로 대체·취소됨(`replaced_and_cancelled`, quiescent stop 뒤
`task.unknown{cancelled}`, attempt 비소비, 1475–1496행), 현재 attempt가 아님(`check_current_task` 실패, 레코드 없이
`Err(unknown)`). 세 분기 모두 handoff를 읽지 않는다.

1. stop 증명(quiescent 등. `timed_out`은 여기서 막지 않는다).
2. **signal·timeout**: `stop_cause`가 `timed_out`을 먼저 본다. 결과는 `task.failed{cause: timeout}`이다.
3. worker `provider.error`.
4. 0 아닌 종료는 `crash`.
5. handoff.

앞의 세 분기에 걸리지 않은 시간 초과 가지는 2단계에서 닫힌다. handoff를 읽지 않고, `task.published`·`task.evidenced`·
통합이 없으며, 새 attempt로 재시도한다(`max_attempts`에 센다). `task.published`를 쓰는 곳은 `collect_branch`뿐이고,
`managed.applied`를 쓰는 곳은 `collect`뿐이다.

**결론**: timeout 뒤의 부분 산출물(커밋과 `final: true` handoff)은 두 경로 모두 **후보가 되지 않는다**. 게시·통합되지도
않는다. 틀린 것은 `worker.exited.cause` 값 하나다.

### 1.4 `worker.exited.cause`의 소비처

- `af-core` `next.rs` 572–582행: `WorkerExited{cause: Completed}`(superseded 아님)이면 `succeed(Success{kind: Worker,
  invocation: active_id(), task, call_id: None, attempt})`를 부른다. 이 호출은 같은 `(invocation, Worker, task)` slot이
  있고 `attempt`가 그 slot의 `last_attempt`와 같을 때 `errors`·`category`·`retry_after_s`를 지운다(373–400행).
- slot은 **비소비** 범주 `provider.error`만 연다(508행 `!consumes_attempt()`).
- 이 밖의 소비처는 찾지 못했다. Rust(`af-cli`·`af-review`·`af-boundary`)와 `tools/`·`evals/`에 `worker.exited.cause`를 읽는
  곳이 없다. `af metrics` 7일 집계(G-P3)는 아직 구현되지 않았다.
- 하니스 모형(`revision_interleavings/exhaustive_ext.rs` 709–711행)은 제품의 `worker_exit_cause`를 "exit 0이면
  completed"로 흉내 낸다. 모형에는 timeout 사건이 없다. 그래서 HARNESS-PREREG §6.2의 R-028(`0282280` 되돌림)은 "미탐"
  예측이다.

## 2. 지금 Decision이 바뀌지 않는 이유 (증명)

`completed`의 초기화가 Decision을 바꾸려면, 초기화된 slot이 `next_step`의 run 수준 provider 검사(657–702행)에 들어가야 한다.

**전제(제품 불변식)**: fold 규칙만 놓고 보면 초기화는 Decision을 바꾼다. `managed.allocated`가 없는 합성 원장에서
그렇다(`next.rs` `only_a_completed_worker_exit_resets_the_provider_error_counter`). 중립성은 다음 두 불변식에 기댄다.
(i) `worker.exited`를 쓰는 곳은 `managed.rs` `launch`(974행) 하나뿐이다(grep). (ii) 그 기록은 언제나 같은 run의
`managed.allocated` 뒤에 온다. 그래서 아래 두 경우만 보면 된다.

- **단일 managed 그래프**(`fan_out` 노드 없음): `ManagedAllocated`가 있고 `ManagedApplied`가 없으면, run 수준 provider
  검사보다 **앞에서** `Blocked(UnknownUnresolved)`를 돌려준다(645–656행). 시간 초과된 generation은 1.3에 따라 적용되지
  않는다. 단일 경로는 generation을 하나만 만들므로(`launch` 504–507행 "never re-spawn") 이 상태는 abort까지 이어진다.
  초기화는 보이지 않는다.
- **fan-out 그래프**: run 수준 검사는 `kind == Worker`이고 task가 `self.instances`에 있는 slot을 제외한다(663–672행).
  `instances`는 추가만 되고 제거되지 않는다(487·502행이 유일한 삽입이고 remove·retain이 없다). 가지 worker는 instance가
  생긴 뒤에만 launch된다. 그래서 가지 worker slot은 언제나 제외된다.
  - fan 여부는 run 도중 바뀌지 않는다. graph와 policy는 한 번만 pin되고(`next.rs` 310–330행), `managed.rs`의
    `parallel()`과 fold의 `fans_out`은 같은 조건이다. 그래서 fan 그래프에는 run 수준 worker slot이 없다.
  - 덧붙여, 예산 opt-in(`controller_budget`)이면 가지 launch가 `provider.error`보다 먼저 `cost.call{incomplete,
    node_invocation: 가지 inv}`를 쓴다(812–816행). 그래서 오류 slot key는 가지 invocation이고, 초기화 key는 `active_id()`라
    서로 다르다. 초기화 자체가 일어나지 않고, 그 slot은 `*invocation == active` 조건으로도 이미 빠진다. 단일 경로의 예산
    opt-in은 key가 같아 초기화가 일어나지만, 위의 `unknown_unresolved`가 앞에서 막는다.
- crash prefix(A′에서 `worker.exited`까지 쓰고 stop receipt 전에 죽음)도 같다. 단일은 `unknown_unresolved`가 먼저이고,
  fan-out은 slot이 제외된다.

그러므로 **지금은 Decision 차이가 없고, 결함은 원장 사실이 틀리는 것과 잠재 초기화**다. RED 시험도 Decision이 아니라
레코드 값을 단언한다(Decision은 바뀌지 않음을 함께 고정한다).

## 3. 원인과 이력

- 원인: `worker_exit_cause`가 프로세스 관측 중 `exit_code`만 보고 `timed_out`을 보지 않는다. 설계 본문(v2 design의
  `worker.exited` 행)은 "`completed`는 result `success` ∧ 관측된 exit code 0일 때만, 둘이 어긋나거나 미관측이면
  `unknown`"이라고 적는다. 제어기가 시간 제한으로 끊은 worker의 exit 0은 "관측이 어긋난" 경우에 해당한다.
- `0282280`(2026-11-14)은 안 A1과 같은 수정이었다. 그러나 `74583c7`에서 철회했다. 당시에는 가지 worker의 `provider.error`가
  `collect_branch`에서 레코드 없이 Unknown이 되었고, `completed`의 초기화가 그 오류를 우연히 지우고 있었다. 수정하면 그
  오류가 run 전체 `provider_unavailable` 차단으로 커졌다.
- 그 뒤 §10.5(안 1)가 가지 오류를 `task.failed`/`task.unknown`으로 닫고, run 수준 검사에서 가지 worker slot을 뺐다(2절).
  이어 A′가 stop receipt를 마지막에 쓰도록 바꿨다. 철회 사유는 이제 없다(orchestrate-mode §8 (a) 마지막 문장과 같은 판단).

## 4. 대안 비교

| 안 | 내용 | 원장 형식·replay | 옛 원장 Decision | 범위·위험 | 판정 |
|---|---|---|---|---|---|
| **A1** | `worker_exit_cause(interrupted, timed_out, exit_code)`: `interrupted`→`cancelled`, **`timed_out`→`unknown`**, exit 0→`completed`, 나머지 `unknown` | enum 그대로. 새 원장도 옛 바이너리가 읽는다 | 변화 없음(fold는 기록된 값을 읽는다. 옛 레코드는 다시 계산하지 않는다) | 한 함수와 호출 한 곳. Decision 중립(2절) | **추천** |
| A2 | `WorkerExitCause`에 `timeout` 변종 추가 | 닫힌 enum이 바뀐다. 옛 바이너리가 새 원장을 읽으면 파싱에 실패한다. `test_ledger.py` 열거표, 설계 §12 분류표, product-gaps G-P3 표, boundary 상수를 함께 바꿔야 한다 | 변화 없음 | 정보는 가장 정확하다. 그러나 `managed.stopped.timed_out`과 `task.failed{timeout}`이 이미 같은 사실을 담는다 | 보류(분류표 개정 때 함께 검토) |
| A3 | `timed_out`→`signal` | enum 그대로 | 변화 없음 | 틀린 사실이다. 프로세스는 signal로 죽지 않았다(`signal: null`). G-P3 표의 `signal`→`task.unknown` 규칙과도 어긋난다 | 기각 |
| A4 | 제품은 그대로 두고, fold가 같은 attempt의 `managed.stopped{timed_out}`을 보면 `completed`를 무시 | 형식 그대로 | 제품이 만든 원장에서는 같다(2절). 그러나 fold 규칙이 바뀌어 합성 원장의 replay 결과가 달라진다 | A′에서는 `worker.exited`가 stop receipt보다 앞이다. fold가 이미 적용한 초기화를 뒤에서 되돌려야 해 slot 상태를 되감아야 한다. 원장의 틀린 사실은 남는다 | 기각 |
| A5 | `observed.exited.cause`(G-P3, `af_host::collect`)를 쓰고 그 위에 `interrupted`·`timed_out`을 우선 | enum 그대로 | 변화 없음 | **동작이 넓어진다**. 어댑터는 Claude가 아니면 stream을 해석하지 않는다(`collect.rs` 346행). 그래서 codex worker는 정상 exit 0도 `unknown`이 된다(296–301행). claude는 `success` result가 없으면 exit 0도 `unknown`이고, `success` ∧ exit 0이면 provider 오류(예: `api_retry`)가 있어도 `completed`다(306행이 313행보다 먼저). codex worker는 `provider.error` 자체가 없으므로, A5의 Decision 위험은 claude worker에만 있다. 중립성은 따로 증명·시험해야 한다 | 별도 항목(A1 뒤) |

A1을 추천하는 이유는 세 가지다. 형식과 Decision을 건드리지 않고 원장 사실을 바로잡는 가장 작은 변경이다. 설계 본문의
"어긋나면 `unknown`" 규칙과 맞는다. 정보 손실은 같은 attempt의 `managed.stopped.timed_out`과 fan-out의
`task.failed{timeout}`이 메운다.

### 4.1 A1의 세부

- 우선순위는 `interrupted` → `timed_out` → `exit_code == 0` → 나머지다. `interrupted`와 `timed_out`은 함께 참이 될 수
  없지만(1.1), 순서를 고정해 둔다.
- `stop_cause`(fan-out의 `task.failed.cause`)는 이미 `timed_out`을 먼저 본다. 이번 수정으로 `worker.exited.cause`와
  `task.failed.cause`의 판정 순서가 같아진다.
- 주석 정리: `managed.rs`의 `KNOWN DEFECT`에서 timeout 부분을 지운다. G-P3 미사용 문장은 A5 항목으로 남긴다.
  `next.rs` 시험 주석(3974–3978행, `only_a_completed_worker_exit_resets_the_provider_error_counter`)과 `orchestrate-mode.md` §8 (a)는 "해결됨"으로 고친다. v2 design의 `worker.exited`
  행에는 "`managed.stopped.timed_out`이면 `unknown`"을 더한다.

### 4.2 시험 seam `AF_TEST_MANAGED_TIMEOUT_S`

managed worker의 시간 제한은 `launch`에 3600초로 박혀 있다. 그래서 seam 없이 e2e로 재현하면 한 시험에 약 1시간이 걸린다.
seam을 둔다.

- env `AF_TEST_MANAGED_TIMEOUT_S=<u64 > 0>`이면 제한을 `min(값, 3600)`초로 한다. 0, 파싱 실패, 미설정은 3600초다.
- (결정 전 문안. 결정된 구현은 4.2.1: 기본 비활성 feature 안의 `seam_value`가 env를 읽는다.) 모든 빌드에서 env로만 켜지는 기존 seam 규약을 따른다. 제한을 줄일 수만 있고 늘리지는 못한다. 결과(후보·게시·적용)를
  더 주지 않는다. 다만 엄밀히 "실패만 만든다"는 말은 맞지 않는다. fan-out에서 seam이 만든 `task.failed{timeout}`은 실제
  provider 비용이 드는 자동 재시도 launch로 이어진다(`max_attempts`·예산 admission 안에서). 가장 가까운 선례는
  `AF_TEST_INTEGRATE_CONFLICT`(`integrate.rs` 216–221행, 실패 기록 뒤 재시도)다.
- 설계에는 seam을 모은 목록이 없다(`AF_TEST_MANAGED_PAUSE`도 설계 본문에 없다). 설계 본문 T3 kill seam 항목
  (`agent-flow-v2-design.md` 1696행) 옆에 한 줄을 더한다.
- 단위 시험은 env를 바꾸지 않는다(edition 2024의 `set_var`는 `unsafe`이고 병렬 시험끼리 경합한다). 순수 함수
  `limit_from(Option<&str>) -> u64`로 나누고 그 함수를 시험한다. `launch`는 `limit_from(seam_value(|k| env::var(k).ok()).as_deref())`를
  부른다(4.2.1).
- 대안은 하니스처럼 원장 단위 시험만 두는 것이다. 그러나 결함은 제품이 무엇을 기록하느냐에 있다. 그래서 바이너리를 거치는
  e2e가 필요하다.

#### 4.2.1 seam을 운영 바이너리에서 막을지 (외부 검토)

env와 `min`만으로는 "시험 전용"이 보장되지 않는다. 운영 환경에 이 env가 들어가면(셸 profile, CI 설정, 잘못 복사한 명령) 실제
run이 짧은 제한을 받는다. 단일 run은 시간 초과로 `unknown_unresolved`가 되어 abort만 남는다. fan-out은 attempt와 provider
비용을 쓰며 재시도하다가 `max_attempts`에 닿는다. 결과를 더 주지는 않지만 손해는 있다.

| 안 | 내용 | 장점 | 단점 |
|---|---|---|---|
| S1 | 지금 제안: 모든 빌드에서 env로 켜짐, `min(값, 3600)` | 기존 seam(`AF_TEST_KILL_*`, `AF_TEST_MANAGED_PAUSE`, `AF_TEST_INTEGRATE_CONFLICT` 등)과 같은 규약이다. 배포 바이너리 그대로 e2e를 돌린다(시험 대상 = 배포물) | 운영 주입 위험이 남는다(위 손해) |
| S2 | 기본 비활성 Cargo feature(예: `test-seams`)일 때만 env reader를 컴파일. e2e는 그 feature로 빌드한 바이너리를 `AF_BIN`으로 쓴다 | 배포 바이너리에는 reader가 없어 운영 주입이 효과가 없다 | 시험하는 바이너리와 배포 바이너리가 달라진다. `local-ci.sh`의 pytest job과 seed-check 경로에 feature 빌드를 하나 더 둬야 한다(빌드 시간·디스크 2배). 기존 seam과 규약이 갈린다 |
| S3 | `cfg(test)`만 | 단순하다 | `cargo test`의 단위 시험 바이너리에만 들어가고, e2e가 쓰는 release 바이너리에는 없다. 그래서 쓸 수 없다 |
| S4 | S1에 경고를 더함: seam이 효과를 내면 stderr 경고와 `managed.started`(또는 `worker.started`)에 표시를 남긴다 | 운영 주입이 원장에 드러나 사후에 찾을 수 있다 | 막지는 못한다. 레코드에 필드가 생기면 형식 변경이다(closed schema·`deny_unknown_fields`) |

이 메모의 처음 추천은 S1이었다(기존 seam이 모두 S1 규약이고 배포물을 그대로 시험한다). **사용자는 S2를 골랐다.**
그래서 이 seam은 기본 비활성 feature 안에서만 env를 읽는다. 기존 seam(`AF_TEST_KILL_*` 등)은 이번 범위에서 옮기지 않는다.
옮길지는 별도 항목이다. 구현의 요점:

- feature 이름은 `test-seams`(af-cli, 기본 꺼짐). reader는 `#[cfg(feature = "test-seams")]`일 때만 env를 읽고, 아니면
  언제나 `None`이다. 제한 계산은 순수 함수 `limit_from(Option<&str>) -> u64`다.
- e2e는 `cargo build --release --locked --target x86_64-unknown-linux-musl --features af-cli/test-seams`로 만든 바이너리를
  쓴다. 경로와 규약은 `tests/conftest.py`와 시험 docstring에 적는다.
- guard: 기본 빌드에서는 env가 무시된다. 단위 시험(`cfg(not(feature))`에서 getter에 값을 줘도 3600)과 바이너리 수준
  확인(기본 빌드 바이너리에 env 이름 문자열이 없음)으로 지킨다.

## 5. 영향 측정 (실원장)

`tools/harness/timeout-exit0-scan.py`(표준 라이브러리만 쓰는 `python3 -I`, 빌드 불필요)를 쓴다. 원장 내용은 출력하지 않는다.
경로, payload 값, task id도 출력하지 않는다. 출력은 개수와 run id뿐이다. run id는 경로가 아니라 레코드의 `run` 필드에서
얻는다. 레코드끼리 값이 다르거나 값이 없으면 `null`이다.

```
python3 -I tools/harness/timeout-exit0-scan.py <git-common>/agent-flow/runs [더 많은 runs 디렉터리 또는 ledger.jsonl ...]
```

- 판정: 같은 `(task, attempt)`에 `managed.stopped{timed_out: true}`와 `worker.exited{cause: completed}`가 함께 있으면
  hit다. 순서는 따지지 않는다(A′ 전 원장과 뒤 원장 모두 해당).
- 보조 수: `with_provider_error`(같은 attempt에 **비소비** 범주 worker `provider.error`가 있어 초기화가 일어났을 수 있는
  hit. 예산 opt-in 가지는 2절에 따라 key가 달라 실제로는 초기화되지 않는다),
  `candidate_after_hit`(같은 attempt에 `managed.applied`·`task.published`가 있음. 1.3에 따라 0이어야 하고, 0이 아니면 더 큰
  별개 결함), `timed_out_stops`(시간 초과 stop 전체).
- exit 코드: 0은 hit 없음, 1은 hit 있음, 2는 오류다. 오류에는 원장 없음(원장이 하나도 없는 디렉터리 인자 포함), 걷지 못한
  디렉터리, 읽거나 파싱하지 못한 원장, 빈 원장, 형식이 맞지 않는 `task`·`attempt`, 예기치 않은 예외가 들어간다. 오류는
  hit(1)와 섞이지 않는다. 스캐너 단위 시험은 `tests/test_timeout_exit0_scan.py`다.
- 해석: hit 수는 "시간 초과로 멈췄는데 `completed`로 기록된" attempt의 수다. 시간 제한에 닿은 worker가 있었는지는
  `timed_out_stops`로 판단한다. hit 0이고 `timed_out_stops` > 0이면, 같은 attempt에 `timed_out: true`와 `completed`가 함께
  나온 조합이 없다는 뜻일 뿐이다(A1 이후의 새 원장은 시간 초과 attempt를 `completed`로 쓰지 않으므로 그 원장에서는 늘 0이다).
  `with_provider_error > 0`이어도 2절에 따라 그 run의 Decision은 같았다.
- 입력 규칙: 같은 원장이 여러 인자(파일·디렉터리·symlink)로 들어와도 실제 경로로 한 번만 센다. 줄 끝 개행이 없는 마지막
  조각만 찢긴 줄(`torn`)로 보고 건너뛴다. 개행으로 끝난 손상 줄은 위치와 상관없이 읽기 실패(exit 2)다. 빈 원장(완전한
  레코드 0개)도 오류다.
- **조정 세션 실행 기록(2026-11-15, `c757ef6`의 스캐너)**: 실원장 95개, rc 0, hits 0, `timed_out_stops` 0, unreadable 0.
  실원장에서 시간 제한에 닿은 managed worker는 없었다. 그래서 이미 기록된 틀린 사실은 0건이다.

## 6. 원장 형식·replay 호환, 옛 원장 Decision

- A1은 레코드 타입, 필드, enum 값 집합을 바꾸지 않는다. 새 원장의 `worker.exited.cause`는 기존 값 `unknown`이다.
- **유지되는 것**: 원장 형식(옛 바이너리도 새 원장을 읽는다), hash chain의 유효성, 옛 원장의 replay 결과(`reproduced`)와
  Decision, 그리고 같은 Decision 열을 내는 run의 `decisions_digest`(2절에 따라 시간 초과 attempt가 있어도 Decision 열은 같다).
- **달라지는 것**(같은 시나리오를 옛 바이너리와 새 바이너리로 돌려 비교할 때): 시간 초과 attempt의 `worker.exited`
  레코드 바이트. 그래서 그 레코드와 뒤 레코드의 hash, export의 ledger `sha256`·`chain_root`, 원장을 담은 archive digest가
  달라진다. conformance fact projection도 달라진다(`tests/conformance_ld.py`가 `worker.exited` payload의 `cause`를 그대로
  보존한다, 375행 부근). 지금 저장소의 golden·conformance fixture에는 `timed_out: true` stop이 없어(grep) 갱신할 기대값은
  없다. 구현 PR에서 다시 확인한다.
- fold 규칙은 바뀌지 않는다. 옛 원장은 기록된 `completed`를 그대로 읽어 **같은 Decision**을 낸다. 고치는 대상은 앞으로 쓰는
  레코드뿐이다. 이미 기록된 틀린 사실은 원장에 남는다(원장은 덧붙이기만 한다). 스캐너로 그 개수를 센다.
- 혼합 버전: 새 바이너리가 쓴 `unknown`은 옛 바이너리도 읽는다. 진행 중인 run을 업그레이드 경계에서 이어도 Decision은
  같다(2절). A′ 때의 운영 규칙(업그레이드 전 진행 run 종료)을 더 강화할 필요는 없다.

## 7. A′·§10.5와의 관계

- **A′**(`managed-stop-order.md`): 순서 `provider.error`* → `cost.call` → `worker.exited` → `managed.stopped`를 그대로 둔다.
  `worker.exited`의 값은 `outcome`에서 이미 계산되므로 순서, commit marker, crash prefix 성질(stop이 있으면 오류·비용·종료가
  모두 있음)이 바뀌지 않는다. 오히려 stop 없는 prefix(`worker.exited`까지 씀)에서도 시간 초과 attempt가 `completed`를 남기지
  않게 되어, crash prefix의 사실도 바로잡힌다.
- **§10.5**(가지 provider 오류 닫기): `collect_branch`의 판정 순서(signal·timeout → provider 오류 → crash → handoff)를
  그대로 둔다. `worker.exited.cause`와 `task.failed.cause`가 같은 우선순위(timeout 먼저)를 쓰게 된다. §10.5가 run 수준
  검사에서 가지 worker slot을 뺐기 때문에 `0282280` 철회 사유가 없어졌다(3절).
- **하니스**: 모형에 timeout 사건이 없으므로 모형 변경은 필요 없다. 모형의 "exit 0 → completed" 흉내는 timeout이 없는 공간에서
  A1과 같다. R-028 행의 예측("미탐")도 그대로다. 대신 e2e가 이 결함을 잡는다. (선택) 모형에 timeout 결과를 넣으면 2절의
  Decision 동치를 기계로 확인할 수 있고, R-028이 "적중"으로 바뀐다.

## 8. 검증 계획

- **RED(이 브랜치)**: `tests/test_managed_timeout_exit0.py`. 단일·fan-out × codex·claude, 모두 4개다. claude 변형의 worker는
  막히기 전에 비소비 provider 오류(`overloaded`)를 출력한다. 그래서 `completed` 초기화가 실제로 일어나는 경우를 거친다.
  단언 순서: 전제(`timed_out: true`, exit 0, signal 없음, quiescent) → main에서도 이미 참인 것(후보 없음, 단일
  `unknown_unresolved`·`abort_only`, fan-out `task.failed{timeout}`·`spawn`, claude fan-out은 attempt 2 게시와 run이
  `provider_unavailable`이 아님) → 마지막으로 `worker.exited.cause == "unknown"`. 이 마지막 단언만 main에서 RED다.
  - seam 모드(구현 뒤 규약): `test-seams` feature로 빌드한 바이너리를 `AF_SEAM_BIN`으로 준다. seam 제한은 15초이고
    `AF_SEAM_BIN`이 없으면 로컬에서는 빌드 명령을 담은 이유로 skip하고, CI(`CI`가 비어 있지 않고 0·false·no·off가 아닌 값; GitHub은 `CI=true`)에서는 fail한다(돌리지 않은 것은 통과가
    아니다). 느린 환경의 한계: fixture의 작업(git 커밋 몇 개)이 seam 제한 15초 안에 끝나지 않고 SIGTERM 뒤 grace 1초도 넘기면
    worker가 SIGKILL돼(`signal: 9`) 전제 단계에서 실패한다. 이때 실패 메시지가 그 경우를 따로 알린다. 구현 전 기록: env seam 판 시험은 main 바이너리에서 seam이 없어
    전제 단계에서 실패했다(codex 2개·claude 2개, 각 2 failed, 181초). 결함 자체를 보여 주는 RED는 아니었다.
  - 실시간 모드(`AF_E2E_REAL_TIME_LIMIT=1`, seam 없이 실제 3600초): main 바이너리(`3016208` 깨끗한 트리에서 빌드한 musl
    release, sha256 앞 16자 `ce8791c8d8456ebb`)로 codex 2개를 돌렸다(첫 판 시험 `21b6b6a`, 단언은
    `cause != "completed"`). 결과: 단일·fan-out 모두 1 failed(각 3600.9초)였고, 둘 다 `worker.exited.cause is completed …`
    단언에서 실패했다. 그 앞의 전제(`timed_out: true`, exit 0, signal 없음, quiescent)와 main에서 이미 참인 단언(단일:
    `managed.applied` 0건·`unknown_unresolved`, fan-out: `task.failed{timeout}`·게시 없음)은 모두 통과했다. **결함 자체의
    RED를 main 바이너리로 확인했다.** claude 변형은 실시간 모드로 돌리지 않았다. 대신 아래 M1이 main 판정 + seam으로
    같은 것을 보인다.
- **구현 검증(2026-11-15, 커밋 `f631cb3` RED → `9279829` GREEN)**:
  - RED(`f631cb3`: feature seam·`limit_from`·guard·시험 규약만, A1 없음 = main 판정 + feature seam): feature 바이너리로
    e2e 4 failed(65.8초), 넷 다 마지막 `unknown_cause` 단언(`completed: True`)에서 실패했다. 앞의 전제와 Decision 단언은
    모두 통과했다.
  - GREEN(`9279829`): `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -D warnings`,
    `cargo clippy -p af-cli --all-targets --locked --features test-seams -D warnings` 통과. `cargo test --workspace --locked`
    전부 통과(7분 8초), `cargo test -p af-cli --features test-seams` 87 passed. pytest(`AF_BIN`=기본, `AF_SEAM_BIN`=feature):
    e2e 4개·guard·스캐너·`test_managed_stop_order`·`test_fanout_provider_error`·`test_parallel`·`test_managed*`·
    `test_ledger`·`test_conformance*` 368 passed, 2 skipped(root라 mode 000 보호가 안 되는 기존 skip). 같은 집합을
    `AF_BIN`=feature로 guard만 빼고 돌려 367 passed, 2 skipped. guard를 feature 바이너리로 돌리면 1 failed(guard가 동작함).
  - 바이너리 확인: 기본 빌드에는 env 이름 문자열이 0건, feature 빌드에는 1건이다.
  - 변이(`9279829` 위): M1(A1 무력화) 4 failed, M5(A1 순서 되돌림: exit 0을 timed_out보다 먼저) 4 failed — 둘 다 cause
    단언에서 실패. M4(fan-out 제외 필터 제거) claude fan-out만 `spawn` 단언에서 실패(`provider_unavailable`). M2(clamp 제거)
    `limit_from` 단위 시험 실패(3601). M6(cfg gate 뒤집기) 기본 빌드 gate 단위 시험과 바이너리 guard가 함께 실패.
  - 하지 않은 것: `tools/local-ci.sh` 전체 실행(pytest job 변경은 `sh -n` 문법 확인만), cargo-deny(미설치;
    `deny.toml`의 `all-features = true`는 의존성 없는 feature라 그래프가 같다), `tools/harness/seed-check.sh`.
  - CI 연결(`921d1dc`): `ci.yml`의 `build-linux-x64`가 기본 바이너리 검사·업로드 뒤 feature 빌드를 `af-linux-x64-seams`
    아티팩트로 올리고, pytest job 3개가 그것을 `AF_SEAM_BIN`으로 받는다. rust job은 feature clippy·test를 돈다. CI에서
    `AF_SEAM_BIN`이 없으면 seam e2e는 fail이다. GitHub 실행은 2026-12-02 전이라 하지 않았다(로컬 검증과 YAML 파싱,
    `tests/test_ci_policy.py`만). 재개 뒤 첫 실행에서 rust·build job(제한 30분)과 pytest job(제한 20분)의 시간을 확인한다.
- **GREEN(구현 전 로컬 프로토타입, 커밋 안 함, env seam 판)**: 부록 A의 diff(seam + A1 + 단위 시험)를 적용해 빌드했다.
  - e2e 4개와 스캐너 시험 55개: 59 passed. e2e만 3회 반복해 4 passed ×3이었다(시험당 6–8초).
  - `cargo test -p af-cli managed` 5 passed. `cargo clippy -p af-cli --all-targets -D warnings` 통과.
  - 회귀: `tests/test_managed_stop_order.py`, `tests/test_fanout_provider_error.py`, `tests/test_parallel.py` 63 passed.
- **변이(프로토타입 위, 실행함)**:
  - M1(A1 무력화 = main 판정 + seam): e2e 4 failed. 4개 모두 `cause == "unknown"` 단언에서 실패했고, 전제나 Decision
    단언에서 실패한 것은 없다. 이 변이 바이너리는 main과 같은 판정에 seam만 더한 것이다. 그래서 main에서 claude
    변형(provider 오류 있음)도 Decision이 같다(단일 `unknown_unresolved`·`abort_only`, fan-out `spawn`)는 2절의 주장을
    실행으로 확인한 셈이다.
  - M4(A1 적용 상태에서 `next.rs` run 수준 검사의 fan-out 제외 필터 제거): 1 failed, 3 passed. claude fan-out만
    "after the timeout the decision is spawn" 단언에서 실패했고, Decision은 `provider_unavailable`이었다. `0282280`의
    실패 모드가 재현됐고, 시험이 그것을 지킨다.
- **변이(구현 때)**:
  - M2: seam clamp를 제거한다. `limit_from` 단위 시험이 RED가 되어야 한다.
  - M3: `stop_cause`에서 timeout과 signal 순서를 바꾼다. e2e는 이 변이를 잡지 못한다. fixture worker는 exit 0이라
    `signal`이 `None`이고, 순서를 바꿔도 `timeout`이 나온다. 이 변이는 `managed.rs` 단위 시험
    `a_timed_out_worker_is_a_timeout_even_though_the_supervisor_ended_it_with_a_signal`(2611행)이 잡는다.
- **GREEN(구현 때)**: 단위 시험 `worker_exit_cause` 표에 `(false, true, Some(0)) → unknown`을 넣는다. 지금 특성
  시험(`worker_exit_cause_keeps_its_current_classification`)은 새 표로 바꾼다. `limit_from` 단위 시험: `None`·`"0"`·
  파싱 실패·3600 초과 값이면 모두 3600이고, `"2"`이면 2다.
- **하니스**: `cargo test -p af-core`(시나리오 E·PIN 포함)는 변화 없이 통과해야 한다. `tools/harness/seed-check.sh`(인자
  없이)에서 seed 원장이 clean이어야 한다. 새 시험 파일을 seed pytest 묶음에 넣을지는 구현 PR에서 정한다.
- **회귀**: `tests/test_managed_stop_order.py`, `tests/test_fanout_provider_error.py`, `tests/test_parallel.py`,
  `tests/test_managed*.py`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
  `cargo test --workspace`. 모두 로컬에서 돌린다(2026-12-02 전 GitHub CI 미사용).
- **af-core 단위 시험(구현 때)**: 원장 fold 수준 두 개. 단일: `[managed.allocated, provider.error(비소비), cost.call,
  worker.exited{unknown}, managed.stopped{timed_out}]` → `UnknownUnresolved`. fan-out: 같은 구성 → `provider_unavailable`이
  아님.
- **실원장**: 5절 스캐너를 구현 전후 조정 세션에서 1회씩 실행해 hit 수를 기록한다. 구현 뒤 새 run에서는 hit가 0이어야
  한다.

## 9. 사용자 결정

(결정 기록은 맨 위 상태 줄에 있다: 1 구현, 2·4 feature seam(S2), 3 보류.)

1. A1 구현 여부(추천: 구현). 하지 않으면 §8 (a)를 "Decision 중립, 원장 사실만 틀림"으로 고쳐 남긴다.
2. seam `AF_TEST_MANAGED_TIMEOUT_S` 도입 여부(추천: 도입). 도입하지 않으면 e2e는 실시간 모드만 남고, 일상 실행에서는 빠진다.
   그러면 기본 모드 4개는 영구 RED가 되므로 실시간 모드 전용으로 바꿔야 한다.
3. A5(G-P3 분류 연결)를 별도 항목으로 열지 여부.
4. seam의 운영 차단 방식(4.2.1). 추천은 S1(기존 규약)이다. S2(기본 비활성 feature)를 고르면 기존 seam 전부를 옮기는 별도
   항목으로 한다.

## 부록 A. 로컬 프로토타입 diff (참고용, 커밋한 코드 아님)

GREEN과 변이 확인에 쓴 diff다(main `3016208` 기준). 구현 때는 4.2에 따라 seam을 순수 함수 `limit_from`으로 나눈다.

```diff
diff --git a/crates/af-cli/src/managed.rs b/crates/af-cli/src/managed.rs
index 2dbdf61..31732fe 100644
--- a/crates/af-cli/src/managed.rs
+++ b/crates/af-cli/src/managed.rs
@@ -855,7 +855,7 @@ fn launch(cx: &Context, provider: &str, branch: Option<&str>) -> Outcome {
         &[],
         &argv,
         supervise::Limits {
-            timeout: Duration::from_secs(3600),
+            timeout: Duration::from_secs(worker_time_limit_s()),
             grace: Duration::from_secs(1),
             output_limit: 1024 * 1024,
         },
@@ -971,7 +971,7 @@ fn launch(cx: &Context, provider: &str, branch: Option<&str>) -> Outcome {
         cx.append(&lock, "provider.error", error, &task, n)?;
     }
     cx.append(&lock, "cost.call", call, &task, n)?;
-    cx.append(&lock, "worker.exited", json!({"exit_code": outcome.exit_code, "cause": worker_exit_cause(outcome.interrupted, outcome.exit_code), "compactions": 0, "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}), &task, n)?;
+    cx.append(&lock, "worker.exited", json!({"exit_code": outcome.exit_code, "cause": worker_exit_cause(outcome.interrupted, outcome.timed_out, outcome.exit_code), "compactions": 0, "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}), &task, n)?;
     cx.append(&lock, "managed.stopped", stopped, &task, n)?;
     pause("stopped");
     drop(lock);
@@ -1389,15 +1389,29 @@ fn not_publishable<'a>(
         .collect()
 }
 
-/// The `worker.exited.cause` of a stop. KNOWN DEFECT (not fixed here; see
-/// docs/design/proposals/orchestrate-mode.md §8): a worker the time limit
-/// stopped that then exited 0 is recorded `completed`, and `completed` is a
-/// success observation that resets the provider-error counter; the G-P3
+/// The managed worker time limit in seconds: 3600. Fail-only test seam: when
+/// `AF_TEST_MANAGED_TIMEOUT_S` (read in every build) parses as a `u64` above 0
+/// it can only shorten the limit (the minimum of the two), never lengthen it,
+/// so it cannot grant execution time or results.
+fn worker_time_limit_s() -> u64 {
+    const LIMIT_S: u64 = 3600;
+    std::env::var("AF_TEST_MANAGED_TIMEOUT_S")
+        .ok()
+        .and_then(|v| v.parse::<u64>().ok())
+        .filter(|v| *v > 0)
+        .map_or(LIMIT_S, |v| v.min(LIMIT_S))
+}
+
+/// The `worker.exited.cause` of a stop. A worker the time limit stopped is
+/// `unknown` even when it then exited 0 (it handled SIGTERM): `completed` is a
+/// success observation that resets the provider-error counter. The G-P3
 /// classification (`observed.exited.cause`, computed in `launch` from the
-/// provider output) is not used here either.
-fn worker_exit_cause(interrupted: bool, exit_code: Option<i32>) -> &'static str {
+/// provider output) is still not used here.
+fn worker_exit_cause(interrupted: bool, timed_out: bool, exit_code: Option<i32>) -> &'static str {
     if interrupted {
         "cancelled"
+    } else if timed_out {
+        "unknown"
     } else if exit_code == Some(0) {
         "completed"
     } else {
@@ -2620,15 +2634,16 @@ mod tests {
     }
 
     #[test]
-    fn worker_exit_cause_keeps_its_current_classification() {
-        // Characterization, not a statement of the design: a worker that the
-        // time limit stopped and that then exited 0 (it handled SIGTERM) is
-        // `completed` here — a known defect, see `worker_exit_cause`.
-        assert_eq!(worker_exit_cause(false, Some(0)), "completed");
-        assert_eq!(worker_exit_cause(false, Some(1)), "unknown");
-        assert_eq!(worker_exit_cause(false, None), "unknown");
-        assert_eq!(worker_exit_cause(true, Some(0)), "cancelled");
-        assert_eq!(worker_exit_cause(true, None), "cancelled");
+    fn worker_exit_cause_is_not_completed_when_the_time_limit_stopped_the_worker() {
+        assert_eq!(worker_exit_cause(false, false, Some(0)), "completed");
+        assert_eq!(worker_exit_cause(false, false, Some(1)), "unknown");
+        assert_eq!(worker_exit_cause(false, false, None), "unknown");
+        assert_eq!(worker_exit_cause(false, true, Some(0)), "unknown");
+        assert_eq!(worker_exit_cause(false, true, Some(1)), "unknown");
+        assert_eq!(worker_exit_cause(false, true, None), "unknown");
+        assert_eq!(worker_exit_cause(true, false, Some(0)), "cancelled");
+        assert_eq!(worker_exit_cause(true, false, None), "cancelled");
+        assert_eq!(worker_exit_cause(true, true, Some(0)), "cancelled");
     }
 
     #[test]
```
