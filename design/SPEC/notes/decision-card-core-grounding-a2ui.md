# 결정 카드: 코어 정규화·`file_line` 실재 검증·A2UI 선택 화면 (`dc3`)

- 작성: 2026-12-09. 설계 변경 절차(`IMPLEMENTER-GUIDE.md` §8). 선행 설계: [`evidence-decision-cards.md`](evidence-decision-cards.md)(`dc1`·`dc2`).
- 사람 결정: 3번 안(생성 시 검증) 채택, "코어가 필요하면 코어 포함", 선택 화면은 Desk(GPUI)·웹(모바일 웹 포함)에서 A2UI 익스프레션으로 렌더(2026-12-09 소유자 지시).
- 모델: 중단 절차·관문 상태 기계와 무관한 저장·렌더 경로 변경이라 `design/model/`로 나타낼 수 없다. 재현은 §1의 명령으로 대신한다.

## 0. 요약

1. 코어(`af-desk-server`)가 세션 답변 안의 인라인 결정 블록을 턴 완료 시점에 `AgentInput` 모드로 정규화해 assistant 항목에 저장한다. 지금은 코어를 거치지 않는다.
2. 코어가 세 카드 경로(세션 인라인, 1:1 봇 GenUI, 룸 카드) 모두에서 `file_line` 근거를 실행 루트 기준으로 실재 검증한다. 형식만 보던 것을 "그 파일, 그 줄이 있다"까지 확인한다.
3. 코어가 정규화된 `choice_list` 결정 블록마다 고정 템플릿의 A2UI v1.0 surface를 만든다. GPUI와 웹은 이 surface를 그대로 렌더하고, 선택 확정 버튼과 `[미확인]` 머리말은 A2UI 익스프레션으로 계산한다.
4. 네이티브 Android·iOS는 A2UI 익스프레션 평가기가 없으므로(§1 관측 6) 코어가 정규화한 `block`을 기존 결정 카드 뷰로 렌더한다. 데이터 판정은 코어 한 곳이라 네 화면이 같은 결과를 낸다.

## 1. 관측 (`origin/main` `8d5112d77`)

| # | 사실 | 근거 |
|---|---|---|
| 1 | 로컬 DB에 결정 카드 0건(`p4_room_owner_cards` 0, `bot_genui_blocks` 0, `choice_list`·`"evidence"` 문자열 0) | `~/.agentflow-desk/agentflow.db` 사본에 `sqlite3`·`strings` |
| 2 | 세션 인라인 블록은 코어가 텍스트 그대로 통과시킨다 | `server-rs/crates/af-desk-server/tests/w7c_tier1_e2e.rs:1181-1213` |
| 3 | 정규화 호출은 봇·룸 두 경로뿐이다 | `routes_batch3/bot_genui_skills.rs:123`, `agy_routing.rs:910` |
| 4 | GPUI 인라인 파서는 정규화기를 부르지 않는다. 웹은 세션 인라인 A2UI 파서가 없다 | `desk-gpui/src/genui_view.rs:1298`, `thread_pane.rs:7852`, `app/apps/web/src` 검색 0건 |
| 5 | `file_line` 검사는 경로 문법과 줄 번호 범위뿐이다(IO 없음) | `decision_evidence.rs:478`, `evidence-decision-cards.md` §4.1·§4.4 |
| 6 | A2UI 익스프레션 평가기는 TS와 `desk-protocol`에만 있다 | `app/packages/contracts/src/a2ui-expressions.ts:502`, `desk-protocol/src/a2ui_expressions.rs:640`; Android·iOS `@call` 검색 0건 |
| 7 | 봇·룸은 git 저장소가 아닌 격리 폴더에서 실행된다 | `workspace_isolation.rs:217-223` |

## 2. 결정과 대안

### 2.1 코어 포함 여부

| | C1: 코어 포함 (**채택**) | C2: 클라이언트만 |
|---|---|---|
| 영향 범위 | `af-desk-server`, `af-desk-db`(항목 JSON 필드만, 스키마 변경 없음), 클라이언트 4곳 | 클라이언트 4곳 |
| 장점 | 판정 한 곳. `file_line` 실재 검증은 실행 루트 파일시스템이 있는 코어만 할 수 있다(관측 7·5) | 서버 변경 없음 |
| 단점 | 턴 완료 경로에 파일 IO가 붙는다(§3.2 상한으로 제한) | 모바일·웹은 실행 루트에 접근할 수 없어 3번 안 자체가 불가능. 판정이 4벌로 갈라진다 |

C2는 요구(생성 시 실재 검증)를 충족할 수 없어 C1로 정한다.

### 2.2 A2UI를 코어에서 다루는 방식

| | T1: 코어가 고정 템플릿 surface 생성 (**채택**) | T2: `desk-protocol` A2UI 검증기를 코어와 공유 |
|---|---|---|
| 영향 범위 | `af-desk-server` 1개 모듈 | 공유 크레이트 신설, 두 워크스페이스 `Cargo.toml`·`Cargo.lock` |
| 장점 | 코어가 만든 익스프레션만 들어가므로 코어에 평가기가 필요 없다. 잠금 파일 경계 유지(`evidence-decision-cards.md` §4.1 K2와 같은 이유) | 모델이 직접 쓴 임의 A2UI도 코어가 검증 |
| 단점 | 결정 카드가 아닌 모델 작성 A2UI는 지금처럼 클라이언트별 검증 | 이번 범위(결정 카드) 밖의 효과에 큰 구조 변경 |

### 2.3 실재 검증의 실패 처리

| | F1: 근거 항목 제거 후 기존 N4 이동 규칙 적용 (**채택**) | F2: 카드 거부 |
|---|---|---|
| 장점 | `dc1`의 E단(이동, 거부 아님)과 같은 규칙. 사용자는 카드를 계속 고를 수 있다 | 구현이 단순 |
| 단점 | 새 `code` 2종을 4개 클라이언트가 표시해야 한다 | 재시도 채널이 없는 경로(R'·G2)에서 카드가 사라진다(`evidence-decision-cards.md` §4.2) |

## 3. 코어 규칙

### 3.1 실행 지점

| 경로 | 지점 | 실행 루트 |
|---|---|---|
| G2 세션 인라인 (봇 호출 턴 포함) | `session_runner.rs` 세션 잠금을 잡기 전, assistant 텍스트에서 블록 추출 | `resolve_session_read_workspace_dir`(`session_runner.rs:3322`: worktree 또는 등록 프로젝트 경로) |
| G1 봇 GenUI | `bot_genui_skills.rs` 정규화 직후, 정식 `bot_id` 확인 뒤 | 블록에 `projectId`가 있으면 그 등록 저장소 루트(교차 확인과 같은 우선순위), 없고 봇에 프로젝트가 묶여 있으면 `resolve_bot_project_dir`, 둘 다 없으면 `planned_bot_workspace_dir` |
| R·R' 룸 카드 | `room_runner.rs` 제안 저장 직전(MCP·태그 두 경로가 모이는 지점) | 교차 확인 `evidenceCheck`와 같은 루트(`triangulation/runtime.rs:358-366` `registered_repo_root`), 없으면 `planned_room_workspace_dir` |

- 루트는 `CONTRACTS.md` §26 8항 교차 확인과 같은 기준이다. 같은 근거가 두 검사에서 다르게 판정되지 않게 하기 위해서다(R1 리뷰 B1: PM 세션 cwd는 빈 리더 폴더 `session_runner.rs:3235-3243`, 프로젝트 봇은 `resolve_bot_project_dir`에서 실행 `bot_chat_runner.rs:1252-1256`).
- 루트를 정하지 못하거나 IO 작업이 실패하면 검사를 건너뛰지 않고 `file_not_found`로 처리한다(fail-closed).
- 응답 요약(MCP 도구 결과)은 저장 결과와 같은 판정을 돌려준다.

순수 정규화(`AgentInput`, IO 없음)는 그대로 두고, 그 결과에 IO 단계 `ground_file_line_evidence(&mut card, root)`를 덧붙인다. 정규화의 멱등성(`evidence-decision-cards.md` §4.3)은 순수 단계에만 요구한다.

### 3.2 `file_line` 실재 검증

각 `file_line` 근거에 대해 순서대로 검사하고, 처음 실패한 항목에서 그 근거를 버린다.

검사는 교차 확인의 기존 강화 검사기 `check_single_file_line`(`triangulation.rs:435`)을 공용 모듈로 옮겨 재사용한다. 두 번째 구현을 두지 않는다. 그 검사기는 `O_NOFOLLOW`·열린 fd 기준 메타데이터·금지 경로(`.env*`, `*.pem`, `*.key`, `credentials*`, `.git`)·크기 상한을 이미 적용한다. 결과 매핑은 다음과 같다.

| 기존 결과 | dc3 `code` |
|---|---|
| 통과 | 근거 유지 |
| `line_out_of_range` | `line_out_of_range` |
| `not_found`, `path_escape`, `forbidden_path`, `too_large`, `invalid_format`, `no_repo_root` | `file_not_found` |

- 같은 경로는 한 번만 연다(경로별 캐시).
- 한 턴의 검사 파일 수 상한 `MAX_GROUNDING_FILES_PER_TURN`은 32다. 33번째 파일부터는 검사하지 않고 근거를 그대로 둔 채 요약 `groundingSkipped`에 센다. 검사하지 못한 근거를 거짓으로 판정하지 않기 위해서다.
- 근거가 버려져 주장의 유효 근거가 0개가 되면 기존 N4 규칙대로 `unverified`로 옮긴다. 이때 `code`는 그 주장에서 마지막으로 버린 사유(`file_not_found` 또는 `line_out_of_range`)다.
- 추천의 근거가 모두 버려지면 기존 N5 규칙대로 추천을 제거하고 `code: "invalid_evidence"`로 옮긴다.
- 파일 내용은 저장·전송하지 않는다. 줄 수만 쓴다.
- 잔여 위험(중간 경로 TOCTOU): 검사기는 `O_NOFOLLOW`로 경로를 마디별로 열고 열린 fd와 디스크의 `dev`/`ino`를 다시 대조하지만, 마디 열기와 재대조 사이에 같은 사용자가 중간 디렉터리를 바꿔치기하는 경쟁은 완전히 닫지 못한다. `openat` 연쇄는 `unsafe` 금지와 `rustix` 미채택(매니페스트 변경 불가)으로 쓰지 않았다. 노출은 줄 수 하나(파일 내용 비전송)이고 공격자는 같은 사용자 권한이어야 한다. Windows 경로(`cfg(not(unix))`)는 `symlink_metadata`로 마디를 확인하고 마지막 파일을 `FILE_FLAG_OPEN_REPARSE_POINT`로 열 뿐이어서 중간 디렉터리의 정션(마운트 포인트)을 다시 대조하지 못한다(`is_symlink`가 정션을 심볼릭 링크로 보지 않는다). 비-Windows 비-unix 대상은 플래그 없이 같은 마디 확인만 한다. 삭제·승급 조건(Unship Trigger): `rustix`(또는 안전한 `openat2`/`RESOLVE_BENEATH` 래퍼)가 허용되면 `open_regular_file`을 fd 기준 `openat` 연쇄로 교체하고 재대조 단계를 지운다.

### 3.3 세션 인라인 블록 저장

- 펜스 추출은 코어 `session_genui.rs` `extract_a2ui_fences`와 GPUI `thread_pane.rs`의 줄 단위 상태 기계와 같다. 네 화면이 같은 알고리즘을 쓴다.
  1. 줄 단위로 읽는다. 줄은 LF에서만 나누고 LF 바로 앞의 CR 하나만 지운다(Rust `str::lines`와 같다. LF 없이 텍스트 끝에 있는 CR을 포함해 그 밖의 CR은 일반 문자다). 앞 공백, 정보 문자열의 앞뒤 공백, 닫는 줄 뒤의 공백 모두(Unicode `White_Space`, Rust `char::is_whitespace`와 같은 집합, NBSP·NEL 포함, U+001C–U+001F 제외)을 무시한다.
  2. 여는 줄: `` ` `` 또는 `~` 3개 이상. 백틱 여는 줄의 정보 문자열에 백틱이 있으면 펜스가 아니다(본문 속 ```` ```a2ui``` ```` 언급). 나머지(정보 문자열)를 trim해서 `a2ui` 또는 `genui`와 대소문자 무시로 **정확히** 같을 때만 대상 펜스다(`a2ui json`은 대상 아님).
  3. 펜스 안에서는 닫는 줄 말고는 아무것도 해석하지 않는다(다른 언어 펜스 안의 예시 `a2ui` 펜스는 세지 않는다).
  4. 닫는 줄: 여는 줄과 같은 문자, 길이가 여는 줄 이상, 그 뒤에 공백만.
  5. 닫히지 않은 채 텍스트가 끝난 대상 펜스도 센다.
  6. `fenceIndex`는 대상 펜스만 0부터 센 순번이다(결정 블록이 아니어도 센다).
- 공용 픽스처 `design/fixtures/decision-cards/core-a2ui/02-fence-extraction.json`의 모든 케이스를 네 화면과 코어가 같은 결과로 통과해야 한다.
- 결정 블록(`choice_list`, 옵션 없는 `form`)만 정규화·검증한다. 그 밖의 블록은 손대지 않는다.
- assistant 항목 `data`에 `genuiBlocks` 배열을 더한다. 원문 `text`는 바꾸지 않는다(롤백 시 구 클라이언트는 원문을 파싱).

```json
{
  "kind": "assistant_message",
  "text": "...```a2ui {...}```...",
  "genuiBlocks": [
    {
      "blockId": "<itemId>:<펜스 순번 0부터>",
      "fenceIndex": 0,
      "block": { "kind": "choice_list", "title": "...", "content": { "options": [ ... ], "recommendation": { ... }, "unverified": [ ... ] } },
      "a2ui": { "surfaceId": "<blockId>", "catalogId": "agentflow.a2ui.v1", "root": "root", "components": [ ... ], "dataModel": { ... } }
    }
  ]
}
```

- `a2ui`는 `choice_list`에만 있다. 옵션 없는 `form`은 `block`만 싣는다.
- 클라이언트는 `genuiBlocks`가 있으면 같은 `fenceIndex`의 원문 펜스 대신 이것을 렌더한다. 없으면 지금처럼 원문을 파싱한다.

### 3.4 A2UI 템플릿 (`choice_list`)

카탈로그 컴포넌트만 쓴다(`a2ui.ts:26-36`). 컴포넌트 `id`와 구조는 고정이다. 컴포넌트는 기존 와이어처럼 속성을 노드에 평평하게 싣는다(`props` 중첩 없음, `normalizeA2UiComponentNode` `a2ui.ts:468-480`). 익스프레션 인자는 기존 평가기의 이름 인자 형식이다(`a2ui-expressions.ts:47-58`, `desk-protocol/src/a2ui_expressions.rs`).

| id | component | 속성 |
|---|---|---|
| `root` | `Card` | `child: "col"` |
| `col` | `Column` | `children: ["title", "list", "unv_head", "unv_list", "rec", "confirm"]` |
| `title` | `Text` | `text: {"@path": "/title"}` |
| `list` | `List` | `children`: 옵션 id 순서 |
| `<optionId>` | `Row` | `children: ["c_<optionId>", "pick_<optionId>"]` |
| `c_<optionId>` | `Column` | `children`: `t_<optionId>`, (`s_<optionId>`), 주장 `cl_<optionId>_<field>_<n>` |
| `t_<optionId>` / `s_<optionId>` | `Text` | 옵션 표시 이름 / 부제목(아래 규칙) |
| `cl_<optionId>_<field>_<n>` | `Text` | `text: "<영향 범위·장점·단점>: <주장 text>"` (정적 문자열) |
| `pick_<optionId>` | `ChoicePicker` | `optionId: "<optionId>"`, `value: {"@path": "/selectedChoice"}` |
| `unv_head` | `Text` | `text: {"@call": "if", "args": {"condition": {"@call": "length", "args": {"value": {"@path": "/unverified"}, "min": 1}}, "then": "[미확인]", "else": ""}}` |
| `unv_list` | `Text` | `text: {"@call": "formatString", "args": {"value": "${/unverifiedText}"}}` |
| `rec` | `Text` | `text: {"@path": "/recommendationText"}` (추천이 없으면 빈 문자열) |
| `confirm` | `Button` | `label: "선택"`, `enabled: {"@call": "required", "args": {"value": {"@path": "/selectedChoice"}}}`, `action: {"event": {"name": "choice.submit", "context": {"selected": {"@path": "/selectedChoice"}}}}` |

- `dataModel`: `title`, `selectedChoice: ""`, `unverified`(배열), `unverifiedText`(항목 `text`를 `\n`으로 이은 문자열), `recommendationText`(`추천: <옵션 title> — <reason>`, 추천이 없으면 `""`).
- 주장 라벨: `impact` → `영향 범위`, `pros` → `장점`, `cons` → `단점`. 주장 순서는 `impact`, `pros`, `cons`, 각 배열 인덱스 순서다.
- 픽스처 비교에서 `blockId`·`surfaceId`는 항목 id에 따라 달라지므로 제외한다.
- 근거 칩(파일·명령·실측·링크)은 surface에 넣지 않고 `block`에서 렌더한다. A2UI 카탈로그에 칩 컴포넌트가 없고, `LinkCard`·`Citation`은 금지 목록이다(`desk-protocol/src/a2ui.rs:45-47`).
- 옵션 표시 이름은 `title` → `label` → `id` 순, 부제목은 `subtitle` → `detail` 순으로 정한다. 네 화면과 코어가 같은 규칙으로 표시하고 전송한다. 제목이 없는 옵션도 버리지 않는다.
- 선택 확정 `choice.submit`은 기존 세션 인라인 선택 경로를 그대로 쓴다: 고른 옵션의 표시 이름을 세션의 다음 사용자 메시지로 보낸다(`desk-gpui/src/thread_pane.rs:7887-7900` `A2UiThreadAction::SelectChoice`). 네 화면이 같은 문자열을 보낸다.

### 3.5 저장 상한과 정리

- 코어는 저장 전에 결정 블록의 루트 `kind`를 정식값(`choice_list` 또는 `form`, 소문자·공백 없음)으로 덮어쓴다. 판정은 루트·`content`·`payload` 순으로 `kind`를 찾아 trim·소문자 비교한다. 클라이언트는 루트 `kind`만 본다.
- 코어는 옵션 이름·부제목에서 제어 문자와 양방향(bidi) 제어 문자를 지운 값을 저장한다. 클라이언트는 저장값을 trim만 해서 표시·전송한다.
- 옵션 id는 코어가 공용 정규화(`normalize_genui_block_agent_input`)에서 표준형으로 저장한다: 제어·양방향 문자를 지우고 trim한 값이다. 비면 그 옵션을 `options`와 `items` 모두에서 빼고, 세션 블록에서는 같은 표준형 id가 다시 나오면 처음 것만 남기고 뒤의 것을 뺀다(봇 블록은 공용 적대 픽스처 `04-duplicate-option-ids`가 중복 id를 그대로 두는 계약이므로 중복을 유지한다). 객체가 아닌 옵션 원소도 뺀다. `title`·`label`이 모두 비어 있으면 표준형 id를 `title`로 저장한다. `recommendation.optionId`와 `unverified[].optionId`도 같은 표준형으로 바꾼다. 공용 정규화를 거치므로 세션 블록과 봇 GenUI 블록이 같고, 그래서 네 화면이 같은 표시·전송 문자열을 쓴다. 클라이언트는 정규화 전 옛 데이터를 위해 id에서 가져오는 표시 이름을 같은 방식(제어·양방향 문자 제거, trim)으로 다듬는다.
- `choice_list` 블록은 코어가 surface를 직접 만들므로, 모델이 넣은 루트 `a2ui`·`components`·`messages` 키를 저장 전에 지운다. `form` 블록은 타입이 틀린 키만 지운다(`a2ui`가 객체가 아니거나 `components`·`messages`가 배열이 아닌 경우). 올바른 타입이면 모델이 쓴 A2UI 폼의 기존 동작대로 둔다.
- 룸 카드도 `groundingSkipped`를 `CardEvidence`에 싣는다(0이면 생략). 네 화면의 룸 카드가 `검사 생략 N건`을 표시한다.
- 코어는 `block` 전체 문자열 값(옵션 `title`·`subtitle`·`label`·`detail`, 블록 `title`, `form` 필드 포함)에 `af_redact`의 비밀 가림을 적용한 뒤 surface를 만든다. 근거 필드만 가리던 기존 정규화를 넓힌다.
- 한 assistant 항목의 결정 블록은 최대 `MAX_GENUI_BLOCKS_PER_ITEM`(8)개다. 넘는 펜스는 `genuiBlocks`에 넣지 않고 원문으로 남긴다. `genuiBlocks` 직렬화 크기는 `MAX_GENUI_BLOCKS_BYTES`(256 KiB) 이하이며, 넘으면 뒤에서부터 항목을 뺀다.
- `dataModel.unverifiedText`는 A2UI 평가기의 문자열 상한(4,096자, `a2ui-expressions.ts:256`, `a2ui_expressions.rs`)보다 작게 4,000자에서 자르고 끝에 `…`를 붙인다. 목록 전체는 `block`의 `unverified`에 그대로 있다.
- `groundingSkipped`가 1 이상이면 블록 결정 컨테이너에 `groundingSkipped`(정수)를 싣고, 0이면 에이전트가 넣은 같은 키를 지운다. 1 이상일 때 네 화면이 `검사 생략 N건`을 `[미확인]` 머리말 옆에 표시한다.

### 3.6 선택 상호작용

네 화면이 같은 규칙을 따른다.

- 선택할 수 있는 카드는 세션의 마지막 assistant 항목에 있고, 그 뒤에 사용자 메시지가 없을 때뿐이다. 세션이 보관됐거나 턴이 진행 중이면 비활성이다.
- 옵션을 고른 뒤 확정 버튼을 눌러야 전송한다(바로 전송하지 않는다).
- 전송은 작성 중인 초안과 대기 첨부를 건드리지 않는 별도 경로로 한다.
- 전송 중에는 다시 누를 수 없다. 전송이 성공해야 제출 완료로 표시하고, 실패하면 다시 고를 수 있다.
- 루트 블록이 `a2ui` 없이 온 `choice_list`(예: 옵션 id가 템플릿 id와 충돌)도 같은 규칙으로 고를 수 있다. 옵션 없는 `form`의 제출은 dc3 범위 밖이며 화면별 기존 동작을 유지한다(GPUI는 기존 세션 폼 제출 `genui_thread_g57_real_server.rs`, 웹·Android·iOS는 읽기 전용).
- Desk와 웹의 surface 렌더는 코어 템플릿 전용 렌더러로 한다. 범용 A2UI 분류기는 바꾸지 않는다(모델이 직접 쓴 A2UI의 기존 동작 보존).
- `[미확인]` 머리말은 미확인 항목이 1건 이상일 때만 표시한다. `검사 생략 N건`은 미확인 항목이 없어도 따로 표시한다.
- 카드 렌더러가 코어 `genuiBlocks` 항목을 읽지 못하면 그 펜스를 원문 파서로 대신 카드로 만들지 않고 원문 코드로 둔다. 코어가 저장하지 않은 펜스(상한 초과)도 세션 항목에서는 카드로 만들지 않는다.
- `[미확인]` 머리말과 확정 버튼 활성은 surface의 익스프레션 결과로 정한다. 렌더러가 따로 계산해 덮어쓰지 않는다.

## 4. 계약 변경 (`CONTRACTS.md` §26)

- 5항 `code` 목록에 `file_not_found`·`line_out_of_range`를 더한다.
- 새 10항: 세 경로의 `file_line` 실재 검증(§3.1·§3.2)과 세션 `genuiBlocks`(§3.3), A2UI 템플릿(§3.4).
- `Stored` 모드 클라이언트는 모르는 `code`를 일반 `[미확인]`로 렌더한다(기존 §2.6 전방 확장 규칙).

## 5. 시험

| id | 대상 | 기대 |
|---|---|---|
| T1 | 코어 `ground_file_line_evidence` | 있는 파일·줄 유지, 없는 파일 `file_not_found`, 줄 초과 `line_out_of_range`, 루트 밖 심볼릭 링크 `file_not_found`, 공용 검사기 상한(`MAX_EVIDENCE_CHECK_FILE_BYTES`, 2 MiB) 초과 `file_not_found`, 33번째 파일 `groundingSkipped` |
| T2 | 코어 세션 턴 완료 | 가짜 프로바이더가 `a2ui` 펜스를 내면 assistant 항목에 `genuiBlocks[0].block`·`a2ui`가 저장되고 근거 없는 주장이 `unverified`로 이동 |
| T3 | 코어 봇·룸 경로 | 같은 근거 입력에 세 경로가 같은 `unverified` 결과 |
| T4 | 공용 픽스처 | `design/fixtures/decision-cards/core-a2ui/*.json`의 기대 `block`·`a2ui`와 코어 출력이 JSON 값으로 같다(키 순서 무시) |
| T5 | GPUI·웹 | 픽스처 `a2ui`를 렌더: 선택 전 `confirm` 비활성, 선택 후 활성, `unverified` 비면 `[미확인]` 머리말 없음 |
| T6 | Android·iOS | 픽스처 `block`의 `file_not_found`·`line_out_of_range` 항목이 `[미확인]`에 표시 |
| T7 | 펜스 추출 | `02-fence-extraction.json`의 모든 케이스(`~~~`, 4개 백틱, 다른 언어 펜스 안 예시, 닫히지 않은 펜스, `a2ui json` 정보 문자열, 본문 속 언급)에서 코어·GPUI·웹·Android·iOS의 `fenceIndex`와 남는 텍스트가 같다 |
| T8 | 배선 | 룸 제안 경로·봇 GenUI HTTP 경로·세션 봇 호출 경로의 검증 호출을 지우면 실패하는 통합 시험 |
| T9 | 실서버 여정 (`REVIEW.md` §8) | 실제 `af-desk-server`와 가짜 프로바이더로 결정 카드 세션 턴을 만들고, 웹 Playwright(`app/apps/web/e2e/`)와 GPUI 실서버 시험(`genui_thread_g57_real_server.rs`)에서 카드 표시·`[미확인]`·선택 전송을 확인한다. Android·iOS는 DTO 매핑과 화면 렌더 시험(보조 증거) |
| T10 | 상한 | 24건 × 200자 미확인에서 surface가 웹·GPUI 평가기를 통과, 비밀 문자열이 든 옵션 제목이 저장본에서 가려짐, 9번째 블록 미저장 |

## 6. 로컬 배선 검증 (ADR-0029)

새 와이어 필드(`genuiBlocks`)가 실제 화면까지 닿는지 다음을 로컬에서 돌린다.

- `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test g1_wiring_gate`
- `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-ts-contracts --out app/apps/web/src/generated/contracts --check`
- `af-feature-map-check`(`tools/check-skills-ci.sh`)와 `docs/qa/desk-feature-map.md` 셀렉터
- `bash tools/check-adr-ci.sh` 2·7·9·11단계

## 7. 패키지

| id | 범위 | 선행 |
|---|---|---|
| `dc3-spec` | 이 문서, `CONTRACTS.md` §26, 픽스처 | 없음 |
| `dc3-core` | `server-rs` | `dc3-spec` |
| `dc3-gpui` | `experiments/desk-gpui` | `dc3-spec`(픽스처로 병렬) |
| `dc3-web` | `app/` | `dc3-spec`(픽스처로 병렬) |
| `dc3-android` | `mobile/android` | `dc3-spec`(픽스처로 병렬) |
| `dc3-ios` | `mobile/ios` | `dc3-spec`(픽스처로 병렬) |

## 8. Unship

`file_line` 실재 검증은 Class B다(`ADR-0002` §2.3). 3개월 실측에서 `file_not_found`·`line_out_of_range` 강등이 결정 카드 근거의 1% 미만이면 `ground_file_line_evidence` 호출 3곳을 지우고 두 `code`를 클라이언트 표시에서 제거한다.
