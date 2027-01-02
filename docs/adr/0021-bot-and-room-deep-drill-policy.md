# ADR-0021: 봇 & 그룹 대화 딥 드릴(Deep Drill) 공통 UI 및 엣지 케이스 정책

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-04
- **적용 범위**: `server-rs` (`af-desk-db`, `af-desk-server`), Mac GPUI (`desk-protocol`, `desk-gpui`), Android, iOS

---

## 1. 배경

기존에는 전용 `딥 드릴` 봇(`slug == "deep-drill"`, `executionMode == "rewrite_and_execute"`)만 2단계 실행(Pass 1 질문 정리·프롬프트 재작성 → Pass 2 재작성 프롬프트 실행)을 수행했다.

모든 봇에 `딥 드릴` 토글을 공통 기능으로 확장할 때 다음 세 가지 충돌을 사전에 차단해야 한다.

1. `slug == "deep-drill"` 하드코딩 때문에 전용 봇에서 토글을 OFF로 내려도 1-pass 전환이 불가능한 모순.
2. 그룹 대화(Room) 멀티홉 실행 중 봇마다 매 홉 2-pass를 돌릴 경우 발생하는 호출 폭증·안건 이탈·이중 재작성(딥드릴의 딥드릴).
3. 백그라운드 정기 실행 목적인 스케줄·감시 전용 봇이 그룹 대화 멤버로 초대되어 대화 흐름·세션이 오염되는 문제.

---

## 2. 결정 사항

### 2.1 모든 봇 공통 UI & 초기값 정책

- **1:1 봇 대화**: 모든 봇 입력창에 동일한 `딥 드릴` 토글을 제공한다.
  - 일반 봇: 초기값 **OFF**.
  - `executionMode == "rewrite_and_execute"`(전용 `딥 드릴` 프리셋 봇): 초기값 **ON**.
  - 모든 봇에서 사용자가 턴 단위로 ON/OFF를 전환할 수 있으며, 클라이언트는 `POST /api/bots/:id/messages`에 `deepDrill: true | false`를 명시적으로 전달한다.
  - 서버는 요청의 `deepDrill` 값을 `deepDrillOverride`로 옮기고, `is_deep_drill_bot`은 이 값을 가장 먼저 본다. 요청에 값이 없을 때만 봇의 `executionMode`와 `slug`를 본다. 봇에 저장된 `executionMode == "single_pass"`만으로는 `deep-drill` 전용 봇이 꺼지지 않는다.
- **그룹 대화(Room)**: 입력창에 동일한 `딥 드릴` 토글을 제공하며 초기값은 항상 **OFF**다.
- **1:1 ↔ 그룹 상태 격리**: 1:1 봇 대화에서 켜둔 토글은 해당 1:1 입력창 로컬 상태로만 유지하며 그룹 대화로 전파하지 않는다.
- **예약 스케줄**: 루틴의 `deepDrill` 값을 따른다. 값이 없으면 루틴의 `executionMode`, 그것도 없으면 봇의 실행 방식을 따른다(`server-rs/crates/af-desk-server/src/schedule.rs`). 새 루틴의 초기값은 앱마다 다르다. Web과 Mac은 꺼진 채로 시작하고, 문장으로 적은 일정에 딥 드릴 요청이 있을 때 켠다.

### 2.2 그룹 대화(Room) 4-케이스 정책 매트릭스

| 케이스 | 그룹 입력창 `딥 드릴` 토글 | 멤버 중 딥드릴 프리셋 봇 포함 | 동작 |
|---|---|---|---|
| **1** | OFF | 없음 | 전원 1-pass |
| **2** | OFF | 포함됨 | 초대된 딥드릴 봇의 **체인당 첫 발언 1회만 2-pass**, 이후 같은 체인의 재방문 홉 및 다른 딥드릴 봇은 1-pass |
| **3** | ON | 없음 | **입구(Hop 0)에서 1회만** 질문 정제(Pass 1, `NoTools`) 후, 모든 멤버 홉(Hop 1..N)은 정제된 프롬프트로 1-pass |
| **4** | ON | 포함됨 | 초대된 **딥드릴 봇을 Hop 0 정제 담당으로 최우선 지정**해 1회 정제하고, `chain_deep_drill_used = true`를 설정해 Hop 1..N에서는 딥드릴 봇 포함 전원 1-pass(이중 재작성 차단) |

### 2.3 엣지 케이스 정책 6가지

1. **스케줄·자동화 전용 봇 그룹 초대 차단**
   - `kind ∈ {schedule, scheduler, routine, automation, watch}`, 스케줄/감시 전용 `slug`/`originTemplateId`/`role`, 또는 `state == archived` 봇은 `roomEligible = false`로 분류한다. *(과거 `estopped` 상태는 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지하며 먼저 제거하지 않고, PR 3 1회성 이행 시 `paused`로 전환된다.)*
   - 서버(`server-rs/crates/af-desk-db/src/rooms.rs`의 `validate_room_members_tx`)는 `roomEligible == false` 봇이 멤버에 포함되면 `400 room_member_not_eligible`로 거부하고, Mac GPUI·Android·iOS 그룹 멤버 선택 UI에서도 제외한다.
   - 일반 대화형 봇에 루틴이 1~2개 연결된 경우는 그룹 초대를 허용하되 스케줄 실행과 그룹 턴을 독립 유지한다.
2. **체인당 2-pass 총량 상한 = 1회**
   - 딥드릴 봇이 2명 이상 초대되어도 하나의 그룹 체인에서 2-pass(또는 Hop-0 정제)는 최대 1회만 실행한다.
3. **Pass 1 도구 금지 & 쓰기 승인 카드 유지**
   - 모든 딥 드릴 Pass 1(1:1 및 그룹 Hop 0)은 `ToolProfile::NoTools`로 고정한다.
   - 그룹 턴 중 쓰기·외부 부작용 작업은 기존처럼 `ActionProposal` 승인 카드를 거친다.
4. **직접 `@멘션` + 그룹 `딥 드릴` 토글 조합**
   - `딥 드릴 ON` + `@특정봇`: Hop 0 1회 정제 후 멘션된 그 1명에게만 정제 프롬프트를 전달한다(`targeted_single` 유지).
   - `딥 드릴 OFF` + `@딥드릴`: 멘션된 1명이 2-pass 수행 후 종료한다.
5. **실행 중 멤버 상태 변화 방어**
   - `archived` 봇은 초대 단계에서 차단하며(레거시 `estopped` 상태는 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지하고 이행 시 `paused`로 전환), 체인 진행 중 정지·인증 오류는 방 전체를 깨지 않고 안전 종료/안내를 남긴다.
6. **재귀 딥드릴 차단**
   - `chain_deep_drill_used == true` 상태에서는 동일 체인 내 후속 홉의 2-pass 재진입을 차단한다.

---

## 3. 검증 기준

- 단위·통합 테스트: `is_deep_drill_bot` 오버라이드, `room_member_not_eligible` DB 검증, 그룹 4-케이스 및 체인 상한 1회 검증.
- 크로스 플랫폼 실측 QA: Mac GPUI, Android 에뮬레이터, iOS 시뮬레이터에서 1:1 딥드릴 OFF/ON, 그룹 딥드릴 OFF/ON, 스케줄 전용 봇 초대 제외를 실동작으로 검증한다.
