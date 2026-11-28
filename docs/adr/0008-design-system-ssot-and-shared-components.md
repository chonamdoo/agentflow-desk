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
| **GPUI 토큰** | `experiments/desk-gpui/crates/desk-gpui/src/theme.rs` | `ThemePalette`(라이트/다크 표면·전경·선·상태 색·`lift_1`/`lift_2`/`lift_3`), `radius`, `spacing`(채팅/컴포저 간격 상수), 단축키 힌트 상수 |
| **GPUI 공용 컴포넌트** | `experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs` | `BotMentionCandidate`, UTF-8 안전 `@` 멘션 추출·필터·적용, `render_bot_mention_popup`, `BotCallDisplayKind`, `parse_bot_call_events`, `render_bot_call_row`, `render_user_message_with_mentions` 등 교차 화면 드롭인 컴포넌트 |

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

---

## 4. 외부 레퍼런스 참고 및 코드단 흔적 금지 원칙

- **설계 문서 수준 참고 허용:** `docs/adr/*` 등 아키텍처·설계 문서에서는 UX 구조나 상호작용 영감을 얻기 위해 외부 제품·코드베이스(CodeDen, Orca, OpenDesign 등)를 비교·참고 대상으로 명시하고 기록할 수 있다. 단, 모든 최종 화면 설계와 구현 코드는 AgentFlow 자체 구조에 맞춰 직접 작성한다.
- **코드·UI·산출물 흔적 절대 금지:** 실제 소스 코드(`.rs`, `.ts`, `.tsx`, `.css` 등), 식별자, 주석, UI 표시 문자열·툴팁·접근성 라벨, 테스트 문자열 및 디자인 동기화용 HTML 산출물에는 외부 레퍼런스 제품명·참고 출처 텍스트(`orca`, `opendesign`, `codeden` 등 — 기존 빌드 설정에 남은 사전 패키지 스코프 제외)를 절대 남기지 않는다. 리뷰·검증 단계에서 diff 전체를 검색해 0건임을 확인한다.

---

## 5. 결과 및 검토 기준 (Consequences)

- **검토 기준:** 코드 리뷰와 PR 점검 시 ① 새 교차 화면 UI가 Web(`design-system.ts` / `components/ui/*` / `index.css`) 또는 GPUI(`theme.rs` / `ui_components.rs`) SSOT에 배치되었는지, ② 각 화면이 복붙·색상 하드코딩 없이 드롭인으로 마운트하는지, ③ `|Δ| <= 1.5px` 실측과 `no-comments` 규칙을 통과했는지 확인한다.
- **예외 제한:** 특정 화면 한 곳에서만 쓰이는 일회성 배치는 해당 화면 내부에 둘 수 있으나, 2곳 이상에서 쓰이거나 본 ADR §3에 열거된 교차 화면 패턴에 해당하면 즉시 SSOT 모듈로 승격한다.
