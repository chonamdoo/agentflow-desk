# Android 시작 화면과 메뉴

제품 d38da1fca · Android API 34 · 320dpi · 격리 실서버 · 한국어

최신 index.html의 Android d-start에서 앱 화면과 메뉴를 라이트·다크로 열었다. 브라우저와 에뮬레이터를 모두 2배로 촬영했다. 합성 프로젝트를 연결했고 모델을 호출하지 않았다. 이전은 #1695의 360dp 홈과 메뉴다. 390dp는 중간 커밋 fb92b4147을 사용한다.

픽셀 차이는 시스템 바와 글자, 예시 계정, 실제 합성 데이터를 포함한다. 크기 조정과 마스킹 없이 전체 RGB 값의 절대 차이를 계산했다. 겹침은 원본을 절반씩 혼합했다.

| 폭 | 테마 | 화면 | 시안 | 이전 | 실앱 | 겹침 | 차이 | 달라진 픽셀 |
|---|---|---|---|---|---|---|---|---|
| 360 | 라이트 | home | [열기](360-light-home-ref.png) | [열기](360-light-home-before.png) | [열기](360-light-home-app.png) | [열기](360-light-home-overlay.png) | [열기](360-light-home-diff.png) | 255,426 |
| 360 | 라이트 | drawer | [열기](360-light-drawer-ref.png) | [열기](360-light-drawer-before.png) | [열기](360-light-drawer-app.png) | [열기](360-light-drawer-overlay.png) | [열기](360-light-drawer-diff.png) | 246,568 |
| 360 | 라이트 | confirmations | [열기](360-light-confirmations-ref.png) | [열기](360-light-confirmations-before.png) | [열기](360-light-confirmations-app.png) | [열기](360-light-confirmations-overlay.png) | [열기](360-light-confirmations-diff.png) | 975,753 |
| 360 | 라이트 | projects | [열기](360-light-projects-ref.png) | [열기](360-light-projects-before.png) | [열기](360-light-projects-app.png) | [열기](360-light-projects-overlay.png) | [열기](360-light-projects-diff.png) | 848,300 |
| 360 | 라이트 | menu-bots | [열기](360-light-menu-bots-ref.png) | [열기](360-light-menu-bots-before.png) | [열기](360-light-menu-bots-app.png) | [열기](360-light-menu-bots-overlay.png) | [열기](360-light-menu-bots-diff.png) | 792,549 |
| 360 | 다크 | home | [열기](360-dark-home-ref.png) | [열기](360-dark-home-before.png) | [열기](360-dark-home-app.png) | [열기](360-dark-home-overlay.png) | [열기](360-dark-home-diff.png) | 598,974 |
| 360 | 다크 | drawer | [열기](360-dark-drawer-ref.png) | [열기](360-dark-drawer-before.png) | [열기](360-dark-drawer-app.png) | [열기](360-dark-drawer-overlay.png) | [열기](360-dark-drawer-diff.png) | 213,471 |
| 360 | 다크 | confirmations | [열기](360-dark-confirmations-ref.png) | [열기](360-dark-confirmations-before.png) | [열기](360-dark-confirmations-app.png) | [열기](360-dark-confirmations-overlay.png) | [열기](360-dark-confirmations-diff.png) | 1,065,598 |
| 360 | 다크 | projects | [열기](360-dark-projects-ref.png) | [열기](360-dark-projects-before.png) | [열기](360-dark-projects-app.png) | [열기](360-dark-projects-overlay.png) | [열기](360-dark-projects-diff.png) | 1,065,595 |
| 360 | 다크 | menu-bots | [열기](360-dark-menu-bots-ref.png) | [열기](360-dark-menu-bots-before.png) | [열기](360-dark-menu-bots-app.png) | [열기](360-dark-menu-bots-overlay.png) | [열기](360-dark-menu-bots-diff.png) | 1,065,600 |
| 390 | 라이트 | home | [열기](390-light-home-ref.png) | [열기](390-light-home-before.png) | [열기](390-light-home-app.png) | [열기](390-light-home-overlay.png) | [열기](390-light-home-diff.png) | 255,196 |
| 390 | 라이트 | drawer | [열기](390-light-drawer-ref.png) | [열기](390-light-drawer-before.png) | [열기](390-light-drawer-app.png) | [열기](390-light-drawer-overlay.png) | [열기](390-light-drawer-diff.png) | 348,923 |
| 390 | 라이트 | confirmations | [열기](390-light-confirmations-ref.png) | [열기](390-light-confirmations-before.png) | [열기](390-light-confirmations-app.png) | [열기](390-light-confirmations-overlay.png) | [열기](390-light-confirmations-diff.png) | 1,208,946 |
| 390 | 라이트 | projects | [열기](390-light-projects-ref.png) | [열기](390-light-projects-before.png) | [열기](390-light-projects-app.png) | [열기](390-light-projects-overlay.png) | [열기](390-light-projects-diff.png) | 1,087,683 |
| 390 | 라이트 | menu-bots | [열기](390-light-menu-bots-ref.png) | [열기](390-light-menu-bots-before.png) | [열기](390-light-menu-bots-app.png) | [열기](390-light-menu-bots-overlay.png) | [열기](390-light-menu-bots-diff.png) | 1,031,481 |
| 390 | 다크 | home | [열기](390-dark-home-ref.png) | [열기](390-dark-home-before.png) | [열기](390-dark-home-app.png) | [열기](390-dark-home-overlay.png) | [열기](390-dark-home-diff.png) | 621,347 |
| 390 | 다크 | drawer | [열기](390-dark-drawer-ref.png) | [열기](390-dark-drawer-before.png) | [열기](390-dark-drawer-app.png) | [열기](390-dark-drawer-overlay.png) | [열기](390-dark-drawer-diff.png) | 303,787 |
| 390 | 다크 | confirmations | [열기](390-dark-confirmations-ref.png) | [열기](390-dark-confirmations-before.png) | [열기](390-dark-confirmations-app.png) | [열기](390-dark-confirmations-overlay.png) | [열기](390-dark-confirmations-diff.png) | 1,316,638 |
| 390 | 다크 | projects | [열기](390-dark-projects-ref.png) | [열기](390-dark-projects-before.png) | [열기](390-dark-projects-app.png) | [열기](390-dark-projects-overlay.png) | [열기](390-dark-projects-diff.png) | 1,316,638 |
| 390 | 다크 | menu-bots | [열기](390-dark-menu-bots-ref.png) | [열기](390-dark-menu-bots-before.png) | [열기](390-dark-menu-bots-app.png) | [열기](390-dark-menu-bots-overlay.png) | [열기](390-dark-menu-bots-diff.png) | 1,316,640 |
| 720 | 라이트 | home | [열기](720-light-home-ref.png) | [열기](720-light-home-before.png) | [열기](720-light-home-app.png) | [열기](720-light-home-overlay.png) | [열기](720-light-home-diff.png) | 1,123,051 |
| 720 | 라이트 | drawer | [열기](720-light-drawer-ref.png) | [열기](720-light-drawer-before.png) | [열기](720-light-drawer-app.png) | [열기](720-light-drawer-overlay.png) | [열기](720-light-drawer-diff.png) | 610,430 |
| 720 | 라이트 | confirmations | [열기](720-light-confirmations-ref.png) | [열기](720-light-confirmations-before.png) | [열기](720-light-confirmations-app.png) | [열기](720-light-confirmations-overlay.png) | [열기](720-light-confirmations-diff.png) | 2,666,821 |
| 720 | 라이트 | projects | [열기](720-light-projects-ref.png) | [열기](720-light-projects-before.png) | [열기](720-light-projects-app.png) | [열기](720-light-projects-overlay.png) | [열기](720-light-projects-diff.png) | 2,204,380 |
| 720 | 라이트 | menu-bots | [열기](720-light-menu-bots-ref.png) | [열기](720-light-menu-bots-before.png) | [열기](720-light-menu-bots-app.png) | [열기](720-light-menu-bots-overlay.png) | [열기](720-light-menu-bots-diff.png) | 2,145,806 |
| 720 | 다크 | home | [열기](720-dark-home-ref.png) | [열기](720-dark-home-before.png) | [열기](720-dark-home-app.png) | [열기](720-dark-home-overlay.png) | [열기](720-dark-home-diff.png) | 1,467,289 |
| 720 | 다크 | drawer | [열기](720-dark-drawer-ref.png) | [열기](720-dark-drawer-before.png) | [열기](720-dark-drawer-app.png) | [열기](720-dark-drawer-overlay.png) | [열기](720-dark-drawer-diff.png) | 1,106,016 |
| 720 | 다크 | confirmations | [열기](720-dark-confirmations-ref.png) | [열기](720-dark-confirmations-before.png) | [열기](720-dark-confirmations-app.png) | [열기](720-dark-confirmations-overlay.png) | [열기](720-dark-confirmations-diff.png) | 2,764,800 |
| 720 | 다크 | projects | [열기](720-dark-projects-ref.png) | [열기](720-dark-projects-before.png) | [열기](720-dark-projects-app.png) | [열기](720-dark-projects-overlay.png) | [열기](720-dark-projects-diff.png) | 2,666,704 |
| 720 | 다크 | menu-bots | [열기](720-dark-menu-bots-ref.png) | [열기](720-dark-menu-bots-before.png) | [열기](720-dark-menu-bots-app.png) | [열기](720-dark-menu-bots-overlay.png) | [열기](720-dark-menu-bots-diff.png) | 2,764,800 |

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
| wide-light-home | 글 다듬기 | 16.00 / 332.22 / 688.00 / 97.95 | 92.00 / 423.50 / 616.00 / 58.00 | 76.00 / 91.28 / -72.00 / -39.95 |
| wide-light-home | 할 일 정리하기 | 16.00 / 438.17 / 688.00 / 97.95 | 92.00 / 489.50 / 616.00 / 58.00 | 76.00 / 51.33 / -72.00 / -39.95 |
| wide-light-home | 프로젝트 이어가기 | 16.00 / 544.12 / 688.00 / 97.95 | 92.00 / 555.50 / 616.00 / 58.00 | 76.00 / 11.38 / -72.00 / -39.95 |
| wide-light-home | 입력 도구 | 28.00 / 819.20 / 48.00 / 48.00 | 102.00 / 832.00 / 48.00 / 48.00 | 74.00 / 12.80 / 0.00 / 0.00 |
| wide-light-home | 보내기, 입력 필요 | 644.00 / 819.20 / 48.00 / 48.00 | 650.00 / 832.00 / 48.00 / 48.00 | 6.00 / 12.80 / 0.00 / 0.00 |
| wide-light-home | 홈 선택 | 20.00 / 893.20 / 225.33 / 48.80 | 0.00 / 28.00 / 80.00 / 56.00 | -20.00 / -865.20 / -145.33 / 7.20 |
| wide-light-drawer | 패널 폭 | 336.00 | 336.00 | 0.00 |
| wide-dark-home | 글 다듬기 | 16.00 / 332.22 / 688.00 / 97.95 | 92.00 / 423.50 / 616.00 / 58.00 | 76.00 / 91.28 / -72.00 / -39.95 |
| wide-dark-home | 할 일 정리하기 | 16.00 / 438.17 / 688.00 / 97.95 | 92.00 / 489.50 / 616.00 / 58.00 | 76.00 / 51.33 / -72.00 / -39.95 |
| wide-dark-home | 프로젝트 이어가기 | 16.00 / 544.12 / 688.00 / 97.95 | 92.00 / 555.50 / 616.00 / 58.00 | 76.00 / 11.38 / -72.00 / -39.95 |
| wide-dark-home | 입력 도구 | 28.00 / 819.20 / 48.00 / 48.00 | 102.00 / 832.00 / 48.00 / 48.00 | 74.00 / 12.80 / 0.00 / 0.00 |
| wide-dark-home | 보내기, 입력 필요 | 644.00 / 819.20 / 48.00 / 48.00 | 650.00 / 832.00 / 48.00 / 48.00 | 6.00 / 12.80 / 0.00 / 0.00 |
| wide-dark-home | 홈 선택 | 20.00 / 893.20 / 225.33 / 48.80 | 0.00 / 28.00 / 80.00 / 56.00 | -20.00 / -865.20 / -145.33 / 7.20 |
| wide-dark-drawer | 패널 폭 | 336.00 | 336.00 | 0.00 |

## 남은 차이

- 720dp에서 앱은 태블릿 탐색 열을 사용한다. 시안은 아직 하단 탭이다.
- 시작 카드 아이콘, 모델 표시, 기본 메뉴의 첫 동작과 도구 목록, 구독 아이콘이 다르다. 가입 내역이 없는 서버에 예시 사용량을 표시하지 않았다.
- 확인과 프로젝트, 봇은 시안과 데이터 및 화면 구성이 달라 상세 대조가 필요하다. 화면 이동·복귀 통과와 시각 일치 판정은 별도로 기록한다.

[시스템 바와 터치 영역](insets.md) · [공통 토큰 대조](tokens.md)

## 이동과 복귀

홈과 두 탭에서 봇으로 이동한 뒤 원래 탭으로 돌아오는지 선택 영역과 글자 위치로 판정했다. 마지막에는 서버를 끊어 연결 실패 상태를 확인했다.

| 화면 | 기대 | 결과 | 선택 크기 dp |
|---|---|---|---|
| [compact-dark-confirmations-bots](360-dark-confirmations-bots-app.png) | 대화 | 대화 | 48x48 |
| [compact-dark-confirmations](360-dark-confirmations-app.png) | 확인 | 확인 | 105.5x49 |
| [compact-dark-drawer](360-dark-drawer-app.png) | 메뉴 | 메뉴 |  |
| [compact-dark-home](360-dark-home-app.png) | 홈 | 홈 | 105x49 |
| [compact-dark-menu-bots](360-dark-menu-bots-app.png) | 대화 | 대화 | 48x48 |
| [compact-dark-projects-bots](360-dark-projects-bots-app.png) | 대화 | 대화 | 48x48 |
| [compact-dark-projects](360-dark-projects-app.png) | 프로젝트 | 프로젝트 | 105.5x49 |
| [compact-dark-return-confirmations](360-dark-return-confirmations-app.png) | 확인 | 확인 | 105.5x49 |
| [compact-dark-return-home](360-dark-return-home-app.png) | 홈 | 홈 | 105x49 |
| [compact-dark-return-projects](360-dark-return-projects-app.png) | 프로젝트 | 프로젝트 | 105.5x49 |
| [compact-light-confirmations-bots](360-light-confirmations-bots-app.png) | 대화 | 대화 | 48x48 |
| [compact-light-confirmations](360-light-confirmations-app.png) | 확인 | 확인 | 105.5x49 |
| [compact-light-drawer](360-light-drawer-app.png) | 메뉴 | 메뉴 |  |
| [compact-light-home](360-light-home-app.png) | 홈 | 홈 | 105x49 |
| [compact-light-menu-bots](360-light-menu-bots-app.png) | 대화 | 대화 | 48x48 |
| [compact-light-projects-bots](360-light-projects-bots-app.png) | 대화 | 대화 | 48x48 |
| [compact-light-projects](360-light-projects-app.png) | 프로젝트 | 프로젝트 | 105.5x49 |
| [compact-light-return-confirmations](360-light-return-confirmations-app.png) | 확인 | 확인 | 105.5x49 |
| [compact-light-return-home](360-light-return-home-app.png) | 홈 | 홈 | 105x49 |
| [compact-light-return-projects](360-light-return-projects-app.png) | 프로젝트 | 프로젝트 | 105.5x49 |
| [offline-dark](offline-dark-app.png) | 연결 실패 | 연결 실패 |  |
| [phone-dark-confirmations-bots](390-dark-confirmations-bots-app.png) | 대화 | 대화 | 48x48 |
| [phone-dark-confirmations](390-dark-confirmations-app.png) | 확인 | 확인 | 115.5x49 |
| [phone-dark-drawer](390-dark-drawer-app.png) | 메뉴 | 메뉴 |  |
| [phone-dark-home](390-dark-home-app.png) | 홈 | 홈 | 115x49 |
| [phone-dark-menu-bots](390-dark-menu-bots-app.png) | 대화 | 대화 | 48x48 |
| [phone-dark-projects-bots](390-dark-projects-bots-app.png) | 대화 | 대화 | 48x48 |
| [phone-dark-projects](390-dark-projects-app.png) | 프로젝트 | 프로젝트 | 115.5x49 |
| [phone-dark-return-confirmations](390-dark-return-confirmations-app.png) | 확인 | 확인 | 115.5x49 |
| [phone-dark-return-home](390-dark-return-home-app.png) | 홈 | 홈 | 115x49 |
| [phone-dark-return-projects](390-dark-return-projects-app.png) | 프로젝트 | 프로젝트 | 115.5x49 |
| [phone-light-confirmations-bots](390-light-confirmations-bots-app.png) | 대화 | 대화 | 48x48 |
| [phone-light-confirmations](390-light-confirmations-app.png) | 확인 | 확인 | 115.5x49 |
| [phone-light-drawer](390-light-drawer-app.png) | 메뉴 | 메뉴 |  |
| [phone-light-home](390-light-home-app.png) | 홈 | 홈 | 115x49 |
| [phone-light-menu-bots](390-light-menu-bots-app.png) | 대화 | 대화 | 48x48 |
| [phone-light-projects-bots](390-light-projects-bots-app.png) | 대화 | 대화 | 48x48 |
| [phone-light-projects](390-light-projects-app.png) | 프로젝트 | 프로젝트 | 115.5x49 |
| [phone-light-return-confirmations](390-light-return-confirmations-app.png) | 확인 | 확인 | 115.5x49 |
| [phone-light-return-home](390-light-return-home-app.png) | 홈 | 홈 | 115x49 |
| [phone-light-return-projects](390-light-return-projects-app.png) | 프로젝트 | 프로젝트 | 115.5x49 |
| [wide-dark-confirmations-bots](720-dark-confirmations-bots-app.png) | 대화 | 대화 | 48x48 |
| [wide-dark-confirmations](720-dark-confirmations-app.png) | 확인 | 확인 | 80x56 |
| [wide-dark-drawer](720-dark-drawer-app.png) | 메뉴 | 메뉴 |  |
| [wide-dark-home](720-dark-home-app.png) | 홈 | 홈 | 80x56 |
| [wide-dark-menu-bots](720-dark-menu-bots-app.png) | 대화 | 대화 | 48x48 |
| [wide-dark-projects-bots](720-dark-projects-bots-app.png) | 대화 | 대화 | 48x48 |
| [wide-dark-projects](720-dark-projects-app.png) | 프로젝트 | 프로젝트 | 80x56 |
| [wide-dark-return-confirmations](720-dark-return-confirmations-app.png) | 확인 | 확인 | 80x56 |
| [wide-dark-return-home](720-dark-return-home-app.png) | 홈 | 홈 | 80x56 |
| [wide-dark-return-projects](720-dark-return-projects-app.png) | 프로젝트 | 프로젝트 | 80x56 |
| [wide-light-confirmations-bots](720-light-confirmations-bots-app.png) | 대화 | 대화 | 48x48 |
| [wide-light-confirmations](720-light-confirmations-app.png) | 확인 | 확인 | 80x56 |
| [wide-light-drawer](720-light-drawer-app.png) | 메뉴 | 메뉴 |  |
| [wide-light-home](720-light-home-app.png) | 홈 | 홈 | 80x56 |
| [wide-light-menu-bots](720-light-menu-bots-app.png) | 대화 | 대화 | 48x48 |
| [wide-light-projects-bots](720-light-projects-bots-app.png) | 대화 | 대화 | 48x48 |
| [wide-light-projects](720-light-projects-app.png) | 프로젝트 | 프로젝트 | 80x56 |
| [wide-light-return-confirmations](720-light-return-confirmations-app.png) | 확인 | 확인 | 80x56 |
| [wide-light-return-home](720-light-return-home-app.png) | 홈 | 홈 | 80x56 |
| [wide-light-return-projects](720-light-return-projects-app.png) | 프로젝트 | 프로젝트 | 80x56 |
