# 4-Platform Semantic Token Mapping & Implementation Reference

`SKILL.md`의 2~6장을 실제 코드와 DTCG JSON, 자립형 4플랫폼 프리뷰 HTML로 옮길 때 이 문서를 참조합니다. 아래 기준값은 저장소의 4개 플랫폼 테마 정본(`theme.rs`, `index.css`, `AgentFlowTheme.kt`, `Theme.swift`)과 일치하도록 정리되어 있습니다.

## 1. W3C DTCG `design-tokens.json` 기준 구조

W3C Design Tokens Community Group(DTCG) 명세에 따라 모든 리프 토큰은 `$type`, `$value`, `$description`을 가집니다. Dark와 Light 모드는 같은 시맨틱 경로를 유지해 플랫폼 코드 생성기와 대비 검증 스크립트가 기계적으로 대조할 수 있게 합니다.

```json
{
  "$schema": "https://tr.designtokens.org/format/",
  "meta": {
    "name": "multi-platform-semantic-tokens",
    "version": "1.0.0",
    "wcagTarget": "2.2-AA"
  },
  "color": {
    "dark": {
      "surface": {
        "bg": { "$type": "color", "$value": "#07090f", "$description": "Primary canvas background" },
        "sunk": { "$type": "color", "$value": "#040509", "$description": "Recessed sidebar or well surface" },
        "s1": { "$type": "color", "$value": "#0e1117", "$description": "Default card surface" },
        "s2": { "$type": "color", "$value": "#151920", "$description": "Elevated secondary surface" },
        "s3": { "$type": "color", "$value": "#1e2129", "$description": "Popover and top floating surface" }
      },
      "onSurface": {
        "fg": { "$type": "color", "$value": "#f1f2f5", "$description": "Primary text" },
        "fg2": { "$type": "color", "$value": "#babec5", "$description": "Secondary body text" },
        "fg3": { "$type": "color", "$value": "#8d919a", "$description": "Tertiary caption text" },
        "fg4": { "$type": "color", "$value": "#656971", "$description": "Disabled text" }
      },
      "border": {
        "line": { "$type": "color", "$value": "rgba(255, 255, 255, 0.06)", "$description": "Subtle hairline border" },
        "line2": { "$type": "color", "$value": "rgba(255, 255, 255, 0.11)", "$description": "Strong control border" },
        "ring": { "$type": "color", "$value": "#d8deec", "$description": "Keyboard focus-visible ring" }
      },
      "accent": {
        "ember": { "$type": "color", "$value": "#ffaa3d", "$description": "Brand highlight accent" },
        "emberInk": { "$type": "color", "$value": "#261102", "$description": "Foreground on brand accent" },
        "action": { "$type": "color", "$value": "#f1f2f5", "$description": "Primary achromatic action fill" },
        "actionInk": { "$type": "color", "$value": "#07090f", "$description": "Foreground on primary action" }
      },
      "status": {
        "running": { "$type": "color", "$value": "#3cb2f9", "$description": "Active / running state" },
        "needs": { "$type": "color", "$value": "#fbad35", "$description": "Needs attention / approval" },
        "done": { "$type": "color", "$value": "#43cc87", "$description": "Completed / healthy" },
        "failed": { "$type": "color", "$value": "#fd595f", "$description": "Error / failed / danger" },
        "idle": { "$type": "color", "$value": "#71747d", "$description": "Neutral / idle" },
        "refusal": { "$type": "color", "$value": "#89a3bf", "$description": "Refused / declined" },
        "sealed": { "$type": "color", "$value": "#8e96ff", "$description": "Sealed / immutable" },
        "human": { "$type": "color", "$value": "#00c0de", "$description": "Human input required" },
        "merged": { "$type": "color", "$value": "#bd96f6", "$description": "Merged / archived result" }
      }
    },
    "light": {
      "surface": {
        "bg": { "$type": "color", "$value": "#fafbfc", "$description": "Primary canvas background" },
        "sunk": { "$type": "color", "$value": "#f0f1f4", "$description": "Recessed sidebar or well surface" },
        "s1": { "$type": "color", "$value": "#ffffff", "$description": "Default card surface" },
        "s2": { "$type": "color", "$value": "#f6f7f9", "$description": "Elevated secondary surface" },
        "s3": { "$type": "color", "$value": "#ffffff", "$description": "Popover and top floating surface" }
      },
      "onSurface": {
        "fg": { "$type": "color", "$value": "#12151b", "$description": "Primary text" },
        "fg2": { "$type": "color", "$value": "#3d4149", "$description": "Secondary body text" },
        "fg3": { "$type": "color", "$value": "#636870", "$description": "Tertiary caption text" },
        "fg4": { "$type": "color", "$value": "#848890", "$description": "Disabled text" }
      },
      "border": {
        "line": { "$type": "color", "$value": "rgba(19, 22, 29, 0.09)", "$description": "Subtle hairline border" },
        "line2": { "$type": "color", "$value": "rgba(19, 22, 29, 0.17)", "$description": "Strong control border" },
        "ring": { "$type": "color", "$value": "#262e3d", "$description": "Keyboard focus-visible ring" }
      },
      "accent": {
        "ember": { "$type": "color", "$value": "#da7000", "$description": "Brand highlight accent" },
        "emberInk": { "$type": "color", "$value": "#fffbf3", "$description": "Foreground on brand accent" },
        "action": { "$type": "color", "$value": "#12151b", "$description": "Primary achromatic action fill" },
        "actionInk": { "$type": "color", "$value": "#fafbfc", "$description": "Foreground on primary action" }
      },
      "status": {
        "running": { "$type": "color", "$value": "#006dbd", "$description": "Active / running state" },
        "needs": { "$type": "color", "$value": "#b26200", "$description": "Needs attention / approval" },
        "done": { "$type": "color", "$value": "#007f43", "$description": "Completed / healthy" },
        "failed": { "$type": "color", "$value": "#d01d21", "$description": "Error / failed / danger" },
        "idle": { "$type": "color", "$value": "#70757d", "$description": "Neutral / idle" },
        "refusal": { "$type": "color", "$value": "#4d667f", "$description": "Refused / declined" },
        "sealed": { "$type": "color", "$value": "#4d47cd", "$description": "Sealed / immutable" },
        "human": { "$type": "color", "$value": "#00779a", "$description": "Human input required" },
        "merged": { "$type": "color", "$value": "#7444b4", "$description": "Merged / archived result" }
      }
    }
  },
  "spacing": {
    "s1u": { "$type": "dimension", "$value": "4px" },
    "s2u": { "$type": "dimension", "$value": "8px" },
    "s3u": { "$type": "dimension", "$value": "12px" },
    "s4u": { "$type": "dimension", "$value": "16px" },
    "s5u": { "$type": "dimension", "$value": "20px" },
    "s6u": { "$type": "dimension", "$value": "24px" },
    "s7u": { "$type": "dimension", "$value": "32px" },
    "s8u": { "$type": "dimension", "$value": "48px" },
    "s9u": { "$type": "dimension", "$value": "72px" }
  },
  "radius": {
    "xs": { "$type": "dimension", "$value": "5px" },
    "sm": { "$type": "dimension", "$value": "7px" },
    "md": { "$type": "dimension", "$value": "9px" },
    "lg": { "$type": "dimension", "$value": "12px" },
    "xl": { "$type": "dimension", "$value": "16px" },
    "xxl": { "$type": "dimension", "$value": "22px" },
    "sheetTop": { "$type": "dimension", "$value": "28px" },
    "pill": { "$type": "dimension", "$value": "999px" }
  }
}
```

## 2. 4플랫폼 구현 토큰 매핑표

### 2.1 색상·표면·경계·강조

| DTCG 시맨틱 토큰 | Desktop GPUI (`theme.rs`) | Desktop & Mobile Web (`index.css`) | Android Compose (`AgentFlowTheme.kt` / M3) | iOS SwiftUI (`Theme.swift`) |
|---|---|---|---|---|
| `surface.bg` | `palette.bg` | `--bg` / `--background` | `tokens.bg` / `colorScheme.background` | `palette.bg` |
| `surface.sunk` | `palette.sunk` (`surface_sunk`) | `--sunk` / `--sidebar` | `tokens.sunk` / `surfaceContainerLowest` | `palette.sunk` |
| `surface.s1` | `palette.s1` (`surface_card`) | `--s1` / `--card` | `tokens.s1` / `surface`, `surfaceContainerLow` | `palette.s1` |
| `surface.s2` | `palette.s2` (`surface_elevated`) | `--s2` / `--secondary` | `tokens.s2` / `surfaceVariant`, `surfaceContainer` | `palette.s2` |
| `surface.s3` | `palette.s3` (`surface_popover`) | `--s3` / `--popover` | `tokens.s3` / `surfaceContainerHigh`, `Highest` | `palette.s3` |
| `onSurface.fg` | `palette.fg` (`text_primary`) | `--fg` / `--foreground` | `tokens.fg` / `onBackground`, `onSurface` | `palette.fg` |
| `onSurface.fg2` | `palette.fg2` (`text_secondary`) | `--fg2` | `tokens.fg2` / `onSurfaceVariant` | `palette.fg2` |
| `onSurface.fg3` | `palette.fg3` (`text_tertiary`) | `--fg3` / `--muted-foreground` | `tokens.fg3` | `palette.fg3` |
| `onSurface.fg4` | `palette.fg4` (`text_disabled`) | `--fg4` | `tokens.fg4` | `palette.fg4` |
| `border.line` | `palette.line` (`border_subtle`) | `--line` / `--border` | `tokens.line` / `outlineVariant` | `palette.line` |
| `border.line2` | `palette.line2` (`border_strong`) | `--line-2` / `--input` | `tokens.line2` / `outline` | `palette.line2` |
| `border.ring` | `palette.ring` | `--ring` | `tokens.ring` | `palette.ring` |
| `accent.ember` | `palette.ember` | `--ember` | `tokens.ember` | `palette.ember` |
| `accent.emberInk` | `palette.ember_ink` | `--ember-ink` | `tokens.emberInk` | `palette.emberInk` |
| `accent.action` | `palette.action_bg` | `--action` / `--primary` | `tokens.action` / `colorScheme.primary` | `palette.action` |
| `accent.actionInk` | `palette.action_fg` | `--action-ink` / `--primary-foreground` | `tokens.actionInk` / `colorScheme.onPrimary` | `palette.actionInk` |
| `status.*` | `palette.tone_hex(StatusTone::*)` | `--running`..`--merged` | `tokens.toneColor(StatusTone.*)` | `palette.color(for:)` |

### 2.2 간격·모서리·타이포그래피·모션

| 토큰 그룹 | 기준 값 | Desktop GPUI (`theme.rs`) | Web CSS (`index.css`) | Android Compose (`AgentFlowTheme.kt`) | iOS SwiftUI (`Theme.swift`) |
|---|---|---|---|---|---|
| 간격 격자 | `4`~`72` | `space::S1U`..`S9U` (`f32` px) | `--s1u`..`--s9u` (`px`) | `AgentFlowSpacing.s1u`..`s9u` (`dp`) | `AgentFlowSpace.u1`..`u9` (`CGFloat` pt) |
| 모서리 반경 | `5,7,9,12,16,22,(28),999` | `radius::XS`..`PILL` | `--r-xs`..`--r-pill` | `AgentFlowRadius.xs`..`sheetTop`/`pill` (`dp`) | `AgentFlowRadius.xs`..`pill` (`.continuous`) |
| Display / H2 | `27/34`, `19/26` | `type_scale::DISPLAY`, `H2` | `--t-display`, `--t-h2` | `displaySmall(27.sp)`, `headlineSmall(19.sp)` | `AgentFlowFont.display`, `.h2` |
| Title / Body | `15.5/22`, `14/22` | `type_scale::TITLE`, `BODY` | `--t-title`, `--t-body` | `titleMedium(15.5.sp)`, `bodyMedium(14.sp)` | `AgentFlowFont.title`, `.body` |
| UI / Meta / Mono | `12.5/18`, `11/15`, `10/13` | `type_scale::UI`, `XS2`, `XS3`, `FONT_MONO` | `--t-ui`, `--t-2xs`, `--t-3xs`, `--font-mono` | `labelLarge`, `labelMedium`, `labelSmall`(Mono) | `AgentFlowFont.ui`, `.xxs`, `.xxxs`, `.mono` |
| 모션 시간 | `120, 180, 260, 420ms` | `motion::DUR_1`..`DUR_4` | `--dur-1`..`--dur-4` | `AgentFlowDuration.dur1Ms`..`dur4Ms` | `AgentFlowDuration.d1`..`d4` |

## 3. 4플랫폼 네이티브 관용구 매트릭스

| 설계 축 | Desktop (`1280×800`) | Mobile Web (`390×844`) | Android (`412×915`) | iOS (`393×852`) |
|---|---|---|---|---|
| 1차 탐색 | 좌측 고정 사이드바(`240px`) + 토글 단축키 | 상단 컴팩트 헤더 + 하단 탭/스티키 바 | `TopAppBar` + 하단 `NavigationBar`(3~5항목) | `NavigationStack`(Large Title) + 하단 반투명 `TabView` |
| 정보 밀도 | 2~3열 분할, 인스펙터 패널, 다열 표 | 단일 열 스택, 핵심 KPI 2열 카드 한도 | 단일 열 카드 리스트, 톤 컨테이너 구분 | Inset Grouped 리스트, 명확한 섹션 헤더·구분선 |
| 주 행동 배치 | 헤더 우측 / 인스펙터 하단 버튼 | 하단 스티키 액션 바(`safe-area-inset-bottom`) | 우측 하단 `FAB` 또는 하단 톤 버튼 | 상단 툴바 액션 또는 하단 고정 풀폭 버튼(`minHeight: 44`) |
| 보조 작업·상세 | 우측 분할 패널 또는 중앙 모달 | 하단 드로어 또는 풀스크린 오버레이 | `ModalBottomSheet`(`sheetTop: 28dp`) | `.sheet` + `.presentationDetents([.medium, .large])` |
| 최소 터치/클릭 | `32px`~`36px` 클릭 영역 + hover/focus | **`44px × 44px`** 이상 | **`48dp × 48dp`** 이상 | **`44pt × 44pt`** 이상 |
| 인셋·안전 영역 | macOS 신호등 `76px` 좌측 여백 | CSS `env()` + `safe-area-inset-*` | Edge-to-Edge(`statusBars` + `navigationBars`) | Dynamic Island / Home Indicator + `scrollBottomClearance(44pt)` |
| 아이콘·글꼴 | 내장 SVG, 시스템 Sans + Mono | SVG, `-apple-system`/`Pretendard` + Mono | Material Symbols / 내장 벡터, Roboto/시스템 Sans | SF Symbols 스타일, SF Pro / Dynamic Type |

## 4. WCAG 2.2 AA 대비 검증 규칙

상대 휘도 $L = 0.2126 R + 0.7152 G + 0.0722 B$ (선형화된 sRGB 채널), 대비비 $CR = (L_{max} + 0.05) / (L_{min} + 0.05)$로 계산합니다.

- **필수 통과 조합 (Dark & Light 양쪽)**:
  - `onSurface.fg` on `surface.bg`, `surface.s1`, `surface.s2`, `surface.s3` → **`>= 4.5:1`**
  - `onSurface.fg2` on `surface.bg`, `surface.s1`, `surface.s2` → **`>= 4.5:1`**
  - `onSurface.fg3` on `surface.bg`, `surface.s1` → **`>= 4.5:1`** (보조 메타가 12px~14px 일반 텍스트인 경우; 18.67px bold 이상 대형 표시만 예외적으로 `>= 3.0:1`)
  - `accent.actionInk` on `accent.action` → **`>= 4.5:1`**
  - `accent.emberInk` on `accent.ember` → **`>= 4.5:1`** (Light `#da7000` 위 `#fffbf3`처럼 `3.23:1` 구간인 경우 대형 텍스트·아이콘 전용으로 제한하거나 어두운 잉크 `#12151b`(`5.66:1`)로 교체해 `>= 4.5:1` 확보)
  - `border.ring` on `surface.bg` / `surface.s1` → **`>= 3.0:1`**
- **상태 배지 텍스트 안전 규칙**:
  - 틴트 배경(예: 상태색 15% + `s1` 합성) 위 텍스트는 합성 배경색 기준으로 대비를 계산합니다.
  - Dark 테마의 `idle`과 Light 테마의 `running`·`needs`·`done`·`failed`·`idle`·`human` 배지 텍스트가 틴트 배경 대비 `4.5:1` 미만이면 `onSurface.fg2`를 적용해 가독성을 확보합니다.

## 5. 자립형 4플랫폼 프리뷰 HTML 체크리스트

1. 외부 `<link>`, `<script src>`, `@import url(...)` 없이 단일 HTML 파일로 완결합니다.
2. 상단 툴바에 다음 3가지 제어기를 배치합니다.
   - **보기 모드**: `4플랫폼 동시 비교` / `Desktop (1280×800)` / `Mobile Web (390×844)` / `Android (412×915)` / `iOS (393×852)`
   - **테마 토글**: `Dark` / `Light` (`data-theme` 속성 전환, `:root` CSS 변수만 사용)
   - **상태 토글**: `정상` / `빈 상태` / `오류` / `긴 문구`
3. 각 프레임은 실제 기준 폭(`1280px`, `390px`, `412px`, `393px`)을 `iframe srcdoc` 또는 독립 컨테이너로 렌더링해 뷰포트별 오버플로·줄바꿈·터치 타깃 크기를 실측할 수 있게 구성합니다.
4. 하단 또는 별도 탭에 토큰 스와치(Dark/Light 대비비 수치 포함), 타이포그래피 시편, 4px 간격 눈금자를 제공합니다.
