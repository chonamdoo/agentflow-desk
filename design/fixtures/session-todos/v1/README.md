# 프로바이더 무관 자율 Todo 수명주기 공용 fixture (`v1`)

`CONTRACTS.md` `§18.4` · `§28` · `§28.1` · `§30.5` · `§33` · `§54.5` · `§55`, `ADR-0042`의 D23 S0 + S1C 계약을 서버·Web·Mac GPUI·iOS·Android가 같은 기준으로 검증하는 공용 데이터다.

## 공통 불변식

- 한 턴 시도는 최대 하나의 쓰기 주체(`TodoTrackingMode`)만 가진다.
- `nativeAvailability`·`captureKind`가 `unknown`/`none`이면 `observe_only`로 fail-closed한다.
- `fallback_mcp_todo_tool` 선택 시에만 `afdesk_todo`를 노출한다. 그 밖의 모드에서는 목록에서 빼고 직접 호출도 거절한다.
- AI 계획(`session_todos`)의 `completed` 개수나 턴 종료는 `run.done`, `verified_done`, 사람 승인을 합성하지 않는다.
- AI는 사람이 만들거나 편집했거나 고정한(`pinned`) `session_work_items` 행을 덮어쓰지 못하고 자동 복사하지 않는다.
- `liveTodoStream`은 대체 MCP(`afdesk_todo`) 지원 여부와 무관하게 네이티브 실시간 스트림 지원만 뜻한다.
- fixture에는 비밀·토큰·프로바이더 이름 리터럴·경쟁 제품명·`class_b` 와이어 토큰을 넣지 않고 합성 ID(`provider-alpha`, `provider-beta`, `provider-gamma`, `provider-delta`)만 사용한다.

## 파일 목록

| 파일 | 검증 대상 |
|---|---|
| `01-todo-tracking-modes.json` | `TodoTrackingCapability` + `TodoTrackingContext` → `TodoTrackingDecision` 16개 케이스, 빈 객체·미지 enum `unknown` fail-closed |
| `02-plan-change-and-lifecycle.json` | `activeTodoPlan`(`null` vs `entries: []` vs 활성 계획), 유효·거절 `TodoPlanChangeEnvelope`, 턴 종료 바깥 카드 닫힘 규칙 |
| `03-work-item-protection-conflicts.json` | `session_work_items` 보호 정책(`pinned`, `humanProtected`, `lastEditor`, `expectedRevision`), 충돌 코드 6종 |
| `04-fallback-mcp-and-compaction-budget.json` | `afdesk_todo` 6개 동사 요청·응답, 미지 필드(`sessionId` 등) 거절, 압축 요약(512 B)·정체 리마인더(256 B, 턴당 1회) 예산 |
| `05-access-control-and-completion-boundary.json` | 호출자 9종 권한 표, `AFDESK_B_OFF=1` 와이어 사유(`host_harness_disabled`), `run.done`·`liveTodoStream`·`CapabilityId` 경계 |
