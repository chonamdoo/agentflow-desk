# Android 시작 화면과 메뉴

제품 754d40725 · Android API 34 · 320dpi · 격리 실서버 · 한국어

최신 index.html의 Android d-start에서 앱 화면과 메뉴를 라이트·다크로 열었다. 브라우저와 에뮬레이터를 모두 2배로 촬영했다. 합성 프로젝트를 연결했고 모델을 호출하지 않았다. 이전은 #1703의 d38da1fca다.

픽셀 차이는 시스템 바와 글자, 예시 계정, 실제 합성 데이터를 포함한다. 크기 조정과 마스킹 없이 전체 RGB 값의 절대 차이를 계산했다. 겹침은 원본을 절반씩 혼합했다.

| 폭 | 테마 | 화면 | 시안 | 이전 | 실앱 | 겹침 | 차이 | 달라진 픽셀 |
|---|---|---|---|---|---|---|---|---|
| 360 | 라이트 | home | [열기](360-light-home-ref.png) | [열기](360-light-home-before.png) | [열기](360-light-home-app.png) | [열기](360-light-home-overlay.png) | [열기](360-light-home-diff.png) | 255,872 |
| 360 | 라이트 | drawer | [열기](360-light-drawer-ref.png) | [열기](360-light-drawer-before.png) | [열기](360-light-drawer-app.png) | [열기](360-light-drawer-overlay.png) | [열기](360-light-drawer-diff.png) | 235,567 |
| 360 | 라이트 | confirmations | [열기](360-light-confirmations-ref.png) | [열기](360-light-confirmations-before.png) | [열기](360-light-confirmations-app.png) | [열기](360-light-confirmations-overlay.png) | [열기](360-light-confirmations-diff.png) | 975,753 |
| 360 | 라이트 | projects | [열기](360-light-projects-ref.png) | [열기](360-light-projects-before.png) | [열기](360-light-projects-app.png) | [열기](360-light-projects-overlay.png) | [열기](360-light-projects-diff.png) | 848,300 |
| 360 | 라이트 | menu-bots | [열기](360-light-menu-bots-ref.png) | [열기](360-light-menu-bots-before.png) | [열기](360-light-menu-bots-app.png) | [열기](360-light-menu-bots-overlay.png) | [열기](360-light-menu-bots-diff.png) | 792,549 |
| 360 | 다크 | home | [열기](360-dark-home-ref.png) | [열기](360-dark-home-before.png) | [열기](360-dark-home-app.png) | [열기](360-dark-home-overlay.png) | [열기](360-dark-home-diff.png) | 599,429 |
| 360 | 다크 | drawer | [열기](360-dark-drawer-ref.png) | [열기](360-dark-drawer-before.png) | [열기](360-dark-drawer-app.png) | [열기](360-dark-drawer-overlay.png) | [열기](360-dark-drawer-diff.png) | 202,958 |
| 360 | 다크 | confirmations | [열기](360-dark-confirmations-ref.png) | [열기](360-dark-confirmations-before.png) | [열기](360-dark-confirmations-app.png) | [열기](360-dark-confirmations-overlay.png) | [열기](360-dark-confirmations-diff.png) | 1,065,598 |
| 360 | 다크 | projects | [열기](360-dark-projects-ref.png) | [열기](360-dark-projects-before.png) | [열기](360-dark-projects-app.png) | [열기](360-dark-projects-overlay.png) | [열기](360-dark-projects-diff.png) | 1,065,595 |
| 360 | 다크 | menu-bots | [열기](360-dark-menu-bots-ref.png) | [열기](360-dark-menu-bots-before.png) | [열기](360-dark-menu-bots-app.png) | [열기](360-dark-menu-bots-overlay.png) | [열기](360-dark-menu-bots-diff.png) | 1,065,600 |
| 390 | 라이트 | home | [열기](390-light-home-ref.png) | [열기](390-light-home-before.png) | [열기](390-light-home-app.png) | [열기](390-light-home-overlay.png) | [열기](390-light-home-diff.png) | 255,261 |
| 390 | 라이트 | drawer | [열기](390-light-drawer-ref.png) | [열기](390-light-drawer-before.png) | [열기](390-light-drawer-app.png) | [열기](390-light-drawer-overlay.png) | [열기](390-light-drawer-diff.png) | 285,238 |
| 390 | 라이트 | confirmations | [열기](390-light-confirmations-ref.png) | [열기](390-light-confirmations-before.png) | [열기](390-light-confirmations-app.png) | [열기](390-light-confirmations-overlay.png) | [열기](390-light-confirmations-diff.png) | 1,208,946 |
| 390 | 라이트 | projects | [열기](390-light-projects-ref.png) | [열기](390-light-projects-before.png) | [열기](390-light-projects-app.png) | [열기](390-light-projects-overlay.png) | [열기](390-light-projects-diff.png) | 1,087,683 |
| 390 | 라이트 | menu-bots | [열기](390-light-menu-bots-ref.png) | [열기](390-light-menu-bots-before.png) | [열기](390-light-menu-bots-app.png) | [열기](390-light-menu-bots-overlay.png) | [열기](390-light-menu-bots-diff.png) | 1,031,481 |
| 390 | 다크 | home | [열기](390-dark-home-ref.png) | [열기](390-dark-home-before.png) | [열기](390-dark-home-app.png) | [열기](390-dark-home-overlay.png) | [열기](390-dark-home-diff.png) | 621,418 |
| 390 | 다크 | drawer | [열기](390-dark-drawer-ref.png) | [열기](390-dark-drawer-before.png) | [열기](390-dark-drawer-app.png) | [열기](390-dark-drawer-overlay.png) | [열기](390-dark-drawer-diff.png) | 240,168 |
| 390 | 다크 | confirmations | [열기](390-dark-confirmations-ref.png) | [열기](390-dark-confirmations-before.png) | [열기](390-dark-confirmations-app.png) | [열기](390-dark-confirmations-overlay.png) | [열기](390-dark-confirmations-diff.png) | 1,316,638 |
| 390 | 다크 | projects | [열기](390-dark-projects-ref.png) | [열기](390-dark-projects-before.png) | [열기](390-dark-projects-app.png) | [열기](390-dark-projects-overlay.png) | [열기](390-dark-projects-diff.png) | 1,316,638 |
| 390 | 다크 | menu-bots | [열기](390-dark-menu-bots-ref.png) | [열기](390-dark-menu-bots-before.png) | [열기](390-dark-menu-bots-app.png) | [열기](390-dark-menu-bots-overlay.png) | [열기](390-dark-menu-bots-diff.png) | 1,316,640 |
| 720 | 라이트 | home | [열기](720-light-home-ref.png) | [열기](720-light-home-before.png) | [열기](720-light-home-app.png) | [열기](720-light-home-overlay.png) | [열기](720-light-home-diff.png) | 1,272,682 |
| 720 | 라이트 | drawer | [열기](720-light-drawer-ref.png) | [열기](720-light-drawer-before.png) | [열기](720-light-drawer-app.png) | [열기](720-light-drawer-overlay.png) | [열기](720-light-drawer-diff.png) | 611,412 |
| 720 | 라이트 | confirmations | [열기](720-light-confirmations-ref.png) | [열기](720-light-confirmations-before.png) | [열기](720-light-confirmations-app.png) | [열기](720-light-confirmations-overlay.png) | [열기](720-light-confirmations-diff.png) | 2,662,109 |
| 720 | 라이트 | projects | [열기](720-light-projects-ref.png) | [열기](720-light-projects-before.png) | [열기](720-light-projects-app.png) | [열기](720-light-projects-overlay.png) | [열기](720-light-projects-diff.png) | 2,582,905 |
| 720 | 라이트 | menu-bots | [열기](720-light-menu-bots-ref.png) | [열기](720-light-menu-bots-before.png) | [열기](720-light-menu-bots-app.png) | [열기](720-light-menu-bots-overlay.png) | [열기](720-light-menu-bots-diff.png) | 2,180,866 |
| 720 | 다크 | home | [열기](720-dark-home-ref.png) | [열기](720-dark-home-before.png) | [열기](720-dark-home-app.png) | [열기](720-dark-home-overlay.png) | [열기](720-dark-home-diff.png) | 1,639,018 |
| 720 | 다크 | drawer | [열기](720-dark-drawer-ref.png) | [열기](720-dark-drawer-before.png) | [열기](720-dark-drawer-app.png) | [열기](720-dark-drawer-overlay.png) | [열기](720-dark-drawer-diff.png) | 1,121,257 |
| 720 | 다크 | confirmations | [열기](720-dark-confirmations-ref.png) | [열기](720-dark-confirmations-before.png) | [열기](720-dark-confirmations-app.png) | [열기](720-dark-confirmations-overlay.png) | [열기](720-dark-confirmations-diff.png) | 2,764,800 |
| 720 | 다크 | projects | [열기](720-dark-projects-ref.png) | [열기](720-dark-projects-before.png) | [열기](720-dark-projects-app.png) | [열기](720-dark-projects-overlay.png) | [열기](720-dark-projects-diff.png) | 2,764,798 |
| 720 | 다크 | menu-bots | [열기](720-dark-menu-bots-ref.png) | [열기](720-dark-menu-bots-before.png) | [열기](720-dark-menu-bots-app.png) | [열기](720-dark-menu-bots-overlay.png) | [열기](720-dark-menu-bots-diff.png) | 2,764,798 |

## 요소별 경계

dp 기준으로 x, y, 너비, 높이를 기록했다. 서랍은 폭만 기록했다. 기기 시스템 바 높이를 빼지 않았다.

| 화면 | 요소 | 시안 | 실앱 | 차이 |
|---|---|---|---|---|
| compact-light-home | 글 다듬기 | 12.00 / 278.11 / 336.00 / 58.00 | 12.00 / 272.50 / 336.00 / 58.00 | 0.00 / -5.61 / 0.00 / 0.00 |
| compact-light-home | 할 일 정리하기 | 12.00 / 344.11 / 336.00 / 58.00 | 12.00 / 338.50 / 336.00 / 58.00 | 0.00 / -5.61 / 0.00 / 0.00 |
| compact-light-home | 프로젝트 이어가기 | 12.00 / 410.11 / 336.00 / 58.00 | 12.00 / 404.50 / 336.00 / 58.00 | 0.00 / -5.61 / 0.00 / 0.00 |
| compact-light-home | 입력 도구 | 22.00 / 599.20 / 48.00 / 48.00 | 22.00 / 551.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| compact-light-home | 보내기, 입력 필요 | 290.00 / 599.20 / 48.00 / 48.00 | 290.00 / 551.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| compact-light-home | 홈 선택 | 20.00 / 673.20 / 105.33 / 48.80 | 20.00 / 625.00 / 105.00 / 49.00 | 0.00 / -48.20 / -0.33 / 0.20 |
| compact-light-drawer | 패널 폭 | 320.00 | 320.00 | 0.00 |
| compact-dark-home | 글 다듬기 | 12.00 / 278.11 / 336.00 / 58.00 | 12.00 / 272.50 / 336.00 / 58.00 | 0.00 / -5.61 / 0.00 / 0.00 |
| compact-dark-home | 할 일 정리하기 | 12.00 / 344.11 / 336.00 / 58.00 | 12.00 / 338.50 / 336.00 / 58.00 | 0.00 / -5.61 / 0.00 / 0.00 |
| compact-dark-home | 프로젝트 이어가기 | 12.00 / 410.11 / 336.00 / 58.00 | 12.00 / 404.50 / 336.00 / 58.00 | 0.00 / -5.61 / 0.00 / 0.00 |
| compact-dark-home | 입력 도구 | 22.00 / 599.20 / 48.00 / 48.00 | 22.00 / 551.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| compact-dark-home | 보내기, 입력 필요 | 290.00 / 599.20 / 48.00 / 48.00 | 290.00 / 551.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| compact-dark-home | 홈 선택 | 20.00 / 673.20 / 105.33 / 48.80 | 20.00 / 625.00 / 105.00 / 49.00 | 0.00 / -48.20 / -0.33 / 0.20 |
| compact-dark-drawer | 패널 폭 | 320.00 | 320.00 | 0.00 |
| phone-light-home | 글 다듬기 | 12.00 / 331.08 / 366.00 / 58.00 | 12.00 / 331.50 / 366.00 / 58.00 | 0.00 / 0.42 / 0.00 / 0.00 |
| phone-light-home | 할 일 정리하기 | 12.00 / 397.08 / 366.00 / 58.00 | 12.00 / 397.50 / 366.00 / 58.00 | 0.00 / 0.42 / 0.00 / 0.00 |
| phone-light-home | 프로젝트 이어가기 | 12.00 / 463.08 / 366.00 / 58.00 | 12.00 / 463.50 / 366.00 / 58.00 | 0.00 / 0.42 / 0.00 / 0.00 |
| phone-light-home | 입력 도구 | 22.00 / 703.20 / 48.00 / 48.00 | 22.00 / 655.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| phone-light-home | 보내기, 입력 필요 | 320.00 / 703.20 / 48.00 / 48.00 | 320.00 / 655.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| phone-light-home | 홈 선택 | 20.00 / 777.20 / 115.33 / 48.80 | 20.00 / 729.00 / 115.00 / 49.00 | 0.00 / -48.20 / -0.33 / 0.20 |
| phone-light-drawer | 패널 폭 | 336.00 | 336.00 | 0.00 |
| phone-dark-home | 글 다듬기 | 12.00 / 331.08 / 366.00 / 58.00 | 12.00 / 331.50 / 366.00 / 58.00 | 0.00 / 0.42 / 0.00 / 0.00 |
| phone-dark-home | 할 일 정리하기 | 12.00 / 397.08 / 366.00 / 58.00 | 12.00 / 397.50 / 366.00 / 58.00 | 0.00 / 0.42 / 0.00 / 0.00 |
| phone-dark-home | 프로젝트 이어가기 | 12.00 / 463.08 / 366.00 / 58.00 | 12.00 / 463.50 / 366.00 / 58.00 | 0.00 / 0.42 / 0.00 / 0.00 |
| phone-dark-home | 입력 도구 | 22.00 / 703.20 / 48.00 / 48.00 | 22.00 / 655.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| phone-dark-home | 보내기, 입력 필요 | 320.00 / 703.20 / 48.00 / 48.00 | 320.00 / 655.00 / 48.00 / 48.00 | 0.00 / -48.20 / 0.00 / 0.00 |
| phone-dark-home | 홈 선택 | 20.00 / 777.20 / 115.33 / 48.80 | 20.00 / 729.00 / 115.00 / 49.00 | 0.00 / -48.20 / -0.33 / 0.20 |
| phone-dark-drawer | 패널 폭 | 336.00 | 336.00 | 0.00 |
| wide-light-home | 글 다듬기 | 16.00 / 332.22 / 688.00 / 97.95 | 12.00 / 387.00 / 696.00 / 58.00 | -4.00 / 54.78 / 8.00 / -39.95 |
| wide-light-home | 할 일 정리하기 | 16.00 / 438.17 / 688.00 / 97.95 | 12.00 / 453.00 / 696.00 / 58.00 | -4.00 / 14.83 / 8.00 / -39.95 |
| wide-light-home | 프로젝트 이어가기 | 16.00 / 544.12 / 688.00 / 97.95 | 12.00 / 519.00 / 696.00 / 58.00 | -4.00 / -25.12 / 8.00 / -39.95 |
| wide-light-home | 입력 도구 | 28.00 / 819.20 / 48.00 / 48.00 | 22.00 / 759.00 / 48.00 / 48.00 | -6.00 / -60.20 / 0.00 / 0.00 |
| wide-light-home | 보내기, 입력 필요 | 644.00 / 819.20 / 48.00 / 48.00 | 650.00 / 759.00 / 48.00 / 48.00 | 6.00 / -60.20 / 0.00 / 0.00 |
| wide-light-home | 홈 선택 | 20.00 / 893.20 / 225.33 / 48.80 | 20.00 / 833.00 / 168.50 / 49.00 | 0.00 / -60.20 / -56.83 / 0.20 |
| wide-light-drawer | 패널 폭 | 336.00 | 336.00 | 0.00 |
| wide-dark-home | 글 다듬기 | 16.00 / 332.22 / 688.00 / 97.95 | 12.00 / 387.00 / 696.00 / 58.00 | -4.00 / 54.78 / 8.00 / -39.95 |
| wide-dark-home | 할 일 정리하기 | 16.00 / 438.17 / 688.00 / 97.95 | 12.00 / 453.00 / 696.00 / 58.00 | -4.00 / 14.83 / 8.00 / -39.95 |
| wide-dark-home | 프로젝트 이어가기 | 16.00 / 544.12 / 688.00 / 97.95 | 12.00 / 519.00 / 696.00 / 58.00 | -4.00 / -25.12 / 8.00 / -39.95 |
| wide-dark-home | 입력 도구 | 28.00 / 819.20 / 48.00 / 48.00 | 22.00 / 759.00 / 48.00 / 48.00 | -6.00 / -60.20 / 0.00 / 0.00 |
| wide-dark-home | 보내기, 입력 필요 | 644.00 / 819.20 / 48.00 / 48.00 | 650.00 / 759.00 / 48.00 / 48.00 | 6.00 / -60.20 / 0.00 / 0.00 |
| wide-dark-home | 홈 선택 | 20.00 / 893.20 / 225.33 / 48.80 | 20.00 / 833.00 / 168.50 / 49.00 | 0.00 / -60.20 / -56.83 / 0.20 |
| wide-dark-drawer | 패널 폭 | 336.00 | 336.00 | 0.00 |

## 남은 차이

- 720dp에서 세로 탐색 열을 제거했다. 변경 요청에 따라 360·390dp는 하단 3탭, 720dp는 내 봇과 그룹으로 이동하는 봇 탭을 추가한 4탭이다. 720dp 원본 시안은 3탭이다. 실앱은 OS의 하단 안전 여백을 확보하며 시안과 y 위치가 다르다.
- 메뉴의 새 대화·검색과 작업 도구, 시작 카드 아이콘을 변경했다. 추가 작업, 글꼴, 모델 표시, 구독 아이콘 차이가 남는다. 가입 내역이 없는 서버에 예시 사용량을 표시하지 않았다.
- 확인과 프로젝트, 봇은 시안과 데이터 및 화면 구성이 달라 상세 대조가 필요하다. 화면 이동·복귀 통과와 시각 일치 판정은 별도로 기록한다.

[시스템 바와 터치 영역](insets.md)

## 탭과 복귀 검증

세 종류의 화면에서 확인 탭과 프로젝트 탭을 차례로 선택했다. 봇 목록으로 이동한 다음 돌아와 선택 상태가 보존되는지 확인했다. 격리 서버를 끊은 마지막 화면을 포함한다.

| 상태 | 선택 | 결과 |
|---|---|---|
| [compact-dark-confirmations-bots](360-dark-confirmations-bots-app.png) | 대화 | 대화 |
| [compact-dark-confirmations](360-dark-confirmations-app.png) | 확인 | 확인 |
| [compact-dark-drawer](360-dark-drawer-app.png) | 메뉴 | 메뉴 |
| [compact-dark-home](360-dark-home-app.png) | 홈 | 홈 |
| [compact-dark-menu-bots](360-dark-menu-bots-app.png) | 대화 | 대화 |
| [compact-dark-projects-bots](360-dark-projects-bots-app.png) | 대화 | 대화 |
| [compact-dark-projects](360-dark-projects-app.png) | 프로젝트 | 프로젝트 |
| [compact-dark-return-confirmations](360-dark-return-confirmations-app.png) | 확인 | 확인 |
| [compact-dark-return-home](360-dark-return-home-app.png) | 홈 | 홈 |
| [compact-dark-return-projects](360-dark-return-projects-app.png) | 프로젝트 | 프로젝트 |
| [compact-light-confirmations-bots](360-light-confirmations-bots-app.png) | 대화 | 대화 |
| [compact-light-confirmations](360-light-confirmations-app.png) | 확인 | 확인 |
| [compact-light-drawer](360-light-drawer-app.png) | 메뉴 | 메뉴 |
| [compact-light-home](360-light-home-app.png) | 홈 | 홈 |
| [compact-light-menu-bots](360-light-menu-bots-app.png) | 대화 | 대화 |
| [compact-light-projects-bots](360-light-projects-bots-app.png) | 대화 | 대화 |
| [compact-light-projects](360-light-projects-app.png) | 프로젝트 | 프로젝트 |
| [compact-light-return-confirmations](360-light-return-confirmations-app.png) | 확인 | 확인 |
| [compact-light-return-home](360-light-return-home-app.png) | 홈 | 홈 |
| [compact-light-return-projects](360-light-return-projects-app.png) | 프로젝트 | 프로젝트 |
| [offline-dark](offline-dark-app.png) | 연결 실패 | 연결 실패 |
| [phone-dark-confirmations-bots](390-dark-confirmations-bots-app.png) | 대화 | 대화 |
| [phone-dark-confirmations](390-dark-confirmations-app.png) | 확인 | 확인 |
| [phone-dark-drawer](390-dark-drawer-app.png) | 메뉴 | 메뉴 |
| [phone-dark-home](390-dark-home-app.png) | 홈 | 홈 |
| [phone-dark-menu-bots](390-dark-menu-bots-app.png) | 대화 | 대화 |
| [phone-dark-projects-bots](390-dark-projects-bots-app.png) | 대화 | 대화 |
| [phone-dark-projects](390-dark-projects-app.png) | 프로젝트 | 프로젝트 |
| [phone-dark-return-confirmations](390-dark-return-confirmations-app.png) | 확인 | 확인 |
| [phone-dark-return-home](390-dark-return-home-app.png) | 홈 | 홈 |
| [phone-dark-return-projects](390-dark-return-projects-app.png) | 프로젝트 | 프로젝트 |
| [phone-light-confirmations-bots](390-light-confirmations-bots-app.png) | 대화 | 대화 |
| [phone-light-confirmations](390-light-confirmations-app.png) | 확인 | 확인 |
| [phone-light-drawer](390-light-drawer-app.png) | 메뉴 | 메뉴 |
| [phone-light-home](390-light-home-app.png) | 홈 | 홈 |
| [phone-light-menu-bots](390-light-menu-bots-app.png) | 대화 | 대화 |
| [phone-light-projects-bots](390-light-projects-bots-app.png) | 대화 | 대화 |
| [phone-light-projects](390-light-projects-app.png) | 프로젝트 | 프로젝트 |
| [phone-light-return-confirmations](390-light-return-confirmations-app.png) | 확인 | 확인 |
| [phone-light-return-home](390-light-return-home-app.png) | 홈 | 홈 |
| [phone-light-return-projects](390-light-return-projects-app.png) | 프로젝트 | 프로젝트 |
| [wide-dark-confirmations-bots](720-dark-confirmations-bots-app.png) | 대화 | 대화 |
| [wide-dark-confirmations](720-dark-confirmations-app.png) | 확인 | 확인 |
| [wide-dark-drawer](720-dark-drawer-app.png) | 메뉴 | 메뉴 |
| [wide-dark-home](720-dark-home-app.png) | 홈 | 홈 |
| [wide-dark-menu-bots](720-dark-menu-bots-app.png) | 대화 | 대화 |
| [wide-dark-projects-bots](720-dark-projects-bots-app.png) | 대화 | 대화 |
| [wide-dark-projects](720-dark-projects-app.png) | 프로젝트 | 프로젝트 |
| [wide-dark-return-confirmations](720-dark-return-confirmations-app.png) | 확인 | 확인 |
| [wide-dark-return-home](720-dark-return-home-app.png) | 홈 | 홈 |
| [wide-dark-return-projects](720-dark-return-projects-app.png) | 프로젝트 | 프로젝트 |
| [wide-light-confirmations-bots](720-light-confirmations-bots-app.png) | 대화 | 대화 |
| [wide-light-confirmations](720-light-confirmations-app.png) | 확인 | 확인 |
| [wide-light-drawer](720-light-drawer-app.png) | 메뉴 | 메뉴 |
| [wide-light-home](720-light-home-app.png) | 홈 | 홈 |
| [wide-light-menu-bots](720-light-menu-bots-app.png) | 대화 | 대화 |
| [wide-light-projects-bots](720-light-projects-bots-app.png) | 대화 | 대화 |
| [wide-light-projects](720-light-projects-app.png) | 프로젝트 | 프로젝트 |
| [wide-light-return-confirmations](720-light-return-confirmations-app.png) | 확인 | 확인 |
| [wide-light-return-home](720-light-return-home-app.png) | 홈 | 홈 |
| [wide-light-return-projects](720-light-return-projects-app.png) | 프로젝트 | 프로젝트 |

## 최종 커밋과 추가 검증

`754d4072571d9ff573fe764f5c82c2d7c0ca3ee0`에서 관련 단위 시험 18건과 디버그 빌드, Android 시험 코드 컴파일을 통과했다. 기기 동작은 별도 에뮬레이터와 격리한 실서버에서 확인했다.

시스템 바와 앱의 양쪽 가장자리 색상이 다른 화면은 18개 중 8개다. 720dp에서 하단 배경색 차이가 남는다. 360·390dp 라이트 서랍은 상단 오른쪽에서 RGB 채널 값이 1만큼 다르다.

compact-light-drawer, phone-light-drawer, wide-dark-drawer, wide-dark-home, wide-dark-return-home, wide-light-drawer, wide-light-home, wide-light-return-home

## 빠른 메뉴 라이트 화면

프로젝트가 선택되지 않은 상태에서 새 대화·새 작업은 프로젝트를 고르는 화면을 열었다. Diff · PR을 누르면 프로젝트 목록이 나왔다. 실제 변경 내역 열람과 작업 실행은 확인하지 않았다.

| 메뉴 | 열린 화면이나 표시 문구 |
|---|---|
| [새 대화](routes/new.png) | 새 대화 |
| [전체 검색](routes/search.png) | 전체 대화 검색 |
| [최근 대화](routes/recent.png) | 최근 대화 없음 |
| [작업 흐름](routes/workflow.png) | 작업 흐름 · 에이전트 |
| [연결 · 채널](routes/channels.png) | 연결 · 채널 |
| [Diff · PR](routes/changes.png) | 프로젝트 |
| [새 작업](routes/task.png) | 새 작업 |
| [추가 작업](routes/more.png) | 전체 봇 멈춤 |
