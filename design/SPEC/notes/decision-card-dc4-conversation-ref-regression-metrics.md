# 결정 카드: 회귀 시나리오 세트·대화 맥락 근거 `conversation_ref`·선택 지표·부정형 지침 개선 (`dc4`)

- 작성: 2026-12-09. 이슈 #618. 설계 변경 절차(`IMPLEMENTER-GUIDE.md` §8). 선행 설계: [`evidence-decision-cards.md`](evidence-decision-cards.md)(`dc1`·`dc2`), [`decision-card-core-grounding-a2ui.md`](decision-card-core-grounding-a2ui.md)(`dc3`, 기준 커밋 `4e77b4c82`).
- 사람 결정: 소유자가 #618의 네 항목과 진행 순서 2 → 1 → 3 → 4를 승인함(2026-12-09, #618 본문). 1번은 설계 PR이 먼저다. 소유자가 §9의 세 결정을 확정했다(2026-12-09): `messageId` 선택(D2), 고정 안내 문구 변경, 기준선 대기 없는 지침 변경(G-a). 이 PR이 `CONTRACTS.md` §26.8(2·5·11항)과 공용 픽스처를 함께 바꾼다.
- 모델: 중단 절차·관문 상태 기계와 무관한 저장·검증·렌더 경로 변경이라 `design/model/`로 나타낼 수 없다(`dc3` 문서 머리말과 같은 사유). 재현은 §3의 여정 명령과 §7의 시험 표로 대신한다.
- 표기: 확인한 `파일:라인`만 사실로 쓴다. 확인하지 못한 것은 `[미확인]`, 확인한 사실에서 이끌어 낸 판단은 `[판단]`, 계산한 값은 `[계산값]`이다.

## 0. 요약

1. 회귀 시나리오는 기존 여정 러너(`af-journey-runner`)의 가짜 프로바이더 대본(`fakeScript`)으로 만든다. 새 인프라를 만들지 않는다. 파일 3개(`r01` 선택지가 아닌 답변, `r02` 근거 실재, `r03` 대화 인용)로 나눠 각각 선행 조건이 다른 것을 따로 병합할 수 있게 한다. 핵심 단언 "선택지가 아닌 답변에는 카드가 생기지 않는다"는 세션·룸·1:1 봇 세 경로 모두에서 `r01`이 현재 `main`에서도 통과하는 상태로 먼저 들어간다(§3).
2. `conversation_ref`는 `{ kind, messageId?, quote }`다. **#618 본문은 `messageId`를 필수로 적었지만, 현재 어떤 경로도 에이전트에게 메시지 id를 보여 주지 않는다(§1 관측 4).** 그래서 입력에서는 `messageId`를 선택으로 두고, 호스트가 같은 대화의 사용자 메시지에서 `quote`를 찾아 찾은 `messageId`를 채워 저장한다. `messageId`를 적은 경우에는 그 메시지에서만 찾는다. 소유자 확인이 필요한 변경이다(§4.2 D2, §9).
3. 인용 대조의 원문 출처는 사용자가 쓴 메시지뿐이다: 세션 `items`의 `user_message`, 봇 `bot_chat_messages`의 `role = 'user'`, 룸 `p4_room_messages`의 `origin_class = 'owner'`. 같은 대화 범위 밖 메시지, 어시스턴트·게스트 메시지, 승인·실행에 연결된 봇 메시지는 대상이 아니다. 실패는 새 `code` `quote_not_found`로 근거를 버리고 기존 N4 규칙으로 주장을 `[미확인]`으로 옮긴다(§4).
4. 선택 지표는 새 테이블 `decision_card_metrics` 한 곳에 카드당 한 행으로 모은다. 개수와 닫힌 코드 집합의 키만 저장하고 문장·경로·인용·옵션 id·옵션 제목은 저장하지 않는다. 카드 식별자는 원래 id의 해시다. 세션의 선택은 다음 사용자 메시지가 옵션 표시 이름과 일치하는지로 서버가 추정한다(§5).
5. 부정형 지침 세 문장(`decision_evidence.rs:33`, `:35`, `:39`)은 대안을 지시하는 문장으로 바꾼다. 선행 조건은 `r01`~`r03` 통과이며, 바꾼 뒤 같은 세 파일이 그대로 통과해야 한다. 가짜 프로바이더는 모델의 순응도를 측정하지 못하므로 그 효과는 §5의 지표로 본다(§6).

## 1. 관측 (`feat/dc-core-a2ui-spec` `4e77b4c82`)

| # | 사실 | 근거 |
|---|---|---|
| 1 | 가짜 프로바이더 규칙은 `provider`·`seq`·`promptContains`·`accountContains`와 `responseText`를 가지며, 규칙 목록의 첫 일치가 적용된다. 일치 규칙이 없으면 `journey fake ok`를 돌려준다 | `af-journey-runner/src/fake_cli.rs:47-59`, `:481-492`, `:493-505` |
| 2 | 여정 단계는 `api`(`expectJson`·`expectJsonAbsent`·`expectJsonContains`·`expectJsonNotContains`·`expectResponseNotContains`·`expectArrayAny`·`expectArrayNone`), `fakeControl.updateScript`, `fakeAssert.recording`(`promptContains`·`instructionsContains`·`instructionsNotContains` 등), `dbAssert`(`table`·`where`·`minRows`·`maxRows`)를 가진다 | `af-journey-runner/src/schema.rs:74-92`, `:104-123`, `:197-205`, `:236-243`, `:263-283` |
| 3 | `expectArrayAny`/`expectArrayNone`의 일치자는 객체 부분 일치이며 `/`로 시작하는 키는 JSON 포인터다. 값이 `{}`이면 그 키가 존재하는 모든 값과 일치한다 | `runner.rs:308-320`, `:379-402` |
| 4 | 에이전트가 보는 대화 기록에는 메시지 id가 없다. 룸은 `[화자]: 본문` 줄만, 세션은 `User: 본문`/`Assistant: 본문`만 싣는다 | `room_runner.rs:1280`, `session_runner.rs:868-897` |
| 5 | 룸 대화 기록은 에이전트에게 가기 전에 마스킹(`RedactedText::redact`)과 화자 위조 줄 무력화(`neutralize_room_prompt_text`)를 거친다. 저장 원문과 에이전트가 본 문장이 다를 수 있다 | `room_runner.rs:1270-1279`, `:1136-1149` |
| 6 | 세션 사용자 메시지는 `items` 행(`kind = 'user_message'`)이며 JSON은 `id`(uuid)·`input.text`다. 읽기 경로는 `input.text` 또는 `text`를 쓴다 | `af-desk-db/src/write_sessions.rs:2245-2263`, `session_runner.rs:873-878` |
| 7 | `list_items`는 세션의 모든 항목을 `thread_id`·`position` 순으로 상한 없이 읽는다. `items(session_id, thread_id, kind)` 인덱스가 있다 | `af-desk-db/src/read.rs:748-750`, `:2418-2429`, `migrations/20261122234537_snapshot_pagination_indexes/migration.sql:2` |
| 8 | `bot_chat_messages`는 `message_id`·`conversation_id`·`bot_id`·`seq`·`role`(`user`/`assistant`/`system`/`tool`)·`content`·`linked_run_id`·`linked_approval_id` 등을 가지고, 1:1 봇 문맥은 `bot_id`+`conversation_id`로 `seq` 순 조회한다 | `af-desk-db/migrations/20261126163809_bot_conversations_and_pending_actions/migration.sql:1-19`, `af-desk-db/src/bot_turn_context.rs:719-741` |
| 9 | 룸 메시지는 `msg_id`·`room_id`·`origin_class`·`author_ref`·`taint`·`body_text`·`seq_order`를 가진다. `owner`는 taint 0이고 그 밖의 출처는 taint 1이다 | `af-desk-db/migrations/20261124185815_p4_p45_bot_platform/migration.sql:391-404`, `af-desk-db/src/rooms.rs:415-427`, `:1091-1111` |
| 10 | 대화 본문은 자동 삭제하지 않고 사용자 명시 퍼지만 허용한다. 퍼지 종류는 `room`·`bot_conversation` 둘뿐이다 | `design/SPEC/notes/storage-retention-compaction-paging-design.md:11`, `:120`, `af-desk-db/src/storage_maintenance.rs:484-490` |
| 11 | 승인·코딩 연결 메시지(`linked_approval_id`·`linked_run_id`)는 요약 원문에서 제외한다(승인 답·코딩 상태 사본 금지) | `design/SPEC/notes/storage-retention-compaction-paging-design.md:103` |
| 12 | 근거 입력 허용 키는 11개이며 `kind`별 검증 분기와 저장 모드 검증 분기가 따로 있다 | `server-rs/crates/af-desk-server/src/decision_evidence.rs:46-49`, `:522-570`, `:640-690` |
| 13 | 정규화 요약은 `moved`·`dropped_evidence`·`dropped_claims`·`recommendation`을 가진다 | `decision_evidence.rs:233-238` |
| 14 | 근거 안내 상수 네 개가 있고 세 곳이 쓴다: MCP 도구 설명(`agy_routing.rs:378`), 1:1 봇(`bot_chat_runner.rs:3402`), 룸(`room_runner.rs:1332-1341`). 시험은 상수 값을 참조한다(`agy_routing.rs:2548`, `room_runner.rs:5639`) | `decision_evidence.rs:33-41` |
| 15 | 부정형 문장은 `:33`(`Do not infer.`, `Never write \`origin\`, \`code\`, or \`triangulation\`.`), `:35`(`Do not infer.`), `:39`(`Do not infer: a claim without evidence is moved to [미확인] by the host.`) 세 줄이다 | `decision_evidence.rs:33`, `:35`, `:39` |
| 16 | 4개 클라이언트의 근거 칩 라벨과 종류별 분기가 따로 있다. 모르는 종류는 GPUI가 종류 문자열만 보여 주고 웹은 검증을 통과시킨다 | GPUI `desk-gpui/src/evidence_decision_card.rs:281-318`, Android `DecisionCardModels.kt:48-49`, iOS `DecisionEvidenceModels.swift:5-8`, 웹 `app/apps/web/src/components/ui/decision-card.tsx:45`, `:340-366` |
| 17 | 고정 안내 "에이전트 제시 근거 · 호스트는 형식만 확인"이 네 클라이언트에 상수로 있고 시험이 값을 고정한다 | `evidence_decision_card.rs:24`, `DecisionCardModels.kt:19`, `DecisionEvidenceModels.swift:216`, `decision-card.tsx:1070`, `app/apps/web/test/decision-card.test.tsx:192`, `DecisionCardTests.swift:49` |
| 18 | `server-rs` 잠금 파일에 `unicode-normalization` 패키지가 없다(직접 검색 0건). 의존성 추가는 `Cargo.toml`·잠금 파일 변경이라 이 슬라이스에서 하지 않는다 | `server-rs/Cargo.lock`(`name = "unicode-normalization"` 검색 0건) |
| 19 | `af-desk-tools`의 의존성에 `af-desk-db`가 없다. `run-outcomes`는 DB가 아닌 JSON 파일 입력을 받는다 | `af-desk-tools/Cargo.toml`(`af-desk-db`·`rusqlite` 검색 0건), `af-desk-tools/src/run_outcomes/mod.rs:13-24` |
| 20 | 사용량 조회 API가 `features/read_api`에서 `run_db(ctx.db, \|db\| db.usage_limits())` 형태로 서비스된다 | `af-desk-server/src/features/read_api/usage.rs:148-154` |
| 21 | 룸 카드 확정은 요청 본문의 `optionId`·`actionKind`·`params`를 받는다. 1:1 봇 GenUI 제출은 `status = 'open'`인 블록을 `submitted`로 바꾸며 제출 값을 `submitted_values_json`에 저장한다 | `routes_batch3/bots_platform.rs:3143-3166`, `af-desk-db/src/bot_genui.rs:425-436`, `migrations/20261208010000_bot_genui_blocks/migration.sql:1-15` |
| 22 | 1:1 봇 GenUI 블록의 `conversationId`는 블록 최상위 선택 필드이며 없으면 `NULL`로 저장한다. POST 경로는 정규화 뒤 저장한다 | `af-desk-db/src/bot_genui.rs:215`, `routes_batch3/bot_genui_skills.rs:107-131` |
| 23 | 로컬 DB에 결정 카드가 0건이라 현재 실측 기준선이 없다 | `decision-card-core-grounding-a2ui.md` §1 관측 1 |

## 2. 공통 결정과 대안

### 2.1 회귀 세트를 어떤 인프라 위에 만들 것인가

| | V1: 기존 여정 러너 + `fakeScript` (**채택**) | V2: 서버 단위 시험(`#[tokio::test]`)에 녹화 문자열 주입 | V3: 별도 녹화·재생 도구 신설 |
|---|---|---|---|
| 영향 범위 | `tests/journeys/regression/*.journey.json` 3개 | `af-desk-server/src/*` 시험 모듈 | 러너 확장 또는 새 크레이트 |
| 장점 | 실제 `af-desk-server` 프로세스와 실제 HTTP/DB 경로를 지난다. `REVIEW.md` §8의 "내 서버를 대체하지 않는다" 규칙을 만족한다. 유료 모델 호출 0건(`maxLiveTurns: 0`). 러너는 `--dir` 아래를 재귀 탐색한다(`main.rs:98-117`) | 빠르다. 내부 함수 단위로 세밀한 단언 | 입력 파일 형식을 마음대로 설계 |
| 단점 | 응답 문자열을 JSON 안에 이스케이프해 적어야 한다. 모델이 실제로 낸 출력의 "녹화"가 아니라 사람이 쓴 대본이다 | 가짜로 대체한 경계가 우리 쪽 함수라서 `REVIEW.md` §8이 인수 증거로 인정하지 않는다 | 신규 코드와 유지 비용. 이번 요구(회귀 방지)에 비해 크다 |
| 트레이드오프 | 입력 작성 비용을 지불하고 인수 증거 자격을 얻는다 | | |

V1로 정한다. "녹화본 재생"은 실제 모델 출력을 본뜬 대본을 `fakeScript.responseText`에 두는 것으로 구현하며, 실제 출력을 자동 수집해 대본으로 바꾸는 도구는 범위 밖이다. 대본 문자열은 실제로 관측된 형태(`<action_proposal>` 태그, `a2ui` 펜스)를 쓴다. 현행 `j07`이 같은 방식이다(`tests/journeys/feature/j07-decision-cards.journey.json:22-50`).

### 2.2 회귀 세트를 한 파일로 둘 것인가 나눌 것인가

| | F1: 한 파일 | F2: 선행 조건별 3파일 (**채택**) |
|---|---|---|
| 영향 범위 | 파일 1개 | 파일 3개(`r01`·`r02`·`r03`) |
| 장점 | 환경 설정(프로젝트·봇·룸 생성)이 한 번 | `r01`은 현재 `main`에서 통과하므로 `dc3`·`dc4-ref` 없이 먼저 병합한다. `r02`는 `dc3-core`, `r03`은 `dc4-core-ref` 병합 뒤에만 켠다. 파일이 달라 병렬 작성 가능 |
| 단점 | 선행 구현이 없는 단계가 실패하므로 전체를 마지막에 한 번에 넣어야 한다. 이슈 순서(2번이 1번보다 먼저)와 충돌 | 단계별 환경 설정(프로젝트·봇·룸 생성 단계)을 파일마다 반복한다 |
| 트레이드오프 | 설정 중복을 받아들이고 순서 독립성을 얻는다 | |

### 2.3 `conversation_ref`가 요구하는 대화 범위

| | S-a: 같은 대화(세션·봇 대화·룸)의 사용자 메시지만 (**채택**) | S-b: 같은 소유자의 모든 대화 | S-c: 현재 턴의 사용자 메시지만 |
|---|---|---|---|
| 영향 범위 | 근거 대조기 1개 + DB 읽기 3종 | 전 대화 검색 인덱스 필요 | 1개 |
| 장점 | 카드가 속한 맥락에서 한 말만 인용한다. 다른 대화의 내용이 카드에 새지 않는다 | 장기 목표를 인용할 수 있다 | 가장 단순하다 |
| 단점 | 다른 세션에서 한 말은 인용 불가(`quote_not_found`) | 에이전트가 모르는 다른 대화를 조회하는 경로가 생겨 기밀 경계가 넓어진다. 전문 검색 비용 | 이슈가 말한 "이전 대화에서 말한 목표·제약"을 막는다 |
| 트레이드오프 | 재현 가능한 경계를 얻고 대화 간 인용을 포기한다 | | |

S-a로 정한다. 같은 대화 안의 이전 턴은 포함한다.

## 3. 회귀 시나리오 세트 (#618 2번)

### 3.1 구조

| 파일 | 선행 | 현재 `main`에서 |
|---|---|---|
| `tests/journeys/regression/r01-decision-card-negatives.journey.json` | 없음 | 통과해야 한다(기준선) |
| `tests/journeys/regression/r02-decision-card-grounding.journey.json` | `dc3-core`(`#616`) | 실패(실재 검증 없음) |
| `tests/journeys/regression/r03-decision-card-conversation-ref.journey.json` | `dc4-core-ref` | 실패(근거 종류 없음) |

- 공통 머리: `schemaVersion: 1`, `category: "regression"`(`schema.rs`가 허용하는 값, `tests/journeys/schema/journey.v1.schema.json:8`), `ciBucket: "ci2"`, `tiers: ["T0_fake"]`, `maxLiveTurns: 0`, `clients: ["clientA"]`, `fixtures.gitRepos`에 `src/target.rs`(2줄)를 둔 `main`. `j07`의 픽스처와 같은 모양이다(`j07-decision-cards.journey.json:1-22`).
- `fakeScript`는 규칙 목록의 첫 일치가 적용되므로(관측 1) 시나리오마다 고유 마커 `R1_*`·`R2_*`·`R3_*`를 사용자 입력에 넣고 규칙의 `promptContains`로 건다. 한 마커가 다른 마커의 부분 문자열이면 안 된다.
- 세션은 한 턴마다 이전 대화가 프롬프트에 실리므로(`session_runner.rs:868-897`) 앞 턴의 마커가 뒤 턴의 `promptContains`에 일치하지 않게 마커를 서로 겹치지 않는 문자열로 쓴다.
- `r03`처럼 앞 단계에서 얻은 id를 대본에 넣어야 하는 경우는 `fakeControl.updateScript`로 해당 단계 직전에 대본을 갈아 끼운다. 이 경로는 변수 치환을 거친다(`runner.rs:409-425`의 `apply_fake_control`이 `subst_val`을 적용, 선례 `j07-decision-cards.journey.json:439-444`). `updateScript`는 규칙 목록 전체를 교체한다(`runner.rs:416-425`).
- 실행 명령(수락 증거): `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- journey run --tier fake --dir tests/journeys/regression`(`af-desk-tools/src/main.rs:23`, `journey.rs:38-60`, `af-journey-runner/src/main.rs:59-61`). `--only`로 파일 하나만 돌릴 수 있다(`journey.rs:45`, `:60`).

### 3.2 `r01` 선택지가 아닌 답변 (현재 `main`에서 통과)

"카드가 없다"를 세 경로에서 각각 구조적으로 단언한다. 세션은 어시스턴트 항목에 `genuiBlocks`가 없음을, 룸은 `p4_room_owner_cards` 행이 0임을, 1:1 봇은 `bot_genui_blocks` 행이 0임을 본다.

| id | 경로 | 사용자 입력(마커) | 대본 응답 | 단언 |
|---|---|---|---|---|
| R1-01 | 세션 | `R1_PLAIN` 설명 요청 | 본문만(설명 문단 2개). 펜스·태그 없음 | 단계 `waitTerminal: "session"`, 종료 상태 정상. `GET /api/sessions/$VAR_SID`에서 `expectArrayAny: {"/items": {"item": {"kind": "assistant_message"}}}`로 어시스턴트 항목이 있음을 확인하고 `expectArrayNone: {"/items": {"item": {"genuiBlocks": {}}}}`로 `genuiBlocks` 키가 있는 항목이 0임을 확인 |
| R1-02 | 세션 | `R1_NUMBERED` 절차 설명 요청 | 번호 목록(`1.`·`2.`·`3.`)과 "A 또는 B를 쓰면 됩니다" 문장이 든 산문. 펜스 없음 | R1-01과 같은 `expectArrayNone`. 산문 속 선택지 모양 문장이 카드로 바뀌지 않음 |
| R1-03 | 세션 | `R1_THANKS` 고맙다는 말 | `천만에요. 필요하면 다시 불러 주세요.` | R1-01과 같은 `expectArrayNone` |
| R1-04 | 세션 | `R1_CLOSING` 마무리 인사("이제 마칠게요, 수고하셨어요") | `수고하셨습니다.` | R1-01과 같은 `expectArrayNone` |
| R1-05 | 세션 | `R1_NONDECISION_A2UI` 정보 표시 요청 | 결정 블록이 아닌 `a2ui` 펜스(`Text`만 있는 표시 전용 surface) | R1-01과 같은 `expectArrayNone`(결정 블록만 `genuiBlocks`에 저장하고 그 밖은 손대지 않는다, `decision-card-core-grounding-a2ui.md` §3.3). 어시스턴트 항목의 `text`는 원문 펜스를 그대로 가진다: `expectJsonContains`로 해당 항목 `text`의 `a2ui` 포함을 확인하되 항목 인덱스는 구현 시 실측으로 정한다 `[미확인]` |
| R1-06 | 룸 | `R1_ROOM_PLAIN` 일반 질문 | 본문 + `<room_control action="complete"/>`, `<action_proposal>` 없음 | `waitTerminal: "room"`. `dbAssert: {"table": "p4_room_owner_cards", "where": {"room_id": "<룸>"}, "minRows": 0, "maxRows": 0}`(`ws_db.rs:171-221`) |
| R1-07 | 룸 | `R1_ROOM_THANKS` 감사·종료 인사 | `감사합니다.` + `complete` | R1-06과 같은 `dbAssert` |
| R1-08 | 1:1 봇 | `R1_BOT_PLAIN` 일반 질문 | 본문만 | `POST /api/bots/<봇>/messages`(`j01`의 경로: `tests/journeys/feature/j01-bots.journey.json:13`) 뒤 `dbAssert: {"table": "bot_genui_blocks", "where": {"bot_id": "<봇>"}, "minRows": 0, "maxRows": 0}` |
| R1-09 | 1:1 봇 | `R1_BOT_THANKS` 감사·종료 인사 | `천만에요.` | R1-08과 같은 `dbAssert` |

`r01`의 세션 단언(R1-01~05)은 현재 `main`에서 `genuiBlocks` 키가 항상 없어서 통과한다. "아직 아무것도 만들지 않아서 통과"하는 상태를 막는 대조군(같은 세션 경로에서 `genuiBlocks`가 실제로 생기는 정상 카드)은 `dc3-core`가 있어야 통과하므로 `r02`의 R2-01에 둔다. 따라서 세션 단언의 완전한 증거는 `dc3-core` 병합 뒤 `r01`과 `r02`를 함께 돌린 결과다 `[판단]`. 룸·1:1 봇 단언(R1-06~09)은 `j07`이 카드가 실제로 생기는 경로를 이미 보이므로(`j07-decision-cards.journey.json`의 `j7-dc1-propose-room-card`, `j7-dc1-genui-hostile-and-4kinds`) 대조군을 갖는다.

선택지가 아닌 답변 단언은 카드 존재 여부이지 "근거 없는 주장 방지"가 아니다. 모델이 선택지가 필요한 상황에서 `a2ui` 펜스를 내지 않는 것은 이 시험이 잡지 못한다 `[판단]`(가짜 프로바이더는 모델 판단을 재현하지 않는다, §6.3).

### 3.3 `r02` 근거 실재 (`dc3-core` 병합 뒤)

공통 설정: 프로젝트 등록(`POST /api/projects`, `j07`의 `j7-create-project`와 같다)과 세션 `cwd: "$REPO_MAIN"`. 실재 검증의 실행 루트는 `dc3` §3.1이 정한 세션 `cwd` 기준이다.

| id | 경로 | 대본 응답의 근거 | 단언(결과 항목 `GET /api/sessions/$VAR_SID`의 `genuiBlocks[0].block.content`, 이하 `C`) |
|---|---|---|---|
| R2-01 | 세션 | 옵션 `opt-1`의 `pros[0]`에 `{"kind":"file_line","path":"src/target.rs","line":2}`, 근거 없는 주장 하나를 `cons`에 | `C/options/0/pros/0/evidence/0/kind` = `file_line`, `C/unverified/0/origin` = `host`, `C/unverified/0/code` = `no_evidence`. 대조군: `genuiBlocks` 키가 있음 |
| R2-02 | 세션 | `file_line` `path: "src/missing.rs"`, `line: 1` | `C/unverified/0/code` = `file_not_found`, `C/unverified/0/origin` = `host`, 해당 주장이 `C/options/0/pros`에서 빠짐(`expectArrayNone`이 아닌 `expectJsonAbsent: ["/…/pros/0"]`) |
| R2-03 | 세션 | `file_line` `path: "src/target.rs"`, `line: 99`(파일은 2줄) | `C/unverified/0/code` = `line_out_of_range` |
| R2-04 | 세션 | `file_line` `path: "../outside.rs"`(루트 밖) | `C/unverified/0/code` = `file_not_found`(`dc3` §3.2 매핑: `path_escape` → `file_not_found`). 주의: `validate_file_line_path`가 `..` 세그먼트를 정규화 단계에서 이미 거르면 `invalid_evidence`일 수 있다 `[미확인]`(`decision_evidence.rs:478-`을 구현 시 확인해 기대값을 정한다) |
| R2-05 | 룸 태그 | `<action_proposal>` 옵션에 `src/missing.rs` | `GET /api/bots/rooms/<룸>`의 `/ownerCards/0/evidenceJson`을 문자열로 보고 `expectJsonContains`로 `file_not_found` 포함(`j07`의 `/ownerCards/0/evidenceJson` 선례, `j07-decision-cards.journey.json`의 `j7-dc1-verify-empty-json`) |
| R2-06 | 1:1 봇 GenUI | `POST /api/bots/<봇>/genui` 본문의 `file_line` `src/missing.rs` | 응답 `expectJson: {"/content/unverified/0/code": "file_not_found"}`(응답 JSON 형태는 `j07-decision-cards.journey.json`의 `j7-dc1-genui-hostile-and-4kinds`와 같다) |

세 경로가 같은 입력에 같은 `code`를 내는 것(`dc3` T3)은 R2-02·R2-05·R2-06이 같은 `file_not_found`를 단언하는 것으로 본다.

### 3.4 `r03` 대화 인용 (`dc4-core-ref` 병합 뒤)

세션 공통 흐름: (a) `POST /api/sessions`로 첫 턴 `R3_GOAL 이번 분기 예산은 월 5만원을 넘으면 안 돼요`를 보내 일반 응답을 받는다(`waitTerminal: "session"`). (b) `GET /api/sessions/$VAR_SID`에서 `save: {"user_item_id": "/items/0/item/id"}`로 사용자 항목 id를 저장하고 `expectJson: {"/items/0/item/kind": "user_message"}`로 그 항목이 사용자 메시지임을 확인한다(순서는 `thread_id`·`position`, `read.rs:2418-2422`). (c) 대본을 `updateScript`로 갈아 끼워 다음 턴의 응답이 인용 근거를 담게 한다. (d) `POST /api/sessions/$VAR_SID/messages`로 턴을 보내고 결과를 단언한다.

| id | 대본의 근거 | 단언 |
|---|---|---|
| R3-01 정상 | `{"kind":"conversation_ref","messageId":"$VAR_USER_ITEM_ID","quote":"월 5만원을 넘으면 안 돼요"}` | 어시스턴트 항목의 `genuiBlocks[0].block.content.options[0].pros[0].evidence[0]`이 `kind = conversation_ref`, `messageId = $VAR_USER_ITEM_ID`, `quote`가 원문 부분 문자열. `unverified` 비어 있음 |
| R3-02 messageId 생략 | 같은 `quote`, `messageId` 없음 | 저장본 `messageId`가 호스트가 채운 `$VAR_USER_ITEM_ID`와 같음(§4.2 D2) |
| R3-03 위조: 없는 문장 | `quote`: `월 50만원까지 써도 돼요`(원문에 없음) | `unverified[0].code = quote_not_found`, `origin = host`, 해당 주장이 `pros`에서 빠짐 |
| R3-04 위조: 어시스턴트 메시지 | `messageId`: 앞 턴 어시스턴트 항목 id, `quote`: 그 항목 원문의 일부 | `quote_not_found`(사용자 메시지만 출처, §4.3) |
| R3-05 위조: 다른 세션 | 두 번째 세션을 만들고 그 사용자 항목 id와 그 문장을 인용 | 첫 세션 카드에서 `quote_not_found`(대화 범위, §2.3 S-a) |
| R3-06 공백·줄바꿈 차이 | `quote`: 원문에 공백 두 칸·줄바꿈이 다르게 들어간 같은 문장 | 통과(정규화 후 부분 일치, §4.3) |
| R3-07 대소문자·글자 차이 | `quote`에서 영문 한 글자의 대소문자만 바꿈 | `quote_not_found`(대소문자 구분) |
| R3-08 너무 짧은 인용 | `quote`: `네` | `unverified[0].code = invalid_evidence`(순수 정규화 단계의 형식 위반, §4.3) |
| R3-09 비밀 포함 인용 | 사용자 메시지에 `sk-ant-api03-…` 형태 문자열을 넣은 턴을 먼저 보내고 그 문자열을 `quote`에 포함 | `invalid_evidence`, `expectResponseNotContains: ["sk-ant-api03"]` |
| R3-10 룸 | 룸 `POST …/messages`에 사용자 메시지(`R3_ROOM_GOAL …`)를 보낸 뒤 다음 메시지로 `<action_proposal>`에 `quote`만 담은 인용(`messageId` 없음) | `/ownerCards/0/evidenceJson`에 `conversation_ref`와 채워진 `messageId`. 룸 응답에서 사용자 메시지 id를 얻는 경로는 `[미확인]`(룸 `POST` 응답 모양)이라 id 단언은 `GET /api/bots/rooms/<룸>`의 메시지 목록으로 한다 |
| R3-11 룸 게스트 | 같은 룸에 `origin_class`가 `owner`가 아닌 메시지를 넣는 경로를 `[미확인]`이라 이 시나리오는 DB 시험(§7 `T-ref-room-guest`)으로 둔다 | 해당 없음(여정 외) |
| R3-12 1:1 봇 | 봇 대화 첫 턴 후 `POST /api/bots/<봇>/genui` 본문에 `conversationId`와 `conversation_ref`(`quote`) | 응답 `/content/options/0/pros/0/evidence/0/messageId`가 채워짐. `conversationId`를 생략한 같은 본문은 `quote_not_found`(§4.4) |

### 3.5 수락·변이 증거 (`REVIEW.md` §8)

- `r01`: 현재 `main`에서 통과하는 출력을 PR에 붙인다.
- `r02`·`r03`: 선행 구현 전 실패 출력과 구현 후 통과 출력을 둘 다 붙인다. 실패 출력이 "아직 구현 없음"을 가리키는지(예: `genuiBlocks` 키 없음) 확인한다.
- 변이 증명(장치를 끄면 실패해야 한다, `CLAUDE.md` 절대 규칙 3): `ground_file_line_evidence` 호출 3곳을 지우면 R2-02·R2-05·R2-06이 실패하고, `ground_conversation_refs` 호출 3곳을 지우면 R3-03·R3-10·R3-12가 실패한다는 출력을 PR에 붙인다.
- 이 세트는 "자기 서버를 가짜로 대체하지 않는" 여정이므로 `REVIEW.md` §8의 "실서버 여정" 증거로 인정받는다. 웹·GPUI·모바일 화면의 칩 표시는 `dc3` T9와 §7의 클라이언트 시험이 따로 맡는다.

## 4. 대화 맥락 근거 `conversation_ref` (#618 1번)

### 4.1 입력·저장 형태

| 필드 | 타입 | 입력(에이전트) | 저장·와이어 |
|---|---|---|---|
| `kind` | string | `"conversation_ref"` | 같음 |
| `quote` | string | 필수. 정리 후 6자 이상 200자 이하 | 호스트가 공백 정규화한 값 |
| `messageId` | string | 선택. 64자 이하 | 호스트가 항상 채운다(검증된 메시지의 id) |
| `note` | string | 선택(기존 11개 키와 같음) | 같음 |

- `EvidenceItem` 표(`evidence-decision-cards.md` §2.1)의 빈 칸 규칙을 따른다: 이 종류에서 쓰지 않는 필드(`path`·`command` 등)는 호스트가 제거한다.
- 입력 허용 키(`decision_evidence.rs:46-49`)에 `messageId`·`quote`를 더한다(11개 → 13개). 근거 종류는 5종이 된다.
- 순수 정규화(IO 없음, N3)의 형식 규칙: `quote`가 `redact_clean_text` 적용 뒤에도 같은 문자열일 것, 길이 6~200자, `messageId`가 있으면 64자 이하이고 제어·숨김 문자가 없을 것. 위반하면 그 근거 항목을 버리고(E단) 주장은 기존 N4로 옮기며 `code`는 `invalid_evidence`다. `quote`를 마스킹으로 바뀐 문자열로 대신 쓰지 않는다. 비밀이 든 인용은 카드에 싣지 않는다.
- `quote` 초과를 절삭하지 않는다. 기존 텍스트 필드는 절삭하지만(`evidence-decision-cards.md` §4.3 N2) 인용은 부분 문자열이어서 절삭하면 다른 문장을 인용하는 것이 되므로 버린다.

### 4.2 결정: `messageId`를 필수로 둘 것인가

| | D1: 필수 + 대화 기록에 id 노출 | D2: 선택 + 호스트가 찾아 채움 (**채택**) | D3: `quote`만 (id 없음) |
|---|---|---|---|
| 영향 범위 | 룸 기록 줄(`room_runner.rs:1280`), 세션 기록 줄(`session_runner.rs:868-897`), 봇 기록(`bot_turn_context.rs:719-741` 경로)의 프롬프트 형식 변경. 기존 프롬프트 시험 전부 | 근거 대조기 1개 + 입력 허용 키 | 대조기 1개, 와이어 필드 하나 적음 |
| 장점 | #618 본문의 형식 그대로. 점 조회라 빠르고 모호성이 없다 | 에이전트가 id를 몰라도 인용할 수 있다. 호스트가 id를 채워서 클라이언트가 원문 위치를 알 수 있다. id를 아는 에이전트는 위조도 막힌다(맞지 않으면 `quote_not_found`) | 가장 단순 |
| 단점 | 에이전트가 id를 보는 경로가 없어서 변경 규모가 크다(관측 4). 네이티브 세션 재개(`--resume`)는 이전 턴을 우리 프롬프트가 아닌 프로바이더 기억으로 가진다 `[미확인: 재개 시 어떤 이전 기록이 프롬프트로 다시 실리는지]`라 이전 메시지의 id를 알 수 없는 경우가 남는다 `[판단]`. 룸 기록은 마스킹·무력화를 거쳐(관측 5) id를 붙여도 원문과 다른 문장을 보게 된다 | 원문 위치를 못 가리킨다. 같은 문장이 여러 메시지에 있을 때 어느 것인지 모른다 | |
| 트레이드오프 | 프롬프트 변경 규모와 새 회귀 위험을 치르고 형식 순도를 얻는다 | 이슈 본문 표현에서 벗어나는 대신 에이전트 변경 없이 동작한다 | 위치 정보를 포기 |

**소유자가 D2를 확정했다(2026-12-09, §9 결정 1).** 명시된 `messageId`는 그 메시지만 대조하고 위조를 구제하지 않는다.

D2의 해석 규칙:
- `messageId`가 있으면 그 메시지 한 건에서만 `quote`를 찾는다. 없거나 사용자 메시지가 아니거나 `quote`가 없으면 `quote_not_found`다. 다른 메시지에서 대신 찾아 주지 않는다(위조된 id를 구제하지 않는다).
- `messageId`가 없으면 대조 말뭉치(§4.3)에서 최신 메시지부터 훑어 처음 일치하는 메시지를 쓴다. 일치하는 메시지가 여러 개여도 같은 문장이므로 결과가 같고, 최신 것을 고르는 규칙을 고정한다.
- 찾으면 저장본에 해당 메시지의 `messageId`를 채운다.

### 4.3 대조 규칙

- **말뭉치**(경로별, 사용자가 쓴 메시지만, 최신순):

| 경로 | 범위 | 행 조건 | 원문 필드 | id 필드 |
|---|---|---|---|---|
| G2 세션 인라인 | 그 세션 | `items`에서 `kind = 'user_message'`, `position` 내림차순(인덱스 `items_thread_kind`는 `kind`를 포함, `[미확인]` 쿼리 계획) | `$.input.text`(없으면 `$.text`) | `$.id` |
| G1 1:1 봇 GenUI | 블록의 `conversationId`와 그 봇 | `bot_chat_messages`에서 `bot_id`·`conversation_id` 일치, `role = 'user'`, `linked_approval_id IS NULL`, `linked_run_id IS NULL`, `seq` 내림차순 | `content` | `message_id` |
| R·R' 룸 | 그 룸 | `p4_room_messages`에서 `room_id` 일치, `origin_class = 'owner'`, `taint = 0`, `seq_order` 내림차순 | `body_text` | `msg_id` |

- 승인·코딩 연결 봇 메시지를 제외하는 이유는 승인 답과 코딩 상태의 사본을 다른 곳에 두지 않는다는 규칙(관측 11)을 근거 인용이 우회하지 않게 하기 위함이다.
- 룸에서 `owner` 출처만 쓰는 이유는 게스트·외부 출처가 taint 1로 표시되기 때문이다(관측 9). 외부 문장이 "사용자가 말한 것"으로 인용되지 않는다.
- 세션 말뭉치는 `list_items`(관측 7, 세션 전체를 상한 없이 읽음)를 재사용하지 않고 `kind = 'user_message'`만 상한을 두어 읽는 새 DB 읽기 함수를 쓴다. 결과를 한 번 읽어 카드의 모든 인용에 재사용한다.
- 상한: `MAX_CONVERSATION_SCAN_MESSAGES` = 200건, `MAX_CONVERSATION_SCAN_BYTES` = 1 MiB(최신부터 누적, 넘으면 이후 메시지는 읽지 않음). 말뭉치 밖의 메시지는 `quote_not_found`다.
- **정규화**: 양쪽(`quote`와 메시지 원문)에 같은 함수를 적용한다 — `\r\n`을 `\n`으로 바꾸고, 유니코드 공백 연속을 공백 하나로 접고, 앞뒤를 자른다. 그 뒤 대소문자를 구분하는 부분 문자열 일치(`contains`)로 본다.
- 유니코드 정규화 형태(NFC/NFD) 맞춤은 하지 않는다. 잠금 파일에 정규화 패키지가 없고(관측 18) 추가하려면 `Cargo.toml`을 바꿔야 한다. 한글 입력이 NFD로 저장되는 경로가 있으면 같은 글자가 불일치로 판정될 수 있다 `[미확인: 4개 클라이언트가 보내는 한글 정규화 형태]`. 불일치는 `quote_not_found`로 닫히는(fail-closed) 방향이다.

### 4.4 호스트 검증 지점과 `code`

- 순서: 순수 정규화(`AgentInput`) → `ground_file_line_evidence`(`dc3` §3.1) → 새 IO 단계 `ground_conversation_refs(&mut card, &ConversationScope)`. 두 IO 단계는 같은 세 호출 지점(`dc3` §3.1 표)에서 같은 실행 컨텍스트로 한 번에 부른다. 호출 지점을 따로 늘리지 않는다.
- `ConversationScope`: `Session { session_id }`, `BotConversation { bot_id, conversation_id: Option<String> }`, `Room { room_id }`.
- 1:1 봇 GenUI 블록에 `conversationId`가 없으면(관측 22: 선택 필드) 대조할 대화 범위가 없으므로 그 블록의 `conversation_ref`는 모두 `quote_not_found`다. 봇의 최근 대화를 추측해서 대신 쓰지 않는다.
- 대화 범위를 정하지 못하거나 DB 읽기가 실패하면 검사를 건너뛰지 않고 `quote_not_found`로 처리한다(fail-closed, `dc3` §3.1과 같은 원칙).
- 새 `code`: `quote_not_found`(메시지가 대화에 없음 / 사용자 메시지가 아님 / `quote`가 메시지에 없음 / 말뭉치 상한 밖). `quote` 형식 위반은 기존 `invalid_evidence`를 쓴다. 코드 하나만 더하는 이유는 클라이언트가 표시해야 하는 `code`를 늘리지 않기 위함이다.
- 근거가 버려져 주장의 유효 근거가 0개가 되면 기존 N4로 `unverified`에 옮기고 `code`는 마지막에 버린 사유다. 추천의 근거가 모두 버려지면 N5로 추천을 제거하고 `code: "invalid_evidence"`다(`dc3` §3.2와 같은 규칙).
- 이 단계에는 `groundingSkipped`가 없다. 검사 비용이 작고(메모리 부분 문자열 일치) 근거 수가 `MAX_EVIDENCE_PER_CLAIM` 2 × 54주장 + 추천 3 = 111개로 묶여 있어(`evidence-decision-cards.md` §5 계산값) 건너뛰는 상한이 필요 없다. 건너뛴 근거를 그대로 두는 규칙(`dc3` §3.2 `groundingSkipped`)은 인용에는 맞지 않는다. 검사하지 못한 인용을 근거로 남기면 위조가 통과하기 때문이다 `[판단]`.
- 총량 상한: 인용은 최대 200자라 근거 한 건이 `link`(2,328자, `evidence-decision-cards.md` §5)보다 작아 기존 `MAX_BLOCK_EVIDENCE_BYTES`(32 KiB)·`MAX_EVIDENCE_JSON_BYTES`(16 KiB)가 그대로 적용된다.

### 4.5 표시 (클라이언트 칩)

- 종류 라벨 `대화`, 주 줄 `“{quote}”`(80자 초과는 `…`로 줄임), 보조 줄은 `note`가 있을 때만. 원문 위치로 이동하는 동작은 이번 범위에 넣지 않는다 `[판단]`(네 화면 각각 대화 화면 스크롤 배선이 필요하고, 칩 표시와 독립적으로 추가할 수 있다).
- 칩에 "확인됨"·체크 글리프·`done` 톤을 쓰지 않는다(`evidence-decision-cards.md` §4.7). 인용은 "그 문장이 사용자 메시지에 있다"만 증명하고 사용자가 그 의견을 가졌다는 증명은 아니다. 사용자가 붙여 넣은 제3자 글도 같은 메시지에 들어 있을 수 있다 `[판단]`. 라벨을 "요구"·"목표"가 아닌 "대화"로 둔 이유다.
- 구 클라이언트: GPUI는 모르는 종류를 종류 문자열만 보여 주고(`evidence_decision_card.rs:307-316`), 웹은 검증을 통과시키며(`decision-card.tsx:366`), Android·iOS는 종류 enum 밖 값의 처리를 `[미확인]`이다(`DecisionCardModels.kt:48-49`, `DecisionEvidenceModels.swift:5-8`의 `chipLabelKo`는 모르는 종류를 `cleanText(kind)`로 대신한다 → iOS는 문자열 표시). `evidence-decision-cards.md` §2.6의 "모르는 종류는 `kind` 문자열과 `note`만으로 표시" 규칙으로 후방 호환이 유지된다.
- 고정 안내 "호스트는 형식만 확인"(관측 17)은 `dc3`(파일 실재)와 이 변경(원문 존재) 뒤 사실과 맞지 않게 된다. 선택지: (a) 유지, (b) "호스트는 형식과 원본 존재만 확인"으로 변경. (b)는 문구 상수와 그 상수를 고정한 시험이 네 클라이언트에 있어(관측 17) 변경 범위가 넓다. **소유자가 (b)를 확정했다(2026-12-09, §9 결정 2).** 문구는 `"에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인"`이고, 네 클라이언트의 칩 패키지(`dc4-gpui`·`dc4-web`·`dc4-android`·`dc4-ios`)에서 상수와 그 시험을 함께 바꾼다.

### 4.6 개인정보·비밀

- 인용은 사용자가 이미 대화에 쓴 문장이고 같은 소유자의 카드에만 실린다. 새 외부 노출 경로는 만들지 않는다. 카드 내용이 모바일 푸시 본문에 실리는지는 `[미확인]`이다(구현 전 확인해 실리면 인용을 푸시에서 제외한다).
- 비밀 문자열은 두 겹으로 막는다: 입력 단계에서 마스킹 전후가 다르면 항목을 버리고(§4.1), `dc3` §3.5가 넓힌 블록 전체 마스킹(`af_redact` 적용)이 저장 직전에 한 번 더 건다.
- 원문 메시지 본문은 저장·전송하지 않는다. 호스트는 대조에만 읽고 메모리에서 버린다. 지표(§5)에도 `quote`를 남기지 않는다.

### 4.7 영향 범위·계약 변경

- `server-rs/af-desk-server`: `decision_evidence.rs`(허용 키·순수 규칙·저장 모드 검증·MCP 근거 스키마 `evidence_item_schema`(`:275`, 도구 스키마는 `additionalProperties: false`라 새 키를 더해야 한다)·요약 필드·상수), 신규 `conversation_grounding.rs`, 세 호출 지점.
- `server-rs/af-desk-db`: 말뭉치 읽기 함수 3종(신규 파일).
- `experiments/desk-gpui/crates/desk-protocol/src/decision_evidence.rs`: `EvidenceItem`에 `messageId`·`quote`와 형식 규칙 미러(`:837-981`).
- 클라이언트 4곳의 칩과 형식 검증, 공용 픽스처.
- `CONTRACTS.md` §26.8: 2항 "넷 중 하나"를 다섯으로, 5항 `code` 목록에 `quote_not_found`, 11항 신설. 이 PR에서 고쳤다(§26.8 2·5·11항, 변경 기록 3행).
- 공용 픽스처 `design/fixtures/decision-cards/conversation-ref/01-quote-verification.json`: 각 케이스 `{ id, scope, corpus: [{ id, role, text }], card, expected: { evidence | unverified.code } }`로 쓰고 코어 DB 시험이 `corpus`를 DB에 심어 대조하며, 클라이언트는 `expected` 결과의 칩 표시만 검사한다. 네 화면에서 같은 정규화 함수의 결과가 같음을 보이기 위해 정규화 전용 케이스(`design/fixtures/decision-cards/conversation-ref/02-quote-normalization.json`: 공백·줄바꿈·대소문자·6자 미만·200자 초과·마스킹 문자열)도 둔다. 정규화·형식 규칙이 클라이언트(웹 `decision-card.tsx:340-366`, `desk-protocol`)에도 미러돼 있기 때문이다.

## 5. 선택 결과 지표 (#618 3번)

### 5.1 기록할 값

카드가 생성될 때 한 번, 선택될 때 한 번 기록한다. 개수와 닫힌 코드 키만 있다.

| 필드 | 시점 | 값 | 출처 |
|---|---|---|---|
| `surface` | 생성 | `session`/`bot`/`room` | 호출 지점 |
| `option_count` | 생성 | 옵션 수 | 정규화 결과 |
| `claims_total` | 생성 | 에이전트가 낸 `impact`·`pros`·`cons` 주장 수(N2 뒤 빈 주장 제외) | 정규화 요약 확장 |
| `claims_grounded` | 생성 | 유효 근거를 가진 채 남은 주장 수 | 〃 |
| `unverified_count` | 생성 | 최종 `unverified` 목록 길이(`[미확인]` 개수) | 〃 |
| `unverified_overflow` | 생성 | `unverifiedOverflow` 값 | 〃 |
| `grounding_skipped` | 생성 | `dc3`의 `groundingSkipped` | 〃 |
| `recommendation_state` | 생성 | `none`/`kept`/`removed` | 정규화 요약(`decision_evidence.rs:213-238`) |
| `codes_json` | 생성 | `{ "<code>": <개수> }` — 키는 `no_evidence`·`invalid_evidence`·`option_mismatch`·`evidence_rejected`·`file_not_found`·`line_out_of_range`·`quote_not_found` 중에서만 | 열거형 상수 |
| `kinds_json` | 생성 | `{ "<kind>": <개수> }` — 살아남은 근거 항목의 종류별 수. 키는 `file_line`·`command_output`·`measured_value`·`link`·`conversation_ref`·`other` | 열거형 상수 |
| `selected_at` | 선택 | 시각 | 서버 시계 |
| `selected_index` | 선택 | 선택한 옵션의 0 기반 순번. 옵션 밖 선택이면 `NULL` | 아래 5.3 |
| `selected_is_recommended` | 선택 | 추천이 있고 일치하면 1, 불일치 0, 추천 없음 `NULL` | 카드의 추천 옵션 순번과 비교 |

- 이로써 #618이 요구한 항목(고른 옵션, 추천 일치 여부, `[미확인]` 개수, 강등 사유 코드별 개수, 근거 종류별 개수)이 모두 채워진다. 근거 품질의 분모는 `claims_total`이고 `command_output` 비율은 `kinds_json`에서 계산한다.
- 이 지표는 도구 출력 저장안(보류)을 다시 판단할 근거로 쓴다(#618 3번). 판단 기준 값은 이 문서가 정하지 않는다.

### 5.2 저장 구조 결정

| | S1: 전용 테이블 `decision_card_metrics`, 카드당 1행 (**채택**) | S2: 각 저장소에 `stats` 객체를 내장(세션 항목·룸 `evidence_json`·봇 `block_json`) | S3: 추가 전용 이벤트 테이블(생성·선택 각 1행) | S4: 저장 없이 읽을 때 계산 |
|---|---|---|---|---|
| 영향 범위 | 새 마이그레이션 1개, `af-desk-db` 신규 파일, 읽기 API 1개 | 세 저장소 JSON 확장, 와이어·클라이언트 시험 | 마이그레이션 1개 | 읽기 API만 |
| 장점 | 집계가 한 테이블 한 쿼리. 생성·선택이 같은 행이라 비율 계산이 쉽다. 와이어에 새 필드가 없어 클라이언트 영향 0 | 마이그레이션 없음. 세션·룸 삭제 시 지표가 같이 사라짐 | 순서·시각이 그대로 남는다 | 저장 증가 없음 |
| 단점 | 새 테이블이 개인정보 목록에 하나 늘어난다(5.4로 완화). 해시 키라서 삭제 연동이 불가능하다(5.4) | 지표가 클라이언트에 노출되는 와이어가 된다. 집계에 세 곳 JSON을 `json_each`로 훑어야 한다. 선택 순번은 세 저장소마다 따로 구현 | 한 카드 집계에 조인 필요. 행 수 2배 | 생성 시점에만 알 수 있는 값(버려진 근거 수, 강등 코드별 개수)이 저장본에 없어 복원 불가(관측 13: 요약은 반환값일 뿐 저장하지 않는다) |
| 트레이드오프 | 새 테이블을 받아들이고 집계·와이어 단순성을 얻는다 | | | |

S4는 필요한 분모(원래 주장 수, 버려진 근거 수)가 저장되지 않아 불가능하다. S2는 와이어를 넓힌다. S1로 정한다.

테이블 초안(마이그레이션은 `dc4-db`가 확정한다):

- 열 형식: `card_key TEXT PRIMARY KEY`, `surface TEXT NOT NULL CHECK(surface IN ('session','bot','room'))`, `created_at INTEGER NOT NULL`, 위 5.1의 정수 열들, `recommendation_state TEXT NOT NULL CHECK(... IN ('none','kept','removed'))`, `codes_json TEXT NOT NULL CHECK(json_valid(codes_json))`, `kinds_json TEXT NOT NULL CHECK(json_valid(kinds_json))`, `selected_at INTEGER`, `selected_index INTEGER`, `selected_is_recommended INTEGER CHECK(... IN (0,1))`.
- 기존 마이그레이션 관례를 따른다: `CHECK`로 열거·JSON 유효성을 묶고(`migrations/20261208010000_bot_genui_blocks/migration.sql:12-14`) 마이그레이션 디렉터리명은 `YYYYMMDDHHMMSS_이름`이다(최신 `20261209010000_af_run_seals`).
- 행당 크기는 정수 약 14개와 짧은 JSON 두 개라 수백 바이트로 `[INFERENCE]`(실측 없음). 자동 정리(보존 기간)는 이번에 두지 않는다. `usage`류 행처럼 계속 쌓이는 크기가 작고 정리 주기를 정하는 것은 별도 결정이다 `[판단]`.

컬럼 vs JSON 하위 결정: 코드·종류별 개수를 열로 두면(C1) 새 `code`·`kind`마다 마이그레이션이 필요하다. JSON 맵(C2, 채택)은 새 키를 마이그레이션 없이 받되 키 집합을 코드가 열거형으로 닫는다. 집계는 `json_each`로 한다. 트레이드오프는 SQL 쿼리가 약간 길어지는 것이다.

### 5.3 선택을 어디서 어떻게 잡는가

| 경로 | 잡는 지점 | 선택 순번 결정 |
|---|---|---|
| 룸 카드 | `handle_room_card_commit`이 확정에 성공한 직후(`bots_platform.rs:3143-3166`) | 요청 본문의 `optionId`를 카드 `optionsJson` 배열에서 찾아 순번을 얻는다. 못 찾으면 `NULL` |
| 1:1 봇 GenUI | 제출 UPDATE가 `status = 'submitted'`로 바꾸는 트랜잭션 안(`af-desk-db/src/bot_genui.rs:425-436`) | 제출 값의 선택 id를 `block_json` 옵션 id 목록과 비교해 순번을 얻는다. `[미확인]`: 제출 값 JSON의 선택 id 키 이름 |
| 세션 인라인 | 사용자 메시지 저장 트랜잭션 안(`write_sessions.rs:2245-2263` 근방) | 직전 어시스턴트 항목에 `genuiBlocks`가 있고 그 뒤에 사용자 메시지가 없을 때, 새 메시지 텍스트가 해당 블록 옵션의 표시 이름(`title` → `label` → `id`, `dc3` §3.4)과 정확히 같으면 그 옵션의 순번 |

세션 선택 기록의 대안:

| | M1: 서버가 메시지 텍스트로 추정 (**채택**) | M2: 메시지 요청에 `decisionSelection { blockId, optionId }`를 명시 |
|---|---|---|
| 영향 범위 | `write_sessions.rs` 한 곳 | 메시지 요청 본문 DTO, 4개 클라이언트 전송 코드, `gen-ts-contracts` 생성물 |
| 장점 | 클라이언트·와이어 변경 0. `dc3` §3.4가 이미 네 화면이 같은 문자열을 보낸다고 고정했다 | 사용자가 같은 문장을 직접 쳤는지 구분 가능 |
| 단점 | 사용자가 옵션 이름과 같은 문장을 직접 입력해도 선택으로 집계된다 | 네 클라이언트 모두 `dc3` 뒤에 다시 바꿔야 해 `dc3` 패키지와 파일이 겹친다 |
| 트레이드오프 | 약간의 과집계를 받아들이고 클라이언트 영향을 없앤다 | |

M1로 정한다. 사용자가 옵션 이름을 그대로 직접 쳐도 사실상 그 옵션을 고른 것이므로 지표 목적에서 오차가 작다 `[판단]`. 사용자 메시지마다 직전 어시스턴트 항목을 읽는 비용이 늘어난다. 항목은 직전 `position`(다음 위치 계산 쿼리가 이미 `MAX(position)`을 읽음, `write_sessions.rs:2253-2257`)에서 읽으므로 추가 쿼리는 1건이다. `[미확인]` 쿼리 계획과 실제 비용은 `dc4-db`가 `EXPLAIN`과 시험으로 확인한다.

첫 선택만 센다: 행의 `selected_at`이 이미 있으면 갱신하지 않는다(재선택·재제출로 이중 집계되지 않게 한다).

### 5.4 개인정보

| 사항 | 결정 | 이유 |
|---|---|---|
| 원문 | 저장하지 않는다. 주장 문장·경로·인용·명령·출력·옵션 제목·옵션 id를 저장하지 않는다 | #618: 개수와 코드만 기록 |
| 옵션 id를 못 쓰는 이유 | 에이전트가 쓴 문자열(64자까지, `agy_routing.rs:681-698`)이라 문장을 담을 수 있다. 순번(정수)만 저장 | 닫힌 값만 남기기 위함 |
| 카드 식별자 | `card_key = SHA-256(surface ‖ 소유자 id ‖ 블록/카드 id)`의 앞 32 hex. 원래 id는 저장하지 않는다 | 행이 대화·룸·봇과 연결되지 않는다. 같은 카드의 선택 갱신은 같은 해시로 찾는다 |
| 해시의 대가 | 세션·룸·봇 대화 삭제 때 행을 연동 삭제할 수 없다(퍼지가 `room`·`bot_conversation`만 다루는 것과 별개로, 해시에서 원래 id를 못 얻는다). 행에는 개인정보가 없다 | 연동 삭제를 포기하고 연결 불가능성을 얻는다 |
| 대안 | 원래 id를 저장하고 `history_purge`(`storage_maintenance.rs:484`)에 삭제 연동 추가 | 퍼지 종류가 `room`·`bot_conversation`뿐이라 세션 삭제 경로 연동이 별도로 필요하고 id로 행이 대화에 연결된다 |
| 키 길이 | 128비트(32 hex)면 우연 충돌이 무시할 수준 | `[판단]` |
| 접근 | 집계 API만. 카드별 행 목록·`card_key` 조회는 노출하지 않는다 | 행 단위 접근을 막는다 |
| 꺼짐 | Class B다. `AFDESK_B_OFF`가 켜지면 기록하지 않는다(`oncall_repro_switch.rs:1`의 환경 변수 선례, `evidence-decision-cards.md` §1.3) | 영구 코어(Class A)가 아니다(`ADR-0002` §2.3) |

### 5.5 읽기와 집계

- `GET /api/decision-metrics/summary?since=<ms>&surface=<종류>`(`features/read_api/decision_metrics.rs` 신설, 형태는 `usage.rs:148-154`를 따른다). 응답: 카드 수, `claims_total`·`claims_grounded`, 코드별 합계, 종류별 합계, 카드당 평균 `[미확인]` 수, 선택 수, 추천 일치율(`selected_is_recommended = 1` / 추천이 있는 선택). `command_output` 비율은 `kinds_json`의 `command_output`을 종류별 합계로 나눈 값이며 응답이 둘 다 돌려준다.
- CLI 아닌 이유: `af-desk-tools`는 `af-desk-db`를 의존하지 않아(관측 19) DB를 직접 열려면 `Cargo.toml` 변경이 필요하다. 이 슬라이스는 매니페스트를 바꾸지 않는다.
- 클라이언트 화면은 이번에 없다. 소유자가 서버 API로 조회한다. 읽기 전용 API라 `snapshot.capabilities` 가림 대상인지는 `[미확인]`이다(`docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`는 클라이언트 표시를 가리는 규칙이므로 화면이 없는 이번 변경에는 해당하지 않을 것으로 본다 `[판단]`, 구현 시 확인).

### 5.6 영향 범위·계약 변경

- `af-desk-db`: 마이그레이션, 신규 `decision_metrics.rs`(기록·선택 갱신·집계), `write_sessions.rs`·`bot_genui.rs`의 선택 훅.
- `af-desk-server`: 정규화 요약 확장, 세 호출 지점의 생성 기록, 룸 확정 훅, 읽기 API.
- `CONTRACTS.md` §26.8에 한 항을 더한다(지표 저장은 Class B, 개수·코드만, 첫 선택만 집계). 이 문서 승인 뒤 후속 커밋.

## 6. 부정형 지침을 대안 지시로 바꾸기 (#618 4번)

### 6.1 바꿀 문장

| 위치 | 현재 | 바꿀 문장(영어 프롬프트 유지, 모델이 따를 행동을 지시) |
|---|---|---|
| `decision_evidence.rs:33` (`DECISION_EVIDENCE_GUIDANCE`) | `Do not infer.` | `Write only claims you can attach evidence to; list everything else under card-level \`unverified\`.` |
| 〃 | `Never write \`origin\`, \`code\`, or \`triangulation\`.` | `Leave \`origin\`, \`code\`, and \`triangulation\` to the host; it fills them in after your card is stored.` |
| `:35` (`DECISION_EVIDENCE_PROSE_GUIDANCE`) | `Do not infer.` | `Write only claims you can attach evidence to, and put the rest under the [미확인] heading.` |
| `:39` (`ROOM_TAG_PROPOSAL_EVIDENCE_GUIDANCE`) | `Do not infer: a claim without evidence is moved to [미확인] by the host.` | `Attach evidence to each claim; the host moves a claim without evidence to [미확인].` |

- 같은 문장의 앞뒤(근거 종류 나열, `unverified` 안내)는 그대로 둔다. `conversation_ref`를 근거 종류에 추가하는 문구는 이 단계에서 같이 넣는다(§6.3).
- 세 상수를 참조하는 시험은 상수 값을 사용하므로(`agy_routing.rs:2548`, `room_runner.rs:5639`) 문구 변경으로 깨지지 않는다. 문구 문자열 자체를 고정한 시험이 있는지 `[미확인]`이다(`server-rs/crates/af-desk-server/tests` 직접 검색에서 `Do not infer`·`Never write` 일치 0건, 구현 시 소스 시험도 재검색한다).

### 6.2 결정과 대안

| | G-a: `r01`~`r03` 통과 뒤에만 변경 (**채택**, 이슈 조건) | G-b: 지표 기준선까지 확보한 뒤 변경 | G-c: 회귀 세트 없이 즉시 변경 |
|---|---|---|---|
| 영향 범위 | 상수 세 개 | 같음 | 같음 |
| 장점 | 이슈 조건 그대로. 호스트가 강제하는 규칙(허용 키·강등·마스킹·저장)이 문구 변경 뒤에도 같은 결과를 냄을 증명한다 | 문구 변경이 모델 행동에 준 영향을 비교할 수 있다 | 빠르다 |
| 단점 | 모델 행동 변화는 못 잡는다(가짜 프로바이더) | 현재 결정 카드 기록 0건(관측 23)이라 기준선이 쌓이기까지 시간이 걸린다 | 고쳐진 규칙이 다른 곳을 깨뜨리는 것을 막지 못한다(#618 4번의 동기) |
| 트레이드오프 | 호스트 측 회귀 보호는 얻고 모델 행동 측정은 지표로 넘긴다 | | |

**소유자가 G-a를 확정했다(2026-12-09, §9 결정 3).** 지표 기준선을 기다리지 않고 `r01`~`r03` 통과 뒤 바로 바꾼다. `dc4-guidance` PR에는 변경 전 결정 카드 기록이 0건이라 전후 비교가 불가하다는 점을 명시한다.

### 6.3 이 세트가 보호하는 것과 못 하는 것

- 보호한다: 에이전트가 `origin`·`code`·`triangulation`을 직접 쓰면 입력 단계에서 거부·정리된다(`evidence-decision-cards.md` §4.7). 근거 없는 주장이 `[미확인]`으로 옮겨진다. 문구가 바뀌어도 이 호스트 강제가 같은 결과를 내야 한다. 이는 `r01`~`r03`과 기존 호스트 시험의 몫이다.
- 보호하지 못한다: 모델이 새 문구를 따르는지. 가짜 프로바이더는 대본을 그대로 재생한다.
- 안내 문구 전달 확인: 1:1 봇은 `fakeAssert.recording.instructionsContains`/`promptContains`와 `…NotContains`로 새 문구가 전달되고 옛 부정형 문장이 없음을 확인한다(`schema.rs:104-123`, 선례 `j01-bots.journey.json:13`·`:15`). MCP 도구 설명(`agy_routing.rs:378`)은 프롬프트가 아닌 도구 스키마에 실려 녹화에 남지 않으므로 기존 단위 시험(`agy_routing.rs:2548`)이 맡는다. 룸 태그 경로 안내(`room_runner.rs:1341`)가 녹화의 `instructions`와 `prompt` 중 어느 쪽에 실리는지는 `[미확인]`이라 구현 시 실측한다.
- 모델 행동 효과: 변경 뒤 쌓이는 `decision_card_metrics`의 `codes_json`(`no_evidence` 비율)·`kinds_json`으로 본다. 변경 전 기준선은 0건이라(관측 23) 전후 비교는 하지 않는다(G-a 확정).

## 7. 시험 표

| id | 대상 패키지 | 내용 | 기대 |
|---|---|---|---|
| `T-reg-r01` | `dc4-reg-neg` | `r01` R1-01~R1-09 | 선택지가 아닌 답변에 세션 `genuiBlocks` 키 0, 룸 `p4_room_owner_cards` 0행, 봇 `bot_genui_blocks` 0행. 현재 `main`에서 통과 |
| `T-reg-r02` | `dc4-reg-ground` | `r02` R2-01~R2-06 | `file_not_found`·`line_out_of_range`·`no_evidence`가 세 경로에서 같은 결과. 정상 근거는 유지 |
| `T-reg-r03` | `dc4-reg-ref` | `r03` R3-01~R3-10, R3-12 | 정상 인용 유지·`messageId` 채움, 위조·어시스턴트·타 세션·대소문자 차이는 `quote_not_found`, 짧은·비밀 인용은 `invalid_evidence` |
| `T-ref-norm` | `dc4-core-ref` | `design/fixtures/decision-cards/conversation-ref/02-quote-normalization.json` 전 케이스 | 코어 순수 정규화 결과가 픽스처 기대와 같음 |
| `T-ref-corpus` | `dc4-db`·`dc4-core-ref` | 픽스처 `01-quote-verification.json`의 말뭉치를 임시 DB에 심고 세 범위 대조 | 사용자 메시지만 대상. 어시스턴트·타 대화·`linked_*` 있는 봇 메시지·`owner`가 아닌 룸 메시지(`T-ref-room-guest`)는 `quote_not_found` |
| `T-ref-limits` | `dc4-core-ref` | 말뭉치 201번째 메시지·1 MiB 초과 구간의 인용 | `quote_not_found`. 200자 초과·5자 이하 인용은 `invalid_evidence` |
| `T-ref-failclosed` | `dc4-core-ref` | DB 읽기 실패 주입, `conversationId` 없는 봇 GenUI 블록 | 모든 인용 `quote_not_found`(검사 생략으로 통과하지 않음) |
| `T-ref-wiring` | `dc4-core-ref` | 세 호출 지점의 `ground_conversation_refs` 호출 제거(변이) | `T-reg-r03`과 이 통합 시험이 실패 |
| `T-ref-chip-gpui` | `dc4-gpui` | 픽스처 `expected`의 칩 | 라벨 `대화`, 주 줄 `“…”`, 80자 초과 `…` |
| `T-ref-chip-web` | `dc4-web` | 〃 + 형식 규칙 미러(`decision-card.tsx:340-366`) | 〃. 6자 미만·200자 초과 항목 제외 |
| `T-ref-chip-android` | `dc4-android` | 〃 + `DecisionEvidenceKind` 확장(`DecisionCardModels.kt:48-49`) | 〃 |
| `T-ref-chip-ios` | `dc4-ios` | 〃 + `DecisionEvidenceKind` 확장(`DecisionEvidenceModels.swift:5-8`) | 〃 |
| `T-ref-protocol` | `dc4-gpui` | `desk-protocol`의 근거 검증 미러(`decision_evidence.rs:837-981`)에 새 종류 | 코어와 같은 형식 판정(`T-ref-norm` 픽스처 공유) |
| `T-met-record` | `dc4-db` | 생성 기록: 코드·종류 맵의 키가 허용 집합 안, 원문 문자열이 저장 행 어디에도 없음(센티널 문자열 검색 0건) | 통과 |
| `T-met-select` | `dc4-db` | 세션: 옵션 표시 이름과 같은 메시지가 `selected_index`를 채움, 다른 문장은 채우지 않음, 두 번째 선택은 갱신 안 함 | 통과 |
| `T-met-route-room` | `dc4-core-metrics` | 룸 카드 확정이 `selected_index`·`selected_is_recommended`를 채움 | 통과 |
| `T-met-route-bot` | `dc4-core-metrics` | 봇 GenUI 제출이 선택을 채움 | 통과 |
| `T-met-api` | `dc4-core-metrics` | `GET /api/decision-metrics/summary` 집계 값 | 심은 행의 합계와 일치 |
| `T-met-off` | `dc4-core-metrics` | `AFDESK_B_OFF` 켜면 행이 생기지 않음, 끄면 생김 | 둘 다 확인(꺼서 통과하는 시험이 아님) |
| `T-met-journey` | `dc4-reg-metrics` | `r02`·`r03` 뒤에 `GET /api/decision-metrics/summary`로 카드 수와 코드별 합계를 단언 | 심은 시나리오 개수와 일치 |
| `T-guid-delivery` | `dc4-guidance` | 1:1 봇 녹화의 `instructionsContains` 새 문구, `…NotContains` 옛 문구. MCP·룸 상수 단위 시험 | 통과 |
| `T-guid-regress` | `dc4-guidance` | 문구 변경 뒤 `r01`~`r03` 재실행 | 변경 전과 같은 통과 |
| `T-wire` (ADR-0029) | `dc4-core-ref`·`dc4-core-metrics` | `g1_wiring_gate`, `gen-ts-contracts --check`, `af-feature-map-check`, `bash tools/check-adr-ci.sh` 2·7·9·11단계(명령은 `decision-card-core-grounding-a2ui.md` §6 참조) | 통과 |

각 시험은 구현 패키지가 PR에 명령과 출력을 붙인다(`REVIEW.md` §8). 시험 이름과 정확한 `cargo test` 필터는 구현 시 정한다 `[미확인]`.

## 8. 패키지와 병렬 가능성

| id | 범위(파일) | 선행(병합 순서) | 만드는 것 |
|---|---|---|---|
| `dc4-spec` | `design/SPEC/notes/decision-card-dc4-*.md`(이 문서), 병합 승인 뒤 `design/SPEC/CONTRACTS.md` §26.8·변경 기록, `design/fixtures/decision-cards/conversation-ref/*.json` | 없음 | 설계·계약·픽스처 |
| `dc4-reg-neg` | `tests/journeys/regression/r01-decision-card-negatives.journey.json` | 없음 | `T-reg-r01` |
| `dc4-db` | `server-rs/crates/af-desk-db/**`(신규 마이그레이션, `conversation_quotes.rs`, `decision_metrics.rs`, `lib.rs`, `write_sessions.rs`·`bot_genui.rs` 선택 훅) | `dc4-spec`(시그니처) | `T-ref-corpus`(DB 쪽), `T-met-record`, `T-met-select` |
| `dc4-core-ref` | `server-rs/crates/af-desk-server/src/{decision_evidence.rs, conversation_grounding.rs(신규)}`과 `dc3` 세 호출 지점(`session_runner.rs`·`routes_batch3/bot_genui_skills.rs`·`room_runner.rs`) | `dc3-core`, `dc4-db`(읽기 함수 시그니처) | `T-ref-norm`·`T-ref-limits`·`T-ref-failclosed`·`T-ref-wiring` |
| `dc4-core-metrics` | `server-rs/crates/af-desk-server/src/{decision_metrics.rs(신규), features/read_api/decision_metrics.rs(신규)}`, `routes_batch3/bots_platform.rs`(룸 확정 훅) | `dc4-core-ref`(요약·호출 지점이 같은 파일), `dc4-db` | `T-met-route-*`·`T-met-api`·`T-met-off` |
| `dc4-reg-ground` | `tests/journeys/regression/r02-decision-card-grounding.journey.json` | `dc3-core` | `T-reg-r02` |
| `dc4-reg-ref` | `tests/journeys/regression/r03-decision-card-conversation-ref.journey.json` | `dc4-core-ref` | `T-reg-r03` |
| `dc4-reg-metrics` | `r02`·`r03`에 지표 단언 단계 추가(해당 두 파일) | `dc4-core-metrics`, `dc4-reg-ground`, `dc4-reg-ref` | `T-met-journey` |
| `dc4-gpui` | `experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs`, `experiments/desk-gpui/crates/desk-protocol/src/decision_evidence.rs`와 그 시험 | `dc4-spec`(픽스처로 병렬), `dc3-gpui`(같은 근거 칩·코드 표시 파일을 `dc3`도 바꾸면 순서 확인 `[미확인]`) | `T-ref-chip-gpui`, `T-ref-protocol` |
| `dc4-web` | `app/apps/web/src/components/ui/decision-card.tsx`와 `app/apps/web/test/decision-card.test.tsx` | 〃 | `T-ref-chip-web` |
| `dc4-android` | `mobile/android/core/model/.../DecisionCardModels.kt`, 매퍼·시험 | 〃 | `T-ref-chip-android` |
| `dc4-ios` | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDomain/Models/DecisionEvidenceModels.swift`와 시험 | 〃 | `T-ref-chip-ios` |
| `dc4-guidance` | `server-rs/crates/af-desk-server/src/decision_evidence.rs`(상수 3개 문장) | `dc4-core-ref`(같은 파일), `dc4-reg-neg`·`dc4-reg-ground`·`dc4-reg-ref` 통과 | `T-guid-*` |

병렬 가능 묶음(서로 다른 파일 집합이라 동시에 작업할 수 있다):

1. `dc4-spec` / `dc4-reg-neg` / `dc4-gpui` / `dc4-web` / `dc4-android` / `dc4-ios` — 파일 겹침 없음. 클라이언트 4개는 `dc4-spec`의 픽스처를 입력으로 병렬 진행한다.
2. `dc4-db` — `af-desk-db` 전용. 위 묶음과 겹침 없음. 시그니처는 이 문서 §4.3·§5에 있다.
3. 겹침이 있어 순서를 지키는 것: `dc4-core-ref` → `dc4-core-metrics` → `dc4-guidance`. 세 패키지가 `decision_evidence.rs`와 세 호출 지점(`dc3`이 만든 것)을 공유한다. `dc4-core-ref`는 `dc4-db`와 파일은 안 겹치지만 `af-desk-db` 함수를 호출하므로 컴파일 순서상 `dc4-db`가 먼저 병합돼야 한다(파일 겹침이 없다는 것과 병합 순서는 별개다).
4. 여정 파일 3개(`r01`·`r02`·`r03`)는 서로 다른 파일이라 동시에 작성할 수 있다. 통과 시점만 각 선행에 묶인다.

`dc3`은 main에 병합됐다(`7ce12ef4c`, #622–#626). `dc3-gpui`가 `evidence_decision_card.rs`를 바꿨으므로 `dc4-*` 클라이언트 패키지는 최신 main을 기준으로 착수한다. 순서 충돌은 없다.

## 9. 소유자 결정 (2026-12-09 확정)

| # | 결정 | 확정 | 영향 |
|---|---|---|---|
| 1 | `conversation_ref` 입력에서 `messageId`를 선택으로 두고 호스트가 채운다(§4.2 D2). #618 본문은 필수 표현 | D2 (명시 id는 그 메시지만 대조, 위조 구제 금지) | 프롬프트 형식 변경 패키지 없음 |
| 2 | 고정 안내 문구를 "호스트는 형식만 확인"에서 "호스트는 형식과 원본 존재만 확인"으로 바꾼다(§4.5) | 변경: "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인" | 네 클라이언트 상수와 그 상수를 고정한 시험 5곳(관측 17), `dc4-*` 클라이언트 칩 PR에서 반영 |
| 3 | 부정형 지침 변경 전에 지표 기준선을 요구할지, 요구한다면 최소 카드 수·기간(§6.2) | G-a: 기준선 대기 없음, `r01`~`r03` 통과 뒤 즉시 | `dc4-guidance` PR에 기존 카드 0건 명시 |

## 10. `[미확인]` 모음

- 룸 `POST …/messages` 응답에서 사용자 메시지 id를 얻는 경로(§3.4 R3-10). 대안으로 `GET /api/bots/rooms/<룸>`의 메시지 목록을 쓴다.
- 룸에 `origin_class`가 `owner`가 아닌 메시지를 넣는 여정 경로(R3-11). DB 시험으로 대신한다.
- 세션 응답 `items`의 인덱스 고정(R1-05의 `/items/N`). 구현 시 실측으로 정한다.
- `../outside.rs` 경로가 `invalid_evidence`로 걸리는지 `file_not_found`로 걸리는지(R2-04, `validate_file_line_path` 단계).
- 한글 입력의 유니코드 정규화 형태가 4개 클라이언트에서 같은지(§4.3).
- 카드 내용이 모바일 푸시 본문에 실리는지(§4.6).
- 봇 GenUI 제출 값 JSON의 선택 id 키 이름(§5.3).
- 세션 선택 추정 쿼리의 실제 계획·비용(§5.3).
- 룸 태그 경로 안내가 녹화의 `instructions`/`prompt` 중 어디에 실리는지(§6.3).
- `Do not infer`·`Never write` 문자열을 고정한 소스 시험의 유무(§6.1; `tests` 디렉터리 직접 검색은 0건).
- Android의 모르는 근거 종류 표시(§4.5).
- `dc3` 클라이언트 패키지가 근거 칩 파일을 바꾸는지(§8).
- 읽기 API의 `snapshot.capabilities` 대상 여부(§5.5).

## 11. Unship (`ADR-0002` §2.3)

- `conversation_ref`·`ground_conversation_refs`는 Class B다. 3개월 실측에서 `quote_not_found`와 `conversation_ref` 근거가 결정 카드 근거의 1% 미만이면 `ground_conversation_refs` 호출 3곳과 허용 키를 지우고 클라이언트 칩 분기를 제거한다. 코어 정규화·강등 규칙은 영구 코어(Class A)로 남는다.
- `decision_card_metrics`는 Class B다. 도구 출력 저장안(보류)에 대한 판단이 끝나면 테이블·API·기록 훅을 모두 지운다. 판단 전에도 `AFDESK_B_OFF`로 끌 수 있다.
- 회귀 세트 `tests/journeys/regression/r0*`는 지우지 않는다. 호스트 강제 규칙이 남는 한 필요하다.
