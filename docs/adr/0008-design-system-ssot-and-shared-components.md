---
status: accepted
date: 2026-11-28
scope: agentflow-desk (web, desk-gpui)
---

# ADR-0008: 디자인 시스템 단일 진실 공급원(SSOT) 및 교차 화면 공용 컴포넌트 원칙

`agentflow-desk`의 웹 UI(`app/apps/web`)와 네이티브 GPUI 데스크톱 UI(`experiments/desk-gpui`)에서 여러 화면과 패널을 가로지르는 UI 패턴(멘션 팝업, 봇 호출 카드, 모델 피커 팝오버, 상태 필, 채팅·컴포저 간격 토큰, 대화상자)이 복붙·색상 하드코딩·임의 여백으로 갈라지는 것을 막기 위해 디자인 시스템 단일 진실 공급원(SSOT)과 공용 드롭인 컴포넌트 원칙을 본 ADR로 고정한다. 기존 절대 규칙(`AGENTS.md`), 코드 품질·`no-comments`·UI 레이아웃 실측 검증 원칙(`docs/adr/0001-coding-and-design-principles.md`), UI 문구·명칭 기준(`docs/adr/0003-ui-copy-and-naming.md`), 단일 제품 IA·비가시 코어 경계(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`)와 함께 적용한다.

**결정 한 줄:** **Web은 `app/apps/web/src/components/ui/design-system.ts`·`app/apps/web/src/components/ui/*`·CSS 토큰 변수를, GPUI는 `experiments/desk-gpui/crates/desk-gpui/src/theme.rs`·`experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs`를 유일한 디자인 시스템 SSOT로 고정하고, 모든 교차 화면 UI 패턴은 이 SSOT 모듈 안의 재사용 가능한 드롭인 컴포넌트로 작성해 마운트만 한다.**

---

## 1. 맥락 (Context)

- 홈·프로젝트 대화(`thread_pane.rs`, `thread-view.tsx`)와 봇 대화(`bots_pane.rs`, `bot-workspace.tsx`), 사이드바(`task_pane.rs`, `sidebar.tsx`), 설정·모달(`main.rs`, `af_workflow_modal.rs`, `af_start_modal.rs`, `af-workflow-dialog.tsx`, `af-start-dialog.tsx`)은 동일한 상호작용 패턴을 공유한다.
- 특정 화면 구현 파일 안에 팝업 마크업, 상태 배지 스타일, hex 색상 상수, 임의 여백 수치를 직접 복제하면 화면마다 패딩·명도·경계선·오버레이 레이어가 어긋나고 수정 시 누락이 반복된다.
- 따라서 토큰 정의와 재사용 컴포넌트의 정본 위치를 코드 구조 수준에서 고정하고, `ADR-0001`의 레이아웃 실측 검증과 `no-comments` 규칙을 함께 집행한다.

---

## 2. 디자인 시스템 단일 진실 공급원 (SSOT)

| 계층 | SSOT 정본 모듈 | 역할 및 제공 대상 |
|---|---|---|
| **Web 토큰** | `app/apps/web/src/index.css` | `--bg`, `--sunk`, `--s1`..`--s3`, `--fg`..`--fg4`, `--line`, `--line-2`, `--hl`, `--hl-2`, `--lift-1`..`--lift-3`, `--r-xs`..`--r-2xl`/`--r-pill`, `--action`, `--action-ink`, `--ember`, 상태 토큰(`--running`, `--needs`, `--done`, `--failed`, `--idle`, `--refusal`, `--sealed`, `--human`, `--merged`) |
| **Web 공용 컴포넌트 배럴** | `app/apps/web/src/components/ui/design-system.ts` | `app/apps/web/src/components/ui/*`의 모든 공용 프리미티브와 교차 화면 패턴의 단일 export 진입점 |
| **Web 공용 UI 디렉터리** | `app/apps/web/src/components/ui/*` | `badge.tsx`, `card.tsx`, `approval-card.tsx`, `bot-character.tsx`, `bot-mention-popup.tsx`, `bot-call-card.tsx`, `code.tsx`, `dialog.tsx`, `alert-dialog.tsx`, `popover.tsx`, `select.tsx`, `sheet.tsx`, `fsm.tsx`, `genui.tsx`, `ds-icon.tsx` 등 |
| **GPUI 토큰** | `experiments/desk-gpui/crates/desk-gpui/src/theme.rs` | `ThemePalette`(라이트/다크 표면·전경·선·상태 색·`lift_1`/`lift_2`/`lift_3`), `radius`, `spacing`(채팅/컴포저 간격 상수), `status_pill`, `primary_action_style`, `type_scale`, 단축키 힌트 상수 |
| **GPUI 공용 컴포넌트** | `experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs` | `BotMentionCandidate`, UTF-8 안전 `@` 멘션 추출·필터·적용, `render_bot_mention_popup`, `BotCallDisplayKind`, `parse_bot_call_events`, `render_bot_call_row`, `render_user_message_with_mentions`, `render_block_scroll_viewport`, `render_modal_scrim`, `render_delete_blocker_banner` 등 교차 화면 드롭인 컴포넌트 |
| **GPUI 공용 아이콘·아바타** | `experiments/desk-gpui/crates/desk-gpui/src/icons.rs`, `experiments/desk-gpui/crates/desk-gpui/src/bot_avatars.rs` | `IconName`(`Calendar`, `Refresh`, `Folder`, `Plus` 등 내장 SVG 에셋)과 `icon_svg`, `resolve_bot_avatar`·`render_resolved_bot_avatar` 기반 봇 아바타 렌더링 SSOT |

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
| `experiments/desk-gpui/crates/desk-gpui/src/icons.rs` (`IconName::Calendar`, `assets/icons/calendar.svg`) | 사이드바 `일정` 내비게이션(`task_pane.rs`)과 `SchedulePane` 헤더·빈 상태가 공유하는 정본 캘린더 아이콘. |
| `experiments/desk-gpui/crates/desk-gpui/src/main.rs` (`CenterMode::WorkspaceEmpty`, `render_workspace_empty_body`, `render_shortcut_hint_row`) | 활성 프로젝트 제거 및 마지막 대화 삭제 후 진입하는 중립 빈 워크스페이스 랜딩 서피스. `ThemePalette`(`bg`, `s1`, `s2`, `line`, `line2`, `fg`, `fg2`, `fg3`), `radius`, `MONO_FONT_FAMILY`, `IconName::Folder`/`Plus`를 재사용하고 좁은 창 폭에서 `flex_wrap`으로 줄바꿈한다. |
| `experiments/desk-gpui/crates/desk-gpui/src/diff_pane.rs` (`DiffPane::is_no_workspace_state`) | 활성 워크스페이스가 없을 때 Git 헤더·오류 배너 없이 `palette.sunk`·`panel_border`·`palette.fg3` 토큰만으로 조용한 안내를 표시하는 공용 빈 상태 분기. |
| `experiments/desk-gpui/crates/desk-gpui/src/model_picker.rs` (`render_model_picker_popover` `on_refresh`) | 팝오버 헤더 우측에 `IconName::Refresh`와 `palette.s2`/`s3`/`line`/`fg2` 토큰으로 배치되는 인라인 모델 새로고침 트리거. 프로젝트 대화·봇 대화·새 작업 모달·`af` 워크플로우 모달 전역에서 동일한 수동 재탐색 UX를 제공한다. |

- **상시 규칙 (Standing Rule — 모든 신규 UI 컴포넌트 의무):**
  1. 새로 작성하는 모든 UI 컴포넌트·패널·모달은 예외 없이 기존 디자인 시스템 SSOT(`theme.rs`, `ui_components.rs`, `icons.rs`, `bot_avatars.rs` 및 Web `index.css`·`design-system.ts`)의 토큰과 프리미티브만 재사용해야 하며, 컴포넌트 파일 내부에 raw hex 색상값(`0x...`, `#...`)을 직접 하드코딩하는 것을 절대 금지한다.
  2. 모든 신규·수정 UI 컴포넌트는 완료 보고 전에 **다크(Dark) 및 라이트(Light) 테마 양쪽 전환 검증**과 **`ADR-0001`의 시각·레이아웃 실측 검증**(오버플로·클리핑·좁은 폭 줄바꿈·대칭 패딩 `|top_padding - bottom_padding| <= 1.5px`)을 반드시 통과해야 한다.

---

## 4. 외부 레퍼런스 참고 및 코드단 흔적 금지 원칙

- **사용 방식 비교:** 데스크톱 사용성을 설계할 때는 CodeDen, T3 Code(`t3code`), OpenBot, Orca 네 제품에서 사용자가 같은 일을 어떻게 하는지 기능별로 비교한다. 설계 문서에 각 제품의 소스 리비전과 파일, 확인한 동작, 채택하거나 제외한 이유를 남긴다. 대응 기능을 찾지 못했거나 소스가 비공개라면 `미확인`으로 기록하고, 기능이 없다고 단정하지 않는다. OpenDesign 등 다른 참고 자료는 네 제품의 비교를 대체하지 않는다.
- **사용 방식과 실행 경계:** 비교 결과는 AgentFlow의 디자인 토큰과 공용 컴포넌트로 구현한다. 데스크톱은 Rust + GPUI를 사용하고, 코딩 실행 상태는 `af` 동사만 바꾸며 완료는 `run.done`으로만 판정한다. CodeDen 업스트림 동기화 종료(`ADR-0006`)와 OpenBot 라이브러리·포맷 브리지·그래프 설계 도입 기각(`ADR-0007`)은 각 제품의 사용 방식을 참고하는 데 제약을 두지 않는다.
- **코드·UI·산출물 흔적 절대 금지:** 실제 소스 코드(`.rs`, `.ts`, `.tsx`, `.css` 등), 식별자, 주석, UI 표시 문자열·툴팁·접근성 라벨, 테스트 문자열 및 디자인 동기화용 HTML 산출물에는 외부 레퍼런스 제품명·참고 출처 텍스트(`orca`, `opendesign`, `codeden` 등 — 기존 빌드 설정에 남은 사전 패키지 스코프 제외)를 절대 남기지 않는다. 리뷰·검증 단계에서 diff 전체를 검색해 0건임을 확인한다.

---

## 5. 결과 및 검토 기준 (Consequences)

- **검토 기준:** 코드 리뷰와 PR 점검 시 ① 새 교차 화면 UI가 Web(`design-system.ts` / `components/ui/*` / `index.css`) 또는 GPUI(`theme.rs` / `ui_components.rs` / `icons.rs` / `bot_avatars.rs`) SSOT에 배치·연결되었는지, ② 각 화면이 복붙 및 raw hex 색상 하드코딩(0건) 없이 기존 토큰과 드롭인 컴포넌트로 마운트하는지, ③ 다크/라이트 테마 양쪽 검증, `|Δ| <= 1.5px` 시각·레이아웃 실측 검증, `no-comments` 규칙을 통과했는지 확인한다.
- **예외 제한:** 특정 화면 한 곳에서만 쓰이는 일회성 배치는 해당 화면 내부에 둘 수 있으나, 2곳 이상에서 쓰이거나 본 ADR §3에 열거된 교차 화면 패턴에 해당하면 즉시 SSOT 모듈로 승격한다.
