# AgentFlow 최종 화면 시안

## 홈과 대화 흐름 통합 시안

[전체 화면 목록](../../../docs/design/agentflow-1215/wireframes.html) · [프로젝트 대화와 압축](../../../docs/design/agentflow-1215/project-flow.html) · [그룹 대화와 인계](../../../docs/design/agentflow-1215/group-flow.html) · [전송 결과 확인](../../../docs/design/agentflow-1215/delivery.html)

저장소를 내려받은 뒤 브라우저에서 전체 화면 목록을 열고 기기와 테마를 선택하세요. 이슈와 대화는 예시이며 실제 파일 전송과 모델 호출은 수행하지 않습니다.

실제 개발에서는 [공용 디자인 토큰](../../tokens/)과 각 플랫폼의 공용 UI 컴포넌트를 기준으로 사용합니다. [디자인 시스템 원칙](../../../docs/adr/0008-design-system-ssot-and-shared-components.md)에 따라 구현하고 아래 화면별 기준과 함께 대조하세요. 이 시안은 별도 시점의 검토 자료입니다. 제품 동작은 앱에서 확인하세요.

## 홈 · 프로젝트 시작 화면 최종 D안

[네 플랫폼 시안](supplements/project-home/index.html) · [검증 보고서](supplements/project-home/report.html) · [구현 프롬프트와 수락 조건](supplements/project-home/README.md)

홈과 프로젝트의 시작 화면, 최근 자료, 요청 예시, 봇 제안과 결과 카드는 D안을 기준으로 합니다. 아래 과거 홈 화면은 비교용입니다. 파일 변경 승인, 작업 탐색, 업데이트 등 다른 화면은 각 영역의 기준을 유지합니다.

## 팩토리 · 병합 표본 확인

[Mac 표본 행과 문제 설명 편집기](supplements/factory-spot-check/index.html)에서 판정 대기, 문제 없음, 문제 표시, 입력, 취소, 기록 완료, 저장 실패의 라이트·다크 시안과 원본 PNG를 봅니다. 두 화면은 같은 할 일에 속합니다. 취소하거나 기록을 마치면 편집기는 닫힙니다. 제품 캡처가 아닌 설계 기준입니다.

## 변경 검토 · 승인과 수정 요청

[모바일·웹·Mac 비교](supplements/approval-review/index.html) · [검증 보고서](supplements/approval-review/report.html) · [구현 프롬프트](supplements/approval-review/README.md)

파일 변경 승인 화면은 이 개선안을 우선 참고합니다. 홈과 확인 목록에서 원래 요청을 열어 문서 변경 범위를 확인합니다. 라이트·다크, 와이어프레임, 긴 내용과 연결 끊김을 선택할 수 있습니다. 승인과 전송은 예시입니다.

## 웹 작업 · 이슈 · PR 탐색

[기본 규모](supplements/task-navigation/index.html#issues) · [각 1,000건](supplements/task-navigation/index.html#large) · [비교 보고서](supplements/task-navigation/report.html) · [구현 프롬프트와 수락 조건](supplements/task-navigation/README.md)

기본 시안은 작업 120건, 이슈 170건, PR 70건을 구분합니다. 상단에서 현행과 개선안을 비교하고, 하단에서 합성 데이터 규모를 바꿉니다.

## 개인 대화에서 내 말투로 답장하기

[제안 · 예문 선택 · 미리보기](suggestions/index.html) · [설계 이슈 #1082](https://github.com/chonamdoo/agentflow-desk/issues/1082)

개인 답장 초안을 완성한 뒤에만 말투 만들기를 제안합니다. 세 시안은 단계별 예시입니다. 실제 메일을 조회하거나 보내지 않습니다.

## 앱 업데이트와 답장 입력창

[업데이트 48장](journeys.html?section=updates) · [전체 시안 196장](journeys.html) · [입력창 수정 전](journeys/reply-before.jpg) · [수정 후](journeys/reply-after.jpg)

- [Mac 앱](AgentFlow.html?p=Mac&flow=notice)과 [웹](AgentFlow.html?p=웹&flow=notice)에서는 사이드바 하단 알림을 누릅니다. 설정의 기기 · 업데이트에서도 확인할 수 있습니다.
- [iOS](Mobile.html?p=iOS&flow=notice)와 [Android](Mobile.html?p=Android&flow=notice)에서는 홈 알림 또는 기기 연결 메뉴에서 엽니다.
- 현재 버전 0.7.14와 새 버전 0.7.15는 화면 검토용입니다. 실제 배포와 설치는 실행하지 않습니다.

## 프로젝트와 봇으로 대화 시작하기

- [프로젝트 · 봇 · 이슈와 PR](Mobile.html)에서 처음 만든 세 화면을 직접 누를 수 있습니다. 휴대폰에서는 한 화면씩 열립니다.
- [이전 모바일 홈](Mobile.html?flow=home)에서 받는 프로젝트와 권한을 고릅니다. 전체 대화에서 과거 요청을 찾습니다.
- [네 플랫폼의 새 시안](journeys.html)에서 다크와 라이트 테마를 고릅니다. 첫 화면에서 이전 대화나 예시를 선택해 보세요.
- [시각 검수와 재현 절차](design-qa.md)에서 기존 화면과의 차이, 조작 결과, 미확인 범위를 확인합니다.

## 새 대화에서 시작하기

- [프로젝트 대화 펼치기](AgentFlow.html?flow=tree)에서 폴더 화살표로 대화를 접고 펼칩니다.
- [세 줄 입력](journeys/desktop-compose.jpg) · [작업 패널과 첨부](journeys/web-compose.jpg) · [모바일 두 줄](journeys/mobile-compose.jpg) · [모바일 네 줄](journeys/mobile-four.jpg)

- [이전 웹과 Mac 홈](AgentFlow.html?flow=home)은 상단 프로젝트를 확인하고 아래에 입력합니다. 예시 카드는 초안에 문장을 추가합니다.
- [이전 작업의 오류](AgentFlow.html?flow=test)는 이전 대화에서 근거를 확인합니다. [재로그인](AgentFlow.html?flow=expired)은 인증 뒤에 한 번 더 눌러야 요청을 보냅니다.
- [작업 패널](AgentFlow.html?flow=files)에서 파일 이름이나 내용을 찾아 첨부해 보세요. 시안은 파일명만 보관합니다.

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
