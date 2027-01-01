# agentFlow 74 재전달 경계 검증과 의사결정

2026-11-04. 검토 모델: GPT-6 Astra. 실험 대상: 고정된 현재 main의 실제 `af` 바이너리. 제품 코드·정본·동결 제품·배포 설정은 변경하지 않았다.

**권고는 #74의 원래 action 식별·조회 계약을 다음 검증 단위로 진행하고, 그 계약 없이 `continue`를 자동 재시도하는 managed 실행은 보류하는 것이다.** 로컬 직접 재호출과 실제 Temporal Activity 재시도 모두 동일 논리 명령의 재전달로 attempt가 두 번 회전했다. 이것은 #74가 이미 경고한 경계를 실행으로 확인한 결과이며, 기존 대화형 CLI의 새 결함이나 Temporal 자체의 결함을 발견했다는 뜻은 아니다. A/C 중 제품 전체의 승자는 아직 정해지지 않는다.

## 판단의 출발점

| 구분 | 고정 SHA | 이번 사용 |
|---|---|---|
| 현재 main | `76653a015ca33abbc706f0d6d2e417d46ed17531` | 실제 빌드·실험 대상 |
| #74의 비교 시점 | `2db5300ac565f9d5ceded549cbeb708ec8c3db86` | 과거 주장과 코드 차이 대조 |
| Stage C 동결 제품 | `4cb0eb9985d099eadcead62c6ab3f11fea13560c` | 별도 treatment로 보존, 이번 실행 결과를 전이하지 않음 |
| 기존 작업 브랜치 | `2acf052623a0bf4988af75b94a6ea9d268c0a7a7` | T4 미커밋 6파일 보존, 실험 바이너리의 소스가 아님 |

원본 [#468](https://github.com/chonamdoo/agent-flow/issues/468)과 네 댓글, [#74](https://github.com/chonamdoo/agentFlow/issues/74)의 본문·리뷰 및 정정 댓글, 연결 정본·동결 결정을 대조했다. 비교군 소스 부록 세 개는 해당 경계의 탐색 지도로 사용했다. 68개 비교군을 새로 감사하거나 전부 실행하지 않았다. 원문 snapshot은 `sources/`에 보존했다. 상세 읽기 범위와 결정 연결은 [Astra 노트](astra-notes.md)에 있다.

전체 제품 목표는 **선택·분해·병렬·다중 CLI·컨텍스트·검증·개선**이다. 이번 실험은 그중 실행 상태의 재개·재전달만 다룬다. 모델의 작업 선택 능력, 병렬 생산성, 컨텍스트 유지, 실제 업무 정답률을 이 결과로 판정하지 않는다.

[정본 §21의 승인된 재검토 조건](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/docs/design/agent-flow-v2-design.md#L989)은 Temporal을 바깥 scheduler로 평가하고 `af continue`의 멱등성을 확인 대상으로 남긴다. #74 §10.3·10.3a는 이를 더 구체적인 ActionRef/receipt 계약으로 좁힌 제안이다. 기존 비도입 문장을 영구 금지로 읽지 않았다.

#74에 남은 10월 31일의 branch protection·CI 상태는 역사적 snapshot이다. 현재 main의 동결 결정표는 11월 2일 보호 적용과 required check 통과를 기록한다. 과거 finding을 현재 결함으로 재등록하지 않았다.

[Felix Rieseberg의 글](https://felixrieseberg.com/how-to-be-more-ambitious-a-tutorial-for-humans-with-models/) 전문을 읽고, 원자료에서 가정을 반증하며 실행 가능한 외부 판정기를 사용하는 방법을 적용했다. 구체적으로 소스·원시 ledger·SQLite·Temporal history를 수집하고, 주장과 별도로 hash/효과/응답 검사기를 실행했다.

## 선택을 바꾸는 가정과 선택한 경계

| 우선순위 | 미결 가정 | 추천이 바뀌는 관측 |
|---|---|---|
| 1 | 접수된 작업이 같은 host/disk 복구를 기다려도 되는가 | host 소실 중 자동 재개/RTO가 필수이면 bounded local A를 기본 해법으로 둘 수 없다. 실제 C 비교를 앞당긴다. |
| 2 | 재전달이 접수 당시의 action만 조회·실행하는가 | 동일 명령이 다음 action/attempt를 수행하면 A/C 모두 자동 재전달 승인을 보류한다. 이번 실험에서 확인했다. |
| 3 | 효과가 불명확할 때 원래 효과를 조회할 수 있는가 | 원격 효과의 조회·중복방지 identity/보존기간이 없으면 Unknown과 사람의 조정 비용이 필요하다. |
| 4 | 동시성·대기 기간·버전·복원이 실제로 bounded인가 | 장기 버전 호환·partition·공유 소유권이 요구되면 A의 운영 가정과 B/C 비교 비용을 다시 계산한다. |
| 5 | 성공한 업무당 총비용이 개선되는가 | 실패·재시도·검증·사람 개입을 포함한 동일 workload 실측이 반대이면 경제성 추천을 바꾼다. 이번 fixture로는 미측정이다. |
| 6 | 최종 macOS·실제 CLI의 보장이 같은가 | 해당 host에서 격리·종료·복구 계약이 성립하지 않으면 그 capability의 출시를 보류한다. |

실행 경계는 **재개 명령 → 로컬 action 확정 → 성공 응답 유실 → 동일 명령 재전달**로 정했다. 승인 UI·원격 API·모델 동작을 함께 바꾸지 않아 전달기의 책임을 가장 작게 분리할 수 있다. `continue --take-over`는 action 하나의 확정점을 짧게 재현한다. 일반 `continue`에는 정당한 plan 제출이 사이에 들어가는 순서 변경을 추가해 다음 action으로 넘어가는지를 확인했다. 승인 명령 자체의 재인증·만료는 이번 경계 밖이다.

## 제안과 실제 구현의 대응

| 요소 | 실제 상태와 코드 | 의미 |
|---|---|---|
| CLI 인수 | [ContinueOpts/parser](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L327) | run/worktree/take-over/approve/stale-lock 선택. stable command ID·ActionRef 입력 없음. |
| 호출과 현재 상태 | [continue_cmd](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L687) | ledger 읽기→관측→run lock→재읽기→현재 상태의 효과. 순차 재전달을 원래 요청에 귀속하지 않는다. |
| take-over 확정 | [attempt.reserved](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L1003) | 현재 attempt+1, 새 nonce를 기록한다. 이후 cost.call은 별도 append다. |
| 동시 호출 보호 | [read_attempt 비교](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/lifecycle.rs#L794) | 겹쳐 읽은 호출의 회전을 막는다. 먼저 끝난 명령의 순차 재전달은 새 attempt를 읽으므로 이 보호와 다르다. |
| 저장 확정 | [replace_file](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/store.rs#L459), [append_locked](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/store.rs#L524) | single-record tail CAS→임시 파일 write/fsync→rename→directory fsync. 여러 domain fact+command receipt의 batch transaction은 제공하지 않는다. |
| 부분 전이 복구 | [in_open_tail](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/interp.rs#L1346) | 미완료 전이의 기록 결손을 수선한다. 완료된 과거 command의 결과 조회가 아니다. |
| 기존 continue_receipt | [with_receipt](https://github.com/chonamdoo/agentFlow/blob/76653a015ca33abbc706f0d6d2e417d46ed17531/crates/af-cli/src/main.rs#L262) | schema/verb/run/exit를 출력하는 hook용 성공 표지. 저장되지 않으며 원래 command/action에 결속된 receipt가 아니다. |
| ActionRef, resolve_action, command receipt, dispatcher DB | #74 §9–10의 제안 | 이번 main의 제품 구현으로 확인되지 않았다. fixture의 logical ID·SQLite cache는 실험 도구다. |

해당 `interp.rs`, `store.rs`, core `next.rs`는 #74 비교 SHA와 main 사이에 동일하다. `lifecycle.rs`의 차이는 status summary·verify-done·zombie 관측 경로다. frozen 제품이나 기존 T4 브랜치를 실행한 것으로 보고하지 않는다.

`rename` 성공 뒤 directory fsync 실패의 모호성은 코드상 저장 경계로 확인했지만 이번에 I/O 오류나 전원 상실을 주입하지 않았다. 실행한 kill은 대상 `attempt.reserved`의 `replace_ledger` 호출 직전 또는 성공 반환 직후의 **프로세스 SIGKILL**이다. 직후 seam은 file fsync·rename·directory fsync가 완료된 뒤이며, 직전 seam은 해당 기록의 저장을 시작하기 전이다.

## 실제 실행 결과

모든 fixture는 실제 Git 저장소와 `af install --ci`, `af start --composition core-stage1`로 생성했다. ledger를 손으로 만들어 실제 실행인 것처럼 사용하지 않았다. provider·모델 CLI와 외부 업무 서비스 대역은 사용하지 않았다. Python 프로젝트와 plan/SPEC 입력은 합성 workload이며 실제 업무 완료를 요구하지 않는다.

| 실행 조건 | 원래 명령 1회의 기대 | 관측 결과 | 판정 |
|---|---|---|---|
| 정상 take-over | attempt 1→2 | 1→2 | 정상 대조 통과 |
| 완료 후 stdout 응답을 버리고 동일 명령 재전달 | 원래 결과 반환, 회전 1회 | 1→2→3 | 논리 명령 효과 2회 |
| attempt.reserved 저장 직전 kill 후 재전달 | 회전 1회 | 1→2 | 정상 복구 대조 통과 |
| attempt.reserved 저장 직후 kill 후 재전달 | 원래 action 조회, 회전 1회 | 1→2→3 | 논리 명령 효과 2회 |
| 일반 continue 즉시 재전달, 새 입력 없음 | 다음 action 수행 없음 | spec→plan 한 번; 출력은 원래 출력과 다름 | 효과 중복 없음, receipt 재생 보장은 아님 |
| 일반 continue 완료, ACK 유실, 정상 plan submit, 원래 continue 재전달 | plan 상태 유지·원래 결과 조회 | spec→plan→work | 다음 action 실행 |
| 정상 plan submit 뒤 **새** 논리 continue | work로 정상 진행 | spec→plan→work | 정상 대조 통과 |
| 실험용 SQLite cache에 결과 저장 후 ACK 유실 | 저장한 결과 재생 | 회전 1회, 원래 응답 동일 | 제한된 창에서 통과 |
| af 효과 후 cache 저장 전 중단을 모사 | 원래 적용 조회 | receipt 없음→재시도→회전 2회 | DB cache만으로 부족 |
| 실제 Temporal 정상 Activity | 회전 1회 | Activity 1회, attempt 1→2 | 정상 대조 통과 |
| 실제 Temporal에서 성공 완료 보고 유실을 모사 | 원래 action 조회, 회전 1회 | 같은 Activity 2회, attempt 1→2→3, Workflow Completed | 자동 전달 성공과 af 의미적 성공이 다름 |

로컬 9조건을 부모와 Astra가 각각 실행해 18개 trace를 재현했다. 실제 Temporal 2조건을 합쳐 **20개 실제 fixture, af continue 35회, SIGKILL 4회, af replay 20회**다. 실패를 포함한 호출을 분모에서 빼지 않았다. 모든 원본 trace의 hash chain·append prefix·replay·leader 보존을 확인했다.

Temporal은 CLI **1.10.0**, embedded Server **1.32.2**, Python SDK **1.35.0**이다. 다운로드 checksum, 실제 history, 같은 activity/logical-command/argv, 두 af 실행의 exit 0과 ledger를 보존했다. af 완료 뒤 retryable exception을 발생시켜 성공 보고를 잃게 한 실험이다. 패킷 드롭·Temporal worker kill·production HA·Rust SDK 통합 시험은 아니다. 로컬 cache는 A의 제품 구현이 아닌 시험 대역이다. 둘 다 **제안된 안전한 A/C adapter의 구현 검증**으로 세지 않는다.

사건의 원자료는 `runs/local-1/<case>/events.jsonl`, `commands/`, `snapshots/`와 `temporal/case-*/temporal-artifacts/`에 있다. cache의 DB/WAL/SHM와 조회 행은 `db-after-loss/`에 저장했다. Temporal 서버는 정상 종료했고 `server.sqlite` integrity_check가 `ok`였다. active 서버나 모델 worker는 남겨두지 않았다.

## 모델에서 좁힌 추가 수용 조건

[protocol_model.py](protocol_model.py)는 **29개 순차 trace와 4개 지정 interleaving**을 실행한다. 모든 가능한 동시 실행에 대한 정형 증명은 아니다. effect는 로컬 attempt 회전 사실 하나로 한정하며, abstract atomic step을 실제 af가 제공한다고 가정하지 않는다.

초기 약한 모델은 효과와 원래 명령 receipt를 원자적으로 기록하면 순차 crash 창을 통과했다. Astra의 독립 검토가 다음 두 반례를 추가했다.

1. A를 action 1에 접수→효과 전 crash→정상 B가 action 1 실행→A 재전달. 접수 시 ActionRef를 고정하지 않은 모델은 A를 action 2로 옮겼다. **명령 접수 시점부터 원래 대상이 불변이어야 한다.** 이미 다른 명령으로 넘어갔다면 Superseded 등으로 조정해야 하며 임의의 다음 action을 실행하면 안 된다.
2. A 접수→효과 전 crash→같은 ID에 다른 payload 재전달. 완료 receipt에서만 digest를 검사하는 모델은 이를 허용했다. **pending 상태부터 ID와 정규화 인자의 결속을 검사해야 한다.**

수정한 `bound_origin` 모델은 원래 digest/action을 접수 시 저장하고, 완료된 요청에는 원래 결과, 아직 미적용인 오래된 대상에는 Superseded, 변경 인수에는 Conflict를 반환해 해당 trace들을 통과했다. 약한 모델은 실패 대조로 보존했다. 이는 제안의 수용 조건을 구체화한 결과이며 제품 구현 통과가 아니다.

`intent_unknown` 모델은 모호한 중간 상태를 Unknown으로 남겨 중복을 막지만 자동 복구를 끝내지 못한다. 안전하게 멈추는 것과 정상 작업을 재개시키는 것은 다른 조건이다. current af의 `resolve_action` Unknown API는 미구현이므로 제품의 Unknown 보존을 시험했다고 쓰지 않는다. 외부 발송·배포·결제의 exactly-once는 이 로컬 모델에 포함되지 않는다.

## 외부 판정과 측정의 한계

생산자 harness의 보고만 사용하지 않았다. [adversarial_raw_check.py](adversarial_raw_check.py)는 af/harness를 import하지 않고 raw JSON/hash/효과 delta/응답 결속을 확인한다. 실제 로컬·Temporal 정상 trace 2개를 받아들이고, 각 trace에 적용한 6가지 변형을 모두 거절했다: valid-hash 중복 효과, 항상 no-op, 허위 run.done, hash 위조, 오래된 효과를 가리키는 응답, 다른 run 응답. **원시 증거 변형 12/12 탐지**이며 제품 소스 mutation coverage 수치는 아니다.

| 판정 항목 | 결과 | 적용 범위 |
|---|---|---|
| contract_false_done | 실제 trace에서 0; 허위 done 변형 탐지 | 완료 요건에 도달하지 않은 이 fixture에서 done이 생기지 않음 |
| outcome_false_complete | 미측정/null | 실제 업무 완료·독립 업무 oracle을 실행하지 않음 |
| false_block | 정상 대조의 요구한 전진은 성공; no-op 변형 탐지 | 전체 제품의 정상 작업 성공률을 측정한 것은 아님 |
| 논리 명령 중복·다음 action 실행 | 위 실패 조건에서 재현 | 앞으로의 managed 자동 재전달 계약에 대한 반례 |
| Unknown 보존·원래 ActionRef 조회 | 지정 모델 trace에서만 검사 | 실제 제품 resolver 검증은 미완료 |

기존 cost.call의 미관측 usage는 null로 유지했다. 이 실험에서 모델/provider 프로세스 호출은 0회지만, host 비용의 관측 결측을 비용 0으로 바꾸지 않는다. [metrics.json](metrics.json)은 실패·재시도·replay 검증·setup을 포함한 로그별 subprocess 시간과 호출 수를 제공한다. 개발·Astra 검토·환경 기동·사람 조정·호스팅 청구 비용은 미측정으로 남겼다. trace 중 사람의 복구 개입은 0회였지만 운영 환경의 조정 비용을 추정할 근거는 아니다. 지연/TCO/생산성의 A/C 우위는 판정하지 않는다.

환경은 Linux x86_64, Rust 1.97.0, Python 3.12.14, Git 2.52.0이다. Landlock syscall은 ENOSYS다. 이번 경계는 sandbox-dependent verify/reviewer를 실행하지 않아 이 환경 제약과 무관하게 재현됐다. 최종 macOS, 실제 host CLI, physical power loss, dirfsync 오류, old-worker 종료, HA·복원·인증·장기 SLO는 미검증이다.

## 진행과 보류 권고

| 대상 capability | 처분 | 최소 변경 범위와 운영 부담 | 추천을 뒤집을 증거 |
|---|---|---|---|
| 원래 command/action을 조회하는 계약 | **진행** — 다음 설계·검증 단위 | managed 경계에 immutable command ID·인수 digest·ActionRef·원래 receipt·상태별 resolve 규칙. 기존 foreground 의미는 유지. 접수/보존/조회/upgrade 비용 발생. | 같은 계약을 이미 제공하는 구현이 raw crash/interleaving 시험을 통과한다면 새 구현 범위를 줄임. |
| 단순 `continue` 자동 재시도 연결 | **보류** | 실행기와 관계없이 이번 반례를 차단할 run-side 계약이 먼저 필요. SQLite receipt cache만 붙이는 안은 수정. | 원래 결과 조회와 다음 action 비실행을 실제 코드에서 통과하고 Unknown의 운영 출구까지 검증. |
| bounded local A | **조건부 진행** — local contract prototype 수준 | 같은 host/disk 복구 대기를 허용하는 profile일 때 후보. DB/ledger의 분리된 확정점, restore, 지표, quota를 소유해야 함. | 자동 host-loss failover/RTO가 필수이거나 총비용 실측이 불리하면 C 평가를 우선. |
| Temporal C | **조건부 진행** — 필요한 profile에서 평가 | durable delivery를 맡길 수 있으나 af 의미·효과·worker 소유권은 별도 계약. 이번 Python devserver를 production 통합으로 확대 해석하지 않음. | 동일 af 계약을 갖춘 native adapter와 worker-death/복원/SLO 시험, 운영 비용 자료가 확보되면 도입 판단 가능. |
| 자체 분산 B | **보류** | 분산 소유권·fencing·복원·upgrade·운영 전체를 직접 맡는 추가 근거 없음. | 확정 요구를 C가 충족하지 못하고 직접 소유의 비용/운영 우위가 동일 조건에서 입증됨. |

다음 제품 변경이 승인될 경우 영향 경계는 우선 managed 호출 admission/실행/resolve, `af-core`의 command/effect schema와 reader, `af-cli`의 기록·저장·원래 결과 조회, 그에 대한 guard다. legacy `continue_receipt`를 durable receipt로 재해석하거나 ledger를 SQLite로 전면 이주할 이유는 이번 결과에 없다. 다단계 효과는 각 fact에 origin을 결속하고 중간 상태를 조회해야 한다. 이를 한 번의 전체 `continue` transaction으로 가정하지 않는다.

검증 종료 조건은 다음과 같다: 같은 ID·인수·ActionRef의 재전달은 원래 receipt를 반환하거나 명시적 미확정/종료 상태를 유지하며, 다른 정상 명령이 사이에 들어와도 다음 action을 수행하지 않는다. receipt 전후에 인수 변경을 거절하고, 실제 crash 창에서 중복이 없으며, 새 정상 명령은 진행해야 한다. 외부 효과가 있으면 그 시스템의 조회/중복방지 기록을 추가 판정기로 사용해야 한다.

**완료된 것은 현행 코드의 경계 재현, 실제 전달기 비교, 모델 반례·판정기 검증과 이 보고서다. #74 정본 반영·제안 구현·제품 통합·출시 검증은 수행하지 않았다.**

## 재검증

[재현 안내](REPRODUCE.md), [Astra 최종 검토](astra-final-audit.md), [Temporal 실행 안내](temporal/README.md), [원시 판정 결과](adversarial-raw-results.json), [모델 결과](model-results.json)를 함께 사용한다. 모든 성공/실패 판정은 명시한 fixture와 고정 SHA에 한정한다.
