# agentFlow #74 Fable 5.1 추가 검토 보고 (2026-11-04, 승인 재전달 후속)

허용된 4개 명령만 실행했고 제품·정본·동결·git·외부 쓰기는 하지 않았다. 새 쓰기는 `fable-approval-independent/` 3개 fixture와 `fable/followup-checker-v2-results.json`뿐이다. 고정 SHA는 `76653a015ca33abbc706f0d6d2e417d46ed17531`, 실행 바이너리 sha256은 부모 probe와 동일(`ee7446ab…`)하다.

## 1. 결론

**이전 보고서 F-2의 처분을 철회한다.** "승인 경계는 효과가 이미 1회이고 응답만 고치면 된다"는 결론은 `approval.leader_drift_ack` 기록 1건에만 참이다. `continue --approve`라는 명령 단위로 보면 재전달은 ack 없이도 다음 action을 실행하며, 그 뒤 exit 2와 "refused; nothing recorded"를 낸다. 즉 승인 재전달은 plain-delayed의 "요청하지 않은 다음 action" 결함에 **잘못된 거부 응답까지 더해진** 형태다. AlreadyApplied 응답만 추가해서는 닫히지 않는다.

## 2. 새 실행 결과

네 명령 모두 종료 코드 0이었고 부모 probe 결과를 독립 재현했다.

| 실행 | exit | ack | edges 전→후 | 재전달 stdout 1행 `appended` | continue_receipt |
|---|---|---|---|---|---|
| approve-ack-loss | [0, 2] | 1 | 0→0 | `[]` | 없음 |
| approve-delayed-plan | [0, 2] | 1 | 1→2 (plan→work) | `[18,19]` | 없음 |
| approve-fresh-resume (대조) | [0, 0] | 1 | 1→2 (plan→work) | `[18,19]` | 있음 |
| adversarial_raw_check_v2 | 0 | 정상 3/3 수용 | 변형 24/24 거절 | | |

approve-delayed-plan 재전달이 쓴 두 기록은 원장 seq 18 `edge.taken`(i2→i3, to_path work)과 seq 19 `render.emitted`(i3)이다. 같은 호출의 stderr는 "nothing recorded"다. stdout 본문은 `appended:[18,19]`, `decision: render`, `status: running`, `current_phase: executing`을 보고하므로 **같은 응답 안에서 stdout과 stderr·exit가 서로 모순**된다. `af replay`는 이 원장을 `reproduced`로 통과시킨다. 거부는 어떤 기록도 남기지 않으므로 replay가 볼 수 없다.

## 3. 새 finding (고정 SHA 코드 위치)

**F-5. 거부된 승인 토큰은 advance를 막지 않고, 응답은 그 사실을 부정한다.** 실제 실행 근거.

| 단계 | 위치 |
|---|---|
| 토큰 검증 실패 시 `approval_refused = true`만 설정 | `main/crates/af-cli/src/lifecycle.rs:1069-1091` |
| `approval_refused`와 무관하게 advance 실행 (take-over만 예외) | `lifecycle.rs:1097-1101` |
| advance는 opts.approve를 전혀 보지 않음 | `main/crates/af-cli/src/interp.rs:1370-1411` (`opts.approve` 참조는 lifecycle.rs 1049·1069 두 곳뿐) |
| 기록·해제·stdout 본문 조립 뒤 exit 2로 덮어씀 | `lifecycle.rs:1294-1304`, `1364-1372` |
| exit≠0이면 receipt 생략 | `main/crates/af-cli/src/main.rs:262-264` |
| 제품 테스트는 ack 1건만 단언, exit·advance 미단언 | `main/tests/test_approval.py:96-98` |

정정된 F-2 처분: `--approve` 재전달은 "수정 후 진행 후보"가 아니라 F-1과 같은 등급의 **자동 재전달 gate 차단 항목**이다. 두 결함으로 나뉜다. (a) 거부된 토큰이 advance를 가로막지 않음. (b) 응답 identity 부재. (b)만 고치면 (a)가 남고, (a)만 고치면 전달기는 여전히 "이미 적용됨"과 "잘못된 토큰"을 구분하지 못한다.

**principal 정정.** 이번 3개 fixture의 `run.created`에는 `principal` 키가 없다(독립 실행 final ledger에서 0건). 핀은 `--no-approval`(ci)·`--harness`(harness)일 때만 쓰이고(`start.rs:3008-3014`), 그 외는 호출마다 `principal.rs:58-68`이 다시 도출한다. 따라서 CLAUDECODE=1 재전달은 매번 Human으로 평가됐다. 이전 보고서의 "모든 fixture가 CI principal"은 take-over fixture에 한해서도 "핀된 ci"가 아니라 "호출 시 도출된 ci"였고, `case.json`의 `"principal": "ci"`는 `harness.py:152`의 상수이지 측정값이 아니다.

## 4. 판정기 v2 검토

코드 검토 결과 v2는 old checker에 없던 결속 5종을 추가한다. 응답 `binding_takeover` 줄의 nonce digest를 `attempt.reserved.payload.nonce`의 sha256과 대조(`response_nonce_binding`), 전 기록 run 동일(`ledger_run`), task·supersedes·attempt 결속, binding 줄 단일성이다. `reseal()`이 seq·prev_hash·hash를 재계산하므로 변형은 모두 유효 체인이고, 부모가 old checker에 통과시킨 "nonce 변경+원래 stdout 유지" 변형은 v2에서 `response_nonce_binding`으로 거절됐다. af·harness import 없음도 확인했다.

v2의 한계는 다음과 같다. 변형은 여전히 선택된 8종이며 coverage 추정이 없다. `attempt.reserved` 뒤 `cost.call` 존재를 검사하지 않으므로 F-3(2기록 전이의 open tail)은 v2 범위 밖이다. takeover-normal 3 trace만 대상이고 승인 경계 trace는 검사하지 않는다. nonce 결속은 응답과 기록의 일치일 뿐 논리 명령 receipt가 아니다.

## 5. 최소 변경 권고 (제품 미수정, 제안만)

가장 작은 변경은 `lifecycle.rs:1097` 직전에 `approval_refused`면 advance를 건너뛰고 즉시 exit 2를 내는 것이다. 이것만으로 "refused; nothing recorded"가 참이 된다. AlreadyApplied(같은 토큰이 이미 기록된 ack의 report_digest와 일치하면 exit 0, ack seq 참조, advance 없음)는 그 다음 단계이며 이번 실행으로 필요성만 확인됐고 형태는 미검증이다.

이전 보고서의 "단일 기록 fact에 origin을 넣으면 충분하다"는 F-1의 `attempt.reserved`·`edge.taken` 단일 append에 한정된 주장이다. `attempt.reserved`+`cost.call` 2기록 전이, 명령 접수 시점의 action 핀, 원래 결과 조회, Unknown/partial 상태는 모델 또는 코드 읽기 수준이며 이번에도 실행 검증하지 않았다.

## 6. 다음 작업 1개 (현재 제품을 손대지 않고)

**승인 토큰이 없거나 위조된 상태에서 pending plan 뒤 `--approve <garbage>`를 1회 보내는 probe 변형을 추가해 실행한다.** 같은 `approve_redelivery_probe.py` 골격에 `--forged-token` case 하나를 더하고, oracle을 `exit == 2 and appended != []`로 둔다. 이 결과가 (a)를 "승인 재전달 전용"이 아니라 "모든 거부 토큰 공통"으로 확정하면 최소 변경이 advance 단락 하나로 좁혀지고, 재전달 전용이면 AlreadyApplied까지 같이 가야 한다. 코드 읽기상 두 경로는 동일하지만(`valid=false → approval_refused`) 실행은 하지 않았다.

## 7. 잔여 위험

- CLAUDECODE=1은 합성 로컬 표지다. 실제 host CLI·AuthN·OAuth 경로는 미검증이다.
- probe의 assert(`approve_redelivery_probe.py:51-54`)는 현재 결함 동작을 기대값으로 고정한다. 제품이 고쳐지면 이 probe는 실패하므로 수용 gate로 쓰려면 기대값을 뒤집어야 한다.
- Linux 단일 host, devserver 1대, 모델 CLI 없음. Temporal 승인 변형은 실행하지 않았고 `actual_retry.py:51-52`의 non-retryable 매핑은 코드 읽기 근거다.
- `af replay`는 거부-후-전진 trace를 `reproduced`로 통과시키므로 원장만으로는 이 결함을 사후 탐지할 수 없다.
- v2 판정기는 승인 경계·cost.call 결속을 검사하지 않는다.