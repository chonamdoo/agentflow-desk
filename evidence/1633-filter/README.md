# #1633 iOS 최종 커밋 재검증

**연결 상태 필터는 두 테마에서 통과했다. #1042 시각 승인 조건은 미충족이다.** 같은 커밋에서 홈과 프로젝트 시작도 점검했다.

- 앱 커밋 `4d50ac3fe339c3c82d42d6ed9cf16894eae1cca9`. 별도 복사본의 UI 시험에만 화면 수집 코드를 추가했다.
- 390×844pt (1170×2532px) 전용 시뮬레이터를 만들었다. 로컬 서버에서 미연결 Gmail, 오류 상태 Slack, atlas-api 프로젝트 등 합성 데이터로 검증했다. 외부 로그인이나 모델 호출은 하지 않았다.
- `testR3Accounts` 라이트 30.194초, 다크 31.448초. `testHomeDrawerAndProjectR3` 라이트 28.847초, 다크 28.789초. 총 4회 성공. 로그는 `light2.log`, `dark2.log`, `home-light2.log`, `home-dark2.log`에 남겼다.
- 사용 중인 연결에는 Gmail과 Slack이 모두 없다. 연결 관리에는 두 계정이 나온다. 조치 필요에는 Slack만 나온다. 활성 계정의 실제 동작은 확인하지 않았다.
- 선택 전 홈과 선택 후 프로젝트 시작 모두 기존 홈 카드 3개가 보인다. 프로젝트를 선택하자 키보드가 올라왔다. 하단 탭은 4개다. 드로어에는 내 봇과 그룹이 있다. 이 캡처는 #1193 수정 전 모습이다.
- 서버와 전용 시뮬레이터를 종료했다. 이 검증에 사용한 임시 복사본, 빌드, 시뮬레이터를 삭제했다.

## 실앱 실측

두 테마의 XCUITest 접근성 프레임 실측은 동일했다. 단위는 pt다. 입력창 내부 텍스트 영역을 측정했으므로 외곽선 간 여백은 별도 확인이 필요하다.

| 상태 | 메뉴 열기 | 메뉴 닫기 | 마지막 카드 하단 | 텍스트 영역 상단 |
|---|---|---|---:|---:|
| 홈 | 44×44 | 44×44 | 490.67 | 614 |
| 프로젝트 선택 후 키보드 표시 | — | — | 370.67 | 377.33 |

## 화면별 증거

기준은 `be0bb444a78d6bce3f09f28bcfb61bb273904db7:evidence/ui37/refs/`의 동일 이름 PNG다. 시안과 앱을 390×844로 맞춰 RGB 차이가 있는 픽셀 수를 셌다. 글꼴과 데이터, 상태 표시줄도 포함하므로 결함 수로 환산할 수 없다. 시안과 전체 요소 실측 비교, 승인되지 않은 차이 0건은 확인하지 못했다. 기준을 매칭하지 않은 화면은 —로 표시했다.

| 화면 | 라이트 | 다크 | 라이트 차이 | 다크 차이 |
|---|---|---|---:|---:|
| base-connFix | [보기](iOS-base-connFix-light.png) | [보기](iOS-base-connFix-dark.png) | 328376 | 329133 |
| attention | [보기](iOS-base-attention-light.png) | [보기](iOS-base-attention-dark.png) | — | — |
| base-connManage | [보기](iOS-base-connManage-light.png) | [보기](iOS-base-connManage-dark.png) | 328545 | 329160 |
| management | [보기](iOS-base-management-light.png) | [보기](iOS-base-management-dark.png) | — | — |
| base-usedApps | [보기](iOS-base-usedApps-light.png) | [보기](iOS-base-usedApps-dark.png) | 313082 | 329158 |
| base-hubApps | [보기](iOS-base-hubApps-light.png) | [보기](iOS-base-hubApps-dark.png) | 325209 | 329160 |
| project-new-session | [보기](iOS-project-new-session-light.png) | [보기](iOS-project-new-session-dark.png) | — | — |
| project-overview | [보기](iOS-project-overview-light.png) | [보기](iOS-project-overview-dark.png) | — | — |
| project-list | [보기](iOS-project-list-light.png) | [보기](iOS-project-list-dark.png) | — | — |
| project-start | [보기](iOS-project-start-light.png) | [보기](iOS-project-start-dark.png) | — | — |
| project-picker | [보기](iOS-project-picker-light.png) | [보기](iOS-project-picker-dark.png) | — | — |
| drawer | [보기](iOS-drawer-light.png) | [보기](iOS-drawer-dark.png) | — | — |
| home | [보기](iOS-home-light.png) | [보기](iOS-home-dark.png) | — | — |
