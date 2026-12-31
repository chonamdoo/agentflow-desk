# AgentFlow Desk 4계층 대화 저장·보관·압축·페이징 설계 노트

**기준일:** 2026-12-02  
**관련 트래킹:** [Epic #200](https://github.com/chonamdoo/agentflow-desk/issues/200) (하위 이슈 [#201](https://github.com/chonamdoo/agentflow-desk/issues/201), [#202](https://github.com/chonamdoo/agentflow-desk/issues/202), [#203](https://github.com/chonamdoo/agentflow-desk/issues/203), [#205](https://github.com/chonamdoo/agentflow-desk/issues/205), [#206](https://github.com/chonamdoo/agentflow-desk/issues/206), [#204](https://github.com/chonamdoo/agentflow-desk/issues/204), [#207](https://github.com/chonamdoo/agentflow-desk/issues/207), [#208](https://github.com/chonamdoo/agentflow-desk/issues/208)) · 최상위 트래킹 [#1](https://github.com/chonamdoo/agentflow-desk/issues/1) · 선행 계약 갱신 [architecture.md](../../../app/docs/architecture.md#L37-L39)  
**근거 원칙:** 모든 외부 오픈소스 비교는 2026-12-02 고정 커밋 SHA와 저장소 상대 경로(`file#L`) 기준으로 기록했다. 비공개 서버 이미지(`OpenBot` `#1530` 이후)는 `미확인`으로 분리했고, `#1530` 이전 커밋(`f71b0f4b^`)은 역사적 참고로만 표기했다. 본 문서는 설계 연구 노트이므로 [ADR-0008 §4](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L67-L71)에 따라 4개 기준 제품 비교와 채택·제외 이유를 남기되, 실제 소스 코드·식별자·UI 문구·테스트에는 외부 제품명을 쓰지 않는다.

---

## 핵심 요약

1. **4개 기준 OSS의 공통 전략:** `Orca`, `T3 Code`, `CodeDen`, `OpenBot` 모두 **대화 본문 자체는 TTL로 자동 삭제하지 않고(아카이브·명시 삭제만 허용)**, 대신 (1) 이벤트 로그·인덱스·임시 첨부·도구 출력 블롭을 엄격히 제한하고, (2) LLM 입력 컨텍스트는 `60K~200K` 토큰 구간에서 요약 압축하며, (3) UI는 `20~100`건 커서 페이징과 목록 가상화로 메모리를 묶는다.
2. **현재 AgentFlow Desk의 4가지 무한 팽창·안전 공백:** 그룹 룸 메시지 전량 로드·무가상화([rooms.rs:274-280](../../../server-rs/crates/af-desk-db/src/rooms.rs#L274-L280)), 1:1 봇 200건 하드캡·이전 페이지 미연결([read_bots.rs:1110-1119](../../../server-rs/crates/af-desk-db/src/read_bots.rs#L1110-L1119)), DB 프루닝·블롭 TTL 부재·메모리 스텁 백업 API([bots_platform.rs:899-910](../../../server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs#L899-L910) — `host_adopt.rs:765`의 `create_sqlite_online_snapshot` 헬퍼를 실제 백업 경로로 재사용 필요)·`server.rs:185→213` DB open/lock 역순([server.rs:181-214](../../../server-rs/crates/af-desk-server/src/server.rs#L181-L214)), 그리고 봇·룸 LLM 컨텍스트 압축 및 예산 원장 부재다.
3. **Claude CLI Opus 5.5 vs Codex CLI GPT-6.2 Astra (`xhigh`) 독립 설계 비교 결론:** 두 CLI에 동일한 읽기 전용 설계 브리프를 투입해 비교한 결과, **Astra `xhigh`의 데이터·동시성·복구 골격(`server.rs` 락 선행, `create_sqlite_online_snapshot` 재사용 실제 `VACUUM INTO` 백업, `bot_page`+`content_revision`+`bot_stream`, `projection_mark`+`session_event_head`, `chain_pass` 사전 예약·사후 정산, 스테이징 사본 원자적 `auto_vacuum=INCREMENTAL`, GPUI 이중 LRU `5×200 / 32 MiB`) 위에 Opus 5.5의 컴파일 타임 비밀 마스킹과 계약 가드(`af_redact::RedactedText` + `inspect_text_clean` 승격, DC1 링크 메시지 제외, `estop=1` 사고 증거 보존, 1:1 `--resume` 재시드)를 결합**하는 통합안(Slice A~F)을 채택한다.

---

## 1. 4개 기준 OSS 대화 저장·보관·압축·페이징 코드 비교 (`ADR-0008` §4)

모든 항목은 2026-12-02 `HEAD` 고정 리비전 기준이며, `ADR-0008` §4에 따라 각 제품의 채택·제외 판단을 함께 적는다.

| 축 | `stablyai/orca@81fbafab` | `pingdotgg/t3code@fcfe62c9` | `leonvanzyl/codeden@caebbedd` | `CopilotKit/OpenBot@d6662f56` |
|---|---|---|---|---|
| **1. Disk/DB 보관·정리·WAL** | • 대화 본문(`bot_group_messages`) 영구 보관, 방 삭제 시만 연쇄 삭제(`src/main/bots/bot-group-store.ts#L156-L172`).<br>• FTS5 검색 인덱스는 `historyDays` 컷오프(`src/main/ai-vault-search/session-search-retention-policy.ts#L6-L12`) + 삭제 `50,000`행 또는 50% 도달 시 64p 점진 병합(`src/main/ai-vault-search/storage/session-search-index-compaction.ts#L37-L71`).<br>• 백그라운드 런은 최신 `max`건만 본문 보관·구 런은 `pastSessionIds`만 유지(`src/main/bots/bot-background-run-history.ts#L28-L45`); 공유 레코드 만료·상한 프루닝(`src/main/artifacts/artifact-share-record-retention.ts#L56-L75`).<br>• WAL은 워커 스레드 `1,000`프레임마다 `PASSIVE` 체크포인트(`src/main/sqlite/row-cache/row-cache-wal-checkpoints.ts#L13,L49-L58`), 유휴 30초 후 `PRAGMA shrink_memory`(`src/main/sqlite/row-cache/sqlite-idle-shrink-timer.ts#L3,L53`); 단일 레코드 `10 MiB` 초과 스킵(`src/main/ai-vault/transcripts/session-transcript-record-budget.ts#L1`). | • 프로젝션 반영 완료된 `events` 로그를 **1일(`Duration.days(1)`)** 뒤 50건 배치로 삭제(`apps/server/src/orchestration-v2/ProjectionMaintenance.ts#L55-L61,L133`).<br>• 삭제 스레드는 11개 본문 테이블(`DELETED_THREAD_CONTENT_TABLES`)을 `PURGE_BATCH_SIZE=50` 단위로 비우고 톰스톤(`"Deleted thread"`)만 유지(`apps/server/src/orchestration-v2/ProjectionMaintenance.ts#L63-L81`).<br>• 미확정 첨부 **24시간**, `.part` 부분 업로드 **1시간** TTL(`apps/server/src/attachmentStore.ts#L30-L31`) + 삭제 시 터미널·프리뷰·첨부 일괄 정리(`apps/server/src/ResourceCleanupService.ts#L26-L85`).<br>• 저장 시점 `file_change` diff를 `32 KiB`로 절단(`apps/server/src/orchestration-v2/WireProjection.ts#L28,L56-L68`). | • SQLite `WAL` + `synchronous=NORMAL`(`apps/server/src/db/client.ts#L40-L43`). `events`·`items` 자동 TTL 삭제 없음(아카이브=soft-delete + 워크트리 정리).<br>• 스트리밍 도구 출력은 저장 시 **`STREAMED_OUTPUT_CHARS = 64,000`자** 상한(`packages/contracts/src/tool-output.ts#L13`). | • PR `#1530`(`f71b0f4b`, 2026-11-13) 이후 `server/`·`worker/` 비공개 이미지 격리 → **현행 서버 DB 보관·정리 로직 `미확인`**.<br>• *(역사적 참고 — pre-`#1530` `f71b0f4b^`: `server/src/audit-retention.ts#L1-L45`는 기본 무삭제·opt-in retention window + Postgres advisory lock `4_192_004` 배치 삭제 + 페이지 프레임 TTL `FRAME_RETENTION_MS` 구조.)* |
| **2. LLM 컨텍스트 압축·절단** | • 프로바이더 `/compact` 턴 위임(`src/main/acp/turns/acp-compaction-turn.ts#L24-L75`).<br>• 봇 그룹은 멤버별 마지막 응답 이후 증분만 `<quoted_room_history>` 주입(`src/main/bots/bot-group-turn-body.ts#L59`). *(그룹 룸 자동 `/compact` 부재로 `#53810` 200k~500k+ 토큰 폭증 이슈 열림.)* | • 유휴 자동 압축(`IdleCompaction`): Claude 컨텍스트 `>= 200,000` 토큰(`packages/shared/src/claudeCompaction.ts#L46`)일 때 프롬프트 캐시 만료(구독 1h / API 5m) **`2분 전(LEAD_MS=120_000)`** 자동 `/compact` 실행(`apps/server/src/orchestration-v2/IdleCompaction.ts#L9-L32`). | • 수동 `POST /sessions/:id/compact`(`apps/server/src/services/sessions/compact.ts#L9-L63`).<br>• 팩토리 장기 세션(스카우트/리뷰어)은 라운드 시작 전 **`ROUND_COMPACT_TOKENS = 60,000`**(또는 윈도우 50%) 도달 시 자동 사전 압축(`apps/server/src/services/factory/scout-compact.ts#L16-L50`). | • 공개 ADK 하네스 `EventsCompactionConfig(token_threshold=100_000, event_retention_size=20)`: **100K 토큰 초과 시 최근 20개 이벤트만 유지하고 이전 구간 요약 압축**(`agent-adk/src/main.py#L406-L424`, `agent-adk/tests/test_compaction.py#L41-L44`).<br>• 주석상 서버도 구 도구 결과를 비우고 동일 100K/20 사용(`agent-adk/src/main.py#L400,L404`, 서버 실구현 `미확인`). |
| **3. 메모리 & UI 로딩 상한** | • `BotGroupStore.messages`/`roomMessages`: **`limit=40` 역순 `beforeSequence` 커서 페이징**(`src/main/bots/bot-group-store.ts#L174-L203`); 사이드바 프리뷰 500자 절단(`src/main/bots/bot-group-store.ts#L86`).<br>• Activity 스레드 목록 가상화(`src/renderer/src/components/activity/thread-list/activity-thread-virtual-items.ts#L9-L40`). | • 와이어 투영 상한: 체크포인트 파일 `200`개, 상세 문자열 `32 KiB`, 동적 도구 출력 `16 KiB`, 온디맨드 `256 KiB` + 도구 이미지 인라인 제거(`apps/server/src/orchestration-v2/WireProjection.ts#L22,L27-L31`). | • 초기 스냅샷 아카이브 세션 **최근 7일 · 최대 100개**(`packages/contracts/src/ws.ts#L36-L38`, `apps/server/src/services/sessions/archived.ts#L24-L39`); 추가 아카이브는 `50~100` 커서 페이징(`packages/contracts/src/api.ts#L364-L371`).<br>• 스레드 아이템 `before`/`after` 양방향 페이징(기본 `100`, 최대 `500`, `packages/contracts/src/api.ts#L431-L437`, `apps/server/src/services/sessions/repo.ts#L425-L437`); 도구 출력 꼬리 **`16,000`자** 프리뷰 + 전문 온디맨드(`packages/contracts/src/preview.ts#L7-L22`, `packages/contracts/src/tool-output.ts#L7`). | • OpenAPI `listConversationMessages` 최신순 커서 페이징(기본 `50`, 최대 `100`, `api/openapi/conversations.yaml#L801-L810`, `api/openapi/common.yaml#L909-L917`).<br>• 그룹 채팅 클라이언트 `TRANSCRIPT_LINES = 200`(`app/src/lib/groups.ts#L31`); 채널 UI는 `useTranscriptPages`로 최초 **`PAGE_ROWS = 20`행만 마운트**, 상단 `800px` 도달 시 20행씩 증분 렌더(`app/src/components/channels/transcript-pages.ts#L8-L35`). |
| **AgentFlow 채택·제외 판단** | **채택:** 대화 본문 무자동삭제, 유휴 30초 `PRAGMA shrink_memory`, `limit=40` 역순 커서 페이징.<br>**제외:** 그룹 룸 토큰 예산·요약 부재(`#53810` 폭증 원인). | **채택:** `PURGE_BATCH_SIZE=50` 배치 프루닝·퍼지, 임시 첨부 24h/`.part` 1h TTL, 와이어 도구 출력 `16 KiB` 프리뷰.<br>**제외:** 1일 초단기 `events` 삭제(AgentFlow는 `>= 7일 AND 전역 >= 10,000행` 보수적 보관) 및 스텁 코딩 `/compact` 자동 실행. | **채택:** 도구 출력 저장 `64 KiB` / 프리뷰 `16 KiB` + 온디맨드 전문 조회, 아카이브 초기 스냅샷 최근 7일·최대 100개 상한.<br>**제외:** `events` 무기한 무정리(무한 팽창 원인). | **채택:** 1:1 봇 요약 임계치(`min(90K, 50% 창)`, `BOT_COMPACTION_TOKEN_THRESHOLD = 90_000`) + 최근 20건 원문 보존, API `limit <= 100` 커서 상한.<br>**제외:** 비공개 서버 이미지·Postgres 의존(`미확인`, `ADR-0007`).<br>**후속 재검토(2026-12-06):** `OpenBot` `#2963`(`0ba58d2125`)은 고정 `100K`를 컨텍스트 창별 표(`1M → 367K`, `200K → 167K`, `128K → 95K`)로 교체했으나, AgentFlow는 컨텍스트 손실 실측치가 아직 없어 `90_000`을 유지한다(재검토·Unship 트리거: 컨텍스트 손실 실측치 확보 시 재평가, §4.1 참조). |

---

## 2. AgentFlow Desk 현재 상태 실측 (`server-rs/` · `experiments/desk-gpui/` · 실 DB)

- **실 DB 규모 (`~/.agentflow-desk/agentflow.db`, 2026-12-02 실측):** `10.76 MB` (`events` 692, `items` 62, `usage_ledger` 41, `p4_room_messages` 34, `bot_chat_messages` 12).
- **이미 구축된 안전장치:**
  - SQLite WAL·크기 가드: `journal_mode=WAL`, `cache_size=-2000`, `wal_autocheckpoint=1000`, `journal_size_limit=33554432`(32 MiB), `mmap_size=0`([migrate.rs:138-146](../../../server-rs/crates/af-desk-db/src/migrate.rs#L138-L146)).
  - 러너 다이제스트 프루닝: `RUNNER_DIGEST_RETENTION_WINDOW = 4096`([write_realtime.rs:9,368](../../../server-rs/crates/af-desk-db/src/write_realtime.rs#L9)).
  - 코딩 세션 UI/DB: DB 페이지 상한(`MAX_PAGE_LIMIT = 200`) + GPUI [thread_pane.rs:3195](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L3195) `gpui::list(ListState)` 가상화.
  - 온라인 스냅샷 헬퍼: `host_adopt.rs:765`의 `create_sqlite_online_snapshot`([host_adopt.rs:765](../../../server-rs/crates/af-desk-server/src/host_adopt.rs#L765))이 `VACUUM INTO`를 구현하고 있으나, 현재 `POST /backups` 라우트에는 연결돼 있지 않다.
  - QA 증거 디스크 보호: 20 MB/파일·200 MB/작업·5 GB 전체·여유 공간 2 GB 하한([CONTRACTS.md §27.6](../CONTRACTS.md#L1347-L1352)).
- **확인된 4대 구조 공백 (무한 팽창·복구 위험 지점):**
  1. **그룹 룸 전량 로드·무가상화:** `load_room_messages`([rooms.rs:274-280](../../../server-rs/crates/af-desk-db/src/rooms.rs#L274-L280))에 `LIMIT`/`before_seq`가 없어 방 전체 메시지를 매번 반환하고, GPUI `bots_pane.rs`도 `ListState` 없이 전량 렌더링한다. 또한 `p4_room_messages(room_id, seq_order)` 전용 인덱스가 없다.
  2. **1:1 봇 200건 하드캡:** `list_bot_chat_messages`([read_bots.rs:1110-1119](../../../server-rs/crates/af-desk-db/src/read_bots.rs#L1110-L1119))는 최신 200건 고정 반환이라 과거 스크롤 페이징과 복수 대화 혼합 페이징이 불가능하다.
  3. **DB 유지보수·실제 백업 라우트 부재 및 락 역순:** `events`·임시 첨부·도구 출력 블롭 정리 잡이 없고, [server.rs:181-214](../../../server-rs/crates/af-desk-server/src/server.rs#L181-L214)이 `desk.server.lock` 획득(`:211-213`) 전에 `DeskDb::open`(`:185`)을 호출하며, `POST /backups`([bots_platform.rs:899-910](../../../server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs#L899-L910))가 `create_sqlite_online_snapshot`을 쓰지 않는 인메모리 스텁 상태다. 또한 [write_sessions.rs:1081-1085](../../../server-rs/crates/af-desk-db/src/write_sessions.rs#L1081-L1085)가 중복 ACK 복구 시 `SELECT COALESCE(MAX(seq), 0) FROM events WHERE session_id = ?1`을 조회하므로 단순 `events` 삭제 시 구 세션 ACK가 `0`으로 리셋될 위험이 있다.
  4. **컨텍스트 압축·예산 원장 부재:** 룸은 단순 슬라이딩 창(`MAX_TRANSCRIPT_MESSAGES=24`, `MAX_TRANSCRIPT_CHARS=16_384`), 1:1 봇은 `MAX_HANDOFF_TURNS * 2 = 24`건([bot_chat_runner.rs:997](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L997)) 절단만 있으며 `--resume`([bot_chat_runner.rs:253-271](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L253-L271)) 장기 누적 해소와 룸 토큰 예산 사전 예약 원장이 없다. 코딩 세션 `compact` 라우트([sessions_inbox_orch.rs:98,158,467](../../../server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs#L98))는 현재 프로바이더 실행을 건너뛰는 제어 스텁이다.

---

## 3. Claude CLI Opus 5.5 vs Codex CLI GPT-6.2 Astra (`xhigh`) 독립 설계 직접 비교

### 3.1 검증된 실제 CLI 실행 명령
두 CLI 모두 동일한 읽기 전용 아키텍처 브리프(`storage_design_brief.md`)를 받아 저장소 소스 코드를 직접 탐색한 뒤 독립 설계안을 출력했다(저장소 수정 0건, 비밀/토큰 미조회).

1. **Claude CLI Opus 5.5 (`claude-opus-5-5`):**
   - 명령: `claude -p --model claude-opus-5-5 --tools "Read,Grep,Glob" --permission-mode plan < storage_design_brief.md`
   - 결과: exit 0 (`24,720 bytes`, 321줄)
2. **Codex CLI GPT-6.2 Astra (`gpt-6.2-astra`, `xhigh`):**
   - 명령: `codex exec -m gpt-6.2-astra -c 'model_reasoning_effort="xhigh"' -s read-only -o codex_astra_xhigh_design.md - < storage_design_brief.md`
   - 결과: exit 0 (`35,694 bytes`, 141줄, 합성 인메모리 SQLite DDL·`VACUUM`·프루닝 실행 검증 포함)

### 3.2 양측 설계 핵심 비교 (Side-by-Side)

공통 합의 기반: 단일 프로세스 `Arc<Mutex<Connection>>` 50행 배치 양보, `p4_room_messages` 인덱스 신설, `bots_platform.rs:381` POST 전용 분기 앞 GET 배치, `bot_run_events.rowid`의 `VACUUM` 재번호 위험 식별, Tier 1 `af` 원장 완전 비접촉, `boot-hold`/`quarantine`/`adopting` 유지보수 비기동, `bot_run_events` 부분 삭제 금지.

| 설계 항목 | Claude Opus 5.5 | Codex GPT-6.2 Astra (`xhigh`) |
|---|---|---|
| **`bot_run_events` SSE 커서 vs `VACUUM`** | 기존 `rowid` 유지 + 일회성 `VACUUM` 후 실시간 `rowid` 에포크 1 증가 → 구 `r:` 커서에 `resync_required` 반환. | 영속 매핑 테이블 `bot_stream(stream_id INTEGER PRIMARY KEY AUTOINCREMENT, run_id, seq)` + `AFTER INSERT` 트리거 신설 → `VACUUM`·복원 전후에도 스트림 ID 영구 불변. |
| **1:1 봇 커서 페이징 키 (`conversationId` 미지정 시)** | `(bot_id, conversation_id, seq)` 인덱스 유지; `beforeSeq` 단독 전달 시 `400 conversation_required` 거절. | 영속 순번 `bot_page(page_seq AUTOINCREMENT, message_id, bot_id, conversation_id)` + `bot_chat_messages.content_revision` 신설 → 복수 대화 혼합 조회 + 스트리밍 중 늦은 GET 덮어쓰기 방지 + 64비트 십진 문자열 커서. |
| **`events` 프루닝 안전 경계** | `seq <= min(realtime.last_broadcast_seq, head - 10000)` + 7일 경과(전역 10,000행 꼬리; 메모리 `last_broadcast_seq == 0`이면 스킵). | `projection_mark(consumer, through_seq)` + `session_event_head(session_id, seq)` 영속화 + 전역 `>= 10,000`행 및 `>= 7일` 보존 + [app/docs/architecture.md:37-39](../../../app/docs/architecture.md#L37-L39) 영구 재생 계약 선개정 명시([write_sessions.rs:1081-1085](../../../server-rs/crates/af-desk-db/src/write_sessions.rs#L1081-L1085) ACK 0 리셋 함정 포착). |
| **기존 DB `auto_vacuum=INCREMENTAL` 전환** | 부팅 직후 리스너 오픈 전 라이브 DB에서 직접 `auto_vacuum=INCREMENTAL; VACUUM;` 실행(`2 GiB + 2×DB` 여유 공간·`freelist >= 20%`). | 동일 파일시스템 스테이징 사본에서 `auto_vacuum=INCREMENTAL; VACUUM;` 실행 → 재개방 `integrity_check`/`foreign_key_check`/체인 헤드 검증 후 원자적 `rename` 교체([bots_platform.rs:899-910](../../../server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs#L899-L910) 메모리 스텁 백업 포착). |
| **서버 락 & 백업/복원 배타성** | `StorageGate`로 온라인 스냅샷(`host_adopt.rs:765` `create_sqlite_online_snapshot`)·백업과 vacuum/checkpoint 배타 제어, `disk_guard.rs`(2 GiB) 신설. | [server.rs:181-214](../../../server-rs/crates/af-desk-server/src/server.rs#L181-L214)의 DB open → `desk.server.lock` 역순 결함 포착(락 선행 획득으로 교정) + `create_sqlite_online_snapshot`을 재사용한 실제 `VACUUM INTO` 백업을 프루닝·이관 선행 조건으로 고정. |
| **비밀 마스킹 & DC1 계약 준수** | `af_redact::RedactedText` 컴파일 타임 뉴타입 도입(미마스킹 문자열은 요약기 호출 시 컴파일 실패; `server-rs/crates/af-desk-db-bots/src/write_bots.rs:116`의 `pub(crate) inspect_text_clean`을 `af-redact`로 승격 결합) + [CONTRACTS.md §9](../CONTRACTS.md#L709) 금지어 회피 + DC1(승인/코딩 링크 메시지 요약 제외) 명시. | 원문→`af-redact`→잔여 검사→프레이밍→토큰→호출 파이프라인 + 요약 `mask_version`/`source_hash` 검증 + 1:1 일반 runner와 `/turns/prepare`([bot_turn_context.rs:843](../../../server-rs/crates/af-desk-db/src/bot_turn_context.rs#L843)) 정책 일원화. |
| **예산 집행 & 1:1 `--resume` 압축** | `min(90K, 50% 창)` 도달 시 요약 저장 + 프로바이더 `--resume` 토큰 폐기 후 요약+최근 20건 재시드([bot_chat_runner.rs:253-271](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L253-L271)). *(2026-12-06 유지 판단: `OpenBot` `#2963` 창별 표 전환 이후에도 컨텍스트 손실 실측치가 없어 `BOT_COMPACTION_TOKEN_THRESHOLD = 90_000`을 유지하며, 실측치 확보 시 재평가한다. 세부 근거는 §4.1 참조.)* | 룸 예산에 `chain_pass(pass_id, reserved, actual)` 사전 예약→사후 1회 정산 원장 도입(크래시·재시도 시 이중 청구/예산 초과 차단) + 룸 16 KiB 직렬화 바이트 상한 엄격 적용. |
| **코딩 `/compact` & `estop` 처리** | 코딩 세션은 기본 제안 배너만(자동 실행 OFF); `estop=1` 시 봇 요약 호출 + 임시 스크린샷 TTL 삭제 중지(사고 증거 보존). | [sessions_inbox_orch.rs:98,158](../../../server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs#L98) 현행 `compact` 라우트가 제어 스텁임을 포착 → 자동화 연결 금지; `estop` 시 모든 유지보수 새 배치 중단. |
| **GPUI 가상화 & RAM 상한** | `bots_pane.rs` 1:1·룸 `gpui::list(ListState)` + `splice(0..0, n)` 프리펜드 + 비활성 LRU `5개 × 200건`. | `ListState` + 첫 가시 메시지 ID·픽셀 오프셋 앵커 유지(`|Δ| <= 1.5px`) + 비활성 LRU **개수(`5 × 200`) + 바이트(`32 MiB`) 이중 상한**. |

### 3.3 장단점 비교 (Concrete Engineering Trade-Offs)

#### Claude Opus 5.5
- **장점:** (1) `af_redact::RedactedText` 컴파일 타임 뉴타입으로 비밀 마스킹 누락을 타입 단계에서 차단한다. (2) [CONTRACTS.md §9](../CONTRACTS.md#L709) 금지어 회피, §26.1 DC1(승인 답·코딩 상태 사본 금지) 충돌 식별, `estop=1` 시 사고 증거(스크린샷) 보존 정책이 실전적이다. (3) 트리거 없는 4개 테이블 + 3개 인덱스로 마이그레이션 표면적이 작고, 1:1 `--resume` 토큰 폐기·재시드 경로([bot_chat_runner.rs:253-271](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L253-L271))를 정확히 짚었다.
- **단점:** (1) 실코드 함정 4건을 놓쳤다: `POST /backups` 메모리 스텁([bots_platform.rs:899-910](../../../server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs#L899-L910)), `server.rs:185→213` DB open/lock 역순, `events` 삭제 시 [write_sessions.rs:1081-1085](../../../server-rs/crates/af-desk-db/src/write_sessions.rs#L1081-L1085) 구 세션 ACK 0 리셋, `last_broadcast_seq` 메모리 의존. (2) 라이브 DB 인플레이스 `VACUUM`은 `ENOSPC`/강제종료 시 복구 위험이 있고 `rowid` 에포크 의존이 남는다. (3) `conversationId` 생략 1:1 페이징을 `400` 거절해 통합 피드 UX가 끊길 수 있고 `content_revision` 레이스 방어가 없다.

#### Codex GPT-6.2 Astra (`xhigh`)
- **장점:** (1) 실코드 장애·계약 함정(`bots_platform.rs:899-910` 백업 스텁, `server.rs:181-214` 락 역순, `write_sessions.rs:1081-1085` ACK 유실, `sessions_inbox_orch.rs:98,158` 스텁 `compact`, `architecture.md:37-39` 영구 재생 계약)을 파일·라인으로 정밀 적발했다. (2) `bot_stream`(VACUUM 불변), `bot_page`+`content_revision`(복수 대화·스트리밍 레이스 해결), `projection_mark`+`session_event_head`, `chain_pass`(예산 사전 예약), 스테이징 사본 원자적 `VACUUM` 교체, GPUI `32 MiB` 바이트 LRU + 1.5px 앵커 보존으로 장애·동시성 내구성이 높다. (3) 인메모리 SQLite로 DDL·`VACUUM`·50행 프루닝 배치를 직접 실행 검증했다.
- **단점:** (1) 신규 테이블 10개 + `AFTER INSERT` 트리거 2개(`bot_page`, `bot_stream`)로 스키마·마이그레이션·롤백 표면적이 크다. (2) 컴파일 타임 `RedactedText` 타입 강제 대신 런타임 파이프라인 규율에 의존하며, `estop=1` 시 모든 유지보수를 일괄 정지해 사용자 명시 퍼지까지 멈추고, DC1(승인·코딩 링크 메시지 제외) 분석이 상대적으로 얕다.

### 3.4 코드·DB·계약 영향 범위 직접 비교표

| 영향 영역 | Claude Opus 5.5 | Codex GPT-6.2 Astra (`xhigh`) |
|---|---|---|
| **Drizzle 스키마 / 마이그레이션 (`app/apps/server/`)** | 신규 테이블 4개 + 인덱스 3개 (트리거 0) | 신규 테이블 10개 + 컬럼 2개 + 인덱스 8개 + 트리거 2개 |
| **`server-rs/crates/af-desk-db`** | `migrate.rs`, `rooms.rs`, `read_bots.rs`, `write_bots.rs`, 신규 `storage_maintenance.rs`·`conversation_summaries.rs` | 위 파일 + `read.rs`, `write.rs`, `write_sessions.rs`(`session_event_head`), `write_realtime.rs`(`bot_stream`), `bot_turn_context.rs` |
| **`server-rs/crates/af-desk-server` & `af-redact`** | `af-redact`(`RedactedText` + `inspect_text_clean` 승격), `bots_platform.rs`, `room_runner.rs`, `bot_chat_runner.rs`, `session_runner.rs`, `chat_attachments.rs`, `sse_streams.rs`, `boot_hold.rs`, `server.rs`, 신규 `storage_maintenance_task.rs`·`disk_guard.rs` | 위 파일 + `routes_batch1/{snapshot,sessions}.rs`, `routes_batch4/ws_hub.rs`, `server.rs:181-214`(락 순서 교정), `host_adopt.rs:765`(`create_sqlite_online_snapshot` 백업 재사용) |
| **`desk-protocol` / `desk-gpui`** | `rooms.rs`, `bots.rs`, `bots_pane.rs`(`ListState` + `5×200` LRU), `backend.rs`, `pane_layout_audit.rs` | 위 파일 + `main.rs`(세대별 병합), `thread_pane.rs` 앵커 복원 공유, `32 MiB` 바이트 LRU 캡, `chat_scroll_reachability` |
| **Mobile / Web 호환성** | 하위 호환 추가 필드(`hasMoreBefore`), 파라미터 없는 GET 기존 200건 유지(별도 후속 PR) | 64비트 십진 문자열 커서, `contentRevision` 병합 가드, 기능 협상 기반 40건 전환(별도 플랫폼 PR) |
| **`CONTRACTS.md` / ADR 리스크** | 중간(DC1 요약 사본 해석 + `auto_vacuum` `VACUUM` 시 `rowid` 변경 허용 확인 필요) | 낮음→명시적 선행 해소(`architecture.md:37-39` 갱신 선행 + 스테이징 교체·`bot_stream`으로 `rowid` 의존 제거) |

---

## 4. 권고 통합안 (Recommended Synthesis): 4계층 정책 & 공유 와이어 계약

### 4.1 통합 채택 기준
- **Claude Opus 5.5에서 채택:**
  1. `af_redact::RedactedText` 컴파일 타임 뉴타입 + `server-rs/crates/af-desk-db-bots/src/write_bots.rs:116`의 `pub(crate) inspect_text_clean`을 `af-redact`로 승격·재노출해 요약 출력 재검사 결합.
  2. **DC1-safe 요약 규칙:** `linked_approval_id`·`linked_run_id`가 붙은 메시지는 요약 원문에서 제외([CONTRACTS.md §26.1](../CONTRACTS.md#L1228) 승인 답·코딩 상태 사본 금지) + [CONTRACTS.md §9](../CONTRACTS.md#L709) 금지어 회피 네이밍.
  3. **`estop=1` 증거 보존:** 봇 요약 호출·임시 스크린샷 삭제만 중지하고, 비-봇 `events` 프루닝·사용자 명시 퍼지는 안전 계속.
  4. **1:1 `--resume` 재시드 프로토콜:** `<= 200K` 창은 `min(90K, 50% 창)` 초과 시, 명시적 대용량 창(`gemini`, `[1m]`, `-1m`)은 창 크기의 `45%`(`1M → 450K`) 초과 시 요약을 저장한 뒤 `--resume` 토큰을 폐기하고 요약 + 최근 20건으로 새 세션을 시작한다.
     - **`<= 200K` 기준 유지 및 `> 200K` 비례 스케일링(2026-12-09):** 컨텍스트 손실 실측치가 없어 `<= 200K` 모델은 `BOT_COMPACTION_TOKEN_THRESHOLD = 90_000`([bot_chat_runner.rs:1462](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L1462))·`min(90K, 50% 창)`을 유지하되, 모델 ID에 명시적 `1M` 창 신호(`gemini`, `[1m]`, `-1m`)가 있는 경우에만 `compaction_token_threshold_for_window`([bot_chat_runner.rs:1610-1629](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L1610-L1629))로 창 크기의 45%(`1M → 450K`)를 적용한다.
     - **재검토·Unship 트리거([ADR-0002 §2.3](../../../docs/adr/0002-deletable-harness-working-bots-and-rust-core.md#L36)):** 컨텍스트 손실 실측치가 확보되거나 런타임이 실제 창 크기를 노출하면 `compaction_token_threshold_for_window`(`<= 200K`: `min(90K, 50% 창)`, `> 200K`: 45%) 임계치를 재평가한다.
- **Codex GPT-6.2 Astra (`xhigh`)에서 채택:**
  1. `server.rs:181-214` 락 순서 교정(`desk.server.lock` 선행 획득) + `host_adopt.rs:765`(`create_sqlite_online_snapshot`)을 재사용한 실제 `VACUUM INTO` 백업을 파괴적 유지보수 전제 조건으로 고정.
  2. `bot_page` + `content_revision` + 64비트 십진 문자열 커서 및 `bot_stream`(`VACUUM` 불변 SSE 커서).
  3. `projection_mark` + `session_event_head`(`events` 7일·전역 10,000행 프루닝 시 구 세션 ACK 0 리셋 방지) + [app/docs/architecture.md:37-39](../../../app/docs/architecture.md#L37-L39) 선행 개정.
  4. `chain_pass` 사전 예약·사후 1회 정산 + 룸 16 KiB 직렬화 바이트 상한 + 스테이징 사본 원자적 `auto_vacuum=INCREMENTAL` 전환.
  5. GPUI 이중 LRU 캡(`<= 5개 × <= 200건` AND `<= 32 MiB`) + 프리펜드 앵커 보존(`|Δ| <= 1.5px`).

### 4.2 AgentFlow Desk 4계층 정책 요약표

| 계층 | 대상 | 정책 (구체 수치) | 계약·안전 불변식 (`CONTRACTS.md`) |
|---|---|---|---|
| **Tier 1. 코딩 원장 (Append-Only · `af` 단독 작성)** | `<common>/agent-flow/runs/<run>/{ledger.jsonl, abort.intent, commit.gate, aborted.json}`, `<common>/agent-flow/control.jsonl`, `<state>/control.jsonl` ([CONTRACTS.md §1](../CONTRACTS.md#L61-L63)) | **추가 전용(append-only)이며 오직 `af` 동사만 상태를 변경한다.** Desk는 원장 파일을 절대 직접 수정·절단·프루닝·압축하지 않는다. 디스크 정리는 완료·중단된 워크트리·임시 검증 산출물 회수(`af` 동사 경유)만 허용. | [CONTRACTS.md §1](../CONTRACTS.md#L61-L63)·[§2](../CONTRACTS.md)·[§26.1](../CONTRACTS.md#L1223) 단일 `af` 코어 및 `run.done` 재현성 보존. |
| **Tier 2. Desk SQLite Hot/Warm/Archive & Blob TTL** | `<home>/agentflow.db` (`events`, `p4_room_messages`, `bot_chat_messages`, `bot_runs`, 임시 첨부·스크린샷) | • **대화 본문:** 자동 삭제 금지. Hot(활성·최근 30일) → Warm(아카이브, 스냅샷 최근 7일·최대 100개 상한) → 사용자 명시 삭제 시 50행 배치 퍼지(`history_purge`).<br>• **`events` 로그:** `projection_mark`·`session_event_head` 영속화 후 최근 `>= 7일` AND **전역(global)** `>= 10,000행`을 보존하며 50행 배치 프루닝(`bot_run_events` 5-튜플 해시 체인 부분 삭제 절대 금지, `bot_stream`으로 `VACUUM` 불변 커서 유지).<br>• **도구 출력 블롭:** DB 저장 상한 `64 KiB`, 와이어 프리뷰 `16 KiB` + 온디맨드 조회.<br>• **임시 파일 TTL:** 미연결 업로드 `24h`, `.part` `1h`, 봇 브라우저 임시 스크린샷 `14일`(`deliverable.sealed` 제외, `estop=1` 시 삭제 중단).<br>• **SQLite·디스크 가드:** `Normal` 모드 전용, `disk_guard.rs` `2 GiB` 여유 공간 하한(§27.6 QA 2 GB 하한 원칙의 DB 유지보수 확장 적용), 유휴 30초 `PRAGMA shrink_memory` + `PRAGMA incremental_vacuum(128)`, 스테이징 사본 원자적 `auto_vacuum=INCREMENTAL` + `create_sqlite_online_snapshot` 재사용 실제 `VACUUM INTO` 백업. | [CONTRACTS.md §26.1](../CONTRACTS.md#L1225)(5-튜플 해시 체인 무결성), [§26.4](../CONTRACTS.md#L1256-L1258)(단일 Drizzle 스키마·`VACUUM INTO`·배타 락), [§27.6](../CONTRACTS.md#L1350)(QA 2 GB 여유 공간 하한을 DB 유지보수 `2 GiB`로 유추 확장). |
| **Tier 3. LLM 컨텍스트 압축 & 예산** | 1:1 봇(`bot_chat_runner.rs`) · 그룹 룸(`room_runner.rs`) · 장기 코딩 세션 | • **비밀 마스킹 강제:** `af_redact::RedactedText` 뉴타입 + `af-redact`로 승격한 `inspect_text_clean` 출력 재검사.<br>• **DC1 제외:** `linked_approval_id`·`linked_run_id` 메시지 요약 원문 제외.<br>• **1:1 봇·PM 재시드:** `<= 200K` 창은 `min(90K, 50% 창)`, 명시 `> 200K` 창(`gemini`, `[1m]`, `-1m`)은 `45%`(`1M → 450K`) 초과 시 체크포인트 저장 → `--resume` 토큰 폐기 → 요약 + 최근 20건 재시드.<br>• **그룹 룸:** `chain_pass` 사전 예약·사후 정산(`token_budget` 기본 `50,000`) + `<quoted_room_history>` 16 KiB 직렬화 바이트 상한.<br>• **장기 코딩 세션 (`>= 150K` 토큰):** 평이한 한국어 수동 제안 배너만 표시(스텁 `/compact` 자동 호출 금지). | [CONTRACTS.md §9](../CONTRACTS.md#L709)(금지어 회피), [§26.1](../CONTRACTS.md#L1228)(DC1), `AGENTS.md` §3(요약 전 비밀 마스킹). |
| **Tier 4. API 커서 페이징 & GPUI 가상화/RAM 캡** | `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui`, Mobile/Web | • **API 커서 페이징:** `beforeSeq`(64비트 십진 문자열)·`limit`(기본 `40`, 최대 `100`), 파라미터 미지정 레거시 경로 하위 호환, `contentRevision` 병합 가드.<br>• **GPUI:** `bots_pane.rs` 1:1·룸 모두 `gpui::list(ListState)` 가상화 + `|Δ| <= 1.5px` 프리펜드 앵커 + 비활성 캐시 이중 LRU(`<= 5개 × <= 200건` AND `<= 32 MiB`). | `ADR-0001`(CoreText+Taffy 실측·세로 찌그러짐 0건), `ADR-0003`(평이한 한국어 UI 문구), `ADR-0008`(SSOT 토큰·외부 제품명 0건). |

### 4.3 Wave 2 공유 와이어 계약 (Server ↔ GPUI / Mobile / Web)
- **라우트 매칭 순서 (필수):**
  1. `GET /api/bots/rooms/:id/messages`는 [bots_platform.rs:381](../../../server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs#L381)의 POST 전용 룸 액션 분기 **앞**에 배치한다.
  2. 리터럴 경로 `GET /api/bots/tool-output/:blobId`는 `/api/bots/:id/...` 와일드카드 분기 **앞**에 배치해 `"tool-output"`이 봇 `:id`로 오인되지 않게 한다.
- **`GET /api/bots/rooms/:id/messages?beforeSeq=<dec>&limit=<1..=100>`:**
  - `beforeSeq` 의미: `p4_room_messages.seq_order` 기준 커서(십진 문자열·정수 양쪽 수용).
  - 기본값 & 레거시 호환: 신규 엔드포인트이므로 파라미터 유무와 관계없이 **항상 `limit` 기본값 `40`(최대 `100`)**으로 제한한다(무제한 전량 반환 금지). 기존 룸 상세 조회 `GET /api/bots/rooms/:id`의 하위 호환은 별도로 유지한다.
  - 응답: `{ "messages": [...], "hasMore": true|false, "nextBeforeSeq": "<dec>"|null, "totalCount": 123 }`
- **`GET /api/bots/:id/messages?beforeSeq=<dec>&limit=<1..=100>&conversationId=<opt>`:**
  - `beforeSeq` 의미: 대화별 `seq`가 아니라 영속 단조 커서 **`bot_page.page_seq`**(64비트 십진 문자열; 정수 입력도 수용)로 복수 대화 혼합 페이징에서도 유일·불변 순서를 보장한다.
  - 기본값 & 레거시 호환: 기존 응답 필드 `{ "ok": true, "botId": "...", "conversationId": ..., "messages": [...], "items": [...] }`([bots_platform.rs:1344-1350](../../../server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs#L1344-L1350))를 **전부 유지한 채** `{ "hasMore": true|false, "nextBeforeSeq": "<dec>"|null }`를 추가한다. 각 메시지 항목에는 선택 필드 `{ "pageSeq": "<dec>", "contentRevision": 1, "toolOutputBlobId": "...", "truncated": false }`를 덧붙인다. `beforeSeq`/`limit` 지정 시 기본 `limit = 40`(최대 `100`), 둘 다 생략된 레거시 호출은 기존 최신 200건 반환을 유지한다.
- **`GET /api/bots/tool-output/:blobId`:**
  - 응답: `{ "blobId": "...", "content": "...", "byteLen": 48120, "truncated": false }` (DB 저장 상한 `64 KiB`, 목록 와이어 프리뷰 `16 KiB`).
- **클라이언트 역직렬화:** 모든 신규 필드는 `#[serde(default)]`로 처리하며, `beforeSeq`/`nextBeforeSeq`는 십진 문자열과 정수 양쪽을 디코드한다.

---

## 5. 원자적 구현 슬라이스 및 GitHub 이슈 매핑 (`AGENTS.md` §2 · `REVIEW.md`)

비파괴 읽기 → 압축 → 파괴적 유지보수 순서를 지키며, `AGENTS.md` §2(**1 하위 이슈 = 1 패키지/원자적 슬라이스 = 1 브랜치 = 1 PR**, 패키지 범위 수락 명령 고정)와 `REVIEW.md`(`MAX_REVIEW_ROUNDS = 3`)에 따라 Epic `#200` 아래 8개 원자적 하위 이슈로 1:1 매핑한다.

| 슬라이스 / 이슈 | 단일 패키지 / 크레이트 범위 | 핵심 내용 (1이슈 = 1PR) | 패키지 범위 수락 명령 |
|---|---|---|---|
| **Epic [#200](https://github.com/chonamdoo/agentflow-desk/issues/200)** | 전체 추적 (최상위 `#1` 하위) | 4계층 정책 전체 (Slice A~F) | 하위 이슈 `#201`~`#208` 완료 및 수락 출력 첨부 |
| **Slice A-Schema · [#201](https://github.com/chonamdoo/agentflow-desk/issues/201)** `[P0][DB][Drizzle]` | `app/apps/server/` (`@codeden/server`) | `p4_room_messages(room_id, seq_order)` UNIQUE, `bot_page`, `content_revision`, `bot_stream`, `p4_rooms.archived_at`, `tool_output_blobs`, `prompt_checkpoint`, `chain_pass`, `projection_mark`, `session_event_head`, `temp_blob`/`blob_pin`, `history_purge` 정본 DDL·SQL 마이그레이션 | `(cd app && pnpm --filter @codeden/server typecheck && pnpm --filter @codeden/server test) && sh tools/lint-diff.sh --staged` |
| **Slice A-DB & B · [#202](https://github.com/chonamdoo/agentflow-desk/issues/202)** `[P0][Rust][Server]` | `server-rs/` (`af-desk-db`, `af-desk-server`) | 커서 페이징 조회·HTTP API(`beforeSeq`/`limit=40`·`tool-output` 라우트 순서), 64K/16K 도구 출력 블롭, `bot_stream` SSE 커서, `server.rs:181-214` lock-before-open 교정 | `(cd server-rs && cargo clippy -p af-desk-db -p af-desk-server --all-targets -- -D warnings && cargo test -p af-desk-db -p af-desk-server) && sh tools/lint-diff.sh --staged` |
| **Slice C · [#203](https://github.com/chonamdoo/agentflow-desk/issues/203)** `[P0][Rust][GPUI]` | `experiments/desk-gpui/` (`desk-protocol`, `desk-gpui`) | `RoomMessagesPage`/`BotMessagesPage`/`ToolOutputBlobResponse`, `contentRevision` 병합 가드, 1:1·룸 `gpui::list(ListState)` + `|Δ| <= 1.5px` 프리펜드 앵커, 이중 LRU(`5×200 / 32 MiB`), `"전체 출력 보기"` 온디맨드 조회, 장기 세션 수동 정리 제안 배너 | `(cd experiments/desk-gpui && cargo clippy --workspace --features desk-gpui/test-support --all-targets -- -D warnings && cargo test --workspace --features desk-gpui/test-support) && sh tools/lint-diff.sh --staged` |
| **Slice D · [#205](https://github.com/chonamdoo/agentflow-desk/issues/205)** `[P0][Rust][Server]` | `server-rs/` (`af-redact`, `af-desk-server`) | `af_redact::RedactedText` 뉴타입 + `inspect_text_clean` 승격, DC1-safe 압축(`linked_approval_id`/`linked_run_id` 제외), 1:1 `--resume` 재시드, 룸 `chain_pass` 사전 예약·사후 정산 + 16 KiB 직렬화 바이트 상한 | `(cd server-rs && cargo clippy -p af-redact -p af-desk-server --all-targets -- -D warnings && cargo test -p af-redact -p af-desk-server) && sh tools/lint-diff.sh --staged` |
| **Slice E · [#206](https://github.com/chonamdoo/agentflow-desk/issues/206)** `[P0][Rust][Server]` | `server-rs/` (`af-desk-db`, `af-desk-server`) | `create_sqlite_online_snapshot` 재사용 실제 `VACUUM INTO` 백업, `StorageGate`, `disk_guard.rs`(2 GiB), `Normal` 전용 유지보수(`estop=1` 증거 보존), `events` 50행 프루닝(7일+전역 10k행)·`history_purge`·TTL GC, 스테이징 `auto_vacuum=INCREMENTAL` | `(cd server-rs && cargo clippy -p af-desk-db -p af-desk-server --all-targets -- -D warnings && cargo test -p af-desk-db -p af-desk-server) && sh tools/lint-diff.sh --staged` |
| **Slice F-Web · [#204](https://github.com/chonamdoo/agentflow-desk/issues/204)** `[P1][Web]` | `app/apps/web/` (`@codeden/web`) | Web `beforeSeq`/`nextBeforeSeq`/`hasMore`/`contentRevision` 커서 페이징, `"전체 출력 보기"` 온디맨드 도구 출력, 아카이브 목록 7일·100개 초기 상한 + `더 보기` | `(cd app && pnpm --filter @codeden/web test && pnpm --filter @codeden/web typecheck) && sh tools/lint-diff.sh --staged` |
| **Slice F-iOS · [#207](https://github.com/chonamdoo/agentflow-desk/issues/207)** `[P1][iOS]` | `mobile/ios/` (`AgentFlowKit`) | iOS `AgentFlowKit` 커서 페이징(`beforeSeq`/`nextBeforeSeq`/`contentRevision`), `"전체 출력 보기"` 온디맨드 도구 출력, 아카이브 7일·100개 상한 + `더 보기` | `(cd mobile/ios/Packages/AgentFlowKit && swift test) && sh tools/lint-diff.sh --staged` |
| **Slice F-Android · [#208](https://github.com/chonamdoo/agentflow-desk/issues/208)** `[P1][Android]` | `mobile/android/` | Android `core:model`·`core:network`·`data`·`domain`·`app` 커서 페이징(`beforeSeq`/`nextBeforeSeq`/`contentRevision`), `"전체 출력 보기"` 온디맨드 도구 출력, 아카이브 7일·100개 상한 + `더 보기` | `(cd mobile/android && ./gradlew testDebugUnitTest :domain:test :core:model:test :core:agui:test) && sh tools/lint-diff.sh --staged` |
