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

## 7. 제공자가 달라도 같은 PM 흐름 (2027-01-01 보충, `#4835`)

**결정:** 보드는 하나, 실행 방법은 둘이다. PM에게 나눠 달라고 하면 어느 제공자에서도 앱의 작업 계획이 된다(우리 팀). 사용자가 `/swarm`을 직접 치면, 내장 팀을 끝까지 관찰하고 멈출 수 있다고 확인된 제공자에서만 그대로 전달한다. 제공자의 모델이 스스로 나눈 일은 그 팀의 상태를 읽어 같은 보드에 하위 작업으로 보인다(제공자 팀). 뒤의 것은 완료로 세지 않는다. §1~§6의 읽기 전용 조사 예외는 그대로다. 계약은 `CONTRACTS.md` §18.4·§33·§33.3·§53.8·§54.7·§54.8·§54.10이다.

### 7.1 지금 상태 (`cd741a3c06`, 코드와 설치된 CLI의 도움말)

| | Claude | Codex | `agy` 1.6.7 | Grok |
|---|---|---|---|---|
| PM·홈의 내장 위임 | 막힘. 도구가 `Read,Grep,Glob`뿐(`server-rs/crates/af-desk-server/src/providers/claude.rs:1676`) | 막힘. 시작 인자 둘(`server-rs/crates/af-desk-server/src/providers/codex.rs:645`) | **안 막힘.** 끄는 인자가 없음. `/swarm`도 그대로 전달(`server-rs/crates/af-desk-server/src/agy_acp.rs:1922`) | 막힘. `--no-subagents`(`server-rs/crates/af-desk-server/src/providers/grok.rs:983`) |
| PM 도구 | 됨 | 됨 | macOS 샌드박스가 켜지면 됨 | **안 됨.** 읽기 전용이면 MCP도 꺼짐(`server-rs/crates/af-desk-server/src/providers/grok.rs:984`) |
| 비개발 작업 | 됨 | 됨 | 위와 같은 조건 | 안 됨. `#4797` |
| 개발 작업 | 됨 | 됨 | 안 됨 | 안 됨 |
| 자식 하나만 멈춤 | 됨(버전 조건) | 안 됨 | 안 됨 | 안 됨 |
| 내장 작업 관찰 | 됨 | 됨 | 안 됨 | 안 됨 |
| 새 능력 값(팀 / 스스로 시작 / 끄기) | `subagents` / `yes` / `tool_list` | `subagents` / `yes` / `launch_flag` | `team` / `yes` / `none` | `subagents` / `unknown` / `launch_flag` |

- `evaluate_pm_delegation_policy`와 `claim_pm_coordination`은 제품에서 부르지 않는다. 정의와 자체 시험에만 있다. 그래서 §3의 상호배제는 지금 위 도구 제한으로만 지켜지고 `agy`가 빈 곳이다.
- 이번 설계는 두 함수를 배선하지 않는다. 둘은 아직 열지 않은 `consult_read_only`와 `native_exclusive`의 것이다. `agy` PM의 겹침은 `CONTRACTS.md` §54.10의 "한 턴의 시작 주체는 하나"로 막는다. 조사 기능을 열 때 배선하고, 열지 않기로 하면 지운다.
- `agy` 1.5.13의 변경 기록은 모델에게 팀 스킬을 더 내지 않는다고 적는다. 그래서 위 표의 `agy` `yes`는 팀이 아니라 `invoke_subagent`를 스스로 부를 수 있다는 뜻이다.
- `agy`를 끄는 후보는 둘이다. 도구 목록을 줄인 맞춤 에이전트(`--agent`)와 도구 실행 전 훅이다. 둘 다 `agy acp`에서 듣는지 `[미확인]`이다. 훅은 실행이 실패하면 통과시키고 사용자의 설정 파일을 써야 하므로 안전 장치로 쓰지 않는다. 맞춤 에이전트는 첫 요청의 도구 목록으로 확인되면 `nativeOffSwitch`를 `tool_list`로 바꾼다.

### 7.2 대안 비교

| | (가) 계획으로 바꿈 | (나) 그대로 보내고 관찰만 함 |
|---|---|---|
| 승인 | 시작 전에 계획을 봄 | 없음. 바로 시작 |
| 추적 | 작업 행이 DB에 있고 재시작 뒤에도 남음 | 제공자가 알려 준 만큼만. 형식이 바뀌면 끊김 |
| 완료 | `run.done` 또는 사람 | 모델의 말뿐 |
| 멈춤·한도 | 작업마다 멈추고 이어 감 | 구성원 하나만 멈출 수 없음. 한도에 걸린 구성원은 저절로 다시 시작하지 않음 |
| 다른 제공자 | 같음 | 그 명령이 있는 제공자에서만 됨 |
| 단점 | 승인 한 번만큼 늦음. 구성원끼리 대화하지 않음 | 사용자가 왜 멈췄는지 알기 어려움 |

- **PM의 기본은 (가)다.** 사용자가 직접 친 `/swarm`은 `CONTRACTS.md` §54.10의 다섯 조건을 확인한 제공자에서 (나)로 바꾼다. 일반 대화는 (나)다. 두 길 모두 추적이 끊기지 않게 (나)에도 관찰을 붙인다.
- **조건 없이 (나)로 열지 않는 이유.** Desk는 `agy`를 턴마다 띄우고 턴이 끝나면 그룹째 끝낸다(`server-rs/crates/af-desk-server/src/agy_acp.rs:5897`). `agy` 안내문은 팀을 만든 턴을 바로 끝내라고 한다. 변경 기록은 하위 에이전트가 끝날 때까지 턴이 열려 있다고 하지만, 쉬는 구성원도 포함하는지는 `[미확인]`이다. 읽기 전용 권한은 아는 종류의 도구만 허용한다(`server-rs/crates/af-desk-server/src/agy_acp.rs:95`).
- **관찰은 기존 기록을 넓힌다.** `items`의 `subagent`에 이미 아이디, 부모, 역할, 제목, 상태, 요약, 사용량이 있다. 새 표는 만들지 않는다. 새로 저장하는 값은 `unconfirmed` 하나다. 하위 작업의 수, 시작과 끝 시각, 누가 시작했는지, 제공자는 기존 행에서 계산한다.
- **`agy` 팀은 명단과 구성원 기록에서 읽는다(`CONTRACTS.md` §33.3).** ACP만 읽는 안은 기각했다. 도구 호출은 시작만 알려 주고 구성원의 상태를 주지 않는다. 명단만 읽는 안도 기각했다. 강제 종료와 한도가 적히지 않아 멈춘 구성원이 실행 중으로 보인다. 그래서 Desk가 띄운 프로세스가 살아 있는지를 맨 위에 둔다. 이 형식은 공개되지 않아 버전이 바뀌면 깨질 수 있다.

**우리 팀에 가져온 것.** 공개된 병렬 작업 스킬 하나를 읽고 비교했다. 설치하거나 옮기지 않는다.

| 생각 | §54에 있는가 | 정한 것 |
|---|---|---|
| 완료 조건을 먼저 정함 | 있음. `completion`, 확인 명령 | 더하지 않음 |
| 나누기와 경쟁의 구분 | 일부. 시안 경쟁은 `human_choice`의 보기 2~8개 | 나누기가 기본이다. 코드 경쟁은 ADR-0034 HD-T6대로 보류 |
| 혼자서도 이해되는 지시문 | 작업자는 계획의 글만 받음 | 나누기 지침에 목표 전체의 완료 조건을 먼저 적고, 작업마다 목표, 범위, 확인 방법, 보고할 것을 적게 함(Class B) |
| 빠진 작업자를 통과로 세지 않음 | 있음. 제출이 없으면 `no_result` | 마지막 정리에서 실패와 누락을 따로 적음 |
| 결과를 한 장으로 모음 | 없음 | 모든 작업이 끝나 깨어난 PM이 결과, 실패, 누락, 남은 결정을 한 답으로 정리. 화면의 합계는 `#4782` |

### 7.3 오른쪽 패널이 무엇으로 채워지는가

| 칸 | DB | API · 알림 | 제공자별 | 화면 | 빈 곳 |
|---|---|---|---|---|---|
| PM 작업 | `pm_swarm_slices`, 작업 세션, 코어 보드 | `workTasks` · `work_tasks` | 넷 다 같음. 시작 가능 여부만 다름 | 웹 `pm-work-tasks-panel.tsx`, Mac `pm_work_tasks.rs` | 하위 작업 수, 확인할 수 없는 칸의 표시. 작업이 0개면 패널이 비어 PM이 나눈 일이 안 보임 |
| 작업의 할 일 | 작업 세션의 `items` `todo_list` | `tasks[].todo` | Claude·Codex·`agy` 됨, Grok 안 됨. 개발 작업은 모두 `null` | 위와 같음 | "없음"과 "볼 수 없음"이 같아 보임 |
| 하위 작업 | `items` `subagent` | 대화 항목 이벤트 | Claude·Codex 됨, `agy`·Grok 안 됨 | 웹 `subtasks-sheet.tsx`·`live-activity-pill.tsx`, Mac `task_pane.rs` | PM 대화로 모이지 않음. `agy` 연결 없음 |
| 진행 | `session_flows`, 할 일, 자식 세션 | `GET /api/sessions/:id/flow` | 제공자와 무관 | 웹 `right-panel.tsx`, Mac `overview_rail.rs` | `af` run은 없음. PM 작업 칸이 대신 보임 |
| 할 일(대화) | `session_work_items` | 작업 항목 API | 제공자와 무관 | 위와 같음 | 없음 |
| 결과 | `artifacts`, 작업의 확정 요청 | `GET /api/artifacts`, 작업 상세 `result` | 제공자와 무관 | 위와 같음 | 작업별 합계는 `#4782` |
| Diff · 이슈·PR · 실행 화면 · 서버 | git, GitHub, 실행 중인 화면과 서버 | 각 API | 제공자와 무관 | 위와 같음 | 이 설계 범위 밖 |

- 누가·무엇을·상태·결과는 `tasks[]`, `children`, `childItems`로 채운다. PM이 시작한 작업, 그 작업이 만든 자식, PM이 스스로 나눈 일이 모두 같은 PM 대화에 모인다.
- 개발 작업은 코어의 run이라 작업자의 할 일과 자식을 Desk가 볼 수 없다. `unobserved`로 알린다. 활동과 바뀐 파일은 보드에서 온다.
- 화면은 `docs/design/nara/Nara-설정-비교.html`의 `pmWorkTasks`와 기존 하위 작업 행을 쓴다. 새 화면은 없다.

### 7.4 네 가지 사고

| 사고 | 호스트 작업 | 내장 작업 |
|---|---|---|
| 끝났다고 했지만 결과 없음 | 막힘. 턴이 끝나도 제출이 없으면 `needs_review/no_result` | 완료로 세지 않아 막힘 |
| 끝났는데 실행 중 | 막힘. 상태를 저장하지 않고 읽을 때 계산 | **빈 곳.** 부모가 정상으로 끝나면 `in_progress`가 남음. `unconfirmed`로 닫음 |
| 한도 소진 | 막힘. 한도가 풀리면 자리를 확인하고 잇고, 멈춘 작업은 잇지 않음 | `agy` 구성원은 멈춘 채 남음. 턴이 열려 있으면 한도 문구를 보이고, 끝나면 `unconfirmed` |
| 재시작 | 작업은 남고 끊긴 턴은 `server_restarted`. **PM은 재시작 중의 변화를 통보받지 못함** → §18.4로 닫음 | 끊긴 턴의 자식은 부팅 때 정리 |

멈춤은 지금처럼 부모 턴을 멈추고 프로세스 그룹을 끝낸다. 절차를 바꾸지 않으므로 `abort_model`은 그대로다. 바뀌는 것은 전체 멈춤을 성공이라고 답하는 조건이다(`CONTRACTS.md` §54.7). `agy` 구성원이 그때 모두 끝나는지는 `[미확인]`이다.

### 7.5 영구 부분과 지울 수 있는 부분

영구(Class A): 작업, 의존 관계, 상태, 결과, 승인, 완료 판정, 멈춤과 그 성공 판정, 한 턴의 시작 주체 하나, 깨우기 상한, 조건을 확인하지 못한 명령을 프로바이더에 그대로 보내지 않는 것, 능력 값, 승인 전 시작 가능 검사.

| 지울 수 있는 부분(Class B) | 끄는 법 | 지울 조건 | 지운 뒤 남는 것 |
|---|---|---|---|
| 나누기 지침(PM에게 붙이는 표시와 쪼개는 안내) | `AFDESK_B_OFF=1` | 지침 없이도 혼합 계획 시험이 네 제공자에서 통과 | 계획 도구, 승인, 시작 |
| 깨우는 변화의 목록과 묶어 보내기 | `AFDESK_B_OFF=1`이면 작업 세션의 변화로는 깨우지 않음 | 제공자의 세션이 바깥 사건을 스스로 받아 이어 감 | 작업 목록, INBOX, 턴마다 주는 작업 요약, 상한 |
| PM이 한 번 더 시키기 | `AFDESK_B_OFF=1` | 작업자가 스스로 이어 가 30일 동안 쓰임 0회 | 사용자의 `이어 가기` |
| `agy` 팀을 읽는 어댑터 | `AFDESK_B_OFF=1`이면 `liveSubagentStream: false`, 화면은 `확인할 수 없음`, `/swarm`은 계획으로 바꿈 | 표준 ACP가 하위 작업을 전하거나, 끄는 방법이 확인돼 PM에서 자식이 생기지 않고 일반 대화에서도 쓰지 않음 | `subagent` 항목과 `unconfirmed` |

내장 팀이 스스로 잘 조율하게 되면 영구 부분은 그대로 두고 그 팀을 작업 하나의 실행기로 쓴다(`CONTRACTS.md` §54.10).

### 7.6 하위 이슈

한 줄이 PR 하나다. **새 단위 시험은 0개가 기본이다.** 확인은 실제 서버, 설치된 CLI, 실제 화면으로 한다. 고치기 전에는 실패하고 고친 뒤에는 통과해야 증거다. 제공자의 응답이 필요하면 실제 응답을 녹화해 쓴다. 기존 시험은 회귀만 본다. 명령은 `python3 tools/dev-check.py --parallel --wait 60 server -p af-desk-server --features test-support` 뒤에 `--test s8_bundle_5`(3번은 `s8_bundle_2`)를 붙인다.

| # | 범위 | 주요 파일 | 수락 조건 | 확인 | 의존 | 위험 |
|---|---|---|---|---|---|---|
| 0 | 모델 먼저. 깨우기 상한과 재시작, 한 번 더 시키기, 한 턴의 시작 주체 하나, 자식을 닫는 순서와 다시 나타남, 전체 멈춤의 성공 판정 | `design/model/src/bin/pm_work_tasks_model.rs`와 출력 파일, 그 뒤 `CONTRACTS.md` | 지금 규칙에서 반례가 나오고, 고친 규칙에서 반례 0. 규칙마다 변이 하나를 잡음 | 모델 실행 출력 | 없음 | 반례가 나오면 이 문서의 규칙이 바뀜 |
| 1 | 능력 값 셋과 역할 세션의 끄기 판정 | `providers/mod.rs`와 네 어댑터 | 값이 없으면 빌드 실패. 끌 수 있는 제공자의 첫 요청에 위임 도구 0개. **끄기를 빼면 같은 확인이 실패** | 서버가 만든 인자로 설치된 CLI를 띄우고 루프백에서 첫 요청의 도구 목록을 읽음(모델 호출 0회) | 없음 | CLI 버전이 바뀌면 다시 확인 |
| 2 | PM의 `/swarm`을 계획 요청으로, 나누기 지침 | `session_runner.rs`, 어댑터의 명령 목록 | 네 제공자에서 명령이 CLI에 전달 0회. 원문은 대화에 남음. 그대로 전달은 12번에서 연다. **바꾸기를 빼면 같은 확인이 실패** | 실제 서버에서 CLI로 간 입력과 대화 항목을 대조 | 1 | 명령을 설명하는 글까지 바꿈. 첫 낱말만 본다 |
| 3 | `unconfirmed`와 정상 종료 뒤 정리 | `tool_call_items.rs`, 항목 계약 | 부모가 정상으로 끝난 뒤 실행 중으로 남은 자식 0개. 닫힌 턴에 늦게 온 상태는 버리고 `unconfirmed`로 남음. 이미 끝난 항목은 바뀌지 않음 | 녹화한 스트림을 실제 서버에 흘리고 `items`를 읽음. 고치기 전 서버에서는 1개 이상 남음 | 0 | 늦게 끝난 자식의 성공이 `확인할 수 없음`으로 남음 |
| 4 | `agy` 팀을 하위 작업으로 동기화 | `providers/acp_*.rs`, `agy.rs` | `CONTRACTS.md` §33.3의 상태표 여덟 줄이 그대로 나옴. 지난 턴의 구성원은 실행 중 0개. 두 턴에서 본 구성원은 1명으로 셈. 모르는 형식과 읽지 못한 자식은 확인할 수 없음. 같은 턴의 `start_session`은 거절. 폴더 밖과 심볼릭 링크는 읽기 0회. 어댑터를 끄면 `확인할 수 없음` | 아래 실측의 명단과 기록을 녹화해 되풀이. 도중에 프로세스를 끝내고, 줄을 자르고, 형식을 바꿔 `items`를 읽음 | 0, 3, 실측 | 형식이 공개되지 않음 |
| 5 | 승인 전에 시작할 수 없는 조합 알림, PM 도구가 없는 제공자 알림 | `pm_runtime.rs`, `pm_work.rs`, 계획 카드 | 승인 `409`, 시작 0. 제공자를 바꾸면 승인됨 | 실제 서버에서 Grok 비개발 작업이 든 계획을 승인. 고치기 전에는 승인됨 | 없음 | 시작할 때의 검사와 어긋남. 같은 함수를 쓴다 |
| 6 | 작업 세션의 변화로 PM 깨우기, 상한, 재시작 | `fleet_runtime.rs`, `pm_work.rs` | 같은 변화 1번, 7번째는 0번, 정지 중 0번, 재시작 뒤 1번 | 실제 서버를 멈췄다 켜고 PM 턴 수를 읽음 | 0 | 유료 턴이 늘어남. 상한으로 막는다. 모델이 코드와 어긋날 수 있음 |
| 7 | `children`·`unobserved`·`childItems`와 PM 요약 | `pm_swarm/work.rs`, `pm_work_view.rs`, `design/fixtures/pm-work-tasks/responses.json` | PM 요약과 목록 응답의 수가 같음. 작업이 0개여도 PM이 나눈 일이 나옴. 자식이 바뀌면 `revision`이 바뀌고 알림이 옴. 작업 수와 완료 수는 바뀌지 않음 | 실제 서버의 응답과 CLI로 간 PM 요약을 대조 | 3 | 견본이 바뀌어 네 클라이언트를 함께 고침 |
| 8 | 웹, Mac, 모바일 패널에 표시(패키지마다 PR 하나) | §7.3의 화면 파일 | 시안과 같은 자리. 작업이 0개여도 하위 작업이 보임. 앱의 작업과 제공자 팀이 구분됨. `확인할 수 없음`이 빈 칸이나 완료로 보이지 않음 | 실제 화면과 시안을 나란히 비교 | 7 | 자리가 좁음. 시안을 먼저 고친다 |
| 9 | PM이 한 번 더 시키기 | `pm_mcp.rs` | 같은 작업 시도에 두 번째는 거절. 모델·제공자 변경 거절 | 실제 서버의 MCP를 직접 부름 | 0, 6 | 사람 없는 유료 호출. 시도마다 한 번 |
| 10 | 섞인 업무 하나로 네 제공자 대조 | 시험 자료, QA 기록 | 아래 | 아래 | 1~7, `#4797` | 실제 호출은 승인이 필요 |
| 11 | 전체 멈춤의 성공 판정 | `routes_batch3/work_tasks.rs`, `process_group.rs` | 프로세스 그룹이 남아 있으면 `409`이고 보관·제거 0. 작업 0개인 PM 대화도 같음 | 신호를 무시하는 자식을 둔 실제 서버에서 확인. 고치기 전에는 성공으로 답함 | 0 | 보관이 더 자주 거절됨. `workTasks` 없이 부르면 지금처럼 진행 |
| 12 | 조건을 확인한 제공자에서 `/swarm`을 그대로 전달 | 2번과 같음 | `CONTRACTS.md` §54.10의 다섯 조건이 버전과 함께 기록됨. 하나를 모름으로 바꾸면 계획으로 바뀜 | 아래 실측의 기록 | 4, 11, 실측 | 조건이 거짓이면 열지 않고 계획으로 둠 |

**10번의 업무.** 앱 수정(`checks`), 포스터(`human_choice`), 문구(`human_approval`), 앞의 둘에 의존하는 게시 준비다. 실제 발송은 없다. PM만 네 제공자로 바꾸고 작업자는 같게 둔다. DB 행과 `af` 원장의 사건 순서가 네 번 모두 같아야 한다. 섞이는 두 경우(작업자 `agy`가 또 나눔, PM은 `agy`이고 작업자는 Claude)를 더해 작업 시작은 각 1번, 작업 수에 하위 작업 0개, 멈춘 뒤 남은 프로세스 0개를 본다. 1~4번의 장치를 하나씩 끄면 이 확인이 실패해야 한다.

**필요한 실제 호출.** `#4797`의 승인은 그 이슈에만 쓴다. 새로 승인받을 것은 여덟 번이다: 네 제공자 PM의 계획 만들기 각 1번, `agy` 팀의 신호, 명단, 구성원 기록과 `CONTRACTS.md` §54.10의 다섯 조건 확인 2번(정상 종료, 도중 취소), 섞이는 두 경우 각 1번. 한 번은 사용자 입력 하나를 뜻하고, `agy` 팀은 그 안에서 모델을 여러 번 부른다. 결과 제출은 `#4797`의 기록이 있으면 그것을 쓴다. 실제 응답을 녹화해 나머지 확인에 되풀이한다. 이 문서를 쓸 때는 모델을 부르지 않았다.

순서는 0·1·5를 함께, 그다음 2·3·6·11, 그다음 4·7·9, 그다음 8·12, 마지막이 10이다. 이 문서는 상태 순서가 바뀌는 규칙을 모델보다 먼저 적었다. `IMPLEMENTER-GUIDE.md` §8의 순서와 다르므로 그 규칙은 모두 "설계, 구현 전"이고, 0번이 끝나야 확정한다.

**`agy` 추적의 확신도.** 높음: 턴마다 프로세스 하나, 턴이 끝나면 그룹 정리, `wake_mode`는 상태가 아님, 한도도 기다림으로 부름. 중간: 기록의 최신 단계로 차례를 아는 방법(안내문과 읽는 코드로만 확인, 실제 팀의 기록은 못 봄). 낮음: 쉬는 구성원이 있을 때 턴이 열려 있는지. 마지막 것이 거짓이면 12번만 열지 않고 나머지는 그대로다.

### 7.7 더하지 않는 것

- 내장 작업을 위한 새 표와 새 화면: 기존 항목과 패널로 충분하다.
- 제공자 게시판의 글과 팀의 계획 파일을 옮기기, 그 게시판에 쓰기: 사용자가 볼 것은 누가·무엇을·상태·결과다. 전체 글은 §33.2가 저장하지 않는다.
- 병렬 작업 스킬의 설치와 본문 복사.
- 기다림과 한도를 위한 새 상태값: 예전 클라이언트가 읽지 못한다. 문구로 충분하다.
- 닫힌 턴에 늦게 온 자식 상태를 받는 길: 턴마다 프로세스를 끝내므로 거의 없고, 받으면 닫힌 턴의 보호에 구멍이 생긴다.
- 작업 세션의 나누기 끄기: 그 턴의 읽기 전용, 자리, 멈춤 안에 있다. 사용량이 문제로 확인되면 다시 정한다.
- PM이 주기적으로 상태를 묻는 반복: 서버의 변화로 깨우면 된다.
- 내장 팀 실행기의 구현, Grok의 MCP 격리(`#4797`), 선택 결과 전달(`#4833`), 긴 자료 안내(`#4834`).

### 7.8 미확인

- `[미확인]` `agy`가 내장 작업에 권한을 묻는지, 어떤 `kind`로 보내는지. `think`로 보내면 읽기 전용에서도 허용된다.
- `[미확인]` `agy` 팀의 실제 명단과 기록이 안내문과 같은지, ACP의 `sessionId`가 조정자 대화 폴더의 이름과 같은지, `invoke_subagent` 자식의 기록이 어디에 어떤 모양으로 남는지.
- `[미확인]` 쉬는 구성원만 남으면 부모 턴이 끝나는지, 멈춘 뒤 프로세스가 남는지, 구성원이 샌드박스와 예산 상한을 물려받는지(공식 문서는 샌드박스를 물려받는다고 적는다).
- `[미확인]` Grok 모델이 스스로 하위 작업을 시작하는지와 그 신호의 형식.
