# Mac 시작 화면 창 높이별 실측

제품 커밋 `f00fd267f3e20208620a34ba399ca2dcfcf06fba` · GPUI gallery-observe · 2배율 · 7가지 크기 · 라이트와 다크

격리한 실서버에서 이전 작업 두 건을 만들고 GPUI 앱을 열었습니다. Metal이 그린 화면과 GPUI 요소의 위치를 기록했습니다. 화면 이미지는 2배율이고 표는 pt 단위입니다. 모델을 호출하지 않았습니다.

마우스 이벤트로 글 다듬기, 되돌리기, 프로젝트 이어가기를 순서대로 눌렀습니다. 예시 문장 입력과 이전 빈 초안 복구, 프로젝트 선택 창이 열리는지 확인했습니다. 전송이 막히는 상황에서는 서버의 턴 수와 항목 수에 변화가 없었습니다.

[시험 기록](checks.txt)

| 창 | 테마 | 시작 카드 마지막 좌표 / 표시 영역 끝 | 되돌리기 하단 / 표시 영역 끝 | 입력창 크기 | 캡처 |
|---|---|---|---|---|---|
|640x640|light|404 / 423|402 / 423|592×108|[기본](home-640x640-light.png) · [예시](applied-640x640-light.png) · [복구](undone-640x640-light.png)|
|640x640|dark|404 / 423|402 / 423|592×108|[기본](home-640x640-dark.png) · [예시](applied-640x640-dark.png) · [복구](undone-640x640-dark.png)|
|640x700|light|430 / 483|432 / 483|592×108|[기본](home-640x700-light.png) · [예시](applied-640x700-light.png) · [복구](undone-640x700-light.png)|
|640x700|dark|430 / 483|432 / 483|592×108|[기본](home-640x700-dark.png) · [예시](applied-640x700-dark.png) · [복구](undone-640x700-dark.png)|
|640x720|light|440 / 503|442 / 503|592×108|[기본](home-640x720-light.png) · [예시](applied-640x720-light.png) · [복구](undone-640x720-light.png)|
|640x720|dark|440 / 503|442 / 503|592×108|[기본](home-640x720-dark.png) · [예시](applied-640x720-dark.png) · [복구](undone-640x720-dark.png)|
|640x760|light|508 / 543|462 / 543|592×108|[기본](home-640x760-light.png) · [예시](applied-640x760-light.png) · [복구](undone-640x760-light.png)|
|640x760|dark|508 / 543|462 / 543|592×108|[기본](home-640x760-dark.png) · [예시](applied-640x760-dark.png) · [복구](undone-640x760-dark.png)|
|900x640|light|376 / 423|378 / 423|780×108|[기본](home-900x640-light.png) · [예시](applied-900x640-light.png) · [복구](undone-900x640-light.png)|
|900x640|dark|376 / 423|378 / 423|780×108|[기본](home-900x640-dark.png) · [예시](applied-900x640-dark.png) · [복구](undone-900x640-dark.png)|
|1280x800|light|510 / 583|560.5 / 583|780×108|[기본](home-1280x800-light.png) · [예시](applied-1280x800-light.png) · [복구](undone-1280x800-light.png)|
|1280x800|dark|510 / 583|560.5 / 583|780×108|[기본](home-1280x800-dark.png) · [예시](applied-1280x800-dark.png) · [복구](undone-1280x800-dark.png)|
|1440x900|light|560 / 683|610.5 / 683|780×108|[기본](home-1440x900-light.png) · [예시](applied-1440x900-light.png) · [복구](undone-1440x900-light.png)|
|1440x900|dark|560 / 683|610.5 / 683|780×108|[기본](home-1440x900-dark.png) · [예시](applied-1440x900-dark.png) · [복구](undone-1440x900-dark.png)|

제품 소스와 별도의 임시 시험 복사본에서 입력 이벤트와 화면 수집 단계만 추가했습니다. `project_home_layout_real_server_journey`에 해당합니다.
