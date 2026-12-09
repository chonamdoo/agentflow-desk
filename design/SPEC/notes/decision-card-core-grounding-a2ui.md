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
| G2 세션 인라인 | `session_runner.rs` `complete_turn_and_notify` 직전, assistant 텍스트에서 블록 추출 | 세션 `cwd` |
| G1 봇 GenUI | `bot_genui_skills.rs:123` 정규화 직후 | `ensure_bot_workspace_dir(data_dir, bot_id)` |
| R·R' 룸 카드 | `agy_routing.rs:910` 정규화 직후 | `ensure_room_workspace_dir(data_dir, room_id)` |

순수 정규화(`AgentInput`, IO 없음)는 그대로 두고, 그 결과에 IO 단계 `ground_file_line_evidence(&mut card, root)`를 덧붙인다. 정규화의 멱등성(`evidence-decision-cards.md` §4.3)은 순수 단계에만 요구한다.

### 3.2 `file_line` 실재 검증

각 `file_line` 근거에 대해 순서대로 검사하고, 처음 실패한 항목에서 그 근거를 버린다.

1. `root.join(path)`을 `canonicalize`한다. 실패하면 `file_not_found`.
2. 결과가 `canonicalize(root)` 아래가 아니면(심볼릭 링크 탈출 포함) `file_not_found`.
3. 일반 파일이 아니거나 크기가 `MAX_GROUNDING_FILE_BYTES`(4 MiB)를 넘으면 `file_not_found`.
4. 줄 수를 센다(마지막 줄바꿈 뒤 빈 줄은 세지 않는다). `line` 또는 `lineEnd`가 줄 수보다 크면 `line_out_of_range`.

- 한 턴의 검사 파일 수 상한 `MAX_GROUNDING_FILES_PER_TURN`은 32다. 33번째 파일부터는 검사하지 않고 근거를 그대로 둔 채 요약 `groundingSkipped`에 센다. 검사하지 못한 근거를 거짓으로 판정하지 않기 위해서다.
- 근거가 버려져 주장의 유효 근거가 0개가 되면 기존 N4 규칙대로 `unverified`로 옮긴다. 이때 `code`는 그 주장에서 마지막으로 버린 사유(`file_not_found` 또는 `line_out_of_range`)다.
- 추천의 근거가 모두 버려지면 기존 N5 규칙대로 추천을 제거하고 `code: "invalid_evidence"`로 옮긴다.
- 파일 내용은 저장·전송하지 않는다. 줄 수만 쓴다.

### 3.3 세션 인라인 블록 저장

- 추출 규칙은 GPUI와 같다: 언어 태그가 `a2ui` 또는 `genui`(대소문자 무시)인 펜스(`thread_pane.rs:7786`), JSON 객체 또는 배열. `fenceIndex`는 텍스트 앞에서부터 이 두 태그 펜스만 0부터 센 순번이다(결정 블록이 아닌 펜스도 센다). 네 화면이 같은 규칙으로 센다.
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
| `t_<optionId>` / `s_<optionId>` | `Text` | 옵션 `title` / `subtitle` |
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
- 선택 확정 `choice.submit`은 기존 세션 인라인 선택 경로를 그대로 쓴다: 고른 옵션의 `title`(비면 `id`)을 세션의 다음 사용자 메시지로 보낸다(`desk-gpui/src/thread_pane.rs:7887-7900` `A2UiThreadAction::SelectChoice`). 네 화면이 같은 문자열을 보낸다.

## 4. 계약 변경 (`CONTRACTS.md` §26)

- 5항 `code` 목록에 `file_not_found`·`line_out_of_range`를 더한다.
- 새 10항: 세 경로의 `file_line` 실재 검증(§3.1·§3.2)과 세션 `genuiBlocks`(§3.3), A2UI 템플릿(§3.4).
- `Stored` 모드 클라이언트는 모르는 `code`를 일반 `[미확인]`로 렌더한다(기존 §2.6 전방 확장 규칙).

## 5. 시험

| id | 대상 | 기대 |
|---|---|---|
| T1 | 코어 `ground_file_line_evidence` | 있는 파일·줄 유지, 없는 파일 `file_not_found`, 줄 초과 `line_out_of_range`, 루트 밖 심볼릭 링크 `file_not_found`, 4 MiB 초과 `file_not_found`, 33번째 파일 `groundingSkipped` |
| T2 | 코어 세션 턴 완료 | 가짜 프로바이더가 `a2ui` 펜스를 내면 assistant 항목에 `genuiBlocks[0].block`·`a2ui`가 저장되고 근거 없는 주장이 `unverified`로 이동 |
| T3 | 코어 봇·룸 경로 | 같은 근거 입력에 세 경로가 같은 `unverified` 결과 |
| T4 | 공용 픽스처 | `design/fixtures/decision-cards/core-a2ui/*.json`의 기대 `block`·`a2ui`와 코어 출력이 JSON 값으로 같다(키 순서 무시) |
| T5 | GPUI·웹 | 픽스처 `a2ui`를 렌더: 선택 전 `confirm` 비활성, 선택 후 활성, `unverified` 비면 `[미확인]` 머리말 없음 |
| T6 | Android·iOS | 픽스처 `block`의 `file_not_found`·`line_out_of_range` 항목이 `[미확인]`에 표시 |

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
