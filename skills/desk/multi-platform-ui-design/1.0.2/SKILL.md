---
name: multi-platform-ui-design
description: "Design 4-platform UI (Desktop, Mobile Web, Android M3, iOS HIG) using shared W3C DTCG semantic tokens, Dark/Light WCAG 2.2 AA parity, and self-contained HTML previews. Not for non-UI backend or database tasks."
license: MIT
metadata:
  version: "1.0.2"
  author: "agentflow-desk"
---

# Multi-Platform UI Design (`multi-platform-ui-design`)

Desktop(`1280×800`), Mobile Web(`390×844`), Android(`412×915`), iOS(`393×852`) 4개 플랫폼의 화면과 디자인 시스템을 하나의 시맨틱 토큰(W3C DTCG)으로 설계하고, 각 플랫폼 고유의 네이티브 관용구와 자립형 미리보기 산출물로 구현하기 위한 읽기 전용 번들 스킬입니다.

## 적용 범위와 우선순위

- **적용 대상**: 다중 플랫폼 UI·UX 설계, 디자인 토큰(W3C DTCG) 정의, 화면 시안·목업, Desktop(GPUI/Web)·Mobile Web·Android(Jetpack Compose Material 3)·iOS(SwiftUI Apple HIG) 컴포넌트 명세와 미리보기 HTML 제작.
- **비적용 대상**: 일반 백엔드 API, 데이터베이스 마이그레이션, 인프라·배포 스크립트 등 비-UI 작업(명시적으로 핀 지정된 경우 제외).
- **SSOT 우선**: 대상 저장소에 이미 디자인 시스템 토큰 원천(CSS 변수, GPUI `theme.rs`, Compose `ColorScheme`, SwiftUI `Theme`)이 있으면 새 임의 색상을 만들지 않고 기존 정본 토큰을 최우선으로 따릅니다.

## 1. 원시 1차 자료와 8차원 디자인 브리프

픽셀이나 마크업을 배치하기 전에 아래 원시 자료와 8개 결정 축을 먼저 확정합니다.

1. **원시 자료 확인**: 추상적 형용사("깔끔하게", "모던하게") 대신 대상 저장소의 기존 토큰 파일, 실제 화면 구조, 사용자 행동 흐름, 오류·빈 상태·긴 한국어/영문 문구 제약에서 출발합니다.
2. **8차원 브리프 해소**: 사용자가 지정하지 않은 축은 적용한 기본값과 이유를 결과 보고 끝에 명시합니다.
   - **(1) 팔레트와 강조 역할**: 배경·표면 계층(`bg`, `sunk`, `s1`~`s3`), 전경 위계(`fg`~`fg4`), 강조색(뷰포트당 3곳 이하).
   - **(2) 타이포그래피 위계**: `hero`, `display`, `h2`, `title`, `body`, `ui`, `xs2`, `xs3`, `mono` 크기·행간·굵기.
   - **(3) 간격과 밀도**: 4px 기본 격자(`4`, `8`, `12`, `16`, `20`, `24`, `32`, `48`, `72`), 플랫폼별 정보 밀도.
   - **(4) 레이아웃과 뷰포트**: 4개 기준 뷰포트별 뼈대와 브레이크포인트.
   - **(5) 모션**: `transform`·`opacity` 중심의 목적 있는 상태 전환(`120ms`~`420ms`), `prefers-reduced-motion` 존중.
   - **(6) 단일 무드**: 절제형(operational), 편집형(editorial), 고대비형 등 한 방향만 선택해 혼합을 막습니다.
   - **(7) 컴포넌트 전체 상태**: `default`, `hover`, `focus-visible`, `active`, `disabled`와 화면 수준 4상태(`정상`, `빈 상태`, `오류`, `긴 문구`).
   - **(8) 접근성과 금지 요소**: WCAG 2.2 AA 대비, 키보드 탐색, 터치 타깃 최소 크기, 제외 항목 명시.

## 2. 공통 시맨틱 토큰(W3C DTCG JSON)과 Dark·Light 동등 완성도

모든 플랫폼 색·간격·모서리·타이포그래피는 W3C Design Tokens Community Group(DTCG) 형식(`$type`, `$value`, `$description`)의 단일 시맨틱 토큰 파일(`design-tokens.json`)에서 파생합니다.

- **필수 토큰 그룹**:
  - `surface`: `bg`, `sunk`, `s1`(기본 표면), `lift`(카드), `s2`(보조/상승), `s3`(팝오버/최상위)
  - `onSurface`: `fg`(본문/제목), `fg2`(보조 본문), `fg3`(메타·캡션), `fg4`(비활성)
  - `border`: `line`(미세 경계), `line2`(강조 경계), `ring`(포커스 링)
  - `accent`: `ember`(브랜드 강조), `emberInk`, `action`(주 행동 버튼 배경), `actionInk`(주 행동 전경)
  - `status`: `running`, `needs`, `done`, `failed`, `idle`, `refusal`, `sealed`, `human`, `merged`
  - `radius`: `xs`, `sm`, `md`, `lg`, `xl`, `xxl`, `sheetTop`, `pill`
  - `spacing`: `s1u(4)` ~ `s9u(72)`
  - `typography`: `hero`, `display`, `h2`, `title`, `body`, `ui`, `xs2`, `xs3`, `mono`(각각 크기/행간)
- **값의 출처**: 색·모서리·글자 크기 값은 대상 저장소의 토큰 파일에서 읽습니다. 토큰 파일이 없을 때만 새로 정하고, 정한 값을 결과에 표시합니다. 데스크톱과 모바일의 글자 크기는 다를 수 있습니다.
- **Dark & Light 동등 완성도(Parity)**: Dark와 Light 양쪽 모두 독립된 표면 단계, 경계선 불투명도, 그림자, 상태 색을 설계합니다. 단순 색상 반전은 금지합니다.
- **WCAG 2.2 AA 대비 필수 기준**:
  - 일반 텍스트(`< 18pt` 또는 `< 14pt bold`): 배경 대비 **`>= 4.5:1`**
  - 대형 텍스트(`>= 18pt` / `24px` 또는 `>= 14pt` / `18.67px bold`) 및 UI 컨트롤·아이콘·경계선: **`>= 3.0:1`**
  - Light 테마의 틴트 배지(15% 상태색 + `s1`) 위 텍스트가 `4.5:1` 미만이면 상태 원색 대신 `onSurface.fg2`를 사용합니다.

플랫폼별 정확한 토큰 매핑표, DTCG JSON 스키마 예시, 대비 계산 규칙은 구현 또는 토큰 변환 시 [references/platform-token-mapping.md](references/platform-token-mapping.md)를 읽고 적용합니다.

## 3. 4개 플랫폼 네이티브 관용구 분기 규칙

데스크톱 레이아웃을 그대로 축소해 모바일에 복붙하지 않습니다. 같은 데이터와 시맨틱 토큰을 공유하되, 정보 구조와 조작 패턴은 플랫폼 관용구에 맞춰 분기합니다.

1. **Desktop (`1280×800`)**
   - 고정 좌측 사이드바 + 본문/우측 인스펙터 분할 창 구조를 사용합니다.
   - 키보드 단축키 힌트(`⌘K`/`Ctrl+K`, `⌘\\`/`Ctrl+\\`), 포인터 hover 피드백, 고밀도 표·인스펙터 행을 제공합니다.
   - GPUI(`theme.rs`·`ui_components.rs`) 또는 Desktop Web CSS 변수에 1:1 매핑합니다.
2. **Mobile Web (`390×844`)**
   - 반응형 1열 수직 흐름으로 재구성하고, 가로 스크롤 넘침(`scrollWidth > clientWidth`)을 0건으로 막습니다.
   - `env(safe-area-inset-top/bottom)` 패딩과 하단 스티키 주요 액션 바를 배치합니다.
   - 모든 버튼·링크·탭의 터치 타깃은 최소 **`44px × 44px`** 이상이며 한국어 줄바꿈(`word-break: keep-all`)을 적용합니다.
3. **Android (`412×915`, Material 3)**
   - Material 3 톤 표면 계층(`surfaceContainerLowest` → `surfaceContainerHighest`)으로 깊이를 표현합니다.
   - 상단 `TopAppBar`, 하단 `NavigationBar`(3~5개 목적지), 화면 대표 생성·실행 액션에는 `FloatingActionButton`(FAB) 또는 톤 버튼을 사용합니다.
   - 모든 터치 타깃은 최소 **`48dp × 48dp`**, 모달 바텀 시트 상단 모서리는 `sheetTop` 토큰, Edge-to-Edge 시스템 바 인셋(`statusBarsPadding`·`navigationBarsPadding`)을 적용합니다.
   - Jetpack Compose `MaterialTheme`(`ColorScheme`, `Typography`, `dp`/`sp`)에 매핑합니다.
4. **iOS (`393×852`, Apple HIG)**
   - `NavigationStack`과 스크롤 시 접히는 Large Title, 반투명 하단 `TabView`(하단 스크롤 여유 `44pt`)를 사용합니다.
   - 보조 작업은 Sheet Detent(`.medium`, `.large`)로 분리하고, 연속 곡률(`.continuous`) 모서리와 SF Symbols 스타일 아이콘, Dynamic Type 확장을 고려합니다.
   - 모든 터치 타깃은 최소 **`44pt × 44pt`** 이상을 유지하며 SwiftUI(`Color`, `Font`, `CGFloat` pt)에 매핑합니다.

## 4. 품질 절제 규칙 (Anti-AI-Slop)

- 목적 없는 보라-파랑 그라데이션, 장식용 흐림 원형(blur blob), 근거 없는 글래스모피즘 카드, 천편일률적 마케팅 히어로 배치를 금지합니다.
- 강조색(`ember` 등)은 한 뷰포트당 3곳 이하로 제한하고, 주 행동은 무채색 고대비(`action` / `actionInk`)로 분리합니다.
- 샘플 데이터나 가상 지표가 필요하면 화면과 보고서에 샘플 데이터임을 분명히 표시합니다.
- 컴포넌트 코드·프리뷰 CSS 내부에 토큰을 우회한 임의 raw hex 색상을 남기지 않습니다.

## 5. 표준 출력 산출물 계약

UI 디자인 작업은 아래 3가지 산출물을 작업 디렉터리에 저장하고 상대 경로로 보고합니다. 외부 CDN·외부 폰트 서버·로컬 백엔드 서버 의존성은 금지합니다.

1. **자립형 4플랫폼 멀티-프레임 프리뷰 HTML** (예: `ui-preview-4p.html`)
   - 외부 서버 없이 우측 미리보기 패널이나 브라우저에서 파일 단독으로 즉시 열람할 수 있어야 합니다.
   - 4개 기준 프레임(`Desktop 1280×800`, `Mobile Web 390×844`, `Android 412×915`, `iOS 393×852`)의 **동시 비교 보기**와 **단일 플랫폼 집중 탭 보기** 전환을 모두 제공합니다.
   - **Dark / Light 테마 토글**과 **4가지 UI 상태 토글(`정상`, `빈 상태`, `오류`, `긴 문구`)**을 즉시 전환할 수 있어야 합니다.
   - 시맨틱 컬러 스와치, 타이포그래피 시편, 간격 눈금자를 함께 확인할 수 있는 토큰 인스펙터를 포함합니다.
2. **W3C DTCG 토큰 파일** (`design-tokens.json`)
   - `dark`·`light` 모드별 시맨틱 토큰과 공용 `spacing`·`radius`·`typography`·`motion` 토큰을 유효한 JSON으로 저장합니다.
3. **4플랫폼 구현 토큰 매핑표** (마크다운 보고서 또는 동봉 표)
   - 각 시맨틱 토큰이 Desktop(GPUI/Web CSS), Mobile Web(CSS), Android(Compose `MaterialTheme`), iOS(SwiftUI `Theme`)에서 어떤 심볼과 값으로 대응되는지 표로 정리합니다.

## 6. 외부 검증 기준 (Outside Check)

시각적 추측으로 완료를 선언하지 않고 아래 객관적 기준을 점검합니다.

1. **대비율 수치 검증**: `design-tokens.json`의 Dark·Light 전경/배경 조합에 대해 WCAG 2.2 상대 휘도 공식을 계산해 본문 `>= 4.5:1`, 대형·UI `>= 3.0:1` 통과 여부를 수치로 확인합니다.
2. **4개 뷰포트 레이아웃 실측**: 브라우저 엔진이나 레이아웃 측정 스크립트로 `1280×800`, `390×844`, `412×915`, `393×852` 및 4개 상태(`정상`·`빈 상태`·`오류`·`긴 문구`)에서 아래 조건을 실측합니다.
   - 가로 오버플로 `0`건 (`scrollWidth <= clientWidth`)
   - 형제 요소 겹침·잘림 `0`건 및 텍스트 세로 찌그러짐 `0`건
   - 터치 타깃 최소 크기 충족: Android `>= 48px(dp)`, iOS `>= 44px(pt)`, Mobile Web `>= 44px`
3. **미실측 정직 보고**: 실행 환경에 브라우저나 스크립트 도구가 없어 대비 계산 또는 뷰포트 실측을 돌리지 못했다면, 통과로 표기하지 말고 `미검증(unverified)` 항목과 필요한 재검증 절차를 보고 끝에 분리해 남깁니다.
