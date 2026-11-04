# #74 최종 제안 — Fable 독립 실행과 승인 경계 후속 검증

**추천: 런타임 선택보다 먼저 승인 거부 시 전진 차단과 단일 action 재전달 계약을 검증한다. 계약 없는 `af continue` 자동 재전달은 보류한다.** 같은 host 복구를 기다릴 수 있는 profile은 bounded local A를 조건부 진행하고, host 이전·짧은 복구 시간이 필수인 profile에서만 Temporal C를 비교한다. 자체 분산 B를 시작할 근거는 이번 실험에서 얻지 못했다.

이번에 완료한 것은 검증 harness·독립 판정기·실행 증거의 보강이다. 제품 구현·통합·배포·정본·동결 결정은 바꾸지 않았다. 따라서 아래 제품 수정안은 **실행으로 필요성을 확인한 제안**이며, 구현이 검증됐다는 뜻이 아니다. 사용자의 제품 변경 금지 범위 안에서 Fable이 제안한 후속 probe까지 실행했다.

## 1. 판단 기준과 출처

- 제품 전체 목표인 **선택·분해·병렬·다중 CLI·컨텍스트·검증·개선**을 유지한다. 여기서는 승인/재개 명령의 효과 적용 → 성공 응답 유실 → 재전달 경계만 판정했다. planner 성능, 병렬 효율, 업무 결과 품질을 비교하지 않았다.
- [#74 본문·댓글](https://github.com/chonamdoo/agentFlow/issues/74), [원본 #468](https://github.com/chonamdoo/agent-flow/issues/468), 정본과 동결 결정의 복원은 [기존 보고서](REPORT.md)에 있다. 소스 부록은 탐색 지도로 사용했고 비교 제품을 늘리지 않았다.
- [Felix Rieseberg 글 전문](https://felixrieseberg.com/how-to-be-more-ambitious-a-tutorial-for-humans-with-models/)을 읽고, 설명 요약 대신 실제 코드·원시 기록·반증 가능한 실험·별도 판정기를 사용했다. 외부 판정기는 모델의 자신감이 아니라 실제 ledger delta, CLI exit/stdout/stderr, 독립 hash/응답 결속 검사다.
- 실행 제품은 `main` **76653a015ca33abbc706f0d6d2e417d46ed17531**. 비교 commit `2db5300ac565f9d5ceded549cbeb708ec8c3db86`, Stage C 동결 `4cb0eb9985d099eadcead62c6ab3f11fea13560c`, 기존 작업 HEAD `2acf052623a0bf4988af75b94a6ea9d268c0a7a7`은 구분한다. 보고 시점 main은 이 SHA였으며 미래 main에도 같은 결함이 있다고 단정하지 않는다.
- 바이너리 SHA256: `ee7446ab3047e273d2a19a636f6c7b22f786d29e0cfc40fce9c4b07ce4b69e4e`. 기존 보호 브랜치/CI의 과거 finding을 현재 결함으로 재인용하지 않았다.

## 2. 추천을 바꾸는 핵심 가정

| 우선순위·가정 | 이번 관측 | 추천을 뒤집는 증거 |
|---|---|---|
| 1. 명령 재전달이 원래 action과 결과를 식별한다 | 일반 continue·take-over가 다음 효과를 만들고, 승인 재전달은 거부 응답 뒤에도 전진할 수 있다 | 동일 ID·payload·action의 재전달이 원래 결과를 반환하고 다음 action/중복 효과를 만들지 않는 실제 crash·재전달 trace |
| 2. 승인 ack 한 번이면 승인 명령 전체가 안전하다 | ack는 1건이나 plan 제출 후 재전달이 work로 전진한다. **가정 기각** | 거부 토큰에서 action 적용 0, 이미 적용된 동일 명령에서 원래 결과 반환, 별개의 정상 새 명령은 전진하는 대조 |
| 3. 저장된 효과와 명령 결과를 함께 복구할 수 있다 | take-over 중단은 attempt.reserved 뒤 cost.call 없는 부분 상태를 남긴다. 사후 response cache에는 효과/캐시 사이 창이 있다 | 각 저장 경계의 crash 후 원래 효과/결과 조회 또는 명시적 Unknown 유지. 새 attempt로 덮지 않는 trace |
| 4. 같은 host·disk 복구 대기가 허용된다 | 배포 profile·허용 중단·RTO/SLO 미결 | 자동 host 이전·짧은 RTO가 실제 필수이면 A보다 C를 우선 비교. 로컬 제품에 HA·다중 tenant 요구를 일괄 부과하지 않음 |
| 5. Temporal을 붙이면 af 중복이 해결된다 | 실제 devserver Activity retry도 같은 af 효과를 반복한다. **이 경계에서는 가정 기각** | 동일 af 계약·실패 조건에서 effect identity까지 보장하는 통합 결과. 전달 성공만으로는 부족 |

승인 경계는 단순 회전 명령보다 정보 가치가 높았다. `take-over`의 매 호출 회전은 기존 제품 계약이고 #74도 whole-continue 비멱등성을 경고했다. 반면 승인 ack 단일성만 보고 명령 전체를 안전하다고 판단하면 최소 변경 범위를 잘못 정하게 된다.

## 3. Fable의 최초 결론을 실행으로 정정

실제 요청·관측 모델은 두 성공 실행 모두 **claude-fable-5-1**, 인증은 Claude 구독 OAuth다. 앞선 월간 한도 오류는 추론 전 실패 이력으로 보존했다. [상태·비용·관측 모델](fable-status.json)을 확인할 수 있다.

[최초 원문 F-2](FABLE_REVIEW.md)는 “승인 효과는 이미 1회, 응답만 고치면 된다”고 제안했다. 부모가 실제 승인 probe와 plan 제출 interleaving을 추가하자 반례가 나왔고, **Fable이 동일 세 조건을 별도로 실행한 [후속 원문](FABLE_FOLLOWUP.md)에서 F-2 처분을 철회했다.** 최초 보고서를 몰래 고치지 않고 두 원문과 정정 순서를 보존한다. 이 검토는 기존 자료와 부모 반례를 받은 독립 실행이지, 자료를 가린 blind 평가가 아니다.

| 승인 조건 | 첫 승인 / 다음 호출 exit | ack 수 | 다음 호출의 edge | 처분 |
|---|---|---|---|---|
| 승인 성공 → 응답 폐기 → 즉시 동일 승인 | 0 / 2 | 1 | 추가 없음 | 원래 성공 응답을 못 찾음 |
| 승인 성공 → 응답 폐기 → 정상 plan 제출 → 동일 승인 | 0 / 2 | 1 | plan→work 추가 | **거부 응답인데 다음 action 적용** |
| 동일 plan 제출 뒤 새 일반 continue (정상 대조) | 0 / 0 | 1 | plan→work 추가 | 정상 새 명령의 진행 보존 필요 |
| 동일 plan 제출 뒤 잘못된 승인 토큰 (부모 후속) | 0 / 2 | 1 | plan→work 추가 | 재전달 전용 문제가 아님 |

지연 재전달은 stdout `appended:[18,19]`에 `edge.taken`과 `render.emitted`를 보고하면서 stderr에는 `refused; nothing recorded`를 낸다. `af replay`는 이 기록을 `reproduced`로 인정한다. replay 성공만으로 명령의 거부/효과 계약이 맞다고 판정할 수 없다. 잘못된 토큰 대조는 Fable 후속 제안에 따라 **부모 Codex가** 실행했으며 Fable 실행으로 집계하지 않는다. 이미 유효 승인이 적용돼 unblocked가 된 fixture다. 미승인 blocked 상태 자체를 우회했다거나 실제 인증 체계가 뚫렸다는 주장은 아니다.

## 4. 구현 경계와 최소 수정 제안

모든 코드 링크는 실행한 SHA에 고정했다.

| 경계 | 실제 구현·제안 구분 |
|---|---|
| 승인 검증과 호출자 | [lifecycle.rs:1049](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L1049): revision/leader 승인 검증. leader 토큰 무효면 approval_refused만 설정 |
| 다음 action 적용 | [lifecycle.rs:1097](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L1097): approval_refused와 무관하게 interp::advance 호출 |
| 응답 확정 | [lifecycle.rs:1364](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L1364): 효과와 stdout 조립 뒤 exit 2로 바뀜 |
| 기존 receipt | [main.rs:262](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/main.rs#L262): 성공 때 hook용 continue_receipt 출력. run/verb/exit이며 durable command/action 결과가 아님 |
| 저장 확정 | [store.rs:524](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/store.rs#L524): 단일 fact append 경계. 명령 전체의 다기록 전이를 원자적으로 확정하는 API라는 뜻이 아님 |
| 부분 전이·복구 | [lifecycle.rs:1003](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L1003): take-over attempt 회전. graph open-tail 수선 [interp.rs:1346](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/interp.rs#L1346)과 별도이며 원래 명령 resolve 동사는 없음 |
| 미구현 제안 | ActionRef·resolve_action·CommandReceipt·stable command ID 인자는 현재 구현이 아님. Unknown 보존은 모델에서만 확인했으며 실제 제품 검증으로 올리지 않음 |

후속 제품 작업의 최소 순서는 다음과 같다. **이번 PR은 이 제품 변경을 포함하지 않는다.**

1. **승인 거부가 action 적용을 막도록 제어 흐름 수정.** 같은 토큰/잘못된 토큰의 거부 뒤 advance·후속 실행이 일어나지 않게 한다. 정상 새 continue는 계속 전진해야 한다. `advance` 앞 분기만으로 전체 “아무 기록도 없음”을 보장한다고 단정하지 않는다. 그보다 앞의 관측/복구 기록도 있고 이후 verify 경로도 있으므로 효과 경계와 응답 의미를 함께 정해야 한다.
2. **한 action에 결속된 명령 접수·조회 계약을 고정.** 접수 때 command identity·payload digest·run/권한 범위·action을 결속하고, 재전달 때 새 action을 고르기 전에 원래 결과를 조회한다. 같은 ID의 다른 payload는 충돌, 결과 불명은 Unknown으로 남긴다. 이미 적용됨 응답은 실제 원래 결과에 결속돼야 한다.
3. **다기록 전이의 부분 상태를 포함해 검증.** 단일 fact에 origin을 넣는 것만으로 take-over 전체와 명령 접수 시점 고정이 해결됐다고 간주하지 않는다. attempt.reserved/cost.call 사이 중단, receipt 저장 전 중단, 다른 명령의 전진을 다뤄야 한다. 모델의 원자적 effect+receipt 가정과 실제 저장 순서의 간극을 닫는다.
4. 이 gate를 통과한 뒤 같은 workload/CLI/권한/완료 계약으로 **필요한 A/C만** 비교한다. runtime 교체와 planner·병렬 효과를 동시에 바꾸지 않는다.

영향 범위는 승인/재개 제어 흐름, 명령 identity·저장·조회, 응답 및 복구 계약이다. 선택기·planner·다중 CLI 배치·컨텍스트 최적화·개선 루프의 구현 변경 필요성은 이번 결과로 판단하지 않는다. 설계와 제품을 바꿀 때는 정본 §5·§6·§14·§21 및 원장 #169·#291의 승인 범위/정상 진행 계약을 먼저 대조해야 한다.

## 5. 이번에 실제로 반영한 검증 보강

- [approve_redelivery_probe.py](approve_redelivery_probe.py): 실제 af 승인 즉시 재전달·plan 제출 후 재전달·정상 새 명령·잘못된 토큰 대조. 합성 `CLAUDECODE=1`은 기존 승인 guard와 같은 로컬 host 표지이며 실제 CLI/AuthN/OAuth 통합 대역이다. 제품 코드나 토큰 검증을 대체하지 않는다.
- [adversarial_raw_check_v2.py](adversarial_raw_check_v2.py): 기존 checker가 유효 hash로 재봉합된 nonce 변경을 놓치는 반례를 확인하고 응답 nonce/task/run 결속을 보강했다. 정상 trace 3/3 수용, 선택 변형 24/24 거절. Fable도 재실행했다. cost.call이나 승인 경계를 검증하는 checker는 아니다.
- [check_approval_raw.py](check_approval_raw.py): af/harness import 없이 승인 원자료 7개를 재계산한다. 거부 뒤 전진 3개, 정상 새 명령 진행 대조 2개를 구분하고 선택 artifact 변형 21/21을 거절했다. 이 검사기는 부모가 추가했으며 Fable 검토 완료로 표기하지 않는다.
- 최초 archive는 바꾸지 않았다. 추가 archive는 원본 경로 덮어쓰기를 거부하며 함께 hash 검증·추출한다. 원자료 위치·명령은 [REPRODUCE](REPRODUCE.md)에 있다.

| 별도 실행 집계 | fixture | continue | SIGKILL | replay |
|---|---:|---:|---:|---:|
| 기존 Astra/부모·실제 Temporal 자료 | 20 | 35 | 4 | 20 |
| Fable 최초 별도 실행 | 9 | 16 | 2 | 9 |
| 부모 승인 probe (잘못된 토큰 포함) | 4 | 12 | 0 | 4 |
| Fable 승인 probe 별도 실행 | 3 | 9 | 0 | 3 |

합계는 36 fixture·continue 72회·SIGKILL 6회·replay 36회다. 33개 모델 trace, artifact 변형, 원자료 checker 재실행은 이 수에 더하지 않는다. Fable은 Temporal 서버를 새로 실행하지 않고 기존 실제 history를 검사했다. 두 Fable 호출의 CLI 비용 추정 합계는 $10.09721475(`costBasis=list`)로, 구독 실제 청구나 제품 업무 비용이 아니다.

기존 `case.json`의 principal=ci와 `false_block:false`·`human_recovery_actions:0`은 harness 상수였다. 실제 default run.created에는 principal pin이 없고 호출 때 도출된다. 이 상수를 측정률로 쓰지 않는다. contract_false_done은 보존된 fixture에서 관측하지 않았고, 독립 업무 완료 oracle은 없어 outcome_false_complete는 **미측정**이다. 정상 작업 차단은 두 fresh-resume 대조에서 관측되지 않았을 뿐 일반적인 0%를 주장하지 않는다. 모델 CLI 업무·실패·재시도·사람 복구를 포괄하는 총비용도 미측정이다.

## 6. 진행·조건부 진행·보류

| 항목 | 최종 권고 | 운영 부담·잔여 위험 |
|---|---|---|
| 승인 거부 시 전진 차단 + 단일 action 원래 결과 조회 계약 | **다음 제품 작업으로 진행 권고** | 저장 identity/부분 상태/응답 호환성/권한 범위를 정의해야 함. 현재는 제안 및 검증 fixture 완료 |
| raw continue 자동 재전달 | **보류** | 반복 효과·다음 action 실행·거짓 거부 응답. Temporal 재시도도 af 계약을 대신하지 않음 |
| bounded local A | **조건부 진행** | 같은 host/disk 복구가 허용될 때. receipt/Unknown 운영·복구 책임은 자체 부담 |
| Temporal C | **조건부 비교** | 실제 HA/host 이전/RTO 요구가 있을 때. 서버·worker·history 운영 부담과 af 쪽 idempotency 계약은 남음 |
| 자체 분산 B | **보류** | 소유권·복구·분산 저장 복잡도를 추가할 근거 부족. 고유 필수 요구가 A/C로 불가능하다는 증거가 있으면 재검토 |

현재 결과는 Linux 단일 host, 실제 musl af, 합성 업무, Temporal devserver/Python SDK의 제한된 경계 실험이다. Landlock ENOSYS 환경이지만 이번 경계는 sandbox verify를 호출하지 않는다. SIGKILL은 전원 상실이 아니고, Temporal 유실은 af 성공 뒤 retryable exception을 내는 대역이다. macOS·전원 상실·fsync 오류·실제 네트워크 단절·HA·Rust SDK·실제 provider CLI·다중 tenant·장기 TCO는 미검증이다.

**검사기 exit 0은 관측한 반례를 재현했다는 뜻이다.** 현재 harness는 불안전 trace를 기대하는 characterization이라 제품이 수정되면 기대값을 뒤집어 수용 gate로 분리해야 한다. 문서 게시 완료, 검증 도구 보강 완료, 제품 수정 완료를 혼동하지 않는다.
