# ADR-0025: 그룹 룸 답장 대상(`replyTarget`), 작업 공간 표시 및 `af` 코딩 코어 위임

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05
- **적용 범위**: `server-rs` (`af-desk-db`, `af-desk-server`), 데스크톱·웹·모바일 클라이언트 계약
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0024`](0024-scoped-bot-workspace-write.md)

**결정 한 줄:** 봇·그룹 룸의 코딩 위임은 단일 `af_cli` 경로로 `af start`를 호출해 `af_delegations`에 기록하고 `af status`의 `run.done`과 시험 변조 판정을 확인했을 때만 완료 요약을 회신하며, 그룹 룸 메시지는 명시적 `replyTarget`(`bot` / `all`)과 턴 소요 시간(`durationMs`)·작업 공간 정보(`workspacePath`, `workspaceLabel`)를 서버가 결정적으로 제공한다.

---

## 1. 배경 및 문제

1. **봇/룸에서 실제 코딩 코어(`af`)로의 연결 단절**: 그룹 룸의 `start_coding_new_branch` 카드 확정 시 실제 `af start` 위임 없이 코딩 세션 프리필만 반환했고, 1:1 봇·그룹 룸에서 직접 `af` 코딩 위임을 시작하거나 `run.done` 완료 결과를 대화창으로 회신받을 수 없었다.
2. **그룹 룸 대상 지정의 멘션 의존성 및 전체 봇 순회 부재**: 특정 봇 1명에게 작업 폴더 쓰기(`ADR-0024` B+)를 맡기려면 사용자가 매번 `@봇이름`을 직접 입력해야 했고, 코디네이터/파이프라인 룸에서 모든 활성 봇의 의견을 한 번에 안전하게(읽기 전용으로) 순회 수집할 방법이 없었다.
3. **그룹 룸 작업 공간 및 응답 시간 메타데이터 부재**: 클라이언트가 룸 하단에 `📁 <폴더명>` 표시기나 봇 답장 헤더의 `Ns 작업 완료` 지표를 그리려면 서버 응답에 `workspacePath`/`workspaceLabel`과 `durationMs`가 포함되어야 한다.

---

## 2. 핵심 결정

### 2.1 `af` 코딩 코어 위임 (`Class A` 영구 코어 경계)

- **단일 실행 경로 (`features/af_cli/delegation.rs`)**:
  - `POST /api/bots/rooms/:id/cards/:cardId/commit` (`actionKind: "start_coding_new_branch"`), `POST /api/bots/rooms/:roomId/delegate-af`, `POST /api/bots/:botId/delegate-af`가 모두 기존 `af_cli::cli::build_af_op_argv("start", ...)` 및 `invoke_af_with_options` 단일 경로를 통해 `af start`를 실행한다.
  - 상태 변경은 `af` 동사만 수행하며 원장 파일을 직접 수정하지 않는다.
- **기존 `af_delegations` 테이블 재사용 (`af-desk-db-bots/src/af_delegations.rs`)**:
  - 이 결정은 새 표 없이 기존 `af_delegations` 테이블에 `create_af_delegation`, `update_af_delegation_status`, `get_af_delegation`, `list_af_delegations`를 제공한다. 제출 상태, 완료 봉인(`af_run_seals`), 워크플로 연결은 뒤에 마이그레이션으로 더했다.
  - 종료 상태(`DONE_VERIFIED`, `FAILED`, `CANCELLED`)는 불변이며 `host_adopt` 복구 검증 계약과 일치한다.
- **`run.done` 진실 기준 백그라운드 폴러 및 회신**:
  - `af start`가 반환한 실제 `af_run_id`를 기록한 뒤 경량 백그라운드 폴러가 `af status --board --run <af_run_id>`를 주기적으로 읽기 전용 조회한다.
  - `DONE_VERIFIED`는 `desired == "done"`, `--summary`의 커밋과 검증 결과, 원장의 `run.done` 이벤트, 시험 변조 판정 통과를 모두 확인했을 때만 확정한다(`CONTRACTS.md` §26.2). 자기 신고 텍스트나 `desired == "live"` 상태의 `card_state`는 완료로 취급하지 않는다.
  - 종료(`done` / `aborted` / `failed`) 시 `af_delegations`를 갱신하고 원 발신 그룹 룸(`append_p4_room_notice_message`) 또는 1:1 봇 대화(`append_bot_chat_notice_message`)에 `afRunId`·프로젝트·브랜치·워크트리·커밋 요약이 포함된 간결한 한국어 완료 메시지를 게시한 뒤 실시간 이벤트를 푸시한다.
- **우아한 프리필 폴백 (`delegated: false`)**:
  - 룸 위임의 프로젝트 미지정(`project_not_specified`), 비-Git 디렉터리(`not_a_git_repo`), `af` 실행 파일 부재(`af_unavailable`), 미지원 프로바이더(`unsupported_af_coding_provider`), 또는 `af start` 거절/타임아웃 시 HTTP 오류로 크래시하지 않고 `delegated: false`, 한국어 `reason`, `fallbackReasonCode`, 기존 `prefill`(`projectId`, `branchName`, `task`, `defaultBranch`)을 반환한다. 1:1 봇 위임에서 프로젝트가 없으면 400 `project_required`다. 정지 상태도 예외다. `host_boot_hold`·`scope_paused`·`project_paused`는 409로 거절한다(`project_paused`는 `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs:1917,1976`에서 `is_project_scope_paused`로 확인한다). *(구 `estop_active` 403은 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지하며 먼저 제거하지 않는다.)* `general` 프로젝트는 400, `mixed` 프로젝트는 403으로 거절한다(ADR-0043).

### 2.2 그룹 룸 `replyTarget`, `durationMs`, 작업 공간 정보

- **`POST /api/bots/rooms/:rid/messages`의 선택적 `replyTarget`**:
  - `{ "mode": "bot", "botId": "<id>" }`: 메시지 저장 전에 해당 봇이 룸의 활성 멤버인지 검증(미충족 시 `400 invalid_reply_target`, 메시지 미저장)하고, `targeted_single = true`로 해당 1개 봇만 실행한다. `@봇이름` 입력 없이도 `ADR-0024` B+ 룸 작업 폴더 쓰기가 정상 작동한다.
  - `{ "mode": "all" }`: `room_lock` 아래에서 룸의 모든 활성 멤버 봇을 로스터 순서대로 각 1회씩 순차 실행한다. 다중 봇 간 파일 경합·덮어쓰기를 막기 위해 `targeted_single = false`로 강제해 항상 `ReadOnly` 권한만 부여한다.
  - 생략 또는 `null`: 기존 멘션/모드 기반 라우팅 동작을 그대로 유지한다.
- **봇 답장 소요 시간 (`durationMs` / `elapsedMs`)**:
  - `RoomMessageMeta`에 `duration_ms`를 저장(기존 `envelope_xml` JSON 활용, 스키마 변경 0건)하고 `RoomBotTurnCommit`에서 측정된 밀리초를 기록해 `durationMs`와 `elapsedMs`로 직렬화한다.
- **룸 작업 공간 정보 (`workspacePath`, `workspaceLabel`)**:
  - `GET /api/bots/rooms`, `GET /api/bots/rooms/:rid`, `POST /api/bots/rooms`, `PATCH /api/bots/rooms/:rid` 응답에 형제 격리 룸 경로(`<data_dir_name>-workspaces/rooms/<room_id>`)와 폴더 기준 이름(`workspaceLabel`)을 포함한다.
- **경계 경화(Round 3 마이너 수정)**:
  - `BotWorkspaceWrite` `@bot` 세션 핸드오프 시 이전 첨부 요약에서 원시 디스크 경로(`$DATA_DIR/...`)를 제거하고 파일명만 전달한다.
  - `GET /api/bots/:botId/messages?conversationId=...` 쿼리 파라미터를 `POST` 경로와 동일하게 `trim()` 처리한다.

---

## 3. 대안 및 영향 비교

| 대안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **A. 카드 확정 시 프론트엔드 프리필만 유지** | `server-rs` | 구현 변경 없음 | 사용자가 코딩 세션을 수동으로 다시 열어야 하고 봇/룸으로 `run.done` 결과가 돌아오지 않음 |
| **B. 채택: 단일 `af_cli` 위임 + `af_delegations` + `run.done` 폴러 + 프리필 폴백** | `af-desk-db`, `af-desk-server`, 클라이언트 | 실제 Git 저장소+`af` 환경에서 원클릭 위임·완료 회신, 미지원 환경에서는 크래시 없는 프리필 폴백 유지 | 백그라운드 폴러 수명 및 `af status` JSON 계약 유지 필요 |
| **C. `replyTarget: { mode: "all" }`에서도 병렬 실행 또는 쓰기 허용** | `room_runner.rs` | 전체 응답 지연 단축 | 동일 룸 작업 폴더에서 다중 봇 쓰기 경합 및 `room_lock` 직렬화 계약 위반 위험 |

---

## 4. Class A/B 경계 및 Unship 조건

- **Class A 영구 코어**: `af` 동사 단일 위임 경계, `run.done` 기반 완료 진실 검증, `af_delegations` 원장 기록, `replyTarget` 활성 멤버 검증 및 `all` 모드 `ReadOnly` 강제는 모델·CLI 진화와 무관하게 유지한다.
- **Class B 삭제 가능 영역**: 폴링 기반 `af status --board --run` 감시 루프는 향후 호스트 전역 `af status --all --watch --events` 이벤트 스트림 구독으로 통합·대체(Unship)할 수 있도록 `features/af_cli/delegation.rs` 단일 모듈에 격리한다.
- **검증**: `af-desk-db` `af_delegations`·`rooms` 단위 테스트, `af-desk-server` `delegation`·`room_runner`·`session_runner` 단위 테스트 및 `tests/s8_bundle_3/af_delegation_and_room_reply_target_e2e.rs` 통합 테스트.
