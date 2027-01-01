---
status: accepted
date: 2026-12-01
scope: agentflow-desk (server-rs/crates/af-desk-server)
issue: chonamdoo/agentflow-desk#179
---

# ADR-0011: agy 봇의 위임·룸 전달은 턴마다 여는 Desk MCP 도구로만 받는다

> 상태를 `proposed`에서 `accepted`로 바꿨다(2026-12-05). 구현이 병합됐다: #184(`ef0ccfeee`). agy 프로바이더가 `BotRouting::DeskMcpTools`를 선언하고(`server-rs/crates/af-desk-server/src/providers/agy.rs:100`), 봇·룸 실행이 이 값으로 Desk MCP 도구 경로를 고른다(`bot_chat_runner.rs:2892`, `room_runner.rs:1926`). 이슈 #179는 닫혔다.

**결정 한 줄:** agy(Antigravity CLI)가 실행하는 봇 패스에서는 Desk가 응답 텍스트의 `<subagent_plan>`·`<handoff>`·`<room_control>`·`<handoff_summary>` 태그로 위임이나 전달을 정하지 않는다. 위임이나 명시적 룸 전달이 가능한 패스(2.1)에서만 Desk가 `127.0.0.1`에 MCP 서버 `afdesk`를 열어 ACP `session/new`의 `mcpServers`로 넘긴다. agy가 `delegate_subagents`를 호출해야 하위 에이전트에 위임하고, `room_route`를 호출해야 지정 봇 전달·조기 종료·사용자 확인 대기가 일어난다. 파이프라인·스탠드업 룸이 정해진 순서대로 다음 봇으로 가는 동작은 그대로다. claude·codex 등 다른 프로바이더는 기존 태그 규약을 그대로 쓴다. 하위 에이전트 위임(P1), 룸 조정자·파이프라인 전달(P2), 딥 드릴(P3)은 지금처럼 동작한다.

## 1. 맥락

| 사실 | 근거 |
| --- | --- |
| 현재 Antigravity 추가 약관 §6은 세 가지를 금지한다. (a) Antigravity가 준 이용권·자격 증명(OAuth 토큰 등)을 공식 런타임 밖 서드파티 소프트웨어에서 직접 쓰는 것, (b) 런타임을 고치거나 우회하는 것, 또는 하네스를 외부 에이전트 루프·추론 백엔드의 단순 모델 프록시로 쓰는 것, (c) 개인 이용권을 여러 사용자가 나눠 쓰거나 되파는 것이다. 수정하지 않은 하네스를 지원 인터페이스로 돌리는 것은 허용한다. 예시는 ACP로 서드파티 UI를 씌우는 것, 다른 하네스가 도구·하위 에이전트로 부르는 것, 헤드리스 CLI, 사용자 정의 에이전트·MCP 서버·스킬·규칙·훅·플러그인·지원되는 프롬프트 확장이다. 위반하면 Antigravity 접근이 정지될 수 있고 재활성화 이의 절차가 있으며, Google 계정 전체에는 영향이 없다. | `antigravity.google/terms` §6(2026-12-01 확인), #179 |
| 2026-11-26 판 §6은 Google이 제공하지 않은 제품과 함께 쓰는 것과 서드파티 소프트웨어로 접근하는 것 자체를 위반으로 봤다. 정지 범위도 Antigravity·Gemini CLI 계정이었다. 현재 판은 이를 위의 (a)~(c) 금지와 허용 목록으로 바꿨다. | Wayback `20261126133621` 스냅숏 |
| Google 포럼의 Rebbanpalli Naveen(공식 직원 여부 확인 안 함)은 oauth-personal 로그인은 얇은 대화형 클라이언트에만 괜찮고, 시스템 프롬프트·도구·대화 기록 주입이나 자동 루프는 허용하지 않는다고 답했다. | 포럼 글 197131·200921·202556·202970 |
| 다른 도구의 사용 사례는 안전 근거가 되지 않는다. t3code는 정지 사례가 있고(#40713은 프록시 사용이 섞임, #41536은 프록시 없이 첫 프롬프트에서 정지·원인 미상), Orca는 정지 사례가 있으며 `zed` clientInfo를 사칭한다. openbot은 API 키를 쓰고, omp는 Antigravity 연동을 뺐다(#19343). | 각 저장소 이슈 |
| 지금까지 Desk는 agy 응답 텍스트에서 태그를 찾아 하위 에이전트를 띄우고 룸의 다음 봇을 정했다. 응답 문자열을 해석해 자동 실행을 이어 가는 구조다. | `bot_chat_runner.rs` `parse_subagent_plan`, `room_runner.rs` `parse_room_response` |
| agy 1.5.20의 ACP `initialize`는 `agentCapabilities.mcpCapabilities.http=true`를 알린다. agy의 MCP 도구 호출 제한 시간은 기본 180초다. | 실측, agy 문서 `/docs/mcp` |
| t3code는 같은 구조를 쓴다. HTTP MCP 서버를 `mcpServers`로 넘기고, 위임 도구는 바로 반환한 뒤 하네스가 작업을 이어 간다. | t3code `AcpSessionRuntime.ts:2378-2395` |
| agy는 MCP 도구 호출의 `tool_call`과 권한 요청 `toolCall`에 `_meta.is_mcp_tool_call: true`와 `_meta.mcp.{server, tool}`을 붙인다. hermes-antigravity-acp는 agy 1.5.2 실측 canary에서 이 값만으로 권한을 판정하고 제목은 보지 않는다. t3code도 `_meta.is_mcp_tool_call`을 읽는다. `_meta.antigravity.eagerMcpServers`를 주면 agy가 MCP 도구 스키마를 미리 읽어 지연 로딩 단계가 없어진다. | hermes `parked/permission.py`·`parked/session.py`·`docs/design-c-opt-in.md`, t3code `AntigravityProtocol.ts:870`. agy 1.5.20에서는 확인 안 함 |
| agy 1.6.7은 MCP 도구의 `tool_call`과 권한 요청 `toolCall`에 `_meta`를 붙이지 않는다. `name`에 `mcp_<서버>_<도구>`가 오고, 선택지는 `allow_once`와 `reject_once`다. plan 모드에서도 `eagerMcpServers`로 넘긴 도구를 바로 부른다. 승인하면 `toolSummary`를 뺀 인자로 MCP 서버를 부른다. | 로컬 가짜 모델 주소에 붙인 agy 1.6.7 실측(#5105, 2027-01-01) |
| 처음 설계는 권한 요청을 제목·`rawInput`·호출 id로 알아봤다. 리뷰 3라운드 동안 같은 BLOCKING이 모양만 바꿔 다시 나왔다(제목 위조, 부분 업데이트, 권한 요청에서 본 모순을 기억하지 못함). | #179 리뷰 기록 |

## 2. 결정

### 2.1 서버를 여는 조건

agy가 실행하는 패스 가운데 아래 경우에만 서버를 연다. 나머지 agy 패스는 `mcpServers`를 빈 배열로 보낸다.

| 패스 | 도구 |
| --- | --- |
| 하위 에이전트 슬롯이 있는 봇의 single 패스, 딥 드릴 pass2 | `delegate_subagents` |
| 조정자 룸·파이프라인 룸의 봇 턴(사용자가 봇을 직접 멘션한 턴은 제외) | `room_route` |
| 결정 카드 삼각검증(`dc2`) 2차 확인 턴(`agy` 확인자 선택 시) | `submit_triangulation_vote` |

하위 에이전트 종합 패스, 딥 드릴 pass1, 스탠드업 룸, 직접 멘션 턴에는 라우팅 도구를 주지 않는다. 이 패스들이 원래 쓰던 다른 도구 정책은 바꾸지 않는다.

### 2.2 턴 단위 라우팅 MCP 서버

- agy 턴 하나에 서버 하나를 연다(`agy_routing.rs` `RoutingMcpServer`). 턴이 끝나면 서버 값을 버리고, 수신 작업과 연결 작업이 함께 끝난다.
- `127.0.0.1:0`에 바인드하고 `/mcp`의 POST만 받는다.
- 요청 검사:
  - 턴마다 운영체제 난수 API(`getrandom`)로 만든 32바이트 Bearer 토큰을 상수 시간으로 비교한다. 다르면 401이다. 난수를 얻지 못하면 그 턴은 agy를 띄우기 전에 실패한다.
  - `Host` 헤더가 정확히 하나이고 `127.0.0.1:<port>`나 `localhost:<port>`여야 한다. 아니거나 `Origin` 헤더가 있으면 403이다.
  - POST가 아니면 405(`Allow: POST`)다.
  - 선언한 `Content-Length`가 64 KiB를 넘으면 본문을 읽기 전에 413을 돌려준다. 실제 본문이 64 KiB를 넘어도 413이다.
  - `MCP-Protocol-Version` 헤더가 있으면 지원 버전이어야 한다. 아니면 400이다.
- 자원 제한:
  - 동시 연결은 8개까지 받는다.
  - 헤더는 5초, 본문은 5초 안에 다 읽혀야 한다. 본문이 늦으면 408이다.
- JSON-RPC 검사:
  - `jsonrpc`는 `"2.0"`이어야 한다. 요청 `id`는 문자열이나 정수, `params`는 있으면 객체여야 한다.
  - 응답 메시지는 `result`와 `error` 가운데 하나만 있어야 한다. 맞으면 202를 돌려준다.
    - `result`는 객체이고 `id`는 문자열이나 정수여야 한다.
    - `error`에는 정수 `code`와 문자열 `message`가 있어야 한다. `id`는 문자열·정수 외에 `null`이나 생략도 받는다. JSON-RPC 2.0은 요청 id를 읽지 못한 오류에 `null`을, MCP `2025-11-25`는 생략을 쓰기 때문이다.
  - Desk가 요청 id를 읽지 못해 돌려주는 오류는 JSON-RPC 2.0대로 `id: null`을 쓴다.
  - 다른 모양은 400과 `-32600`이다.
- MCP 메서드는 `initialize`, `ping`, `tools/list`, `tools/call`만 받는다.
  - 프로토콜 버전은 `2025-06-18`과 `2025-11-25`를 받는다. 다른 버전을 요청하면 `2025-11-25`로 답한다.
  - 알림에는 202를 돌려준다.
- 결정 기록:
  - 결정 창은 Desk가 `session/prompt` 프레임을 agy 표준 입력에 다 쓴 직후 열린다. 쓰기에 실패하면 열지 않는다. 그 전에도 `initialize`·`ping`·`tools/list`는 답하지만, 인자가 맞는 `tools/call`에는 `isError`로 "턴이 시작되지 않음"을 돌려주고 기록하지 않는다. 인자가 틀린 호출은 창 상태와 상관없이 인자 오류를 돌려준다.
  - 창이 열린 뒤 처음 들어온 유효한 호출 하나만 기록한다. 그다음 호출에는 `isError`로 "이미 기록됨"을 돌려준다.
  - 인자가 틀리면 `isError`로 이유를 돌려주고 기록하지 않는다. agy는 같은 턴에서 고쳐 다시 호출할 수 있다. 프롬프트도 "결정은 한 턴에 하나만 기록된다. 인자 오류면 고쳐 다시 부르고, 성공한 뒤에는 다시 부르지 않는다"고 알린다.
  - Desk는 `session/prompt`의 응답(같은 요청 id)을 알아본 바로 그 자리에서, 결과를 꺼내기 전에 결정 창을 닫고 기록된 결정을 꺼낸다. 사용량 기록과 `stopReason` 검사는 그 뒤에 한다. 창이 닫힌 뒤 들어온 호출은 `isError`로 "턴이 끝남"을 돌려주고 기록하지 않는다. 취소·시간 초과·연결 끊김으로 응답을 읽지 못한 턴은 정리 단계에서 창을 닫는다.
  - 기록된 결정은 턴이 정상 종료됐을 때만 쓴다. 취소·시간 초과·거절이나, `stopReason`이 없거나 ACP가 정한 값(`end_turn`·`max_tokens`·`max_turn_requests`·`refusal`·`cancelled`)이 아니면 결정을 버린다. `stopReason` 문제는 프로토콜 오류로 턴을 실패시킨다.
- 도구는 바로 반환한다. 하위 에이전트 실행과 다음 봇 호출은 agy 턴이 끝난 뒤 Desk가 한다. 그래서 180초 제한에 걸리지 않는다.

### 2.3 도구

| 도구 | 제공 조건 | 인자 | 턴 종료 후 Desk 동작 |
| --- | --- | --- | --- |
| `delegate_subagents` | 2.1 표 | `tasks[{slot, task}]` 1~3개, `slot`은 목록 안의 번호를 JSON 정수 표기로 | 기존 `run_subagent_fanout_and_synthesis` 실행 |
| `room_route`(조정자 모드) | 조정자 룸 | `action`: `handoff`·`ask_owner` | 지정 봇으로 넘기거나 사용자 확인을 기다린다. 호출이 없으면 기존처럼 조정자의 답으로 끝난다. |
| `room_route`(파이프라인 모드) | 파이프라인 룸 | `action`: `handoff`·`complete`·`ask_owner`, 또는 `summary` 하나만 보내는 호출 | 넘기기·조기 종료·사용자 확인 대기. 호출이 없으면 기존처럼 다음 순서 봇으로 간다. |
| `submit_triangulation_vote` | 결정 카드 삼각검증 2차 확인 턴 | `optionId`(카드 옵션 id 중 하나), `reason`(문자열), `evidenceRefs[]`(문자열 배열), `additionalProperties: false` | 제안자 추천과 비교해 `agree`·`split`·`abstain`을 기록한다. 호출이 없거나 인자·턴이 실패하면 `abstain`으로 종결한다. |

`room_route`의 필수 인자는 다음과 같다.

| `action` | 필수 인자 |
| --- | --- |
| `handoff` | `to`(자신을 뺀 참여 봇 id), `brief` |
| `ask_owner` | `reason` |
| `complete` | `summary` |
| 없음(파이프라인만) | `summary`. 다른 인자가 함께 오면 거절한다. `action`을 빠뜨린 넘기기가 요약 호출로 기록되지 않게 하기 위해서다. |

- `room_route`의 모든 인자는 문자열이어야 한다. 명시적 `null`도 거절한다. `action`과 `to`는 앞뒤 공백까지 포함해 허용 목록의 값과 정확히 같아야 한다. `to`는 어떤 `action`과 함께 와도 참여 봇 id 목록 안에 있어야 한다.
- `delegate_subagents`의 `slot`은 `1`처럼 JSON 정수 표기만 받는다. `1.0` 같은 소수 표기는 `isError`로 거절해 같은 턴에서 다시 부르게 한다. serde_json은 소수 표기를 f64로 읽어 `1.0000000000000001`과 `1.0`을 구분하지 못하므로, 소수 표기를 받으면 실제 소수를 반올림해 다른 슬롯을 실행할 수 있다.
- `submit_triangulation_vote`는 평평한 객체(`required: ["optionId", "reason", "evidenceRefs"]`, `additionalProperties: false`)로 정의한다. `optionId`는 카드의 허용 옵션 id와 정확히 같아야 하고 `reason`은 비어 있지 않은 문자열, `evidenceRefs`는 문자열 배열이어야 한다. `agy` 2차 확인 턴은 응답 본문의 태그를 해석하지 않고 이 도구 호출로만 투표를 받는다.
- 도구 스키마는 평평한 객체로 둔다. agy가 Gemini 함수 선언으로 바꿀 때 `oneOf`·조건부 필수를 다루는지 확인하지 않았기 때문이다(확인 안 함). 그래서 조정자 모드는 `required: ["action"]`, 파이프라인 모드는 `minProperties: 1`만 스키마로 표현하고, action별 필수 인자는 인자 설명과 서버 검사로 지킨다. 검사에 걸린 호출은 결정을 쓰지 않으므로 agy가 다시 호출할 수 있다.

룸 결정에는 필수 인자가 있어서 늘 화면에 보일 글이 있다. 룸에서 agy가 본문 없이 도구만 호출하면 `summary` → `brief` → `reason` 순서로 첫 값을 룸 메시지로 쓴다. 본문이 있으면 본문을 쓴다. 봇의 위임 결정이 기록되면 화면 답은 하위 에이전트 종합 패스의 답이고, agy 본문은 쓰지 않는다.

전달 대상은 도구가 검증한 참여 봇 id와 바이트 단위로 같은 값을 먼저 찾는다. 없으면 main과 같은 레거시 검색(참여 순서대로 대소문자를 무시한 id·slug·표시 이름)을 쓴다. 이 검색은 claude·codex의 태그 전달을 위해 남긴다.

### 2.4 권한과 활동 표시

- agy의 `session/request_permission` 가운데 Desk 라우팅 도구 호출로 확인된 요청만 허락한다. 봇이 NoTools 프로필이어도 같다.
- 허락은 `allow_once`로만 한다. `allow_once`가 없으면 `reject_once`를, 그것도 없으면 `cancelled`로 답한다. `allow_always`는 고르지 않는다.
- 확인 기준은 권한 요청 하나만 본다. 앞선 알림을 합치거나 호출 id별 상태를 쌓지 않는다.
  - 프롬프트가 진행 중이고, 요청의 `sessionId`가 이번 턴에서 받은 세션 id와 같아야 한다.
  - 호출 id가 `interaction_`으로 시작하지 않아야 한다.
  - `toolCall._meta.is_mcp_tool_call`이 불리언 `true`이고, `_meta.mcp.server == "afdesk"`, `_meta.mcp.tool == <이번 턴 도구>`여야 한다.
  - 제목·`kind`·`rawInput`은 판정에 쓰지 않는다.
- 나머지 요청은 기존 도구 프로필 정책을 따른다.
- 라우팅이 아닌 Desk MCP 서버(작업 결과 제출, 할 일, 보고 등)는 `_meta`에 `is_mcp_tool_call`과 `mcp`가 모두 없을 때만 `toolCall.name`이 `mcp_<서버>_<허용 도구>`와 정확히 같은지 본다(#5105). `_meta`에 둘 중 하나라도 있으면 위 기준만 쓴다. 같은 턴에 붙은 외부 MCP 서버 이름으로도 그 `name`이 만들어질 수 있으면 승인하지 않는다. 외부 MCP 서버는 `af`, `afdesk`나 `af_`, `af-`, `afdesk_`, `afdesk-`로 시작하는 이름을 쓰지 못하고 앞에 `ext_`가 붙는다. 서버별 도구 프로필 조건과 `allow_once`는 그대로다. 라우팅 도구와 외부 MCP는 아직 `_meta`만 본다.
- 같은 `_meta`를 가진 `tool_call`은 봇 활동 기록(`toolEvents`)에 넣지 않고, 같은 호출 id의 뒤 업데이트도 넣지 않는다.
- 라우팅 서버를 여는 턴은 `session/new`(재개 요청 포함)에 `_meta.antigravity.eagerMcpServers: ["afdesk"]`를 함께 보낸다.

### 2.5 프로바이더별 처리

- 패스마다 실제로 실행하는 CLI를 보고 규약을 고른다. 그래서 패스마다 프로바이더가 달라도 그 패스의 프롬프트와 해석이 맞는다. 자동 장애 조치는 다른 프로바이더로 넘어가지 않는다. 소유자가 `ownerAutoRotate`를 켠 프로바이더에서만 같은 프로바이더의 다른 계정으로 넘어간다(기본 꺼짐, `CONTRACTS.md` §26.7).
- agy의 답 가운데 P1에서 위임하지 않은 직접 답(딥 드릴 pass2 포함)과 P2 룸 답은 해석도 정리도 하지 않고 원문 그대로 표시한다. 앞뒤 공백과 들여쓰기도 그대로 둔다. 옛 태그(`<subagent_plan>`, `<handoff>`, `<room_control>`, `<handoff_summary>`)와 `<rewritten_prompt>` 표식이 들어 있어도 위임·전달하지 않고 글자 그대로 보인다. 룸의 agy 응답은 도구를 받지 않는 턴(스탠드업·직접 멘션)과 룸 딥 드릴 pass2도 같은 규칙을 따른다. P1에서 위임 결정이 기록되면 2.3대로 종합 답을 표시한다.
- 빈 답 판정은 원문이 공백뿐인지로만 한다. 공백 여부는 출력 상한으로 자르기 전, 받은 텍스트 조각마다 본다. agy 출력이 공백뿐이면 출력 잘림 안내를 붙이지 않고 빈 답으로 본다. 원문이 비었고 기록된 결정도 없으면 그 턴은 "모델이 답변을 반환하지 않았습니다." 오류로 실패한다. 하위 에이전트 풀의 "직접 응답" 활동 기록은 이 검사를 통과한 뒤에만 남긴다.
- 종합 패스, 하위 에이전트 응답, 딥 드릴 pass1 표시, claude·codex 패스의 텍스트 처리는 바꾸지 않는다.
- agy가 `initialize`에서 HTTP MCP를 알리지 않으면 라우팅 도구가 필요한 턴은 "agy를 업데이트하세요" 오류로 바로 실패한다. 이는 도구를 받은 agy가 호출하지 않는 경우와 다르다. 그 경우 보일 본문이 있으면 그 답을 쓰고 위임·전달만 일어나지 않는다. 본문도 없으면 위의 빈 답변 오류로 실패한다.
- GPUI는 바꾸지 않는다. 하위 에이전트·장애 조치 이벤트는 기존 표시를 그대로 쓴다.

### 2.6 딥 드릴

- 딥 드릴은 Desk가 정한 두 단계 흐름이다. pass1은 라우팅 도구 없이 실행하고, pass2는 2.1의 조건을 따른다.
- pass1 응답에서 `<rewritten_prompt>`를 꺼내 pass2 프롬프트로 쓰는 처리는 그대로 둔다. 이 태그는 다음 패스를 실행할지 정하지 않는다. pass2는 태그가 있든 없든 실행된다. pass1 원문을 그대로 표시하는 것도 바꾸지 않는다.
- 하위 에이전트 응답의 `<subagent_handback>` 해석도 그대로 둔다. 하위 에이전트는 기존 규칙대로 agy가 아닌 슬롯에서도 실행된다.

## 3. 결과

- agy 응답 문자열이 하위 에이전트 위임이나 룸의 다음 봇을 정하는 경로가 없어진다. 이 결정은 약관이 허용하는 MCP 도구 호출로만 받는다.
- 응답 텍스트 해석이 모두 없어지지는 않는다. 2.6의 `<rewritten_prompt>`·`<subagent_handback>` 처리와 claude·codex 응답의 태그 해석은 남는다.
- 파이프라인·스탠드업 룸은 agy가 도구를 호출하지 않아도 다음 봇으로 넘어간다. 이는 룸 설정이 정한 순서이고, agy 응답으로 정하는 것이 아니다.
- 남는 위험:
  - Desk는 여전히 agy에 역할 프롬프트와 대화 맥락을 넣는다. 현재 약관 §6은 지원되는 프롬프트 확장과 다른 하네스의 하위 에이전트 호출을 명시적으로 허용하지만, 포럼 답변을 엄격하게 읽으면 문제가 될 수 있다(확인 안 함). 정지 위험은 없어지지 않는다. 다만 약관상 정지 대상은 Antigravity 접근이고 이의 절차가 있으며 Google 계정 전체는 아니다.
  - 같은 기기의 다른 프로세스가 포트를 찾아도 토큰 없이는 호출할 수 없다. 토큰은 agy 자식 프로세스의 ACP 표준 입력으로만 넘긴다.
  - 권한 요청을 라우팅 호출로 알아보는 근거는 agy가 붙이는 `_meta.mcp.{server, tool}`이다. 이 값은 모델이 아니라 agy가 실제로 부른 MCP 서버·도구에서 나온다. 사용자가 agy 설정에 같은 이름 `afdesk`의 MCP 서버를 따로 두면 구분할 수 없다(확인 안 함). `allow_once`만 써서 범위를 한 번 호출로 줄인다.
  - agy가 옛 태그를 내면 화면에 태그가 그대로 보인다. 예전 Desk가 태그 규약을 넣었던 agy 세션을 이어 쓸 때 나올 수 있다(추정).
- 실제 agy로 확인하지 않은 것(규칙 10에 따라 사람이 수동으로 확인한다):
  1. plan 모드(`--sandbox`)에서 MCP 도구 호출이 되는가.
  2. agy 1.5.20의 MCP `tool_call`과 권한 요청 `toolCall`에 `_meta.is_mcp_tool_call`·`_meta.mcp.{server, tool}`이 오는가.
  3. `_meta.antigravity.eagerMcpServers`를 주면 도구 스키마 파일 읽기 없이 바로 호출하는가.
  4. agy가 요청하는 MCP 프로토콜 버전이 `2025-06-18`이나 `2025-11-25`인가.
- 실패 방식은 둘로 나뉜다.
  - `_meta`가 맞지 않는 권한 요청은 라우팅 권한 예외를 받지 못하고 봇의 기존 도구 프로필 정책을 따른다. NoTools 봇이면 거절된다.
  - Desk가 결정을 쓰는 근거는 HTTP 도구 호출뿐이다. 유효한 호출이 결정 창 안에 들어오지 않으면 위임·명시적 전달은 일어나지 않는다. 반대로 agy가 권한 요청 없이 도구를 부르면 그 호출은 기록된다. ACP 권한 요청은 선택 사항이라서 Desk는 권한 승인과 HTTP 호출을 묶지 않는다.
  - 원문이 비었고 기록된 유효한 결정도 없을 때만 그 턴은 실패한다. 원문이 비었고 결정이 있으면 룸은 2.3의 대체 표시 글을, 봇 위임은 종합 답을 쓴다. 기능은 줄지만 태그 해석으로 되돌아가지는 않는다.

## 4. 검토한 대안

- **태그 해석 유지:** 지금 구조. 약관 위험을 줄이지 못한다.
- **agy를 주 봇·룸 봇에서 금지:** ADR에 정의된 기능을 agy 봇에서 쓸 수 없게 된다.
- **stdio MCP 서버(af-desk-server 하위 명령):** agy가 Desk 바이너리를 자식 프로세스로 띄워야 하고, 그 프로세스와 Desk 턴 상태를 잇는 별도 IPC가 필요하다.
- **항상 떠 있는 서버 하나:** 턴 사이 상태 분리와 토큰 교체를 따로 관리해야 한다. 턴 단위 서버가 더 단순하다.
- **권한 요청을 제목·`rawInput`·호출 id로 식별:** 처음 구현이다. 리뷰 3라운드 동안 위조·부분 업데이트·상태 누락 반례가 계속 나왔고, 호출별 상태를 쌓느라 메모리 상한 문제도 생겼다. agy가 붙이는 `_meta.mcp`가 더 단순하고 직접적인 근거라서 바꿨다.
- **agy 응답의 옛 태그를 화면용으로 지우기:** 2차 리뷰 사이클 3라운드 동안 코드 펜스·인용문·중첩·잘린 태그가 남기는 Markdown 때문에 "빈 답" 판정과 표시가 계속 틀렸다. 태그를 지우지 않으면 이 판정 자체가 필요 없다. 대가는 옛 태그가 화면에 보이는 것이다.
