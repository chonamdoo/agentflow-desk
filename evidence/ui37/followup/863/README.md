# Android #863 실앱 검증

코드 `8484a47c969576664e1e0a7f69f5e184b7d863ff`를 사용했다. 디버그 APK의 SHA-256은 `027b61d9478c680b3069ff1bdeb30e4eefdc32405b95462afda9c0ce79fb0c98`이다. 격리 서버에 합성 계정과 프로젝트를 만들고 전용 Android API 34 에뮬레이터 한 대에서 두 화면 크기를 확인했다. 외부 계정이나 유료 모델을 호출하지 않았다.

## 설정과 탭 복원

| 화면 | 확인 탭 | 설정 목록 | 모델 · 계정 | 목록 복귀 | 확인 복귀 |
|---|---|---|---|---|---|
| 360×740dp 라이트 | [보기](phone-light-before.png) | [보기](phone-light-index.png) | [보기](phone-light-detail.png) | [보기](phone-light-back.png) | [보기](phone-light-exit.png) |
| 360×740dp 다크 | [보기](phone-dark-before.png) | [보기](phone-dark-index.png) | [보기](phone-dark-detail.png) | [보기](phone-dark-back.png) | [보기](phone-dark-exit.png) |
| 720×960dp 라이트 | [보기](tablet-light-before.png) | [보기](tablet-light-index.png) | [보기](tablet-light-detail.png) | [보기](tablet-light-back.png) | [보기](tablet-light-exit.png) |
| 720×960dp 다크 | [보기](tablet-dark-before.png) | [보기](tablet-dark-index.png) | [보기](tablet-dark-detail.png) | [보기](tablet-dark-back.png) | [보기](tablet-dark-exit.png) |

- [20개 장면 실측표](measurements.csv)에서 설정 목록과 상세는 앱 탭이 0개다. 휴대폰은 홈·확인·프로젝트 3개, 태블릿 크기는 봇까지 4개다. 설정을 종료하면 확인 탭 선택과 본문이 돌아온다.
- 라이트는 시스템 뒤로가기로 상세에서 목록으로, 상단 화살표로 목록에서 확인 탭으로 돌아왔다. 다크는 순서를 반대로 했다. 각 단계는 한 번만 눌렀다.
- UI 계층에서 탭의 선택 영역이 확인 글자를 포함하는지 검사했다. 설정 진입 전과 복귀 후 본문 글자를 대조했다. 시스템 창의 인셋은 휴대폰에서 위 24dp·아래 48dp, 태블릿 크기에서 위 24dp·아래 60dp로 유지됐다. 하단 시스템 내비게이션은 3버튼 모드였다.

## 동일 해상도 시안 대조

| 화면 | 테마 | 시안 | 앱 | 겹치기 | 차이 |
|---|---|---|---|---|---|
| base-think | light | [보기](think-light-ref.png) | [보기](think-light-app.png) | [보기](think-light-overlay.png) | [보기](think-light-diff.png) |
| base-think | dark | [보기](think-dark-ref.png) | [보기](think-dark-app.png) | [보기](think-dark-overlay.png) | [보기](think-dark-diff.png) |
| base-diff3 | light | [보기](diff3-light-ref.png) | [보기](diff3-light-app.png) | [보기](diff3-light-overlay.png) | [보기](diff3-light-diff.png) |
| base-diff3 | dark | [보기](diff3-dark-ref.png) | [보기](diff3-dark-app.png) | [보기](diff3-dark-overlay.png) | [보기](diff3-dark-diff.png) |
| base-pref1 | light | [보기](pref1-light-ref.png) | [보기](pref1-light-app.png) | [보기](pref1-light-overlay.png) | [보기](pref1-light-diff.png) |
| base-pref1 | dark | [보기](pref1-dark-ref.png) | [보기](pref1-dark-app.png) | [보기](pref1-dark-overlay.png) | [보기](pref1-dark-diff.png) |

[화면별 RGB 비교](pixels.csv)는 720×1480px 원본 전체를 비교했다. RGB 중 한 채널이라도 값이 다른 픽셀을 unequalRGB에 포함한다. meanAbsChannel은 RGB 채널당 평균 절대 오차다. 시안은 evidence/ui37의 refs와 settings에 보관된 파일이다. 운영체제 표시, 실제 데이터, 화면 구조의 차이도 포함했다. 여섯 화면 모두 픽셀 차이가 있다.

- 시안의 별도 메모 창에 대응하는 앱 화면은 프로젝트 안의 생각 정리 탭이다. [저장](saved.png)하고 앱을 재시작해 복원 및 [다른 프로젝트와 격리](note-atlas-web-dark.png)를 확인했다.
- Diff·PR 시안의 예시 화면과 달리 앱은 실제 프로젝트의 Git · 터미널 탭이다. 변경 검토 세션의 main 브랜치와 추적 전 파일 demo.txt를 확인했다. [터미널](terminal-dark.png)은 기록이 비어 있었다. 실제 명령 실행이나 PR 생성은 시험하지 않았다.
- 설정의 모델 · 계정 화면은 서버의 합성 구독 37%·0%·미확인을 표시한다. 총괄 역할 변경은 잠겨 있다. 시안에 있는 모든 편집 동작이 가능한 것은 아니다.

선별 단위 시험 27개와 실제 서버에 연결한 Android 계측 시험 1개가 통과했다. 기기와 임시 서버는 종료했다.
