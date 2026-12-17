# Android 실서버 기기 시험 · #1632

커밋 `2c0b93a608573f7a026ebaa63a5f2ec055063709`에서 앱과 시험 APK를 별도로 빌드했다. Android API 34 에뮬레이터에서 360×740dp, 320dpi로 실행했다.

`python3 tools/dev-check.py --parallel android --offline :app:assembleDebug :app:assembleDebugAndroidTest`

- 앱 SHA-256 `9c75fa678788a439d7c37764b66c1717b2a2c1d0fb33a1352d01dcbaff12efc0`
- 시험 SHA-256 `bc68b0dcbeb1b70bdbec2e162a9f640bb6b4a2e5a3bcce84dd22066021f1c9c5`

## 기기 시험

`FourTabShellRealServerE2eTest.unifiedFourTabShellTopBarsSearchInputAndBotsOrderingWorkAgainstLiveServer`

- 라이트에서 `OK (1 test)`를 확인했다.
- 확인 범위는 연결 탐색, 예시 티켓 발급 미리보기·폐기, 외부 수신 안내, 설정 복귀다.
- 임시 홈을 쓴 격리 실서버와 합성 자료로 진행했다. 실제 계정과 모델은 사용하지 않았다. 서버가 종료 코드 0으로 끝났다.

## 원본 화면

같은 APK에서 계측 시험과 별도로 두 테마를 촬영했다. Android가 그리는 하단 시스템 영역을 포함한다. 다른 PR의 화면 개선은 포함하지 않는다.

| 장면 | 라이트 | 다크 |
|---|---|---|
| hubApps | [보기](Android-base-hubApps-light.png) | [보기](Android-base-hubApps-dark.png) |
| nav0 | [보기](Android-base-nav0-light.png) | [보기](Android-base-nav0-dark.png) |
| chan2 | [보기](Android-base-chan2-light.png) | [보기](Android-base-chan2-dark.png) |
| ticketMade | [보기](Android-base-ticketMade-light.png) | [보기](Android-base-ticketMade-dark.png) |
| webhook | [보기](Android-base-webhook-light.png) | [보기](Android-base-webhook-dark.png) |
