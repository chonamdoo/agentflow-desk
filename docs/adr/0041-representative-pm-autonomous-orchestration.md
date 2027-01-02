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
7. **사용자가 직접 친 팀 명령은 1~3항의 대상이 아니다(2027-01-01, §7).** 1~3항은 PM이 스스로 시작하는 조사를 다룬다. 사용자의 팀 명령은 사람이 시작한 작업이며 작업 세션에서 실행한다.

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
| **Class A (영구 유지)** | 모델별 능력 검증·`unknown` fail-closed, 단일 조정 주체 상호배제, `provenance == user` 출처·역할·예산·`estop_epoch`*(전역 E-Stop은 `#5237`·`ADR-0035 §11.1`으로 폐기 결정; 내부 승인·복원 세대 번호 `estop_epoch`는 DB 열·와이어 서명 필드는 유지하고 Rust 내부 접근 함수만 중립 이름으로 분리)* 검사, `plan_slices` 승인 경로, `run.done` 완료 진실, `af-protocol/src/pm_delegation.rs` 검증 | 상시 유지. `AFDESK_B_OFF=1`에서도 생략하지 않는다 |
| **Class B (삭제 가능)** | `routes_batch3/pm_assist/` 단일 경계 하네스, `consult_read_only` 6번째 PM 도구 노출·호스트 턴 범위 조사 자식 실행, 선택적 호출 유도 프롬프트 | `AFDESK_B_OFF=1` 또는 `sessions.pm_auto_delegation` 비활성 시 즉시 0도구·0spawn으로 차단한다 |

- **측정 게이트 (`ADR-0033` §4~§5 기준, P5 게이트):** 운영 개방 전 관찰 전용 측정으로 조합별 유효 요청 수, 발화 수, 안전 위반 수, 중단 후 잔존 자식 수, 토큰 비용을 기록한다. 측정 결과가 없는 조합은 `candidate`로 두고 `native_exclusive`나 `host_exclusive`를 열지 않는다.
- **Unship 조건 (`ADR-0002` §2.3, `ADR-0023` §2.5–2.6):** 30일 연속으로 조합별 유효 요청 `30`건 이상에서 발화 `0`건이고 안전 위반 `0`건이 확인되면(또는 모든 대상 모델이 Class A 제어 조건을 충족한 네이티브 모드를 기본 제공해 호스트 조사 보완이 불필요해지면), Class B `routes_batch3/pm_assist/` 하네스를 단일 diff로 제거하고 `ADR-0023` §2.6 이력에 근거를 기록한다.

## 6. 미확인 사항

- `[미확인]` 실제 프로바이더·모델별 5대 네이티브 제어(`canBlockNativeSpawn`, `inheritsParentPermissions`, `enforcesBudgetCap`, `observableProgress`, `cancelsWithParent`)와 개별 취소 실측 결과(소유자 승인 실측 전까지 `unknown`).
- `[미확인]` `consult_read_only` 도입 전후의 PM 조사 품질·지연·토큰 비용 실측치(`ADR-0033` 측정 게이트 대상).

## 7. 제공자가 달라도 같은 팀 (2027-01-01 보충, `#4835`)

**결정:** 사용자는 PM하고만 말한다. 보드는 하나이고 실행 방법은 둘이다(우리 팀, 제공자 팀). 기존 앱 턴 하나를 팀이 끝나고 리더가 답할 때까지 연다. 네 제공자가 같은 상태 이름, 취소, 결과 회수, 완료 기준, 사용량 표시와 상한을 쓴다. 계약은 `CONTRACTS.md` §7.4·§18.4·§20.2·§30.9·§33·§33.3·§53.8·§54.7·§54.8·§54.10이다. 제품 코드는 아직 바뀌지 않았다.

### 7.1 대안 비교

| 쟁점 | 고른 것 | 버린 것과 까닭 |
|---|---|---|
| 팀 명령 | 원문 그대로 실행하고 추적 | 다른 형식의 일로 바꾸기: 사용자가 고른 실행 방법이 사라지고 팀원끼리 말하지 못한다 |
| 팀이 사는 곳 | 작업 세션 하나 | PM 턴 안: 팀이 도는 수십 분 동안 PM이 말 넣기에 기대야 한다. Claude, Codex, Grok PM은 팀 도구가 꺼져 있다 |
| 수명 | 턴 하나, 기존 60분 상한 | 따로 도는 프로세스와 임대 관리자, 유휴 유예, 고정 PM 포트: 네 CLI 모두 팀이 끝날 때까지 한 턴을 열 수 있어 필요 없다. 기존 정지가 그 턴에 닿는다(`server-rs/crates/af-desk-server/src/session_runner.rs:3347`) |
| 상한 | 환산 100만. 80% 알림, 100% 멈춤 | 원래 토큰: 캐시 읽기가 섞여 보통 대화 하나도 100만을 넘는다. 10만: 재 본 팀이 결과 없이 멈춘다. 90%·120% 단계와 호출 전 예약: 네 CLI에서 강제할 손잡이를 찾지 못했다 |
| 사용량 기록 | 턴마다 한 줄, 팀원까지 합친 전체 | 호출마다 대조: 전체 합계를 얻을 수 있어 필요 없다 |
| 완료 | 사람의 확인, 개발은 `run.done` | 팀의 제출 도구나 `[done]` 글: 서로 안 맞는 두 합을 내고도 성공으로 끝난 팀이 있었다 |
| 읽기 전용 `agy`의 기록 | 데이터 폴더만 턴의 임시 폴더로 | `brain` 폴더 쓰기 허용: 다른 모든 대화의 기록을 고칠 수 있다. `HOME` 바꾸기: 로그인이 풀린다 |
| 재시작 | 끊긴 것은 자동으로 이어 함. 규칙은 §30.9 한 곳. 팀은 리더만 이어 하고 팀원의 결과를 알려 줌(`#4952`) | 멈춤으로만 보이고 사람이 잇기: 소유자가 자동을 골랐다. 팀원을 하나씩 되살리기: 네 CLI에 공통된 길이 없고 끝난 일을 되풀이한다. `af` 작업도 다시 시작하기: run은 서버가 꺼져도 남아 둘이 된다 |
| 프로세스와 메모리 | 우리가 시작하는 팀은 팀이 도는 턴이 호스트 전체에서 4개보다 적을 때만 시작. 스스로 생긴 팀은 멈추지 않아 잠깐 넘을 수 있다. 잰 최대 734MB(지금 방식의 Grok, 팀원 2명, `#4946`) × 4 ≈ 2.9GB | 메모리를 재서 강제로 멈추기: 남의 프로세스와 섞여 정확히 나누기 어렵고, 잘못 멈출 위험이 더 크다 |
| 상한의 단위 | 팀 키 하나. 우리 팀은 한 계획의 작업을 모두, 제공자 팀은 리더와 팀원을 더함 | 작업마다 100만: 작업 수만큼 상한이 커져 두 실행 방법이 달라진다 |
| 토큰의 뜻 | 저장하기 전에 표 하나로 맞춤 | 화면과 상한에서 따로 맞추기: 한 곳이 빠지면 상한과 비용이 어긋난다 |

**Claude `Workflow`를 여는 길.** 첫째를 고른다. `#4993`이 재기 전에는 열지 않는다.

| | `--allowed-tools`에 `Workflow` 하나 | 승인을 프로토콜로 답하기 |
|---|---|---|
| 좋은 점 | `dontAsk`가 남아 다른 도구는 계속 거절된다. 그 턴의 인자에만 있다 | 한 번 쟀고 된다(§7.2의 23번) |
| 나쁜 점 | 아직 재지 않았다 | `dontAsk`를 빼야 한다. 서버가 모든 승인 요청을 가려 거절해야 해서, 하나만 틀려도 읽기 전용이 깨진다 |

**넣지 않는 것:** 완료를 판정하는 AI(토큰을 쓰고 `run.done`과 사람의 완료에 어긋난다), 3회 실패 차단(막을 자동 재시도가 없다), Claude `SendMessage` 훅(그 실패가 난 증거가 없다).

재시작의 단점은 사람이 없는 동안 토큰을 쓰고, 끝난 일을 되풀이할 수 있다는 것이다. 같은 일은 3번까지, 5초에 하나씩 시작하기, 이어서 세는 상한, 먼저 현재 상태를 확인하라는 안내로 줄인다. 설정에서 끌 수 있다.

확신도는 팀 명령·수명·완료가 높음, 상한 숫자가 중간이다. 실제 팀의 상위 5%가 환산 50만을 넘으면 100만을 다시 정한다.

### 7.2 실측 (2027-01-01)

| # | 본 것 | 값 |
|---|---|---|
| 1 | `agy` 1.6.7 `/swarm`. 팀이 끝나고 리더가 모을 때까지 요청이 열려 있음 | 73~89초 |
| 2 | `agy`에서 일하는 중 새 말. 팀은 계속함 | 답까지 7초 |
| 3 | `agy` 취소. 팀원이 모두 멈추고 프로세스 0개 | 곧바로 |
| 4 | `agy` 사용량에서 빠진 팀원 몫 | 18~45% |
| 5 | `agy` PM 샌드박스 그대로. 팀원 0명인데 `end_turn` | 1회 |
| 6 | 같은 샌드박스에 `--gemini-dir`만 더함. 팀원 2명이 글을 쓰고 리더가 모음. 프로젝트와 사용자 폴더는 그대로 | 49.5초, 1회 |
| 7 | Claude 2.1.358 `Workflow`. 첫 답 뒤 입력을 닫으면 팀원의 승인이 모두 `Stream closed` | 재현됨 |
| 8 | Claude에서 일하는 중 새 말 | 1.6초 |
| 9 | Claude 사용량에서 빠진 팀원 몫 | 78~82% |
| 10 | Codex 0.180.0 `turn/interrupt`. 리더만 멈추고 팀원 둘은 계속함 | 15.6초와 18.2초까지 |
| 11 | Codex `turn/steer` | 5.6초 |
| 12 | Grok 2.0.30 지금 연결. 자동 편집에서 통째로 취소되고 종료 코드 0 | 재현됨 |
| 13 | Grok ACP `session/cancel` | 0.3초 |
| 14 | Grok `_x.ai/interject`. 팀은 계속하지만 리더가 기다리는 동안 답이 늦음 | 25초 |
| 15 | 환산 토큰. 간단한 팀 / 실제 리뷰 팀 | 2.5만~15만 / 27.9만 |

강제 종료, 이어 하기, 멈춤을 더 쟀다(칸마다 1회).

| # | 본 것 | 값 |
|---|---|---|
| 18 | Codex를 강제로 끝내고 이어 함. 누적은 이어지고, 명령을 시킨 응답 하나가 빠짐 | `app-server` 18,331 / `exec` 16,900 |
| 19 | CLI 그룹만 강제로 끝낸 뒤 남은 것. 모두 그룹이 다름 | Codex 명령 1개, Claude 명령 2개, Grok 도우미. `agy`는 0개지만 그때 돌던 명령이 없었다 |
| 20 | CLI 그룹을 끝낸 뒤 19의 Grok 도우미와 같은 그룹에 새 프로세스(`sleep 99`)가 생김. 도우미는 살아 있었음 | 2회 모두 |
| 21 | Codex 팀원 한 명에게 `turn/interrupt`. 팀원은 곧바로 멈추고 명령은 계속 돎. 리더는 그 뒤에 기다림 | 0.01초 / 20초 / 90초 |
| 22 | Grok `_x.ai/subagent/cancel`. 그 팀원과 명령만 멈춤 | 0.06초 |
| 23 | Claude 팀원이 스스로 말한 도구에 쓰기 도구가 없음. `Agent`는 `dontAsk`로, `Workflow`는 `dontAsk` 없이 승인을 프로토콜로 답하며 쟀다. `dontAsk`에서는 `Workflow`가 거절됨 | 파일 쓰기 0 |
| 24 | 강제로 끝낸 뒤 이어 한 Claude, `agy`, Grok. 리더가 대화를 기억하고 팀이 끊긴 것을 앎. 팀원은 저절로 다시 돌지 않음. 서버가 읽을 팀원별 신호는 없어 안내에 넣는다. Codex는 팀으로 재지 않음 | 끊긴 사용량은 오지 않음 |
| 25 | Grok이 팀원을 백그라운드로 띄움. 요청이 먼저 끝나고 팀원마다 후속 답이 옴. 첫 후속 답은 그 팀원의 완료 알림보다 1.5초 먼저, 둘째는 앞 답이 끝나고 0.02초 뒤에 시작함 | 요청 21.1초, 팀원 50.7초, 마지막 답 58.9초 |
| 26 | 첫 승인에 답하기 전에 둘째 승인이 옴 | `agy` 같은 때, Grok 0.1초 뒤 |
| 27 | `agy` PM 샌드박스와 `plan` 모드. 팀원 둘이 프로젝트 파일 4개씩 읽음. 팀원 몫 147,013은 `result.usage`에 없음 | 80초, 승인 0건, 파일 변경 0건 |
| 29 | 후속 답 하나가 팀원 둘의 완료를 함께 처리함. Claude는 둘째 팀원이 그 답의 시작 2.2초 뒤에 끝남. Grok은 팀원 둘이 끝난 뒤 요청이 끝나고, 0.04초 뒤에 답이 시작함 | 후속 답 1개씩 |
| 30 | `agy` 팀원의 승인은 답이 없으면 CLI가 스스로 포기함. 근거는 `#5061` 본문의 오류 글이고 원본 기록은 없음. `#5056`이 다시 잰다. 리더도 같은지는 `[미확인]` | 60초 |
| 31 | `agy` 팀원의 셸 쓰기는 허용해도 `operation not permitted`로 실패함. 파일 도구로 쓰는 것은 됨(`#5057`) | 재현됨 |
| 32 | Codex 팀원 스레드의 `token_usage_record`. `root_turn_id`는 리더의 턴, `turn_token_usage`는 그 팀원 턴의 누적이고 마지막 값이 `token_count`와 같음. 이미 있던 기록으로 쟀다(`#4988`) | 17,730 → 35,564 |
| 33 | Grok 2.0.31. 17번 녹화의 대화(194,916)를 새 프로세스에서 `session/load`하고 `_x.ai/session/usage`를 읽음. 값은 프로세스마다 0부터 셈. 모델을 부르지 않았다(`#4988`) | 모든 칸 0 |

Codex의 강제 종료와 이어 하기(18번)는 CLI 버전을 올릴 때마다 다시 잰다. 빠진 응답이 누적에 들어가기 시작하면 §54.10의 규칙이 그만큼 많이 센다.

토큰 뜻은 같은 녹화의 값으로 검산했다.

| # | 녹화 | 계산 | 뜻 |
|---|---|---|---|
| 16 | `agy` 팀의 리더 | 55,940 + 3,745 + 100,849 = 160,534 = `totalTokens` | 입력에 캐시가 없고 생각 토큰 2,699는 출력 안이다. `#4953` 전에는 163,233으로 셌다 |
| 17 | Grok ACP 팀 | 191,859 + 3,057 = 194,916 | 캐시 140,032가 입력 안이다. `agy`의 계산을 그대로 쓰면 334,948이 된다 |
| 28 | Grok ACP, 팀 없음 | 23,234 + 2,104 = 25,338 | 생각 토큰 2,103은 출력 안이다 |

### 7.3 지금 안 되는 칸(할 일)

| | `agy` | Claude | Codex | Grok |
|---|---|---|---|---|
| 팀이 끝날 때까지 한 턴 | 됨 | 됨 | 됨 | 됨 `#4946` |
| 카드에 팀원이 보임 | 됨 `#4987`. `/swarm` 팀원만 | 됨 `#4987` | 됨 `#4987` | 됨 `#4987`. 팀원 토큰은 없음 |
| 팀원까지 합친 사용량 | 됨 `#4988`. `/swarm` 팀원만 | 됨 `#4988` | 됨 `#4988`. 팀원이 띄운 하위 팀원은 빠짐 | 됨 `#4946` |
| `지금 전하기` | **할 일** | **할 일** | **할 일**. `app-server` | **할 일** `#4946` |
| 팀원까지 멈춤 확인 | 됨(`#4989`). 남은 프로세스의 PID를 답에 넣음 | 같음. 그룹 밖 명령까지 | 같음. 그룹 밖 명령까지. `app-server`는 팀원마다 멈춤 | 같음. 그룹 밖 도우미까지 |
| 끊긴 턴의 사용량 | 됨 `#4988` | 됨 `#4988` | 됨 `#4988` | 됨 `#4988`. 기록이 없어 어림값 |
| 승인 여러 개를 함께 받음 | 됨 `#4954`. 동시에 32개, 서버 기한 15분, 팀원은 CLI가 60초에 포기(`#5056`) (`server-rs/crates/af-desk-server/src/agy_acp.rs:2959`) | 됨 | `app-server`로 옮길 때. 지금 `exec`는 묻지 않음 | 됨 `#4946` |
| 토큰 뜻이 표와 같음 | **할 일**. 생각 토큰을 두 번 셈 | 됨 | 됨 | 됨 `#4946` |
| 재시작 뒤 이어 하기 | **할 일** `#4952` | 같음 | 같음 | 같음 |
| 도는 중의 사용량을 DB에 남김 | 됨 `#4988`. 방과 봇 대화는 끝날 때만 | 왼쪽과 같음 | 왼쪽과 같음 | 왼쪽과 같음. 어림값 |
| 작업 세션에서 팀 명령 | **할 일**. 기록 폴더 | **할 일** `#4993`. 먼저 재고 그전에는 `Workflow`를 닫음 | 팀 명령이 없음. 모델이 나눈 일을 보임 | 왼쪽과 같음 |
| PM과 비개발 작업 | 샌드박스가 켜진 호스트에서만 | 됨 | 됨 | **할 일** `#4797`, `#4946` |
| 개발 작업 | **할 일** §53.8 | 됨 | 됨 | **할 일** §53.8 |
| 팀원 한 명만 멈춤. 나중 묶음이고 함께 연다 | **할 일** `#4941`. 한 명만 멈추는 수단이 없음(§33.1) | 이미 있는 단추를 그대로 둔다 | **할 일** `#4996`. 명령은 끝까지 돎 | **할 일** `#4946`. `_x.ai/subagent/cancel` |

### 7.4 영구 부분과 지울 수 있는 부분

영구(Class A): 작업, 승인, 완료 판정, 팀원 상태의 이름, 턴의 수명, 멈춤과 남은 수 확인, 사용량 한 줄, 상한의 존재와 집행, 깨우기 상한 6, 말 넣기의 권한 확인, 승인 전 시작 가능 검사, 토큰 뜻을 맞추는 표, 재시작 뒤의 제외 조건과 한 번만 시작하는 예약, 팀 키, 팀이 도는 턴의 동시 수. 이 코드는 아래 B의 값을 읽지 않는다.

| 지울 수 있는 부분(Class B) | 자리 | `AFDESK_B_OFF=1` | 지울 조건 |
|---|---|---|---|
| 팀 읽기: `agy` | 파일 하나 | 팀원이 `확인할 수 없음` | ACP가 팀원의 시작, 끝, 토큰을 보냄 |
| 팀 읽기: Claude | 파일 하나 | 같음 | 스트림의 마지막 합계와 팀원 결과만으로 카드가 채워짐 |
| 팀 읽기: Codex | 파일 하나 | 같음 | `app-server`로 옮긴 뒤 `exec` 읽기를 지움 |
| 팀 읽기: Grok | 파일 하나 | 같음 | 도는 중 사용량을 정확히 보내면 어림 계산을 지움 |
| 읽기 전용 `agy` 턴의 지침(파일 읽기 도구 쓰기) | 위 `agy` 파일 | 붙이지 않음 | 거절 뒤에도 모델이 이어서 답함 |
| 깨우는 변화의 목록과 30초 묶기 | `orchestration` 안 한 파일 | 비개발 작업의 변화로 깨우지 않음 | 제공자의 세션이 바깥 사건을 스스로 받아 이어 감 |
| 이어 하기 안내에 넣는 팀원 목록과 결과 | `orchestration` 안 한 파일 | 자동으로 이어 하지 않음(§30.9 ⑥, `#4952`) | 네 CLI가 이어 한 턴에서 팀원의 상태를 스스로 알려 줌 |
| 재시작 뒤 스스로 시작하는 줄과 이어 하기 안내 | `server-rs/crates/af-desk-server/src/restart_continue.rs`, `server-rs/crates/af-desk-server/src/restart_resume.rs` | 예약을 `setting_off`로 닫고 지움. 사람이 누르는 `이어 하기`만 남음 | 네 CLI가 서버 없이도 끊긴 턴을 스스로 마치고 결과를 다시 줌 |
| 끊긴 턴의 사용량을 제공자의 기록 파일에서 되찾기(`#4988`) | 제공자별 팀 읽기 파일의 `recover`와 `server-rs/crates/af-desk-server/src/cut_turn_usage.rs` | 마지막 도는 값을 둠 | CLI가 끊긴 몫을 스스로 보냄 |
| 환산 비율, 100만, 80% | 설정값 한곳 | 기본값을 씀 | 지우지 않고 숫자만 바꿈 |

사용량의 팀 읽기와 끊긴 턴 맞추기는 `AFDESK_B_OFF=1`이나 `AF_B_OFF=1`로 끈다. 도는 값 기록은 계속한다. 팀 읽기를 끄면 그 턴의 팀원 토큰을 셀 수 없다. 그때는 리더의 사용량으로 상한을 집행하고 `usageComplete: false`로 보인다.

### 7.5 하위 이슈

한 줄이 PR 하나다. 새 단위 시험은 0개가 기본이다. 녹화한 실제 출력을 서버에 되풀이해, 고치기 전에는 실패하고 고친 뒤에는 통과함을 보인다. 저장 자리는 모두 `<home>/agentflow.db`다. 새 열은 `CONTRACTS.md` §20.2에 있다. "초안"은 아직 이슈 번호가 없다.

| # | 범위 | 주요 파일 | 저장 자리 | 수락 조건 | 먼저 | 이슈 |
|---|---|---|---|---|---|---|
| 1 | Claude 입력을 팀이 끝날 때까지 열기 | `providers/drivers.rs` | 없음 | 팀원의 승인 실패 0건. 마지막 답까지 온다 | 없음 | `#4944` |
| 2 | 팀원 카드: `model`, `waiting`, `unconfirmed`, 턴마다 새 항목, 결과 요약과 위치. Claude, Codex, `agy` 읽기. 거절로 끝난 턴의 알림 | `providers/live_progress.rs`, 제공자별 파일, `session_runner.rs`, `tool_call_items.rs`, `agy_acp.rs` | `items.data`(`kind = subagent`) | 팀원 수, 이름, 끝 상태가 녹화와 같다. 취소된 팀원이 다음 턴에 되살아나지 않는다. 팀원 0명은 팀 결과로 적히지 않는다. 원문은 권한이 있을 때만 읽힌다 | 1 | `#4987` |
| 3 | 사용량을 전체 합계로. 도는 값과 확정값 | `agy_acp.rs`, `providers/claude.rs`, `providers/codex.rs`, `session_runner.rs`, `af-desk-db-usage` | `usage_ledger`의 기존 열, `provisional` | 녹화 셋의 합이 647,929, 264,649, 154,724다. 이은 대화는 차이만 적힌다. 도는 중에 강제로 끄면 마지막 값이 남고, 확정값이 와도 두 번 세지 않는다 | 2, 15 | `#4988` |
| 4 | 멈춤과 남은 수 확인, `stop`의 범위, 다시 멈추기와 다시 확인하기 | `process_group.rs`, `routes_batch3/work_tasks.rs`, `sessions_inbox_orch.rs` | `turns.stop_reason`, `pm_swarm_slices.stopped_at`·`stop_reason`, `session_cli_processes` | 신호를 무시하는 팀원이 있으면 `409`이고 보관 0. 작업 0개인 PM 대화도 같다. 작업 여러 개를 멈추는 도중에 꺼도 일부만 멈춘 상태가 없다 | 없음 | 초안 C |
| 5 | 상한, 팀 키, 단추 하나, 팀의 동시 수 | `session_runner.rs`, `orchestration/pm_work.rs`, 설정 | `usage_ledger.team_key`, `pm_swarm_slices.team_key`, `settings.json`의 `sessions.teamTurnLimit` | 한 계획의 작업 합계나 팀 합계가 100만을 넘기면 그 키의 프로세스 0개, 끝난 결과 보존, 알림 1번. 사람의 말만 새 턴을 연다. 자리가 없으면 팀 명령과 이어 하는 팀은 기다린다. 모델이 스스로 만든 팀은 멈추지 않고 수에만 넣고, 4개를 넘은 동안 새 팀은 시작하지 않는다 | 3, 4 | 초안 D |
| 6 | 보드와 PM 요약: `children`, `team`, `childItems` | `orchestration/pm_work.rs`, `orchestration/pm_work_view.rs`, `session_team.rs`(세 크레이트), 공용 견본 | 없음. 읽을 때 셈 | 목록, 요약, 알림의 수가 같다. 작업 0개여도 나온다 | 2 | `#4991` |
| 7 | 화면(패키지마다 PR 하나) | 웹 `pm-work-tasks-panel.tsx`·`thread-view.tsx`, Mac `pm_work_tasks.rs`, Android, iOS | 없음 | 시안과 같은 자리. 확인할 수 없음이 빈 칸이나 완료로 보이지 않는다 | 6 | 초안 F |
| 8 | 팀 명령을 작업 세션으로, `agy` 기록 폴더 | `orchestration/pm_work.rs`, `agy_acp.rs`, 제공자 설명자 | `pm_swarm_slices`의 기존 열. 폴더는 턴의 임시 폴더 | 원문이 CLI에 그대로 간다. PM의 모델 호출 0회. 프로젝트 쓰기 0. 폴더를 지운 뒤에도 요약과 토큰이 남는다. `이어 하기` 단추가 있는 동안 폴더가 남는다 | 2, 4, 5 | 초안 G |
| 9 | `지금 전하기`(`agy`, Claude) | `af-desk-db`, `routes_batch3`, 제공자별 파일 | `turns.delivery_state` | 팀이 멈추지 않는다. 권한이 좁은 휴대폰의 말은 줄에 남는다 | 2 | 초안 H |
| 10 | 깨우기와 승인 전 알림 | `fleet_runtime.rs`, `orchestration/pm_work.rs`, `orchestration/pm_runtime.rs` | `pm_swarm_slices.wake_seen`, `turns.kind` | 같은 변화 1번, 7번째 0번, 재시작 뒤 1번. 시작할 수 없는 계획의 승인은 `409` | 없음 | 초안 I |
| 11 | Grok을 ACP로 | `providers/grok.rs`, ACP 공용부 | `session_tool_approvals` | 자동 편집에서 팀이 끝까지 간다. 승인이 보인다. 1~9와 13~15의 칸이 모두 된다 | `abort_model`, `#4797`, `#4942`, 14, 15 | `#4946` |
| 12 | Codex를 `app-server`로 | `providers/codex.rs`, 새 드라이버 | `session_tool_approvals.request_id`에 프로세스 구분값 | 말 넣기가 된다. 늦게 생긴 팀원까지 취소 뒤 남은 팀원 0명. 두 프로세스가 같은 승인 번호 `0`을 보내면 카드가 2개다. 깨진 줄 뒤의 출력도 읽는다 | `abort_model`, 14 | 초안 J |
| 13 | 재시작 뒤 이어 하기 | `restart_continue.rs`, `session_runner.rs`, `orchestration/pm_work.rs`, `agy_acp.rs`, 봇 실행 | `session_restart_continues`, `bot_runs.resumed_from`, `bot_chat_messages.resumed_from` | 이슈의 표. 그리고 강제로 끝내고 다시 켜면 팀의 리더가 한 번만 이어지고, 안내에 끝난 팀원의 요약과 끊긴 팀원이 있다. 100%를 쓴 팀은 시작 0건이다 | 공통 규칙은 4. 팀의 몫은 3, 4, 5, **8** | `#4952` |
| 14 | 승인 여러 개를 함께 받기 | `agy_acp.rs`, `tool_approvals.rs` | `session_tool_approvals`의 기존 열 | 가짜 ACP가 답을 기다리지 않고 승인 2개를 보내면 카드가 2개이고, 둘째부터 답해도 번호에 맞게 간다 | 취소 순서가 바뀌면 `abort_model` | `agy`는 `#4954`에서 됨 |
| 15 | 토큰 뜻 맞추기 | `af-policy/src/providers.rs`, `af-desk-db-base/src/read.rs` | 없음. 저장하기 전에 맞춤 | §7.2의 16번이 160,534다. 17번은 11에서 194,916이다 | 없음 | 초안 L |

완성은 15번까지다. 그 전에는 §7.3의 칸을 비운 채 둔다. 실제 모델 호출은 이슈마다 새 승인을 받는다.

### 7.6 모델

| 모델 | 하위 모듈 | 규모 | 기준 설계 | 도달 | 변이 |
|---|---|---|---|---|---|
| `abort_model` | `abort_model/team_stop.rs` | 상태 `134,290`, 전이 `432,056` | 반례 `0`, 순환 `0` | `17 / 17` | `24 / 24` (`TS1`–`TS8`, `L_TS`) |
| `abort_model` | `abort_model/stop_check.rs` | 상태 `181`, 전이 `404` | 반례 `0`, 순환 `0` | `5 / 5` | `8 / 8` (`SC1`–`SC6`, `L_SC`) |
| `pm_work_tasks_model` | `pm_work_tasks_model/team_turn.rs` 팀 턴 | 상태 `1,883,544`, 전이 `4,130,320` | 반례 `0`, 순환 `0` | `16 / 16` | `28 / 28` (`TT1`–`TT19`, `L_TT`) |
| `pm_work_tasks_model` | `pm_work_tasks_model/team_turn.rs` 결과 요청 | 상태 `135`, 전이 `214` | 반례 `0`, 순환 `0` | `3 / 3` | `5 / 5` (`RQ1`–`RQ3`, `L_RQ`) |
| `pm_work_tasks_model` | 같은 파일 깨우기 | 상태 `7,120`, 전이 `27,792` | 반례 `0`, 순환 `0` | `3 / 3` | `8 / 8` (`WK1`–`WK5`, `L_WK`) |
| `pm_work_tasks_model` | `pm_work_tasks_model/restart_resume.rs` 이어 하기 | 상태 `460,290`, 전이 `1,249,488` | 반례 `0`, 순환 `0` | `15 / 15` | `22 / 22` (`RR1`–`RR10`, `L_RR`) |
| `pm_work_tasks_model` | `pm_work_tasks_model/restart_family.rs` PM과 작업 이어 하기 | 상태 `105,568`, 전이 `475,470` | 반례 `0`, 순환 `0` | `8 / 8` | `10 / 10` (`RF1`–`RF5`, `L_RF`) |
| `pm_work_tasks_model` | 기존 작업 세션 | 상태 `697,056`, 전이 `3,331,488` | 반례 `0`, 순환 `0` | `18 / 18` | `37 / 37` (`W1`–`W17`) |

`W11`의 뜻을 바꿨다. 전에는 "재시작해도 스스로 다시 돌지 않는다"였고, 지금은 "끊긴 일만 이어 하고 멈췄거나 기다리던 일은 이어 하지 않는다"다.

지금 코드의 규칙에 해당하는 변이도 반례를 낸다: 첫 답에 입력 닫기(`TT2`), 앞 턴의 항목 다시 쓰기(`TT3`·`TT4`), 리더의 멈춤만 믿기(`TS1`), 재시작 중 변화를 잊기(`L_WK`), 멈춤을 저장하기 전에 끊기와 기동 복구가 멈춤을 덮어쓰기(`RR1`).

### 7.7 미확인

- `[미확인]` Grok의 `_x.ai/subagent/message`와 `/get`. 인자 검사까지만 봤다.
- `[미확인]` Grok에서 승인 하나를 20초 붙잡아도 다른 팀원이 계속하는지. 4초까지만 봤다.
- `[미확인]` `agy`의 옛 버전도 토큰 뜻이 같은지.
- `[미확인]` Claude 밖의 캐시 읽기 가격 비율, 팀원 10명 이상이나 30분 이상인 팀.
- `[미확인]` `ultracode`로 시작하는 말이 언제 팀을 만드는지. 단순한 요청에서는 만들지 않았다.
- `[미확인]` `dontAsk`에서 `--allowed-tools Workflow`로 팀이 열리는지. `#4993`이 먼저 잰다.
- `[미확인]` Grok의 취소되거나 실패한 팀원 뒤에도 후속 답이 오는지. `#4946`이 잰다.
- `[미확인]` Codex 팀원이 멈춘 것을 `turn/steer`로 알리면 리더의 기다림이 풀리는지. `#4996`이 잰다.
