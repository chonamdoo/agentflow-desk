# Android 세 탭과 봇 상세 이동 · PR #1695

검증 커밋 `fa262aa9a88fdfff6b7dc8409d5c76b45c1b02e3` · [비교 화면과 겹쳐 보기](index.html) · [실측표](measurements.csv)

- Android API 34 격리 AVD, 320dpi. 전용 시험 서버에 합성 프로젝트 2개, 개인 봇 3개, 그룹 2개를 연결했다. 유료 모델이나 사용자 계정을 호출하지 않았다.
- 720×960dp 태블릿 20장과 360×740dp로 축소한 화면 8장, 연결 실패 1장이다. 홈·확인·프로젝트에서 개인 봇과 그룹 목록을 연 뒤 원래 탭으로 돌아왔다. 360dp에서는 홈에서만 왕복했다. 연결 실패는 720dp 다크만 확인했다.
- 화면과 접근성 트리에서 선택 탭·복귀·연결 상태 29개를 검증했다. 선별 시험 8개 클래스 42개가 통과했다. 생략과 실패는 없다. 앱과 기기 시험 코드도 빌드했다. TalkBack 음성·물리 기기 알림은 확인하지 않았다.
- 원본 AgentFlow.zip의 index.html SHA256은 `701d22ff23ce643b95fe73d03a81d85502257bc8cf80ce4b38602e20d2ab2cc5`이다. Android 제품 프레임을 동일 테마로 렌더링했다. 원본에 별도 720dp 태블릿 시안이 없어 너비를 확장한 비교 화면을 사용했다. 실제 기기의 시스템 바를 원본에 추가하지 않았다.
- 좌표는 왼쪽 위부터 x y 너비 높이 순서다. 실제 앱은 Android 접근성 영역을 2로 나눈 dp, 시안은 브라우저 CSS px이다. 연결 상태는 글자 영역, 탭·뒤로가기는 터치 영역을 쟀다. 표에 있는 항목끼리의 겹침과 화면 경계를 검사했다. 화면 전체의 픽셀 일치 판정은 하지 않았다.

## 최종 판정과 차이

**세 탭 전환, 봇 상세 복귀, 연결 상태, 시스템 안전 여백에 대한 동작 검증은 통과했다. 원본 시안과 실제 앱의 배치는 아래와 같이 다르다.** [시스템 영역과 색상 실측](insets.md) · [원시 수치](insets.json)

|대상|Android 시안|실제 앱|판정|
|---|---|---|---|
|360dp 홈 세 탭|d-start의 y 673.2, 높이 48.8. x는 20, 127.33, 234.67. 폭 105.33 안팎|y 620, 높이 54. x는 20, 127, 233.5. 폭 107, 106.5, 106.5|시안보다 53.2 위. Android의 3버튼 탐색 영역 48dp를 피하면서 터치 높이를 5.2dp 키웠다. 버튼 간 교차 면적은 0이다.|
|360dp 하단 여백|d-start의 탭 외곽 y 728, 하단 12px|앱 외곽 y 680, 시스템 탐색 시작 y 692. 첫 탭의 좌측 20dp, 마지막 탭의 우측 20dp|양 테마 공통 외곽 하단 12dp. 탭 터치 영역의 하단 y 674부터 시스템 영역까지는 18dp다.|
|720dp 홈·확인·프로젝트|태블릿 전용 레일은 없다. 확장한 d-start와 flow-projects에서는 아래쪽에 세 탭, base-nav5 확장 화면은 탭이 없다.|모든 탭이 왼쪽 레일에 표시된다. x 0, y 28·88·148. 모두 80×56dp, 간격 4dp다.|상단 시스템 바의 끝은 24dp다. 레일은 그 아래 4dp부터 시작한다. 각 탭의 영역과 본문 사이에 겹침이 없다.|
|홈과 메뉴|d-start에는 서버 정책 배지가 없다. base-menu에는 프로젝트와 최근 대화가 길게 나열된다.|기본 정책 배지 없이 프로젝트 선택과 연결 상태를 표시한다. 메뉴의 내 봇과 그룹은 279×48dp다.|메뉴의 목록 순서와 데이터는 다르다. 각 테마의 메뉴에서 봇 상세를 열고 돌아왔다.|
|봇 목록|flow-bots는 하단에 세 탭을 남긴다.|앱은 탭을 숨기고 48×48dp 뒤로가기를 제공한다.|각 탭으로 복귀했다. 720dp에서는 확인 화면의 봇 상세에서 앱 내부 뒤로가기, 나머지는 Android 뒤로가기를 사용했다.|
|연결 실패|d-offline은 전송 확인 중 연결 끊김과 재시도를 보여준다.|실패 시 홈에서 연결 다시 시도를 제공한다. 다크의 글자색은 연결됨 #62D99B, 연결 끊김 #FF7B82다.|상태만 비교한다. 같은 홈에서 격리 시험 프록시를 차단한 뒤 연결됨이 사라지고 오류가 나타났다.|

시스템 바와 앱의 경계는 메뉴가 열린 상태와 닫힌 상태를 포함해 12장으로 확인했다. 360dp는 상하단 모두 바깥쪽의 배경색이 이어졌다. 720dp는 상단이 이어졌고, Android가 그리는 하단 60dp 작업 표시줄은 라이트 #F9F9FF와 다크 #111318로 앱과 색이 달랐다. 12장 모두 측정한 터치 영역이 시스템 영역을 침범하지 않았다. 제스처 모드는 이번 29장에 없다.

시안과 실앱의 중첩 비교는 index.html에서 불투명도를 조절할 수 있다. 별도 보정 없이 같은 좌측 상단을 맞췄다. 실측표에 있는 요소 사이 교차 면적이 0인 것과 화면 전체 디자인 일치는 구분한다. 메뉴 뒤로 가린 시안의 하단 탭은 DOM에 존재해도 메뉴에서 조작하지 않는다.

|제품 화면|실제 상태|비교 시안|실측 영역과 겹침|
|---|---|---|---|
|[compact-dark-drawer](app/compact-dark-drawer.png)|메뉴|[base-menu-dark-360](reference/base-menu-dark-360.png)|메뉴 닫기 231 24 48 48 · 내 봇과 그룹 10 225 279 48 · 연결됨 182 38 39 20 · 겹침 0건|
|[compact-dark-home](app/compact-dark-home.png)|홈|[d-start-dark-360](reference/d-start-dark-360.png)|홈 20 620 107 54 · 확인 127 620 106.5 54 · 프로젝트 233.5 620 106.5 54 · 연결됨 297 46 39 20 · 프로젝트 선택 60 32 106.5 48 · 겹침 0건|
|[compact-dark-menu-bots](app/compact-dark-menu-bots.png)|대화|[flow-bots-dark-360](reference/flow-bots-dark-360.png)|뒤로 16 35 48 48 · 겹침 0건|
|[compact-dark-return-home](app/compact-dark-return-home.png)|홈|[d-start-dark-360](reference/d-start-dark-360.png)|홈 20 620 107 54 · 확인 127 620 106.5 54 · 프로젝트 233.5 620 106.5 54 · 연결됨 297 46 39 20 · 프로젝트 선택 60 32 106.5 48 · 겹침 0건|
|[compact-light-drawer](app/compact-light-drawer.png)|메뉴|[base-menu-light-360](reference/base-menu-light-360.png)|메뉴 닫기 231 24 48 48 · 내 봇과 그룹 10 225 279 48 · 연결됨 182 38 39 20 · 겹침 0건|
|[compact-light-home](app/compact-light-home.png)|홈|[d-start-light-360](reference/d-start-light-360.png)|홈 20 620 107 54 · 확인 127 620 106.5 54 · 프로젝트 233.5 620 106.5 54 · 연결됨 297 46 39 20 · 프로젝트 선택 60 32 106.5 48 · 겹침 0건|
|[compact-light-menu-bots](app/compact-light-menu-bots.png)|대화|[flow-bots-light-360](reference/flow-bots-light-360.png)|뒤로 16 35 48 48 · 겹침 0건|
|[compact-light-return-home](app/compact-light-return-home.png)|홈|[d-start-light-360](reference/d-start-light-360.png)|홈 20 620 107 54 · 확인 127 620 106.5 54 · 프로젝트 233.5 620 106.5 54 · 연결됨 297 46 39 20 · 프로젝트 선택 60 32 106.5 48 · 겹침 0건|
|[offline-dark](app/offline-dark.png)|연결 실패|[d-offline-dark-720](reference/d-offline-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 연결 끊김 641 51 55 20 · 겹침 0건|
|[wide-dark-confirmations-bots](app/wide-dark-confirmations-bots.png)|대화|[flow-bots-dark-720](reference/flow-bots-dark-720.png)|뒤로 16 41 48 48 · 겹침 0건|
|[wide-dark-confirmations](app/wide-dark-confirmations.png)|확인|[base-nav5-dark-720](reference/base-nav5-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-dark-drawer](app/wide-dark-drawer.png)|메뉴|[base-menu-dark-720](reference/base-menu-dark-720.png)|메뉴 닫기 231 24 48 48 · 내 봇과 그룹 10 225 279 48 · 연결됨 182 38 39 20 · 겹침 0건|
|[wide-dark-home](app/wide-dark-home.png)|홈|[d-start-dark-720](reference/d-start-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 연결됨 657 51 39 20 · 프로젝트 선택 140 37 106.5 48 · 겹침 0건|
|[wide-dark-menu-bots](app/wide-dark-menu-bots.png)|대화|[flow-bots-dark-720](reference/flow-bots-dark-720.png)|뒤로 16 41 48 48 · 겹침 0건|
|[wide-dark-projects-bots](app/wide-dark-projects-bots.png)|대화|[flow-bots-dark-720](reference/flow-bots-dark-720.png)|뒤로 16 41 48 48 · 겹침 0건|
|[wide-dark-projects](app/wide-dark-projects.png)|프로젝트|[flow-projects-dark-720](reference/flow-projects-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-dark-return-confirmations](app/wide-dark-return-confirmations.png)|확인|[base-nav5-dark-720](reference/base-nav5-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-dark-return-home](app/wide-dark-return-home.png)|홈|[d-start-dark-720](reference/d-start-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 연결됨 657 51 39 20 · 프로젝트 선택 140 37 106.5 48 · 겹침 0건|
|[wide-dark-return-projects](app/wide-dark-return-projects.png)|프로젝트|[flow-projects-dark-720](reference/flow-projects-dark-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-light-confirmations-bots](app/wide-light-confirmations-bots.png)|대화|[flow-bots-light-720](reference/flow-bots-light-720.png)|뒤로 16 41 48 48 · 겹침 0건|
|[wide-light-confirmations](app/wide-light-confirmations.png)|확인|[base-nav5-light-720](reference/base-nav5-light-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-light-drawer](app/wide-light-drawer.png)|메뉴|[base-menu-light-720](reference/base-menu-light-720.png)|메뉴 닫기 231 24 48 48 · 내 봇과 그룹 10 225 279 48 · 연결됨 182 38 39 20 · 겹침 0건|
|[wide-light-home](app/wide-light-home.png)|홈|[d-start-light-720](reference/d-start-light-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 연결됨 657 51 39 20 · 프로젝트 선택 140 37 106.5 48 · 겹침 0건|
|[wide-light-menu-bots](app/wide-light-menu-bots.png)|대화|[flow-bots-light-720](reference/flow-bots-light-720.png)|뒤로 16 41 48 48 · 겹침 0건|
|[wide-light-projects-bots](app/wide-light-projects-bots.png)|대화|[flow-bots-light-720](reference/flow-bots-light-720.png)|뒤로 16 41 48 48 · 겹침 0건|
|[wide-light-projects](app/wide-light-projects.png)|프로젝트|[flow-projects-light-720](reference/flow-projects-light-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-light-return-confirmations](app/wide-light-return-confirmations.png)|확인|[base-nav5-light-720](reference/base-nav5-light-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|
|[wide-light-return-home](app/wide-light-return-home.png)|홈|[d-start-light-720](reference/d-start-light-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 연결됨 657 51 39 20 · 프로젝트 선택 140 37 106.5 48 · 겹침 0건|
|[wide-light-return-projects](app/wide-light-return-projects.png)|프로젝트|[flow-projects-light-720](reference/flow-projects-light-720.png)|홈 0 28 80 56 · 확인 0 88 80 56 · 프로젝트 0 148 80 56 · 겹침 0건|

APK SHA256 `479413f927435d915ce8bda001fbff5410b8d9681e11448354ac20201aec9e0a`. 검증 전 Android 추적 파일 375개의 SHA256을 빌드 시점과 대조했다.
