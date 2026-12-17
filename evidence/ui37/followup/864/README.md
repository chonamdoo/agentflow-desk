# iOS 프로젝트와 설정 실앱 확인

[시안·수정 전·수정 후 대조](index.html)에서 라이트와 다크를 선택합니다. [비교표](comparisons.csv)에는 원본 이미지 SHA-256을 기록했습니다.

- 390 × 844pt iPhone 14 시뮬레이터, 3배율 이미지 1170 × 2532px, 앱 번들 app.agentflow.ios
- 격리 서버, 임시 홈, 합성 프로젝트 atlas-api, 로그인하지 않은 세 개의 비활성 구독 계정으로 확인했습니다. 외부 모델을 호출하지 않았습니다.
- 사용한 제품 변경은 d5ad4a8a28043e87651299716ca3e466b634d95f, adcbd1b904fd4aacaa49f62b60c9f126face03f0, 827ea2f5d79987bfbc6becdcb555016deb868d5e 순서입니다.
- 메모와 Git 화면 캡처는 adcbd1b90에서 찍었습니다. 뒤 커밋의 제품 변경은 설정 탐색에만 있습니다. 설정 최종 캡처는 동시 조회를 통합한 c181f99c2이고 변경 전은 adcbd1b90이며 메모·Git 비교 전은 기존 동결 브랜치의 화면입니다.
- 시안과 다른 부분이 있습니다. 모바일에서 역할별 기본 모델은 읽기 전용입니다. 메모는 프로젝트 화면을 나가면 사라집니다. Diff · PR은 실제 Git 상태와 대화의 기록된 명령 수만 보여줍니다. 이 검증에는 PR 작성·명령 실행·모델 호출이 없습니다.
- 기존 설정 상세의 상단 버튼은 홈으로, 본문 버튼은 목록으로 이동했습니다. 최종본은 시스템 상단 버튼과 가장자리 스와이프 모두 목록으로 돌아오며 본문 버튼이 없습니다. [목록 라이트](app/settings-list-light.png)와 [목록 다크](app/settings-list-dark.png)를 함께 남겼습니다.
- 이 커밋에는 하단 탭이 표시됩니다. 탭을 덮는 범위는 별도 시안 검토 중입니다.

## 검증

- `python3 tools/dev-check.py --parallel ios --filter 'LiveRepositoryContractTests.test(ProjectInspection|ProjectRoleDefaults|WorkspaceRejectsReadOnlyMutationBeforeOpeningARequest)|WorkspaceNavigationTests|ChannelIndexTests|SettingsObservationSlicingTests|PlanningDraftTests|MobileSubscriptionTests'` 33건 통과
- `sh tools/lint-diff.sh --staged` 종료 코드 0
- `WorkspaceRealServerUITests/testProjectScratchpadAndTruncatedGitStatus`에서 atlas-api의 메모를 작성·재확인하고 main 브랜치, 기록된 명령 0개, 변경 있음과 일부 확인을 검사했습니다. 격리 저장소에 변경 파일 1,001개가 있고 API는 files 1,000개와 truncated true를 반환했습니다.
- `WorkspaceRealServerUITests/testSettingsDetailReturnsToListWithOneBackTap`에서 설정 목록, 모델과 계정, 상단 한 번, 목록 재진입 뒤 가장자리 스와이프, 홈 복귀를 확인했습니다.
- `WorkspaceRealServerUITests/testSettingsDrawerShortcutReturnsToSettingsIndex`에서 서랍의 연결 바로가기와 상단 버튼을 통한 설정 목록 복귀를 확인했습니다.
- `WorkspaceRealServerUITests/testDisabledUtilityModelIsAbsentFromSettingsAndSearch`에서 이미지 설정의 보조 모델 비노출, 복귀 후 검색을 확인했습니다.

[화면 좌표 실측](geometry.csv)에서 양 테마 모두 상단 버튼 1개와 터치 영역 44 × 44pt를 확인할 수 있습니다. c181f99c2에서 설정 관련 3개와 양 테마 모델 확인 2개가 통과했습니다.

## 지우기 재현과 검증

- c181f99c2는 설정 시험을 통과했지만 메모 지우기 시험에서 실패했습니다. [녹화 마지막 프레임](cursor/start.png)에서 한글 키보드가 열려 있으며 커서는 Plan의 P 앞에 있습니다. 이 위치에서 백스페이스를 4회 눌러도 글자가 사라지지 않았습니다.
- 228e6ec49는 같은 앱의 UI 시험에서 첫 줄 문장 끝을 선택한 뒤 지웁니다. [문장 끝 지정](cursor/at-end.png), [지운 직후](cursor/cleared.png), [저장하고 다시 연 화면](cursor/reopened.png)은 원인을 검증한 별도 시험의 캡처입니다.
- 변경한 영구 UI 시험을 라이트와 다크에서 각각 다시 실행했습니다. 같은 시뮬레이터에서 두 번 모두 통과했습니다. 앱 재시작으로 메모를 지우지 않았습니다.

최종 제품 c181f99c2에서 메모 삭제 시 시험이 문장 앞을 눌러 실패했습니다. 시험 변경 228e6ec49로 끝을 누른 뒤 삭제와 재진입을 라이트·다크에서 확인했습니다. cursor 폴더를 참고하세요.
