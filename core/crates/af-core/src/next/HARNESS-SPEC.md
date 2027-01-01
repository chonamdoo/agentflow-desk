# 제어기 하니스 명세 (2026-11-15)

`next(ledger)`와 `recovery` 분류를 실제 코드 위에서 전수·경계 검사하는 하니스가 확인하는 성질이다. 각 성질은 출처(설계
정본 `docs/design/agent-flow-v2-design.md` = D, `docs/design/proposals/parallel-fanout.md` = PF)를 단다. 하니스는 이
명세를 검사할 뿐 정하지 않는다. 명세와 코드가 어긋나면 코드를 고치지 않고 RED로 보고한다. 사전등록·결과는
`HARNESS-PREREG.md`.

## 용어

- **상태**: 원장 레코드 열(그리고 하니스가 아직 쓰지 않은 사건 집합). Decision = `State::decide()`.
- **Σ′ 사건**: D §4.3 INV-9의 Σ′ = `status`·`continue [--approve] …`·사용자의 자기 leader·bound int ws에 대한 git 동작.
  하니스에서: `LeaderAck`(`continue --approve`), `IntRestore`(int ws git 복원), 그리고 `continue`가 하는 일(제어기
  진행·수거). 여기에 **이미 관측된 delta의 `spec confirm`**(PF §10.5 복구 안내 문단이 반례로 쓰는 출구)을 더한 것이 복구
  알파벳 **A**다. 새 SPEC 편집(새 요구)과 새 leader 편집·int 이동은 A에 넣지 않는다(새 입력이지 복구 동작이 아니다).
- **환경 사건**: worker 종료·수거(살아 있는 run에 언젠가 반드시 오는 일). 모든 연속에 허용한다.

## 성질

"(사후)" 표시는 변이 시험 결과를 본 뒤 더한 성질이다(PREREG §6.4).

| id | 성질 | 출처 |
|---|---|---|
| S1 결정성 | 같은 원장 → 같은 Decision. (a) 같은 prefix에서 `decide()` 두 번 같음, (b) 레코드를 하나씩 `apply`한 상태와 `fold(prefix)`의 Decision 같음, (c) `column()`의 Decision 열 해시가 두 번 같음(재실행 해시), (d) `recovery::of_decision`도 같은 원장에 같은 값 | D §4.3 INV-1·INV-2, `next.rs` `decide_read`·`column` |
| S2 INV-4 | 어느 prefix에서도 한 task의 running generation(`managed.allocated`가 있고 `quiescent: true` stop receipt가 없음 — `State::running_generation`과 같다) ≤ 1, 앞 generation이 도는 동안 같은 task의 예약·launch 없음 | D §4.3 INV-4, PF §10.2·§10.3 결정 2(연기) |
| S3 취소 미채택 | `attempt.cancelled`된 attempt는 `task.published`·`task.evidenced`·`integration.merged`를 갖지 않는다 | PF §10.3 결정 2 |
| S4 done의 SPEC | 확인이 있으면 `run.done`의 tree는 최신 확인 rev(≥ 2)의 SPEC artifact를 담는다 | PF §10.3 결정 4 |
| S5 launch 상한 | launch 수 ≤ (1+`max_plan_revs`)×(1+`max_revisions`+`max_revision_acks`)×task 수×(1+`max_attempts`+`review_rounds_max`) | PF §10.4 결정 5, orchestrate-mode §3 |
| S6 INV-9 (resume 층) | `of_decision`이 `ResumeClosed`면 A의 사건 하나 또는 환경 사건 하나가 Decision을 바꾼다 | D §4.3 INV-9, `recovery.rs` |
| S7 진행성 | 사유 없는 정지 없음: 도달한 어느 상태도 `wait(no_handler)`가 아니고, 사건을 다 쓴 끝 상태는 `done`이거나 `of_decision`이 `AbortOnly`인 blocked다(`ResumeClosed`나 대기에서 멈추지 않는다) | D §4.3 INV-9("이름 없는 상태 0"), PF §3.7 |
| S8 표시 건전성 | (적용: `managed_unknown_unproven`이 거짓이고 `bundle.pinned`가 있는 상태 — PREREG §6.3) `of_decision`이 `AbortOnly`면 A ∪ 환경 사건의 어떤 연속으로도 `run.done`에 닿지 않는다(닿으면 반례 "전진 가능한데 abort-only"). 반대 방향: `ResumeClosed`면 S6이 성립하고, `run.done`에 못 닿는 `ResumeClosed` 상태는 그 연속의 끝이 S7대로 `AbortOnly`여야 한다(사유가 하나씩 보인다: PF §10.5). 개수는 보고한다 | PF §10.5 "복구 안내"·"abort-only는 Decision이 unknown_unresolved일 때만", D §4.3 INV-9 |
| S9 차등 | active가 fan_out일 때 bound plan의 각 task t: `State::provider_closed()` ∋ (t, n) ⇔ `instance(t)`(= `instance_work`)가 `blocked(unknown_unresolved)`이고 t의 최신 예약 attempt n이 `task.unknown{provider_error}`로 닫혔으며 게시·실패·취소가 없다. fan_out이 아니면 `provider_closed()`는 비어 있다 | PF §10.5 마지막 두 항("instance_work와 같은 기준을 별도로 구현… 어긋나면 안 된다") |
| S10 오류 worker 미게시 | 같은 (task, attempt)에 공급자 보고(`provider_reported`) worker `provider.error`와 `task.published`가 함께 있지 않다. crash 주입(아래)에서도 — 원장에 오류가 끝내 기록되지 않았더라도 그 worker가 오류를 냈으면 후보가 아니다 | PF §10.5 규칙 1·"남은 틈" |
| S11 손상 꼬리 | 마지막 줄이 부분만 쓰인 원장(줄 끝 없음 또는 줄 중간 절단)의 Decision은 `ledger_corrupt`이고 더 짧은 run의 Decision이 아니다 | `next.rs` `decide_read`("damage is never read as … a shorter run"), D §4.3 INV-6 |
| S12 닫힌 가지 보류 | `provider_closed()`가 비어 있지 않으면 `spawnable()`은 비고 Decision은 `spawn`·`done`이 아니다 | PF §10.5 규칙(비소비), §3.3 |
| S13 비 UU 무덮어쓰기 (사후) | Decision이 `unknown_unresolved`가 아닌 Blocked이면 `of_decision`은 그 사유 자신의 class·exits다(`classify`); `unknown_unresolved`이고 `managed_unknown`이 거짓이어도 같다 | PF §10.5 복구 문단 |
| P3 수거 규칙 대조 (사후) | `generation_kept` = 하니스 사본 규칙 | PF §10.3 결정 1, §10.4 |
| P4 취소 대조 (사후) | `cancel_due` = 최신 확인 전에 할당된 연기 회전 | PF §10.3 결정 2, §10.4 |
| P2 category (사후) | S9의 닫힌 가지 category = 같은 attempt의 첫 공급자 보고 worker 오류, 없으면 Unknown | PF §10.5 |

## crash 주입

- 레코드 경계 절단: 도달한 모든 원장의 모든 prefix(서로 다른 prefix는 한 번씩)에서 S1·S2·S9·S10·S12(사후: S13·P3·P4·P2 category)를 검사한다(crash 직후
  다음 `continue`가 보는 원장).
- supervisor crash: 같은 attempt의 `managed.stopped` 뒤 `provider.error`·`worker.exited` 앞에서 끊고 그 뒤를 버린 원장으로
  수거가 이어지는 경우. af-core는 수거 규칙을 갖지 않으므로(af-cli `collect_branch`) 제품 판정은 e2e로 한다.
- 부분 쓰기: 봉인한 원장 바이트의 마지막 줄을 여러 위치에서 자른다(S11).
- 실제 원장 씨앗(`harness_seeds`): 1500레코드 이하 원장은 모든 prefix, 넘으면 표본 prefix(줄마다 `prefixes_sampled`로 보인다).

## 탐색 경계 (하니스 모형)

- 그래프 `parallel@1`, task 2개(t1, t2), 정책 핀은 기존 하니스와 같다. SPEC delta는 S1(→t1)을 바꾸는 것과 (시나리오 D)
  S2(→t2)를 바꾸는 두 번째 것뿐이다. plan만의 개정(같은 SPEC rev의 C2)·rework·review request-changes·verify red·통합 충돌·
  orchestrate는 모형 밖이다(보고서의 "탐색하지 못한 조합").
- 제어기·host의 그 밖의 행동은 `continue`가 하는 대로(결정적)이고 사건 사이에 모두 일어난다.
