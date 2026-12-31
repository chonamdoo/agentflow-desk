---
status: accepted
date: 2026-11-28
scope: agentflow-desk (web, desk-gpui, mobile/android, mobile/ios)
---

# ADR-0008: 디자인 시스템 단일 진실 공급원(SSOT) 및 교차 화면 공용 컴포넌트 원칙

`agentflow-desk`의 웹 UI(`app/apps/web`), 네이티브 GPUI 데스크톱 UI(`experiments/desk-gpui`), Android UI(`mobile/android`), iOS UI(`mobile/ios`)에서 여러 화면과 패널을 가로지르는 UI 패턴(멘션 팝업, 봇 호출 카드, 모델 피커 팝오버, 상태 필, 여백 눈금 토큰, 대화상자)이 복붙·색상 하드코딩·임의 여백으로 갈라지는 것을 막기 위해 디자인 시스템 단일 진실 공급원(SSOT)과 공용 드롭인 컴포넌트 원칙을 본 ADR로 고정한다. 기존 절대 규칙(`AGENTS.md`), 코드 품질·`no-comments`·UI 레이아웃 실측 검증 원칙(`docs/adr/0001-coding-and-design-principles.md`), UI 문구·명칭 기준(`docs/adr/0003-ui-copy-and-naming.md`), 단일 제품 IA·비가시 코어 경계(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`)와 함께 적용한다.

네 플랫폼은 승인된 Nara 시안과 공통 토큰을 따른다. 화면은 플랫폼별 공용 부품을 조합한다. 설계 승인부터 출시 판정까지는 [§3.5](#35-ui-변경-운영-절차)를 따른다.

---

## 1. 맥락 (Context)

- 홈·프로젝트 대화(`thread_pane.rs`, `thread-view.tsx`)와 봇 대화(`bots_pane.rs`, `bot-workspace.tsx`), 사이드바(`task_pane.rs`, `sidebar.tsx`), 설정·모달(`main.rs`, `af_workflow_modal.rs`, `af_start_modal.rs`, `af-workflow-dialog.tsx`, `af-start-dialog.tsx`)은 동일한 상호작용 패턴을 공유한다.
- 특정 화면 구현 파일 안에 팝업 마크업, 상태 배지 스타일, hex 색상 상수, 임의 여백 수치를 직접 복제하면 화면마다 패딩·명도·경계선·오버레이 레이어가 어긋나고 수정 시 누락이 반복된다.
- 따라서 토큰 정의와 재사용 컴포넌트의 정본 위치를 코드 구조 수준에서 고정하고, `ADR-0001`의 레이아웃 실측 검증과 `no-comments` 규칙을 함께 집행한다.

---

## 2. 디자인 시스템 단일 진실 공급원 (SSOT)

| 계층 | SSOT 정본 모듈 | 역할 및 제공 대상 |
|---|---|---|
| **공통 여백 눈금 원본 · 생성기** | `design/tokens/spacing.json`, `server-rs/crates/af-desk-tools/src/spacing_tokens.rs` | 4플랫폼 공통 13단계 여백 눈금(기본 9단계 `4, 8, 12, 16, 20, 24, 32, 48, 72` + 반 칸 4단계 `2, 6, 10, 14` = `s0_5u`, `s1_5u`, `s2_5u`, `s3_5u`)을 단일 원본으로 정의하고 `af-desk-tools gen-spacing-tokens --write \| --check`로 4플랫폼 생성물을 결정적으로 동기화 |
| **공통 색·크기 등 원본과 생성기** | `design/tokens/colors.json`, `design/tokens/primitives.json`, `server-rs/crates/af-desk-tools/src/design_tokens.rs` | `af-desk-tools gen-design-tokens --check --strict-wiring`으로 Web·GPUI·Android·iOS 생성물과 연결을 검사한다. |
| **모바일 틀·화면 깊이** | `design/tokens/{mobile-shell,mobile-navigation,colors,preview}.json` | 입력이나 생성기를 바꾸면 `node tools/generate-mobile-tokens.mjs --check`로 Android 화면 깊이와 iOS 화면 깊이·앱 틀을 확인한다. |
| **Web 토큰** | `app/apps/web/src/index.css`, `app/apps/web/src/styles/generated-spacing.css` | `--s0_5u`..`--s9u`(생성 CSS `@import`), `--bg`, `--sunk`, `--s1`..`--s3`, `--fg`..`--fg4`, `--line`, `--line-2`, `--hl`, `--hl-2`, `--lift-1`..`--lift-3`, `--r-xs`..`--r-2xl`/`--r-pill`, `--action`, `--action-ink`, `--ember`, 상태 토큰(`--running`, `--needs`, `--done`, `--failed`, `--idle`, `--refusal`, `--sealed`, `--human`, `--merged`) |
| **Web 공용 컴포넌트 배럴** | `app/apps/web/src/components/ui/design-system.ts` | `app/apps/web/src/components/ui/*`의 모든 공용 프리미티브와 교차 화면 패턴의 단일 export 진입점 |
| **Web 공용 UI 디렉터리** | `app/apps/web/src/components/ui/*` | `badge.tsx`, `card.tsx`, `approval-card.tsx`, `bot-character.tsx`, `bot-mention-popup.tsx`, `bot-call-card.tsx`, `code.tsx`, `dialog.tsx`, `alert-dialog.tsx`, `popover.tsx`, `select.tsx`, `sheet.tsx`, `fsm.tsx`, `genui.tsx`, `ds-icon.tsx` 등 |
| **GPUI 토큰** | `experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs`, `experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs`, `experiments/desk-gpui/crates/desk-ui-kit/src/generated_tokens.rs` | `space::S0_5U`..`S9U`·`SPACE_SCALE`(생성 모듈 재노출), `ThemePalette`(라이트/다크 표면·전경·선·상태 색·`lift_1`/`lift_2`/`lift_3`), `radius`, `spacing`(채팅/컴포저 간격 상수), `status_pill`, `primary_action_style`, `type_scale`, 단축키 힌트 상수 |
| **GPUI 공용 컴포넌트** | `experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs` | `BotMentionCandidate`, UTF-8 안전 `@` 멘션 추출·필터·적용, `render_bot_mention_popup`, `BotCallDisplayKind`, `parse_bot_call_events`, `render_bot_call_row`, `render_user_message_with_mentions`, `render_block_scroll_viewport`, `render_modal_scrim`, `render_delete_blocker_banner` 등 교차 화면 드롭인 컴포넌트 |
| **GPUI 공용 아이콘·아바타** | `experiments/desk-gpui/crates/desk-ui-kit/src/icons.rs`, `experiments/desk-gpui/crates/desk-ui-kit/src/bot_avatars.rs` | `IconName`(`Calendar`, `Refresh`, `Folder`, `Plus` 등 내장 SVG 에셋)과 `icon_svg`, `resolve_bot_avatar`·`render_resolved_bot_avatar` 기반 봇 아바타 렌더링 SSOT |
| **Android 토큰** | `mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt`, `mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt` | `AgentFlowSpacing`(`s0_5u`..`s9u`, 생성 객체 참조), `AgentFlowRadius`, `AgentFlowBorder`, `AgentFlowDuration`, `AgentFlowMotion`, `AgentFlowColors` |
| **iOS 토큰** | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift`, `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift` | `AgentFlowSpace`(`u0_5`..`u9`, 생성 열거형 참조), `AgentFlowRadius`, `AgentFlowFont`, `AgentFlowDuration`, `AgentFlowLayout`, `AgentFlowMotion`, `AgentFlowPalette` |

---

## 3. 교차 화면 UI 패턴 및 필수 규칙

1. **드롭인 컴포넌트 작성 의무:** 아래 교차 화면 패턴은 반드시 SSOT 모듈(`app/apps/web/src/components/ui/*` + `design-system.ts` re-export, GPUI `theme.rs` + `ui_components.rs`) 안에 자립형 드롭인 컴포넌트로 구현한다. 각 패널·라우트·모달은 데이터와 콜백만 전달해 마운트한다.
   - **멘션 팝업:** Web `bot-mention-popup.tsx`(`BotMentionPopup`, `extractAtMentionQuery`, `applyAtMention`) 및 GPUI `ui_components.rs`(`render_bot_mention_popup`, `extract_at_mention_query`, `apply_at_mention`). 봇 대화와 프로젝트 대화 컴포저가 동일 컴포넌트를 공유한다.
   - **봇 호출 카드 및 멘션 하이라이트:** Web `bot-call-card.tsx`(`BotCallCardList`, `MentionHighlightedText`, `parseBotCallToolEvents`) 및 GPUI `ui_components.rs`(`render_bot_call_row`, `render_user_message_with_mentions`, `parse_bot_call_events`).
   - **모델 피커 팝오버:** GPUI `model_picker.rs`(`deferred(anchored()...)` + `Display::Block` 스크롤 뷰포트) 및 Web `select.tsx`/`popover.tsx` 기반 공용 선택기.
   - **상태 필(Status Pills)·배지:** Web `badge.tsx`·`fsm.tsx`·`code.tsx`(`Badge`, `Chip`, `FilterChip`, `CardStateBadge`, `WaitingKindChip`, `ProvenancePill`) 및 GPUI `theme.rs` 상태 색·배지 헬퍼.
   - **채팅·컴포저 간격 토큰:** GPUI `theme.rs`의 `spacing` 모듈(`CHAT_TAIL_BREATHING_PX`, `COMPOSER_TOP_GAP_PX`, `COMPOSER_BOTTOM_PAD_PX`)과 Web `index.css`/공용 클래스의 동일 의미 간격을 `bots_pane.rs`·`thread_pane.rs`·`bot-workspace.tsx`·`thread-view.tsx`가 함께 사용한다.
   - **대화상자·모달·드로어:** Web `dialog.tsx`·`alert-dialog.tsx`·`sheet.tsx` 및 GPUI 공용 모달 뷰포트(`Display::Block` 스크롤 + 내부 `body_col` 패턴).
2. **하드코딩 및 복붙 금지:** 기능 화면(`bots_pane.rs`, `thread_pane.rs`, `task_pane.rs`, `main.rs`, `routes/*`, `components/bots/*`, `components/thread/*`)에서 팝업·호출 카드·상태 필 마크업을 복붙하거나, CSS 변수를 우회한 hex/oklch 색상을 새로 하드코딩하거나, `design-system.ts`를 우회해 내부 구현 세부 스타일을 임의로 복제하지 않는다.
3. **`ADR-0001` · `ADR-0003` · `ADR-0005` 동시 준수:**
   - **레이아웃 실측 검증 (`ADR-0001`):** 공용 컴포넌트나 간격 토큰을 추가·수정한 뒤에는 스타일 코드 추측으로 끝내지 않고 실제 렌더링 엔진(GPUI + CoreText + Taffy 또는 브라우저 DOM bounding box)에서 요소 간격·클리핑·대칭 패딩(`|top_padding - bottom_padding| <= 1.5px`)을 실측으로 검증한다.
   - **주석 금지 (`ADR-0001` `no-comments`):** SSOT 컴포넌트와 호출부 코드 추가·수정 시 불필요한 주석을 남기지 않고 타입·이름·구조로 의도를 드러낸다.
   - **표시 문구 (`ADR-0003` / `ADR-0005`):** 모든 공용 UI 문구는 평문 한국어(`프로바이더`, `코딩` 등)를 유지하고, 프로토콜 식별자·원문 오류는 접힌 `진단` / `문제 해결 정보` 영역으로 격리한다.

### 3.1 신규 등록 GPUI 공용 서피스·컴포넌트 및 상시 규칙 (2026-11-29 개정, `ADR-0009` 연동)

| 대상 모듈 / 심볼 | 등록 역할 및 SSOT 토큰 재사용 |
|---|---|
| `experiments/desk-gpui/crates/desk-gpui/src/schedule_pane.rs` (`SchedulePane`, `ScheduleViewMode`) | 일간(`Day`)·주간(`Week`)·월간(`Month`) 캘린더와 우측 `예정된 실행` 사이드바. `theme.rs`(`ThemePalette`, `status_pill`, `primary_action_style`, `radius`, `type_scale`), `ui_components.rs`(`render_block_scroll_viewport`), `icons.rs`(`IconName::Calendar`), `bot_avatars.rs`(`render_resolved_bot_avatar`)를 조합해 렌더링한다. |
| `experiments/desk-gpui/crates/desk-ui-kit/src/icons.rs` (`IconName::Calendar`, `assets/icons/calendar.svg`) | 사이드바 `일정` 내비게이션(`task_pane.rs`)과 `SchedulePane` 헤더·빈 상태가 공유하는 정본 캘린더 아이콘. |
| `experiments/desk-gpui/crates/desk-gpui/src/main.rs` (`CenterMode::WorkspaceEmpty`, `render_workspace_empty_body`, `render_shortcut_hint_row`) | 활성 프로젝트 제거 및 마지막 대화 삭제 후 진입하는 중립 빈 워크스페이스 랜딩 서피스. `ThemePalette`(`bg`, `s1`, `s2`, `line`, `line2`, `fg`, `fg2`, `fg3`), `radius`, `MONO_FONT_FAMILY`, `IconName::Folder`/`Plus`를 재사용하고 좁은 창 폭에서 `flex_wrap`으로 줄바꿈한다. |
| `experiments/desk-gpui/crates/desk-gpui/src/diff_pane.rs` (`DiffPane::is_no_workspace_state`) | 활성 워크스페이스가 없을 때 Git 헤더·오류 배너 없이 `palette.sunk`·`panel_border`·`palette.fg3` 토큰만으로 조용한 안내를 표시하는 공용 빈 상태 분기. |
| `experiments/desk-gpui/crates/desk-gpui/src/model_picker.rs` (`render_model_picker_popover` `on_refresh`) | 팝오버 헤더 우측에 `IconName::Refresh`와 `palette.s2`/`s3`/`line`/`fg2` 토큰으로 배치되는 인라인 모델 새로고침 트리거. 프로젝트 대화·봇 대화·새 작업 모달·`af` 워크플로우 모달 전역에서 동일한 수동 재탐색 UX를 제공한다. |

- **상시 규칙 (Standing Rule — 모든 신규 UI 컴포넌트 의무):**
  1. 새로 작성하는 모든 UI 컴포넌트·패널·모달은 예외 없이 기존 디자인 시스템 SSOT(`theme.rs`, `ui_components.rs`, `icons.rs`, `bot_avatars.rs` 및 Web `index.css`·`design-system.ts`)의 토큰과 프리미티브만 재사용해야 하며, 컴포넌트 파일 내부에 raw hex 색상값(`0x...`, `#...`)을 직접 하드코딩하는 것을 절대 금지한다.
  2. 모든 신규·수정 UI 컴포넌트는 완료 보고 전에 **다크(Dark) 및 라이트(Light) 테마 양쪽 전환 검증**과 **`ADR-0001`의 시각·레이아웃 실측 검증**(오버플로·클리핑·좁은 폭 줄바꿈·대칭 패딩 `|top_padding - bottom_padding| <= 1.5px`)을 반드시 통과해야 한다.

### 3.2 GPUI 디자인 값 단일 출처와 CI 강제 (2026-12-05 개정)

설계는 `design/SPEC/notes/gpui-screen-gallery-and-layout-gate.md` §4이고, 사용자 결정은 같은 문서 §10에 있다. 사용자는 GPUI의 여백·크기·글자 크기·줄 높이·모서리·색을 전부 토큰 하나의 출처에서 가져오고, 컴포넌트가 값을 직접 쓰면 CI가 막도록 지시했다.

1. GPUI 컴포넌트(`experiments/desk-gpui/crates/desk-gpui/src/` 가운데 `theme.rs`와 `design_tokens.rs`를 뺀 전부)는 여백·크기·글자 크기·줄 높이·모서리·불투명도·색의 값을 직접 쓰지 않는다. 숫자 리터럴, 숫자를 담은 지역 상수, 원시 색 리터럴, 값이 이름에 든 gpui 헬퍼가 모두 해당한다.
2. 값은 `theme.rs`의 원시 눈금과 `design_tokens.rs`의 의미 토큰에만 둔다. 같은 컨테이너의 형제 표면은 같은 `surface::*` 토큰을 참조한다.
3. 여백 토큰은 컨테이너의 안쪽 테두리 선(padding box 가장자리)을 기준으로 정의하고, 실측 검증도 같은 기준으로 한다. 1px 테두리는 `border::HAIRLINE`으로 따로 센다.
4. 이 규칙은 `af-adr-lint`의 `gpui-direct-design-value`가 강제한다. 예외는 그 규칙의 닫힌 목록뿐이고 자리별 예외는 없다. 옮기는 동안의 기준선 파일은 T3에서 삭제하며 다시 만들지 않는다.

| 층 | 파일 | 내용 | 숫자 리터럴 |
|---|---|---|---|
| 원시 눈금 | `theme.rs` | `space`, `radius`, `type_scale`, `ThemePalette`, `motion`. T1-a에서 반 칸 `space::S0_5U`(2)·`S1_5U`(6)·`S2_5U`(10)·`S3_5U`(14)와 `border::HAIRLINE`(1)을 더한다 | 허용 |
| 의미 토큰 | `design_tokens.rs`(T1-a에서 만든다) | `surface::*`, `control::*`, `text_role::*`, `stack::*`, `indent::*`, `dim::*`. 원시 눈금을 참조만 한다 | `dim` 모듈(컴포넌트 고유 너비·높이·상한)에서만 허용 |
| 컴포넌트 | 그 밖의 `src` 전부 | 토큰만 참조한다 | 금지 |

- **눈금 밖의 값.** 지금 코드에 있는 눈금 밖 글자 크기(11.5, 10.5 등)와 홀수 여백은 옮기는 동안만 `type_scale::legacy`, `space::legacy`에 이름을 준다. 값은 그대로 두고 이름만 주는 임시 장치다. 어느 눈금 단계로 당길지는 T2 착수 때 정하고, T2가 끝나면 `legacy` 모듈을 지운다. T3부터 린트가 `legacy::` 참조를 막는다.
- **규칙의 대상.** `experiments/desk-gpui/crates/desk-gpui/src/**`의 `.rs` 파일 가운데 `theme.rs`, `design_tokens.rs`의 `dim` 모듈, `src/gallery/**`, 시험 코드(`#[cfg(test)]` 범위, 시험 경로)를 뺀 전부다. 색 규칙(`ADR-0008-DESIGN-SYSTEM-SSOT`)이 빼 주는 `ui_components.rs`와 `ui_components/`는 T3부터 대상에 넣는다.
- **잡는 것.** P1–P3는 `syn` 구문 트리 순회로 분류하고(구문 분석에 실패한 파일이나 매크로 본문만 기존 토큰 분류기로 폴백한다), P4는 렉서 기준으로 본다. 문자열과 주석 안은 보지 않는다.
  - **P1** `px(…)`, `rems(…)`, `Rems(…)`, `Pixels::from(…)`, `text_size(…)`, `line_height(…)`, `opacity(…)`, `size(…)`, `point(…)` 인자 안의 0이 아닌 숫자 리터럴. 여러 줄에 걸친 인자, 블록·`match`·`loop` 안의 값, 시프트 피연산자(`1 << 4`)도 본다. `px(space::S2U * 2.0)`, `text_size(px(h) * 2.0)`도 걸린다. `gpui`가 아닌 경로로 부른 같은 이름의 함수(`RenderImage::size`)는 대상이 아니다. 이 경로 예외는 P1에만 있다. 함수 선언의 이름(`fn size(buf: [u8; N])`)은 호출이 아니므로 P1·P3 모두 대상이 아니다. `Pixels`의 필드는 `pub(crate)`라 `Pixels(…)` 생성자는 앱에서 쓸 수 없어 목록에 없다.
  - **P2** 같은 파일의 `const`/`static`이 숫자 리터럴로 초기화되고, 그 이름(경로 없이, 또는 `Self::`·`self::`로)이 P1 또는 P3의 인자 자리에 쓰인 것. P1 자리에서는 0이 아닌 리터럴로 초기화한 상수만 세고(E1), P3 자리에서는 0도 색이므로 `const BLACK: u32 = 0x000000;`도 센다. 초기값 안의 인덱스·배열 길이·비교 피연산자(E5)는 세지 않는다. 이름이 `_`인 `const`는 세지 않는다. 초기값이 `=` 다음 줄에 있어도 그 리터럴 줄만 바뀌면 걸린다. `design_tokens.rs`에서는 `dim` 모듈 밖의 0이 아닌 숫자 리터럴 전부(배열·`return`·레이블 블록의 `break 'a [..]` 값, 시프트 식 포함).
  - **P3** 원시 색: `rgb(…)`, `rgba(…)`, `hsl(…)`, `hsla(…)` 인자 안의 숫자 리터럴. 색 값뿐 아니라 그 안의 문턱값도 본다(조건식과 `match` 갈래의 값, 범위, 시프트, 여러 줄 인자 포함, 경로를 붙여 불러도 같다). 비교·범위·패턴 피연산자는 255 이하의 십진 정수일 때만 E5로 빠지고, `0x` 리터럴과 실수는 비교 피연산자여도 센다. `Rgba { … }`, `Hsla { … }` 구조체 리터럴도 원시 색이다. 메서드 `.rgb(…)`, 함수 선언 `fn rgba(…)`, 패턴 자리는 값을 만들지 않으므로 대상이 아니다. 패턴 자리는 `let`·`if let`·`for … in`의 패턴, 문장 첫머리의 구조 분해 대입(`Rgba { r, .. } = c;`), `match` 갈래(`c @`·`ref c @`·속성 `#[..]`·맨 앞 `|`가 붙은 갈래 포함)와 가드가 붙은 갈래(`Rgba { a, .. } if a > 0.5 =>`), `matches!(값, 패턴)`의 둘째 인자, 함수·클로저 인자 패턴, 또는 패턴(`Rgba { .. } | Rgba { .. }`)의 각 갈래, 그리고 이들 안에서 튜플·튜플 구조체·슬라이스·구조체 필드로 감싼 패턴(`Some(Rgba { .. })`, `(Hsla { .. }, _)`, `Theme { accent: Rgba { .. } }`)이다. 함수 호출·인덱스·블록·`match` 본문 안이나 가드 식(`matches!`의 `if` 가드 포함) 안의 구조체 리터럴은 값으로 센다. 여러 줄 색 호출은 호출 하나당 위반 하나로 세며, 바뀐 줄이 그 호출의 어느 리터럴 줄이어도 걸린다. 위반 메시지는 그 호출에서 바뀐 줄에 걸린 첫 리터럴을 적는다. 같은 호출 안의 지역 상수(P2)도 이 위반 하나에 묶인다.
  - **P4** 값이 이름에 든 gpui 헬퍼: 여백·크기·위치(`p*`, `m*`, `gap*`, `w`, `h`, `size`, `min_*`, `max_*`, `top`, `left`, `right`, `bottom`, `inset`)의 숫자 접미(`_2`, `_3p5`, `_px` 등), `text_xs`~`text_3xl`, `rounded_xs`~`rounded_3xl`(모서리별 변형 포함), 두께 2 이상의 `border*_<n>`.
- **닫힌 예외.**
  - **E1** 0: `px(0.0)`, `px(0.)`, 접미 `_0`.
  - **E2** 비율·채움: `_full`, `_auto`, 분수 접미(`w_1_2` 등), `relative(…)`, `flex_1`, `rounded_none`.
  - **E3** `border_1`, `border_{t,b,l,r,x,y}_1`. 1px 선 하나뿐인 닫힌 집합이라 `border::HAIRLINE`과 같은 뜻으로 보고 허용한다(사용자 결정 6).
  - **E4** 변수에서 온 값(`px(width)`). 리터럴이 아니므로 대상이 아니다. 창 크기, 드래그 위치, 측정값이 여기 든다. 계산 결과가 눈금을 벗어나는지는 갤러리의 `L08 token-value`(설계 §3.3, G 슬라이스)가 본다.
  - **E5** 값이 아닌 숫자: 인덱스(`widths[1]`), 배열 길이(`[f32; 4]`), 비교·범위·패턴 피연산자(`if n > 1`, `1 =>`, `0..3`. P3 자리에서는 255 이하의 십진 정수만), 이미지 프레임 번호(`image.size(0)`처럼 메서드 `.size`의 유일한 인자), 튜플 필드(`pair.1`).
- **알려진 빈틈.** 리터럴에서 바로 바꾸는 `23.0.into()`, `let w: Pixels = 23.0.into()`는 대상 함수 이름이 없어 이 규칙이 보지 못한다. 갤러리의 `L08 token-value`가 렌더 결과로 잡는다.

| 단계 | 검사 범위 | 강제 위치 |
|---|---|---|
| T0-a(이 개정) | 추가된 줄. 빚이 남은 파일에서도 새 줄과 고쳐 쓴 줄에는 직접 값을 쓸 수 없다 | 커밋 전 `sh tools/lint-diff.sh --staged`, CI 2단계의 diff 검사 |
| T0-b | 파일 전체. 파일별·패턴별 건수가 `experiments/desk-gpui/design-token-baseline.json`을 넘거나 기준 커밋보다 늘면 실패하고, 기준선에 없는 파일은 0건이어야 한다 | `--check-design-tokens`, `tools/check-adr-ci.sh` 2단계 |
| T3(엄격 전환) | 기준선 파일 삭제 뒤 전체 0건. 기준선 파일이 다시 생기면 `af-adr-lint` 자체 시험이 실패한다 | 같은 자리 |

### 3.3 4플랫폼 공통 여백 원본 · Rust 생성기 · 신규 직접값 차단 (2026-12-13 개정)

Web, GPUI, Android, iOS 네 플랫폼이 같은 4px 기반 여백 눈금을 공유하고 플랫폼 간 표 불일치와 신규 여백 하드코딩을 막기 위해 아래 규칙을 강제한다.

1. **단일 원본과 반 칸 공유:** 여백 눈금의 유일한 정본은 `design/tokens/spacing.json`이다. 기존 9단계(`4, 8, 12, 16, 20, 24, 32, 48, 72`)에 반 칸 4단계(`2, 6, 10, 14` = `s0_5u`, `s1_5u`, `s2_5u`, `s3_5u`)를 더해 총 13단계를 네 플랫폼이 그대로 공유한다.
2. **결정적 Rust 생성기와 수동 편집 금지:** `server-rs/crates/af-desk-tools/src/spacing_tokens.rs` (`af-desk-tools gen-spacing-tokens --write | --check`, zero-Python)가 아래 네 생성 파일을 결정적으로 생성한다. 생성 파일은 직접 편집하지 않고 반드시 `design/tokens/spacing.json`을 수정한 뒤 `--write`로 재생성한다.

| 플랫폼 | 생성 파일 (직접 편집 금지) | 플랫폼 정본 연결 및 하위 호환 심볼 |
|---|---|---|
| Web | `app/apps/web/src/styles/generated-spacing.css` | `app/apps/web/src/index.css`가 `@import`로 연결하며 `--s0_5u`..`--s9u` 노출 |
| GPUI | `experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs` | `experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs`가 `space::S0_5U`..`S9U`와 `SPACE_SCALE`로 재노출 (`space::legacy`·`ThemePalette` 보존) |
| Android | `mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt` | `AgentFlowTheme.kt`의 `AgentFlowSpacing`이 `s0_5u`..`s9u`로 참조 (기존 `s1u`..`s9u` 유지) |
| iOS | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift` | `Theme.swift`의 `AgentFlowSpace`가 `u0_5`..`u9`로 참조 (기존 `u1`..`u9` 유지) |

3. **CI 불일치 및 연결 계층 우회 차단:** `tools/check-adr-ci.sh` Stage 10이 `af-desk-tools gen-spacing-tokens --repo-root <ROOT> --check`를 실행한다. `design/tokens/spacing.json`과 4플랫폼 생성물 중 하나라도 다르거나 누락되거나, 연결 계층(`index.css` `@import` 누락·`--s*u` 수동 재선언, `theme.rs`·`AgentFlowTheme.kt`·`Theme.swift`의 생성물 위임 깨짐)이 수동 덮어쓰기되면 CI가 즉시 실패한다.
4. **4플랫폼 신규 여백 직접값 diff 차단 (`af-adr-lint`):** 기존 기준선(`experiments/desk-gpui/design-token-baseline.json`)은 확대하지 않으며, 새로 추가하거나 고쳐 쓴 줄의 직접 여백 수치를 아래 규칙으로 차단한다.
   - **GPUI (`gpui-direct-design-value`):** §3.2 규칙을 유지하고 `generated_spacing.rs`를 `theme.rs`와 함께 SSOT 파일로 인정한다(`theme.rs` 내부 `#[path = "generated_spacing.rs"]` 연결 및 `generated_spacing::SPACE_SCALE` 위임).
   - **Web (`web-direct-spacing-value`):** `app/apps/web/src/`의 TS/TSX 추가 줄에서 구문 기반 클래스 소비 추출(`className`/`class`/`*ClassName` JSX 속성, DOM `.className`/`.classList`, `cn`/`clsx`/`classNames`/`twMerge`/`twJoin`/`cva` 호출 및 렉시컬 스코프 내 정적 바인딩 추적)과 순수 Rust 여백 토큰 판정을 분리해, 임의 여백 클래스(`p-[17px]`, `gap-[11px]`, `[padding:17px]` 등)와 13단계(`0, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 32, 48, 72px`) 밖의 모든 비눈금 Tailwind 숫자 유틸리티(`p-4.25`, `p-7`, `gap-11`, `p-100`, `p-px` 등 — 표준 9단계·반 칸 4종 유틸리티 `0.5/1/1.5/2/2.5/3/3.5/4/5/6/8/12/18`은 허용)를 차단한다. 동시에 `style={...}`·`CSSProperties` inline style 및 `.style.<prop> =` 정적 여백(여러 줄 RHS·삼항·렉시컬 지역 상수 포함), 그리고 `index.css` 포함 웹 CSS(`generated-spacing.css` 제외) 추가 줄의 직접 px/rem 여백 선언을 차단한다. 닫힌 예외는 `0`/`0px`, `auto`, `var(--*)`, `env(safe-area-inset-*)`뿐이며, 미사용 문자열 바인딩·비클래스 JSX 속성(`name="p-7"`, `id="pr-1040"` 등)·일반 문구·`style={...}` 밖 일반 옵션 객체(`shift({ padding: 8 })` 등)는 대상에서 제외한다.
   - **Android (`android-direct-spacing-value`):** `mobile/android/`의 Kotlin 추가 줄(SSOT 파일과 테스트 제외)에서 `padding(12.dp)`, `Dp(12f)`, `absolutePadding(...)`, `PaddingValues(...)`, `spacedBy(8.dp)`, `Spacer(...height/width/size/requiredHeight/requiredWidth/requiredSize(...))`, 명명된 여백 인자(`spacing = 8.dp` 등)와 이를 참조하는 지역 상수(`val pad = 12.dp`)의 0이 아닌 dp 리터럴을 차단한다. 닫힌 예외는 `0`, 모서리 반경(radius), 테두리(border), 아이콘 크기(icon), 접근성 터치 최소 크기(`44`/`48`), `WindowInsets(...)` 괄호 범위뿐이다.
   - **iOS (`ios-direct-spacing-value`):** `mobile/ios/`의 Swift 추가 줄(SSOT 파일과 테스트 제외)에서 `.padding(12)`, `.padding(.horizontal, 16)`, `EdgeInsets(...)`, `Spacer(minLength: ...)`, `Spacer().frame(height/width: ...)`, `spacing:`/`horizontalSpacing:`/`verticalSpacing:`(줄바꿈 포함), `.contentMargins(...)`, `.safeAreaPadding(...)`의 0이 아닌 숫자 리터럴·삼항/산술식·지역 상수(`let gap: CGFloat = 12`)를 차단한다. 닫힌 예외는 `0`, 모서리 반경(radius), 테두리(border), 아이콘 크기(icon), 접근성 터치 최소 크기(`44`/`48`), `safeAreaInset`, `GeometryReader` 동적 식(`proxy.`/`geometry.`/`geo.`/`safeAreaInsets`), 그리고 Foundation `String.padding(toLength:...)`뿐이다.

### 3.4 공용 부품 SSOT 매니페스트 및 정적 가드 (Class B, 2026-12-28 개정)

4플랫폼 핵심 공용 부품(Composer, Ask/Question Card, Model & Options Picker, Usage Overlay/Sheet, Brand Logo)의 정본 경로와 금지 중복 선언 규칙을 `design/tokens/shared-parts.json`에 선언하고, `af-adr-lint`(`server-rs/crates/af-adr-lint/src/rules/ds_shared_parts.rs`)의 단일 인메모리 패스로 검증한다. 외부 프로세스·중첩 `cargo`·단독 시험 바이너리는 추가하지 않는다.

- **`ds-part-must-be-mounted`:** `--check-repo-guards` 실행 시, 또는 diff가 UI 제품 파일·`design/tokens/shared-parts.json`·`tools/ds-shared-parts-pending.txt`·정본 부품 경로를 건드릴 때 모든 정본 부품이 실제로 존재하고 정본 파일 내부의 비테스트 코드에 선언되며, 디자인 시스템 디렉터리 밖의 기능·화면 비테스트 코드(주석·문자열·미사용 `import`/`use` 제외)에서 실제 호출 구문으로 1회 이상 마운트되는지 검사한다. `--check-repo-guards`에서 매니페스트가 누락되면 실패로 판정한다(fail-closed).
- **`ds-shared-parts-shrink-only`:** 정본 모듈 밖에서 중복 컴포넌트 선언(`*ComposerFrame`, `*ComposerBar`, `*AskCard`, `*UsageOverlay`, `*UsageLimitBar`, `*BrandLogo`, `*BrandLogoView`, `*ModelPickerSheet`, `*composer_chrome`, `*ask_card`, `*usage_overlay`, `*brand_logo_with_ring`)이 새로 생기는 것을 막고, 기존 예외 목록 `tools/ds-shared-parts-pending.txt`의 증가·삭제·이름 변경·바이너리화·낡은 항목(`actual < count`)을 차단한다. `--staged` 실행 시 스테이지된 인덱스 내용을 우선 검사한다.
- **비활성화 스위치 (`ADR-0002` Class B):** `AF_DS_GUARD_OFF=1`, `AFDESK_B_OFF=1`, `AF_B_OFF=1` 중 하나가 설정되면 두 검사를 즉시 건너뛴다.
- **Unship 조건:** 4플랫폼 컴파일러·모듈 경계 규칙이 공용 부품 직접 임포트를 강제하고 `tools/ds-shared-parts-pending.txt`가 3개월 연속 비어 있을 때 `ds_shared_parts.rs`, `tools/ds-shared-parts-pending.txt`, 본 절의 정적 가드를 제거한다.

### 3.5 UI 변경 운영 절차

사람과 AI 에이전트 모두 이 절을 따른다. [구현·검증 점검 기록](../../design/SPEC/notes/nara-ui-contribution-review.md)은 당시 상태를 보여 준다.

#### 기준과 결정권

| 판단할 내용 | 따를 원본 |
|---|---|
| 가능한 동작, 권한, 상태 전이와 결과 | [계약](../../design/SPEC/CONTRACTS.md) 안에서 소유자가 승인한 제품 ADR을 따른다. 시안의 예시 데이터나 제안으로 계약을 바꿀 수 없다. |
| 화면 구성, 이동, 상태별 표시 | 승인된 [Nara](../design/nara/README.md) 한 곳에서 확인한다. [PARTS.md](../design/nara/PARTS.md)가 부품과 기기별 규칙을 정한다. 실행 시안은 이를 화면과 시나리오로 보여 준다. |
| 공통 값과 구현 | §2의 토큰 원본이 값을 정한다. 생성물은 직접 고치지 않는다. §3.4의 등록부는 실제 구현 경로와 호출을 추적한다. 21개 부품 명세와 일대일 대응하지 않는다. |

구현이 명확한 기준에서 벗어났다면 해당 기준으로 복구한다. 원본끼리 다르거나 의도가 불분명하면 해당 변경을 멈춘다. 이슈에 양쪽 경로·리비전·재현 결과를 적고 기존 소유자 결정을 확인한다. 해결되지 않은 제품 선택은 영향과 대안을 붙여 소유자에게 요청한다. 계약 변경은 [구현 지침 §5·§8](../../design/SPEC/IMPLEMENTER-GUIDE.md)을 따른다.

**어디에 기록할까?** 화면 한 곳의 변경은 이슈와 해당 Nara 명세에 남긴다. 여러 화면에 계속 적용할 설계 원칙이 바뀌면 담당 ADR을 함께 개정한다. 이전 결정의 어느 절을 왜 바꿨는지 적는다. 다른 결정으로 대체하면 이전 문서와 [색인](README.md)에서 새 결정을 연결한다. 초안과 대체된 조항은 구현 근거로 쓰지 않는다. 설계 승인 여부는 결정 기록에서, 플랫폼별 적용·검증 여부는 이슈에 연결한 PR에서 확인한다.

#### 이슈부터 병합까지

1. **범위를 정한다.** 이슈에 사용자 문제, 목표와 비목표, 화면·상태·진입점, 부품과 네 플랫폼의 영향, 완료 기준과 수락 명령을 적는다. 한 PR은 한 문제를 다룬다. 여러 패키지에 걸치면 상위 이슈에 공통 기준을 두고 하위 이슈별로 브랜치와 PR을 나눈다.
2. **설계를 구분한다.** 기존 기준대로 구현하거나 결함을 고치면 이슈에 승인된 경로와 커밋 SHA, 재현 조건을 적고 진행한다. 새 화면, 공용 UX, 제품의 모양·동작·기본값 변경은 먼저 Nara 화면과 상태 명세를 고친다. 필요에 따라 부품·시나리오·토큰 원본도 함께 제안한다. [시안 검사](../design/nara/README.md#검사) 전체를 통과한 결과를 이슈에 붙인다. 소유자는 구현 전에 대상 경로·SHA·범위·예외를 명시해 승인한다. 승인 기록을 이슈에 연결한다. 리뷰어 지정만으로 승인 처리하지 않는다. 같은 PR이면 승인된 시안 커밋 다음에 구현 커밋을 둔다.
3. **병렬 작업을 조율한다.** 구현자는 이슈에 담당 플랫폼, 공용 파일과 선행 PR을 남긴다. 같은 부품이나 토큰을 바꾸면 한 담당자가 공용 변경을 맡는다. 나머지는 그 버전을 기준으로 작업한다. 먼저 병합된 변경을 반영한 뒤 호출부와 증거를 다시 확인한다. 별도 문제는 새 이슈로 분리한다. 승인된 모양·상태·동작·예외가 바뀌면 차이와 새 SHA를 남기고 구현 전에 다시 승인받는다.
4. **검증과 리뷰를 분리한다.** 구현자는 승인본과 최종 변경의 차이, 명령·출력과 원본 증거를 PR에 연결한다. 구현자와 다른 리뷰어가 아래 기준과 [REVIEW.md §1–3·§8–9](../../REVIEW.md)를 확인한다. 위반한 규칙 또는 회귀를 파일·줄과 재현 결과로 제시한다. 취향 차이는 차단 사유가 아니다. 모델 리뷰는 REVIEW.md §1의 라운드 상한과 실행 예산을 지킨다. 예외는 REVIEW.md §11만 따른다.
5. **병합과 출시를 구분한다.** 구현자는 자신의 변경을 최종 승인하지 않는다. 병합 권한자는 설계 승인, 리뷰 결과, 필수 검사와 현재 HEAD의 증거를 대조하고 병합을 승인한다. 설계 승인이나 구현자의 자기 보고만으로 병합하지 않는다. 미완성 동작은 [기능 표지](0027-desk-capability-flags-and-fail-closed-gate.md)로 숨기거나 잠그고 검증한다. 공통 기능은 상위 이슈에서 네 플랫폼의 결과와 승인된 예외를 대조하고 [G4·G5](0029-end-to-end-wiring-gates.md)를 충족한 뒤에만 출시 완료로 기록한다.

#### 네 플랫폼에서 같아야 하는 것

- 앱 틀은 폭·방향·입력 방식에 따라 배치한다. 화면은 데이터와 고유한 내용·순서를 맡는다. 탭 선택, 상세 열기, 뒤로 가기, 닫기 뒤 초점과 초안 복귀를 구분한다.
- Web, Mac GPUI, Android Compose, iOS SwiftUI에서는 각 플랫폼의 공용 부품을 쓴다. 토큰의 의미, 시각적 위계, 상태, 접근성 이름·초점·조작 결과를 맞춘다. 기기별 수치는 부품 적용표를 따른다. CSS px를 모든 pt·dp에 일괄 대입하지 않는다.
- 컴포저·모델 선택기·시트·알럿은 화면마다 복제하지 않는다. 호출부는 바깥 배치, 내용, 이벤트와 정해진 크기·종류만 고른다. 내부 색·여백·모서리·상태를 바꾸려면 공용 부품의 옵션을 확장한다. 한 화면의 고유 정보 조합은 그 화면에 둔다.
- 앱이 그리는 다이얼로그는 대화 보관 창과 같은 모양을 쓴다([#4805](https://github.com/chonamdoo/agentflow-desk/issues/4805)). 제목·본문·버튼 영역을 같은 배경에 놓고 선으로 나누지 않는다. 창의 외곽선을 그리지 않는다. 닫기는 평소 배경과 테두리가 없는 ×로 표시한다. 취소 버튼의 테두리와 실행 버튼의 색, 키보드 초점은 유지한다. 시스템이 그리는 창과 시트는 해당 기기의 규칙을 따른다.
- OS 대화상자, 안전 영역, 키보드·터치, 접근성 설정과 실제 미지원 기능만 차이를 설명할 수 있다. 플랫폼 어댑터에서 차이를 처리한다. 이슈와 PR에 근거, 대체 경로 또는 숨김·잠금, 검증 결과와 소유자 결정을 연결한다. 일정 지연은 미지원 사유가 아니다.

#### 공용 부품을 추가하거나 교체할 때

1. 이슈에 실제 사용 화면과 필요한 상태를 적는다. 가장 가까운 기존 부품을 조합하거나 확장해도 해결할 수 없는 점을 밝힌다. 새 부품은 §5의 공용화 기준에 맞춰 등록한다.
2. 기존 옵션이나 기본 동작을 바꾸면 이전 호출과 대체 방법을 나란히 적는다. 호출자별로 유지할 동작과 의도한 차이를 구분한다. 접근성 이름·역할·상태와 입력 결과도 확인한다.
3. 여러 PR에 걸쳐 옮기면 상위 이슈에 남은 호출자와 담당 PR을 연결한다. 지원 중인 호출자를 모두 옮기고 검색 결과와 회귀 증거를 확인한 뒤 이전 경로를 없앤다.

#### 증거와 실행 비용

| 증거 종류 | 확인 범위와 제출물 |
|---|---|
| 시안 검사 | [Nara 검사](../design/nara/README.md#검사)의 묶음과 결과. 시안의 기기 모양은 네이티브 앱 실행 증거가 아니다. |
| 컴파일·정적 검사 | 빌드 대상과 결과, §3.3·§3.4 및 §2의 해당 생성기 출력. 코드 연결과 값만 확인한다. |
| 단위·격리 시험 | 시험명, 가짜로 바꾼 경계와 결과. 멱등성·권한·예약 복구·상태 전이·데이터 보존을 지킨다. 반복 UI 시험의 추가·삭제는 ADR-0001 기준으로 판단한다. |
| 실제 화면·조작 | 실제 빌드와 렌더러, 기기·창 크기·테마, 전후 캡처와 [실측](0001-coding-and-design-principles.md#ui-레이아웃-실측-검증-원칙-measured-layout-verification)을 남긴다. 동작은 입력 순서·기대·관측 결과와 실서버 여정 출력을 연결한다. 시간·움직임이 중요하면 짧은 영상도 붙인다. |
| 설치본 확인 | 설치한 빌드 식별자, OS, 실기기·에뮬레이터·시뮬레이터 구분, 실행 경로와 결과를 따로 적는다. 배포·업데이트·OS 통합 경로의 검증 여부를 명시한다. |

- 작은 시각 수정도 변경을 반영해 다시 빌드하고 같은 조건에서 전후를 잰다. 두 테마와 가장 좁은 폭, [회귀 시나리오 §5](../qa/regression-scenarios.md)의 해당 행을 확인한다. 영향에 따라 데스크톱 경계 폭, 휴대폰 세로·가로, 키보드·한글 조합·터치, 로딩·빈 화면·오류·오프라인·권한 거부·승인·복구를 확인한다.
- 동작은 실제 조작 후 계약에 따른 요청, 상태 변화, 서버 효과와 실패 시 보존 여부까지 확인한다. 화면 캡처만으로 성공을 판정하지 않는다. 사용자에게 보이는 변경은 REVIEW.md §8–9의 실서버 증거 요건을 그대로 따른다.
- 격리한 예제 데이터와 가짜 외부 프로바이더를 우선한다. 자체 서버와 클라이언트를 모의한 결과로 수락하지 않는다. 소유자의 명시적 승인 없이 구독 모델·유료 API·클라우드 러너를 호출하지 않는다. 실측 예외는 구현 지침 §3 제10항을 따른다. 자동 시험과 CI에서는 유료 모델을 호출하지 않는다.
- 최종 리뷰에서 시안 승인 SHA와 PR HEAD, 항목별 `evidence_sha`를 구분한다. 재사용은 REVIEW.md §9 조건 안에서만 허용한다. 수정 뒤 연관 경로 회귀는 항상 다시 실행한다. 무관한 화면을 다시 찍지 않는다. 미실행·실패·해당 없음은 사유와 함께 분리한다.

#### 변경 경로별 회귀 확인

변경한 경로와 공용 부품의 호출자에 해당하는 행만 확인한다. 결과는 PR의 기존 증거 칸에 연결한다.

| 변경 경로 | 실제 빌드에서 확인할 사항 |
|---|---|
| 목록·필터 | 격리한 `af-desk-server`에 해당 종류의 데이터를 준비한다. 예를 들어 확인 탭에는 열린 승인과 PR 검토, 이미 처리한 항목을 함께 둔다. 권한·상태·페이지 범위를 반영해 서버 응답과 화면의 종류별 ID·개수를 대조한다. 필터 전환과 처리 후에도 대조한다. |
| 첫 배치·내용 크기 | 첫 표시와 크기 변경 뒤 실제 영역을 잰다. 분할 창은 좁은 폭과 낮은 높이를 따로 확인한다. 글자 크기 설정이 영향을 주면 확대해서도 확인한다. 빈 화면과 긴 제목에서 잘림·의도하지 않은 말줄임·줄바꿈을 확인한다. 승인본과 비교해 중복 검색창이나 카드가 아래 동작을 가리지 않는지 확인한다. |
| 화면 이동·입력 | [화면 깊이와 바텀시트 기준](../design/nara/PARTS.md#화면-깊이와-바텀시트-기준-단일-규칙)에 따라 루트·상세·시트를 오가며 머리줄 중복과 하단 탭 노출을 확인한다. 두 테마에서 선택 표시를 구별할 수 있어야 한다. 휴대폰은 키보드를 연 채 한글을 입력하고 입력창 가림과 탭 위치를 캡처한다. |
| Web 모달 | 라디오 그룹의 선택 전후를 포함해 `Tab`과 `Shift+Tab`으로 양방향을 순회한다. 배경으로 초점이 새지 않아야 한다. `Escape`로 한 단계씩 닫고 연 버튼에 초점이 돌아오는지 확인한다. |
| 접근성 정보 | 모양이 같아도 이름·역할·상태·연결 대상이 바뀌면 실제 접근성 트리에서 확인한다. 안내가 바뀌면 첫 전환과 반복 조작 때 누락·중복을 확인한다. 화면 읽기 도구로 직접 들은 결과와 트리 검사 결과를 구분한다. |
| 모델 옵션 | [ADR-0013 §2.8](0013-provider-adapter-interface-and-registry.md)에 따라 서버의 지원 정보와 모델 메타데이터로 옵션을 정한다. 추론 강도 등 계약이 허용한 옵션만 표시·전송한다. 지원할 때의 실제 요청과 미지원·정보 누락 때의 차단을 확인한다. |
| 첫 표시 지연 | 동기 파일 탐색이나 CLI 실행이 화면을 막는지 잰다. 캐시가 있으면 적중·미적중 때의 첫 표시 시간과 갱신 결과를 구분한다. [모델 탐색](0009-live-model-discovery-role-prompts-and-schedule-calendar.md)처럼 계약이 허용할 때만 유효한 값을 먼저 보여 주고 뒤에서 갱신한다. 다른 계정·프로젝트의 값이나 이전 권한을 재사용하지 않는다. |

---

## 4. 설계 근거와 제품 경계

- 사용자가 겪은 문제, 재현한 조건, 검토한 대안, 선택 이유와 확인할 결과를 남긴다. 구현 기준은 §3.5에서 정한 승인본이다.
- 외부 비교 조사는 저장소 밖에 보관한다. 정책·시안·기여 문서·코드·식별자·주석·시험·UI 문구·생성물에 비교 대상의 이름, 저장소 주소나 모방 지시를 넣지 않는다. 필수 저작권·라이선스 고지와 기존 호환 식별자는 보존한다.
- `af-adr-lint`의 `ADR-0008-NO-EXTERNAL-REF-NAMES`가 기존 코드·HTML 검사에 더해 이 문서, Nara Markdown, `REVIEW.md`, PR 양식에 추가된 줄에서 등록된 이름을 검사한다. 목록 밖 이름과 간접 표현은 리뷰어가 확인한다.
- 데스크톱은 Rust와 GPUI를 쓴다. 코딩 실행 상태는 `af` 동사로만 바꾸고 완료는 원장의 `run.done`으로만 판정한다.

---

## 5. 결과 및 검토 기준 (Consequences)

- **검토 기준:** 코드 리뷰와 PR 점검 시 ① 4플랫폼 여백 변경이 `design/tokens/spacing.json`과 `af-desk-tools gen-spacing-tokens --check`를 통과하고 생성물 수동 편집이 없는지, ② 새 교차 화면 UI가 플랫폼별 SSOT(`design-system.ts` / `components/ui/*` / `index.css`, GPUI `theme.rs` / `ui_components.rs` / `icons.rs` / `bot_avatars.rs`, Android `AgentFlowTheme.kt`, iOS `Theme.swift`)에 배치·연결되었는지, ③ 각 화면이 복붙 및 raw hex 색상 하드코딩(0건) 없이 기존 토큰과 드롭인 컴포넌트로 마운트하는지, ④ 다크/라이트 테마 양쪽 검증, `|Δ| <= 1.5px` 시각·레이아웃 실측 검증, `no-comments` 규칙을 통과했는지, ⑤ `af-adr-lint`의 `gpui-direct-design-value`·`web-direct-spacing-value`·`android-direct-spacing-value`·`ios-direct-spacing-value` 위반이 0건인지 확인한다. ①과 ⑤는 리뷰어의 눈이 아니라 `af-desk-tools`와 `af-adr-lint`의 출력으로 판정한다.
- **예외 제한:** 특정 화면 한 곳에서만 쓰이는 일회성 배치는 해당 화면 내부에 둘 수 있으나, 2곳 이상에서 쓰이거나 본 ADR §3에 열거된 교차 화면 패턴에 해당하면 즉시 SSOT 모듈로 승격한다.
