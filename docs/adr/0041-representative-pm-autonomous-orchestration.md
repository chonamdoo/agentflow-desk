# ADR-0041: 대표 PM 자율 위임 오케스트레이션 — Option A (모델별 능력 판정 + 단일 경계 Class B 조사 하네스)

- **상태**: 채택 (Accepted). D22 S0-Models(`#3727`, `b4aafd72c6`) 형식 검증 완료, D22 S0-Contract 계약·DTO·공용 fixture 확정.
- **날짜**: 2026-12-26
- **기준 커밋**: `5644f3df5c` (`origin/main` 대조)
- **적용 범위**: `design/SPEC/CONTRACTS.md`(§18.4·§28·§28.1·§33·§33.1·§53·§54), `design/SPEC/M2.md`(C16), `server-rs/crates/af-protocol/src/pm_delegation.rs`, `design/fixtures/pm-orchestration/v1/`, 후속 구현(`D22 S2b` `CapabilityId::SessionsPmAutoDelegation` 등록 및 `routes_batch3/pm_assist/` Class B 격리)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0033`](0033-agent-shapes-measurement-first-adoption.md), [`ADR-0039`](0039-provider-neutral-coding-workers.md)

**결정 한 줄:** 대표 PM의 턴 범위 읽기 전용 조사는 모델별 능력 서술자(`orchestration`) 판정과 단일 조정 주체 상호배제(`native_spawn_enabled + desk_spawn_enabled <= 1`)를 따르는 Option A로 연다. 능력·근거가 `unknown`이면 사람 승인 여부와 무관하게 `direct_only`로 fail-closed하며, `K >= 2` 관리형 코딩·작업 세션은 기존 `plan_slices -> 사람 승인 -> 호스트 시작` 경로를 그대로 유지한다.

---

## 1. 배경과 문제

- 프로젝트 PM 세션은 사용자 질문에 답하기 전에 저장소나 문서를 읽기 전용으로 빠르게 확인해야 할 때가 있다.
- 기존 `CONTRACTS.md` §54는 관리형 작업 세션과 코딩 run(`K >= 2`)에 대해 프로바이더 내장 병렬 기능 사용을 금지한다.
- 그러나 모델마다 내장 병렬 조사 제어 수준이 다르다. 프로바이더 이름 분기(`ADR-0013 §2.8`) 없이, 호스트와 네이티브가 동시에 자식을 띄우는 이중 조정과 제어 없는 백그라운드 실행을 막는 계약이 필요하다.

## 2. 대안 비교

| 대안 | 영향 범위 | 장점 | 단점·위험 | 판정 |
|---|---|---|---|---|
| **Option A. 모델별 능력 판정 + 단일 경계 Class B `consult_read_only` (채택)** | `CONTRACTS.md`, `M2.md`, `af-protocol/src/pm_delegation.rs`, 공용 fixture 5종, 후속 `routes_batch3/pm_assist/` | 이중 조정(`native + desk`)을 구조적으로 차단한다. `unknown`을 무조건 `direct_only`로 닫는다. `AFDESK_B_OFF=1`로 Class B 조사 하네스를 즉시 격리·삭제할 수 있다 | 모델별 능력 검증과 바인딩 변경 재검증이 필요하다 | **채택** |
| **Option B. 모든 PM 턴에서 네이티브 병렬 위임 일괄 금지** | 기존 §54 유지 | 계약 추가가 적다 | 제어 가능한 네이티브 병렬 모델을 활용하지 못하고, 모든 모델에 호스트 보완을 강제해야 한다 | 기각 |
| **Option C. 호스트 승인 없이 네이티브와 Desk 조사 병행 허용** | 실행기·중단·예산 전반 | 초기 구현이 단순해 보인다 | 중복 자식 실행, 권한·예산 초과, 중단 후 고아 자식, 보드 상태 혼선이 생긴다 | 기각 |

## 3. 결정

1. **단일 조정 주체 상호배제.** 모든 PM 턴은 `native_spawn_enabled + desk_spawn_enabled <= 1` 불변식을 만족해야 한다.
   - `native_exclusive`: `mode == native_swarm`, 신뢰된 근거(`live_model` 또는 `verified_descriptor`), 바인딩 유효, 필수 5대 제어(`canBlockNativeSpawn`, `inheritsParentPermissions`, `enforcesBudgetCap`, `observableProgress`, `cancelsWithParent`) 모두 `true`일 때만 연다. 이 턴에서는 PM 자율 위임 도구를 0개 노출한다.
   - `host_exclusive`: `mode`가 `single_agent_harness_eligible`이거나(`canBlockNativeSpawn == true`인) `native_subagents`이고, 신뢰된 근거·유효 바인딩·호스트 채널 준비·Class B 활성 조건을 모두 채울 때만 연다. 이때만 선택적 6번째 PM 도구 `consult_read_only`를 노출한다.
   - `direct_only` / `denied`: 정책·역할·예산 실패는 `denied`, 비사용자 출처·`unknown`·바인딩 변경·제어 미검증·`AFDESK_B_OFF=1`(호스트 대상)은 `direct_only`로 닫는다. `AFDESK_B_OFF=1` 등 호스트 보완 비활성 시 공개 와이어 사유는 `HostHarnessDisabled`(`"host_harness_disabled"`)를 반환해 Class A 코어(`af-protocol`)에 내부 `class_b` 용어를 노출하지 않는다(`ADR-0002` §2.3).
2. **Fail-closed `Unknown`.** `orchestration` 필드 누락·모르는 값·`candidate` 근거·바인딩 불일치는 `human_approved == true`라도 무조건 `direct_only`(spawn 0, PM 도구 0, `childAutonomyCap: 0`)로 닫는다.
3. **`consult_read_only` 경계.** 턴 범위 읽기 전용 조사만 수행하며 영속 작업 세션·카드·워크트리·코딩 run을 만들지 않는다. 초기 상한은 `maxDepth: 1`, `maxChildren: 2`, 응답 예산 `<= 4,096 B`다. 4-힌트 `annotations`는 모두 `false`(`readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`)로 선언한다.
4. **기능 표지 예약과 분리.** `sessions.pm_auto_delegation`(`routes: []`, 기본 `Unavailable(Disabled)`)은 `sessions.pm_work_tasks`와 별도 표지로 예약한다. 이 S0-Contract 단계에서는 `capabilities.rs`에 아직 등록하지 않고 후속 `D22 S2b`에서 타입 생성과 함께 등록한다.
5. **관찰·제어 신호 비권한화.** `liveSubagentStream`(§33)과 `subagentStop`(§33.1)은 관찰·제어 신호일 뿐 자율 위임 권한을 뜻하지 않는다. 개별 취소 미지원 시 개별 정지 버튼은 숨긴다.
6. **관리형 코딩·작업 세션 무변경.** `K >= 2` 쓰기·관리형 작업은 기존 `plan_slices -> 사람 승인 -> 호스트 시작` 경로와 `run.done` 완료 판정만 사용한다.

## 4. 형식 모델 검증 근거 (D22 S0-Models, `#3727`, `b4aafd72c6`)

| 호스트 모델 | 하위 모듈 | 탐색 규모 | 기준 설계 | 도달 가능성 | 변이 검출 |
|---|---|---|---|---|---|
| `abort_model` | `design/model/src/bin/abort_model/d22_orchestration.rs` | 상태 `965`, 전이 `2,028` | 반례 `0`, 순환 `0` | `6 / 6` | `12 / 12` (`D22A1`–`D22A9`, `L_D22A`) |
| `gates_model` | `design/model/src/bin/gates_model/d22_gates.rs` | 상태 `254`, 전이 `465` | 반례 `0`, 순환 `0` | `5 / 5` | `10 / 10` (`D22G1`–`D22G7`) |
| `policy_model` | `design/model/src/bin/policy_model/d22_policy.rs` | 입력 `368,640` | 반례 `0` | — | `12 / 12`, 성질 `8 / 8` (`D22P1`–`D22P8`) |
| `swarm_board_model` | `design/model/src/bin/swarm_board_model/d22_board.rs` | 상태 `840`, 전이 `3,338` | 반례 `0`, 순환 `0` | `6 / 6` | `9 / 9` (`D22S1`–`D22S7`) |
| `pm_work_tasks_model` | `design/model/src/bin/pm_work_tasks_model/d22_work_tasks.rs` | 상태 `1,541`, 전이 `3,711` | 반례 `0`, 순환 `0` | `6 / 6` | `10 / 10` (`D22W1`–`D22W9`) |

합계 5개 모델, 반례 `0`, 변이 검출 `53 / 53` (`100%`)이다.

## 5. Class A / Class B 경계, 측정 게이트 및 Unship 조건

[`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md) §2.3과 [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md) §2.5–2.6에 따라 영구 코어(Class A)와 삭제 가능 보완(Class B)을 단일 경계로 분리한다.

| 부류 | 대상 | 격리·해제 방법 |
|---|---|---|
| **Class A (영구 유지)** | 모델별 능력 검증·`unknown` fail-closed, 단일 조정 주체 상호배제, `provenance == user` 출처·역할·예산·`estop_epoch` 검사, `plan_slices` 승인 경로, `run.done` 완료 진실, `af-protocol/src/pm_delegation.rs` 검증 | 상시 유지. `AFDESK_B_OFF=1`에서도 생략하지 않는다 |
| **Class B (삭제 가능)** | `routes_batch3/pm_assist/` 단일 경계 하네스, `consult_read_only` 6번째 PM 도구 노출·호스트 턴 범위 조사 자식 실행, 선택적 호출 유도 프롬프트 | `AFDESK_B_OFF=1` 또는 `sessions.pm_auto_delegation` 비활성 시 즉시 0도구·0spawn으로 차단한다 |

- **측정 게이트 (`ADR-0033` §4~§5 기준, P5 게이트):** 운영 개방 전 관찰 전용 측정으로 조합별 유효 요청 수, 발화 수, 안전 위반 수, 중단 후 잔존 자식 수, 토큰 비용을 기록한다. 측정 결과가 없는 조합은 `candidate`로 두고 `native_exclusive`나 `host_exclusive`를 열지 않는다.
- **Unship 조건 (`ADR-0002` §2.3, `ADR-0023` §2.5–2.6):** 30일 연속으로 조합별 유효 요청 `30`건 이상에서 발화 `0`건이고 안전 위반 `0`건이 확인되면(또는 모든 대상 모델이 Class A 제어 조건을 충족한 네이티브 모드를 기본 제공해 호스트 조사 보완이 불필요해지면), Class B `routes_batch3/pm_assist/` 하네스를 단일 diff로 제거하고 `ADR-0023` §2.6 이력에 근거를 기록한다.

## 6. 미확인 사항

- `[미확인]` 실제 프로바이더·모델별 5대 네이티브 제어(`canBlockNativeSpawn`, `inheritsParentPermissions`, `enforcesBudgetCap`, `observableProgress`, `cancelsWithParent`)와 개별 취소 실측 결과(소유자 승인 실측 전까지 `unknown`).
- `[미확인]` `consult_read_only` 도입 전후의 PM 조사 품질·지연·토큰 비용 실측치(`ADR-0033` 측정 게이트 대상).
