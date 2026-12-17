# 웹 #1725 대화 패널과 설정

제품 커밋은 14f17446e97e1107c2aa661b3ce08e8cc022883c입니다.

기준은 8a72d2a6a의 design/ui/agentflow/index.html입니다. 제품은 격리된 서버에 임시 프로젝트와 빈 대화 하나를 등록해서 측정했습니다. 실제 계정 및 모델 호출은 사용하지 않았습니다. 동일한 Chromium, DPR 2, 한국어, 라이트·다크 설정에서 캡처했습니다. 보간 없이 원본 PNG에 50% 오버레이 및 절대 RGB 차이를 계산했습니다.

## 실측

표의 수치는 두 테마에서 공통이며 CSS px입니다. 패널 폭은 열기 애니메이션의 영향을 받지 않는 바깥 컨테이너를 측정했습니다.

|화면 및 항목|변경 전|시안|변경 후|
|---|---:|---:|---:|
|1280×800 대화 오른쪽 패널 폭|460|393.984375|393.984375|
|입력창 x, y|267.1875, 584|267.1875, 568|267.1875, 568|
|입력창 폭 × 높이|527.8125 × 184|594.828125 × 146|594.828125 × 146|
|1280×800 설정 제목 크기 / 행간|27 / 34|27 / 37.8|27 / 37.8|
|첫 역할 행 y, 높이|214, 82|213.578125, 82.046875|213.578125, 82.046875|
|820×460 설정 제목 크기 / 행간|23 / 32|23 / 32.2|23 / 32.2|
|첫 역할 행 y, 높이|183, 71|182.96875, 71|182.96875, 71|

## 캡처

|장면|이전|시안|제품|오버레이|차이|
|---|---|---|---|---|---|
|project-flow-1280 light|[before](before-project-flow-1280-light.png)|[reference](reference-project-flow-1280-light.png)|[after](after-project-flow-1280-light.png)|[overlay](overlay-project-flow-1280-light.png)|[difference](difference-project-flow-1280-light.png)|
|project-flow-1280 dark|[before](before-project-flow-1280-dark.png)|[reference](reference-project-flow-1280-dark.png)|[after](after-project-flow-1280-dark.png)|[overlay](overlay-project-flow-1280-dark.png)|[difference](difference-project-flow-1280-dark.png)|
|base-pref1-1280 light|[before](before-base-pref1-1280-light.png)|[reference](reference-base-pref1-1280-light.png)|[after](after-base-pref1-1280-light.png)|[overlay](overlay-base-pref1-1280-light.png)|[difference](difference-base-pref1-1280-light.png)|
|base-pref1-1280 dark|[before](before-base-pref1-1280-dark.png)|[reference](reference-base-pref1-1280-dark.png)|[after](after-base-pref1-1280-dark.png)|[overlay](overlay-base-pref1-1280-dark.png)|[difference](difference-base-pref1-1280-dark.png)|
|base-pref1-820 light|[before](before-base-pref1-820-light.png)|[reference](reference-base-pref1-820-light.png)|[after](after-base-pref1-820-light.png)|[overlay](overlay-base-pref1-820-light.png)|[difference](difference-base-pref1-820-light.png)|
|base-pref1-820 dark|[before](before-base-pref1-820-dark.png)|[reference](reference-base-pref1-820-dark.png)|[after](after-base-pref1-820-dark.png)|[overlay](overlay-base-pref1-820-dark.png)|[difference](difference-base-pref1-820-dark.png)|

[추가 확인을 위한 390px 터치 화면](composer-390.png)은 첨부 파일과 긴 초안을 입력한 상태입니다. 360px 및 390px에서 모델 버튼 자식 요소가 경계를 넘지 않는지 실제 브라우저에서 검사했습니다.

## 남은 차이

- 시안의 예시 대화, 생성 이미지와 예시 계정은 제품에 넣지 않았습니다. 격리 서버에서는 빈 대화, 실제 변경 패널과 로그인하지 않은 프로바이더가 보입니다. 이미지 생성이나 다운로드는 이 시험 범위에 들어가지 않습니다.
- 제품은 실제 세션 헤더, 작업 옵션, 계획, 마이크, 실행 위치, 사용량 및 확인 수를 표시합니다. 시안의 최종 시안 안내 문구는 보여주지 않습니다. 계정이 없는 경우 구독량 예시도 표시하지 않습니다.
- 설정 탐색 목록은 선택한 항목을 보이도록 자동으로 스크롤합니다. 정적인 시안의 목록 스크롤 위치, 항목 수, 메뉴 아이콘과 다릅니다.
- 별도 관찰한 1440px 세션 입력창 너비는 676.15625px입니다. 시안과 0.015625px 차이가 납니다. 1024px·1100px에서 제품은 저장된 사이드바 설정을 유지합니다. 1660px에서는 기존 최대 입력 폭 780px을 유지합니다. 이 추가 폭은 1280px 실측 표와 구분합니다.
