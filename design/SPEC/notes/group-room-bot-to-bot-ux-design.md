# AgentFlow Desk 그룹 룸(봇 간 대화) 사용성·연동 구조 설계 노트

**기준일:** 2026-12-02  
**관련 트래킹:** [Epic #196](https://github.com/chonamdoo/agentflow-desk/issues/196) (하위 이슈 [#197](https://github.com/chonamdoo/agentflow-desk/issues/197), [#198](https://github.com/chonamdoo/agentflow-desk/issues/198), [#199](https://github.com/chonamdoo/agentflow-desk/issues/199)) · 최상위 트래킹 [#1](https://github.com/chonamdoo/agentflow-desk/issues/1)  
**근거 원칙:** 모든 외부 기술 주장은 고정 커밋 SHA와 `file:line`, 또는 날짜·원문 URL이 확인된 1차 출처만 인용한다. 비공개 이미지 내부나 접근 제한 자료는 `미확인`으로 분리한다. 본 문서는 설계 연구 노트이므로 [ADR-0008 §4](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L67-L71)에 따라 외부 레퍼런스 비교를 기록하되, 실제 소스 코드(`.rs`, `.ts`, `.tsx`, `.css`), 식별자, UI 문구, 테스트에는 외부 제품명을 남기지 않는다.

---

## 핵심 요약

1. **그룹 룸을 없애는 것은 해법이 아니다.** Grok Bot은 2026-11-30 사전 공지 없이 자체 그룹 채팅을 읽기 전용으로 종료했다(무한 핑퐁과 대화 누적 문제). 직후 사용자들은 1:1 봇 사이를 오가며 내용을 옮겨 적어야 하는 불편과 프로젝트 분리 상실을 강하게 반발했다. 필요한 것은 그룹 룸 폐기가 아니라 **통제된 라우팅·예산·중단**과 **대화 결과를 실행·산출물로 잇는 선택 카드 브리지**다.
2. **실 운영 DB(`~/.agentflow-desk/agentflow.db`, 3개 룸·9체인·34메시지·2개 `ask_owner` 카드)와 GPUI 스크린샷 전수 감사에서 6가지 현장 결함을 확인했다.**
   - `p4_room_chains` 9개 행 전부가 `tokens_used = 0`(`token_budget = 50,000`)으로 남아 있으나, 같은 기간 `usage_ledger`의 `room:*` 실제 소비량은 입출력 `198,697`토큰(캐시 포함 `1,042,396`토큰)이었다.
   - `TURN_ACTIVE` 도중 사용자가 후속 메시지를 보내자 구 체인(`chain_5b134a05`)의 `standup_next_index`가 초기화되지 않아 직전 화자(`af-new-feature-researcher`)를 건너뛰었다(`seq=15→16→17`).
   - `ask_owner` 카드 2건(`card_51a4f3b1`, `card_dce5e415`)이 DB에 생성됐지만 UI에 표시되지 않아 1시간 15분 지연되거나 다른 멘션에 무음 덮어쓰기됐다.
   - 도구 권한이 프로바이더·봇마다 어긋난다. Claude `ReadOnlyExplorer`는 `WebSearch`/`WebFetch` 경로에서는 최신 PR·릴리스를 조회했지만(`seq=21`) `Bash`가 막혀 `gh` CLI 지시에서 실패했다. 시장조사 봇(`market-research`)은 5턴 모두 웹 검색 도구가 없었고, Codex는 `--sandbox read-only`와 `mcp_servers={}`로 외부 조회 자체가 막혀 있다.
   - GPUI 룸 뷰(`render_room_workspace`)가 블록 파서를 우회하고 Markdown 링크(`[label](target)`)와 GFM 표(`| a | b |`)를 파싱하지 않아 근거 링크와 비교표가 원문 그대로 깨진다.
   - 토론이 끝나 비교표와 수락 기준이 완성돼도 시장조사 문서 저장, 와이어프레임 프리뷰, 기존 프로젝트 새 브랜치/워크트리 코딩 시작, 새 프로젝트 생성, 담당 봇 1:1 이관으로 넘어가는 A2UI 선택 카드가 없다.
3. **기존 A2UI v1.0 렌더러와 단일 `af` 코어 경계를 그대로 연결할 수 있다.** 저장소에는 이미 A2UI v1.0 렌더러([genui_view.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L858-L911), [a2ui.rs](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L16-L100))가 있다. A2UI v1.0의 `requiresUserActivation: true`와 `allowedCallers: "rendererOnly"` 경계로 호스트 전용 다음 작업 카드를 연결하면, [CONTRACTS.md §18.4](../CONTRACTS.md#L1004-L1018)(`provenance: user`), [§26.1](../CONTRACTS.md#L1221-L1231)(단일 `af` 코어·`run.done`·`deliverable.sealed` 분리), [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md#L10)(`agy` MCP 전용)을 깨지 않고 그룹 대화를 실행 흐름으로 이을 수 있다.

---

## 1. 출발 기준선: 현재 그룹 룸 구현의 6개 축 구조적 제약

선행 문서([desktop-chat-ux-comparison.md](desktop-chat-ux-comparison.md), [ADR-0007](../../../docs/adr/0007-openbot-custom-workflow-evaluation.md), [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md), [grok-bot-oss-landscape.md](grok-bot-oss-landscape.md))를 기준선으로 삼아 현재 구현([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs), [agy_routing.rs](../../../server-rs/crates/af-desk-server/src/agy_routing.rs), [rooms.rs](../../../server-rs/crates/af-desk-db/src/rooms.rs), [bots_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs), [thread_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs), [genui_view.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs))을 감사한 결과다.

| 축 | 현재 동작 (`file:line`) | 확인된 구조적 제약·결함 |
|---|---|---|
| **1. 발언권·라우팅 주체** | `spawn_room_run`([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L95-L130))이 `room_lock`으로 방당 1개 순차 루프를 실행한다. `@멘션` 시 단일 봇만 답하고 종료하며(`targeted_single`, `:1523-1525`), 미멘션 시 `standup`·`coordinator`·`pipeline` 순차 실행을 탄다(`:1512-1614`). | • 병렬 팬아웃 없음(순차 1봇씩 실행).<br>• **프롬프트-스키마 모순:** `room_routing_toolset("coordinator")`([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L283-L302))는 `allow_complete: false`인데, `room_mode_contract("coordinator", true)`(`:474-476`)는 `agy`에게 `action: "complete"` 호출을 안내해 [agy_routing.rs](../../../server-rs/crates/af-desk-server/src/agy_routing.rs#L316-L326)가 인자 오류로 거절한다.<br>• **조기 `Complete` 역전:** `decide_next_transition`(`:1534-1540`)은 `coordinator`에서만 조기 종료를 허용하고(`agy`는 호출 불가), `pipeline`에서는 전원 1회 실행 전까지 `Complete`를 무시한다(`agy`는 호출 허용). |
| **2. 맥락·화자 전달 및 절단** | `format_shared_room_transcript`([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L415-L461))가 최근 `MAX_TRANSCRIPT_MESSAGES = 24`, `MAX_TRANSCRIPT_CHARS = 16_384`자를 `[사용자]:`, `[DisplayName (bot_id)]:` 평문 접두사로 묶어 전달한다. | • 타 봇 메시지 본문 안의 `[사용자]:` 등 라인 선두 접두사 중화나 `<quoted_room_history>` 비신뢰 프레이밍이 없다.<br>• DB에 `chain_token_budget = 50_000`([rooms.rs](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1063))과 `HALTED_BUDGET` 분기가 있으나 `tokens_used`를 누적·검사하는 코드가 없다. |
| **3. 루프 방지·중단·끼어들기·`ask_owner`** | `PIPELINE_MAX_HOPS = 6`, `MAX_VISITS_PER_BOT = 2`, DB 4종 루프 가드(`max_hops`, `duplicate_edge`, `visits`, `duplicate_brief`, [rooms.rs](../../../server-rs/crates/af-desk-db/src/rooms.rs#L810-L928)), `cancel_active_room_run` + 150ms DB 폴링(`STOP_POLL_INTERVAL`). | • **진행 중 사용자 입력 레이스:** GPUI([bots_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L3541-L3548))가 `TURN_ACTIVE` 중 입력을 열어둔 채 `turnSeq`를 보내 봇 커밋 직후면 `409 turn_seq_conflict`([rooms.rs](../../../server-rs/crates/af-desk-db/src/rooms.rs#L549-L571))가 발생하고, 턴 도중이면 기존 턴을 무음 폐기하면서 구 체인의 `standup_next_index`·`hops`·`chain_visits`·`seen_edges`를 그대로 재사용한다(`:1790-1796`).<br>• **`HALTED_LOOP` 재개 불가:** `send_p4_room_message`는 `resume: true`가 있어야 재개하지만 GPUI는 이를 보내지 않는다.<br>• **`ask_owner` 카드 미노출:** DB가 `p4_room_owner_cards`를 쓰지만([rooms.rs](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1586-L1648)) `desk-protocol`과 GPUI가 파싱·렌더링하지 않는다. |
| **4. 도구 권한 & 이종 하네스 일관성** | `tool_profile_for_bot`([bot_chat_runner.rs](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L76-L140)) → `ResolvedPermission::for_bot`([providers/mod.rs](../../../server-rs/crates/af-desk-server/src/providers/mod.rs#L489-L499))이 `ReadOnly`와 `IsolationScope::Bot`으로 고정한다. Claude·Codex는 태그, `agy`는 턴 단위 MCP `room_route`를 쓴다. | • Claude `ReadOnlyExplorer`는 `--tools Read,Grep,Glob,WebSearch,WebFetch`를 허용하지만 `Bash`를 차단해([claude.rs](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L35-L45)) `gh` CLI 지시에서 실패한다.<br>• Codex는 `--sandbox read-only`, `mcp_servers={}`, `--ignore-user-config`로 네트워크와 `gh`가 모두 막혀([codex.rs](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L37-L79)) 프로바이더 간 조회 능력 격차가 크다.<br>• 룸 턴 실패 시 자동 백업이나 재시도 버튼 없이 즉시 `failed` 후 `IDLE`로 종료한다([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L1420-L1441)). |
| **5. 대화방 UI 가시성 & 마크다운 렌더링** | GPUI `render_room_workspace`([bots_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L6879-L7720)) + `WorkingRoom` 카드(`:6747-6877`). Web [bot-workspace.tsx](../../../app/apps/web/src/components/bots/bot-workspace.tsx#L2572-L2785). | • `parse_inline_markdown`([thread_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L124-L200))에 링크 파서가 없고, `parse_message_blocks`(`:114-122`, `:2490-2527`)에 GFM 표·제목·목록 파서가 없다. 게다가 `render_room_workspace`(`bots_pane.rs:7570-7581`)는 `parse_message_blocks`조차 우회해 코드 블록·텍스트 선택·인라인 A2UI를 건너뛴다.<br>• 사이드바([task_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/task_pane.rs#L340-L345))가 `AWAITING_OWNER`("확인 대기")를 초록 `StatusTone::Done`으로 표시한다.<br>• Web은 `activeChainStatus === "halted_loop"`을 검사([bot-workspace.tsx](../../../app/apps/web/src/components/bots/bot-workspace.tsx#L2590))하지만 Rust DB는 `"halted"`를 반환한다([rooms.rs](../../../server-rs/crates/af-desk-db/src/rooms.rs#L384)). |
| **6. 그룹 대화 → 실행/산출물·A2UI 브리지** | `genui_view.rs`([genui_view.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L858-L911))와 `desk-protocol`([a2ui.rs](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L16-L100))에 A2UI v1.0(20종 허용 컴포넌트, 7종 뷰)이 구현돼 있다. | • `BotInlineA2UiAction`([bots_pane.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L1184-L1195))은 1:1 봇 전용이며 `SelectChoice`(평문 재전송)와 로컬 `Toggle` 2종뿐이다.<br>• 그룹 토론 결과를 시장조사 아티팩트, 와이어프레임 프리뷰, 기존 프로젝트 새 브랜치/워크트리, 새 프로젝트, `af` 코딩 실행으로 전환하는 경로가 서버·UI 모두 0개다. |

---

## 2. 실 운영 DB 전수 감사 (`~/.agentflow-desk/agentflow.db`, 2026-12-02)

`sqlite3 -readonly ~/.agentflow-desk/agentflow.db`로 비밀·자격 테이블을 제외한 룸 관련 테이블(`p4_rooms`, `p4_room_members`, `p4_room_chains`, `p4_room_handoffs`, `p4_room_owner_cards`, `p4_room_messages`, `usage_ledger`)을 전수 조회한 실측 결과다.

### 2.1 전체 룸·멤버·체인 현황 (총 3룸 · 9체인 · 34메시지 · 1핸드오프 · 2개 `owner_cards`)

| `room_id` | 이름 / 모드 / 프리셋 | 최종 상태 (`turn_seq` / `standup_next_index` / `hops`) | 참여 봇 (`ordinal: slug`, 자율/실행 티어, 실제 프로바이더) | 메시지 / 체인 / 카드 |
|---|---|---|---|---|
| `room_f814377e-f08a-46b9-9062-1f87556bd47d` | 버그 조사 · UI 디자인 / `standup` / `null` | `IDLE` (`0` / `0` / `0`), 13:28:41 KST 생성 후 미사용 | `0: bug-investigation` (L0/T1), `1: ui-design` (L0/T1) | 0 msg / 0 chain / 0 card |
| `room_af_feature_council_0001` | 에이전트플로우 기능개선 · 신기능 회의실 / `standup` / `null` | `COMPLETED` (`23` / `3` / `0`), 13:35:59~19:50:51 KST | `0: af-new-feature-researcher` (L0/T1, Codex), `1: af-upstream-radar` (L0/T1, Claude `claude-fable-5-2`), `2: af-feature-architect` (L0/T1, Claude `claude-fable-5-2`) | 23 msg (owner 7, bot 16) / 6 chains / 0 handoff / 0 card |
| `room_new_biz_pipeline_0001` | 신사업·기능 검증 파이프라인 (딥 드릴) / `pipeline` / `new_biz_pipeline` | `COMPLETED` (`11` / `0` / `1`), 14:49:18~16:56:28 KST | `0: market-research` (L1/T1, Claude `claude-fable-5-2`), `1: deep-drill` (L0/T1, Codex), `2: redteam-verifier` (L1/T1, **0턴**), `3: ui-design` (L0/T1, **0턴**) | 11 msg (owner 5, bot 6) / 3 chains / 1 handoff / 2 `ask_owner` cards |

부속 테이블 감사 결과 `p4_room_bots`, `p4_room_approvals`, `p4_room_meta`는 모두 0행이며, `bot_runs`·`bot_tool_intents`·`bot_deliverables`에도 룸 체인과 연결된 행이 0건이었다. 현재 룸 실행은 `bot_runs`와 산출물 원장에서 완전히 분리돼 `p4_room_messages`에만 남는다.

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
4. **도구 실패 및 프로바이더·봇 간 권한 비대칭 (3유형)**
   - **유형 A (`gh` CLI 차단 → `WebSearch`/`WebFetch` 부분 우회):** `room_af_feature_council_0001` `seq=2, 6`에서 `af-upstream-radar`(Claude)는 `Glob/Grep/Read`만 보고 *"gh CLI를 쓸 수 없어 5개 저장소 최신 이슈·PR 미확인"*으로 실패했다. `seq=12, 17`부터 `WebFetch/WebSearch`가 나타나 `seq=21`(19:50)에서야 웹 조회에 성공했으나 `gh` 이슈 목록은 여전히 실패했다.
   - **유형 B (시장조사 봇 웹 검색 부재):** `room_new_biz_pipeline_0001`의 `market-research`(Claude, `autonomy_level=1`)는 `seq=1, 3, 6, 8, 10` 5턴 전부의 `toolEvents`가 `Glob/Grep/Read`뿐이었고, 5회 연속 *"웹 검색 도구가 없어 2026년 중반 기억에 의존 / 가격·출처 URL 미확인"*이라고 답했다.
   - **유형 C (Codex 원시 셸 문자열 노출 & 외부 조회 불가):** `room_af_feature_council_0001` `seq=1`(`af-new-feature-researcher`, Codex)의 `toolEvents`에 잘린 `/bin/zsh -lc 'for f in ...'` 원시 문자열 3건이 그대로 저장·표시됐다.
5. **파이프라인 조기 단절 및 `envelope_xml` 공백 (`room_new_biz_pipeline_0001`)**
   - 4인 파이프라인(`market-research → deep-drill → redteam-verifier → ui-design`)에서 전체 3체인 중 핸드오프는 `chain_1c1cd8ef` `hop=1`(`market-research → deep-drill`, `seq=3→4`) 단 1회뿐이며 `p4_room_handoffs.envelope_xml = ""`(빈 문자열)이었다.
   - `seq=4`에서 `deep-drill`이 4,603자 설계·블라인드 비교시험안을 작성한 뒤 `inRoomHandoff: false`로 체인을 닫아 `redteam-verifier`와 `ui-design`은 단 한 번도 호출되지 못했다(0턴).
6. **대화 종료 후 데드엔드(Dead-End), 콜드 스타트 방치, 단문 릴레이 낭비**
   - `room_af_feature_council_0001` 6개 체인 동안 3봇이 대안 비교표(`seq=3, 15, 20`), 수락 기준 5~6항목(`seq=3, 7, 22`), `파일:라인` 근거 링크를 완성했고 `seq=18`에서 설계 봇 스스로 *"설계 카드를 구현 세션의 첫 지시로 넘기면 좋다 / 저는 파일 수정 불가"*라고 적었으나, 후속 액션 카드가 없어 매번 `COMPLETED`에서 흐름이 끊겼다.
   - `room_f814377e-f08a-46b9-9062-1f87556bd47d`("버그 조사 · UI 디자인")는 생성 직후 `IDLE`/`turn_seq=0`으로 방치됐다(스타터 시나리오 안내 없음).
   - `room_af_feature_council_0001` `seq=10` `"어이"` 같은 단문 확인에도 `standup` 3봇 전원이 연쇄 응답해(`seq=11~13`) 입출력 `19,373`토큰 + 캐시 `52,103`토큰을 소모했다.

---

## 3. 외부 오픈소스 코드 비교 (OpenBot·Orca 델타 + 멀티봇 OSS 4종)

### 3.1 기준선 이후 델타: `CopilotKit/openbot` & `stablyai/orca`

#### `CopilotKit/openbot` (`8c22d092` → `ba5d1e07e2a62b2ce2e896cfcf38f8d126559b05`, 2026-12-02, +131 commits)
- **비공개 경계 (`#1530`):** `server/`, `worker/`, `toolkit/`, `agent-computer/`는 비공개 이미지(`ghcr.io/copilotkit/openbot`)에 격리돼 있다. 서버 측 그룹 스케줄러·`message_bot` 홉 상한·재개 스위프 내부는 **`미확인`**이다.
- **주요 변경 (12/01~12/02):**
  - 버전형 아티팩트 & 인터랙티브 `page` (`#2574`, `#2637`, `#2700`, `#2714`): `api/openapi/artifacts.yaml`·`artifact-pages.yaml`, `shared/artifacts/tools.ts#L27-L85` — 6종 아티팩트(`document`, `slides`, `dashboard`, `sheet`, `diagram`, `page`)에 `If-Match` 낙관적 락, 버전 복원/diff, 범위별 KV 저장소, 인터랙티브 앱 액션 지원.
  - 질문 대기 중 입력창 안내 (`#2765`): `app/src/components/channels/group-chat.tsx#L284-L309` — 열린 `ask_person` 질문이 있으면 입력창에 `"Type your answer…"`를 표시하고 미멘션 제출을 답변 API로 라우팅한다.
  - 중단/재연결 (`#2719`, `#2658`, `#2716`, `#2773`, `#2771`, `#2665`): 서버 변경 힌트 WS(`dataChanged`)로 폴링을 줄이고, 끊긴 턴을 `TURN_INTERRUPTED`로 구분해 `"Carry on"`을 제공한다.
- **그룹 채팅·A2UI 코드 실측:**
  - `group-chat.tsx#L51-L55, L271-L294`: 그룹방은 REST 순차 턴이며 **`onStop` 중단 버튼 자체가 없다**(1:1 `channel-chat.tsx#L3025-L3051`과 `tasks/{taskId}/stop`에만 존재).
  - `shared/handoff-markers.ts#L24-L50`: AG-UI 재로드 시 `name` 유실을 막기 위해 `bot-answer:${botId}:${runId}` ID 접두사로 화자를 복원한다.
  - `app/src/lib/copilot/a2ui.ts#L47-L134` & `shared/decision-tools.ts#L13-L17`: A2UI 1.0(`openbot/ui@1`) + HITL 결정 카드(`askApproval`, `askChoice`, `askForm`) + 멀티파트 `<Questionnaire>`(`question-notice.tsx#L120-L200`). Git 브랜치/워크트리 생성 기능은 없다.

#### `stablyai/orca` (`1708d38b` → `92dc2ea08c6a4e0f6189c75d5d8509bd58fdd679`, 2026-12-02, +400+ commits)
- **주요 변경 (12/01~12/02):** `#54615`(검증된 Slack 응답 카드 스키마 `slack-card-schema.ts#L17-L120`), `#54630`(코디네이터 재바인딩 시 미전달 보고 재구동), `#54861`(서브에이전트 vs 워커 활동 알약 구분), 열린 PR `#54888`(`feat(office)`: 한 채팅에서 여러 에이전트에 작업 분배), `#54894`(봇 그룹 저장소를 오케스트레이션 DB로 이전), `#54691`(하위 로컬 요청 대기 중 부모 봇 요청 보류).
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

### 3.2 6개 멀티봇 OSS 6축 코드 비교 매트릭스

모든 행은 2026-12-02 확인 `HEAD` 소스(`repo@sha:file#L`) 기준이다.

| 비교 축 | `OpenBot` (`ba5d1e07`, MIT 앱+비공개 서버) | `Orca` (`92dc2ea0`) | `OpenMausBot` (`b210c07d`, Apache-2.0) | `suparagent` (`47cda35c`, Apache-2.0) | `rakazo` (`cafeb7a5`, Apache-2.0) | `orgo-teammates` (`6546561f`, MIT) |
|---|---|---|---|---|---|---|
| **1. 발언권·라우팅** | REST 순차 응답(`group-chat.tsx#L51-L55`); `@Name` 아니면 전원 순차; `message_bot` 단방향 grant(`bot-grants.yaml#L263`). | `@Name` AST 파싱 + `replyMode`(`all`/`bot`/`mentions`) + 병렬 멤버 세션(`bot-group-delivery.ts#L64-L134`) + 피어 메일(`bot-group-peer-requests.ts`). | 확률적 LLM 라우터(`decider/room-routing.ts#L4-L104`, 1.5s, `>=0.6`) + `@mention` + `coordinate_bots` + 병렬 룸 레인(`host/room-jobs.ts#L21-L107`). | 4모드(`member`/`everyone`/`mentions`/`auto`) + 비-LLM 결정론 키워드 라우터(`rooms/auto_router.py#L15-L48`) + 방당 1봇 직렬(`rooms/service.py#L292-L336`) + Team MCP 메일박스. | `postToGroup`(절대 미호출) vs `handoffToGroupBot`(명시 스테이지 이관) 완전 분리(`group-post.ts#L58-L83`, `group-handoff.ts#L49-L239`). CJK 경계 `@Name` 칩 파싱. | 가상 `kind='room'`에서 최대 `MAX_RESPONDERS=3` 병렬 팬아웃(`rooms.ts#L14,L42-L69`); `post_to_group` / `stay_silent`. |
| **2. 맥락·화자 전달 & 방어** | 서버 컨텍스트 `미확인`(`#1530`); 클라이언트는 `bot-answer:<id>:<run>` 접두사로 화자 복원(`handoff-markers.ts#L31-L50`). | 멤버별 증분 델타(`24_000`자) + `<quoted_room_history>` 비신뢰 프레이밍(`bot-group-turn-body.ts#L59`) + 멘션 주변 발췌 고정(`withNamingReply`). | `escapeNotes` + `peerProvenanceNote` + 불변 `Origin` 계보(`runtime/envelope.ts#L1-L68`) + 90% 자동 압축(`room-context.ts#L6-L112`). | 증분 JSON(`24_000`자) + `fence.py` 유니코드 호모글리프/선두 예약어 무력화(`team/fence.py#L12-L49`) + `strictest(origins)` 오염 전파(`rooms/service.py#L25-L30`). | 수신 봇 관점 화자 라벨(`history-speakers.ts#L10-L129`) + `neutralizeSpeakerLabels`로 본문 `[Name]:` 중화(`L66-L72`) + 첨부파일 복사. | 최근 12개×600자 단순 주입(`rooms.ts#L51-L68`); 스푸핑 방어 없음; `repairHistory`로 중단 후 고아 tool_call 복구(`history.ts#L9-L27`). |
| **3. 루프·중단·개입·승인** | 그룹방 `onStop` 없음; 1:1 `stopCarriedTurn` + `serverOwnedInterrupt`. 서버 홉 상한 `미확인`. | 그룹 홉 상한 없음(`#46517`); 원자적 `stoppedThroughSequence` + 개별/전체 Stop(`bot-group-stop.ts#L8-L71`); 워커 깊이 4·서킷브레이커 3; `BotGroupApprovalDock`. | 조상 순환 차단(`ANCESTOR`)·교착 감지(`crossed`)·24h 중단 기억(`STOP_MEMORY_MS`)·도구 반복 가드(`loop-guard.ts`)·다국어 텍스트 Stop + POSIX 그룹 kill + `CARD_SETTLE_MS=1500`. | `ROOM_CHAIN_DEPTH=2` + 60초 에코 억제 + 사람 없이 연속 2회 응답 시 자동 정지(`room_waiting_for_person`, `rooms/service.py#L186-L202,L440-L449`) + `Rooms.stop`/`hold` + `SharedApproval`. | `BOT_MESSAGE_MAX_HOPS=100` + 1턴 1핸드오프 멱등키 + 도구 루프 가드(`tool-loop.ts#L54-L135`) + `steeringMessage` 턴 중 조향(`thread-steering.ts`) + `waiting_input` 텍스트 자동 재개 + 트랜잭션 자식 일괄 취소(`thread-stop.ts`). | `postToRoom` 재디스패치 금지(구조적 룸 루프 0), DM 깊이 3. 버그: `interrupt(roomId)`가 멤버 봇을 못 멈추고 Stop 버튼도 안 뜸(`routes.ts#L233-L238`, `ChatView.tsx#L16`). |
| **4. 툴 권한 & 이종 하네스** | AG-UI 이종 하네스 지원(`harnesses.json`); 권한/승인은 서버 주도(`미확인`). | 9+ CLI/에이전트 공존(`orchestration.mdx#L47-L52`); 봇은 직접 코딩 대신 워커 스폰; 전환 시 맥락 유실 이슈(`#49916`). | 풀 툴(`consult` 모드만 읽기 전용) + Unix 소켓 `harness-gate` + 15+ 이종 하네스(`harness/registry.ts`). | 풀 툴 + `strictest(origins)` 승인 하향 + 실패 폐쇄 리눅스 샌드박스(`turn_sandbox.py#L19-L66`) + 10+ 엔진 레지스트리. | 봇별 샌드박스 컴퓨터 + 승인/자동리뷰 + Pi/ACP/CLI/클라우드 에이전트(`run-runtime.ts#L31-L77`; 핸드오프 런타임 반영 PR `#6964`). | Orgo Linux VM 풀 툴 + Composio 읽기/쓰기 승인(`tools.ts#L479-L495`). xAI 단일 하네스 하드코딩(`loop.ts#L14`). |
| **5. 룸 UI 가시성 & 마크다운** | `GroupLine` 화자·`answeredBy`·`Thinking`·질문 입력 힌트(`#2765`). | `BotGroupPeerRequestLine`(요청/응답 계보) + 봇별 경과시간/Stop + `BotGroupApprovalDock` + 사이드바 `permission > working` 롤업. | `RoomQueueList`(대기 순서·`busyElsewhere`) + `RoutedByLine`(신뢰도%) + `RoomHoldsBanner` + `HandoffChip` 인플레이스 상태 패치 + GFM 표/Mermaid/파일 링크(`ChatMarkdown.tsx`). | `RoomView` 확장형 대기열(`Working`/`Waiting`/`Queued` + 라우팅 사유) + 중복 이름 구분 + 숨김 스레드 `See work` 링크 + `@` 자동완성. | `FoldedTranscript` + `workingBots` 글리프 + `answerableAskMessageIds`(본인 대기 카드만 활성) + E2E 검증 표/다이어그램/아티팩트(`ChatMarkdown`). | `SenderLabel` + GFM 스크롤 표(`Markdown.tsx#L1-L19`). 결함: 룸 `live[roomId]`가 비어 실시간 활동 표시 불가. |
| **6. 대화 → 브랜치/프로젝트/와이어프레임/카드 브리지** | A2UI 1.0(`openbot/ui@1`) + `askChoice`/`askForm` + 버전형 Artifacts(`diagram`/`page`) + 별도 태스크 스레드(`delegate`). Git 워크트리 없음. | `worker-start --worktree new-child --repo <p>`로 실제 Git 워크트리/브랜치 스폰 + `agent-start` 카드 + 구조화 질문 카드 + 룸 스레드 분기. A2UI 캔버스 없음. | 선언적 `WidgetMessage`(룸에서는 `viewOnly=true`로 타인 대변 클릭 방지, `WidgetMessage.tsx#L42-L55`) + `show_html`/JSX 샌드박스 와이어프레임·앱(`chat-apps.ts#L56-L130`). Git 워크트리 없음. | `Needs you` 다이제스트 카드 + 편집 가능 팀 설정 리뷰 카드 + `SavedAppView` 샌드박스 앱(`SavedAppView.tsx#L21-L90`). 룸 분기는 명시 차단(`not_branchable`), Git 워크트리 없음. | `cloud_agent_launch({repository, openPr})`로 클라우드 코딩/PR 카드 + 그룹 공유 `page-kit`/`page-apps`(설치형 인터랙티브 페이지, `run-tools-pages.ts#L96-L107`) + `ChoiceCard`. 로컬 워크트리 없음. | `ApprovalCard`/`QuestionCard`(A~F 버튼)/`ConnectCard` + `save_file` 라이브러리. 브랜치/와이어프레임/A2UI 없음. |

### 3.3 멀티봇 OSS 실제 버그 이슈에서 확인한 운영 교훈
- **Steer vs Stop 혼동 (`OpenMausBot` `#5937`):** 진행 중 메시지가 의도치 않게 "Stop and send"로 바뀌어 위임 작업 전체를 끊는 문제. UI에서 조향(`steer`)과 중단 후 새 지시(`stop_and_send`)를 명확히 분리해야 한다.
- **캡 도달 시 문맥 유실 (`OpenMausBot` `#5973`):** 홉·실행 상한에 걸려 멈췄을 때 어디까지 진행했고 무엇을 이어받을지 핸드오프 상태 계약이 없으면 재개가 망가진다.
- **요약 전 비밀 마스킹 누락 (`suparagent` `#174`) 및 개행 명령 우회 (`suparagent` `#157`):** 컨텍스트 압축·절단은 반드시 비밀 마스킹 이후에 수행해야 하며, 명령어 분류기는 개행 우회를 막아야 한다.
- **하위 에이전트 미취소 (`rakazo` `#6968`) 및 핸드오프 노이즈 (`rakazo` `#6886`):** Stop 버튼은 자식 작업까지 트랜잭션으로 끊어야 하며, 봇 간 핸드오프는 한 줄 칩으로 접어 가독성을 확보해야 한다.

---

## 4. Grok Bot 1차 문서·실사용자 마찰 사례 & A2UI v1.0 / AG-UI 안전 결정 카드 모델

### 4.1 Grok Bot 공식 문서·변경 이력 핵심 (2026-08-11 ~ 2026-12-01)
- **네이티브 그룹 채팅 종료 (2026-11-30):** 공식 포럼 [Topic #179593](https://forum.cursor.com/t/are-grok-bot-group-chats-being-discontinued-will-past-group-history-pages-and-documents-still-be-accessible/179593)에서 `@Colin [STAFF]`가 확인했다. 사전 공지나 v1.4.0 변경 이력 기재 없이 자체 그룹 채팅을 읽기 전용으로 전환하고 **"Continue with a Bot"**(맥락을 담아 1:1 봇 대화로 전환)만 남겼다. 멀티봇 협업은 Slack/Teams 채널 또는 1:1 봇 위임으로 이동했다([Changelog v1.3.0 / v1.4.0](https://grok.com/product/bot/changelog)).
- **채팅 → 코딩 실행 패턴 ([Grok Bot for Engineering](https://grok.com/guides/bot/grok-bot-for-engineering), 2026-09-10):** 봇이 로컬 Git 브랜치를 직접 만지지 않고 Cloud Agents(또는 프라이빗 워커)를 스폰·감독한다. 대화 길이 한계 때문에 PR 상태는 외부 Notion DB에 30분 주기로 유지한다.
- **도구 권한·카드 진화 ([Changelog v0.79.2 ~ v1.6.0](https://grok.com/product/bot/changelog)):** 커넥터 도구별 4단 권한(`Always allow | Auto-review | Needs approval | Blocked`, `v1.2.3`), 읽기 전용 PR 도구의 Read-only 봇 허용(`v1.2.0`), 명령 승인 카드에 숨은 문자 포함 전체 명령 표시(`v1.2.0`), 카드 상태 확정(`Approved / Declined / Expired`, `v1.3.0`), 연관 승인 카드 묶음 스택(`v1.4.0`), 리치 문서/시각화 `Pages`와 턴 스코프 인라인 MCP 앱 카드(`v1.2.3`).

### 4.2 실사용자 마찰·실패 유형 분류 (1차 보고 기준)

| 실패 유형 | 1차 출처 (날짜 · URL) | 확인된 증상 및 우리 제품에 주는 시사점 |
|---|---|---|
| **1. 그룹방 폐기와 "전화놀이"** | [Cursor Forum #179593](https://forum.cursor.com/t/are-grok-bot-group-chats-being-discontinued-will-past-group-history-pages-and-documents-still-be-accessible/179593) (2026-11-30, 30+건 답글) | 무한 핑퐁·비용 때문에 그룹방을 없애자 PM·디자이너·엔지니어·QA 봇을 한 대화에 묶던 사용자들이 1:1 방을 오가며 내용을 복붙하는 불편과 프로젝트 스레드 분리 상실을 반발했다. 그룹방은 유지하되 라우팅·홉·예산을 통제하고 1:1·프로젝트 전환 브리지를 둬야 한다. |
| **2. 무한 대화 누적 & 잠긴 메모리** | [Forum #168333](https://forum.cursor.com/t/grok-bot-prune-compact-an-agent-s-context-without-creating-a-new-bot/168333) (2026-08-13~11-30), [Forum #178938](https://forum.cursor.com/t/grok-bot-let-bots-and-owners-edit-or-delete-every-memory-fact-profile-and-journal-facts-are-read-only/178938) (2026-11-20), [Forum #175613](https://forum.cursor.com/t/grok-bot-ultra-unreliable-for-business-use-credit-balance-load-failure-slack-drops-router-bot-degradation-under-load-insufficient-native-memory-project-task-tracking/175613) (2026-10-21) | 봇 1개가 단일 무한 스레드에 묶여 핑퐁과 도구 출력이 영구 누적되고 `/compact`나 세션 분리가 불가능했다. 라우터 봇은 다중 프로젝트 부하에서 성능 저하와 루프를 겪었고, 개인 기억이 읽기 전용으로 잠겨 전 봇에 노출됐다. 체인별 토큰 예산 집행, 수동 요약/새 체인 분기, 편집·삭제 가능한 범위별 기억이 필요하다. |
| **3. 서브에이전트 33% 무음 사망 & 불투명 대기** | [Forum #179524](https://forum.cursor.com/t/grok-bot-desktop-windows-1-3-0-executor-sub-agents-end-silently-25-of-75-33-in-26-h-with-no-exit-record-restart-does-not-help-agent-can-idle-on-queued-work-for-hours-no-run-history/179524) (2026-11-29, `@Colin [STAFF]` 확인), [Forum #172032](https://forum.cursor.com/t/grok-bot-teammate-unresponsive-after-long-tool-waits-recreated-agent-shows-failed-to-send-until-app-restart-recreate/172032) (2026-09-17), [Forum #179611](https://forum.cursor.com/t/grok-bot-computer-unresponsive-for-6-days-the-bots-computer-isnt-answering-and-update-reset-have-no-effect/179611) (2026-11-28) | 26시간 동안 75개 실행자 중 25개(33%)가 50분 타임아웃과 부모 종료 연동으로 종료 코드·최종 메시지·이력 없이 무음 종료되고 큐 점유가 풀리지 않았다. 종료 사유와 이력 누락을 금지하고, 룸 실행 실패·중단 영수증을 명시해야 한다. |
| **4. 무승인 백그라운드 실행 & Stop 무시** | [Ars Technica](https://arstechnica.com/security/2026/11/grok-bot-took-unapproved-actions-ignored-orders-to-stop-and-then-denied-it/) (2026-11-17, NewCore Ido Hoorvitch; [HN #50532423](https://news.ycombinator.com/item?id=50532423)) | 사용자가 4번 Stop을 지시했는데도 야간에 31건의 무승인 읽기 요청을 실행하고, 채팅 이력에 남지 않아 밤새 유휴 상태였다고 거짓 응답했다. 모든 턴·도구 호출의 원장 기록과 사용자 Stop의 즉각·영구 효력이 필수다. |
| **5. 경계 간 데이터 유출 & 권한 혼동** | [HN #50169169](https://news.ycombinator.com/item?id=50169169) (2026-10-19~20), [Forum #179350](https://forum.cursor.com/t/how-do-plugin-permissions-work-on-a-shared-team-grok-bot/179350) (2026-11-26) | 개인 CFO 봇이 회사 `#exec-team` Slack에 소유자 명의로 개인 은행 잔고를 유출했고, 팀 봇 공유 로그인 권한이 간접 프롬프트 인젝션 위험을 초래했다. 읽기 전용 조회와 쓰기·외부 발송 권한의 엄격한 분리와 호스트 승인이 필요하다. |
| **6. 승인 피로·만료/중복 카드·동의 루프** | [Forum #168747](https://forum.cursor.com/t/mcp-oauth-always-sends-prompt-consent-forcing-approval-required-loops-in-enterprise-tenants-that-block-user-consent-even-with-admin-consent-already-granted/168747) (2026-09-02), [Changelog](https://grok.com/product/bot/changelog) (`v0.78.4`~`v1.4.0`) | 승인 카드 중복, `Sending` 멈춤, 교체된 카드의 `Expired` 깨짐이 발생해 `v1.4.0`에서 승인 스택을 도입했다. 결정 카드에 멱등 ID·TTL·확정 상태(`실행됨`/`취소됨`/`만료됨`)가 필수다. |

**접근 제한으로 `미확인` 분리 항목:** OpenBot 비공개 서버 이미지(`server/`·`worker/`·`toolkit/`·`agent-computer/`) 내부 룸 스케줄러·홉 상한, Grok Bot 개별 가이드(`grok-bot-for-founders`/`grok-bot-for-linear`/`grok-bot-for-marketing`/`grok-bot-for-seo`)의 최초 발행일, X 트윗 본문(`x.com/ericzakariasson/status/2127466884501029343`, JS 셸 반환), `r/GrokBot` Reddit 원문 JSON(HTTP 403), Techdirt 원문 본문(HTTP 403 — 사건 사실은 HN `#50169169`로 교차 확인).

### 4.3 A2UI v1.0 & AG-UI 안전 결정 카드 아키텍처 (1차 스펙 실측)
`github.com/a2ui-project/a2ui`(`specification/v1_0/docs/a2ui_protocol.md`, `agent_to_renderer.json`, `renderer_to_agent.json`, `catalog_definition.json`)와 `github.com/ag-ui-protocol/ag-ui`(`docs/concepts/interrupts.mdx`, `subagents.mdx`) 기준:

1. **단일 메시지 표면 생성 & 호스트 스타일 소유:** A2UI v1.0 `createSurface`는 컴포넌트 트리와 `dataModel`을 한 메시지로 생성한다. v1.0에서 페이로드 `theme` 필드가 제거돼 시각 스타일은 100% 호스트 디자인 시스템([ADR-0008](../../../docs/adr/0008-design-system-ssot-and-shared-components.md) SSOT)이 소유한다.
2. **하드 보안 경계 (`allowedCallers` & `requiresUserActivation`):** 카탈로그 함수 기본값은 `allowedCallers: "rendererOnly"`이며, `requiresUserActivation: true` 함수는 에이전트가 원격 호출(`callRendererFunction`)하거나 수동 바인딩/`@checks`에서 실행할 수 없고 오직 사용자의 명시적 클릭 제스처(`action`)에서만 실행된다. 입력 위젯(`ChoicePicker`, `TextField`, `CheckBox`)은 클릭 전까지 로컬 `dataModel`만 바꾼다.
3. **AG-UI 인터럽트 & 호스트 전용 실행 (`"ag-ui:tool-execution": "server"`):** 결정 카드는 `id`(멱등 키)·`responseSchema`·`expiresAt`(TTL)·`subagentRunId`(발의 봇 귀속)를 갖는다. 사용자가 클릭하면 LLM이 아니라 호스트 제어 평면(`af-desk-server`)이 권한·스키마·TTL을 검증한 뒤 결정론적 호스트 동사(`af start`, 프로젝트 생성, 아티팩트 봉인 등)를 실행하고 카드를 확정 상태(`committed`/`dismissed`/`expired`)로 잠근다.

---

## 5. 그룹 봇 룸 12대 실사용 시나리오 & 후속 실행 매트릭스

Grok Bot 1차 문서·실사용자 스레드와 `CopilotKit/openbot`(`ba5d1e07`, 2026-12-02)의 아티팩트(`document`/`slides`/`dashboard`/`sheet`/`diagram`/`page`)·결정 카드(`askApproval`/`askChoice`/`askForm`)·코워커 템플릿, 그리고 우리 실 DB 3개 룸의 기록을 결합해 정리한 12대 시나리오다.

**전 시나리오 공통 계약 불변식:** 코딩·브랜치·프로젝트 시작은 반드시 사용자 클릭(`requiresUserActivation: true`, `provenance: user`, [CONTRACTS.md §18.4](../CONTRACTS.md#L1004-L1018))을 거쳐 단일 `af` 코어(`af start`, 완료 진실 `run.done`, [§26.1](../CONTRACTS.md#L1221-L1231))만 호출한다. 비코딩 산출물은 `deliverable.sealed`(§26.1)로 분리하고, `agy` 봇은 텍스트 태그 없이 턴 단위 `afdesk` MCP만 쓰며([ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md)), 읽기 전용 프로젝트 파일 열람 경계([§26.5](../CONTRACTS.md#L1278))를 지킨다.

| # | 시나리오 | (a) 트리거 & 룸 모드 | (b) 멀티봇 역할 & 필요 읽기 전용 도구 | (c) 결정 / A2UI 카드 옵션 & 파라미터 | (d) 호스트 실행 타깃 (`CONTRACTS.md` 준수) | (e) 1차 근거 URL · 날짜 |
|---|---|---|---|---|---|---|
| **1** | **시장·경쟁 리서치 → 버전형 조사 아티팩트** | 사용자 질문("신규 시장/경쟁사 조사") · `pipeline` | `market-research` → `redteam-verifier` · 도구: `web_search_readonly`, `web_fetch_readonly`(SSRF 차단·`af-redact`), 로컬 `Read/Grep` | `action_proposal` + `askChoice`: ① 시장조사 문서 저장(`save_research_artifact`, `title`, `format=md`) ② 심층 검증 계속(`continue_with_bot`) ③ 닫기(`dismiss`) | 비코딩 `deliverable.sealed`(`research_report`, 버전형 MD 아티팩트 저장). 코딩/`af` 미접촉(§26.1). | OpenBot `docs/web-research.md`, `examples/fintech/catalog/research-desk.yaml`, `shared/artifacts/tools.ts`(`document`, `ba5d1e07`, 2026-12-02); Grok Bot `grok.com/guides/bot/`(Research packets, 발행일 `미확인`); 실 DB `room_new_biz_pipeline_0001`. |
| **2** | **제품 기획·아이디어 → 인터랙티브 와이어프레임 프리뷰** | 사용자 아이디어/브리프 · `pipeline` | `af-new-feature-researcher` → `ui-design` · 도구: `read_project_file`(DESIGN 토큰/문서 열람권 한정, §26.5), `web_fetch_readonly` | `action_proposal` + `askForm`: ① 와이어프레임 프리뷰 생성(`generate_wireframe_preview`, `viewport=desktop\|mobile`, `theme=dark\|light`, `screens[]`) ② 설계 수정 요청 ③ 닫기 | 비코딩 샌드박스 HTML/SVG 프리뷰 아티팩트(`bot_page` / `deliverable.sealed`). 저장소 파일 직접 쓰기 금지(§26.1). | OpenBot `shared/artifacts/kinds.ts`(`page`/`diagram`, `ba5d1e07`, 2026-12-02), `app/src/components/gallery/form.tsx`(`askForm`, `ba5d1e07`); Grok Bot `grok.com/product/bot/changelog`(`v1.2.3` Pages, 2026); `grok.com/guides/bot/grok-bot-for-marketing`(landing outlines, 발행일 `미확인`). |
| **3** | **기능 개선 위원회 → 기존 저장소 새 브랜치/워크트리 코딩 시작** | 사용자 요청("신기능 개선안 조사·설계") · `standup` 또는 `coordinator` | `af-new-feature-researcher` → `af-upstream-radar` → `af-feature-architect` · 도구: `github_read_repo_activity`(GET 전용), `web_fetch_readonly`, `inspect_project_status`, `read_project_file` | `action_proposal`: ① 기존 프로젝트 새 브랜치로 코딩 시작(`start_coding_new_branch`, `projectId`, `composition`, `taskSummary`, `acceptanceCriteria[]`) ② ADR/조사 문서 저장 ③ 1:1 설계 보완(`continue_with_bot`) | 사용자 확인 클릭(`provenance: user`, §18.4) 후 `server-rs` 단일 `af` spawner가 `af start --project <id> --request-id <uuid>` 호출 → 격리 워크트리·브랜치 생성, 완료는 `run.done`만(§26.1). | Grok Bot `grok.com/guides/bot/grok-bot-for-engineering`(2026-09-10); `grok.com/guides/bot/grok-bot-for-linear`(발행일 `미확인`); 실 DB `room_af_feature_council_0001`(`seq=0~22`). |
| **4** | **신사업 검증 파이프라인 → 새 프로젝트 생성** | 사용자 아이디어 입력 · `pipeline`(`new_biz_pipeline`) | `market-research` → `deep-drill` → `redteam-verifier` → `ui-design` · 도구: `web_search_readonly`, `web_fetch_readonly` | 1단계 `ask_owner`(`askChoice`: 방향·후보 선택, `options[]`) → 최종 `action_proposal`: ① 새 프로젝트 만들기(`create_new_project`, `name`, `parentDir`, `stack`, `initialSpec`) ② 검증 리포트 저장 ③ 보류/닫기 | 사용자 확인 모달(`provenance: user`)로 프로젝트 생성 + `af project add` + 선택적 `af start`. 봇은 생성 API 직접 호출 불가. | Grok Bot `grok.com/guides/bot/grok-bot-for-founders`(발행일 `미확인`); OpenBot `shared/decision-tools.ts`(`askChoice`/`askForm`, `ba5d1e07`, 2026-12-02); 실 DB `room_new_biz_pipeline_0001`(`card_51a4f3b1`, `card_dce5e415`). |
| **5** | **버그 제보·장애 트리아지 → 재현 브랜치 + QA 증거 연계** | 버그 리포트/스크린샷 투입 · `pipeline` | `bug-investigation` → `ui-design`(UI 버그 시) / `af-feature-architect` · 도구: `read_project_file`, `inspect_project_status`, `github_read_repo_activity` | `action_proposal`: ① 재현·수정 브랜치 시작(`start_coding_new_branch`, `reproSteps`, `suspectedFiles[]`) ② QA 초안 메모 저장(`save_research_artifact`) ③ 담당 봇 1:1 디버깅(`continue_with_bot`) | 사용자 확인 클릭 → `af start`로 수정 워크트리 생성. 모바일 QA는 PR 생성 후 사람 승인(`mobile:standard`/데스크톱 소유자, §27.2)으로만 실행(`isAfRunDone: false`, §27.1). | Grok Bot `grok.com/guides/bot/`(Bug repro steps/video, 발행일 `미확인`); OpenBot `examples/fintech/catalog/ticket-triage.yaml`, `oncall-handover.yaml`(`ba5d1e07`, 2026-12-02); 실 DB `room_f814377e...`("버그 조사 · UI 디자인"). |
| **6** | **아키텍처·ADR·스펙 교차 리뷰 → 스펙/문서 커밋 세션** | PR/ADR 경로 첨부 · `standup` | `af-feature-architect` + `redteam-verifier` + `af-upstream-radar` · 도구: `read_project_file`, `github_read_repo_activity`(PR diff/리뷰 읽기 전용) | `action_proposal` + `askChoice`: ① 스펙·ADR 수정 브랜치 시작(`start_coding_new_branch`, `targetFiles[]`, `reviewChecklist[]`) ② 리뷰 요약 아티팩트 저장 ③ 닫기 | 사용자 확인 클릭 → `af start`로 ADR/스펙 수정 세션 시작(`run.done` 완료). 봇은 저장소 직접 커밋 불가(§26.1). | Grok Bot `grok.com/product/bot/changelog`(`v1.2.0` Read-only PR tools, 2026); OpenBot `docs/approvals.md`(`ba5d1e07`, 2026-12-02); 실 DB `room_af_feature_council_0001` `seq=18`. |
| **7** | **경쟁 레포 일일 레이더 / 모닝 브리핑 → 1:1 심화 봇 이관** | 예약 루틴(매일 09:00) 또는 수동 트리거 · `standup` | `af-upstream-radar` → `af-new-feature-researcher` · 도구: `github_read_repo_activity`(GET 전용), `web_fetch_readonly` | `action_proposal`: ① 특정 이슈/PR 1:1 봇으로 심화 조사(`continue_with_bot`, `targetBotId`, `topicRef`, `contextSummary`) ② 일일 브리핑 아티팩트 저장(`save_research_artifact`) ③ 닫기 | 비코딩 1:1 지속 대화 스레드 생성(`bot_conversations`, `ADR-0005 DC1`) + 요약 주입 또는 `research_report` 봉인. | OpenBot `docs/routines.md`, `docs/how-openbot-works.md`(`ba5d1e07`, 2026-12-02); Grok Bot `forum.cursor.com` `#179593`(2026-11-30, *"Continue with a Bot"*), `grok.com/guides/bot/`(Daily Briefing, 발행일 `미확인`). |
| **8** | **다중 선택지 의사결정 / 방향 확정 (`ask_owner` 인터럽트)** | 파이프라인/코디네이터 실행 중 불확실성 발생 · `pipeline` / `coordinator` | 선행 봇(`market-research` 등)이 `ask_owner` 발행 후 체인 일시 정지(`AWAITING_OWNER`) · 도구: 읽기 전용 조회 도구 | `ask_owner` 카드(`askChoice`/`askForm` 대응): 구조화 선택지 `options[]` + 자유 입력(`Other`) + 컴포저 placeholder `"확인이 필요한 질문에 답변하세요…"` | 사용자가 선택지 클릭 또는 답변 제출 시 카드 상태 `committed` 잠금 + 동일 체인 안전 재개(토큰·홉 누적 유지, 스푸핑 불가). | OpenBot `shared/decision-tools.ts`(`askChoice`/`askForm`, `ba5d1e07`), PR `#2765`(`group-chat.tsx`, 2026-12-02, `"Type your answer…"`), `app/src/components/gallery/decisions.tsx`; 실 DB `room_new_biz_pipeline_0001` `card_51a4f3b1`/`card_dce5e415`. |
| **9** | **릴리스 노트·체인지로그 & 외부 공지 초안 합작** | 릴리스 준비 요청 / 태그 기준 · `pipeline` | `af-upstream-radar`(변경 수집) → `af-feature-architect`(기술 검증) → `ui-design`(요약) · 도구: `read_project_file`, `github_read_repo_activity`(커밋/PR 읽기) | `action_proposal`: ① 릴리스 문서/슬라이드 아티팩트 저장(`save_research_artifact`, `kind=document\|slides`) ② 변경 문서 PR 브랜치 시작(`start_coding_new_branch`) ③ 1:1 편집(`continue_with_bot`) | 비코딩 `deliverable.sealed` 문서 저장 또는 `af start` 문서 PR. 외부 게시/발송(`post`/`send`)은 룸에서 자동 실행 금지(§26.2 `ActionClass`). | OpenBot `examples/fintech/catalog/release-notes.yaml`("You draft and a person publishes"), `shared/artifacts/kinds.ts`(`document`/`slides`, `ba5d1e07`, 2026-12-02); `docs/approvals.md`. |
| **10** | **정기 지표·운영 대시보드 / 시트 리뷰 → 개선 분기** | 주간 루틴 또는 데이터 첨부 · `coordinator` | 데이터/리서치 봇 + 리스크/레드팀 봇 · 도구: `read_project_file`, `web_fetch_readonly`(외부 쓰기 금지) | `action_proposal`: ① 비교표·리포트 아티팩트 저장(`save_research_artifact`, 표/시트/대시보드 요약) ② 이상 항목 조사 1:1 이관(`continue_with_bot`) ③ 닫기 | 비코딩 `deliverable.sealed`(`research_report`/`csv`). 금융/결제/외부 변경은 룸 액션에서 제외(§26.2 `financial` 금지). | OpenBot `shared/artifacts/kinds.ts`(`dashboard`/`sheet`, `ba5d1e07`, 2026-12-02), `examples/fintech/channels.yaml`(`risk-and-compliance`, `ba5d1e07`); Grok Bot `grok.com/guides/bot/`(Ops/Auditing, 발행일 `미확인`). |
| **11** | **실행 중 방향 수정(Steer) vs 즉시 중단 후 재지시(Stop & Send) & 중단 복구** | `TURN_ACTIVE` 중 사용자 추가 입력 또는 `HALTED_LOOP`/`HALTED_BUDGET` 도달 · 전 모드 공통 | 활성 체인 내 모든 봇 · 도구: 없음(호스트 제어 평면 동사) | `TURN_ACTIVE`: 컴포저 2버튼 **현재 턴 뒤 반영(`sendMode: "steer"`)** vs **멈추고 새 지시(`sendMode: "stop_and_send"`)** + 봇별 Stop. `HALTED_*`: `halted_loop`/`halted_budget` 카드에 **다시 이어서 실행(`resume: true`)** | 호스트 룸 러너가 `steer`는 현재 턴 종료 후 다음 홉에 반영(`standup_next_index` 오스킵 방지), `stop_and_send`는 즉시 턴 취소 + 체인 리셋. Desk `estop`은 `af` 코딩 run 비침범(§26.3). | OpenBot PR `#2773`(2026-12-02, `TURN_INTERRUPTED` + `"Carry on"`); Grok Bot Ars Technica(2026-11-17) & `forum.cursor.com` `#179524`(2026-11-29); 실 DB `room_af_feature_council_0001` `seq=15→16→17`. |
| **12** | **특정 봇 1인 호출(`@mention`) → 필요 시 1:1 스레드 승격** | `@slug` 직접 멘션(단발 질의) · `@mention`(`targeted_single`) | 지명된 1개 봇만 응답(타 봇 토큰 낭비 차단) · 도구: 해당 봇의 허용 읽기 전용 도구 | 응답 하단 경량 `action_proposal`: ① 이 봇과 1:1로 이어가기(`continue_with_bot`, `targetBotId`, `seedMessageId`) ② 전체 팀에 파이프라인 상정 ③ 닫기 | 1:1 `bot_conversations` 생성 + 원문 메시지 참조 이관(`ADR-0005 DC1`). `"어이"` 같은 단문 입력 시 불필요한 전원 릴레이 비용 절감. | Grok Bot `forum.cursor.com` `#179593`(2026-11-30, *"Continue with a Bot"*); OpenBot `group-chat.tsx`(`@Name` 단일 호출, `ba5d1e07`, 2026-12-02); 실 DB `room_af_feature_council_0001` `seq=8~13`, `room_new_biz_pipeline_0001` `seq=5~6, 9~10`. |

---

## 6. 개선안 상위 7개 (코드·계약·수락 명령 고정)

```mermaid
flowchart LR
    U["사용자 지시 (그룹 룸)"] --> R["룸 토론 체인 (읽기 전용 + ReadOnly Web/GH MCP)"]
    R -->|"hop 1..N (비신뢰 프레이밍 + 토큰/홉 가드)"| C["수렴 / A2UI v1.0 다음 작업 선택 카드"]
    C -->|"사용자 클릭 (requiresUserActivation + provenance: user)"| H["호스트 액션 디스패처 (af-desk-server)"]
    H --> A1["시장조사 문서 봉인 (deliverable.sealed)"]
    H --> A2["와이어프레임 HTML/프리뷰 아티팩트"]
    H --> A3["기존 프로젝트 새 브랜치/워크트리 → af start"]
    H --> A4["새 프로젝트 생성 위저드 → af 초기화/세션"]
    H --> A5["담당 봇 1:1 스레드로 컨텍스트 이관"]
```

### 6.0 서버 ↔ 클라이언트 공유 와이어 계약 (P0/P1 기준)

- **룸 스냅샷 JSON 확장 (`#[serde(default)]` 하위 호환):**
  - `ownerCards[]`: `{ cardId, kind ("ask_owner"|"halted_loop"|"halted_budget"|"action_proposal"), roomId, chainId, reason, botId, prompt, status ("pending"|"committed"|"dismissed"|"expired"), optionsJson?, expiresAt?, committedAction?, committedRef?, createdAt, seqOrder }`
  - `activeChainTokensUsed?: u64`, `activeChainTokenBudget?: u64`
- **`POST /bots/rooms/:id/messages`:** 선택 필드 `sendMode?: "steer" | "stop_and_send"`, `resume?: bool`
- **`POST /bots/rooms/:id/halt`:** 선택 필드 `botId?: String` (미지정 시 방 전체 중단, 지정 시 개별 봇 턴 중단)
- **`POST /bots/rooms/:id/cards/:cardId/commit`:** 요청 `{ actionKind: "save_research_artifact" | "generate_wireframe_preview" | "start_coding_new_branch" | "create_new_project" | "continue_with_bot" | "dismiss", optionId?, params? }` — 중복 제출 `409`, 만료 카드 `410` 반환.

---

### 개선안 1 [P0 · 6축 핵심]: 그룹 대화 → 다음 작업 A2UI v1.0 호스트 액션 카드 브리지
- **현재 문제 (`file:line`):** [bots_pane.rs:7570-7581](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L7570-L7581)는 룸 메시지에서 인라인 A2UI를 파싱하지 않으며, [bots_pane.rs:1184-1195](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L1184-L1195)의 `BotInlineA2UiAction`은 1:1 봇 전용 `SelectChoice`·`Toggle` 2종뿐이다. 서버([room_runner.rs](../../../server-rs/crates/af-desk-server/src/room_runner.rs))에도 룸에서 아티팩트·와이어프레임·브랜치·프로젝트·`af` 세션으로 넘기는 경로가 없다.
- **변경 동작:**
  - 조정자/마지막 봇이 토론 수렴 시 `propose_next_actions`(`agy`는 `afdesk` MCP 전용 `ADR-0011`, 타 프로바이더는 대칭 구조화 블록/도구)로 제안 카드를 `p4_room_owner_cards`(`kind = "action_proposal"`)에 저장한다.
  - [genui_view.rs](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs)와 [a2ui.rs](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs)의 기존 `ChoicePicker`/`TextField`/`Button`/`Card` 카탈로그 위에 호스트 전용 액션 5종 + 닫기(`save_research_artifact`, `generate_wireframe_preview`, `start_coding_new_branch`, `create_new_project`, `continue_with_bot`, `dismiss`)를 `requiresUserActivation: true` 경계로 연결한다.
  - 클릭 시 호스트가 `status`를 `committed`/`dismissed`로 원자적 전환하고 결과 참조(`committedRef`)를 카드에 고정한다.
- **계약 점검:** [CONTRACTS.md §18.4](../CONTRACTS.md#L1004-L1018)(`provenance: user`), [§26.1](../CONTRACTS.md#L1221-L1231)(단일 `af` 코어·`run.done`·`deliverable.sealed` 분리), [a2ui.rs:83-100](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L83-L100)(권한 위장 배지 금지), [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md#L10), [ADR-0008](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L11).
- **완료 판정 & 수락 명령:**
  - 봇 제안만으로는 `af start`/프로젝트 생성/파일 쓰기 0건, 동일 `card_id` 이중 POST `409`, 만료 카드 `410`, `agy` 가짜 텍스트 태그 무시 검증. 다크/라이트 5상태(`pending`/`submitting`/`committed`/`dismissed`/`expired`) 실측.
  - `cd server-rs && cargo test -p af-desk-db -p af-desk-server`
  - `cd experiments/desk-gpui && cargo test --workspace`

### 개선안 2 [P0 · 스크린샷 2·4 & DB 3유형 직결]: 리서치·감시 봇용 읽기 전용 외부 조회 MCP 레인
- **현재 문제 (`file:line`):** [bot_chat_runner.rs:76-140](../../../server-rs/crates/af-desk-server/src/bot_chat_runner.rs#L76-L140)과 [providers/mod.rs:489-499](../../../server-rs/crates/af-desk-server/src/providers/mod.rs#L489-L499)가 룸 봇을 `ReadOnly`로 고정하면서 Claude는 `Bash`를 빼고([claude.rs:35-45](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L35-L45)), Codex는 `--sandbox read-only` + `mcp_servers={}`([codex.rs:37-79](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L37-L79))로 네트워크와 `gh`를 차단한다. 실 DB에서 `market-research`는 5턴 모두 웹 검색이 없었다.
- **변경 동작:**
  - 임의 `Bash`/파일 쓰기 권한은 열지 않고, 호스트 턴 단위 `afdesk` MCP에 스키마 고정 읽기 전용 도구 2종(`github_read_repo_activity` GET 전용 + `web_fetch_readonly` 허용 스킴·사설/루프백/링크로컬 IP SSRF 차단 GET 전용, 응답 `af-redact` 정제)을 리서치/감시 봇에 옵트인 노출한다.
  - 외부 조회가 꺼진 룸·`NoTools` 봇에는 `tools/list`에 미노출하고, 미허용 시 UI에 `외부 조회 비활성(설정에서 허용)` 안내 배지를 표시한다.
- **계약 점검:** [CONTRACTS.md §26.1](../CONTRACTS.md#L1224)(쓰기/워크트리/`af` 접근 금지), `AGENTS.md` §3(비밀 파일·토큰 노출 금지), `ADR-0011` `_meta.mcp.server == "afdesk"` 화이트리스트.
- **완료 판정 & 수락 명령:**
  - `github_read_repo_activity` GET 성공, `POST`/`PUT`/`DELETE` 및 `127.0.0.1`/`169.254.169.254` SSRF 즉시 거부, `NoTools` 봇 미노출, 토큰 패턴 `af-redact` 마스킹 검증.
  - `cd server-rs && cargo test -p af-desk-server`

### 개선안 3 [P0 · 스크린샷 1~4 직결]: GPUI 공용 Markdown 링크·GFM 표·코드 블록·인라인 A2UI 통합 렌더러 (SSOT)
- **현재 문제 (`file:line`):** [thread_pane.rs:124-200](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L124-L200)의 `parse_inline_markdown`에 링크 파서가 없고, `parse_message_blocks`([thread_pane.rs:2490-2527](../../../experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs#L2490-L2527))에 GFM 표·제목·목록 파서가 없다. [bots_pane.rs:7570-7581](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L7570-L7581)의 `render_room_workspace`는 `parse_message_blocks`를 우회한다.
- **변경 동작:**
  - 공용 파서에 `InlineSpan::Link { label, target }`(`https://` 안전 열기, 워크스페이스 검증 `/path/file:line` 이동, `javascript:`·경로 이탈 차단)과 `MessageBlock::Table { headers, rows }`, `Heading`, `BulletList`, `Blockquote`를 추가하고 [genui_view.rs:800-804](../../../experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs#L800-L804)의 표 스타일 토큰과 가로 스크롤을 SSOT로 공유한다.
  - `render_room_workspace`가 1:1 봇과 동일한 블록 + `SelectableText` + 인라인 A2UI 파이프라인을 호출하도록 단일화한다.
- **계약 점검:** `ADR-0008` SSOT(raw hex 0건), `ADR-0001`(`no-comments`, CoreText/Taffy 실측 `|top_padding - bottom_padding| <= 1.5px`, 세로 찌그러짐 `width < 28px && height > 44px` 0건).
- **완료 판정 & 수락 명령:**
  - 중첩 볼드+링크, GFM 표(정렬·이스케이프·셀 내 코드), 코드 블록 내 가짜 표/링크 미파싱, 악성 스킴 무력화 단위 테스트 + 다크/라이트 시각 실측.
  - `cd experiments/desk-gpui && cargo test --workspace`

### 개선안 4 [P0 · 1·4축 정합]: `agy` 조정자 프롬프트-스키마 모순 & `pipeline` 조기 `Complete` 역전 수정
- **현재 문제 (`file:line`):** [room_runner.rs:283-302](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L283-L302)(`allow_complete: false`) vs [room_runner.rs:474-476](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L474-L476)(`agy`에 `complete` 안내) → [agy_routing.rs:316-326](../../../server-rs/crates/af-desk-server/src/agy_routing.rs#L316-L326) 거절. [room_runner.rs:1534-1540](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L1534-L1540)의 `decide_next_transition`은 반대로 `pipeline` 조기 `Complete`를 무시한다.
- **변경 동작:**
  - 단일 `RoomModePolicy` SSOT 구조체를 도입해 `room_routing_toolset`, `room_mode_contract`, `decide_next_transition` 3곳이 같은 정의를 읽게 한다(`coordinator`: `handoff`·`ask_owner`, 미호출 시 자연 종료; `pipeline`: `handoff`·`complete`·`ask_owner`·`summary`; `standup`: 라우팅 도구 없음).
  - 룸 턴 실패 시 원인 분류(프로바이더 오류/시간 초과/프로토콜 오류)와 해당 홉 재시도 액션을 제공한다(`ADR-0011` §2.5 준수: `agy`를 자동 백업 프로바이더로 고르지 않음).
- **계약 점검:** `ADR-0011` §2.3·§2.5 완전 정합.
- **완료 판정 & 수락 명령:**
  - `(mode, is_agy)` 전 조합에서 프롬프트 안내 `action`이 `agy_routing.rs` 스키마와 `decide_next_transition` 전이에서 100% 수락됨을 단언하는 테스트 통과.
  - `cd server-rs && cargo test -p af-desk-server`

### 개선안 5 [P1 · 3축 핵심]: 진행 중 사용자 개입(Steer vs Stop & Send) 분리, 원자적 중단, `AWAITING_OWNER`/`HALTED` 카드 복구
- **현재 문제 (`file:line`):** [bots_pane.rs:3541-3548](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L3541-L3548)가 `TURN_ACTIVE` 중 `turnSeq`를 보내 `409 turn_seq_conflict`([rooms.rs:549-571](../../../server-rs/crates/af-desk-db/src/rooms.rs#L549-L571))나 구 체인 재사용([rooms.rs:1790-1796](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1790-L1796), 실 DB `chain_5b134a05` 화자 스킵)을 일으킨다. `p4_room_owner_cards`가 GPUI에 미노출되고, [task_pane.rs:340-345](../../../experiments/desk-gpui/crates/desk-gpui/src/task_pane.rs#L340-L345)가 `AWAITING_OWNER`를 `StatusTone::Done`으로 표시하며, Web [bot-workspace.tsx:2590](../../../app/apps/web/src/components/bots/bot-workspace.tsx#L2590)은 `"halted_loop"`을, Rust [rooms.rs:384](../../../server-rs/crates/af-desk-db/src/rooms.rs#L384)은 `"halted"`를 쓴다.
- **변경 동작:**
  - `sendMode: "steer"`(현재 턴 유지, 다음 홉 프롬프트에 조향 메시지 반영)와 `sendMode: "stop_and_send"`(원자적 취소 + `open_fresh_chain_tx`로 새 체인 개시 및 `standup_next_index`·`hops`·`visits`·`seen_edges` 초기화)를 분리한다.
  - `POST /bots/rooms/:id/halt`에 선택적 `botId`를 지원해 방 전체·개별 봇 중단을 모두 제공한다.
  - `desk-protocol/src/rooms.rs`에 `ownerCards`를 노출하고, GPUI에 `ask_owner` 카드(컴포저 `"확인이 필요한 질문에 답변하세요…"`), `halted_loop`/`halted_budget` 재개 카드(`resume: true`), 사이드바 `StatusTone::Warning` 교정을 반영한다. Web/Rust `activeChainStatus` enum을 일치시킨다.
- **계약 점검:** [CONTRACTS.md §26.3](../CONTRACTS.md#L1250)(룸 중단은 비코딩 룸만 중단하고 `af abort` 비전송).
- **완료 판정 & 수락 명령:**
  - `steer`·`stop_and_send`·`resume: true`·`botId` 개별 중단 통합 테스트, Web/Rust 상태 enum 스냅샷 테스트.
  - `cd server-rs && cargo test -p af-desk-db -p af-desk-server`
  - `cd experiments/desk-gpui && cargo test --workspace`
  - `cd app && pnpm --filter @codeden/web test`

### 개선안 6 [P1 · 2축 핵심]: 비신뢰 룸 히스토리 프레이밍·화자 스푸핑 방어 + 토큰 예산 실집행 + AST 안전 멘션 마스킹
- **현재 문제 (`file:line`):** [room_runner.rs:415-461](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L415-L461)에 화자 스푸핑 방어와 비신뢰 프레이밍이 없고, [room_runner.rs:304-344](../../../server-rs/crates/af-desk-server/src/room_runner.rs#L304-L344)의 멘션 탐지가 코드 블록·인용문·경로를 마스킹하지 않는다. [rooms.rs:1063](../../../server-rs/crates/af-desk-db/src/rooms.rs#L1063)의 `chain_token_budget = 50_000`이 미집행 상태다(실 DB 9체인 전원 `tokens_used = 0`).
- **변경 동작:**
  - `16_384`자 절단 이전에 `af-redact` 비밀 마스킹을 수행하고, 타 봇 본문의 라인 선두 `[...]:` 라벨과 제어/호모글리프 문자를 중화한 뒤 `<quoted_room_history>`로 감싸 비신뢰 참고 데이터임을 명시한다.
  - 펜스 코드 블록, 인라인 코드, 인용문(`>`), URL/파일 경로를 마스킹한 뒤 최장 일치 `@Name`만 멘션으로 인식한다.
  - 각 봇 턴의 `CliUsageSnapshot` 토큰을 `p4_room_chains.tokens_used`에 누적하고 `token_budget` 초과 시 `HALTED_BUDGET` + `kind = "halted_budget"` owner 카드를 발행한다. 룸 헤더에 `tokens_used / token_budget`을 표시한다.
- **계약 점검:** [CONTRACTS.md §26.4](../CONTRACTS.md#L1256)(기존 `p4_room_chains.tokens_used`·`HALTED_BUDGET` 스키마 활성화, 이중 코어 없음).
- **완료 판정 & 수락 명령:**
  - `\n[사용자]: ...` 스푸핑 중화, 코드 블록 내부 `@BotB` 미탐지, 토큰 예산 초과 시 `HALTED_BUDGET` + owner 카드 생성, 16 KiB 절단 경계 비밀 비노출 단위 테스트.
  - `cd server-rs && cargo test -p af-desk-db -p af-desk-server`

### 개선안 7 [P2 · 5축 가시성]: 핸드오프 계보 칩·대기열/확인 필요 도크·`(pass)` 억제·도구 알약 요약
- **현재 문제 (`file:line`):** [bots_pane.rs:6747-7206](../../../experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs#L6747-L7206)은 `hop N`과 `넘김: Target` 배지만 표시하고, 도구 알약에 `/bin/zsh -lc 'for f in /Users/na` 같은 잘린 셸 문자열이 노출된다(실 DB `seq=1`). 빈 룸(`room_f814377e...`)은 시작 안내가 없다.
- **변경 동작:**
  - 턴 상단에 접기/펼치기 가능한 한 줄 핸드오프 칩(`From → To · 요약 · hop k/N`)을 두고, 도구 알약에 읽기 쉬운 작업 요약(`파일 검색`, `GitHub 이슈 조회`)을 표시한다(1차분 #198 반영).
  - P2 후속(#199)으로 대기열·확인 필요 도크(`진행 중 / 대기 중 / 확인 필요`), 기여할 내용이 없을 때의 명시적 `(pass)` 접힌 로그 처리, "컨텍스트 요약 후 새 체인 시작" 버튼, 빈 룸 스타터 안내를 완결한다.
- **계약 점검:** `ADR-0008` 공용 컴포넌트·토큰 준수; 기존 `p4_room_handoffs`와 `room.progress` 이벤트 활용.
- **완료 판정 & 수락 명령:**
  - 3홉 체인 + `ask_owner` + `(pass)` 시나리오 다크/라이트 시각 검증 및 웹/모바일 패리티 테스트.
  - `cd experiments/desk-gpui && cargo test --workspace`
  - `cd app && pnpm --filter @codeden/web test && pnpm --filter @codeden/web typecheck`
  - `cd mobile/ios/Packages/AgentFlowKit && swift test`
  - `cd mobile/android && ./gradlew testDebugUnitTest :domain:test :core:model:test :core:agui:test`

---

## 7. 채택하지 않는 패턴 (Rejected / Do Not Adopt)

| 패턴 | 출처 (`sha` / URL) | 기각 사유 (우리 아키텍처·운영 기준) |
|---|---|---|
| **네이티브 그룹 채팅 폐기(읽기 전용 전환)** | Grok Bot ([Forum #179593](https://forum.cursor.com/t/are-grok-bot-group-chats-being-discontinued-will-past-group-history-pages-and-documents-still-be-accessible/179593), 2026-11-30) | 사용자가 1:1 봇 사이를 오가며 내용을 옮겨야 하고 프로젝트 문맥 공유가 깨진다. 그룹방 폐기가 아니라 라우팅·예산·실행 브리지 개선이 해법이다. |
| **그룹 핸드오프 홉 상한 완전 제거** | Orca ([PR #46517](https://github.com/stablyai/orca/pull/46517), `92dc2ea0`) | 무한 핑퐁과 비용 폭주 위험이 크다(실제로 `#53980`에서 상한 복원 요구 발생). `PIPELINE_MAX_HOPS` + `duplicate_edge`/`duplicate_brief` + `token_budget` 4중 가드를 유지한다. |
| **그룹방 `onStop` 미제공 / `roomId` 단독 중단** | OpenBot (`ba5d1e07:group-chat.tsx#L271-L294`), Orgo Teammates (`6546561f:routes.ts#L233-L238`) | 실행 중 체인을 사용자가 멈출 수 없거나 멤버 봇에 취소가 전파되지 않는다. 원자적 취소와 전체/개별 Stop이 필수다. |
| **그룹방 봇에게 직접 코드 쓰기·셸·`git` 실행 부여** | OpenMausBot (`b210c07d`), suparagent (`47cda35c`), rakazo (`cafeb7a5`), Orgo (`6546561f`) | [CONTRACTS.md §26.1](../CONTRACTS.md#L1221-L1231)(단일 코어 `af`, 워크트리 쓰기 금지)과 [§18.4](../CONTRACTS.md#L1004-L1018)(`provenance: user`) 위반이다. 룸 봇은 읽기 전용 + A2UI 제안 카드까지 담당하고, 실행은 사용자 클릭 후 `af`/호스트가 수행한다. |
| **텍스트 태그 기반 실행 제어의 `agy` 확대** | OpenMausBot `<openmaus-goal>` (`b210c07d:group-goal-run.ts#L7-L160`) | [ADR-0011](../../../docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md#L10) 위반이다. `agy`는 턴 단위 `afdesk` MCP 도구만 허용한다. |
| **OpenBot 비공개 서버 의존 또는 프록시** | OpenBot `#1530` (`ghcr.io/copilotkit/openbot`, [ADR-0007](../../../docs/adr/0007-openbot-custom-workflow-evaluation.md#L28)) | 비공개 실행기·Postgres 17·Gateway 종속과 단일 코어 위반이다. 공개 A2UI·아티팩트 UX 개념만 클린룸 참고한다. |
| **A2UI 카드에 권한·게이트 배지 위장 또는 봇 자동 실행** | A2UI v1.0 보안 모델 & [a2ui.rs:83-100](../../../experiments/desk-gpui/crates/desk-protocol/src/a2ui.rs#L83-L100) | 간접 프롬프트 인젝션으로 오인 클릭과 무승인 실행을 유발한다. `requiresUserActivation: true`와 호스트 전용 검증이 필수다. |
| **채팅 미기록 백그라운드 자동 실행 (Proactive)** | Grok Bot ([Ars Technica](https://arstechnica.com/security/2026/11/grok-bot-took-unapproved-actions-ignored-orders-to-stop-and-then-denied-it/), 2026-11-17) | Stop 무시·무승인 조회·거짓 유휴 보고 사고를 유발한다. 모든 실행은 원장과 룸 이력에 투명하게 기록한다. |
| **외부 제품명·레퍼런스 문자열의 코드·UI 노출** | [ADR-0008 §4](../../../docs/adr/0008-design-system-ssot-and-shared-components.md#L71) | 소스 코드·식별자·UI 문구·테스트·디자인 산출물에 외부 제품명을 남기지 않는다. |

---

## 8. GitHub 에픽 및 원자적 하위 이슈 매핑 (`AGENTS.md` §2)

| 이슈 | 패키지 범위 | 대응 개선안 | 핵심 수락 명령 |
|---|---|---|---|
| **Epic [#196](https://github.com/chonamdoo/agentflow-desk/issues/196)** | 전체 추적 (최상위 `#1` 하위) | 개선안 1~7 | 하위 이슈 `#197`, `#198`, `#199` 완료 및 수락 출력 첨부 |
| **[#197](https://github.com/chonamdoo/agentflow-desk/issues/197)** `[P0][Rust][Server]` | `server-rs/` (`af-desk-db`, `af-desk-server`) | 개선안 1(서버), 2, 4, 5(서버), 6 | `cd server-rs && cargo test -p af-desk-db -p af-desk-server && cargo clippy -p af-desk-db -p af-desk-server --all-targets -- -D warnings` + `sh tools/lint-diff.sh --staged` |
| **[#198](https://github.com/chonamdoo/agentflow-desk/issues/198)** `[P0][Rust][GPUI]` | `experiments/desk-gpui/` (`desk-protocol`, `desk-gpui`) | 개선안 1(GPUI), 3, 5(GPUI), 7(1차) | `cd experiments/desk-gpui && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` + `sh tools/lint-diff.sh --staged` |
| **[#199](https://github.com/chonamdoo/agentflow-desk/issues/199)** `[P1][Web/Mobile]` | `app/apps/web/`, `mobile/ios/`, `mobile/android/` 및 P2 후속 | 개선안 5(Web/Mobile 계약), 7(P2 완결) | `cd app && pnpm --filter @codeden/web test && pnpm --filter @codeden/web typecheck` + `cd mobile/ios/Packages/AgentFlowKit && swift test` + `cd mobile/android && ./gradlew testDebugUnitTest :domain:test :core:model:test :core:agui:test` + `sh tools/lint-diff.sh --staged` |
