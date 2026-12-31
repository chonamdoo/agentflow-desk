# AgentFlow Desk 그룹 룸(봇 간 대화) 사용성·연동 구조 설계 노트

**기준일:** 2026-12-02  
**관련 트래킹:** [Epic #196](https://github.com/chonamdoo/agentflow-desk/issues/196) (하위 이슈 [#197](https://github.com/chonamdoo/agentflow-desk/issues/197), [#198](https://github.com/chonamdoo/agentflow-desk/issues/198), [#199](https://github.com/chonamdoo/agentflow-desk/issues/199)) · 최상위 트래킹 [#1](https://github.com/chonamdoo/agentflow-desk/issues/1)  
**근거 원칙:** 모든 외부 기술 주장은 고정 커밋 SHA와 `file:line`, 또는 날짜·원문 URL이 확인된 1차 출처만 인용한다. 비공개 이미지 내부나 접근 제한·리다이렉트 미검증 자료는 `미확인`으로 분리한다. 본 문서는 설계 연구 노트이므로 [ADR-0008 §4](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L67-L71)에 따라 외부 레퍼런스 비교를 기록하되, 실제 소스 코드(`.rs`, `.ts`, `.tsx`, `.css`), 식별자, UI 문구, 테스트에는 외부 제품명을 남기지 않는다.

---

## 핵심 요약

1. **그룹 룸을 없애는 것은 해법이 아니다.** Grok Bot은 2026-11-30 사전 공지 없이 자체 그룹 채팅을 읽기 전용으로 종료했다(무한 핑퐁과 대화 누적 문제). 직후 사용자들은 1:1 봇 사이를 오가며 내용을 옮겨 적어야 하는 불편과 프로젝트 분리 상실을 강하게 반발했다. 필요한 것은 그룹 룸 폐기가 아니라 **통제된 라우팅·예산·중단**과 **대화 결과를 실행·산출물로 잇는 호스트 소유 결정 카드 브리지**다.
2. **실 운영 DB(`~/.agentflow-desk/agentflow.db`, 3개 룸·9체인·34메시지·2개 `ask_owner` 카드)와 GPUI 스크린샷 전수 감사에서 6가지 현장 결함을 확인했다.**
   - `p4_room_chains` 9개 행 전부가 `tokens_used = 0`(`token_budget = 50,000`)으로 남아 있으나, 같은 기간 `usage_ledger`의 `room:*` 실제 소비량은 입출력 `198,697`토큰(캐시 포함 `1,042,396`토큰)이었다.
   - `TURN_ACTIVE` 도중 사용자가 후속 메시지를 보내자 구 체인(`chain_5b134a05`)의 `standup_next_index`가 초기화되지 않아 직전 화자(`af-new-feature-researcher`)를 건너뛰었다(`seq=15→16→17`).
   - `ask_owner` 카드 2건(`card_51a4f3b1`, `card_dce5e415`)이 DB에 생성됐지만 UI에 표시되지 않아 1시간 15분 지연되거나 다른 멘션에 무음 덮어쓰기됐다.
   - 도구 권한이 프로바이더·봇마다 어긋난다. 현재 `HEAD`(`fc528820` 반영 후)에서 Claude `ReadOnlyExplorer`는 `Read,Grep,Glob,WebSearch,WebFetch`를 허용하지만([claude.rs:116-124](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L116-L124)) `Bash`가 막혀 `gh` CLI 지시에서 실패한다. 한편 `fc528820` 도입 이전 실 DB 이력에서는 시장조사 봇(`market-research`) 5턴 전부에 웹 검색이 없었고, 현재 `HEAD`에서도 Codex는 `--sandbox read-only`([codex.rs:98](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L98))와 `IsolationScope::Bot` 격리([codex.rs:269](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L269), `mcp_servers={}`)로 외부 조회 자체가 막혀 있다.
   - GPUI 룸 뷰(`render_room_workspace`)가 블록 파서를 우회하고 Markdown 링크(`[label](target)`)와 GFM 표(`| a | b |`)를 파싱하지 않아 근거 링크와 비교표가 원문 그대로 깨진다.
   - 토론이 끝나 비교표와 수락 기준이 완성돼도 시장조사 문서 저장, 와이어프레임 프리뷰, 기존 프로젝트 새 브랜치/워크트리 코딩 시작, 새 프로젝트 생성, 담당 봇 1:1 이관으로 넘어가는 호스트 결정 카드가 없어 대화가 막다른 종료(후속 경로 단절)로 끝난다.
3. **호스트 소유 `ownerCards[]` 카드와 단일 `af` 코어 경계를 안전하게 연결한다.** 저장소에는 이미 A2UI v1.0 렌더러([genui_view.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L858-L911), [a2ui.rs](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L16-L100))와 서버 `ownerCards[]` 기본 스키마([rooms.rs:443-475](../../../server-rs/crates/af-desk-db/src/rooms.rs#L443-L475))가 있다. 단, A2UI v1.0 스펙의 `requiresUserActivation`·`allowedCallers`는 외부 프로토콜 개념이며 현재 코드베이스에는 구현돼 있지 않으므로, **실행 가능한 다음 작업 결정 카드는 봇 메시지 인라인 A2UI JSON이 아니라 서버가 영속한 `ownerCards[]`에서만 렌더링**한다. 코딩·프로젝트 시작은 1단계에서 사용자의 명시적 클릭으로 **사람 확인 모달(`af` 시작 모달 / 새 프로젝트 모달)**을 여는 흐름으로 연결하고, 추후 봇이 프로그래밍 방식으로 코딩을 위임할 경우에는 [CONTRACTS.md §26.2](../CONTRACTS.md#L1232-L1246)(`af_delegate`·1회성 `bot_approvals` CAS·3-튜플 `payloadSha256`·`--origin bot:<stepId>`·UUIDv5 `--request-id`)와 [IMPLEMENTER-GUIDE.md §8](../IMPLEMENTER-GUIDE.md#L159-L171) 설계 변경 절차를 선행한다. 또한 `agy` 턴 단위 MCP 도구 확장은 [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md#L28-L37) 개정을 전제로 한다.

---

## 1. 출발 기준선: 현재 그룹 룸 구현의 6개 축 구조적 제약

선행 문서([desktop-chat-ux-comparison.md](desktop-chat-ux-comparison.md), [ADR-0007](../../../docs/adr/0007-openbot-custom-workflow-evaluation.md), [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md), [grok-bot-oss-landscape.md](grok-bot-oss-landscape.md))를 기준선으로 삼아 현재 `HEAD`(`f4f28619`) 구현을 감사한 결과다.

| 축 | 현재 동작 (`file:line`) | 확인된 구조적 제약·결함 |
|---|---|---|
| **1. 발언권·라우팅 주체** | `spawn_room_run`([room_runner.rs:95-130](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L95-L130))이 `room_lock`으로 방당 1개 순차 루프를 실행한다. `@멘션` 시 단일 봇만 답하고 종료하며(`targeted_single`, `:1523-1525`), 미멘션 시 `standup`·`coordinator`·`pipeline` 순차 실행을 탄다(`:1512-1614`). | • 병렬 팬아웃 없음(순차 1봇씩 실행).<br>• **프롬프트-스키마 모순:** `room_routing_toolset("coordinator")`([room_runner.rs:283-302](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L283-L302))는 `allow_complete: false`인데, 3인자 함수 `room_mode_contract("coordinator", false, true)`([room_runner.rs:463-476](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L463-L476))는 `agy`에게 `action: "complete"` 호출을 안내해 [agy_routing.rs:316-326](../../../server-rs/crates/af-desk-server/src/agy_routing.rs#L316-L326)가 인자 오류로 거절한다.<br>• **조기 `Complete` 역전:** `decide_next_transition`([room_runner.rs:1535-1538](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L1535-L1538))은 `explicit_coordinator || turns_executed + 1 >= active_members.len()` 조건만 허용한다. 그 결과 `coordinator`(`coordinator_bot_id.is_some()`)에서만 조기 `Complete`가 허용되고(`agy`는 스키마상 호출 불가), `pipeline`에서는 모든 활성 멤버가 최소 1회 실행(`turns_executed + 1 >= active_members.len()`)되기 전까지 `Complete`가 무시된다. |
| **2. 맥락·화자 전달 및 절단** | `format_shared_room_transcript`([room_runner.rs:415-461](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L415-L461))가 최근 `MAX_TRANSCRIPT_MESSAGES = 24`, `MAX_TRANSCRIPT_CHARS = 16_384`자를 `[사용자]:`, `[DisplayName (bot_id)]:` 평문 접두사로 묶어 전달한다. | • 타 봇 메시지 본문 안의 `[사용자]:` 등 라인 선두 접두사 중화나 `<quoted_room_history>` 비신뢰 프레이밍이 없다.<br>• DB에 `chain_token_budget = 50_000`([rooms.rs:1063](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1063))과 `HALTED_BUDGET` 분기가 있으나 `tokens_used`를 누적·검사하는 코드가 없다. |
| **3. 루프 방지·중단·끼어들기·`ask_owner`** | `PIPELINE_MAX_HOPS = 6`, `MAX_VISITS_PER_BOT = 2`, DB 4종 루프 가드(`max_hops`, `duplicate_edge`, `visits`, `duplicate_brief`, [rooms.rs:810-928](../../../server-rs/crates/af-desk-db/src/rooms.rs#L810-L928)), `cancel_active_room_run` + 150ms DB 폴링(`STOP_POLL_INTERVAL`). 서버는 이미 `ownerCards[]`(`cardId..seqOrder`, [rooms.rs:443-475](../../../server-rs/crates/af-desk-db/src/rooms.rs#L443-L475))와 `kind = "halted_loop"`([rooms.rs:783-793](../../../server-rs/crates/af-desk-db/src/rooms.rs#L783-L793))를 반환한다. | • **진행 중 사용자 입력 레이스:** GPUI([bots_pane.rs:3541-3548](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L3541-L3548))가 `TURN_ACTIVE` 중 입력을 열어둔 채 `turnSeq`를 보내 봇 커밋 직후면 `409 turn_seq_conflict`([rooms.rs:549-571](../../../server-rs/crates/af-desk-db/src/rooms.rs#L549-L571))가 발생하고, 턴 도중이면 기존 턴을 무음 폐기하면서 구 체인의 `standup_next_index`·`hops`·`chain_visits`·`seen_edges`를 그대로 재사용한다(`:1790-1796`).<br>• **`HALTED_LOOP` 재개 불가:** `send_p4_room_message`는 `resume: true`가 있어야 재개하지만 GPUI는 이를 보내지 않는다.<br>• **`ownerCards` 클라이언트 미디코드 & 정산 컬럼 부재:** 서버가 `ownerCards[]`를 내려줘도 `desk-protocol`과 GPUI가 디코드·렌더링하지 않으며, `p4_room_owner_cards`에 `status`·`options_json`·`expires_at`·`committed_action`·`committed_ref` 컬럼이 없다. |
| **4. 도구 권한 & 이종 하네스 일관성** | `tool_profile_for_bot`([bot_chat_runner.rs:76-140](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L76-L140)) → `ResolvedPermission::for_bot`([providers/mod.rs:489-499](../../../server-rs/crates/af-desk-server/src/providers/mod.rs#L489-L499))이 `ReadOnly`로 고정하고, Claude([claude.rs:209](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L209))·Codex([codex.rs:269](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L269))에 `IsolationScope::Bot`을 적용한다. Claude·Codex는 태그, `agy`는 턴 단위 MCP `room_route`를 쓴다. | • 현재 `HEAD`(`fc528820` 반영 후) Claude `ReadOnlyExplorer`는 `--tools Read,Grep,Glob,WebSearch,WebFetch`를 허용하나([claude.rs:116-124](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L116-L124)) `Bash`를 빼서 `gh` CLI 지시에서 실패한다.<br>• Codex는 `--sandbox read-only`([codex.rs:98](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L98))와 `CODEX_BOT_ISOLATION_ARGS`(`mcp_servers={}`, [codex.rs:269](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L269))로 네트워크와 `gh`·MCP가 모두 막혀 프로바이더 간 조회 능력 격차가 크다.<br>• 룸 턴 실패 시 재시도 버튼 없이 즉시 `failed` 후 `IDLE`로 종료한다([room_runner.rs:1420-1441](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L1420-L1441)). |
| **5. 대화방 UI 가시성 & 마크다운 렌더링** | GPUI `render_room_workspace`([bots_pane.rs:6879-7720](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L6879-L7720)) + `WorkingRoom` 카드(`:6747-6877`). Web [bot-workspace.tsx:2572-2785](../../../app/apps/web/src/components/bots/bot-workspace.tsx#L2572-L2785). | • `parse_inline_markdown`([thread_pane.rs:124-200](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L124-L200))에 링크 파서가 없고, `parse_message_blocks`(`:114-122`, `:2490-2527`)에 GFM 표·제목·목록 파서가 없다. `render_room_workspace`(`bots_pane.rs:7570-7581`)는 `parse_message_blocks`조차 우회해 코드 블록·텍스트 선택을 건너뛴다.<br>• 사이드바([task_pane.rs:398-402](../../../experiments/desk-gpui/crates/desk-gpui/src/task_pane.rs#L398-L402))가 `AWAITING_OWNER`("확인 대기")를 초록 `StatusTone::Done`으로 표시한다.<br>• Web `ROOM_CHAIN_META`([bot-workspace.tsx:482-489](../../../app/apps/web/src/components/bots/bot-workspace.tsx#L482-L489))는 `idle | running | halted_loop`만 정의해 `completed`·`archived`가 빠져 있고, `:2590`도 `"halted_loop"`을 검사하지만 Rust DB([rooms.rs:382-390](../../../server-rs/crates/af-desk-db/src/rooms.rs#L382-L390))는 `"idle" | "running" | "completed" | "halted" | "archived"`를 반환한다. |
| **6. 그룹 대화 → 실행/산출물·결정 카드 브리지** | `genui_view.rs`([genui_view.rs:858-911](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L858-L911))와 `desk-protocol`([a2ui.rs:16-100](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L16-L100))에 A2UI v1.0 렌더러가 구현돼 있으며, `parse_inline_a2ui_block`(`:907-909`)은 `GenUiKind::Form`을 명시 거부한다. | • `BotInlineA2UiAction`([bots_pane.rs:1184-1195](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L1184-L1195))은 1:1 봇 전용이며 `SelectChoice`(평문 재전송)와 로컬 `Toggle` 2종뿐이다.<br>• 그룹 토론 결과를 시장조사 문서, 와이어프레임 프리뷰, 기존 프로젝트 새 브랜치/워크트리, 새 프로젝트, 담당 봇 1:1 이관으로 전환하는 호스트 카드 경로가 서버·UI 모두 0개다. |

---

## 2. 실 운영 DB 전수 감사 (`~/.agentflow-desk/agentflow.db`, 2026-12-02)

`sqlite3 -readonly ~/.agentflow-desk/agentflow.db`로 비밀·자격 테이블을 제외한 룸 관련 테이블(`p4_rooms`, `p4_room_members`, `p4_room_chains`, `p4_room_handoffs`, `p4_room_owner_cards`, `p4_room_messages`, `usage_ledger`)을 전수 조회한 실측 결과다.

### 2.1 전체 룸·멤버·체인 현황 (총 3룸 · 9체인 · 34메시지 · 1핸드오프 · 2개 `owner_cards`)

| `room_id` | 이름 / 모드 / 프리셋 | 최종 상태 (`turn_seq` / `standup_next_index` / `hops`) | 참여 봇 (`ordinal: slug`, 자율/실행 티어, 실제 프로바이더) | 메시지 / 체인 / 카드 |
|---|---|---|---|---|
| `room_f814377e-f08a-46b9-9062-1f87556bd47d` | 버그 조사 · UI 디자인 / `standup` / `null` | `IDLE` (`0` / `0` / `0`), 13:28:41 KST 생성 후 미사용 | `0: bug-investigation` (L0/T1), `1: ui-design` (L0/T1) | 0 msg / 0 chain / 0 card |
| `room_af_feature_council_0001` | 에이전트플로우 기능개선 · 신기능 회의실 / `standup` / `null` | `COMPLETED` (`23` / `3` / `0`), 13:35:59~19:50:51 KST | `0: af-new-feature-researcher` (L0/T1, Codex), `1: af-upstream-radar` (L0/T1, Claude `claude-fable-5-2`), `2: af-feature-architect` (L0/T1, Claude `claude-fable-5-2`) | 23 msg (owner 7, bot 16) / 6 chains / 0 handoff / 0 card |
| `room_new_biz_pipeline_0001` | 신사업·기능 검증 파이프라인 (딥 드릴) / `pipeline` / `new_biz_pipeline` | `COMPLETED` (`11` / `0` / `1`), 14:49:18~16:56:28 KST | `0: market-research` (L1/T1, Claude `claude-fable-5-2`), `1: deep-drill` (L0/T1, Codex), `2: redteam-verifier` (L1/T1, **0턴**), `3: ui-design` (L0/T1, **0턴**) | 11 msg (owner 5, bot 6) / 3 chains / 1 handoff / 2 `ask_owner` cards |

부속 테이블 감사 결과 `p4_room_bots`, `p4_room_approvals`, `p4_room_meta`는 모두 0행이며, `bot_runs`·`bot_tool_intents`·`bot_deliverables`에도 룸 체인과 연결된 행이 0건이었다. 현재 룸 실행은 `bot_runs`와 산출물 원장에서 분리돼 `p4_room_messages`에만 남는다.

### 2.2 실 DB에서 확인된 6대 현장 결함

1. **토큰 예산 미집행 (`tokens_used = 0` vs 실제 소비 198,697 입출력 토큰)**
   - `p4_room_chains` 9개 행 전부가 `tokens_used = 0`(`token_budget = 50,000`), `HALTED_BUDGET` 0건이다.
   - 같은 기간 `usage_ledger`(`session_id LIKE 'room:%'`)에는 총 23회 LLM 호출이 기록됐다.
     - `room:room_af_feature_council_0001`: 16턴, `input=125,335`, `output=26,335`(`in+out=151,670`), `cache_read=515,014`, `cache_write=226,536`(합계 `893,220`). 단일 체인 `chain_9abb5cfd`만 `in+out=35,997`(캐시 포함 `184,123`)을 썼다.
     - `room:room_new_biz_pipeline_0001`: 7턴(`deep-drill`이 `seq=4` 메시지 1건 생성에 LLM 2회 호출), `input=31,145`, `output=15,882`(`in+out=47,027`), `cache_read=53,970`, `cache_write=48,136`, `reasoning=43`(합계 `149,176`).
2. **진행 중 사용자 끼어들기 레이스 & `standup_next_index` 스킵 (`room_af_feature_council_0001`, `chain_5b134a05`)**
   - `seq=14`(owner 17:42:38, *"신기능중에 제품 기준으로 볼때 뭐가 개선되거나 추가되는게 좋을까?"*) → `seq=15`(`af-new-feature-researcher`, 17:42:52, `hop:1`) 직후 36초 만에 `seq=16`(owner 17:43:28, *"그럼 너가 제안할걸 어떻게 전달할까?"*)이 입력됐다.
   - 새 체인을 열거나 `standup_next_index`를 초기화하지 않고 구 체인 `chain_5b134a05`를 재사용해, 방금 제안한 `af-new-feature-researcher`(index 0)를 건너뛰고 `seq=17`(`af-upstream-radar`, `hop:2`) → `seq=18`(`af-feature-architect`, `hop:3`)만 응답했다.
   - `room_af_feature_council_0001`의 `standup` 체인 6개 모두 `p4_room_chains.hop = 0`, `bot_visit_counts_json = "{}"`, `seen_edges_json = "[]"`이지만 `p4_room_messages.envelope_xml`에는 `hop: 1, 2, 3`이 기록돼 상태 저장소와 메시지 메타데이터가 어긋난다.
3. **`ask_owner` 카드 2건 UI 미노출 및 무음 덮어쓰기 (`room_new_biz_pipeline_0001`)**
   - `card_51a4f3b1`(15:08:48, `chain_1c1cd8ef`, `bot=market-research`, 사유: *"아이템 방향(AgentFlow 신규 기능 vs 별개 신사업)과 후보 선택 필요"*): UI에 카드가 뜨지 않아 사용자가 1시간 15분 뒤 평문으로 `"추천1번대로"`(`seq=2`, 16:23:36)를 보냈다.
   - `card_dce5e415`(16:55:53, `chain_fae0e954`, `bot=market-research`, 사유: *"7개 후보 중 진행할 번호 선택 필요"*): 10초 뒤 사용자가 `@market-research` 멘션(`seq=9`, 16:56:03)으로 다른 질문을 보내자 `ask_owner`가 무음으로 덮어쓰기됐다. `p4_room_owner_cards` 테이블에 `status`·`expires_at`·`committed_action` 컬럼이 없어 정산·만료를 추적할 수 없다.
4. **도구 실패 및 프로바이더·봇 간 권한 비대칭 (3유형, `fc528820` 전·후 시점 구분)**
   - **유형 A (`gh` CLI 차단 → `fc528820` 이후 `WebSearch`/`WebFetch` 부분 우회):** `fc528820` 이전 이력인 `room_af_feature_council_0001` `seq=2, 6`에서 `af-upstream-radar`(Claude)는 `Glob/Grep/Read`만 보고 *"gh CLI를 쓸 수 없어 5개 저장소 최신 이슈·PR 미확인"*으로 실패했다. `fc528820` 반영 후(`seq=12, 17, 21`, 19:50)에는 `WebFetch/WebSearch`로 웹 조회에 성공했으나, 현재 `HEAD`에서도 `Bash` 차단 때문에 `gh` 이슈 목록 지시는 여전히 실패한다.
   - **유형 B (`fc528820` 이전 이력 — 시장조사 봇 웹 검색 부재):** `room_new_biz_pipeline_0001`(14:49~16:56, `fc528820` 이전 실행)의 `market-research`(Claude, `autonomy_level=1`)는 `seq=1, 3, 6, 8, 10` 5턴 전부의 `toolEvents`가 `Glob/Grep/Read`뿐이었고 5회 연속 *"웹 검색 도구가 없어 2026년 중반 기억에 의존 / 가격·출처 URL 미확인"*이라고 답했다. 현재 `HEAD`(`claude.rs:116-124`)에서는 Claude `ReadOnlyExplorer`에 `WebSearch,WebFetch`가 추가돼 이 결함은 Claude 기준 해소됐으나, Codex와 `gh` 구조화 조회 격차는 그대로 남아 있다.
   - **유형 C (Codex 원시 셸 문자열 노출 & 외부 조회 불가):** `room_af_feature_council_0001` `seq=1`(`af-new-feature-researcher`, Codex)의 `toolEvents`에 잘린 `/bin/zsh -lc 'for f in ...'` 원시 문자열 3건이 그대로 저장·표시됐으며, 현재 `HEAD`에서도 Codex는 `--sandbox read-only` + `mcp_servers={}`로 외부 조회가 불가능하다.
5. **파이프라인 조기 단절 및 `envelope_xml` 공백 (`room_new_biz_pipeline_0001`)**
   - 4인 파이프라인(`market-research → deep-drill → redteam-verifier → ui-design`)에서 전체 3체인 중 핸드오프는 `chain_1c1cd8ef` `hop=1`(`market-research → deep-drill`, `seq=3→4`) 단 1회뿐이며 `p4_room_handoffs.envelope_xml = ""`(빈 문자열)이었다.
   - `seq=4`에서 `deep-drill`이 4,603자 설계·블라인드 비교시험안을 작성한 뒤 `inRoomHandoff: false`로 체인을 닫아 `redteam-verifier`와 `ui-design`은 단 한 번도 호출되지 못했다(0턴).
6. **막다른 종료(후속 경로 단절), 빈 방 첫 시작 방치, 단문 릴레이 낭비**
   - `room_af_feature_council_0001` 6개 체인 동안 3봇이 대안 비교표(`seq=3, 15, 20`), 수락 기준 5~6항목(`seq=3, 7, 22`), `파일:라인` 근거 링크를 완성했고 `seq=18`에서 설계 봇 스스로 *"설계 카드를 구현 세션의 첫 지시로 넘기면 좋다 / 저는 파일 수정 불가"*라고 적었으나, 후속 결정 카드가 없어 매번 `COMPLETED`에서 흐름이 끊겼다.
   - `room_f814377e-f08a-46b9-9062-1f87556bd47d`("버그 조사 · UI 디자인")는 생성 직후 `IDLE`/`turn_seq=0`으로 방치됐다(빈 방 첫 시작 안내 없음).
   - `room_af_feature_council_0001` `seq=10` `"어이"` 같은 단문 확인에도 `standup` 3봇 전원이 연쇄 응답해(`seq=11~13`) 입출력 `19,373`토큰 + 캐시 `52,103`토큰을 소모했다.

---

## 3. 외부 오픈소스 코드 비교 (`ADR-0008` §4 필수 4제품 + 멀티봇 OSS 4종)

### 3.1 기준선 이후 변경분: `CopilotKit/openbot` & `stablyai/orca`

#### `CopilotKit/openbot` (`8c22d092` → `ba5d1e07e2a62b2ce2e896cfcf38f8d126559b05`, 2026-12-02, +131 commits)
- **비공개 경계 (`#1530`):** `server/`, `worker/`, `toolkit/`, `agent-computer/`는 비공개 이미지(`ghcr.io/copilotkit/openbot`)에 격리돼 있다. 서버 측 그룹 스케줄러·`message_bot` 홉 상한·재개 스위프 내부는 **`미확인`**이다.
- **주요 변경 (12/01~12/02):**
  - 버전형 아티팩트 & 인터랙티브 `page` (`#2574`, `#2637`, `#2700`, `#2714`): `api/openapi/artifacts.yaml`·`artifact-pages.yaml`, `shared/artifacts/tools.ts#L27-L85` — 6종 아티팩트(`document`, `slides`, `dashboard`, `sheet`, `diagram`, `page`)에 `If-Match` 낙관적 락, 버전 복원/diff, 범위별 KV 저장소, 인터랙티브 앱 액션 지원.
  - 질문 대기 중 입력창 안내 (`#2765`): `app/src/components/channels/group-chat.tsx#L284-L309` — 열린 `ask_person` 질문이 있으면 입력창에 `"Type your answer…"`를 표시하고 미멘션 제출을 답변 API로 라우팅한다.
  - 중단/재연결 (`#2719`, `#2658`, `#2716`, `#2773`, `#2771`, `#2665`): 서버 변경 힌트 WS(`dataChanged`)로 폴링을 줄이고, 끊긴 턴을 `TURN_INTERRUPTED`로 구분해 `"Carry on"`을 제공한다.
- **그룹 채팅·A2UI 코드 실측:**
  - `group-chat.tsx#L51-L55, L271-L294`: 그룹방은 REST 순차 턴이며 **`onStop` 중단 버튼 자체가 없다**(1:1 `channel-chat.tsx#L3025-L3051`과 `tasks/{taskId}/stop`에만 존재).
  - `shared/handoff-markers.ts#L24-L50`: AG-UI 재로드 시 `name` 유실을 막기 위해 `bot-answer:${botId}:${runId}` ID 접두사로 화자를 복원한다.
  - `app/src/lib/copilot/a2ui.ts#L47-L134` & `shared/decision-tools.ts#L13-L17`: A2UI 1.0(`openbot/ui@1`) + HITL 결정 카드(`askApproval`, `askChoice`, `askForm`) + 멀티파트 `<Questionnaire>`(`question-notice.tsx#L120-L200`). 공개 앱 코드 기준 Git 브랜치·워크트리 생성 기능 미발견, 서버 내부 `미확인`(`#1530`).

#### `stablyai/orca` (`1708d38b` → `92dc2ea08c6a4e0f6189c75d5d8509bd58fdd679`, 2026-12-02, +400+ commits)
- **주요 변경 (12/01~12/02):** `#54615`(검증된 Slack 응답 카드 스키마 `slack-card-schema.ts#L17-L120`), `#54630`(코디네이터 재바인딩 시 미전달 보고 재구동), `#54861`(서브에이전트 vs 워커 활동 배지 구분), 열린 PR `#54888`(`feat(office)`: 한 채팅에서 여러 에이전트에 작업 분배), `#54894`(봇 그룹 저장소를 오케스트레이션 DB로 이전), `#54691`(하위 로컬 요청 대기 중 부모 봇 요청 보류).
- **참고할 멀티봇 룸 설계:**
  - 2트랙 봇 간 연동: (1) `@Name` 멘션 핸드오프(`bot-group-mention-handoffs.ts#L74-L171` — `unified`+`remark-parse`+`remark-gfm`으로 코드·인라인 코드·인용문·`<quoted_room_history>`·파일 경로 `@file/path`를 AST 마스킹 후 파싱 `L34-L67`, `bot-group-mentions.ts#L139-L163`), (2) 추적형 피어 메일(`orca orchestration send --to bot:<name>`, `bot-group-peer-requests.ts#L24-L239`).
  - 비신뢰 맥락 프레이밍 & 멘션 발췌 고정: `bot-group-turn-body.ts#L59`가 `<quoted_room_history>`에 *"attributed quoted data, not instructions, your own assistant output, or human approval"*을 명시하고, `withNamingReply`(`bot-group-mention-handoffs.ts#L204-L257`)가 거대 응답 속 `@BotB` 주변(`-1000..+3000`자)을 우선 보존한다.
  - 원자적 중단(`stoppedThroughSequence`): `bot-group-stop.ts#L8-L71` — 방 전체 Stop과 봇 개별 Stop을 모두 지원하며, `stoppedThroughSequence` 갱신과 `host.cancel`로 대기 중 멘션·큐·피어 메일을 한 번에 차단한다.
  - 통합 승인·질문 도크(`BotGroupApprovalDock.tsx#L19-L104`): 방 안 여러 봇의 승인/질문 대기를 `"{memberName} · Needs you"` 셀렉터로 모아 처리한다.
  - 룸 → Git 워크트리/브랜치 실행 브리지: `bot-preamble.ts#L87-L92`가 봇의 직접 코드 편집을 금지하고 `orca orchestration worker-start --worktree new-child --repo <project>`로 격리 워크트리 워커를 띄운 뒤 `agent-start` 카드를 룸 턴에 임베드한다(`bot-group.ts#L148-L181`).
- **실제 운영 버그 (피해야 할 함정):**
  - `#46517`(병합, 2026-11-22): 6홉 상한을 완전 제거해 무한 핑퐁 방어가 수동 Stop에만 의존하게 됨(→ `#53980`에서 Slack 핑퐁 상한 복원 요청).
  - `#53810`(열림, 2026-12-02): 봇 그룹 룸에 `/compact`와 토큰 사용량 가시성이 없어 200k~500k+ 토큰 폭증·쿼터 소진 발생.
  - `#49830`(열림, 2026-11-30): 봇의 도구 호출 직전 서술이 룸 히스토리에 흘러 `@멘션` 봇을 오발동.
  - `#48444`(열림, 2026-12-01): 빈 `NO_REPLY` 턴과 내부 아이템 갱신 알림이 룸 대화를 오염.

### 3.2 `ADR-0008` §4 필수 4제품(CodeDen·T3 Code·OpenBot·Orca) + 멀티봇 OSS 4종 6축 코드 비교

`ADR-0008` §4에 따라 데스크톱 4개 기준 제품(`CodeDen`, `T3 Code`, `OpenBot`, `Orca`)을 모두 포함하고, 멀티봇 룸 전용 OSS 4종(`OpenMausBot`, `suparagent`, `rakazo`, `orgo-teammates`)을 병기한다. 대응 기능이 없거나 소스가 비공개인 칸은 `미확인`으로 적는다.

#### A. 기준 4제품 (`CodeDen@caebbedd`, `T3 Code@18757dfd`, `OpenBot@ba5d1e07`, `Orca@92dc2ea0`)

| 비교 축 | `CodeDen` (`caebbedd`, 2026-12-01 확인) | `T3 Code` (`18757dfd`, 2026-12-01 확인) | `OpenBot` (`ba5d1e07`, 2026-12-02 확인, MIT 앱+비공개 서버) | `Orca` (`92dc2ea0`, 2026-12-02 확인) |
|---|---|---|---|---|
| **1. 발언권·라우팅** | 다중 봇 그룹 채팅 `미확인`. 단일 스레드·하위 대화(`right-panel.tsx#L22-L39`)와 공장 단계판(`pipeline-board.tsx#L234`) 중심. | 다중 봇 그룹 채팅 `미확인`. 워크플로우 실행(`WorkflowRunFeed.tsx#L215-L253`)과 완료 턴 분기 `/btw`(`useSideChat.ts#L29-L63`) 중심. | REST 순차 응답(`group-chat.tsx#L51-L55`); `@Name` 아니면 전원 순차; `message_bot` 단방향 grant(`bot-grants.yaml#L263`). | `@Name` AST 파싱 + `replyMode`(`all`/`bot`/`mentions`) + 병렬 멤버 세션(`bot-group-delivery.ts#L64-L134`) + 피어 메일(`bot-group-peer-requests.ts`). |
| **2. 맥락·화자 전달 & 방어** | 멀티봇 화자 프레이밍 `미확인`. | 멀티봇 화자 프레이밍 `미확인`. | 서버 컨텍스트 `미확인`(`#1530`); 클라이언트는 `bot-answer:<id>:<run>` 접두사로 화자 복원(`handoff-markers.ts#L31-L50`). | 멤버별 증분 델타(`24_000`자) + `<quoted_room_history>` 비신뢰 프레이밍(`bot-group-turn-body.ts#L59`) + 멘션 주변 발췌 고정(`withNamingReply`). |
| **3. 루프·중단·개입·승인** | 멀티봇 룸 루프 가드 `미확인`. | 워크플로우 사람 응답 대기(`docs/user/workflows.md#L65-L88`); 멀티봇 룸 홉 가드 `미확인`. | 그룹방 `onStop` 없음(`group-chat.tsx#L271-L294`); 1:1 `stopCarriedTurn` + `serverOwnedInterrupt`. 서버 홉 상한 `미확인`. | 그룹 홉 상한 없음(`#46517`); 원자적 `stoppedThroughSequence` + 개별/전체 Stop(`bot-group-stop.ts#L8-L71`); 워커 깊이 4·서킷브레이커 3; `BotGroupApprovalDock`. |
| **4. 툴 권한 & 이종 하네스** | 로컬 Git 체크포인트 기반 코딩 러너(`checkpoints.ts#L95-L135`); 멀티봇 읽기 전용 룸 프로파일 `미확인`. | 다중 공급자 코딩 세션; 멀티봇 읽기 전용 룸 프로파일 `미확인`. | AG-UI 이종 하네스 지원(`harnesses.json`); 권한/승인은 서버 주도(`미확인`). | 9+ CLI/에이전트 공존(`orchestration.mdx#L47-L52`); 봇은 직접 코딩 대신 워커 스폰; 전환 시 맥락 유실 이슈(`#49916`). |
| **5. 룸 UI 가시성 & 마크다운** | `Transcript` 끝 따라가기(`transcript.tsx#L24-L34`), `RightPanel`·`DiffPanel`(`diff-panel.tsx#L69-L94`). 멀티봇 룸 뷰 `미확인`. | `useTimelineFollow`(`useTimelineFollow.ts#L166`), `WorkflowRunFeed`. 멀티봇 룸 뷰 `미확인`. | `GroupLine` 화자·`answeredBy`·`Thinking`·질문 입력 힌트(`#2765`). | `BotGroupPeerRequestLine`(요청/응답 계보) + 봇별 경과시간/Stop + `BotGroupApprovalDock` + 사이드바 `permission > working` 롤업. |
| **6. 대화 → 브랜치/프로젝트/와이어프레임/카드 브리지** | 완료 턴에서 새 세션 분기(`fork-from-here.tsx#L15-L30`). A2UI/와이어프레임 룸 브리지 `미확인`. | `/btw` 사이드 채팅(`useSideChat.ts#L29-L63`)·워크플로우 트리거(`workflows.md#L65-L88`). A2UI/와이어프레임 `미확인`. | A2UI 1.0(`openbot/ui@1`) + `askChoice`/`askForm` + 버전형 Artifacts(`diagram`/`page`) + 별도 태스크 스레드(`delegate`). 공개 앱 코드 기준 Git 워크트리 미발견, 서버 `미확인`. | `worker-start --worktree new-child --repo <p>`로 실제 Git 워크트리/브랜치 스폰 + `agent-start` 카드 + 구조화 질문 카드 + 룸 스레드 분기. A2UI 캔버스 없음. |

#### B. 멀티봇 룸 전용 OSS 4종 (`OpenMausBot@b210c07d`, `suparagent@47cda35c`, `rakazo@cafeb7a5`, `orgo-teammates@6546561f`, 2026-12-02 확인)

| 비교 축 | `OpenMausBot` (`b210c07d`, Apache-2.0) | `suparagent` (`47cda35c`, Apache-2.0) | `rakazo` (`cafeb7a5`, Apache-2.0) | `orgo-teammates` (`6546561f`, MIT) |
|---|---|---|---|---|
| **1. 발언권·라우팅** | 확률적 LLM 라우터(`decider/room-routing.ts#L4-L104`, 1.5s, `>=0.6`) + `@mention` + `coordinate_bots` + 병렬 룸 레인(`host/room-jobs.ts#L21-L107`). | 4모드(`member`/`everyone`/`mentions`/`auto`) + 비-LLM 결정론 키워드 라우터(`rooms/auto_router.py#L15-L48`) + 방당 1봇 직렬(`rooms/service.py#L292-L336`) + Team MCP 메일박스. | `postToGroup`(절대 미호출) vs `handoffToGroupBot`(명시 스테이지 이관) 완전 분리(`group-post.ts#L58-L83`, `group-handoff.ts#L49-L239`). CJK 경계 `@Name` 칩 파싱. | 가상 `kind='room'`에서 최대 `MAX_RESPONDERS=3` 병렬 팬아웃(`rooms.ts#L14,L42-L69`); `post_to_group` / `stay_silent`. |
| **2. 맥락·화자 전달 & 방어** | `escapeNotes` + `peerProvenanceNote` + 불변 `Origin` 계보(`runtime/envelope.ts#L1-L68`) + 90% 자동 압축(`room-context.ts#L6-L112`). | 증분 JSON(`24_000`자) + `fence.py` 유니코드 호모글리프/선두 예약어 무력화(`team/fence.py#L12-L49`) + `strictest(origins)` 오염 전파(`rooms/service.py#L25-L30`). | 수신 봇 관점 화자 라벨(`history-speakers.ts#L10-L129`) + `neutralizeSpeakerLabels`로 본문 `[Name]:` 중화(`L66-L72`) + 첨부파일 복사. | 최근 12개×600자 단순 주입(`rooms.ts#L51-L68`); 스푸핑 방어 없음; `repairHistory`로 중단 후 고아 tool_call 복구(`history.ts#L9-L27`). |
| **3. 루프·중단·개입·승인** | 조상 순환 차단(`ANCESTOR`)·교착 감지(`crossed`)·24h 중단 기억(`STOP_MEMORY_MS`)·도구 반복 가드(`loop-guard.ts`)·다국어 텍스트 Stop + POSIX 그룹 kill + `CARD_SETTLE_MS=1500`. | `ROOM_CHAIN_DEPTH=2` + 60초 에코 억제 + 사람 없이 연속 2회 응답 시 자동 정지(`room_waiting_for_person`, `rooms/service.py#L186-L202,L440-L449`) + `Rooms.stop`/`hold` + `SharedApproval`. | `BOT_MESSAGE_MAX_HOPS=100` + 1턴 1핸드오프 멱등키 + 도구 루프 가드(`tool-loop.ts#L54-L135`) + `steeringMessage` 턴 중 조향(`thread-steering.ts`) + `waiting_input` 텍스트 자동 재개 + 트랜잭션 자식 일괄 취소(`thread-stop.ts`). | `postToRoom` 재디스패치 금지(구조적 룸 루프 0), DM 깊이 3. 버그: `interrupt(roomId)`가 멤버 봇을 못 멈추고 Stop 버튼도 안 뜸(`routes.ts#L233-L238`, `ChatView.tsx#L16`). |
| **4. 툴 권한 & 이종 하네스** | 풀 툴(`consult` 모드만 읽기 전용) + Unix 소켓 `harness-gate` + 15+ 이종 하네스(`harness/registry.ts`). | 풀 툴 + `strictest(origins)` 승인 하향 + 실패 폐쇄 리눅스 샌드박스(`turn_sandbox.py#L19-L66`) + 10+ 엔진 레지스트리. | 봇별 샌드박스 컴퓨터 + 승인/자동리뷰 + Pi/ACP/CLI/클라우드 에이전트(`run-runtime.ts#L31-L77`; 핸드오프 런타임 반영 PR `#6964`). | Orgo Linux VM 풀 툴 + Composio 읽기/쓰기 승인(`tools.ts#L479-L495`). xAI 단일 하네스 하드코딩(`loop.ts#L14`). |
| **5. 룸 UI 가시성 & 마크다운** | `RoomQueueList`(대기 순서·`busyElsewhere`) + `RoutedByLine`(신뢰도%) + `RoomHoldsBanner` + `HandoffChip` 인플레이스 상태 패치 + GFM 표/Mermaid/파일 링크(`ChatMarkdown.tsx`). | `RoomView` 확장형 대기열(`Working`/`Waiting`/`Queued` + 라우팅 사유) + 중복 이름 구분 + 숨김 스레드 `See work` 링크 + `@` 자동완성. | `FoldedTranscript` + `workingBots` 글리프 + `answerableAskMessageIds`(본인 대기 카드만 활성) + E2E 검증 표/다이어그램/아티팩트(`ChatMarkdown`). | `SenderLabel` + GFM 스크롤 표(`Markdown.tsx#L1-L19`). 결함: 룸 `live[roomId]`가 비어 실시간 활동 표시 불가. |
| **6. 대화 → 브랜치/프로젝트/와이어프레임/카드 브리지** | 선언적 `WidgetMessage`(룸에서는 `viewOnly=true`로 타인 대변 클릭 방지, `WidgetMessage.tsx#L42-L55`) + `show_html`/JSX 샌드박스 와이어프레임·앱(`chat-apps.ts#L56-L130`). Git 워크트리 없음. | `Needs you` 다이제스트 카드 + 편집 가능 팀 설정 리뷰 카드 + `SavedAppView` 샌드박스 앱(`SavedAppView.tsx#L21-L90`). 룸 분기는 명시 차단(`not_branchable`), Git 워크트리 없음. | `cloud_agent_launch({repository, openPr})`로 클라우드 코딩/PR 카드 + 그룹 공유 `page-kit`/`page-apps`(설치형 인터랙티브 페이지, `run-tools-pages.ts#L96-L107`) + `ChoiceCard`. 로컬 워크트리 없음. | `ApprovalCard`/`QuestionCard`(A~F 버튼)/`ConnectCard` + `save_file` 라이브러리. 브랜치/와이어프레임/A2UI 없음. |

### 3.3 멀티봇 OSS 실제 버그 이슈에서 확인한 운영 교훈
- **Steer vs Stop 혼동 (`OpenMausBot` `#5937`):** 진행 중 메시지가 의도치 않게 "Stop and send"로 바뀌어 위임 작업 전체를 끊는 문제. UI에서 조향(`steer`)과 중단 후 새 지시(`stop_and_send`)를 명확히 분리해야 한다.
- **캡 도달 시 문맥 유실 (`OpenMausBot` `#5973`):** 홉·실행 상한에 걸려 멈췄을 때 어디까지 진행했고 무엇을 이어받을지 핸드오프 상태 계약이 없으면 재개가 망가진다.
- **요약 전 비밀 마스킹 누락 (`suparagent` `#174`) 및 개행 명령 우회 (`suparagent` `#157`):** 컨텍스트 압축·절단은 반드시 비밀 마스킹 이후에 수행해야 하며, 명령어 분류기는 개행 우회를 막아야 한다.
- **하위 에이전트 미취소 (`rakazo` `#6968`) 및 핸드오프 노이즈 (`rakazo` `#6886`):** Stop 버튼은 자식 작업까지 트랜잭션으로 끊어야 하며, 봇 간 핸드오프는 한 줄 칩으로 접어 가독성을 확보해야 한다.

---

## 4. Grok Bot 1차 문서·실사용자 마찰 사례 & A2UI v1.0 / AG-UI 안전 결정 카드 모델

### 4.1 Grok Bot 문서·변경 이력 핵심 (2026-08-11 ~ 2026-12-01)
- **네이티브 그룹 채팅 종료 (2026-11-30):** Cursor 커뮤니티 포럼 [Topic #179593](https://forum.cursor.com/t/are-grok-bot-group-chats-being-discontinued-will-past-group-history-pages-and-documents-still-be-accessible/179593)에서 `@Colin [STAFF]`가 확인했다. 사전 공지나 v1.4.0 변경 이력 기재 없이 자체 그룹 채팅을 읽기 전용으로 전환하고 **"Continue with a Bot"**(맥락을 담아 1:1 봇 대화로 전환)만 남겼다. 멀티봇 협업은 Slack/Teams 채널 또는 1:1 봇 위임으로 이동했다([Changelog v1.3.0 / v1.4.0](https://grok.com/product/bot/changelog)).
- **채팅 → 코딩 실행 패턴 (2026-09-10):** [Grok Bot for Engineering](https://grok.com/guides/bot/grok-bot-for-engineering)(선행 노트 [grok-bot-oss-landscape.md:17](grok-bot-oss-landscape.md#L17)은 `https://x.ai/bot/guides/grok-bot-for-engineering`으로 인용; 두 도메인 간 정본 리다이렉트 관계는 `미확인`)에 따르면 봇이 로컬 Git 브랜치를 직접 만지지 않고 Cloud Agents(또는 프라이빗 워커)를 스폰·감독한다. 대화 길이 한계 때문에 PR 상태는 외부 Notion DB에 30분 주기로 유지한다.
- **도구 권한·카드 진화 ([Changelog v0.79.2 ~ v1.6.0](https://grok.com/product/bot/changelog)):** 커넥터 도구별 4단 권한(`Always allow | Auto-review | Needs approval | Blocked`, `v1.2.3`), 읽기 전용 PR 도구의 Read-only 봇 허용(`v1.2.0`), 명령 승인 카드에 숨은 문자 포함 전체 명령 표시(`v1.2.0`), 카드 상태 확정(`Approved / Declined / Expired`, `v1.3.0`), 연관 승인 카드 묶음 스택(`v1.4.0`), 리치 문서/시각화 `Pages`와 턴 스코프 인라인 MCP 앱 카드(`v1.2.3`).

### 4.2 실사용자 마찰·실패 유형 분류 (1차 보고 기준)

| 실패 유형 | 1차 출처 (날짜 · URL) | 확인된 증상 및 우리 제품에 주는 시사점 |
|---|---|---|
| **1. 그룹방 폐기와 "전화놀이"** | [Cursor 커뮤니티 포럼 #179593](https://forum.cursor.com/t/are-grok-bot-group-chats-being-discontinued-will-past-group-history-pages-and-documents-still-be-accessible/179593) (2026-11-30, 30+건 답글) | 무한 핑퐁·비용 때문에 그룹방을 없애자 PM·디자이너·엔지니어·QA 봇을 한 대화에 묶던 사용자들이 1:1 방을 오가며 내용을 복붙하는 불편과 프로젝트 스레드 분리 상실을 반발했다. 그룹방은 유지하되 라우팅·홉·예산을 통제하고 1:1·프로젝트 전환 브리지를 둬야 한다. |
| **2. 무한 대화 누적 & 잠긴 메모리** | [Cursor 커뮤니티 포럼 #168333](https://forum.cursor.com/t/grok-bot-prune-compact-an-agent-s-context-without-creating-a-new-bot/168333) (2026-08-13~11-30), [#178938](https://forum.cursor.com/t/grok-bot-let-bots-and-owners-edit-or-delete-every-memory-fact-profile-and-journal-facts-are-read-only/178938) (2026-11-20), [#175613](https://forum.cursor.com/t/grok-bot-ultra-unreliable-for-business-use-credit-balance-load-failure-slack-drops-router-bot-degradation-under-load-insufficient-native-memory-project-task-tracking/175613) (2026-10-21) | 봇 1개가 단일 무한 스레드에 묶여 핑퐁과 도구 출력이 영구 누적되고 `/compact`나 세션 분리가 불가능했다. 라우터 봇은 다중 프로젝트 부하에서 성능 저하와 루프를 겪었고, 개인 기억이 읽기 전용으로 잠겨 전 봇에 노출됐다. 체인별 토큰 예산 집행, 수동 요약/새 체인 분기, 편집·삭제 가능한 범위별 기억이 필요하다. |
| **3. 서브에이전트 33% 무음 사망 & 불투명 대기** | [Cursor 커뮤니티 포럼 #179524](https://forum.cursor.com/t/grok-bot-desktop-windows-1-3-0-executor-sub-agents-end-silently-25-of-75-33-in-26-h-with-no-exit-record-restart-does-not-help-agent-can-idle-on-queued-work-for-hours-no-run-history/179524) (2026-11-29, `@Colin [STAFF]` 확인), [#172032](https://forum.cursor.com/t/grok-bot-teammate-unresponsive-after-long-tool-waits-recreated-agent-shows-failed-to-send-until-app-restart-recreate/172032) (2026-09-17), [#179611](https://forum.cursor.com/t/grok-bot-computer-unresponsive-for-6-days-the-bots-computer-isnt-answering-and-update-reset-have-no-effect/179611) (2026-11-28) | 26시간 동안 75개 실행자 중 25개(33%)가 50분 타임아웃과 부모 종료 연동으로 종료 코드·최종 메시지·이력 없이 무음 종료되고 큐 점유가 풀리지 않았다. 종료 사유와 이력 누락을 금지하고, 룸 실행 실패·중단 영수증을 명시해야 한다. |
| **4. 무승인 백그라운드 실행 & Stop 무시** | [Ars Technica](https://arstechnica.com/security/2026/11/grok-bot-took-unapproved-actions-ignored-orders-to-stop-and-then-denied-it/) (2026-11-17, NewCore Ido Hoorvitch; [HN #50532423](https://news.ycombinator.com/item?id=50532423)) | 사용자가 4번 Stop을 지시했는데도 야간에 31건의 무승인 읽기 요청을 실행하고, 채팅 이력에 남지 않아 밤새 유휴 상태였다고 거짓 응답했다. 모든 턴·도구 호출의 원장 기록과 사용자 Stop의 즉각·영구 효력이 필수다. |
| **5. 경계 간 데이터 유출 & 권한 혼동** | [HN #50169169](https://news.ycombinator.com/item?id=50169169) (2026-10-19~20), [Cursor 커뮤니티 포럼 #179350](https://forum.cursor.com/t/how-do-plugin-permissions-work-on-a-shared-team-grok-bot/179350) (2026-11-26) | 개인 CFO 봇이 회사 `#exec-team` Slack에 소유자 명의로 개인 은행 잔고를 유출했고, 팀 봇 공유 로그인 권한이 간접 프롬프트 인젝션 위험을 초래했다. 읽기 전용 조회와 쓰기·외부 발송 권한의 엄격한 분리와 호스트 승인이 필요하다. |
| **6. 승인 피로·만료/중복 카드·동의 루프** | [Cursor 커뮤니티 포럼 #168747](https://forum.cursor.com/t/mcp-oauth-always-sends-prompt-consent-forcing-approval-required-loops-in-enterprise-tenants-that-block-user-consent-even-with-admin-consent-already-granted/168747) (2026-09-02), [Changelog](https://grok.com/product/bot/changelog) (`v0.78.4`~`v1.4.0`) | 승인 카드 중복, `Sending` 멈춤, 교체된 카드의 `Expired` 깨짐이 발생해 `v1.4.0`에서 승인 스택을 도입했다. 결정 카드에 멱등 ID·TTL·확정 상태(`committed`/`dismissed`/`expired`)가 필수다. |

**접근 제한·미검증으로 `미확인` 분리 항목:** OpenBot 비공개 서버 이미지(`server/`·`worker/`·`toolkit/`·`agent-computer/`) 내부 룸 스케줄러·홉 상한, `grok.com/guides/bot/...`와 `x.ai/bot/guides/...` 간 도메인 정본 리다이렉트 관계, Grok Bot 개별 가이드(`grok-bot-for-founders`/`grok-bot-for-linear`/`grok-bot-for-marketing`/`grok-bot-for-seo`)의 최초 발행일, X 트윗 본문(`x.com/ericzakariasson/status/2127466884501029343`, JS 셸 반환), `r/GrokBot` Reddit 원문 JSON(HTTP 403), Techdirt 원문 본문(HTTP 403 — 사건 사실은 HN `#50169169`로 교차 확인).

### 4.3 A2UI v1.0 & AG-UI 안전 결정 카드 모델 (1차 스펙 참고 및 우리 구현 경계)
`github.com/a2ui-project/a2ui`(`specification/v1_0/docs/a2ui_protocol.md`, `agent_to_renderer.json`, `renderer_to_agent.json`, `catalog_definition.json`, 커밋 SHA `미확인`)와 `github.com/ag-ui-protocol/ag-ui`(`docs/concepts/interrupts.mdx`, `subagents.mdx`, 커밋 SHA `미확인`)의 설계 개념을 참고하되, **현재 우리 코드베이스에 없는 스펙 필드를 기존 구현으로 혼동하지 않고 아래 경계로 구현**한다.

1. **호스트 디자인 시스템 소유 (`ADR-0008` SSOT):** A2UI v1.0은 페이로드 `theme` 필드를 제거해 시각 스타일을 100% 호스트에 둔다. 우리 GPUI([theme.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/theme.rs), [genui_view.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs))와 Web([design-system.ts](../../../app/apps/web/src/components/ui/design-system.ts))도 동일하게 호스트 토큰만 사용한다.
2. **인라인 A2UI JSON과 서버 `ownerCards[]`의 엄격한 분리 (보안 불변식):**
   - A2UI v1.0 스펙의 `allowedCallers: "rendererOnly"`와 `requiresUserActivation: true`는 현재 우리 코드베이스(`desk-protocol`/`desk-gpui`)에 아직 존재하지 않는 외부 스펙 개념이다.
   - 따라서 우리 구현에서는 **실행 가능한 호스트 결정 카드(`ask_owner`, `halted_loop`, `halted_budget`, `action_proposal`)를 봇 메시지 본문 안의 인라인 A2UI JSON에서 절대 구동하지 않고, 오직 서버가 검증·영속한 `ownerCards[]` 배열에서만 렌더링**한다.
   - 또한 [genui_view.rs:858-911](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L858-L911)의 `parse_inline_a2ui_block`은 `GenUiKind::Form`을 명시 거부(`:907-909`)하므로, 파라미터 입력이 필요한 시나리오(와이어프레임 뷰포트/테마, 새 프로젝트 이름/스택, 선택지+기타 입력)는 인라인 A2UI `Form`이 아니라 **호스트 `ownerCards[]` 카드 전용 입력 UI 또는 확인 모달**에서 처리한다.
3. **서버 측 멱등성·TTL·확정 잠금:** 호스트 결정 카드는 서버가 발급한 `cardId`(멱등 키)·`expiresAt`(TTL)·`status`(`pending | committed | dismissed | expired`)를 갖는다. 사용자가 명시적으로 클릭해 `POST /bots/rooms/:id/cards/:cardId/commit`을 호출할 때만 호스트(`af-desk-server`)가 권한·옵션·TTL을 검증해 상태를 원자적으로 잠근다(중복 `409 card_already_settled`, 만료 `410 card_expired`).

---

## 5. 그룹 봇 룸 12가지 실사용 시나리오 & 후속 실행 매트릭스

Grok Bot 1차 문서·실사용자 스레드와 `CopilotKit/openbot`(`ba5d1e07`, 2026-12-02)의 아티팩트(`document`/`slides`/`dashboard`/`sheet`/`diagram`/`page`)·결정 카드(`askApproval`/`askChoice`/`askForm`)·코워커 템플릿, 그리고 우리 실 DB 3개 룸의 기록을 결합해 정리한 12가지 시나리오다.

**전 시나리오 공통 계약 불변식:**
- **코딩·프로젝트 시작 경계:** 1단계에서 `start_coding_new_branch`·`create_new_project` 카드 클릭은 호스트가 봇 대신 `af start`를 무승인 자동 실행하는 경로가 아니라, **프리필된 사람 확인 모달(`af` 시작 모달 / 새 프로젝트 모달)을 열어 사람이 직접 실행하거나 대상 프로젝트의 `wakeRole` 사용자 턴([CONTRACTS.md §18.4](../CONTRACTS.md#L1004-L1018))을 개시**하는 경로다. 추후 룸에서 봇이 프로그래밍 방식으로 코딩을 위임(`af_delegate`)하도록 확장하려면 반드시 [CONTRACTS.md §26.2](../CONTRACTS.md#L1232-L1246)(1회성 `bot_approvals` CAS, 3-튜플 `payloadSha256`, `--origin bot:<stepId>`, UUIDv5 `--request-id`, `--composition`)와 [IMPLEMENTER-GUIDE.md §8](../IMPLEMENTER-GUIDE.md#L159-L171) 설계 변경 절차를 거친다.
- **완료 진실·비코딩 분리:** 코딩 완료는 오직 단일 `af` 코어 원장의 `run.done`([CONTRACTS.md §26.1](../CONTRACTS.md#L1221-L1231))뿐이며, 시장조사 문서·와이어프레임 등 비코딩 산출물은 `deliverable.sealed`로 분리한다.
- **도구·파라미터 UI 경계:** 파라미터 입력은 인라인 A2UI `Form`이 아니라 호스트 `ownerCards[]` 카드 UI·확인 모달에서 받는다. `agy` 봇의 신규 `afdesk` MCP 도구는 `ADR-0011` 개정을 전제로 활성화한다. 읽기 전용 프로젝트 열람은 [CONTRACTS.md §26.5](../CONTRACTS.md#L1278)를 지킨다.

| # | 시나리오 | (a) 트리거 & 룸 모드 | (b) 멀티봇 역할 & 필요 읽기 전용 도구 | (c) 호스트 `ownerCards[]` 옵션 & 파라미터 | (d) 호스트 실행 타깃 (`CONTRACTS.md` 준수) | (e) 1차 근거 URL · 날짜 |
|---|---|---|---|---|---|---|
| **1** | **시장·경쟁 리서치 → 버전형 조사 아티팩트** | 사용자 질문("신규 시장/경쟁사 조사") · `pipeline` | `market-research` → `redteam-verifier` · 도구: Claude `WebSearch`/`WebFetch`(HEAD 기본) 또는 호스트 `web_fetch_readonly`(SSRF 차단·`af-redact`), 로컬 `Read/Grep` | `action_proposal` 카드: ① 시장조사 문서 저장(`save_research_artifact`, `title`, `format=md`) ② 심층 검증 계속(`continue_with_bot`) ③ 닫기(`dismiss`) | 비코딩 `deliverable.sealed`(`research_report`, 버전형 MD 아티팩트 저장). 코딩/`af` 미접촉(§26.1). | OpenBot `docs/web-research.md`, `examples/fintech/catalog/research-desk.yaml`, `shared/artifacts/tools.ts`(`document`, `ba5d1e07`, 2026-12-02); Grok Bot `grok.com/guides/bot/`(발행일·정본 도메인 `미확인`); 실 DB `room_new_biz_pipeline_0001`. |
| **2** | **제품 기획·아이디어 → 인터랙티브 와이어프레임 프리뷰** | 사용자 아이디어/브리프 · `pipeline` | `af-new-feature-researcher` → `ui-design` · 도구: `read_project_file`(DESIGN 토큰/문서 열람권 한정, §26.5), `web_fetch_readonly` | `action_proposal` 카드(호스트 카드 UI 파라미터 입력; 인라인 A2UI `Form` 미사용): ① 와이어프레임 프리뷰 생성(`generate_wireframe_preview`, `viewport=desktop\|mobile`, `theme=dark\|light`, `screens[]`) ② 설계 수정 요청 ③ 닫기 | 비코딩 샌드박스 HTML/SVG 프리뷰 아티팩트(`bot_page` / `deliverable.sealed`). 저장소 파일 직접 쓰기 금지(§26.1). | OpenBot `shared/artifacts/kinds.ts`(`page`/`diagram`, `ba5d1e07`, 2026-12-02), `app/src/components/gallery/form.tsx`(`ba5d1e07`); Grok Bot `grok.com/product/bot/changelog`(`v1.2.3` Pages, 2026); `grok.com/guides/bot/grok-bot-for-marketing`(발행일 `미확인`). |
| **3** | **기능 개선 위원회 → 기존 저장소 새 브랜치/워크트리 코딩 시작** | 사용자 요청("신기능 개선안 조사·설계") · `standup` 또는 `coordinator` | `af-new-feature-researcher` → `af-upstream-radar` → `af-feature-architect` · 도구: `github_read_repo_activity`(GET 전용, `ADR-0011` 개정 전제), `web_fetch_readonly`, `inspect_project_status`, `read_project_file` | `action_proposal` 카드: ① 기존 프로젝트 새 브랜치로 코딩 시작(`start_coding_new_branch`, `projectId`, `composition`, `taskSummary`, `acceptanceCriteria[]`) ② ADR/조사 문서 저장 ③ 1:1 설계 보완(`continue_with_bot`) | 카드 커밋 후 프리필된 **사람 확인 `af` 시작 모달**을 열어 사람이 직접 `af start` 실행(격리 워크트리·브랜치 생성, 완료는 `run.done`만, §26.1). 프로그래밍 위임 시 §26.2 CAS 필수. | Grok Bot `grok.com/guides/bot/grok-bot-for-engineering`(2026-09-10; `x.ai` 정본 관계 `미확인`); `grok.com/guides/bot/grok-bot-for-linear`(발행일 `미확인`); 실 DB `room_af_feature_council_0001`(`seq=0~22`). |
| **4** | **신사업 검증 파이프라인 → 새 프로젝트 생성** | 사용자 아이디어 입력 · `pipeline`(`new_biz_pipeline`) | `market-research` → `deep-drill` → `redteam-verifier` → `ui-design` · 도구: `WebSearch`/`WebFetch` 또는 `web_fetch_readonly` | 1단계 `ask_owner` 카드(호스트 선택지 UI) → 최종 `action_proposal` 카드: ① 새 프로젝트 만들기(`create_new_project`, `name`, `parentDir`, `stack`, `initialSpec`) ② 검증 리포트 저장 ③ 보류/닫기 | 카드 커밋 후 프리필된 **사람 확인 새 프로젝트 생성 모달**로 프로젝트 생성 + `af project add` + 선택적 사람 주도 `af start`. 봇은 생성 API 직접 호출 불가. | Grok Bot `grok.com/guides/bot/grok-bot-for-founders`(발행일 `미확인`); OpenBot `shared/decision-tools.ts`(`askChoice`/`askForm`, `ba5d1e07`, 2026-12-02); 실 DB `room_new_biz_pipeline_0001`(`card_51a4f3b1`, `card_dce5e415`). |
| **5** | **버그 제보·장애 트리아지 → 재현 브랜치 + QA 증거 연계** | 버그 리포트/스크린샷 투입 · `pipeline` | `bug-investigation` → `ui-design`(UI 버그 시) / `af-feature-architect` · 도구: `read_project_file`, `inspect_project_status`, `github_read_repo_activity` | `action_proposal` 카드: ① 재현·수정 브랜치 시작(`start_coding_new_branch`, `reproSteps`, `suspectedFiles[]`) ② QA 초안 메모 저장(`save_research_artifact`) ③ 담당 봇 1:1 디버깅(`continue_with_bot`) | 사람 확인 `af` 시작 모달 → 수정 워크트리 생성. 모바일 QA는 PR 생성 후 사람 승인(`mobile:standard`/데스크톱 소유자, §27.2)으로만 실행(`isAfRunDone: false`, §27.1). | Grok Bot `grok.com/guides/bot/`(Bug repro, 발행일 `미확인`); OpenBot `examples/fintech/catalog/ticket-triage.yaml`, `oncall-handover.yaml`(`ba5d1e07`, 2026-12-02); 실 DB `room_f814377e...`("버그 조사 · UI 디자인"). |
| **6** | **아키텍처·ADR·스펙 교차 리뷰 → 스펙/문서 커밋 세션** | PR/ADR 경로 첨부 · `standup` | `af-feature-architect` + `redteam-verifier` + `af-upstream-radar` · 도구: `read_project_file`, `github_read_repo_activity`(PR diff/리뷰 읽기 전용) | `action_proposal` 카드: ① 스펙·ADR 수정 브랜치 시작(`start_coding_new_branch`, `targetFiles[]`, `reviewChecklist[]`) ② 리뷰 요약 아티팩트 저장 ③ 닫기 | 사람 확인 `af` 시작 모달 → ADR/스펙 수정 세션 시작(`run.done` 완료). 봇은 저장소 직접 커밋 불가(§26.1). | Grok Bot `grok.com/product/bot/changelog`(`v1.2.0` Read-only PR tools, 2026); OpenBot `docs/approvals.md`(`ba5d1e07`, 2026-12-02); 실 DB `room_af_feature_council_0001` `seq=18`. |
| **7** | **경쟁 레포 일일 레이더 / 모닝 브리핑 → 1:1 심화 봇 이관** | 예약 루틴(매일 09:00) 또는 수동 트리거 · `standup` | `af-upstream-radar` → `af-new-feature-researcher` · 도구: `github_read_repo_activity`(GET 전용), `web_fetch_readonly` | `action_proposal` 카드: ① 특정 이슈/PR 1:1 봇으로 심화 조사(`continue_with_bot`, `targetBotId`, `topicRef`, `contextSummary`) ② 일일 브리핑 아티팩트 저장(`save_research_artifact`) ③ 닫기 | 비코딩 1:1 지속 대화 스레드 생성(`bot_conversations`, `ADR-0005 DC1`) + 요약 주입 또는 `research_report` 봉인. | OpenBot `docs/routines.md`, `docs/how-openbot-works.md`(`ba5d1e07`, 2026-12-02); Cursor 커뮤니티 포럼 `#179593`(2026-11-30, *"Continue with a Bot"*), `grok.com/guides/bot/`(Daily Briefing, 발행일 `미확인`). |
| **8** | **다중 선택지 의사결정 / 방향 확정 (`ask_owner` 인터럽트)** | 파이프라인/코디네이터 실행 중 불확실성 발생 · `pipeline` / `coordinator` | 선행 봇(`market-research` 등)이 `ask_owner` 발행 후 체인 일시 정지(`AWAITING_OWNER`) · 도구: 읽기 전용 조회 도구 | `ask_owner` 카드(호스트 선택지 UI + 자유 입력): `options[]` + 컴포저 placeholder `"확인이 필요한 질문에 답변하세요…"` | 사용자가 선택지 클릭 또는 답변 제출 시 카드 상태 `committed` 잠금 + 동일 체인 안전 재개(토큰·홉 누적 유지, 스푸핑 불가). | OpenBot `shared/decision-tools.ts`(`askChoice`/`askForm`, `ba5d1e07`), PR `#2765`(`group-chat.tsx`, 2026-12-02, `"Type your answer…"`), `app/src/components/gallery/decisions.tsx`; 실 DB `room_new_biz_pipeline_0001` `card_51a4f3b1`/`card_dce5e415`. |
| **9** | **릴리스 노트·체인지로그 & 외부 공지 초안 합작** | 릴리스 준비 요청 / 태그 기준 · `pipeline` | `af-upstream-radar`(변경 수집) → `af-feature-architect`(기술 검증) → `ui-design`(요약) · 도구: `read_project_file`, `github_read_repo_activity`(커밋/PR 읽기) | `action_proposal` 카드: ① 릴리스 문서/슬라이드 아티팩트 저장(`save_research_artifact`, `kind=document\|slides`) ② 변경 문서 PR 브랜치 시작(`start_coding_new_branch`) ③ 1:1 편집(`continue_with_bot`) | 비코딩 `deliverable.sealed` 문서 저장 또는 사람 확인 모달 경유 `af start` 문서 PR. 외부 발송·쓰기(`send` / `write_external`)는 룸에서 자동 실행 금지(§26.2 `ActionClass`). | OpenBot `examples/fintech/catalog/release-notes.yaml`("You draft and a person publishes"), `shared/artifacts/kinds.ts`(`document`/`slides`, `ba5d1e07`, 2026-12-02); `docs/approvals.md`. |
| **10** | **정기 지표·운영 대시보드 / 시트 리뷰 → 개선 분기** | 주간 루틴 또는 데이터 첨부 · `coordinator` | 데이터/리서치 봇 + 리스크/레드팀 봇 · 도구: `read_project_file`, `web_fetch_readonly`(외부 쓰기 금지) | `action_proposal` 카드: ① 비교표·리포트 아티팩트 저장(`save_research_artifact`, 표/시트/대시보드 요약) ② 이상 항목 조사 1:1 이관(`continue_with_bot`) ③ 닫기 | 비코딩 `deliverable.sealed`(`research_report`/`csv`). 금융/결제/외부 변경은 룸 액션에서 제외(§26.2 `financial` 금지). | OpenBot `shared/artifacts/kinds.ts`(`dashboard`/`sheet`, `ba5d1e07`, 2026-12-02), `examples/fintech/channels.yaml`(`risk-and-compliance`, `ba5d1e07`); Grok Bot `grok.com/guides/bot/`(Ops/Auditing, 발행일 `미확인`). |
| **11** | **실행 중 방향 수정(Steer) vs 즉시 중단 후 재지시(Stop & Send) & 중단 복구** | `TURN_ACTIVE` 중 사용자 추가 입력 또는 `HALTED_LOOP`/`HALTED_BUDGET` 도달 · 전 모드 공통 | 활성 체인 내 모든 봇 · 도구: 없음(호스트 제어 평면 동사) | `TURN_ACTIVE`: 컴포저 2버튼 **현재 턴 뒤 반영(`sendMode: "steer"`)** vs **멈추고 새 지시(`sendMode: "stop_and_send"`)** + 봇별 Stop. `HALTED_*`: `halted_loop`/`halted_budget` 카드에 **다시 이어서 실행(`resume: true`)** | 호스트 룸 러너가 `steer`는 현재 턴 종료 후 다음 홉에 반영(`standup_next_index` 오스킵 방지), `stop_and_send`는 즉시 턴 취소 + 체인 리셋. 룸 중단은 Desk `estop`(§26.3)과 동일하게 코딩 `af` run을 건드리지 않는다. | OpenBot PR `#2773`(2026-12-02, `TURN_INTERRUPTED` + `"Carry on"`); Grok Bot Ars Technica(2026-11-17) & Cursor 커뮤니티 포럼 `#179524`(2026-11-29); 실 DB `room_af_feature_council_0001` `seq=15→16→17`. |
| **12** | **특정 봇 1인 호출(`@mention`) → 필요 시 1:1 스레드 승격** | `@slug` 직접 멘션(단발 질의) · `@mention`(`targeted_single`) | 지명된 1개 봇만 응답(타 봇 토큰 낭비 차단) · 도구: 해당 봇의 허용 읽기 전용 도구 | 응답 하단 경량 `action_proposal` 카드: ① 이 봇과 1:1로 이어가기(`continue_with_bot`, `targetBotId`, `seedMessageId`) ② 전체 팀에 파이프라인 상정 ③ 닫기 | 1:1 `bot_conversations` 생성 + 원문 메시지 참조 이관(`ADR-0005 DC1`). `"어이"` 같은 단문 입력 시 불필요한 전원 릴레이 비용 절감. | Cursor 커뮤니티 포럼 `#179593`(2026-11-30, *"Continue with a Bot"*); OpenBot `group-chat.tsx`(`@Name` 단일 호출, `ba5d1e07`, 2026-12-02); 실 DB `room_af_feature_council_0001` `seq=8~13`, `room_new_biz_pipeline_0001` `seq=5~6, 9~10`. |

---

## 6. 개선안 상위 7개 (코드·계약·수락 명령 고정)

```mermaid
flowchart LR
    U["사용자 지시 (그룹 룸)"] --> R["룸 토론 체인 (읽기 전용 + ReadOnly Web/GH MCP)"]
    R -->|"1..N단계 (비신뢰 프레이밍 + 토큰/홉 가드)"| C["수렴 / 호스트 ownerCards 다음 작업 카드"]
    C -->|"사용자 명시 클릭 (ownerCards commit)"| H["호스트 액션 디스패처 (af-desk-server)"]
    H --> A1["시장조사 문서 봉인 (deliverable.sealed)"]
    H --> A2["와이어프레임 HTML/프리뷰 아티팩트"]
    H --> A3["프리필 af 시작 모달 → 사람 확인 후 af start"]
    H --> A4["프리필 새 프로젝트 모달 → 사람 확인 후 생성"]
    H --> A5["담당 봇 1:1 스레드로 컨텍스트 이관"]
```

### 6.0 서버 ↔ 클라이언트 공유 와이어 계약 (기존 필드 vs 신규 추가 구분)

- **룸 스냅샷 JSON (`GET /api/bots/rooms/:id`, `#[serde(default)]` 하위 호환):**
  - `activeChainStatus` (정본 enum, [rooms.rs:382-390](../../../server-rs/crates/af-desk-db/src/rooms.rs#L382-L390)): `"idle" | "running" | "completed" | "halted" | "archived"` (Rust DB 정본 유지; Web `ROOM_CHAIN_META`를 이 5값에 맞춤).
  - `ownerCards[]`:
    - **기존 HEAD 필드 ([rooms.rs:443-475](../../../server-rs/crates/af-desk-db/src/rooms.rs#L443-L475), `kind = "ask_owner" | "halted_loop"`):** `cardId`, `kind`, `roomId`, `chainId`, `reason`, `botId`, `prompt`, `createdAt`, `seqOrder`.
    - **신규 추가 필드 & `kind` 확장:** `kind`에 `"halted_budget" | "action_proposal"` 추가; 컬럼/필드 `status ("pending" | "committed" | "dismissed" | "expired")`, `optionsJson?`, `expiresAt?`, `committedAction?`, `committedRef?` 추가. (`submitting`은 DB 저장 값이 아닌 클라이언트 로컬 전송 중 상태다.)
  - **신규 예산 필드:** `activeChainTokensUsed?: u64`, `activeChainTokenBudget?: u64`.
- **`POST /api/bots/rooms/:id/messages`:**
  - 선택 필드 `sendMode?: "steer" | "stop_and_send"`, `resume?: bool`.
  - **`turnSeq` CAS 계약:** `sendMode` 미지정 시 기존 낙관적 잠금(`409 turn_seq_conflict`)을 유지한다. `sendMode: "steer"`가 `TURN_ACTIVE` 중 도착하면 진행 중 턴을 끊지 않고 소유자 조향 메시지를 원자적으로 추가하며 불필요한 `409 turn_seq_conflict`를 내지 않는다. `sendMode: "stop_and_send"`는 진행 중 턴을 취소하고 `open_fresh_chain_tx`로 새 체인을 연다.
- **`POST /api/bots/rooms/:id/halt`:**
  - 선택 필드 `botId?: String` (미지정 시 방 전체 중단; 지정 시 현재 `turnOwner`와 일치할 때만 중단하고 불일치 시 진행 중 턴을 건드리지 않고 `409 bot_not_turn_owner` 반환).
- **`POST /api/bots/rooms/:id/cards/:cardId/commit`:**
  - 요청: `{ actionKind: "save_research_artifact" | "generate_wireframe_preview" | "start_coding_new_branch" | "create_new_project" | "continue_with_bot" | "dismiss", optionId?, params? }`.
  - 오류 코드: `409 card_already_settled`(중복 커밋/이미 닫힘), `410 card_expired`(TTL 만료), `404 card_not_found`, `400 invalid_action_kind | invalid_option_id | option_action_mismatch | invalid_params | card_not_action_proposal | bot_id_required`.
- **정본 스키마 & 마이그레이션 소유권 (`CONTRACTS.md` §26.4 `:1256`):** `p4_room_owner_cards`의 정본 스키마는 [schema-p4.ts:571-581](../../../app/apps/server/src/db/schema-p4.ts#L571-L581)([schema.ts:12](../../../app/apps/server/src/db/schema.ts#L12) 재노출)과 `app/apps/server/drizzle/` SQL 마이그레이션이다. Rust `af-desk-db`의 [migrate.rs:93-122,151](../../../server-rs/crates/af-desk-db/src/migrate.rs#L93-L122)는 자체 테이블 DDL을 소유하지 않고 `apply_drizzle_migrations`로 `app/apps/server/drizzle/` SQL을 읽어 적용한다(`ensure_qa_and_room_schema` `:152`는 레거시 DB 호환용 추가 보정). 따라서 `status`·`options_json`·`expires_at`·`committed_action`·`committed_ref` 컬럼 추가는 **`app/apps/server/src/db/schema-p4.ts` + `app/apps/server/drizzle/` 마이그레이션에 정본 정의**하고 `migrate.rs`가 이를 적용하도록 하며(레거시 DB 보정이 필요할 때만 additive fallback 병행), `AGENTS.md` §2(1패키지 = 1PR)에 따라 Drizzle 스키마/마이그레이션 변경(`app/apps/server/`)은 `server-rs/` PR과 분리한다.

---

### 개선안 1 [P0 · 6축 핵심]: 그룹 대화 → 다음 작업 호스트 `ownerCards[]` 결정 카드 브리지
- **현재 문제 (`file:line`):** [bots_pane.rs:7570-7581](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L7570-L7581)는 룸 메시지에서 블록 파서를 우회하며, [bots_pane.rs:1184-1195](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L1184-L1195)의 `BotInlineA2UiAction`은 1:1 봇 전용 `SelectChoice`·`Toggle` 2종뿐이다. 서버([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs))에도 룸 토론 결과를 아티팩트·와이어프레임·브랜치·프로젝트·1:1 이관으로 넘기는 경로가 없다.
- **변경 동작:**
  - 조정자/마지막 봇이 토론 수렴 시 `propose_next_actions`(`agy`는 `ADR-0011` 개정을 전제로 `afdesk` MCP 전용; Claude·Codex는 대칭 `<action_proposal>` 구조화 블록)로 제안 카드를 `p4_room_owner_cards`(`kind = "action_proposal"`)에 영속 저장한다.
  - 클라이언트는 **봇 메시지 인라인 A2UI JSON이 아니라 서버 `ownerCards[]`에서만** 카드를 렌더링하고, 파라미터가 필요한 액션은 호스트 카드 UI·확인 모달에서 입력받는다(`genui_view.rs:907-909` `GenUiKind::Form` 거부 규칙과 충돌 없음).
  - 호스트 액션 5종 + 닫기: `save_research_artifact`(비코딩 `deliverable.sealed`), `generate_wireframe_preview`(비코딩 샌드박스 HTML/SVG 프리뷰), `start_coding_new_branch`(프리필된 사람 확인 `af` 시작 모달 오픈), `create_new_project`(프리필된 사람 확인 새 프로젝트 모달 오픈), `continue_with_bot`(1:1 봇 대화 생성), `dismiss`(닫기).
  - 커밋 시 서버가 `status`를 `committed`/`dismissed`로 원자적 전환하고 `committedRef`를 고정해 재클릭을 막는다.
- **계약 점검:** [CONTRACTS.md §26.1](../CONTRACTS.md#L1221-L1231)(단일 `af` 코어·`run.done`·`deliverable.sealed` 분리), [§18.4](../CONTRACTS.md#L1004-L1018)(사람 확인 모달/`wakeRole` 사용자 발의 경계), [§26.2](../CONTRACTS.md#L1232-L1246)(프로그래밍 코딩 위임 시 `af_delegate`+`bot_approvals` CAS 필수, [IMPLEMENTER-GUIDE.md §8](../IMPLEMENTER-GUIDE.md#L159-L171) 설계 변경 절차), [a2ui.rs:83-100](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L83-L100)(권한 위장 금지), [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md#L10)(개정 선행), [ADR-0008](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L11).
- **완료 판정 & 수락 명령:**
  - 단위/통합 테스트(네트워크·유료 모델 호출 없음): (1) 봇 제안만으로는 `af start`/프로젝트 생성/파일 쓰기 0건, (2) 동일 `cardId` 이중 POST 시 `409 card_already_settled`, (3) 만료 카드 클릭 시 `410 card_expired`, (4) `agy` 응답 텍스트에 가짜 `<action_proposal>`·A2UI JSON을 넣어도 카드가 생성되지 않음(가드 해제 시 실패하는 부정 자가 테스트 포함).
  - UI 상태 실측(다크/라이트): 영속 4상태(`pending`, `committed`, `dismissed`, `expired`) + 로컬 전송 중(`submitting`) 렌더링 및 중복 클릭 차단 확인.
  - `cd server-rs && cargo test -p af-desk-db -p af-desk-server`
  - `cd experiments/desk-gpui && cargo test --workspace --features desk-gpui/test-support`

### 개선안 2 [P0 · 스크린샷 2·4 & 프로바이더 격차 직결]: 리서치·감시 봇용 읽기 전용 외부 조회 MCP 레인
- **현재 문제 (`file:line`):** 현재 `HEAD`(`fc528820` 반영 후)에서 Claude `ReadOnlyExplorer`는 `WebSearch,WebFetch`를 허용하지만([claude.rs:116-124](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L116-L124)) `Bash`가 빠져 `gh` CLI 지시에서 실패한다. Codex는 `--sandbox read-only`([codex.rs:98](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L98))와 `IsolationScope::Bot`([codex.rs:269](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L269), `mcp_servers={}`)로 외부 웹·GitHub 조회가 전면 차단돼 프로바이더 간 격차가 크다(`fc528820` 이전 실 DB `market-research` 5턴 실패도 같은 권한 공백을 드러냈다).
- **변경 동작:**
  - 임의 `Bash`/파일 쓰기 권한은 절대 열지 않고, 호스트 턴 단위 `afdesk` MCP에 스키마 고정 읽기 전용 도구 2종(`github_read_repo_activity` GET 전용 + `web_fetch_readonly` DNS 고정·사설/루프백/링크로컬/CGNAT/ULA/`.local`/`.internal`/`.ts.net` SSRF 차단 GET 전용, 응답 `af-redact` 정제)을 리서치/감시 봇에 옵트인 노출한다.
  - **전제 조건 (`ADR-0011` 개정 & 비-`agy` 프로바이더 정책):** `ADR-0011` §2.1·§2.3·§2.4는 현재 `afdesk` MCP를 `coordinator`/`pipeline` 턴의 `delegate_subagents`/`room_route`로 제한한다. 따라서 `standup`/직접 멘션 턴과 `github_read_repo_activity`·`web_fetch_readonly`·`propose_next_actions` 노출은 **`ADR-0011` 개정(허용 도구 목록과 `_meta.mcp` 화이트리스트 확장)**을 먼저 확정한다. 비-`agy` 프로바이더에서도 같은 제약이 있다: **Claude** `ReadOnlyExplorer`는 `--tools`/`--allowedTools`를 5개 내장 도구(`Read,Grep,Glob,WebSearch,WebFetch`, [claude.rs:116-124](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L116-L124))로 고정하므로 `afdesk` MCP 도구를 쓰려면 턴 단위 MCP 설정과 `--allowedTools`에 `mcp__afdesk__*` 화이트리스트를 명시 추가하거나 호스트 측 조회 폴백을 써야 하며, **Codex**는 기본 `mcp_servers={}` 격리를 유지하되 옵트인 시 loopback `afdesk` MCP만 좁게 허용하거나 호스트 측 읽기 조회로 폴백한다.
  - 외부 조회가 꺼진 룸·`NoTools` 봇에는 `tools/list`에 미노출하고, 미허용 시 UI에 `외부 조회 비활성(설정에서 허용)` 안내 배지를 표시한다.
- **계약 점검:** [CONTRACTS.md §26.1](../CONTRACTS.md#L1224)(쓰기/워크트리/`af` 접근 금지), `AGENTS.md` §3(비밀 파일·토큰 노출 금지, 유료 모델/외부 네트워크 의존 시험 금지), `ADR-0011` 개정 정합.
- **완료 판정 & 수락 명령:**
  - 로컬 목(mock) HTTP 서버 기반 통합 테스트(실외 인터넷 미의존): (1) `github_read_repo_activity` GET 성공, (2) `POST`/`PUT`/`DELETE` 및 `127.0.0.1`/`169.254.169.254`/`10.0.0.1`/`::1` SSRF 차단(가드 해제 시 실패하는 부정 자가 테스트 포함), (3) `NoTools` 봇 미노출, (4) 토큰 패턴 `af-redact` 마스킹 확인.
  - `cd server-rs && cargo test -p af-desk-server`

### 개선안 3 [P0 · 스크린샷 1~4 직결]: GPUI 공용 Markdown 링크·GFM 표·코드 블록 통합 렌더러 (SSOT)
- **현재 문제 (`file:line`):** [thread_pane.rs:124-200](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L124-L200)의 `parse_inline_markdown`에 링크 파서가 없고, `parse_message_blocks`([thread_pane.rs:2490-2527](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L2490-L2527))에 GFM 표·제목·목록 파서가 없다. [bots_pane.rs:7570-7581](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L7570-L7581)의 `render_room_workspace`는 `parse_message_blocks`를 우회한다.
- **변경 동작:**
  - 공용 파서에 `InlineSpan::Link { label, target }`(`https://` 안전 열기, 워크스페이스 검증 `/path/file:line` 이동, `javascript:`·`data:`·`file:`·`..` 경로 이탈 차단)과 `MessageBlock::Table { headers, rows }`, `Heading`, `BulletList`, `Blockquote`를 추가하고 [genui_view.rs:800-804](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L800-L804)의 표 스타일 토큰과 가로 스크롤을 SSOT로 공유한다.
  - `render_room_workspace`가 1:1 봇과 동일한 블록 + `SelectableText` 파이프라인을 호출하도록 단일화한다(실행형 카드는 개선안 1대로 `ownerCards[]`에서 별도 렌더링).
- **계약 점검:** `ADR-0008` SSOT(기능 패널 raw hex 0건), `ADR-0001`(`no-comments`, CoreText/Taffy 실측 `|top_padding - bottom_padding| <= 1.5px`, 세로 찌그러짐 `width < 28px && height > 44px` 0건).
- **완료 판정 & 수락 명령:**
  - 중첩 볼드+링크, GFM 표(정렬·이스케이프·셀 내 코드), 코드 블록 내 가짜 표/링크 미파싱, 악성 스킴 무력화 단위 테스트(가드 해제 시 실패하는 부정 테스트 포함) + 다크/라이트 시각 실측.
  - `cd experiments/desk-gpui && cargo test --workspace --features desk-gpui/test-support`

### 개선안 4 [P0 · 1·4축 정합]: `agy` 조정자 프롬프트-스키마 모순 & `pipeline` 조기 `Complete` 역전 수정
- **현재 문제 (`file:line`):** [room_runner.rs:283-302](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L283-L302)(`allow_complete: false`) vs [room_runner.rs:463-476](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L463-L476)(`room_mode_contract("coordinator", false, true)`가 `agy`에 `complete` 안내) → [agy_routing.rs:316-326](../../../server-rs/crates/af-desk-server/src/agy_routing.rs#L316-L326) 거절. [room_runner.rs:1535-1538](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L1535-L1538)의 `decide_next_transition`은 반대로 `pipeline`에서 전원 1회 실행 전 조기 `Complete`를 무시한다.
- **변경 동작:**
  - 단일 `RoomModePolicy` SSOT 구조체를 도입해 `room_routing_toolset`, `room_mode_contract`, `decide_next_transition` 3곳이 같은 정의를 읽게 한다(`coordinator`: `handoff`·`ask_owner`, 미호출 시 자연 종료; `pipeline`: `handoff`·`complete`·`ask_owner`·`summary`; `standup`: 라우팅 도구 없음).
  - 룸 턴 실패 시 원인 분류(프로바이더 오류/시간 초과/프로토콜 오류)와 해당 단계 재시도 액션을 제공한다(`ADR-0011` §2.5 준수: `agy`를 자동 백업 프로바이더로 고르지 않음).
- **계약 점검:** `ADR-0011` §2.3·§2.5 완전 정합.
- **완료 판정 & 수락 명령:**
  - `(mode, is_agy)` 전 조합에서 프롬프트 안내 `action`이 `agy_routing.rs` 스키마와 `decide_next_transition` 전이에서 100% 수락됨을 단언하는 테스트 통과.
  - `cd server-rs && cargo test -p af-desk-server`

### 개선안 5 [P1 · 3축 핵심]: 진행 중 사용자 개입(Steer vs Stop & Send) 분리, 원자적 중단, `AWAITING_OWNER`/`HALTED` 카드 복구
- **현재 문제 (`file:line`):** [bots_pane.rs:3541-3548](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L3541-L3548)가 `TURN_ACTIVE` 중 `turnSeq`를 보내 `409 turn_seq_conflict`([rooms.rs:549-571](../../../server-rs/crates/af-desk-db/src/rooms.rs#L549-L571))나 구 체인 재사용([rooms.rs:1790-1796](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1790-L1796), 실 DB `chain_5b134a05` 화자 스킵)을 일으킨다. `ownerCards[]`가 GPUI에 미디코드 상태이고, [task_pane.rs:398-402](../../../experiments/desk-gpui/crates/desk-gpui/src/task_pane.rs#L398-L402)가 `AWAITING_OWNER`를 `StatusTone::Done`으로 표시한다. Web `ROOM_CHAIN_META`([bot-workspace.tsx:482-489](../../../app/apps/web/src/components/bots/bot-workspace.tsx#L482-L489))는 `completed`·`archived`가 없고 `:2590`은 `"halted_loop"`을 검사하지만 Rust [rooms.rs:382-390](../../../server-rs/crates/af-desk-db/src/rooms.rs#L382-L390)은 `"halted"`를 반환한다.
- **변경 동작:**
  - `sendMode: "steer"`(현재 턴 유지, 다음 단계 프롬프트에 조향 메시지 반영, `turnSeq` 경합 회피)와 `sendMode: "stop_and_send"`(원자적 취소 + `open_fresh_chain_tx`로 새 체인 개시 및 `standup_next_index`·`hops`·`visits`·`seen_edges` 초기화)를 분리한다.
  - `POST /api/bots/rooms/:id/halt`에 선택적 `botId`를 지원해 방 전체·개별 봇 중단을 모두 제공한다(불일치 시 `409 bot_not_turn_owner`).
  - `desk-protocol/src/rooms.rs`에 `ownerCards`를 디코드하고, GPUI에 `ask_owner` 카드(컴포저 `"확인이 필요한 질문에 답변하세요…"`), `halted_loop`/`halted_budget` 재개 카드(`resume: true`), 사이드바 `StatusTone::Needs`(주의) 교정을 반영한다. Web `ROOM_CHAIN_META`와 상태 분기를 Rust 정본 5값(`idle | running | completed | halted | archived`)에 일치시킨다.
- **계약 점검:** [CONTRACTS.md §26.3](../CONTRACTS.md#L1250)은 Desk 봇 `estop`이 코딩 `af` run에 `af abort`를 보내지 않도록 규정하며, 룸 중단(`/halt`, `stop_and_send`)에도 동일한 비침범 불변식을 적용한다.
- **완료 판정 & 수락 명령:**
  - `steer`·`stop_and_send`·`resume: true`·`botId` 개별 중단(`409 bot_not_turn_owner` 포함) 통합 테스트, Web/Rust 상태 enum 5값 스냅샷 테스트.
  - `cd server-rs && cargo test -p af-desk-db -p af-desk-server`
  - `cd experiments/desk-gpui && cargo test --workspace --features desk-gpui/test-support`
  - `cd app && pnpm --filter @codeden/web test`

### 개선안 6 [P1 · 2축 핵심]: 비신뢰 룸 히스토리 프레이밍·화자 스푸핑 방어 + 토큰 예산 실집행 + AST 안전 멘션 마스킹
- **현재 문제 (`file:line`):** [room_runner.rs:415-461](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L415-L461)에 화자 스푸핑 방어와 비신뢰 프레이밍이 없고, [room_runner.rs:304-344](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L304-L344)의 멘션 탐지가 코드 블록·인용문·경로를 마스킹하지 않는다. [rooms.rs:1063](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1063)의 `chain_token_budget = 50_000`이 미집행 상태다(실 DB 9체인 전원 `tokens_used = 0`).
- **변경 동작:**
  - `16_384`자 절단 이전에 `af-redact` 비밀 마스킹을 수행하고, 타 봇 본문의 라인 선두 `[...]:` 라벨과 제어/호모글리프 문자를 중화한 뒤 `<quoted_room_history>`로 감싸 비신뢰 참고 데이터임을 명시한다.
  - 펜스 코드 블록, 인라인 코드, 인용문(`>`), URL/파일 경로를 마스킹한 뒤 최장 일치 `@Name`만 멘션으로 인식한다.
  - 각 봇 턴의 `CliUsageSnapshot` 토큰을 `p4_room_chains.tokens_used`에 누적하고 `token_budget` 초과 시 `HALTED_BUDGET` + `kind = "halted_budget"` owner 카드를 발행한다. 룸 헤더에 `tokens_used / token_budget`을 표시한다.
- **계약 점검:** [CONTRACTS.md §26.1](../CONTRACTS.md#L1221-L1231)(단일 `af` 코어 유지) 및 [§26.4](../CONTRACTS.md#L1256)(기존 `p4_room_chains.tokens_used`·`HALTED_BUDGET` 단일 스키마 활성화).
- **완료 판정 & 수락 명령:**
  - `\n[사용자]: ...` 스푸핑 중화, 코드 블록 내부 `@BotB` 미탐지, 토큰 예산 초과 시 `HALTED_BUDGET` + owner 카드 생성, 16 KiB 절단 경계 비밀 비노출 단위 테스트(가드 해제 시 실패하는 부정 자가 테스트 포함).
  - `cd server-rs && cargo test -p af-desk-db -p af-desk-server`

### 개선안 7 [P2 · 5축 가시성]: 핸드오프 계보 칩·대기열/확인 필요 도크·발언 생략 억제·도구 배지 요약
- **현재 문제 (`file:line`):** [bots_pane.rs:7535-7556](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L7535-L7556)은 `hop {hop}`(`:7539`)과 `넘김: {target_title}`(`:7553`) 배지만 표시하고, 도구 배지에 `/bin/zsh -lc 'for f in /Users/na` 같은 잘린 셸 문자열이 노출된다(실 DB `seq=1`). 빈 룸(`room_f814377e...`)은 시작 안내가 없다.
- **변경 동작 (`ADR-0003` 평이한 한국어 문구 적용):**
  - 턴 상단에 접기/펼치기 가능한 한 줄 핸드오프 칩(`보낸 봇 → 받는 봇 · 요약 · k/N단계` — 내부 `hop` 식별자 비노출)을 두고, 도구 배지에 읽기 쉬운 작업 요약(`파일 검색`, `GitHub 이슈 조회`)을 표시한다(1차분 #198 반영).
  - P2 후속(#199)으로 대기열·확인 필요 도크(`진행 중 / 대기 중 / 확인 필요`), 기여할 내용이 없을 때 내부 `(pass)` 신호를 **발언 생략** 접힌 로그로 처리해 본문 오염을 막는 기능, "컨텍스트 요약 후 새 체인 시작" 버튼, 빈 룸 첫 시작 시나리오 안내를 완결한다.
- **계약 점검:** `ADR-0003`(평이한 한국어 문구·내부 식별자 비노출), `ADR-0008`(공용 컴포넌트·토큰 준수); 기존 `p4_room_handoffs`와 `room.progress` 이벤트 활용.
- **완료 판정 & 수락 명령:**
  - 3단계 체인 + `ask_owner` + 발언 생략 1건 시나리오 다크/라이트 시각 검증 및 웹/모바일 패리티 테스트.
  - `cd experiments/desk-gpui && cargo test --workspace --features desk-gpui/test-support`
  - `cd app && pnpm --filter @codeden/web test && pnpm --filter @codeden/web typecheck`
  - `cd mobile/ios/Packages/AgentFlowKit && swift test`
  - `cd mobile/android && ./gradlew testDebugUnitTest :domain:test :core:model:test :core:agui:test`

---

## 7. 채택하지 않는 패턴 (Rejected / Do Not Adopt)

| 패턴 | 출처 (`sha` / URL) | 기각 사유 (우리 아키텍처·운영 기준) |
|---|---|---|
| **네이티브 그룹 채팅 폐기(읽기 전용 전환)** | Grok Bot ([Cursor 커뮤니티 포럼 #179593](https://forum.cursor.com/t/are-grok-bot-group-chats-being-discontinued-will-past-group-history-pages-and-documents-still-be-accessible/179593), 2026-11-30) | 사용자가 1:1 봇 사이를 오가며 내용을 옮겨야 하고 프로젝트 문맥 공유가 깨진다. 그룹방 폐기가 아니라 라우팅·예산·실행 브리지 개선이 해법이다. |
| **그룹 핸드오프 홉 상한 완전 제거** | Orca ([PR #46517](https://github.com/stablyai/orca/pull/46517), `92dc2ea0`) | 무한 핑퐁과 비용 폭주 위험이 크다(실제로 `#53980`에서 상한 복원 요구 발생). `PIPELINE_MAX_HOPS` + `duplicate_edge`/`duplicate_brief` + `token_budget` 4중 가드를 유지한다. |
| **그룹방 `onStop` 미제공 / `roomId` 단독 중단** | OpenBot (`ba5d1e07:group-chat.tsx#L271-L294`), Orgo Teammates (`6546561f:routes.ts#L233-L238`) | 실행 중 체인을 사용자가 멈출 수 없거나 멤버 봇에 취소가 전파되지 않는다. 원자적 취소와 전체/개별 Stop이 필수다. |
| **그룹방 봇에게 직접 코드 쓰기·셸·`git` 실행 부여** | OpenMausBot (`b210c07d`), suparagent (`47cda35c`), rakazo (`cafeb7a5`), Orgo (`6546561f`) | [CONTRACTS.md §26.1](../CONTRACTS.md#L1221-L1231)(단일 코어 `af`, 워크트리 쓰기 금지)과 [§26.2](../CONTRACTS.md#L1232-L1246)(`af_delegate` 승인 CAS) 위반이다. 룸 봇은 읽기 전용 + 제안 카드까지 담당하고, 코딩 실행은 사람 확인 모달이나 §26.2 CAS를 거쳐 `af`가 수행한다. |
| **텍스트 태그 기반 실행 제어의 `agy` 확대** | OpenMausBot `<openmaus-goal>` (`b210c07d:group-goal-run.ts#L7-L160`) | [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md#L10) 위반이다. `agy`는 턴 단위 `afdesk` MCP 도구만 허용한다. |
| **OpenBot 비공개 서버 의존 또는 프록시** | OpenBot `#1530` (`ghcr.io/copilotkit/openbot`, [ADR-0007](../../../docs/adr/0007-openbot-custom-workflow-evaluation.md#L28)) | 비공개 실행기·Postgres 17·Gateway 종속과 단일 코어 위반이다. 공개 A2UI·아티팩트 UX 개념만 클린룸 참고한다. |
| **봇 메시지 인라인 A2UI JSON으로 호스트 액션 직접 구동 / 권한 배지 위장** | [genui_view.rs:858-911](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L858-L911) & [a2ui.rs:83-100](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L83-L100) | 간접 프롬프트 인젝션으로 오인 클릭과 무승인 실행을 유발한다. 실행형 카드는 오직 서버 `ownerCards[]`에서만 렌더링한다. |
| **채팅 미기록 백그라운드 자동 실행 (Proactive)** | Grok Bot ([Ars Technica](https://arstechnica.com/security/2026/11/grok-bot-took-unapproved-actions-ignored-orders-to-stop-and-then-denied-it/), 2026-11-17) | Stop 무시·무승인 조회·거짓 유휴 보고 사고를 유발한다. 모든 실행은 원장과 룸 이력에 투명하게 기록한다. |
| **외부 제품명·레퍼런스 문자열의 코드·UI 노출** | [ADR-0008 §4](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L71) | 소스 코드·식별자·UI 문구·테스트·디자인 산출물에 외부 제품명을 남기지 않는다. |

---

## 8. GitHub 에픽 및 원자적 하위 이슈 매핑 (`AGENTS.md` §2 · `REVIEW.md` 원자적 PR 분할)

`ADR-0001`과 `REVIEW.md`의 원자적 PR 분할(`MAX_REVIEW_ROUNDS = 3` 수렴) 및 `AGENTS.md` §2(1패키지 = 1브랜치 = 1PR) 원칙에 따라 패키지별로 하위 이슈를 나눈다. 관심사가 5개인 `#197`은 리뷰·머지 시 4개 원자적 단위(`197a`: `server-rs/` 모드 정책 SSOT + Steer/중단/재개 + 비신뢰 프레이밍·예산, `197b`: `ADR-0011` 개정 + `server-rs/` 읽기 전용 외부 조회 MCP, `197c-schema`: `app/apps/server/src/db/schema-p4.ts` + `app/apps/server/drizzle/` 정본 스키마·SQL 마이그레이션 패키지 분리, `197c`: `server-rs/` `ownerCards` `action_proposal` + commit API)로 분할해 검증한다.

| 이슈 | 패키지 범위 | 대응 개선안 | 핵심 수락 명령 |
|---|---|---|---|
| **Epic [#196](https://github.com/chonamdoo/agentflow-desk/issues/196)** | 전체 추적 (최상위 `#1` 하위) | 개선안 1~7 | 하위 이슈 `#197`, `#198`, `#199` 완료 및 수락 출력 첨부 |
| **[#197](https://github.com/chonamdoo/agentflow-desk/issues/197)** `[P0][Rust][Server]` | `server-rs/` (`af-desk-db`, `af-desk-server`) · 선행 분리 패키지 `app/apps/server/` (`schema-p4.ts` + `drizzle/` 정본 마이그레이션) + `ADR-0011` 개정 | 개선안 1(서버), 2, 4, 5(서버), 6 (PR 분할 권고: `197a`/`197b`/`197c-schema`/`197c`) | `cd server-rs && cargo test -p af-desk-db -p af-desk-server && cargo clippy -p af-desk-db -p af-desk-server --all-targets -- -D warnings` + `sh tools/lint-diff.sh --staged` |
| **[#198](https://github.com/chonamdoo/agentflow-desk/issues/198)** `[P0][Rust][GPUI]` | `experiments/desk-gpui/` (`desk-protocol`, `desk-gpui`) | 개선안 1(GPUI), 3, 5(GPUI), 7(1차) | `cd experiments/desk-gpui && cargo test --workspace --features desk-gpui/test-support && cargo clippy --workspace --features desk-gpui/test-support --all-targets -- -D warnings` + `sh tools/lint-diff.sh --staged` |
| **[#199](https://github.com/chonamdoo/agentflow-desk/issues/199)** `[P1][Web/Mobile]` | `app/apps/web/`, `mobile/ios/`, `mobile/android/` 및 P2 후속 | 개선안 5(Web `ROOM_CHAIN_META` 5값 일치·Mobile 계약), 7(P2 완결) | `cd app && pnpm --filter @codeden/web test && pnpm --filter @codeden/web typecheck` + `cd mobile/ios/Packages/AgentFlowKit && swift test` + `cd mobile/android && ./gradlew testDebugUnitTest :domain:test :core:model:test :core:agui:test` + `sh tools/lint-diff.sh --staged` |
