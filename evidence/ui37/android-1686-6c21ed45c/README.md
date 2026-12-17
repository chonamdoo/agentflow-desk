# Android #1686 · 서랍 배경·폭·안전 여백

**세로 360dp에서 서랍 폭 300dp, 양 테마 배경색, 목록 필터 좌우 간격, 닫기 영역 오른쪽 여백이 시안과 같습니다.** 필터 높이와 헤더·목록·하단 구성은 다릅니다. #1042의 전체 일치를 증명하지 않습니다.

- 시안은 [origin/main b53241c9c의 HTML 원본](https://github.com/chonamdoo/agentflow-desk/blob/b53241c9cdd4dc0f0c44c1168fabc93aada078a1/design/ui/agentflow/index.html)입니다. 로컬 URL 뒤에 `?screen=base-menu&device=Android&theme=light&embed`를 붙였습니다. 다크는 `theme=dark`입니다. 공식 시안 트리에 독립된 메뉴 JPG가 없어 HTML 렌더만 썼습니다.
- 원본을 변경하지 않고 네트워크를 차단한 headless Chrome에서 한국어, DPR 2, 세로 360×740과 가로 740×360을 직접 렌더링했습니다. HTML 내 프레임의 실제 너비·높이·DPR과 요소별 계산 스타일은 각 exact-*.json에 있습니다.
- 시안 트리 SHA는 `10f16224bff6c3b8eb6704fc30c706b2dde1a730`입니다. 실앱은 `94f5ece831148c2cb5cc7fbc7d069404309a58d6`에서 #1686을 적용해 빌드했습니다. [빌드 및 상태별 기록](verification-r2.md) · [로컬 시험 30개](r2-tests.txt) · [실서버 시험](instrumentation-summary.txt)
- 실앱은 연결된 테스트 서버의 빠른 이동 메뉴, HTML은 프로젝트 24개가 들어 있는 예시 메뉴입니다. 글꼴, 데이터, 키보드 초점, OS 표시줄은 같은 조건으로 볼 수 없습니다. 가로에서는 시안이 (165, 15) 위치의 410×330 가상 기기를 표시합니다. 가로 비교는 진단용입니다.

- 실측 당시 소스와 [최종 커밋 `6c21ed45c1ee751e21a8c69da2b01c94ce3a61c5`](https://github.com/chonamdoo/agentflow-desk/commit/6c21ed45c1ee751e21a8c69da2b01c94ce3a61c5)의 전체 변경분이 바이트 단위로 같습니다. APK는 실측 때와 같은 SHA-256 `43eee52c544c53bb16b028c89c04c9b30a90bca8cc327cb0c1ece2d21becc72a`입니다.
- [원본 47장과 개별 해시 확인](captures.md) · [전체 해시](SHA256SUMS)

## 전체 화면

| 상태 | 원본 렌더 | 실앱 원본 | 50% 겹침 | 절대 차이 | RGB 중 한 채널 이상 다른 픽셀 |
|---|---|---|---|---|---|
| gestural-light-open | [시안](exact-portrait-light.png) | [앱](gestural-light-open.png) | [겹침](gestural-light-open-overlay.png) | [차이](gestural-light-open-diff.png) | 371351 / 1065600 (34.84901%) |
| gestural-dark-open | [시안](exact-portrait-dark.png) | [앱](gestural-dark-open.png) | [겹침](gestural-dark-open-overlay.png) | [차이](gestural-dark-open-diff.png) | 412069 / 1065600 (38.67014%) |
| threebutton-light-open | [시안](exact-portrait-light.png) | [앱](threebutton-light-open.png) | [겹침](threebutton-light-open-overlay.png) | [차이](threebutton-light-open-diff.png) | 369262 / 1065600 (34.65297%) |
| threebutton-dark-open | [시안](exact-portrait-dark.png) | [앱](threebutton-dark-open.png) | [겹침](threebutton-dark-open-overlay.png) | [차이](threebutton-dark-open-diff.png) | 410108 / 1065600 (38.48611%) |
| landscape-light-open | [시안](exact-landscape-light.png) | [앱](landscape-light-open.png) | [겹침](landscape-light-open-overlay.png) | [차이](landscape-light-open-diff.png) | 939208 / 1065600 (88.13889%) |
| landscape-dark-open | [시안](exact-landscape-dark.png) | [앱](landscape-dark-open.png) | [겹침](landscape-dark-open-overlay.png) | [차이](landscape-dark-open-diff.png) | 957061 / 1065600 (89.81428%) |


각 원본의 좌측 상단을 기준으로 정렬했습니다. 겹침은 채널별 산술평균을 반올림하고 차이는 절댓값을 그대로 썼습니다. 자르기·크기 조정·마스킹·임계값을 적용하지 않았습니다. 픽셀 차이율은 배경색만 달라도 높아집니다. 기능 실패율로 해석할 수 없습니다.

## 시스템 영역

| 실앱 조건 | 상태 표시줄 | 내비게이션 | 패널 폭 | 닫기 터치 시작 y | 마지막 조작 영역 끝 y |
|---|---|---|---:|---:|---:|
| 세로 제스처 | y 0–24 | y 716–740 | 300 | 24 | 716 |
| 세로 3버튼 | y 0–24 | y 692–740 | 300 | 24 | 692 |
| 가로 3버튼 | y 0–24 | x 692–740 | 300 | 24 | 360 |


## 시안과의 차이

| 항목 | 시안 세로 | 실앱 세로 | 판정 |
|---|---:|---:|---|
| 패널 폭 | 300 | 300 | 기존 320에서 20dp 축소 |
| 배경 라이트 · 다크 | #F6F8FB · #161C26 | #F6F8FB · #161C26 | 6개 화면에서 구분선 안쪽 네 모서리 일치 |
| 필터 폭 | 279 | 279 | 좌우 10 · 11dp 일치 |
| 닫기 터치 오른쪽 여백 | 21 | 21 | 우측 구분선 1dp 포함 |
| 닫기 터치 크기 | 44×44 | 48×48 | Android 터치 영역 유지 |
| 필터 y · 높이 | 68 · 46 | 72 · 57 | 4dp 아래, 11dp 높음 |

- 패널은 가로에서도 300dp입니다. 닫기 터치 영역은 상태 표시줄 다음부터 시작합니다. [실측 120건](geometry.csv) · [픽셀 차이 38건](pixel-difference.csv) · [모서리 24개](corners.csv) · [상태별 실측 47건](measurements.csv)
- 패널 바깥 가림막은 시안과 다릅니다. 실앱은 시스템 아이콘 대비를 유지해 바깥 상태 표시줄 배경이 라이트 #D1D2D5, 다크 #020305입니다. 가로 내비게이션 대비는 3.798 및 20.6328입니다. [가로](nav-icons.csv) · [세로](nav-portrait.csv) · [배터리](battery.csv)
- 실서버에서 서랍의 닫기 터치 영역 48×48dp와 Escape 닫기를 시험했습니다. 서랍을 연 채 세로에서 가로로 회전하고 복귀했습니다. 입력기 위 전송 여백은 16dp입니다. 2버튼 내비게이션 및 물리 기기는 미검증입니다.
- 제스처 모드에서는 첫 화면의 기기 연결 행 일부가 스크롤 경계에서 잘립니다. 스크롤하면 마지막 행 전체가 나타납니다. [라이트](gestural-light-scrolled.png) · [다크](gestural-dark-scrolled.png)
- Android 접근성 트리에 마지막 행의 클릭 부모 범위가 스크롤 영역보다 크게 보고됩니다. 세로 제스처에서는 y 1178–1274px, 실제 표시 영역은 y 1238px에서 끝나고 설정은 y 1240px부터 시작합니다. 서버 종료 뒤 오프라인에서 (150,1250)px을 눌러 [설정 진입을 확인했습니다](touch.txt). 화면 낭독기 초점 순서는 미검증입니다.
- 헤더와 3탭·목록 구성은 #1679, 사용량 내용은 #1669에서 다룹니다. 여기에 사용한 실앱은 두 변경을 포함하지 않습니다.
