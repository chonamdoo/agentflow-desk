# #1709 웹 설정의 선택 항목 가시성

작업 기준은 `987f64c56ffe8c92ac9040d839d043407cf1e5b0`이다. 수정 화면은 #1715 최종 커밋 `8a72d2a6a2f7e44281b4b57b2457ee9d5d3059d2`와 같은 스테이징본으로 빌드했다. 시안은 `design/ui/agentflow/index.html`의 Web base-pref1 라이트와 다크다. Git 객체는 `49eececfaec34400ba73db7173403107bdc35cbb`다.

같은 Playwright Chromium의 DPR 2에서 시안과 격리 서버의 실제 웹 화면을 각각 캡처했다. 테스트 계정 3개는 합성 자료다. 외부 계정이나 유료 모델은 호출하지 않았다. 설정의 이전 화면은 #1700 최종 검증 때 같은 조건에서 찍은 원본이다. 이미지를 늘리거나 줄이지 않았다. 겹침은 시안 위에 변경 후 화면을 불투명도 50%로 표시한다. 차이는 두 화면의 색상 차이다.

| 크기와 테마 | 이전 | 시안 | 변경 후 | 겹침 | 차이 |
|---|---|---|---|---|---|
| 1280×800 라이트 | [열기](before-desktop-light.png) | [열기](reference-desktop-light.png) | [열기](after-desktop-light.png) | [열기](overlay-desktop-light.png) | [열기](difference-desktop-light.png) |
| 1280×800 다크 | [열기](before-desktop-dark.png) | [열기](reference-desktop-dark.png) | [열기](after-desktop-dark.png) | [열기](overlay-desktop-dark.png) | [열기](difference-desktop-dark.png) |
| 820×420 라이트 | [열기](before-shrink-light.png) | [열기](reference-shrink-light.png) | [열기](after-shrink-light.png) | [열기](overlay-shrink-light.png) | [열기](difference-shrink-light.png) |
| 820×420 다크 | [열기](before-shrink-dark.png) | [열기](reference-shrink-dark.png) | [열기](after-shrink-dark.png) | [열기](overlay-shrink-dark.png) | [열기](difference-shrink-dark.png) |
| 820×460 라이트 | [열기](before-expand-light.png) | [열기](reference-expand-light.png) | [열기](after-expand-light.png) | [열기](overlay-expand-light.png) | [열기](difference-expand-light.png) |
| 820×460 다크 | [열기](before-expand-dark.png) | [열기](reference-expand-dark.png) | [열기](after-expand-dark.png) | [열기](overlay-expand-dark.png) | [열기](difference-expand-dark.png) |

## 선택 유지와 탐색

시안의 조건은 너비 720px 이하 또는 높이 540px 이하다. 둘 중 하나라도 해당하면 `← 설정`을 눌러 목록을 연다. 더 큰 화면에서는 왼쪽에 같은 목록을 고정한다. 수치는 CSS px다.

| 시험 | 결과 | 라이트 | 다크 |
|---|---|---|---|
| 360×740 · 목록으로 돌아옴 | 기존 선택에 키보드 포커스 유지 | [열기](list-active-light.png) | [열기](list-active-dark.png) |
| 360×740 · 목록을 위로 이동 | 검색과 작업으로 돌아가기 | [열기](list-top-light.png) | [열기](list-top-dark.png) |
| 360×740 · 다시 모델·계정 선택 | 설정 제목과 닫기 표시 | [열기](providers-return-light.png) | [열기](providers-return-dark.png) |
| 720×541 | 한 열, ← 설정 버튼 71.63×44 | [열기](boundary-720-541-light.png) | [열기](boundary-720-541-dark.png) |
| 721×540 | 한 열, ← 설정 버튼 71.63×44 | [열기](boundary-721-540-light.png) | [열기](boundary-721-540-dark.png) |
| 721×541 | 왼쪽 240px, 선택 216×44, 하단 탭 중복 없음 | [열기](boundary-721-541-light.png) | [열기](boundary-721-541-dark.png) |
| 820×600부터 연속 축소해 820×541 | 선택 44px 전체 표시 | [열기](height-541-light.png) | [열기](height-541-dark.png) |
| 360×740에서 820×460을 거쳐 820×600 | 선택 44px 전체 표시 | [열기](expand-rail-light.png) | [열기](expand-rail-dark.png) |

기존 820×460에서 820×420까지 여섯 높이를 거치면 선택 44px 중 4px만 보였다. 360×740에서 820×460으로 넓히면 선택이 전혀 보이지 않았다. 변경 후 두 경우 모두 왼쪽 목록을 접고 `← 설정` 전체와 현재 상세 화면 제목을 표시한다. 820×460과 820×420에서 일반과 모델·계정 사이 이동, 구독 상세 열기, Escape로 닫고 버튼 포커스 복원, 설정 나가기를 실제 웹에서 확인했다. 왼쪽 메뉴가 있는 820×600에서 사용자가 메뉴를 위로 이동하면 820×550으로 줄여도 필터가 화면에 남는다.

## 남은 차이

- 시안과 웹 모두 `← 설정`을 누르면 설정 목록이 열린다. `×` 또는 `작업으로 돌아가기`를 누르면 설정 화면에서 나간다. 폭이 좁은 웹의 설정 목록에는 전체 메뉴 버튼과 기존 공통 하단 탭도 유지했다. 목록에는 실제 지원하는 설정 항목을 표시하므로 시안과 항목 수가 다르다.
- 820px 너비의 두 짧은 화면에서 첫 역할 행은 시안이 y=182.97, 높이 71이고 실제 웹은 y=183, 높이 71이다. 두 화면 모두 x=20, 너비 780이다. 설정 헤더는 모두 높이 54이고 모델 버튼은 두 화면 모두 125×44다.
- 1280×800의 첫 역할 행은 시안이 y=213.58, 높이 82.05이고 실제 웹은 y=214, 높이 82다. 모델 버튼은 시안과 실제 웹 모두 125×40이다.
- 실제 웹은 선택한 메뉴를 보이게 하므로 왼쪽 탐색 목록이 맨 위에서 시작하는 시안과 첫 스크롤 위치가 다를 수 있다. 상단 이동 경로와 계정 이름, 잔여 사용량, 글꼴 렌더링에도 차이가 있다.


## 모바일 웹 하단 탐색

실제 웹과 격리 서버를 이용했다. Playwright Chromium에서 터치 입력을 켜고 DPR 2로 촬영했다. 휴대폰은 홈·확인·프로젝트 3탭이다. 태블릿에서는 봇을 추가한다. 터치 태블릿 기준은 공통 `useViewport`의 서랍 또는 아이콘 탐색을 쓰는 768~1279px 구간이다. 같은 너비의 마우스 전용 웹은 데스크톱을 유지한다. URL과 현재 탭 표시를 함께 확인했다.

| 화면 | 한 탭의 너비 × 높이 | 라이트 | 다크 |
|---|---|---|---|
| 390×844 홈 | 116.67 × 54 | [열기](phone-home-light.png) | [열기](phone-home-dark.png) |
| 서랍에서 내 봇과 그룹 | 서랍 뒤로 가려짐 | [열기](phone-drawer-light.png) | [열기](phone-drawer-dark.png) |
| 휴대폰 봇 화면 | 116.67 × 54, 활성 탭 없음 | [열기](phone-bots-light.png) | [열기](phone-bots-dark.png) |
| 768×1024 홈 | 182 × 54 | [열기](tablet-home-light.png) | [열기](tablet-home-dark.png) |
| 1024×768 봇 | 231.75 × 54 | [열기](tablet-bots-light.png) | [열기](tablet-bots-dark.png) |
| 태블릿에서 뒤로 이동 | 231.75 × 54, 홈 복귀 | [열기](tablet-back-light.png) | [열기](tablet-back-dark.png) |

상세 대화와 업데이트는 기존처럼 화면 안 탐색을 쓴다. 자체 목록이 보이는 설정 화면에서도 하단 탭이 겹치지 않는다. 휴대폰에서 서랍으로 봇을 열면 세 탭 모두 선택 상태가 아니다. 별도 시험에서 프로젝트에서 출발해 봇을 열고 768→767→1024px로 전환한 뒤 뒤로 가면 원래 프로젝트가 선택되는지 검증했다.

## 기존 실패의 원인과 해결

탭 변경 직전의 `fc704bf28`에 설정 변경만 적용한 임시 사본에서 `e810-web-shell-v2.spec.ts` 두 시험이 실패했다. 1280×800에서 입력창 간격이 8px 대신 6px, 탐색 열이 230.4px 대신 243.1875px로 측정됐다. 아래 비교는 같은 너비의 Web `project-flow`와 실제 앱의 세션 화면이다. 합성 자료만 썼다. 시안은 삽화와 파일 미리보기, 실제 세션은 빈 대화와 변경 파일 패널을 보여 준다. 두 화면의 전체 차이에는 이 내용 차이도 포함된다.

| 테마 | 탭 수정 직전 | 시안 | 수정 후 | 겹침 | 차이 |
|---|---|---|---|---|---|
| 라이트 | [열기](before-session-light.png) | [열기](reference-session-light.png) | [열기](after-session-light.png) | [열기](overlay-session-light.png) | [열기](difference-session-light.png) |
| 다크 | [열기](before-session-dark.png) | [열기](reference-session-dark.png) | [열기](after-session-dark.png) | [열기](overlay-session-dark.png) | [열기](difference-session-dark.png) |

| CSS px 실측 | 탭 수정 직전 | 시안 | 수정 후 |
|---|---|---|---|
| 탐색 열 너비 | 243.1875 | 243.1875 | 243.1875 |
| 입력창 x | 267.1875 | 267.1875 | 267.1875 |
| 입력창 너비 | 527.8125 | 594.828125 | 527.8125 |
| 입력창 높이 | 180 | 146 | 184 |
| 입력창 줄 간격 | 6 | 8 | 8 |

- 탐색 열은 이미 일치했다. `design/tokens/web-shell.json`의 19%를 유지하고 오래된 230.4px 기대값을 갱신했다.
- 시안 `design/ui/agentflow/index.html` 3964행의 입력창은 `--af-s2u`를 쓴다. 제품도 좁을 때 6px로 덮어쓰던 규칙을 지우고 공통 `--s2u` 8px을 쓴다. 두 테마에서 확인했다.
- 오른쪽 패널 폭과 입력창 도구·하단 정보가 달라 입력창 자체 너비와 높이는 다르다. 탭 수와 공통 간격에 대한 이번 확인으로 전체 화면 일치를 판정하지 않았다.
- 시험은 `@`와 `/`를 각각 두 번 입력하고 목록과 초안, 첨부가 유지되는지 검사한다. 시안 3980행의 입력창 본문 최대 높이 130px도 실제 스크롤로 검증했다. 전송 버튼은 좁은 마우스 화면 40px, 터치 화면 44px을 따로 확인했다.

최종 빌드에서 `e810-web-shell-v2.spec.ts`, `settings-single-rail.spec.ts`, `web-1042-visual-parity.spec.ts` 13개가 모두 통과했다. 관련 단위 시험 26개, 웹 빌드, 타입 검사, `sh tools/lint-diff.sh --staged`도 통과했다.
