# Android 홈의 기본 권한 표시

앱 f3086aa674ee23ac1045d1670af44fe092b1885d · Android 14 360×740dp, 2배 밀도 · 격리 서버와 합성 프로젝트 · mobile:standard. 유료 모델 호출 없음.

기준은 main 55eeea272의 design/ui/agentflow/index.html에서 base-home을 Android로 연 화면입니다. 시안과 앱 모두 기본 서버 정책 배지가 없습니다. 시안과 테스트 앱의 데이터, 제안 카드, 헤더, 탭 수, 시스템 바가 다릅니다. 화면 전체 일치 판정은 보류합니다.

| 테마 | 시안 | 앱 | 50% 겹침 | 차이 | RGB 차이 픽셀 |
|---|---|---|---|---|---|
|light|[ref](light-ref.png)|[home](light-home.png)|[overlay](light-overlay.png)|[diff](light-diff.png)|941398 / 1065600|
|dark|[ref](dark-ref.png)|[home](dark-home.png)|[overlay](dark-overlay.png)|[diff](dark-diff.png)|1065600 / 1065600|

|실앱|프로젝트·권한 표시|영역 (px)|기본 정책 배지 수|
|---|---|---|---|
|[light-atlas-api-detail](light-atlas-api-detail.png)|파일 변경 권한|[40,710][260,765]|0|
|[light-atlas-api](light-atlas-api.png)|읽기 전용|[458,98][486,126]|0|
|[light-atlas-web-detail](light-atlas-web-detail.png)|파일 변경 권한|[40,676][260,731]|0|
|[light-atlas-web](light-atlas-web.png)|승인 후 수정|[390,95][512,130]|0|
|[light-cleared-atlas-api](light-cleared-atlas-api.png)|프로젝트 선택|[128,92][289,132]|0|
|[light-cleared-atlas-web](light-cleared-atlas-web.png)|프로젝트 선택|[128,92][289,132]|0|
|[light-home](light-home.png)|프로젝트 선택|[128,92][289,132]|0|
|[dark-atlas-api-detail](dark-atlas-api-detail.png)|파일 변경 권한|[40,710][260,765]|0|
|[dark-atlas-api](dark-atlas-api.png)|읽기 전용|[458,98][486,126]|0|
|[dark-atlas-web-detail](dark-atlas-web-detail.png)|파일 변경 권한|[40,676][260,731]|0|
|[dark-atlas-web](dark-atlas-web.png)|승인 후 수정|[390,95][512,130]|0|
|[dark-cleared-atlas-api](dark-cleared-atlas-api.png)|프로젝트 선택|[128,92][289,132]|0|
|[dark-cleared-atlas-web](dark-cleared-atlas-web.png)|프로젝트 선택|[128,92][289,132]|0|
|[dark-home](dark-home.png)|프로젝트 선택|[128,92][289,132]|0|
