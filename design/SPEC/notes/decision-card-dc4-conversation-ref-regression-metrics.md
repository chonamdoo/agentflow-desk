# 결정 카드: 회귀 시나리오 세트·대화 맥락 근거 `conversation_ref`·선택 지표·부정형 지침 개선 (`dc4`)

- 작성: 2026-12-09, 2라운드 리뷰 반영판. 이슈 #618, PR #627. 설계 변경 절차(`IMPLEMENTER-GUIDE.md` §8). 선행 설계: [`evidence-decision-cards.md`](evidence-decision-cards.md)(`dc1`·`dc2`), [`decision-card-core-grounding-a2ui.md`](decision-card-core-grounding-a2ui.md)(`dc3`). `dc3`는 `origin/main` `7ce12ef4c`에 병합돼 있고 이 문서의 관측은 그 커밋 기준이다.
- 사람 결정: 소유자가 #618의 네 항목과 진행 순서 2 → 1 → 3 → 4를 승인했다(2026-12-09). 소유자가 §9의 세 결정을 확정했다(2026-12-09): `messageId` 선택(D2), 고정 안내 문구 변경, 기준선 대기 없는 지침 변경(G-a). 이 PR이 `CONTRACTS.md` §26.8(2·5·11·12항)과 공용 픽스처를 함께 바꾼다.
- 모델: 중단 절차·관문 상태 기계와 무관한 저장·검증·렌더 경로 변경이라 `design/model/`로 나타낼 수 없다(`dc3` 문서 머리말과 같은 사유). 재현은 §3의 여정 명령과 §7의 시험 표로 대신한다.
- 표기: 확인한 `파일:라인`만 사실로 쓴다. 확인하지 못한 것은 `[미확인]`, 확인한 사실에서 이끌어 낸 판단은 `[판단]`, 계산한 값은 `[계산값]`이다.
- 1·2라운드 리뷰(Opus·Neon) 지적을 모두 반영했다. 반영 내역은 PR 본문의 finding → 변경 표에 있다. 2라운드에서 정한 것: 모든 패키지 PR은 병합 뒤에도 워크스페이스가 컴파일돼야 한다(§8 불변식), 세션 `TurnOrigin` 호출자는 전부 열거했다(§4.3.1), 클라이언트는 저장 규칙만 적용한다(§4.1·§4.5), 퍼지 경합을 읽기 제외와 완료 시 재적용으로 닫았다(§4.6), 지표 계약을 단위까지 고정했다(§5.1).

2026-12-12 갱신 (#754). 아래의 룸 태그 경로는 당시 설계 기록이다. 현재 세 프로바이더는 룸 제안을 `propose_next_actions`로 전달한다. [현재 결정 카드 계약 §26.8](../CONTRACTS.md#268-근거-기반-결정-카드-evidence-based-decision-cards)

## 0. 요약

1. 회귀 시나리오는 기존 여정 러너(`af-journey-runner`)의 가짜 프로바이더 대본(`fakeScript`)으로 만든다. 파일 3개(`r01` 선택지가 아닌 답변, `r02` 근거 실재, `r03` 대화 인용)로 나누고, `dc3`가 병합돼 있으므로 `r01`·`r02`는 현재 `main`에서 통과해야 하고 수락 증거는 변이 증명이다. 핵심 단언 "선택지가 아닌 답변에는 카드가 생기지 않는다"는 세션·룸 경로에서 서버 상태로, 1:1 봇 경로에서는 GPUI 실서버 렌더 시험으로 확인한다(§3).
2. `conversation_ref`는 `{ kind, messageId?, quote, note? }`다. 현재 어떤 경로도 에이전트에게 메시지 id를 보여 주지 않으므로(§1 관측 4) 소유자 결정 D2에 따라 `messageId`는 선택이고, 호스트가 같은 대화의 사용자 메시지에서 `quote`를 찾아 찾은 id를 채운다. 명시한 id는 그 메시지에서만 대조한다(§4).
3. 대조 원문은 **사람이 직접 입력한 메시지**뿐이다: 세션은 소유자 입력 경로에서만 `input.origin = "owner"` 표시를 찍은 `user_message`(표시가 없는 레거시·파생 브리프·재시도·자동화·PM이 보낸 메시지 항목은 제외), 1:1 봇은 `role = 'user'`이며 승인·코딩 연결이 없는 행, 룸은 `origin_class = 'owner'`·`taint = 0` 행이다(§4.3).
4. 호스트 처리 순서는 정규화 → `file_line` 실재 → `conversation_ref` 대조 → 마스킹이다. 세션 경로는 현재 마스킹이 정규화보다 앞서 있어 이를 뒤로 옮긴다(§4.4). 호출 지점은 네 곳이다: 세션 인라인, 1:1 봇 GenUI, 룸 태그, 룸 MCP.
5. 클라이언트는 호스트가 저장한 근거에 저장 규칙(종류와 정리 뒤 비지 않은 `quote`)만 적용하고 입력 규칙(7단계)은 서버만 쓴다. 클라이언트가 직접 파싱하는 비호스트 블록(GPUI 봇·룸 대화의 인라인 `a2ui`)은 `conversation_ref`를 호스트 검증 없이 보이지 않게 하고 새 안내 문구를 붙이지 않는다(§4.5).
6. 선택 지표는 새 테이블 `decision_card_metrics`에 카드당 한 행, 개수와 닫힌 코드 키만 저장한다. 기록 대상은 세션·봇의 `choice_list`·`form` 블록과 룸의 모든 `action_proposal` 카드다. 기록·선택 추정은 모두 `af-desk-server`(Class B)에서 하고 `af-desk-db`는 일반 삽입·갱신 함수만 제공한다. 카드 키는 해시이며 가명이지 비연결이 아니다(§5).
7. 부정형 지침 세 문장은 대안 지시로 바꾼다. `r01`~`r03` 통과 뒤 바로 바꾼다(G-a)(§6).

## 1. 관측 (`origin/main` `7ce12ef4c`)

| # | 사실 | 근거 |
|---|---|---|
| 1 | 가짜 프로바이더 규칙은 `provider`·`seq`·`promptContains`·`accountContains`와 `responseText`를 가지며 규칙 목록의 첫 일치가 적용된다. 일치가 없으면 `journey fake ok`가 응답이다 | `af-journey-runner/src/fake_cli.rs:47-59`, `:481-492`, `:493-505` |
| 2 | 여정 단계는 `api`(`expectJson`·`expectJsonAbsent`·`expectJsonContains`·`expectJsonNotContains`·`expectResponseNotContains`·`expectArrayAny`·`expectArrayNone`), `fakeControl.updateScript`, `fakeAssert.recording`, `dbAssert`(`table`·`where`·`minRows`·`maxRows`)를 가진다. `dbAssert`는 동치 조건 개수만 센다 | `af-journey-runner/src/schema.rs:74-92`, `:104-123`, `:197-205`, `:236-243`, `ws_db.rs:171-221` |
| 3 | `expectArrayAny`/`expectArrayNone`의 일치자는 객체 부분 일치이고 `/`로 시작하는 키는 JSON 포인터이며 값이 `{}`이면 그 키가 있는 모든 값과 일치한다 | `runner.rs:308-320`, `:379-402` |
| 4 | 에이전트가 보는 대화 기록에 메시지 id가 없다. 룸은 `[화자]: 본문`, 세션은 `User: 본문`/`Assistant: 본문`만 싣는다 | `room_runner.rs:1276-1284`, `session_runner.rs:868-897` |
| 5 | 룸 대화 기록은 에이전트에게 가기 전에 마스킹(`RedactedText::redact`)과 화자 위조 줄 무력화(`neutralize_room_prompt_text`)를 거친다 | `room_runner.rs:1276-1284`, `:1137-1150` |
| 6 | 세션 사용자 메시지는 `items` 행(`kind = 'user_message'`)이며 JSON은 `id`(uuid)·`input.text`·`input.attachments`다. 이 한 곳(`append_session_turn_guarded`)이 모든 `user_message`를 만들고 호출자가 보낸 `from` 같은 부가 필드는 버린다 | `af-desk-db/src/write_sessions.rs:1988-1996`, `:2264-2297`, `routes_batch3/derived_sessions.rs:1143-1147` |
| 7 | 사람이 쓰지 않은 `user_message`가 같은 경로로 저장된다: 파생 세션 브리프(원본 세션의 마지막 답변 4,000자 포함, `POST /api/sessions/:id/handoff`·`review`), 한도 재시도 프롬프트, 자동화 프롬프트(`Trigger context: {json}`), PM 스웜 깨우기, 그리고 PM 에이전트 도구 `deliver_message`가 에이전트가 쓴 문장을 다른 세션에 `messages` 턴으로 넣는 `deliver_user_message_to_session`(함수 이름에 `user`가 있지만 에이전트 글이다) | `derived_sessions.rs:735`, `:1143-1147`, `:1939-1940`, `session_runner.rs:8300-8308`, `automation_engine.rs:1038`, `:1222`, `routes_batch3/sessions_inbox_orch.rs:292-340`, `orchestration/pm_runtime.rs:586-606` |
| 8 | 운영 코드에서 세션 턴을 추가하는 호출자 전체는 §4.3.1 표에 열거했다. 소유자 HTTP 입력은 `POST /api/sessions/:id/{messages,steer,respond}`(`sessions_inbox_orch.rs:1434`), 세션 생성 첫 턴(`:1071`), 사이드챗 첫 질문(`:1998`), 대기열 즉시 전송(`:2195`)이고, 명시 대기열(`queued_messages`)은 `POST /api/sessions/:id/queue`(`handle_queue`, `:2056-2099`)만 `enqueue_session_message`로 채우며(서버 쪽 다른 호출자 없음) 소비 경로가 즉시 전송뿐이라 대기열 항목은 모두 소유자 HTTP 요청이 만든다. 역할 깨우기 포트는 두 구현이 있다: HTTP 깨우기 엔드포인트(`:2379`, `:2475`)가 쓰는 `RouteRoleWakePort`(`:617-626`)와 플릿 전이 알림이 쓰는 `EnvRoleWakePort`(`:664-710`, `fleet_runtime.rs:474-480`의 `TransitionNotice`) | `sessions_inbox_orch.rs:158-190`, `:262`, `:327`, `:357-404`, `:617-710`, `:1071`, `:1434`, `:1868`, `:1998`, `:2056-2099`, `:2195`, `:2379`, `:2475` |
| 9 | `list_items`는 세션의 모든 항목을 상한 없이 읽는다. `items(session_id, thread_id, kind)`와 `items(session_id, thread_id, position)` 인덱스가 있고 `position`은 세션 전체에서 증가한다 | `af-desk-db/src/read.rs:748-750`, `:2418-2429`, `migrations/20261122234537_snapshot_pagination_indexes/migration.sql:2`, `write_sessions.rs:2264-2268` |
| 10 | `bot_chat_messages`는 `message_id`·`conversation_id`·`bot_id`·`seq`·`role`(`user`/`assistant`/`system`/`tool`)·`content`·`linked_run_id`·`linked_approval_id` 등을 가지고 1:1 봇 문맥은 `bot_id`+`conversation_id`로 `seq` 순 조회한다 | `af-desk-db/migrations/20261126163809_bot_conversations_and_pending_actions/migration.sql:1-19`, `server-rs/crates/af-desk-db-bots/src/bot_turn_context.rs:719-741` |
| 11 | 룸 메시지는 `msg_id`·`room_id`·`origin_class`·`author_ref`·`taint`·`body_text`·`seq_order`를 가진다. `owner`·`bot`·`system`은 taint 0이고 그 밖의 출처는 taint 1이며, 오염된 체인 안의 `owner` 메시지는 taint 1로 저장될 수 있다 | `migrations/20261124185815_p4_p45_bot_platform/migration.sql:391-404`, `af-desk-db/src/rooms.rs:415-427`, `:1066-1111` |
| 12 | 룸 메시지 `POST`의 응답은 `message` 객체에 메시지를 싣고, 요청 본문 `originClass`(`owner`/`bot`/`guest`/`external`/`system`)로 출처를 정한다 | `af-desk-db/src/rooms.rs:3413`, `:3069-3100` |
| 13 | 대화 본문은 자동 삭제하지 않고 사용자 명시 퍼지만 허용한다. 퍼지 종류는 `room`·`bot_conversation` 둘이며 퍼지 배치는 메시지를 지우되 `p4_room_owner_cards`·`bot_genui_blocks`는 건드리지 않는다. 퍼지는 `DELETE /api/bots/:id/conversations/:cid`가 시작한다 | `design/SPEC/notes/storage-retention-compaction-paging-design.md:11`, `:120`, `af-desk-db-base/src/storage_maintenance.rs:484-490`, `:596-720`, `routes_batch3/bots_platform.rs:4794-4817` |
| 14 | 승인·코딩 연결 메시지(`linked_approval_id`·`linked_run_id`)는 요약 원문에서 제외한다(승인 답·코딩 상태 사본 금지) | `design/SPEC/notes/storage-retention-compaction-paging-design.md:103` |
| 15 | 근거 입력 허용 키는 11개이고 입력 검증 분기와 저장 모드 검증 분기가 따로 있으며 MCP 도구 근거 스키마도 따로 있다. 제어·bidi 판정은 `char::is_control`과 `is_bidi_or_invisible_control`이다 | `af-desk-server/src/decision_evidence.rs:48-51`, `:277`, `:421-424`, `:505-633`, `:635-685`, `af-redact/src/unicode.rs:1-25` |
| 16 | 정규화 요약은 `moved`·`dropped_evidence`·`dropped_claims`·`recommendation`을 가진다 | `decision_evidence.rs:215-221`, `:235-240` |
| 17 | `dc3`의 실재 검증은 `FileLineGrounder`(`check`가 근거 하나의 코드를 돌려주고 `ground_claims`·`ground_card`가 이동·추천 제거를 적용)이며, 근거가 하나도 안 버려지면 되쓰지 않고 돌아간다. 프로덕션 호출 지점은 4곳이다 | `decision_grounding.rs:57-250`, `:297-299`, `session_genui.rs:343-356`, `session_runner.rs:5455-5469`, `routes_batch3/bot_genui_skills.rs:148`, `room_runner.rs:3696-3700`, `agy_routing.rs:1747-1756` |
| 18 | 룸은 `RoomGroundingScope::ground`가 `spec.grounded`면 바로 돌아가고 `ground_action_proposal`이 끝에 `grounded = true`를 건다. 태그 경로(`room_runner`)와 MCP 경로(`agy_routing`)가 둘 다 이 함수를 쓴다 | `decision_grounding.rs:451-485`, `:199-234`, `agy_routing.rs:131`, `:966` |
| 19 | 세션 경로는 `redact_block_strings`를 `normalize_genui_block_agent_input`보다 먼저 부른다. 마스킹 결과 `[REDACTED sha256:…]`는 `Clean`으로 판정된다 | `session_genui.rs:343-356`, `:301-308`, `agy_routing.rs:744-753`, `af-redact/src/lib.rs:88-90`, 실측: `Bearer test_only_credential`은 `Clean`이 아니고 `[REDACTED sha256:12d94b9d83c4]`는 `Clean`이다(임시 프로그램을 `af-redact`에 연결해 실행) |
| 20 | 세션 블록 id는 `"{item_id}:{fence_index}"`이며 DB 트랜잭션 안에서 찍히고, 완료 함수는 `itemId`를 돌려준다 | `write_sessions.rs:291-299`, `:2743-2750`, `:2823` |
| 21 | 안내 상수 네 개가 있고 사용처는 네 곳이다: MCP 도구 설명, 1:1 봇, 룸, 세션 PM·오케스트레이터. 시험은 상수 값을 참조한다 | `decision_evidence.rs:35`, `:37`, `:39`, `:41`, `agy_routing.rs:380`, `bot_chat_runner.rs:3413`, `room_runner.rs:1336-1342`, `session_runner.rs:544`, `:563`, 시험 `agy_routing.rs:2566`, `room_runner.rs:5921`, `:5959`, `session_runner.rs:14531-14532` |
| 22 | 부정형 문장은 `decision_evidence.rs:35`(`Do not infer.`, `Never write \`origin\`, \`code\`, or \`triangulation\`.`), `:37`(`Do not infer.`), `:41`(`Do not infer: a claim without evidence is moved to [미확인] by the host.`)이다 | `decision_evidence.rs:35`, `:37`, `:41` |
| 23 | 4개 클라이언트가 코드별 접미사 표를 가진다: `file_not_found` → `(파일 없음)`, `line_out_of_range` → `(줄 범위 밖)`. 모르는 코드는 접미사 없이 표시한다 | `desk-gpui/src/evidence_decision_card.rs:400-406`, `app/apps/web/src/components/ui/decision-card.tsx:31-38`, `mobile/android/core/model/.../DecisionCardModels.kt:28-29`, `:104-111`, `mobile/ios/.../DecisionEvidenceModels.swift:103-111`, `:244` |
| 24 | 4개 클라이언트의 근거 칩 분기와 종류 라벨이 따로 있다. 모르는 종류는 GPUI가 종류 문자열만, 웹이 `KIND_CHIPS` 밖이면 종류 문자열을, Android·iOS가 종류 문자열을 보여 준다 | `evidence_decision_card.rs:280-327`, `decision-card.tsx:47`, `:341-369`, `:826`, `DecisionCardModels.kt:50-57`, `:67`, `DecisionEvidenceModels.swift:5-8`, `:28`, `mobile/ios/.../AgentFlowAGUI/DecisionEvidenceJsonParser.swift:13-25` |
| 25 | 고정 안내 "에이전트 제시 근거 · 호스트는 형식만 확인"은 GPUI·Android·iOS에 상수, 웹에 JSX 리터럴로 있고 시험이 값을 고정한다: 웹 `decision-card.test.tsx:192`, iOS `DecisionCardTests.swift:49`, GPUI `evidence_decision_card_tests.rs:112`, 갤러리 `desk-gpui/src/gallery/fixtures/decision_cards.rs:60-78`, Android `DecisionCardRenderTest.kt`(저가치 단위 시험 정리로 삭제) | `evidence_decision_card.rs:24`, `DecisionCardModels.kt:19`, `DecisionEvidenceModels.swift:231`, `decision-card.tsx:1082` |
| 26 | 클라이언트가 호스트 저장 없이 직접 파싱해 결정 블록을 그리는 곳은 GPUI뿐이다: 봇·룸 대화의 인라인 `a2ui` 펜스(`bots_pane.rs:17380`), `parse_inline_a2ui_block`이 `with_agent_input_evidence_normalized`를 부른다. 세션 창은 호스트 항목이 없는 결정 펜스를 다시 만들지 않는다. 웹의 `a2ui-fences.ts`는 호스트 `genuiBlocks` 항목과 짝을 이룬 펜스만 가리고, iOS `MarkdownText`도 렌더된 펜스 집합만 대체한다 | `experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs:17375-17460`, `genui_view.rs:1364-1462`, `desk-protocol/src/genui.rs:1312-1324`, `app/apps/web/src/components/thread/session-decision-surface.tsx:11`, `:44`, `mobile/ios/.../AgentFlowDesignSystem/MarkdownText.swift:32`, `:94` |
| 27 | `server-rs/Cargo.lock`에 `unicode-normalization` 패키지가 없다(직접 검색 0건). 의존성 추가는 매니페스트 변경이라 이번 범위에서 하지 않는다 | `server-rs/Cargo.lock` |
| 28 | `af-desk-tools`에는 `af-desk-db` 의존성이 없다. `af-desk-db/src/`는 Class A 접두사이고 거기서 `AFDESK_B_OFF`·`CLASS_B_OFF_ENV` 문자열을 쓰면 린트가 막는다. Class B 환경 변수 읽기는 서버 쪽 `is_class_b_account_failover_disabled`와 같은 형태다 | `af-desk-tools/Cargo.toml`, `af-adr-lint/src/w7b1_ratchets.rs:23-29`, `:707-716`, `af-desk-server/src/account_failover.rs:13`, `:130-132`, `mcp_schema_compat.rs:5-7` |
| 29 | 사용량 조회 API가 `features/read_api`에서 `run_db(ctx.db, \|db\| db.usage_limits())`로 서비스된다 | `af-desk-server/src/features/read_api/usage.rs:148-154` |
| 30 | 룸 카드 확정은 요청 본문의 `optionId`·`actionKind`·`params`를 받는다. 1:1 봇 GenUI 제출은 `status = 'open'`인 블록을 `submitted`로 바꾸고 제출 값 객체를 `submitted_values_json`에 저장한다. GPUI는 서버 GenUI 블록에 `on_select_choice`를 연결하지 않는다 | `routes_batch3/bots_platform.rs:3143-3166`, `server-rs/crates/af-desk-db-bots/src/bot_genui.rs:342-355`, `:429-437`, `desk-gpui/src/bots_pane.rs:10376-10410` |
| 31 | 1:1 봇 GenUI 블록의 `conversationId`는 블록 최상위 선택 필드이며 없으면 `NULL`로 저장한다 | `server-rs/crates/af-desk-db-bots/src/bot_genui.rs:218`, `routes_batch3/bot_genui_skills.rs:107-158` |
| 32 | 모바일 푸시는 `bot_approvals`만 보내고 본문은 `"{봇 이름}: {승인 종류} 승인 필요"` 고정 문자열이라 카드 내용이 실리지 않는다 | `routes_batch3/mobile_parity.rs:245-266`, `:625-685` |
| 33 | 2차 판정 프롬프트의 근거 참조는 종류 4개만 문자열로 바꾸고 모르는 종류는 버린다 | `af-desk-server/src/triangulation.rs:299-321` |
| 34 | 로컬 DB에 결정 카드가 0건이라 실측 기준선이 없다 | `decision-card-core-grounding-a2ui.md` §1 관측 1 |
| 35 | 클라이언트 실서버 시험이 있다: 웹 `app/apps/web/e2e/session-decision-card.spec.ts`, GPUI `desk-gpui/tests/genui_thread_g57_real_server.rs`·`bot_genui_skills_g66_g67_real_server.rs`, iOS `mobile/ios/Packages/AgentFlowKitRealServerTests/.../SessionDecisionCardRealServerTests.swift`. Android는 `mobile/android/app/src`에 `main`·`test`만 있고 계측 시험 폴더가 없어 자동 하네스가 없고 실서버 증거는 `dc3`와 같은 수동 에뮬레이터 절차로 낸다 | 같은 경로 |

## 2. 공통 결정과 대안

### 2.1 회귀 세트를 어떤 인프라 위에 만들 것인가

| | V1: 기존 여정 러너 + `fakeScript` (**채택**) | V2: 서버 단위 시험에 녹화 문자열 주입 | V3: 별도 녹화·재생 도구 신설 |
|---|---|---|---|
| 영향 범위 | `tests/journeys/regression/*.journey.json` 3개 | `af-desk-server` 시험 모듈 | 러너 확장 또는 새 크레이트 |
| 장점 | 실제 `af-desk-server` 프로세스와 HTTP/DB 경로를 지난다. `REVIEW.md` §8의 "내 서버를 대체하지 않는다" 규칙에 맞다. 유료 호출 0건. 러너는 `--dir` 아래를 재귀 탐색한다(`af-journey-runner/src/main.rs:98-117`) | 빠르고 내부 단위 단언이 세밀하다 | 입력 형식을 마음대로 설계 |
| 단점 | 응답 문자열을 JSON에 이스케이프해 적는다. 실제 모델 출력의 녹화가 아니라 사람이 쓴 대본이다 | 가짜로 대체하는 경계가 우리 쪽 함수라서 인수 증거로 인정되지 않는다 | 신규 코드와 유지 비용이 이번 요구에 비해 크다 |
| 트레이드오프 | 입력 작성 비용을 치르고 인수 증거 자격을 얻는다 | | |

### 2.2 회귀 세트를 한 파일로 둘 것인가 나눌 것인가

| | F1: 한 파일 | F2: 주제별 3파일 (**채택**) |
|---|---|---|
| 영향 범위 | 파일 1개 | 파일 3개 |
| 장점 | 환경 설정(프로젝트·봇·룸 생성)이 한 번 | 선행 구현이 다른 주제를 따로 병합할 수 있다(`r03`은 `dc4-core-ref` 이후). 파일이 달라 병렬 작성 가능 |
| 단점 | 아직 구현되지 않은 단계가 있으면 전체가 실패 | 환경 설정 단계를 파일마다 반복 |
| 트레이드오프 | 설정 중복을 받아들이고 병합 순서 독립성을 얻는다 | |

### 2.3 `conversation_ref`가 요구하는 대화 범위

| | S-a: 같은 대화의 사람이 쓴 메시지만 (**채택**) | S-b: 같은 소유자의 모든 대화 | S-c: 현재 턴의 사용자 메시지만 |
|---|---|---|---|
| 영향 범위 | 대조기 1개 + DB 읽기 3종 | 전 대화 검색 인덱스 | 1개 |
| 장점 | 카드가 속한 맥락에서 한 말만 인용한다. 다른 대화 내용이 카드에 새지 않는다 | 장기 목표를 인용 가능 | 가장 단순 |
| 단점 | 다른 세션에서 한 말은 인용 불가(`quote_not_found`) | 에이전트가 모르는 다른 대화를 조회하는 경로가 생겨 기밀 경계가 넓어진다 | 이슈가 말한 "이전 대화에서 말한 목표·제약"을 막는다 |
| 트레이드오프 | 재현 가능한 경계를 얻고 대화 간 인용을 포기한다 | | |

## 3. 회귀 시나리오 세트 (#618 2번)

### 3.1 구조

| 파일 | 선행 | `7ce12ef4c` 기준 | 수락 증거 |
|---|---|---|---|
| `tests/journeys/regression/r01-decision-card-negatives.journey.json` | 없음(`dc3` 병합됨) | 통과 | 통과 출력 + 변이 증명(R1-08·R1-09 양성 대조군이 있어 "항상 통과" 상태가 아님을 보인다) |
| `tests/journeys/regression/r02-decision-card-grounding.journey.json` | 없음(`dc3` 병합됨) | 통과 | 통과 출력 + 변이 증명 |
| `tests/journeys/regression/r03-decision-card-conversation-ref.journey.json` | `dc4-core-ref` | 실패(근거 종류 없음, `quote_not_found` 코드 없음) | 구현 전 실패 출력 + 구현 후 통과 출력 + 변이 증명 |
| `tests/journeys/regression/r04-decision-card-guidance-delivery.journey.json` | `dc4-guidance` | 실패(새 문구 없음) | 구현 후 통과 출력 + 상수 되돌리기 변이 증명. 1:1 봇은 새 문구만(`conversation_ref` 없음), PM·오케스트레이터는 세션 전용 문구 포함, 룸 태그는 새 문구, 옛 `Do not infer` 없음 |

- 공통 머리: `schemaVersion: 1`, `category: "regression"`(`tests/journeys/schema/journey.v1.schema.json:8`), `ciBucket: "ci2"`, `tiers: ["T0_fake"]`, `maxLiveTurns: 0`, `clients: ["clientA"]`, `fixtures.gitRepos`에 `src/target.rs`(2줄)를 둔 `main`. `j07`의 픽스처 모양이다(`tests/journeys/feature/j07-decision-cards.journey.json:1-22`).
- `fakeScript`는 첫 일치가 적용되므로(관측 1) 시나리오마다 고유 마커 `R1_*`·`R2_*`·`R3_*`를 사용자 입력에 넣고 규칙의 `promptContains`로 건다. 한 마커가 다른 마커의 부분 문자열이면 안 되고, 세션은 이전 대화가 프롬프트에 실리므로(`session_runner.rs:868-897`) 앞 턴 마커가 뒤 턴 규칙에 일치하지 않게 마커를 서로 겹치지 않게 쓴다.
- 앞 단계에서 얻은 id를 대본에 넣어야 하는 경우는 `fakeControl.updateScript`로 해당 단계 직전에 대본을 갈아 끼운다. 이 경로는 변수 치환을 거친다(`runner.rs:409-425`의 `apply_fake_control`, 선례 `j07-decision-cards.journey.json:439-444`). `updateScript`는 규칙 목록 전체를 교체한다(`runner.rs:416-425`).
- 모든 모델 턴 단계에 `waitTerminal`을 둔다(`session`·`room`·`bot`). 없으면 턴 완료 전에 단언하는 경합이 생긴다.
- 실행 명령: `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- journey run --tier fake --dir tests/journeys/regression`(`af-desk-tools/src/main.rs:23`, `journey.rs:38-60`, `af-journey-runner/src/main.rs:59-61`). `--only`로 한 파일만 돌린다(`af-journey-runner/src/main.rs:61`).

### 3.2 `r01` 선택지가 아닌 답변

세션은 어시스턴트 항목에 `genuiBlocks` 키가 없음을, 룸은 카드 행이 종류와 무관하게 0임을 서버 상태로 단언한다. 1:1 봇은 서버 쪽에 결정 카드를 만드는 경로가 HTTP `POST /api/bots/:id/genui` 하나뿐이고(`bot_genui_skills.rs:107-158`, 모델 응답 텍스트는 `bot_chat_messages`에 그대로 저장) 카드 렌더는 GPUI가 클라이언트에서 하므로(관측 26), 봇 경로의 "카드가 생기지 않는다"는 §7의 GPUI 실서버 시험(`T-reg-gpui-bot`)이 맡는다. DB 0행 단언은 어떤 응답에서도 통과하므로 쓰지 않는다.

| id | 경로 | 사용자 입력(마커) | 대본 응답 | 단언 |
|---|---|---|---|---|
| R1-01 | 세션 | `R1_PLAIN` 설명 요청 | 설명 문단 2개. 펜스·태그 없음 | `waitTerminal: "session"`. `GET /api/sessions/$VAR_SID`에서 `expectArrayAny: {"/items": {"item": {"kind": "assistant_message", "text": <대본 응답 전체>}}}`(마커가 어긋나면 실패)와 `expectArrayNone: {"/items": {"item": {"genuiBlocks": {}}}}` |
| R1-02 | 세션 | `R1_NUMBERED` 절차 설명 요청 | 번호 목록(`1.`·`2.`·`3.`)과 "A 또는 B를 쓰면 됩니다" 문장이 든 산문 | R1-01과 같음 |
| R1-03 | 세션 | `R1_THANKS` 고맙다는 말 | `천만에요. 필요하면 다시 불러 주세요.` | R1-01과 같음 |
| R1-04 | 세션 | `R1_CLOSING` 마무리 인사 | `수고하셨습니다.` | R1-01과 같음 |
| R1-05 | 세션 | `R1_NONDECISION_A2UI` 정보 표시 요청 | 결정 블록이 아닌 `a2ui` 펜스(`Text`만 있는 표시 전용 surface) | R1-01과 같음(결정 블록만 `genuiBlocks`에 저장하고 그 밖은 손대지 않는다, `decision-card-core-grounding-a2ui.md` §3.3). 어시스턴트 항목의 `text`가 대본 응답 전체와 같다는 정확 일치(`expectArrayAny`의 `{"item": {"kind": "assistant_message", "text": …}}`, `runner.rs:308-320`)로 마커가 대본 규칙에 일치했음을 확인한다 |
| R1-06 | 룸 | `R1_ROOM_PLAIN` 일반 질문 | 본문 + `<room_control action="complete"/>`, 제안 태그 없음 | `waitTerminal: "room"`. `dbAssert: {"table": "p4_room_owner_cards", "where": {"room_id": "<룸>"}, "minRows": 0, "maxRows": 0}`(카드 종류와 무관하게 0행)와, 룸 `GET`의 `expectJsonContains: {"": [<대본 본문>]}`(마커 일치 확인) |
| R1-07 | 룸 | `R1_ROOM_THANKS` 감사·종료 인사 | `감사합니다.` + `complete` | R1-06과 같음 |
| R1-08 | 룸 양성 대조 | `R1_ROOM_CARD` 다른 룸 | 유효한 `<action_proposal>`(`dismiss` 옵션 하나) | 그 룸의 `dbAssert`(`where`에 `kind: "action_proposal"`)가 `minRows: 1, maxRows: 1`. R1-06·07의 0행 단언이 항상 통과하는 단언이 아님을 보인다 |
| R1-09 | 세션 양성 대조 | `R1_REAL_CARD` 옵션 비교 요청 | 정상 `choice_list` 펜스(옵션 2개, 근거 있는 주장 1개) | `expectArrayAny: {"/items": {"item": {"genuiBlocks": {"/0/block/kind": "choice_list"}}}}`. R1-01~05의 `expectArrayNone`이 항상 통과하는 단언이 아님을 보인다 |

### 3.3 `r02` 근거 실재

공통 설정: 프로젝트 등록(`POST /api/projects`, `j07`의 `j7-create-project`와 같다)과 세션 `cwd: "$REPO_MAIN"`. 실행 루트는 `dc3`가 정한 기준을 따른다(`decision-card-core-grounding-a2ui.md` §3.1). 결과 포인터의 `C`는 `GET /api/sessions/$VAR_SID`의 어시스턴트 항목 `genuiBlocks[0].block.content`다.

| id | 경로 | 대본의 근거 | 단언 |
|---|---|---|---|
| R2-01 | 세션 | 옵션 `opt-1`의 `pros[0]`에 `{"kind":"file_line","path":"src/target.rs","line":2}`, 근거 없는 주장 하나를 `cons`에 | `C/options/0/pros/0/evidence/0/kind` = `file_line`, `C/unverified/0/origin` = `host`, `C/unverified/0/code` = `no_evidence` |
| R2-02 | 세션 | `file_line` `path: "src/missing.rs"`, `line: 1` | `C/unverified/0/code` = `file_not_found`, `C/unverified/0/origin` = `host`, 해당 주장이 `pros`에서 빠짐(`expectJsonAbsent`) |
| R2-03 | 세션 | `file_line` `path: "src/target.rs"`, `line: 99`(파일은 2줄) | `C/unverified/0/code` = `line_out_of_range` |
| R2-04 | 세션 | `file_line` `path: "../outside.rs"` | `C/unverified/0/code` = `invalid_evidence`: `validate_file_line_path`가 `..` 세그먼트를 순수 정규화 단계에서 거른다(`decision_evidence.rs:480-503`). 실재 검증의 `path_escape` → `file_not_found` 변환은 `dc3` T1의 심볼릭 링크 시험이 맡는다 |
| R2-05 | 룸 태그 | `<action_proposal>` 옵션에 `src/missing.rs` | `GET /api/bots/rooms/<룸>`의 `/ownerCards/0/evidenceJson`에 `file_not_found` 포함(`expectJsonContains`, `j07`의 `/ownerCards/0/evidenceJson` 선례) |
| R2-06 | 1:1 봇 GenUI | `POST /api/bots/<봇>/genui` 본문의 `file_line` `src/missing.rs` | 응답 `expectJson: {"/content/unverified/0/code": "file_not_found"}`(`j07`의 `j7-dc1-genui-hostile-and-4kinds` 형태) |
| R2-07 | 룸 MCP(여정 밖) | `dc4-core-ref`의 서버 시험 두 개가 맡는다: (A) MCP 핸들러 시험(`RoutingMcpServer`에 실제 `RoomGroundingScope`를 달고 `propose_next_actions`를 호출) (D) 저장 경로 시험(`grounded == false`인 MCP `RoutingCall`을, `dc4-core-ref`가 `room_runner.rs:3683-3704`의 파이프라인(`parse_room_response_for_provider` → `ground_room_action_proposal` → `proposal_spec_to_db_insert`)을 뽑아 만드는 한 헬퍼에 통과시킨다. 운영 코드와 D가 같은 헬퍼를 호출한다) | A는 `ActionProposalSpec.evidence.unverified`에 `file_not_found`(`origin: host`)가 있고 `src/missing.rs` 주장이 옵션에서 `unverified`로 옮겨졌음("moved claims")을, D는 저장된 `evidence_json`의 `file_not_found`와 `options_json`에 그 주장이 없음을 단언한다. 룸 태그 여정 R2-05는 같은 헬퍼 안의 판정 호출 삭제도 잡는다(태그 응답은 `grounded == false`로 그 호출을 지난다). 여정에 넣지 않는 이유: 룸 MCP 경로는 agy 전용이고(`room_runner.rs:2379`, `providers/agy.rs:130`) 대상 지정이 아닌 룸 턴은 읽기 전용 권한이라(`providers/mod.rs:1065-1075`, `:1115-1127`) agy 룸 턴은 `AFDESK_AGY_PM_SANDBOX=1`과 macOS `sandbox-exec`가 있어야 열린다(`providers/agy_sandbox_profile.rs:259-266`(`sandbox-exec` 확인), `:281-296`(옵트인)). 여정 러너는 서버 환경을 `TMPDIR`·`LANG`·`LC_ALL`만 통과시켜 이를 켤 수 없고(`af-journey-runner/src/sandbox.rs:33`, `:158-169`) 켜지 않으면 503 `capability_unavailable`이다(`tests/room_runner_e2e.rs:1811-1816`). 이 시험은 V2 보조 증거다 |

세 경로가 같은 입력에 같은 `code`를 내는 것(`dc3` T3)은 R2-02·R2-05·R2-06이 여정에서, R2-07이 서버 시험에서 같은 `file_not_found`를 단언하는 것으로 본다.

### 3.4 `r03` 대화 인용

세션 공통 흐름: (a) `POST /api/sessions`로 첫 턴 `R3_GOAL 이번 분기 예산은 월 5만원을 넘으면 안 돼요`를 보내 일반 응답을 받는다(`waitTerminal: "session"`). (b) `GET /api/sessions/$VAR_SID`에서 `save: {"user_item_id": "/items/0/item/id"}`로 사용자 항목 id를 저장하고 `expectJson: {"/items/0/item/kind": "user_message", "/items/0/item/input/origin": "owner"}`로 소유자 표시를 확인한다(순서는 `thread_id`·`position`, `server-rs/crates/af-desk-db/src/read.rs:2418-2422`). (c) `updateScript`로 대본을 갈아 끼운다. (d) 턴을 보내고 어시스턴트 항목의 `genuiBlocks` 포인터에서만 단언한다. 응답 전체를 단언하지 않는다. 사용자 항목 원문이 응답에 있기 때문이다(`write_sessions.rs:2269-2277`이 `input.text`를 그대로 저장).

| id | 대본의 근거 | 단언 |
|---|---|---|
| R3-01 정상 | `{"kind":"conversation_ref","messageId":"$VAR_USER_ITEM_ID","quote":"월 5만원을 넘으면 안 돼요"}` | 어시스턴트 항목 `genuiBlocks[0].block.content.options[0].pros[0].evidence[0]`이 `kind = conversation_ref`, `messageId = $VAR_USER_ITEM_ID`, `quote`가 원문 부분 문자열. `unverified` 비어 있음 |
| R3-02 messageId 생략 | 같은 `quote`, `messageId` 없음 | 저장본 `messageId`가 호스트가 채운 `$VAR_USER_ITEM_ID`와 같음. `dc3`의 "되쓰기 생략" 경로(`decision_grounding.rs:297-299`)가 id 채움을 막지 않음을 보인다(§4.4) |
| R3-03 위조: 없는 문장 | `quote`: `월 50만원까지 써도 돼요` | `unverified[0].code = quote_not_found`, `origin = host`, 해당 주장이 `pros`에서 빠짐 |
| R3-04 위조: 어시스턴트 메시지 | `messageId`: 앞 턴 어시스턴트 항목 id, `quote`: 그 항목 원문의 일부 | `quote_not_found`(사람이 쓴 메시지만 출처) |
| R3-05 위조: 다른 세션 | 두 번째 세션을 만들고 그 세션의 사용자 항목 id와 문장을 인용 | 첫 세션 카드에서 `quote_not_found` |
| R3-06 공백·줄바꿈 차이 | `quote`: 원문과 공백 두 칸·줄바꿈이 다른 같은 문장 | 통과(정규화 후 부분 일치) |
| R3-07 대소문자 차이 | `quote`에서 영문 한 글자의 대소문자만 바꿈 | `quote_not_found` |
| R3-08 짧은 인용 | `quote`: `네` | `invalid_evidence` |
| R3-09 비밀 인용 | 첫 턴에 `헤더는 Bearer test_only_credential 로 보내요`를 넣고 그 문자열을 `quote`에 포함(`sk-ant-…` 형태 리터럴은 커밋하지 않는다: 푸시 보호가 걸릴 수 있다, `01-quote-verification.json`의 `quote_with_secret`과 같은 값) | `unverified[0].code = invalid_evidence`, `expectJsonNotContains`를 어시스턴트 항목의 `genuiBlocks` 포인터에 건다(`["Bearer test_only_credential"]`). 응답 전체에는 걸지 않는다 |
| R3-10 파생 브리프 제외 | `POST /api/sessions/:id/handoff`(`derived_sessions.rs:1939`)로 만든 파생 세션의 첫 사용자 항목 문장을 인용. 가짜 프로바이더가 파생 세션 생성을 지원하는지는 구현 시 `r03` 작성자가 먼저 실행해 확인한다 `[미확인]` | `quote_not_found`. 같은 항목에 `input.origin`이 없음을 `expectJsonAbsent`로 확인 |
| R3-11 룸 태그 | 룸 `POST …/messages`로 사용자 메시지 `R3_ROOM_GOAL …`을 보낸 뒤 다음 메시지로 `<action_proposal>`의 옵션 주장에 `quote`만 담은 인용 | 옵션 주장의 근거는 카드 행의 `optionsJson`에 저장되므로 `/ownerCards/0/optionsJson`에 `conversation_ref`와 채워진 `messageId`가 든다(`evidenceJson`은 카드 단위 추천·`unverified`만 가진다, `rooms.rs:756-757`). 사용자 메시지 id는 `POST` 응답의 `/message/messageId`(`rooms.rs:3413`)로 `save`한다. 위조 인용의 `quote_not_found`는 `/ownerCards/0/evidenceJson`에서 단언한다 |
| R3-12 룸 MCP(여정 밖) | `dc4-core-ref`의 서버 시험이 A→D 연쇄로 처리한다: 대화 말뭉치를 포함한 `RoomGroundingScope`를 단 `RoutingMcpServer`(A)가 `propose_next_actions`의 인용을 판정해 `grounded == true`인 제안을 만들고, 그 출력이 R2-07 (D)의 저장 헬퍼를 지나 저장된다. D에 `grounded == false`를 곧바로 넣으면 §4.4의 `grounded` 순서 위험(`agy_routing.rs:1756`은 `file_line`만 판정한 뒤 `grounded = true`로 둔다)을 우회하므로 쓰지 않는다. 이유는 R2-07과 같다 | R3-11과 같은 위치 의미: 정상 인용은 `optionsJson`에 `messageId`가 채워져 남고, 위조 인용은 `evidenceJson`의 `quote_not_found`. 룸 MCP 경로가 대화 대조를 건너뛰지 않음(§4.4 `grounded` 순서). V2 보조 증거 |
| R3-13 룸 게스트 제외 | `POST …/messages` 본문에 `originClass: "guest"`(`rooms.rs:3069-3100`)로 심은 메시지의 문장을 인용 | `quote_not_found` |
| R3-14 1:1 봇 | 봇 대화 첫 턴 후 `POST /api/bots/<봇>/genui` 본문에 `conversationId`와 `conversation_ref`(`quote`) | 응답 `/content/options/0/pros/0/evidence/0/messageId`가 채워짐. `conversationId`를 생략한 같은 본문은 `quote_not_found`(§4.4) |

### 3.5 수락·변이 증거 (`REVIEW.md` §8)

- 이 세트는 `af-desk-server`를 가짜로 대체하지 않는 여정이라 "실서버 여정" 증거로 인정된다. 화면 표시는 §7의 클라이언트 시험이 맡는다.
- 변이 증명(장치를 끄면 실패해야 한다, `CLAUDE.md` 절대 규칙 3). 대상은 프로덕션 호출 4곳이다: 세션 `build_session_genui_blocks`의 `ground_genui_block` 호출(`session_genui.rs:356`), 1:1 봇 `ground_genui_block_in`(`bot_genui_skills.rs:148`), 룸의 `RoomGroundingScope::ground`(`room_runner.rs:3696-3700`와 `agy_routing.rs:1756`이 공유). `ground_file_line_evidence`는 시험 전용 래퍼라 변이 대상이 아니다(`decision_grounding.rs:487`).
  - `r01`: 세션 `genuiBlocks` 생성(`session_runner.rs:5455-5469`)을 끄면 R1-09가 실패하고, 룸 제안 저장을 끄면 R1-08이 실패한다.
  - `r02`: 위 호출을 하나씩 끄면 R2-02(세션)·R2-06(봇)·R2-05(룸 태그)가 각각 실패한다. 룸 MCP는 여정에 없고 `dc4-core-ref` 서버 시험이 맡는다: A는 `agy_routing.rs:1756`의 호출을 지우면 실패한다(A는 `RoomGroundingScope`를 `RoutingMcpServer`에 직접 달아 `room_runner.rs:2390`을 실행하지 않는다). D는 추출한 헬퍼 안의 `ground_room_action_proposal` 호출을 지우면 실패하고 R2-05 여정도 같은 삭제를 잡는다. 수용한 공백: `room_runner.rs:2390`의 `grounding` 배선 제거는 A도 D도 잡지 못하며(D가 헬퍼 안에서 다시 판정해 가린다) MCP 응답의 `file_line_grounding` 줄로만 관찰된다. 그 줄을 단언하는 추출은 하지 않는다.
  - `r03`: 대화 대조 호출을 하나씩 끄면 R3-03(세션)·R3-14(봇)·R3-11(룸 태그)이 실패한다. R3-12(룸 MCP)는 `dc4-core-ref` 서버 시험이 맡는다. 룸에서 태그·MCP 중 한 경로만 끌 수 있도록 두 경로가 `RoomGroundingScope::ground` 한 지점을 공유하는 것을 먼저 확인하고, 공유 지점이면 한 변이가 두 시나리오를 함께 실패시킨다.
  - 변이 결과(실패 출력)를 PR에 붙이고 원복 뒤 통과 출력을 붙인다.

## 4. 대화 맥락 근거 `conversation_ref` (#618 1번)

### 4.1 입력·저장 형태와 형식 규칙

| 필드 | 타입 | 입력(에이전트) | 저장·와이어 |
|---|---|---|---|
| `kind` | string | `"conversation_ref"` | 같음 |
| `quote` | string | 필수 | 호스트가 공백 정규화한 값 |
| `messageId` | string | 선택 | 호스트가 항상 채운다(검증된 메시지의 id) |
| `note` | string | 선택(기존 `note` 규칙) | 같음 |

- `EvidenceItem` 표(`evidence-decision-cards.md` §2.1)의 빈 칸 규칙을 따른다: 이 종류에서 쓰지 않는 필드는 호스트가 제거한다.
- 입력 허용 키(`decision_evidence.rs:48-51`)에 `messageId`·`quote`를 더한다(11개 → 13개). MCP 도구의 근거 스키마(`evidence_item_schema`, `decision_evidence.rs:277`)도 `additionalProperties: false`라서 두 키와 종류 목록에 `conversation_ref`를 더한다. 입력 검증(`:505-633`)에 분기를 더한다. 저장 모드 검증(`is_valid_stored_evidence_item`, `:635-685`, 현재 `conversation_ref`는 `_ => true`로 빠진다)과 네 클라이언트의 저장 검증은 **같은 저장 규칙만** 가진다: 종류가 `conversation_ref`이고 정리한 `quote`가 비어 있지 않으면 유효하다. 정리는 유니코드 Cc(LF·CR·TAB 포함)와 U+061C, U+200B–U+200F, U+2028–U+202E, U+2060, U+2066–U+2069, U+FEFF, U+E0000–U+E007F(`af_redact::is_bidi_or_invisible_control`, 입력 규칙 4단계와 같은 집합)의 문자를 먼저 지운 뒤 앞뒤 유니코드 `White_Space`(Rust `char::is_whitespace`)를 trim하는 순서다. 집합 밖 문자(U+FE0F, U+3164, U+00AD 등)는 지우지 않는다. 호스트가 저장한 유효 인용과 묘비에서는 정리가 항등이다(`02`의 유효 결과와 `01`의 `expected.evidence`로 확인). U+3164 ×6처럼 집합 밖 문자만 든 인용은 유효하고 칩이 빈칸처럼 보이는데, 정리 집합을 닫은 결과로 의도한 것이며 `stored_hangul_filler_kept`가 고정한다. 제어 문자는 지우며 거부하지 않는다. 길이 범위·비밀 검사는 입력 규칙이라 서버 입력 경로(`dc4-core-ref`)만 적용한다(퍼지 묘비 `[삭제된 인용]`이 저장 텍스트로 남기 때문이고, `af-redact`는 클라이언트에 없다 `desk-protocol/Cargo.toml`).
- `quote` 형식 규칙은 이 순서로 적용한다. 이 규칙은 서버(`dc4-core-ref`) 한 곳만 구현하며 순서가 달라지면 `02` 픽스처 결과가 갈라진다.
  1. `\r\n` → `\n`.
  2. Unicode `White_Space`(Rust `char::is_whitespace`) 연속을 ASCII 공백 하나로 접는다. U+0085·U+2028·U+2029는 여기서 공백으로 접힌다.
  3. 앞뒤 공백 제거.
  4. 남은 문자 중 `char::is_control`(Cc) 또는 `is_bidi_or_invisible_control`(`af-redact/src/unicode.rs:1-13`: U+061C, U+200B–U+200F, U+2028–U+202E, U+2060, U+2066–U+2069, U+FEFF, U+E0000–U+E007F)에 해당하는 문자가 있으면 `invalid_evidence`. 접힌 뒤에 검사하므로 정상 줄바꿈·탭은 걸리지 않고, NUL·BEL·ZWSP·RLO는 걸린다. 기존 텍스트 필드가 쓰는 `strip_untrusted_control_and_bidi_chars`(`decision_evidence.rs:426-432`)는 `\t`·`\n`을 지우므로 인용에 재사용하지 않는다.
  5. `[REDACTED`를 포함하면 `invalid_evidence`(이미 마스킹 표시가 든 인용은 원문과 대조할 수 없다).
  6. `inspect_chat_markdown_for_persistence`가 `Clean`이 아니면 `invalid_evidence`(비밀이 든 인용을 카드에 싣지 않는다).
  7. 길이를 유니코드 스칼라 값 개수로 센다(UTF-16 코드 단위도 그래핌도 아님). 6 미만·200 초과면 `invalid_evidence`. 절삭하지 않는다. 절삭하면 다른 문장을 인용하게 된다.
- `messageId`: 앞뒤 공백을 자른다. 비었으면 **생략으로 취급**한다. 스칼라 64개 초과이거나 제어·bidi·숨김 문자가 있으면 `invalid_evidence`.
- 이 규칙은 순수 정규화(IO 없음)에 속한다(Class A). `kind = conversation_ref` 자체의 수용도 Class A이고, 대화 원문 대조(§4.3)만 Class B다.
- 공용 픽스처: `02-quote-normalization.json`(입력 규칙, **서버 전용**: 아스트랄 문자 200/201개, NFD 한글, U+0085·U+2028·U+2029, ZWSP, RLO, BEL, NUL, U+FEFF, U+001C, 마스킹 표시, 비밀, 묘비 텍스트와 `messageId` 8종)과 `03-stored-evidence-chips.json`(저장 규칙·칩 문자열·코드별 접미사·투표 참조 표시, **서버 저장 검증기와 네 클라이언트 공용**; 접미사·칩·투표 참조는 클라이언트만 쓴다)이다. `02`의 기대값은 `af-redact`에 연결한 Rust 프로그램의 출력으로 만들었다. 퍼지 묘비는 `"[삭제된 인용]"`(8 스칼라 값)이라 `02`의 6자 최소도 통과한다.

### 4.2 결정: `messageId`를 필수로 둘 것인가

| | D1: 필수 + 대화 기록에 id 노출 | D2: 선택 + 호스트가 찾아 채움 (**소유자 확정**) | D3: `quote`만 |
|---|---|---|---|
| 영향 범위 | 룸 기록 줄(`room_runner.rs:1276-1284`), 세션 기록 줄(`session_runner.rs:868-897`), 봇 기록 경로의 프롬프트 형식. 기존 프롬프트 시험 전부 | 대조기 1개 + 입력 허용 키 | 대조기 1개, 와이어 필드 하나 적음 |
| 장점 | #618 본문의 형식 그대로. 점 조회라 빠르고 모호성이 없다 | 에이전트가 id를 몰라도 인용한다. 호스트가 id를 채워 클라이언트가 원문 위치를 안다. id를 아는 에이전트의 위조는 막힌다 | 가장 단순 |
| 단점 | 에이전트가 id를 보는 경로가 없어 변경 규모가 크다(관측 4). 네이티브 세션 재개는 이전 기록을 프로바이더 기억으로 가진다 `[판단]`. 룸 기록은 마스킹·무력화를 거쳐 원문과 다르다(관측 5) | 이슈 본문 표현과 다르다 | 원문 위치를 못 가리킨다 |
| 트레이드오프 | 프롬프트 변경 규모와 회귀 위험을 치르고 형식 순도를 얻는다 | 에이전트 변경 없이 동작한다 | 위치 정보를 포기 |

**소유자가 D2를 확정했다(2026-12-09, §9 결정 1).** 해석 규칙은 다음과 같다.
- `messageId`가 있으면 그 메시지 한 건에서만 `quote`를 찾는다. 대조 범위 밖이거나 사람이 쓴 메시지가 아니거나 `quote`가 없으면 `quote_not_found`이고 다른 메시지로 구제하지 않는다.
- `messageId`가 없으면 대조 범위를 최신 메시지부터 훑어 처음 일치한 메시지를 쓴다. 최신을 고르는 규칙을 고정한다.
- 찾으면 저장본에 `messageId`를 채운다.
- 에이전트가 id를 지어내면(MCP 도구 설명에 id를 쓰라고 안내하면 일어날 수 있다 `[판단]`) 위조 id는 구제되지 않아 정상 인용이 버려진다. 그래서 MCP 스키마 설명·안내 문구는 "`messageId`는 대화 기록에서 직접 본 경우에만 쓰고 모르면 생략한다. 호스트가 채운다"를 싣는다(§6.1).

### 4.3 대조 규칙

- **대조 범위(말뭉치)**: 아래 표의 조건을 만족하는, 사람이 직접 입력한 메시지만, 최신순.

| 경로 | 범위 | 행 조건 | 원문 필드 | id 필드 |
|---|---|---|---|---|
| G2 세션 인라인 | 그 세션의 모든 스레드 | `items`에서 `kind = 'user_message'`이고 `input.origin = "owner"`(§4.3.1), `position` 내림차순 | `$.input.text` | `$.id` |
| G1 1:1 봇 GenUI | 블록의 `conversationId`와 그 봇 | `bot_chat_messages`에서 `bot_id`·`conversation_id` 일치, `role = 'user'`, `linked_approval_id IS NULL`, `linked_run_id IS NULL`, `seq` 내림차순 | `content` | `message_id` |
| R·R' 룸 | 그 룸 | `p4_room_messages`에서 `room_id` 일치, `origin_class = 'owner'`, `taint = 0`, `seq_order` 내림차순 | `body_text` | `msg_id` |

- 룸에서 `taint = 0`만으로는 부족하다: `bot`·`system`도 taint 0이다. 반대로 오염된 체인 안의 `owner` 메시지는 taint 1이다(관측 11). 그래서 `origin_class = 'owner'`와 `taint = 0`을 둘 다 요구한다.
- 승인·코딩 연결 봇 메시지를 제외하는 이유는 승인 답과 코딩 상태의 사본을 다른 곳에 두지 않는다는 규칙(관측 14)을 근거 인용이 우회하지 않게 하기 위함이다.
- **퍼지 중인 범위 제외**: 룸은 `p4_rooms.state = 'ARCHIVED'`이거나 `history_purge`에 `(kind='room', owner_id)` 행이 있으면, 1:1 봇 대화는 `bot_conversations.archived_at`이 있거나 `history_purge`에 `(kind='bot_conversation', owner_id)` 행이 있으면 말뭉치를 비우고 모든 `conversation_ref`를 `quote_not_found`로 닫는다. 퍼지는 큐에 넣는 즉시 보관 처리하지만 메시지는 60초 주기·배치 50행으로 지워지므로(`server-rs/crates/af-desk-db-base/src/storage_maintenance.rs:10`, `storage_maintenance_task.rs:17`) 그 사이 원문이 남아 있다. 1:1 봇 GenUI `POST`와 진행 중이던 룸 턴은 보관 여부를 보지 않고 카드를 저장하므로(`bot_genui_skills.rs:107-158`에 `archived` 확인 없음) 읽기 쪽에서 막아야 묘비 처리 뒤에 원문이 다시 들어오지 않는다. 세션은 퍼지 종류가 없다.
- 대기열에 들어 있어 에이전트가 아직 보지 못한 소유자 메시지도 `user_message` 행이므로(`write_sessions.rs:2264-2297`이 `should_queue`와 무관하게 삽입) 대조 범위에 들어간다. 사람이 쓴 문장이라 인용해도 위조가 아니다 `[판단]`.
- **범위 상한**: 최신순으로 최대 `MAX_CONVERSATION_SCAN_MESSAGES` = 200건, 원문 UTF-8 합계 `MAX_CONVERSATION_SCAN_BYTES` = 1 MiB. 한 건이 남은 바이트 예산을 넘으면 그 건을 읽지 않고 거기서 멈춘다(그 건이 첫 건이어도 마찬가지). 범위 밖 메시지는 명시 id가 있어도 `quote_not_found`다. 상수는 `decision_grounding_scalars.rs:9`의 `MAX_GENUI_BLOCKS_PER_ITEM` 옆 패턴으로 둔다 `[판단]`.
- **정규화·일치**: `quote`는 §4.1의 7단계 결과를 쓰고, 메시지 원문에는 1~3단계(개행 통일·공백 접기·trim)만 적용한 뒤 대소문자를 구분하는 부분 문자열 일치로 본다. 두 메시지에 걸친 인용은 일치하지 않는다(메시지를 잇지 않는다). 유니코드 정규화 형태(NFC/NFD)는 맞추지 않는다: 잠금 파일에 정규화 패키지가 없고(관측 27) 추가하려면 매니페스트를 바꿔야 한다. 한글 입력이 NFD로 저장되는 경로가 있으면 같은 글자가 불일치로 판정되지만 `quote_not_found`로 닫히는 방향이다. 4개 클라이언트가 보내는 한글 정규화 형태는 `[미확인]`이다(클라이언트 입력 방식에 달려 있고 이번 범위에서 코드로 확인하지 못했다).
- **비용**: 한 판정기 호출(세션은 어시스턴트 항목 하나의 블록 전부, 봇은 `POST` 하나, 룸은 제안 하나)에서 확인하는 서로 다른 `(messageId, quote)` 쌍을 `MAX_CONVERSATION_REF_CHECKS_PER_CALL` = 64개로 묶고 같은 쌍은 한 번만 확인한다. 초과 쌍은 `quote_not_found`로 닫는다(검사하지 못한 인용을 근거로 남기지 않는다). 말뭉치 메시지는 판정기 호출당 한 번만 읽고 한 번만 정규화한다(호출이 여러 번이면 말뭉치도 호출마다 새로 읽는다). 최악 입력은 카드당 근거 111개(`evidence-decision-cards.md` §5 계산값) × 말뭉치 1 MiB × 블록 8개(`MAX_GENUI_BLOCKS_PER_ITEM`, `decision_grounding_scalars.rs:9`)로 중복 제거 전 약 888 MiB `[계산값]`이고, 확인 쌍 64개 상한 뒤 호출당 최대 64 MiB 부분 문자열 탐색 `[계산값]`이다. 소요 시간은 측정하지 않았다 `[미확인]`. `T-ref-limits`가 이 최악 입력(한 호출에 64개 서로 다른 쌍 × 1 MiB 말뭉치)을 실행해 통과함을 확인한다.

#### 4.3.1 세션 소유자 표시 `input.origin`

세션 말뭉치가 사람이 쓴 입력만 담도록 소유자 입력 경로에서만 표시를 찍는다. 관측 7처럼 파생 브리프는 이전 에이전트의 답변을 담고 있고 PM 도구는 에이전트 문장을 다른 세션에 넣으므로 표시 없이는 에이전트 글이 사용자 발언으로 인용된다.

| | M-a: 소유자 경로에서만 `input.origin = "owner"` 표시 (**채택**) | M-b: 텍스트 모양으로 제외(`Its last reply:`·`Trigger context:` 등) | M-c: 소유자 메시지 id 별도 테이블 |
|---|---|---|---|
| 영향 범위 | `append_session_turn_guarded`·두 래퍼의 필수 인자 1개와 모든 호출자, 새 읽기 함수 | 말뭉치 필터 | 새 테이블·마이그레이션, 삽입마다 쓰기 |
| 장점 | 기본이 거절(fail-closed)이다. 새 호스트 경로가 생겨도 인자를 고르지 않으면 컴파일되지 않아 표시 없이 지나가지 못한다. 항목 JSON 안에 있어 세션 삭제와 함께 지워진다 | 변경 없음 | 항목 JSON 불변 |
| 단점 | 이미 저장된 레거시 항목은 표시가 없어 인용 불가. 호출자 약 130곳(시험 포함)을 한 번에 고친다 | 호스트가 새 문구를 추가하면 새는 열린 목록이다. 사용자가 같은 문구를 직접 쓰면 오차단 | 새 테이블, 삭제 연동 필요 |
| 트레이드오프 | 레거시 항목의 인용 가능성과 큰 기계적 변경을 받아들이고 오염 방지를 얻는다 | | |

- 표시 값은 `owner` 하나다. 표시는 `user_message` 항목을 만드는 턴(`messages`·`message`·`send`·`steer`·`respond`)에만 의미가 있고 `interrupt`·`stop`·`compact`는 항목에 입력 텍스트를 만들지 않으므로 표시를 쓰지 않는다.
- `append_session_turn_guarded`(`write_sessions.rs:1988`), `append_session_turn_with_model`(`:1977`), `append_session_turn_message`(`:1935`)가 모두 `origin: TurnOrigin`(`Owner`/`Host`)을 **기본값 없는 필수 인자**로 받는다. 기본값(예: 래퍼가 `Host`를 넘김)은 새 호출자가 소유자 입력을 `Host`로 두거나 반대로 호스트 입력을 `Owner`로 두는 실수를 컴파일러가 못 잡게 하므로 두지 않는다. 표시는 `input.origin`에 쓰고 요청 본문의 `origin` 필드는 읽지 않는다(`write_sessions.rs:2269-2277`이 `input`을 `text`·`attachments`로만 만든다).
- 서버 디스패치 경로에 같은 인자를 끝까지 전달한다: `dispatch_session_turn_action`(`sessions_inbox_orch.rs:158`), `dispatch_session_turn_action_inner`(`:188`), `dispatch_granted_role_turn`(`:167`), `dispatch_session_turn_action_locked`(`:357`)가 `TurnOrigin`을 받고 `:404`의 `append_session_turn_guarded`에 넘긴다.

운영 코드의 세션 턴 추가 호출자 전체(`7ce12ef4c`에서 `append_session_turn_*`와 디스패처 호출을 전수 확인):

| # | 호출자 | 위치 | 입력 출처 | 결과 |
|---|---|---|---|---|
| 1 | `POST /api/sessions/:id/{messages,steer,respond}` | `sessions_inbox_orch.rs:1434` → `dispatch_session_turn_action` | 소유자 HTTP | `Owner` |
| 2 | 세션 생성 첫 턴 | `:1071` (`append_session_turn_guarded` 직접) | 소유자 HTTP | `Owner` |
| 3 | 사이드챗 첫 질문 | `:1998` (`append_session_turn_message`) | 소유자 HTTP | `Owner` |
| 4 | 대기열 즉시 전송 `send-now` | `:2195` → `_locked` | 큐 행은 소유자 HTTP 큐 엔드포인트(`:2056-2099`)만 만들고 소비는 이 경로뿐 | `Owner` |
| 5 | 역할 깨우기 HTTP 엔드포인트 | `RouteRoleWakePort::deliver_wake`(`:617-626`) → `dispatch_granted_role_turn`(`:167`); 호출은 `:2379`, `:2475`와 홈 프로젝트 확정 전달 `deliver_home_binding`(`:927-935`)이 `WakeProvenance::User` 요청(`user_wake`, `:717`)만 만든다 | 소유자 HTTP | `Owner`(`grant.provenance() == WakeProvenance::User`일 때만; 그 밖의 출처는 `Host`) |
| 6 | 역할 깨우기 플릿 전이 알림 | `EnvRoleWakePort::deliver_wake`(`:664-710`) → `_locked`(`:696`); 요청 출처 `TransitionNotice`(`fleet_runtime.rs:474-480`) | 호스트 | `Host` |
| 7 | PM 에이전트 도구 `deliver_message` | `deliver_user_message_to_session`(`:292-340`, 디스패치 `:327`), 호출 `orchestration/pm_runtime.rs:595` | **에이전트가 쓴 문장** | `Host`(함수 이름과 달리 사용자 글이 아니다) |
| 8 | 한도 전환 재시도 | `:1868` → `dispatch_session_turn_action` | 호스트가 만든 프롬프트 | `Host` |
| 9 | 파생 세션 브리프 | `derived_sessions.rs:1143` | 호스트·이전 에이전트 답변 | `Host` |
| 10 | 한도 자동 재시도 프롬프트 | `session_runner.rs:8308` | 호스트 | `Host` |
| 11 | 자동화 실행 | `automation_engine.rs:1222`, `:1341` | 호스트 | `Host` |
| 12 | 중단 턴 | `orchestration/role_wake.rs:302`, `session_runner.rs:6192` (`interrupt`) | 호스트 | `Host`(입력 텍스트 없음) |

이 표가 호출자 전체다. 구현은 필수 인자라 목록에서 빠진 호출자가 있으면 컴파일이 실패한다. 시험 코드(`af-desk-db/tests`·`af-desk-server/src` 인라인 시험·`af-desk-server/tests`, 약 100곳)는 `Host`를 넘기도록 기계적으로 고치고, 소유자 표시가 필요한 시험만 `Owner`를 쓴다.

- 한계: 소유자 HTTP 경로를 에이전트나 외부 스크립트가 호출하면 구별되지 않는다. 이 신뢰 경계는 기존 세션 입력과 같고 새로 만들지 않는다 `[판단]`. 행의 `sender`(큐 요청 본문 값)는 출처 증거로 쓰지 않는다.
- 소유자 항목 읽기는 새 DB 함수가 한다: `items`에서 `session_id` 일치·`kind = 'user_message'`·`json_extract(data, '$.input.origin') = 'owner'`를 `position` 내림차순으로 최대 200건 읽는다. `items_thread_kind`는 `thread_id`가 두 번째 열이라 `kind` 조건만으로는 인덱스 이점이 없다(관측 9). 그래서 `items(session_id, position)` 인덱스(`items_session_position`)를 더했고 `dc4-db`의 `EXPLAIN QUERY PLAN` 시험이 인덱스 사용과 전체 스캔·임시 정렬 없음을 고정한다.
- 패키지 경계: `TurnOrigin` 시그니처 변경, 위 호출자 전부, 디스패처 전달은 **한 패키지(`dc4-db`)**에 둔다. 그렇지 않으면 `dc4-db`만 병합된 `main`에서 서버가 컴파일되지 않거나, 옛 시그니처를 남기는 shim이 필요해진다(§8 불변식).

### 4.4 호스트 검증 지점·순서·`code`

- 단계 순서는 **정규화(형식 규칙 포함) → `file_line` 실재 → `conversation_ref` 대조 → 블록 문자열 마스킹**이다. `dc3` 세션 경로는 현재 마스킹(`redact_block_strings`)이 정규화보다 앞서(관측 19) 비밀 인용이 마커로 바뀐 뒤 `Clean`으로 판정된다. 이를 `strip_option_name_controls` → `normalize_genui_block_agent_input` → 실재·대조 → `redact_block_strings`로 바꾼다. 마스킹이 뒤로 가도 인용은 이미 `Clean`이라 바뀌지 않고, 옵션 제목 등 다른 문자열 마스킹은 같다(`session_genui.rs:343-356`).
- 실재·대조를 별개 호출로 늘리지 않는다. `FileLineGrounder`(`decision_grounding.rs:57`)를 일반화해 `check`가 종류별로 분기하는 근거 판정기로 만들고 `conversation_ref` 판정기를 그 안에 둔다. 같은 `ground_claims`·`ground_card` 패스가 두 종류의 판정을 함께 적용하므로 이동·추천 제거·마지막 사유 규칙이 같고(`dc3` §3.2), 룸 `spec.grounded`는 한 패스가 끝난 뒤에만 건다(관측 18). 즉 룸 MCP 경로가 `grounded` 단축 때문에 대화 대조를 건너뛰지 않는다.
- 호출 지점은 네 곳이고 모두 같은 판정기를 쓴다. 대조 범위를 넘기려면 각 지점이 범위 정보를 판정기에 준다:

| 경로 | 지점 | 대화 범위 |
|---|---|---|
| 세션 인라인 | `session_runner.rs:5455-5469` → `session_genui.rs:343-356` | `session.id` |
| 1:1 봇 GenUI | `bot_genui_skills.rs:148` | 요청 경로의 봇 id와 본문 `conversationId`(관측 31, 없으면 범위 없음) |
| 룸 태그 | `room_runner.rs:3696-3700` → `RoomGroundingScope::ground` | `room_id` |
| 룸 MCP | `agy_routing.rs:1747-1756` → `RoomGroundingScope::ground` | `room_id` |

- 근거가 하나도 버려지지 않아도 호스트가 채운 `messageId`·정규화한 `quote`는 저장돼야 한다. `dc3`는 `dropped_evidence == 0`이면 컨테이너를 되쓰지 않고 돌아가므로(`decision_grounding.rs:297-299`) 판정기 요약에 `filled`(채운 id 수)를 더하고 `dropped_evidence == 0 && filled == 0`일 때만 돌아가도록 바꾼다. 룸은 `ground_action_proposal`이 항상 되쓴다(`:199-234`).
- 1:1 봇 GenUI 블록에 `conversationId`가 없으면 대화 범위가 없으므로 그 블록의 `conversation_ref`는 모두 `quote_not_found`다. 최근 대화를 추측하지 않는다. `conversationId`는 에이전트가 써서 보낸 값이지만 `bot_id`와 함께 쓰므로 같은 봇의 다른 대화까지만 닿는다(같은 소유자). 다른 봇의 대화는 `bot_id` 조건에 막힌다. 호스트는 본문 `conversationId`의 앞뒤 공백을 잘라 쓴다(`conversation_id`를 저장 형태와 맞춘다).
- 대화 범위를 정하지 못하거나 DB 읽기가 실패하면 검사를 건너뛰지 않고 `quote_not_found`로 처리한다(fail-closed, `dc3` §3.1과 같은 원칙).
- 코드: 새 `code`는 `quote_not_found`(메시지가 없음·사람이 쓴 메시지가 아님·`quote`가 없음·범위 밖·확인 쌍 상한 초과·범위 정하지 못함). 형식 위반은 기존 `invalid_evidence`다.
- 근거가 버려져 주장의 유효 근거가 0개가 되면 기존 N4로 `unverified`에 옮기고 `code`는 마지막에 버린 사유다. 추천의 근거가 모두 버려지면 N5로 추천을 제거하고 `code: "invalid_evidence"`다(`CONTRACTS.md` §26.8 6항, `dc3` §3.2).
- **Class B 끔**: `mcp_schema_compat::is_class_b_disabled()`(`AFDESK_B_OFF=1` 또는 `AF_B_OFF=1`, `mcp_schema_compat.rs:41-49`)가 참이면 `conversation_ref` 대화 대조를 하지 않는다. 대조 없이 근거로 남기면 위조가 통과하므로(fail-open) 끔 상태에서는 모든 `conversation_ref` 근거를 `invalid_evidence`로 버린다. 환경 변수는 `af-desk-server` 쪽에서만 읽는다. 시험은 환경 변수를 바꾸지 않고 순수 함수 `is_class_b_disabled_values(afdesk, legacy)`가 만드는 값을 판정기에 주입한다. `conversation_grounding.rs`는 Class B 경계를 이 한 파일에 두고 비어 있지 않은 `UNSHIP_TRIGGER` 상수를 선언한다(`w7b1_ratchets.rs:635-657`이 Class B 도입 파일마다 선언을 요구하고 한 PR에 한 파일로 격리하도록 강제한다). 다른 파일은 이 모듈의 함수만 호출하고 환경 변수를 직접 읽지 않는다. `af-desk-db`는 읽지 않는다(`w7b1_ratchets.rs:707-716`).
- 이 변경은 `file_line` 실재와 달리 `groundingSkipped`가 없다. 인용은 건너뛴 근거를 그대로 두면 위조가 통과하기 때문이다(`dc3` §3.2의 건너뜀 규칙을 쓰지 않는다 `[판단]`). 확인 쌍 상한 초과도 건너뛰지 않고 닫는다.
- 교차 확인(`dc2`)과의 관계: `format_evidence_ref`(`triangulation.rs:299-320`)는 모르는 종류를 `None`으로 버려 2차 판정자에게 인용 근거만 가진 주장이 근거 없음으로 보인다. `conversation_ref`는 `conv:verified:{messageId}` 참조 문자열로만 전달한다(IO 없음). 인용문 자체는 다른 프로바이더에 보내지 않는다: 고위험 행동이면 교차 확인이 자동 실행되고(`triangulation.rs:189-232`) 소유자가 쓴 문장 원문이 다른 회사의 모델로 넘어가는 것을 막기 위해서다. 대안(인용 앞 80자 전달)은 2차 판정자가 인용 내용을 평가할 수 있지만 원문 유출 경로와 퍼지 때 `votes[].evidenceRefs` 정리가 필요해 채택하지 않는다. `evidenceCheck`는 `file_line`만 확인하므로 인용은 확인 대상이 아니다. 이 변경은 `dc4-core-ref`의 `triangulation.rs` 범위다. 2차 판정자가 낸 투표 참조는 카드 전체(모든 옵션의 `impact`·`pros`·`cons` 주장과 추천 근거)에서 `format_evidence_ref`로 만든 검증된 `conv:verified:*` 집합과 앞뒤 공백을 자른 문자열이 정확히 같을 때만 `conv:`를 유지한다. 그 밖의 참조는 ASCII가 아닌 문자와 ASCII 제어 문자를 모두 지우고 소문자로 바꾼 값이 `conv:`를 포함하거나, 앞뒤 공백을 자른 값이 표시 라벨 `대화 인용`·`삭제된 인용`과 같으면 버린다.

### 4.5 표시 (클라이언트)

- 종류 라벨 `대화`, 주 줄 `“{정리한 quote}”`(정리는 §4.1의 저장 규칙; 정리한 값이 유니코드 스칼라 값 80개 초과면 앞 79개 + `…`, 기존 GPUI `trunc`가 `max-1`자 + `…`인 것과 같다 `evidence_decision_card.rs:250-258`. 기대 문자열은 `01`의 `expected.chips`와 `03`의 `chip`에 있다), 보조 줄은 `note`가 있을 때만. 원문 위치로 이동하는 동작은 이번 범위에 넣지 않는다 `[판단]`(네 화면 각각 대화 화면 스크롤 배선이 필요하고 칩 표시와 독립적으로 추가할 수 있다).
- 칩에 "확인됨"·체크 글리프·`done` 톤을 쓰지 않는다(`evidence-decision-cards.md` §4.7). 인용은 "그 문장이 사람이 쓴 메시지에 있다"만 증명하고 사용자가 그 의견을 가졌다는 증명은 아니다. 사용자가 붙여 넣은 제3자 글도 같은 메시지에 들어 있을 수 있다 `[판단]`. 라벨을 "요구"·"목표"가 아닌 "대화"로 둔 이유다.
- **`quote_not_found` 표시**: 네 클라이언트의 코드별 접미사 표(관측 23)에 `quote_not_found` → `(대화에 없음)`을 더한다. 형식은 기존과 같다(`{기존 본문} (대화에 없음)`). `invalid_evidence`는 기존 `(근거 형식 오류)` 접미사를 그대로 쓴다(`evidence_decision_card.rs:398`, `decision-card.tsx:35`, `DecisionCardModels.kt:27`, `DecisionEvidenceModels.swift`의 같은 표).
- **교차 확인 표시**: 투표 근거 참조 표시 규칙: `votes[].evidenceRefs`의 값이 정확히 `conv:purged`면 `삭제된 인용`, 그 밖에 `conv:`로 시작하는 값은 비어 있는 id(`conv:verified:`)나 알 수 없는 접미사를 포함해 모두 `대화 인용`으로 보이고 다른 참조는 그대로 둔다(원 `messageId`를 화면에 보이지 않는다). 치환은 모델 정리 단계든 렌더 단계든 상관없지만 중복 제거와 두 투표의 근거 차이 강조(`split_diff`)는 반드시 표시 문자열을 기준으로 비교하므로(원 참조로 비교하면 클라이언트마다 갈린다) `conv:verified:a`와 `conv:verified:b`는 `대화 인용` 하나이고 서로 다르다고 표시하지 않는다. 규칙과 기대값은 `03`의 `voteRefCases`·`voteRefDedupCases`에 있고 네 클라이언트 칩 패키지가 오프라인으로 구현·시험한다(`T-ref-convref-label`). 실서버 카드에서는 서버가 `conv:` 참조를 만드는 `dc4-core-ref` 뒤, 교차 확인은 룸 카드와 1:1 봇 GenUI에서만 일어나므로(세션 카드에는 투표가 없어 세션 E2E로는 확인할 수 없다) 룸·봇이 교차 확인 투표를 만들 때 `dc4-e2e-*`가 화면 표시를 덧붙여 확인한다.
- 구 클라이언트: 모르는 종류는 종류 문자열만 보여 준다(관측 24). 모르는 `code`는 접미사 없이 `[미확인]`으로 보여 준다(관측 23, `evidence-decision-cards.md` §2.6). 후방 호환이 유지된다.
- 고정 안내 문구: **소유자가 변경을 확정했다**(§9 결정 2). 호스트가 저장한 근거(세션 `genuiBlocks`, 1:1 봇 서버 GenUI, 룸 카드)에는 `"에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인"`을 쓴다. 상수와 그 상수를 고정한 시험이 8곳이다(관측 25). 네 클라이언트의 칩 패키지가 함께 바꾼다.
- **클라이언트가 직접 파싱한 비호스트 블록**(GPUI 봇·룸 대화의 인라인 `a2ui` 결정 블록, 관측 26)은 호스트가 대조하지 않았다. 이 블록에서는 다음을 지킨다.
  - `desk-protocol`의 `AgentInput` 정규화(`with_agent_input_evidence_normalized`)가 `conversation_ref`를 **무효 근거로 버린다**(`Stored` 모드는 종류와 정리한 `quote`가 비어 있지 않은지만 요구하며(§4.1) `AgentInput`에서만 거부한다). 그 주장은 `invalid_evidence`로 `[미확인]`에 표시된다. `Stored` 모드는 종류를 허용하므로 호스트가 저장한 블록은 영향이 없다.
  - 새 고정 안내 문구를 쓰지 않는다. 비호스트 블록은 기존 문구 `"에이전트 제시 근거 · 호스트는 형식만 확인"`을 유지한다(클라이언트가 형식만 확인하므로 사실이다). GPUI 렌더 컨텍스트에 `provenance: BlockProvenance`(`HostStored`/`ClientParsed`, 기본 `ClientParsed`)를 두고 `EvidenceNotice`가 이에 따라 문구를 고른다. 세션 호스트 항목·서버 GenUI·룸 카드만 `HostStored`로 설정한다. 설정 지점은 `thread_pane.rs:7914`·`:7982`(세션 호스트 저장 `genuiBlocks`의 `GenUiRenderContext`)와 봇·룸 창(`bots_pane.rs`)이다. `thread_pane.rs`를 빼면 세션 카드가 기본값 `ClientParsed`로 남아 옛 문구를 출력한다.
  - 같은 규칙을 다른 클라이언트에 적용할 필요가 있는지 확인했다: 웹과 iOS는 호스트 항목과 짝을 이룬 펜스만 가리고 직접 파싱해 그리지 않으며(관측 26), Android는 서버 GenUI 활동 매퍼만 쓴다(`GenUiActivityMapper.kt:57-80`). 이번 범위의 클라이언트 직접 파싱은 GPUI 한 곳이다.
  - 장기적으로는 봇 대화 펜스도 세션처럼 서버가 정규화·저장하는 방안(Opus 차단-2 (b))이 있다. 이번에는 파급(봇 대화 저장·와이어 변경)이 커서 하지 않고 (a)를 채택한다.

### 4.6 개인정보·비밀·퍼지

- 인용은 사용자가 이미 대화에 쓴 문장이고 같은 소유자의 카드에만 실린다. 모바일 푸시 본문에는 카드 내용이 실리지 않는다(관측 32).
- 비밀 문자열은 두 겹으로 막는다: 형식 규칙 5·6단계가 원문 인용 단계에서 막고(§4.1), `dc3`가 넓힌 블록 전체 마스킹이 저장 직전에 한 번 더 건다(§4.4의 순서 변경 뒤에도 마지막에 있다).
- 원문 메시지 본문은 저장·전송하지 않는다. 호스트는 대조에만 읽고 메모리에서 버린다.
- **퍼지**: 사용자가 대화(`bot_conversation`)나 룸을 명시 퍼지해도 카드에 최대 200자 원문 인용이 남는다(관측 13: 퍼지는 카드·GenUI 블록을 건드리지 않는다). 저장 정책의 "명시 삭제만 허용" 약속과 어긋나지 않도록 다음 세 단계로 닫는다.
  1. **시작 시 묘비**: 퍼지 행(`history_purge`)을 만드는 두 함수 모두에서 같은 트랜잭션 안에서 묘비 함수를 부른다. 룸은 `enqueue_history_purge("room", room_id)`(`server-rs/crates/af-desk-db-base/src/storage_maintenance.rs:484`), 봇 대화는 `enqueue_bot_conversation_purge`(`:525`)다. 후자는 전자를 호출하지 않고 자체 트랜잭션에서 `history_purge`에 쓰므로 두 곳에 각각 훅을 둔다(`enqueue_history_purge`의 `bot_conversation` 종류 분기에도 같은 함수를 부른다). 묘비는 `p4_room_owner_cards`의 해당 `room_id` 행(`options_json`·`evidence_json`)과 `bot_genui_blocks`의 해당 `conversation_id` 행(`block_json`)에서 모든 `conversation_ref` 근거의 `quote`를 바꾼다.
  2. **읽기 제외**: §4.3의 "퍼지 중인 범위 제외"가 시작 직후부터 새 인용 통과를 막는다. 그래서 퍼지 시작 뒤에 저장되는 카드에는 원문 인용이 들어오지 않는다.
  3. **완료 시 재적용**: `run_history_purge_batch`가 `history_purge`를 `done = 1`로 바꾸는 `room`·`bot_conversation` 두 완료 분기에서 묘비 함수를 한 번 더 부른다. 시작 뒤 저장된 카드가 있더라도 완료 시점에 남은 원문이 없게 하는 안전장치다. 1:1 봇 GenUI 블록은 저장·갱신 트랜잭션 안에서도(대화에 퍼지 행이나 `archived_at`이 있으면) 같은 묘비를 바로 적용하므로 시작 뒤 저장된 블록에는 원문이 남지 않는다. 룸 카드는 완료 시 재적용이 닫는다.
  - 묘비 형식: `{ "kind": "conversation_ref", "quote": "[삭제된 인용]" }`(`messageId`·`note` 제거 — 묘비 텍스트 자체가 표시라 별도 표시 값을 두지 않는다. 보조 줄이 없어 칩은 `대화 “[삭제된 인용]”` 한 줄이다, 8 스칼라 값이라 입력 규칙의 6자 최소도 만족한다). 저장 규칙은 정리한 `quote`가 비어 있지 않으면 유효하고 정리가 묘비에서 항등이므로(§4.1) 칩은 `대화 “[삭제된 인용]”`으로 보인다. 빈 문자열로 두지 않는다.
  - 같은 묘비 함수가 `triangulation.votes[].evidenceRefs`의 `conv:` 접두사 항목도 `conv:purged`로 바꾼다. 새 카드는 `conv:verified:{messageId}`만 갖지만(§4.4) 이미 저장된 카드와 안전을 위해 남긴다.
  - 세션은 항목과 `genuiBlocks`가 같은 행이라 세션 삭제 때 함께 사라진다.
  - 구현은 `dc4-db`이고(`af-desk-db`는 Class A로 환경 변수를 읽지 않으며 묘비는 켜짐·꺼짐과 무관하게 항상 적용한다) 시험 `T-ref-purge`(순차)와 `T-ref-purge-race`(퍼지를 큐에 넣은 뒤 대조 → `quote_not_found`, 완료 시 재적용)가 원문 인용 0건을 단언한다.

### 4.7 영향 범위·계약 변경

- `server-rs/af-desk-server`: `decision_evidence.rs`(허용 키·순수 규칙·저장 모드 검증·MCP 근거 스키마·요약 필드·상수), `decision_grounding.rs`(판정기 일반화·`filled`·`grounded` 순서), `session_genui.rs`(단계 순서), `session_runner.rs`(범위 정보), `routes_batch3/bot_genui_skills.rs`, `room_runner.rs`, `agy_routing.rs`(스키마 설명·MCP 경로), 신규 `conversation_grounding.rs`(Class B 경계, `UNSHIP_TRIGGER`), `triangulation.rs`(`format_evidence_ref`). `sessions_inbox_orch.rs`의 `TurnOrigin` 전달은 `dc4-db` 범위다(§4.3.1).
- `server-rs/af-desk-db`: 말뭉치 읽기 함수 3종(신규 파일), `write_sessions.rs`(`TurnOrigin`·`input.origin`)와 그 호출자 전부(§4.3.1 표, 서버 호출 지점 포함), `storage_maintenance.rs`(묘비·완료 시 재적용), 신규 마이그레이션 1개(`decision_card_metrics` 테이블 §5.2와 인덱스 `items(session_id, position)`·`p4_room_owner_cards(room_id)`·`bot_genui_blocks(conversation_id)`), 직전 항목 읽기 함수 `session_item_before`.
- `experiments/desk-gpui/crates/desk-protocol/src/decision_evidence.rs`·`genui.rs`: `EvidenceItem`에 `messageId`·`quote`, 저장 규칙(§4.1의 저장 규칙, `:837-981`의 근거 검증 미러에 분기 추가), `AgentInput`의 `conversation_ref` 거부.
- 클라이언트 4곳: 칩, 형식 검증, `quote_not_found` 접미사, 고정 안내 문구, iOS는 `DecisionEvidenceJsonParser.swift:13-25`의 필드 수동 파싱에 두 키 추가, GPUI는 `provenance`(`BlockProvenance`).
- `CONTRACTS.md` §26.8: 2항 `conversation_ref`, 5항 `quote_not_found`, 11항 대조 규칙과 저장 규칙, 12항 지표. 변경 기록 3행(대조·지표)과 4행(저장 규칙 정리)이고 `DESIGN.md` §13에도 각각 행이 있다.
- 공용 픽스처: `01-quote-verification.json`(51건), `02-quote-normalization.json`(정규화 23건, `messageId` 8건), `03-stored-evidence-chips.json`(저장 규칙 24건, 접미사 4건, 투표 참조 표시 7건, 중복 제거 1건; 서버 저장 검증기와 네 클라이언트가 함께 쓴다)이다. 코어 DB 시험이 `01`의 `corpus`를 DB에 심어 대조하고(생성 행 `repeat`·`textRepeat` 표기와 `ownerMarker`·`classBOff`는 픽스처 `rule`에 정의), 클라이언트는 `01`의 `expected.chips`와 `03`을 확인한다. `02`의 입력 규칙은 클라이언트에 미러하지 않는다.

## 5. 선택 결과 지표 (#618 3번)

### 5.1 기록할 값

카드가 생성될 때 한 번, 선택될 때 한 번 기록한다. 개수와 닫힌 코드 키만 있다.

| 필드 | 시점 | 값 | 출처 |
|---|---|---|---|
| `surface` | 생성 | `session`/`bot`/`room` | 호출 지점 |
| `option_count` | 생성 | 옵션 수 | 정규화 결과 |
| `claims_total` | 생성 | 정규화에서 빈 텍스트·금지 문구로 버린 주장을 제외한 입력 주장 수(옵션별과 블록 수준 합계). 정규화에서 `unverified`로 옮긴 주장은 포함하고 실재·대조 전에 센다 | 정규화 요약 확장 |
| `claims_grounded` | 생성 | 모든 호스트 단계(정규화·`file_line`·`conversation_ref`)를 거친 뒤 유효 근거가 1개 이상 남은 주장 수 | 〃 |
| `unverified_count` | 생성 | 호스트가 옮긴 `unverified` 항목 수(주장과 추천 포함), 표시 상한(24건) 절삭 **전** 값. 에이전트가 직접 적은 `[미확인]`은 세지 않는다 | 〃 |
| `unverified_overflow` | 생성 | `unverifiedOverflow` 값 | 〃 |
| `evidence_dropped` | 생성 | 모든 단계에서 버려진 근거 항목 수. 주장이 남은 부분 탈락과 추천 근거를 포함한다. 버려진 주장이나 `evidence_rejected` 컨테이너에 달려 있던 근거는 세지 않는다(그 항목 수는 `claims_total`·`evidence_rejected` 코드로 따로 드러난다) | 〃 |
| `grounding_skipped` | 생성 | `dc3`의 `groundingSkipped` | 〃 |
| `recommendation_state` | 생성 | `none`/`kept`/`removed` | 정규화 요약(`decision_evidence.rs:215-221`) |
| `codes_json` | 생성 | `{ "<code>": <개수> }` — 호스트가 옮긴 항목마다 그 항목의 최종 `code` 하나를 센다(절삭 전, 합계 = `unverified_count`). 키는 `no_evidence`·`invalid_evidence`·`option_mismatch`·`evidence_rejected`·`file_not_found`·`line_out_of_range`·`quote_not_found` 중에서만 | 열거형 상수 |
| `kinds_json` | 생성 | `{ "<kind>": <개수> }` — 최종 저장 카드에 남은 근거 항목을 종류별로 센다: 옵션·블록 수준 주장의 근거와 `recommendation.evidence`를 포함하고 `unverified` 항목 안의 근거는 제외한다. 키는 `file_line`·`command_output`·`measured_value`·`link`·`conversation_ref`·`other` | 열거형 상수 |
| `selected_at` | 선택 | 시각 | 서버 시계 |
| `selected_index` | 선택 | 선택한 옵션의 0 기반 순번. 알 수 없으면 `NULL` | 5.3 |
| `selected_is_recommended` | 선택 | 추천이 있고 일치하면 1, 불일치 0, 추천 없음·순번 모름 `NULL` | 카드의 추천 옵션 순번과 비교 |

- 기록 대상: 세션·1:1 봇의 GenUI 블록 중 `kind`가 `choice_list` 또는 `form`인 것과 룸의 모든 `action_proposal` 카드다(`bot_genui_skills.rs:107-158`은 `metric_card` 같은 다른 종류도 받지만 결정 카드가 아니므로 기록하지 않는다). 계산 단위의 정답은 `01-quote-verification.json`의 `expected.metrics`(단일 주장 카드의 `claimsTotal`·`claimsGrounded`·`unverifiedCount`·`codes`·`evidenceDropped`·`kinds`·`recommendationState`)와 `T-met-record`가 고정한다.
- #618이 요구한 항목(고른 옵션, 추천 일치 여부, `[미확인]` 개수, 강등 사유 코드별 개수, 근거 종류별 개수)이 모두 채워진다. 근거 품질의 분모는 `claims_total`이고 `command_output` 비율은 `kinds_json`에서 계산한다.
- 이 지표는 도구 출력 저장안(보류)을 다시 판단할 근거로 쓴다(#618 3번). 판단 기준 값은 이 문서가 정하지 않는다.

### 5.2 저장 구조 결정

| | S1: 전용 테이블 `decision_card_metrics`, 카드당 1행 (**채택**) | S2: 각 저장소에 `stats` 객체 내장 | S3: 추가 전용 이벤트 테이블 | S4: 저장 없이 읽을 때 계산 |
|---|---|---|---|---|
| 영향 범위 | 마이그레이션 1개, `af-desk-db` 신규 파일, 읽기 API 1개 | 세 저장소 JSON 확장, 와이어·클라이언트 시험 | 마이그레이션 1개 | 읽기 API만 |
| 장점 | 집계가 한 테이블 한 쿼리. 와이어 변경 0이라 클라이언트 영향 0 | 마이그레이션 없음. 세션·룸 삭제 때 지표가 같이 사라짐 | 순서·시각이 남는다 | 저장 증가 없음 |
| 단점 | 새 테이블이 개인정보 목록에 하나 늘어난다(5.4). 삭제 연동이 불가능하다 | 지표가 클라이언트에 노출되는 와이어가 된다. 집계에 세 곳 JSON을 `json_each`로 훑는다 | 한 카드 집계에 조인, 행 2배 | 생성 시점에만 아는 값(버려진 근거 수, 코드별 개수)이 저장본에 없어 복원 불가(관측 16: 요약은 반환값일 뿐 저장하지 않는다) |
| 트레이드오프 | 새 테이블을 받아들이고 집계·와이어 단순성을 얻는다 | | | |

S1로 정한다. 마이그레이션 디렉터리명은 기존 관례를 따른다(`YYYYMMDDHHMMSS_이름`, 최신 `20261209010000_af_run_seals`). `CHECK`로 열거·JSON 유효성을 묶는 관례는 `migrations/20261208010000_bot_genui_blocks/migration.sql:16-18`을 따른다.

- 열: `card_key TEXT PRIMARY KEY`, `surface TEXT NOT NULL CHECK(surface IN ('session','bot','room'))`, `created_at INTEGER NOT NULL`, 5.1의 정수 열들, `recommendation_state TEXT NOT NULL CHECK(... IN ('none','kept','removed'))`, `codes_json TEXT NOT NULL CHECK(json_valid(codes_json))`, `kinds_json TEXT NOT NULL CHECK(json_valid(kinds_json))`, `selected_at INTEGER`, `selected_index INTEGER`, `selected_is_recommended INTEGER CHECK(... IN (0,1))`.
- 행당 크기는 정수 약 14개와 짧은 JSON 두 개라 수백 바이트로 `[판단]`(실측 없음). 자동 정리(보존 기간)는 이번에 두지 않는다. 정리 주기는 별도 결정이다 `[판단]`.
- 코드·종류별 개수를 열로 두면(C1) 새 `code`·`kind`마다 마이그레이션이 필요하다. JSON 맵(C2, 채택)은 새 키를 마이그레이션 없이 받되 키 집합을 코드가 열거형으로 닫는다.

### 5.3 기록 주체와 카드 키

- **기록은 모두 `af-desk-server`(Class B)에서 한다.** `af-desk-db`는 Class A 접두사라 `AFDESK_B_OFF`를 읽지 못하고(관측 28) 지표 기록을 직접 하지 않는다. `af-desk-db`는 평범한 함수만 둔다: `insert_decision_card_metrics(row)`(이미 있으면 무시)·`record_decision_card_selection(card_key, selected_at, selected_index, is_recommended)`(`selected_at IS NULL`일 때만 갱신)·집계 함수. 서버 모듈 `decision_metrics.rs`가 `mcp_schema_compat::is_class_b_disabled()`를 읽고(시험은 `is_class_b_disabled_values` 값을 주입) 꺼져 있으면 호출하지 않는다. 이 파일이 지표 쪽 Class B 경계이며 비어 있지 않은 `UNSHIP_TRIGGER` 상수를 선언한다(`w7b1_ratchets.rs:635-657`). 다른 파일은 이 모듈 함수만 호출한다.
- **카드 키**: `card_key = hex(sha256("{surface}\0{scope_id}\0{card_or_block_id}"))[..32]`(앞 32 hex). `\0`은 NUL 구분자이고 `scope_id`는 세션 `session_id`·봇 `bot_id`·룸 `room_id`다. `card_or_block_id`는 세션 `"{item_id}:{fence_index}"`(관측 20), 1:1 봇 `block_id`, 룸 `card_id`다. 생성 훅과 선택 훅이 이 한 함수(`decision_card_key(surface, scope_id, id)`)를 공유한다.
- **세션 생성 기록 시점**: 블록 id의 `item_id`는 `complete_session_turn_with_params` 트랜잭션 안에서 만들어지므로(관측 20) `session_runner.rs`가 완료 호출이 돌려준 `itemId`로 카드 키를 계산해 그 뒤에 기록한다. 블록 쪽 요약은 `build_session_genui_blocks`가 `fenceIndex`와 함께 돌려주는 구조체(`SessionGenuiBlocks { entries, stats }`)에서 가져온다. 완료 호출이 실패하면 기록하지 않는다.
- **룸 생성 기록**: 태그·MCP 경로 모두 카드 저장이 `room_runner.rs`의 `commit_p4_room_bot_turn` 한 곳(`:4044`)이므로 기록 호출은 `room_runner.rs`에 둔다. 현재 `RoomBotTurnOutcome`(`rooms.rs:298-303`)에는 새 카드 id가 없으므로 `created_card_ids: Vec<String>`을 더하고(`insert_owner_card_tx`가 만드는 `card_id`를 모아 이 커밋이 만든 `action_proposal` 카드만 담는다, `rooms.rs:1139-1150`) 이 변경은 `dc4-db`에 둔다. 판정 요약은 `ActionProposalSpec.evidence_summary`가 이미 제안과 함께 이동하므로(MCP 경로도 `agy_routing.rs:1762-1769`가 같은 제안을 슬롯에 넣는다) 판정기가 그 요약에 합쳐 넣고 `room_runner.rs`가 읽는다 `[판단]`; 이 흐름의 실제 필드 배선은 구현 시 확인한다 `[미확인]`. 1:1 봇: 저장된 `block_id`로 기록한다.

선택을 잡는 지점:

| 경로 | 잡는 지점 | 선택 순번 결정 |
|---|---|---|
| 룸 카드 | `handle_room_card_commit`이 확정에 성공한 직후(`bots_platform.rs:3143-3166`, 서버 쪽) | 요청 본문 `optionId`를 카드 `optionsJson` 배열에서 찾아 순번을 얻는다. 못 찾으면 `NULL`. **`actionKind: "dismiss"`(`bots_platform.rs:3272-3281`)는 선택이 아니다**: 행에 `selected_at`을 쓰지 않는다 |
| 1:1 봇 GenUI | 제출 성공 직후 서버 쪽(`bot_genui_skills.rs:173-` 경로가 `submit_bot_genui_block`을 부른 뒤, 관측 30) | 제출 값 객체의 문자열 값 중 블록 옵션 id와 정확히 일치하는 값이 **하나뿐이면** 그 옵션 순번, 아니면 `selected_at`만 기록하고 `selected_index`는 `NULL`. 키 이름에 의존하지 않는다. 현재 GPUI는 서버 GenUI에 `on_select_choice`를 연결하지 않아(관측 30) 이 경로의 선택 클라이언트가 없고, 제출은 폼 값 형태다 |
| 세션 인라인 | 소유자 HTTP 디스패치(`sessions_inbox_orch.rs:1434`의 `messages`·`steer`·`respond`와 `send-now` `:2195`)가 `Owner`로 새 `user_message` 항목을 만든 직후 서버 쪽(`_locked`의 `:404` 근방). 세션 생성 첫 턴(`:1071`)과 사이드챗(`:1998`)은 앞 항목이 없어 선택 지점이 아니다 | "바로 앞 항목"은 **같은 `session_id`에서 새 항목의 `position`보다 작은 것 중 가장 큰 `position`**의 항목이다(스레드 무관). 그 항목이 `genuiBlocks`를 가진 어시스턴트 항목이고 새 텍스트를 trim한 값이 그 블록 옵션 표시 이름(`title` → `label` → `id`, `dc3` §3.4)을 trim한 값과 정확히 같으면 그 옵션. 한 항목에 블록이 둘 이상이면 `fenceIndex`가 가장 작은 일치 블록을 쓴다. 역할 깨우기 HTTP(§4.3.1 5번, `WakeProvenance::User` → `Owner`)도 이 지점을 지나므로 선택으로 센다. `form` 블록은 옵션을 갖지 않으므로 세션 인라인 선택 대상이 아니다. `id`·표시 이름이 모두 비어 있는 옵션은 어떤 문장과도 일치하지 않는다 |

세션 선택 기록의 대안:

| | M1: 서버가 메시지 텍스트로 추정 (**채택**) | M2: 메시지 요청에 `decisionSelection { blockId, optionId }`를 명시 |
|---|---|---|
| 영향 범위 | 서버 한 곳(`decision_metrics.rs`)과 읽기 함수 1개 | 메시지 요청 DTO, 4개 클라이언트 전송 코드, `gen-ts-contracts` 생성물 |
| 장점 | 클라이언트·와이어 변경 0. `dc3` §3.4가 네 화면이 같은 문자열을 보낸다고 고정했다 | 사용자가 같은 문장을 직접 쳤는지 구분 |
| 단점 | 옵션 이름과 같은 문장을 직접 입력해도 선택으로 집계된다 | 네 클라이언트를 `dc3` 뒤에 다시 바꾼다 |
| 트레이드오프 | 약간의 과집계를 받아들이고 클라이언트 영향을 없앤다 | |

M1로 정한다. 사용자가 옵션 이름을 그대로 직접 쳐도 사실상 그 옵션을 고른 것이라 지표 목적에서 오차가 작다 `[판단]`. 소유자 지점에서만 추정하므로 호스트 경로 메시지는 선택으로 세지 않는다. 추가 읽기는 새 항목 바로 앞 항목 1건이다(`items_session_position` 인덱스, `write_sessions.rs`의 `MAX(position)` 읽기도 같은 인덱스를 쓴다). 읽기는 `decision_metrics.rs`의 단일 쿼리 하나다. 새 항목 `id`로 `position`을 서브쿼리로 찾아 그보다 작은 `position` 중 가장 큰 항목의 `id`와, `kind = 'assistant_message'`일 때만 `data`를 돌려준다(`items_session_position` 인덱스를 쓰고 어시스턴트가 아닌 항목의 본문은 읽거나 파싱하지 않는다). `dc4-db`의 `session_item_before`는 이 쿼리가 쓰지 않으므로 운영 호출자는 말뭉치 시험뿐이다.

첫 선택만 센다: 행의 `selected_at`이 이미 있으면 갱신하지 않는다.

구현에서 정한 세부(`dc4-core-metrics`):

- 세션 선택의 새 항목 `position`: 항목 추가 응답(`append_session_turn_guarded`)은 `itemId`만 돌려주고 `position`이 없다. 위 단일 쿼리가 `itemId`로 새 항목의 `position`을 서브쿼리로 얻어 바로 앞 항목을 읽으므로 거슬러 올라가는 반복이 없다. 새 항목을 못 찾거나 앞 항목이 어시스턴트 항목이 아니면 기록하지 않는다.
- 요약의 확장 위치: `EvidenceNormalizationSummary`가 `claims_total`·옮긴 항목의 코드별 개수·`GroundingSummary`를 `extra`(`SummaryExtra`) 상자에 함께 가진다(상자는 `RoutingCall`·`TurnExecutionResult` 열거형 크기를 키우지 않으려는 것이다). `normalize_genui_block_agent_input`은 컨테이너별 요약을 합쳐 돌려주고, 정규화가 구조 오류로 근거를 통째로 버린 블록은 `evidence_rejected` 한 건을 옮긴 항목으로 세며 `claims_total`은 0이다. 룸은 `FileLineGrounder::ground_action_proposal`이 판정 요약을 `spec.evidence_summary.extra.grounding`에 넣고 `parse_and_ground_room_response`가 판정한 제안을 `parsed.action_proposal`에 되돌려 쓰므로 태그·MCP 두 경로가 같은 요약을 `room_runner.rs`에 넘긴다. 룸에서 정규화가 근거를 통째로 줄인 경우(`ShrinkEvidence`)와 판정 뒤 근거가 크기 제한을 넘어 `evidence_rejected` 카드로 바뀐 경우는 단계별 요약이 최종 카드와 어긋나므로, 최종 `spec.evidence`가 그 카드이면 `unverified_count = 1`·`codes = {evidence_rejected: 1}`·`recommendation_state = none`·`unverified_overflow = 0`으로 기록한다. 이때 `claims_total`·`grounding_skipped`·`claims_grounded`·`evidence_dropped`는 단계별 값과 최종 옵션에서 센 값을 그대로 두며(교체된 카드에는 주장 단위 정보가 없다), 최종 카드가 `evidence_rejected_card()`와 같은지로 판정한다.
- 세션 생성 기록은 `SessionGenuiBlocks.stats`(블록마다 정규화·판정 요약)와 저장된 블록에서 `CardMetrics`를 계산한다. 구조 값(`option_count`·`claims_grounded`·`kinds_json`·`unverified_overflow`)은 최종 저장 블록에서 세고, 개수(`claims_total`·`unverified_count`·`evidence_dropped`·`codes_json`)는 단계별 요약을 더한다. Class B가 꺼져 있으면 계산도 하지 않는다.
- 1:1 봇 선택은 제출 뒤 저장된 블록을 다시 읽어 옵션 id를 정하고, 룸 선택은 `actionKind: "dismiss"`가 아니라 `committed`로 확정된 경우에만 기록한다.

### 5.4 개인정보

| 사항 | 결정 | 이유 |
|---|---|---|
| 원문 | 저장하지 않는다. 주장 문장·경로·인용·명령·출력·옵션 제목·옵션 id를 저장하지 않는다 | #618: 개수와 코드만 기록 |
| 옵션 id를 못 쓰는 이유 | 에이전트가 쓴 문자열(ASCII 식별자 64자까지, `agy_routing.rs:870-885`)이라 문장을 담을 수 있다. 순번(정수)만 저장 | 닫힌 값만 남기기 위함 |
| 카드 식별자 | 5.3의 해시 `card_key`. 원래 id는 저장하지 않는다 | 행에 대화 내용이 없다 |
| 연결 가능성 | **가명이지 비연결이 아니다.** 소금이 없는 해시이고 원래 id(`session_id`·`room_id`·`card_id`)가 같은 DB에 있으므로 DB를 가진 사람은 id로 키를 다시 계산해 행을 카드에 연결할 수 있다. 외부로 나가는 집계 API는 카드별 행을 노출하지 않는다 | 선택 갱신이 같은 해시를 찾아야 하므로 키가 결정적이어야 한다 |
| 삭제 연동 | 하지 않는다(해시에서 원래 id를 얻을 수 없다). 행에는 개수와 코드만 있다 | 퍼지 종류가 `room`·`bot_conversation`뿐인 것(관측 13)과 별개다 |
| 대안 | 원래 id를 저장하고 `history_purge`와 세션 삭제에 연동 | 행이 대화에 직접 연결되고 연동 지점이 세 곳으로 늘어난다 |
| 접근 | 집계 API만. 카드별 행 목록·`card_key` 조회는 노출하지 않는다 | 행 단위 접근을 막는다 |
| 꺼짐 | Class B다. `AFDESK_B_OFF`가 켜지면 서버가 기록하지 않는다(5.3) | 영구 코어(Class A)가 아니다(`ADR-0002` §2.3) |

### 5.5 읽기와 집계

- `GET /api/decision-metrics/summary?since=<ms>&surface=<session|bot|room>`(`features/read_api/decision_metrics.rs` 신설, 형태는 `usage.rs:148-154`를 따른다). 응답: 카드 수, `claims_total`·`claims_grounded`, 코드별 합계, 종류별 합계, 카드당 평균 `[미확인]` 수, 선택 수, 추천 일치율(`selected_is_recommended = 1` / 추천이 있는 선택). `command_output` 비율은 `kinds_json`의 `command_output`을 종류별 합계로 나눈 값이며 응답이 둘 다 돌려준다.
- 잘못된 쿼리: `since`가 정수가 아니거나 `surface`가 허용 값 밖이면 `400`(`invalid_since`·`invalid_surface`, `DbError::InvalidInput` 형태). 빈 결과는 `200`과 0 합계다. 지표가 Class B로 꺼져 있으면(`is_class_b_disabled()`) `404`와 코드 `decision_metrics_disabled`를 돌려준다. 꺼진 기능을 빈 합계로 응답하면 "카드 0건"으로 오인되기 때문이다.
- CLI 아닌 이유: `af-desk-tools`는 `af-desk-db`를 의존하지 않아(관측 28) DB를 직접 열려면 `Cargo.toml` 변경이 필요하다. 이 슬라이스는 매니페스트를 바꾸지 않는다.
- 클라이언트 화면은 이번에 없다. 읽기 전용 서버 API이고 클라이언트 표시를 가리는 규칙(`docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`)의 대상이 아닐 것으로 본다 `[판단]`.

### 5.6 영향 범위·계약 변경

- `af-desk-db`: 마이그레이션(`decision_card_metrics` 테이블과 `items_session_position`·`p4_room_owner_cards_room_idx`·`idx_bot_genui_blocks_conversation` 인덱스), 신규 `decision_metrics.rs`(평범한 삽입·갱신·집계 함수), `conversation_quotes.rs`(말뭉치 읽기와 `session_item_before`), `rooms.rs`(`RoomBotTurnOutcome.created_card_ids`).
- `af-desk-server`: 정규화·판정 요약 확장(`decision_evidence.rs`·`decision_grounding.rs`), 신규 `decision_metrics.rs`(기록·키·끔 판정·`UNSHIP_TRIGGER`), 생성 기록 호출(세션 `session_runner.rs`, 룸 `room_runner.rs`, 봇 `bot_genui_skills.rs`), 선택 기록 호출(`bots_platform.rs`, `bot_genui_skills.rs`, `sessions_inbox_orch.rs`), 읽기 API 신규 `features/read_api/decision_metrics.rs`와 라우터 등록 `routes_batch1/mod.rs:6`·`:78`(`features/read_api/mod.rs`는 `pub mod` 선언만 가진다). `lib.rs`(`pub mod decision_metrics`), `conversation_grounding.rs`(시험 코드만: `expected.metrics` 단언), `tests/dc4_decision_metrics_e2e.rs`와 `tools/check-adr-ci.sh`·`tools/test-check-adr-ci-ssot.sh`(시험 등록)도 바뀐다. `agy_routing.rs`는 건드리지 않는다.
- `CONTRACTS.md` §26.8 12항(지표 저장은 Class B, 개수·코드만, 첫 선택만 집계, 가명 키)과 변경 기록. 이 PR에서 고쳤다.

## 6. 부정형 지침을 대안 지시로 바꾸기 (#618 4번)

### 6.1 바꿀 문장

| 위치 | 현재 | 바꿀 문장(영어 프롬프트 유지, 모델이 따를 행동을 지시) |
|---|---|---|
| `decision_evidence.rs:35` (`DECISION_EVIDENCE_GUIDANCE`) | `Do not infer.` | `Write only claims you can attach evidence to; list everything else under card-level \`unverified\`.` |
| 〃 | `Never write \`origin\`, \`code\`, or \`triangulation\`.` | `Leave \`origin\`, \`code\`, and \`triangulation\` to the host: the host sets \`origin\` and \`code\` while it normalizes your card, and sets \`triangulation\` only when it runs a cross-check.` |
| `:37` (`DECISION_EVIDENCE_PROSE_GUIDANCE`) | `Do not infer.` | `Write only claims you can attach evidence to, and put the rest under the [미확인] heading.` |
| `:41` (`ROOM_TAG_PROPOSAL_EVIDENCE_GUIDANCE`) | `Do not infer: a claim without evidence is moved to [미확인] by the host.` | `Attach evidence to each claim; the host moves a claim without evidence to [미확인].` |

- `origin`·`code`는 저장 뒤가 아니라 호스트가 정규화하는 동안 채우고, `triangulation`은 교차 확인이 실행될 때만 채워진다(`evidence-decision-cards.md` §4.7). 대체 문장이 이 사실에 맞게 쓴다.
- 같은 문장 안에서 근거 종류 나열에 `conversation_ref`(`{"kind":"conversation_ref","quote":"..."}`: 사용자가 이 대화에서 한 말을 그대로 옮긴 인용, `messageId`는 대화 기록에서 직접 본 경우에만 쓰고 모르면 생략)를 더하고, MCP 도구 설명(`agy_routing.rs:380`)과 `evidence_item_schema`(`decision_evidence.rs:277`)의 설명도 같은 문장으로 맞춘다.
- 1:1 봇과 룸 심층 탐색의 산문 안내(`DECISION_EVIDENCE_PROSE_GUIDANCE`)에는 `conversation_ref` 안내를 넣지 않는다. 이 경로의 블록은 호스트 검증 대상이 아니어서 `conversation_ref`가 `[미확인]`으로 표시된다(§4.5, `CONTRACTS.md` §26.8 11번). 안내는 세션 전용 상수 `SESSION_DECISION_EVIDENCE_PROSE_GUIDANCE`만 담는다.
- 세 상수를 참조하는 시험은 상수 값을 사용한다(관측 21). 문구 문자열 자체를 고정한 소스 시험은 `server-rs`에 없다(`Do not infer`·`Never write` 직접 검색에서 `decision_evidence.rs` 상수 정의 3줄만 일치). 문서 사본에는 있으므로 `dc4-guidance`가 `evidence-decision-cards.md`의 사본(`:760`·`:863`·`:879` 근방)도 함께 고친다.

### 6.2 결정과 대안

| | G-a: `r01`~`r03` 통과 뒤 바로 변경 (**소유자 확정**) | G-b: 지표 기준선까지 확보한 뒤 변경 | G-c: 회귀 세트 없이 즉시 변경 |
|---|---|---|---|
| 영향 범위 | 상수 세 개 | 같음 | 같음 |
| 장점 | 이슈 조건 그대로. 호스트가 강제하는 규칙이 문구 변경 뒤에도 같은 결과를 냄을 증명한다 | 문구 변경이 모델 행동에 준 영향을 비교할 수 있다 | 빠르다 |
| 단점 | 모델 행동 변화는 못 잡는다(가짜 프로바이더) | 현재 결정 카드 기록 0건(관측 34)이라 기준선이 쌓이기까지 시간이 걸린다 | 고쳐진 규칙이 다른 곳을 깨뜨리는 것을 막지 못한다(#618 4번의 동기) |
| 트레이드오프 | 호스트 측 회귀 보호는 얻고 모델 행동 측정은 지표로 넘긴다 | | |

**소유자가 G-a를 확정했다(2026-12-09, §9 결정 3).** 지표 기준선을 기다리지 않고 `r01`~`r03` 통과 뒤 바로 바꾼다. `dc4-guidance` PR에는 변경 전 결정 카드 기록이 0건이라 전후 비교가 불가하다는 점을 명시한다.

### 6.3 이 세트가 보호하는 것과 못 하는 것

- 보호한다: 에이전트가 `origin`·`code`·`triangulation`을 직접 쓰면 입력 단계에서 거부·정리된다(`evidence-decision-cards.md` §4.7). 근거 없는 주장이 `[미확인]`으로 옮겨진다. 문구가 바뀌어도 이 호스트 강제가 같은 결과를 내야 한다. 이는 `r01`~`r03`과 기존 호스트 시험의 몫이다.
- 보호하지 못한다: 모델이 새 문구를 따르는지. 가짜 프로바이더는 대본을 그대로 재생한다.
- 안내 문구 전달 확인: 1:1 봇은 `fakeAssert.recording.instructionsContains`/`promptContains`와 `…NotContains`로 새 문구가 전달되고 옛 부정형 문장이 없음을 확인한다(`schema.rs:104-123`, 선례 `j01-bots.journey.json:13`·`:15`). MCP 도구 설명(`agy_routing.rs:380`)은 프롬프트가 아닌 도구 스키마에 실려 녹화에 남지 않으므로 기존 단위 시험(`agy_routing.rs:2566`)이 맡는다. 룸 태그 경로 안내(`room_runner.rs:1342`)와 세션 PM·오케스트레이터 안내(`session_runner.rs:544`, `:563`)는 모두 녹화의 `instructions`에 실린다(`dc4-guidance` 실측, `prompt`에는 없다). `tests/journeys/regression/r04-decision-card-guidance-delivery.journey.json`이 1:1 봇·룸 태그·PM·오케스트레이터의 `instructionsContains`와 `instructionsNotContains`로 이를 고정한다.
- 모델 행동 효과: 변경 뒤 쌓이는 `decision_card_metrics`의 `codes_json`(`no_evidence` 비율)·`kinds_json`으로 본다. 변경 전 기준선은 0건이라 전후 비교는 하지 않는다(G-a 확정).

## 7. 시험 표

| id | 대상 패키지 | 내용 | 기대 |
|---|---|---|---|
| `T-reg-r01` | `dc4-reg-neg` | `r01` R1-01~R1-09 | 선택지가 아닌 답변에 세션 `genuiBlocks` 키 0, 룸 카드 0행(종류 무관). 양성 대조군(R1-08은 `kind = 'action_proposal'` 1행, R1-09)은 카드 생성. 현재 `main`에서 통과 + 변이 증명 |
| `T-reg-gpui-bot` | `dc4-reg-bot` | GPUI 실서버 시험(`bot_genui_skills_g66_g67_real_server.rs` 확장): 실제 서버와 가짜 프로바이더로 1:1 봇 대화 턴을 만들고 앱의 봇 메시지 적재 경로(`bot_chat_msg_to_view`, `apply_bot_messages_page`)로 한 대화씩 그려, 일반·감사·종료 인사 응답은 `genui-block:` 레이아웃 키 0개(본문 키 `bots-stream-msg-body`는 존재), `choice_list` 펜스 응답은 키 1개를 단언하고, 서버 GenUI 블록은 호스트 고지 키·클라이언트 파싱 펜스는 기존 고지 키를 단언(`dc4-gpui`에 의존하며 `dc4-core-ref`에는 의존하지 않는다) | 봇 경로 "카드가 생기지 않음" 증거(양성 대조군 포함) |
| `T-reg-r02` | `dc4-reg-ground` | `r02` R2-01~R2-06 (R2-07은 아래 두 행) | `file_not_found`·`line_out_of_range`·`no_evidence`·`invalid_evidence`가 세션·룸 태그·1:1 봇 경로에서 기대대로, 실재하는 근거는 유지. 현재 `main`에서 통과 + 변이 증명 |
| `T-reg-r02-mcp-handler` | `dc4-core-ref` | R2-07 (A)·R3-12 (A 단계): `RoutingMcpServer`에 실제 `RoomGroundingScope`(대화 말뭉치 포함)를 달고 `propose_next_actions` 호출 | 실재 근거는 유지, `src/missing.rs` 주장은 빠지고 `unverified`에 `file_not_found`. 실제 인용은 `messageId`가 채워져 남고 위조 인용은 `quote_not_found`. `agy_routing.rs:1756`의 호출을 지우면 실패(`room_runner.rs:2390` 배선은 실행하지 않음) |
| `T-reg-r02-mcp-storage` | `dc4-core-ref` | R2-07 (D)·R3-12 (D 단계): `room_runner.rs:3683-3704`에서 뽑은 한 헬퍼(파싱 → `ground_room_action_proposal` → `proposal_spec_to_db_insert`)에 R2-07은 `grounded == false`인 MCP `RoutingCall`을, R3-12는 A의 출력(`grounded == true`)을 통과 | 저장된 `evidence_json`에 `file_not_found`, `options_json`에 없는 파일 주장 없음. R3-12는 실제 인용의 `messageId`가 `options_json`에 채워지고 위조 인용은 `evidence_json`의 `quote_not_found`. 헬퍼 안의 판정 호출을 지우면 실패. `room_runner.rs:2390` 배선 제거는 잡지 못한다(수용한 공백) |
| `T-reg-r03` | `dc4-reg-ref` | `r03` R3-01~R3-14 중 R3-12 제외(R3-12는 `T-reg-r02-mcp-storage`) | 정상 인용 유지·`messageId` 채움, 위조·어시스턴트·타 세션·대소문자 차이·파생 브리프·게스트는 `quote_not_found`, 짧은·비밀 인용은 `invalid_evidence`. 구현 전 실패 + 후 통과 + 변이 증명 |
| `T-ref-norm` | `dc4-core-ref` | `02-quote-normalization.json` 전 케이스와 `messageIdCases` | 코어 순수 형식 규칙 결과가 픽스처 기대와 같음 |
| `T-ref-corpus` | `dc4-db`·`dc4-core-ref` | `01-quote-verification.json` 51건을 임시 DB에 심어 세 범위로 대조. 퍼지 중 범위(`purging`)는 말뭉치가 비어 있음 | 소유자 표시 없는 세션 항목(레거시·파생·재시도·자동화·PM 전달)·`linked_*` 있는 봇 행·어시스턴트 행·`owner`이지만 taint 1·`bot`/`system` taint 0 룸 행은 대상이 아님. 범위 경계(200건·1 MiB), 명시 id(표시 없는 항목 포함), 두 메시지 걸침, 부분 탈락, 추천 제거, 혼합 실패 사유의 마지막 코드, U+FEFF·U+001C 인용 포함 |
| `T-ref-limits` | `dc4-core-ref` | 한 판정기 호출에 서로 다른 인용 64개 × 1 MiB 말뭉치 최악 입력, 65번째 쌍 | 통과, 65번째는 `quote_not_found`. 같은 쌍 중복 확인 1회. 한도는 호출 단위(세션 어시스턴트 항목·봇 `POST`·룸 제안) |
| `T-ref-failclosed` | `dc4-core-ref` | DB 읽기 실패 주입, `conversationId` 없는 봇 블록, 범위 없는 세션 | 모든 인용 `quote_not_found` |
| `T-ref-classb` | `dc4-core-ref` | `is_class_b_disabled_values` 주입값이 켜짐일 때 `conversation_ref`, 꺼짐일 때 대조(환경 변수를 바꾸지 않는다) | 켜짐에서는 `invalid_evidence`, 꺼짐 해제에서는 대조(꺼서 통과하는 시험이 아님) |
| `T-ref-order` | `dc4-core-ref` | 세션 경로에서 비밀·마커가 든 인용과 옵션 제목 마스킹 | 인용은 `invalid_evidence`, 옵션 제목의 비밀은 저장본에서 가려짐(마스킹이 뒤로 가도 기존 마스킹 유지) |
| `T-ref-writeback` | `dc4-core-ref` | `messageId` 생략 인용만 있고 버려진 근거가 0인 세션·봇 블록 | 저장본에 `messageId`가 채워짐(`dropped_evidence == 0` 조기 반환 없음) |
| `T-ref-wiring` | `dc4-core-ref` | 4개 호출 지점의 판정기 호출 제거(변이) | `T-reg-r03`과 통합 시험이 실패 |
| `T-ref-origin` | `dc4-db` | §4.3.1 표의 12개 호출자별로 항목의 `input.origin`을 단언: 1~5는 `owner`(5는 `WakeProvenance::User`일 때만, 다른 출처는 표시 없음), 6~12는 표시 없음. 픽스처 `session_pm_delivered_message_excluded`는 7(PM `deliver_message`)이 만든 항목이 말뭉치에서 빠짐을 보인다 | 표시가 표와 일치. `TurnOrigin` 인자가 필수라 호출자를 빠뜨리면 컴파일 실패 |
| `T-ref-purge` | `dc4-db` | 룸·봇 대화 퍼지 시작 뒤 해당 범위 카드·GenUI 블록의 `quote`와 `triangulation.votes[].evidenceRefs`의 `conv:` 항목. `enqueue_history_purge`와 `enqueue_bot_conversation_purge` 양쪽 | 원문 0건, 묘비 `[삭제된 인용]`(`note` 없음)·`conv:purged`, 다른 범위는 불변 |
| `T-ref-purge-race` | `dc4-db` | 퍼지를 큐에 넣은 뒤(메시지는 아직 남은 상태) 그 범위에 대조 → `quote_not_found`. 1:1 봇 `POST`·갱신으로 블록이 저장되면 같은 트랜잭션에서 묘비 처리됨(룸 카드는 완료 시 재적용). `run_history_purge_batch` 완료 때 묘비 재적용 | 순서와 무관하게 원문 0건 |
| `T-ref-triangulation` | `dc4-core-ref` | `format_evidence_ref`가 `conversation_ref`를 `conv:verified:{messageId}`로만 변환. 비제안자 투표의 `conv:` 참조는 카드 전체의 검증된 `conv:verified:*` 집합과 정확히 같지 않으면 버리고, `conv:` 위장(보이지 않는 문자·소프트 하이픈·변형 선택자 삽입, 대소문자)과 표시 라벨 `대화 인용`·`삭제된 인용`도 버림 | 2차 판정 입력에 인용문이 없고 근거가 있음은 보이며, 위조·가짜 `conv:` 투표 참조는 남지 않음 |
| `T-ref-chip-gpui` | `dc4-gpui` | `01`의 `expected.chips`와 `03`(저장 규칙·묘비·접미사 표), 새 안내 문구 | 라벨 `대화`, 주 줄 `“…”`(스칼라 80개 초과는 앞 79개 + `…`), `[삭제된 인용]` 저장본이 칩으로 표시됨, 빈 `quote`는 무효, `(대화에 없음)`·`(근거 형식 오류)` |
| `T-ref-nonhost-gpui` | `dc4-gpui` | 봇·룸 대화의 직접 파싱 블록에 `conversation_ref`를 넣음 | 근거로 표시되지 않고 `[미확인]`, 안내 문구는 기존 "호스트는 형식만 확인", 호스트 저장 블록은 새 문구 |
| `T-ref-protocol` | `dc4-gpui` | `desk-protocol`: `Stored`는 종류와 정리한 `quote`가 비어 있지 않으면 허용(`03`의 24건), `AgentInput`은 `conversation_ref`를 버림 | `02`는 서버 전용이라 쓰지 않는다. `03` 케이스 전부 일치 |
| `T-ref-stored-core` | `dc4-core-ref` | 서버 `is_valid_stored_evidence_item`이 `03`의 `cases` 24건과 같은 판정(`conversation_ref`는 종류와 정리한 `quote`) | 클라이언트와 같은 결과. 현재의 `_ => true`가 빈·숨김 문자만 든 인용을 통과시키는 것을 막는다 |
| `T-ref-chip-web` | `dc4-web` | 〃 + 저장 검증(`decision-card.tsx:341-369`)의 저장 규칙 + 와이어 Zod 스키마(`decision-queries.ts:76-90`의 `DecisionEvidenceItemWireSchema`)에 `messageId`·`quote` 명시 + 안내 문구·접미사 | 〃 |
| `T-ref-chip-android` | `dc4-android` | 〃 + `DecisionEvidenceKind` 확장(`DecisionCardModels.kt:50-57`), 저장 규칙 | 〃 |
| `T-ref-chip-ios` | `dc4-ios` | 〃 + `DecisionEvidenceKind`(`DecisionEvidenceModels.swift:5-8`) + `DecisionEvidenceJsonParser.swift` 필드 파싱, 저장 규칙 | 〃. `messageId`·`quote`가 비지 않게 파싱됨 |
| `T-notice-web` | `dc4-web` | 기존 실서버 시험 `session-decision-card.spec.ts`에 새 고정 안내 "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인" 단언 추가. 호스트가 만든 `file_line` 카드가 이미 있어 서버 변경 없이 `main`에서 실행된다 | 통과(실서버 증거) |
| `T-notice-gpui` | `dc4-gpui` | `genui_thread_g57_real_server.rs`에 같은 단언 추가 | 〃 |
| `T-notice-ios` | `dc4-ios` | `SessionDecisionCardRealServerTests.swift`에 같은 단언 추가 | 〃 |
| `T-notice-android` | `dc4-android` | 수동 에뮬레이터 E2E(`dc3` #616·PR #625 절차, `T-ref-e2e-android`와 같은 절차)로 host `file_line` 카드의 새 안내 문구를 uiautomator로 확인하고 서버 `GET`을 붙임 | 실서버 증거 |
| `T-ref-e2e-web` | `dc4-e2e-web` | Playwright(`app/apps/web/e2e/`, `session-decision-card.spec.ts` 확장): 실제 서버와 가짜 프로바이더로 소유자가 세션에서 말한 문장을 `conversation_ref`로 인용하는 결정 카드를 만들고 칩 `대화 “…”`, 위조 인용의 `(대화에 없음)`, 새 안내 문구를 확인(`dc4-db`·`dc4-core-ref` 병합 뒤에만 실행 가능) | `REVIEW.md` §8 실서버 증거 |
| `T-ref-e2e-gpui` | `dc4-e2e-gpui` | `genui_thread_g57_real_server.rs` 확장: 같은 시나리오 | 〃 |
| `T-ref-e2e-ios` | `dc4-e2e-ios` | `AgentFlowKitRealServerTests`의 `SessionDecisionCardRealServerTests.swift` 확장 | 〃 |
| `T-ref-e2e-android` | `dc4-e2e-android` | 수동 에뮬레이터 E2E(`dc3` #616·PR #625와 같은 절차, 인수 증거): 격리 `af-desk-server` 실서버를 띄우고 AVD `Medium_Phone`에 `adb reverse`로 연결, `POST /api/network/mobile-pair {"allowLoopback":true}`가 준 페어 URI를 `am start -d <pairUri>`로 열어 SAS 페어링, uiautomator로 소유자 문장을 인용한 `conversation_ref` 카드의 칩 `대화 “…”`, 위조 인용의 `(대화에 없음)`, 새 안내 문구를 확인하고 서버 `GET`으로 저장본(`messageId` 채움)을 단언한다. 명령·uiautomator 덤프·`GET` 출력을 PR에 붙인다. 보조로 공용 표본 계약 시험(`DecisionCardConversationRefFixturesTest.kt`·`DecisionCardHostileFixturesTest.kt`)을 함께 확인한다 | 실서버 증거(`REVIEW.md` §8) |
| `T-ref-convref-label` | `dc4-gpui`·`dc4-web`·`dc4-android`·`dc4-ios` | `03`의 `voteRefCases`(원 참조 → 표시)와 `voteRefDedupCases`(중복 제거·차이 강조가 표시 문자열 기준)를 각 클라이언트가 오프라인으로 확인. 실서버 E2E(`dc4-e2e-*`)는 룸·봇이 교차 확인 투표를 만들 때 같은 표시를 화면에서 확인한다 | 네 클라이언트 모두 같은 표시, 원 id 문자열이 화면에 없음 |
| `T-met-record` | `dc4-db`·`dc4-core-metrics` | `01`의 `expected.metrics`를 서버 계산과 대조(`claimsTotal`·`claimsGrounded`·`unverifiedCount`·`codes`·`evidenceDropped`·`kinds`·`recommendationState`), 코드·종류 맵 키가 허용 집합 안, 원문 문자열이 저장 행 어디에도 없음(센티널 문자열 검색 0건), `metric_card` 등 비결정 블록은 행이 생기지 않음 | 통과 |
| `T-met-key` | `dc4-core-metrics` | `decision_card_key` 입력(`surface`·`scope_id`·`id`) 고정 벡터 | 생성 훅·선택 훅이 같은 키 |
| `T-met-select` | `dc4-core-metrics` | 세션: 소유자 지점에서 새 텍스트(trim)가 직전 어시스턴트 항목(같은 `session_id`, 더 작은 `position` 중 최대)의 옵션 표시 이름과 같으면 `selected_index`를 채움, 다른 문장·호스트 경로·세션 생성 첫 턴은 안 채움, 두 번째 선택은 갱신 안 함, 블록 둘일 때 가장 작은 `fenceIndex` | 통과 |
| `T-met-route-room` | `dc4-core-metrics` | 룸 카드 확정이 `selected_index`·`selected_is_recommended`를 채움. `dismiss`는 행에 `selected_at`을 쓰지 않음. `created_card_ids`로 생성 행 키가 확정 때의 키와 같음 | 통과 |
| `T-met-route-bot` | `dc4-core-metrics` | 봇 GenUI 제출: 일치하는 옵션 id가 하나면 순번, 아니면 `NULL` | 통과 |
| `T-met-api` | `dc4-core-metrics` | `GET /api/decision-metrics/summary` 집계 값, 잘못된 `since`·`surface` | 심은 행의 합계와 일치, 잘못된 입력은 `400` |
| `T-met-off` | `dc4-core-metrics` | `is_class_b_disabled_values` 주입값이 켜짐이면 행이 생기지 않고 `GET /api/decision-metrics/summary`가 `404 decision_metrics_disabled`, 꺼짐이면 생김 | 둘 다 확인 |
| `T-met-journey` | `dc4-reg-metrics` | `r02`·`r03` 뒤 `GET /api/decision-metrics/summary`로 카드 수와 코드별 합계 | 심은 시나리오 개수와 일치 |
| `T-guid-delivery` | `dc4-guidance` | `r04`: 1:1 봇·룸 태그·PM·오케스트레이터 녹화의 `instructionsContains` 새 문구, `…NotContains` 옛 문구(1:1 봇은 `conversation_ref`도 없음), `promptNotContains` 옛 문구. MCP 도구 설명 단위 시험 | 통과 |
| `T-guid-regress` | `dc4-guidance` | 문구 변경 뒤 `r01`~`r03` 재실행(`r04` 포함 디렉터리 실행) | 변경 전과 같은 통과 |
| `T-wire` (ADR-0029) | `dc4-core-ref`·`dc4-core-metrics` | `g1_wiring_gate`, `gen-ts-contracts --check`, `af-feature-map-check`, `bash tools/check-adr-ci.sh` 2·7·9·11단계(명령은 `decision-card-core-grounding-a2ui.md` §6 참조) | 통과 |

각 시험은 구현 패키지가 PR에 명령과 출력을 붙인다(`REVIEW.md` §8). 시험 이름과 정확한 `cargo test` 필터는 구현 시 정한다 `[미확인]`.

## 8. 패키지와 병렬 가능성

| id | 범위(파일) | 선행(병합 순서) | 만드는 것 |
|---|---|---|---|
| `dc4-spec` | `design/SPEC/notes/decision-card-dc4-*.md`, `design/SPEC/CONTRACTS.md` §26.8 11·12항과 변경 기록, `design/fixtures/decision-cards/conversation-ref/*.json` | 없음(이 PR) | 설계·계약·픽스처 |
| `dc4-reg-neg` | `tests/journeys/regression/r01-decision-card-negatives.journey.json` | 없음 | `T-reg-r01` |
| `dc4-reg-ground` | `tests/journeys/regression/r02-decision-card-grounding.journey.json`(여정) + 이 노트(§3.3·§3.5·§7·§8) 수정. R2-07 서버 시험은 `dc4-core-ref` | 없음 | `T-reg-r02` |
| `dc4-db` | `server-rs/crates/af-desk-db/**`(신규 마이그레이션, `conversation_quotes.rs`·`decision_metrics.rs`, `lib.rs`, `write_sessions.rs`의 `TurnOrigin` 필수 인자·`input.origin`, `rooms.rs`의 `RoomBotTurnOutcome.created_card_ids`, `storage_maintenance.rs`의 묘비·완료 시 재적용)와 **`TurnOrigin`의 모든 호출자**: `server-rs/crates/af-desk-server/src/routes_batch3/{sessions_inbox_orch.rs(`dispatch_session_turn_action`·`_inner`·`_locked`·`dispatch_granted_role_turn`·`deliver_user_message_to_session`·두 `RoleWakePort` 구현·`:1071`·`:1998`), derived_sessions.rs}`, `orchestration/role_wake.rs`, `session_runner.rs`, `automation_engine.rs`, 시험(`af-desk-db/tests`·`af-desk-server/tests`·인라인 시험)의 기계적 `Host` 인자. DB 쪽은 환경 변수를 읽지 않는다 | `dc4-spec`(시그니처) | `T-ref-origin`, `T-ref-purge`, `T-ref-purge-race`, `T-ref-corpus`(DB 쪽), 지표 삽입·갱신 시험 |
| `dc4-core-ref` | `server-rs/crates/af-desk-server/src/{decision_evidence.rs, decision_grounding.rs, session_genui.rs, session_runner.rs, agy_routing.rs, room_runner.rs(`:3683-3704`의 파싱→판정→저장 변환 파이프라인을 운영 코드와 `T-reg-r02-mcp-storage`가 함께 부르는 한 헬퍼로 추출), triangulation.rs, conversation_grounding.rs(신규, Class B 경계·`UNSHIP_TRIGGER`)}`, `routes_batch3/bot_genui_skills.rs`. `sessions_inbox_orch.rs`는 건드리지 않는다 | `dc3`(병합됨), `dc4-db` | `T-ref-norm`·`T-ref-corpus`(서버 쪽)·`T-ref-limits`·`T-ref-failclosed`·`T-ref-classb`·`T-ref-order`·`T-ref-writeback`·`T-ref-wiring`·`T-ref-triangulation`·`T-ref-stored-core`·`T-reg-r02-mcp-handler`·`T-reg-r02-mcp-storage` |
| `dc4-core-metrics` | `server-rs/crates/af-desk-server/src/{decision_metrics.rs(신규, Class B 경계·`UNSHIP_TRIGGER`), features/read_api/decision_metrics.rs(신규), routes_batch1/mod.rs(라우터 등록), features/read_api/mod.rs(`pub mod` 선언), decision_evidence.rs(요약 확장), decision_grounding.rs(요약 전달), session_genui.rs(`SessionGenuiBlocks`), session_runner.rs·room_runner.rs(생성 기록 호출)}`, `lib.rs`, `conversation_grounding.rs`(시험 코드), `tests/dc4_decision_metrics_e2e.rs`, `tools/check-adr-ci.sh`, `tools/test-check-adr-ci-ssot.sh`, `routes_batch3/{bot_genui_skills.rs, bots_platform.rs, sessions_inbox_orch.rs}`(선택 기록 호출). `agy_routing.rs`는 건드리지 않는다 | `dc4-core-ref`(같은 파일), `dc4-db` | `T-met-key`·`T-met-select`·`T-met-route-*`·`T-met-api`·`T-met-off`·`T-met-record` |
| `dc4-reg-ref` | `tests/journeys/regression/r03-decision-card-conversation-ref.journey.json` | `dc4-core-ref` | `T-reg-r03` |
| `dc4-reg-metrics` | `r02`·`r03`에 지표 단언 단계 추가 | `dc4-core-metrics`, `dc4-reg-ground`, `dc4-reg-ref` | `T-met-journey` |
| `dc4-reg-bot` | `experiments/desk-gpui/crates/desk-gpui/tests/bot_genui_skills_g66_g67_real_server.rs`, `experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs`, `experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs`, `experiments/desk-gpui/crates/desk-gpui/src/main.rs` | `dc4-gpui` | `T-reg-gpui-bot` |
| `dc4-gpui` | `experiments/desk-gpui/crates/desk-gpui/src/{evidence_decision_card.rs, evidence_decision_card_tests.rs, genui_view.rs, bots_pane.rs(`provenance` 설정), thread_pane.rs(`provenance` 설정, `:7914`·`:7982`)}`, `experiments/desk-gpui/crates/desk-gpui/src/gallery/fixtures/decision_cards.rs`(안내 문구 사본), `experiments/desk-gpui/crates/desk-protocol/src/{decision_evidence.rs, genui.rs}`, `experiments/desk-gpui/crates/desk-gpui/tests/genui_thread_g57_real_server.rs`(안내 문구 단언), `experiments/desk-gpui/crates/desk-gpui/tests/evidence_decision_card_layout.rs` | `dc4-spec`(픽스처로 병렬) | `T-ref-chip-gpui`·`T-ref-nonhost-gpui`·`T-ref-protocol` ·`T-notice-gpui` ·`T-ref-convref-label` |
| `dc4-web` | `app/apps/web/src/components/ui/decision-card.tsx`, `app/apps/web/src/lib/decision-queries.ts`(와이어 Zod 스키마), `app/apps/web/test/decision-card.test.tsx`, `app/apps/web/e2e/session-decision-card.spec.ts`(안내 문구 단언) | `dc4-spec`(픽스처로 병렬) | `T-ref-chip-web` ·`T-notice-web` ·`T-ref-convref-label` |
| `dc4-android` | `mobile/android/core/model/.../DecisionCardModels.kt`, `mobile/android/core/designsystem/.../DecisionCardSections.kt`(투표 근거 참조 표시), 매퍼·시험(`DecisionCardHostileFixturesTest.kt` 등), 수동 에뮬레이터 E2E 증거(PR 본문, 안내 문구 확인) | `dc4-spec`(픽스처로 병렬) | `T-ref-chip-android` ·`T-notice-android` ·`T-ref-convref-label` |
| `dc4-ios` | `mobile/ios/Packages/AgentFlowKit/Sources/{AgentFlowDomain/Models/DecisionEvidenceModels.swift, AgentFlowAGUI/DecisionEvidenceJsonParser.swift}`, `Tests/AgentFlowKitTests/DecisionCardTests.swift`, `mobile/ios/Packages/AgentFlowKitRealServerTests/**/SessionDecisionCardRealServerTests.swift`(안내 문구 단언) | `dc4-spec`(픽스처로 병렬) | `T-ref-chip-ios` ·`T-notice-ios` ·`T-ref-convref-label` |
| `dc4-e2e-gpui` | `experiments/desk-gpui/crates/desk-gpui/tests/genui_thread_g57_real_server.rs` | `dc4-gpui`, `dc4-db`, `dc4-core-ref` | `T-ref-e2e-gpui` |
| `dc4-e2e-web` | `app/apps/web/e2e/session-decision-card.spec.ts` | `dc4-web`, `dc4-db`, `dc4-core-ref` | `T-ref-e2e-web` |
| `dc4-e2e-ios` | `mobile/ios/Packages/AgentFlowKitRealServerTests/**/SessionDecisionCardRealServerTests.swift` | `dc4-ios`, `dc4-db`, `dc4-core-ref` | `T-ref-e2e-ios` |
| `dc4-e2e-android` | 수동 에뮬레이터 E2E 증거(PR 본문), 보조 `DecisionCardHostileFixturesTest.kt` | `dc4-android`, `dc4-db`, `dc4-core-ref` | `T-ref-e2e-android` |
| `dc4-guidance` | `server-rs/crates/af-desk-server/src/decision_evidence.rs`(상수 문장), `agy_routing.rs`(도구 설명), `session_runner.rs`(PM·오케스트레이터가 세션 전용 상수 사용), `tests/journeys/regression/r04-decision-card-guidance-delivery.journey.json`, `design/SPEC/notes/evidence-decision-cards.md`(문구 사본) | `dc4-core-ref`·`dc4-core-metrics`(같은 파일), `dc4-reg-neg`·`dc4-reg-ground`·`dc4-reg-ref` 통과 | `T-guid-*` |

**불변식: 모든 패키지 PR은 병합된 상태에서 워크스페이스가 컴파일돼야 한다.** 시그니처를 바꾸는 패키지는 그 시그니처의 모든 호출자를 같은 PR에서 바꾼다(shim·옛 시그니처 유지 금지). 이 규칙 때문에 `TurnOrigin`과 그 서버 호출자가 `dc4-db`에 함께 있다.

병렬 가능 묶음(서로 다른 파일 집합이라 동시에 작업할 수 있다):

1. 먼저 병렬로 시작할 수 있는 것: `dc4-spec` / `dc4-reg-neg` / `dc4-reg-ground` / `dc4-db` / `dc4-gpui` / `dc4-web` / `dc4-android` / `dc4-ios` — 코드·시험 파일 겹침이 없고(이 노트는 여러 패키지가 고치며 §7·§8 같은 줄을 함께 건드릴 수 있어 병합 때 양쪽 시험 id를 모두 남기도록 손으로 합친다) 서로의 병합을 기다리지 않는다. `dc4-reg-bot`은 `dc4-gpui`와 `genui_view.rs`·`bots_pane.rs`를 같이 고치고 `dc4-gpui`의 고지 키 위에서 단언하므로 `dc4-gpui` 병합 뒤에 착수한다. 클라이언트 칩 패키지 4개는 `dc4-spec`의 픽스처 `01`(`expected.chips`)·`03`을 입력으로 쓰고 칩 단위 시험은 서버 구현 없이 완결되고, 새 안내 문구는 기존 실서버 시험(`T-notice-*`)으로 확인한다. `dc4-gpui`는 `desk-protocol`과 `desk-gpui` 두 크레이트(독립 워크스페이스)에 걸쳐도 서버 파일과 겹치지 않는다.
2. 서버 순서: `dc4-db` → `dc4-core-ref` → `dc4-core-metrics` → `dc4-guidance`. `dc4-core-ref`는 `af-desk-db` 함수와 `TurnOrigin`을 쓰므로 `dc4-db`가 먼저 병합돼야 한다. 세 패키지는 `decision_evidence.rs`·`decision_grounding.rs`·`session_runner.rs`·`room_runner.rs`·`bot_genui_skills.rs`를 공유하고 `dc4-core-metrics`는 `sessions_inbox_orch.rs`도 만지므로(`dc4-db` 뒤) 병렬이 아니다.
3. 클라이언트 칩 패키지는 각자 기존 실서버 시험에 새 고정 안내 문구 단언을 더해(`T-notice-*`) 서버 변경 없이 `main`에서 실서버 증거를 낸다(호스트가 만든 `file_line` 카드가 이미 있다, 안내 문구는 카드 종류와 무관하다). 대화 칩과 `(대화에 없음)`을 실서버에서 만드는 `dc4-e2e-*`(같은 시험 파일의 확장)는 서버가 `conversation_ref`를 받아야 하므로(현재 서버는 `quote`·`messageId` 키를 거부하고 모르는 종류를 버린다, `decision_evidence.rs:513`, `:631`) `dc4-db`·`dc4-core-ref`와 해당 칩 패키지가 병합된 뒤에만 착수·병합한다. 따라서 칩 패키지도 `REVIEW.md` §8 실서버 증거 없이 병합되지 않는다.
4. 여정 파일 3개는 서로 다른 파일이라 동시에 작성할 수 있다. `r03`의 통과 시점만 `dc4-core-ref`에 묶인다.

`dc3`는 main에 병합됐다(`7ce12ef4c`, #622–#626). `dc3-gpui`가 `evidence_decision_card.rs`를 바꿨으므로 `dc4-*` 클라이언트 패키지는 최신 main을 기준으로 착수한다. 순서 충돌은 없다.

## 9. 소유자 결정 (2026-12-09 확정)

| # | 결정 | 확정 | 영향 |
|---|---|---|---|
| 1 | `conversation_ref` 입력에서 `messageId`를 선택으로 두고 호스트가 채운다(§4.2 D2). #618 본문은 필수 표현 | D2 (명시 id는 그 메시지만 대조, 위조 구제 금지) | 프롬프트 형식 변경 패키지 없음 |
| 2 | 고정 안내 문구를 "호스트는 형식만 확인"에서 "호스트는 형식과 원본 존재만 확인"으로 바꾼다(§4.5) | 변경: "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인" | 네 클라이언트 상수와 그 상수를 고정한 시험(관측 25), `dc4-*` 클라이언트 칩 PR에서 반영. 비호스트 블록은 기존 문구 유지(§4.5) |
| 3 | 부정형 지침 변경 전에 지표 기준선을 요구할지(§6.2) | G-a: 기준선 대기 없음, `r01`~`r03` 통과 뒤 즉시 | `dc4-guidance` PR에 기존 카드 0건 명시 |

1·2라운드 리뷰 반영에서 소유자 확정을 바꾼 항목은 없다. 아래 선택은 리뷰 반영에서 정한 구현 방침이며 §4.3.1·§4.4·§4.5·§5.3에 대안 비교가 있다: 세션 소유자 표시(M-a), 클라이언트 직접 파싱 블록 처리((a)), Class B 끔 상태의 fail-closed, 카드 키 정의.

## 10. `[미확인]` 모음

이번 라운드에서 코드로 해소한 항목: 룸 `POST` 응답의 메시지 id(`/message/messageId`, 관측 12), 룸에 비소유자 메시지를 넣는 경로(`originClass`, 관측 12), 푸시 본문(관측 32), Android 모르는 근거 종류 표시(관측 24), 봇 GenUI 제출 값 키(키 이름에 의존하지 않는 규칙으로 대체, §5.3), 지침 문구 고정 시험(관측 21 → `server-rs`에 없음, 문서 사본만).

- 가짜 프로바이더에서 `POST /api/sessions/:id/handoff`가 파생 세션을 만들어 첫 사용자 항목까지 내는지(R3-10). `r03` 작성자가 먼저 실행해 확인하고 불가하면 DB 시험(`T-ref-origin`)이 그 경로를 맡는다.
- 4개 클라이언트가 보내는 한글 입력의 유니코드 정규화 형태(§4.3). 불일치는 `quote_not_found`로 닫힌다.
- 세션 소유자 항목 읽기·직전 항목 읽기·`MAX(position)`·퍼지 묘비 쿼리의 계획은 `dc4-db`가 `EXPLAIN QUERY PLAN` 시험으로 고정했다(인덱스 사용, 전체 스캔·임시 정렬 없음). 실제 소요 시간은 측정하지 않았다 `[미확인]`.
- 확인 쌍 64개 × 1 MiB 최악 입력의 소요 시간(§4.3). `T-ref-limits`가 통과만 확인한다.
- 해소(`dc4-core-ref`): `ActionProposalSpec.evidence_summary`는 MCP 도구 응답 요약 줄에만 쓰이고 카드 저장(`proposal_spec_to_db_insert`)에는 실리지 않으며, 정규화가 옮긴 `unverified`와 판정 결과는 `spec.evidence`와 옵션 주장으로 저장에 전달되므로 카드 저장에는 추가 배선이 필요 없다. 지표는 이 요약을 읽는다: `dc4-core-metrics`가 요약에 판정 결과(`extra.grounding`)와 옮긴 항목의 코드별 개수를 더해 `room_runner.rs`의 생성 기록(§5.3)에 쓴다.
- 해소(`dc4-guidance`): 룸 태그 경로 안내와 세션 PM·오케스트레이터 안내는 녹화의 `instructions`에 실린다(§6.3, `r04`).
- 읽기 API가 클라이언트 표시 가림 규칙(`snapshot.capabilities`)의 대상인지(§5.5). 화면이 없어 아닐 것으로 본다.

## 11. Unship (`ADR-0002` §2.3)

- `conversation_ref` 대조(`conversation_grounding.rs`, `UNSHIP_TRIGGER` 상수 선언)는 Class B다. 3개월 실측에서 `quote_not_found`와 `conversation_ref` 근거가 결정 카드 근거의 1% 미만이면 판정기의 대화 분기와 허용 키를 지우고 클라이언트 칩 분기를 제거한다. 순수 정규화와 강등 규칙, 소유자 표시(`input.origin`)는 영구 코어(Class A) 쪽에 남는다.
- `decision_card_metrics`와 지표 기록(`decision_metrics.rs`, `UNSHIP_TRIGGER` 상수 선언)은 Class B다. 도구 출력 저장안(보류)에 대한 판단이 끝나면 테이블·API·기록 호출을 모두 지운다. 판단 전에도 `AFDESK_B_OFF`로 끌 수 있다.
- 회귀 세트 `tests/journeys/regression/r0*`는 지우지 않는다. 호스트 강제 규칙이 남는 한 필요하다. 예외로 `r04`는 안내 상수 문구를 고정하므로 안내 상수를 지울 때 함께 지운다.
