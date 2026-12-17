# iOS #1193 · PR #1643

커밋 `0973e430c8f67d33070f884e4ecc7e9c325021ac`에서 선별 시험 80건과 두 테마의 실앱 시험 8건이 통과했다. `sh tools/lint-diff.sh --staged`의 종료 코드는 0이다. 시안과 실앱의 모든 요소가 일치한다는 의미는 아니다.

- iPhone 14 시뮬레이터 iOS 26.5, 390×844pt, 1170×2532px. 별도 복사본의 시험 대상에만 추가 경로 캡처 코드를 붙였다. 앱 제품 코드는 작업트리와 일치한다. 시험 전과 커밋 전에 `mobile/ios` 아래 225개 파일의 SHA-256을 대조했다.
- 로컬 서버를 전용 데이터와 loopback에 띄웠다. 프로젝트 2개와 봇 3개, 룸 2개 등 합성 데이터로 페어링했다. 유료 모델을 호출하지 않았다. 실제 대화 전송이나 외부 계정 인증은 시험하지 않았다.
- `testMobileToolsAndDrawerEvidence`는 저장소에 있는 시험이다. 추가 경로는 `testDrawerBotRoute`, `testKeyboardInset`, `testProjectScreens`다. 라이트는 71.005초, 다크는 70.975초가 걸렸다.
- 세션 전용 서버와 시뮬레이터를 종료했다. 임시 빌드, 시뮬레이터, 복사본, 중간 캡처와 시험 번들을 삭제했다.

## 실측

단위는 pt다. 양쪽 테마에서 같은 값을 확인했다.

| 항목 | 측정 |
|---|---|
| 하단 탭 3개 | 각 118×54, 순서대로 홈·확인·프로젝트 |
| 하단 탭과 홈 인디케이터 안전 영역 | 탭 외곽 하단 798, 안전 영역 시작 810, 차이 12 |
| 입력창과 키보드 | 입력창 하단 501, 키보드 추천줄 상단 509, 차이 8 |
| 키보드가 열린 입력창 | x=16, y=393, 너비 358, 높이 108, 하단 탭 숨김 |
| 홈 | 시작 카드 하단 522.33, 입력 텍스트 상단 616, + 버튼 44×44 |
| 메뉴 | 내 봇과 그룹 304×44, 닫기 44×44 |
| 프로젝트 시작 | 마지막 제안 하단 535.67, 입력 텍스트 상단 592.33, 자동 키보드 없음 |
| 일반 새 대화 | 마지막 제안 하단 566.67, 스크롤 없이 터치 가능 |

XCUI는 추천줄을 제외한 키 영역을 y=553으로 보고했다. 처음에는 + 버튼에서 키 영역까지의 거리 60을 외곽 여백으로 잘못 판단해 임시 시험 한 건이 실패했다. 최종 시험은 XCUI로 탭 숨김과 입력창 겹침을 검사했다. PNG의 x=168, 215 열에서 RGB 경계선이 y=501, 509, 798인지 별도로 검사했다.

## 디자인 대조

프로젝트 선택과 제목, 홈 로고, 내 봇과 그룹 위치, 세 카드 간격, 화살표와 메뉴 배치, 탭 수를 바로잡았다. 프로젝트를 선택하면 최근 자료와 관련 제안 세 개가 나온다. 일반 새 대화는 PM에게 자동으로 전달되지 않으므로 제목과 안내를 구분했다.

입력 도구에는 iOS가 지원하는 사진 선택, 봇 멘션, 프로젝트 선택, 확인 목록 등 실제 동작만 표시했다. 시안의 파일 멘션·스킬 실행과 고정된 예시 계정·권한·컨텍스트 값은 이번 측정에서 확인할 수 없다. 실제 키보드와 시스템 시트 디자인, 서체, 합성 데이터가 시안과 다르다. 다른 화면 크기, VoiceOver, 실기기 및 모든 요소의 오버레이 대조는 별도 검증이 필요하다.

## 실앱 화면

| 화면 | 라이트 | 다크 |
|---|---|---|
| bot-thread | [보기](iOS-bot-thread-light.png) | [보기](iOS-bot-thread-dark.png) |
| bots | [보기](iOS-bots-light.png) | [보기](iOS-bots-dark.png) |
| drawer | [보기](iOS-drawer-light.png) | [보기](iOS-drawer-dark.png) |
| home | [보기](iOS-home-light.png) | [보기](iOS-home-dark.png) |
| home-tools | [보기](iOS-home-tools-light.png) | [보기](iOS-home-tools-dark.png) |
| input-tools | [보기](iOS-input-tools-light.png) | [보기](iOS-input-tools-dark.png) |
| keyboard | [보기](iOS-keyboard-light.png) | [보기](iOS-keyboard-dark.png) |
| menu | [보기](iOS-menu-light.png) | [보기](iOS-menu-dark.png) |
| project-list | [보기](iOS-project-list-light.png) | [보기](iOS-project-list-dark.png) |
| project-new-session | [보기](iOS-project-new-session-light.png) | [보기](iOS-project-new-session-dark.png) |
| project-overview | [보기](iOS-project-overview-light.png) | [보기](iOS-project-overview-dark.png) |
| project-picker | [보기](iOS-project-picker-light.png) | [보기](iOS-project-picker-dark.png) |
| project-start | [보기](iOS-project-start-light.png) | [보기](iOS-project-start-dark.png) |
