# Android 승인 대기 목록의 연결 끊김과 복구

#1606 · #1590 · 2026-12-17 · main `5ac7802c2806ef75097ae722de1d5123a8722bfe`

격리한 실제 af-desk-server와 Android 디버그 앱을 사용했다. 에뮬레이터 af1606을 mobile:standard로 페어링했다. 데이터는 합성 요청 2건이다.

1. tools/run-android-shell-approvals-v9.py의 Fixture로 요청을 준비한 뒤 확인 탭에서 두 카드를 확인했다.
2. FaultProxy로 앱과 서버 사이의 연결을 끊고 홈에서 확인 탭으로 다시 들어갔다. 이전 카드와 건수 배지가 사라졌다. 오류와 다시 시도 버튼이 보였다. 서버에는 두 건이 남았다.
3. 연결을 복구한 뒤 홈에서 확인 탭으로 돌아왔다. 같은 두 카드가 다시 표시됐다. 라이트 복구 당시 다시 시도 버튼은 이미 사라져 직접 누르는 동작은 검증하지 않았다.
4. 다크 테마에서도 같은 경로로 확인했다. 승인이나 거절을 실행하지 않았다.

[화면과 실서버 관찰 출력](journey.txt)

| 테마 | 연결 | 연결 끊김 | 복구 |
|---|---|---|---|
| 라이트 | ![연결](before-light.png) | ![끊김](offline-light.png) | ![복구](restored-light.png) |
| 다크 | ![연결](before-dark.png) | ![끊김](offline-dark.png) | ![복구](restored-dark.png) |

`python3 tools/dev-check.py --parallel android --offline --no-build-cache :data:testDebugUnitTest --tests '*ApprovalFeedOfflineCacheTest' :app:assembleDebug`

BUILD SUCCESSFUL in 1m 36s · 6개 시험 통과
