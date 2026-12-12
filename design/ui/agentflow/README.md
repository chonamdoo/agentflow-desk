# AgentFlow 최종 화면 시안

## 프로젝트와 봇으로 대화 시작하기

- [프로젝트 · 봇 · 이슈와 PR](Mobile.html)에서 처음 만든 세 화면을 직접 누를 수 있습니다. 휴대폰에서는 한 화면씩 열립니다.
- [모바일 홈](Mobile.html?flow=home)에서 받는 프로젝트와 권한을 고릅니다. 최근 작업의 전체 보기에서 대화를 찾습니다.
- [네 플랫폼의 새 시안](journeys.html)에 다크와 라이트 화면 112장을 추가했습니다. 캡처를 누르면 같은 상태로 시안을 엽니다.
- [시각 검수와 재현 절차](design-qa.md)에서 기존 화면과의 차이, 조작 결과, 미확인 범위를 확인합니다.

## 기존 시안과 설정

[시안 목록](index.html)에서 플랫폼과 테마를 고릅니다. 설치 없이 로컬 브라우저에서 열 수 있습니다.

- [전체 펼쳐보기](all.html)에서 긴 화면과 짧은 화면을 함께 봅니다.
- [기존 화면과 비교](compare.html)에서 원래 연결 흐름과 개선점을 대조합니다.
- [버튼과 키 입력 검증](checks.html)에서 조작 범위와 미확인 항목을 확인합니다.
- [직접 조작](AgentFlow.html)에서 예시 프로젝트와 봇을 사용합니다. 새로고침하면 초기화됩니다.
- [화면 목록 데이터](screens.json)에 플랫폼, 화면 크기, 테마, 시안 주소, 캡처 경로를 기록했습니다.

## 기존 시안의 플랫폼별 화면

|플랫폼|화면 크기|항목 수|
|---|---|---:|
|[데스크톱 앱](all.html?device=1440)|1440 × 900|147|
|[웹](all.html?device=1280)|1280 × 800|141|
|[iOS 앱](all.html?device=390)|390 × 844|149|
|[Android 앱](all.html?device=360)|360 × 740|149|

작업 화면 133개와 설치 및 첫 요청 66개를 포함합니다. 라이트와 다크 기본 캡처는 1172장입니다. 긴 화면은 180장입니다. 모바일 키보드 예시는 높이를 300px 줄였습니다.

## 설계 범위

실제 앱과 분리된 HTML 프로토타입입니다. 로그인, 설치, 외부 요청과 정지는 모두 예시입니다. 제품 코드와 실행 정책을 바꾸지 않습니다. 기존 시험 화면은 `before/`, 개선 시안은 `images/`에서 확인합니다.

- 연결은 `연결 · 채널 → 탐색`에서 찾습니다. 설정에서도 같은 화면을 엽니다.
- MCP 설치 단계에서 실행 내용과 사용할 봇을 확인합니다. 소셜 연결은 게시 승인 조건을 먼저 확인합니다.
- 작업과 봇은 개별 화면에서 멈춥니다. 예약 중지는 다음 실행부터 적용합니다.
- 사이드바에 자주 쓰는 프로젝트를 표시합니다. 긴 목록은 검색해서 선택합니다.
- 설정은 개인 설정, 작업 공간, 시스템으로 묶었습니다. 색상과 프로필은 봇별로 변경합니다.

## 비교 기준

- 기존 웹과 iOS 시험 캡처, 설치된 Mac 앱에서 확인한 화면
- `experiments/desk-gpui/crates/desk-gpui/src/mcp_marketplace_pane.rs`의 내장 채널과 `connect_wizard_modal.rs`의 인증 방식
- `experiments/desk-gpui/crates/desk-gpui/src/mcp_install_modal.rs`의 실행 미리보기와 설치 승인
- `server-rs/crates/af-desk-server/src/routes_batch2/network_mobile_config.rs`의 MCP 도구 예시
- `experiments/desk-gpui/crates/desk-gpui/src/icons.rs`, `theme.rs`, `add_bot_modal/mod.rs`, `bots_pane.rs`의 아바타 모양과 색상, 이미지 선택
