# ADR-0036: 봇 대화방의 통신·전달·완료 경계 — 라우팅은 MCP, 전달은 다음 턴, 발신 역할은 인증 주체로

- **상태**: 채택 (Accepted). 2026-12-17 소유자가 권장안 M1 + F → B를 채택했다.
- **날짜**: 2026-12-17
- **기준 커밋**: `origin/main@f758c425b`. 이슈 #1386의 조사 기준은 `e0742af6f`였고, 이 문서의 `파일:줄`은 새 기준에서 다시 확인했다.
- **적용 범위**: `server-rs`(`af-desk-db` 방·큐, `af-desk-server` 방 실행기·라우팅·인증), Web·GPUI·Android·iOS의 방 전송. 이 ADR은 설계 제안이며 코드·계약·모델을 고치지 않는다.
- **관련 ADR**: [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0011`](0011-agy-routing-through-per-turn-desk-mcp-tools.md), [`ADR-0025`](0025-room-reply-target-and-af-delegation.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md)
- **입력**: 이슈 #1386 본문(외부 오픈소스 6종 비교, 후보 A–F)과 같은 이슈의 교차 검토 댓글 두 건(2026-12-15). 외부 제품 이름과 저장소 경로는 이슈에만 둔다. 이 문서는 ADR-0008의 경쟁 제품명 금지에 따라 외부 사례를 `X1`–`X6`으로 부른다. 대응표는 이슈 #1386 §3 표의 열 순서와 같다.

**결정 한 줄:** 방의 통신을 세 방향으로 나누고 각각 하나의 경로만 둔다. 에이전트 → 서버(인계·완료·소유자 질문)는 지금처럼 Desk MCP 도구 `room_route`로 받는다. 서버 → 실행 중 에이전트는 MCP로 보내지 않고 지금처럼 다음 턴 프롬프트로 전달한다(`steer: false` 유지). 다음 계약 변경은 **F(발신 역할을 요청 본문이 아니라 인증 주체로 서버가 정함)를 첫 `design-change`로**, 이어서 B(접수·실행·답장 증거 분리)를 올린다. A·C·D·E는 보류한다.

---

## 1. 현재 main에서 확인한 사실

| 사실 | 근거 |
|---|---|
| 연쇄당 홉 상한 6, 봇당 방문 2회 | `server-rs/crates/af-desk-db/src/rooms.rs:22`, `server-rs/crates/af-desk-db/src/rooms.rs:25` |
| pipeline 인계는 상한 외에도 같은 방향 간선(`duplicate_edge`), 방문 초과, 같은 요약(`duplicate_brief`)을 거절한다 | `server-rs/crates/af-desk-db/src/rooms.rs:1621-1681` |
| 방 전송 멱등 키 `RoomSendKey` | `server-rs/crates/af-desk-db/src/rooms.rs:357`, `server-rs/crates/af-desk-db/src/rooms.rs:390` |
| 발신 역할·봇 ID·오염 표시는 저장 계층이 받은 `origin_class`에서 만든다 | `server-rs/crates/af-desk-db/src/rooms.rs:585-634` |
| 자동 실행 분기 `is_owner_room_message`는 본문의 `senderBotId`·`botId`·`authorBotId`·`originClass`·`handoff`·`autoRun`만 본다 | `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:1855-1873` |
| 세 프로바이더 모두 방 라우팅은 `BotRouting::DeskMcpTools` | `server-rs/crates/af-desk-server/src/providers/claude.rs:957`, `server-rs/crates/af-desk-server/src/providers/codex.rs:244`, `server-rs/crates/af-desk-server/src/providers/agy.rs:130` |
| 1:1 봇 라우팅은 claude·codex가 응답 태그, agy가 MCP | `server-rs/crates/af-desk-server/src/providers/claude.rs:958`, `server-rs/crates/af-desk-server/src/providers/codex.rs:245`, `server-rs/crates/af-desk-server/src/providers/agy.rs:131` |
| MCP 서버 이름 `afdesk`, 도구 `room_route` | `server-rs/crates/af-desk-server/src/agy_routing.rs:36`, `server-rs/crates/af-desk-server/src/agy_routing.rs:38` |
| 모드별 정책: 전체 답변·단일 지정·standup은 `room_route`를 주지 않는다. coordinator는 인계·소유자 질문, pipeline은 완료·요약까지 허용 | `server-rs/crates/af-desk-server/src/room_runner.rs:277-350` |
| 인계 후보에서 자기 자신을 뺀다 | `server-rs/crates/af-desk-server/src/room_runner.rs:363-368` |
| 끼어들기(`Steer`)는 다음 봇 턴 프롬프트의 "Latest owner steering note"로만 들어간다 | `server-rs/crates/af-desk-server/src/room_runner.rs:4485` |
| 모델 탐색이 알리는 프로바이더 기능은 `steer: false` | `server-rs/crates/af-desk-server/src/model_discovery.rs:842` |
| DB는 `room.completed`를 내고, 실시간 허브는 `room.completed`와 `room.chain_completed`를 모두 종료로 본다 | `server-rs/crates/af-desk-db/src/rooms.rs:1043-1053`, `server-rs/crates/af-desk-server/src/features/realtime/ws_hub.rs:95-96` |
| 계약: 방에서 세 프로바이더는 `propose_next_actions`와 `room_route`를 쓰고, 본문 XML은 카드나 라우팅을 만들지 않는다 | `design/SPEC/CONTRACTS.md:1535` |
| 계약: 코딩 완료는 `run.done`, 비코딩 산출물은 `deliverable.sealed`, 둘은 서로 투영하지 않는다 | `design/SPEC/CONTRACTS.md:1385-1394` |
| 계약: 방 전송은 `reserved`·`accepted`·`unknown`을 분리하고, `accepted`는 접수일 뿐 실행 완료가 아니다 | `design/SPEC/CONTRACTS.md:2157-2170` |
| 설계 변경 순서: 모델 → 반례 0 → SPEC | `design/SPEC/IMPLEMENTER-GUIDE.md:159-175` |

교차 검토가 정정한 점을 그대로 받는다.

- 본문 기반 판정은 **자동 실행 시작 분기**에 한한다. 실행 권한과 카드 확정의 소유자 판정은 다른 코드다. 본문 값만으로 권한 상승이 일어난다는 증거는 없다.
- `room_route` 호출 기록은 메모리 안의 라우팅 결정이다. 전달이나 완료의 증거가 아니다.

## 2. 외부 6종에서 얻은 것 (요약)

상세 표와 외부 `파일:줄`은 이슈 #1386 §3과 교차 검토 댓글에 있다. 이 문서는 결론만 옮긴다.

| 축 | 관찰 | 우리에게 주는 의미 |
|---|---|---|
| 에이전트 → 시스템 | 6종 중 5종이 도구(MCP 또는 같은 모양)로 받는다. 1종은 CLI 명령이다 | 현행 `room_route`(MCP)와 같은 방향이다 |
| 시스템 → 실행 중 에이전트 | 실행 중 전달을 하는 사례는 모두 프로바이더 고유 입력 경로를 쓴다. 한 사례는 설계 문서에 MCP 알림을 전달 경로로 쓰지 않는다고 적었다 | 실행 중 전달을 하려면 MCP가 아니라 `providers/*` 실행기에 프로바이더별 경로가 필요하다 |
| 루프 방지 | 자기 전송 금지·깊이 상한·발신자 쌍별 속도 제한이 있다. 되돌려 넘기기 금지를 프롬프트에만 둔 사례도 있다 | 우리 상한(홉·방문·간선·요약)은 이미 코드에 있다 |
| 완료 판정 | 자기 보고, LLM 검사, 턴 종료, 대기 0, 고정 수락 조건 등 제각각이다. 큐 수락을 읽음 증거로 보지 않는 사례가 있다 | 접수·실행·답장·완료를 다른 신호로 나눠야 한다 |
| 권한 | 기본 전체 권한인 사례가 여럿이다. 에이전트가 권한을 승인하지 못하게 막은 사례가 있다 | 기본 전체 권한은 가져오지 않는다 |

가져오지 않을 것: 전체 권한·자동 승인 기본값, LLM 판정이나 자기 보고를 완료로 인정, 자동 학습 메모리, 터미널 입력 주입, 비상업 라이선스 코드.

## 3. 선택지

방향 결정(§3.1)과 순서 결정(§3.2)을 나눠 본다.

### 3.1 방향: MCP를 어디까지 쓰는가

| 안 | 내용 | 장점 | 단점·위험 | 영향 범위 |
|---|---|---|---|---|
| **M1 (권장)** | 에이전트 → 서버만 MCP. 서버 → 실행 중 에이전트는 다음 턴 프롬프트 유지 | 지금 코드·계약(`CONTRACTS.md:1535`)과 같다. 변경 0 | 끼어들기가 실행 중인 턴에 바로 닿지 않는다. 턴마다 MCP listener를 여는 비용, 모델이 도구를 부르지 않을 가능성은 남는다 | 없음 |
| M2 | M1 + 실행 중 전달(후보 C)을 프로바이더별로 추가 | 끼어들기가 바로 반영된다 | 프로바이더마다 경로가 다르고 CLI 버전에 의존한다. 도구 실행 중 거절, 접수 불명, 다음 턴 전달과의 중복 처리가 새로 필요하다 | `providers/*`, `agy_acp.rs`, `room_runner.rs`, 활성 핸들, `§28` 기능 표지, 네 앱 |
| M3 | 1:1 봇 라우팅도 MCP로 통일 | 경로가 하나로 준다 | 1:1 회귀 위험, 시험 재작성. 방 동작과 무관 | `providers/claude.rs`, `providers/codex.rs`, 1:1 실행기 |

### 3.2 순서: 다음 계약 변경을 어느 후보부터 하는가

| 후보 | 얻는 것 | 먼저 정할 점·위험 | 영향 범위 | 판정 |
|---|---|---|---|---|
| **F** 발신 역할을 인증 주체로 서버가 정함 | 본문 값으로 소유자 자동 실행을 여는 길을 닫는다 | 메시지 표시·자동 실행·승인 권한을 분리해서 정해야 한다. 구 클라이언트가 `originClass`를 보내는 경우의 호환 | `auth.rs`, `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:1855-1873`, `server-rs/crates/af-desk-db/src/rooms.rs:585-634`, 큐 재검증, 네 앱 | **1순위** |
| **B** 접수·실행·인계·답장 증거 분리 | 원문 ID × 수신자 ID로 답장을 묶는다. 부분 답장·역순 답장을 구분한다 | `§39`의 `reserved`·`accepted`·`unknown`과 재시도 규칙을 깨지 않아야 한다 | `rooms.rs`, `room_summary.rs`, 실행기, 실시간 허브, 네 앱, 여정 종료 판정 | **2순위** |
| A 인계 수락 조건을 실행 전에 고정하고 서버가 판정 | 자기 보고를 완료에서 뺀다 | `run.done`·`deliverable.sealed`·`room.completed`가 이미 다른 진실이다. 일반 대화까지 수락 조건을 강제하지 않을 규칙이 필요하다 | DB·MCP·실행기·판정기·표시, `§9`·`§20`·`§26`, ADR-0025 | 보류(별도 설계) |
| C 실행 중 전달 | M2와 같다 | B의 증거 기준이 먼저다 | M2와 같다 | 보류 |
| D 봇 메시지를 소유자 턴 뒤로 미룸 | 소유자 우선 명문화 | 외부 사례 하나가 반대 방향(봇을 실행 중 합류)이다. 대기 대상과 해제 시점이 정의되지 않았다 | 큐·DB·실행기 | 보류 |
| E 직전 인계자에게 되돌려 넘기기 차단 | 핑퐁을 코드로 막는다 | 같은 간선·방문·요약 거절이 이미 있다(`server-rs/crates/af-desk-db/src/rooms.rs:1621-1681`). 정당한 되묻기와 재위임을 구별하기 전에는 막지 않는다 | `room_runner.rs:363-368`, `rooms.rs` | 보류 |

## 4. 권장안과 근거

**M1 + F → B.**

1. **M1을 고르는 이유.** 세 프로바이더가 이미 같은 MCP 경로를 쓴다(§1). 외부 6종 중 5종도 같은 방향이다. 실행 중 전달은 MCP로 풀 수 없고(§2), 프로바이더 기능 표지도 `steer: false`다(`model_discovery.rs:842`). 지금 바꿀 것이 없다.
2. **F를 먼저 하는 이유.** 자동 실행 분기가 본문 값만 본다(`server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:1855-1873`). 교차 검토의 격리 실험에서 큐를 거친 글의 원 발신자가 `owner/owner`로 바뀌었다(이슈 #1386 F·B 심층 검증 §1, §5). 보안 성격이고, B의 "누가 보낸 답장인가"도 F에 기댄다.
3. **B가 두 번째인 이유.** 같은 실험에서 원문 ID가 두 답장 모두에서 사라졌고, 한 명만 답한 상태와 완료를 가르는 신호가 없었다(같은 댓글 §1, §5). C·A는 이 증거 위에서만 판정할 수 있다.
4. **E를 내리는 이유.** 이슈 본문은 E를 작은 변경으로 2순위에 두었다. 그러나 pipeline에는 같은 간선·요약 거절이 이미 있고, `A→B→A`의 첫 반환은 정상 답신일 수 있다. 차단 근거가 부족하다.

반대 근거:

- 실사용 장애나 권한 상승이 관측된 것은 아니다. F·B는 "외부 참여나 다중 주체로 넓힐 때 필요한 조건"의 반례다.
- M1은 소유자의 끼어들기가 실행 중인 턴에 늦게 닿는 체감 문제를 남긴다. 이 지연을 측정한 값은 없다.

## 5. 진행 방법 (권장안 승인 시)

1. F를 `design-change` 이슈로 연다(`IMPLEMENTER-GUIDE.md:159-175` 2단계). 코드 0줄 PR에서 모델 → 반례 0 → `CONTRACTS.md`(§26, §39) 개정 순서를 따른다.
2. 그 뒤 F의 red → green PR. 서버 변경은 전체 시험과 병렬 리뷰를 거친다.
3. B도 같은 순서로 별도 이슈·PR을 둔다.
4. 하위 이슈 1개 = PR 1개다.

## 6. 확인하지 않은 것

- [미확인] 인증 주체(페어링 토큰 scope)와 `originClass`를 묶는 검사가 전송 경로 어디에도 없는지. 이 문서는 자동 실행 분기만 확인했다.
- [미확인] 프로바이더별 도구 호출 누락률, 끼어들기 지연, MCP listener 비용의 측정값.
- [미확인] 외부 6종의 실제 동작. 이슈 조사는 얕은 클론을 읽기만 했다. 한 사례는 문서만 읽어 코드 강제 여부를 모른다.
- [미확인] MCP 명세의 역방향 통신이 활성 턴 입력을 보장하지 않는다는 판단. 교차 검토 댓글의 명세 인용을 옮겼고, 이 문서에서 명세를 다시 열지 않았다.
- [미확인] 교차 검토의 격리 실험(합성 SQLite·추출 함수) 결과를 이 기준 커밋에서 재현하지 않았다.

## 7. 소유자 결정 (2026-12-17)

- 권장안 **M1 + F → B**를 채택했다. A·C·D·E는 보류한다.
- F는 첫 `design-change` 이슈 #1743으로 연다.
- B는 `design-change` 이슈 #1744로 열고, #1743이 끝난 뒤 시작한다.
- 두 이슈 모두 `IMPLEMENTER-GUIDE.md` §8 순서(모델 → `CONTRACTS.md` → 코드)를 따른다.
