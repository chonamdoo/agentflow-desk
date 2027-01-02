<!--
문서: design/SPEC/notes/evidence-decision-cards.md
작성: claude-fable-5-2 (dc1 본문 설계) + 2026-12-06 승인 결정 통합 (dc1 GPUI 안 A-1, dc2 삼각검증 안 A, 게이트 5건 및 Q2-A·Q4-A 승인 반영)
상태: 설계 확정 (2026-12-06 전체 결정 반영 완료)
기준: origin/main 717e8a84d (2026-12-06)
결정: D1 (2026-12-06), dc1 GPUI 안 A-1 (2026-12-06), dc2 삼각검증 안 A (2026-12-06), 게이트 5건 Q1=S2·Q3=(b)·Q5=§5표·Q7=(a)·dc2 agy=(a) (2026-12-06), Q2-A·Q4-A (2026-12-06, approved-2026-12-06-n.md)
대상 코드: server-rs, experiments/desk-gpui (desk-protocol + desk-gpui), Rust 전용
-->

# 근거 기반 결정 카드 (`dc1`) 및 삼각검증 (`dc2`) 설계

## 0. 요약

- 에이전트(봇, 그룹 룸, 데스크 코어)가 사용자에게 선택지를 제시하는 결정 카드에 옵션별 `impact`·`pros`·`cons`(각 주장에 `evidence[]`), 카드 수준 `unverified[]`(`[미확인]` 목록)와 `recommendation { optionId, reason, evidence[] }`를 싣는다.
- 근거는 4종이다: `file_line`, `command_output`, `measured_value`, `link`.
- 호스트(결정적 Rust 코드)는 근거 없는 주장을 `unverified[]`로 강제 이동하고, 근거 없는 추천과 옵션 불일치 추천을 제거한다.
- 호스트는 `dc1` 단계에서 근거의 **형식**만 순수 검증(IO 0건)한다. `dc2` 단계에서는 Class B 모듈이 `file_line`의 읽기 전용 존재·줄 범위 확인(`evidenceCheck`)을 추가하며, 에이전트 명령은 절대 실행하지 않고 외부 URL도 조회하지 않는다. 렌더러는 근거에 "검증됨"·"확신"·"정답" 계열 표현을 쓰지 않는다.
- 모든 신규 필드는 선택적(`#[serde(default)]`)이다. 신규 필드가 없는 구 카드는 저장 바이트와 렌더가 오늘과 같다.
- GPUI `rustfmt` / Stage 2 블로커는 실측 결과(`genui_view.rs` 10건, `bots_pane.rs` 1건)를 바탕으로 **안 A-1**(`dc1-genui-fmt` 선행 PR + 신규 클린 모듈 `evidence_decision_card.rs`, `bots_pane.rs` 미수정)이 2026-12-06 승인됐다(§6.7).
- 삼각검증(`dc2`)은 **안 (A)**(호스트 실행, 고위험 액션 자동·나머지 수동 버튼, 단일 구독 기본 `off`, Class B 격리 모듈, 선택 필드 `triangulation`)이 2026-12-06 승인됐다(§13).
- 2026-12-06 추가 승인으로 Q1=S2(`evidence_json`/`evidenceJson`), Q3=(b)(근거 없는 새 룸 카드 `{}` 기록 및 `"근거 미제시"` 1행 표시), Q5(§5 수치 상한 표), Q7=(a)(근거 없는 `impact`의 `[미확인]` 이동), `dc2` `agy` 2차 확인자=(a)(`submit_triangulation_vote` + `dc2` 서버 PR에서 `ADR-0011` §2.1/§2.3 도구 표 개정)에 이어, **Q2-A**(옵션 없는 결정 블록에 `recommendation` 미허용, 호스트 제거 후 `unverified` 이동 `field: "recommendation"`, `origin: "host"`, `code: "option_mismatch"`)와 **Q4-A**(1:1 봇·데스크 코어는 프롬프트 안내 + 인라인 `choice_list` JSON 정규화 유지, 신규 MCP 결정 도구 미신설)까지 모두 확정됐다(§12).

## 1. 범위

### 1.1 대상 서피스

| # | 서피스 | 진입 경로 | 관측 근거 (`origin/main` `b6d2ae148`) |
|---|---|---|---|
| R | 그룹 룸 `action_proposal` (MCP) | `propose_next_actions` → `validate_action_proposal` | `agy_routing.rs:33`, `:333-377`, `:619-721`, `:1460-1483` |
| R' | 그룹 룸 `action_proposal` (비-MCP) | `<action_proposal>` 태그 → `validate_action_proposal(&val).ok()` | `room_runner.rs:406-463` (`:409-417`), `:978` |
| G1 | GenUI 서버 블록 | `POST /api/bots/:botId/genui` → `GET`·WS `bot.genui_block` | `bots_platform.rs:4589-4787`, `genui.rs:1425-1474`, `bots_pane.rs:9811-9815` |
| G2 | GenUI 인라인 블록 | 메시지 내 fenced JSON → `parse_inline_a2ui_block` | `genui_view.rs:924-977`, `bots_pane.rs:16391-16450`, `thread_pane.rs:6812-6853` |

결정 도구 이름은 `is_decision_genui_tool`(`desk-protocol/src/genui.rs:329-342`)이 인식하는 `ask_approval`·`ask_choice`·`ask_form`·`form`·`choice_list`(및 무밑줄 별칭 `askapproval`·`askchoice`·`askform`)다.

### 1.2 비범위

- **`af` 코어 사람 대기 질문**: `waiting.kind == "human"`(`design/SPEC/CONTRACTS.md:1124`). `af` 코어 저장소는 읽기 전용이므로 변경하지 않는다.
- **TypeScript·모바일**: 전역 영구 제약(Rust-only)에 따라 `app/apps/web`, `app/packages/contracts`, `mobile/android`, `mobile/ios`의 코드 변경과 신규 필드 렌더링은 범위 밖이다(follow-up / retirement-gap으로 기록). 이들 클라이언트는 신규 필드를 무시하고 오늘과 같이 렌더한다(§3.3).
- **`dc1` 단계의 근거 진위 실행 검증 및 명령 실행/URL 조회 영구 금지**: `dc1` 호스트는 파일 존재·명령 실행·외부 URL 조회를 하지 않고 순수 형식만 검증한다. `dc2` Class B 모듈의 `evidenceCheck`도 등록 저장소 루트 안 `file_line`의 읽기 전용 존재·줄 수 확인만 수행하며, 에이전트 명령 실행과 외부 URL 조회는 `dc1`·`dc2` 모두 영구 금지한다(§13.2.2).
- **`bots_pane.rs` 변경**: 승인된 안 A-1에 따라 1차 `dc1-gpui`에서 `bots_pane.rs`를 수정하지 않는다. 근거 링크 직접 열기(`room_link_handler`, `bots_pane.rs:10808`)와 서버 `bot_genui` `on_select_choice`(`bots_pane.rs:9803`) 배선은 후속 과제로 둔다.

### 1.3 현행 관측 요약 (`origin/main` `b6d2ae148`)

| 항목 | 현행 | 관측 근거 |
|---|---|---|
| 룸 옵션 필드 | `optionId`, `actionKind`, `label`, `description`, `params` | `agy_routing.rs:94-104` |
| 룸 카드 필드 | `reason`, `prompt`, `options`, `ttlSeconds` | `agy_routing.rs:106-112` |
| 최상위 허용 키 | `reason`, `title`, `prompt`, `options`, `ttlSeconds` | `agy_routing.rs:623` |
| 옵션 허용 키 | `optionId`, `actionKind`, `label`, `description`, `params` | `agy_routing.rs:663-666` |
| 도구 스키마 | 최상위·옵션 모두 `additionalProperties: false`, `description`은 `:336` | `agy_routing.rs:333-377` (`:336`, `:369`, `:374`) |
| 스키마 제약 | 평평한 객체 유지(`oneOf`·조건부 필수 미사용), 세부 조건은 인자 설명과 서버 검증 | `docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md:91` |
| 텍스트 정리 순서 | `redact_clean_text` 후 `bounded_trimmed_text`(앞뒤 공백 제거 + `.chars().take(max_chars)` 절삭, 오류 미반환) | `agy_routing.rs:587-617`, `:627`, `:632`, `:677`, `:700` |
| MCP 검증 실패/성공 | 실패 시 `isError: true`·슬롯 비움(재호출 가능); 성공 시 1턴 1회 기록(`PROPOSAL_ALREADY_RECORDED`, `:69-70`), 문구 `:1475-1479` | `agy_routing.rs:1460-1483`, `ADR-0011:67` |
| 태그 경로 실패 | 조용히 `None`, 태그만 본문에서 제거(태그 본문 별도 바이트 상한 없음) | `room_runner.rs:406-463` (`:409-417`) |
| 저장·조회·이벤트 | `p4_room_owner_cards` 14컬럼, 모든 `SELECT`/`INSERT`가 컬럼명 명시; `serialize_owner_card`는 `None`을 `null` 직렬화; `room.card_created`는 그 반환 `Value`를 그대로 발행 | `migration.sql:411-421`, `20261202120000.../migration.sql:93-101`, `migrate.rs:698-735`, `af-desk-db/src/rooms.rs:667-766`, `:1040-1098`, `:2051-2060`, `:2315-2324` |
| 서버 옵션 커밋 | `merge_card_option_params`는 `optionsJson`을 `Vec<Value>`로만 파싱하며, 매칭된 옵션에서 `optionId`·`actionKind`·`params`만 읽고 추가 필드는 무시 | `bots_platform.rs:1521-1599` (`:1528-1531`, `:1544-1591`) |
| `RoomOwnerCard` | `#[serde(rename_all = "camelCase")]`, `deny_unknown_fields` 없음, `options_json: Option<Value>`, `parsed_action_options()`는 배열·객체 둘 다 파싱 | `desk-protocol/src/rooms.rs:340-384`, `:413-483` |
| GenUI 옵션·블록 | `GenUiOption { id, title, subtitle, selected }`, `GenUiBlockWire { payload: Option<Value>, content: Option<Value>, ... }` (`camelCase`, `deny_unknown_fields` 없음); `choice_list` 옵션 개수 상한 없음(`!is_empty()`만 검사) | `desk-protocol/src/genui.rs:567-578`, `:820-881`, `:1097-1113`, `:1163-1168` |
| GenUI POST | `POST /api/bots/:botId/genui`는 `blockId`·`botId`·`status: "open"`만 채워 `ctx.state.bot_genui` 메모리에 저장(`201 Created`), 스키마·근거 검증 없음 | `bots_platform.rs:4589-4787` (`:4609-4634`), `routes_batch3/mod.rs:47` |
| 결정 도구 MCP 정의 | `server-rs/crates/af-desk-server/src/` 전체에서 `ask_choice`·`ask_approval`·`ask_form` 정의 0건 | 직접 검색 확인 |
| 인라인 GenUI·A2UI | `parse_inline_a2ui_block`은 `GenUiKind::Form` 명시 거부(`:973-975`), 직접 JSON은 `wire["content"]`로 넘어가 `content.options`가 그대로 `GenUiOption`에 역직렬화; A2UI v1.0 `try_classify_choice_list`는 4개 기본 필드만 수동 조립 | `genui_view.rs:924-977`, `desk-protocol/src/a2ui.rs:861-986` (`:953-958`) |
| 워크스페이스 분리 | `experiments/desk-gpui`는 독립 Cargo 워크스페이스이며 `desk-protocol`은 `server-rs`·`af_redact`에 의존하지 않음 | `experiments/desk-gpui/Cargo.toml`, `crates/desk-protocol/Cargo.toml` |
| 프롬프트 언어 | `ROOM_RESPONSE_GUIDANCE`, `RESPONSE_GUIDANCE`, PM/Orchestrator 프롬프트 모두 영어 지침 + 한국어 응답 유도 | `room_runner.rs:49`, `bot_chat_runner.rs:155`, `session_runner.rs:537-576` |
| GPUI 토큰·갤러리 | `design_tokens.rs` 부재(`b3cdf1d0c` 삭제), `theme.rs`가 유일 정본; `genui_view.rs`는 `unregistered-sources.txt:23`에 등재; `unregistered-sources.txt`는 shrink-only | `theme.rs:202-990`, `gallery/unregistered-sources.txt:23`, `af-adr-lint/src/rules/gallery_pending.rs:4-79` |
| `usage_limits` / Class B / 프로바이더 능력 | `GET /api/usage/limits` → `db.usage_limits()` (`rate_limit_windows.used_percent`, `stale`); `db.list_provider_accounts()` (`archived_at IS NULL`, `priority ASC, created_at ASC`); `CLASS_B_OFF_ENV = "AFDESK_B_OFF"`; `agy`(`DeskMcpTools`, `text_only_one_shot: false`), `codex`(`ResponseTags`, `text_only_one_shot: false`), `claude`(`ResponseTags`, `text_only_one_shot: true`) | `features/read_api/usage.rs:148-154`, `af-desk-db/src/read.rs:2071-2148`, `models.rs:484-505`, `af-desk-db/src/write.rs:634-651`, `desk-protocol/src/usage.rs:808-810`, `oncall_repro_switch.rs:1`, `providers/{agy.rs:100-104,codex.rs:184-188,claude.rs:821-825}`, `qa_summary_turn.rs:136-138,156-173` |

## 2. JSON 형태

### 2.1 공통 타입

키는 camelCase다. 아래는 호스트가 정규화한 뒤의 와이어·저장 형태다.

**EvidenceItem**

| 필드 | 타입 | `file_line` | `command_output` | `measured_value` | `link` |
|---|---|---|---|---|---|
| `kind` | string | 필수 | 필수 | 필수 | 필수 |
| `path` | string | 필수 | | | |
| `line` | integer | 필수 | | | |
| `lineEnd` | integer | 선택 | | | |
| `command` | string | | 필수 | | |
| `output` | string | | 필수 | | |
| `metric` | string | | | 필수 | |
| `value` | string | | | 필수 | |
| `url` | string | | | | 필수 |
| `title` | string | | | | 선택 |
| `note` | string | 선택 | 선택 | 선택 | 선택 |

- 빈 칸은 그 `kind`에서 쓰지 않는 필드다. 에이전트 입력에 들어 있으면 호스트가 제거하고 항목은 유지한다.
- `oneOf`와 조건부 필수를 쓰지 않는다(`ADR-0011:91`). kind별 필수 조건은 인자 설명과 서버 검증(§4.4)으로 강제한다.

**EvidenceClaim**: `{ "text": string, "evidence": EvidenceItem[] }`

**Recommendation**: `{ "optionId": string, "reason": string, "evidence": EvidenceItem[] }`

**UnverifiedItem**

| 필드 | 타입 | 작성자 | 설명 |
|---|---|---|---|
| `text` | string | 에이전트 또는 호스트 | 미확인 주장 본문 |
| `optionId` | string, 선택 | 에이전트 또는 호스트 | 관련 옵션 |
| `field` | `"impact"`\|`"pros"`\|`"cons"`\|`"recommendation"`, 선택 | 에이전트 또는 호스트 | 원래 자리 |
| `origin` | `"agent"`\|`"host"` | **호스트 전용** | 에이전트가 직접 올렸는지, 호스트가 이동했는지 |
| `code` | string, 선택 | **호스트 전용** | `no_evidence`, `invalid_evidence`, `option_mismatch`, `evidence_rejected` |

**CardTriangulation** (`dc2` 승인 선택 필드, **호스트 전용**, 상세 §13):

```json
{
  "mode": "off | auto | manual",
  "independence": "cross_provider | same_provider",
  "votes": [
    {
      "source": "proposer | provider:<id> | paraphrase",
      "optionId": "opt-1",
      "reason": "...",
      "evidenceRefs": ["server-rs/.../agy_routing.rs:619"]
    }
  ],
  "outcome": "agree | split | abstain",
  "evidenceCheck": {
    "verified": ["server-rs/.../agy_routing.rs:619"],
    "failed": []
  }
}
```

### 2.2 룸 `action_proposal`

**에이전트 입력** (`propose_next_actions` 인자 또는 `<action_proposal>` 본문). 예시의 주장·근거 값은 형태 설명용이며 실측이 아니다.

```json
{
  "reason": "조사 결과를 다음 작업으로 넘길 시점",
  "prompt": "다음 중 하나를 골라 주세요.",
  "options": [
    {
      "optionId": "opt-1",
      "actionKind": "start_coding_new_branch",
      "label": "새 브랜치에서 구현 시작",
      "impact": [
        {
          "text": "룸 제안 검증 함수 한 곳이 바뀐다",
          "evidence": [
            { "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/agy_routing.rs", "line": 619, "lineEnd": 721 }
          ]
        }
      ],
      "pros": [
        {
          "text": "요청 본문 상한 안에서 처리된다",
          "evidence": [
            { "kind": "measured_value", "metric": "MAX_REQUEST_BODY_BYTES", "value": "64 KiB", "note": "agy_routing.rs:48" }
          ]
        }
      ],
      "cons": [
        { "text": "리뷰 범위가 넓어질 수 있다" }
      ]
    },
    {
      "optionId": "opt-2",
      "actionKind": "save_research_artifact",
      "label": "조사 결과만 저장"
    }
  ],
  "recommendation": {
    "optionId": "opt-1",
    "reason": "변경 지점이 한 함수로 모인다",
    "evidence": [
      { "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/agy_routing.rs", "line": 619 }
    ]
  },
  "unverified": [
    { "text": "모바일 클라이언트 영향은 확인하지 못했다", "optionId": "opt-1", "field": "impact" }
  ]
}
```

**호스트 정규화 후 저장.** `opt-1`의 근거 없는 `cons`가 `unverified[]`로 이동했다.

`options_json` (기존 컬럼, JSON 배열 유지):

```json
[
  {
    "optionId": "opt-1",
    "actionKind": "start_coding_new_branch",
    "label": "새 브랜치에서 구현 시작",
    "impact": [ { "text": "룸 제안 검증 함수 한 곳이 바뀐다", "evidence": [ { "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/agy_routing.rs", "line": 619, "lineEnd": 721 } ] } ],
    "pros": [ { "text": "요청 본문 상한 안에서 처리된다", "evidence": [ { "kind": "measured_value", "metric": "MAX_REQUEST_BODY_BYTES", "value": "64 KiB", "note": "agy_routing.rs:48" } ] } ]
  },
  { "optionId": "opt-2", "actionKind": "save_research_artifact", "label": "조사 결과만 저장" }
]
```

`evidence_json` (신규 컬럼, Q1=S2 승인 2026-12-06, §3.2):

```json
{
  "recommendation": {
    "optionId": "opt-1",
    "reason": "변경 지점이 한 함수로 모인다",
    "evidence": [ { "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/agy_routing.rs", "line": 619 } ]
  },
  "unverified": [
    { "text": "모바일 클라이언트 영향은 확인하지 못했다", "optionId": "opt-1", "field": "impact", "origin": "agent" },
    { "text": "리뷰 범위가 넓어질 수 있다", "optionId": "opt-1", "field": "cons", "origin": "host", "code": "no_evidence" }
  ]
}
```

- 빈 배열은 직렬화하지 않는다(`skip_serializing_if = "Vec::is_empty"`). 신규 필드가 하나도 없는 입력의 `options_json`은 오늘과 바이트가 같으며, **Q3=(b) 승인(2026-12-06, 룸 카드 한정)**에 따라 호스트는 근거 필드가 전혀 없는 새 룸 카드의 `evidence_json`에 `"{}"`를 기록한다(`NULL`은 구 카드로 구분되어 이전과 동일하게 렌더한다).
- `evidence_json`에는 이동 건수가 상한을 넘을 때만 `unverifiedOverflow`(정수)가, `dc2` 삼각검증이 붙을 때만 선택적 `triangulation` 객체(§13)가 추가된다.

### 2.3 GenUI 결정 블록

신규 필드는 `options()`(`genui.rs:1163-1168`)가 옵션을 찾은 컨테이너 안에 둔다. 탐색 순서는 `content` → `payload`다.

**옵션이 있는 블록** (`choice_list`):

```json
{
  "options": [
    {
      "id": "a",
      "title": "초안 A",
      "subtitle": "짧은 설명",
      "impact": [ { "text": "...", "evidence": [ { "kind": "link", "url": "https://example.com/doc", "title": "문서" } ] } ],
      "pros": [ { "text": "...", "evidence": [ { "kind": "command_output", "command": "sh tools/lint-diff.sh --staged", "output": "<실제 출력 발췌>" } ] } ],
      "cons": []
    }
  ],
  "recommendation": { "optionId": "a", "reason": "...", "evidence": [ { "kind": "link", "url": "https://example.com/doc" } ] },
  "unverified": [ { "text": "...", "optionId": "a", "field": "cons" } ]
}
```

- `recommendation.optionId`는 `GenUiOption.id`와 일치해야 한다.
- `dc2` 삼각검증 결과는 같은 컨테이너의 선택적 `triangulation` 필드에 호스트가 기록한다(§13).

**옵션이 없는 블록** (`form`, `ask_approval`·`ask_form`의 산출 블록): 같은 컨테이너에 블록 수준 `impact`·`pros`·`cons`·`unverified`를 둔다. 주장의 대상은 "이 요청을 수락(제출)했을 때"다.

- **Q2-A 확정(2026-12-06, §12):** 옵션 없는 결정 블록(`form`, 향후 단일 요청형 `ask_approval`·`ask_form`)에는 `recommendation`을 허용하지 않는다. 입력에 `recommendation`이 들어오면 호스트가 이를 제거하고 사유를 `unverified`로 옮긴다(`field: "recommendation"`, `origin: "host"`, `code: "option_mismatch"`, `optionId` 생략; §4.5). 향후 `ask_approval`·`ask_form`이 다중 선택형 옵션 배열을 가지면 기존 `options[].id` 일치 규칙이 적용된다.
- `ask_approval`·`ask_form`의 실제 페이로드 형태는 `[미확인]`이다(§11 U5). `ask_approval`이 구현되더라도 `GENUI_FORBIDDEN_KINDS`(`approval_button`, `genui.rs:36-42`)와 호스트 승인 CAS 경계(`CONTRACTS.md` §26.2)를 유지한다.

### 2.4 Rust 타입

공통 타입(신규 모듈 `decision_evidence`, 위치는 §4.1):

```rust
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceClaim {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    #[serde(default)]
    pub option_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnverifiedItem {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default)]
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriangulationVote {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub option_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriangulationEvidenceCheck {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardTriangulation {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub independence: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub votes: Vec<TriangulationVote>,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub evidence_check: TriangulationEvidenceCheck,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<Recommendation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<UnverifiedItem>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unverified_overflow: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triangulation: Option<CardTriangulation>,
}
```

- `kind`, `field`, `origin`, `code`, `mode`, `independence`, `outcome`는 `String`이다. 미래 값이 들어와도 역직렬화가 실패하지 않게 하기 위함이다. `origin`이 비어 있으면 `"agent"`로 취급한다.
- 어느 타입에도 `deny_unknown_fields`를 붙이지 않는다.

기존 타입 변경:

| 타입 | 위치 | 변경 |
|---|---|---|
| `ActionProposalOption` | `agy_routing.rs:94-104` | `impact`, `pros`, `cons: Vec<EvidenceClaim>` 추가. 각각 `#[serde(default, skip_serializing_if = "Vec::is_empty")]` |
| `ActionProposalSpec` | `agy_routing.rs:106-112` | `evidence: Option<CardEvidence>` 추가 |
| `RoomActionProposalInsert` | `af-desk-db/src/rooms.rs:154-159` | `evidence_json: Option<String>` 추가 |
| `OwnerCardRecord`, `serialize_owner_card` | `af-desk-db/src/rooms.rs:667-766` | `evidence_json: Option<String>` 추가, `serialize_owner_card`에 `"evidenceJson": rec.evidence_json` 추가(`prompt`/`optionsJson`과 동일하게 `None`은 `null` 직렬화) |
| `proposal_spec_to_db_insert` | `room_runner.rs:3485-3504` | `spec.evidence`가 있으면 직렬화해 `evidence_json`에 넣고, `spec.evidence`가 `None`이면 옵션 주장 유무와 관계없이 **Q3=(b)**에 따라 `Some("{}".to_string())`을 기록해 레거시 카드(`NULL`)와 구분한다 |
| `RoomOwnerCard` | `desk-protocol/src/rooms.rs:353-384` | `#[serde(default)] pub evidence_json: Option<Value>`(`options_json`과 동일 패턴) 및 `parsed_evidence() -> CardEvidence`, `parsed_action_options_with_claims()`, `parsed_option_claims()`, `evidence_state()` 추가 |
| `RoomActionProposalOption` | `desk-protocol/src/rooms.rs:340-350`, `:413-483` | `Default` 파생 추가. `desk-gpui/src/genui_view.rs:2360`이 `..Default::default()` 없이 5필드 리터럴로 생성하므로 `dc1-server-protocol`에서는 기존 5필드를 유지해 `desk-gpui` 빌드를 보존하고, 옵션별 `impact`·`pros`·`cons`는 `RoomActionProposalOptionWithClaims` / `OptionEvidenceClaims`(`RoomOwnerCard::parsed_action_options_with_claims()`, `parsed_option_claims()`)로 노출한다. 필드 역직렬화 실패는 그 필드만 빈 배열로 떨어뜨리고 옵션 파싱은 유지한다 |
| `GenUiOption` | `desk-protocol/src/genui.rs:567-578` | `impact`, `pros`, `cons: Vec<EvidenceClaim>` 추가. 실패 처리 동일 |
| `GenUiBlock` | `desk-protocol/src/genui.rs:820-881` | 접근자 `decision_evidence() -> CardEvidence`, `block_claims()` 추가. `options()`(`:1163-1168`)와 같은 컨테이너 순서(`content` → `payload`)로 읽는다 |

### 2.5 입력은 닫힌 스키마, 와이어는 열린 스키마

| 방향 | 규칙 |
|---|---|
| 에이전트 → 호스트 (입력) | 모든 객체에 `additionalProperties: false`. 서버가 `reject_unknown_keys`로 강제한다. 호스트 전용 필드(`origin`, `code`, `unverifiedOverflow`, `triangulation`)는 입력에서 허용하지 않는다 |
| 호스트 → 클라이언트 (저장·와이어) | 모든 신규 필드는 선택적 + `#[serde(default)]`, `deny_unknown_fields` 없음 |

### 2.6 Forward-extensible

- 미래의 선택 필드는 `EvidenceItem`·`EvidenceClaim`·`Recommendation`·`UnverifiedItem`·`CardTriangulation`·`CardEvidence`·옵션 객체 어디에나 `#[serde(default)]`로 추가할 수 있다. 구 클라이언트는 그 필드를 무시한다.
- 버전 필드를 두지 않는다. 필드 유무가 곧 능력 표시다.
- 입력 허용 키 목록은 필드를 추가하는 호스트 릴리스에서 함께 넓힌다.
- 저장 모드(§4.1)에서 모르는 `kind`는 버리지 않고 `kind` 문자열과 `note`만으로 표시한다.

## 3. 하위 호환성

### 3.1 원칙

1. 신규 필드는 전부 선택적이다.
2. 신규 필드가 없는 입력은 `options_json` 바이트가 오늘과 같다. 구 카드(기존 행)는 `evidence_json`이 `NULL`이며, **Q3=(b) 승인(2026-12-06, 룸 카드 한정)**에 따라 근거가 전혀 없는 새 룸 카드에는 호스트가 `evidence_json`에 `"{}"`를 기록해 구 카드(`NULL`)와 구분한다.
3. `options_json`은 JSON 배열 형태를 유지한다.
4. 구 카드(기존 행)는 신 클라이언트에서 오늘과 같이 렌더한다. 신 카드는 구 클라이언트에서 신규 필드만 빠진 채 오늘과 같이 렌더한다.

### 3.2 카드 수준 필드(`recommendation`, `unverified`, `triangulation`)의 저장 위치

| | S1: `options_json`을 `{ "options": [...], ... }` 객체로 변경 | S2: `evidence_json TEXT` 컬럼 신설 (**승인 2026-12-06**) | S3: 옵션 객체 안에 분산 (`recommended: true` 등) |
|---|---|---|---|
| 영향 범위 | `proposal_spec_to_db_insert`, `merge_card_option_params`(`bots_platform.rs:1521-1599`), 배열 형태를 쓰는 기존 시험(`af-desk-db/src/rooms.rs:4140`, Android `RoomOwnerCardsAndParityTest.kt`(저가치 단위 시험 정리로 삭제), iOS `RoomOwnerCardsAndParityTests.swift:118`) | 신규 마이그레이션 1개, `migrate.rs:698-735`의 `add_column_if_missing` 1건, `af-desk-db/src/rooms.rs` 4곳(`RoomActionProposalInsert`·`OwnerCardRecord`·`serialize_owner_card`·`insert_owner_card_tx`·`load_*`) | 옵션 타입만 |
| 장점 | 마이그레이션이 없다. GPUI·Web·Android·iOS 파서가 객체 형태를 이미 읽는다(§1.3) | `options_json` 배열이 유지된다. `merge_card_option_params`를 고치지 않는다(`:1528-1531`, `:1544-1591`). 기존 시험 형태가 유지된다. `migrate.rs:698-735`에 같은 방식의 선례가 있다. 모든 `SELECT`/`INSERT`가 컬럼명을 명시(`rooms.rs:734-737,754-757,1061-1065`)하므로 롤백이 안전하다. `dc2` `triangulation`도 같은 컬럼에 수용되어 추가 컬럼이 필요 없다 | 컬럼과 형태 변화가 없다 |
| 단점 | 현행 `merge_card_option_params`는 `Vec<Value>`만 파싱하므로(`:1528-1531`) 객체는 `None`이 된다. 서버 바이너리를 롤백하면 신 카드의 옵션 파라미터 병합이 깨진다 | 컬럼이 15개가 된다. DB 계층 4곳을 고친다 | D1의 카드 수준 `recommendation { optionId, reason, evidence[] }` 및 `dc2` `triangulation` 형태와 다르다. 옵션에 묶이지 않는 `unverified` 항목을 둘 자리가 없다 |

**승인 (2026-12-06): S2.** 롤백 시 구 서버가 배열만 읽는다는 관측(`bots_platform.rs:1528-1531`)과 배열 형태에 묶인 기존 시험 3건이 S1의 비용이다. 반면 `af-desk-db/src/rooms.rs:734-737,754-757,1061-1065`의 모든 SQL이 컬럼명을 명시하고 `p4_room_owner_cards` 컬럼 수 단정 시험이 0건임을 확인했으므로 S2는 롤백 안전하고 선례(`migrate.rs:698-735`)와 일치한다. S3은 D1·`dc2` 형태를 충족하지 못한다.

옵션별 `impact`·`pros`·`cons`는 `options_json`의 각 옵션 객체 안에 둔다.
- 근거: `serde_json::to_string(&spec.options)`(`room_runner.rs:3493-3502`)가 그대로 싣고, 4개 클라이언트와 `merge_card_option_params`(`bots_platform.rs:1544-1591`) 모두 옵션 객체의 추가 필드를 무시한다.
- 대안은 `evidence_json` 안에 `optionId` 키로 모으는 것이다. `options_json`이 완전히 불변이 되지만 렌더러가 id로 조인해야 하고, `optionId`가 자동 생성(`opt-{index+1}`, `agy_routing.rs:681-698`)될 때 입력 쪽 조인 오류가 생긴다.

마이그레이션 사양:
- 신규 디렉터리 `server-rs/crates/af-desk-db/migrations/<타임스탬프>_room_owner_card_evidence/migration.sql`
- 내용: `ALTER TABLE p4_room_owner_cards ADD COLUMN evidence_json TEXT;`
- `server-rs/crates/af-desk-db/src/migrate.rs:698-735`의 `p4_room_owner_cards` 블록에 `add_column_if_missing(conn, &mut card_cols, "p4_room_owner_cards", "evidence_json", "TEXT")?;` 1건을 추가한다.
- 실시간 이벤트: `create_p4_room_action_proposal_card`(`rooms.rs:2051-2060`)와 `commit_p4_room_bot_turn`(`:2315-2324`) 모두 `insert_owner_card_tx`가 `serialize_owner_card`로 만든 `card`를 그대로 `room.card_created`에 싣으므로 추가 배선 없이 `evidenceJson`이 실시간 전송된다. (`dc2`의 비동기 사후 갱신 이벤트 `room.card_updated`는 §13.2.3에 정의한다.)

### 3.3 호환 매트릭스

| 조합 | 결과 | 관측 근거 |
|---|---|---|
| 구 카드 → 신 GPUI | `evidenceJson`이 `null`/생략, 옵션에 주장 없음 → 근거 영역을 그리지 않는다 | §6.1 |
| 신 카드 → 구 GPUI | 옵션의 추가 필드와 카드의 `evidenceJson`을 무시한다 | `desk-protocol/src/rooms.rs:353-384`, `:413-483` |
| 신 카드 → Web | 추가 필드 무시, 오늘과 동일 | `bot-workspace.tsx:253-270`, `:738-785` |
| 신 카드 → Android | 추가 필드 무시, 오늘과 동일 | `DeskMappers.kt:671-742` |
| 신 카드 → iOS | 추가 필드 무시, 오늘과 동일 | `SurfaceDtos.swift:299-355`, `:1047-1115` |
| 신 GenUI 블록 → 구 GPUI | `GenUiOption`·`GenUiBlock`에 `deny_unknown_fields`가 없어 무시한다 | `genui.rs:567-578`, `:820-881` |
| 신 카드 → 서버 커밋 | `options_json`이 배열이고 `merge_card_option_params`는 `optionId`·`actionKind`·`params`만 읽는다 | `bots_platform.rs:1528-1531`, `:1544-1591` |

### 3.4 롤백

- 서버 바이너리 롤백: `options_json`이 배열이고 구 바이너리의 모든 `SELECT`/`INSERT`가 컬럼명을 명시(`af-desk-db/src/rooms.rs:734-737,754-757,1061-1065`)하므로 `evidence_json` 컬럼이 남아 있어도 정상 동작한다.
- 클라이언트 롤백: 신규 필드를 무시한다.

## 4. 호스트 검증 규칙

### 4.1 실행 지점과 구현 위치

"호스트"는 모델이 아닌 결정적 Rust 코드다. 정규화는 두 모드로 동작하는 순수 함수(IO 없음)다.

| 모드 | 입력 | 동작 |
|---|---|---|
| `AgentInput` | 에이전트가 쓴 JSON | §4.2~§4.6 전체. 닫힌 스키마 |
| `Stored` | 호스트가 저장한 JSON | 렌더 가드만. 유효 근거가 0개인 주장을 렌더 시점에 `unverified`로 취급한다. 알 수 없는 키는 무시하고, `origin`·`code`·`triangulation`은 보존하며, 모르는 `kind`는 유효로 본다 |

| 경로 | 지점 | 모드 |
|---|---|---|
| R, R' | `validate_action_proposal`(`agy_routing.rs:619-721`) 내부. 두 경로가 같은 함수를 지난다(`room_runner.rs:414-417`) | `AgentInput` |
| G1 | `POST /api/bots/:botId/genui` 핸들러(`bots_platform.rs:4609-4634`), 메모리 저장 직전 | `AgentInput` |
| G1 수신 | GPUI가 `GET`·WS로 받은 블록 | `Stored` |
| G2 | `parse_inline_a2ui_block`(`genui_view.rs:924-977`) 결과 | `AgentInput` 후 `Stored` |
| 룸 카드 수신 | GPUI `RoomOwnerCard` | `Stored` |

G2에는 서버 검증 지점이 없다(§1.3). 그래서 정규화 함수가 `desk-protocol`에도 있어야 한다. 관측 결과 `experiments/desk-gpui/Cargo.toml`은 독립 워크스페이스이고 `desk-protocol/Cargo.toml`에는 `server-rs/` 경로 의존이 없다(0건).

| | K1: 공용 크레이트 단일 구현 | K2: `af-desk-server`와 `desk-protocol` 각각 구현 + 공용 JSON 벡터 (**추천**) | K3: 서버만 구현 |
|---|---|---|---|
| 영향 범위 | 신규 크레이트 1개, 두 워크스페이스 `Cargo.toml`·`Cargo.lock` 변경 | 두 크레이트에 같은 순수 모듈 `decision_evidence.rs`, 공용 JSON 벡터 파일 1개 | `af-desk-server`만 |
| 장점 | 구현이 하나라 어긋날 수 없다 | 두 독립 워크스페이스의 `Cargo.lock`(`--locked`) 경계를 건드리지 않는다. 벡터 시험으로 동치성을 기계 검증한다 | 가장 작다 |
| 단점 | `experiments/desk-gpui`가 `server-rs` 밖 상대 경로 크레이트를 참조해야 해 독립 빌드·잠금 파일 관리가 얽힌다 | 규칙을 바꿀 때마다 두 곳을 고친다 | G2에 호스트 강제가 없다. 데스크 코어 세션은 G2가 유일한 관측 경로(`thread_pane.rs:6812-6853`)여서 D1 대상에서 빠진다 |

**추천: K2.** 두 워크스페이스가 현재 완전히 분리되어 있으므로(`experiments/desk-gpui/Cargo.toml`, `desk-protocol/Cargo.toml`) K2로 잠금 파일 결합을 피하면서 공용 JSON 벡터 시험(P10)으로 두 구현의 동치성을 고정한다. K3은 D1의 "모든 에이전트" 요건을 충족하지 못한다.

### 4.2 위반의 2단 분류

| 단 | 조건 | R (MCP) | R' (태그) | G1·G2 |
|---|---|---|---|---|
| **S-코어 (기존 카드 구조)** | `reason`·`options`·`actionKind`·`label`·`optionId`·`params` 및 최상위 비근거 허용 키 위반 | `Err(String)` → `isError: true`, 같은 턴 재호출 가능(`agy_routing.rs:1460-1483`) | 카드 폐기(현행 동작 유지, `room_runner.rs:414-417`) | 기존 GenUI 정책 유지 |
| **S-근거 (신규 근거 구조)** | 근거 하위 객체의 알 수 없는 키, 컨테이너 타입 불일치(`impact`가 배열이 아님 등), 에이전트 배열 개수 초과(예: `pros` 4개), 총 바이트 초과, 입력에 호스트 전용 키(`origin`·`code`·`unverifiedOverflow`·`triangulation`) 포함 | `Err(String)` → `isError: true`, 같은 턴 재호출 가능(`agy_routing.rs:1460-1483`) | **근거 축소 후 카드 보존 (추천, 아래 표)**: 근거 필드 전부 제거 + `unverified`에 `{ origin: "host", code: "evidence_rejected" }` 1건 기록, 카드 본체(`reason`·`options`)는 유지 | 근거 필드 전부 제거 후 `unverified`에 `{ origin: "host", code: "evidence_rejected" }` 1건 기록. 블록의 나머지는 오늘과 같이 렌더 |
| **E (근거·의미)** | 근거 항목의 kind별 규칙 위반, 주장에 유효 근거 0개, 추천 근거 0개, 추천 옵션 불일치 | 거부하지 않는다. 항목 제거 또는 이동 후 수락 | 동일 | 동일 |

- D1은 근거 없는 주장을 "호스트가 강제 이동"한다고 정했으므로 E단은 거부가 아니라 이동이다.
- **R'(태그 경로) S-근거 처리 대안 비교**:

| | R'-A: 카드 전체 무음 폐기 | R'-B: 근거 필드 축소 + `evidence_rejected` 기록, 카드 본체 보존 (**추천**) |
|---|---|---|
| 영향 범위 | `validate_action_proposal` 단일 모드 | `validate_action_proposal_with_mode(args, EvidenceStrictness::{RejectOnError, ShrinkEvidence})` |
| 장점 | R과 R'가 동일한 `Err` 분기 | `claude`/`codex` 태그 경로는 재시도 채널이 없어(`room_runner.rs:414-417`) 사소한 근거 개수 초과(예: `pros` 4개)로 사용자의 실행 카드 자체가 사라지는 UX 손실을 막는다. G1·G2와 동일한 축소 규칙을 공유한다 |
| 단점 | 재시도 없는 태그 경로에서 카드가 조용히 증발한다 | R(MCP, `isError` 재시도 가능)과 R'(재시도 불가) 사이에 S-근거 분기 1개가 생긴다 |

- **추천: R'-B.** MCP `R`만 `isError` 재시도 루프가 있으므로(`ADR-0011:67`) `R`에서는 S-근거를 거부해 같은 턴 수정을 유도하고, 재시도가 없는 `R'`·`G1`·`G2`는 근거만 축소·격리해 카드를 살린다. 코어 필드 오류(S-코어)는 `R'`에서도 기존대로 폐기한다. 이하 §4.3~§8에서 `S단`은 `S-근거`를 뜻한다.

### 4.3 정규화 알고리즘 (`AgentInput`)

순서는 고정이다.

1. **N1 구조 검사.** 허용 키 목록으로 `reject_unknown_keys`를 호출한다.
   - 최상위: 기존 5개(`agy_routing.rs:623`) + `recommendation`, `unverified` (`triangulation`은 입력 금지)
   - 옵션: 기존 5개(`:663-666`) + `impact`, `pros`, `cons`
   - 주장: `text`, `evidence`
   - 근거: `kind`, `path`, `line`, `lineEnd`, `command`, `output`, `metric`, `value`, `url`, `title`, `note`
   - 추천: `optionId`, `reason`, `evidence`
   - 미확인 항목: `text`, `optionId`, `field` (`origin`·`code`는 입력 금지)
   - 에이전트 배열 개수 상한(§5)을 넘으면 S단이다.
2. **N2 텍스트 정리.** 모든 문자열 필드를 기존 필드(`agy_routing.rs:627,632,677,700`)와 동일한 순서로 **`redact_clean_text` → `bounded_trimmed_text`**(`:587-617`)에 통과시킨다.
   - 반드시 마스킹을 먼저 수행하고 절삭한다(절삭이 시크릿 접두를 잘라 마스킹을 우회하는 것을 방지). `bounded_trimmed_text`는 앞뒤 공백을 제거하고 `max_chars`를 넘으면 `.chars().take(max_chars)`로 절삭하며 오류를 반환하지 않는다(`:611-617`).
   - 정리 후 `text`가 빈 주장은 버린다(`droppedClaims` 증가, 이동하지 않음).
   - `FORBIDDEN_TITLE_PHRASES`(`genui.rs:44-45`)를 대소문자 무시로 포함한 주장·추천 사유·미확인 항목은 이동하지 않고 버린다(§4.7).
3. **N3 근거 항목 검증.** §4.4 규칙을 어긴 항목은 버린다(`droppedEvidence` 증가). 해당 `kind`가 쓰지 않는 필드는 제거한다.
4. **N4 주장 이동.** 옵션 순서 → `impact`, `pros`, `cons` 순서 → 주장 인덱스 순서로 훑는다. 유효 근거가 0개인 주장은 원래 배열에서 빼고 `unverified`에 추가한다.
   - 형태: `{ text, optionId, field, origin: "host", code }`
   - `code`는 원래 근거가 없었으면 `no_evidence`, 있었지만 모두 버려졌으면 `invalid_evidence`다.
   - `impact`에도 같은 규칙을 적용한다. D1의 "확인되지 않은 주장은 `[미확인]` 목록에 분리" 항을 따른 것이다(**Q7=(a) 승인 2026-12-06**).
   - `dismiss` 옵션은 취소/닫기 동작이므로 `impact`·`pros`·`cons`가 비어 있어도 유효하다(단, 주장을 넣었다면 동일하게 근거 규칙을 적용한다).
5. **N5 추천 검증.** §4.5.
6. **N6 미확인 목록 합성.** 순서는 에이전트 항목(입력 순서, `origin: "agent"`) → N4 이동분 → N5 이동분이다.
   - 에이전트 항목의 `optionId`가 옵션에 없거나 `field`가 허용 값이 아니면 그 필드만 제거한다.
   - 합계가 `MAX_UNVERIFIED_ITEMS`를 넘으면 앞에서부터 상한까지만 남기고, 넘친 건수를 `unverifiedOverflow`에 기록한다.
7. **N7 총 바이트 검사.** 직렬화한 `options_json`과 `evidence_json`이 §5의 바이트 상한을 넘으면 S단이다.
8. **N8 결과.** 옵션, `Option<CardEvidence>`, 요약(`moved`, `droppedEvidence`, `droppedClaims`, 추천 상태)을 반환한다. 추천·미확인·삼각검증이 모두 비면 `CardEvidence`는 `None`이다.

정규화는 멱등이어야 한다. 정규화 결과를 `Stored` 모드로 다시 넣으면 결과가 같다.

MCP 경로의 현행 성공 문구(`agy_routing.rs:1475-1479`: `"Recorded action proposal card with {count} option(s). The host will execute any chosen option only after explicit owner confirmation."`) 끝에 요약 1줄을 덧붙인다.

```text
evidence_normalized moved=<n> dropped_evidence=<n> dropped_claims=<n> recommendation=<kept|none|removed:no_evidence|removed:option_mismatch>
```

### 4.4 근거 kind별 규칙

| kind | 유효 조건 |
|---|---|
| `file_line` | `path`: 비어 있지 않음, 저장소 상대 경로(선두 `/`·`~` 금지, `..` 세그먼트 금지, `://` 금지, 줄바꿈·NUL 금지). `line`: 정수 1 이상 `MAX_EVIDENCE_LINE` 이하. `lineEnd`: 있으면 `line` 이상 `MAX_EVIDENCE_LINE` 이하 |
| `command_output` | `command`와 `output`이 모두 정리 후 비어 있지 않음 |
| `measured_value` | `metric`과 `value`가 모두 정리 후 비어 있지 않음 |
| `link` | `url`이 `validate_readonly_web_url`(`agy_routing.rs:773-813`)의 조건을 통과: 최대 2048자, `http`/`https`만, URL 자격증명 금지, loopback·사설·링크로컬·로컬 호스트(`.localhost`, `.local`, `.internal`, `.ts.net`) 차단 |
| 그 밖의 값 | `AgentInput`에서는 무효. `Stored`에서는 유효(§2.6) |

- 절대 경로를 금지하는 이유는 사용자 홈 경로가 카드에 실리는 것을 막기 위함이다.
- 서버는 `validate_readonly_web_url`을 직접 호출한다. `desk-protocol` 쪽(K2)은 같은 조건을 구현하고 공용 벡터로 일치를 확인한다.

### 4.5 추천 처리

| 상황 | 처리 |
|---|---|
| 누락 | 카드를 수락한다. `recommendation` 없음. 호스트는 추천을 만들어 내지 않는다 |
| `optionId` 불일치 (자동 부여 id `opt-1`.. 포함한 정규화 후 옵션 id 집합에 없음) | `recommendation` 제거. `reason`을 `unverified`로 이동: `{ text: reason, field: "recommendation", origin: "host", code: "option_mismatch" }`, `optionId` 생략 |
| 유효 근거 0개 | `recommendation` 제거. `reason`을 `unverified`로 이동: `{ text: reason, optionId, field: "recommendation", origin: "host", code: "no_evidence" }` |
| `reason`이 정리 후 빈 값 | `recommendation` 제거, 이동 없음 |
| 옵션 없는 GenUI 블록 (`form`, 향후 `ask_approval`·`ask_form`) | **Q2-A 확정:** `recommendation`을 허용하지 않는다. 호스트가 `recommendation`을 제거하고 사유를 `unverified`로 이동: `{ text: reason, field: "recommendation", origin: "host", code: "option_mismatch" }`, `optionId` 생략 |

- 클라이언트가 자동으로 붙이는 `dismiss` 옵션(`genui_view.rs:2339-2371`)은 서버 옵션 집합에 없다. 입력에 `dismiss` 옵션이 없는데 그것을 추천하면 불일치다.

| | P-A: 카드 전체 거부 | P-B: 추천 제거 + 사유를 `unverified`로 이동 (**추천**) | P-C: 추천 유지 + "미확인 추천" 표시 |
|---|---|---|---|
| 영향 범위 | `validate_action_proposal`의 오류 분기 | 정규화 N5, `unverified` 목록 | 정규화, 렌더러에 추천 상태 1종 추가 |
| 장점 | MCP 경로는 `isError`로 같은 턴에 고칠 기회가 있다(`ADR-0011:67`) | 카드가 항상 살아남는다. 두 룸 경로가 같은 동작을 한다. 주장 이동 규칙과 같은 원리다 | 에이전트의 의도가 보인다 |
| 단점 | 태그 경로는 재시도가 없어 카드가 조용히 사라진다(`room_runner.rs:414-417`). G 경로도 재시도 채널이 없다 | MCP 경로에서 에이전트가 고칠 기회가 없다(성공 시 1턴 1회 기록, `agy_routing.rs:69-70`). 요약 1줄로만 알린다 | 근거 없는 추천이 옵션 위에 표시된다. D1의 추론 금지와 어긋난다 |

**추천: P-B.** 관측된 4개 진입 경로 중 재시도가 가능한 곳은 MCP 하나뿐이다. 경로별로 동작을 나누면 시험과 설명이 두 배가 된다.

### 4.6 시크릿 마스킹

- R, R', G1: 모든 신규 문자열 필드가 `redact_clean_text`를 지난다(N2). `command_output.output`이 주된 위험 필드다.
- `params`는 기존대로 `redact_json_value`를 지난다(`agy_routing.rs:702-706`).
- G2: `desk-protocol`은 `af_redact`에 의존하지 않는다(`desk-protocol/Cargo.toml`). 룸 메시지는 저장 전 `redact_parsed_room_response`(`room_runner.rs:507-515`)를 지나지만, 1:1 봇과 세션의 모든 메시지 저장 경로가 저장 전 `af_redact`를 거치는지는 `[미확인]`이다(§11 U8). I3 착수 전 확인하며, 누락 경로가 있으면 서버 저장 시점 마스킹을 보완한다.

### 4.7 스푸핑 방지

| 위협 | 방어 |
|---|---|
| 에이전트가 `origin: "host"`·`code`·`triangulation`을 직접 써서 호스트 판정을 흉내 | 입력 허용 키가 아니므로 S단 거부/축소. G2에서도 `AgentInput`을 먼저 적용한다 |
| 주장 본문으로 호스트 검증 문구를 흉내 | `FORBIDDEN_TITLE_PHRASES` 포함 항목을 버린다(N2). 렌더러는 근거 영역 머리에 "에이전트 제시 근거 · 호스트는 형식만 확인" 안내를 고정 표시한다 |
| 근거가 "검증됨"/"확신"/"정답"으로 읽힘 | 렌더러는 근거에 `done` 톤·체크 글리프를 쓰지 않고, `dc2` 문구는 "합의"·"갈림"·"교차 확인 실패"로 제한한다(§6.3, §13.4) |
| 인라인 JSON 폼 | 기존 거부 유지(`genui_view.rs:973-975`). 본 설계는 이 분기를 건드리지 않는다 |
| 링크로 추적·사설망 접근 | `link`는 1차에서 텍스트로만 표시한다. 호스트는 조회하지 않고 파비콘과 미리보기를 그리지 않는다(`GENUI_PRIVACY_REJECTED_KINDS`, `genui.rs:28-33`) |
| 승인 모방 | `is_policy_allowed()`(`genui.rs:1087-1129`)와 `GENUI_FORBIDDEN_KINDS`(`:36-42`)를 그대로 둔다 |
| 결정 도구 조기 호출 | `drawn_too_early_answer`(`genui.rs:345-351`)를 그대로 둔다 |

- `FORBIDDEN_LABEL_WORDS`(`genui.rs:44`)는 주장 본문에 적용하지 않는다. 목록에 "확인"이 있어 `[미확인]` 문맥의 일반 문장이 걸린다.
- 룸 카드는 현재 에이전트의 `label`을 덮어쓰고 `kind.display_label()`을 표시한다(`genui_view.rs:2352`, `:2654`). 근거 영역은 에이전트가 쓴 문장이 그대로 보이는 면적을 넓히므로 위 고정 안내가 필수다.

## 5. 상한

모두 2026-12-06 승인된 확정값이다(§12 Q5). 상수는 `decision_evidence` 모듈에 둔다.

| 상수 | 값 | 대상 | 초과 처리 |
|---|---|---|---|
| `MAX_CLAIMS_PER_LIST` | 3 | 옵션당 `impact`, `pros`, `cons` 각각 | S단 |
| `MAX_EVIDENCE_PER_CLAIM` | 2 | 주장당 근거 | S단 |
| `MAX_CLAIM_TEXT_CHARS` | 200 | 주장 `text`, 미확인 `text` | 절삭(`bounded_trimmed_text`) |
| `MAX_RECOMMENDATION_REASON_CHARS` | 300 | `recommendation.reason` | 절삭 |
| `MAX_RECOMMENDATION_EVIDENCE` | 3 | 추천 근거 | S단 |
| `MAX_AGENT_UNVERIFIED_ITEMS` | 8 | 에이전트가 올린 `unverified` | S단 |
| `MAX_UNVERIFIED_ITEMS` | 24 | 정규화 후 `unverified` 합계 | 절삭 + `unverifiedOverflow` |
| `MAX_EVIDENCE_PATH_CHARS` | 256 | `path` | E단(항목 제거) |
| `MAX_EVIDENCE_LINE` | 1_000_000 | `line`, `lineEnd` | E단 |
| `MAX_EVIDENCE_COMMAND_CHARS` | 200 | `command` | 절삭 |
| `MAX_EVIDENCE_OUTPUT_CHARS` | 400 | `output` | 절삭 |
| `MAX_EVIDENCE_METRIC_CHARS` | 120 | `metric` | 절삭 |
| `MAX_EVIDENCE_VALUE_CHARS` | 120 | `value` | 절삭 |
| (기존) | 2048 | `url` (`agy_routing.rs:773-813`) | E단 |
| `MAX_EVIDENCE_TITLE_CHARS` | 120 | `title` | 절삭 |
| `MAX_EVIDENCE_NOTE_CHARS` | 160 | `note` | 절삭 |
| `MAX_OPTIONS_JSON_BYTES` | 32 * 1024 | 직렬화한 `options_json` | S단 |
| `MAX_EVIDENCE_JSON_BYTES` | 16 * 1024 | 직렬화한 `evidence_json` | S단 |
| `MAX_BLOCK_EVIDENCE_BYTES` | 32 * 1024 | GenUI 블록의 근거 필드 합계 | S단(`evidence_rejected`) |
| `MAX_BLOCK_CLAIMS` | 54 | GenUI 블록의 주장 총수(`choice_list`에 기존 옵션 수 상한 없음) | S단(`evidence_rejected`) |
| `EVIDENCE_OUTPUT_DISPLAY_LINES` | 6 | `output` 표시 줄 수(렌더 전용) | 초과분 `…` 표시 |

기존 상한은 유지한다: `reason` 200자(`:627`), `prompt` 500자(`:632`), `label` 120자(`:677`), `optionId` 64자(`:681-698`), `description` 300자(`:700`), 옵션 6개(`:57`), 요청 본문 64 KiB(`:48`).

계산값(실측 아님):
- 카드당 최대 주장 수: 6 × 3 × 3 = 54. 최대 근거 항목 수: 54 × 2 + 3 = 111.
- 필드별 상한만으로는 총량이 묶이지 않는다. `link` 근거 1개가 최대 2048 + 120 + 160 = 2328자이고, 주장 54개가 각각 2개씩 실으면 25만 자를 넘는다. 그래서 바이트 상한이 따로 필요하다.
- `MAX_OPTIONS_JSON_BYTES` + `MAX_EVIDENCE_JSON_BYTES` = 48 KiB로 `MAX_REQUEST_BODY_BYTES`(64 KiB)보다 작다. 태그 경로(`room_runner.rs:406-463`)에는 별도 본문 크기 제한이 없으나 N7이 저장 크기를 묶는다.

## 6. GPUI 렌더링

### 6.1 적용 지점과 모듈 경계 (안 A-1 승인 반영)

| 렌더러 | 위치 | 추가 |
|---|---|---|
| `render_room_action_proposal_card_inner` | `genui_view.rs:2435-2734` | `evidence_decision_card` 호출 1~2줄(추천 요약, 옵션별 근거 영역, 미확인 섹션, `dc2` 삼각검증 영역) |
| `render_choice_list_body` | `genui_view.rs:1166-1248` | 같은 호출 |
| 옵션 없는 결정 블록 | `GenUiFrame` 본문(`genui_view.rs:665-792`) | 블록 수준 근거 영역, 미확인 섹션 |

- 구 카드(`evidenceJson`이 `null`/생략이고 옵션에 주장 없음)는 아무것도 추가로 그리지 않는다. 요소 트리가 오늘과 같아야 한다. 근거 없는 새 룸 카드(`evidenceJson`이 `"{}"`이고 주장·추천·미확인·삼각검증이 모두 비어 있음)는 **Q3=(b) 승인(2026-12-06)**에 따라 `"근거 미제시"` 1행을 표시한다.
- **신규 클린 모듈 (`approved-2026-12-06-b.md:8`):** 신규 렌더링 함수는 전부 **`experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs`**에 두고 `main.rs`(이미 `rustfmt` 0 B clean)에 `mod evidence_decision_card;`로 선언한다. 신규 파일은 기준선 항목이 없으므로 `gpui-direct-design-value` 0건이 강제된다. `genui_view.rs`에는 최소 호출 줄만 추가한다.
- **`bots_pane.rs` 미수정 (`approved-2026-12-06-b.md:9`):** 1차 `dc1-gpui`에서 `bots_pane.rs`를 건드리지 않는다. `bots_pane.rs:10894-10909`·`:9812`·`:16448`은 이미 `RoomOwnerCard`·`GenUiBlock`을 그대로 `genui_view.rs`에 전달한다.
- 출처 배너(`room_action_proposal_banner` `:2216-2226`, `genui_provenance_banner` `:549-558`)는 그대로 둔다.

### 6.2 배치 순서

1. 기존 머리(배너, `prompt`/제목)
2. 추천 요약 블록 (`recommendation`이 있을 때) 및 `dc2` 삼각검증 배지/요약(`triangulation`이 있을 때, §13.4)
3. 옵션 목록. 각 옵션 아래에 근거 영역: `영향 범위` → `장점` → `단점`
4. `[미확인]` 섹션 (`unverified`가 있을 때)
5. 기존 동작 컨트롤 (및 `dc2` 수동 모드일 때 `"교차 확인"` 버튼)

추천된 옵션의 라벨 옆에 `추천` 배지를 둔다. 룸 카드의 옵션 라벨은 현행대로 `kind.display_label()`이다(`genui_view.rs:2654`).

### 6.3 토큰 매핑

`design_tokens.rs`는 `b3cdf1d0c`에서 삭제되어 존재하지 않는다. 값은 전부 `experiments/desk-gpui/crates/desk-gpui/src/theme.rs` 토큰만 참조한다(`px(space::S2U)`, `text_size(px(type_scale::XS2))`, `line_height(px(type_scale::LH_XS2))`, `rounded(px(radius::SM))`).

| 요소 | 간격·모서리 | 글자 | 색·표면 (`theme.rs` 검증 시그니처) |
|---|---|---|---|
| 근거 영역 컨테이너 | 위 여백 `space::S2U`, 섹션 사이 `space::S1_5U` | | |
| 고정 안내 "에이전트 제시 근거 · 호스트는 형식만 확인" | 아래 여백 `space::S1U` | `type_scale::XS3` / `LH_XS3` | `rgb(palette.fg3)` |
| 섹션 라벨 (`영향 범위`, `장점`, `단점`) | | `type_scale::XS2` / `LH_XS2` | `rgb(palette.fg3)` |
| 주장 행 | 글리프와 본문 사이 `space::S1_5U`, 행 사이 `space::S1U` | `type_scale::UI` / `LH_UI`, `type_scale::FONT_SANS` | 본문 `rgb(palette.fg2)` |
| 주장 글리프 | | `type_scale::UI` | 영향 범위 `◇` `rgb(palette.fg3)`, 장점 `+` `rgb(palette.diff_add)`, 단점 `−` `rgb(palette.diff_del)` |
| 근거 행 컨테이너 | 왼쪽 들여쓰기 `space::S3U`, 안쪽 가로 `space::S2U`·세로 `space::S1U`, `radius::SM` | | `well_surface(palette)` (`theme.rs:846`) |
| 근거 kind 칩 (`파일`, `명령`, `실측`, `링크`) | | | `neutral_chip(palette, label)` (`theme.rs:875`) |
| 근거 본문 | 칩과 사이 `space::S1_5U` | `type_scale::XS2` / `LH_XS2`, `MONO_FONT_FAMILY` | `rgb(palette.fg2)` |
| 근거 `note`, 링크 `title` | | `type_scale::XS2` / `LH_XS2`, `type_scale::FONT_SANS` | `rgb(palette.fg3)` |
| 추천 요약 블록 | 안쪽 `space::S2_5U`, `radius::MD`, 아래 여백 `space::S3U`, 테두리 `border_1`(E3) | 사유 `type_scale::UI` / `LH_UI` | 배경 `palette.tint_bg(palette.ember)` (`:633`), 테두리 `palette.tint_border(palette.ember)` (`:641`), 사유 `rgb(palette.fg)` |
| `추천` 배지 | `radius::PILL`, 안쪽 가로 `space::S1_5U` | `type_scale::XS2` / `LH_XS2` | 배경 `palette.tint_bg(palette.ember)`, 테두리 `palette.tint_border(palette.ember)`, 글자 `rgb(palette.fg)` |
| `[미확인]` 섹션 | 위 여백 `space::S3U`, 위 구분선 `border_t_1`(E3), 항목 사이 `space::S1_5U` | | 구분선 `rgba(palette.line)` |
| `[미확인]` 머리 | | | `dashed_unfilled_pill(palette, "?", "[미확인]")` (`theme.rs:957`) |
| 미확인 항목 본문 | | `type_scale::UI` / `LH_UI` | `rgb(palette.fg3)` |
| 미확인 항목 출처 칩 (`<옵션 라벨> · 장점` 등) | | | `neutral_chip(palette, label)` (`theme.rs:875`) |
| `dc2` 결과 배지 (`합의` / `갈림` / `교차 확인 실패`) | | | `status_pill(palette, ...)` (`:943`): `합의` → `StatusTone::Human`(체크 글리프 미사용), `갈림` → `StatusTone::Needs`, `교차 확인 실패` → `dashed_unfilled_pill(palette, "!", "교차 확인 실패")`; `same_provider`는 `neutral_chip(palette, "같은 프로바이더 확인")` 동반 |

표시 형식:

| kind | 형식 |
|---|---|
| `file_line` | `path:line` 또는 `path:line-lineEnd` |
| `command_output` | 첫 줄 `$ command`, 이어서 `output`을 `EVIDENCE_OUTPUT_DISPLAY_LINES`줄까지. 넘으면 마지막 줄에 `…` |
| `measured_value` | `metric = value` |
| `link` | `title`(있으면) 다음 줄에 `url`. 텍스트 표시만 |
| 모르는 kind | `kind` 문자열 + `note` |

미확인 항목 뒤 표기: `invalid_evidence` → `(근거 형식 오류)`, `option_mismatch` → `(추천 대상 옵션 없음)`, `evidence_rejected` → `(근거 구조 오류로 전체 제외)`. `unverifiedOverflow > 0`이면 마지막에 `외 n건`.

규칙:
- 장점·단점은 색만으로 구분하지 않는다. 섹션 라벨과 글리프가 함께 있다.
- 근거와 `dc2` 합의 배지에는 `palette.done`과 체크 글리프(`✓`)를 쓰지 않는다.
- 신규 파일 `evidence_decision_card.rs`에서는 `space::legacy`, `type_scale::legacy`를 쓰지 않는다(`ADR-0008:80`). (예외: 기존 `genui_view.rs` 선행 포맷 PR `dc1-genui-fmt`의 픽셀 동일 치환만 §6.7 승인 규칙을 따른다.)
- `EVIDENCE_OUTPUT_DISPLAY_LINES: usize = 6`은 `desk-protocol::decision_evidence`에 둔다(`ADR-0008:84` P2는 P1/P3 인자로 쓰이는 지역 상수만 검사하므로 공용 `usize`는 대상 외).
- 문서·코드·픽스처 문자열에 외부 경쟁·참고 제품명을 쓰지 않는다(`ADR-0008` §4).

### 6.4 다크/라이트

색은 전부 `ThemePalette` 필드와 헬퍼를 거치므로 `DARK_PALETTE`와 `LIGHT_PALETTE`(`theme.rs:415-609`)가 자동 적용된다. 테마 분기 코드를 쓰지 않는다.

### 6.5 좁은 폭

- 모든 텍스트 컨테이너는 `w_full` + `min_w_0`(E2)이고 본문은 줄바꿈한다.
- 칩과 본문이 한 줄에 들어가지 않으면 `flex_wrap`으로 다음 줄로 내려간다.
- 대칭 패딩(`|top_padding - bottom_padding| <= 1.5px`, `ADR-0001`)을 유지한다.
- 공백 없는 긴 경로·URL의 실제 줄바꿈 동작은 `[미확인]`이다(§11 U20). `LongText` 픽스처의 `L01`·`L03` 실측으로 판정한다.
- v1은 접기 상태가 없다. 높이는 §5의 개수 상한으로만 묶인다.

### 6.6 린트·기준선

- 추가·수정하는 모든 줄에서 `gpui-direct-design-value` P1·P2·P3·P4가 0건이어야 한다(`ADR-0008` §3.2). 허용 예외는 E1~E5뿐이다.
- `experiments/desk-gpui/design-token-baseline.json`의 `genui_view.rs` 기준선(`P1: 34, P2: 2, P3: 0, P4: 99`)은 `dc1-genui-fmt`에서 정확히 10건 줄고(`P1: 31, P2: 2, P3: 0, P4: 92`), `dc1-gpui`에서 절대 올라가면 안 된다.
- 판정은 눈대중이 아니라 갤러리 실측(§8.4)이다.

### 6.7 GPUI `rustfmt` / Stage 2 블로커 결정 (`dc1-genui-fmt`, 안 A-1 사용자 승인 2026-12-06)

#### 관측 근거 (실측, 기준 `origin/main` `b6d2ae148`, `rustfmt 1.8.0-stable`)

임시 분리 워크트리에서 파일별 `rustfmt --edition 2024 < file`(CI 3단계 `tools/check-adr-ci.sh:82`와 동일)을 적용하고 `af-adr-lint --base b6d2ae148 --check-manifests --check-design-tokens`를 실행한 실측 결과다(원본 결정 파일: `/tmp/af-handover/decisions/dc1-gpui-rustfmt.md`).

| 파일 | `stdin` `rustfmt --check` (B) | 파일 인자 `rustfmt --check` (B) | 포맷 `git diff --numstat` | 포맷 후 `stdin` (B) | `design-token-baseline.json` 현행 | 포맷으로 노출되는 Stage 2 위반 |
|---|---:|---:|---|---:|---|---|
| `desk-gpui/src/genui_view.rs` | `18,943` | `21,147` | `+166 / -132` | `0` | `:26` `P1:34, P2:2, P3:0, P4:99` (계 135) | **10건** (`gpui-direct-design-value`: P1 3건, P4 7건; 타 규칙 0건) |
| `desk-gpui/src/bots_pane.rs` | `21,988` | `24,313` | `+136 / -117` | `0` | `:11` `P1:885, P2:27, P3:0, P4:19` (계 931) | **1건** (`gpui-direct-design-value`: P1 1건 `:12805 px(32.0)`) |
| `desk-gpui/src/main.rs` | `0` | — | — | `0` | — | 0건 (이미 clean) |
| `desk-gpui/src/gallery/{registry,fixtures/mod}.rs` | `0` | — | — | `0` | — | 0건 (이미 clean) |
| `desk-protocol/src/rooms.rs` | `7,072` | — | `+48 / -27` | `0` | 대상 외 | **0건** (`lint_rc=0`) |
| `desk-protocol/src/genui.rs` | `4,888` | — | `+38 / -26` | `0` | 대상 외 | **0건** (`lint_rc=0`) |
| `af-desk-server/src/agy_routing.rs` | `7,037` | — | `+50 / -31` | `0` | 대상 외 | **0건** (`lint_rc=0`) |

- `genui_view.rs:2737`과 `bots_pane.rs:19995`에는 인라인 `mod tests {`만 있으며 외부 하위 모듈 `mod foo;` 선언은 없다. 다만 스탠딩 규칙에 따라 포맷은 항상 stdin 모드로만 실행한다.
- **`genui_view.rs` 노출 10건 전수** (`token_codemod/scan.rs:89-139`, `theme.rs:202-357` 대조):
  1. `render_form_body` (`genui_view.rs:1056-1094`, 포맷 후 `:1058-1090`, 8건):
     - `:1056` P4 `.gap_2()` (`8.0px`) → `gap(px(space::S2U))` (`theme.rs:206`, 0px 차이)
     - `:1059` P4 `.text_xs()` (`12.0px`, `scan.rs:132`) → `text_size(px(type_scale::legacy::T12))` (`theme.rs:354`, 0px 차이, 승인된 픽셀 동일 치환)
     - `:1081` P4 `.gap_1p5()` (`6.0px`) → `gap(px(space::S1_5U))` (`theme.rs:205`, 0px 차이)
     - `:1085` P1 `.min_h(px(34.0))` → `theme.rs`에 치수 상수(`34.0`, `ADR-0008:76` 허용) 추가(0px 차이)
     - `:1086` P4 `.px_3()` (`12.0px`) → `px(px(space::S3U))` (`theme.rs:208`, 0px 차이)
     - `:1087` P4 `.py_1p5()` (`6.0px`) → `py(px(space::S1_5U))` (`theme.rs:205`, 0px 차이)
     - `:1090` P4 `.rounded_md()` (`6.0px`, `scan.rs:125`) → `theme.rs`에 6.0 반경 상수 추가(0px 차이, 승인된 픽셀 동일 치환; 단 `theme.rs:271-279,1261`의 `RADIUS_SCALE` 7원소 단언을 깨지 않도록 `radius::legacy` 또는 별도 치수 모듈에 배치)
     - `:1094` P4 `.text_sm()` (`14.0px`, `scan.rs:133`) → `text_size(px(type_scale::BODY))` (`theme.rs:334`, 0px 차이)
  2. `render_room_action_proposal_card_inner` (`genui_view.rs:2454-2465`, 포맷 후 `:2457, :2467`, 2건):
     - `:2454` P1 `.gap(px(10.0))` → `gap(px(space::S2_5U))` (`theme.rs:207`, 0px 차이)
     - `:2465` P1 `.min_w(px(160.0))` → `theme.rs`에 치수 상수(`160.0`, `ADR-0008:76` 허용) 추가(0px 차이)
- **`bots_pane.rs` 노출 1건**: `:12805` P1 `.size(px(32.0))` → `size(px(space::S7U))` (`theme.rs:213`). 단 안 A-1에서는 `bots_pane.rs`를 수정하지 않는다.
- **Lane 2 비차단 확인**: `agy_routing.rs`·`desk-protocol/src/{rooms,genui}.rs`는 포맷 시 Stage 2 위반 0건이며 나머지 Lane 2 대상 파일은 이미 `0 B` clean이다.

#### 대안 비교 및 승인 결과

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **안 A-1 (추천·승인):** `genui_view.rs`만 선행 포맷 PR(`dc1-genui-fmt`)로 정리 + 노출 10줄 픽셀 동일 토큰 치환(`-10` 래칫), `dc1-gpui`는 신규 클린 모듈 `evidence_decision_card.rs` + `genui_view.rs` 최소 호출 + 갤러리 픽스처(`bots_pane.rs` 미수정) | `genui_view.rs` (`+166/-132` + 10줄), `theme.rs`(치수 상수 `34.0`·`160.0` 및 필요 시 `6.0` 반경), `design-token-baseline.json` (`genui_view.rs` `-10`) | 노출량이 10줄뿐이고 전부 픽셀 동일 치환 가능(시각 diff 0). `bots_pane.rs`(23,955줄) 미수정으로 충돌·리뷰 면적 최소화. CI Stage 2·3 무완화, `REVIEW.md` §7 원자적 PR 분리 충족 | Lane 1에 소형 선행 PR 1건 추가(`design-token-baseline.json` 리베이스 필수). `bots_pane.rs`의 `room_link_handler`·`on_select_choice` 연동은 후속으로 남음 |
| **안 A-2:** `genui_view.rs`(10줄) + `bots_pane.rs`(1줄: `:12805 px(32.0)`) 둘 다 선행 포맷·치환 | 안 A-1 + `bots_pane.rs` (`+136/-117` + 1줄), 기준선 `bots_pane.rs` `-1` | `bots_pane.rs` 노출량도 1줄뿐(`space::S7U` 0px 차이)이며 링크 열기·`on_select_choice` 즉시 배선 가능 | 23,955줄 파일 포맷 커밋이 Lane 1에 추가되고 1차 범위 확대 |
| **안 B:** `dc1-gpui`를 Lane 1 5번(`T1-b` 33개 dirty 파일 전체 정리) 뒤로 연기 | `dc1-gpui` 착수 지연(`bots_pane.rs` 931건·`genui_view.rs` 135건 포함 33파일) | T1-b dirty 계획 이전 부분 포맷 없음 | 10줄 블로커 때문에 사용자 가시 기능을 대규모 배치 뒤로 지연, 승인된 Lane 1 순서 역전 |
| **안 C (기각):** CI Stage 3(`rustfmt`) 또는 Stage 2(`gpui-direct-design-value`) 완화·예외 | `tools/check-adr-ci.sh:79-91` 또는 `af-adr-lint` | 선행 포맷 생략 가능 | CI·기준선·정책 약화 금지(`README.md:11`, `ADR-0008:72`) 정면 위반 |

**사용자 결정 (2026-12-06, `approved-2026-12-06-b.md:3-15`):** **안 A-1 승인.**
1. 선행 PR `dc1-genui-fmt`: `genui_view.rs` stdin `rustfmt` + 노출 10줄 토큰 치환(`34.0`·`160.0` 치수 상수 `theme.rs` 추가, `.text_xs()` → `type_scale::legacy::T12`, `.rounded_md()` → 필요 시 `6.0` 반경 상수로 픽셀 동일 유지 및 선택 보고), `genui_view.rs` 기준선 정확히 `-10`, `sh tools/gallery-gate.sh --only '*'` 시각 diff 0건 증명.
2. `dc1 GPUI`: `evidence_decision_card.rs`(신규 클린 모듈, `main.rs` 선언) + `genui_view.rs` 최소 호출 + 갤러리 픽스처. **`bots_pane.rs`는 수정하지 않는다.**
3. Lane 1 순서: `fb1 → T1-b(b) → G2 badge → dc1-genui-fmt → dc1 GPUI → dirty-33` (단, 진행 중인 Lane 1 슬라이스가 `genui_view.rs`와 `theme.rs`를 건드리지 않을 때만 `dc1-genui-fmt` 병렬 가능; 아니면 순차 유지).

## 7. 프롬프트·도구 스키마 텍스트

현행 룸·1:1 봇·PM/Orchestrator 시스템 프롬프트(`room_runner.rs:49,969-978`, `bot_chat_runner.rs:155`, `session_runner.rs:537-576`)가 모두 영어 지침(한국어 응답 유도 포함)이므로 추가 지침 상수도 영어로 통일한다.

프롬프트는 유도일 뿐이고 강제는 §4의 코드가 한다. 모든 문구는 `af-desk-server`의 상수 한 곳(`decision_evidence` 모듈)에 두어 한 번에 걷어낼 수 있게 한다(`ADR-0002` §2.3).

### 7.1 공용 안내 상수

`DECISION_EVIDENCE_GUIDANCE`:

```text
Decision cards: when you offer the owner a choice, give every option `impact` (what it touches), `pros`, and `cons` as short claims, and attach `evidence` to each claim. Evidence is exactly one of: `file_line` (repo-relative `path` + `line`), `command_output` (`command` + its actual `output`), `measured_value` (`metric` + measured `value`), `link` (public https `url`), `conversation_ref` (`quote`: the owner's exact words from this conversation; add `messageId` only if you saw it in the conversation record, otherwise omit it). Write only claims you can attach evidence to; list everything else under card-level `unverified`. A claim you could not back with evidence belongs in the card-level `unverified` list, not in `impact`/`pros`/`cons`; the host moves any claim without valid evidence there and shows it as [미확인]. Add one card-level `recommendation` {optionId, reason, evidence} only when you have evidence for it; otherwise omit it. Leave `origin`, `code`, and `triangulation` to the host: the host sets `origin` and `code` while it normalizes your card, and sets `triangulation` only when it runs a cross-check.
```

### 7.2 룸 MCP: `propose_next_actions` 도구 정의

`propose_next_actions_tool_definition()`(`agy_routing.rs:333-377`)에 추가한다. `oneOf`, `anyOf`, `allOf`, `if`, `$ref`를 쓰지 않는다(`ADR-0011:91`). 아래 근거 항목 스키마는 Rust 헬퍼 하나가 만들어 각 자리에 인라인으로 넣는다.

근거 항목 스키마:

```json
{
  "type": "object",
  "properties": {
    "kind": { "type": "string", "enum": ["file_line", "command_output", "measured_value", "link", "conversation_ref"], "description": "file_line needs path+line; command_output needs command+output; measured_value needs metric+value; link needs url; conversation_ref needs quote (the owner's exact words from this conversation; add messageId only if you saw it in the conversation record, otherwise omit it)." },
    "path": { "type": "string", "maxLength": 256, "description": "file_line: repo-relative path. No absolute paths, no '..'." },
    "line": { "type": "integer", "minimum": 1, "maximum": 1000000, "description": "file_line: first line." },
    "lineEnd": { "type": "integer", "minimum": 1, "maximum": 1000000, "description": "file_line: optional last line, >= line." },
    "command": { "type": "string", "maxLength": 200, "description": "command_output: the command you actually ran." },
    "output": { "type": "string", "maxLength": 400, "description": "command_output: excerpt of its actual output." },
    "metric": { "type": "string", "maxLength": 120, "description": "measured_value: what was measured." },
    "value": { "type": "string", "maxLength": 120, "description": "measured_value: the measured value with unit." },
    "url": { "type": "string", "maxLength": 2048, "description": "link: public http(s) URL without credentials." },
    "title": { "type": "string", "maxLength": 120, "description": "link: optional title." },
    "note": { "type": "string", "maxLength": 160, "description": "Optional short note." },
    "messageId": { "type": "string", "maxLength": 64, "description": "conversation_ref: optional. Use only an id you saw in the conversation record; omit it when unsure, the host fills it." },
    "quote": { "type": "string", "minLength": 6, "maxLength": 200, "description": "conversation_ref: exact words the owner wrote, 6 to 200 characters." }
  },
  "required": ["kind"],
  "additionalProperties": false
}
```

주장 스키마 (`impact`·`pros`·`cons`의 `items`):

```json
{
  "type": "object",
  "properties": {
    "text": { "type": "string", "minLength": 1, "maxLength": 200 },
    "evidence": { "type": "array", "maxItems": 2, "items": "<근거 항목 스키마>" }
  },
  "required": ["text"],
  "additionalProperties": false
}
```

`evidence`를 `required`에 넣지 않는다. 근거 없는 주장은 스키마에서 막지 않고 호스트가 이동한다(D1).

`options.items.properties`에 추가:

```json
{
  "impact": { "type": "array", "maxItems": 3, "items": "<주장 스키마>", "description": "What this option touches. Each claim needs evidence or it is moved to unverified." },
  "pros": { "type": "array", "maxItems": 3, "items": "<주장 스키마>", "description": "Advantages. Each claim needs evidence or it is moved to unverified." },
  "cons": { "type": "array", "maxItems": 3, "items": "<주장 스키마>", "description": "Disadvantages. Each claim needs evidence or it is moved to unverified." }
}
```

최상위 `properties`에 추가:

```json
{
  "recommendation": {
    "type": "object",
    "properties": {
      "optionId": { "type": "string", "description": "Must equal an optionId in options. If you omit optionId on options, they are opt-1, opt-2, ... in order." },
      "reason": { "type": "string", "minLength": 1, "maxLength": 300 },
      "evidence": { "type": "array", "maxItems": 3, "items": "<근거 항목 스키마>" }
    },
    "required": ["optionId", "reason"],
    "additionalProperties": false,
    "description": "Optional. Removed by the host if optionId matches no option or evidence is missing."
  },
  "unverified": {
    "type": "array",
    "maxItems": 8,
    "items": {
      "type": "object",
      "properties": {
        "text": { "type": "string", "minLength": 1, "maxLength": 200 },
        "optionId": { "type": "string" },
        "field": { "type": "string", "enum": ["impact", "pros", "cons", "recommendation"] }
      },
      "required": ["text"],
      "additionalProperties": false
    },
    "description": "Claims you could not verify. Shown to the owner as [미확인]."
  }
}
```

- `required`는 그대로다: 옵션 `["actionKind", "label"]`, 최상위 `["reason", "options"]`.
- 도구 `description`(`agy_routing.rs:336`: `"Propose structured next-action options for the human owner as an inline decision card. Host executes the chosen action only after explicit owner confirmation."`) 끝에 공백 1칸 후 §7.1 문구를 덧붙인다.

### 7.3 룸 안내: `room_tools_guidance`

`(true, true, true)`(`room_runner.rs:969`)와 `(true, false, true)`(`:975`) 문자열 끝에 덧붙인다.

```text
 Every option in `propose_next_actions` should carry evidence-backed `impact`, `pros`, and `cons`; put anything you could not verify in `unverified`.
```

`(false, _, true)`(`:978`) 문자열 끝에 덧붙인다.

```text
 Each option may also carry "impact", "pros", and "cons" arrays of {"text":"...","evidence":[...]}, and the proposal may carry "recommendation":{"optionId":"opt-1","reason":"...","evidence":[...]} and "unverified":[{"text":"..."}]. Evidence items are one of {"kind":"file_line","path":"...","line":1}, {"kind":"command_output","command":"...","output":"..."}, {"kind":"measured_value","metric":"...","value":"..."}, {"kind":"link","url":"https://..."}, {"kind":"conversation_ref","quote":"..."} (the owner's exact words from this conversation; add "messageId" only if you saw it in the conversation record). Attach evidence to each claim; the host moves a claim without evidence to [미확인]. Options without "optionId" are opt-1, opt-2, ... in order. Unknown keys or oversize evidence arrays strip the evidence fields to [미확인] (unknown top-level keys still reject the proposal).
```

`ROOM_RESPONSE_GUIDANCE`(`room_runner.rs:49`)에는 이미 외부 사실의 근거 확보와 미확인 항목 명시가 있다. 끝에 한 문장만 덧붙인다.

```text
 When you present choices to the owner, follow the decision-card evidence rules.
```

### 7.4 1:1 봇: `RESPONSE_GUIDANCE`

`bot_chat_runner.rs:155`의 `RESPONSE_GUIDANCE`(사용처 `:3053-3055`)에 덧붙인다. 이 서피스에는 서버 결정 도구가 없으므로(§1.3) 산문 규칙과 직접 fenced `choice_list` JSON 규칙을 함께 안내한다.

`DECISION_EVIDENCE_PROSE_GUIDANCE`:

```text
When you ask the user to choose between options, structure the message per option as: 영향 범위, 장점, 단점. End every claim with its evidence in backticks: `path:line`, `$ command -> output`, a measured value, or a URL. Put claims you could not verify under a separate [미확인] heading. Finish with one 추천 line naming the option, the reason, and its evidence; omit it if you have no evidence. If you emit an inline `choice_list` JSON block, attach `impact`, `pros`, `cons` (each with `evidence[]`), card-level `recommendation`, and `unverified` in the same schema; the host moves unsupported claims to [미확인]. Write only claims you can attach evidence to, and put the rest under the [미확인] heading.
```

세션 PM·오케스트레이터에는 `SESSION_DECISION_EVIDENCE_PROSE_GUIDANCE`를 쓴다. 1:1 봇·룸 심층 탐색에서는 `conversation_ref`가 호스트 검증을 거치지 않아 `[미확인]`으로 표시되므로 이 안내를 넣지 않는다.

```text
When you ask the user to choose between options, structure the message per option as: 영향 범위, 장점, 단점. End every claim with its evidence in backticks: `path:line`, `$ command -> output`, a measured value, a URL, or the user's exact words from this conversation as a quote (`conversation_ref` with `quote` in a `choice_list` block; add `messageId` only if you saw it in the conversation record). Put claims you could not verify under a separate [미확인] heading. Finish with one 추천 line naming the option, the reason, and its evidence; omit it if you have no evidence. If you emit an inline `choice_list` JSON block, attach `impact`, `pros`, `cons` (each with `evidence[]`), card-level `recommendation`, and `unverified` in the same schema; the host moves unsupported claims to [미확인]. Write only claims you can attach evidence to, and put the rest under the [미확인] heading.
```

### 7.5 데스크 코어: PM, Home Orchestrator

`build_pm_role_prompt`(`session_runner.rs:537-559`)와 `build_orchestrator_role_prompt`(`:561-576`)에 `SESSION_DECISION_EVIDENCE_PROSE_GUIDANCE`를 덧붙인다. 문구는 §7.4와 같은 상수다.

### 7.6 GenUI 결정 도구 안내

`ask_choice`·`ask_approval`·`ask_form`·`choice_list`를 노출하는 서버 도구 정의는 현재 0건이다(§1.3). 향후 정의가 생기는 곳에는 다음을 쓴다.

- 도구 `description`에 §7.1 문구.
- 옵션이 있는 도구: 옵션 `properties`에 §7.2의 `impact`·`pros`·`cons`, 최상위에 `recommendation`·`unverified`.
- 옵션이 없는 도구(`form`, 향후 단일 요청형 `ask_approval`·`ask_form`): 최상위에 `impact`·`pros`·`cons`·`unverified`만 두고 `recommendation`은 허용하지 않는다(**Q2-A 확정**; 입력 시 호스트가 제거 후 `unverified`에 `field: "recommendation"`, `origin: "host"`, `code: "option_mismatch"`로 이동).
- `af` 코어의 `waiting.kind == "human"`과 Web·모바일 렌더링은 이 안내의 대상이 아니다(§1.2).

**Q4-A 확정(2026-12-06, §12):** 1:1 봇과 데스크 코어(PM·Home Orchestrator)에는 새 MCP 결정 도구를 신설하지 않고 현행 방식(§7.4–§7.5 프롬프트 안내 `DECISION_EVIDENCE_PROSE_GUIDANCE`(PM·Home Orchestrator는 `SESSION_DECISION_EVIDENCE_PROSE_GUIDANCE`) + 인라인 fenced `choice_list` JSON의 §4 호스트 정규화)을 유지한다. 산문 응답에는 호스트 강제가 없으며, 인라인 `choice_list` JSON과 `POST /api/bots/:botId/genui`에는 §4의 호스트 강제가 적용된다.

## 8. 테스트 명세

원칙(`AGENTS.md` 절대 규칙):
- 장치를 끄면 실패하는 시험만 쓴다(백업/복원 변이 증명). 각 시험의 "끄는 장치"를 표에 적는다.
- skip·xfail을 쓰지 않는다. 유료 모델 호출 시험을 쓰지 않는다.
- 커밋 전 `sh tools/lint-diff.sh --staged` 및 `--base origin/main --check-manifests --check-design-tokens` 0 위반, 모든 변경 `.rs` 파일 `rustfmt --edition 2024 --check < file | wc -c` == 0.

### 8.1 `af-desk-server` (`dc1`)

| ID | 입력 | 기대 | 끄면 실패하는 장치 |
|---|---|---|---|
| S01 | `pros`에 근거 없는 주장 1개 | `pros`에서 빠지고 `unverified`에 `origin: host`, `code: no_evidence`, `field: pros` | N4 이동 필터 |
| S02 | `cons`에 근거 없는 주장 | S01과 같음, `field: cons` | N4 이동 필터 |
| S03 | `impact`에 근거 없는 주장 | S01과 같음, `field: impact` | N4의 `impact` 포함 |
| S04 | `file_line`에 `line` 없음 / `line: 0` / `lineEnd < line` / 절대 경로 / `..` | 항목 제거, 주장은 `code: invalid_evidence`로 이동 | N3 `file_line` 규칙 |
| S05 | `command_output`의 `output`이 공백뿐 | S04와 같음 | N3 `command_output` 규칙 |
| S06 | `link`의 `url`이 `ftp://` / 자격증명 포함 / `http://localhost` / `.internal` | S04와 같음 | N3의 `validate_readonly_web_url` 호출 |
| S07 | `kind: "guess"` | 항목 제거 | N3 kind 허용 목록 |
| S08 | 유효 근거 1개 + 무효 근거 1개인 주장 | 주장 유지, 유효 근거만 남음 | N3의 항목 단위 제거 |
| S09 | `recommendation.optionId`가 옵션에 없음 | 추천 제거, `unverified`에 `code: option_mismatch`, `optionId` 없음 | N5 일치 검사 |
| S10 | `recommendation.evidence` 없음 | 추천 제거, `code: no_evidence`, `field: recommendation` | N5 근거 검사 |
| S11 | `optionId` 생략 옵션 2개 + `recommendation.optionId: "opt-2"` | 추천 유지 | N5가 자동 부여 id 이후 실행 |
| S12 | `recommendation` 없음 | `Ok`, 추천 `None` | (호환 단언) |
| S13 | 주장 / 근거 / 추천 / 미확인 항목에 알 수 없는 키 | `Err` | 각 수준의 `reject_unknown_keys` |
| S14 | 입력 `unverified[0].origin: "host"` 또는 최상위 `triangulation: {}` | `Err` | 입력 허용 키에서 호스트 전용 키 제외 |
| S15 | 주장 `text`와 `command_output.output`에 시크릿 형태 문자열(길이 상한 부근 배치 포함) | 저장 값에 원문 없음 | N2의 `redact_clean_text` 선실행 순서 |
| S16 | `impact` 4개 / 주장당 근거 3개 / `unverified` 9개 | `Err` | N1 개수 검사 |
| S17 | 근거 없는 주장을 상한까지 채워 이동 합계 > 24 | `unverified` 24개, `unverifiedOverflow` = 초과분 | N6 절삭·카운터 |
| S18 | 필드 상한 안에서 `options_json` > 32 KiB | `Err` | N7 바이트 검사 |
| S19 | 신규 필드 없는 기존 입력 | `options_json`이 고정 골든 문자열과 바이트 일치, `spec.evidence`는 `None`, 룸 DB 변환(`proposal_spec_to_db_insert`)은 Q3=(b)에 따라 `evidence_json: Some("{}")` 기록(레거시 DB `NULL`과 구분) | `skip_serializing_if`, `CardEvidence`의 `None` 반환, Q3 `{}` 기록 분기 |
| S20 | `FORBIDDEN_TITLE_PHRASES` 문구를 넣은 주장 | 주장이 `pros`에도 `unverified`에도 없음 | N2 금지 문구 제거 |
| S21 | S01 입력을 태그 경로 `parse_room_response`로 | S01과 같은 결과 | 두 경로의 같은 정규화 로직 사용 |
| S21b | S16(`pros` 4개) 또는 근거 내 알 수 없는 키 입력을 태그 경로 `parse_room_response`로 | 카드 본체 유지, 근거 필드 전부 제거 + `unverified`에 `evidence_rejected` 1건 (단, S-코어 오류는 여전히 `None` 폐기) | R'-B 축소 분기 (`EvidenceStrictness::ShrinkEvidence`) |
| S22 | MCP `call_tool`에 S01 입력 | `isError`가 아님, 요약 줄에 `moved=1` | E단 비거부, 요약 출력 |
| S23 | MCP `call_tool`에 S13 입력 | `isError: true`, 결정 슬롯 비어 있음 | S단 거부 |
| S24 | 도구 정의 JSON 전체 순회 | 모든 중첩 객체 스키마에 `additionalProperties: false`, `oneOf`/`anyOf`/`allOf`/`if`/`$ref` 키 0건 | 각 스키마의 `additionalProperties`, 평평한 구조 |
| S25 | `room_tools_guidance` 세 분기 + `RESPONSE_GUIDANCE` + PM/Orchestrator 프롬프트 | 각 문자열에 §7 추가 문구 포함 | 문구 추가 |
| S26 | 주장이 든 `options_json`으로 카드 생성 후 옵션 커밋 | `merge_card_option_params` 성공 | 배열 형태 유지 |
| S27 | `POST /api/bots/:botId/genui`에 근거 없는 `pros`가 든 `choice_list` | 저장 블록에서 이동됨 | G1 정규화 호출 |
| S28 | 같은 POST에 알 수 없는 키가 든 근거 | 근거 필드 전부 제거, `evidence_rejected` 1건, 블록은 저장됨 | G의 S단 축소 |
| S29 | 정규화 결과를 다시 정규화 | 결과 동일 | 멱등성 |

S15의 시크릿 픽스처는 `af_redact` 기존 시험 문자열을 재사용한다(§11 U16).

### 8.2 `af-desk-db`

| ID | 입력 | 기대 | 끄면 실패하는 장치 |
|---|---|---|---|
| D01 | 신규 DB 생성 | `p4_room_owner_cards`에 `evidence_json` 존재 | 신규 마이그레이션 |
| D02 | `evidence_json` 없는 기존 DB를 열기 | 컬럼이 추가되고 기존 행은 `NULL` | `migrate.rs` `add_column_if_missing` 1건 |
| D03 | `evidence_json` 있는 카드 삽입 후 `load_owner_card_by_id` 및 `room.card_created` | `evidenceJson` 값이 같음 | `insert_owner_card_tx`, `serialize_owner_card` 변경 |
| D04 | 기존 시험 형태(배열, `rooms.rs:4140`)의 카드 | 기존 단언 유지, `evidenceJson`은 `Value::Null` | (회귀) |

### 8.3 `desk-protocol`

| ID | 입력 | 기대 | 끄면 실패하는 장치 |
|---|---|---|---|
| P01 | `evidenceJson` 없는 구 카드 JSON | 역직렬화 성공, `parsed_evidence()`는 기본값, `parsed_action_options()` 결과가 변경 전과 같음(배열·객체 두 형태) | `#[serde(default)]` |
| P02 | §2.2 저장 예시 | 옵션 주장, 추천, 미확인 2건이 읽힘 | 신규 필드 파싱 |
| P03 | 근거·주장·추천·`CardTriangulation`·`CardEvidence`에 모르는 필드 추가 | 역직렬화 성공, 모르는 필드 무시 | `deny_unknown_fields` 부재 |
| P04 | 저장 데이터에 `kind: "future_kind"` | 주장 유지, kind 문자열 보존 | `Stored` 모드의 모르는 kind 허용 |
| P05 | 저장 데이터의 `pros`에 근거 0개 주장 | 유효 주장 접근자에서 빠지고 유효 미확인 목록에 나옴 | `Stored` 렌더 가드 |
| P06 | 옵션의 `pros`가 배열이 아닌 값 | 옵션 파싱 유지, `pros`는 빈 배열 | 필드 단위 실패 흡수 |
| P07 | 인라인 블록에 `unverified[0].origin: "host"` 또는 `triangulation: {}` | 근거 필드 전부 제거 + `evidence_rejected` | G2의 `AgentInput` 선적용 |
| P08 | 인라인 `form` 블록에 근거 필드 | 여전히 거부 | `genui_view.rs:973-975` 분기 유지 |
| P09 | 기존 `is_policy_allowed()` 픽스처에 근거 필드 추가 | 판정 결과가 추가 전과 같음 | 정책 함수 불변 |
| P10 | 공용 벡터 파일 전체 (K2) | 서버 구현과 같은 출력 | 두 구현의 일치 |
| P11 | `GenUiOption`에 `impact`·`pros`·`cons`가 있는 `choice_list` | `options()` 결과에 주장 포함, `decision_evidence()`가 같은 컨테이너에서 읽음 | 접근자 컨테이너 순서 |

### 8.4 `desk-gpui` 갤러리

`screens!`(`gallery/registry.rs:52-89`)에 화면을 추가한다(예: `DecisionCardRoom` key `"decision.room-card"`, `DecisionCardChoice` key `"decision.choice-list"`, `frame: Center`, `required: [Empty, Typical, Dense, LongText, Blocked, Busy]`; 픽스처 모듈은 `gallery/fixtures/decision_cards.rs`로 만들고 `gallery/fixtures/mod.rs`에 선언한다. 기존 패턴은 `gallery/fixtures/thread_working_card.rs:16-39`와 동일하다).

| `StateClass` | 픽스처 |
|---|---|
| `Empty` | 근거 필드 없는 구 카드. 근거 영역·추천·미확인 섹션이 없다 |
| `Typical` | 옵션 2개, 옵션당 `impact` 1·`pros` 2·`cons` 1, 근거 4종 각 1회 이상, 추천 1, 미확인 2(에이전트 1 + 호스트 1) |
| `Dense` | 옵션 6개, 옵션당 주장 9개, 주장당 근거 2개, 추천 근거 3개, 미확인 24개 + `unverifiedOverflow: 5` |
| `LongText` | 모든 텍스트 필드가 §5 상한 길이. 공백 없는 256자 경로, 2048자 URL, `EVIDENCE_OUTPUT_DISPLAY_LINES`를 넘는 `output` |
| `Blocked` | 모든 주장이 이동되고 추천이 제거된 카드. 옵션에는 근거 영역이 없고 미확인 섹션만 있다. `invalid_evidence`·`option_mismatch` 표기 포함 |
| `Busy` | `Submitting` 상태의 `Typical` |

- 매트릭스: `DEFAULT_VIEWPORTS` 5종(`900x640`, `1024x700`, `1120x720`, `1280x800`, `1440x900`) × `DEFAULT_THEMES` 2종(`Dark`, `Light`).
- 판정: `L01 window-overflow`, `L02 text-crush`, `L03 text-clipped` 위반 0건(`gallery/rules.rs:13-28`, `TOLERANCE = 0.5`).
- 픽스처는 `sources: &["genui_view.rs", "evidence_decision_card.rs"]`를 등록하고 `gallery/unregistered-sources.txt:23`의 `genui_view.rs` 줄을 제거한다(`gallery_pending.rs:67-76` shrink-only 규칙 준수; 신규 파일 `evidence_decision_card.rs`는 `unregistered-sources.txt`에 절대 추가하지 않는다).
- 수락 명령: `cargo test --manifest-path experiments/desk-gpui/Cargo.toml --features desk-gpui/test-support --locked -p desk-protocol -p desk-gpui`, `--features gallery`, `sh tools/gallery-gate.sh --only '*'`.

| ID | 점검 | 끄면 실패하는 장치 |
|---|---|---|
| G01 | 갤러리 게이트 통과 | 픽스처 등록, `unregistered-sources.txt:23` 제거 |
| G02 | `af-adr-lint` `gpui-direct-design-value`: `evidence_decision_card.rs` P1~P4 0건, `genui_view.rs` 기준선 불변 | 토큰 전용 작성 |
| G03 | `Empty` 픽스처에 근거 영역·추천·미확인 미노출(`expect`·요소 수 확인) | 근거 필드 없을 때의 무렌더 분기 |
| G04 | `Blocked` 픽스처에 `추천` 배지가 없고 `[미확인]` 영역 존재 | 추천 제거·미확인 분리 렌더 |
| G05 | 픽스처·소스 문자열에 외부 제품명 0건 | `ADR-0008` §4 린트 |

`dc2` 전용 7개 필수 변이 시험(`T01`–`T07`)은 §13.6에 정의한다.

## 9. `design/SPEC/CONTRACTS.md` 변경 (2026-12-06 승인 확정 반영)

승인된 `dc1` 형태(D1), 승인된 `dc2` 선택 필드 `triangulation`(`approved-2026-12-06-b.md:20`), 그리고 2026-12-06 승인된 세부 결정 **Q1=S2**·**Q3=(b)**·**Q5(§5 표)**·**Q7=(a)**(`approved-2026-12-06-d.md`)를 담는다. 후속 승인된 **Q2-A**·**Q4-A**(`approved-2026-12-06-n.md`)는 기존 §26.8 6항(옵션 불일치 추천 제거 및 `unverified` 이동)과 현행 프롬프트·인라인 경로를 그대로 정식 규칙으로 확정한 결정이므로 `CONTRACTS.md` §26.8 문구 추가 변경 없이 이 노트에 확정 기록한다(§9.4, §12).

### 9.1 변경 대상 행 (`origin/main` `b6d2ae148`)

| # | 위치 | 변경 |
|---|---|---|
| 1 | `:1388`(§26.7 끝)과 `:1390`(`---`) 사이 | `### 26.8 근거 기반 결정 카드 (Evidence-Based Decision Cards)` 신설 |
| 2 | `:1465`(`## 변경 기록`)과 `:1467`(`### 2026-12-06, 설계 결정 (붙이기 상태 필드, …)`) 사이 | 변경 기록 항목 추가 |

`:1120-1128`(§19 `waiting.kind` 결정표, `:1124` `human` 행)은 바꾸지 않는다.

### 9.2 확정 diff 1: §26.8

~~~diff
@@ design/SPEC/CONTRACTS.md:1388-1392 @@
 - **범위.** 이 절은 Desk가 띄우는 프로바이더 턴(세션, 봇, 룸)에만 적용한다. `af` 코딩 워커와 리뷰어의 실행과 호출자 규칙(§3.4, §5.3)은 이 절로 바뀌지 않는다. 소유자 전용, 공유 기능의 범위, 계정 전환은 `agy`만이 아니라 `authMode: "host_cli_login"`으로 도는 프로바이더 전부에 적용하고, 실행 방식은 `agy`에만 적용한다(사람 결정 5, 설계 노트 §8의 T3). 이 절은 영구 코어(Class A)다.
+
+### 26.8 근거 기반 결정 카드 (Evidence-Based Decision Cards)
+
+에이전트(봇, 그룹 룸, 데스크 코어)가 사용자에게 선택지를 제시하는 결정 카드는 아래 구조를 싣는다.
+
+대상은 그룹 룸 `action_proposal` 카드와 GenUI 결정 도구(`ask_choice`, `ask_approval`, `ask_form`, `choice_list`)다.
+`af` 코어의 사람 대기 질문(§19 `waiting.kind == "human"`)과 Web·모바일 렌더링은 대상이 아니다.
+
+```json
+{
+  "options": [
+    {
+      "impact": [ { "text": "...", "evidence": [ { "kind": "file_line", "path": "...", "line": 1 } ] } ],
+      "pros":   [ { "text": "...", "evidence": [ { "kind": "command_output", "command": "...", "output": "..." } ] } ],
+      "cons":   [ { "text": "...", "evidence": [ { "kind": "measured_value", "metric": "...", "value": "..." } ] } ]
+    }
+  ],
+  "recommendation": { "optionId": "...", "reason": "...", "evidence": [ { "kind": "link", "url": "https://..." } ] },
+  "unverified": [ { "text": "...", "optionId": "...", "field": "pros", "origin": "host", "code": "no_evidence | invalid_evidence | option_mismatch | evidence_rejected" } ],
+  "unverifiedOverflow": 0,
+  "triangulation": {
+    "mode": "off | auto | manual",
+    "independence": "cross_provider | same_provider",
+    "votes": [ { "source": "proposer | provider:<id> | paraphrase", "optionId": "...", "reason": "...", "evidenceRefs": [] } ],
+    "outcome": "agree | split | abstain",
+    "evidenceCheck": { "verified": [], "failed": [] }
+  }
+}
+```
+
+1. 옵션은 영향 범위(`impact`), 장점(`pros`), 단점(`cons`)을 주장 목록으로 싣는다. 주장은 `{ text, evidence[] }`다.
+2. 근거(`evidence`)의 `kind`는 `file_line`, `command_output`, `measured_value`, `link` 넷 중 하나다.
+3. 확인되지 않은 주장은 카드 수준 `unverified` 목록에 분리한다. 표시 이름은 `[미확인]`이다.
+4. 카드 수준 추천은 `recommendation { optionId, reason, evidence[] }`다.
+5. 추론 금지. 유효한 근거가 없는 주장(`impact`·`pros`·`cons`)은 호스트가 `unverified`로 옮긴다(Q7=(a)). 옮긴 항목은 `origin: "host"`와 선택적 `code`(`no_evidence`·`invalid_evidence`·`option_mismatch`·`evidence_rejected`)를 싣고, `unverified`가 상한(24건)을 넘으면 초과 건수를 `unverifiedOverflow`(정수, 0이면 생략)에 기록한다. `origin`·`code`·`unverifiedOverflow`·`triangulation`은 호스트만 쓴다.
+6. `optionId`가 옵션과 맞지 않거나 근거가 없는 추천은 호스트가 제거하고 그 사유를 `unverified`로 옮긴다. 호스트는 추천을 만들어 내지 않는다.
+7. 룸 카드는 카드 수준 필드를 `evidenceJson`(DB 컬럼 `evidence_json`, JSON 문자열)에 싣고 `optionsJson`은 배열을 유지한다(Q1=S2). 카드 수준 근거가 없는 새 룸 카드에는 호스트가 `evidence_json`에 `"{}"`를 기록해 레거시 카드(`NULL`)와 구분한다(Q3=(b); 옵션 주장과 카드 수준 근거가 모두 비어 있는 `"{}"` 카드에는 렌더러가 `"근거 미제시"` 1행을 표시하고 `NULL`은 이전과 같이 렌더한다).
+8. 선택 필드 `triangulation`(Class B, `ADR-0002` §2.3)은 호스트 교차 확인 결과를 담는다. 2차 판정 턴은 §26.7(소유자 전용, 자동 계정 전환 금지, `agy`는 도구 없는 텍스트 해석 금지)을 따른다. 2차 판정에는 제안자의 `recommendation`과 `field: "recommendation"` 미확인 항목을 넘기지 않고, `split` 시 3차 투표 없이 사용자에게 넘기며, `abstain`은 `"교차 확인 실패"`로 표시하고 합의로 세지 않는다. `evidenceCheck`는 등록 저장소 루트 안 `file_line`의 읽기 전용 확인만 수행하며 명령 실행·외부 URL 조회를 금지한다. UI는 `"확신"`·`"정답"`을 쓰지 않고 `"합의"`·`"갈림"`·`"교차 확인 실패"`와 독립성 표기(`same_provider`는 `"같은 프로바이더 확인"`)만 표시한다.
+9. 에이전트 입력은 닫힌 스키마다(`additionalProperties: false`). 저장·전송 형태의 신규 필드는 모두 선택적이고 `#[serde(default)]`로 읽는다. 신규 필드가 없는 레거시 카드는 이전과 같이 저장되고 렌더된다.
+
+세부(정규화 순서, 승인된 §5 상한 표, 렌더링, 시험, 삼각검증 트리거·Unship 조건)는 `design/SPEC/notes/evidence-decision-cards.md`에 있다.
 
 ---
 
 ## 27. 모바일 QA (#135)
~~~

### 9.3 확정 diff 2: 변경 기록

~~~diff
@@ design/SPEC/CONTRACTS.md:1465-1467 @@
 ## 변경 기록
 
+### 2026-12-06, 설계 결정 (근거 기반 결정 카드 D1 및 삼각검증 dc2)
+
+| # | 무엇을 | 왜 | 닿는 패키지 |
+|---|---|---|---|
+| 1 | `§26.8`을 더했다: 결정 카드의 옵션별 `impact`·`pros`·`cons`(주장별 4종 `evidence[]`), 카드 수준 `unverified`·`recommendation`, 호스트 강제 이동·제거 규칙, 룸 카드 `evidenceJson`/`evidence_json`(Q1=S2)·근거 미제시 `"{}"` vs 레거시 `NULL`(Q3=(b))·`impact` 이동(Q7=(a))·§5 상한(Q5), 선택적 `#[serde(default)]` 하위 호환 | 에이전트 선택 카드에서 추론과 근거 없는 추천을 구조적으로 차단하기 위함(`SPEC/notes/evidence-decision-cards.md`, D1) | `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui` |
+| 2 | `§26.8`에 선택 필드 `triangulation`(Class B, `mode`·`independence`·`votes[]`·`outcome`·`evidenceCheck`)과 문구·적응 중단 규칙을 더했다 | 고위험 결정 카드의 호스트 교차 확인 결과를 하위 호환 형태로 전달하고 과신 문구를 차단하기 위함(`SPEC/notes/evidence-decision-cards.md` §13, `dc2` 안 A) | `af-desk-server`, `desk-protocol`, `desk-gpui` |
+
 ### 2026-12-06, 설계 결정 (붙이기 상태 필드, 계산 INBOX, 정체 상한 설정, A3)
~~~

### 9.4 `CONTRACTS.md` §26.8 반영 상태 및 미포함 항목

| 항목 | 상태 | 비고 |
|---|---|---|
| 와이어 필드 `evidenceJson`, 컬럼 `evidence_json` (Q1=S2) | **승인 반영 (2026-12-06)** | §26.8 7항 반영 |
| 근거 없는 새 룸 카드 `"{}"` 기록 vs 레거시 `NULL` (Q3=(b)) | **승인 반영 (2026-12-06)** | §26.8 7항 반영 |
| §5 수치 상한 표 (Q5) | **승인 반영 (2026-12-06)** | §26.8 끝줄 §5 참조 반영 |
| 근거 없는 `impact`의 `unverified` 이동 (Q7=(a)) | **승인 반영 (2026-12-06)** | §26.8 5항 반영 |
| 옵션 없는 카드(`form`, 향후 `ask_approval`·`ask_form`)의 `recommendation` 미허용 (Q2-A) | **승인 확정 (2026-12-06, 계약 무변경)** | `CONTRACTS.md` §26.8에 "Q2 결정 전/후" 미결 문구가 없고 6항이 옵션 불일치 추천 제거·`unverified` 이동을 이미 규정하므로 계약 무변경; 본문 §2.3·§4.5·§7.6·§12에 정식 규칙 확정(`field: "recommendation"`, `origin: "host"`, `code: "option_mismatch"`) |
| 1:1 봇·데스크 코어 현행 경로 유지 (Q4-A) | **승인 확정 (2026-12-06, 계약 무변경)** | 새 MCP 결정 도구 미신설; 프롬프트 안내 + 인라인 `choice_list` JSON 정규화 유지(§7.6·§12, `ADR-0011` 무변경) |

## 10. 구현 순서 (승인된 2-Lane 배정 반영)

하위 이슈 하나 = 패키지/슬라이스 하나 = 브랜치 하나 = PR 하나다.

| 순서 | 레인 | 슬라이스 / 패키지 | 내용 | 수락 기준 |
|---|---|---|---|---|
| 1 | Lane 2 | `dc1-server-protocol` (`af-desk-db`, `af-desk-server`, `desk-protocol`, `CONTRACTS.md` §26.8) | `evidence_json` 마이그레이션, `decision_evidence` 모듈(K2 + 공용 벡터), `validate_action_proposal`·도구 스키마·프롬프트, GenUI POST 정규화, `desk-protocol` 타입·접근자, `CONTRACTS.md` §9 diff 적용 | D01~D04, S01~S29, P01~P11 |
| 2 | Lane 1 | `dc1-genui-fmt` (`genui_view.rs`, `theme.rs`, `design-token-baseline.json`) | 승인된 안 A-1 선행 포맷 PR(`fb1 → T1-b(b) → G2 badge` 뒤): stdin `rustfmt` + 노출 10줄 픽셀 동일 토큰 치환 + 기준선 `-10` | `rustfmt` 0 B, Stage 2 0 위반, `gallery-gate.sh --only '*'` 0 diff |
| 3 | Lane 1 | `dc1-gpui` (`evidence_decision_card.rs`, `main.rs`, `genui_view.rs`, `gallery/`) | `dc1` GPUI 카드 렌더러 + 갤러리 화면 추가(`bots_pane.rs` 미수정) | G01~G05 |
| 4 | Lane 2 | `dc2-server-protocol` (`af-desk-server`, `desk-protocol`) | `dc1-server-protocol` 병합 후 착수: Class B 삼각검증 모듈(`triangulation.rs`, `AFDESK_B_OFF=1`), 2차 판정기, 트리거·90% 쿼터 가드, `evidenceCheck`, `CardTriangulation` 프로토콜 | T01~T06 (가짜 2차 투표, 유료 호출 0건) |
| 5 | Lane 1 | `dc2-gpui` (`evidence_decision_card.rs`, `gallery/`) | `dc1-gpui` 병합 후 착수: `합의`·`갈림`·`교차 확인 실패`·`같은 프로바이더 확인`·수동 `"교차 확인"` 버튼·`split` 차이 강조 렌더링 + 갤러리 상태 | T03, T07, G01~G05 |

- **게이트 확정 결과 (2026-12-06 승인 완료, `approved-2026-12-06-d.md`):**
  - 순서 1(`dc1-server-protocol`) 게이트였던 **Q1=S2**(`evidence_json`/`evidenceJson`), **Q3=(b)**(근거 없는 새 룸 카드 `"{}"` 기록·`"근거 미제시"` 1행 표시·`NULL` 레거시 불변), **Q5**(§5 수치 상한 표 원안), **Q7=(a)**(근거 없는 `impact`의 `[미확인]` 이동)이 모두 승인되어 게이트가 해제됐다.
  - 순서 4(`dc2-server-protocol`) 게이트였던 §13.2.1의 **`agy` 2차 확인자 경로**도 **안 (a)**(`submit_triangulation_vote` per-turn Desk MCP 도구 추가 + 같은 `dc2-server-protocol` PR에서 `ADR-0011` §2.1/§2.3 도구 표 개정)로 승인되어 게이트가 해제됐다.
  - **후속 확정 (2026-12-06 승인 완료, `approved-2026-12-06-n.md`):** 비차단 미결정으로 남았던 **Q2=Q2-A**(옵션 없는 결정 블록의 `recommendation` 미허용 및 호스트 제거·`unverified` 이동 `option_mismatch` 정식화)와 **Q4=Q4-A**(1:1 봇·데스크 코어에 새 MCP 결정 도구 미신설, 프롬프트 안내 + 인라인 `choice_list` JSON 정규화 유지)가 모두 확정됐다. 병합된 `dc1-server-protocol` 정규화 로직과 충돌이 없으며 추가 코드·`CONTRACTS.md` 변경이 필요하지 않다.
- 수락 명령:
  - 서버/DB: `cargo test --manifest-path server-rs/Cargo.toml --locked -p af-desk-db -p af-desk-server`
  - 프로토콜/GPUI: `cargo test --manifest-path experiments/desk-gpui/Cargo.toml --features desk-gpui/test-support --locked -p desk-protocol -p desk-gpui` (및 `--features gallery`), `sh tools/gallery-gate.sh --only '*'`
- `CONTRACTS.md`와 다르게 구현해야 할 것 같으면 멈추고 `/tmp/af-handover/decisions/`로 라우팅한다.

## 11. `[미확인]`

| ID | 미확인 사항 | 확인 수단 | 영향 |
|---|---|---|---|
| U5 | `ask_approval`·`ask_form`의 향후 서버 페이로드 형태와 산출 블록 kind | 호출부 설계 시점 확인(현재 `server-rs` 정의 0건) | §2.3 옵션 없는 블록(Q2-A 재검토 조건: 실제 도입 및 이진 선택 UI 확정 시) |
| U8 | 1:1 봇·세션 메시지 저장 경로 전부가 저장 전 `af_redact`를 지나는지 | `bot_chat_runner.rs`·`session_runner.rs`·`af-desk-db` 저장 함수에서 `inspect_chat_markdown_for_persistence` 호출 전수 검색 | §4.6 G2 `command_output` 시크릿 노출 방지 |
| U16 | `af_redact` 시험이 사용하는 정본 시크릿 픽스처 문자열 | `server-rs/crates/af-redact/src/` 시험 열람 | S15 픽스처 |
| U20 | 공백 없는 256자 경로·2048자 URL의 GPUI 실제 줄바꿈·클리핑 동작 | `dc1-gpui` `LongText` 갤러리 픽스처로 `sh tools/gallery-gate.sh --only '*'` 실측 | §6.5, L01·L03 |
| U21 | `fb1 → T1-b(b) → G2 badge` 병합 후 `origin/main` 시점의 `design-token-baseline.json` 최종 수치 | `dc1-genui-fmt` 착수 직전 `origin/main` 리베이스 후 `af-adr-lint --check-design-tokens` 재실행 | §6.7 기준선 래칫 |
| U22 | `dc2` 카드에서 실제 `split` 발생 빈도 | `dc2` 배포 후 독립성 등급별 200건 측정(Unship 트리거) | §13.7 |
| U23 | `dc2` 확인 1회당 실제 토큰·비용 | 카드 크기 실측 및 200건 집계 | §13.7 |
| U24 | `dc2` 참고 논문 중 Claude가 직접 열람하지 않은 26편 및 Panickssery 2024 수치(직접 열람은 arXiv `2506.07962`, `2607.08065`, `2403.02509` 3편) | 원문 PDF 직접 열람 | §13.2·§13.4 배경 근거(규칙 자체는 승인 확정) |

## 12. 별도 결정 항목 (`dc1` 세부 결정 기록)

2026-12-06 승인(`approved-2026-12-06-b.md`, `approved-2026-12-06-d.md`, `approved-2026-12-06-n.md`)으로 Q1~Q7 전 항목이 확정됐다.

| ID | 항목 | 선택지 | 결정 상태 | 근거 |
|---|---|---|---|---|
| Q1 | 카드 수준 필드 저장 위치 | S1 `options_json` 객체화 / S2 `evidence_json` 컬럼 / S3 옵션 분산 | **S2 승인 (2026-12-06)** | §3.2. 구 서버가 배열만 읽고(`bots_platform.rs:1528-1531`) 모든 DB SQL이 컬럼명을 명시(`rooms.rs:734-737,1061-1065`) |
| Q2 | 옵션 없는 결정 카드(`form`, 향후 `ask_approval`·`ask_form`)의 `recommendation.optionId` 값 영역 | Q2-A: 옵션 없는 카드에 `recommendation` 미허용 고정(호스트 제거 후 `unverified` 이동: `field: "recommendation"`, `origin: "host"`, `code: "option_mismatch"`) / Q2-B: 예약 값 2개(`accept`, `decline`) 도입 | **Q2-A 승인 (2026-12-06)** | 현재 실존하는 옵션 없는 블록 `GenUiKind::Form`에는 제출 버튼 1개뿐이며 거절 액션이 없고(`genui_view.rs:1105-1163`) 폼 제출이 `bot_approvals` 호스트 승인으로 직결된다(`bots_platform.rs:4714-4720`, `genui.rs:36-45`). `ask_approval`·`ask_form` 서버 정의는 0건(§1.3, U5)이다. 재검토 조건: U5 해소로 이진 선택 UI와 호스트 승인 CAS 경계가 확정될 때 별도 결정으로 재검토 |
| Q3 | 근거 필드가 전혀 없는 신규 카드의 표시 | (a) 구 카드와 같게 렌더 / (b) 호스트가 `evidence_json`에 `{}`를 기록하고 렌더러가 "근거 미제시" 1행 표시 / (c) MCP 경로만 `isError`로 재시도 강제 | **(b) 승인 (2026-12-06), 룸 카드 한정** | (a)는 프롬프트를 무시한 카드가 눈에 띄지 않는다. (b)는 `NULL` 여부로 구 카드와 구분되어 구 카드 렌더가 불변이다. (c)는 태그 경로(`room_runner.rs:414-417`)에 적용 불가 |
| Q4 | 1:1 봇·데스크 코어(PM·Home Orchestrator)에 구조화 결정 도구 노출 | Q4-A: 현행 유지(프롬프트 안내 + 인라인 `choice_list` JSON 정규화, 신규 MCP 결정 도구 없음) / Q4-B: 1:1 봇 전용 구조화 결정 MCP 도구 신설 | **Q4-A 승인 (2026-12-06)** | 인라인 `choice_list` JSON은 1:1 봇(`bots_pane.rs:16391-16449`)과 데스크 코어 세션(`thread_pane.rs:6812-6853`) 모두에 `on_select_choice`가 이미 배선돼 있으며 `desk-protocol`이 §4 정규화를 강제한다. 반면 서버 GenUI 블록(`bot_genui`)은 메모리 전용이고 `bots_pane.rs:9803` `on_select_choice`가 `None`이며 새 MCP 도구는 `ADR-0011` 개정이 필요하다. 재검토 조건: `dc1-gpui`·`bots_pane.rs` 정리 후 인라인 JSON 깨짐·산문 이탈 비율 과다 또는 1:1 봇 서버 영속 저장·`dc2` 삼각검증 요구 확정 시 별도 설계 PR로 재검토 |
| Q5 | §5 수치 상한 | 표의 값 승인 / 조정 | **§5 표 원안 승인 (2026-12-06)** | 48 KiB 합계가 요청 본문 64 KiB(`agy_routing.rs:48`) 안에 든다. `Dense`·`LongText` 실측 후 조정 가능 |
| Q6 | `link` 근거의 클릭 열기 (`room_link_handler` 및 `bots_pane.rs:9803` `on_select_choice`) | (a) 1차 텍스트 표시만(안 A-1 승인) / (b) 후속 PR에서 `bots_pane.rs` 선행 포맷 후 클릭 열기 배선 | **(a) 승인 (2026-12-06)**; (b)는 후속 과제 | `approved-2026-12-06-b.md:9`, `GENUI_PRIVACY_REJECTED_KINDS`(`genui.rs:28-33`) |
| Q7 | 근거 없는 `impact`의 이동 | (a) `pros`·`cons`와 같이 이동 / (b) `impact`는 제자리에 두고 표식만 | **(a) 승인 (2026-12-06)** | D1의 "확인되지 않은 주장은 `[미확인]` 목록에 분리" 항. (b)로 바꿀 때 변경 지점은 §4.3 N4 한 곳 |

---

## 13. `dc2`: 결정 카드 삼각검증 (Triangulation, 안 (A) 사용자 승인 2026-12-06)

원본 승인안: `/tmp/af-handover/decisions/dc2-triangulation.md`, `/tmp/af-handover/approved-2026-12-06-b.md:16-31`. Rust 전용(`server-rs`, `desk-protocol`, `desk-gpui`)으로 구현한다.

### 13.1 아키텍처 경계 (`ADR-0002` §2.3 — Class B)

- `dc2`는 **Class B 삭제 가능한 하네스 보완**이다.
- 코어 상태 기계(`af` 원장, `run.done`, `p4_room_owner_cards` 정산 CAS, `bot_approvals`)에 얽히지 않는 단일 경계 모듈(예: `server-rs/crates/af-desk-server/src/decision_triangulation.rs`)에 격리한다.
- 환경 변수 `AFDESK_B_OFF=1`(`oncall_repro_switch.rs:1` `CLASS_B_OFF_ENV`)이 설정되면 자동·수동 삼각검증을 모두 끄고 `dc1` 카드만 그대로 동작시킨다.

### 13.2 4-꼭짓점 흐름 (Flow)

1. **제안자 카드 (꼭짓점 1):** 에이전트가 `dc1` 형태로 카드를 생성한다. 제안자의 유효한 `recommendation`이 첫 번째 투표(`source: "proposer"`)가 된다.
   - **제안자 추천 부재 시 처리 (P-B 제거 또는 누락):** 카드에 유효한 `recommendation`이 없어 꼭짓점 1이 비어 있으면 비교할 제안자 투표가 없으므로 삼각검증을 적용하지 않는다(`mode: "off"`, 자동 실행 0회, 수동 `"교차 확인"` 버튼 비활성화/숨김, 수동 트리거 API 호출 시 거절). 단독 투표에 `outcome: "split"`(`"갈림"`)이나 `outcome: "agree"`(`"합의"`) 같은 오표기를 남기지 않는다.
2. **독립 확인 (꼭짓점 2):**
   - 호스트가 새 컨텍스트(fresh context)로 같은 질문, 옵션 목록, 근거 묶음(`impact`·`pros`·`cons`·`evidence`)을 보낸다.
   - **앵커링 차단 필수 제거 목록:** 호스트는 2차 판정기 입력에서 **① 카드 수준 `recommendation`**과 **② `unverified[]` 중 `field == "recommendation"`인 항목 전부**를 반드시 제거한다(§4.5 P-B가 옮긴 제안자 `reason` 문구를 통한 앵커링 유출 방지; Panickssery 2024, `[미확인: 리포트 인용]`).
   - 사용 가능한 구독이 **2개 이상**이면 다른 프로바이더를 호출한다(`independence: "cross_provider"`, `source: "provider:<id>"`).
   - 사용 가능한 구독이 **1개**이면 같은 프로바이더에 질문을 다시 표현하고 반박(refuter) 입장을 부여해 호출한다(`independence: "same_provider"`, `source: "paraphrase"`; SPUQ, arXiv `2403.02509`).
3. **적응 중단 (Adaptive Stop):** 판정은 최대 2회까지만 수행한다.
   - 두 투표의 `optionId`가 일치하면 `outcome: "agree"`(UI 표기 `"합의"`).
   - 다르면 `outcome: "split"`(UI 표기 `"갈림"`)으로 즉시 사람에게 넘긴다. **3차 투표와 다수결은 두지 않는다**(pal-mcp-server `tools/consensus.py:402-409`, promptfoo `Different` 필터와 동일 원칙).
   - 2차 확인 프로바이더가 사용 불가·시간 초과·오류·파싱 실패·허용되지 않은 `optionId` 반환으로 답하지 못하면 `outcome: "abstain"`(UI 표기 `"교차 확인 실패"`). `abstain`은 절대 합의로 표시하거나 집계하지 않는다(inspect_ai식 abstain).
4. **근거 확인 (꼭짓점 3):** Class B 모듈이 인용된 `file_line`의 존재·줄 범위를 읽기 전용으로 결정적 검사해 `evidenceCheck: { verified[], failed[] }`에 기록한다(§13.2.2).
5. **사람 결정 (꼭짓점 4):** 사용자가 최종 선택한다. `split`일 때 카드는 각 투표가 고른 옵션과 서로 다른 근거만 강조 표시하고, 사용자의 선택을 기존 카드 정산 경로로 기록한다.

#### 13.2.1 2차 판정 턴 실행 경계 및 `CONTRACTS.md` §26.7 준수

2차 판정 턴은 Desk가 띄우는 프로바이더 턴이므로 `CONTRACTS.md` §26.7(`:1384-1388`)을 예외 없이 준수한다.

- **소유자 전용:** 소유자가 시작한 요청에서만 자동·수동 삼각검증을 실행한다. 비소유자 발신 채널 메시지·미승인 외부 이벤트는 턴을 띄우기 전에 거절한다(`subscription_owner_only_required`).
- **자동 계정 전환 금지:** 선택된 프로바이더의 사용자가 고른 활성 계정 1개만 사용한다. 한도·인증 오류가 나면 같은 프로바이더의 다른 계정으로 재시도하지 않고 즉시 `outcome: "abstain"`으로 종결한다.
- **`execute_text_only_one_shot` 금지:** `agy`(`providers/agy.rs:104`)와 `codex`(`providers/codex.rs:188`) 모두 `text_only_one_shot: false`이며 `qa_summary_turn.rs:173`은 이를 `capability_unavailable`로 거절한다. `dc2`는 `execute_text_only_one_shot`으로 `agy`를 호출하지 않는다.
- **프로바이더별 투표 수집 경로 (`BotRouting` 분기):**
  - `claude`(`claude.rs:821`)·`codex`(`codex.rs:184`, 둘 다 `BotRouting::ResponseTags`): 기존 드라이버 `run_turn`(`ToolProfile::NoTools`, 새 컨텍스트)으로 실행하고 응답의 `<triangulation_vote>{"optionId":"...","reason":"...","evidenceRefs":[...]}</triangulation_vote>` 태그만 파싱한다. 태그 누락·파싱 실패·옵션 불일치는 `abstain`.
  - `agy`(`agy.rs:100`, `BotRouting::DeskMcpTools`, `CONTRACTS.md:1387` 도구 없는 텍스트 해석 금지): **안 (a) 승인 완료 (2026-12-06, `approved-2026-12-06-d.md`)** — `agy` 전용 턴 단위 Desk MCP 도구 `submit_triangulation_vote`(`optionId`, `reason`, `evidenceRefs[]`, `additionalProperties: false`)를 추가하고, 같은 `dc2-server-protocol` PR에서 `ADR-0011` §2.1·§2.3 도구 표를 개정한다.

| | (a) `agy` 전용 턴 단위 Desk MCP 도구 `submit_triangulation_vote` (**승인 2026-12-06**) | (b) `agy`를 2차 확인자에서 제외 |
|---|---|---|
| 영향 범위 | `agy_routing.rs` `RoutingToolset`에 `Triangulation` 변형과 평평한 도구 `submit_triangulation_vote`(`optionId`, `reason`, `evidenceRefs[]`, `additionalProperties: false`) 추가 + `ADR-0011` §2.1·§2.3 도구 표 개정 | `decision_triangulation.rs`에서 `agy` 제외; `agy` 단독 구독 사용자는 `mode: "off"` + 수동 버튼 비활성화 |
| 장점 | `CONTRACTS.md:1387`과 D-T2(`text_only_one_shot: false`, 응답 텍스트 무해석)를 100% 준수하면서 `agy` 구독 사용자도 `cross_provider` 및 `same_provider` 교차 확인을 쓸 수 있다. 기존 `RoutingMcpServer`(`ADR-0011` §2.2)의 1회성 슬롯·`allow_once`·64 KiB 제한을 그대로 재사용한다 | `agy_routing.rs`와 `ADR-0011`을 건드리지 않는다 |
| 단점 | `ADR-0011` 도구 표 개정이 선행되어야 한다 | `claude`+`agy` 2-구독 사용자가 `cross_provider` 확인을 못 쓰고 `agy` 단독 구독자는 수동 버튼도 쓸 수 없다 |

#### 13.2.2 꼭짓점 3: `evidenceCheck` 결정적 검증 규칙 및 IO 경계

- **IO 격리:** `dc1` 정규화(`decision_evidence`)는 IO가 없는 순수 형식 검증으로 유지한다. `evidenceCheck`의 읽기 전용 파일 시스템 IO는 오직 Class B 모듈(`decision_triangulation.rs`)에만 둔다(`dc1`의 `file_line` 경로·라인 형식 검증 함수만 사전 필터로 재사용).
- **명령 실행 및 외부 네트워크 조회 영구 금지:**
  - 에이전트가 제시한 `command_output.command`는 **절대 실행하지 않는다**(임의 명령 실행 차단). 따라서 `command_output`은 `evidenceCheck.verified`에 절대 들어갈 수 없다.
  - `link.url`은 외부로 조회하지 않고, `measured_value`는 재측정하지 않으므로 둘 다 `evidenceCheck.verified`에 들어가지 않는다.
- **`file_line` 읽기 전용 확인 규칙 (`CONTRACTS.md` §26.5 `read_project_file` 경계 준용):**
  1. **기준 루트(`repo_root`):** 카드가 연결된 등록 프로젝트의 저장소 루트(`projects.path`)만 허용한다. 등록 프로젝트가 없는 룸/1:1 봇 카드(룸 워크스페이스만 있는 경우 포함)는 검증 기준 루트가 없으므로 파일을 열지 않고 `failed`에 `no_repo_root`로 기록한다.
  2. **사전 형식 검증:** `dc1` `file_line` 규칙(선두 `/`·`~`·`..`·`://`·개행/NUL 금지, `1 <= line <= MAX_EVIDENCE_LINE`)을 통과해야 한다.
  3. **정규화 및 심볼릭 링크 탈출 차단:** `canonical_root = fs::canonicalize(repo_root)`와 `canonical_target = fs::canonicalize(repo_root.join(path))`를 비교해 `canonical_target.starts_with(&canonical_root)`가 아니면 거부(`failed: path_escape`).
  4. **금지 경로 차단 (`AGENTS.md` §3):** 정규화 상대 경로에 `.git`, `.agent-flow` 세그먼트가 있거나 비밀·환경 파일(`.env`, `.env.*`, `*.pem`, `*.key`, `credentials*`, `*.p12`)이면 열지 않고 거부(`failed: forbidden_path`).
  5. **읽기 전용 크기·줄 범위 상한:** 일반 파일(`is_file()`)만 `fs::File::open`으로 읽기 전용 열람하며, 메타데이터 크기가 **`2 MiB` (`2_097_152` B)** 초과이면 열지 않고 거부(`failed: too_large`). 줄 수를 세어 `1 <= line <= actual_lines` 및 (`lineEnd` 존재 시) `line <= lineEnd <= actual_lines`이면 `verified`에, 아니면 `failed: line_out_of_range`에 기록한다. 파일 없음·읽기 오류는 `failed: not_found`.
- **`evidenceRefs` 및 `verified[]` / `failed[]` 정본 문자열 형식:**
  - `file_line`: `"file:<path>:<line>"` 또는 `"file:<path>:<line>-<lineEnd>"` (`evidenceCheck` 검증 대상: 위 1~5 통과 시 `verified[]`, 위반 시 `failed[]`에 `"<ref> (<reason_code>)"` 기록)
  - `command_output`: `"cmd:<trimmed_command_max_120_chars>"` (`evidenceRefs` 표기 전용; 실행 금지이므로 `evidenceCheck.verified` 진입 불가, `evidenceCheck`가 실행하지 않음)
  - `measured_value`: `"metric:<metric>=<value>"` (`evidenceRefs` 표기 전용; 재측정 금지이므로 `evidenceCheck.verified` 진입 불가)
  - `link`: `"link:<url>"` (`evidenceRefs` 표기 전용; 외부 조회 금지이므로 `evidenceCheck.verified` 진입 불가)
  - `reason_code` 닫힌 집합(`file_line` 실패 전용): `no_repo_root`, `path_escape`, `forbidden_path`, `not_found`, `too_large`, `line_out_of_range`, `invalid_format`.

#### 13.2.3 비동기 갱신 경로 및 정산 비침범

- **룸 카드 DB 갱신:** `auto`·`manual` 삼각검증은 카드 생성 이후 비동기로 완료된다. DB 갱신은 반드시 **`UPDATE p4_room_owner_cards SET evidence_json = ?1 WHERE room_id = ?2 AND card_id = ?3 AND status = 'pending'`** 조건부 갱신으로 수행해 **열린(`pending`) 카드의 `evidence_json` 안 `triangulation` 키만** 병합한다. `status`, `committed_action`, `committed_ref`, `options_json`은 절대 수정하지 않는다(이미 `committed`·`dismissed`·`expired`된 카드면 변경 0행으로 버리고 이벤트를 내지 않는다).
- **실시간 이벤트:** DB 갱신 1행 성공 시 기존 `room.card_created`(`rooms.rs:2054`)·`room.card_settled`(`:2162`) 네이밍에 맞춰 **`room.card_updated`**(`{ roomId, cardId, card }`)와 `emit_room_updated_event_tx`를 발행한다.
- **G1 인메모리 저장소 (`ctx.state.bot_genui`, `bots_platform.rs:4589-4787`):** `bot_genui` 락 안에서 대상 블록의 `status == "open"`일 때만 `triangulation`을 병합하고 `bot.genui_block` WS 이벤트(`genui.rs:1425-1474`)를 재발행한다(`submitted`/`submitting`이면 무시).

### 13.3 결정적 트리거 및 쿼터 가드 (`AGENTS.md` #10)

트리거는 프롬프트가 아니라 호스트 Rust 코드가 결정적으로 평가한다.

- **사용 가능한 구독 프로바이더 목록 (`usable_subscription_providers`):** `db.list_provider_accounts()`(`af-desk-db/src/write.rs:634-651`: `archived_at IS NULL`, SQL `ORDER BY priority ASC, created_at ASC`)에서 `enabled == true`이고 `auth_mode == "host_cli_login"`이며 대응 `SupportedProvider`가 호스트에 설치·실행 가능하고 §13.2.1 실행 규약을 지원하는 항목을 추출한 뒤, 호스트가 명시적으로 `(priority ASC, created_at ASC, id ASC)`로 정렬하고(SQL에 없는 `id ASC` 동률 타이브레이크를 호스트가 적용) 고유 `provider_kind` 첫 항목만 남겨 중복 제거한다(같은 프로바이더의 계정 2개는 `CONTRACTS.md` §15.2·§26.7과 동일하게 **1개 프로바이더**로 센다).
- **3개 이상 구독 시 확인자(checker) 결정 규칙:** `usable_subscription_providers`에서 제안자 프로바이더를 제외한 뒤, 위 호스트 `(priority ASC, created_at ASC, id ASC)` 정렬 순서상 첫 번째 프로바이더를 결정적으로 선택한다.
- **90% 쿼터 가드 평가 창 및 결측 시 fail-closed:** `db.usage_limits()`(`af-desk-db/src/read.rs:2071-2148`)의 `windows`에서 `w.provider == checker_provider && !w.stale`인 활성 창들의 `used_percent` 중 **최댓값(`max`)**을 계산한다.
  - `max >= 90.0`이면 `auto`를 실행하지 않고 `manual` 버튼으로 폴백한다(90%는 승인된 기준값).
  - 해당 확인 프로바이더의 **활성 창이 0개이거나 모든 활성 창의 `used_percent`가 `None`이면 fail-closed로 `auto`를 실행하지 않고 `manual` 버튼으로 폴백**한다(사용량 미관측 상태의 자동 쿼터 소진 방지).

| 조건 | `mode` | 동작 |
|---|---|---|
| `AFDESK_B_OFF=1` | `off` | 삼각검증 비활성화 |
| 카드에 유효한 제안자 `recommendation`(꼭짓점 1) 없음 | `off` | 삼각검증 미적용(자동 실행 0회, 수동 `"교차 확인"` 버튼 비활성화/숨김) |
| `usable_subscription_providers.len() >= 2` + 카드 옵션 중 `actionKind` ∈ `{start_coding_new_branch, create_new_project}`(`agy_routing.rs:37-44`) + 유효 `recommendation` 있음 + 확인자 활성 창 `max(used_percent) < 90.0` | `auto` | 호스트가 자동으로 2차 확인 실행 |
| 위 자동 조건이지만 확인자 활성 창 `max(used_percent) >= 90.0` 또는 활성 창 데이터 결측/전부 `stale` | `manual` | fail-closed로 자동 실행 건너뛰고 `"교차 확인"` 버튼으로 폴백 |
| `usable_subscription_providers.len() >= 2` + 위 두 `actionKind` 외의 모든 카드 | `manual` | `"교차 확인"` 버튼 제공 |
| `usable_subscription_providers.len() == 1` | `off` (기본값) | 자동 실행 없음, `"교차 확인"` 버튼은 사용자가 원하면 수동 실행 가능(`same_provider`; `agy` 단독 사용자도 승인된 안 (a) `submit_triangulation_vote`로 수동 실행 가능) |

### 13.4 UI 문구 및 표시 규칙

Kim et al. (ICML 2025, arXiv `2506.07962`) 및 Ding 2026 (arXiv `2607.08065`)에 따라 과신 유도 문구를 금지한다.

- **절대 금지 문구:** `"확신"`, `"정답"` (및 동등 의미의 확정 판정 배지).
- **허용 상태 문구:** `"합의"`(`agree`), `"갈림"`(`split`), `"교차 확인 실패"`(`abstain`)만 사용하고 독립성 라벨을 함께 표시한다.
- **`same_provider` 필수 표기:** `independence == "same_provider"`일 때는 항상 `"같은 프로바이더 확인"`을 표시한다.
- **`split` 강조:** `outcome == "split"`일 때 두 투표가 고른 옵션과 차이가 나는 근거 항목만 강조한다.
- 모든 GPUI 요소는 `evidence_decision_card.rs`에서 `theme.rs` 토큰만 사용해 렌더링한다(§6.3).

### 13.5 대안 비교 및 채택 이유 (`dc2-triangulation.md`)

| 항목 | 안 (A) 추천·승인: 고위험 자동 + 나머지 수동 버튼 | 안 (B): 항상 수동 버튼만 (자동 없음) |
|---|---|---|
| 영향 범위 | 서버 러너·트리거·쿼터 가드(`db.usage_limits()`), 프로토콜 필드, GPUI 카드 | 서버 러너, 프로토콜 필드, GPUI 카드 |
| 장점 | 새 브랜치 코딩·프로젝트 생성처럼 작업과 쿼터를 소비하는 고위험 결정이 사용자 기억에 의존하지 않고 자동 교차 확인된다. 고정 `actionKind` 집합이라 결정적이고 시험 가능하다 | 구현이 가장 단순하다. 사용자가 누를 때만 추가 호출이 일어나 쿼터 변동이 없다 |
| 단점 | 자동 대상 카드마다 모델 호출 +1회. 트리거와 90% 쿼터 가드 코드가 늘어난다 | 사용자가 누르는 것을 잊으면 고위험 카드가 확인 없이 넘어간다 |
| 관측 근거 | 트리거 종류 `agy_routing.rs:37-44`, 사용량 API `features/read_api/usage.rs:148`·`af-desk-db/src/read.rs:2071-2112`·`desk-protocol/src/usage.rs:808-810` | 동일 |

**채택 이유 (안 A, 2026-12-06 승인):** 중요한 결정의 교차 확인이라는 목표를 달성하면서도, 대상을 고정된 `actionKind` 2종과 90% 쿼터 가드·단일 구독 기본 `off`로 한정해 비용과 복잡도를 결정적으로 통제한다.

### 13.6 필수 변이 시험 (`dc2`, 가짜 2차 투표 사용·유료 모델 호출 0건)

각 시험은 대응하는 장치를 끄면 반드시 실패해야 한다(`approved-2026-12-06-b.md:22-30`).

| ID | 검증 대상 | 기대 | 끄면 실패하는 장치 |
|---|---|---|---|
| T01 | 2차 판정기 입력 프롬프트/컨텍스트 (제안자 `recommendation` + P-B 이동 `unverified[{ field: "recommendation" }]` 포함 카드) | 제안자의 `recommendation`과 `field == "recommendation"` 미확인 항목(사유 텍스트 포함)이 2차 투표 입력에 절대 포함되지 않음 | 추천 및 `field: "recommendation"` 제거 필터 |
| T02 | `proposer` ≠ 2차 투표 (`split`), 및 제안자 추천 부재 카드 | `proposer` ≠ 2차 투표 시 `outcome == "split"`, 총 투표 수 2, 3차 호출 0회, 사람 결정으로 전달; 유효 `recommendation` 부재 카드는 `mode == "off"`, 자동·수동 호출 0회(단독 투표 `split`/`agree` 생성 불가) | 적응 중단(2회 상한) 및 꼭짓점 1 존재 검사 |
| T03 | 2차 투표 오류/타임아웃 (`abstain`) | `outcome == "abstain"`, 합의 집계 0, UI 표기 `"교차 확인 실패"`(합의 문구 미노출) | `abstain` 분리 처리 |
| T04 | 자동 트리거 `actionKind`·구독 수(1·2·3개)·동일 프로바이더 다중 계정·동일 `(priority, created_at)` 동률 매트릭스 | 고유 구독 프로바이더 ≥ 2이고 `{start_coding_new_branch, create_new_project}` 포함 시에만 `auto`(3개 이상 및 동률 시 호스트 `(priority ASC, created_at ASC, id ASC)` 결정적 선택); 그 외 `actionKind`는 `manual` | 결정적 트리거 목록, 고유 프로바이더 집계, 호스트 `id ASC` 타이브레이크 |
| T05 | 확인 프로바이더 활성 창 `max(used_percent)` 89% vs 90% vs 95% vs 창 없음/전부 `stale`·`None` | `89%`만 `auto`; `>= 90%` 및 사용량 결측/`stale`은 전부 `manual` 버튼으로 fail-closed 폴백 | 90% 쿼터 가드 및 결측 fail-closed 분기 |
| T06 | 단일 구독 설정 + `agy` §26.7 경계 | 단일 구독 기본 `mode == "off"`, 자동 호출 0회, 수동 호출 시 `independence == "same_provider"`; `agy`는 `execute_text_only_one_shot`·텍스트 태그 미사용, `file_line` 탈출(`../`·심볼릭 링크·`.git`) 거부 및 `command_output` 비실행 확인 | 단일 구독 기본 `off`, §26.7 경계, `evidenceCheck` 보안 가드 |
| T07 | GPUI 렌더 출력(`agree`/`split`/`abstain` × `cross_provider`/`same_provider`) | 출력 텍스트에 `"확신"`·`"정답"` 0건; `same_provider`에 `"같은 프로바이더 확인"` 포함; 정산 완료(`committed`) 카드에 `room.card_updated` 미적용 | UI 문구 규칙 및 `pending`-only 갱신 가드 |

### 13.7 삭제 조건 및 재검토 트리거 (`ADR-0002` §2.3 Unship Trigger)

- **삭제 조건 (Unship Trigger):** 독립성 등급별(`cross_provider`, `same_provider`)로 삼각검증을 거친 카드 **200건** 이상을 집계했을 때 **`split` 비율이 2% 미만**이면 해당 등급의 자동/삼각검증 경계 모듈 삭제를 사람 승인 후보로 올린다.
- **재검토 트리거 (Revisit Trigger):** 메이저 모델 릴리스마다 `split` 비율과 90% 쿼터 가드를 재점검한다.
- 구현 시 `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` §2.3에 본 삭제 조건을 함께 기록한다.
