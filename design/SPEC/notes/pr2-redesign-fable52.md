<!-- model: claude-fable-5-2 (high) · 2026-12-03 · 입력: main @ e0f32320 코드 직접 읽기(server-rs의 af-desk-db·af-desk-server·af-redact·af-arch-lint, app/apps/server의 drizzle·schema-p5.ts, app/apps/web bots, app/packages/contracts events.ts, experiments/desk-gpui, mobile/android, mobile/ios, design/model), Round 3 듀얼 리뷰 2건(r3-opus55.md·r3-codex62sol.md, a49bfe8b 기준), CONTRACTS.md §26, storage-retention-compaction-paging-design.md, server-rs/Cargo.lock 패키지 목록 · 하지 않은 것: 저장소 수정, 구현, 빌드·테스트 실행, 유료 모델 호출, 비밀 파일 열람, Claude/Codex CLI 실출력 채집, docs/adr/0001·0008·0013 본문 정독, SSE 송신부·CONTRACTS §0/§9 본문 확인 -->

# Step-Back 재설계: PR-2a · PR-2b · PR-2c 아키텍처·계약 정본

**근거 표기.** `경로:줄`은 `e0f32320`에서 직접 읽은 줄이에요. `(R3@a49bfe8b)`는 리뷰 파일이 인용한 줄이라 `e0f32320`과 다를 수 있어요. 읽지 못한 사실은 `[추정]` 또는 `확인 안 함`으로 적었어요.

**요청 전제와 다른 사실 8건.** 설계는 아래 사실을 기준으로 했어요.

| # | 요청의 전제 | `e0f32320`의 사실 |
|---|---|---|
| 1 | 1:1 봇 `--resume` 토큰이 영속된다 | 영속이 없어요. `bot_chat_runner.rs:2012`, `:2028`이 `resume_token: None`, `:1228`이 `incoming_resume_token: None` 고정이고 `schema-p5.ts:277-293` `botConversations`에 resume 컬럼이 없어요. PR-2b는 수정이 아니라 **신규 도입**이에요. |
| 2 | `computer_use/mod.rs`가 스크린샷을 만든다 | `computer_use/` 전체에 png·base64·screenshot 매치가 0건이에요. PNG 생산자는 `mcp_endpoint.rs:1014-1025` 하나예요. |
| 3 | `is_valid_png_base64` 휴리스틱이 있다 | `e0f32320`에는 없어요(R3@a49bfe8b에만 있음). `redact_mcp_output`(`mcp_endpoint.rs:354-390`)에 PNG 면제 자체가 없어요. |
| 4 | Drizzle `meta/_journal.json`을 갱신한다 | 파일이 없어요. 폴더별 `migration.sql` + `snapshot.json` 체인이고, Rust는 런타임에 폴더를 읽어 적용해요(`migrate.rs:301-390`). |
| 5 | `.agent-flow/arch-rules.toml`에 규칙을 추가한다 | 파일이 없어요. PR-2c가 이 저장소 최초의 규칙 파일과 `.agent-flow/checks/`를 만들어요. |
| 6 | Web에 `bot-message-merge.ts`·페이징·`loadingOlder`가 있다 | 없어요. `app/apps/web/src`에서 `bot.chat.message`·`bot.chat.progress` 매치도 0건이에요. Web은 신규 구현이에요. |
| 7 | 턴 큐·티켓이 있다 | 없어요. 대화별 취소 맵(`bot_chat_runner.rs:4456`)과 전역 세마포어 4(`:54`)뿐이고 대화별 직렬화가 없어요. |
| 8 | `status_code`가 완료 상태를 담는다 | Rust에서 읽기만 하고 쓰는 곳이 0건이에요. `phase`는 이벤트 payload에만 실리고 행에는 저장되지 않아요(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3451-3458`). |

---

## §1. 핵심 결정 요약

| # | 축 | 확정안 | 기각안과 이유 |
|---|---|---|---|
| D1 | 완료 상태 정본 | `bot_chat_messages.phase` 영속 컬럼(`pending·pass1·pass2·done·failed`). `isFinal`은 `phase ∈ {done, failed}`의 파생값으로 와이어에만 실어요. | `status_code` 재사용: 쓰는 곳 0건인 nullable 컬럼이라 백필 의미가 모호해요. `isFinal` 불리언 컬럼: 실패와 완료를 구분하지 못해요. |
| D2 | 와이어·롤아웃 | HTTP 행(레거시·페이지 양쪽)과 `bot.chat.message` payload에 `phase`·`isFinal`을 추가해요. 순서는 Drizzle → 서버 → 클라이언트(순서 무관)예요. `phase`가 없으면 클라이언트는 `unknown`(비종결)으로 다뤄요. | `bot.chat.delta/done` payload에 필드 추가: `events.ts:177-205`가 `.strict()`이고 Rust 서버는 이 이벤트를 발행하지 않아요. |
| D3 | 병합·필터·스트림 해제 | 처리 순서를 요청 바인딩 → 대화 정확 일치 필터 → `contentRevision` 전순서 병합 → `isFinal` 판정 → 스트림 해제로 고정해요. 문자열·길이·`contentRevision > 0` 휴리스틱은 전부 삭제해요. | 휴리스틱을 남기고 `phase`를 보조로 쓰기: R3의 핑퐁 원인(M1-R3, m1, M8-R2)이 그대로 남아요. |
| D4 | Web 커서 연속성 | 단일 연속 세그먼트 + **gap이면 리셋**. `exhausted` 플래그는 없애고 `olderCursor`만 둬요. older 요청은 `{conversationId, generation, beforeSeq}` 토큰에 바인딩해요. | gap-cursor 다중 세그먼트: 세그먼트 병합·스크롤 앵커 경우의 수가 늘어 4번째 리뷰 라운드 위험이 커요. gap은 끊긴 동안 한 페이지(40~100건) 넘게 쌓였을 때만 생겨요. |
| D5 | resume 저장·회전 | `bot_conversations`에 `resume_token`·`resume_binding_hash`·`resume_epoch`. 프로바이더 기동 전 동기 트랜잭션에서 NULL화하고 메모리로 넘겨요. 회전은 `done` 커밋과 같은 트랜잭션에서만 해요. | 턴 종료 시 정리: 크래시·취소·실패 경로마다 정리 코드가 필요하고 하나만 빠져도 낡은 세션을 이어가요(R3 MAJOR M1-R2). |
| D6 | `user_seq`·큐 원자 순서 | `TurnOrderRegistry`의 동기 뮤텍스 하나 안에서 "DB 커밋(`user_seq` 부여) → 티켓 push"를 수행해요. 그 밖의 DB 호출은 임계 구역 밖이에요. | 커밋 후 별도 단계로 큐 삽입: 두 요청의 순서가 뒤바뀔 창이 생겨요(R3 m2). 대화별 async 뮤텍스: 블로킹 DB 호출을 await 경계에 걸치게 돼요. |
| D7 | 세션 없음·증거·재시도 | `ProviderError::SessionNotFound` + 원시 프로토콜 카운터 `TurnExecutionEvidence`. 재시도는 §3.3의 불리언 식 하나로만 결정하고 1회예요. Claude/Codex 시그니처 허용 목록은 실 픽스처 채집 전까지 **비워서** 출하해요. | 활동 라벨로 도구 실행 판단: 등록된 도구명만 잡고 ACP에는 전달되지 않아요(`drivers.rs:186-198`, `:1825-1897`). `failed to resume` 부분 문자열: 부수효과가 있었던 실패도 재시도해요. |
| D8 | 임계치·estop·모델 | `should_reseed_bot_resume`(`bot_chat_runner.rs:1006-1014`)의 `>=`와 `min(90_000, context_window/2)`를 그대로 정본으로 써요. estop이면 pre-clear도 기동도 하지 않아요. `resume_reseed_model.rs`를 코드보다 먼저 올려요. | `>` 임계치: 경계값 턴이 한 번 더 resume돼요. |
| D9 | PNG 검증·타입 경계 | `af-redact`에 순수 Rust `VerifiedPngBytes`·`PngImageBlock`. 면제는 내용이 아니라 **타입(출처)** 으로 해요. 텍스트 청크는 마스킹하지 않고 거부해요. | JSON 문자열에서 PNG 추측: 접두사·길이·문자집합만 봐서 우회돼요(R3 B2). 텍스트 청크 내용 검사: 잠금 파일에 inflate가 없어 `zTXt`를 풀 수 없어요. |
| D10 | 마스킹 엔진 | `scan_secret_spans` 단일 스팬 엔진을 `inspect_*`와 `redact_*`가 공유해요. `self_improvement.rs`의 자체 표·마스킹 함수는 삭제해요. | 탐지기와 마스커 따로 유지: 탐지되지만 부분 마스킹이 없는 종류(PEM, 접두사 토큰, JWT)가 생겨 전체 마커로 떨어져요. |
| D11 | 회귀 코퍼스 | `server-rs/crates/af-redact/tests/corpus/cases/*.case` 고정 파일 + 5개 공통 단언. | 테스트 함수 안 인라인 문자열: 종류×변형 매트릭스의 빈칸이 보이지 않아요. |
| D12 | SSOT 린트 | `check_adapter` 규칙 `secret-prefix-ssot` + 쌍 픽스처. 범위는 `server-rs/crates/**/*.rs`(`af-redact` 제외), 모드는 `blocking`. | `diff_token_ratchet`: 문자열 리터럴을 지운 코드에서만 토큰을 찾아(`universal.rs:305-334`) 접두사 표를 못 잡아요. |

범위 밖으로 둔 R3 항목: m3(용어 "전체 정지" 대 "전체 봇 멈춤"), M10-R2(Vision PUT).

---

## §2. PR-2a — 구조화 스트림 완료 상태 계약

### 2.1 DDL · 상태 전이 · 고아 행 reconcile

마이그레이션 폴더는 `app/apps/server/drizzle/20261203090000_bot_message_phase/`예요. `schema-p5.ts:295-332` `botChatMessages`에 `phase: text("phase").notNull().default("done")`와 부분 인덱스를 추가하고 `pnpm db:generate`로 `snapshot.json`을 만들어요. 트리거는 `20261202120000_conversation_storage_tiers/migration.sql:109-131`의 선례대로 `migration.sql`에 손으로 붙여요.

```sql
ALTER TABLE `bot_chat_messages` ADD COLUMN `phase` text DEFAULT 'done' NOT NULL;
--> statement-breakpoint
UPDATE `bot_chat_messages`
SET `phase` = 'failed',
    `reason_code` = COALESCE(`reason_code`, 'orphaned_backfill'),
    `content_revision` = `content_revision` + 1
WHERE `role` = 'assistant'
  AND `content` IN ('', '1단계 심화 프롬프트 재작성 중…', '생각 중…');
--> statement-breakpoint
CREATE INDEX `idx_bot_chat_messages_open_phase`
ON `bot_chat_messages` (`conversation_id`, `seq`)
WHERE `phase` NOT IN ('done', 'failed');
--> statement-breakpoint
CREATE TRIGGER `trg_bot_chat_messages_phase_insert_domain`
BEFORE INSERT ON `bot_chat_messages`
FOR EACH ROW
WHEN NEW.`phase` NOT IN ('pending', 'pass1', 'pass2', 'done', 'failed')
BEGIN
  SELECT RAISE(ABORT, 'bot_message_phase_domain');
END;
--> statement-breakpoint
CREATE TRIGGER `trg_bot_chat_messages_phase_update_guard`
BEFORE UPDATE OF `phase` ON `bot_chat_messages`
FOR EACH ROW
WHEN NEW.`phase` NOT IN ('pending', 'pass1', 'pass2', 'done', 'failed')
  OR (OLD.`phase` IN ('done', 'failed') AND NEW.`phase` <> OLD.`phase`)
BEGIN
  SELECT RAISE(ABORT, 'bot_message_phase_terminal');
END;
```

- CHECK 제약 대신 트리거를 쓰는 이유: 테이블 CHECK를 더하면 Drizzle이 테이블을 재생성해 기존 `trg_bot_chat_messages_after_insert`가 사라질 수 있어요 `[추정]`. `ADD COLUMN`은 Rust 적용기가 멱등으로 건너뛰어요(`migrate.rs:392-414`).
- 백필의 문자열 비교는 **이 마이그레이션 한 번**만 쓰는 데이터 이행이에요. 정확 일치 세 가지만 잡아요(`bot_chat_runner.rs:147-148`의 상수와 빈 문자열).
- **남는 한계**: 과거에 `…실행 중…`으로 끝난 채 멈춘 행과 `Queued for bot …`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3369`) 행은 완료 답변과 구분할 수 없어 `done`으로 남아요. 접미사 `LIKE`는 정상 답변을 실패로 바꿀 수 있어 쓰지 않아요(R3 m1과 같은 오류).

**상태 전이표.** 순위는 `pending=0, pass1=1, pass2=2`, 종결은 `done`·`failed`예요.

| 현재 ＼ 요청 | pending | pass1 | pass2 | done | failed |
|---|---|---|---|---|---|
| pending | 허용 | 허용 | 허용 | 허용 | 허용 |
| pass1 | 거부 | 허용 | 허용 | 허용 | 허용 |
| pass2 | 거부 | 거부 | 허용 | 허용 | 허용 |
| done | 거부 | 거부 | 거부 | 거부 | 거부 |
| failed | 거부 | 거부 | 거부 | 거부 | 거부 |

`update_bot_chat_message_on_conn`의 UPDATE(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:967-976`)를 아래로 바꿔요. 본문·`phase`·`content_revision`이 한 문장에서 같이 바뀌어요.

```sql
UPDATE bot_chat_messages
SET content = ?2,
    tool_events_json = ?3,
    phase = ?4,
    reason_code = ?5,
    content_revision = content_revision + 1
WHERE message_id = ?1
  AND role = 'assistant'
  AND phase NOT IN ('done', 'failed')
  AND (CASE phase WHEN 'pending' THEN 0 WHEN 'pass1' THEN 1 ELSE 2 END) <= ?6
RETURNING bot_id, conversation_id, content_revision, phase
```

- 0행이면 `DbError { code: "bot_message_phase_conflict" }`를 돌려줘요. 이벤트는 발행하지 않아요.
- `update_bot_chat_message_content_with_phase_and_tool_events`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3426-3463`)의 `phase: &str` 인자를 `af-desk-db`의 `BotMessagePhase` enum으로 바꿔요.
- 러너 호출 대응: `:4226` → `Pass1`, `:4269` → `Pass2`, `:4400` → `Done`, `:4405-4441` → `Failed`.
- assistant placeholder INSERT(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3372-3376`)는 `phase = 'pending'`을 명시해요. `bot_chat_messages`에 INSERT하는 다른 지점은 구현자가 Grep으로 전수 확인해요(확인 안 함). 나중에 UPDATE로 채워지는 assistant 행만 `pending`이고 나머지는 기본값 `done`이에요.
- `bot.chat.progress`의 `phase`(`pass1·pass2·single·synthesis` 등, `bot_chat_runner.rs:2259-2266`)는 **별도 어휘**예요. 표시 라벨 전용이고 클라이언트는 여기서 완료를 추론하지 않아요.

**고아 행 reconcile은 3겹이에요.**

| 겹 | 시점 | 동작 |
|---|---|---|
| 1 | 종결 기록 실패(`bot_chat_runner.rs:4438-4440`의 `eprintln!` 자리) | `failed` 기록을 최대 3회 재시도해요. |
| 2 | 턴 태스크 panic·drop | §3.2 `TurnTicket`의 `Drop`이 종결 미커밋이면 `failed`(`reason_code = 'abandoned'`) 기록을 블로킹 풀에 넘겨요. |
| 3 | 부팅 | `migrate.rs:205-210`의 repair 훅 옆에 `reconcile_open_bot_messages_on_conn`을 추가해요. |

```sql
UPDATE bot_chat_messages
SET content = CASE phase WHEN 'pending' THEN '실행 실패 · 서버 재시작으로 중단됨' ELSE content END,
    phase = 'failed',
    reason_code = 'orphaned_on_boot',
    content_revision = content_revision + 1
WHERE role = 'assistant'
  AND phase NOT IN ('done', 'failed')
```

`pending`의 본문은 정의상 서버 placeholder라 교체해도 모델 출력을 잃지 않아요. **`init_connection`이 연결마다 도는지 프로세스당 1회인지는 확인 안 했어요.** 연결마다 돈다면 살아 있는 턴을 죽이므로 이 reconcile은 DB를 처음 여는 1회 경로로 옮겨야 해요.

### 2.2 HTTP · SSE · WS 와이어와 롤아웃

| 표면 | `e0f32320` | 변경 |
|---|---|---|
| `GET /api/bots/:id/messages` 레거시 행(`server-rs/crates/af-desk-db-bots/src/read_bots.rs:1176-1218`) | `statusCode`, `contentRevision` | `phase`, `isFinal` 추가 |
| 같은 경로 페이지 행(`history_paging.rs:326-345`) | `pageSeq`, `contentRevision`, `statusCode` | `phase`, `isFinal` 추가 |
| 페이지 응답 `conversationId`(`history_paging.rs:366`) | 요청 필터를 그대로 반사, 미지정이면 `null` | 서버가 고른 실효 대화 ID를 항상 반환 |
| WS `bot.chat.message` 갱신(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3451-3458`) | `{botId, conversationId, messageId, phase, contentRevision, toolEvents}` | `isFinal` 추가, `phase`는 영속값과 동일 |
| WS `bot.chat.message` 삽입(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3377-3382`) | `{botId, conversationId, messageId}` | 변경 없음 |
| `bot.chat.progress`(`bot_chat_runner.rs:2268-2308`) | 휘발 라벨 | 변경 없음 |
| `TerminalProgressGate`(`ws_hub.rs:53-100`) | `done·failed`를 종결로 기록 | 변경 없음 |
| SSE(`bot_run_events`) | 확인 안 함 | `bot.chat.message`를 중계한다면 같은 payload 객체를 그대로 통과시켜요. 별도 스키마를 만들지 않아요. |

`statusCode`는 값을 쓰지 않는 상태로 그대로 둬요. `BotChatDeltaPayload`·`BotChatDonePayload`(`events.ts:177-205`)는 건드리지 않아요.

**호환 매트릭스.**

| 서버 | 클라이언트 | 동작 |
|---|---|---|
| 신 | 구 | 추가 필드는 무시돼요. iOS `Codable`은 기본이 무시예요. GPUI serde와 Android DTO의 미지 키 무시는 확인 안 함 — 각 클라이언트 PR의 첫 Red 시험으로 고정해요. `phase: "pending"`은 GPUI `parse_bot_chat_phase`(`realtime.rs:882-891`)에서 `None`이 돼요. |
| 구 | 신 | `phase`가 없으니 `unknown`. HTTP 행으로는 스트림을 해제하지 않고, 진행 표시는 라이브 버퍼 유무로만 정해요. 소켓 재연결 초기화(`bots.tsx:633-640`)가 버퍼를 지워요. |

**롤아웃 순서.**

1. Drizzle PR(#201 범위): 컬럼·인덱스·트리거. 구 Rust 서버는 새 컬럼을 모르고 기본값 `done`으로 써요.
2. 서버 PR(#202): `phase` 기록, 가드, reconcile, 와이어 필드.
3. 클라이언트 PR 4개(#203 GPUI, #204 Web, #207 iOS, #208 Android): 서로 순서 무관. 각 PR이 관용 파서, `phase` 기반 로직, 휴리스틱 삭제를 한 번에 해요.

1과 2 사이에 배포된 구 서버는 placeholder도 `done`으로 써요. 그래서 **1과 2는 같은 릴리스에 묶어요.**

### 2.3 전 클라이언트 휴리스틱 삭제 · 병합 · 스트림 해제

**삭제 대상(전부 `e0f32320` 줄).**

| 클라이언트 | 삭제 | 위치 |
|---|---|---|
| GPUI | `is_placeholder_bot_assistant_content`, `is_finalized_bot_assistant_message`와 사용처 | `bots_pane.rs:17105-17117`, `:17135-17137`, `:17214`, `:17252-17254` |
| GPUI | `should_replace_bot_view_message`의 길이 비교와 `created_label == "응답 중"` | `bots_pane.rs:761-798` |
| GPUI | `content_revision.is_some_and(\|r\| r > 0)` 보존 조건 | `bots_pane.rs:2570` |
| GPUI | `merge_chat_snapshot`의 `should_replace… && !live.content.trim().is_empty()` | `bots_pane.rs:6677` |
| Web | `m.messageId === current.messageId \|\| m.seq > current.baselineAssistantSeq` 스트림 해제 | `bots.tsx:388-398` |
| Web | `contentRevision > 0` 완료 판정, `inProgressMessageIds` | `bot-message-merge.ts:139` (R3@a49bfe8b) — `main`에 들여오지 않아요 |
| Android | `shouldReplaceMessageContent` | `MviContracts.kt:551-571` |
| Android | 빈 `conversationId` 통과, 행에서 대화 재추론 | `MviContracts.kt:589-598`, `:367-393`, `AppViewModels.kt:593-604` |
| iOS | `MessageRevisionMergePolicy.shouldReplace` | `SurfaceModels.swift:1355-1377` |
| iOS | 빈 `conversationId` 통과, 재추론 | `Reducers.swift:958-969`, `:780-817` |

**단일 알고리즘.** 네 클라이언트가 같은 다섯 단계를 같은 순서로 구현해요. 대화 필터가 병합과 완료 판정보다 **먼저**예요.

```ts
type Phase = "pending" | "pass1" | "pass2" | "done" | "failed" | "unknown";

const isFinal = (phase: Phase): boolean => phase === "done" || phase === "failed";

function parsePhase(raw: unknown): Phase {
  return raw === "pending" || raw === "pass1" || raw === "pass2" || raw === "done" || raw === "failed"
    ? raw
    : "unknown";
}

function resolveTarget(state: State, req: PageRequest, resp: PageResponse): string | null {
  if (req.botId !== state.activeBotId) return null;
  if (req.conversationId !== state.activeConversationId) return null;
  if (req.conversationId !== null) {
    return resp.conversationId === null || resp.conversationId === req.conversationId
      ? req.conversationId
      : null;
  }
  return resp.conversationId || null;
}

function pick(local: Row | undefined, incoming: Row): Row {
  if (!local) return incoming;
  if (incoming.contentRevision !== local.contentRevision) {
    return incoming.contentRevision > local.contentRevision ? incoming : local;
  }
  if (isFinal(local.phase) && !isFinal(incoming.phase)) return local;
  return incoming;
}

function shouldReleaseStream(stream: Stream, merged: Row[], terminal: TerminalEvent | null): boolean {
  if (
    terminal &&
    terminal.messageId === stream.messageId &&
    terminal.conversationId === stream.conversationId
  ) {
    return true;
  }
  const row = merged.find((m) => m.messageId === stream.messageId);
  return !!row && row.conversationId === stream.conversationId && isFinal(row.phase);
}
```

| 단계 | 규칙 |
|---|---|
| 1 요청 바인딩 | `resolveTarget`이 `null`이면 응답 전체를 버려요. 활성 대화가 이미 있으면 응답으로 **재추론하지 않아요**(R3 MAJOR 8, Android 늦은 응답이 활성 대화를 되돌리는 문제). |
| 2 대화 필터 | `rows.filter(m => m.conversationId === target)`. 빈 ID 행은 버려요(R3 Minor 1). |
| 3 병합 | `messageId` 키로 `pick`. `content`·`phase`·`contentRevision`은 `pick`만 정해요. `toolEvents`·`workTitles` 같은 표시 보조 필드만 들어온 쪽이 비었을 때 기존 값을 유지해요. |
| 4 완료 판정 | `isFinal(row.phase)`만 봐요. `unknown`은 비종결이에요. |
| 5 스트림 해제 | `shouldReleaseStream`이 참일 때만. placeholder 행이 도착했다는 이유로는 해제하지 않아요(R3 M8-R2). |

- 서버가 종결 뒤 역전을 막으므로 `contentRevision`이 가장 큰 행이 항상 최신이에요. 동률은 구 서버(`contentRevision` 없음 → 0)에서만 생기고 이때는 들어온 스냅샷이 이겨요.
- GPUI: `BotChatPhase`(`realtime.rs:67-73`)에 `Pending`·`Unknown`을 더하고 `parse_bot_chat_phase`가 미지 문자열을 `Unknown`으로 돌려줘요. `BotChatMessage`(`bots.rs:911-950`)에 `phase`를 `#[serde(default)]`로 추가해요.
- Web: `BotChatMessageRow`(`bots-api.ts:174-189`)에 `phase?`, `isFinal?`, `contentRevision?`, `pageSeq?`를 추가하고, `bot.chat.message` 구독을 새로 만들어요. 활성 대화의 이벤트면 최신 페이지를 요청 바인딩과 함께 다시 가져와요. payload에 본문이 없기 때문이에요(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3451-3458`).
- Android: `DeskRealtimeEvent.BotChatMessageTerminal`(`AppViewModels.kt:641-669`)을 단계 5의 `terminal` 입력으로 써요.

### 2.4 Web 커서 연속성 상태 머신과 `loadingOlder` 세대 불변식

```ts
type OlderRequest = { conversationId: string; generation: number; beforeSeq: string };

type Transcript = {
  conversationId: string | null;
  rows: BotChatMessageRow[];
  olderCursor: string | null;
  olderLoadGeneration: number;
  olderRequest: OlderRequest | null;
};

const hasOlder = (t: Transcript): boolean => t.olderCursor !== null;
const loadingOlder = (t: Transcript): boolean => t.olderRequest !== null;
```

`pageSeq`는 64비트 십진 문자열이라 `BigInt`로 비교해요. 최신 페이지의 연속성 판정은 `resp.hasMore === false || min(resp.pageSeq) <= max(rows.pageSeq)`예요. `pageSeq`는 전 봇 공용 `AUTOINCREMENT`라 `+1` 인접 검사는 쓸 수 없어요.

| 사건 | 조건 | `rows` | `olderCursor` | `olderLoadGeneration` | `olderRequest` |
|---|---|---|---|---|---|
| E1 대화·봇 전환 | — | 비움 | `null` | +1 | `null` |
| E2 최신 페이지, 첫 적재 | `rows` 비어 있음 | 응답 행 | `resp.nextBeforeSeq` | 유지 | 유지 |
| E3 최신 페이지, 연속 | 겹침 있음 | `pick` 병합 | 유지 (`hasMore=false`면 `null`) | 유지 | 유지 |
| E4 최신 페이지, gap | 겹침 없음, `hasMore=true` | **응답 행으로 교체** | `resp.nextBeforeSeq` | +1 | `null` |
| E5 older 요청 | `olderCursor ≠ null`, `olderRequest = null` | 유지 | 유지 | 유지 | `{conversationId, generation, beforeSeq: olderCursor}` |
| E6 older 응답, 토큰 일치 | 세 필드 모두 일치 | 앞에 `pick` 병합 | `resp.nextBeforeSeq` 또는 `null` | 유지 | `null` |
| E7 older 실패, 토큰 일치 | 〃 | 유지 | 유지 | 유지 | `null` |
| E8 older 응답·실패, 토큰 불일치 | 하나라도 다름 | 유지 | 유지 | 유지 | 유지 |
| E9 소켓 재연결 초기화 | `bots.tsx:633-640` | 유지 | 유지 | +1 | `null` |

**불변식.**

- I1: `olderRequest ≠ null` ⇒ `olderRequest.generation = olderLoadGeneration` ∧ `olderRequest.conversationId = conversationId` ∧ `olderRequest.beforeSeq = olderCursor`.
- I2: `olderLoadGeneration`은 단조 증가하고, 올리는 같은 리듀서 단계에서 `olderRequest`를 `null`로 만들어요. 스피너가 걸린 채 남는 경로가 없어요(R3 M8-R2의 `loadingOlder` 경쟁).
- I3: `rows`의 모든 행은 `conversationId`가 같고 `pageSeq` 오름차순·유일이에요.
- I4: `olderCursor = null` ⇔ 현재 세그먼트의 가장 낮은 페이지에 대해 서버가 `hasMore = false`라고 답했어요. 클라이언트가 스스로 "끝"으로 표시하는 경로는 없어요(R3 "gap 복구 불가").

GPUI는 `TranscriptPagingState`의 `paging_epoch`·`in_flight_before_seq`(`bots_pane.rs:274-283`, 가드 `:2640-2645`)가 같은 역할이에요. 대화 ID 바인딩 유무는 확인 안 했고, 없으면 I1에 맞춰 추가해요.

---

## §3. PR-2b — Pre-clear Fail-Safe `--resume` 재시드 (#205)

### 3.1 Pre-clear + Done-only 회전

마이그레이션 폴더는 `20261203100000_bot_conversation_resume/`, 스키마는 `schema-p5.ts:277-293`이에요.

```sql
ALTER TABLE `bot_conversations` ADD COLUMN `resume_token` text;
--> statement-breakpoint
ALTER TABLE `bot_conversations` ADD COLUMN `resume_binding_hash` text;
--> statement-breakpoint
ALTER TABLE `bot_conversations` ADD COLUMN `resume_epoch` integer DEFAULT 0 NOT NULL;
```

`resume_token`은 HTTP·WS·로그·`/turns/prepare` 컨텍스트 어디에도 싣지 않아요. 기존 가드 `is_vendor_metadata_key`(`bot_turn_context.rs:127-149`)가 이미 이 키를 막아요.

**`resume_binding_hash` 구성.** `sha256_hex`의 입력은 첫 줄 `af-resume-binding/1` 뒤에 아래 필드를 **고정 순서**로 `<key>:<바이트 길이>:<value>\n` 형식으로 이은 바이트열이에요.

| 순서 | key | 값 |
|---|---|---|
| 1 | `provider` | 프로바이더 디스크립터 `id` |
| 2 | `account` | 계정·프로필 ID, 없으면 빈 문자열 |
| 3 | `model` | CLI에 넘기는 정규화 모델 ID, `default`면 빈 문자열(`claude.rs:166-169`, `codex.rs:220-223`과 같은 정규화) |
| 4 | `effort` | 소문자 정규화 값 |
| 5 | `project_dir` | 정규화한 절대 경로 |
| 6 | `isolation` | 격리 변형 이름 + 세션 격리 인자 목록을 이은 문자열 |
| 7 | `permission` | 권한 계획 라벨 |
| 8 | `instructions_sha256` | 역할 지시문의 sha256 |
| 9 | `execution_mode` | 단일 또는 심화 실행 |
| 10 | `through_seq` | 회전 시에는 이번 턴의 assistant `seq`, 대조 시에는 `user_seq - 1` |

- `instructions_sha256`이 필요한 이유: Codex는 resume일 때 역할 지시문 접두를 생략해요(`codex.rs:230-238`). 지시문이 바뀌었는데 이어가면 변경이 반영되지 않아요.
- `through_seq`가 필요한 이유: `seq`는 대화 안에서 `MAX+1`로 조밀하게 부여되고 user가 `next_seq`, assistant가 `next_seq + 1`이에요(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3356-3376`). 직전 완료 턴 뒤에 다른 행이 끼어들면 해시가 달라져 재시드돼요.

**트랜잭션 P(pre-clear).** 티켓이 큐 선두에 오고 세마포어를 얻은 뒤, 프로바이더 기동 **전**에 `BEGIN IMMEDIATE` 하나로 수행해요.

1. `ensure_not_estopped_on_conn`. estop이면 오류로 끝내요. 지우지도 기동하지도 않아요.
2. `SELECT resume_token, resume_binding_hash, resume_epoch`.
3. `UPDATE bot_conversations SET resume_token = NULL, resume_binding_hash = NULL, resume_epoch = resume_epoch + 1 WHERE conversation_id = ?1`.
4. 커밋 뒤 메모리에 `ResumeLease { token, epoch }`를 만들어요. `token`은 저장된 해시가 기대 해시와 같고 `should_reseed_bot_resume`이 거짓일 때만 `Some`이에요. 그 밖에는 읽은 값을 버려요.

**트랜잭션 R(회전).** `phase = 'done'` UPDATE와 **같은 트랜잭션**에서 수행해요.

```sql
UPDATE bot_conversations
SET resume_token = ?2, resume_binding_hash = ?3
WHERE conversation_id = ?1 AND resume_epoch = ?4
```

새 토큰은 프로바이더가 돌려준 값이에요(`claude.rs:345`, `codex.rs:472-526`, `agy.rs:420-437`). 비어 있으면 R을 건너뛰어요. 심화 실행의 pass1은 lease를 쓰지도 회전하지도 않고, 실행 패스만 써요. pass별 `TurnRequest` 구성 분기는 확인 안 함 — `bot_chat_runner.rs:2012`가 유일한 주입 지점이에요.

**슬롯 상태 전이.**

| 슬롯 상태 | 사건 | 다음 상태 |
|---|---|---|
| `Stored(t, h, e)` | P 커밋 | `Empty(e+1)`, lease가 `t` 보유 또는 폐기 |
| `Empty(e)` | P 커밋 | `Empty(e+1)`, lease는 `None` |
| `Empty(e)` | R 커밋(lease epoch = `e`) | `Stored(t', h', e)` |
| `Empty(e)` | R 시도(lease epoch ≠ `e`) | `Empty(e)`, 0행 |
| 모든 상태 | 실패·취소·estop·크래시 | 변화 없음 |

**실패 모드별 안전성 증명.** 지킬 성질은 S1 "DB의 토큰이 NULL이 아니면, 그 토큰이 기록된 뒤 이 대화에서 프로바이더가 기동된 적이 없다"와 S2 "토큰은 최대 한 번 소비된다"예요.

| # | 실패 모드 | 결과 상태 | 안전한 이유 |
|---|---|---|---|
| F1 | P 커밋 후 기동 전 크래시 | `Empty` | 다음 턴이 DB 이력으로 재시드해요. 잃는 것은 캐시 효율뿐이에요. |
| F2 | 도구 실행 뒤 프로바이더 실패 | `Empty` | R이 없으니 진행된 세션을 다시 가리킬 방법이 없어요. |
| F3 | 사용자 취소 | `Empty` | F2와 같아요. |
| F4 | 턴 중 estop | `Empty` | `done` 기록이 estop 검사에 막혀요(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3438-3440`). R도 같은 트랜잭션이라 같이 막혀요. |
| F5 | `done` UPDATE 실패 | `Empty` | R이 같이 롤백돼요. |
| F6 | 프로바이더 종료 후 `done` 커밋 전 크래시 | `Empty` | 부팅 reconcile이 행을 `failed`로 닫아요. |
| F7 | P 자체가 실패 | `Stored` 유지 | 프로바이더가 기동되지 않았으니 세션이 진행되지 않았어요. S1 유지. |
| F8 | 세션 없음 | `Empty` | 토큰은 이미 지워졌어요. 재시도는 토큰 없이 재시드예요. |
| F9 | 모델·계정·지시문·디렉터리 변경 | `Empty` | 해시 불일치로 lease가 `None`이에요. |
| F10 | 낡은 턴이 늦게 R 시도 | 변화 없음 | epoch 가드로 0행이에요. |
| F11 | 같은 대화 두 턴 동시 실행 | 둘째는 `None` | D6이 막아요. 뚫려도 둘째 P는 NULL을 읽으니 S2가 유지돼요. |

### 3.2 `user_seq` 커밋 + 큐 원자 순서

```rust
pub(crate) struct TurnOrderRegistry {
    inner: std::sync::Mutex<HashMap<String, ConversationQueue>>,
}

struct ConversationQueue {
    order: VecDeque<i64>,
    wake: Arc<tokio::sync::Notify>,
}

pub(crate) struct TurnTicket {
    conversation_id: String,
    user_seq: i64,
    assistant_message_id: String,
    registry: Arc<TurnOrderRegistry>,
    terminal_committed: AtomicBool,
}
```

**원자 순서(단일안).** `prepare_bot_chat_turn`(`bot_chat_runner.rs:819-876`)에서:

1. `registry.inner` 잠금.
2. `upsert_bot_chat_turn_with_initial_content`(`:832`) 실행. 이 트랜잭션이 `user_seq`를 부여하고 커밋해요.
3. 성공이고 `duplicate`가 아니면 `order.push_back(user_seq)` 후 `TurnTicket` 생성.
4. 잠금 해제.
5. `resolve_bot_project_dir`(`:846`)와 턴 구성은 **잠금 밖**에서 해요.

실행 쪽 순서는 `ticket.wait_until_head()` → 전역 세마포어 획득(`:4496`) → 트랜잭션 P → 프로바이더 → 종결 기록 → `ticket.mark_terminal_committed()` → drop이에요. 대기 중인 턴이 세마포어 permit을 쥐지 않아요.

불변식 Q1: 한 대화의 `order`는 항상 `user_seq` 오름차순이에요. `seq` 부여와 push가 같은 임계 구역에 있기 때문이에요(R3 m2 해소).

**교착·panic·drop 안전성.**

| 항목 | 분석 |
|---|---|
| 잠금 순서 | L1 `registry.inner` → L2 DB 연결. 역순 경로는 없어요. `Drop`은 L1만 잡고, 풀고 난 뒤 실패 기록(L2)을 예약해요. |
| 취소 맵(`:4456`) | L1과 중첩하지 않아요. |
| 세마포어 | 어떤 뮤텍스도 쥐지 않은 상태에서 await해요. |
| 임계 구역 길이 | SQLite 쓰기 트랜잭션 1건이에요. SQLite는 원래 단일 writer라 추가 경합이 없어요. |
| 클로저 panic | push 전이고 트랜잭션은 롤백돼요 `[추정: rusqlite 트랜잭션 Drop]`. 뮤텍스 poison은 `into_inner`로 복구해요. 큐는 티켓 목록뿐이라 깨진 중간 상태가 없어요. |
| 턴 태스크 panic | 언와인딩 중 `Drop`이 큐에서 자기를 빼고 `wake.notify_waiters()`를 부르고, `terminal_committed`가 거짓이면 `failed` 기록을 예약해요. |
| HTTP 핸들러 drop | prepare와 spawn 사이에서 미래가 버려져도 `Drop`이 같은 일을 해요. |
| `panic = "abort"` | 프로필 설정은 확인 안 함. abort면 부팅 reconcile이 받아요. |

`prepare_bot_chat_turn`의 호출자가 블로킹 풀에서 부르는지는 확인 안 했어요. 지금도 동기 DB 호출을 하는 함수라 블로킹 성격은 달라지지 않아요.

### 3.3 `ProviderError::SessionNotFound` + `TurnExecutionEvidence`

```rust
pub enum ProviderError {
    #[error("지원하지 않는 프로바이더입니다: {raw}")]
    Unsupported { raw: String },
    #[error("이어갈 세션을 찾지 못했습니다: {provider}")]
    SessionNotFound { provider: &'static str },
}

#[derive(Debug, Clone, Default)]
pub struct TurnExecutionEvidence {
    pub resume_requested: bool,
    pub prompt_dispatched: bool,
    pub assistant_text_bytes: u64,
    pub tool_invocations: u64,
    pub permission_requests: u64,
    pub usage: CliUsageSnapshot,
}

impl TurnExecutionEvidence {
    pub fn side_effect_free(&self) -> bool {
        self.tool_invocations == 0
            && self.permission_requests == 0
            && self.assistant_text_bytes == 0
            && self.usage.input_tokens == 0
            && self.usage.output_tokens == 0
            && self.usage.cache_read_tokens == 0
            && self.usage.cache_write_tokens == 0
            && self.usage.reasoning_tokens == 0
    }
}
```

`ProviderError`는 `providers/mod.rs:105-108`, `CliUsageSnapshot`은 `session_runner.rs:299-304`에 있어요. `CliTurnError.code`에는 `"session_not_found"`를 더해요. `TurnHandles`(`drivers.rs:92-99`)에 `evidence: Arc<Mutex<TurnExecutionEvidence>>`를 추가하고, `activity_sink`와 달리 **ACP 분기에도 넘겨요**(`drivers.rs:186-198`이 빠뜨린 자리).

**프로바이더별 매트릭스.**

| | Claude | Codex | Agy |
|---|---|---|---|
| 전송 | `OneShotCli` stream-json | `OneShotCli` JSONL | `AcpSession` JSON-RPC |
| 훅 지점 | `StreamingUsageTracker::ingest_complete_json`(`drivers.rs:1133-1136`)에 `observe_evidence_record` 추가. `activity_sink` 유무(`:1153`)와 무관하게 항상 실행 | 같은 지점 | `handle_notification`(`agy_acp.rs:1252-1275`), `answer_request`(`:1218-1250`). `capture_updates` 조건과 무관하게 집계 |
| 도구 증거 | `message.content[]` 중 `type`이 `text`·`thinking`이 아닌 **모든** 블록(`tool_use`는 `:1880`에서 확인, `mcp__*` 포함), `tool_result` 블록 | `item.type`이 `agent_message`·`reasoning`이 아닌 **모든** 항목(`command_execution`·`file_change`·`web_search`는 `:1889-1894`에서 확인, 나머지 이름은 `[추정]`) | `sessionUpdate ∈ {tool_call, tool_call_update}`(`:1269`). 숨김 라우팅 도구 제외(`:1312-1351`) **이전**에 집계 |
| 권한 증거 | 해당 없음 | 해당 없음 | `session/request_permission`(`:1218-1250`) |
| 텍스트 증거 | `text`·`thinking` 블록 바이트 | `agent_message` 바이트 | `agent_message_chunk`(`:1266`) |
| 사용량 | 기존 usage 싱크 | 기존 usage 싱크 | `usage_update`(`:1272`) |
| `prompt_dispatched` | 프로세스 spawn 시 참 | 같음 | `session/prompt` 송신(`:2210`) 시 참 |
| SessionNotFound 판정 | `classify_cli_turn_error`(`session_runner.rs:1705-1786`)의 fallback 앞에서 프로바이더별 시그니처 **허용 목록** 정확 일치. 목록은 `providers/claude.rs`에 둬요 | 같음, `providers/codex.rs` | `open_session`의 resume 단계(`agy_acp.rs:1801-1816`) RPC 실패. `session/prompt` 이전이라 프로토콜상 부수효과 0 |
| 실제 시그니처 | **확인 안 함** | **확인 안 함** | mock은 `-32002 "session not found"`(`agy_acp.rs:2959`, `:4674`, `:5137`). 실 에이전트 코드값은 확인 안 함 |

- 분류는 **거부 기본값**이에요. 모르는 블록·항목 타입은 도구 증거로 세서 재시도를 막아요.
- Claude/Codex 허용 목록은 **빈 채로 출하**해요. 그 상태에서도 resume 실패는 평범한 실패로 끝나고, 토큰은 이미 NULL이라 다음 사용자 턴이 자동으로 재시드해요. 자동 재시도만 꺼져 있는 거예요. 채집은 §7 G5예요.
- Agy는 `e0f32320`의 프로세스 내 폴백(`session/new` + `fallback_prompt`)을 유지하고, `open_session`이 `Resumed | FellBackToNew`를 돌려줘 러너가 handoff 사용 여부를 알게 해요.

**SessionNotFound로 분류하지 않는 경우.**

| 입력 | 분류 |
|---|---|
| `failed to resume` 같은 일반 문구(R3 B1-R2) | `cli_error` |
| rate limit | `usage_limit_reached`(`session_runner.rs:1625-1692`) |
| 인증 실패 | `auth_required` |
| 타임아웃, 신호 종료 | 기존 코드 |
| `cli_missing_result`(`drivers.rs:396-401`), `empty_cli_response`(`bot_chat_runner.rs:2164-2170`) | 기존 코드 |
| resume을 요청하지 않은 턴의 같은 문구 | 기존 코드 |
| 시그니처는 맞지만 `side_effect_free()`가 거짓 | `session_not_found`로 기록하되 **재시도 안 함** |

**재시도 필요충분조건.**

```rust
let retry = evidence.resume_requested
    && matches!(error, ProviderError::SessionNotFound { .. })
    && evidence.side_effect_free()
    && !cancelled
    && !estop_active
    && attempt == 0;
```

재시도는 `resume_token: None` + handoff 컨텍스트로 같은 티켓 안에서 한 번 돌아요. P를 다시 실행하지 않아요.

### 3.4 마이그레이션 · 임계치 · 수락 기준 · 모델 명세

**마이그레이션 일치.** Drizzle 폴더가 유일한 정본이고 Rust는 그 폴더를 런타임에 적용하니 `migrate.rs`에 DDL을 복제하지 않아요. `app/apps/server/test/migration-chain.test.ts`가 체인을 검사해요(파일 존재만 확인, 내용 확인 안 함).

**임계치.** `should_reseed_bot_resume`(`bot_chat_runner.rs:1006-1014`)이 이미 `>=`이고 `threshold = min(90_000, context_window / 2)`예요. 입력 토큰은 `latest_bot_conversation_input_tokens`(`history_paging.rs:668-692`, 입력 + 캐시 읽기 + 캐시 쓰기의 최근 3건 최댓값)를 써요.

| `context_window` | `threshold` | 토큰 | 결정 |
|---|---|---|---|
| 200_000 | 90_000 | 89_999 | resume |
| 200_000 | 90_000 | 90_000 | 재시드 |
| 180_000 | 90_000 | 90_000 | 재시드 |
| 128_000 | 64_000 | 63_999 | resume |
| 128_000 | 64_000 | 64_000 | 재시드 |
| 1_000_000 | 90_000 | 90_000 | 재시드 |
| 미지(기본 200_000, `:984`) | 90_000 | 90_000 | 재시드 |
| 임의 | — | 측정 없음 | resume (`[추정]` — 현재 함수의 `None` 처리는 확인 안 함, 시험으로 고정) |

**`estop=1` 폴백.**

| 시점 | 동작 |
|---|---|
| 턴 시작 | `ensure_not_estopped_on_conn`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3274`)이 막아요. |
| P 시점 | 지우지 않고 기동하지 않아요. 행은 `failed`로 닫아요(`failed` 기록은 estop에서도 허용, `:3402-3404`). |
| 재시드 준비 중 | `compact_bot_conversation_checkpoint`가 기존 체크포인트를 읽기 전용으로 돌려줘요(`bot_chat_runner.rs:1026-1028`). 최근 20건은 `list_prior_bot_chat_messages`가 DC1 필터를 적용해요(`server-rs/crates/af-desk-db-bots/src/read_bots.rs:786-793`). 새 체크포인트는 쓰지 않아요. |
| 턴 종료 | `done`과 R이 같이 막혀요. |

**#205 수락 기준.**

1. 세 컬럼이 Drizzle 스키마·마이그레이션·스냅샷에 있고 `migration-chain.test.ts`가 통과해요.
2. 프로바이더 기동 시점에 DB의 `resume_token`은 항상 NULL이에요.
3. `failed`·취소·estop으로 끝난 턴 뒤에 `resume_token`은 NULL이에요.
4. `done`으로 끝난 턴 뒤에 `resume_token`·`resume_binding_hash`가 그 턴의 값이고 `resume_epoch`는 P에서만 증가해요.
5. 바인딩 필드 10개 각각을 바꾸면 다음 턴이 재시드해요.
6. 위 경계값 표가 그대로 통과해요.
7. 같은 대화의 두 요청은 `user_seq` 순으로 실행돼요.
8. 재시도는 §3.3 식이 참일 때만, 한 번만 일어나요.
9. `resume_token`이 HTTP·WS 응답과 로그에 나타나지 않아요.
10. `resume_reseed_model`이 기본 설정에서 반례 0, 변이마다 반례 1 이상을 내요.

수락 명령은 이슈 본문 원문을 확인 안 했어요. 설계 노트의 패키지 범위 패턴을 따르면 아래예요.

```bash
cargo run --release --manifest-path design/model/Cargo.toml --bin resume_reseed_model
(cd server-rs && cargo clippy -p af-desk-db -p af-desk-server --all-targets -- -D warnings && cargo test -p af-desk-db -p af-desk-server) && sh tools/lint-diff.sh --staged
```

**`design/model/src/bin/resume_reseed_model.rs` 명세.** `stream_fanout_model.rs:1-110`의 패턴(`State` 정수 배열, 필드명 배열, `INIT`, `Cfg` 불리언, `trans`, `Outcome::Viol`)을 따르고 턴은 2개로 한정해요.

| 상태 변수 | 의미 |
|---|---|
| `db_tok` | 0 없음, 1 이상은 세션 세대 ID |
| `db_epoch` | 슬롯 epoch |
| `db_bind` | 저장된 바인딩 버전 |
| `cur_bind` | 현재 설정의 바인딩 버전 |
| `sess_ver[k]` | 세션 세대 `k`가 아는 완료 턴 수 |
| `hist_ver` | DB의 완료 턴 수 |
| `phase[i]` | 0 idle, 1 queued, 2 leased, 3 spawned, 4 side_effect, 5 done, 6 failed |
| `lease_tok[i]`, `lease_epoch[i]` | 턴 `i`의 lease |
| `attempt[i]` | 재시도 횟수 |
| `spawn_order` | 기동 순서 기록 |
| `estop` | 0 또는 1 |

| 액션 | 종류 |
|---|---|
| `Enqueue(i)`, `PreClear(i)`, `Spawn(i)`, `CommitDoneRotate(i)`, `CommitFailed(i)`, `Retry(i)` | `Prog` |
| `ToolEffect(i)`, `ProviderOk(i)`, `ProviderFail(i)`, `SessionNotFound(i)`, `Cancel(i)`, `EstopOn`, `BindChange`, `Crash` | `Env` |

| 불변식 | 내용 |
|---|---|
| V1 | 한 세션 세대는 기동된 턴 최대 하나에만 lease돼요. |
| V2 | lease 토큰으로 `Spawn(i)`할 때 `sess_ver[tok] = hist_ver`이고 `db_bind = cur_bind`였어요. |
| V3 | `Retry(i)`는 그 시도의 부수효과가 0일 때만 일어나요. |
| V4 | `db_tok ≠ 0`이면 `phase ∈ {spawned, side_effect}`인 턴이 없어요. |
| V5 | `spawn_order`는 `Enqueue` 순서와 같아요. |
| V6 | `attempt[i] ≤ 1`. |
| V7 | `estop = 1`에서 `Spawn`이 일어나지 않아요. |

| `Cfg` 변이(false로 끔) | 나와야 하는 위반 |
|---|---|
| `pre_clear` | V1 또는 V2 |
| `rotate_on_done_only` | V2 |
| `epoch_guard` + `gate_serializes` 동시 | V4 |
| `gate_serializes` | V5 |
| `binding_checked` | V2 |
| `retry_requires_zero_evidence` | V3 |
| `retry_once` | V6 |
| `estop_blocks_spawn` | V7 |

이 설계는 `af` 중단 절차를 바꾸지 않으므로 `abort_model.rs`는 고치지 않아요 `[가정]`. 구현 중 중단 경로를 건드리게 되면 `AGENTS.md` 5항대로 그쪽을 먼저 고쳐요.

---

## §4. PR-2c — 타입화 바이너리 MCP PNG 격리 + `af-redact` SSOT

### 4.1 `Cargo.lock` 확인 결과와 순수 Rust PNG 검증기

`server-rs/Cargo.lock` 패키지 목록을 전수 확인했어요.

| 구분 | 크레이트 |
|---|---|
| **없음** | `base64`, `crc32fast`, `png`, `image`, `regex`, `aho-corasick`, `flate2`, `miniz_oxide` |
| 있음(관련) | `sha2 0.10.9`, `data-encoding 2.11.1`(전이 의존), `memchr`, `serde_json`, `bytes`, `http`, `thiserror 2` |
| `af-redact` 직접 의존 | `bytes`, `http`, `serde_json`, `sha2` |

그래서 **엄격 Base64 디코더, CRC-32, PNG 청크 파서를 `af-redact` 안에 직접 써요.** `Cargo.lock` diff는 0이고, 워크스페이스의 `unsafe_code = "forbid"`도 그대로예요. inflate가 없으니 `zTXt`·압축 `iTXt`의 내용과 IDAT 압축 스트림 내부는 볼 수 없어요(§7 G3).

```rust
pub const INVALID_IMAGE_MARKER: &str = "[REDACTED_INVALID_IMAGE]";
pub const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PNG_DIMENSION: u32 = 16_384;

pub struct VerifiedPngBytes(Vec<u8>);

pub struct PngImageBlock {
    png: VerifiedPngBytes,
    width: u32,
    height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PngRejection {
    Base64,
    TooLarge,
    Signature,
    ChunkLayout,
    IhdrInvalid,
    ForbiddenChunk([u8; 4]),
    CrcMismatch,
    MissingIdat,
    MissingIend,
    TrailingBytes,
}

impl VerifiedPngBytes {
    pub fn verify(bytes: Vec<u8>) -> Result<Self, PngRejection>;
    pub fn from_capture(bytes: &[u8]) -> Result<Self, PngRejection>;
    pub fn decode_strict_base64(text: &str) -> Result<Self, PngRejection>;
    pub fn to_base64(&self) -> String;
}
```

`VerifiedPngBytes`의 필드는 비공개라 `verify`를 거치지 않고는 만들 수 없어요. `MAX_PNG_BYTES`는 `[가정]`이에요(실제 스크린샷 크기 확인 안 함).

| 검사 | 규칙 | 실패 |
|---|---|---|
| Base64 | 표준 알파벳만, 공백·개행 없음, 길이 `% 4 == 0`, 패딩은 끝에만, 남는 비트 0, 재인코딩 결과가 입력과 동일 | `Base64` |
| 크기 | 디코드 결과 ≤ `MAX_PNG_BYTES` | `TooLarge` |
| 시그니처 | 선두 8바이트 `89 50 4E 47 0D 0A 1A 0A` | `Signature` |
| 청크 순회 | 끝까지 전부 순회. 길이 ≤ `2^31 - 1`이고 남은 바이트 안, 타입 4바이트는 ASCII 영문자 | `ChunkLayout` |
| CRC-32 | **모든** 청크에서 타입+데이터의 CRC(다항식 `0xEDB88320`, 256항 `const` 테이블) 일치 | `CrcMismatch` |
| IHDR | 첫 청크, 길이 13, 폭·높이 `1..=MAX_PNG_DIMENSION`, 유효한 비트 깊이·색상 타입 조합, 압축 0, 필터 0, 인터레이스 0 또는 1 | `IhdrInvalid` |
| 허용 청크 | `IHDR, PLTE, IDAT, IEND, tRNS, gAMA, cHRM, sRGB, sBIT, bKGD, pHYs`만 | `ForbiddenChunk` |
| 텍스트·메타 | `tEXt`, `zTXt`, `iTXt`, `eXIf`, `iCCP`, `tIME`, `sPLT`, `hIST`, 비공개·미지 청크는 전부 거부 | `ForbiddenChunk` |
| 순서 | `PLTE`는 최대 1개이고 IDAT 앞, IDAT는 연속 | `ChunkLayout` |
| IDAT | 1개 이상 | `MissingIdat` |
| IEND | 길이 0, 마지막 청크 | `MissingIend` |
| 트레일링 | IEND 뒤 0바이트 | `TrailingBytes` |

CRC 구현의 고정 벡터: `crc32(b"123456789") == 0xCBF43926`, `crc32(b"IEND") == 0xAE426082`.

`from_capture`는 **생산자 전용**이에요. 캡처 도구 출력에서 허용 목록 밖의 보조 청크(타입 첫 글자가 소문자)를 빼고 나머지를 그대로 이어 붙인 다음 `verify`를 불러요. 청크 단위 CRC는 바뀌지 않아요. 캡처 도구가 `iCCP`·`eXIf`·`iTXt`를 붙이는지는 확인 안 했고, 붙인다면 이 단계가 없을 때 모든 스크린샷이 거부돼요. 필수 청크가 미지 타입이면 빼지 않고 거부해요.

### 4.2 타입화 이미지 블록 경계

```rust
pub struct McpToolOutput {
    pub structured: Value,
    pub images: Vec<PngImageBlock>,
}
```

| 지점 | `e0f32320` | 변경 |
|---|---|---|
| 생산자 `execute_qa_mobile_screenshot`(`mcp_endpoint.rs:1014-1025`) | `{status, platform, id, mimeType, byteLength, pngBase64, untrusted}` | `structured`는 `{status, platform, id, mimeType, byteLength, width, height, untrusted: true}`이고 **`pngBase64`를 빼요.** `images`에 `PngImageBlock` 1개. |
| 자작 `encode_base64`(`mcp_endpoint.rs:794-819`) | 로컬 함수 | 삭제하고 `VerifiedPngBytes::to_base64` 사용 |
| `redact_mcp_output`(`:354-390`) | 모든 문자열 검사 | **변경 없음. 면제 0.** `structured`만 받아요. |
| `tools/call` 조립(`:1335-1351`) | `content: [text]` + `structuredContent` | `content = [text(마스킹된 structured)] ++ images.map(to_content_block)` |

- 면제 조건 `(type == "image" && mimeType == "image/png")`의 `data`는 **`PngImageBlock::to_content_block`만 만들 수 있어요.** JSON 값 안의 어떤 문자열도, 키 이름이 `data`·`pngBase64`여도 일반 문자열로 마스킹 검사를 받아요.
- `from_capture`가 실패하면 `images`는 비우고 `structured.status = "invalid_image"`, text 블록에 `[REDACTED_INVALID_IMAGE]`를 실어요.
- 외부 도구 결과가 JSON `content[]`로 들어오는 통과 경로가 있다면(확인 안 함, 생산자는 1개만 찾음) `content[]` **최상위 항목에만** `gate_image_block`을 적용해요. `type == "image" && mimeType == "image/png"`이고 `data`가 `decode_strict_base64`를 통과하면 정규 재인코딩한 블록, 아니면 `{type: "text", text: "[REDACTED_INVALID_IMAGE]"}`로 바꿔요. 다른 MIME의 이미지 블록도 같은 마커예요.
- `computer_use`가 나중에 스크린샷을 만들면 같은 `PngImageBlock`을 써요.

### 4.3 `af-redact` 단일 스팬 엔진과 `self_improvement.rs` 흡수

지금 구조의 문제는 탐지(`inspect_*` → `SecretVerdict`, `lib.rs:2389-2394`)와 마스킹(`redact_*`, `:1972-2021`)이 서로 다른 규칙 집합이라는 거예요. 접두사 토큰·JWT·PEM은 탐지되지만 부분 마스킹 규칙이 없어 `RedactedText::redact`(`:3069-3110`)가 전체 마커로 떨어져요.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    PemBlock,
    NetrcCredential,
    ApiKeyPrefix,
    Jwt,
    EncodedJsonBlob,
    BearerToken,
    SensitiveKeyValue,
    UrlUserinfo,
    QuerySecret,
    RemoteImagePath,
    DebugEndpoint,
}

pub struct SecretSpan {
    pub start: usize,
    pub end: usize,
    pub kind: SecretKind,
}

pub struct SpanScan {
    pub spans: Vec<SecretSpan>,
    pub fail_closed: bool,
}

pub fn scan_secret_spans(text: &str) -> SpanScan;

pub fn redact_spans(text: &str, style: MarkerStyle) -> RedactedText {
    let first = scan_secret_spans(text);
    if first.fail_closed {
        return RedactedText::whole(text);
    }
    let masked = apply_markers(text, &first.spans, style);
    let view = fold_whitespace(&masked);
    let second = scan_secret_spans(&view);
    if second.fail_closed || !second.spans.is_empty() {
        return RedactedText::whole(text);
    }
    RedactedText::from_masked(masked)
}
```

파이프라인은 **원문 스캔·마스킹 → 공백 정규화 사본 → 재검사** 순서예요. 출력은 마스킹된 원문이라 스팬 밖 공백이 보존돼요. `fold_whitespace`는 Unicode 공백과 폭 0 문자(`U+200B`–`U+200D`, `U+2060`, `U+FEFF`)를 ASCII 공백 하나로 접는 로컬 매핑이에요. 정규화 크레이트는 쓰지 않아요.

| 성질 | 내용 |
|---|---|
| P1 | `inspect_*`가 clean ⇔ `scan_secret_spans`의 `spans`가 비고 `fail_closed`가 거짓 |
| P2 | `redact(redact(x)) == redact(x)` |
| P3 | 마커 문자열(`[REDACTED]`, `[REDACTED sha256:…]`, `lib.rs:39`, `:63-64`)은 어떤 규칙에도 걸리지 않아요 |
| P4 | `redact`의 출력은 항상 `inspect`를 통과해요 |
| P5 | 스팬 밖 바이트는 입력과 같아요 |

**규칙표.**

| `SecretKind` | 시작 조건 | 스팬 | `e0f32320` 대비 |
|---|---|---|---|
| `PemBlock` | `-----BEGIN` + `PRIVATE KEY`를 포함한 라벨 | 헤더 시작부터 대응하는 `-----END …-----`까지. END가 없으면 **텍스트 끝까지**. 본문 길이 조건 없음 | `:2476`은 헤더와 꼬리가 둘 다 있어야 탐지. 한 줄 미종결 조각과 "헤더만 지운 뒤 2패스 미탐"(R3 B3)을 한 스팬으로 해소 |
| `NetrcCredential` | 토큰 상태머신: `machine <host>` 또는 `default` 뒤 | `login`·`password`·`account` 다음 토큰 1개. 길이 ≥ 1, 단어 목록 없음. `macdef`는 빈 줄까지 건너뜀. 한 줄·여러 줄 모두 | 신규(관련 코드 0건) |
| `ApiKeyPrefix` | 토큰 경계에서 접두사 표 일치 | 접두사부터 `[A-Za-z0-9_.-]` 연속 끝까지. 문자 구성 조건 없음(불투명 토큰 포함) | 길이 하한은 `:2472-2546` 유지: `sk-` ≥ 16, `sk-ant-`·`sk-proj-`·`sk-live-`·`sk-test-` ≥ 12, `ghp_`류·`github_pat_`·`glpat-` ≥ 16, `xoxb-`·`xoxp-`·`xoxa-`·`xoxr-`·`xoxe-` ≥ 10, `AKIA`·`ASIA` + 16, `cds_` ≥ 8. `self_improvement.rs:31-50`에만 있던 `aiza`·`npm_`·`pypi-`를 전체 길이 ≥ 12로 추가 |
| `Jwt` | `eyJ….eyJ….…` 3부, 각 ≥ 10 | 전체 | `:2416-2439` 유지 |
| `EncodedJsonBlob` | `eyJ` + base64url ≥ 20 | 전체 | `self_improvement.rs`의 느슨한 `eyj` 규칙을 잃지 않기 위한 신규 |
| `BearerToken` | 대소문자 무시 `bearer` + 공백류 1자 이상(Unicode 공백 + 폭 0 문자) + 비공백 ≥ 8 | 토큰만 | `:2441-2470`, `:214-225`는 ASCII 공백만 인식. `:1981-1983`의 "텍스트 전체를 마커로"를 스팬 마스킹으로 교체 |
| `SensitiveKeyValue` | 단일 키 표 + `=` 또는 `:` + 값 ≥ 1 | 값만 | 키 표는 `af-redact` 기존 키, `is_mcp_sensitive_key`(`mcp_endpoint.rs:290-352`), `SECRET_KEY_NAMES`(`self_improvement.rs:51-65`)의 합집합. `pwd`는 키가 정확히 대문자 `PWD`·`OLDPWD`이고 값이 `/`로 시작할 때만 면제 |
| `UrlUserinfo`, `QuerySecret`, `RemoteImagePath` | 기존 마스커(`:2010-2021`) | 기존 범위 | 스팬 형태로만 재표현 |
| `DebugEndpoint` | `ws://` 또는 `wss://` … `/devtools/(browser\|page\|worker)/<id>`, 또는 키 `webSocketDebuggerUrl` | `<id>` 구간 또는 값 전체 | 신규. R3의 CDP 세부 요구는 확인 안 함 |

- 공개 API 이름은 유지하고 내부만 바꿔요: `inspect_text_for_persistence`(`:3009`), `inspect_chat_markdown_for_persistence`(`:3013-3038`), `inspect_json_for_persistence`(`:3040-3058`), `redact_text_secrets_untruncated_json`(`:2031`), `redact_sensitive_text`(`:2059`), `RedactedText`. 호출자(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:116` 등)는 바뀌지 않아요.
- `contains_*` 탐지 함수들은 삭제하고 규칙별 `spans_*`로 대체해요. `has_unquoted_sensitive_header_or_kv`(`:2760-2824`)는 본문 확인 안 함 — `SensitiveKeyValue`로 흡수할 때 기존 시험을 그대로 통과시켜요.
- **남는 한계**: 전각 문자 같은 동형 문자로 쓴 접두사는 잡지 못해요.

**`self_improvement.rs` 흡수.**

| 삭제 | 위치 |
|---|---|
| `SECRET_TOKEN_PREFIXES` | `self_improvement.rs:31-50` |
| `SECRET_KEY_NAMES` | `:51-65` |
| `redact_lesson_secrets` | `:185-212` |
| `redact_key_value_token` | `:214-234` |
| `looks_like_secret_token` | `:236-250` |

`sanitize_bounded_text`(`:252-260`)는 제어문자 제거 → `af_redact::redact_spans` → 공백 접기 → 자르기로 바꿔요. `split_whitespace` 재결합이 없어지니 원문 공백 파괴가 사라져요. 기존 회귀 시험(`:1085-1130`)은 "비밀 값이 출력에 없다"와 "비밀이 아닌 문맥이 남는다"를 유지하고, 마커 리터럴 단언만 `af-redact` 마커로 맞춰요. `is_mcp_sensitive_key`(`mcp_endpoint.rs:290-352`)도 삭제하고 `af_redact::is_sensitive_key`를 불러요.

### 4.4 고정 회귀 코퍼스와 `af-arch-lint` 규칙

**코퍼스.** `server-rs/crates/af-redact/tests/corpus/cases/<kind>__<variant>.case`, 하네스는 `tests/corpus.rs`(손으로 쓴 파서, 새 크레이트 없음)예요.

```text
kind = pem_block
expect = masked
--- input
<입력 원문>
--- output
<기대 출력>
```

모든 케이스에 같은 단언 5개를 걸어요: 출력 정확 일치 / `inspect(input)`이 dirty ⇔ `expect != clean` / `redact(output) == output` / `inspect(output)`이 clean / `expect = clean`이면 `output == input`. 값은 전부 지어낸 채움 문자열이에요.

| 종류 | 반드시 있어야 하는 변형 |
|---|---|
| `pem_block` | 완결 여러 줄, 한 줄 완결, 한 줄 미종결 본문 1자, 헤더만, `ENCRYPTED`·`OPENSSH` 라벨, 앞뒤에 일반 문장 |
| `netrc` | 여러 줄, 한 줄, `default`, 비밀번호 1자, `macdef` 뒤 항목, `machine` 없는 `password` 단어(clean) |
| `api_key_prefix` | 접두사별 하한-1(clean)과 하한(masked), 숫자만·소문자만 불투명 토큰, 단어 중간 접두사(clean) |
| `xoxe` | `xoxe-` 하한, `xoxe.xoxp-` 형태 |
| `bearer` | ASCII 공백, 탭, `U+00A0`, `U+2003`, `U+200B`, 대소문자 혼합, 토큰 7자(clean) |
| `sensitive_kv` | `pwd=값`, `PWD=/경로`(clean), `OLDPWD=/경로`(clean), 따옴표 값, JSON 키 |
| `debug_endpoint` | `browser`·`page` 경로, `webSocketDebuggerUrl` 키, 일반 `ws://` URL(clean) |
| `jwt`, `encoded_json_blob` | 3부 완결, 2부(blob 규칙), 19자(clean) |
| `idempotence` | 이미 마스킹된 출력, 마커만 있는 문장 |
| `whitespace` | 스팬 밖 연속 공백·개행 보존 |
| `self_improvement_parity` | `:1085-1130`의 세 입력 |

PNG는 `tests/png_corpus.rs`에서 바이트 생성 함수로 만들어요: 정상 최소 PNG, CRC 1비트 변조, `tEXt`·`zTXt`·`iTXt` 삽입, IHDR이 둘째, 폭 0, IDAT 없음, IEND 없음, IEND 뒤 1바이트, Base64 개행 포함, 비정규 패딩.

**린트 규칙.** `.agent-flow/arch-rules.toml`을 새로 만들어요. 허용 키는 `toml_io.rs:364-405`, 검증은 `schema.rs:374-385`, `:425-446`을 따랐어요. `[repo]`의 필수 키 여부는 확인 안 했고 구현자가 `validate_config`(`schema.rs:272-`)로 맞춰요.

```toml
schema_version = "af-arch-rules/1"

[repo]
default_branch = "main"

[[rules]]
id = "secret-prefix-ssot"
kind = "check_adapter"
mode = "blocking"
enabled = true
description = "비밀 접두사와 민감 키 표는 af-redact 한 곳에만 둔다"
scope_globs = ["server-rs/crates/**/*.rs"]
exclude_globs = ["server-rs/crates/af-redact/**"]
command = [".agent-flow/checks/secret-prefix-ssot.sh"]
timeout_sec = 30
origin = "PR-2c"

[rules.fixtures]
positive = ".agent-flow/checks/fixtures/secret-prefix-ssot/positive"
negative = ".agent-flow/checks/fixtures/secret-prefix-ssot/negative"
```

어댑터는 마지막 인자로 대상 디렉터리를 받고 cwd가 그 디렉터리이며, 환경은 `PATH`·`HOME`·`AF_ARCH_RULE_ID` 등만 남아요(`adapter.rs:397-425`). 출력은 `af-arch-check/1` JSON이에요.

```sh
#!/bin/sh
set -eu
target="${1:?target}"
cd "$target"
pattern='"(sk-|sk-ant-|sk-proj-|ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|glpat-|xox[abepr]-|AKIA|ASIA|akia|asia|-----BEGIN ?)"'
printf '{"schemaVersion":"af-arch-check/1","violations":['
if [ -d server-rs/crates ]; then
  grep -rnE --include='*.rs' "$pattern" server-rs/crates 2>/dev/null \
    | grep -v '^server-rs/crates/af-redact/' \
    | awk -F: -v rule="$AF_ARCH_RULE_ID" '{
        printf "%s{\"ruleId\":\"%s\",\"path\":\"%s\",\"line\":%s,\"fingerprint\":\"%s:%s\",\"message\":\"secret prefix literal outside af-redact\"}", (NR > 1 ? "," : ""), rule, $1, $2, $1, $2
      }' || true
fi
printf ']}\n'
```

- 패턴은 **접두사와 정확히 같은 문자열 리터럴**만 잡아요. 표와 `starts_with("…")` 비교는 걸리고, 시험의 긴 샘플 값은 걸리지 않아요.
- 쌍 픽스처는 실제 경로 구조를 흉내 내요: `positive/server-rs/crates/af-desk-db/src/sample.rs`(접두사 리터럴 없음, 위반 0)와 `negative/server-rs/crates/af-desk-db/src/sample.rs`(리터럴 1개, 같은 `rule_id` 위반 ≥ 1). 평가는 `fixtures.rs:119-188`이고 어긋나면 exit 2 `invalid_rule_fixture`예요.
- `.agent-flow/checks/` 변경은 `meta_guard.rs:130`이 감시해요.
- `af-arch-lint` 실행 명령과 `tools/lint-diff.sh` 연결은 확인 안 했어요(`tools/`에 매치 0건). ADR-0014의 명령을 그대로 써요.

---

## §5. Red → Green → Mutation 매트릭스

"Mutation" 열은 **그 장치를 끄면 이 시험이 실패해야 한다**는 뜻이에요. 꺼도 통과하면 시험을 다시 써요.

| ID | PR | Red(먼저 실패하는 시험) | Green(구현) | Mutation(끌 장치) |
|---|---|---|---|---|
| A-01 | 2a 서버 | `done` 뒤 `pass2` 갱신이 `bot_message_phase_conflict`로 거부된다 | 전이 가드 UPDATE | WHERE의 `phase NOT IN` 삭제 |
| A-02 | 2a 서버 | `pass2` 뒤 `pass1` 갱신이 거부된다 | 순위 비교 | `<= ?6` 삭제 |
| A-03 | 2a DB | SQL로 직접 `done → pending`을 쓰면 ABORT된다 | 갱신 가드 트리거 | 트리거 DROP |
| A-04 | 2a 서버 | assistant placeholder가 `phase = 'pending'`으로 들어간다 | INSERT에 `phase` 명시 | 기본값 `done`에 맡김 |
| A-05 | 2a 서버 | 재시작 후 비종결 assistant 행이 `failed`·`orphaned_on_boot`가 된다 | 부팅 reconcile | 훅 호출 삭제 |
| A-06 | 2a 서버 | 턴 태스크 panic 뒤 행이 `failed`·`abandoned`가 된다 | `TurnTicket::drop` | Drop의 실패 기록 삭제 |
| A-07 | 2a 서버 | 레거시·페이지 응답 행과 WS payload에 `phase`·`isFinal`이 있다 | 직렬화 추가 | 한 경로에서 필드 삭제 |
| A-08 | 2a 서버 | 페이지 응답 `conversationId`가 필터 미지정에도 실효 ID다 | `history_paging.rs:366` 수정 | 요청 값 반사로 복귀 |
| A-09 | 2a 전 클라 | 본문이 `실행 중…`으로 끝나는 `done` 행이 완료로 표시된다 | `isFinal` 판정 | 접미사 검사 복원 |
| A-10 | 2a 전 클라 | `contentRevision = 3`, `phase = pass2` 행이 진행 중으로 표시된다 | `isFinal` 판정 | `contentRevision > 0` 복원 |
| A-11 | 2a 전 클라 | 더 짧은 본문의 높은 revision이 낮은 revision을 대체한다 | `pick` | 길이 비교 복원 |
| A-12 | 2a 전 클라 | 빈 `conversationId` 행이 버려진다 | 정확 일치 필터 | `isEmpty()` 통과 복원 |
| A-13 | 2a 전 클라 | 다른 대화의 늦은 응답이 활성 대화를 바꾸지 않는다 | `resolveTarget` | 행에서 재추론 복원 |
| A-14 | 2a Web | `pending` placeholder 행 도착으로 스트림이 해제되지 않는다 | `shouldReleaseStream` | `seq > baselineAssistantSeq` 복원 |
| A-15 | 2a Web | gap 뒤에도 older 페이지를 끝까지 불러올 수 있다 | E4 리셋 | 리셋 시 `olderCursor` 갱신 삭제 |
| A-16 | 2a Web | 대화 전환 뒤 도착한 older 응답이 버려지고 스피너가 꺼져 있다 | 토큰 3필드 비교, I2 | `generation` 비교 삭제 |
| A-17 | 2a 전 클라 | `phase` 없는 응답에서 행이 표시되고 스트림은 유지된다 | `unknown` 처리 | `unknown`을 `done`으로 매핑 |
| B-01 | 2b | 프로바이더 기동 시점 DB 토큰이 NULL이다 | 트랜잭션 P | P의 UPDATE 삭제 |
| B-02 | 2b | `failed`·취소 턴 뒤 토큰이 NULL이다 | R을 `done` 트랜잭션에만 | 실패 경로에서도 회전 |
| B-03 | 2b | `done` UPDATE가 실패하면 토큰이 기록되지 않는다 | 같은 트랜잭션 | R을 별도 트랜잭션으로 분리 |
| B-04 | 2b | epoch이 다른 R은 0행이다 | epoch 가드 | `AND resume_epoch = ?4` 삭제 |
| B-05 | 2b | 바인딩 필드 10개 각각의 변경이 재시드를 일으킨다 | 해시 대조 | 필드 하나를 해시에서 제외 |
| B-06 | 2b | 경계값 표 전체 | 기존 `>=` 유지 | `>`로 변경 |
| B-07 | 2b | 동시 두 요청이 `user_seq` 순으로 실행된다 | 임계 구역 안 push | push를 잠금 밖으로 이동 |
| B-08 | 2b | 도구 증거 1건 뒤 세션 없음 오류는 재시도하지 않는다 | `side_effect_free()` | 조건 삭제 |
| B-09 | 2b | 캐시·추론 토큰만 있는 사용량도 재시도를 막는다 | 5개 필드 검사 | 입력·출력 2개만 검사 |
| B-10 | 2b | 등록되지 않은 도구명의 도구 블록이 증거로 집계된다 | 거부 기본값 집계 | 활동 라벨 기반으로 교체 |
| B-11 | 2b | ACP `tool_call`·`session/request_permission`이 증거로 집계된다 | ACP에 evidence 전달 | `run_turn` ACP 분기에서 미전달 |
| B-12 | 2b | `failed to resume` 일반 문구는 `session_not_found`가 아니다 | 허용 목록 정확 일치 | 부분 문자열 일치로 변경 |
| B-13 | 2b | estop이면 P가 지우지도 기동하지도 않는다 | P 선두 estop 검사 | 검사 삭제 |
| B-14 | 2b | 재시도는 최대 1회다 | `attempt == 0` | 조건 삭제 |
| B-15 | 2b 모델 | 변이 8종 각각 반례 ≥ 1, 기본 설정 반례 0 | `resume_reseed_model.rs` | 모델의 `Cfg` 토글 자체 |
| C-01 | 2c | `tEXt`·`zTXt`·`iTXt` 청크 PNG가 거부된다 | 허용 청크 목록 | 목록 검사 삭제 |
| C-02 | 2c | CRC 1비트 변조가 거부된다 | 전 청크 CRC | IHDR만 검사 |
| C-03 | 2c | IEND 뒤 1바이트가 거부된다 | 트레일링 검사 | 검사 삭제 |
| C-04 | 2c | 개행·비정규 패딩 Base64가 거부된다 | 엄격 디코더 | 재인코딩 비교 삭제 |
| C-05 | 2c | `structured` 안의 `{type:"image", mimeType:"image/png", data}` 모양 값이 일반 문자열로 마스킹된다 | 타입 경계 | JSON 모양 기반 면제 추가 |
| C-06 | 2c | 캡처 검증 실패 시 `[REDACTED_INVALID_IMAGE]`가 나오고 이미지 블록이 없다 | 실패 분기 | 실패 시 원본 통과 |
| C-07 | 2c | 코퍼스 전 케이스의 공통 단언 5개 | 스팬 엔진 | 재검사 단계 삭제(멱등·P4 케이스가 실패) |
| C-08 | 2c | 한 줄 미종결 PEM이 끝까지 마스킹된다 | `PemBlock` 미종결 규칙 | END 필수로 변경 |
| C-09 | 2c | `U+00A0` 뒤 Bearer 토큰이 마스킹된다 | 공백류 집합 | ASCII 공백만 인식 |
| C-10 | 2c | 숫자만으로 된 `sk-` 16자 토큰이 마스킹된다 | 구성 조건 없음 | 문자 구성 조건 추가 |
| C-11 | 2c | `self_improvement` 출력이 원문 공백을 보존한다 | `redact_spans` 호출 | `split_whitespace` 복원 |
| C-12 | 2c | negative 픽스처에서 위반 ≥ 1, positive에서 0 | 어댑터 스크립트 | 패턴에서 접두사 하나 삭제 |
| C-13 | 2c | `self_improvement.rs`에 접두사 표를 되살리면 린트가 막는다 | `blocking` 규칙 | 모드를 `shadow`로 변경 |

어느 시험도 유료 모델을 부르지 않아요. 프로바이더 출력은 기록된 픽스처와 mock ACP 서버로 대체해요.

---

## §6. 원자적 PR 분할 순서와 의존성 그래프

하위 이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나예요.

| 순서 | PR | 패키지 | 내용 | 선행 |
|---|---|---|---|---|
| 1 | M-1 | `design/model` | `resume_reseed_model.rs` | — |
| 2 | A-1 | `app/apps/server`(Drizzle, #201) | `phase` 컬럼·인덱스·트리거·백필 | — |
| 3 | A-2 | `server-rs` af-desk-db + af-desk-server(#202) | 전이 가드, reconcile, 와이어, `TurnOrderRegistry`·`TurnTicket` | A-1 |
| 4 | A-3 | `experiments/desk-gpui`(#203) | `phase` 파서, 휴리스틱 삭제 | A-2 |
| 4 | A-4 | `app/apps/web`(#204) | `bot.chat.message` 구독, 병합, 커서 상태 머신 | A-2 |
| 4 | A-5 | `mobile/ios`(#207) | 병합 정책 교체, 필터 | A-2 |
| 4 | A-6 | `mobile/android`(#208) | 병합 정책 교체, 필터, 재추론 제거 | A-2 |
| 5 | B-1 | `app/apps/server`(Drizzle) | resume 컬럼 3개 | A-1 |
| 6 | B-2 | `server-rs` af-desk-db + af-desk-server(#205) | P·R, 바인딩 해시, 증거, 분류, 재시도 | M-1, A-2, B-1 |
| 7 | C-1 | `server-rs` af-redact | PNG 검증기, 스팬 엔진, 코퍼스 | — |
| 8 | C-2 | `server-rs` af-desk-db | `self_improvement.rs` 흡수 | C-1 |
| 8 | C-3 | `server-rs` af-desk-server | `McpToolOutput`, 생산자 교체, 키 표 삭제 | C-1 |
| 9 | C-4 | `.agent-flow` | `arch-rules.toml`, 어댑터, 쌍 픽스처 | C-2, C-3 |

```text
M-1 ───────────────────────────┐
A-1 ──> A-2 ──> A-3, A-4, A-5, A-6
  │       └─────────────┐      │
  └──> B-1 ─────────────┴──> B-2 <──┘(M-1)

C-1 ──> C-2 ──┐
   └──> C-3 ──┴──> C-4
```

- `TurnTicket`의 `Drop`이 2a의 고아 방지 2겹이라 `TurnOrderRegistry`는 A-2에 들어가요. B-2는 그 위에 P·R만 얹어요.
- A-2와 B-2는 둘 다 `server-rs`의 두 크레이트를 건드려요. 설계 노트의 #202·#205 슬라이스가 이미 그 범위라 그대로 따랐어요.
- C 계열은 A·B와 독립이라 병행할 수 있어요.
- C-4는 C-2·C-3 뒤에 넣어야 `blocking` 모드가 첫 실행부터 위반 0이에요. 다른 `server-rs` 파일에 정확 일치 리터럴이 더 있는지는 전수 확인 안 했고, 나오면 C-4 전에 `af-redact` 호출로 바꿔요.
- 리뷰는 `REVIEW.md`대로 PR마다 최대 3라운드예요.

---

## §7. 사람에게 물을 결정 게이트

**G1. Drizzle 마이그레이션에 손으로 쓴 트리거 2개 추가**

- 하려던 것: `phase` 도메인과 종결 역전 금지를 DB 트리거로 강제해요(§2.1).
- 막는 것: `CONTRACTS.md:1256`(§26.4)은 스키마를 `apps/server/src/db/schema.ts`와 Drizzle 마이그레이션으로만 관리하라고 해요. 트리거는 Drizzle 스키마로 표현되지 않고, 실제 테이블 정의는 `schema-p5.ts`에 있어요. 선례(`migration.sql:109-131`)는 있지만 계약 문구와의 정합은 사람이 판단할 일이에요.
- 선택지: (a) 트리거 포함 — DB 수준 보장, 스냅샷에는 안 보여요. (b) 트리거 없이 Rust UPDATE 가드만 — 계약 문구에 더 가깝지만 다른 쓰기 경로가 생기면 뚫려요. **권고는 (a)예요.**

**G2. MCP 스크린샷 응답에서 `pngBase64` 제거**

- 하려던 것: `structuredContent`에서 `pngBase64`를 빼고 `content[]`의 이미지 블록으로 옮겨요(§4.2).
- 막는 것: 이 응답 형태가 `CONTRACTS.md`에 고정돼 있는지 확인 안 했어요. QA 스킬·에이전트 프롬프트가 `pngBase64` 키를 읽는지도 확인 안 했어요.
- 선택지: (a) 한 번에 제거 — 경계가 깨끗하고 소비자를 같이 고쳐야 해요. (b) 한 릴리스 동안 `pngBase64`를 검증된 값으로 병행 제공 — 소비자는 안 깨지지만 JSON 문자열 면제가 한 곳 남아 D9와 충돌해요. **권고는 (a)예요.**

**G3. IDAT 압축 스트림 내부 미검증**

- 하려던 것: PNG를 청크 구조·CRC·허용 목록까지만 검증해요.
- 막는 것: 잠금 파일에 inflate가 없고 새 크레이트는 금지라, IDAT 안 zlib 스트림 끝 뒤의 숨은 바이트를 볼 수 없어요.
- 선택지: (a) 잔여 위험 수용 — 블록은 서버 자체 캡처 바이트로만 만들어지니 모델이 고른 문자열이 들어올 경로가 없어요. (b) 순수 Rust inflate를 직접 작성 — 수백 줄의 새 파서와 그 자체의 검증 부담이 생겨요. **권고는 (a)예요.**

**G4. `.agent-flow/arch-rules.toml` 최초 도입과 TypeScript 쪽 복제**

- 하려던 것: 규칙 파일을 처음 만들고 범위를 `server-rs`로 한정해요.
- 막는 것: 비밀 접두사 리터럴이 저장소 전체 69개 파일 171건에 있고 대부분 TypeScript 시험이에요. 프로덕션 예로 `app/apps/server/src/security/secret-ingress-guard.ts`가 있어요. `af-redact`는 Rust라 TS가 직접 부를 수 없어요.
- 선택지: (a) 이번에는 Rust만 `blocking` — TS 복제는 남아요. (b) TS에 `ratchet_diff` 규칙을 같이 추가 — 증가만 막아요. `check_adapter`와 `ratchet_diff` 조합의 동작은 확인 안 했어요. **권고는 (a)이고 TS는 별도 이슈예요.**

**G5. Claude/Codex "세션 없음" 실제 시그니처 채집**

- 하려던 것: 허용 목록에 넣을 실제 출력과 종료 코드를 픽스처로 고정해요.
- 막는 것: 채집에는 로그인된 CLI에 없는 세션 ID로 resume을 걸어야 해요. 이게 모델 호출 과금 없이 끝나는지 확인 안 했고, 저는 로그인 파일을 읽지 않아요.
- 선택지: (a) 사람이 한 번 채집해 픽스처로 제공 — 자동 재시도가 켜져요. (b) 목록을 비운 채 출하 — 자동 재시도는 없고 다음 사용자 턴에서 재시드돼요. 안전성은 같아요. **권고는 (b)로 먼저 출하하고 (a)를 후속으로 받는 거예요.**

**G6. 프로바이더 세션 ID를 DB에 저장**

- 하려던 것: `bot_conversations.resume_token`에 세션 식별자를 저장해요.
- 막는 것: `AGENTS.md` 절대 규칙은 "비밀(로그인 파일, 토큰, 서명 인증서)"을 옮기지 말라고 해요. 세션 ID는 인증 자격이 아니지만 이름이 토큰이고, 계약상 분류는 확인 안 했어요.
- 선택지: (a) 저장 — #205의 전제예요. 와이어·로그 노출은 0으로 유지해요. (b) 저장하지 않고 항상 재시드 — `e0f32320`의 현재 동작이고 PR-2b는 큐 순서 보장만 남아요. **권고는 (a)예요.**

**G7. GitHub CI 금지 기한 경과**

- 하려던 것: §6의 PR들을 열어요.
- 막는 것: `AGENTS.md`는 "GitHub CI를 돌리지 않는다(2026-12-02 전)"라고 하는데 오늘은 2026-12-03이에요. 기한 뒤의 규칙이 적혀 있지 않아요.
- 선택지: (a) 금지가 계속된다고 보고 PR 전 `disabled_manually` 확인을 유지 — 지금까지와 같아요. (b) 해제된 것으로 봄 — CI 비용이 발생해요. **명시적 답을 받기 전까지 (a)로 움직여요.**

**G8. Bearer 처리의 전체 마커 → 스팬 마스킹 전환**

- 하려던 것: Bearer가 있으면 텍스트 전체를 마커로 바꾸는 동작(`lib.rs:1981-1983`)을 토큰 스팬 마스킹으로 바꿔요.
- 막는 것: 문맥은 보존되지만 노출 면이 넓어지는 방향의 변경이에요. 재검사 실패 시 전체 마커 폴백은 남아요. 이 동작이 `CONTRACTS.md`에 규정돼 있는지 확인 안 했어요.
- 선택지: (a) 스팬 마스킹 — D10의 "탐지 = 마스킹"이 모든 종류에 성립해요. (b) Bearer만 전체 마커 유지 — 가장 보수적이지만 엔진에 예외가 하나 남아요. **권고는 (a)예요.**
