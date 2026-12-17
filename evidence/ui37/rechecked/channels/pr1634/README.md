# Android 실서버 기기 시험 · #1634

커밋 `c22c7358ca0af51fa393f74e789f97d33a77eef6`에서 앱과 시험 APK를 별도로 빌드했다. Android API 34 에뮬레이터에서 360×740dp, 320dpi로 실행했다.

`python3 tools/dev-check.py --parallel android --offline :app:assembleDebug :app:assembleDebugAndroidTest`

- 앱 SHA-256 `4fb7180105f419473532829dae33d3f355ca54c984d8c24fff8b78b0a96c397f`
- 시험 SHA-256 `78fb681e7f255e053a579f51e99a28f0127b80d6f1033895ae1208b65c2759d3`

## 기기 시험

`FourTabShellRealServerE2eTest.unifiedFourTabShellTopBarsSearchInputAndBotsOrderingWorkAgainstLiveServer`

- 다크에서 `OK (1 test)`를 확인했다.
- 확인 범위는 연결 확인과 복귀, 작업 단계 위로 이동, YAML 순서 대조, 실행 기록 및 에이전트 구성 조회다.
- 임시 홈을 쓴 격리 실서버와 합성 자료로 진행했다. 실제 계정과 모델은 사용하지 않았다. 서버가 종료 코드 0으로 끝났다.

## 원본 화면

같은 APK에서 계측 시험과 별도로 두 테마를 촬영했다. Android가 그리는 하단 시스템 영역을 포함한다. 다른 PR의 화면 개선은 포함하지 않는다.

| 장면 | 라이트 | 다크 |
|---|---|---|
| hubFlow | [보기](Android-base-hubFlow-light.png) | [보기](Android-base-hubFlow-dark.png) |
| nav1 | [보기](Android-base-nav1-light.png) | [보기](Android-base-nav1-dark.png) |
| flowedit | [보기](Android-base-flowedit-light.png) | [보기](Android-base-flowedit-dark.png) |
| flow2 | [보기](Android-base-flow2-light.png) | [보기](Android-base-flow2-dark.png) |
| config | [보기](Android-base-config-light.png) | [보기](Android-base-config-dark.png) |
