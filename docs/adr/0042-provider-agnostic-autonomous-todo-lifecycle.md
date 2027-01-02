# ADR-0042: 프로바이더 무관 자율 Todo 수명주기 — 단일 쓰기 주체와 사용자 체크리스트 분리

- **상태**: 채택 (Accepted). 서버 저장·조회·실시간 알림과 대체 MCP(`afdesk_todo`)까지 병합했다(#3830, #3848, #3894, #3992). 정체 리마인더를 보내는 코드와 새 `CapabilityId`는 아직 없다.
- **날짜**: 2026-12-26
- **기준 커밋**: `8d1dfa019e` (`origin/main`)
- **적용 범위**: `design/SPEC/CONTRACTS.md`(§18.4·§28·§28.1·§30.5·§33·§54.5·§55), `server-rs/crates/af-protocol/src/session_todos.rs`, `design/fixtures/session-todos/v1/`
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0029`](0029-end-to-end-wiring-gates.md)

**결정 한 줄:** AI가 스스로 관리하는 실행 계획(`session_todos`)과 사람이 영속적으로 관리하는 체크리스트(`session_work_items`)를 분리한다. 모든 턴의 AI 계획은 프로바이더 이름 분기 없이 능력 서술자(`TodoTrackingCapability`)로 단일 쓰기 주체(`TodoTrackingMode`)만 고르며, `unknown`·관찰 불가·권한 부족은 fail-closed한다.

---

## 1. 배경과 문제

- 프로바이더마다 구조화된 계획 도구 지원 수준과 스트림 관찰 방식이 다르다.
- 일부 환경에서는 내장 계획 도구가 없어 AI의 진행 단계가 유실되고, 일부 환경에서는 내장 도구와 대체 도구가 겹쳐 이중 쓰기가 생길 수 있다.
- AI의 임시 계획 상태를 사람이 만든 `session_work_items` 체크리스트에 섞으면 덮어쓰기, 승인 위조, `run.done` 오판 위험이 생긴다.

## 2. 대안 비교

| 대안 | 영향 범위 | 장점 | 단점·위험 | 판정 |
|---|---|---|---|---|
| **A. 단일 쓰기 주체 AI 계획 + 사용자 체크리스트 분리 + 능력 기반 모드 판정 (채택)** | `CONTRACTS.md`, `af-protocol/src/session_todos.rs`, 공용 fixture 5종 | 이중 쓰기를 구조적으로 막는다. 사람 항목 보호와 `run.done` 경계가 명확하다. `AFDESK_B_OFF=1`로 대체 MCP 하네스만 즉시 격리한다 | 서버 DB·MCP·화면 배선이 따로 필요하다 | **채택** |
| **B. 네이티브 계획 도구만 허용** | 어댑터 일부 | 구현이 적다 | 내장 도구가 없는 모델에서 자율 계획 추적이 불가능하다 | 기각 |
| **C. AI 계획을 `session_work_items`에 통합 저장** | 기존 `work_items` 전반 | 테이블이 하나다 | AI가 사람 항목을 덮어쓰거나 `verified_done`을 위조할 위험이 크다 | 기각 |

## 3. 결정

1. **AI 계획과 사용자 체크리스트를 분리한다.**
   - `session_todos`(Class A 테이블)와 턴 범위 `items.kind = "todo_list"` 읽기 사본은 서버가 소유한다. 한 턴 시도는 최대 하나의 쓰기 주체(`TodoTrackingMode`)만 가진다.
   - 자율 AI 계획은 생성·시작(`in_progress`)·수정·분할(`split`)·삭제(soft-delete + 감사 이력)·명시적 비우기(`[]`)·완료 보고(`completed`)를 지원한다.
   - `session_work_items`는 사람이 소유한다. 선택 필드 `pinned`, `humanProtected`, `lastEditor`(`human` | `agent` | `system`)와 낙관적 동시성 `expectedRevision`(불일치·누락 시 `409 work_item_revision_conflict`, 호출자 지정 ID 생성은 `expectedRevision = 0`)을 둔다.
   - AI는 사람이 만들거나 편집했거나 고정한(`pinned`) 행을 덮어쓰지 못한다. `verified_done`·`dropped_by_user` 자가 전이, `user_confirmed` 위조, `session_todos` → `session_work_items` 자동 복사를 금지한다.
2. **완료 경계(`run.done`)를 지킨다.**
   - AI 계획의 `completed` 개수나 턴 종료는 `run.done`, `verified_done`, 사람 승인을 합성하지 않는다.
   - 턴 종료·취소·실패 시 바깥 카드만 `completed`/`interrupted`로 닫고, 안쪽 단계 상태는 바꾸지 않는다.
3. **프로바이더 이름 분기 없이 `TodoTrackingMode`를 결정한다 (`ADR-0013 §2.8`).**
   - `TodoTrackingCapability`(`nativeAvailability`, `captureKind`, `canDisableNative`, `scopedMcp`)의 누락·미지 값은 `unknown`/`none`으로 fail-closed한다.
   - `native_structured_plan_tool`: 쓰기 권한 허용 + `nativeAvailability == available` + `captureKind != none`. 대체 MCP는 `tools/list`에서 빼고 직접 호출도 거절한다.
   - `fallback_mcp_todo_tool`: 쓰기 권한 허용 + `!host_harness_disabled` + `scopedMcp == true` + (`nativeAvailability == unavailable` 또는 `canDisableNative == true`이고 네이티브 비활성 확정). 턴 범위 `afdesk_todo` 도구(`read | replace | patch | split | remove | clear`, `operationId` + `baseRevision` 필수, `sessionId`/사용자 체크리스트 인자 금지) 하나만 연다.
   - `observe_only`: `unknown`, 관찰 불가 네이티브 도구, MCP 미지원, `host_harness_disabled`, 읽기 전용·닫힌 작업 세션 범위(`§54.5` 3도구 보존, `ReadOnlyExplorer` 기존 3도구 보존).
   - `disabled`: `no_tools`, `unattended_reject`, 보관·삭제 세션, `mobile:readonly`(`mobile:readonly`는 허용된 읽기 갱신만 수신하고 쓰기는 0건).
4. **와이어 검증과 예산을 고정한다.**
   - 상수: `SESSION_TODO_MAX_ENTRIES = 256`, `SESSION_TODO_MAX_TEXT_CHARS = 280`, `SESSION_TODO_MAX_ENTRY_ID_CHARS = 128`, `SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES = 512`, `SESSION_TODO_STALL_REMINDER_MAX_BYTES = 256`, `SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN = 1`, `SESSION_WORK_ITEMS_MAX_ROWS = 200`.
   - `activeTodoPlan`은 `null`(미발행)과 `entries: []`(명시적 비우기)를 구분한다.
   - ID 없는 `patch`/`split`, 자식 2개 미만 또는 `supersedesId` 없는 `split`, 비어 있지 않은 `clear`, `completeInput: false`인 `replace_complete`, `confirmed: false` 쓰기, NUL·길이 초과·중복 ID를 거절한다.
5. **기존 표지와 스트림 의미를 유지한다.**
   - 새 `CapabilityId`를 등록하지 않는다. 런타임 배선 뒤에도 `server-rs/crates/af-protocol/src/capabilities.rs:29-139`에 등록하지 않았으며, `CONTRACTS.md` §28도 같은 내용으로 맞췄다.
   - `liveTodoStream`은 대체 MCP `afdesk_todo`가 가능해도 `false`를 유지한다. 네이티브 실시간 스트림 지원 여부와 혼동하지 않는다.

## 4. Class A / Class B 경계 및 Unship 조건

[`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md) §2.3과 [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md) §2.5–2.6에 따라 영구 코어(Class A)와 삭제 가능 보완(Class B)을 분리한다.

| 부류 | 대상 | `AFDESK_B_OFF=1` 동작 |
|---|---|---|
| **Class A (영구 코어)** | `session_todos` 저장 계약, `resolve_todo_tracking_mode`, `TodoPlanChangeEnvelope` 검증, `session_work_items` 보호·`expectedRevision` 정책, `run.done` 분리, `af-protocol/src/session_todos.rs` | 상시 유지. 생략하지 않는다 |
| **Class B (삭제 가능 보완)** | `session_todos_fallback.rs`의 `afdesk_todo` 대체 MCP 도구 노출·실행과 `[Active AI Plan]` 압축·재개 프롬프트 블록(512 B), 턴당 최대 1회 정체 리마인더(256 B, 검증 함수만 있고 보내는 코드는 없음) | 즉시 차단. 공개 와이어 사유는 `host_harness_disabled`만 사용한다(`af-protocol` 내부에 `class_b` 용어를 두지 않는다) |

- **Unship 조건 (`3~6개월` 또는 주요 모델 업그레이드 시 재검토):**
  - 다단계 작업 `>= 200`건에서 네이티브 경로만으로 등록·전이 반영률 `>= 99%`를 달성하고,
  - 단순 질의 `>= 200`건에서 자동 생성 `0`건을 확인하며,
  - 오프라인 압축 보존율 `100%`를 검증하면,
  - Class B 대체 MCP(`afdesk_todo`), `[Active AI Plan]` 압축·재개 블록, 정체 리마인더 하네스를 단일 diff로 제거한다.

## 5. 미확인 사항

- `[미확인]` 실제 모델별 `TodoTrackingCapability` 실측 값. 지금 어댑터 선언은 claude·codex·agy가 네이티브 사용 가능, grok이 네이티브와 대체 MCP 모두 사용 불가다(`providers/`의 `native_availability`, `scoped_mcp`).
- `[미확인]` §4의 제거 조건을 재는 실측. 아직 기록이 없다.
