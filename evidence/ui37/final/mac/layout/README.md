# Mac 설정·봇 자료 시안 대조 · #1042

기준 코드는 74fa9967b1c7e8f45f71af88c85dff0b38ea263d입니다. 수정본은 701d1fb70fc0af0a73330b87b5f752bdbf13020a입니다.

설정 계정 행을 공통 컴포넌트로 바꿨습니다. 행간은 디자인 토큰의 소수점을 유지합니다. 계정 묶음에 중복되던 간격을 덜어내고 안내 문구 두 곳을 시안에 맞췄습니다. 봇 자료 표와 설정 선택 영역의 위치는 수정 전부터 맞았습니다.

## 1440×900pt · 2배율

| 화면 | 시안 | 수정 전 | 수정 후 | 50% 겹침 | RGB 차이 | 시안과 다른 픽셀 수 변화 |
| --- | --- | --- | --- | --- | --- | ---: |
| 설정 · 라이트 | [보기](reference-settings-light.png) | [보기](before-settings-light.png) | [보기](after-settings-light.png) | [보기](overlay-settings-light.png) | [보기](diff-settings-light.png) | 488,106 → 482,545 |
| 설정 · 다크 | [보기](reference-settings-dark.png) | [보기](before-settings-dark.png) | [보기](after-settings-dark.png) | [보기](overlay-settings-dark.png) | [보기](diff-settings-dark.png) | 489,348 → 483,865 |
| 봇 자료 · 라이트 | [보기](reference-blocks-light.png) | [보기](before-blocks-light.png) | [보기](after-blocks-light.png) | [보기](overlay-blocks-light.png) | [보기](diff-blocks-light.png) | 894,849 → 894,862 |
| 봇 자료 · 다크 | [보기](reference-blocks-dark.png) | [보기](before-blocks-dark.png) | [보기](after-blocks-dark.png) | [보기](overlay-blocks-dark.png) | [보기](diff-blocks-dark.png) | 897,382 → 897,396 |

## 측정 결과와 한계

- [문자 위치](layout.csv)는 26개 표본에서 글자가 시작되는 픽셀을 측정했습니다. 시안 대비 가로와 세로가 각각 최대 0.5pt 다릅니다. 글자 시작점은 글꼴과 가장자리 처리에 따라 달라질 수 있습니다. 모든 글자가 같은 방향으로 움직이지 않아 일괄 오프셋을 넣지 않았습니다.
- 봇 자료 표 제목의 첫 픽셀은 두 테마 모두 Y572pt입니다. 예전 71.5pt 밀림은 현재 기준 코드와 수정본에서 모두 재현되지 않았습니다.
- [설정 선택 배경](selection.csv)은 X210pt에서 Y739.5~781pt입니다. Y750pt에서 X12.5~258pt입니다. 시안과 수정 전후의 단색 영역은 일치합니다. [가장자리의 혼합색](edges.csv)은 시안과 앱에 차이가 있습니다.
- [픽셀 통계](metrics.csv)는 5,184,000픽셀 전체의 RGB를 비교했습니다. 설정은 두 테마 모두 차이가 줄었습니다. 봇 자료는 위치가 같아도 차이 수가 13~14픽셀 늘었습니다. 실행 데이터와 시안의 예시 문구, 앱 셸, 글자 렌더링 등도 비교에 포함됩니다. 전체 화면 픽셀 일치로 판정하지 않습니다.

## 검증 환경

시안은 저장소 design/ui/agentflow/index.html의 Mac base-pref1과 extra-stored-page-blocks입니다. 브라우저에서 외부 요청을 막고 시안을 그대로 캡처했습니다. 앱은 격리 홈과 루프백 실서버를 사용했습니다. 서버에 시험용 계정과 자료를 넣었고 실계정이나 유료 모델을 사용하지 않았습니다. 제품 소스에 화면 전환과 프레임 저장을 위한 계측을 더한 사본을 빌드했습니다. 사용자 입력이나 창 포커스 변경 없이 숨긴 창의 Metal 프레임을 저장했습니다. 배포용 바이너리와 운영체제의 접근성 낭독은 확인하지 않았습니다.

[선별 검사 결과](tests.txt)는 단위 시험 19건과 실서버 시험 1건입니다. 모두 통과했습니다. sh tools/lint-diff.sh --staged도 통과했습니다.

640×640pt 설정 화면도 [라이트](compact-settings-light.png)와 [다크](compact-settings-dark.png)로 캡처했습니다. 이 크기의 별도 시안 대조는 하지 않았습니다.
