# Android 설정 화면 검증

커밋 `35302ea177988b315f1bd0d4a74984a4b5fdb5ad`을 전용 Android API 34 에뮬레이터에서 시험했다. 320dpi로 고정하고 화면 크기를 바꿨다. 합성 계정·프로젝트를 등록한 격리 서버를 사용했다.

| 크기와 테마 | 시작 | 설정 목록 | 상세 | 목록 복귀 | 종료 | 스크롤 | 상세 종료 |
|---|---|---|---|---|---|---|---|
| 360×740dp light | [보기](phone-light-before.png) | [보기](phone-light-index.png) | [보기](phone-light-detail.png) | [보기](phone-light-back.png) | [보기](phone-light-exit.png) | [보기](phone-light-scroll.png) | [보기](phone-light-closed.png) |
| 360×740dp dark | [보기](phone-dark-before.png) | [보기](phone-dark-index.png) | [보기](phone-dark-detail.png) | [보기](phone-dark-back.png) | [보기](phone-dark-exit.png) | [보기](phone-dark-scroll.png) | [보기](phone-dark-closed.png) |
| 720×960dp light | [보기](tablet-light-before.png) | [보기](tablet-light-index.png) | [보기](tablet-light-detail.png) | [보기](tablet-light-back.png) | [보기](tablet-light-exit.png) | [보기](tablet-light-scroll.png) | [보기](tablet-light-closed.png) |
| 720×960dp dark | [보기](tablet-dark-before.png) | [보기](tablet-dark-index.png) | [보기](tablet-dark-detail.png) | [보기](tablet-dark-back.png) | [보기](tablet-dark-exit.png) | [보기](tablet-dark-scroll.png) | [보기](tablet-dark-closed.png) |

[실측 28장](measurements.csv)에서 다음을 확인했다.

- 목록에서는 설정 제목에 복귀 동작이 없고 우측 닫기만 표시된다. 상세에서는 왼쪽 설정을 누르면 한 단계 복귀하고 우측 닫기는 이전 탭으로 돌아간다.
- 라이트는 상세에서 시스템 뒤로가기를 누르고 목록에서 닫기를 눌렀다. 다크는 상세에서 왼쪽 설정을 누르고 목록에서 시스템 뒤로가기를 눌렀다.
- 두 테마 모두 상세에 다시 진입해 스크롤한 다음 우측 닫기를 눌렀다. 확인 탭의 선택과 본문이 복원됐다.
- 각 장면에서 설정 닫기의 실제 클릭 영역은 48×48dp이다. 설정이 열린 동안에는 휴대폰의 탭 3개와 태블릿의 탭 4개 모두 표시되지 않았다.
- 시스템 상태 바는 24dp로 유지됐다. 3버튼 내비게이션 영역은 휴대폰 48dp, 태블릿 60dp로 유지됐다.

단위 시험 123개와 격리 실서버 Android 계측 시험 1개가 통과했다. 앱 APK의 SHA-256은 `ad5e13d24b6a5b8fb1aed0aba75303509b95d9a98b2a4d3a99b0bad77056b3c9`이다.

## 추가 경로

휴대폰에서 라이트로 연결·코드 리뷰·기억·사용량·봇 관리·작업 흐름을, 다크로 권한·장애·구성·운영 점검을 확인했다. 새로고침은 연결 탐색 화면의 표시와 조작, 내부 복귀를 확인했다.
- [nested-catalog-exit](nested-catalog-exit.png)
- [nested-catalog](nested-catalog.png)
- [nested-channel-back](nested-channel-back.png)
- [nested-channel-exit](nested-channel-exit.png)
- [nested-channel](nested-channel.png)
- [nested-config-exit](nested-config-exit.png)
- [nested-config](nested-config.png)
- [nested-explore](nested-explore.png)
- [nested-flow-back](nested-flow-back.png)
- [nested-flow-exit](nested-flow-exit.png)
- [nested-flow](nested-flow.png)
- [nested-flowsteps](nested-flowsteps.png)
- [nested-health-exit](nested-health-exit.png)
- [nested-health](nested-health.png)
- [nested-incident-exit](nested-incident-exit.png)
- [nested-incident](nested-incident.png)
- [nested-memory-exit](nested-memory-exit.png)
- [nested-memory](nested-memory.png)
- [nested-refreshed](nested-refreshed.png)
- [nested-review-exit](nested-review-exit.png)
- [nested-review](nested-review.png)
- [nested-scope-exit](nested-scope-exit.png)
- [nested-scope](nested-scope.png)
- [nested-usage-exit](nested-usage-exit.png)
- [nested-usage](nested-usage.png)
