# Mac 설정·자료 시안 대조 · #1716

원본은 3d78606090bf7635de0475d0394ee5d15424274d, 수정본은 e4f64edd0eb04d218f20b62d0163d527c9bfac87입니다. 같은 실서버 조건에서 1440×900pt 화면을 2배율로 저장했습니다.

| 화면 | 시안 | 수정 전 | 수정 후 | 50% 겹침 | RGB 절대차 | 시안과 다른 픽셀 수 |
| --- | --- | --- | --- | --- | --- | ---: |
| 설정 · 라이트 | [보기](reference-settings-light.png) | [보기](before-settings-light.png) | [보기](after-settings-light.png) | [보기](overlay-settings-light.png) | [보기](diff-settings-light.png) | 480,005 → 479,073 |
| 설정 · 다크 | [보기](reference-settings-dark.png) | [보기](before-settings-dark.png) | [보기](after-settings-dark.png) | [보기](overlay-settings-dark.png) | [보기](diff-settings-dark.png) | 481,329 → 510,770 |
| 봇 자료 · 라이트 | [보기](reference-blocks-light.png) | [보기](before-blocks-light.png) | [보기](after-blocks-light.png) | [보기](overlay-blocks-light.png) | [보기](diff-blocks-light.png) | 894,849 → 769,321 |
| 봇 자료 · 다크 | [보기](reference-blocks-dark.png) | [보기](before-blocks-dark.png) | [보기](after-blocks-dark.png) | [보기](overlay-blocks-dark.png) | [보기](diff-blocks-dark.png) | 897,389 → 771,795 |

## 동작 검증

- 설정의 역할별 프로바이더와 모델을 목록에서 직접 고릅니다. 사이드바 하단은 설정, 대화 기록 검색, 추가 작업 순서입니다. 추가 작업 안에 웹 열기와 테마 전환을 유지했습니다.
- [1440pt 동작 기록](off-roles.txt)과 [640pt 동작 기록](small-roles.txt)에서 Enter와 Space로 목록을 열었습니다. 방향키로 선택 후 서버 /api/snapshot을 다시 읽어 총괄 역할이 Claude로 변경되고 기본값 auto로 돌아오는지 확인했습니다. [열림](off-role-picker-light.png) · [이동](off-role-next-dark.png) · [선택](off-role-selected-light.png) · [Esc 닫기](off-role-closed-dark.png) · [640pt 라이트](small-role-picker-light.png) · [640pt 다크](small-role-picker-dark.png)
- [선별 시험](tests.txt)은 메뉴 이동, 사라진 선택지, 프로바이더·모델 선택, 설정·슬라이드, 아이콘과 실서버의 구독 목록과 저장 자료 순서를 확인했습니다.
- 선택 영역은 [양 테마에서 X210pt, Y739.5~781pt](selection.csv)입니다. [글자 측정표](layout.csv)의 26개 표본은 축별 최대 0.5pt 차이입니다. 슬라이드 이동 줄을 제목 안으로 옮긴 후 표 제목을 기준으로 다시 측정했습니다. 두 테마에서 표 제목 Y572pt는 시안과 같습니다.

## 남은 차이와 검증 한계

[전체 픽셀 비교](metrics.csv)는 RGB 1단계 차이도 포함합니다. 5,184,000픽셀 전체가 일치하지 않습니다. 왼쪽 열·상단 앱 셸, 설치 및 계정 상태, 계정 관리 펼침 화살표, 자료 더보기 아이콘은 시안과 차이가 있습니다. 차트는 실제 값과 최댓값 비율을 사용합니다.

시안은 저장소 design/ui/agentflow/index.html의 Mac base-pref1·extra-stored-page-blocks입니다. 앱은 원본 소스의 계측 사본에서 비표시 GPUI 창의 Metal 프레임을 기록했습니다. 키 입력은 이 창에만 내부 이벤트로 전달했습니다. 운영체제의 창 가장자리, VoiceOver, 실제 포인터 동작은 미검증입니다.

임시 홈에 격리된 로컬 실서버를 띄웠습니다. 실계정과 모델 호출을 사용하지 않았습니다. 등록 목록에는 모델 자체가 없는 프로바이더도 있습니다. 구체 모델과 추론 강도 매핑은 단위 시험으로 확인했습니다.

[구독 메뉴 키보드 검증](subscriptions.txt)에서 전체 및 개별 보기의 초점 순환, 닫기와 보고서 이동을 확인했습니다.

## 접힌 도구의 접근성 확인

- 계정 관리의 [제목 초점](off-account-focus-dark.png)에서 Enter로 [펼치고](off-account-open-dark.png), Space로 [접은 뒤](off-account-closed-light.png) 다시 [펼쳤습니다](off-account-open-light.png). [키 기록](862-keys.txt)
- 자료 더보기 [라이트](off-more-light.png)에서 방향키와 Enter로 [두 번째 장](off-next-light.png)을 열었습니다. [다크](off-more-dark.png)에서 방향키와 Space로 [첫 장](off-previous-dark.png)을 보고, 더보기에서 [자료 목록](off-library-dark.png)으로 돌아왔습니다. [키 기록](1496-keys.txt)
