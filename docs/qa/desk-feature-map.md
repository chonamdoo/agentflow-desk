# AgentFlow Desk User-POV Feature Map (GPUI · Web · iOS · Android)

토큰 접두사(`testid:` Web · `gpui-id:` GPUI · `ios-id:` iOS · `android-tag:` Android · `api:` Server)는 `af-feature-map-check` 및 `.agent-flow/arch-rules.toml`(`control-desk-sync`)가 실제 소스·락과 대조 검증합니다.

[승인 기준과 후속 지시](../design/nara/REQUESTS.md) · [피처맵과 시안](../design/nara/Nara-피처맵.html) · [코드 대조 결과와 후속 이슈](../design/nara/SETTINGS-REVIEW.md) · 2026-12-29 기준. 각 행의 시안 확인과 제품 검증은 따로 기록합니다. §9는 제외합니다. [입력과 확인 시안](../design/nara/SETTINGS-REVIEW.md#대화-입력과-확인-목록)은 §2와 §4의 관련 화면에서 연결합니다. [기존 경로 대조](../design/nara/Nara-피처맵.html#동작%20대조)는 홈을 뺀 589개 경로에서 보완 전 상태와 최신 시안을 구분합니다. [크기별 배치](../design/nara/SETTINGS-REVIEW.md#질문과-입력창의-크기별-배치)에서 작은 창, 휴대폰 가로, 폴더블과 데스크톱을 확인합니다.

## 0. 공통 사전 조건 (Baseline Preconditions)

1. `desk-doctor --json`이 종료 코드 `0`과 `drivable: true`를 반환해야 합니다.
2. `api:/api/health`와 `api:/api/host/status`가 정상 응답하고 `hostMode`가 `boot-hold`·`quarantine`·`adopting`이 아니어야 합니다.
3. 상태를 바꾸는 검증은 GPUI의 격리 `--worktree` 또는 전용 임시 `--home`에서 수행합니다.
4. 자동 검증에서 유료 LLM API를 호출하지 않으며, 모바일 기기는 명시적 `deviceId`(UDID·시리얼)로 지정합니다.
5. GPUI 전역 단축키: `secondary-1`(작업), `secondary-2`(대화), `secondary-3`(프로젝트 없는 대화), `secondary-4`(Diff), `secondary-5`(인박스), `secondary-6`(봇), `secondary-k`(전역 검색), `secondary-p`(프로젝트 선택), `secondary-shift-p`(수신자 선택), `secondary-,`(설정), `secondary-\`(사이드바 토글), `secondary-shift-t`(테마 전환), `secondary-shift-w`(웹 UI 열기), `secondary-n`(새 세션), `secondary-shift-up`/`secondary-shift-down`(이전·다음 프로젝트), `secondary-w`(창 닫기), `secondary-q`(종료).

---

## 1. 프로젝트·세션 시작 (Projects / Sessions)

사용자가 Desk에 진입해 프로젝트를 등록·선택하고 새 코딩·PM 세션을 시작해 응답을 확인하는 핵심 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:desk-app-root`, `gpui-id:task-list-pane`, `gpui-id:sidebar-add-project-btn`, `gpui-id:add-project-empty-name-field`, `gpui-id:add-project-empty-submit`, `gpui-id:sidebar-nav-new`, `gpui-id:project-new-task-btn`, `gpui-id:project-tab-chat`, `gpui-id:project-tab-tasks-pr`, `gpui-id:thread-pane`, `gpui-id:thread-composer-card`, `gpui-id:thread-send-btn`, `gpui-id:sidebar-nav-search`, `gpui-id:sidebar-collapse-btn`, `gpui-id:header-toggle-sidebar-btn`, `gpui-id:header-work-panel-btn`, `gpui-id:header-toggle-overview-btn`, `gpui-id:disconnect-banner-reconnect-btn`, `gpui-id:composer-offline-hint`, `gpui-id:overview-host-btn`, `gpui-id:host-target-option-local`, `gpui-id:host-switcher-menu`, `gpui-id:overview-diff-btn`, `gpui-id:thread-full-access-indicator`, `gpui-id:global-search-modal` | `desk-doctor` 통과, 격리 `--worktree` | 사이드바에서 프로젝트 추가 또는 선택 → `작업 · PR` / 채팅 탭 전환 → `gpui-id:thread-composer-card` 입력 후 `gpui-id:thread-send-btn` 전송 → `gpui-id:thread-pane`에 턴 표시, `secondary-k` 또는 `gpui-id:sidebar-nav-search`로 `gpui-id:global-search-modal` 열림 → `gpui-id:header-toggle-overview-btn`으로 오른쪽 목록을 열고 맨 위 `gpui-id:overview-host-btn`에서 `gpui-id:host-switcher-menu`로 실행 컴퓨터 확인, `gpui-id:overview-diff-btn`으로 Diff · PR 열림 |
| Web | `testid:app-sidebar`, `testid:sidebar-projects`, `testid:add-project-submit`, `testid:empty-project-name-input`, `testid:create-empty-project-submit`, `testid:empty-project-error`, `testid:empty-project-open-existing`, `testid:empty-project-created-path`, `testid:add-project-offline`, `testid:add-project-view-only`, `testid:project-tabs`, `testid:project-chat-view`, `testid:session-inline-decision`, `testid:project-work-view`, `testid:new-session`, `testid:new-session-preflight`, `testid:mobile-nav-button`, `testid:mobile-nav` | 격리 로컬 서버, 인증 쿠키 | `testid:sidebar-projects`에서 프로젝트 선택 → `testid:new-session`에서 사전 확인(`testid:new-session-preflight`) 완료 후 프롬프트 전송 → 좁은 폭(`390x844`)에서 `testid:mobile-nav-button`으로 `testid:mobile-nav` 열림, 수평 오버플로 0 |
| iOS | `ios-id:home-drawer-button`, `ios-id:home-status-pill`, `ios-id:empty-project-name-input`, `ios-id:empty-project-parent-input`, `ios-id:empty-project-create-button`, `ios-id:empty-project-created-notice`, `ios-id:empty-project-open-button`, `ios-id:empty-project-existing-notice`, `ios-id:empty-project-open-existing-button`, `ios-id:empty-project-error-banner`, `ios-id:local-project-path-input`, `ios-id:local-project-add-button`, `ios-id:home-attention-toggle`, `ios-id:resumable-sessions-banner`, `ios-id:composer-model-chip`, `ios-id:composer-model-back`, `ios-id:composer-model-search`, `ios-id:composer-model-favorites`, `ios-id:composer-model-default`, `ios-id:composer-model-empty`, `ios-id:composer-option-effort`, `ios-id:composer-option-permission`, `ios-id:composer-option-permission-detail`, `ios-id:working-card-status`, `ios-id:working-card-stop`, `ios-id:session-question-send`, `ios-id:session-question-dismiss`, `ios-id:project-material-attach`, `ios-id:session-side-chat-field`, `ios-id:session-side-chat-submit` | 인증된 Tailscale HTTPS 페어링, 부팅된 시뮬레이터 UDID | 프로젝트 목록이 `api:/api/snapshot`과 일치 → `ios-id:composer-model-chip`을 열어 왼쪽 줄에서 제공자나 `ios-id:composer-model-favorites`(즐겨찾기)를 고르고 `ios-id:composer-model-search`로 모델을 찾음. 없으면 `ios-id:composer-model-empty`가 보임 → 모델이나 `ios-id:composer-model-default`(호스트 기본 설정)를 고르고, 모델이 지원하면 `ios-id:composer-option-effort`(생각하는 정도)를 바꿈. `ios-id:composer-option-permission`(실행 권한)은 보기만 되며 누르면 `ios-id:composer-option-permission-detail` 설명이 열리고 권한은 바뀌지 않음 → `ios-id:composer-model-back`으로 닫음 → 실행 중 작업 카드(`ios-id:working-card-status`) 확인 → 세션이 질문하면 선택지를 고르고 `ios-id:session-question-send`로 한 번만 답함. 보기 전용·연결 끊김·전체 정지에서는 비활성이고 이유가 보임. 전송에 실패하면 고른 답을 남기고 다시 보낼 수 있음. MCP 질문만 `ios-id:session-question-dismiss`로 닫음 → 세션·봇·그룹 입력창 도구에서 `최근 자료`를 눌러 자료를 고르고 `ios-id:project-material-attach`로 붙임(봇·그룹은 프로젝트를 먼저 고름) → 알림함 항목과 `agentflow://session`·`agentflow://bot`·`agentflow://room` 링크가 해당 화면을 엶 |
| Android | `android-tag:composer-voice-mic`, `android-tag:empty-project-name-input`, `android-tag:empty-project-submit`, `android-tag:empty-project-open-existing`, `android-tag:local-project-path-input`, `android-tag:local-project-submit`, `android-tag:project-created-path-notice`, `android-tag:composer-voice-banner`, `android-tag:composer-voice-open-settings`, `android-tag:start-issue-selected`, `android-tag:start-issue-clear`, `android-tag:start-issue-status`, `android-tag:start-issue-retry`, `android-tag:start-issue-error`, `android-tag:compaction-threshold-input`, `android-tag:compaction-policy-save-button`, `android-tag:nara-pending-queue`, `android-tag:global-tool-approvals-section`, `android-tag:side-chat-sheet`, `android-tag:side-chat-input`, `android-tag:drawer-usage-row`, `android-tag:nara-usage-screen`, `android-tag:nara-usage-filter-toggle`, `android-tag:nara-usage-filters`, `android-tag:nara-usage-filter-dot`, `android-tag:nara-usage-stale-banner`, `android-tag:nara-usage-refresh-row` | 인증된 Tailscale HTTPS 페어링, `adb devices` 시리얼 지정 | 프로젝트 조회가 `api:/api/snapshot`과 일치하고, 프로젝트 추가 시트에서 이름(`android-tag:empty-project-name-input`)만 넣고 `android-tag:empty-project-submit`을 누르면 `POST /api/projects/empty`로 빈 프로젝트를 만들고 목록을 다시 확인한 뒤 `android-tag:project-created-path-notice`를 띄운다. 같은 이름 폴더(`409 project_folder_exists`)면 정확한 경로가 목록에 있을 때만 `android-tag:empty-project-open-existing`을 보이고, 이름을 고치면 이전 오류를 지운다. 기존 폴더는 이름 없이 절대 경로(`android-tag:local-project-path-input`)만으로 `android-tag:local-project-submit`이 활성된다. 새 작업 시트에서는 연결 이슈 선택·해제(`android-tag:start-issue-selected`, `android-tag:start-issue-clear`), 상태 안내·재시도(`android-tag:start-issue-status`, `android-tag:start-issue-retry`), 재검증 오류(`android-tag:start-issue-error`)를 노출한다. 세션 컴포저의 음성 입력 컨트롤(`android-tag:composer-voice-mic`) 및 권한 배너(`android-tag:composer-voice-banner`, `android-tag:composer-voice-open-settings`)가 UI 계층에 노출됨(기타 화면 요소는 Compose 의미 라벨·텍스트 계층으로 검증). 서랍 메뉴 `android-tag:drawer-usage-row`(`사용량`)에서 `android-tag:nara-usage-screen` 전체 화면을 열고(기본 하단 탭 숨김, `NaraHead` 제목 `사용량`·`뒤로` 버튼, 닫기 `✕` 미표시), `android-tag:nara-usage-filter-toggle`로 `android-tag:nara-usage-filters`(현재 컴퓨터 이름 텍스트·AI 거르기 칩)를 펼치면 AI를 골랐을 때 `android-tag:nara-usage-filter-dot`이 남으며, 새로고침 실패·오래된 한도는 `android-tag:nara-usage-stale-banner`로 알리고 `android-tag:nara-usage-refresh-row`로 다시 잰다. 세션이 사용자에게 물으면 대화 안에 "에이전트의 질문" 카드가 뜬다. 답을 고르거나 쓰고 "답변 보내기"를 누르면 `/api/sessions/{id}/respond`로 한 번 보내고 카드가 "답변 전송됨"으로 바뀐다. 거절·연결 끊김이면 이유와 "답변 다시 보내기"가 뜨고 쓴 답은 남는다. 보기만 권한·오프라인·보관된 대화에서는 이유가 뜨고 비활성이다. 답을 고르기 전에는 "답을 고르거나 입력하면 보낼 수 있습니다."가 뜬다. 거절되는 사이 질문이 끝나도 거절 이유는 남는다. 시간이 지난 질문은 "답변 없이 끝난 질문입니다."로 남는다. |
| Server API | `api:/api/health`, `api:/api/host/status`, `api:/api/snapshot`, `api:/api/projects`, `api:/api/sessions`, `api:/api/sessions/resumable` | 루프백 또는 인증된 세션 | 인증 없는 `api:/api/snapshot`은 `401`, 인증된 호출은 등록된 프로젝트·세션 목록 반환 |

### 1.1 새 세션 시작 카드·가이드 (New Session Starters)

새 세션 화면(`testid:new-session`)에서 예시 프롬프트 시작 카드와 빠른 가이드를 열고 접으며, 기존 초안이 있을 때 이어 붙이기·교체·유지 및 교체 되돌리기를 제어하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:starter-card-guide`, `testid:starter-collapsed-guide`, `testid:starter-expand-mobile`, `testid:starter-guide-close`, `testid:starter-hide`, `testid:starter-overwrite-append`, `testid:starter-overwrite-keep`, `testid:starter-overwrite-replace`, `testid:starter-reopen`, `testid:starter-undo-replace` | 새 세션(`testid:new-session`) 진입 | `testid:starter-card-guide`로 빠른 가이드 열고 `testid:starter-guide-close`로 닫기 → 좁은 모바일 폭에서 `testid:starter-expand-mobile`로 추가 시작 카드 펼치기·접기 → `testid:starter-hide`로 패널 숨긴 뒤 접힌 바에서 `testid:starter-collapsed-guide` 또는 `testid:starter-reopen` 동작 → 기존 초안이 있을 때 시작 카드 클릭 시 덮어쓰기 대화창에서 `testid:starter-overwrite-append`·`testid:starter-overwrite-replace`·`testid:starter-overwrite-keep` 선택, 교체 후 `testid:starter-undo-replace`로 직전 초안 복구 |
| Web (프로바이더 남은 사용량 비교) | `testid:compare-headroom-btn`, `testid:headroom-apply-btn`, `testid:headroom-clear-btn`, `testid:headroom-keep-btn`, `testid:headroom-recheck-from-notice-btn` | 새 세션(`testid:new-session`) 진입. 추천이 나오면 적용·유지가 보이고, 적용하면 유지가 해제로 바뀐다. 다시 비교는 추천이 바뀌었거나 유효하지 않다는 안내에 보인다. | 비교 버튼을 눌러야 후보와 제외 사유를 조회한다. 추천이 없으면 프로바이더를 바꾸지 않는다. 적용 버튼은 초안에 추천 프로바이더를 넣고 다음 전송에 추천 선택을 함께 보낸다. 프로바이더가 바뀌면 계정·모델·추론 강도를 비운다. 작업 키가 있으면 비활성이다. 해제 버튼은 추천 선택만 지우며 바뀐 프로바이더·계정·모델은 되돌리지 않는다. 유지 버튼은 초안 선택을 그대로 두고 패널을 닫는다. 안내의 다시 비교 버튼은 입력한 글을 유지한 채 다시 비교하며 재전송하지 않는다. 추천 선택은 저장되지 않아 새로고침하면 사라진다. 어느 버튼도 누르는 것만으로 세션을 만들지 않는다. |

---
### 1.2 프로젝트 확인과 이슈 질문 초안

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:new-session-project-name` | 프로젝트에서 새 대화 열기 | 상단 프로젝트 이름과 본문 이름을 대조한 뒤 이름을 눌러 해당 프로젝트로 돌아간다. 세션은 생성되지 않는다. |
| Web | `testid:pm-d-guide` | 메시지가 없는 프로젝트 담당자 대화. 프로젝트 목록에서 고르거나 `/projects/$projectId`를 연다. | 안내 영역에서 선택한 프로젝트 이름을 확인한다. 입력창 위에 ‘글 다듬기’·‘할 일 정리하기’·‘현재 상태 정리하기’ 예시와 ‘보내기 전에 내용을 고칠 수 있어요.’ 안내가 보인다. GitHub가 연결되지 않은 프로젝트에는 이슈 예시가 없다. 화면을 열기만 해서는 전송하지 않는다. |
| Web | `testid:starter-issue-detail-close`, `testid:starter-issue-open-session`, `testid:starter-issue-draft-from-detail` | 연결된 대화가 있는 열린 이슈 | 상세를 열어 저장소와 번호를 확인하고 닫는다. 다시 열어 연결된 대화를 확인한다. 새 대화에서 상세를 다시 열고 질문을 초안에 넣는다. 어느 단계에서도 전송하지 않는다. |
| Web | `testid:starter-issue-unlink`, `testid:starter-issue-blocked-unlink` | 첨부가 있는 새 대화의 이슈 질문 초안 | 연결을 직접 해제하거나 이슈가 닫혀 전송이 차단된 뒤 해제한다. 두 경우 모두 글과 첨부를 유지하고 자동으로 보내지 않는다. |
| Web | `testid:pm-starter-undo-replace`, `testid:pm-starter-issue-unlink`, `testid:pm-starter-issue-blocked-unlink` | 프로젝트 담당자 대화에 글과 첨부가 있는 상태 | 이슈 질문으로 교체한 뒤 되돌려 원문과 첨부를 확인한다. 이슈를 다시 선택해 직접 연결을 해제하거나 전송 전 재검증에서 차단된 뒤 해제한다. 글과 첨부는 남는다. |
| Web | `testid:starter-last-failure-link` | 해당 프로젝트 최신 에이전트 대화의 마지막 턴이 실패한 상태에서 새 대화(`testid:new-session`) 진입 | 실패 배지·제목을 눌러 원본 실패 세션으로 이동하며 초안과 첨부를 유지하고 새 세션 생성·전송 0건을 확인한다. 이후 턴이 성공하거나 타 프로젝트·로그아웃 전환 시 링크가 즉시 사라진다. |

### 1.3 셸 탐색·모바일 하단 탭·세션 작업 기록·세션 자동 압축

전역 상단·하단 바, 사이드바 프로젝트 필터, 모바일 하단 탭 바, 공용 액션 시트와 세션 상세 패널의 작업 기록·자동 컨텍스트 압축 덮어쓰기를 제어하는 여정입니다. #4306 시안에서 iPhone·Android·모바일 웹의 하단 탭에는 말풍선·방패·폴더 아이콘만 표시합니다. 선택한 탭은 회색 계열 배경으로 구분하고 접근성 이름과 선택 상태를 유지합니다. 제품 적용은 #4274·#4285·#4286에서 확인합니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (셸·공용 시트) | `testid:ambient-connection-menu`, `testid:statusbar-today`, `testid:sidebar-filter-input`, `testid:action-sheet-close-btn`, `testid:mobile-nav-close`, `testid:settings-shell`, `testid:settings-scrim` | 인증된 데스크톱·모바일 세션 (`ambient-bar.tsx`, `sidebar.tsx`, `action-sheet-dialog.tsx`) | E-Stop 해제 상태에서 `testid:ambient-connection-menu`를 클릭해 연결 상태 팝오버와 네트워크·채널 설정 링크를 연다. 하단 상태 바 `testid:statusbar-today`로 `/reports` 화면으로 이동한다. `testid:sidebar-filter-input`에 검색어를 입력해 사이드바 프로젝트 목록을 실시간 필터링한다. 공용 액션 시트 상단 `testid:action-sheet-close-btn`으로 시트를 닫고 호출 트리거로 포커스를 복원한다. 휴대폰은 왼쪽 메뉴의 상단과 설정만 고정하고 사이만 스크롤한다. 메뉴를 닫고 설정을 열어 배경으로 닫은 뒤 대화로 돌아온다. |
| Web (사용량 오버레이) | `testid:sidebar-usage-btn`, `testid:sidebar-rail-usage-btn`, `testid:usage-overlay`, `testid:usage-tab-limits`, `testid:usage-tab-cost`, `testid:usage-tab-tokens`, `testid:usage-group-provider`, `testid:usage-group-account`, `testid:usage-limit-account-card`, `testid:usage-report-account-card`, `testid:usage-account-detail-btn`, `testid:usage-account-detail-back`, `testid:usage-account-detail-retry-btn`, `testid:usage-account-detail-settings`, `testid:usage-filter-host`, `testid:usage-filter-provider`, `testid:usage-mobile-filter-toggle`, `testid:usage-account-accordion-toggle`, `testid:usage-stale-banner`, `testid:usage-stale-retry-btn`, `testid:usage-report-retry-btn`, `testid:usage-connection-retry`, `testid:usage-refresh-btn`, `testid:usage-overlay-close` | 데스크톱·모바일 셸 (`nara-usage-overlay.tsx`, `sidebar.tsx`, `sidebar-footer.tsx`, `/usage`) | 사이드바 `사용량`(`testid:sidebar-usage-btn`) 또는 축소 레일 아이콘(`testid:sidebar-rail-usage-btn`)을 누르면 현재 대화 위에 `testid:usage-overlay`를 연다(데스크톱은 가운데 창, 모바일은 하단 탭을 덮는 전체 화면(상단 뒤로 버튼)). `testid:usage-tab-limits`, `testid:usage-tab-cost`, `testid:usage-tab-tokens` 탭과 프로바이더·계정 기준(`testid:usage-group-provider`, `testid:usage-group-account`), 컴퓨터·AI 필터(`testid:usage-filter-host`, `testid:usage-filter-provider`, 모바일은 `testid:usage-mobile-filter-toggle`)를 공유한다. 한도·리포트 계정 카드(`testid:usage-limit-account-card`, `testid:usage-report-account-card`, `testid:usage-account-detail-btn`)로 계정 상세를 열고 `testid:usage-account-detail-back`, `testid:usage-account-detail-retry-btn`, `testid:usage-account-detail-settings`를 사용한다. 프로바이더별 복수 계정은 첫 계정만 펼치고 추가 계정은 `testid:usage-account-accordion-toggle`로 펼친다. 새로고침 실패·오래된 한도는 `testid:usage-stale-banner`와 `testid:usage-stale-retry-btn`, 리포트 조회 실패는 `testid:usage-report-retry-btn`, 연결 끊김 재시도는 `testid:usage-connection-retry`로 처리한다. `testid:usage-refresh-btn`으로 다시 재고 `testid:usage-overlay-close` 또는 `Esc`로 닫는다. |
| Web (도킹 질문 카드) | `testid:nara-question-dock`, `testid:nara-question-card`, `testid:question-dock-header`, `testid:question-dock-toggle`, `testid:question-dock-prev`, `testid:question-dock-input`, `testid:question-dock-submit`, `testid:question-dock-cancel`, `testid:question-dock-stop`, `testid:question-dock-closed`, `testid:question-waiting-row` | 세션 대화의 `user_question` 또는 평면 `version: "1.0"` A2UI Express 질문 카드(`nara-question-dock.tsx`, `question-dock-model.ts`, `thread-view.tsx`, `question-card.tsx`) | #4397 최신 시안에서 질문 번호와 선택 방식을 표시한다. 휴대폰은 가로와 세로 모두 질문과 일반 입력칸 높이를 44px 이상 유지한다. 세로에서 질문을 스크롤하는 영역도 최소 44px를 확보한다. 세로 키보드 위 높이가 440px 이하인 시안에서 파일을 붙이면 질문 카드 안만 스크롤해 직접 입력과 다음 버튼에 닿는다. 연결이 끊겨도 첨부 줄과 일반 입력창은 유지한다. 직접 입력을 허용하면 빈칸 안에만 ‘기타 답변’을 표시한다. 여러 줄을 입력하면 높이가 늘고 상한부터 입력칸 안에서 스크롤한다. 이전·다음·보내기는 카드 안에 유지하며, #4399부터 다음 단계 이동과 마지막 전송을 `testid:question-dock-submit` 하나로 처리한다(`question-dock-next` 통합 제거). 단일은 직접 쓴 답이 우선이고 지우면 선택이 복원된다. 복수는 중복 없이 추가한다. 처음에는 이전을 숨긴다. 마지막에 ‘답변 보내기’로 한 번만 답한다. 카드 아래 일반 입력창에서 추가 질문을 보내도 선택과 답변은 유지한다. 지원하지 않으면 이유를 알리고 글을 보존한다. 접기와 이전은 전송하지 않는다. 데스크톱 미세 포인터(600px 이상)에서만 입력 칸 밖 숫자 1–9를 사용한다. 409 request_already_settled·turn_not_active는 닫힘을 알린다. 낮은 가로 창에서는 질문과 답변을 좌우로 나누고 대화 입력창을 아래에 유지한다. 접거나 창 크기를 바꿔도 두 초안을 섞지 않는다. 모바일 시안은 다음 배경 높이 40, 전송 배경 지름 44를 기준으로 삼고 글자와 터치 영역은 유지한다. [#4406](https://github.com/chonamdoo/agentflow-desk/issues/4406) 좁은 창에서는 질문 본문을 스크롤해 첫 선택지와 마지막 선택지를 모두 고를 수 있어야 한다. 답변과 일반 메시지 입력칸을 구분하고 첨부 버튼을 왼쪽에 둔다. [#4425](https://github.com/chonamdoo/agentflow-desk/issues/4425) 구 단독 시안(`components.html`·`question.js`)도 상단 화살표를 빼고 번호·선택 방식·‘기타 답변’ 힌트·카드 하단 ‘이전’/‘다음’/‘답변 보내기’·아래 일반 입력창(`qstop` 유지)으로 맞췄다. `#4316` 결과 불확실 잠금과 선조회는 웹에만 구현돼 있고 Mac·iOS·Android는 미구현이다. |
| Web (모바일 하단 탭) | `testid:mobile-tab-conversations`, `testid:mobile-tab-inbox`, `testid:mobile-tab-projects` | 휴대폰과 터치 태블릿(`useViewport`, `mobile-nav.tsx`) | 휴대폰과 태블릿 모두 대화(`/`), 확인(`/inbox`), 프로젝트(`/projects/$projectId`, 활성 프로젝트가 없으면 서랍 열기) 3개를 이 순서로 표시한다. 봇은 모바일 서랍 메뉴에서 연다. 홈 화면은 없으며 `/home` 주소는 `/`로 이동한다. 현재 탭에는 `data-active="true"`와 `aria-current="page"`를 반영한다. 모바일 시안에서 하단 탭 아이콘은 20으로 맞추고 선택 배경을 줄여도 누르는 범위를 유지한다. [#4406](https://github.com/chonamdoo/agentflow-desk/issues/4406) |
| Web (프로젝트 없는 새 대화) | `testid:first-project-new-chat`, `testid:new-session-projectless` | 첫 프로젝트 추가 빈 화면(`/`) 또는 프로젝트 새 대화 화면(`/projects/$projectId/new`) | `testid:first-project-new-chat`(`프로젝트 없이 시작`) 또는 `testid:new-session-projectless`(`프로젝트 없이`)를 누르면 `/new` 오케스트레이터 새 대화 화면으로 이동한다. 사이드바 `새 대화` 메뉴에서도 언제든 `/new`를 열 수 있다. |
| Web (세션 작업 기록) | `testid:work-items-tab-list`, `testid:work-items-tab-history`, `testid:work-items-refresh-btn`, `testid:work-item-title-input`, `testid:work-item-constraint-input`, `testid:work-item-create-btn`, `testid:work-items-ai-todos`, `testid:work-items-ai-todos-cleared` | 오른쪽 패널의 `할 일` 탭(`work-items-panel.tsx`, `run.done`과 분리된 복구 보조 원장) | `testid:work-items-tab-list`와 `testid:work-items-tab-history`로 열린 항목과 종결·변경 이력을 전환하고 `testid:work-items-refresh-btn`으로 목록·이력 쿼리를 새로고침한다. 쓰기 가능 세션에서 `testid:work-item-title-input`과 선택적 `testid:work-item-constraint-input`을 입력해 `testid:work-item-create-btn`으로 항목을 저장한다(읽기 전용 세션에서는 입력과 저장이 비활성화된다). `testid:work-items-ai-todos`에는 AI가 이 대화에 마지막으로 적은 할 일을 읽기 전용으로 보여 주고, 명시적으로 완료·비워진 경우에만 `testid:work-items-ai-todos-cleared` 안내를 표시한다. 끝냈거나 뺀 항목의 `다시 열기`를 누르면 열린 항목으로 돌아가고, 읽기 전용과 보관한 대화에는 이 단추가 없다. |
| GPUI (할 일) | `gpui-id:work-items-add-toggle`, `gpui-id:work-item-title-input`, `gpui-id:work-item-constraint-input`, `gpui-id:work-item-create-submit`, `gpui-id:work-item-create-cancel`, `gpui-id:work-items-history-toggle`, `gpui-id:work-items-history-retry`, `gpui-id:work-items-error-dismiss` | 바꿀 수 있는 연결로 연 대화(`thread_pane.rs`) | `gpui-id:work-items-add-toggle`로 입력 칸을 열고 `gpui-id:work-item-title-input`과 `gpui-id:work-item-constraint-input`에 제목과 조건을 넣어 `gpui-id:work-item-create-submit`으로 더한다. 다른 기기나 AI가 더하고 바꾼 항목은 새로 고침 없이 보인다. 오래된 버전으로 바꾸면 덮어쓰지 않고 새 목록과 까닭을 보여 준다. `gpui-id:work-items-history-toggle`로 바뀐 기록을 본다. |
| Web (세션 자동 압축) | `testid:session-compaction-toggle`, `testid:compaction-threshold-input`, `testid:compaction-apply-custom`, `testid:compaction-delegate-provider`, `testid:compaction-release-override` | 열린 세션의 상세 패널(`details-panel.tsx`, `PATCH /api/sessions/{id}`) | `testid:session-compaction-toggle`(`이 대화만 다르게`)을 눌러 펼친다. `testid:compaction-threshold-input`에 1–100% 임계값을 입력하고 `testid:compaction-apply-custom`으로 세션별 임계값(`autoCompactMode: "custom"`)을 저장한다. `testid:compaction-delegate-provider`로 프로바이더 기본 압축에 위임하거나 `testid:compaction-release-override`로 세션 덮어쓰기를 해제(`inherit`)하고 세션 사용량·스냅샷 상태를 갱신한다. |
| Web (하위 작업 중지) | `testid:subagent-stop-button`, `testid:child-thread-stop-button`, `testid:working-subtasks` | 제어 가능한 하위 작업을 두 개 실행한다. | 작업 카드의 `testid:working-subtasks`로 하위 작업 대화창을 연다. 작업 카드와 하위 대화 패널에서 각각 한 작업만 멈춘다. 선택한 작업에만 중지 요청을 보내고 다른 작업은 유지한다. 관찰 전용이면 버튼을 숨긴다. |
| Web (대화 최신 이동) | `testid:live-activity-dock`, `testid:live-activity-pill`, `testid:scroll-to-bottom-button`, `testid:transcript-latest-btn` | 대화 타임라인을 끝에서 160px 이상 위로 스크롤하고, 답을 기다리는 승인·질문 카드가 화면에 없는 상태(`live-activity-pill.tsx`, `transcript.tsx`) | 통합 실행 상태 독의 `맨 아래로 이동` 버튼(`testid:live-activity-dock`, `testid:live-activity-pill`, `testid:scroll-to-bottom-button`, `aria-label="맨 아래로 이동"`)을 클릭하면 자동 스크롤 추적을 복원하고 마지막 메시지로 이동한다. 독립 `Transcript` 경로는 `testid:transcript-latest-btn`을 쓴다. 끝에서 48px 안으로 오면 버튼이 사라진다. 이전 내용을 읽는 동안 새 응답이 와도 스크롤 위치를 보존한다. 새 응답과 맨 아래로 이동을 한 곳에 둔다. #4379 모바일 웹에서 미러와 하위 작업이 있으면 입력창 위에 한 줄로 모은다. 이전 내용을 읽으면 기기·작업 버튼이 왼쪽으로 움직이고 오른쪽에 ↓가 나타난다. 누르면 최신 메시지로 돌아가며 버튼이 다시 가운데에 온다. 동작 줄이기를 켜면 즉시 이동한다. |
| Web (봇 대화 최신 이동) | `testid:bot-chat-latest-btn` | 1:1 봇 대화를 끝에서 160px 이상 위로 스크롤하고, 답을 기다리는 승인 카드가 화면에 없는 상태(`bot-workspace.tsx`) | 입력창 위에 뜬 `맨 아래로` 버튼(`testid:bot-chat-latest-btn`)을 클릭하면 자동 스크롤 추적을 복원하고 마지막 답변으로 이동한다. 끝에서 48px 안으로 오면 버튼이 사라진다. |
| Android (대화 이동·연결) | `android-tag:nara-activity-scroll-dock`, `android-tag:nara-scroll-to-bottom-btn`, `android-tag:scroll-to-end`, `android-tag:conversation-loading`, `android-tag:older-messages`, `android-tag:conversation-disconnected-note` | 페어링된 Android 세션의 프로젝트·봇·그룹 대화 | 끝에서 160dp 이상 위로 올리면 `맨 아래로` 버튼이 뜨고 48dp 안으로 오면 사라진다. 승인·결정·질문 카드와 겹치면 숨는다. 첫 로딩에는 `android-tag:conversation-loading`이 보인다. 그룹 방에서 이전 대화를 불러오지 못하면 `android-tag:older-messages`에 `불러오지 못했어요 · 다시 시도`가 뜬다. 연결이 끊기면 `android-tag:conversation-disconnected-note`와 `다시 연결`이 뜨고 입력 중인 글은 남는다. 회전 후 읽던 위치와 초안을 유지하고 새 응답으로 이동한다. #4379 프로젝트 대화는 기기·작업과 ↓를 한 줄에 둔다. ↓를 누르면 이전 위치에서 대화 끝으로 이동하고 나머지 버튼은 중앙으로 돌아온다. |
| Web (단축키 모달 닫기) | `testid:shortcuts-dialog-close-btn` | 키보드 단축키 모달(`ShortcutsDialog`, `shortcuts.tsx`)이 열린 상태 | 우측 상단 `testid:shortcuts-dialog-close-btn`(`size-11 min-h-11 min-w-11`, `16px`·`20px` 큰 글자 양쪽 `>= 44×44px` 터치 타깃)을 클릭·터치해 단축키 모달을 닫는다. |

## 2. 1:1 봇 대화·스트리밍·단계 상태 (1:1 Bot Chat + Phase / Streaming)

사용자가 개별 봇을 열거나 생성해 1:1 대화를 보내고, 작업 중(working)·스트리밍(streaming)·완료 단계 및 브라우저 승인 벽 상태를 확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:bots-pane`, `gpui-id:bots-composer-card`, `gpui-id:bots-run-submit-btn`, `gpui-id:bots-runs-scroll`, `gpui-id:bots-search-open-btn`, `gpui-id:bots-header-more-btn`, `gpui-id:bots-work-board-viewer`, `gpui-id:bots-search-bar`, `gpui-id:bots-search-clear`, `gpui-id:bots-search-prev`, `gpui-id:bots-search-next`, `gpui-id:bots-search-close`, `gpui-id:bots-toggle-state-btn`, `gpui-id:bots-inspector-delete-btn`, `gpui-id:bots-diagnostics-toggle`, `gpui-id:bots-liveness-resync-btn`, `gpui-id:bots-browser-wall-card`, `gpui-id:bots-browser-wall-finish`, `gpui-id:bots-browser-wall-abort`, `gpui-id:bots-browser-wall-later`, `gpui-id:bots-browser-wall-reopen`, `gpui-id:bots-browser-wall-collapsed-card`, `gpui-id:add-bot-modal`, `gpui-id:add-bot-submit` | `secondary-6`으로 봇 화면 진입, E-Stop 해제 | 현재(`#4699`·`#4658` A안): 봇 입력창(`gpui-id:bots-composer-card`)에 입력한 뒤 `gpui-id:bots-run-submit-btn`으로 전송한다. `gpui-id:bots-runs-scroll`에서 응답과 기록을 확인한다. 오른쪽에는 검색(`gpui-id:bots-search-open-btn`)과 `⋯`(`gpui-id:bots-header-more-btn`)만 두고, 메뉴 첫 항목 `봇 설정`과 `작업 보드`(`gpui-id:bots-work-board-viewer`), 일시 정지·재개·삭제(보관 확인)를 제공한다. 검색을 누르면 같은 한 줄 검색창(`gpui-id:bots-search-bar`)으로 바뀌며 이전(`gpui-id:bots-search-prev`)·다음(`gpui-id:bots-search-next`)·`Enter`/`Shift+Enter` 이동과 `Esc`/닫기(`gpui-id:bots-search-close`) 복원을 제공한다. 진단 토글도 동작하며 전체 봇 정지 새 진입은 복구하지 않는다. |
| Web | `testid:bots-page`, `testid:bot-workspace`, `testid:bot-thread-view`, `testid:bot-chat-working`, `testid:bot-chat-streaming`, `testid:bot-run-form`, `testid:bot-run-prompt-input`, `testid:bot-run-submit-btn`, `testid:bot-run-stop-btn`, `testid:bot-runs-list`, `testid:bot-genui-mount`, `testid:bot-create-modal` | `/bots` 경로 진입, E-Stop 해제 | `testid:bot-run-prompt-input` 입력 후 `testid:bot-run-submit-btn` 클릭 → 진행 중 `testid:bot-chat-working` / `testid:bot-chat-streaming` 및 `testid:bot-run-stop-btn` 표시 → 완료 후 `testid:bot-runs-list`에 영구 저장(새로고침 후 유지) |
| iOS | `ios-id:bot-pause-resume-button`, `ios-id:bot-delete-button`, `ios-id:bots-open-catalog`, `ios-id:bot-browser-wall-banner`, `ios-id:bot-browser-wall-finish`, `ios-id:bot-browser-wall-later`, `ios-id:bot-browser-wall-postponed`, `ios-id:bot-browser-wall-abort`, `ios-id:working-card-live-heartbeat`, `ios-id:working-card-elapsed`, `ios-id:bot-memory-edit-submit`, `ios-id:bot-memory-edit-accept-latest`, `ios-id:bot-memory-edit-latest-details`, `ios-id:bot-memory-edit-gone`, `ios-id:bot-tone-mobile-restriction` | 페어링된 iOS 세션, 봇 1개 이상 | 봇 스레드 진입 → `ios-id:bot-pause-resume-button`으로 상태 전환 → 실행 중 `ios-id:working-card-live-heartbeat`와 `ios-id:working-card-elapsed` 갱신 → 브라우저 로그인 벽 발생 시 `ios-id:bot-browser-wall-banner` 표시, `ios-id:bot-browser-wall-later`를 누르면 한 줄로 접히고 `ios-id:bot-browser-wall-postponed`를 누르면 다시 펴짐, `ios-id:bot-browser-wall-finish`는 작업을 완료로, `ios-id:bot-browser-wall-abort`는 취소로 끝냄 → 봇 상세에서 활성 기억을 고쳐 `ios-id:bot-memory-edit-submit`으로 저장. 다른 곳에서 먼저 바뀌면 최신 내용과 `ios-id:bot-memory-edit-latest-details`(고정·우선순위·범위·만료)를 보여 주고 `ios-id:bot-memory-edit-accept-latest` 확인 뒤에만 덮어씀. 그사이 철회되거나 만료되면 `ios-id:bot-memory-edit-gone` 안내가 보이고 저장이 꺼짐 → 말투 탭은 내용과 `ios-id:bot-tone-mobile-restriction` 안내만 보이고 저장·삭제 버튼이 없음 |
| Android | `android-tag:composer-voice-mic`, `android-tag:bot-memory-refresh-latest`, `android-tag:bot-memory-adopt-rev`, `android-tag:session-deleted-notice` | 페어링된 Android 세션, 봇 1개 이상 | 봇 1:1 대화 컴포저에서 텍스트·음성 입력 버튼(`android-tag:composer-voice-mic`) 표시, 전송 후 단계·응답 메시지 반영(실기기/에뮬레이터 계층으로 확인) |
| Server API | `api:/api/bots`, `api:/api/bots/status` | 인증된 세션 | 봇 목록, 1:1 대화 실행·상태, E-Stop 요약 반환 |

### 2.1 1:1 봇 역할·전용 지침·말투·명시적 고정 스킬

개별 봇의 역할·전용 지침·말투 파일(`tone.md`)을 사용자 공통 지침과 분리해 관리하고, ZIP 업로드 기반의 명시적 고정 스킬 목록을 갱신·등록하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (봇 역할·지침·말투) | `testid:bot-c10-global-settings-link`, `testid:bot-c10-role-input`, `testid:bot-c10-instructions-input`, `testid:bot-c10-persona-save-btn`, `testid:bot-c10-tone-filename`, `testid:bot-c10-tone-content`, `testid:bot-c10-tone-save-btn`, `testid:bot-c10-tone-delete-btn` | `/bots`에서 1:1 봇 선택, E-Stop 해제 (`bot-c10-persona-panel.tsx`) | 사용자 공통 지침 분리 안내에서 `testid:bot-c10-global-settings-link`로 `/settings`로 이동한다. `testid:bot-c10-role-input`과 `testid:bot-c10-instructions-input`을 수정해 `testid:bot-c10-persona-save-btn`으로 저장하면 서버 응답 일치 검증 후 다음 턴부터 적용됨을 표시한다. `testid:bot-c10-tone-filename`과 `testid:bot-c10-tone-content`를 입력해 `testid:bot-c10-tone-save-btn`으로 저장(빈 본문 차단)하고, 활성 말투가 있을 때 `testid:bot-c10-tone-delete-btn`으로 제거한다. |
| Web (봇 아바타) | `testid:edit-bot-avatar` | `/bots/$botId`에서 봇 인스펙터를 연다. 잠금 상태에서는 버튼이 비활성화된다. | ‘아바타 변경’을 눌러 ‘봇 프로필 편집’ 창을 연다. 아바타 16개 중 현재 아바타가 선택되어 있고 ‘적용’은 비활성이다. 다른 아바타를 고른 뒤 ‘취소’하면 저장 요청 없이 닫히고 포커스가 버튼으로 돌아온다. ‘적용’하면 헤더·인스펙터·사이드바 아바타가 바뀌고 새로고침 뒤에도 유지된다. 저장에 실패하면 창에 오류를 보이고 기존 아바타를 유지한다. |
| Web (봇의 잊은 기억 되살리기) | `testid:bot-forgotten-memory`, `testid:bot-forgotten-list` | 설정의 `잊은 기억 복구 검토` 켬, 이 컴퓨터에서 연 소유자 화면, 백업 뒤에 잊은 기억(`bot-forgotten-memory.tsx`) | 봇 설정 패널의 메모리 칸에서 `testid:bot-forgotten-memory`를 펼친다. `testid:bot-forgotten-list`에 이 봇의 잊은 기억만 나온다. `되살리기`를 누르면 그 기억만 메모리 목록에 돌아오고 나머지는 잊은 상태로 남는다. 설정이 꺼져 있으면 칸이 보이지 않는다. |
| Web (봇 고정 스킬) | `testid:bot-skills-refresh-btn`, `testid:bot-skill-zip-input`, `testid:bot-skill-id-input`, `testid:bot-skill-import-btn`, `testid:bot-skill-release-id-input`, `testid:bot-skill-release-version-input`, `testid:bot-skill-release-sha-input`, `testid:bot-skill-release-install-btn` | 봇 인스펙터 고정 스킬 섹션(`bot-pinned-skills-section.tsx`) | `testid:bot-skills-refresh-btn`으로 서버의 명시적 고정 스킬 목록을 다시 조회한다. `testid:bot-skill-zip-input`으로 `.zip` 스킬 번들을 고르고 교체 시 선택적으로 `testid:bot-skill-id-input`에 기존 ID를 입력한 뒤 `testid:bot-skill-import-btn`으로 등록·고정한다(파일 미선택 또는 잠금 시 비활성, 등록·교체 시 이전 정책 승인 세대는 자동 무효화된다). 릴리즈 설치 폼에서는 `testid:bot-skill-release-id-input`·`testid:bot-skill-release-version-input`·`testid:bot-skill-release-sha-input`을 모두 채운 뒤 `testid:bot-skill-release-install-btn`으로 설치한다. |
| Web (봇 온보딩·인스펙터) | `testid:bot-onboarding-dismiss-btn`, `testid:bot-onboarding-connect-btn`, `testid:bot-onboarding-start-chat-btn`, `testid:bot-connector-bindings`, `testid:inspector-panel-overview`, `testid:inspector-panel-routines` | `/bots`에서 1:1 봇 선택(`bot-workspace.tsx`, `bot-connector-bindings.tsx`) | 다음 단계 안내 카드에서 `testid:bot-onboarding-dismiss-btn`으로 카드를 닫거나 `testid:bot-onboarding-start-chat-btn`으로 입력창에 포커스한다. `testid:bot-onboarding-connect-btn`은 외부 연결이 없으면 `/channels`로, 있으면 인스펙터 개요(`testid:inspector-panel-overview`)의 `testid:bot-connector-bindings`로 스크롤한다. 예약 설정 버튼은 개요 내 `testid:inspector-panel-routines`를 펼쳐 스크롤한다. |
| Web (봇 도우미) | `testid:bot-helpers-panel`, `testid:bot-helpers-mode`, `testid:bot-helpers-list`, `testid:bot-helpers-add`, `testid:bot-helpers-max`, `testid:bot-helpers-auto-note` | 봇 설정 패널의 도우미 칸(`bot-helpers-panel.tsx`) | `testid:bot-helpers-mode`에서 `자동`·`직접 고르기`·`끄기`를 고르면 바로 저장된다. `직접 고르기`는 `testid:bot-helpers-add`로 모델을 최대 3개 넣는다. `자동`은 `testid:bot-helpers-auto-note`에 나눌 수 있는 계정 수나 나누지 못하는 이유를 보여 준다. `testid:bot-helpers-max`로 동시에 쓸 개수를 고른다. 설정이 손상되면 `처음 값으로 되돌리기`만 보여 준다. |
| Web (봇 코드 작업 맡기기) | `testid:bot-delegate-af-open`, `testid:bot-delegate-af-task`, `testid:bot-delegate-af-project`, `testid:bot-delegate-af-composition`, `testid:bot-delegate-af-submit` | 자율 3단계이고 멈추지 않은 1:1 봇의 설정 패널(`bot-delegate-af.tsx`) | `testid:bot-delegate-af-open`으로 창을 열고 `testid:bot-delegate-af-task`·`testid:bot-delegate-af-project`·`testid:bot-delegate-af-composition`을 고른다. 할 일이 비면 `testid:bot-delegate-af-submit`이 비활성이다. 보내면 서버가 맡김 결과나 승인 필요 상태를 돌려준다. |
| Web (봇 공용 지식 폴더) | `testid:inspector-disclosure-knowledge`, `testid:bot-knowledge-confirm-ok` | 1:1 봇 설정 패널(`bot-knowledge-folders.tsx`) | `testid:inspector-disclosure-knowledge`를 펼쳐 폴더를 등록하거나 권한을 바꾼다. `testid:bot-knowledge-confirm-ok`를 누르기 전에는 서버를 바꾸지 않는다. 권한이 `접근 없음`인 폴더도 목록에 남아 권한을 줄 수 있다. |
| Web (개인 메일 계정 연결) | `testid:connections-channel-detail-panel`, `testid:imap-readonly-notice` | 연결 설정에서 동기화 가능한 IMAP 메일함을 선택한다. | 개인 메일에 연결을 누른다. 읽기 전용 안내를 확인하고 보내기 권한과 구분한다. |
| Web (병렬 계획 수정) | `testid:swarm-batch-revise`, `testid:swarm-batch-revise-form`, `testid:swarm-batch-revise-save` | 승인 전인 병렬 계획 카드(`swarm-approval.tsx`) | `testid:swarm-batch-revise`로 `testid:swarm-batch-revise-form`을 열어 할 일·파일·확인 명령을 고친다. `testid:swarm-batch-revise-save`로 저장하면 새 계획 값으로만 승인된다. |

---

## 3. 그룹 룸·Stop & Send·A2UI 소유자 카드 (Group Room + Stop & Send + A2UI Cards)

여러 봇이 참여하는 그룹 룸을 만들고, 진행 중인 턴에 방향 전환(Steer) 또는 즉시 중단 후 전송(Stop & Send)을 실행하며, 소유자 확인·A2UI 카드를 처리하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:add-bot-create-room-btn`, `gpui-id:add-room-modal`, `gpui-id:add-room-submit`, `gpui-id:room-feed-scroll`, `gpui-id:room-send-mode-steer`, `gpui-id:room-send-mode-stop-and-send`, `gpui-id:room-submit-btn`, `gpui-id:room-advance-btn`, `gpui-id:room-halted-fallback-resume-btn`, `gpui-id:room-edit-members-btn`, `gpui-id:room-members-editor`, `gpui-id:room-member-edit-save`, `gpui-id:room-archive-btn` | 활성 봇 2개 이상 | `gpui-id:add-bot-create-room-btn`으로 룸 생성(`gpui-id:add-room-modal`) → 진행 중 `gpui-id:room-send-mode-stop-and-send` 선택 후 `gpui-id:room-submit-btn` 전송 시 기존 턴 중단 후 새 지시 실행 → 실행 중 정지 버튼으로 바뀐 `gpui-id:room-submit-btn`으로 정지 및 `gpui-id:room-halted-fallback-resume-btn`으로 재개 |
| Web | `testid:sidebar-rooms-section`, `testid:room-thread-view`, `testid:room-fsm-states`, `testid:room-composer-resume-btn`, `testid:room-owner-cards`, `testid:room-anti-loop-banner`, `testid:room-af-delegation-link`, `testid:bot-genui-mount` | 생성된 그룹 룸 선택 | `testid:room-thread-view`에 룸 상태(`testid:room-fsm-states`) 표시 → 정지된 룸 재개 시 `testid:room-composer-resume-btn`으로 재개 후 전송 → 소유자 결정 필요 시 `testid:room-owner-cards` 및 A2UI 영역(`testid:bot-genui-mount`) 렌더링 → 루프 상한 도달 시 `testid:room-anti-loop-banner` 표시 |
| Web (그룹 방 코드 작업 맡기기) | `testid:room-delegate-af-open`, `testid:room-delegate-af-bot` | 초대된 멤버 중 자율 3단계이고 멈추지 않은 봇이 있는 활성 그룹 룸(`bot-delegate-af.tsx`, `bot-workspace.tsx`) | `testid:room-delegate-af-open`으로 창을 열고 `testid:room-delegate-af-bot`에서 위임할 봇을 고른 뒤 공통 필드(`testid:bot-delegate-af-task`·`testid:bot-delegate-af-project`·`testid:bot-delegate-af-composition`)로 `POST /api/bots/rooms/:roomId/delegate-af`를 호출한다. 외부 입력이 감지된 방은 사전 안내와 프로젝트 링크를 보여 주고 제출을 막으며, 위임 가능한 봇이 없거나 보관된 방이면 버튼을 비활성화한다. |
| iOS | `ios-id:threads-create-room-button`, `ios-id:create-room-name-field`, `ios-id:create-room-submit`, `ios-id:room-owner-cards-section`, `ios-id:room-awaiting-reply-card`, `ios-id:room-commit-handoff-card`, `ios-id:room-halt-reason-banner`, `ios-id:composer-stop-button`, `ios-id:room-resume-button`, `ios-id:room-edit-members-button`, `ios-id:edit-room-members-save`, `ios-id:room-token-budget-badge`, `ios-id:form-submit`, `ios-id:genui-open-approval`, `ios-id:working-room-stack`, `ios-id:working-room-stop-all` | 페어링된 iOS 세션, 그룹 룸 1개 이상 | `ios-id:threads-create-room-button`으로 룸 생성 → 실행 중 `ios-id:working-room-stack` 및 `ios-id:composer-stop-button` 표시 → 작업 카드의 `ios-id:working-card-stop`으로 말하는 봇 하나만 멈춤 → 소유자 카드(`ios-id:room-owner-cards-section`, `ios-id:room-commit-handoff-card`) 및 A2UI 폼(`ios-id:form-submit`) 처리 |
| Android | `android-tag:composer-voice-mic` | 페어링된 Android 세션, 그룹 룸 1개 이상 | 그룹 룸 피드·소유자 카드·중지/재개 버튼과 컴포저(`android-tag:composer-voice-mic`)를 실제 UI 계층으로 확인. 응답 중인 봇의 작업 카드에서 "멈추기"를 누르고 확인하면 `/api/bots/rooms/{id}/halt`로 그 `botId`를 보낸다. 서버는 그 봇과 그룹 진행을 함께 멈춘다. 보기만 권한에서는 카드에 "멈추기"가 없고, 입력창은 비활성이며 "지금은 메시지를 보낼 수 없습니다"와 이유가 뜬다. 직접 멈춘 방은 "직접 멈춤"으로 뜨고 "반복 중단"으로 뜨지 않는다. 확인 창은 테마를 바꿔도 남는다 |
| Web (그룹 재전송) | `testid:room-composer-retry-btn`, `testid:room-composer-recheck-btn` | 그룹 룸에 전송 결과를 확인하지 못한 요청이 있음 | 재시도할 수 있으면 ‘같은 요청 다시 보내기’로 최초 요청 ID와 내용을 유지한다. 서버가 `409`와 함께 `unknown` 또는 `reserved`를 반환하면 재전송 대신 ‘전송 상태 다시 확인’이 표시된다. 이 버튼은 방을 새로고침하며 메시지를 다시 보내지 않는다. |
| Server API | `api:/api/rooms`, `api:/api/bots/rooms` | 인증된 세션 | 룸 생성·조회·메시지 전송·정지·소유자 카드 커밋 라우트 처리 |

### 3.1 그룹 룸 생성 시트·답장 대상 선택 취소

봇 목록 상단에서 새 그룹 대화 시트를 열어 멤버 2명 이상으로 룸을 생성·취소하고, 룸 컴포저의 답장 대상 선택 시트를 변경 없이 닫는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (그룹 룸 생성) | `testid:open-create-room-btn`, `testid:room-create-name-input`, `testid:room-create-submit-btn`, `testid:room-create-cancel-btn` | `/bots`에서 활성 봇 2개 이상, E-Stop 해제 (`bots.tsx`) | `testid:open-create-room-btn` 클릭으로 새 그룹 시트를 연다(봇 2명 미만 또는 E-Stop 시 비활성). `testid:room-create-name-input`에 60자 이내 그룹 이름을 입력하고 멤버 2명 이상을 유지한 상태에서 `testid:room-create-submit-btn`을 누르면 `POST /api/bots/rooms`로 새 룸을 생성하고 즉시 선택한다. `testid:room-create-cancel-btn`을 누르면 오류를 비우고 시트를 닫으며 열기 버튼으로 포커스를 복원한다. |
| Web (답장 대상 취소) | `testid:room-reply-cancel-btn` | 그룹 룸 컴포저에서 답장 대상 선택 시트 열림 (`bot-workspace.tsx`) | `testid:room-reply-cancel-btn` 클릭 시 선택한 답장 대상을 바꾸지 않고 시트를 닫으며 답장 대상 트리거로 포커스를 복원한다. |

---

## 4. 사람 승인·인박스·전체 정지 (Approvals + 전체 정지)

사람 승인이 필요한 인박스 항목을 검토해 승인·거절하고, 이미 걸려 있는 전체 정지(E-Stop)를 해제하며, `boot-hold` 호스트 상태를 복구하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:sidebar-nav-confirm`, `gpui-id:overview-confirm-btn`, `gpui-id:settings-toggle-estop`, `gpui-id:header-global-stop-btn`, `gpui-id:bots-estop-btn`, `gpui-id:inbox-pane`, `gpui-id:inbox-detail-approve`, `gpui-id:inbox-detail-deny`, `gpui-id:inbox-detail-dismiss`, `gpui-id:inbox-detail-jump`, `gpui-id:host-mode-resume-btn` | `secondary-2` 또는 `gpui-id:sidebar-nav-confirm`으로 인박스 진입 | `gpui-id:inbox-pane`에서 항목 선택 후 `gpui-id:inbox-detail-approve` / `gpui-id:inbox-detail-deny` 실행 → 상단과 왼쪽 목록 하단 전체 정지 버튼(`sidebar-footer-stop`)은 `#4275`/`#4363`으로 제거됨 → 평소에는 전체 정지를 시작하는 동작이 없다. 기존 비상 정지가 켜진 시험 환경에서만 신규 봇 실행 차단 확인 → 설정 → 봇 관리의 `gpui-id:settings-toggle-estop`(라벨 `gpui-id:header-global-stop-btn`) 또는 봇 화면의 `gpui-id:bots-estop-btn`으로 해제 후 기존 활성 봇은 활성으로 돌아오고 개별 일시정지 봇은 정지를 유지하며 끊긴 실행은 다시 시작하지 않는지 확인 |
| Web | `testid:sidebar-inbox`, `testid:sidebar-inbox-total-badge`, `testid:inbox-filter-bar`, `testid:inbox-bot-approvals`, `testid:inbox-inspector`, `testid:af-inbox-approve`, `testid:af-inbox-abort`, `testid:af-inbox-publish`, `testid:af-inbox-reconcile`, `testid:estop-toggle-btn`, `testid:ambient-actions`, `testid:ambient-estop-btn`, `testid:ambient-estop-dialog`, `testid:ambient-estop-step1`, `testid:ambient-estop-step2`, `testid:ambient-estop-latched` | `/inbox` 또는 상단 바 노출 | `testid:inbox-filter-bar` 필터 전환 및 `testid:af-inbox-approve` / `testid:af-inbox-abort` 동작 → `testid:inbox-bot-approvals`의 기다리는 봇 승인 카드에서 승인하거나 거절하면 카드가 사라지고 `testid:sidebar-inbox-total-badge`가 줄어드는지 확인. 기존 비상 정지가 켜진 시험 환경에서만 `testid:ambient-estop-latched`를 확인한다. `testid:ambient-actions` → `testid:ambient-estop-btn` → `testid:ambient-estop-dialog`에서 `testid:ambient-estop-step1`을 누른 뒤 `testid:ambient-estop-step2`로 해제하면 표시가 사라진다. 평소에는 전체 정지 동작이 없다. |
| iOS | `ios-id:deny-open`, `ios-id:deny-reason-field`, `ios-id:deny-send`, `ios-id:outbound-send-preview-card`, `ios-id:outbound-send-gate-notice`, `ios-id:halt-recheck`, `ios-id:halt-release-cancel`, `ios-id:host-boot-hold-resume-button`, `ios-id:host-boot-hold-detail-button`, `ios-id:host-remote-alive-banner` | 페어링된 iOS 세션(`mobile:standard` 권한) | 승인 상세에서 외부 전송 미리보기(`ios-id:outbound-send-preview-card`) 확인, 거절 시 `ios-id:deny-open` → `ios-id:deny-reason-field` → `ios-id:deny-send` → 전체 정지 시 `ios-id:halt-recheck` 표시, 해제 1단계 뒤 `ios-id:halt-release-cancel`로 취소하면 정지가 유지됨, 승인 알림을 누르거나 `agentflow://approval` 링크를 열면 그 승인 화면이 열림, `boot-hold` 시 `ios-id:host-boot-hold-resume-button`과 `ios-id:host-boot-hold-detail-button` 표시 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 세션 | 인박스 승인·거절·전체 정지 배너 상태를 Android UI 계층에서 확인(읽기 전용 권한에서는 승인 버튼 비활성/차단 확인). 알림함에서 승인·세션·봇·검토로 갈 곳이 있는 항목만 눌리고, 없는 항목은 누름 동작이 없음 |
| Server API | `api:/api/inbox`, `api:/api/inbox/counts`, `api:/api/bots/estop`, `api:/api/host/resume` | 인증된 소유자 세션 | 인박스 집계·승인, E-Stop 래치 토글, `boot-hold` 해제 처리 |

### 4.1 승인 검토 카드·확인 대화창·수정 제안 초안·모호 식별자 복귀 (#1299)

세션 대화·인박스 승인 카드에서 근거 게이트를 확인한 뒤 1회 승인(확인 대화창 포함)·거절을 제출하고, 수정 제안을 원래 대화 입력창 초안으로만 전달하며, 식별자를 안전하게 확인할 수 없을 때 목록으로 복귀하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (승인·확인·거절) | `testid:approval-allow-once-btn`, `testid:approval-confirm-once-btn`, `testid:approval-confirm-cancel-btn`, `testid:approval-deny-btn` | 대기 중인 승인 요청 카드(`approval-card.tsx`), 근거 차단 사유 없음 | `testid:approval-allow-once-btn` 클릭 시 `file_change`·`outside_worktree` 또는 상세 검토 화면에서는 확인 대화창(`approval-confirm-dialog`)을 열어 `testid:approval-confirm-once-btn`으로 1회 승인을 제출하거나 `testid:approval-confirm-cancel-btn`으로 닫고 트리거로 포커스를 복원한다. `testid:approval-deny-btn`은 거절을 제출해 인박스 항목을 정리하며, 오류 시 `stale_resync` 전환 후 스냅샷·세션을 재조회한다. |
| Web (수정 제안 초안) | `testid:approval-revision-input`, `testid:approval-revision-fill-btn` | 비압축 승인 카드(`approval-card.tsx`) | `testid:approval-revision-input`에 수정 제안을 입력하고 `testid:approval-revision-fill-btn`을 누르면 원래 세션 컴포저 초안에 `[수정 요청 · {requestId}]` 형식으로 이어 붙여 포커스를 옮긴다(빈 입력 시 비활성, 자동 거절·즉시 전송 없음). |
| Web (모호 식별자 복귀) | `testid:approval-review-fallback-btn` | 인박스 승인 요청 식별자를 안전하게 확인할 수 없는 상태(`approval-review-detail.tsx`) | `approval-review-ambiguous-fallback` 안내에서 `testid:approval-review-fallback-btn`을 클릭해 안전한 목록 화면으로 돌아간다. |
| Web (좁은 확인 상세 복귀) | `testid:inbox-detail-back-btn` | 좁은 화면(`<1280px`) 인박스 상세(`inbox.tsx`) | 좁은 인박스 상세에서 `testid:inbox-detail-back-btn`으로 목록으로 돌아가며 호출 항목으로 포커스를 복원한다. |
| Web (인박스 PR 피드백 수정) | `testid:inbox-pr-feedback-fix` | `sessions.pr_feedback`가 `available`이고 `sessionId`·`pr`이 있으며 자동화 실행이 아닌 인박스 항목(`pr-feedback-fix-button.tsx`) | `testid:inbox-pr-feedback-fix`를 누르면 해당 PR 피드백 수정 턴을 시작한다(보기 전용·연결 끊김·전체 정지 중에는 비활성). |

---

## 5. QA 화면·브라우저·모바일 기기 검증 (QA Pane)

사용자가 QA 요청을 생성·승인·폐기하고, 내장 QA 브라우저 세션과 연결된 모바일 에뮬레이터/시뮬레이터·QA 노드 상태를 확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:overview-qa-device-btn`, `gpui-id:project-tab-qa`, `gpui-id:qa-create-request-btn`, `gpui-id:qa-approve-btn`, `gpui-id:qa-discard-btn`, `gpui-id:qa-refresh-btn`, `gpui-id:qa-open-browser`, `gpui-id:qa-browser-panel`, `gpui-id:qa-browser-canvas`, `gpui-id:qa-browser-session-list`, `gpui-id:qa-browser-device-list` | 프로젝트 선택 또는 봇 화면에서 `gpui-id:header-toggle-overview-btn` → `gpui-id:overview-qa-device-btn` | `gpui-id:project-tab-qa`에서 요청 생성(`gpui-id:qa-create-request-btn`)·승인(`gpui-id:qa-approve-btn`)·폐기(`gpui-id:qa-discard-btn`) → `gpui-id:qa-open-browser` 클릭 시 `gpui-id:qa-browser-panel`·`gpui-id:qa-browser-canvas`·기기 목록(`gpui-id:qa-browser-device-list`) 표시 |
| Web | `testid:task-qa-tab`, `testid:qa-node-status-bar`, `testid:qa-node-retry-btn`, `testid:qa-new-request-btn`, `testid:qa-suite-select`, `testid:qa-create-btn`, `testid:qa-draft-card`, `testid:qa-approve-btn`, `testid:qa-overall-verdict`, `testid:qa-overall-verdict-badge`, `testid:qa-not-af-run-done`, `testid:qa-binding-chain`, `testid:qa-real-device-manual-section`, `testid:qa-attempt-history` | 프로젝트 작업 상세 QA 탭 | `testid:qa-node-status-bar` 확인 → 초안(`testid:qa-draft-card`) 승인(`testid:qa-approve-btn`) → `testid:qa-overall-verdict-badge`와 `testid:qa-not-af-run-done` 고지, 6고리 결속(`testid:qa-binding-chain`), 시도 이력(`testid:qa-attempt-history`) 확인. 재진입 지연 재현 절차(#2390 수락 기준, 수정 전에는 ④ 실패): ① 두 플랫폼 노드가 모두 온라인인지 확인한 뒤 QA 탭을 떠나 개요 탭으로 이동한다. ② 브라우저에서 다음 `api:/api/qa/nodes` GET 응답을 보류한다. ③ QA 탭에 다시 들어간다. ④ 응답이 오기 전에는 이전 성공 결과가 있어도 `testid:qa-create-btn`이 비활성(실행 불가)인지 확인한다. ⑤ 보류 중인 GET을 브라우저에서 강제로 중단해 조회 실패를 유도한다. 요청 차단을 해제한 뒤 ‘다시 확인’(`testid:qa-node-retry-btn`)을 선택해 `api:/api/qa/nodes`로 실제 노드 목록을 다시 조회하는지, 노드 상태(`testid:qa-node-status-bar`)가 복구되는지 확인한다. |
| iOS | `ios-id:qa-nodes-summary-card`, `ios-id:qa-approve-button`, `ios-id:qa-sheet-discard-button` | 페어링된 iOS 세션, QA 요청 1건 이상 | `ios-id:qa-nodes-summary-card`에서 노드 온라인 상태 확인 → `ios-id:qa-approve-button` 또는 `ios-id:qa-sheet-discard-button`으로 요청 처리 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 세션 | QA 탭에서 플랫폼별 판정·요청 승인 UI와 `api:/api/qa/requests` 결과 일치 확인 |
| Server API | `api:/api/qa/requests`, `api:/api/qa/nodes`, `api:/api/qa-evidence`, `api:/api/qa/browser/sessions`, `api:/api/qa/mobile/devices` | 인증된 세션 | QA 요청·노드 목록·증거 조회 및 로컬 브라우저·모바일 기기 제어 API 응답 |

---

### 5.1 웹 동작 검증에 사용하는 관찰 지점

아래 항목은 시험 절차다. 실행 결과는 대상 빌드와 함께 별도로 기록한다.

| 표면 | 조작 대상 | 사전 조건 | 확인할 결과 |
|---|---|---|---|
| 봇별 중지 | `testid:bot-pause-cancel`, `testid:bot-pause-confirm` | 격리된 시험 봇 두 개 | 봇 설정이나 메뉴에서 대상 이름을 확인한다. 취소하면 두 봇이 유지된다. 확인하면 대상 봇의 다음 실행만 멈춘다. 진행 중인 응답은 대화에서 따로 멈춘다. 다른 봇은 그대로 두고 선택한 봇을 재개한다. |
| 봇 첨부 | `testid:bot-attach-btn`, `testid:bot-attach-input` | 첨부 가능한 대화 | 시험 파일을 선택한 뒤 전송 전에 첨부 상태를 확인한다. |
| 봇이 보내려는 메시지 승인 | `testid:bot-inline-approvals`, `testid:send-preview-target-*`, `testid:bots-dispatch-error` | 보낼 내용이 보이는 승인 카드, 가짜 메신저 | 승인을 한 번 누르면 메신저에 한 번 나가고 카드가 사라진다. 거절하면 나가지 않는다. 메신저가 받지 않으면 보냈다고 알리지 않고 오류를 보인다. |
| 봇 전송 오류 | `testid:bots-dispatch-error-more`, `testid:bots-dispatch-error-text` | 긴 전송 오류 | 전체 보기를 열고 기존 오류와 본문을 대조한다. |
| 연결 | `testid:connection-today` | 연결 메뉴 열림 | 오늘 사용량으로 이동하고 기존 메뉴가 닫히는지 확인한다. |
| 화면 판단 | `testid:decision-mode`, `testid:decision-bot`, `testid:decision-model`, `testid:decision-effort`, `testid:decision-goal`, `testid:decision-run` | 격리된 시험 페이지와 가짜 제공자 | 모드별 선택 항목을 확인한다. 실행 뒤 목표와 실제 시험 페이지의 상태를 대조한다. |
| 이전 지시 검색 | `testid:recall-owner-toggle` | 발화자가 다른 검색 결과 | 사용자만 보기 전후에 결과의 발화자를 대조한다. |
| 룸 전달 | `testid:room-delivery-confirm` | 전달 보류 | 해당 룸의 전달 상태를 다시 확인한다. 다른 룸의 상태와 구분한다. |
| 일괄 승인 | `testid:swarm-batch-refresh`, `testid:swarm-batch-retry-failed` | 성공과 실패가 섞인 시험 요청 | 새로고침 후 실패만 재시도한다. 성공 항목의 처리 횟수가 그대로인지 확인한다. |
| 분기 세션 | `testid:thread-header-fork-chip` | 원본이 있는 분기 | 링크로 이동한 뒤 원본 세션 ID를 대조한다. |

## 6. 설정·Tailscale·모바일 기기 연결 (Settings / Pairing)

데스크톱에서 Tailscale Serve를 점검하고 모바일 기기 연결 QR/일회용 코드를 발급·교환·해제하는 여정입니다. (`docs/adr/0018-live-mobile-qa-pairing.md` 규칙 준수: 시크릿·일회용 코드·토큰 평문 출력 금지, 공개 `/api/health` 200만으로 페어링 통과 판정 금지)

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:settings-pane-root`, `gpui-id:settings-net-devices-revoke-all`, `gpui-id:mobile-pairing-modal`, `gpui-id:mobile-pairing-header`, `gpui-id:mobile-issue-qr`, `gpui-id:mobile-revoke-all-devices`, `gpui-id:mobile-pairing-close`, `gpui-id:pair-submit-btn` | `secondary-5`로 설정 진입 | `gpui-id:settings-pane-root`에서 모바일 기기 연결 모달(`gpui-id:mobile-pairing-modal`) 열기 → `gpui-id:mobile-issue-qr`로 일회용 QR 발급 → 기기 목록 확인 및 `gpui-id:mobile-revoke-all-devices` / `gpui-id:settings-net-devices-revoke-all`로 세션 회수 |
| Web | `testid:sidebar-settings-link`, `testid:settings-rail`, `testid:settings-nav-connections`, `testid:settings-nav-safety`, `testid:network-settings`, `testid:tailscale-mobile-section`, `testid:tailscale-state`, `testid:tailscale-toggle`, `testid:tailscale-vpn-probe`, `testid:tailscale-pair-scope`, `testid:tailscale-pair-button`, `testid:tailscale-pairing-card`, `testid:tailscale-devices`, `testid:tailscale-revoke-device` | `/settings` 로컬 소유자 세션 | `testid:tailscale-mobile-section`에서 상태(`testid:tailscale-state`)와 VPN 프로브(`testid:tailscale-vpn-probe`) 확인 → 권한 범위(`testid:tailscale-pair-scope`) 선택 후 `testid:tailscale-pair-button` 클릭 → `testid:tailscale-pairing-card` 표시, 연결 기기 목록(`testid:tailscale-devices`)에서 `testid:tailscale-revoke-device`로 해제 |
| iOS | `ios-id:quiet-hours-row`, `ios-id:read-aloud-toggle`, `ios-id:settings-connectors-desktop-only-notice`, `ios-id:registered-hosts-section` | 페어링된 iOS 설정 화면 | 설정 화면에서 방해 금지(`ios-id:quiet-hours-row`), 음성 읽기(`ios-id:read-aloud-toggle`), 데스크톱 전용 안내(`ios-id:settings-connectors-desktop-only-notice`) 확인 및 인증된 `api:/api/snapshot` 조회 성공 → `ios-id:registered-hosts-section`에서 다른 컴퓨터로 전환하면 이후 요청이 그 컴퓨터로 감. 삭제는 확인 창 뒤 이 휴대폰의 연결만 지움 |
| Android | `android-tag:settings-registered-hosts` | 페어링된 Android 설정 화면 | 호스트 연결 상태와 인증된 `api:/api/snapshot` 프로젝트 조회 일치 확인(재연결 필요 배너가 뜨면 실패). "등록한 컴퓨터"에서 다른 컴퓨터로 바꾸거나 확인 창을 거쳐 목록에서 지울 수 있음. 지우면 휴대폰에 저장된 연결 정보만 사라지고 그 컴퓨터의 기기 등록은 남음. 쓰는 컴퓨터가 바뀌면 이전 컴퓨터의 세션·봇·방·승인·검토 상세 화면은 닫힘 |
| Server API | `api:/api/network/tailscale`, `api:/api/network/tailscale/enable`, `api:/api/network/tailscale/disable`, `api:/api/network/tailscale/pair`, `api:/api/network/tailscale/probe`, `api:/api/auth/pair/exchange` | 로컬 소유자 세션(발급), 일회용 코드(교환) | 페어링 발급·교환 후 새 세션 토큰으로 `api:/api/snapshot` 200 확인, 회수 후 `401` 확인 |

### 6.1 설정 단일 레일 탐색·전역 자동 압축·예약 일정 복구

설정 화면의 단일 레일 검색과 작업 화면 복귀, 전역 자동 컨텍스트 압축 임계값 설정, 예약 실행 일정 오류 재시도를 수행하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (설정 탐색·복귀) | `testid:settings-search-input`, `testid:settings-exit-btn`, `testid:settings-mobile-back-btn`, `testid:settings-section-heading` | `/settings` 또는 `/settings/$section` 진입 (`settings.tsx`) | 데스크톱 레일 `testid:settings-search-input`에 검색어를 입력해 섹션 제목·설명·키워드 기준으로 실시간 필터링한다. 좁거나 낮은 창에서는 `testid:settings-mobile-back-btn`으로 같은 설정 목록을 열고 다시 항목을 선택한다. `testid:settings-exit-btn`은 직전 이력(이력이 없으면 `/` 대화)으로 돌아간다. 기존 전체 정지 해제 창을 닫았을 때 원래 단추와 상단 동작을 사용할 수 없으면 현재 설정 제목이나 설정 탐색 단추로 초점을 돌린다. |
| Web (사용량·예산) | `testid:settings-nav-usage` | 한국어 화면에서 `/settings/general` 열기 (`settings.tsx`) | 설정 검색에 ‘예산’을 입력하고 `testid:settings-nav-usage`를 선택한다. 주소가 `/settings/usage`로 바뀌고 사용량·예산 화면이 열린다. 계정에서 한도 정보를 제공하지 않으면 ‘한도 정보 미제공’을 표시하고 잔여 한도 막대를 그리지 않는다. |
| Web (전역 자동 압축) | `testid:global-compaction-input`, `testid:global-compaction-apply`, `testid:global-compaction-clear` | 설정 일반 섹션(`compaction-settings.tsx`) | `testid:global-compaction-input`에 1–100% 정수를 입력하고 `testid:global-compaction-apply`로 전역 자동 압축 임계값을 저장한다(유효 범위 밖 입력 시 비활성). `testid:global-compaction-clear`를 클릭하면 전역 임계값을 `null`로 비워 프로바이더 기본 압축 정책에 위임한다(이미 미설정 상태에서는 비활성). |
| Web (쉬는 대화 미리 압축) | `testid:idle-compaction-switch`, `testid:idle-compaction-min-input`, `testid:idle-compaction-min-apply` | 설정 일반 섹션(`compaction-settings.tsx`). 서버가 `idleCompactEnabled`를 줄 때만 보인다. | `testid:idle-compaction-switch`를 켜고 끄면 바로 저장한다. 켜면 `testid:idle-compaction-min-input`에 40–90% 정수를 입력하고 `testid:idle-compaction-min-apply`로 압축할 대화의 최소 사용량을 저장한다(범위 밖이면 비활성). |
| Web (예약 일정 재시도·설정 관리) | `testid:schedules-retry`, `testid:schedules-bot-retry`, `testid:schedules-manage-link`, `testid:settings-schedules-status-retry`, `testid:settings-schedules-create-btn`, `testid:settings-schedules-calendar-link`, `testid:settings-schedules-retry`, `testid:settings-schedules-bots-retry`, `testid:settings-schedule-back-btn`, `testid:settings-schedule-bot-select`, `testid:settings-schedule-detail-toggle`, `testid:settings-schedule-detail-edit`, `testid:settings-schedule-detail-dry-run`, `testid:settings-schedule-detail-delete`, `testid:settings-schedule-detail-confirm-delete` | `/schedules` 조회 실패 상태 및 `/settings/schedules` (`schedules.tsx`, `schedules-settings.tsx`) | 오류 배너(`schedules-error`)의 `testid:schedules-retry`를 클릭해 예약 실행 목록을 읽기 전용으로 다시 조회하고 봇 루틴 실패는 `testid:schedules-bot-retry`로 재조회한다. `testid:schedules-manage-link`로 `/settings/schedules`에 진입해 `testid:settings-schedules-calendar-link`로 달력에 복귀한다. 설정 화면에서는 상태·목록·봇 오류 시 `testid:settings-schedules-status-retry`, `testid:settings-schedules-retry`, `testid:settings-schedules-bots-retry`로 재조회하고, `testid:settings-schedules-create-btn`·`testid:settings-schedule-bot-select`·`testid:settings-schedule-back-btn`으로 생성·복귀한다. 상세에서는 `testid:settings-schedule-detail-toggle`, `testid:settings-schedule-detail-edit`, `testid:settings-schedule-detail-dry-run`, `testid:settings-schedule-detail-delete`→`testid:settings-schedule-detail-confirm-delete`로 제어한다. |

### 6.1.1 초기 설정 저장과 채널 연결 관리

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (초기 설정 저장) | `testid:setup-save-retry` | 프로젝트를 만든 뒤 설정 저장이 실패한다. | 다시 저장하면 기존 프로젝트를 연다. 저장 중에는 중복 요청을 막는다. |
| Web (연결 해제) | `testid:connector-disconnect-manage`, `testid:connector-disconnect-cancel`, `testid:connector-disconnect-confirm` | 연결된 채널의 해제 확인창을 연다. | 관리로 이동하거나 취소하면 해제 요청을 보내지 않는다. 확인하면 표시한 연결만 해제한다. 계정이 바뀌면 이전 확인창을 닫는다. |
| Web (수신 미리보기) | `testid:inbound-open-email`, `testid:inbound-preview` | 채널의 수신 검사 화면을 연다. | 이메일은 카탈로그에서 미리 본다. 다른 채널은 입력한 본문을 미리 본다. 빈 본문에서는 미리보기 버튼이 비활성화된다. |

### 6.2 웹 업데이트 안내 (Web Updates)

사이드바 하단 알림 배지·축소 레일 아이콘과 설정 앱 업데이트 화면(`/settings/updates`)에서 웹 번들 버전과 서버 버전을 구분 표시하고, 자동 새로고침 없이 릴리스 노트와 초안·첨부 경고 포함 새로고침 안내를 제공하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:sidebar-update-notice`, `testid:sidebar-rail-update-notice`, `testid:web-update-check-btn`, `testid:web-update-guide-btn`, `testid:web-update-later-btn`, `testid:web-update-notes-details`, `testid:update-mode`, `testid:update-mode-readonly-value`, `testid:web-refresh-guide-close`, `testid:web-refresh-guide-confirm` | 격리 로컬 서버, `/settings/updates` 진입 | 사이드바 `testid:sidebar-update-notice`(접힌 레일에서는 `testid:sidebar-rail-update-notice`) 클릭 → `testid:web-update-notes-details`로 릴리스 노트 확인 → `testid:web-update-guide-btn`으로 새로고침 안내 열고 작성 중인 초안·첨부 경고 확인 후 `testid:web-refresh-guide-confirm` 또는 `testid:web-refresh-guide-close`로 닫기(자동 새로고침·초안 손실 0건) → `testid:web-update-later-btn` 숨기기/취소, `testid:web-update-check-btn` 수동 확인·재시도, `testid:update-mode`에서 끄기·알림 받기·버전 확인 중 하나를 선택한다. 일반 설정에서는 `testid:update-mode-readonly-value`로 현재 값을 확인하고 업데이트 화면으로 이동한다. `#4388`/`#4400`에서 앱·도구 화면 분리로 `updates-to-cli-updates-link`는 제거됐으며 CLI 업데이트는 `/settings/providers`의 `testid:provider-tab-cli-updates`에서 연다. · [최신 시안 #4388](../design/nara/Nara-설정-비교.html?screen=updates&platform=web&layout=b)에서는 설정 옆에 앱과 도구를 합친 점 하나만 표시한다. 업데이트 화면에서는 점을 숨긴다. 확인 실패와 단절을 최신으로 표시하지 않는다. 한 항목의 알림을 숨겨도 다른 항목의 알림은 유지한다. `#4727`의 승인 시안에 따라 `updates.mode` 3값(`끄기`·`알림 받기`·`버전 확인`)을 업데이트 화면 한 곳에서만 편집하고 기존 `auto`·`notify`를 보존하며, 확인 실패를 최신으로 표시하지 않는다. |

### 6.3 다중 계정 관리·CLI 업데이트·호스트 재연결 확인 (Multi-Account / CLI Updates / Reconnect)

설정 공급자 화면(`/settings/providers`)에서 다중 계정과 CLI 업데이트 탭을 전환하고, 프로젝트별 기본 계정·별칭·개별 로그아웃·연결 해제·모바일 계정 전환 허용을 관리하며, 비인가 화면에서 호스트 재연결을 재확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (공급자 계정·CLI 탭) | `testid:provider-tab-accounts`, `testid:provider-tab-cli-updates`, `testid:accounts-project-select`, `testid:change-project-default-account-btn`, `testid:connection-troubleshoot-btn`, `testid:mobile-account-switch-toggle`, `testid:detail-set-project-default-btn`, `testid:detail-rename-alias-btn`, `testid:rename-alias-save-btn`, `testid:detail-individual-logout-btn`, `testid:detail-disconnect-account-btn`, `testid:confirm-impact-action-btn`, `testid:provider-diagnostics-expand` | `/settings/providers` 로컬 소유자 세션 (`provider-accounts.tsx`) | `testid:provider-tab-accounts`와 `testid:provider-tab-cli-updates`로 계정·CLI 업데이트 탭을 전환한다. 프로젝트 선택(`testid:accounts-project-select`) 후 `testid:change-project-default-account-btn` 또는 계정 상세의 `testid:detail-set-project-default-btn`으로 기본 계정을 지정하고, `testid:connection-troubleshoot-btn`과 `testid:mobile-account-switch-toggle`로 연결 점검 및 모바일 전환 허용을 조작한다. 상세 패널에서 `testid:detail-rename-alias-btn`→`testid:rename-alias-save-btn`으로 별칭을 저장하고, `testid:detail-individual-logout-btn`·`testid:detail-disconnect-account-btn` 클릭 시 영향 확인창의 `testid:confirm-impact-action-btn`으로 실행을 확정한다. 진단 표는 `testid:provider-diagnostics-expand`를 눌러야 펴지고, 그때 서버에 묻는다. · [최신 시안 #4388](../design/nara/Nara-설정-비교.html?screen=updates&platform=web&layout=b)에서는 계정별로 중복 표시하지 않는다. 자동 설치가 꺼져도 조회 가능한 CLI의 버전 차이를 알린다. 조회 미지원과 직접 관리를 구분한다. 휴대폰과 터치 중심 웹에서는 연결한 컴퓨터의 도구 상태만 확인한다. 설치 확인 중에 접거나 연결이 끊기면 다시 확인해야 한다. |
| Web (호스트 재연결 확인) | `testid:host-reconnect-recheck-btn` | 인증 만료·호스트 미연결 화면 (`unauthorized.tsx`) | `testid:host-reconnect-recheck-btn` 클릭 시 현재 호스트 연결과 인증 상태를 다시 조회한다. |

### 6.4 페어링 기기 조회 지원 확인 (Device Query Discovery, #2371)

설정 연결 화면(`/settings/connections`)에서 페어링된 `mobile:standard` 기기·봇 ID·대화 ID별 조회 지원 종류와 현재 허용·사용 가능 종류를 읽기 전용으로 확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:device-discovery-select`, `testid:device-discovery-bot-id`, `testid:device-discovery-conversation-id`, `testid:device-discovery-check`, `testid:device-discovery-result`, `testid:device-discovery-supported`, `testid:device-discovery-allowed`, `testid:device-discovery-available`, `testid:device-discovery-error` | 로컬 소유자 세션(`!remote`), `personal_assist.device_query` 활성, `mobile:standard` 페어링 기기 1대 이상, 기기 로그아웃 요청 미진행 (`device-query-support.tsx`) | `testid:device-discovery-select`로 기기를 선택하고 `testid:device-discovery-bot-id`·`testid:device-discovery-conversation-id`를 입력한다(세 값 중 하나라도 비거나 조회 중이면 `testid:device-discovery-check` 비활성). 입력값을 바꾸면 이전 결과·오류를 즉시 비우고 이전 요청 응답을 버린다. `testid:device-discovery-check` 클릭 시 `POST /api/personal-connections/device/discovery` 조회 결과를 `testid:device-discovery-result`(온라인/오프라인·기기 ID, `testid:device-discovery-supported`, `testid:device-discovery-allowed`, `testid:device-discovery-available`)에 표시하고 실패 시 `testid:device-discovery-error`(`role="alert"`)를 표시한다. |

### 6.5 휴대폰에 한 번만 물어보기 (Device Query, #2849)

채널 화면(`/channels`)의 연결 관리 탭에서 페어링된 `mobile:standard` 휴대폰에 오늘과 내일의 바쁜 시간 또는 고른 연락처 한 건을 한 번 묻는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:device-ask`, `testid:device-ask-phone`, `testid:device-ask-bot`, `testid:device-ask-prepare` | 로컬 소유자 세션(`!remote`). 서버가 `personal_assist.device_query` 표지를 알려 줄 때만 보인다. 표지가 꺼져 있으면 질문마다 `켜기`만 보이고 조회 경로를 부르지 않는다. 휴대폰이 없으면 연결 화면으로 가는 단추만 보인다 (`device-ask.tsx`) | 휴대폰과 봇을 고르고 질문마다 `켜기`를 누르면 `PUT /api/personal-connections/device-permission`으로 저장한다. 휴대폰이 준비되기 전에는 `testid:device-ask-prepare` 안내만 보이고 `물어보기`는 보이지 않는다. 준비되면 `물어보기`가 `POST /api/personal-connections/device/query`를 한 번 보낸다. 답은 화면에만 보이고 휴대폰·봇을 바꾸거나 `지우기`를 누르면 사라진다. 답 아래의 `이 대화에 넣기`(#2851)를 누를 때만 `POST /api/personal-connections/device/insert`가 고른 봇과의 대화에 답을 한 번 넣는다. 단추 위에 AI 회사로 전달되고 기록에 남는다는 글이 먼저 보인다. 허용이 바뀌었거나 꺼졌으면 넣지 않고 답을 지운다. 봇의 AI가 글을 따로 기억하지 않게 막을 수 있는지 모르면 넣지 않고 그 까닭을 보여 준다. 봇은 고르는 목록에서 숨기지 않는다. 거절·시간 초과·꺼짐은 서로 다른 글로 보인다. |

### 6.6 사용 한도에 걸린 대화 이어 가기 (#2765)

사용 한도로 멈춘 대화에서 다시 쓸 시각을 보고, 같은 프로바이더의 다른 계정으로 이어 가는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:usage-limit-card`, `testid:usage-limit-outlook` | 마지막 턴이 `usage_limit_reached`로 실패한 대화(`/sessions/:id`). 계정 고르기는 같은 프로바이더의 확인된 다른 계정이 있을 때만 보인다 (`usage-limit-card.tsx`) | 계정을 고르고 단추를 누르면 `POST /api/sessions/:id/switch-account`를 부른다. 여러 계정 로그인(`providers.multi_account_login`)이 꺼져 있으면 같은 대화의 계정이 바뀌고 `다시 시도하기`가 나온다. 켜져 있으면 새 대화가 열리고 이전 대화는 그대로 남는다. `@봇`을 부른 턴처럼 누구의 한도인지 모르면 계정 이름, 계정 고르기, `다시 시도하기`가 없다. |

---

## 7. 시장 조사 봇·스킬·MCP 마켓플레이스 (Market Research Bot + Skills)

시장 조사(`market-research`) 내장 봇·추천 팩과 `deep-research`·`control-desk` 등 번들 스킬, MCP 마켓플레이스, 스킬 동기화 상태를 관리하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:add-bot-curated-packs-btn`, `gpui-id:bots-open-mcp-marketplace`, `gpui-id:mcp-marketplace-pane`, `gpui-id:mcp-search-box`, `gpui-id:mcp-marketplace-refresh`, `gpui-id:agent-config-pane-root`, `gpui-id:agent-file-save`, `gpui-id:loaded-session-fetch-btn` | 봇 또는 설정·에이전트 구성 진입 | `gpui-id:add-bot-curated-packs-btn`에서 추천 봇 팩 확인 → `gpui-id:bots-open-mcp-marketplace`로 `gpui-id:mcp-marketplace-pane` 열고 `gpui-id:mcp-search-box` 검색 → `gpui-id:agent-config-pane-root`에서 스킬·에이전트 파일 편집 및 `gpui-id:loaded-session-fetch-btn`으로 로드된 스킬 확인 |
| Web | `testid:bot-pack-gallery`, `testid:bot-pack-installer-modal`, `testid:bot-skills-panel`, `testid:agents-page`, `testid:config-file-editor`, `testid:agents-mcp-subtab-marketplace`, `testid:mcp-marketplace-view`, `testid:mcp-marketplace-search`, `testid:mcp-marketplace-status` | `/bots` 또는 `/agents` 경로 진입 | `testid:bot-pack-gallery`에서 팩 설치 모달(`testid:bot-pack-installer-modal`) 열기 → `testid:bot-skills-panel` 및 `testid:agents-page`(`testid:config-file-editor`)에서 읽기 전용 스킬 목록·파일 확인 → `testid:agents-mcp-subtab-marketplace`에서 `testid:mcp-marketplace-view` 검색(`testid:mcp-marketplace-search`) |
| iOS | `ios-id:bot-catalog-desktop-only-banner`, `ios-id:pre-send-mcp-preview-card` | 페어링된 iOS 세션 | 봇 카탈로그에서 데스크톱 전용 안내(`ios-id:bot-catalog-desktop-only-banner`) 확인, MCP 도구 사전 미리보기 카드(`ios-id:pre-send-mcp-preview-card`) 노출 확인 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 세션 | 봇 스레드에서 시장 조사 봇 선택 및 응답 산출물 확인(데스크톱 전용 카탈로그 경계 준수) |
| Server API | `api:/api/agent-config/skills`, `api:/api/agent-config/mcp`, `api:/api/mcp-marketplace/catalog` | 인증된 세션 | 번들 스킬 목록(`control-desk` 포함), MCP 카탈로그 반환 (`/api/skills/sync/*`는 기본 빌드 비활성 `404 feature_disabled`, `--features skills-sync` 빌드 전용) |

### 7.1 설정 파일 충돌 복구·스킬 동기화·MCP 설치 서랍 및 호출 가능 도구 검색

에이전트 설정 파일의 외부 갱신 반영, 스킬 동기화 수동 실행, MCP 설치 서랍의 네이티브 동기화·단계 제어, 활성 설치본의 호출 가능 MCP 도구 검색을 수행하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (설정 파일 충돌 복구) | `testid:config-file-reload-latest-btn` | `/agents` 설정 파일 편집기에서 미저장 초안 보유 중 디스크 본문이 동기화로 갱신됨 (`config-file-editor.tsx`) | 디스크 갱신 알림(`config-file-disk-updated`)이 미저장 초안을 덮어쓰지 않고 보존한 상태에서 `testid:config-file-reload-latest-btn`을 클릭하면 최신 디스크 본문을 편집기에 반영한다. |
| Web (스킬 동기화) | `testid:skills-sync-refresh-btn`, `testid:skills-sync-run-btn` | `/agents` 스킬 동기화 패널(`skill-sync-panel.tsx`) | `testid:skills-sync-refresh-btn`으로 동기화 상태와 제안 목록을 다시 불러온다. `testid:skills-sync-run-btn`으로 수동 동기화를 실행해 적용·제거 건수 또는 거절 사유를 표시한다(기본 빌드의 `feature_disabled` 상태나 실행 중에는 비활성). |
| Web (봇 역할 팩 재시도) | `testid:bot-role-packs-retry-btn` | 역할 팩 목록 조회 실패 상태(`bot-pack-gallery.tsx`) | 오류 안내(`bot-role-packs-error`) 안에서 `testid:bot-role-packs-retry-btn`을 누르면 역할 팩 목록 조회를 다시 요청한다. |
| Web (MCP 설치 서랍·도구 검색) | `testid:mcp-install-cancel-btn`, `testid:mcp-install-back-btn`, `testid:mcp-tool-search-input` | `/agents` MCP 마켓플레이스 화면 및 설치 서랍(`McpInstallDrawer.tsx`, `McpMarketplaceView.tsx`) | 설치 확정 요청은 네이티브 설정 파일 동기화 체크박스 없이 `syncNativeFiles: false`로 고정 전송한다. 1단계 `testid:mcp-install-cancel-btn`은 입력 중인 시크릿과 승인 상태를 비우고 서랍을 닫으며, 2단계 `testid:mcp-install-back-btn`은 승인 상태를 무효화하고 1단계로 돌아간다. 연결 시험을 통과해 활성화된 설치본이 있을 때 `testid:mcp-tool-search-input`으로 호출 가능 도구를 이름·설명·설치본 ID 기준으로 필터링한다. |
| Web (MCP 원격 레지스트리 호스트) | `testid:mcp-remote-registry-host-input`, `testid:mcp-remote-registry-host-add` | `/settings` 원격 MCP 레지스트리 호스트 설정(`mcp-remote-registry-hosts-settings.tsx`) | 소유자 권한 및 연결 유지 상태에서 `testid:mcp-remote-registry-host-input`에 호스트명을 입력하고 `testid:mcp-remote-registry-host-add`로 허용 목록에 추가한다(읽기 전용·연결 끊김 시 비활성). |

---

## 8. 구독 기반 병렬 리뷰 슬롯 설정 (Subscription-Aware Parallel Review)

로그인된 Claude·Codex·AGY 구독 상태를 읽어 리뷰 단계 슬롯·모델·추론 강도와 순차/병렬 실행 상한(`max_parallel`), 프로젝트 `single` 리뷰 하한을 제어하고 실행 카드에 원장 스냅샷 기반 리뷰어 배지를 표시하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:af-workflow-modal`; `gpui-id:af-review-panel`, `gpui-id:af-review-subscription-summary`, `gpui-id:af-review-refresh-status`, `gpui-id:af-review-parallel-1`, `gpui-id:af-review-parallel-2`, `gpui-id:af-review-degraded-notice`, `gpui-id:af-review-floor-toggle`, `gpui-id:af-review-stage-summary`, `gpui-id:af-review-preflight-banner`, `gpui-id:af-run-reviewers`, `gpui-id:af-run-review-independence` (hidden: `af.parallel_review`) | 프로젝트 열림, `afdesk/6` 지원 (`af.parallel_review` 능력 표지 활성 시) | `af.parallel_review` 기본 `unavailable(disabled)`에서는 11개 리뷰 선택자를 모두 숨기고 리뷰 상태 조회를 실행하지 않음. 표지 활성 시 `gpui-id:af-workflow-modal` 리뷰 단계에서 `gpui-id:af-review-panel`·`gpui-id:af-review-subscription-summary`·`gpui-id:af-review-stage-summary` 확인, `usable_count < 2` 시 `gpui-id:af-review-parallel-2` 숨김 및 `gpui-id:af-review-degraded-notice` 표시, `gpui-id:af-review-floor-toggle` 확인 모달 거쳐 전환, 시작 모달 `gpui-id:af-review-preflight-banner`·작업 목록 `gpui-id:af-run-reviewers`/`gpui-id:af-run-review-independence` 표시 |
| Web | `testid:af-review-panel`, `testid:af-review-subscription-summary`, `testid:af-review-refresh-status`, `testid:af-review-parallel-1`, `testid:af-review-parallel-2`, `testid:af-review-degraded-notice`, `testid:af-review-floor-toggle`, `testid:af-review-stage-summary`, `testid:af-review-preflight-banner`, `testid:af-run-reviewers`, `testid:af-run-review-independence`, `testid:code-review-settings`, `testid:code-review-project-select`, `testid:code-review-refresh-btn`, `testid:code-review-parallel-switch`, `testid:code-review-max-rounds-select`, `testid:code-review-floor-toggle-btn`, `testid:code-review-floor-confirm-btn`, `testid:code-review-floor-cancel-btn`, `testid:code-review-slot-add-btn`, `testid:code-review-slot-remove-btn`, `testid:code-review-backup-add-btn`, `testid:code-review-backup-up-btn`, `testid:code-review-backup-down-btn`, `testid:code-review-backup-remove-btn`, `testid:code-review-save-btn`, `testid:code-review-reset-btn`, `testid:code-review-reload-conflict-btn` (hidden: `af.parallel_review`) | `/af`, 작업 시작·흐름 편집 다이얼로그 또는 `/settings/code-review` 열림 (`af.parallel_review` 능력 표지 활성 시) | `af.parallel_review` 기본 `unavailable(disabled)`에서는 리뷰 패널·설정 섹션 선택자를 모두 숨기고 조회를 실행하지 않음. 표지 활성 시 `/settings/code-review`(`testid:code-review-settings`)에서 프로젝트(`testid:code-review-project-select`)를 선택해 구독 0·1·복수 상태·실제 동시성·정족수·잠금 사유·5시간/주간 한도 및 실행 상태를 확인하고, 병렬(`testid:code-review-parallel-switch`), 슬롯 수와 독립된 최대 라운드 1~3(`testid:code-review-max-rounds-select`), 슬롯 추가/제거(`testid:code-review-slot-add-btn`, `testid:code-review-slot-remove-btn`), 대체 후보 순서(`testid:code-review-backup-add-btn`, `testid:code-review-backup-up-btn`, `testid:code-review-backup-down-btn`, `testid:code-review-backup-remove-btn`), 하한 전환(`testid:code-review-floor-toggle-btn`, `testid:code-review-floor-confirm-btn`, `testid:code-review-floor-cancel-btn`)을 조작해 `PUT /api/af/review/config`(`testid:code-review-save-btn`, `testid:code-review-reset-btn`)로 저장한다. 구버전 kit(`afdesk/9` 미지원)에서는 저장을 잠그고 거짓 저장을 표시하지 않으며, 판 충돌 시 미저장 초안을 유지한 채 `testid:code-review-reload-conflict-btn`으로 최신 정책을 다시 불러온다. 기존 `testid:af-review-panel`·실행 카드 원장 스냅샷(`testid:af-run-reviewers`, `testid:af-run-review-independence`) 동작도 유지한다 |
| iOS | 데스크톱(`GPUI`/`Web`) 전용 리뷰 슬롯 제어(모바일은 실행 목록 상태 배지만 조회) | 페어링된 iOS 세션 | 실행 요약 카드에서 원장 기반 실행 상태를 표시하고 데스크톱 전용 리뷰 구성 경계 유지 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 세션 | 실행 상태 조회 화면과 데스크톱 전용 리뷰 구성 경계 일치 확인 |
| Server API | `api:/api/af/review` | 인증된 세션, 프로젝트 ID 지정 | `/status`·`/config`·`/floor`: 구독·로그인 기반 `units`·`usableCount`·`drift` 반환, `PUT` 비사용 가능 공급자 `409 provider_unusable`·잘못된 강도 `422 invalid_effort` 거부, `POST` `confirm: true` 필수 검증 |

---

## 9. 구버전 홈 요청 기록 · 신규 화면과 검수에서 제외

이 절은 이전 버전의 경로를 찾는 용도로만 둡니다. 홈과 홈 전용 전달 기능은 이번 시안과 구현, 인수 시험에서 제외합니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:home-pm-target-all`, `gpui-id:home-project-ambiguity-dismiss`, `gpui-id:home-project-delivered-open`, `gpui-id:home-project-delivered-dismiss`, `gpui-id:home-project-failed-dismiss` | 등록된 활성 프로젝트 1개 이상, E-Stop 해제 | 프로젝트 없는 대화의 대상 바에서 `gpui-id:home-pm-target-all` 또는 프로젝트 칩을 선택하거나 `/pm` 지시어를 입력해 전송 → 단일 일치 시 전달 완료 카드(`gpui-id:home-project-delivered-open`, `gpui-id:home-project-delivered-dismiss`) 표시, 모호할 때 후보 선택 카드(`gpui-id:home-project-ambiguity-dismiss`) 표시, 실패 시 `gpui-id:home-project-failed-dismiss` 표시 |
| Web | `testid:home-project-target-picker`, `testid:home-project-target-select`, `testid:home-project-target-clear`, `testid:home-project-request-sending`, `testid:home-project-ambiguity-card`, `testid:home-project-ambiguity-candidates`, `testid:home-project-ambiguity-error`, `testid:home-project-request-delivered`, `testid:home-project-request-error` | 격리 로컬 서버, 등록된 활성 프로젝트 1개 이상 | 전체 대화(`/sessions/$sessionId`, 오케스트레이터 세션) 입력창 `testid:home-project-target-picker`(`testid:home-project-target-select`, `testid:home-project-target-clear`) 또는 `/pm`·`/project` 지시어로 전송 → 진행 중 `testid:home-project-request-sending` 표시 → 단일 일치 시 `testid:home-project-request-delivered` 표시, 모호할 때 `testid:home-project-ambiguity-card`와 `testid:home-project-ambiguity-candidates`(오류 시 `testid:home-project-ambiguity-error`) 표시, 요청 실패 시 `testid:home-project-request-error` 표시 |
| iOS | `ios-id:home-project-target`, `ios-id:home-project-request-sending`, `ios-id:home-project-ambiguity-card`, `ios-id:home-project-ambiguity-candidates`, `ios-id:home-project-ambiguity-error`, `ios-id:home-project-request-delivered`, `ios-id:home-project-open-session`, `ios-id:home-project-request-error` | 페어링된 iOS 세션, 활성 프로젝트 1개 이상 | 홈에서 `ios-id:home-project-target`을 열어 프로젝트를 선택하거나 `/pm`·`/project` 지시어를 입력해 전송 → 진행 중 `ios-id:home-project-request-sending` 표시 → 단일 일치 시 `ios-id:home-project-request-delivered`(`ios-id:home-project-open-session`) 표시, 모호할 때 `ios-id:home-project-ambiguity-card`와 `ios-id:home-project-ambiguity-candidates`(오류 시 `ios-id:home-project-ambiguity-error`) 표시, 요청 실패 시 `ios-id:home-project-request-error` 표시. 대상을 해제하려면 `ios-id:home-project-target`을 다시 열고 ‘프로젝트 없이’ 선택 |
| Android | `android-tag:home-project-target-picker`, `android-tag:home-project-target-clear`, `android-tag:home-project-request-sending`, `android-tag:home-project-ambiguity-card`, `android-tag:home-project-ambiguity-candidates`, `android-tag:home-project-ambiguity-error`, `android-tag:home-project-request-delivered`, `android-tag:home-project-open-session`, `android-tag:home-project-request-error`, `android-tag:project-target-permission` | 페어링된 Android 세션, 활성 프로젝트 1개 이상 | 홈에서 `android-tag:home-project-target-picker`로 프로젝트를 선택하거나 `/pm`·`/project` 지시어를 입력해 전송 → 진행 중 `android-tag:home-project-request-sending` 표시 → 단일 일치 시 `android-tag:home-project-request-delivered`(`android-tag:home-project-open-session`) 표시, 모호할 때 `android-tag:home-project-ambiguity-card`와 `android-tag:home-project-ambiguity-candidates`(오류 시 `android-tag:home-project-ambiguity-error`) 표시, 요청 실패 시 `android-tag:home-project-request-error` 표시, 해제 시 `android-tag:home-project-target-clear` 동작. 프로젝트를 고른 뒤 선택 시트를 다시 열면 `android-tag:project-target-permission`에 실행 권한과 설명이 보인다(휴대폰에서는 확인만 가능) |
| Server API | `api:/api/orchestration` | 인증된 세션, 활성 프로젝트 등록 | `POST /api/orchestration/home/project-request`(단일 대상 즉시 전달 `delivered` 또는 모호 대상 `ambiguous_project_target` 카드 반환, `wakes: 0`), `POST /api/orchestration/home/project-request/{binding_id}/confirm`(보류 중인 확인 요청을 1회 확정해 `delivered` 반환, 중복 확정·원문 불일치·대상 상태 변경(`targetEpoch` 불일치) 시 `409` 거부) |

---

### 9.1 구버전 홈 전달 기록 · 제외

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:home-project-delivered-project`, `testid:home-project-evidence-link` | 전체 대화에서 특정 프로젝트 담당자에게 요청을 전달한 상태 | 전달 카드의 프로젝트 이름으로 대상 프로젝트를 연다. 담당자 대화 보기로 서버가 반환한 세션을 열어 요청 원문을 확인한다. 이력을 열어도 다시 전송하지 않는다. |

## 10. 정책·안전 약속 원장 (Policy & Safety Promise Ledger, ADR-0035)

`docs/adr/0035-promise-ledger-and-single-policy-function.md` §1·§6.1·§9.1과 `design/SPEC/CONTRACTS.md` §27·§30의 안전·정책 약속 8건을 기록합니다. 각 줄의 검증 경로는 약속 단계 요청만 적습니다. `effect` 칸 검사는 ADR-0035 §7 12번에 해당합니다.

| 기능 | 약속 (단언 / [미단언]) | 검증 경로 | 상태 | effect |
|---|---|---|---|---|
| X01 워크플로 승인 거절 (`P7`) | 단언: 거절(`{"approved": false}` 및 웹 형식 `{"output": {"approved": false}}`) 응답 HTTP 200, 0단계 `workflow_step_executions`의 `rejected` 1행·`succeeded` 0행, 다음 단계(`step_index=1`) `workflow_step_executions` 0행·`workflow_handoffs` 0행, `approved` 누락 본문 HTTP 400 거부(§30.6) | `POST /api/bots/workflows/{runId}/handoffs/{handoffId}/complete` (`api:/api/bots/workflows`) | `pass` | `R09-reject-and-protected-path-effects` |
| X02 전체 정지 중 자동화 (`P1`) | 단언: 전체 정지(E-Stop) 중 자동화 실행 요청과 일반 세션 턴 시작이 HTTP 403 `estop_active`로 거부되고 프로바이더 호출이 0건이며, 자동화 범위 일시정지는 HTTP 409 `scope_paused`, 프로젝트 자동화 일시정지는 HTTP 409 `project_paused`로 거부되고 프로바이더 호출이 0건임(§30.2·§30.3) | `POST /api/automations/{id}/run` (`api:/api/automations`) | `pass` | `R06-estop-stop-enforcement-effects` |
| X03 꺼진 프로바이더와 자동화 (`P3`) | 단언: 설정에서 끈 `codex`의 자동화 실행 요청이 HTTP 409 `provider_disabled`로 거부되고 프로바이더 호출이 0건임(§30.2·§30.4) | `POST /api/automations/{id}/run` (`api:/api/automations`) | `pass` | `R07-provider-model-policy-effects` |
| X04 봇 프로바이더 대체 금지 (`P5`) | 단언: 설정에서 끈 `codex` 봇의 메시지 요청(HTTP 201)이 비동기 종결 상태 `failed`·사유 코드 `provider_disabled`로 끝나고 다른 프로바이더 대체를 포함한 프로바이더 호출이 0건임(§30.2·§30.4) | `POST /api/bots/{botId}/messages` (`api:/api/bots`) | `pass` | `R07-provider-model-policy-effects` |
| X05 설정 파일 쓰기의 `.git` 보호 (`P8`) | 단언: `PUT /api/agent-config/file`과 `PUT /api/files`의 프로젝트 `.git/config`, `.git/hooks/*`, `.agent-flow/*`, 대소문자 `.GIT/config`, `a/../.git/config`, 심볼릭 링크 경유 쓰기 요청이 모두 HTTP 403 `forbidden_file`로 거부되고 `.git`·`.agent-flow` 파일 및 백업이 생성·변경되지 않으며, 보호 경로를 쓰기 대상으로 삼는 실행 시작 요청은 HTTP 403 `protected_path`로 거부되고 프로바이더 호출이 0건임(§30.2·§30.6) | `PUT /api/agent-config/file` (`api:/api/agent-config/file`), `PUT /api/files` (`api:/api/files`) | `pass` | `R09-reject-and-protected-path-effects` |
| X06 QA 임대·결속 증거·세션 승인자 (`§27`) | 단언: 임대 없는 QA 보고는 HTTP 409 `lease_required`로 거부되고 시도가 `queued`로 유지되며, `started` 전 `leased` 보고는 HTTP 409 `invalid_attempt_state`, 증거·`appQaRunId` 누락 `PASS`는 `BLOCKED`(`binding_mismatch`)로 강등되고 6고리 결속과 필수 시험 통과가 모두 맞을 때만 `PASS`(`isAfRunDone: false`)·선기록 우선(`409 result_conflict`)을 지키며, QA 승인자는 본문이 아닌 인증 세션에서 사람이 읽는 라벨(`approvedBy`: `"local-human"`·모바일 기기 이름·SSH attach 라벨(SSH attach는 e2e만), UUID 비노출)과 행위자 종류(`approvedByKind`: `desktop_owner`\|`mobile_standard`\|`ssh_attach`)로 기록·CAS 멱등(`mobile:readonly` `403 forbidden`)임(§27.2–§27.5) | `POST /api/qa/requests/{requestId}/approve` (`api:/api/qa/requests`), `POST /api/qa-node/jobs/{requestId}/{platform}/{attempt}/report` (`api:/api/qa-node`) | `pass` | `R10-qa-lease-evidence-and-session-approver-effects` |
| X06b QA 투영 커밋 SHA 채움·위조 차단 (`§27.1·§27.2`) | 단언: Rust 호스트 `AfProjector`가 `af status --all --board`·`--watch --events`로 `<home>/projection.db`를 채우며, 추적 프로젝트의 `POST /api/qa/requests`는 본문 `commitSha` 생략/`null`/빈 문자열 시 투영 `prs[].sha`로 채우고 본문 SHA 불일치는 HTTP 409 `commit_sha_mismatch`, PR 없는·알 수 없는 `afRun`은 HTTP 409 `pr_required`(절대 git HEAD 폴백 금지), `afRun` 생략은 HTTP 400 `invalid_request`, 불완전·손상 투영 DB는 HTTP 500으로 차단함. 미추적 `projectId`(`projection.db` 부재 또는 미등록 프로젝트 호환 경로)는 본문 `commitSha` 호환을 유지하고 생략/빈 값 시 서버가 등록된 프로젝트 Git 루트의 `HEAD^{commit}`을 직접 결정함(`#3220`, 미등록 `404 project_not_found`, 보관 `409 project_archived`, 비-git/하위 비-git/커밋 없음/경로 불일치 `409 commit_sha_unavailable`, 타임아웃 `504 commit_sha_timeout`, 실행 실패 `502 commit_sha_resolution_failed`, 원시 stderr 비노출, 단일 `agentflow.db` 쓰기 트랜잭션 내 `archived_at`·`projects.path` 원자적 재검사 및 삽입 직전 `projection.db` 재조회; Rust e2e: `af_projection_recovery_e2e::qa_request_commit_sha_enforced_from_live_af_projection_and_web_body_without_sha`, `qa_lease_evidence_session_approver_e2e::qa_request_commit_sha_resolves_from_af_projection_and_fails_closed`, `qa_commit_sha_and_artifact_g4::real_server_resolves_commit_sha_from_repo_and_enforces_errors_and_mobile_scope`) | `POST /api/qa/requests` (`api:/api/qa/requests`) | `pass` | `X06b-qa-projection-commit-sha-enforcement` |
| X07 권한 축소·승격 출처·블랙박스 (`P2·P6·P9`) | 단언: 요청 본문 `approvedAutonomy:"full"`과 `mobile:standard` 승격 시도가 세션 권한 `supervised` 이하로 축소되고 무인 승인 질문은 `--permission-mode=dontAsk`로 닫히며, `mobile:standard`의 권한·블랙박스 설정 변경은 HTTP 403 `owner_required`로 거부되고, 소유자·부모 상한과 블랙박스 노드(`<= auto`) 모두 전체 우회 인자(`--dangerously-skip-permissions`, `--dangerously-bypass-approvals-and-sandbox`)를 넘기지 않음(§30.2·§30.5) | `POST /api/automations/{id}/run` (`api:/api/automations`), `POST /api/sessions` (`api:/api/sessions`) | `pass` | `R08-autonomy-and-blackbox-policy-effects` |

### 10.1 미배선·보류 웹 표면 숨김 (ADR-0035 §5, PR9)

소유자 결정 3과 ADR-0035 §5·`CONTRACTS.md` §28에 따라 웹에서 미배선·보류 상태인 아래 표의 표면을 서버 능력 표지(`unavailable(disabled)`)로 가립니다. 코드·DB 열·설정 키는 지우지 않으며, 효과 여정이 통과하는 후속 PR(PR17 이후)에서 표지를 켭니다.

워크플로의 AI·검토·위임 단계(`bots.workflow_handoff_steps`, ADR-0035 §5.1 (L186))와 아래 `#2362`(PR `#2532`) 3종·`#2363`(PR `#2539`) 2종, 모두 5종은 서버 표지가 `available`로 전환된 조건부/사용 가능 표시이므로 아래 숨김 표에 넣지 않습니다. 현재 서버 표지 행(`server-rs/crates/af-desk-server/src/capability/bots.rs`, `server-rs/crates/af-desk-server/src/capability/channels.rs`, `server-rs/crates/af-desk-server/src/capability/sessions.rs`, `server-rs/crates/af-desk-server/src/capability/misc.rs`)의 상태는 모두 `available`입니다.

- `testid:workflow-add-step-kind`의 `delegate_af` 선택지는 `isCapabilityAvailable`이 `bots.workflow_handoff_steps`를 사용 가능으로 판정할 때만 보입니다. 판정이 거짓이면 숨깁니다.
- 웹은 `ai`와 `review`를 표시하고 `delegate_af`만 서버 표지로 거릅니다(`app/apps/web/src/components/bots/workflow-builder.tsx:781`). Mac의 현행 제한은 아래와 같습니다.
- 서버는 `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs`의 `workflow_step_executable`에서 `delegate_af`를 표지가 `available`일 때만 실행 가능으로, `ai`·`review`를 실행 가능(`true`)으로 판정합니다(`#2362`, PR `#2532`).
- 승인은 완료가 아닙니다. 검증이 없는 `delegate_af` 성공 단계는 "승인 기록 · 코딩 검증 미확인"으로 표시합니다.
- 워크플로 트리거·스킬 지정(`bots.workflow_triggers_skills`, ADR-0035 §5.1 (L187)): `testid:workflow-trigger-section`, `testid:workflow-skills-section` 및 카드 트리거 표시는 표지가 `available`일 때 노출됩니다(`workflow-builder.tsx`).
- 워크플로 예약 시간대(#5226, `bots.workflow_triggers_skills` 내부): `testid:workflow-timezone-select`(시간대 선택, 신규 기본 브라우저 시간대·기존 시간대 미지정 시 서버 시간대 옵션), `testid:workflow-schedule-dst-note`(서머타임 지역 안내), `testid:workflow-schedule-server-tz-note`(시간대 미지정 기존 예약 안내), `testid:workflow-schedule-preview`(다음 실행 시각 3개; 시간대가 지정되면 서버 미리보기, 미지정 기존 예약은 서버 시간대 미노출로 틀린 시각 대신 안내 표시). 모두 `workflow-builder.tsx`에 구현됨.
- 루틴의 "깨어나면 한 번 실행"(`bots.routine_run_once_on_wake`, ADR-0035 §5.1 (L208)): `testid:routine-missed-policy-select` 내 `run_once_on_wake` 선택지는 표지가 `available`일 때 노출됩니다(신규 기본값 `skip`, 기존 저장값 편집 시 보존; `routine-editor.tsx`).
- 웹훅으로 봇 깨우기 카드(`channels.webhook_bot_wake`, ADR-0035 §5.2 (L224)): `testid:catalog-webhook-ingress-card`는 표지가 `available`일 때 노출됩니다(`connector-catalog.tsx`).
- `prFeedback` 설정(`sessions.pr_feedback`, ADR-0035 §5.1 (L201)): `testid:settings-pr-feedback-row`는 표지가 `available`일 때 노출됩니다(`sections-core.tsx`). 서버는 받은편지함 항목과 `session.pr_feedback` 자동화 이벤트를 만들며, 세션에 메시지를 직접 보내지 않습니다.
- `continueAfterRestart` 설정(#4952): `testid:settings-continue-after-restart-row`는 서버가 `sessions.continueAfterRestart` 값을 답할 때만 보입니다. 기본은 켜짐이고, 끄면 `이어 하기` 버튼으로만 계속합니다.
- 끊긴 대화의 `이어 하기`(#4952): `testid:restart-resume`는 `GET /api/sessions/resumable`에 그 대화가 있고 실행 중이 아닐 때 입력창 위에 보입니다. `testid:restart-resume-btn`을 누르면 사라지고 대화가 이어집니다.
- 보조 모델 설정(`utilityModel`, `settings.utility_model`, ADR-0035 §5.1 (L202)): `testid:settings-utility-model-section`, `testid:settings-rail`·`testid:settings-section-picker` 및 명령 팔레트 `utility` 항목은 표지가 `available`일 때 노출됩니다(`sections-core.tsx`, `settings.tsx`, `command-palette.tsx`). 보조 모델이 `auto`면 설정 일반의 후속 프롬프트 줄에 까닭이 보이고, `testid:settings-followups-utility-link`를 누르면 보조 모델 설정으로 갑니다.

단계별 모델 설정·배지(`af.stage_models`, ADR-0035 §5.1 (L197))와 노력 수준 `max` 선택지(`af.effort_max`, ADR-0035 §5.1 (L199))는 조건부 표시이므로 아래 표에 넣지 않습니다. 서버는 `server-rs/crates/af-desk-server/src/capability/misc.rs:387–401`에서 `af` CLI 능력 조회 결과로 두 표지의 상태를 각각 정합니다. 조회 결과가 없으면 둘 다 `unavailable(disabled)`입니다.

- `testid:af-workflow-model-summary`는 `af.stage_models`가 `available`일 때만 보입니다. `testid:af-start-model-source-badge`는 여기에 더해 흐름 기본값을 적용했거나 직접 바꿨을 때만 보입니다.
- `testid:af-task-effort-select`의 `max` 선택지는 `af.effort_max`가 `available`이고 고른 모델이 `max`를 지원할 때만 보입니다. codex의 모델·노력 수준 선택은 아래 `af.unverified_start_models` 행대로 숨깁니다.
- `testid:af-wf-default-effort-select`는 `testid:af-workflow-model-summary` 안에 있어 `af.stage_models`도 `available`이어야 보입니다. `max` 선택지는 `af.effort_max`가 `available`이 아니면 뺍니다.

자동화 확장 가드(`automations.extended_guards`, ADR-0035 §5.1 (L191–L192))는 조건부 표시이므로 아래 표에 넣지 않습니다. 현재 서버 표지 행(`server-rs/crates/af-desk-server/src/capability/misc.rs`)의 상태는 `available`입니다(`routes: []`).

- `testid:automation-extended-guards`는 `isCapabilityAvailable`이 `automations.extended_guards`를 `available`로 판정할 때만 보입니다.
- `overlapPolicy`의 `queue`는 크론·이벤트 겹침을 `skip-if-running`처럼 `overlap`으로 건너뜁니다. 자동 대기 실행은 아직 없습니다.
- `maxConcurrent`는 유효 프로젝트별 동시 실행 수(저장값 `1`은 `run-anyway`와 수동 `force`를 막지 않음), `maxPerDay`는 UTC 달력일 기준, `quietHours`는 기본 프로젝트 시간대의 일정·이벤트 실행 전용(`catchUpMissed=false`일 때 건너뛴 크론 슬롯을 `skipped`로 기록, 수동 실행·수동 대기 승격 제외, 시작과 끝이 같으면 빈 구간), `catchUpMissed`는 비활성화 시간을 제외한 다운타임 복구입니다.

| 기능 | 능력 표지 ID | 숨긴 선택자 | ADR §5 근거 | 상태 |
|---|---|---|---|---|
| 리뷰 패널·구독 슬롯·실행 리뷰어 배지·코드 리뷰 설정 | `af.parallel_review` | `testid:af-review-panel`, `testid:af-review-preflight-banner`, `testid:af-review-stage-summary`, `testid:af-run-reviewers`, `testid:af-run-review-independence`, `testid:code-review-settings`, `testid:code-review-project-select`, `testid:code-review-refresh-btn`, `testid:code-review-parallel-switch`, `testid:code-review-max-rounds-select`, `testid:code-review-floor-toggle-btn`, `testid:code-review-floor-confirm-btn`, `testid:code-review-floor-cancel-btn`, `testid:code-review-slot-add-btn`, `testid:code-review-slot-remove-btn`, `testid:code-review-backup-add-btn`, `testid:code-review-backup-up-btn`, `testid:code-review-backup-down-btn`, `testid:code-review-backup-remove-btn`, `testid:code-review-save-btn`, `testid:code-review-reset-btn`, `testid:code-review-reload-conflict-btn` (hidden: `af.parallel_review`) | ADR-0035 §5.1 (L198) | `hidden` |
| `af start` codex 관리 모드 모델 선택 | `af.unverified_start_models` | codex일 때 `testid:af-task-model-select`·`testid:af-task-effort-select` 대신 `testid:af-start-codex-model-hidden`(사유 "codex 관리 모드 비용 미관측" 하나). claude 모델은 표지와 무관하게 서버 조회 목록(`runner.providers[].models`)을 그대로 보이고, 모델을 고르면 `testid:af-start-managed-notice`로 관리 모드를 알림(`CONTRACTS.md` §30.7; hidden: `af.unverified_start_models`) | ADR-0035 §5.2 (L225)·§5.3 (L231) | `hidden` |

### 10.2 미배선·보류 Mac 앱(GPUI) 표면 숨김 (ADR-0035 §5, PR10)

소유자 결정 3과 ADR-0035 §5·`CONTRACTS.md` §28에 따라 Mac 앱(`experiments/desk-gpui/`)에서 화면이 존재하는 아래 표의 미배선·보류 표면을 서버 정본 능력 표지(`unavailable(disabled)`)로 가립니다(`bots.routine_run_once_on_wake`·`automations.extended_guards`·`channels.webhook_bot_wake`는 Mac 앱에 해당 화면이 없어 해당 없음). 코드·DB 열·설정 키는 지우지 않으며, 효과 여정이 통과하는 후속 PR(PR17 이후)에서 표지를 켭니다.

워크플로의 AI·검토·위임 단계(`bots.workflow_handoff_steps`, ADR-0035 §5.1 (L186))·트리거·스킬 지정(`bots.workflow_triggers_skills`, ADR-0035 §5.1 (L187))·`prFeedback` 설정(`sessions.pr_feedback`, ADR-0035 §5.1 (L201))·보조 모델 설정(`settings.utility_model`, ADR-0035 §5.1 (L202))은 조건부/사용 가능 표시이므로 아래 숨김 표에 넣지 않습니다. 현재 서버 표지 행(`server-rs/crates/af-desk-server/src/capability/bots.rs`, `server-rs/crates/af-desk-server/src/capability/sessions.rs`, `server-rs/crates/af-desk-server/src/capability/misc.rs`)의 상태는 넷 다 `available`입니다.

- 단계 추가 팔레트(`gpui-id:wf-add-step-palette`)는 표지가 `available`일 때만 `delegate_af` 칩을 표시하고 추가를 허용합니다. `ai`·`review`는 Mac 앱 화면에서 표지 상태와 무관하게 칩을 숨기고 추가 요청도 무시합니다.
- 표지가 `unavailable`(사유 무관)이거나 능력 목록을 받지 못하면 `delegate_af`도 칩을 숨기고 추가 요청을 무시합니다. 이미 저장된 세 종류의 단계는 표지 상태 때문에 지우거나 바꾸지 않으며, 편집 후 저장해도 유지합니다.
- 서버는 `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs`의 `workflow_step_executable`에서 `ai`·`review`를 실행 가능(`true`)으로, `delegate_af`를 표지가 `available`일 때만 실행 가능으로 판정합니다(`#2362`, PR `#2532`).
- 워크플로 트리거·스킬 지정(`bots.workflow_triggers_skills`): `gpui-id:wf-trigger-section`, `gpui-id:wf-cron-field`, `gpui-id:wf-skills-section`은 서버 표지가 `available`일 때 조건부로 노출됩니다.
- `prFeedback` 설정(`sessions.pr_feedback`): `gpui-id:settings-pr-feedback-row`는 서버 표지가 `available`일 때 노출됩니다.
- `continueAfterRestart` 설정(#4952): `gpui-id:settings-continue-after-restart-row`는 서버가 `sessions.continueAfterRestart` 값을 답할 때만 보입니다.
- 보조 모델 설정(`settings.utility_model`): `gpui-id:settings-utility-model-section`은 서버 표지가 `available`일 때 노출됩니다.
- 승인은 완료가 아닙니다.

단계별 모델 설정·배지(`af.stage_models`, ADR-0035 §5.1 (L197))와 노력 수준 `max` 선택지(`af.effort_max`, ADR-0035 §5.1 (L199))는 조건부 표시이므로 아래 표에 넣지 않습니다. 서버는 `server-rs/crates/af-desk-server/src/capability/misc.rs:387–401`에서 `af` CLI 능력 조회 결과로 두 표지의 상태를 각각 정합니다. 조회 결과가 없으면 둘 다 `unavailable(disabled)`입니다.

- `gpui-id:af-wf-model-default-card`, `gpui-id:af-step-model-section`, `gpui-id:af-start-model-source-badge` 및 흐름·단계 모델 배지는 `af.stage_models`가 `available`일 때만 보일 수 있습니다. 표지가 `available`이 아니면 자동 미리 채움을 멈추고 저장 값은 보존합니다.
- `gpui-id:af-start-effort-row`, `gpui-id:af-wf-default-effort-row`, `gpui-id:af-step-effort-row`의 `max` 선택지는 `af.effort_max`가 `available`이고 노력 수준 목록에 `max`가 있을 때만 보입니다. 뒤의 두 행은 `af.stage_models`도 `available`이어야 보입니다.

| 기능 | 능력 표지 ID | 숨긴 선택자 | ADR §5 근거 | 상태 |
|---|---|---|---|---|
| 리뷰 패널·구독 슬롯·실행 리뷰어 배지 | `af.parallel_review` | `gpui-id:af-review-panel`, `gpui-id:af-review-subscription-summary`, `gpui-id:af-review-refresh-status`, `gpui-id:af-review-parallel-1`, `gpui-id:af-review-parallel-2`, `gpui-id:af-review-degraded-notice`, `gpui-id:af-review-floor-toggle`, `gpui-id:af-review-stage-summary`, `gpui-id:af-review-preflight-banner`, `gpui-id:af-run-reviewers`, `gpui-id:af-run-review-independence` (hidden: `af.parallel_review`) | ADR-0035 §5.1 (L198) | `hidden` |
| `af start` codex 관리 모드 모델 선택 | `af.unverified_start_models` | codex 관리 모드 비용 미관측. codex는 `gpui-id:af-start-codex-model-hidden`에 사유를 보인다. claude 모델은 서버 조회 목록에서 고르며 `gpui-id:af-start-managed-notice`에 실행 방식을 보인다 (hidden: `af.unverified_start_models`) | ADR-0035 §5.3 · CONTRACTS §30.7 | `hidden` |

### 10.3 모바일(Android·iOS) 숨김 및 해당 없음 (ADR-0035 §5, PR11)

소유자 결정 3과 ADR-0035 §5·§7.1에 따라 모바일의 MCP 토글 호출 사슬·코드는 삭제하지 않고 보존하며, 서버 `auth.rs:1053`이 모바일 범위의 `/api/mcp-marketplace` 쓰기 요청을 항상 HTTP 403으로 차단하므로 화면 스위치(`DsSwitch`·`Toggle`)만 기본 닫힘(`mcpToggleAvailable = false`)으로 숨기고 MCP 목록(이름·전송·상태 및 `isAttached` 배지)은 읽기 전용으로 표시합니다. 나머지 ADR-0035 §5 숨김 항목은 모바일에 화면이 없거나 런타임에 미노출되어 해당 없음으로 기록합니다.

| 항목 | 플랫폼·범위 | 처리·근거 (`파일:라인`) | ADR §5 근거 | 상태 |
|---|---|---|---|---|
| 봇별 MCP 연결 토글 | Android · iOS | `ThreadsScreens.kt:1064-1124` `DsSwitch`·`ThreadsView.swift:825-872` `Toggle`을 기본 닫힘(`mcpToggleAvailable = false`, 숨김 근거: 서버 `server-rs/crates/af-desk-server/src/auth.rs:1053` 모바일 `/api/mcp-marketplace` 쓰기 403 차단; 별도 서버 능력 표지 대체)으로 숨김. 토글 호출 사슬(`toggleBotMcpInstall`·`toggleMcpForBot`·`mcpToggled`·`canToggleMcp`·`PATCH` API/DTO) 삭제 0. MCP 목록(이름·전송·상태 및 `isAttached` 기준 `"연결됨"`/`"연결 안 됨"` 배지)과 `"MCP 연결은 데스크톱에서 바꿀 수 있습니다."` 상시 안내 | ADR-0035 §5.2 (L227) | `hidden` (서버 모바일 쓰기 403) |
| 노력 수준 `max` (`af.effort_max`) | Android · iOS | 모바일에는 `af start`·워크플로 노력 수준 선택 화면 없음. `max` 라벨은 채팅 입력창 선택기(`mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/components/ChatModelPicker.kt:84`, `ComposerModelPicker.swift:36`)에만 존재 | ADR-0035 §5.1 (L199) | `해당 없음` |
| `af start` 거부·미검증 모델 (`af.unverified_start_models`) | Android · iOS | 모바일 `af` 요청은 모델 선택 필드가 없음(Android `ApiDtos.kt:900-905` `AfOperationRequestDto`는 `mode`·`project`·`run`만 전송; iOS `SurfaceRepository.swift:145-149`는 `/api/af/act`로 `project`·`run`·`op`·`index`만 전송) | ADR-0035 §5.2 (L225) | `해당 없음` |
| iOS `"범위를 좁혀 승인"` | iOS | 서버 승인 계약 미지원으로 `.narrowScope` 분기·`narrowerOptionLabel` 제거 완료(`ApprovalResolution`은 `.approve`·`.deny`만 유지, `orderedActionButtons`는 `[.deny, .approve]` 또는 세션 도구 규칙에 따라 `[.deny]`/`[]` 반환) | ADR-0035 §5.2 (L227) | `해당 없음` (제거 완료) |
| 그 외 §5.1·§5.2 숨김 항목 9종 (`workflow_handoff_steps`, `workflow_triggers_skills`, `routine_run_once_on_wake`, `automations.extended_guards`, `stage_models`, `parallel_review`, `pr_feedback`, `utility_model`, `webhook_bot_wake`) | Android · iOS | 모바일에 해당 숨김 대상 UI 없음(루틴 편집기 `SchedulesScreen.kt:587-829`·`SchedulesView.swift:538-705`에는 놓친 실행 정책 선택 없고, 워크플로 빌더 단계·트리거·스킬 편집기 없음; Android `SettingsScreens.kt:154`·iOS `SettingsViews.swift:462`의 `quietHours`는 자동화 가드가 아니라 기기 로컬 알림 방해 금지 설정) | ADR-0035 §5.1 (L186–L208), §5.2 (L224) | `해당 없음` |

---

## 11. 정적 검증 포인터

`sh tools/check-skills-ci.sh`(`af-feature-map-check --self-test` 포함)와 `.agent-flow/checks/control-desk-sync.sh`가 누락 토큰과 번들 락 불일치를 비영 종료 코드(`1`)로 차단합니다.

---

## 12. 프로젝트 작업 상세 복귀 · 이슈/PR 탐색 (Task Detail Reopen & GitHub Navigation, #1191)

프로젝트 작업 탭에서 작업 카드 제목·실행 번호로 상세 서랍을 열고 닫은 뒤 1클릭 재열기·포커스 복원을 보장하며, 대량 GitHub 이슈·PR 목록을 분리 탭·검색·필터·50건 페이지네이션으로 탐색하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (작업 상세·검색) | `testid:project-work-section-tabs`, `testid:work-section-tab-tasks`, `testid:project-work-scroll`, `testid:project-work-drawer`, `testid:project-work-drawer-toggle`, `testid:project-work-drawer-topbar-close`, `testid:af-task-count`, `testid:af-task-search-input`, `testid:af-task-search-clear`, `testid:af-task-state-filter`, `testid:af-cards-search-empty`, `testid:af-task-search-reset`, `testid:af-run-panel-close`, `testid:af-run-detail-refresh`, `testid:af-run-detail-missing`, `testid:af-run-detail-retry` | 프로젝트 작업 탭(`?tab=work`), 격리 로컬 서버 | 상단 3목록 선택기(`testid:project-work-section-tabs`: `testid:work-section-tab-tasks`·`testid:github-tab-issues`·`testid:github-tab-prs`)로 대량 작업을 건너뛰고 즉시 전환 → 카드 제목(`af-card-title-{key}`)·실행 번호(`af-card-select-run-{run}`)로 `testid:project-work-drawer` 열기(실행 없는 카드·행 액션은 대체 열기 금지) → 넓은 화면 `testid:project-work-drawer-toggle`·좁은 화면 모달 상단 `testid:project-work-drawer-topbar-close`·패널 `testid:af-run-panel-close`·`Esc` 모두 선택을 비워 원클릭 재열기와 포커스·스크롤 복원 → `testid:af-task-search-input`·`testid:af-task-state-filter`·`testid:af-task-search-clear`·`testid:af-task-search-reset`으로 동명 작업 구분(IME 조합 `Enter` 무시, 다중 일치 `Enter`→`↓`→`Enter`) → 누락·오류 시 `testid:af-run-detail-retry`·`testid:af-run-detail-refresh`는 읽기 전용 `GET`만 수행 |
| Web (이슈·PR 탐색) | `testid:project-github`, `testid:github-tab-issues`, `testid:github-tab-prs`, `testid:github-sync-btn`, `testid:github-search-input`, `testid:github-search-clear`, `testid:github-issue-label-filter`, `testid:github-pr-review-filter`, `testid:github-assignee-chip`, `testid:github-scope-notice`, `testid:github-pagination`, `testid:github-page-prev`, `testid:github-page-next`, `testid:github-list-retry`, `testid:github-reset-filters`, `testid:github-issue-row`, `testid:github-pr-row`, `testid:issue-detail-dialog`, `testid:issue-detail-retry`, `testid:issue-detail-start`, `testid:pr-detail-dialog`, `testid:pr-detail-retry` | GitHub 원격이 연결된 프로젝트 작업 탭 | `testid:github-tab-issues`·`testid:github-tab-prs` 분리 탭과 상태 버튼(`github-state-{open\|closed\|all}`)·`testid:github-search-input`·`testid:github-issue-label-filter`·`testid:github-pr-review-filter`·`testid:github-assignee-chip`·`testid:github-sync-btn`으로 탐색 → 50건 페이지네이션(`testid:github-page-prev`·`github-page-{n}`·`testid:github-page-next`)과 동기화 범위 안내(`testid:github-scope-notice`) 표시 → 이슈 상세 버튼(`issue-detail-open-{number}`)·PR 행 클릭 시 `testid:issue-detail-dialog`·`testid:pr-detail-dialog` 열림(`testid:issue-detail-start`는 사전 확인 모달만 오픈) → 실패 시 `testid:github-list-retry`·`testid:issue-detail-retry`·`testid:pr-detail-retry`는 읽기 전용 `GET` 재시도만 수행, 프로젝트·탭 전환 후 검색·필터·페이지·스크롤 복원 |
| Server API | `api:/api/snapshot`, `api:/api/github/connection`, `api:/api/projects`, `api:/api/prs` | 인증된 세션, 합성 `af`/`gh` 스텁 | 작업 상세 다시 조회는 `GET /api/snapshot`만 호출하며, 이슈·PR 목록·상세 조회는 읽기 전용 `GET`으로 처리(머지·세션 시작 등 쓰기 호출 0건) |

## 13. 웹 조작 참조

기존 §0 공통 사전 조건을 그대로 적용합니다. 이 절은 정적 QA 안내이며 실제로 측정한 성공 결과가 아닙니다. 확인은 격리된 일회용 데이터로만 하고, 실제 자격 증명, 실제 외부 전송, 유료 호출은 사용하지 않습니다. 격리된 외부 대상(저장소·채널)이라도 실제 외부 서비스로 보내는 것은 허용하지 않습니다. 외부로 보내는 조작은 로컬 가짜 수신기 또는 가짜 전송 계층과 가상의 테스트 자격 증명이 있을 때만 실행합니다. 조건부 조작은 필요한 권한과 기능 활성화, 안전 장치 확인이 모두 갖춰졌을 때만 실행합니다. 하나라도 빠지면 조작을 실행하지 않고 비활성 또는 차단 상태만 확인합니다.

### 13.1 코딩 작업 시작·흐름 편집·카드 제어·잠금·주변 설정 조작

토스트와 배너는 요청 응답 표시일 뿐 작업 완료의 증거가 아니다.

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 작업판 머리 | `testid:af-action-new-task` | 카드가 없으면 빈 안내 안, 있으면 목록 머리. 연결 끊김, 일반이 아닌 호스트 모드, 403 거부 뒤 읽기 전용이면 비활성 | "새 작업 시작"을 누른다. 이전 거부 안내 없이 "새 AgentFlow 작업 시작" 창이 열린다. |
| 작업판 머리 | `testid:af-action-edit-workflows` | 잠금 조건 없이 늘 활성 | "작업 흐름 편집"을 누른다. 흐름 지정 없이 "코딩 작업 흐름 편집" 창이 열린다. |
| 설정 코딩 작업 흐름 카드 | `testid:settings-workflow-project-select`, `testid:settings-edit-workflows-btn` | 대상 목록은 후보 프로젝트 2개 이상일 때만 표시. 후보가 없으면 버튼 비활성 | 프로젝트를 고르고 "작업 흐름 편집"을 누른다. 고른 프로젝트(미선택이면 첫 프로젝트)의 편집 창이 열린다. |
| 시작 창 제목·내용 | `testid:af-task-title-input`, `testid:af-task-desc-input` | 새 작업이면 빈 칸. 카드 "다시 시작"으로 열면 카드 제목이나 카드 키로 채움 | 두 칸에 가짜 테스트 문구를 입력한다. 입력한 문구가 그대로 보인다. |
| 시작 창 작업 흐름 | `testid:af-task-composition-select` | "이 저장소의 흐름" 묶음은 엔진이 사용자 정의 흐름을 지원하고 항목이 있을 때만 표시 | 다른 흐름을 고른다. 미리보기가 바뀐다. 단계별 모델 기능이 켜진 서버면 흐름 기본 모델이 다시 적용된다. |
| 시작 창 프로바이더 | `testid:af-task-provider-select` | 시작 창 열림 | 프로바이더나 프리셋을 바꾼다. 모델과 추론 강도 선택이 비워진다. 단계별 모델 기능이 켜진 서버면 "이 실행에서 직접 변경됨" 배지가 보인다. |
| 시작 창 흐름 편집 | `testid:af-start-edit-workflow` | 작업판에서 연 시작 창 | 작업 흐름 칸 옆 "작업 흐름 편집"을 누른다. 시작 창 위로 고른 흐름의 편집 창이 열린다. |
| 시작 창 거부 안내 흐름 편집 | `testid:af-start-refusal-edit-workflow` | 흐름 검증 실패 거부로 "작업 흐름에 오류가 있어 시작할 수 없습니다" 안내가 보일 때만 표시 | 안내 안 "작업 흐름 편집"을 누른다. 시작 창 위로 고른 흐름의 편집 창이 열린다. |
| 시작 창 바닥 | `testid:af-start-dialog-submit` | 처리 중, 시작 잠금, 스냅샷 확인 중, 흐름 목록 로딩·오프라인·오류·빈 목록, 고른 흐름 없음, 프로바이더 차단이면 비활성 | "시작하기"를 누른다. 빈 제목이나 내용은 "제목을 입력해주세요." 또는 "작업 내용을 입력해주세요." 토스트만 뜨고 요청이 나가지 않는다. 종료 코드 0은 "작업을 시작했습니다." 토스트와 창 닫힘, 4는 창 유지, 실패는 "조작 실패" 토스트와 창 안 거부 안내가 보인다. |
| 시작 창 엔진 업데이트 | `testid:af-start-refusal-upgrade-kit` | 엔진이 오래되었다는 거부, 설치 엔진과 기기 엔진 다름, 진행 중 작업 없음일 때만 표시. 업데이트 요청 중 비활성 | "프로젝트 엔진 업데이트"를 누른다. "프로젝트 엔진 업데이트가 완료되었습니다." 또는 "프로젝트 엔진 업데이트 실패" 토스트가 뜬다. |
| 편집 창 엔진 업데이트 | `testid:af-workflow-upgrade-kit` | 엔진이 사용자 정의 흐름 또는 사용자 정의 보고서 흐름(`afdesk/12`)을 지원하지 않는다는 배너 안. 진행 중 작업과 무관하게 표시. 업데이트 요청 중 비활성 | "프로젝트 엔진 업데이트"를 누른다. "프로젝트 엔진 업데이트가 완료되었습니다." 또는 "프로젝트 엔진 업데이트 실패" 토스트가 뜬다. |
| 편집 창 보기 탭 | `testid:af-workflow-tab-yaml`, `testid:af-workflow-tab-stages` | 흐름 하나 열림. 원문 문법 오류가 있으면 "단계 구성" 탭이 흐림 | "YAML 원문" 탭을 누르면 줄 번호와 원문 칸이 보인다. 문법 오류 상태에서 "단계 구성"을 누르면 탭은 그대로이고 "YAML 문법 오류를 먼저 수정해야 단계 구성 탭을 열 수 있습니다" 경고가 뜬다. |
| 편집 창 YAML 원문 | `testid:af-workflow-yaml-textarea` | 내장 흐름이면 읽기 전용 | 편집 가능한 흐름의 원문을 고친다. 탭 잠금 오류가 지워진다. |
| 편집 창 새 흐름 이름 | `testid:af-workflow-id-input` | 템플릿 복제로 만든 새 흐름에만 표시 | 영문 소문자·숫자·하이픈 이름을 입력한다. 흐름 기본 모델 상자가 보이면 그 제목도 이 이름으로 바뀐다. |
| 편집 창 단계 추가 | `testid:af-stage-add-kind`, `testid:af-stage-add-btn` | 원문 문법 정상, 단계 구성 탭. 편집 가능한 흐름에만 표시 | 유형을 고르고 "단계 추가"를 누른다. 목록 끝에 새 단계가 붙고 단계 설정이 그 단계로 바뀐다. "저장" 전에는 화면 초안만 바뀐다. |
| 편집 창 단계 설정 | `testid:af-inspector-kind`, `testid:af-inspector-prompt-ref`, `testid:af-inspector-disposition` | 내장 흐름이면 모두 비활성. 안내 문서 경로는 작업 단계이거나 값이 있을 때, 완료 결과 형태는 완료 단계일 때만 표시 | 단계 유형을 바꾸면 그 유형의 기본값이 들어간다. 경로를 지우면 값이 비워진다. 결과 형태에서 "PR 완료"나 "보고서 완료"를 고른다. |
| 편집 창 반복 허용 | `testid:af-inspector-collector` | 내장 흐름이거나 완료 단계면 비활성 | 반복 허용을 켠다. 단계 줄에 "반복 허용" 배지가 붙고 "최대 반복 횟수" 상자가 보인다. |
| 편집 창 최대 반복 횟수 | `testid:af-inspector-rounds-policy`, `testid:af-inspector-rounds-max` | 반복 허용이 켜진 단계에서만 표시. 내장 흐름이면 비활성 | "정책 기본"을 체크하면 "정책 기본값 사용"이, 해제하면 기본값 3인 숫자 칸이 보인다. 숫자는 1~10으로 맞춰지고 숫자가 아닌 값은 무시된다. |
| 편집 창 필요한 승인 | `testid:af-inspector-min-approvals` | 리뷰 단계를 고른 편집 창. 내장 흐름이면 비활성 | "필요한 승인"에서 2명 또는 3명을 고른다. 2명보다 크게 고르면 안내 글이 보인다. "저장" 전에는 화면 초안만 바뀐다. |
| 편집 창 검사 결과 | `testid:af-workflow-fix-cycle` | 검사 결과에 순환 경로 항목이 있고 편집 가능한 흐름일 때만 표시 | "반복 허용 켜기"를 누른다. 그 단계의 반복 허용을 켰다는 토스트가 뜨고 검사를 다시 보낸다. |
| 편집 창 검사 | `testid:af-workflow-check` | 흐름 열림. 다른 요청 처리 중 비활성 | "검사"를 누른다. 통과면 "검사를 통과했습니다." 상자와 토스트, 실패면 수정이 필요한 항목 목록이 보인다. |
| 편집 창 저장 | `testid:af-workflow-save` | 내장 흐름이거나 처리 중이면 비활성 | "저장"을 누른다. 이름 규칙 위반은 "작업 흐름 저장 실패" 토스트, 409 충돌은 충돌 배너, 수락이면 "작업 흐름을 저장했습니다." 토스트가 뜬다. |
| 편집 창 삭제 | `testid:af-workflow-delete` | 이미 저장된 사용자 정의 흐름에서만 활성. 처리 중 비활성. 확인 창 없음 | 테스트용 흐름에서 "삭제"를 누른다. 요청이 바로 나가고, 수락이면 삭제 토스트와 함께 첫 내장 흐름이 열린다. |
| 편집 창 새로고침 | `testid:af-workflow-refresh`, `testid:af-workflow-conflict-reload` | 바닥 버튼은 목록을 다시 받는 중이나 처리 중 비활성. 배너 버튼은 저장 409 충돌 때만 표시 | "새로고침"을 누른다. 충돌 배너와 탭 오류가 지워지고 저장된 흐름 내용이 다시 채워진다. |
| 흐름 기본 모델 선택 | `testid:af-wf-default-model-select` | 단계별 모델 기능이 켜진 서버의 단계 구성 탭에서만 표시 | "기본값 따름"이나 모델을 고른다. 선택만 바뀌고 요청은 나가지 않는다. |
| 흐름 기본 모델 이 흐름만 | `testid:af-wf-default-save`, `testid:af-wf-default-reset` | 흐름 키 없음(새 흐름 이름 빈칸)이나 기본 모델 요청 중이면 비활성 | "이 흐름만 저장"을 누르면 이 흐름 값만 바로 보내고 저장 토스트, 프로바이더와 모델이 모두 기본값 따름이면 초기화 토스트가 뜬다. "초기화"는 이 흐름 값을 비우고 선택을 "기본값 따름"으로 되돌린다. 실패면 "기본 모델 저장 실패" 토스트가 뜬다. |
| 흐름 기본 모델 전체 적용 | `testid:af-wf-default-apply-all` | 흐름 키가 하나도 없거나 기본 모델 요청 중이면 비활성 | "모든 흐름에 적용"을 누른다. 모든 흐름 키에 같은 값을 바로 보내고 적용 토스트가 뜬다. 바닥 "저장"과 별개 요청이다. |
| 작업판 카드 멈춤 | `testid:af-action-pause` | 실행 번호 있음, 상태 WORKING·IDLE·NEEDS_YOU. 연결 끊김, 격리·인수 호스트 모드, 읽기 전용, 처리 중이면 비활성 | "멈춤"을 누른다. "작업을 멈췄습니다." 토스트가 뜬다. |
| 작업판 카드 다시 켜기 | `testid:af-action-resume` | 상태 PAUSED, 실행이 잠김으로 붙잡히지 않음. 멈춤과 같은 비활성 조건 | "다시 켜기"를 누른다. "작업을 다시 켰습니다." 토스트, 종료 코드 4면 "정리가 남아 있어 작업을 재개하지 못했습니다." 경고가 뜬다. |
| 작업판 카드 작업 끝내기 | `testid:af-action-abort` | 취소 대상 있음, 상태 CANCELLED·MERGED·ABORTING 아님. 연결 끊김, 격리·인수 호스트 모드, 읽기 전용, 같은 대상 취소 처리 중이면 비활성 | "작업 끝내기"를 누른다. 카드 아래 "요청 중" 배너가 바로 보인다. |
| 작업판 카드 다시 시작 | `testid:af-action-restart` | 상태 CANCELLED, 또는 완료가 확인된 MERGED. 시작 잠금이나 처리 중이면 비활성 | "다시 시작"을 누른다. 카드 키가 붙은 "작업 시작" 창이 열린다. |
| 작업판 취소 요청 배너 | `testid:af-request-banner-retry`, `testid:af-request-banner-reread` | 배너 제목이 "이번 요청 거절됨" 또는 "접수 여부 미확인"일 때만 표시. 연결 끊김, 같은 대상 취소 처리 중, 변경 잠금이면 비활성 | "같은 대상으로 다시 누르기"는 같은 대상에 취소를 다시 보내고 배너가 "요청 중"으로 바뀐다. "보드 다시 읽기"는 토스트 없이 작업판 스냅샷을 다시 읽는다. |
| 작업판 보장 한계 안내 | `testid:af-best-effort-dismiss` | 보장 한계 환경에서 시작 요청이 처음 받아들여졌거나 취소 요청이 종료 코드 0·4를 받았을 때만 표시 | 닫기 버튼을 누른다. 안내가 사라진다. |
| 작업판 카드 PR 만들기 | `testid:af-action-publish` | 실행 완료 확인, 상태 READY_TO_MERGE. 변경 잠금이나 처리 중이면 비활성 | "PR 만들기"를 누른다. "PR 작성을 요청했습니다." 토스트가 뜬다. |
| 작업판 카드 머지 | `testid:af-action-merge` | 실행 완료 확인, 상태 PR_OPEN, PR 미머지, 커밋 값 있음. 변경 잠금이나 처리 중이면 비활성 | "머지"를 누른다. 기대 커밋 값과 함께 요청이 나가고 "머지를 요청했습니다." 토스트가 뜬다. 병합 결과를 확인하지 못하면(종료 코드 4) "병합됐는지 확인하지 못했어요" 토스트가 뜬다. |
| 작업판 카드 PR 표시 | `testid:af-card-pr-link` | 실행 완료 확인, 상태 PR_OPEN 또는 MERGED, PR 정보 있음 | 누르지 않고 표시만 확인한다. "PR" 또는 "PR 머지됨"과 커밋 앞 7자리가 보인다. 주소가 http나 https로 시작할 때만 새 탭 링크다. |
| 작업판 카드 정리 다시 하기 | `testid:af-action-reconcile` | 실행 번호 있음, 또는 요청 번호와 정리 대기 항목 있음. 변경 잠금이나 처리 중이면 비활성 | "정리 다시 하기"를 누른다. 실행이 있으면 정리 요청, 없으면 요청 번호로 취소 요청이 나가고 "정리 다시 하기를 요청했습니다." 토스트가 뜬다. |
| 작업판 카드 여기에 연결 | `testid:af-action-claim` | 출처가 카드 출처. 변경 잠금이나 처리 중이면 비활성 | "여기에 연결"을 누른다. "작업을 이 호스트에 연결했습니다." 토스트가 뜬다. |
| 작업판 카드 워크트리 정리 | `testid:af-action-gc` | 실행 번호와 워크트리 경로 있음. 변경 잠금이나 처리 중이면 비활성 | "워크트리 정리"를 누른다. "워크트리 정리를 요청했습니다." 토스트가 뜬다. |
| 프로젝트 더 보기·잠금 저장소 제어 | `testid:project-more-btn`, `testid:project-more-pin`, `testid:project-more-hold-pause`, `testid:project-more-hold-clear`, `testid:project-more-hold-cancel`, `testid:af-cancel-hold-confirm` | 프로젝트 머리줄 `더 보기` 버튼으로 시트(`project-more-sheet`)를 연다. 연결 끊김·읽기 전용이면 고정과 잠금 버튼이 비활성이다. 전체 잠김만 있으면 잠금 버튼 대신 안내 배지를 보인다. | "위에 고정/고정 해제"는 상단 고정 상태를 바꾼다. "자동 작업 잠금"과 "잠김 해제"는 확인 창 없이 저장소 잠금을 요청한다. "작업 끝내기 · 잠금"은 "저장소 작업 끝내기 · 잠금 확인" 창을 열고 "작업 끝내기 · 잠금 실행"에서 끝내기 방식 잠금을 요청한다. |
| 프로젝트 대화 바로가기·격리 상세 | `testid:project-open-pm-chat`, `testid:project-new-chat-link`, `testid:project-scope-more-link` | `project-open-pm-chat`, `project-new-chat-link`는 프로젝트 작업 탭에서 보인다. `project-scope-more-link`는 일반 프로젝트의 작업·대화·설정 탭 머리줄에서 격리·복구 상태를 확인했거나 문제·확인 불가일 때(`scopeStatus !== "unchecked"`) 표시된다. | "담당 PM" 줄은 프로젝트 대화 탭으로 이동한다. "새 대화"는 새 작업 시작 화면으로 이동한다. "자세히"는 격리·복구 상세가 포함된 `더 보기` 시트를 연다. |
| 프로젝트 머리 저장소 잠금 | `testid:af-hold-button-pause`, `testid:af-hold-button-clear` | 프로젝트 `더 보기` 섹션(`project-more-hold`)에서 표시한다. 전체 잠김만 있으면 버튼 없이 "전체 자동 작업 잠김" 배지. 저장소 잠김이 없으면 "자동 작업 잠금", 있으면 "잠김 해제" 표시. 처리 중이나 변경 잠금이면 비활성 | 버튼을 누른다. 확인 창 없이 이 저장소에만 잠금 요청이 나가고 결과 토스트가 뜬다. |
| 프로젝트 머리 저장소 끝내기 잠금 | `testid:af-hold-button-cancel-trigger`, `testid:af-cancel-hold-confirm` | 프로젝트 `더 보기` 섹션(`project-more-hold`)에서 저장소 잠김이 없거나 멈춤 방식일 때 표시. 처리 중이나 변경 잠금이면 비활성 | "작업 끝내기 · 잠금"을 누르면 "저장소 작업 끝내기 · 잠금 확인" 창만 열린다. "작업 끝내기 · 잠금 실행"을 누르면 창이 닫히고 이 저장소에 끝내기 방식 잠금 요청이 나간다. |
| 상태 표시줄 전체 멈춤 메뉴 | `testid:af-global-hold-pause`, `testid:af-global-hold-button-clear` | 멈춤 버튼으로 메뉴 열기. 실행과 전체 잠김이 모두 없으면 "Nothing running to stop"만 표시. 잠김이 없으면 AgentFlow 상태가 있을 때 "Pause new work only", 잠김이 있으면 "Resume all work" 표시. 처리 중일 때만 비활성, "Resume all work"는 AgentFlow 상태가 없어도 비활성 | 항목을 누른다. 메뉴가 닫히고 확인 창 없이 전체 잠금 요청이 나가며 결과 토스트가 뜬다. |
| 상태 표시줄 전체 끝내기 잠금 | `testid:af-global-hold-cancel-trigger`, `testid:af-global-cancel-hold-confirm` | AgentFlow 상태가 있고 전체 잠김이 없거나 멈춤 방식일 때 "Stop active runs too" 표시. 처리 중일 때만 비활성 | "Stop active runs too"를 누르면 "전체 작업 끝내기 · 잠금 확인" 창만 열린다. "전체 작업 끝내기 · 잠금 실행"을 누르면 창이 닫히고 등록된 모든 저장소에 끝내기 방식 전체 잠금 요청이 나간다. |
| 받은편지함 규격 승인 | `testid:af-inbox-spec-approve` | 항목 동작이 규격 승인이나 규격 확인일 때만 표시. 처리 중 비활성 | 테스트 항목의 버튼(동작 이름 또는 "규격 승인")을 누른다. "처리가 완료되었습니다." 또는 대기 안내 토스트, 실패면 "처리 실패" 토스트가 뜬다. |
| 받은편지함 다시 붙이기 | `testid:af-inbox-attach-retry` | 세션 연결 실패나 워커 연결 멈춤 항목에 프로젝트와 카드 키가 있을 때만 표시. 처리 중 비활성 | "다시 붙이기"를 누른다. "다시 붙이기를 요청했습니다."로 시작하는 결과 상자나 오류 상자가 보인다. |
| 앱 상단 미등록 저장소 배너 | `testid:af-unregistered-scope-register` | 미등록 저장소에 살아 있는 범위가 있을 때 배너 표시. 경로 있는 항목에만 표시, 그 경로 등록 중 비활성 | 테스트용 경로의 "등록"을 누른다. "저장소가 등록되었습니다." 또는 "저장소 등록 실패" 토스트가 뜬다. |
| 이슈 시작 창 모델·권한 | `testid:issue-start-model`, `testid:issue-start-permission` | 모델 목록은 쓸 수 있는 프로바이더가 있을 때만, 없으면 "No provider ready" 글자. 고른 프로바이더가 읽기 전용을 지원하지 않으면 권한 목록에서 읽기 전용 제외 | 모델과 권한을 고른다. 고른 값이 목록에 보인다. |
| 이슈 시작 창 시작 | `testid:issue-start-confirm` | 충돌 카드 표시, 프로바이더 없음, 요청 중이면 비활성 | "Start session"을 누른다. 요청 중 "Starting…"으로 바뀐다. 세션 번호를 받으면 창이 닫히고 세션 화면으로 이동, 건너뜀이면 창만 닫힘, 충돌이면 충돌 카드, 실패면 "Couldn't start the session" 토스트가 보인다. |
| 설정 권한 상한 | `testid:owner-cap-cards`, `testid:owner-cap-warning`, `testid:settings-open-sessions`, `testid:autonomy-cards` | `/settings/autonomy` 로컬 소유자 세션. `testid:settings-open-sessions`는 상한과 권한이 다른 열린 대화가 있을 때만 표시. `testid:owner-cap-warning`은 상한이 "전체 허용"일 때만 표시 | 상한을 "먼저 묻기"로 바꾼다. 기본 권한 카드 네 개가 그대로 보이고, 상한보다 높은 카드에 "실행할 때 먼저 묻기 권한으로 낮춰요."가 보인다. 다음 답변의 프로바이더 실행 인자가 낮아진다. "모두 바꾸기"를 누르면 바뀔 개수와 권한이 높아지는 개수가 뜨고, "N개 모두 바꾸기"를 눌러야 바뀐다. 코딩 작업도 상한을 넘겨 시작하지 않는다는 안내와, 읽기 전용이 코딩 작업에서 먼저 묻기와 같다는 안내가 보인다. |
| 사이드바 대화 보관 | `testid:confirm-task-delete-btn` | 테스트 대화 줄 보관함 아이콘으로 "대화 보관" 창 열림. 보관 처리 중 "보관하기"와 "취소" 비활성, 창 닫기 불가 | 창 문구를 확인하고 "보관하기"를 누른다. "대화를 보관했어요" 토스트가 뜨고 창이 닫힌다. 토스트의 "보관함 열기"를 누르면 프로젝트의 보관됨 목록이 열리고 `보관 해제`로 되돌릴 수 있다. 실패하면 "대화를 보관하지 못했어요" 토스트가 뜬다. 제목·본문·버튼 영역은 한 배경이다. 창의 외곽선과 내부 구분선이 없고, 닫기가 있으면 평소 ×만 보인다. 취소 버튼의 테두리와 키보드 초점 표시는 유지한다. |
| 대화 영구 삭제 | `testid:thread-delete-session`, `testid:confirm-permanent-delete-btn` | 서버가 `sessions.delete`를 줄 때만 대화 줄 오른쪽 클릭 메뉴와 대화 머리말 더 보기 메뉴에 "영구 삭제"가 보인다. 끝나지 않은 작업이 있으면 까닭을 보이고 누를 수 없다 | "영구 삭제"를 누르고 창에서 대화 제목을 확인한 뒤 확인 버튼을 누른다. "대화를 삭제했어요"가 뜨고 목록에서 사라진다. 같은 대화를 열어 둔 다른 화면에는 "다른 기기에서 이 대화가 삭제됐어요"가 뜨고 그 대화에서 나간다. 실패하면 창이 닫히지 않고 까닭이 보인다. |
| 봇 검사 패널 내장 브라우저 | `testid:settings-browser-read-toggle`, `testid:settings-browser-interact-toggle` | 테스트 봇 선택. 전체 봇 멈춤, 보기 전용, 시작 확인 중, 그 봇 권한 저장 중이면 비활성. "페이지 조작 (매번 확인)"은 "내장 브라우저"가 꺼져 있으면 비활성 | 토글을 누른다. 켜짐과 꺼짐이 바로 바뀌고, "내장 브라우저"를 끄면 페이지 조작도 꺼진다. 저장이 거부되면 원래 표시로 돌아가고 오류 문구가 보인다. |
| 작업 보드 패널 접이식 헤더·탭·검색·재시도·더 보기 | `testid:work-board-toggle`, `testid:work-board-tab-all`, `testid:work-board-retry`, `testid:work-board-load-more` | 봇 화면 상단 접이식 영역(기본 접힘) 및 `bots-board-dialog`. 접힌 헤더는 한 줄이다. 그룹 대화에서는 너비 768px 미만이나 높이 540px 이하일 때, 봇 대화에서는 둘 다일 때 숨기며 봇 목록에서는 늘 보인다. `GET /api/bots/board?view=snapshot` 결과를 표시하며 읽음/안 읽음 상태는 표시하지 않음. `work-board-retry`는 오류 시 표시, `work-board-load-more`는 `nextCursor`와 `onLoadMore`가 모두 있을 때만 표시(불러오는 중 비활성) | "작업 보드" 헤더를 눌러 펼치고 접는다. 실행 항목이 버킷별로 보이고 상태는 설정한 언어(한국어·영어)로 표시된다. 불러오기 전과 오류에는 건수를 표시하지 않는다. 오류 시 "다시 시도"로 실패한 요청을 다시 보낸다. 탭이나 "작업 검색"을 쓰면 서버에 `bucket`·`search`로 다시 물어 아직 불러오지 않은 작업도 보인다. 검색은 최근 2,000개 안에서만 찾는다. "더 보기"를 누르면 다음 페이지를 `rowId` 기준으로 병합하고 기존 1쪽 행을 유지한다. 그사이 목록이 바뀌었으면 오류 없이 더 큰 첫 쪽을 다시 받는다. 새로고침하면 삭제된 행이 사라진다. "봇 보기"를 누르면 그 봇의 대화가 보이고, 폰 너비에서는 `/bots/<botId>`로 이동한다. |
| 설정 AgentFlow 상태 뿌리 | `testid:af-state-root` | 읽기 전용 표시 칸 | 입력하지 않고 값만 확인한다. 상태 뿌리나 호스트 상태 뿌리 경로가 보이고, 둘 다 없으면 "설정되지 않음"이 보인다. |
| 설정 내비게이션 작업 공간 | `testid:settings-nav-dev-config` | 설정 왼쪽 내비게이션 표시 | "프로바이더별 개발 설정"을 누른다. `/agents` 화면으로 이동한다. |

### 13.2 건강 스튜디오 개선·재현, 장애 초안 발송·추적, 모바일 QA 증거

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 건강 스튜디오 탭 | `testid:health-studio-tab-health`, `testid:health-studio-tab-repro`, `testid:health-studio-tab-hill-climb` | 건강 스튜디오 화면 | 탭 칩 세 개를 차례로 누른다. 누른 칩이 눌림 상태가 되고 본문이 해당 탭으로 바뀐다. 집계 기간 칩은 봇·스킬 건강 탭에서만 보인다. 재현 칩의 괄호 건수는 승인 대기 계획이 있을 때만 붙는다. |
| 건강 스튜디오 새로고침 | `testid:health-studio-refresh-btn` | 건강 스튜디오 화면 | 새로고침을 누른다. 불러오는 동안 버튼이 비활성이다. 건강 요약과 힐클라이밍 기록을 다시 불러온다. 재현 목록은 온콜 자동 재현 기능이 켜졌을 때만 다시 불러온다. |
| 힐클라이밍 기본 입력 | `testid:hill-climb-start-form`, `testid:hill-climb-skill-id-input`, `testid:hill-climb-skill-path-input`, `testid:hill-climb-benchmark-path-input`, `testid:hill-climb-max-rounds-select` | 힐클라이밍 탭, 기록 불러오기 성공 (오류만 있으면 양식 없음) | 양식은 입력 묶음이다. 스킬 ID, 스킬 파일 경로, 기준 벤치마크 경로에 가짜 값을 넣고 그대로 보이는지 본다. 최대 라운드 상자를 연다. 1라운드부터 상한(최대 3)까지 보이고 기본값은 가장 큰 값이다. |
| 힐클라이밍 고급 입력 | `testid:hill-climb-seal-path-input`, `testid:hill-climb-traces-path-input`, `testid:hill-climb-candidates-input` | 고급 입력 영역 펼침 (펼치기 전 세 칸 숨김) | 봉인 파일·실행 추적 경로를 넣는다. 스킬 ID를 채우고 후보 칸에 한 줄 한 경로로 상한보다 많이 넣어 제출한다. 후보 개수 상한 오류가 보이고 요청은 가지 않는다. 빈 줄은 개수에서 빠진다. |
| 힐클라이밍 제출 | `testid:hill-climb-submit-btn` | 힐클라이밍 양식, 가짜 경로만 사용 | 스킬 ID·경로를 비우고 누른다. '스킬 ID 또는 스킬 파일 경로 중 하나 이상을 입력해 주세요.' 오류가 보인다. 경로만 넣고 기준 경로를 비우면 봉인된 기준 파일 경로 오류가 보인다. 요청 중에는 버튼이 비활성이고 '개선 시험 실행 중…'이 보인다. 성공 시 방금 실행 알림이 뜨고 후보 칸만 비워진다. 실패 시 빨간 오류가 보인다. |
| 온콜 재현 입력 | `testid:oncall-repro-form`, `testid:oncall-repro-title-input`, `testid:oncall-repro-summary-input`, `testid:oncall-repro-log-input`, `testid:oncall-repro-surface-select` | 온콜 재현 탭, 기능 켜짐 (꺼지면 '온콜 자동 재현을 사용할 수 없습니다' 안내만) | 양식은 입력 묶음이다. 장애 제목, 요약, 오류 로그에 가짜 값을 넣는다. 대상 표면 상자를 연다. 기본값은 웹이고 선택지는 웹, 데스크톱, 서버 API, iOS, Android다. |
| 온콜 재현 계획 생성 | `testid:oncall-repro-baseline-input`, `testid:oncall-repro-target-input`, `testid:oncall-repro-route-input`, `testid:oncall-repro-submit-btn` | 온콜 재현 양식 표시 | 기준 커밋 기본값 HEAD~1, 비교 대상 기본값 main을 확인한다. 영향 경로는 선택 칸이다. 제목·요약·로그를 비우고 누르면 '장애 제목이나 요약, 오류 로그 중 하나 이상을 입력해 주세요.' 오류가 보인다. 하나를 채워 누르면 요청 중 '계획 생성 중…'과 비활성이 보인다. 빈 기준·비교 칸은 HEAD~1·main으로 보낸다. 성공 시 새 계획이 선택되고 제목·요약·로그·영향 경로가 비워진다. 실패 시 양식 아래 오류가 보인다. |
| 온콜 재현 승인 기록 | `testid:oncall-repro-decision-reason`, `testid:oncall-repro-approve-btn`, `testid:oncall-repro-reject-btn` | 선택 계획이 사람 승인 대기 (승인됨·거절됨이면 승인 상자 없음) | 사유를 넣고 승인 기록 또는 거절을 누른다. 사유는 계획마다 따로 남는다. 처리 중 두 버튼이 비활성이다. 성공 시 사유 칸이 비고 목록을 다시 불러온다. 실패 시 승인 상자 안에 오류가 보인다. 승인해도 재현은 자동 실행되지 않는다. |
| 온콜 재현 기기 실행과 정리 | `testid:oncall-run`, `testid:oncall-run-unsupported` | 승인된 계획. Android·iOS가 아니거나 서버가 기기 실행을 지원하지 않으면 안내만 나온다. 이 플랫폼과 프로젝트를 맡은 QA 노드가 없으면 "실행"이 비활성이다. | 노드를 고르고 "실행"을 누른다. 상태가 "노드를 기다리는 중"으로 바뀐다. 시작하지 않은 실행은 "이 노드로 바꾸기"로 옮긴다. "정리"는 확인 창에서 다시 눌러야 요청한다. 정리한 계획은 다시 실행하지 못한다. |
| 장애 접수 상세 탭 | `testid:incident-tab-draft`, `testid:incident-tab-tracking` | 왼쪽 목록에서 초안 선택 (미선택 시 버튼 없음) | 초안 확인과 수정·배포 추적 버튼을 번갈아 누른다. 누른 버튼이 강조되고 아래 패널이 해당 내용으로 바뀐다. |
| 책임 저장소 변경 | `testid:incident-owner-repo-select`, `testid:incident-reassign-btn` | 초안 확인 탭, 테스트 초안 | core, desk, both 중 하나를 고른다. 고르기만 하면 요청은 가지 않는다. 저장소 변경을 누른다. 처리 중 비활성이다. 성공 시 '책임 저장소를 변경했습니다 (재승인 필요).' 안내가 보이고, 실패 시 오류가 보인다. |
| 기존 이슈 연결 | `testid:incident-link-input`, `testid:incident-link-btn`, `testid:incident-linked-issue-url` | 초안 확인 탭, 테스트 이슈 참조 | owner/repo#number 형식 값을 넣는다. 칸이 비었거나 처리 중이면 이슈 연결이 비활성이다. 누르면 '기존 이슈 …에 연결했습니다.' 안내가 보인다. 연결 이슈 링크는 주소로 바꿀 수 있을 때만 보인다. 외부 새 탭 링크라 문구와 주소만 보고 누르지 않는다. |
| 신고 분리·합치기 | `testid:incident-split-btn`, `testid:incident-merge-select`, `testid:incident-merge-btn` | 초안 확인 탭 (합치기는 다른 공유 초안이 있을 때만) | 발생 ID를 일부만 고르면 분리 버튼이 활성이다. 누르면 재승인 필요 분리 안내가 보이고 선택이 풀린다. 원본 초안을 고르기 전 합치기는 비활성이다. 누르면 '초안을 합쳤습니다 (재승인 필요).' 안내가 보이고 선택 상자가 초기화된다. |
| 외부 전송 설정 | `testid:incident-target-repo-input`, `testid:incident-writer-id-input`, `testid:incident-toggle-publish-btn` | 발행 capability와 서버 publishSupported 모두 참 (하나라도 아니면 '외부 발행을 지원하지 않는 서버입니다…' 배지, 세 컨트롤 비활성), 로컬 가짜 수신기·전송 계층과 가상의 테스트 자격 증명 (실제 외부 서비스·실제 발송 금지, 격리 대상 저장소도 허용 안 함) | 가짜 수신기·전송 계층이나 가상 자격 증명이 없으면 외부 전송 켜기·끄기를 누르지 않고 비활성·차단 상태만 확인한다. 대상 저장소와 작성자 ID를 테스트 값으로 바꾼다. 외부 전송 켜기·끄기를 누르면 현재 대상 설정을 반대로 바꾸는 요청을 보낸다. 빈 작성자 ID는 desk-local-writer로 보낸다. 성공 시 켰다·껐다 안내가 보인다. 버튼 문구와 상태 배지는 다시 불러온 설정을 따른다. |
| 발송 동작 승인 | `testid:incident-publish-action-select`, `testid:incident-issue-number-input`, `testid:incident-approve-btn` | 외부 전송 설정 행과 같은 발행 조건 | create, update, reopen 중 하나를 고른다. create면 번호 칸이 비활성이다. update·reopen에 양의 정수 번호가 없으면 승인이 비활성이다. 민감·비공개·미분류 초안은 차단 배너와 함께 늘 비활성이다. 성공 시 승인 ID 안내가 보인다. 미사용 승인 뒤 대상·동작·번호를 바꾸면 재승인 필요 배지가 보인다. |
| 공용 발송·재시도 | `testid:incident-publish-btn`, `testid:incident-retry-dispatch-btn`, `testid:incident-confirmed-issue-link` | 외부 전송 설정 행과 같은 발행 조건, 로컬 가짜 수신기·전송 계층과 가상의 테스트 자격 증명 (실제 외부 서비스·실제 발송 금지, 격리 대상도 허용 안 함), 테스트 승인 기록 | 가짜 수신기·전송 계층이나 가상 자격 증명이 없으면 발송기 실행과 재시도를 누르지 않고 비활성·차단 상태만 확인한다. 발송기 실행은 차단되지 않은 초안에 현재 대상·동작·번호 승인이 유효할 때만 활성이다. 성공 시 최근 발송 결과와 '공용 발송 결과: …' 안내가 보인다. 재시도는 등록 완료가 아닌 원장 행에 그 행 기준 승인이 유효할 때만 보인다. 처리 중이거나 차단 초안이면 비활성이다. 저장소#번호 링크는 외부 링크라 누르지 않는다. |
| 결함 배정 | `testid:incident-assign-btn` | 수정·배포 추적 탭 | 초안 상태가 confirmed일 때만 활성이다. 아니면 '미확정 초안(…)은 배정할 수 없습니다.' 안내가 보인다. 문구는 미배정이면 확인된 결함 배정, 배정이면 배정 해제다. 누르면 현재 입력값과 함께 배정을 반대로 저장한다. 성공 시 '수정·배포 추적 기록을 저장했습니다.' 안내가 보인다. |
| 재현 증거 입력 | `testid:incident-repro-status-select`, `testid:incident-repro-condition`, `testid:incident-base-sha`, `testid:incident-base-failed-test` | 수정·배포 추적 탭 (기존 기록 없으면 빈 칸) | 재현 상태 기본값 미재현을 확인하고 재현됨으로 바꾼다. 재현 조건, 기준 SHA, 기준 SHA 실패 시험에 테스트 값을 넣는다. 저장 전에는 요청이 가지 않는다. |
| 수정 SHA 검증 입력 | `testid:incident-fix-sha`, `testid:incident-same-test-passed`, `testid:incident-normal-control-passed` | 수정·배포 추적 탭 | 수정 SHA에 테스트 값을 넣는다. 같은 시험 통과와 정상 대조 통과 체크박스를 켜고 끈다. 체크 표시가 바로 바뀐다. 저장 전에는 요청이 가지 않는다. |
| PR 기록 입력 | `testid:incident-pr-url`, `testid:incident-pr-author`, `testid:incident-pr-merged`, `testid:incident-merge-sha` | 수정·배포 추적 탭, 테스트 PR 주소 | PR 링크, PR 작성자, 병합 SHA에 테스트 값을 넣고 PR 병합 완료를 켠다. 체크박스 문구가 링크 기록만 저장하고 직접 병합하지 않는다고 알린다. 저장 전에는 요청이 가지 않는다. |
| 독립 리뷰·추적 저장 | `testid:incident-reviewer`, `testid:incident-review-verdict`, `testid:incident-save-tracking-btn` | 수정·배포 추적 탭 | 리뷰어를 넣고 리뷰 대기, 독립 리뷰 승인, 수정 요청 중 하나를 고른다. 리뷰어가 PR 작성자와 대소문자 무시로 같고 승인이면 '작성 봇은 자기 PR을 승인·병합할 수 없습니다.' 경고와 함께 저장이 비활성이다. 그 밖에는 처리 중에만 비활성이다. 성공 시 저장 안내, 실패 시 오류가 보인다. |
| 배포 빌드 증거 | `testid:incident-rollout-build-version`, `testid:incident-rollout-build-sha256`, `testid:incident-rollout-provenance-verified` | 수정·배포 추적 탭, 가짜 빌드 값 | 빌드 버전과 64자리 16진수 SHA-256 값을 넣고 빌드 출처 검증됨을 켠다. 영역 안내가 병합만 됐거나 표본이 없으면 배포 확인 대기로 남는다고 알린다. 저장 전에는 요청이 가지 않는다. |
| 배포 관측 표본 | `testid:incident-rollout-sample-id`, `testid:incident-rollout-observed-build-ref`, `testid:incident-rollout-premise-observed`, `testid:incident-rollout-normal-confirmed` | 수정·배포 추적 탭, 가짜 표본 값 | 표본 ID와 표본 관측 빌드 SHA-256을 넣는다. 자리 표시 문구가 위 빌드와 일치해야 한다고 알린다. 계약 전제 관측됨과 정상 결과 확인됨을 켠다. 수명주기 배지는 저장 뒤 다시 불러온 기록을 따른다. |
| 재발 판정 입력 | `testid:incident-recurrence-binary-version`, `testid:incident-recurrence-kit-version`, `testid:incident-recurrence-desk-version`, `testid:incident-recurrence-desk-fixed`, `testid:incident-recurrence-kit-fixed` | 수정·배포 추적 탭 하단 재발 판정 영역 | 바이너리·kit 버전 기본값 0.2.0, 빈 Desk 버전을 확인한다. Desk 수정 포함 여부에서 미확인, 포함, 미포함 중 하나를 고른다. 기본으로 꺼진 kit에 수정 포함을 켠다. 값은 판정 버튼을 누를 때만 보낸다. |
| 재발 판정·재오픈 이동 | `testid:incident-evaluate-reopen-btn`, `testid:incident-goto-reopen-approval-btn` | 재발 판정 영역 (재오픈 이동은 마지막 판정이 승인 필요 재오픈일 때만) | 재발/구 kit 판정을 누른다. 처리 중에만 비활성이고 빈 바이너리 버전은 0.2.0으로 보낸다. 성공 시 판정 배지와 같은 문구 안내가 보인다. 재오픈 이동을 누르면 초안 확인 탭으로 가고 발송 동작이 reopen이 된다. 연결 이슈 번호를 읽으면 번호 칸에 채운다. 승인·발송은 하지 않는다. |
| 작업 QA 새 요청 닫기 | `testid:qa-create-cancel-btn` | QA 요청 1개 이상, 쓰기 가능 세션, 새 QA 요청으로 카드 열림 (빈 화면·읽기 전용 세션에는 없음) | 닫기를 누른다. 새 모바일 QA 요청 만들기 카드가 사라지고 상단 버튼이 새 QA 요청으로 돌아온다. 요청은 만들지 않는다. |
| 작업 QA 증거 뷰어 | `testid:qa-evidence-download`, `testid:qa-evidence-close` | 초안 아닌 요청의 플랫폼 카드에서 테스트 산출물 열기 (초안 요청은 뷰어 없음) | 내려받기 링크와 '세션 인증 필요' 표시가 보이는지 본다. 닫기를 누르면 뷰어가 사라진다. 다른 요청이나 시도를 골라도 뷰어가 닫힌다. |
| 작업 QA 수동 관찰·심사 자료 | `testid:qa-layer-filter-all` | 프로젝트 작업 탭(`/projects/:id?tab=work`) → 작업 카드 선택 → QA 탭 하단 (`GET /api/qa-evidence`) | 다른 층 필터를 누른 뒤 전체를 누른다. 모든 기록 카드가 다시 보이고 전체 버튼이 강조된다. 괄호 숫자는 전체 기록 수다. '관찰·참고 자료 전용 · 최종 완료 검증 및 스토어 승인 아님' 문구가 보인다. 정상 관찰 카드도 '관찰 기록됨 · 승인 아님'으로 보인다. 수동 확인 카드는 제출 빌드와 확인 대상을 따로 보여 준다. 이 패널은 스토어 결정이 아니다. |
| 작업 QA 수동 자료 다시 시도 | `testid:qa-manual-evidence-retry-btn` | 작업 카드 선택 → QA 탭 하단, `GET /api/qa-evidence`가 실패했을 때만 | 다시 시도를 누른다. 불러오는 중 문구가 보이고, 성공하면 자료 패널로 바뀐다. 다시 실패하면 오류 문구와 버튼이 남는다. |

### 13.3 채널 연결과 API 키

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 연결 추가 | `testid:channels-open-wizard-btn` | 채널 화면. 넓은 화면의 외부 수신 탭에서는 탭 줄 오른쪽 | "연결 추가"를 누른다. Slack이 선택된 "외부 채널 연결 (1/3)" 마법사가 열린다. |
| 연결 새로고침 | `testid:connections-refresh-btn` | 설정의 연결 화면 | 새로고침을 눌러 연결 목록을 다시 확인한다. |
| 텔레그램 메시지 받기 | `testid:telegram-receive-switch-*` | 채널 화면의 연결 관리 탭. 서버가 `autoReceive`를 보내는 폴링 방식 Telegram 연결 | "메시지 받기"를 끄면 "보내기만"과 "꺼져 있어요. 봇이 보내는 글만 올라가요."가 보인다. 켠 연결은 서버가 지금 받는다고 알리면 "받는 중", 아니라고 알리거나 연결이 오류·차단 상태면 "지금은 받지 않아요"가 보인다. 차단(`gate.blocked`) 중에는 스위치를 끌 수 없다. 서버가 알리지 않는 연결에는 상태 표시가 없다. 서버에 최근 오류가 있으면 "최근 오류"와 까닭이 보인다. 연결된 봇이 없으면 안내 문구가 보인다. 서버가 거절하면 까닭이 보이고 스위치는 그대로다. 연결이 둘 이상이면 연결 이름마다 한 줄이다. |
| 마법사 1단계 비밀 칸 | `testid:wizard-slack-app-token`, `testid:wizard-slack-bot-token`, `testid:wizard-bot-token`, `testid:wizard-imap-password` | 마법사 1단계, 가짜 값 | 종류를 바꿔 본다. Slack은 토큰 두 칸, Telegram과 Discord는 Bot Token 칸, IMAP / SMTP는 앱 비밀번호 칸만 보이고 글자가 가려진다. |
| 마법사 이름·계정 칸 | `testid:wizard-label-input`, `testid:wizard-account-label` | 마법사 종류 선택 | 1단계에는 표시 이름 칸이 늘 보이고, IMAP / SMTP는 이메일 주소 칸도 보인다. 브라우저 인증 종류는 두 칸이 고급 패널에 "(선택)" 항목으로 나온다. |
| 마법사 단계 이동 | `testid:wizard-next-btn`, `testid:wizard-confirm-policy-checkbox` | 브라우저 인증이 아닌 종류의 1단계 | "다음"을 누른다. 입력 검사 없이 2단계로 간다. 2단계는 정책 확인을 체크해야 "다음"이 활성화된다. |
| 외부 전송·허용 발신자 | `testid:wizard-allow-send-toggle`, `testid:wizard-allowlist-input` | 마법사 2단계 또는 브라우저 인증 종류의 고급 패널 | 체크를 켜고 발신자를 쉼표로 넣는다. 값이 유지된다. 2단계 체크는 저장 요청에 쓰이지 않고, 고급 패널 체크는 인증 시작 요청에 쓰인다. |
| 마법사 저장 | `testid:wizard-save-test-btn` | 마법사 3단계 | "연결 확인 및 저장"을 누른다. "확인 중…"으로 바뀌고 비활성화된다. 이후 "연결됨 (...)" 또는 "연결 실패: ..." 띠, 요청 오류면 위쪽 오류 띠가 보인다. 전체 봇 멈춤이면 일시 멈춤 저장 안내 띠가 보이고 버튼은 활성 상태다. |
| credentials.json 불러오기 | `testid:wizard-load-credentials-btn`, `testid:wizard-credentials-file-input` | 브라우저 인증 종류, 서버 미리 설정 없음 | 버튼을 누르면 파일 선택 창이 열린다. 숨은 파일 입력에 테스트 JSON을 넣는다. "파일명 불러옴" 배지와 안내 띠가 보이고, 형식이 틀리면 오류 띠가 보인다. |
| 브라우저 인증 시작 | `testid:wizard-oauth-connect-btn` | 브라우저 인증 종류 | 처리 중이나 전체 봇 멈춤이면 비활성화된다. 미리 설정이 없고 Client ID가 4자 미만이면 "먼저 credentials.json을 불러오거나" 오류 띠가 보인다. 조건을 채워 누르면 "브라우저 여는 중…" 뒤 새 탭과 인증 대기 안내, 실패 시 오류 띠가 보인다. |
| 고급 패널과 인증 방식 | `testid:wizard-advanced-toggle`, `testid:wizard-oauth-mode-auto`, `testid:wizard-oauth-mode-paste` | 브라우저 인증 종류 | "고급 / 수동 설정"을 누르면 패널이 열리고 다시 누르면 닫힌다. 방식 버튼을 누르면 고른 쪽이 굵게 강조된다. |
| Client ID·Secret | `testid:wizard-oauth-client-id`, `testid:wizard-oauth-client-secret` | 고급 패널, 서버 미리 설정 없음 | Client ID에 4자 이상 넣는다. 연결 버튼 문구가 "브라우저로 인증하기"에서 종류별 "…로 연결"로 바뀐다. Client Secret 칸은 글자가 가려진다. |
| 인증 코드 완료 | `testid:wizard-oauth-code`, `testid:wizard-oauth-complete-btn` | 인증 대기 안내 표시, 가짜 코드 | 붙여넣기 방식은 안내 안에, 자동 방식은 고급 패널에 코드 칸이 보인다. "인증 완료"는 붙여넣기 방식에만 있고 빈 칸이나 처리 중이면 비활성화된다. 누르면 완료 안내 띠 또는 오류 띠가 보인다. |
| 수동 토큰 연결 | `testid:wizard-social-token`, `testid:wizard-manual-token-save-btn` | 고급 패널, 가짜 토큰 | 빈 칸, 처리 중, 전체 봇 멈춤이면 "직접 연결"이 비활성화된다. 누르면 결과 띠가 보이고 칸이 비워진다. 요청 오류면 오류 띠가 보이고 칸이 남는다. |
| Telegram 카드 | `testid:telegram-bot-token-input`, `testid:telegram-webhook-secret-input` | 프로바이더 탭 Telegram 입력 폼, 가짜 값 | 두 칸이 가려진다. Bot Token을 비우고 "Save Credentials"를 누르면 "Bot Token을 입력하세요" 띠가 보인다. Webhook 방식에서 Secret을 비워도 화면은 막지 않는다. |
| Slack 카드 | `testid:slack-app-token-input`, `testid:slack-bot-token-input`, `testid:slack-signing-secret-input` | 프로바이더 탭 Slack 입력 폼, 가짜 값 | 세 칸이 가려진다. Bot OAuth Token을 비우고 "Save Credentials"를 누르면 "Bot Token을 입력하세요" 띠가 보인다. Webhook 방식에서 Signing Secret을 비워도 화면은 막지 않는다. |
| Discord 카드 | `testid:discord-bot-token-input`, `testid:discord-public-key-input` | 프로바이더 탭 Discord 입력 폼, 가짜 값 | Bot Token만 가려지고 Public Key는 보인다. Bot Token을 비우고 "Save Credentials"를 누르면 "Bot Token을 입력하세요" 띠가 보인다. Webhook 방식에서 Public Key를 비워도 화면은 막지 않는다. |
| WhatsApp 카드 | `testid:whatsapp-access-token-input`, `testid:whatsapp-phone-id-input`, `testid:whatsapp-verify-token-input`, `testid:whatsapp-app-secret-input` | 프로바이더 탭 WhatsApp 입력 폼, 방식 버튼 없음, 가짜 값 | Phone Number ID만 보이고 나머지는 가려진다. Access Token, Phone Number ID, App Secret 중 빈 칸이 있으면 "모두 입력하세요" 띠가 보인다. Verify Token은 비워도 된다. 저장 성공 시 폼이 닫힌다. |
| 페어링 제공자 | `testid:pairing-provider-select` | 페어링 탭 | 목록을 연다. `telegram`, `slack`, `discord`, `whatsapp`, `matrix`, `webhook`이 보인다. |
| 페어링 요청 | `testid:pairing-sender-input`, `testid:pairing-display-name-input`, `testid:pairing-projects-input`, `testid:pairing-request-submit` | 페어링 탭, 범위 칩 기본 board:read, 테스트용 ID | 발신자 ID나 표시 이름이 비거나 범위 칩이 모두 꺼진 채 "Create Pairing Request"를 누르면 오류 띠가 보인다. 채워 누르면 성공 시 세 칸이 비워지고, 실패 시 오류 띠가 보인다. |
| 티켓 발신자·작업 | `testid:ticket-record-select`, `testid:ticket-op-select` | 승인 티켓 탭 | 활성 페어링이 없으면 발신자 목록에 "No active paired senders"만 보인다. 작업을 decide로 바꾸면 Choice Index 칸, approve로 바꾸면 안내 문구가 보인다. |
| 티켓 발급 | `testid:ticket-channel-input`, `testid:ticket-project-input`, `testid:ticket-run-input`, `testid:ticket-action-key-input`, `testid:ticket-issue-submit` | 활성 페어링 있음. 없으면 발급 버튼 비활성 | 네 칸 중 빈 칸이 있는 채 "Issue ActionTicket"을 누르면 오류 띠가 보인다. 모두 채워 누르면 성공 시 "ActionTicket issued" 띠가 보이고 Action Key 칸만 비워진다. 실패 시 오류 띠가 보인다. |
| 티켓 카드 보내기 | `testid:ticket-deliver-card-btn` | 미소비 티켓 선택, 티켓 제공자가 `telegram`·`slack`·`discord`·`whatsapp` 중 하나이고 프로바이더 탭에서 가상의 테스트 자격 증명으로 연결 설정됨, 로컬 가짜 수신기·전송 계층으로만 보냄 (실제 외부 서비스·실제 발송 금지) | 가짜 수신기·전송 계층이나 가상 자격 증명이 없으면 누르지 않고 버튼의 비활성·차단 상태만 확인한다. 둘 다 있으면 "Deliver Card to 제공자"를 누른다. 처리 중 비활성화되고, "Delivered card for ..." 띠 또는 오류 띠가 보인다. |
| 티켓 취소 | `testid:ticket-revoke-btn` | 미소비 티켓 선택. 소비된 티켓은 버튼 없음 | "Revoke Ticket"을 누른다. 처리 중 비활성화되고, "Revoked ..." 띠 또는 오류 띠가 보인다. |
| 수신 채널 선택 | `testid:inbound-test-provider` | 외부 수신 탭 | "이메일"을 고른다. 입력 칸과 확인 버튼이 사라지고 "이메일 미리보기 열기" 버튼만 보인다. |
| 허용 여부 확인 | `testid:inbound-test-sender`, `testid:inbound-test-channel`, `testid:inbound-test-text`, `testid:inbound-test-run-btn` | 메신저 채널 선택, 기본값 operator·chat-1·빈 메시지 | 빈 칸이 있으면 "허용 여부 확인"이 비활성화된다. 테스트 문구를 넣고 누르면 처리 중 칸이 잠기고 "허용", "차단" 또는 확인 실패 문구가 보인다. 칸을 고치면 결과가 지워진다. |
| API 키 입력 검사 | `testid:provider-secret-slug-input`, `testid:provider-secret-value-input` | 설정 "프로바이더 API 키" 섹션, 가짜 키 | 규칙에 맞지 않는 슬러그로 "키 저장"을 누르면 슬러그 형식 오류 문구가 보인다. 키 값을 비우면 "저장할 API 키 값을 입력하세요." 문구가 보인다. 키 칸은 글자가 가려진다. |
| API 키 저장 | `testid:provider-secret-save-btn` | 올바른 슬러그와 가짜 키 값 | "키 저장"을 누른다. 키 칸이 바로 비워지고 저장 중 세 컨트롤이 비활성화된다. 응답에 따라 "provider.슬러그.apiKey 저장됨" 문구와 알림, 또는 저장 실패 문구와 알림이 보인다. |

### 13.4 봇 만들기, 봇 대화, 브라우저 확인, 그룹 대화, 봇 설정

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 빈 상태 새 봇 | `testid:empty-create-bot-btn` | 선택한 봇·그룹 대화 없는 작업 공간 | "+ 새 봇 추가"를 누른다. 새 봇 창이 열린다. 전체 봇 멈춤 중에는 버튼이 비활성이다. |
| 템플릿에서 시작 | `testid:create-bot-from-templates-btn` | 새 봇 창, 템플릿 열기 동작이 연결된 화면 | "템플릿에서"를 누른다. 새 봇 창이 닫히고 목록 요청이 성공하면 템플릿 창이 열린다. 요청이 실패하면 템플릿 창이 열리지 않는다. |
| 한 문장 초안 | `testid:bot-nl-draft-btn` | 새 봇 창, 한 문장 칸에 테스트 문장 | "초안 채우기"를 누른다. "채우는 중..." 동안 비활성이고, 받으면 이름·역할·지침 칸과 안내 문구가 채워진다. 실패하면 안내 자리에 오류가 나온다. 문장 칸이 비면 비활성이다. |
| 제안 권한 칩 | `testid:bot-nl-permission-chip` | 제안 권한이 현재 확인 기준과 다름, 템플릿·가져오기 초안 아님 | "제안 권한 적용" 칩을 누른다. 확인 기준만 제안 값으로 바뀌고 칩이 사라진다. |
| 실행 위치와 에이전트 | `testid:bot-exec-host-select`, `testid:bot-agent-harness-select` | 새 봇 창 | 실행 컴퓨터를 바꾼다. 아래 안내 문구가 바뀐다. 선택 불가 호스트는 비활성 항목이다. 에이전트를 바꾸면 안내에 그 이름이 나온다. 목록이 비면 "기본 연결 모델"만 있다. |
| 새 봇 브라우저 권한 | `testid:create-bot-browser-read-toggle`, `testid:create-bot-browser-interact-toggle` | 새 봇 창 | "내장 브라우저"를 눌러 켠다. 그 뒤에만 "페이지 조작 (매번 확인)"을 누를 수 있다. 내장 브라우저를 끄면 페이지 조작도 꺼진다. 템플릿·가져오기 초안이면 둘 다 비활성이다. |
| 배너 확인 기준 올리기 | `testid:bot-quick-enable-draft-btn` | 매번 확인 모드 테스트 봇 | "위험할 때만 확인 켜기"를 누른다. 버튼이 바로 사라진다. 요청이 실패하면 오류 문구 뒤 화면을 다시 불러온다. 전체 봇 멈춤·보기 전용 연결이면 비활성이다. |
| 배너 이동 버튼 | `testid:bot-guidance-permissions-btn`, `testid:bot-guidance-routines-btn` | 안내 배너 표시(매번 확인, 멈춤, 멈춘 예약 중 하나), 예약 버튼은 예약 1개 이상 | "확인 기준"을 누른다. 설정 패널의 확인 기준 탭이 열린다. "예약 확인"을 누르면 설정 탭이 열리고 예약 영역이 펼쳐진다. |
| 배너 봇 설정 이동 | `testid:bot-guidance-settings-btn` | 안내 배너 표시 | 멈춤 상태면 "봇 설정에서 관리", 아니면 "봇 설정 열기"를 누른다. 봇 설정 패널의 기본 탭이 열리고 초점이 봇 설정 안으로 이동한다. |
| 이전 대화 | `testid:bot-chat-load-older-btn` | 더 오래된 기록이 남은 테스트 봇 | "이전 대화 더 보기"를 누른다. "이전 대화 불러오는 중..."으로 바뀌고 끝날 때까지 비활성이다. |
| 입력 지우기 | `testid:bot-run-clear-btn` | 봇 입력창에 글자 있음, 음성 입력 아님 | 입력 지우기 아이콘을 누른다. 입력창이 비고 아이콘이 사라진다. 요청 처리 중·전체 봇 멈춤·보기 전용 연결이면 비활성이다. |
| 브라우저 화면 캡처 | `testid:bot-browser-screenshot-trigger`, `testid:bot-browser-screenshot-lightbox`, `testid:bot-browser-lightbox-close-btn` | 테스트 페이지 캡처가 있는 봇 대화 | 캡처 이미지를 누른다. 크게 보기 창이 열린다. 창은 표시 영역이라 누르지 않는다. "닫기"나 창 안 Escape 키로 닫힌다. |
| 브라우저 조작 승인 | `testid:bot-browser-approve-btn` | 테스트 페이지 클릭·입력 승인 카드 | "승인"을 누른다. 카드 식별 정보가 모두 있을 때만 승인 요청을 보낸다. 카드는 바로 사라지지 않는다. 전체 봇 멈춤·시작 확인 중·처리 중이면 비활성이다. |
| 브라우저 거절과 보류 | `testid:bot-browser-reject-btn`, `testid:bot-browser-later-btn` | 테스트 페이지 클릭·입력 승인 카드 | "거절"을 누른다. 카드가 바로 사라지고, 카드 식별 정보가 모두 있을 때만 거절 요청을 보낸다. "나중에"는 요청 없이 카드만 숨긴다. 처리 중이면 둘 다 비활성이다. |
| 보안 확인 멈춤 | `testid:bot-browser-wall-finish-btn`, `testid:bot-browser-wall-abort-btn`, `testid:bot-browser-wall-later-btn`, `testid:bot-browser-wall-later-note` | 테스트 페이지 보안 확인·로그인 화면으로 멈춘 카드 | "작업 끝내기"는 끝내기, "그만두기"는 중단을 요청한다. 성공하면 카드가 사라지고 작업 공간을 다시 불러온다. 실패하면 카드가 남고 카드 안에 오류가 나온다. "나중에"는 요청 없이 카드를 한 줄로 접고, 그 줄을 누르면 다시 펼친다. 새로 고쳐도 봇이 기다리는 동안 카드가 다시 나온다. 처리 중이면 단추가 비활성이다. |
| 그룹 대화 보내기 | `testid:room-composer-input`, `testid:room-composer-submit-btn` | 테스트 봇만 있는 격리 그룹 대화, 연결됨 | 테스트 문장을 넣고 Shift 없이 Enter를 누른다. 메시지를 보낸다. 한글 조합 중 Enter는 보내지 않는다. 실패하면 입력창 아래 오류가 나온다. 글·첨부 없음, 연결 끊김, 전체 봇 멈춤, 보기 전용, 방 중단·보관이면 보내기가 비활성이다. 예산·반복 멈춤 방은 다른 버튼이 대신 나온다. |
| 그룹 대화 입력 잠김 | `testid:room-composer-form` | 전송 중, 재시도 대기, 전체 봇 멈춤, 보기 전용 연결 중 하나 | 폼 위로 테스트 파일을 끌어 놓는다. 놓기가 막히고 입력창이 비활성이다. 폼은 묶음 영역이라 직접 누르지 않는다. |
| 그룹 대화 멈추기 | `testid:room-composer-stop-btn` | 봇이 답하는 중, 입력창·첨부 비어 있음 | 보내기 자리의 멈춤 버튼을 누른다. 현재 대화 차례를 멈추는 요청을 보낸다. 보기 전용 연결이면 비활성이다. |
| 그룹 대화 파일 첨부 | `testid:room-attach-btn`, `testid:room-file-input` | 격리 그룹 대화, 개인 파일이 아닌 테스트 파일 | 도구 버튼을 누르고 "파일 첨부"를 고른다. 숨은 파일 입력의 선택 창이 열린다. 자동 테스트는 이 입력에 테스트 파일을 넣는다. 받아들인 파일은 입력창 위 첨부 줄에 나온다. 빈 파일·개수·크기 초과는 알림과 입력창 아래 오류로 나온다. 입력 잠김이면 "파일 첨부"가 비활성이다. |
| 그룹 대화 답장 대상 | `testid:room-reply-target-pill`, `testid:room-reply-option-auto`, `testid:room-reply-option-all` | 격리 그룹 대화, 입력 잠김 아님 | 답장 대상 버튼을 누른다. "답장할 봇 선택" 창이 열린다. "자동 (기본)"이나 "모든 봇"을 누르면 창이 닫히고 버튼 글자가 바뀐다. 다시 열면 고른 항목에 "선택됨"이 보인다. 위아래 방향키로 항목을 옮긴다. |
| 설정 봇 상태와 보관 | `testid:inspector-toggle-bot-state`, `testid:inspector-archive-bot`, `testid:bot-archive-cancel`, `testid:bot-archive-confirm` | 테스트 봇 설정 탭, 상태·보관 동작이 연결된 화면 | 봇 설정에서 "봇 일시 정지"와 "봇 삭제"는 이름과 영향을 확인한 뒤 반영한다. "봇 재개"는 바로 요청한다. 삭제는 대화와 기억을 남기는 보관 처리다. 이 봇이 현재 차례를 맡은 그룹방만 중단한다. 대기 요청은 거절하고, 대기 중이거나 승인된 항목은 무효로 처리한다. 열린 문서 초안은 취소된다. 열린 설정에서 "봇 설정"을 다시 눌러도 창은 유지한다. 보기 전용에서는 변경할 수 없다. 시안 action579에서 일시 정지와 삭제의 확인 창, 취소와 Esc 뒤 초점 복귀를 확인한다. 시안 action579-pause-confirm과 action579-archive-confirm은 보기 전용일 때 바로 들어갈 수 없다. |
| 예약 만들기 | `testid:inspector-disclosure-routines`, `testid:routine-create-btn`, `testid:routine-title-input`, `testid:routine-mode-select`, `testid:routine-timezone-select` | 테스트 봇 설정 탭 | 예약 제목줄을 눌러 펼친다. "+ 새 스케줄 만들기"를 누르면 "새 스케줄 만들기 (기본 멈춤)" 패널이 매일·09:00으로 열린다. 새 예약은 현재 기기 시간대(5개 예시 밖 유효 IANA 지역 포함, Asia/Calcutta는 Asia/Kolkata로 정규화)를 기본 제안하되 한국어 설정만으로 지역을 강제하지 않으며, 한국 시간(서울)(서버 값 Asia/Seoul)을 바로 선택할 수 있다. 반복 방식을 바꾸면 맞는 칸만 나온다. 시간대를 바꾸면 다음 3회 미리보기가 바뀐다. 보기 전용 연결이면 버튼과 입력 칸이 비활성이다. 담당 봇, 실행할 작업, 반복 시각, 시간대를 입력하고 다음 3회를 확인한다. #4288 #4398 |
| 예약을 말로 채우기 | `testid:routine-say-input`, `testid:routine-say-fill` | "새 스케줄 만들기" 패널에서만 표시. 글이 비었거나 읽는 중이면 "칸 채우기" 비활성. 보기 전용 연결이면 비활성 | 문장을 적고 "칸 채우기"를 누르거나 Enter를 친다. 아래 스케줄 칸이 채워지고 "아래 칸을 채웠어요. 확인한 뒤 추가하세요."가 보인다. 읽지 못하면 오류 글이 보인다. 이 동작만으로는 스케줄이 추가되지 않는다. |
| 예약 세부 칸 | `testid:routine-interval-value`, `testid:routine-interval-unit`, `testid:routine-time-input`, `testid:routine-day-of-month-input`, `testid:routine-custom-cron-input`, `testid:routine-prompt-input` | 예약 만들기·편집 패널 | "매 N분/시간"에서 간격에 0이나 빈 값을 넣는다. 1로 바뀐다. 단위는 `testid:routine-interval-unit`(분/시간), 시각은 `testid:routine-time-input`, 날짜는 `testid:routine-day-of-month-input`으로 정한다. 서머타임 예외(사라진 시각은 전환 직후 첫 유효 시각으로 조정, 반복 시각은 첫 1회만 — 매일·평일·매주·매월·직접 입력(Cron) 공통)는 해당 지역에서만 표시하고 한국 시간(서울)·UTC·인도(콜카타) 예약에서는 관련 옵션이나 경고를 드러내지 않는다. 알 수 없는 지역은 계산 함수와 후속 서버 검증에서 거절한다. "직접 입력(Cron)"에서 다음 실행을 계산하지 못하면 미리보기에 "표현식을 확인해 주세요"가 나온다. 실행 지침에는 테스트 지침만 넣는다. #4398 |
| 예약 저장 | `testid:routine-save-btn`, `testid:routine-timezone-rule-select`, `testid:routine-dst-note`, `testid:settings-schedule-detail-timezone-rule` | 예약 만들기·편집 패널 및 설정 상세 (아래 선택자는 웹 기준) | 이름 없이 "스케줄 추가"를 누른다. "스케줄 이름을 입력해 주세요."가 나온다. 이름이 있으면 멈춤 상태(새 예약 기본 timezoneRule: "local")로 생성을 요청하고 성공하면 패널이 닫힌다. 편집 중에는 "저장"으로 보인다. 기존 미전환 예약은 기본 legacy(기존 규칙)를 유지해 원문·실행 이력·커서를 보존하며, 사용자가 공용 `Select`(`testid:routine-timezone-rule-select`)로 명시적으로 전환·원복할 때만 누락분 재실행 없이 다음 시각부터 다시 맞춘다. DST 지역에서만 `testid:routine-dst-note`가 표시된다. 목록 카드별 규칙 표시는 `routine-detail-timezone-rule-<routineId>`, 설정 상세 규칙 표시는 `testid:settings-schedule-detail-timezone-rule`이다. 보기 전용·처리 중이면 비활성이다. 재조회 후 상세에서만 사용 상태를 바꾸고 다른 일정이 유지되는지 확인한다. #4398 |
| 워크플로우 만들기 | `testid:inspector-disclosure-workflows`, `testid:workflow-create-btn`, `testid:workflow-name-input`, `testid:workflow-add-step-btn` | 테스트 봇 설정 탭 | 워크플로우 제목줄을 눌러 펼친다. "+ 새 워크플로우"를 누르면 기본 단계 2개로 편집 패널이 열린다. 이 버튼은 전체 봇 멈춤·보기 전용에서도 비활성이 아니다. 이름에 테스트 값을 넣는다. "단계 추가"를 누르면 고른 종류의 단계가 끝에 붙는다. |
| 워크플로우 저장 | `testid:workflow-save-btn` | 워크플로우 편집 패널 | "저장"을 누른다. 이름이 비면 "워크플로우 이름을 입력해 주세요.", 단계가 없으면 단계 추가 안내 오류가 나온다. 조건 단계 값이 틀리면 그 단계에 오류가 나오고 요청하지 않는다. 새 워크플로우는 꺼진 상태로 요청하고 성공하면 패널이 닫힌다. 처리 중이면 비활성이다. |
| 채널 연결 카드 | `testid:binding-connector-select`, `testid:binding-mode-select`, `testid:binding-owner-only-toggle`, `testid:binding-save-btn` | 설정 탭 "봇별 채널 · 계정 연결" 카드, 테스트 커넥터만 연결 | 같은 ID가 라우팅 패널에도 있으니 이 카드 안에서 찾는다. 커넥터와 허용 범위를 고르고 "연결"을 누른다. 성공하면 카드 아래 목록에 행이 나온다. "나만 말을 걸 수 있게"는 처음에 켜져 있다. 직접 API·구독 로그인 봇에서 끄고 저장하면 끌 수 없다는 오류가 나온다. 커넥터가 없거나 처리 중이면 "연결"이 비활성이다. |
| 라우팅 패널과 기존 바인딩 | `testid:bot-routing-panel`, `testid:binding-id-input`, `testid:binding-model-input` | 테스트 봇 설정 탭 | "프로바이더 바인딩과 라우트 단계" 제목줄을 눌러 펼친다. 불러오는 동안 불러오는 중 문구가 나온다. ID·모델 칸에 테스트 값을 넣는다. 기존 바인딩 항목을 누르면 칸이 채워지고 공유 바인딩 경고가 나온다. |
| 지금 답하는 모델 | `testid:bot-answer-now` | 라우팅 패널 펼침 | 답하는 모델과 까닭이 나온다. 봇에 고른 모델, 바인딩, 기본값 순서로 정한다. 붙인 바인딩으로 답할 수 없으면 까닭이 오류로 나온다. |
| 바인딩으로 답하기 | `testid:binding-answer-btn`, `testid:bot-answer-confirm-summary`, `testid:bot-answer-confirm`, `testid:bot-answer-cancel` | 라우팅 패널 펼침, 바인딩 1개 이상 | 바인딩 줄의 "이 바인딩으로 답하기"를 누른다. 바뀌는 모델과, 바꾸면 답할 수 없는 까닭이 확인 창에 나온다. "취소"를 누르면 아무것도 저장하지 않는다. 확인하면 이 봇에 고른 모델을 지우고 바인딩을 붙이며, 그 줄이 "사용 중"으로 바뀐다. 답할 수 없는 바인딩은 확인 창 없이 까닭만 나온다. 전체 봇 멈춤·보기 전용·처리 중이면 비활성이다. |
| 라우팅 하네스와 인증 | `testid:binding-harness-select`, `testid:binding-auth-mode-select` | 라우팅 패널 펼침 | 하네스를 HTTP API 계열로 바꾼다. 인증 방식에서 host_cli_login이 빠진다. 엔드포인트 미지원 하네스로 바꾸면 인증 방식이 host_cli_login이 되고 엔드포인트·보관함 참조 값이 비워진다. |
| 라우팅 조건부 칸 | `testid:binding-adapter-input`, `testid:binding-endpoint-input`, `testid:binding-vault-ref-input` | 라우팅 패널 펼침 | 하네스를 http-media로 바꾼다. 어댑터 칸이 나온다. 엔드포인트 칸은 엔드포인트 지원 하네스에서만, 보관함 참조 칸은 인증 방식 vault_ref에서만 나온다. 보관함 참조에는 테스트 참조 이름만 넣는다. |
| 라우팅 바인딩 저장 | `testid:binding-save-bot-copy-btn` | 라우팅 패널 펼침 | 패널 안 "바인딩 저장"(채널 연결 카드와 같은 ID)을 누른다. 입력이 틀리면 오류, 맞으면 저장을 요청하고 성공 시 "바인딩 저장됨"과 갱신된 목록이 나온다. 저장하면 답하는 모델이 바뀌는 봇이 있으면 먼저 확인 창(`bot-answer-confirm-dialog`)에 그 봇들이 나온다. ID가 기존 바인딩과 같으면 "이 봇 전용 복사본 만들기"가 보인다. 누르면 전용 ID로 저장하고 ID 칸과 안내 문구가 바뀐다. 두 버튼은 전체 봇 멈춤·보기 전용·처리 중이면 비활성이다. |
| 라우트 단계 추가 | `testid:route-step-add-btn` | 라우팅 패널 펼침, 불러오기 오류 없음 | 제목 아래에 "아직 답변에 쓰이지 않아요."가 나온다. "단계 추가"를 누른다. 목록 끝에 번호가 붙은 단계 카드가 생긴다. 불러오는 중·불러오기 실패·단계 저장 중·전체 봇 멈춤·보기 전용이면 비활성이다. |
| 라우트 단계 저장 | `testid:route-steps-save-btn` | 라우팅 패널 펼침, 불러오기 오류 없음 | "라우트 단계 저장"을 누른다. 단계 키·바인딩 누락, 미디어 단계와 http-media 바인딩 불일치, 마지막이 아닌 비디오 단계가 있으면 오류만 나오고 요청하지 않는다. 단계가 없으면 빈 목록으로 요청한다. 성공하면 "라우트 단계 저장됨"이 나온다. 비활성 조건은 단계 추가와 같다. |

### 13.5 봇 추가와 가져오기, 도구 연결, 원격 접근

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 봇 화면 | `testid:open-create-bot-btn` | 전체 봇 멈춤 꺼짐. 켜져 있으면 버튼 비활성 | "새 봇 추가"를 누른다. 빈 봇 만들기 창이 열린다. |
| 봇 만들기 창 | `testid:add-exec-host-toggle` | 봇 만들기 창 열림 | "어디서 돌까요" 옆 "+ 호스트 추가"를 누른다. 호스트 종류, 이름, 주소 칸과 "등록"이 펼쳐진다. 다시 누르면 접힌다. 이름이 비면 "등록"은 비활성이다. "등록"은 호스트 등록을 요청한다. |
| 봇 화면 갤러리 | `testid:open-templates-gallery-btn` | 전체 봇 멈춤 꺼짐, 목록 불러오는 중 아님 | "N개 템플릿 갤러리"를 누른다. 목록을 불러온 뒤 "봇 고르기" 창이 열린다. 실패하면 창 대신 갤러리에 오류 문구가 뜬다. |
| 봇 고르기 창 | `testid:template-category-my_bots` | 봇 고르기 창 열림 | "내 봇 (N)"을 누른다. 템플릿 목록이 빠지고 내 봇만 남는다. 봇이 없으면 빈 안내가 보인다. |
| 봇 고르기 창 | `testid:templates-blank-bot-btn` | 봇 고르기 창 열림 | "+ 빈 봇"을 누른다. 고르기 창이 닫히고 빈 봇 만들기 창이 열린다. |
| 봇 고르기 창 | `testid:picker-open-my-bot-btn` | 오른쪽에 내 봇 상세 표시 | "열기"를 누른다. 창이 닫히고 그 봇이 선택된다. 휴대폰 폭이면 그 봇 상세 화면으로 이동한다. |
| 봇 고르기 창 | `testid:picker-clone-my-bot-btn` | 오른쪽에 내 봇 상세 표시 | "복제해서 새로 만들기"를 누른다. 창이 닫히고 이름 뒤에 "사본"이 붙은 봇 만들기 창이 열린다. 봇은 아직 만들어지지 않는다. |
| 봇 고르기 창 | `testid:template-open-existing-btn` | 고른 템플릿과 이름이나 출처가 같은 내 봇이 있어 "이미 있음" 안내 띠 표시 | 안내 띠의 "있는 봇 열기"를 누른다. 창이 닫히고 기존 봇이 선택된다. |
| 봇 고르기 창 | `testid:templates-from-link-toggle` | 봇 고르기 창 열림 | "링크에서"를 누른다. "봇 가져오기" 패널이 열리고 링크 탭이 선택되어 있다. 다시 누르면 닫힌다. |
| 봇 고르기 창의 봇 가져오기 패널, 링크 탭 | `testid:import-source-link-tab`, `testid:from-a-link-panel` | 시험용 링크만 사용. 링크 양식 셀렉터는 이 패널 안의 양식만 대상 | 링크 탭을 누른다. 양식의 주소 칸과 선택적 해시 칸을 채우고 "안전 미리보기"를 누른다. 주소가 비거나 검사 중이면 버튼은 비활성이다. 실패하면 붉은 오류 문구가 뜬다. |
| 봇 가져오기 패널, 파일 탭 | `testid:import-source-bundle-tab`, `testid:bundle-import-form` | 시험용 파일과 글만 사용 | "파일·붙여넣기" 탭을 누른다. 파일 선택, 파일 이름, 붙여넣기 칸이 있는 양식이 보인다. 붙여넣은 글이나 ZIP이 없으면 "안전 미리보기"는 비활성이다. |
| 봇 가져오기 패널, 로컬 탭 | `testid:import-source-local-tab` | 봇 가져오기 패널 열림 | "로컬 환경" 탭을 누른다. 로컬 후보를 확인한다. 감지된 후보가 없으면 "감지된 로컬 봇 디렉터리가 없습니다."가 보인다. |
| 봇 가져오기 패널 | `testid:import-approve-btn` | 안전 요약 표시. 차단 항목, 차단된 미리보기, 추가 중이면 비활성 | "승인"을 누른다. 넘길 파일이 없으면 고르기 창이 닫히고 설치 확인 창이 열린다. 파일이 있으면 추가를 요청한다. 성공하면 패널이 닫히고 실패하면 오류 문구가 남는다. |
| 봇 설치 확인 창 | `testid:pack-hash-expand-toggle` | "상세 검증 정보 보기" 펼침 | "해시 전체 보기"를 누른다. 두 SHA-256 값이 줄바꿈되어 다 보이고 버튼이 "해시 접기"로 바뀐다. 다시 누르면 잘려 보인다. |
| 에이전트 화면 "MCP 서버" 탭 | `testid:agents-mcp-subtab-manual` | 처음에는 "마켓플레이스" 선택 | "설치됨 · 수동 설정"을 누른다. 그 칩이 강조되고 마켓플레이스 대신 수동 설정 화면이 보인다. 상단 범위 선택이 그대로 쓰인다. |
| MCP 서버 추가 창, 프로바이더 선택 | `testid:mcp-provider-choice` | "설치됨 · 수동 설정"에서 "Add server"를 누른 상태 | 서버가 보낸 프로바이더가 서버의 순서대로 모두 보인다. 하나를 골라 저장하면 그 프로바이더 id로 저장되고 새로고침 뒤에도 남는다. 서버가 모르는 프로바이더의 항목은 목록에 그 id로 보인다. 삭제하거나 수정 창에서 "Review & save"를 누르면 `Unsupported MCP provider`가 뜬다. 목록에서 시험을 누르면 `No MCP server named`가 뜬다. |
| MCP 설치 창, 설정 단계 | `testid:mcp-install-preview-btn` | 마켓플레이스 항목의 설치 창 열림. 자격 증명 칸에는 가짜 값만 입력 | "1단계 · 실행 미리보기"를 누른다. 에이전트나 필수 값이 빠지면 오류 문구가 뜬다. 다 채우면 "실행 내용 및 권한 확인" 단계로 넘어간다. 생성 중에는 비활성이다. |
| MCP 설치 창, 확인 단계 | `testid:mcp-owner-confirm-checkbox`, `testid:mcp-preview-test-btn` | 확인 단계. 시험용 서버만 사용 | 상자를 체크하지 않고 "연결 테스트"를 누르면 체크하라는 오류가 뜬다. 체크 후 누르면 연결을 시도한다. 도구 수, 도구 0개 경고, 실패 단계 중 하나가 보인다. |
| MCP 설치 창, 확인 단계 | `testid:mcp-install-confirm-btn` | 미리보기 있음, 상자 체크, 필수 값 채움. 테스트 없이도 켜짐 | "2단계 · 설치 확정"을 누른다. 테스트 중, 설치 중, 테스트 실패면 꺼져 있다. 성공하면 창이 닫힌다. 요청이 만료되거나 충돌하면 설정 단계로 돌아가 오류가 뜬다. |
| 채널 화면 "커넥터·MCP" 탭, MCP 커넥터 카탈로그 | `testid:catalog-mcp-name-input`, `testid:catalog-mcp-provider-select`, `testid:catalog-mcp-command-input`, `testid:catalog-mcp-args-input`, `testid:catalog-mcp-url-input` | 프리셋의 "슬롯 구성"을 눌러 양식 열림. 명령과 인수는 stdio 프리셋만, 주소는 원격 프리셋만 | 이름, 제공자, 명령과 인수 또는 주소가 프리셋 기본값으로 채워졌는지 본다. SSE 프리셋에서는 제공자 선택지가 하나뿐이다. |
| MCP 커넥터 카탈로그 양식 | `testid:catalog-mcp-save-btn` | 프리셋 양식 열림. 저장 중이면 비활성 | "MCP 서버 저장"을 누른다. 이름 형식 오류, 빈 명령, https가 아닌 주소면 양식 위에 오류가 뜬다. 통과하면 사용자 범위 저장을 요청한다. 성공하면 양식이 닫히고 "MCP 서버를 저장했습니다." 띠가 뜬다. |
| "커넥터·MCP" 탭, 수신 이메일 트리거 카드 | `testid:catalog-email-sim-toggle` | 카드는 항상 표시. "외부 수신" 탭의 "이메일 미리보기 열기"로 오면 이미 열려 있고 보낸 사람 칸에 초점 | "안전 규칙 시뮬레이션 열기"를 누른다. 보낸 사람, 받는 사람, 제목, 본문 칸이 예시 값과 함께 펼쳐진다. 다시 누르면 접힌다. |
| 수신 이메일 트리거 카드, 시뮬레이션 | `testid:catalog-email-from-input`, `testid:catalog-email-to-input`, `testid:catalog-email-subject-input`, `testid:catalog-email-body-input`, `testid:catalog-email-preview-btn` | 시뮬레이션 열림. 시험용 주소만 입력 | 네 칸을 채우고 "안전 규칙 검증 실행"을 누른다. 요청 중에는 비활성이다. 성공하면 taint, authorityCeiling, canApprove, canSendOutbound 결과 상자가 뜬다. 실패하면 붉은 오류 상자가 뜬다. |
| 자동화 화면 가져오기 창, Files 방식 | `testid:import-file-input` | "Import"로 창 열림. 파일 입력은 숨어 있음 | 점선 영역을 누르거나 시험용 .md, .zip을 끌어다 놓는다. 바로 미리보기를 요청한다. 성공하면 파일별 미리보기와 "Import into" 선택이 보이고, 실패하면 오류 알림이 뜬다. 미리보기만으로는 가져오지 않는다. |
| 자동화 화면 가져오기 창, Link 방식 | `testid:import-link-input` | "Link" 방식 선택. 시험용 주소만 사용 | 주소를 넣고 Enter나 "Preview"를 누른다. 서버가 링크를 한 번 내려받아 미리본다. 앞에 방식이 없으면 https://가 붙는다. 비었거나 받는 중이면 버튼은 비활성이다. |
| 설정 "네트워크 접근" 섹션 | `testid:network-password-input` | 이 컴퓨터에서 연 설정. 원격 기기에서는 칸 없음 | 비밀번호 접속은 꺼져 있어 칸과 저장, 자동 만들기 단추가 비활성이다. 저장된 비밀번호가 있으면 지금은 쓰이지 않는다는 문구가 보인다. |
| 설정 "네트워크 접근" 섹션 | `testid:network-password-delete-btn`, `testid:network-password-delete-cancel`, `testid:network-password-delete-confirm` | 이 컴퓨터에서 연 설정, 저장된 비밀번호 있음(`passwordSet: true`). 원격 기기에서는 버튼 없음 | 삭제 버튼으로 확인 창을 연다. 취소 버튼은 요청 없이 창을 닫는다. 확인 버튼은 `DELETE /api/network/password`를 보내고 성공 시 비밀번호 상태와 삭제 안내를 지운다. 실패 시 창과 저장된 비밀번호 상태를 유지하고 오류를 보인다. |
| 설정 "네트워크 접근" 섹션 | `testid:network-toggle` | 항상 비활성 | 꺼짐으로 보이고 누를 수 없다. 휴대폰은 Tailscale로 연결하라는 이유가 보인다. |
| 설정 모바일 페어링 섹션 | `testid:tailscale-copy-uri`, `testid:tailscale-copy-deeplink` | 이 컴퓨터, 서버 기능 켜짐, 모바일 인그레스 스위치 켬, "페어링 QR 생성"으로 카드 표시. 모바일 링크 복사는 앱 링크가 있을 때만 | "URI 복사"나 "모바일 링크 복사"를 누른다. 클립보드에 넣고 성공 알림을 띄운다. 실패하면 실패 알림이 뜬다. 복사한 값은 공유하지 않는다. |
| 설정 "기기 시험용 컴퓨터" 섹션 | `testid:qa-node-row`, `testid:qa-node-disconnect`, `testid:qa-node-projects` | 이 컴퓨터에서 연 설정. 연결된 시험용 컴퓨터가 하나 이상일 때만 섹션이 보인다. 시험용으로 연결한 가짜 컴퓨터에서만 누른다. | 이름, 시험 종류, 마지막 연결이 보인다. 같은 컴퓨터는 모바일 기기 목록과 로그인된 기기 목록에 나오지 않는다. "연결 끊기"를 누르면 알림이 뜨고 줄이 사라진다. 서버에 아직 연결되어 있으면 실패 알림이 뜨고 줄이 남는다. `testid:tailscale-pair-scope`에서 "기기 시험용 컴퓨터"를 고르면 시험을 맡길 프로젝트가 모두 골라진 채 보인다. 하나도 고르지 않으면 "연결 명령 만들기"를 누를 수 없다. 누르면 QR 코드 대신 `qa-node pair … && qa-node run` 명령과 고른 프로젝트 이름이 보인다. 그 명령으로 연결한 컴퓨터는 고른 프로젝트의 시험만 받는다. "모든 기기 로그아웃"은 시험용 컴퓨터만 연결되어 있어도 보인다. |
| 설정 모바일 페어링 섹션 | `testid:tailscale-recheck` | 이 컴퓨터, 서버 기능 켜짐. 확인하는 동안 비활성 | "다시 확인"을 누른다. Tailscale 상태와 VPN 상태를 다시 읽어 화면을 바꾼다. |
| 설정 모바일 페어링 섹션 | `testid:tailscale-pairing-expired` | 서버가 준 `expiresAt`이 지남 | QR과 주소가 사라지고 "이 QR 코드는 이제 쓸 수 없어요."가 보인다. "새로 만들기"를 누르면 새 QR이 나온다. |
| 설정 모바일 페어링 섹션 | `testid:tailscale-dismiss-pairing` | 페어링 카드 표시 | "숨기기"를 누른다. 페어링 카드가 사라진다. 인그레스 스위치를 꺼도 카드가 사라진다. |
| 설정 "HTTP 엔드포인트 허용 호스트" 섹션 | `testid:http-endpoint-host-input`, `testid:http-endpoint-host-add` | 저장 중이면 "추가" 비활성 | 틀린 형식이나 이미 있는 호스트로 "추가"를 누르면 오류 문구가 뜬다. 칸을 고치면 사라진다. 시험용 호스트를 추가하면 저장을 요청한다. 성공하면 칸이 비고 호스트 칩이 생긴다. |
| 설정 "연결 계정" 섹션, 계정 관리 행 | `testid:add-provider-account-btn`, `testid:add-account-contracts-retry` | 연결 계정 섹션 열림 (`add-account-dialog.tsx`) | "계정 추가"를 누른다. "계정 추가" 창이 열리고 "서비스" 선택 칸이 보인다. 지원 인증 방식 조회가 실패하면 `testid:add-account-contracts-retry`로 다시 시도한다. 실제 계정 로그인은 진행하지 않는다. |
| 설정 "백업" 섹션 | `testid:backup-restore-command` | 서버가 백업을 지원할 때만 섹션이 나온다. 손상된 백업에는 복원 버튼이 없다. | "지금 백업"을 누른다. 목록에 파일이 생긴다. "복원…"을 누르고 확인 창에서 확인한다. 서버가 파일을 검사한 뒤 서버를 끄고 실행할 명령이 보인다. 이 화면은 데이터를 바꾸지 않는다. |
| 설정 "이미지 생성" 섹션 | `testid:image-engines`, `testid:image-test` | 엔진 목록은 서버가 보낸 이름으로 나온다. 확인에 실패하면 오류와 "다시 시도"가 나온다. | 엔진을 "끄기"로 바꾼다. 설정 변경을 요청한다. 시험 이미지는 실제 요금이 들 수 있으므로 엔진을 끈 상태에서만 눌러 거절 문구를 확인한다. |
| 프로젝트 설정 · 제안과 배운 것 (이전 이름 "자기 개선") | `testid:self-improvement-refresh` | 프로젝트 화면의 설정 탭. 꺼져 있으면 스위치만 나온다. | "제안 모으기"를 켜고 "다시 모으기"를 누른다. 제안의 "검토"에서 부분 종류와 판단을 둘 다 골라야 저장 버튼이 켜진다. 저장하면 판단이 남는다. 저장소 파일은 바뀌지 않는다. 서버에 `af` 도구가 없으면 다시 모을 수 없는 이유와 `af tools resolve` 안내가 나온다. |
| 프로젝트 원격 저장소 안내 | `testid:check-remote` | 로컬 전용 프로젝트의 저장소 화면과 패널, 자율 모드 창, 원격 누락 경고 띠 | "Check again"을 누른다. 확인 중에는 아이콘이 돌고 비활성이다. 결과 문구가 옆에 뜬다. 새로 연결되면 성공 알림도 뜬다. 실패하면 붉은 "Couldn't check" 문구가 보인다. |
| 프로젝트 머리말, 팩토리 패널 | `testid:open-factory-view` | 팩토리 모드 프로젝트 | "Factory view"를 누른다. 그 프로젝트의 전체 화면 팩토리 보기로 이동한다. 이동 링크이므로 상태를 바꾸지 않는다. |

### 13.6 셸 바·팩토리·스레드·봇·설정 조작

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 명령 팔레트 열기 | `testid:ambient-palette-trigger` | 상단 바는 md 이상 너비에서만 나오고, 휴대폰 화면과 설정 화면에는 없다. | 상단 바에서 명령 팔레트를 연다. 왼쪽 메뉴의 검색 아이콘(`sidebar-search-btn`)은 검색 화면(`/search`)을 연다. |
| 상단 바 확인 필요 알약 | `testid:ambient-needs-you` | 상단 바 표시 중, 열린 받은편지함 항목 1개 이상. | "확인 필요 · N"을 누른다. 받은편지함으로 이동한다. |
| 사이드바 봇 추가 | `testid:sidebar-add-bot-btn` | 사이드바 봇 구역 머리의 "+ 새 봇". | 누른다. 봇 화면으로 이동하고 봇 만들기 창이 열린다. |
| 전체 봇 멈춤 해제, 첫 확인 | `testid:ambient-estop-step1` | 기존 비상 정지가 켜진 경우에만 상단 메뉴에서 해제 창을 연다. 봇 목록의 복구 단추는 직접 해제를 요청한다. 평소에는 새로 전체 정지를 시작하는 단추가 없다. | "전체 봇 다시 켜기"를 누른다. 기다리던 작업이 시작될 수 있다는 안내와 "다시 켜기"가 보인다. 초점은 "취소"로 간다. |
| 전체 봇 멈춤 해제, 마지막 확인 | `testid:ambient-estop-step2` | 첫 확인을 누른 뒤에만 나온다. 요청 처리 중에는 비활성이다. | "다시 켜기"를 누른다. 성공하면 창이 닫히고 "전체 봇을 다시 켰어요" 알림이 뜬다. 실패하면 창이 남고 창 안에 오류 문구가 보인다. |
| 상태 바 한도 표시 전환 | `testid:statusbar-quota-mode` | 하단 상태 바는 md 이상 너비에서 나오고 설정·PM 화면에는 없다. 세션 화면이거나 알릴 상태가 있을 때만 보인다. 제공자 한도 정보가 있어야 한다. | "잔여"나 "사용됨"을 누른다. 문구와 한도 막대 퍼센트가 잔여와 사용 사이에서 바뀐다. |
| 상태 바 계정 전환 알약 | `testid:statusbar-failover-pill` | 한도 정보가 있고, 앱을 연 뒤 계정 전환 이벤트를 받았을 때만 나온다. | "전환됨: A → B"를 누른다. 설정 화면으로 이동한다. |
| 상태 바 확인 링크 | `testid:statusbar-needs-you` | 상태 바 표시 중이면 항상 있다. | "확인 N"을 누른다. 받은편지함으로 이동한다. 개수가 0이면 흐린 색이다. |
| 상태 바 전체 작업 멈춤 메뉴 | `testid:statusbar-stop-trigger` | 범위는 등록된 모든 저장소의 자동 작업이다. 요청 처리 중에는 버튼이 비활성이다. | 오른쪽 끝 일시정지 아이콘을 누른다. 실행과 잠금이 없으면 "Nothing running to stop" 안내만 있다. 실행 중이면 "Pause new work only"와 "Stop active runs too"가 있다. 잠금 중이면 "Resume all work"가 있고, 멈춤 잠금이면 "Stop active runs too"도 있다. 자동 작업 상태가 없으면 세션 수 안내만 있다. "Stop active runs too"는 확인 창을 먼저 띄우고 "닫기"는 요청하지 않는다. |
| 호스트 연결 다시 확인 | `testid:host-disconnect-retry` | "연결이 끊겼어요"·"마지막 {시각}" 한 줄 배너가 보일 때만 나온다. | "다시 연결"을 누른다. 확인이 끝날 때까지 회전 아이콘이 돌며 "컴퓨터에 다시 연결하는 중"으로 바뀌고 버튼이 비활성이다. |
| 호스트 재개 | `testid:host-mode-resume-button` | 컴퓨터를 다시 켠 뒤 멈춘 알림에서 서버가 재개 가능을 알릴 때만 나온다. 재개 전에는 새 작업과 자동 실행이 막힌다. 읽기만 되는 알림과 데이터를 확인하는 알림에는 버튼이 없다. 연결이 끊기면 비활성이다. | "다시 시작"을 누른다. 요청 중에는 "다시 시작하는 중…"과 비활성이다. 성공하면 "다시 시작을 요청했어요."로 시작하는 알림이 뜬다. 멈춘 알림은 서버가 일반 모드를 알린 뒤 사라진다. 실패하면 멈춘 알림 안에 까닭이 나오고 버튼은 남는다. "멈춘 채로 두기"를 누르면 한 줄로 줄고, 버튼은 그대로 보인다. "펼치기"로 되돌린다. |
| 팩토리 마무리 후 중지 | `testid:kill-switch-drain` | 팩토리 패널이나 팩토리 뷰 머리글이다. 범위는 이 프로젝트 팩토리다. "Kill switch" 메뉴는 중지 설정이 꺼져 있고 마무리 중이 아닐 때만 나온다. | "Kill switch"에서 "Finish current work, then stop"을 고른다. "Finish current work, then stop?" 창과 시간 제한 선택(기본 "No time limit")이 뜬다. "Cancel"은 요청 없이 닫는다. |
| 팩토리 즉시 중지 | `testid:kill-switch-now` | "Kill switch" 메뉴가 보일 때다. 마무리 중에는 메뉴 대신 별도 "Stop now" 버튼이 있다. | "Stop now"를 고른다. "Stop this factory now?" 창이 뜬다. "Cancel"은 요청 없이 닫는다. 중지 설정이 켜지면 "Kill switch"와 "Resume" 없이 "Release kill switch"만 남는다. |
| 팩토리 마무리 재개 | `testid:factory-drain-resume` | 마무리가 진행 중일 때만 나온다. 팩토리 뷰 머리글의 루프 일시정지용 "Resume"은 마무리 중에 숨는다. | "Resume"을 누른다. 확인 창 없이 바로 요청한다. 루프가 일시정지면 루프 재개를, 아니면 마무리 취소를 요청한다. 요청 중에는 비활성이다. 성공 알림은 "Factory resumed"나 "Project stop setting is off"다. |
| 팩토리 안내 시트 | `testid:factory-guide-open`, `testid:factory-guide-link` | 안내 버튼은 팩토리 패널과 팩토리 뷰 머리글에 있고 sm 미만에서는 아이콘만 보인다. 안내 링크는 팩토리 뷰 보드의 빈 단계 안내와 확인 필요 구역의 밑줄 문구다. | "How it works"나 밑줄 문구를 누른다. 팩토리 안내 시트가 열린다. 절이 지정된 링크는 그 절로 이동한다. |
| 용어 도움말 | `testid:info-hint` | 팩토리 칩과 도식, 예약 달력, 자동화 양식 등의 "?" 아이콘이나 점선 밑줄 용어다. | 마우스를 올리거나 포커스하거나 누른다. 설명 툴팁이 뜬다. 터치에서 다시 누르거나, Escape나 다른 곳을 누르면 닫힌다. |
| 파이프라인 칩 | `testid:pipeline-chip` | 팩토리 패널 도식의 단계마다 작업 항목 칩이 최대 4개 나온다. | 칩을 누른다. 대기 중이 아니고 에이전트 세션이 있으면 세션 화면으로, 아니면 항목 상세 화면으로 이동한다. |
| 최근 병합 항목 | `testid:factory-item-link` | "Recent merges & reverts" 열의 행이다. 중지된 항목은 링크 옆에 재시도 버튼이 따로 있다. | 행 링크를 누른다. 항목 상세 화면으로 이동한다. |
| 보류 후속 목록 | `testid:held-follow-ups` | 다크 팩토리 정찰 노드나 정찰 카드에 보류된 리뷰 후속이 1개 이상일 때만 나온다. | "N held follow-ups"를 누른다. "Held review follow-ups" 팝오버가 열린다. 안의 "File now"는 이슈 생성을, "Dismiss"는 항목 버림을 요청한다. |
| 스팟 체크 카드 | `testid:factory-spot-checks` | 스팟 체크가 꺼져 있고 보여 줄 기록도 없으면 숨는다. 확인할 병합이 있으면 처음부터 펼쳐져 있다. | "Spot-checks" 요약 줄을 누른다. 카드가 펼쳐지고 접힌다. 확인할 병합이 있으면 "N to check"가 강조된다. |
| 스코어카드 | `testid:factory-scorecard` | 팩토리 패널에서 처음에는 접혀 있고, 펼칠 때만 데이터를 불러온다. | "Scorecard" 요약 줄을 누른다. 불러오는 중에는 자리 표시가 보인다. 데이터가 없으면 "No finished factory work in the last N days.", 실패하면 "Couldn't load the scorecard:" 문구가 보인다. |
| 팩토리 뷰 보기 모드 | `testid:factory-view-mode` | 팩토리 모드 프로젝트의 팩토리 뷰 머리글에 항상 있다. 선택은 이 브라우저에 기억된다. | "Board"나 "Floor"를 누르거나 묶음 안에서 화살표 키를 누른다. 선택과 화면이 바뀐다. WebGL을 쓸 수 없으면 "Factory floor needs WebGL; showing the board." 안내와 보드가 남는다. |
| 팩토리 뷰 층 탭 | `testid:factory-view-storeys` | Floor 모드이고 정찰이 있는 다크 팩토리일 때만 나온다. 640px 미만은 Workshop과 Lookout, 그 이상은 Both도 있다. | 탭을 누르거나 화살표 키로 옮긴다. 선택된 층이 바뀐다. |
| 팩토리 뷰 전체 화면 | `testid:factory-view-fullscreen` | 브라우저가 전체 화면을 지원할 때만 나온다. | "Full screen"을 누른다. 전체 화면이 되고 문구가 "Exit full screen"으로 바뀐다. |
| 팩토리 뷰 나가기 | `testid:factory-view-exit` | 팩토리 뷰 머리글 오른쪽 끝이다. | "Exit"를 누른다. 프로젝트 화면으로 돌아가고 전체 화면이면 함께 해제된다. |
| 팩토리 뷰 작업 카드 | `testid:factory-view-card` | Board 모드의 단계 열과 확인 필요 구역에 나온다. | 카드를 누른다. 항목 옆 시트가 열린다. |
| PM 채팅 떠 있는 버튼 | `testid:factory-view-chat-open` | 1024px 미만 너비에서만 오른쪽 아래에 나온다. | "PM chat"을 누른다. Board 모드는 아래 채팅 시트가, Floor 모드는 장면 위 채팅이 열린다. |
| PM 채팅 세로 띠 | `testid:factory-view-chat-show` | 1024px 이상 너비에서 채팅이 닫혀 있을 때만 나온다. | 세로 "PM chat" 띠를 누른다. 너비와 모드에 따라 채팅 열, 오른쪽 시트, 장면 위 채팅 중 하나가 열린다. Floor 모드의 붙은 채팅은 열리면서 입력칸에 포커스가 간다. |
| Floor PM 채팅 접기 | `testid:factory-view-pm-chat-fold` | Floor 모드 PM 채팅 머리의 "-" 버튼(Fold the PM chat)이다. | 누른다. 채팅이 접힌다. 세로 띠나 떠 있는 버튼으로 다시 열 수 있다. |
| PM 채팅 이전 턴 | `testid:factory-view-chat-earlier` | PM 세션이 있고, 빠른 채팅에 숨은 이전 턴이 있거나 서버에 더 있을 때만 나온다. | "Earlier turns in the full chat"나 "N earlier turns in the full chat"를 누른다. 프로젝트 PM 전체 채팅으로 이동한다. |
| Floor 인물 | `testid:factory-view-floor-figure` | Floor 모드이고 WebGL이 동작한다. 3D 장면은 장식이고, 그 위의 글자 없는 투명 버튼이 실제 조작 대상이다. | 인물을 누르거나 포커스 후 Enter를 누른다. 항목이 있으면 항목 시트, PM이면 PM 채팅, 세션만 있으면 세션 화면이 열린다. 화살표, Home, End로 인물과 상자 사이를 옮긴다. |
| Floor 수리 구역 상자 | `testid:factory-view-floor-crate` | 수리 구역 항목이 있을 때 최대 3개 나오는 투명 버튼이다. | 상자를 누르거나 포커스한다. 수리 구역 카드가 열린다. |
| Floor 화면 맞춤 | `testid:factory-view-floor-fit` | Floor 장면 오른쪽 아래 버튼이다. | "Fit"을 누른다. 작업장 전체가 화면에 맞춰진다. |
| Floor 승무원 목록 | `testid:factory-view-floor-roster-open`, `testid:factory-view-floor-roster-row` | 열기 버튼은 640px 미만에서만 나온다. 그 이상은 장면 왼쪽의 접고 펴는 "Crew" 서랍을 쓴다. | 640px 미만에서 "Crew N"을 누른다. 아래 시트로 목록이 열린다. 행을 누르면 인물을 누른 것과 같게 동작하고 시트가 닫힌다. 넓은 화면에서 행에 마우스를 올리거나 포커스하면 옆에 카드가 뜬다. |
| Floor 카드 세션 열기 | `testid:factory-view-floor-card-session` | 인물 카드나 넓은 화면 목록 카드에서, 세션이 있는 에이전트만 나온다. | "Open session"을 누른다. 그 세션 화면으로 이동한다. |
| 프로젝트 설정 탭 | `testid:project-settings-btn` | 프로젝트 화면 머리글이다. | "설정"을 누른다. 설정 탭으로 바뀌고 버튼이 강조된다. 다시 누르면 기본 화면으로 돌아온다. |
| 프로젝트 자율 모드 | `testid:autonomy-mode-button` | 머리글 메타 줄에 있고 sm 미만에서는 숨는다. 팩토리 모드면 알약에 "· exp"가 붙는다. | 모드 알약을 누른다. 자율 모드 대화상자가 열린다. |
| 열린 세션 권한 적용 | `testid:apply-level` | 프로젝트 설정 권한 줄에서, 다른 권한 수준인 열린 세션이 있을 때만 나온다. | "Apply (수준) to open sessions"를 누른다. 올리는 세션이 있으면 대상 목록 확인 창이 먼저 뜨고 "Cancel"로 닫을 수 있다. 내리기만 하면 바로 요청한다. 처리 중에는 "Applying…"과 비활성이다. 바꾸지 못한 세션은 이유와 함께 빨간 목록에 남는다. |
| 프로젝트 Now 카드 | `testid:now-card` | 작업 화면 "Now" 목록에 진행, 대기, 대기열 작업마다 나온다. | 세션이 있는 카드를 누른다. 세션 화면으로 이동한다. 세션이 없는 카드는 링크가 아닌 표시 전용이다. |
| 자동화 실행 세션 링크 | `testid:run-session-link` | 자동화 실행 목록과 자동화 상세의 최근 실행이다. 대기 중이 아니고 세션이 있는 실행만 나온다. 대기 중 실행은 그 자리에 "Cancel"이 있다. | "Session"을 누른다. 그 실행의 세션 화면으로 이동한다. |
| 생각 화면 시작 | `testid:everyday-prompt-input`, `testid:everyday-start-button` | 저장소 없이 대화를 시작하는 화면이다. 시작 버튼은 입력이 비었거나 요청 중이면 비활성이다. | 글을 쓰고 시작 버튼이나 Cmd 또는 Ctrl+Enter를 누른다. 시작, 대기열, 합류 중 하나면 입력이 비고 새 세션 화면으로 이동한다. 연결이 끊겼거나 실패하면 오류 알림이 뜨고 입력은 남는다. |
| 일상 대화 노트·PRD 저장 | `testid:everyday-promote-trigger`, `testid:promote-to-note`, `testid:promote-to-prd` | 일상 대화 세션 머리글이다. 서버가 승격 기능을 지원할 때만 "Promote"가 나온다. 요청 중에는 비활성이다. | "Promote"를 눌러 메뉴를 연다. "Promote to Note"는 "Saved note: 파일명", "Promote to PRD"는 "Saved PRD: 파일명" 알림을 띄운다. 실패하면 "Promote failed" 알림이 뜬다. |
| 일상 대화 프로젝트 초안 | `testid:promote-to-project-draft` | "Promote" 메뉴 구분선 아래 항목이다. | "Create Project PRD Draft"를 고른다. "Project draft ready: 제목" 알림과 "Copy PRD" 동작이 뜬다. 실패하면 "Promote failed" 알림이 뜬다. |
| 스레드 JSON 복사 | `testid:thread-copy-json` | 스레드 머리글 "..." 메뉴 항목이고 "Secrets redacted" 안내가 붙는다. | "JSON으로 복사"를 고른다. 성공하면 "Copied as JSON" 알림이 뜬다. 클립보드 쓰기에 실패하면 실패 알림이 뜬다. |
| 스레드 JSON 다운로드 | `testid:thread-download-json` | 같은 메뉴 항목이다. | "JSON으로 다운로드"를 고른다. .json 파일 저장을 시작하고 "Downloaded 파일명" 알림이 뜬다. 내보내기 실패 시 "Couldn't export the session" 알림이 뜬다. |
| 대화 이전 턴 | `testid:transcript-earlier` | 대화 맨 위에 더 불러올 이전 턴이 있을 때만 나온다. 더 없으면 "Start of the session" 글자가 있다. | "N earlier turns"나 "Load earlier turns"를 누른다. "Loading earlier turns…"로 바뀌고 비활성이 된다. 위쪽 끝 근처로 스크롤해도 같다. |
| 지금 압축 | `testid:compact-now`, `testid:compaction-status-retry`, `testid:compaction-status-explain-toggle` | 세션 옵션 메뉴나 세부 정보 패널의 문맥 영역에서, 압축을 지원하는 세션만 나온다. 막힌 이유가 있으면 비활성이고 아래에 이유가 보인다. | "지금 압축"을 누른다. "이 대화의 문맥을 압축할까요?" 창이 뜬다. "취소"는 닫기만 한다. "지금 압축"은 창을 닫고 요청하며 버튼이 "압축 요청 중…"이 된다. 실행 중에는 대화에 압축 상태를 한 번만 나타낸다. `showRetry`(`isFailed`·`isInterrupted`)이면 펼치지 않아도 `compaction-status-error`에 이유가 표시되고 `testid:compaction-status-retry`만 보인다. 그 외(`busy`·`done`)일 때만 `testid:compaction-status-explain-toggle`로 설명을 펼친다. #4379 |
| 압축 설정 열기 | `testid:open-compaction-settings` | 대화의 사용량 창과 세부 정보 패널. 이 대화의 압축 기준은 그 아래에 바로 보인다. 바꾸는 칸은 `이 대화만 다르게`를 눌러야 보인다. | 누르면 설정 일반의 `에이전트 세션` 안에 있는 압축 칸으로 간다. |
| 모델 선택기 제공자 연결 | `testid:model-picker-connect-shortcut` | 연결된 제공자가 없으면 선택기 안에 "프로바이더 연결"로 나온다. 제공자 탭 연결 안내에서는 대상이 제공자 설정인 버튼이다. | "프로바이더 연결"을 누른다. 선택기가 닫히고 설정 마법사로 이동한다. 연결 안내 버튼은 설정의 제공자 섹션으로 이동한다. |
| 모델 선택기 옵션 (`model-picker/option-rows.tsx`) | `testid:model-picker-options`, `testid:permissions-menu`, `testid:permissions-cap` | 새 대화나 에이전트 대화의 입력창에서 모델 버튼을 눌러 선택기를 연다. `testid:permissions-cap`은 소유자 상한이 "전체 허용"보다 낮을 때만 보인다. | 데스크톱은 선택기 아래 줄, 640px 미만은 아래 옵션 묶음에서 "실행 권한"을 눌러 `testid:permissions-menu`를 연다. 네 단계 중 하나를 고르면 저장한다. 읽기 전용 대화는 더 높은 단계를 고를 수 없고 이유를 보여 준다. 640px 미만에서는 "생각하는 정도"도 같은 묶음에 있다. 전체 허용이면 모델 버튼에 방패 표시가 붙는다. [#4849 시안 연결](../design/nara/Nara-설정-비교.html?screen=accountBadge&platform=mac&layout=b&acctCase=multi) (시안 전용, 제품 반영 전): 복수 계정 배지·충돌 구분·서버 기본 로그인(`@`)·계정 미확인(`?`)·임시 탐색/적용/취소 규격은 §13.36 참조. |
| 봇 설정 패널 | `testid:toggle-inspector-btn` | 봇 대화 머리의 버튼이다. | "설정"을 누른다. 설정 패널이 열리고 문구가 "설정 닫기"로 바뀐다. |
| 봇 첫 대화 제안 수락 | `testid:first-chat-accept-btn` | 받지 않은 첫 대화 제안 카드가 있을 때만 나온다. 전체 봇 멈춤 중이거나 보기 전용 연결이면 비활성이다. | "멈춤 상태로 예약 추가"를 누른다. 제안 예약을 멈춤 상태로 추가하도록 요청한다. 실패하면 오류 문구가 뜬다. |
| 봇 실시간 화면 | `testid:live-computer-toggle-btn` | 봇 화면 상태가 대기가 아니거나 실시간 프레임이 있을 때만 배너에 나온다. | "실시간 화면"을 누른다. 패널이 펼쳐지고 문구가 "실시간 화면 닫기"로 바뀐다. |
| 봇 페이지 미리보기 닫기 | `testid:close-page-viewer-btn` | 미리보기 머리글의 "미리보기 닫기"와 불러오는 중·오류 안내의 "닫기"다. 만료 안내에는 없고 "다시 열기"만 있다. | 닫기 버튼을 누른다. 미리보기나 안내가 사라진다. |
| 공유 산출물 | `testid:shared-artifact` | 에이전트가 대화로 공유한 알림이다. PNG, JPEG, GIF, WebP는 그림으로, 그 밖은 내려받기 카드로 나온다. | 그림 안의 썸네일을 누르거나 Enter, Space를 누른다. 이미지 뷰어가 열린다. 파일 카드를 누르면 그 파일 내려받기가 시작된다. |
| 이미지 뷰어 | `testid:media-lightbox`, `testid:attachment-retry-button` | 썸네일로 연 전체 화면 대화상자다. 한 장짜리 공유 산출물에는 넘기기 버튼이 없다. | 열리면 닫기 버튼에 포커스가 있다. 빈 배경, Escape, 닫기로 닫으면 썸네일로 포커스가 돌아온다. 여러 장이면 좌우 화살표 키와 버튼으로 넘긴다. |
| 세션 브라우저 캔버스 | `testid:browser-canvas` | 세션 브라우저를 열면 패널에 나온다. 로컬 테스트 페이지만 쓴다. | 첫 화면 전에는 "Waiting for the first frame…"이 보이고 입력을 보내지 않는다. 화면이 온 뒤 누르고 키 입력, 휠, 붙여넣기를 한다. 입력을 페이지로 보내고 오른쪽 클릭 메뉴는 뜨지 않는다. |
| 스킬 선택 설정 | `testid:settings-skills-auto-load` | 웹 설정 일반의 스킬. 저장 전 기본 켜짐. 제품 문구는 “맞는 스킬 자동으로 넣기” | ‘작업자가 스킬 선택’을 바꾼다. 필수와 직접 지정은 유지하고 저장 실패 시 원래 값과 재시도를 표시한다. §13.50에서 설정과 실제 전달을 따로 확인한다. |
| 위쪽 제목 프로젝트 바꾸기 | `testid:project-title-menu` | 프로젝트를 보는 화면의 위쪽 줄. 보관한 프로젝트는 지금 프로젝트일 때만 목록에 나온다 | 제목을 눌러 "프로젝트 바꾸기" 목록을 연다. 다른 프로젝트를 고르면 그 프로젝트로 이동한다. 새 대화 화면에서는 고른 프로젝트의 새 대화 화면으로 이동한다. 지금 프로젝트에는 체크 표시가 있다. |
| 설정 업데이트 방식 | `testid:update-mode` | 설정의 업데이트 화면에서만 값을 편집한다. | 끄기·알림 받기·버전 확인을 각각 고른 뒤 다른 설정 화면으로 이동해 현재 값을 확인한다. 업데이트 화면으로 돌아와도 값이 그대로다. · [최신 시안 #4388](../design/nara/Nara-설정-비교.html?screen=updates&platform=mac&layout=b)에서는 알림 수신과 자동 설치는 별개다. 앱은 Mac에서 사용자 확인 후 설치하고, 웹은 새로고침 전 초안을 보호한다. 휴대폰은 해당 스토어로 이동한다. `#4727`의 승인 시안에 따라 일반·서버·작업 흐름 등 다른 위치는 현재 값과 업데이트 화면 이동 링크만 두고, 3값(`끄기`·`알림 받기`·`버전 확인`) 편집은 업데이트 화면 한 곳으로 모은다. |
| 응답 스타일 직접 입력 | `testid:response-style-custom-textarea`, `testid:response-style-save-button` | 프리셋 "직접 입력"을 골라야 나온다. 저장된 글이 있으면 고르는 즉시 프리셋 변경을 요청하고, 없으면 편집기만 열린다. 저장 버튼은 글이 비었거나, 한도를 넘었거나, 저장 중이거나, 저장된 글과 같으면 비활성이다. | 글을 쓴다. 글자 수 표시가 바뀌고 한도를 넘으면 빨간 초과 문구가 된다. "말투 적용"을 누른다. 프리셋과 글 저장을 요청하고 처리 중에는 "저장 중..."이 된다. |
| 단축키 OS 미리보기 | `testid:shortcuts-os-mac`, `testid:shortcuts-os-other` | 설정 단축키 화면이다. 이 전환은 표시만 바꾸고 실제 단축키는 바꾸지 않는다. | Mac이나 다른 OS 버튼을 누른다. 눌린 버튼이 강조되고 표의 키 표시가 그 OS 형식으로 바뀐다. 감지된 OS와 다르면 미리보기 안내가 나온다. |
| 사용량 일별 차트 | `testid:chart-bar-segment` | 사용량 리포트 일별 차트에서 값이 0보다 큰 날짜와 항목만 나온다. | 조각에 마우스를 올리거나 포커스한다. 차트 아래에 날짜와 하루 합계가 보인다. 누르면 그 날짜와 항목 뒤의 세션 표 카드가 열린다. |
| 공통 페이지 머리글 뒤로 | `testid:page-header-back` | 화면이 뒤로 동작을 넘길 때만 나온다. 지금은 넘기는 화면이 없다. | 페이지 머리글에 뒤로 버튼이 없는지만 확인한다. 시안은 기본 탭에 뒤로 버튼을 두지 않는다. 메뉴에서 연 상세 화면은 기본 탭을 덮고 닫으면 원래 탭으로 돌아온다. |

### 13.7 봇 대시보드 · 메모리 · 워크플로우 조건 분기와 코딩 위임

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-preview-form`, `testid:bot-dashboard-goal-input`, `testid:bot-dashboard-milestone-input`, `testid:bot-dashboard-milestone-hint`, `testid:bot-dashboard-preview-btn` | 시험용 봇을 고른다. 보기 전용·변경 잠금·시작 확인 중이면 폼이 숨는다. | 목표와 마일스톤을 모두 넣어야 미리보기 버튼이 켜진다. 목표만 넣으면 `bot-dashboard-milestone-hint` 안내가 뜨고 제출이 막힌다. 두 값을 넣고 제출하면 미리보기를 요청하고 대시보드를 다시 불러온다. |
| 봇 인스펙터 워크플로우 편집기 | `testid:workflow-skills-section`, `testid:workflow-unpinned-skills-note`, `testid:workflow-unpinned-skill-*` | 고정 스킬이 있거나 기존 정의의 `skillIds`에 미고정 값이 남아 있을 때 보인다. | 고정 목록에 없는 저장값도 선택된 버튼과 미고정 안내(`workflow-unpinned-skills-note`)로 보인다. 버튼을 누르면 선택이 풀린다. |
| 확인 화면 도구 승인 인수 | `testid:approval-tool-args`, `testid:approval-args-summary`, `testid:approval-args-empty`, `testid:approval-args-unavailable`, `testid:approval-open-detail-btn`, `testid:approval-open-conversation-link`, `testid:approval-confirm-tool-name`, `testid:approval-cwd` | 확인 화면 목록·대화·상세 검토의 도구 승인 카드와 확인 창이다. | 인수·실행 위치·확인 창 도구 이름이 보인다. `{}`는 `approval-args-empty`로 승인 가능하고, 인수를 못 읽으면 `approval-args-unavailable`로 승인이 막히고 거절·상세 검토·대화 이동이 가능하다. |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-confirm-btn` | 미리보기 상자가 보이고 보기 전용이 아니어야 한다. | 확정을 누르면 미리보기 해시로 확정을 요청한다. 실패하면 상태 줄에 오류 문구가 뜬다. 처리 중에는 버튼이 꺼진다. |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-metric-form`, `testid:bot-dashboard-metric-id-input`, `testid:bot-dashboard-metric-value-input`, `testid:bot-dashboard-metric-label-input`, `testid:bot-dashboard-metric-unit-input`, `testid:bot-dashboard-metric-submit-btn` | 보기 전용이 아니어야 폼이 보인다. | 지표 ID를 넣어야 추가 버튼이 켜진다. 값이 비면 null로, 숫자가 아니면 상태 줄 오류가 뜬다. 성공하면 칸이 비워진다. |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-decision-form`, `testid:bot-dashboard-decision-title-input`, `testid:bot-dashboard-decision-reason-input`, `testid:bot-dashboard-decision-submit-btn` | 보기 전용이 아니어야 폼이 보인다. | 제목을 넣어야 추가 버튼이 켜진다. 이유는 선택이다. 결정은 open 상태로 보내진다. 성공하면 두 칸이 비워진다. |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-diagnostics-btn` | 삭제·철회 상태가 아니어야 한다. 보기 전용이어도 보인다. | 진단을 누르면 요청 중에 버튼이 꺼진다. 성공하면 state, 버전, freshness, redacted 값이 한 줄로 표시된다. |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-delete-btn`, `testid:bot-dashboard-restore-btn` | 삭제는 상태가 empty가 아니고 보기 전용이 아닐 때만 보인다. 복원은 삭제 상태에서만 보인다. | 시험용 봇에서 삭제를 누르면 대시보드를 다시 불러온다. 상태가 deleted면 삭제 안내와 복원 버튼이 보인다. 복원도 성공하면 다시 불러온다. |
| 봇 인스펙터 대시보드 | `testid:bot-dashboard-revoke-btn`, `testid:bot-dashboard-revoke-confirm-btn`, `testid:bot-dashboard-revoke-cancel-btn` | 철회 버튼은 일반 화면과 삭제 상태 화면에 있다. 보기 전용이면 숨는다. 시험용 봇에서만 한다. | 철회를 누르면 확인 상자가 열린다. 취소는 상자만 닫는다. 확인이 성공하면 철회 안내만 남고 조작 버튼이 사라진다. |
| 봇 인스펙터 메모리 | `testid:bot-memory-search-input`, `testid:bot-memory-include-inactive` | 메모리 접힘 영역을 연다. 보기 전용이어도 두 컨트롤이 보인다. | 검색어는 제목·본문으로 화면에서 거른다. 목록 응답이 없어 대체 목록이 보이면 거르지 않는다. 체크하면 비활성 메모까지 다시 불러온다. |
| 봇 인스펙터 메모리 | `testid:bot-memory-create-form`, `testid:bot-memory-title-input`, `testid:bot-memory-body-input`, `testid:bot-memory-pinned-input`, `testid:bot-memory-add-btn` | 보기 전용·변경 잠금·시작 확인 중이면 폼이 숨는다. | 제목과 본문을 모두 넣어야 추가 버튼이 켜진다. 고정은 선택이다. 성공하면 칸이 비워진다. 실패하면 안내 줄에 오류가 뜬다. |
| 봇 인스펙터 메모리 | `testid:bot-memory-edit-title-input`, `testid:bot-memory-edit-body-input`, `testid:bot-memory-save-btn` | 대기·격리 상태가 아닌 메모에서 편집을 누른다. 보기 전용이면 편집 버튼이 없다. | 기존 값이 칸에 채워진다. 제목이 비면 저장이 꺼진다. 저장에 성공하면 편집 폼이 닫힌다. |
| 봇 인스펙터 메모리 | `testid:bot-memory-conflict-confirm-btn` | 저장 응답이 충돌이어야 충돌 상자가 뜬다. 그동안 저장 버튼은 꺼진다. | 최신 버전 사용을 누르면 기준 버전이 최신으로 바뀌고 상자가 닫힌다. 입력한 값은 그대로 남는다. 저장을 다시 누른다. |
| 봇 인스펙터 메모리 | `testid:bot-memory-pack-btn`, `testid:bot-memory-expire-btn` | 묶음 보기는 늘 보인다. 만료 정리는 보기 전용이면 숨는다. 시험용 봇에서만 한다. | 묶음 보기를 누르면 gen, notes, tokens 줄과 본문 미리보기가 뜬다. 만료 정리를 누르면 만료 건수가 안내 줄에 뜬다. |
| 봇 인스펙터 워크플로우 편집기 | `testid:workflow-predicate-state-key`, `testid:workflow-predicate-op` | 새 워크플로우나 편집으로 편집기를 연다. check 또는 decide_rule 단계에만 보인다. | 상태 키를 적고 연산자를 고른다. exists·non_empty를 고르면 값 칸이 사라진다. 검사는 저장 버튼을 눌러야 한다. |
| 봇 인스펙터 워크플로우 편집기 | `testid:workflow-predicate-type`, `testid:workflow-predicate-boolean`, `testid:workflow-predicate-value` | 연산자가 exists·non_empty가 아니어야 한다. gt·gte·lt·lte면 형식이 number로 고정되어 꺼진다. | equals·not_equals면 형식을 고른다. boolean이면 true·false 선택이, null이면 안내만, 나머지는 입력칸이 뜬다. 값 오류는 저장할 때 단계 아래에 뜬다. |
| 봇 인스펙터 워크플로우 편집기 | `testid:workflow-then-next`, `testid:workflow-else-next` | decide_rule 단계에서만 보인다. | 참·거짓 다음 단계를 고른다. 뒤쪽 단계와 워크플로우 종료만 고를 수 있다. 대상이 사라지면 선택 안내로 돌아가고 저장할 때 분기 오류가 뜬다. |
| 봇 인스펙터 워크플로우 편집기 | `testid:workflow-delegate-repo-select`, `testid:workflow-delegate-repo-input`, `testid:workflow-delegate-task-input` | delegate_af 단계가 있어야 한다. 위임 기능이 꺼져 있으면 새로 추가할 수 없고, 기존 정의 편집으로만 보인다. 켜져 있으면 새 단계로도 추가할 수 있다. | 프로젝트가 있으면 저장소 선택, 없으면 repoId 입력칸이 뜬다. 작업 내용을 적는다. 기능이 꺼져 있으면 실행 불가 안내가 함께 뜬다. 저장은 위임을 실행하지 않는다. |

### 13.8 진단 새로고침, 모바일 기기 검사, 로컬 QA 브라우저, 개인 작업과 제안

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 설정 모델·계정 | `testid:probe-all-provider-accounts-btn` | 연결 계정 탭을 연다. 격리 환경의 테스트 계정만 둔다. | 버튼을 누른다. 진행 중 문구로 바뀌고 비활성화된다. 끝나면 성공·실패 개수 요약이나 오류 문구가 뜬다. |
| 설정 모델·계정 진단 | `testid:diagnostics-active-env-provider`, `testid:diagnostics-active-env-refresh` | 진단 영역이 보인다. | 제공자를 바꾸거나 새로고침을 누른다. 조회 중 버튼이 비활성화되고, 가려진 요약이나 오류 문구가 뜬다. |
| 설정 모델·계정 진단 | `testid:diagnostics-contracts-refresh` | 계약 영역이 보인다. | 새로고침을 누른다. 조회 중 비활성화되고, 계약 카드 목록이나 오류 문구가 다시 뜬다. |
| 설정 업데이트 | `testid:diagnostics-runners-refresh` | 실행기 진단 영역이 보인다. | 새로고침을 누른다. 조회 중 비활성화되고, 실행기 목록, 빈 상태, 오류 문구 중 하나가 뜬다. |
| 설정 업데이트 | `testid:diagnostics-ws-probe-btn` | SSH 연결 쿠키 인증이면 비활성이라 누를 수 없다. | 버튼을 누른다. 실행 중 문구로 바뀐다. 끝나면 지연 시간과 만료 초가 담긴 통과 문구나 오류 문구가 뜬다. |
| 작업 QA 탭 모바일 검사 | `testid:mobile-inspector-refresh-devices`, `testid:mobile-inspector-device-select` | qa.mobile_tooling이 가능해야 보인다. 선택 상자는 기기가 있을 때만 보인다. | 새로고침은 조회 중 비활성화된다. 기기를 바꾸면 입력과 결과가 비워진다. iOS는 미지원, 멈춘 Android는 중지 안내가 뜨고 동작 버튼이 잠긴다. |
| 작업 QA 탭 모바일 검사 | `testid:mobile-inspector-hierarchy-btn`, `testid:mobile-inspector-framestats-package`, `testid:mobile-inspector-framestats-btn` | 실행 중인 Android 테스트 기기를 고른다. 읽기 전용 세션에서도 누를 수 있다. | 계층을 누르면 노드 수와 노드 목록이 뜬다. 패키지 형식이 틀리면 오류 문구만 뜨고, 맞으면 프레임 통계나 기록 없음 문구가 뜬다. |
| 작업 QA 탭 모바일 검사 | `testid:mobile-inspector-baseline-btn`, `testid:mobile-inspector-compare-btn` | 실행 중인 Android 기기와 변경 가능 세션이 필요하다. 아니면 비활성이고 읽기 전용 안내가 뜬다. | 기준을 누르면 크기와 노드 수 문구가 뜬다. 비교를 누르면 차이 비율과 요소 증감이 뜬다. 기준이 없으면 오류 문구가 뜬다. |
| 작업 QA 탭 모바일 검사 | `testid:mobile-inspector-action-kind`, `testid:mobile-inspector-selector-resource-id`, `testid:mobile-inspector-selector-text`, `testid:mobile-inspector-clear-selector`, `testid:mobile-inspector-action-submit` | 위와 같다. 선택자 칸은 종류가 launch_app이 아닐 때 보인다. | 종류는 tap이 기본이다. 선택자를 넣고 실행하면 결과 줄이 뜬다. 지우기는 선택자 칸을 비운다. 요소를 못 찾으면 오류 문구가 뜬다. |
| 작업 QA 탭 모바일 검사 | `testid:mobile-inspector-input-text`, `testid:mobile-inspector-wait-timeout`, `testid:mobile-inspector-wait-poll`, `testid:mobile-inspector-scroll-direction`, `testid:mobile-inspector-scroll-swipes` | input, wait, scroll 종류를 고를 때만 해당 칸이 나타난다. | wait는 5000과 400, scroll은 down과 5가 기본이다. 값을 넣고 실행한다. 검증에 실패하면 오류 문구, 통과하면 결과 줄이 뜬다. |
| 작업 QA 탭 모바일 검사 | `testid:mobile-inspector-launch-package`, `testid:mobile-inspector-launch-activity` | launch_app 종류를 고른다. 테스트 앱만 쓴다. | 패키지를 넣고 실행을 누른다. 액티비티는 선택 입력이다. 결과 줄에 패키지 이름이 뜨거나 오류 문구가 뜬다. |
| 작업 QA 탭 로컬 세션 | `testid:qa-local-browser-create-form`, `testid:qa-local-browser-url-input`, `testid:qa-local-browser-preset-select`, `testid:qa-local-browser-create-btn` | 폼은 변경 가능 세션에서만 보이는 묶음 영역이다. qa.headless_browser와 브라우저 가용이 모두 참이어야 활성화된다. | 로컬 테스트 URL과 프리셋을 고르고 만들기를 누른다. 성공하면 URL 칸이 비고 세션 목록을 다시 조회한다. 실패하면 상태 문구가 뜬다. |
| 채널 연결 탭 개인 작업 | `testid:personal-actions-refresh-btn` | 서버가 연결 관리를 허용하고 personal_assist.action이 가능해야 한다. 아니면 사용 불가 안내만 보인다. | 새로고침을 누른다. 조회 중 비활성화되고, 작업 목록, 빈 상태, 오류 문구 중 하나가 뜬다. |
| 채널 연결 탭 개인 작업 | `testid:personal-action-execute-btn` | 승인된 pending_approval 작업일 때만 보인다. 격리 환경의 가짜 연결에서만 누른다. | 누르면 최신 승인 정보를 다시 확인한다. 어긋나면 승인 변경 문구가 뜨고, 맞으면 상태와 결과 코드 문구가 뜬다. |
| 채널 연결 탭 개인 작업 | `testid:personal-action-reconcile-form`, `testid:personal-action-provider-result-input`, `testid:personal-action-reconcile-btn` | outcome_uncertain 작업일 때만 폼이 보인다. 처리 중에는 칸과 버튼이 비활성이다. | 결과 ID는 선택 입력이다. 대조를 누르면 상태와 결과 코드 문구가 뜬다. 성공하면 입력 칸이 비워진다. |
| 채널 연결 탭 개인 작업 | `testid:personal-action-audit-btn` | 작업 상세가 보인다. 처리 중에는 비활성이다. | 감사 기록을 누른다. 기록 목록이나 빈 기록 문구가 뜨고, 실패하면 상태 문구가 뜬다. |
| Android 기기 조회 · 외부 작업 확인 | `android-tag:personal_assistant_screen`, `/api/personal-connections/actions` | 소유자 권한 연결이고 personal_assist.action이 가능하며 전체 정지가 꺼져 있어야 한다. 보기만 권한이거나 기능이 꺼져 있으면 작업 목록이 뜨지 않는다. 전체 정지 중이면 버튼이 비활성이다. | 승인된 작업에서 "외부 작업 실행"을 누른다. 최신 승인 정보를 다시 확인한 뒤 한 번만 실행한다. 결과가 불확실하면 실행 버튼 대신 "실행 결과 확인"이 뜬다. 실패하면 이유와 최신 상태가 뜬다. 결과 안내는 그 작업 카드 안에도 뜬다. 실패·철회·거절·만료에는 "처리 완료"가 뜨지 않는다. 다른 기기에서 전체 정지를 켜면 새로 고치지 않아도 버튼이 꺼진다. |
| 설정 일반 응답 스타일 | `testid:personal-suggestions-opt-in` | personal_assist.reply_style이 가능하고 소유자 확인이 끝나야 한다. 수신 거부 상태일 때만 보인다. | 다시 받기를 누른다. 처리 중 비활성화된다. 성공하면 서버 설정으로 상태 문구가 바뀌고, 실패하면 실패 알림이 뜬다. |
| 설정 일반 응답 스타일 | `testid:personal-suggestion-dismiss`, `testid:personal-suggestion-opt-out` | 초안을 만든 뒤 서버가 보여주기로 한 제안 카드가 있을 때만 보인다. | 닫기나 그만 받기를 누른다. 처리 중 비활성화된다. 성공하면 카드가 사라지고, 기한이 지났으면 만료 알림이 뜬다. |

### 13.9 CLI 동기화, 분류 신고, 결정 지표, 스튜디오 운영, 작업 트리 제거

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 에이전트 메모리 탭 | `testid:cli-guides`, `testid:cli-guides-idle`, `testid:agent-config-sync-cli-btn`, `testid:cli-guides-dialog`, `testid:agent-config-sync-cli-confirm-btn` | 데스크톱 폭에서만 보인다. 휴대폰 폭에서는 없다. 도구마다 "같음", "다름", "파일 없음", "확인 못 함"이 뜬다. 모두 확인했고 바뀔 도구가 없으면 버튼 대신 이유가 뜬다. 확인 못 한 도구가 있으면 버튼이 그대로 있다. 상태를 읽지 못하면 버튼이 그대로 있고, 누르면 설치한 모든 도구를 바꾼다고 알린다. | "지침 맞추기"를 누르면 확인 창에 도구별로 바뀔 내용이 나온다. "취소"는 아무것도 쓰지 않는다. "바꾸기"를 누르면 진행 중 비활성이 되고, 끝나면 "같음"과 원래 파일 이름이나 오류 문구를 본다. |
| 자동화 상세 분류 신고 | `testid:automation-triage-report-trigger`, `testid:triage-issue-number-input`, `testid:triage-issue-title-input`, `testid:triage-decision-select`, `testid:triage-duplicate-of-input`, `testid:triage-summary-input` | 프로젝트 자동화 상세 화면을 연다. 중복 대상 칸은 결정이 중복일 때만 보인다. | 신고 버튼으로 대화상자를 연다. 이슈 번호, 제목, 요약을 입력한다. 결정을 중복으로 바꾸면 중복 대상 번호 칸이 나타난다. |
| 자동화 상세 분류 신고 | `testid:triage-allow-start-checkbox`, `testid:triage-report-submit` | 시작 허용 체크는 결정이 준비됨일 때만 보인다. 격리 환경에서만 제출한다. | 양의 정수 번호와 요약이 있어야 제출이 켜진다. 중복이면 대상 번호도 필요하다. 제출하면 대화상자가 닫히고 알림이, 실패하면 오류 문구가 나온다. |
| 결정 카드 머리 | `testid:decision-metrics-trigger` | 지표 열기 처리기가 있을 때만 보인다. 서버가 지표 비활성으로 응답하면 이후 사라진다. | 버튼을 누르면 결정 지표 대화상자가 열린다. |
| 스튜디오 화면 | `testid:studios-refresh-btn`, `testid:studio-open-backup-btn`, `testid:studio-open-command-btn`, `testid:studio-import-recipe-btn` | 레시피 가져오기는 레시피 탭에만 있다. 봇 명령 기능이 없으면 명령 버튼이 비활성이다. | 새로고침은 불러오는 동안 비활성이 된다. 나머지 버튼은 백업, 봇 명령, 레시피 가져오기 대화상자를 각각 연다. |
| 스튜디오 백업 목록 | `testid:studio-backup-manifest-refresh`, `testid:studio-backup-download-inventory` | 백업 대화상자를 열면 목록을 불러온다. 내려받기는 목록을 받은 뒤에만 보인다. | 새로고침은 불러오는 중 비활성이다. 내려받기를 누르면 목록 JSON 파일을 받는다. 403이면 권한 오류 문구가 나온다. |
| 스튜디오 백업 검증 | `testid:studio-backup-file-input`, `testid:studio-backup-verify-submit` | 백업 검증 기능이 있어야 보인다. 없으면 사용 불가 안내만 나온다. | JSON 파일을 고르면 이름과 크기가 나오고, 크기 초과나 형식 오류는 문구로 나온다. 올바른 파일이면 검증이 켜지고 유효 또는 오류 목록을 본다. |
| 스튜디오 봇 명령 | `testid:studio-command-input`, `testid:studio-command-sha-input`, `testid:studio-command-note-input`, `testid:studio-command-submit` | 봇 명령 기능이 있어야 입력란이 보인다. 해시와 메모 칸은 approve 명령일 때만 보인다. | 명령을 입력하면 실행이 켜진다. recipes, status, vault는 바로 결과를 보여 준다. create, run, approve는 확인 패널을 먼저 연다. |
| 스튜디오 봇 명령 확인 | `testid:studio-command-confirm-cancel`, `testid:studio-command-confirm-submit` | create, run, approve 확인 패널이 열린 상태다. 격리 환경에서만 확인한다. | 취소는 패널을 닫는다. 확인은 실행 중 비활성이 되고, 끝나면 결과나 오류를 보여 준다. 해시 불일치 뒤에는 확인이 비활성이다. |
| 스튜디오 레시피 가져오기 | `testid:studio-recipe-file-input`, `testid:studio-recipe-json-input`, `testid:studio-recipe-overwrite-checkbox`, `testid:studio-recipe-import-submit` | 덮어쓰기 체크는 같은 레시피 ID가 있을 때만 보인다. 읽기 전용이면 입력과 가져오기가 비활성이다. | 파일을 고르거나 JSON을 붙이면 미리보기나 파싱 오류가 나온다. 충돌 시 덮어쓰기를 체크해야 가져오기가 켜지고, 누르면 성공 또는 오류 문구가 나온다. |
| 작업 트리 제거 대화상자 | `testid:worktree-removal-confirm-checkbox`, `testid:worktree-removal-submit-btn`, `testid:worktree-removal-cancel-btn` | 세션의 작업 트리 제거 검토로 연다. 연결이 끊기면 대화상자가 없다. 격리 환경에서만 제거한다. | 대상 정보가 뜬 뒤 확인을 체크해야 제거가 켜진다. 취소는 대화상자를 닫는다. 제거 중에는 체크, 취소, 제거가 모두 비활성이다. |
| 작업 트리 제거 대화상자 | `testid:worktree-removal-review-again-btn` | 대상 조회 실패나 제거 실패 뒤에만 보인다. | 누르면 오류와 체크를 지우고 대상을 다시 불러온다. 다시 체크해야 제거가 켜진다. |

### 13.10 내장 브라우저 패널, Nara 우측 옆 칸·작은 화면(PiP), Nara 공통 부품

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 세션 우측 브라우저 탭 (`browser-panel.tsx`) | `testid:browser-panel` | 세션 우측 패널에서 브라우저 탭이 열려 있고 기능 사용 불가·보기 전용·연결 실패 상태가 아니며 `browser.open`이 참일 때 표시된다. | 툴바, 탭 목록, 뷰포트(`browser-viewport`), 캔버스(`browser-canvas`)를 감싸는 컨테이너가 보인다. |
| 세션 우측 옆 칸 머리줄 (`dock-panel.tsx`, `right-panel.tsx`) | `testid:nara-dock-width-toggle` | 넓은 데스크톱 화면의 인라인 우측 패널(`RightPanel`이 `onToggleWide`를 넘길 때) 머리줄에 보인다. | 누르면 옆 칸 너비를 넓게/좁게 전환하고 접근성 라벨도 `"옆 칸 넓게 보기"`와 `"옆 칸 좁게 보기"` 사이에서 바뀐다. |
| 세션 우측 브라우저 탭 머리줄 (`right-panel.tsx`) | `testid:nara-pin-pip` | 인라인 우측 패널(`canPinPip`)에서 브라우저 탭이 열려 있고 `browser-panel`이 실제로 마운트됐을 때 보인다. | `"작은 화면으로 보기"` 버튼을 누르면 현재 브라우저 화면(캡처 가능 시 캔버스 PNG 미리보기 포함)을 `NaraPip`에 고정하고 우측 패널을 닫는다. |
| 세션 우측 쌓기 영역 작은 화면 (`right-stack.tsx`, `app-shell.tsx`) | `testid:nara-pip-toggle`, `testid:nara-pip-body`, `testid:nara-pip-close` | 세션에 고정된 `NaraPip`이 있고 인라인 우측 패널이 닫혀 있으며 창 폭이 1181px 이상일 때(`!inlineDockOpen && !viewport.phone`, `app/apps/web/src/index.css:4554-4557`, 1180px 이하 `display: none`) 보인다. `nara-pip-body`는 펼친 상태에서만 렌더링되며(`app/apps/web/src/components/nara/right-stack.tsx:305`), 컨테이너 높이 480px 이하에서는 숨겨진다(`app/apps/web/src/index.css:4520-4524`). | `nara-pip-toggle`은 작은 화면 본문을 접거나 펼친다. `nara-pip-body`를 누르면 고정을 해제하고 우측 브라우저 탭으로 크게 연다. `nara-pip-close`는 고정을 해제해 작은 화면을 닫는다. |
| 세션 하단 작은 화면 띠 (`right-stack.tsx`, `app-shell.tsx`) | `testid:nara-pip-strip` | 세션에 고정된 `NaraPip`이 있고 인라인 우측 패널이 닫혀 있으며 창 폭이 1180px 이하일 때(휴대폰 포함, `!inlineDockOpen`, `app/apps/web/src/index.css:4546-4552, 4559-4566`, 1181px 이상 `display: none`) `SessionPipStrip`으로 표시된다. | `"열기"`가 있는 띠 버튼을 누르면 고정을 해제하고 우측 브라우저 탭을 연다. |
| Nara 질문 카드 (공용 `"먼저 확인하기"`, `nara-ask.tsx`, `nara-question-dock.tsx`, `question-card.tsx`, `thread-view.tsx`) | `testid:nara-ask-check-first` | 실제 질문 경로(`QuestionCard`, `ThreadView`의 `NaraQuestionDock`)에서 응답 전송(`client.respond`)이나 A2UI Express 답변 전송(`client.sendMessage`)이 `network`·`timeout`·`408`·`5xx` 등 결과 불확실 오류로 끝났을 때, 그리고 단독 `NaraAsk`에서 `unknownOutcome`이 참일 때 기본 `"보내기"`·`"닫기"`·`"멈추기"`(단독 카드는 확인·취소) 대신 보인다. 중복 버튼 없이 `AskCheckFirstButton`을 공유하며 `NaraAsk` 본문은 단독 부품으로 유지한다. | `"먼저 확인하기"`를 누르면 변경 요청을 재전송하지 않고 `recheckRespondQuestionOutcome`/`recheckExpressQuestionOutcome`로 `["session", sessionId]`·`snapshot`만 다시 읽는다. 확인 중(`data-state="loading"`, `"확인 중…"`) 비활성이고, 반영됨이면 요약·닫힘으로 전환하고, 미반영이면 입력값을 유지한 채 기본 버튼을 복원하고, 조회 실패(`data-state="failed"`, `role="alert"`)면 불확실 상태와 재확인 버튼을 유지한다. 일반 입력창에서 보낸 추가 질문은 카드 답변의 전송 증거로 쓰지 않는다. 구현 상태(`#4397` 대조): 웹은 `#4316`으로 불확실 잠금과 선조회를 구현했으나 Mac GPUI·iOS·Android는 미구현이다. 최신 시안(`Nara-설정-비교.html`)은 단독 `action783`(`data-part="ask"`)에만 ‘먼저 확인하기’가 있고 도킹 `VC` 질문 카드용 동등 화면은 아직 없다. |
| Nara 설정 양식 (컴포넌트 단독, `nara-form.tsx`) | `testid:nara-form-save` | 컴포넌트 단독 렌더링에서만 확인 가능. 제품 화면 호출처는 아직 없다. `onSave`가 주어졌을 때 보이고 `offline` 또는 `saving`이면 비활성이다. | 저장 버튼을 누르면 양식 제출을 가로채고 `onSave` 콜백을 호출한다. `saving` 중에는 `"저장 중..."`으로 바뀐다. |
| Nara 머리줄 (컴포넌트 단독, `nara-head.tsx`) | `testid:nara-head-overflow` | 컴포넌트 단독 렌더링에서만 확인 가능. 제품 화면 호출처는 아직 없다. `loading`이 아니고 `actions`가 4개 이상일 때(`MAX_INLINE_ACTIONS = 3` 초과) 보인다. | `"더 보기"` 버튼을 누르면 초과 동작이 담긴 드롭다운 메뉴가 열린다. |
| Nara 입력창 (컴포넌트 단독, `nara-input.tsx`) | `testid:nara-input-insert-suggestion`, `testid:nara-input-send` | 컴포넌트 단독 렌더링에서만 확인 가능. 제품 화면 호출처는 아직 없다. 제안 넣기 버튼은 `suggestion`이 있고 입력이 비어 있으며 `!busy && !offline && !blocked`일 때 보인다. 보내기 버튼은 멈추기 버튼 조건(`busy && value.trim().length === 0 && onStop`)이 아닐 때 보이고 `offline || blocked || value.trim().length === 0`이면 비활성이다. | `"넣기"`는 제안 문구를 입력창에 넣고 포커스를 맞춘다. `"보내기"`는 `onSend` 콜백을 호출한다. |
| Nara 메시지 (컴포넌트 단독, `nara-msg.tsx`) | `testid:nara-msg-correction` | 컴포넌트 단독 렌더링에서만 확인 가능. 제품 화면 호출처는 아직 없다. `sender !== "user"`, `state !== "loading"`이고 `correctionLabel`과 `onOpenCorrection`이 모두 있을 때 보인다. | 정정 버튼을 누르면 `onOpenCorrection` 콜백이 호출된다. |
| Nara 보기 영역 (컴포넌트 단독, `nara-view.tsx`) | `testid:nara-view-quote` | 컴포넌트 단독 렌더링에서만 확인 가능. 제품 화면 호출처는 아직 없다. `onQuote`가 있고 `state === "ready"`일 때 보인다. | `"인용"`(`aria-label="골라서 말하기"`) 버튼을 누르면 `onQuote` 콜백이 호출된다. |

### 13.11 호스트 자원 부족 알림과 실행 중인 로컬 서버 (`#45`)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 상단 호스트 자원 알림 띠 (`host-resources.tsx`, `app-shell.tsx`) | `testid:host-resource-bar-view` | 연결이 유지되고 `hostResources`에 CPU·메모리·디스크 압박이 있으며 우측 개요 카드가 보이지 않을 때(오른쪽 옆 칸 열림, 창 폭 1180px 이하, 또는 모바일 폭 768px 미만) 상단 한 줄 알림(`host-resource-alert`) 안에 보인다. | `"보기"` 버튼을 누르면 1181px 이상에서 인라인 옆 칸이 열려 있으면 옆 칸을 닫아 우측 스택 개요를 보여 주고, 1180px 이하·모바일에서는 `host-resources-sheet`를 연다. |
| 모바일 프로젝트 서버 시트 버튼 (`host-resources.tsx`, `app-shell.tsx`) | `testid:host-resources-sheet-trigger` | 모바일 폭(768px 미만)이고 연결이 유지되며 과부하 알림은 없지만 `source === "project"` 서버가 1개 이상 로드됐을 때 보인다. | 누르면 `host-resources-sheet`가 열리고 허용된 프로젝트 서버 목록만 표시한다(복사 버튼 없음). |
| 호스트 위치 줄 (`host-location-row.tsx`, `right-panel.tsx`, `new-session.tsx`, `host-resources.tsx`) | `testid:host-location-row` | 오른쪽 스택 개요, 새 대화 화면 우측 패널, 모바일 호스트 자원 시트(`host-resources-sheet`) 맨 위에 표시된다. 자원 알림이나 실행 중인 서버가 없어도 보인다. | 버튼으로 동작하며 누르면 호스트·연결 화면(`/channels`)으로 이동한다. 이 컴퓨터의 서버이면 `"로컬 · 이 Mac"`(Mac이 아니면 `"로컬 · 이 컴퓨터"`), 다른 컴퓨터의 서버이면 `"원격 · 호스트 이름"`을 표시한다. 새 대화 우측 열(`hideKind`)에서는 종류 접두어 없이 `"이 Mac"`/`"이 컴퓨터"`/호스트 이름만 표시한다. |
| 새 대화 머리줄 우측 버튼 (`new-session.tsx`) | `testid:new-chat-panel-btn`, `testid:new-chat-thread-toggle` | 프로젝트 없는 새 대화(`/new`)에서 대화가 시작되기 전에 머리줄 오른쪽에 보인다. | `testid:new-chat-panel-btn`은 대화 시작 전까지 비활성(`aria-disabled="true"`)이며 툴팁으로 이유를 표시한다. `testid:new-chat-thread-toggle`은 `aria-pressed` 상태를 표시하며 1180px 이상에서 우측 `스레드` 열을, 좁은 폭에서는 겹쳐 여는 패널을 토글한다. |
| 실행 중인 서버 머리줄 (`host-resources.tsx`, `right-panel.tsx`) | `testid:host-servers-toggle` | 우측 스택 개요나 `host-resources-sheet` 안에서 표시할 서버가 1개 이상일 때 보인다(0개일 때는 `"없음"`만 표시하고 비활성). | 누르면 서버 목록을 펼치거나 접는다. 현재 프로젝트 서버가 있으면 기본 펼침 상태다. |
| 실행 중인 서버 줄 (`host-resources.tsx`) | `testid:host-server-row`, `testid:host-server-copy`, `testid:host-servers-more` | `host-servers-toggle`이 펼쳐져 있을 때 보인다. `host-server-copy`는 데스크톱 폭(768px 이상)에서만 보이고, `host-servers-more`는 4개 이상일 때만 보인다. | `host-server-row`는 현재 대화 프로젝트만 앱 안 패널, 타 프로젝트는 PC 새 창·모바일 비클릭으로 동작한다. `host-server-copy`는 `server.url`을 클립보드에 복사한다. `host-servers-more`는 앞의 3개 이후 목록을 펼치거나 접는다. |
| 호스트 압박 알림 숨기기 (`host-resources.tsx`) | `testid:host-alert-more`, `testid:host-alert-mute-clear`, `testid:host-alert-mute-hour` | 호스트 자원 압박 알림이 표시 중이고 `HostAlertMuteActions`가 노출된다. | `testid:host-alert-more`로 숨김 선택지를 펼친 뒤 `testid:host-alert-mute-clear`(해제될 때까지) 또는 `testid:host-alert-mute-hour`(1시간)를 눌러 현재 기기에서 알림을 숨긴다. |
| iOS 입력창 상단 호스트 상태 카드 (`HostResourcesViews.swift`, `#3733`) | 정적 리터럴 없음(동적 식별자 설명 참고) | 오프라인이 아니고 압박 알림 항목(`deckEntries()`)이 있거나 현재 프로젝트에 보여 줄 서버 항목이 있다. | 압박 알림이 있으면 host-resource-pressure-card, 없으면 host-server-deck-card(삼항식 `accessibilityIdentifier`)를 표시하며 누르면 `ios-id:host-resources-sheet`를 연다. |
| iOS 호스트 상태 시트·서버 섹션 (`HostResourcesViews.swift`, `#3733`) | `ios-id:session-header-host`, `ios-id:host-resources-sheet`, `ios-id:host-identity-row`, `ios-id:host-resource-detail-note`, `ios-id:host-servers-section`, `ios-id:host-servers-empty`, `ios-id:host-servers-toggle`, `ios-id:host-servers-more` | `ios-id:host-resources-sheet`가 열려 있다. `ios-id:host-resource-detail-note`는 압박 알림이 있을 때, `ios-id:host-servers-empty`는 표시 서버가 0개일 때, `ios-id:host-servers-more`는 초기 개수를 넘을 때만 보인다. | 대화 화면 제목(`ios-id:session-header-host`)을 눌러 시트를 연다. 맨 위 `ios-id:host-identity-row`에 `로컬 · 이름` 또는 `원격 · 이름`이 보인다. `ios-id:host-servers-toggle`로 서버 목록을 펼치거나 접고 `ios-id:host-servers-more`로 나머지 포트별 서버 줄(동적 식별자 host-server-row-포트번호) 항목을 펼친다. |
| iOS 대화 정보 시트 (`ProjectSessionView.swift`) | `ios-id:session-autonomy`, `ios-id:session-work-items-toggle` | iOS 프로젝트 대화 화면. 할 일은 저장소가 연결됐거나 연결이 만료됐을 때 보인다. | 대화 화면 오른쪽 위 공용 버튼으로 전달한 `session-info-button`을 누른다. 상태·모델과 실행 권한(`ios-id:session-autonomy`, 보기만 됨), 할 일(`ios-id:session-work-items-toggle`)이 시트에 보이고 대화 본문에는 없다. 대화 고정은 좌측 서랍 길게 누르기 메뉴로 일원화한다. |
| Android 호스트 상태 시트 (`HostResourcesSheet.kt`) | `android-tag:host-resources-sheet`, `android-tag:host-execution-host`, `android-tag:host-servers-section` | 페어링된 Android 세션이 온라인이다. | 대화 탭 오른쪽 위 기기 버튼(`android-tag:home-status-pill`)이나 프로젝트 대화 머리줄의 "호스트 상태" 버튼을 누르면 시트가 열린다. 맨 위 `android-tag:host-execution-host`에 `로컬 · 이름` 또는 `원격 · 이름`이 보인다. 입력창에는 호스트 줄이 없다. |
| Android 모델 선택 시트 (`ChatModelPickerSheet.kt`) | `android-tag:composer-model-picker`, `android-tag:model-picker-sheet`, `android-tag:model-picker-search`, `android-tag:model-picker-rail`, `android-tag:model-picker-tab-favorites`, `android-tag:model-picker-list`, `android-tag:model-picker-options`, `android-tag:model-picker-effort`, `android-tag:model-picker-permission`, `android-tag:model-picker-refresh-all` | 모델을 바꿀 수 있는 대화다. | `android-tag:composer-model-picker`를 누르면 시트가 열린다. 왼쪽 줄에서 별표나 제공자를 고르고 `android-tag:model-picker-search`로 찾는다. 별표는 서버의 `models.favorites`에 저장돼 웹과 같다. 아래 옵션에서 `android-tag:model-picker-effort`로 생각하는 정도를 바꾼다. `android-tag:model-picker-permission`은 실행 권한을 보여 주기만 한다. [#4849 시안 연결](../design/nara/Nara-설정-비교.html?screen=accountBadge&platform=phone&layout=a&acctCase=multi&acctOpen=1) (시안 전용, 제품 반영 전): 모바일 44pt/48dp 입력창 배지·서버 기본 로그인(`@`)·계정 미확인(`?`)·바텀시트 규격은 §13.36 참조. |

### 13.12 Nara UX 6종 후속 (`#3558`, `#3642`, `#3650`)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 사이드바 목록 필터 (`sidebar.tsx`, `workspace-links.tsx`) | `testid:sidebar-project-filter-btn`, `testid:sidebar-filter-input` | 사이드바가 열려 있다. | `프로젝트` 제목 줄의 `+` 왼쪽 `testid:sidebar-project-filter-btn`은 마우스 기기에서 해당 줄에 올리거나 초점이 갔을 때, 터치 기기에서는 항상 보인다. 버튼 클릭 또는 단축키(`mod+1`)로 `testid:sidebar-filter-input`을 연다. |
| 입력창 대기 말 3버튼 (`queued-messages.tsx`) | `testid:queued-waiting-toggle`, `testid:queued-send-now-btn`, `testid:queued-after-turn-btn`, `testid:queued-cancel-btn` | 세션에 대기 중인 말이 1건 이상 있다. `queued-waiting-toggle`은 2건 이상일 때만 보인다. | `queued-send-now-btn`은 도는 턴을 멈추고 즉시 보낸다(`POST /api/sessions/:id/queue/:messageId/send-now`). `queued-after-turn-btn`은 기본 활성 토글이다. `queued-cancel-btn`은 대기열에서 지우고(`DELETE`) 입력창 초안을 복원한다. `queued-waiting-toggle`은 이전 대기 말을 접고 펼친다. |
| 턴 요약 줄과 파일 묶음 (`timeline-row.tsx`) | `testid:turn-summary-row`, `testid:turn-bundle-file` | 도구 호출이나 파일 변경이 있는 완료된 턴이 대화에 표시된다. | `turn-summary-row`를 누르면 단계별 걸린 시간을 펼치고 접는다. `turn-bundle-file`은 일반 파일이면 파일 패널을 열고, 서버 `isExecutable` 또는 확장자 가드에 걸리는 실행 파일이면 안전 안내 알럿을 띄운다. |
| 공유 아티팩트 실행 가드 (`shared-artifact-card.tsx`) | `testid:shared-artifact` | `shared_artifact` 알림이 대화에 있고 `isExecutable` 또는 실행 확장자로 판별된다. | 바로 내려받거나 실행하지 않고 안전 안내 알럿을 열어 `내용 보기`로 열기를 안내한다. |
| 빈 입력창 추천 문구 (`followup-suggestion.tsx`, `composer.tsx`, `thread-view.tsx`) | `testid:composer-followup-suggestion`, `testid:composer-followup-apply` | 답이 끝나고 `settings.followups.enabled`가 켜져 있으며 서버 `followups`가 1개 이상 있고 입력창·첨부가 비어 있으며 정할 카드·연결 끊김·보기 전용이 아니다. | 입력칸 바로 위에 문구 전체가 한 행으로 보인다. 행을 누르거나 `Tab`을 누르면 입력창에 넣기만 한다(`sendOnClick`이 켜진 경우에만 행을 누르면 즉시 전송). 입력칸에는 늘 직접 쓸 수 있다. 위아래 화살표로 전환하고 `Esc`나 글자 입력으로 치운다. 한글 조합 중이나 `@`/`/` 목록 열림 중에는 `Tab`이 추천을 넣지 않는다. |

## 13.13 봇 통합 머리줄·개요·재시도 컨트롤

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 봇 통합 머리줄 모바일 새 그룹 메뉴 (`bots-unified-header.tsx`) | `testid:ambient-create-room-item` | `/bots` 목록 화면(`view === "list"`)이고 모바일 폭(`md:hidden`, 768px 미만)에서 `ambient-actions` 메뉴를 열었다. `viewOnly \|\| status?.estop === true \|\| botsCount < 2`이면 비활성이다. | 누르면 새 그룹 대화 만들기 창을 연다(`onOpenCreateRoom`). 봇이 2개 미만이면 `"봇이 2개 이상 있어야 그룹 대화를 만들 수 있어요"` 안내를 함께 표시한다. |
| 봇 통합 머리줄 목록 복귀 버튼 (`bots-unified-header.tsx`) | `testid:bot-back-to-list-btn` | `/bots`에서 목록이 아닌 화면(`view !== "list"`, 즉 `bot` 또는 `room`)이다. | 라우터가 있으면 `/bots` 링크로 이동하고, 없으면 `onBackToList`를 호출해 봇 목록 화면으로 돌아간다. |
| 봇 머리줄 더 보기 버튼 (`bot-workspace.tsx`) | `testid:bot-header-more-btn`, `testid:ambient-actions` (시안 전용 ID: `bot-header-search-btn`, `bot-header-search-bar`, `bot-header-search-input`, `bot-header-search-count`, `bot-header-search-prev`, `bot-header-search-next`, `bot-header-search-close`, `bot-header-menu-btn`, `bot-header-offline-btn`, `bot-header-events-offline`, `bot-header-device-warning`, `bot-header-running`, `bot-header-pending`, `action822-more-btn`) | 현재: 일반 봇 화면은 `testid:ambient-actions`를, 직접 머리줄을 표시하는 작업 공간은 `testid:bot-header-more-btn`을 연다. 목표 A안 시안: [보통](../design/nara/Nara-설정-비교.html?screen=botHeader&platform=mac&layout=b&botView=normal) · [검색 중](../design/nara/Nara-설정-비교.html?screen=botHeader&platform=mac&layout=b&botView=searching) · [메뉴 열기](../design/nara/Nara-설정-비교.html?screen=botHeader&platform=mac&layout=b&botView=menu). | 현재(`#4694`·`#4699`): `⋯`에서 봇 설정, 일시 정지 또는 재개, 삭제(보관 확인)를 선택하며 복제·작업 폴더 관리·보기 전용 잠금(`readOnly=1`)을 유지한다. 시안 `action822`에서 취소·`Esc` 뒤 `action822-more-btn`으로 초점이 돌아오는지 확인한다. 목표(`#4658` 2026-12-30 22:30 승인 A안 · 구현 전): 오른쪽에 공통 검색+`⋯`만 두고, 한 번 눌러 같은 한 줄 검색창(입력·일치 수·이전·다음·닫기, `Enter`/`Shift+Enter`, `Esc`/닫기 이전 위치·초점 복원, `0건`/일치 표시)으로 교체한다. `봇 설정`은 `⋯` 첫 항목이며 0건 보드는 메뉴에만 둔다. 진행 중·확인할 일은 즉시 표시하고 오프라인·기기 경고를 한 번씩 표시하고 복구할 수 있게 한다. 일반 보기와 검색에서 연결이 끊기면 전송을 막고 휴대폰 Enter 줄바꿈은 유지한다. 복구 후 초안은 직접 보내야 전송된다. 검색을 열고 닫을 때 대화 위치 변화는 1px 이내다. 초안·원형 전송 버튼·확인 기준·권한·복제·작업 폴더·우클릭 메뉴는 보존하고 전체 봇 정지는 복구하지 않는다. |
| 봇 개요 작업판 이동 줄 (`bot-list-overview.tsx`) | `testid:bots-overview-board-row` | `/bots` 목록 화면(`activeView === "list"`, `bots.tsx:2569-2612`)의 `bots-overview-summary`("한눈에") 안에서 `boardSnapshot`이 있을 때 보인다. | `하는 중 N · 확인 필요 N` 요약을 표시하며 누르면 `onOpenBoard`로 봇 작업판을 연다. |
| 봇 개요 자료 이동 줄 (`bot-list-overview.tsx`) | `testid:bots-overview-library-row` | `/bots` 목록 화면(`activeView === "list"`, `bots.tsx:2569-2612`)의 `bots-overview-summary`("한눈에") 안에서 `libraryCount > 0 && onScrollToLibrary`일 때 보인다. | 자료 개수를 표시하며 누르면 `onScrollToLibrary`로 자료 목록으로 이동한다. |
| 봇 목록 다시 시도 버튼 (`bot-list-overview.tsx`, `bot-workspace.tsx`) | `testid:bots-retry-btn` | 봇 목록 조회 실패(`loadError`) 알림(`bots-load-error`)이 표시된다. `bot-workspace.tsx` 쪽 버튼은 봇이 0개인 빈 화면 분기(`selectedView === "empty"`)에서 `onRetryLoad`가 있을 때만 보인다. `retrying` 중에는 비활성·대기 상태다. | 누르면 알림과 버튼이 사라지고 목록을 다시 불러온다(`bots.tsx:1036-1041`). 봇이 0개면 `bots-loading-state`가 보인다. 다시 실패하면 알림과 버튼이 돌아온다. |
| 봇 작업판 필터 (`work-board-panel.tsx`) | `testid:work-board-filter-review-draft`, `testid:work-board-bot-all` | `/bots` 작업판 화면이 열려 있다. `work-board-bot-all`은 봇 선택지가 1개 이상일 때 보인다. | `testid:work-board-filter-review-draft`로 검토 초안 집중 필터를 켜고 끄며, `testid:work-board-bot-all`로 선택된 봇 필터를 해제해 전체 봇 항목을 본다. |

### 13.14 인라인 시각 보고서 (`report.v1`, D17 W1–W3)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 어시스턴트 메시지 인라인 보고서 묶음 (`nara-inline-report.tsx`, `messages.tsx`) | `testid:nara-inline-report-group` | `assistant_message.genuiBlocks[]`에 `presentation: "report.*"` 블록이 1개 이상 있고 유효한 보고서 또는 표 대체 표시가 가능하다. | 본문(`Markdown`) 위에 배치되며, 중복 `blockId`는 1회만 렌더된다. 결정 카드(`session-inline-decision`)와는 섞이지 않고 읽기 전용으로 표시된다. 별도 HTML 결과 예시의 읽기 전용 표시, 원문, 확대와 복귀는 #4378에서 대조한다. report.v1에서는 실행 가능한 내용을 허용하지 않는다. |
| 보고서 핵심 수치 카드 (`nara-inline-report.tsx`) | `testid:nara-report-kpi` | `presentation: "report.v1"`이고 `a2ui.dataModel.report.role === "kpi"`이다. | 좁은 폭(320~390px) 2열, 넓은 폭(1440px) 최대 4열 그리드로 수치·단위·기준값·차이·증감률(`baseline <= 0` 또는 누락 시 생략)을 표시한다. |
| 보고서 비교 막대 카드 (`nara-inline-report.tsx`) | `testid:nara-report-comparison` | `presentation: "report.v1"`이고 `role === "comparison"`이다. | 서버 `barBps`(0~10000)로 막대 폭을 그리며 기준선·최대값 기준선 마커·범례를 함께 표시한다. `barBps === 10000`이어도 완료 배지를 붙이지 않는다. |
| 보고서 진행률 카드 (`nara-inline-report.tsx`) | `testid:nara-report-progress` | `presentation: "report.v1"`이고 `role === "progress"`이다. | 항목별로 `role="progressbar"`, 서버 `barBps` 막대, 서버 `display` 문구를 그대로 표시한다. 임의 합계나 스택 막대를 만들지 않으며 `current < total`일 때 `100%`로 반올림하지 않는다. |
| 보고서 표 카드 (`nara-inline-report.tsx`) | `testid:nara-report-table` | `presentation: "report.v1"`이고 `role === "table"`이며 `block`이 유효한 1~6열·1~12행 표다. | 가로 스크롤 안전 래퍼(`overflow-x-auto`) 안에서 표를 그려 320px/390px 본문 가로 넘침을 0px로 유지한다. |
| 보고서 미지원·오류 대체 표 (`nara-inline-report.tsx`) | `testid:nara-report-fallback-table` | `presentation`이 미지원 버전(예: `report.v2`)이거나 `role`이 미지이거나 `dataModel.report` 검증에 실패했지만 `block.kind === "table"`이 유효하다. | 크래시·메시지 유실·빈 박스 없이 본문 위에 일반 표(`"기본 표로 표시"`)와 본문을 안전하게 표시한다. |

### 13.15 병합 뒤 배포 감시 및 되돌리기 PR (`CONTRACTS.md §52`)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 공장 일시 중지 안내 배너 (`factory-panel.tsx`) | `testid:factory-paused-banner` | `globalStopped`, `f.pausedReason`, 또는 `!f.visionExists`가 참이다. | `pausedReason === "regression"`일 때 원문 코드 대신 `"병합 뒤 실패가 확인돼 공장을 멈췄어요..."` 안내 문구를 표시하고 기존 `Resume` 버튼으로 재개한다. 그 외 일시정지 사유는 기존 문구(`Paused: <사유>` / `paused: <사유>`)를 유지한다. |
| 공장 병합 뒤 감시 목록 (`post-merge-watch.tsx`, `factory-panel.tsx`) | `testid:factory-post-merge-section` | `capabilities.items["factory.regression_watch"].state === "available"`이고 `f.inProgress` 또는 `f.recent` 항목 중 `postMerge` 값이 있는 항목이 1개 이상이다. | 항목별 감시 카드와 항목 상세 링크를 표시한다. 표지가 꺼져 있으면 숨긴다. |
| 감시 상태 배지 (`post-merge-watch.tsx`, `factory-columns.tsx`) | `testid:factory-post-merge-badge` | `capabilities.items["factory.regression_watch"].state === "available"`이고 최근 병합/되돌리기 항목 행에 `postMerge` 값이 있다. | `watching`→`"감시 중"`, `passed`→`"통과"`, `failed`→`"실패"`, `unknown` 및 미지 값→`"확인 못 함"`을 표시한다. 표지가 꺼져 있으면 숨긴다. |
| 배포 감시 상세 카드 (`post-merge-watch.tsx`, `factory-item.tsx`) | `testid:factory-post-merge-card` | `capabilities.items["factory.regression_watch"].state === "available"`이고 항목 상세 화면 또는 공장 화면에 `postMerge` 값이 있는 항목이 있다. | 상태 배지(`factory-post-merge-status`), 실패 신호, 시작/기한 시각, 배포 기록 없음 안내, 사람 확인 사유(`factory-post-merge-reason`), 되돌리기 PR 영역(`factory-post-merge-revert`)을 표시한다. 표지가 꺼져 있으면 숨긴다. |
| 되돌리기 PR 링크·비교 결과 (`post-merge-watch.tsx`) | `testid:factory-post-merge-revert-link`, `testid:factory-post-merge-revert-check` | `postMerge.revert`가 있다. | 안전한 `http(s)` 링크로 되돌리기 PR `#번호`를 열고, `exact`/`pending`/`different`/`conflict`/미지 값 비교 문구를 표시한다. |
| 배포 감시 설정 영역 (`post-merge-watch.tsx`, `limits-editor.tsx`) | `testid:factory-post-merge-settings`, `testid:factory-post-merge-toggle`, `testid:factory-post-merge-duration`, `testid:factory-post-merge-environments`, `testid:factory-post-merge-health-url`, `testid:factory-post-merge-no-migrations`, `testid:factory-post-merge-migration-paths` | `capabilities.items["factory.regression_watch"].state === "available"`이다. 기본값 `disabled`일 때는 숨긴다. | 켜기 토글·감시 시간(분→`* 60`초)·배포 환경·`https` 서비스 응답 주소·DB 마이그레이션 없음(`migrationPaths: []`) 체크박스 및 경로를 편집하며, 바꾸지 않은 경우나 표지가 꺼진 경우 `limits` 저장 요청에서 `postMergeWatch`를 생략한다. |

### 13.16 고객 프로젝트 완료 검사 (`#2547`, `CONTRACTS.md` §51.4·§51.5)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 프로젝트 설정 완료 검사 섹션 (`completion-checks-settings.tsx`, `project-settings.tsx`) | `testid:completion-checks-settings`, `testid:completion-checks-approval-state`, `testid:completion-checks-duplicate-notice`, `testid:completion-checks-confirm-checkbox`, `testid:completion-checks-enable-btn`, `testid:completion-checks-disable-btn`, `testid:completion-checks-owner-notice`, `testid:completion-checks-error` | `sessions.completion_checks === "available"`일 때만 보인다(`disabled`이면 0건). | 소유자는 명령 확인 체크박스를 켠 뒤 `completion-checks-enable-btn`으로 승인·켜기(`PUT`)를 실행한다. `duplicateHookNotice`가 참이면 `"검사가 두 번 돌 수 있어요."` 안내를 보인다. 명령 변경(`409 completion_checks_changed`)·빈 명령(`409 completion_checks_empty`)·설정 오류(`409 project_config_invalid`) 시 재조회를 수행하고 사유를 안내한다. 비소유자(`403 owner_required`)나 `viewOnly`에서는 `completion-checks-owner-notice`와 비활성 버튼을 보여 준다. |
| 세션 기록 완료 검사 결과 카드 (`completion-check-card.tsx`, `timeline-row.tsx`) | `testid:completion-check-card`, `testid:completion-check-status`, `testid:completion-check-behavior`, `testid:completion-check-reason`, `testid:completion-check-returns`, `testid:completion-check-usage` | `sessions.completion_checks === "available"`이고 세션 기록에 `kind: "completion_check"` 항목이 있다(`disabled`이면 빈 줄 포함 0건). | 같은 `chainId` 갱신은 한 카드로 교체된다. 끝난 결과에는 명령 결과와 따로 `동작 확인`/`동작 확인 안 됨`을 한 줄로 보인다(값이 없거나 모르면 `동작 확인 안 됨`, `CONTRACTS.md` §51.5.1). `검사 명령 통과`/`검사 실패`/`실행하지 못함`(모르는 `state`·`status`·`reason`·`stoppedBy` 안전 폴백)과 자동 반환·자동 턴 횟수·실패 명령·전체 대화 자동 턴 사용량(캐시 토큰 포함, `unknown`이면 `"모름"`, `0` 금지)을 표시한다. |

### 13.17 PM 작업 세션 목록·전환 (`CONTRACTS.md §54`, `sessions.pm_work_tasks`)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| PM 대화 상단 작업 세션 패널 (`pm-work-tasks-panel.tsx`, `role-chat.tsx`) | `testid:pm-work-tasks-panel`, `testid:pm-work-tasks-toggle` | `capabilities["sessions.pm_work_tasks"] === "available"`이고 PM 세션에 작업이 1개 이상 있다(`disabled` 시 요청·DOM 0건). | 패널 머리줄 토글로 작업 목록을 펼치거나 접는다. 진행 중·확인 필요·완료 건수가 함께 표시된다. |
| PM 작업 세션 줄 (`pm-work-tasks-panel.tsx`) | `testid:pm-work-task-row-*`, `testid:pm-work-task-status-*`, `testid:pm-work-task-provider-*` | 작업 세션 목록이 펼쳐져 있다. | 각 줄에 제목, 상태 배지(`시작 전`/`대기`/`진행 중`/`확인 필요`/`멈춤`/`실패`/`완료`, 미지 상태·사유는 `확인 필요`), 동적 `provider` 이름, 활동 한 줄, `todo`(있을 때), `changedFiles`(`null`이면 숨김)가 표시된다. `purpose === "work_task"` 자식 세션은 왼쪽 사이드바 목록·최근 대화·첫 화면 자동 선택에 나오지 않는다. |
| PM 막힌 작업과 계획 경고 (`unblock-link.tsx`, `swarm-approval.tsx`) | `testid:pm-unblock-*`, `testid:swarm-batch-warning-*` | 프로젝트 권한을 정하지 않은 프로젝트에서 `checks` 작업이 있는 계획을 낸다. | 승인 전 계획 카드에 이유와 단추 하나가 보인다. 승인하면 작업 줄이 `막힘`이고 같은 이유와 단추가 보인다. 단추를 눌러 프로젝트 권한을 `자동`으로 올리면 같은 작업이 `진행 중`이 된다. 올리기 전에는 `af start`가 0회다. |
| PM 작업 세션 전환·제어 (`pm-work-tasks-panel.tsx`) | `testid:pm-work-task-open-*`, `testid:pm-work-task-pause-*`, `testid:pm-work-task-resume-*`, `testid:pm-work-task-detail-toggle-*` | `open`은 `sessionId !== null`, `pause`/`resume`은 `canPause`/`canResume`이고 읽기 전용·전체 멈춤이 아닐 때 활성이다. | `대화 열기`는 `/sessions/:sessionId`로 이동한다. `멈추기`/`이어 가기`는 `POST /api/sessions/:id/work-tasks/:taskId/{pause,resume}`을 호출하고 목록·상세를 갱신한다. `자세히`는 요청 요약·결과·`지난 시도`(있을 때만)를 lazy 조회해 펼친다. |
| 작업 세션 머리줄 복귀 버튼 (`thread-header.tsx`) | `testid:work-task-back-to-pm`, `testid:work-task-back-to-pm-count` | `session.purpose === "work_task"`이고 `parentSessionId`가 있다. | `PM 대화`를 누르면 부모 PM 세션(`/sessions/:parentSessionId`)으로 돌아가며, 마지막으로 본 `pm.answerCount` 이후 새 답이 있으면 `+N` 차이를 표시한다. |

### 13.18 프로바이더 원클릭 공식 CLI 로그인 및 N-계정 수동 전환 (`D20 W1–W2`)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 프로바이더 계정 수동 기본 전환 (`provider-accounts.tsx`) | `testid:provider-account-set-default-btn-*` | `/settings/providers`에서 활성 프로젝트가 있고 계정이 검증 완료(`verified`)이며 현재 프로젝트 기본 계정이 아니다. | 누르면 자동 전환 없이 해당 프로젝트의 `defaultAccounts`를 선택한 계정으로 수동 갱신한다. |
| 공식 CLI 로그인 시작/재시도 (`provider-login-dialog.tsx`) | `testid:login-session-start-btn`, `testid:login-session-rename-btn` | 로컬 소유자 화면(`hostKind !== "cloud_vm" && !viewOnly`)에서 로그인 시작 전이거나 오류/취소 후 표시 중인 세션·명령이 없다. | `startLoginSession`을 시작한다. 오류 뒤 재시도는 기존 `requestId`를 유지하고, 성공·취소·닫기 뒤에는 새 `requestId`와 새 다이얼로그 상태로 시작한다. 연결 완료 후 이름 지정 콜백이 있으면 `testid:login-session-rename-btn`으로 별칭을 바꾼다. |
| 공식 CLI 로그인 세션 취소 (`provider-login-dialog.tsx`) | `testid:login-session-cancel-btn` | 로컬 소유자 화면(`hostKind !== "cloud_vm" && !viewOnly`)에서 로그인 세션이 진행 중(`starting`/`awaiting_user`/`verifying`)이다. | `{ action: "cancel", attemptId }`를 호출해 진행 중 시도를 취소하고 `recheckRequired` 안내를 표시한다. |
| 공식 CLI 명령 복사 폴백 (`provider-login-dialog.tsx`) | `testid:login-session-copy-fallback-btn` | 로컬 소유자 화면에서 로그인 세션이 표시 중이고 아직 명령 복사 영역이 열리지 않았다. | `{}` 레거시 복사 명령(`login-command-text`, `envRemove` 포함)을 조회해 표시한다. |
| 공식 CLI 로그인 상태 재확인 (`provider-login-dialog.tsx`) | `testid:login-session-recheck-btn` | 로그인 다이얼로그가 열려 있다. | 다이얼로그를 닫고 `probe(id, { refresh: "manual" })`를 호출해 실제 계정 신원을 다시 확인한다. |
| 원격 로그인 약관 동의·취소 (`provider-login-dialog.tsx`) | `testid:login-terms-confirm-btn`, `testid:login-terms-cancel-btn` | 원격 로그인 약관 동의 단계(`view === "terms"`)다. | `testid:login-terms-confirm-btn`으로 약관을 수락하고 로그인 세션을 시작하며, `testid:login-terms-cancel-btn`으로 동의 없이 닫는다. |
| 공식 CLI 기기 코드·브라우저 인증·콜백 붙여넣기 (`provider-login-dialog.tsx`) | `testid:login-session-copy-code-btn`, `testid:login-session-copy-open-btn`, `testid:login-session-device-link`, `testid:login-session-open-browser-btn`, `testid:login-session-paste-toggle`, `testid:login-session-callback-input`, `testid:login-session-send-url-btn` | `device_link`·`device_code`·`authorize` 단계다. | `testid:login-session-copy-code-btn`으로 기기 코드를 복사하고, `device_link`에서는 `testid:login-session-copy-open-btn`·`testid:login-session-device-link`로 인증 페이지를 연다. `authorize`에서는 `testid:login-session-open-browser-btn`으로 브라우저를 열고 `testid:login-session-paste-toggle`로 콜백 폼을 펼쳐 `testid:login-session-callback-input`과 `testid:login-session-send-url-btn`으로 콜백 URL을 전달한다. |

### 13.19 열린 작업 확인 뒤 대화 보관·프로젝트 제거 (`CONTRACTS.md §54.7`)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 대화 머리글 · 보관 메뉴 (`thread-header.tsx`) | `testid:thread-archive-session` | 에이전트 대화 상단 `...` 메뉴가 열렸고 보관되지 않은 대화다. | 누르면 열린 작업을 먼저 조회하는 `ArchiveSessionDialog`를 연다. 제목·본문·버튼 영역은 한 배경이다. 창의 외곽선과 내부 구분선이 없고, 닫기가 있으면 평소 ×만 보인다. 취소 버튼의 테두리와 키보드 초점 표시는 유지한다. |
| 대화 보관 · 작업 멈추고 보관 (`archive-open-work-list.tsx`) | `testid:archive-stop-work-tasks-btn` | `sessions.pm_work_tasks`가 `available`이고 열린 작업이 있는 대화의 보관 확인 창이 열렸다. | 누르면 `POST /api/sessions/:id/archive`에 `{"workTasks":"stop"}`을 보낸다. `409 work_tasks_not_stopped`가 오면 목록을 다시 조회하고 이미 `paused`인 항목을 제외한 채 `다시 시도`·`취소`만 남긴다. |
| 대화 보관 · 작업 두고 보관 (`archive-open-work-list.tsx`) | `testid:archive-keep-work-tasks-btn` | `sessions.pm_work_tasks`가 `available`이고 열린 작업이 있는 대화의 보관 확인 창이 열렸다. | 누르면 `workTasks` 없이 `POST /api/sessions/:id/archive`를 보내 작업을 둔 채 대화만 보관한다. |
| 대화 보관 · 멈춤 재시도 (`archive-open-work-list.tsx`) | `testid:archive-retry-stop-btn` | 대화 보관 요청이 `409 work_tasks_not_stopped`로 멈추지 못한 작업이 남았다. | 누르면 `{"workTasks":"stop"}`으로 다시 시도한다. |
| 프로젝트 제거 · 모두 멈추고 제거 (`archive-project-dialog.tsx`) | `testid:archive-project-stop-work-tasks-btn` | `sessions.pm_work_tasks`가 `available`이고 프로젝트 PM 대화(보관된 대화 포함)에 열린 작업이 있다. | 누르면 `{"workTasks":"stop"}`과 함께 `DELETE /api/projects/:id`(또는 `POST /api/af/project-remove`)를 호출한다. |
| 프로젝트 제거 · 멈춤 재시도 (`archive-project-dialog.tsx`) | `testid:archive-project-retry-stop-btn` | 프로젝트 제거 요청이 `409 work_tasks_not_stopped`로 멈추지 못한 작업이 남았다. | 누르면 `{"workTasks":"stop"}`으로 다시 시도한다. |

### 13.20 실시간 기기/크롬 미러링 (`live-surface`, D21)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 입력창 위 실행 화면 칩 (`live-surface-mirror.tsx`, `session.tsx`) | `testid:live-surface-chip`, `ios-id:live-surface-open-chip`, `ios-id:nara-live-activity-pill` · ↓ 식별자 `NaraLiveActivityScrollDock.scrollButtonIdentifier`(`nara-scroll-to-bottom-btn`) | `capabilities.items["live.surface"].state === "available"`이고 세션에 열린 `live-surface`가 1개 이상이다. | `실행 화면 열림 · <name>` 또는 `실행 화면 N개 열림`(재연결·끊김 상태 포함)을 표시하며 눌러서 미러링 대화창을 연다. 닫아도 입력창 초안이 유지된다. 넓은 창에서는 대화 옆에 독립된 미러를 붙이고 경계를 끌거나 방향키로 폭을 조절한다. 휴대폰은 하단 탭까지 덮는다. 모바일 웹·iPhone·Android는 기기와 작업 수를 입력창 위 한 줄에 표시한다. 대화 끝에서 위로 올리면 오른쪽에 ↓가 나타난다. 미러를 연 동안에는 기기 안에서만 스크롤한다. 닫으면 대화와 초안이 유지된다. |
| 미러링 대화창 머리줄·메뉴 (`live-surface-mirror.tsx`) | `testid:live-surface-panel`, `testid:live-surface-close`, `testid:live-surface-switcher`, `testid:live-surface-key-home`, `testid:live-surface-key-back`, `testid:live-surface-expand`, `testid:live-surface-more`, `testid:live-surface-capture`, `testid:live-surface-text-toggle` | 미러링 대화창이 열려 있다. | `live-surface-key-home`, `live-surface-key-back`, `live-surface-text-toggle`은 서버 `actions` 플래그로 표시한다. `mobile:readonly`에서는 조작 단추를 숨긴다. X는 미러 구독과 제어권만 해제한다. 기기 전원과 대화, 스레드의 표시 여부를 유지한다. 상단은 기기 선택, 상태와 닫기만 둔다. 하단 한 줄에서 지원되는 뒤로(`testid:live-surface-key-back`), 홈, 글 입력, 캡처, 확대(`testid:live-surface-expand`)와 더보기를 제공한다. #4377 |
| 미러링 화면·텍스트 입력·제어권 (`live-surface-mirror.tsx`) | `testid:live-surface-canvas`, `testid:live-surface-sensitive-notice`, `testid:live-surface-disconnected-notice`, `testid:live-surface-reconnect`, `testid:live-surface-readonly-notice`, `testid:live-surface-device-locked-notice`, `testid:live-surface-error-notice`, `testid:live-surface-control-owner`, `testid:live-surface-last-frame-at`, `testid:live-surface-control-toggle`, `testid:live-surface-text-bar`, `testid:live-surface-text-input`, `testid:live-surface-text-send`, `testid:live-surface-text-status` | `api:/api/sessions` (`/api/sessions/:sid/live-surfaces`), `api:/api/live-surfaces` (`/api/live-surfaces/:id/ticket`), `/ws/live-surface` | 탭/드래그/스크롤은 `[0,1]` 정규화 좌표로 전송하고, IME 조합 중(`isComposing`) 텍스트는 차단한다. `sensitive_screen_redacted`·끊김·읽기 전용·잠금 상태에서는 잔여 프레임을 폐기하고 안내 문구를 보인다. 회전하거나 폭을 바꾼 뒤에도 실제 화면 내부에서만 입력을 받는다. |

### 13.21 모바일 사용량 전체 화면 (N 계정 · 속도 눈금)

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
| --- | --- | --- | --- |
| iOS (`NaraUsageSheetView`, `NaraUsageParts`) | `ios-id:home-drawer-usage`, `ios-id:nara-usage-sheet`, `ios-id:nara-usage-tabs`, `ios-id:nara-usage-tab-cost`, `ios-id:nara-usage-tab-tokens`, `ios-id:nara-usage-tab-limits`, `ios-id:nara-usage-filter-toggle`, `ios-id:nara-usage-filter-chips`, `ios-id:nara-usage-stale-banner`, `ios-id:nara-usage-refresh`, `ios-id:nara-usage-open-budget-settings`, `ios-id:nara-usage-back` | 페어링된 iOS 세션, 서랍 메뉴 `사용량`(`ios-id:home-drawer-usage`) 또는 설정 `사용량` 선택 | `fullScreenCover`로 기본 탭을 덮는다. 뒤로 가면 원래 화면으로 돌아간다. 기본 탭은 `한도`이고, `windowMinutes`와 `resetsAt`이 모두 있을 때만 세로 눈금과 속도(`여유 있음`/`적정 속도`/`빠른 소진`)를 표시한다. 거르기(`ios-id:nara-usage-filter-chips`)의 컴퓨터 칩은 현재 `resolvedHostOptions()`가 활성 `activeProfile` 1개와 `전체 컴퓨터`만 제공한다. 한 프로바이더에 계정이 2개 이상이면 첫 계정만 펼치고 추가 계정은 최저 `% 남음` 아코디언 줄로 접는다. 새로고침 실패·오래된 값은 `nara-usage-stale-banner`로 알린다. 하단 `nara-usage-open-budget-settings`(`한도와 경고 · 예산 관리`)를 누르면 사용량을 닫은 뒤 예산·경고 설정 화면(`UsageView`)으로 이동한다. |
| Android | `android-tag:drawer-usage-row`, `android-tag:nara-usage-screen`, `android-tag:nara-usage-filter-toggle`, `android-tag:nara-usage-filters`, `android-tag:nara-usage-filter-dot`, `android-tag:nara-usage-report-total`, `android-tag:nara-usage-stale-banner`, `android-tag:nara-usage-refresh-row`, `android-tag:nara-usage-settings-row` | 연결 후 서랍 메뉴 `사용량`(`android-tag:drawer-usage-row`) 또는 설정 `사용량` 선택 | 앱 셸이 `asFullScreen = true`로 `android-tag:nara-usage-screen` 전체 화면을 열어 기본 하단 탭을 숨긴다. 머리줄은 `NaraHead`(제목 `사용량` 1회, `뒤로` 버튼, 닫기 `✕` 미표시)이며 기본 탭은 `한도`이고 `비용`·`토큰` 순으로 48dp 알약 탭을 전환한다(`NaraUsageTab`). `android-tag:nara-usage-filter-toggle`로 `android-tag:nara-usage-filters`(현재 컴퓨터 이름 텍스트·AI 거르기 칩)를 펼친다. 새로고침 실패·오래된 값은 `android-tag:nara-usage-stale-banner`로 알리고 `android-tag:nara-usage-refresh-row`로 다시 잰다. 하단 `android-tag:nara-usage-settings-row`(`한도와 경고`)는 예산·경고 화면(`UsageScreen`, `backLabel = "사용량"`, 중복 제목 없음)을 연다. |

### 13.22 Mac GPUI 사용량 창 (`usage_overlay.rs`, `desk-ui-kit::nara::usage_overlay`)

| 표면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 진입 버튼 (`subscription_rail.rs`, `overview_rail.rs`) | `gpui-id:sidebar-footer-usage`, `gpui-id:header-usage-btn` | 대화가 열린 상태. 사이드바가 닫혀 있으면 `gpui-id:header-usage-btn`이 머리줄에 표시된다. | 누르면 대화를 벗어나지 않고 가운데 테두리 없는 사용량 창(`gpui-id:usage-overlay-modal`)을 연다. |
| 창 · 머리줄 · 필터 (`usage_overlay.rs`) | `gpui-id:usage-overlay-backdrop`, `gpui-id:usage-overlay-modal`, `gpui-id:usage-overlay-host-filter-btn`, `gpui-id:usage-overlay-host-filter-menu`, `gpui-id:usage-overlay-provider-filter-btn`, `gpui-id:usage-overlay-provider-filter-menu`, `gpui-id:usage-overlay-tab-limits`, `gpui-id:usage-overlay-tab-cost`, `gpui-id:usage-overlay-tab-tokens`, `gpui-id:usage-overlay-refresh-btn`, `gpui-id:usage-overlay-close-btn` | `api:/api/usage/limits`, `api:/api/usage/report` | 기본 탭은 `한도`다. 컴퓨터 필터는 실제 조회·연결된 호스트만 보여 준다. `Esc`는 열린 필터 메뉴를 먼저 닫고, 다음에 창을 닫으며 일시적 새로고침 오류를 지운다. |
| 본문 · 기간 · 오래된 값 배너 (`usage_overlay.rs`) | `gpui-id:usage-overlay-body-scroll`, `gpui-id:usage-overlay-range-day`, `gpui-id:usage-overlay-range-week`, `gpui-id:usage-overlay-range-month`, `gpui-id:usage-overlay-stale-banner` | 사용량 창 열림 | `비용`·`토큰` 탭은 `오늘`·`이번 주`(월–오늘)·`이번 달`(1일–오늘)과 호스트·AI 필터를 공유한다. 새로고침 실패·stale 값은 세 탭 모두에서 호박색 배너로 알리고 마지막 값을 유지한다. |

### 13.23 Mac GPUI 질문 도크 · 3→2→1 반응형 접힘 (`desk-ui-kit::nara::{question_dock,responsive_fold}`, `question_dock_state.rs`)

| 표면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 공용 질문 도크 (`question_dock.rs`, `thread_pane.rs`) | `gpui-id:qdock-slot`, `gpui-id:qdock-composer-well-hit`, `gpui-id:qdock-closed-notice-slot` | AI 질문 도구(`/respond`) 또는 평면 A2UI Express(`version: "1.0"`) 질문 카드가 열린 상태 | #4397 최신 시안에서는 제목과 선택지 아래에 빈칸 안에만 ‘기타 답변’을 표시하는 여러 줄 입력칸, 이전과 다음, 마지막 보내기를 한 카드로 묶는다. 접으면 질문 요약만 남기고 값을 보존한다. 1–9 단축키는 입력 칸 밖에서만 동작한다. 카드 아래의 일반 입력창은 접거나 펼쳐도 유지한다. 추가 질문과 답변은 따로 전송한다. 즉시 질문할 수 없으면 안내하고 초안을 보존한다. 작은 창에서도 선택지와 이동 버튼을 일반 입력창이 가리지 않아야 한다. 첨부 버튼을 왼쪽에 유지하고 질문을 접어도 작성한 글을 보존한다. [#4425](https://github.com/chonamdoo/agentflow-desk/issues/4425) 제품 미구현·결함(`#4397` 대조): A2UI Express는 `client_message_id: None`으로 전송해 응답 유실 시 이중 전송 위험이 있다. `#4316` 불확실 잠금·선조회, 도크 `404 request_not_found` 닫힘 처리가 없고 대체 경로(`session_question_card.rs:2219`)에 구 placeholder가 남아 있다. |
| 3→2→1 반응형 접힘 (`responsive_fold.rs`, `overview_rail.rs`, `main.rs`) | `gpui-id:header-toggle-sidebar-btn`, `gpui-id:header-toggle-overview-btn`, `gpui-id:nara-narrow-sidebar-drawer` | `1180px` 이상 3단, `860..1179px` 2단, `860px` 미만(또는 높이 `480px` 미만) 1단 | 좁아지면 오른쪽 패널을 저장하고 자동 접음으로 전환하며, 좁은 화면의 왼쪽·오른쪽 드로어는 `<= 400px`·`deferred(... .occlude())`로 연다. 다시 `1180px` 이상(`높이 >= 480px`)으로 넓히면 저장된 오른쪽 패널을 자동 복원한다. |

### 13.24 연결·작업·자료·대화 탐색 보완 (2026-12-29)

이 표는 현재 소스에 있는 조작을 기록한다. 새 화면과 실제 앱의 차이는 [시안 점검표](../design/nara/SETTINGS-REVIEW.md)에서 확인한다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
| --- | --- | --- | --- |
| 하위 작업 | `testid:agents-sheet-back`, `testid:agents-sheet-open-thread`, `testid:agents-sheet-stop`, `testid:subagent-wait-strip` | 작업 대기 중 | 대기 줄에서 하위 대화를 확인하고 열기, 중지, 돌아가기를 구분한다. |
| 채널 표시 | `testid:channels-advanced-toggle`, `testid:channels-personal-toggle` | 채널 설정 | 개인 항목과 고급 항목을 각각 펼치거나 접는다. |
| 채널 관리 | `testid:connections-channel-check-btn`, `testid:connections-channel-connect-btn`, `testid:connections-channel-disconnect-btn`, `testid:connections-channel-disconnect-confirm`, `testid:connections-channel-manage-btn`, `testid:connections-channel-reconnect-btn` | 연결 상세 | 연결 상태를 검사한다. 재연결과 해제를 구분하고 해제 전에 한 번 더 확인한다. |
| MCP 연결 | `testid:connections-mcp-agent-config-toggle`, `testid:connections-mcp-custom-btn`, `testid:connections-mcp-disconnect-btn`, `testid:connections-mcp-disconnect-confirm`, `testid:connections-mcp-remote-btn`, `testid:connections-mcp-test-btn` | 도구 설정 | 원격이나 사용자 지정 방식으로 연결을 시험한다. 에이전트 설정을 펼치고 해제 확인을 검사한다. |
| 도구 적용 범위 | `testid:connections-mcp-scope-all`, `testid:connections-mcp-scope-save-btn`, `testid:connections-mcp-scope-selected`, `testid:mcp-bot-scope-all`, `testid:mcp-bot-scope-selected` | 도구와 봇 등록 | 전체 또는 선택한 봇을 고르고 적용 범위를 저장한다. |
| 연결 검색 | `testid:connections-refresh-btn`, `testid:connections-search-input` | 연결 목록 | 이름으로 찾고 목록을 갱신한다. |
| 실행 정보 | `testid:exec-cancel-btn`, `testid:exec-view-source-btn` | 산출물 실행 | 출처를 보거나 실행을 취소한다. |
| 외부 봇 연결 코드 | `testid:external-bot-cancel-pairing-btn`, `testid:external-bot-close-pairing-btn`, `testid:external-bot-copy-code-btn`, `testid:external-bot-mint-code-btn`, `testid:external-bot-open-pairing-btn` | 외부 봇 설정 | 창을 열어 코드를 발급하고 복사한다. 취소와 닫기를 확인한다. |
| 외부 봇 등록 | `testid:external-bot-pair-code-input`, `testid:external-bot-pair-endpoint-input`, `testid:external-bot-pair-id-input`, `testid:external-bot-pair-name-input`, `testid:external-bot-pair-provider-select`, `testid:external-bot-pair-role-input`, `testid:external-bot-pair-submit-btn` | 연결 코드 발급 후 | 대상 주소와 식별자, 이름, 역할, 프로바이더, 코드를 입력하고 연결한다. |
| 외부 봇 관리 | `testid:external-bot-disconnect-btn`, `testid:external-bot-disconnect-confirm`, `testid:external-bot-open-room-btn`, `testid:external-bot-reconnect-btn`, `testid:external-bot-room-ids-input`, `testid:external-bot-target-id-input`, `testid:external-bots-retry-btn` | 등록한 봇 | 대상과 방을 확인한다. 접근 가능한 대화로 이동하고 재조회, 재연결, 해제 확인을 구분한다. |
| 파일 보기 | `testid:file-viewer-download`, `testid:file-viewer-find-input`, `testid:file-viewer-mode-preview`, `testid:file-viewer-mode-source`, `testid:file-viewer-open-lightbox` | 자료 열기 | 미리보기와 원문을 전환한다. 찾기, 내려받기와 이미지 확대를 확인한다. 대화에서 이미 바로 보여 주는 응답(인라인 보고서·인라인 HTML `screen=rendered`)은 그대로 대화 안에 둔다. 데스크톱 웹·Mac 승인 A안(#4378·#4477, 2026-12-31 01:56 · `screen=desktopPreview`)은 명시적으로 결과 파일을 눌러 열 때에만 적용하며, 넓은 창은 기존 오른쪽 패널에서 HTML·차트·CSV/TSV 표·Markdown·노트북(저장된 셀·출력만)·이미지/SVG 6종을 원문·복사·확대·복귀로 확인하고 좁은 창(680px 이하)은 한 화면씩 `←`로 복귀한다. PNG·JPG는 기존 이미지 보기와 확대·복귀를 쓴다. 텍스트 원문·찾기·복사는 SVG처럼 원문이 있는 파일에서만 제공한다. |
| 개요 흐름 | `testid:flow-detail-save`, `testid:overview-flow-details` | 개요에서 흐름 선택 | 세부 내용을 확인하고 변경한 내용을 저장한다. |
| 자료 목록 | `testid:gallery-grid-tile`, `testid:gallery-list-row` | 산출물 있음 | 격자와 목록에서 같은 자료를 연다. |
| 실행 컴퓨터 | `testid:host-switcher-current`, `testid:host-switcher-manage` | 컴퓨터 목록 | 현재 컴퓨터를 구분하고 관리 화면을 연다. |
| 확인 필터 | `testid:inbox-mobile-filter-btn` | 좁은 창의 확인 목록 | 필터를 열고 표시할 항목을 고른다. |
| 프로젝트 개선 | `testid:inspector-disclosure-project-improvement` | 프로젝트 설정 | 개선 항목의 세부 설정을 펼친다. 실제 설정과 연결되지 않은 고정 수집 시간과 한도는 표시하지 않는다. |
| 미디어 뷰어 | `testid:lightbox-close`, `testid:lightbox-download`, `testid:lightbox-next`, `testid:lightbox-prev`, `testid:lightbox-share`, `testid:lightbox-zoom-in`, `testid:lightbox-zoom-out`, `testid:lightbox-zoom-reset`, `testid:media-lightbox`, `testid:media-lightbox-stage` | 여러 이미지 | 이전과 다음, 확대, 축소, 원래 크기, 공유, 다운로드, 닫기를 확인한다. |
| 실행 화면 전환 | `testid:live-surface-recents`, `testid:live-surface-power-off`, `testid:live-surface-power-off-cancel`, `testid:live-surface-power-off-confirm-btn`, `testid:live-surface-reload`, `testid:live-surface-rotate`, `testid:live-surface-switch-back`, `testid:live-surface-switch-trigger` | 기기 또는 브라우저 열림 | 대상을 바꾸고 돌아온다. 기기별로 회전, 최근 앱, 뒤로, 종료나 새로고침을 구분한다. Android 가상 기기는 명시적으로 선택했을 때만 별도 창 없이 부팅한다. 지원하는 조작만 표시한다. 전원 끄기는 기기 메뉴에서 확인하거나 취소한다. `#4395`에서 뒤로는 하단 `testid:live-surface-key-back`(기존 `live-surface-menu-back` 제거)으로, 확대 전환은 `testid:live-surface-expand`(13.20 하단 툴바 행)로 옮겼고 최근 앱은 `testid:live-surface-recents`로 제공한다. #4377 |
| 대화 검색 | `testid:mobile-search-back`, `testid:mobile-search-filter-btn`, `testid:search-filter-provider`, `testid:search-filter-status` | 검색 결과 | 프로바이더와 상태로 거른다. 좁은 창에서 필터를 열고 이전 화면으로 돌아간다. |
| 작업 패널 | `testid:nara-dock-back` | 좁은 창 | 뒤로 가면 이전 화면으로 돌아간다. |
| 코드 범위 | `testid:project-code-scope-input`, `testid:project-code-scope-save` | 프로젝트 설정 | 작업할 경로를 수정하고 저장한다. |
| 프로젝트 추가 | `testid:projects-list-add-btn`, `testid:projects-list-empty-add`, `testid:sidebar-add-project-btn` | 빈 상태 또는 목록 | 첫 프로젝트와 추가 프로젝트의 진입점을 확인한다. 시안에서 프로젝트가 없으면 왼쪽에는 제목과 추가 버튼만 둔다. 가운데 ‘첫 프로젝트를 추가하세요’에서 ‘프로젝트 추가’와 ‘프로젝트 없이 시작’을 각각 확인한다. |
| 사이드바 | `testid:sidebar-collapse-btn`, `testid:sidebar-tools-btn` | 왼쪽 메뉴 | 사이드바를 접고 도구를 연다. 알림은 `확인`, 목록 필터는 단축키(`mod+1`)와 `검색`으로 연다. |
| 대화 고정 | `testid:sidebar-projects`, `testid:sidebar-general-chats-section`, `testid:ds-context-menu` | 왼쪽 목록 또는 모바일 서랍의 대화 항목(우측 스레드 `대화 고정` 토글 제거) | 좌측 목록·모바일 서랍 대화 항목의 우클릭(모바일 길게 누르기·`⇧⌘P`) 글자 중심 메뉴로 대화를 고정하거나 해제하고 고정된 대화 행에 핀 아이콘을 표시한다. |
| 대화 턴 바로가기 | `testid:turn-rail-back-btn`, `testid:turn-rail-bookmark-btn`, `testid:turn-rail-filter-bookmarked`, `testid:turn-rail-preview-card`, `testid:turn-rail-slider` | 긴 대화(질문 2개 이상) · 넓은 Mac·웹 `W ≥ 792px`(`G ≥ 56px`, `H ≥ 122px`) · 봇·그룹·세션 동일 | `#4275` A안 승인(2026-12-31, 구 규격 대체): 넓은 Mac·웹(`W ≥ 792px`, `H ≥ 122px`, 질문 2개 이상)에서만 본문 왼쪽에 눈금 레일과 미리보기 카드·북마크 필터를 표시하고 봇·그룹·세션에 동일하게 적용한다. 좁은 Mac·웹(`W < 792px` 또는 `H < 122px`), 질문 0·1개, 빈 대화, 검색 전용, 터치 전용(`(hover: none) and (pointer: coarse)`), iOS·Android 전체에서는 눈금/목록/버튼/시트/빈 공간을 모두 숨긴다. `맨 아래로`·기기·작업·북마크 데이터는 보존한다. |
| 좁은 창·모바일 턴 바로가기 제거 | 제거됨(`turn-rail-mobile-backdrop`, `turn-rail-mobile-close`, `turn-rail-mobile-trigger`) | iOS·Android 전체, 터치 전용(`(hover: none) and (pointer: coarse)`), 좁은 Mac·웹(`W < 792px` 또는 `H < 122px`) | `#4275` A안 승인(2026-12-31, 구 규격 대체): 구 `바로가기` 버튼·목록·시트·배경과 상단 빈 공간(`.historyHead`)을 모두 제거해 0px로 접고 클릭·초점에서 제외한다. `맨 아래로`·기기·작업·북마크 데이터는 보존한다. |
| Mac · 프로젝트 고정 및 흐름 | `gpui-id:project-detail-context-pin`, `gpui-id:overview-flow-detail-btn`, `gpui-id:overview-flow-more-btn` | 프로젝트 상세 또는 개요 | 대화 고정과 작업 흐름 상세를 확인한다. |
| iOS · 개요 | `ios-id:overview-flow-detail-button`, `ios-id:overview-flow-view`, `ios-id:overview-artifact-preview-button` | 개요에 작업 흐름과 자료가 있음 | 흐름과 산출물 미리보기를 각각 연다. |
| Android · 고정과 연결 | `android-tag:session-overflow-pin`, `android-tag:nav-pane-pinned-section-header`, `android-tag:projects-pinned-section-header`, `android-tag:connections-detail-send-approval` | 왼쪽 서랍·프로젝트 목록 또는 연결 상세(세션 정보 시트 고정 토글 제거) | 대화 목록 메뉴 고정·상단 고정 섹션과 연결별 전송 승인을 확인한다. |
| Server API · 연결 | `api:/api/connections/capabilities` | 인증된 연결 요청 | 지원 정보와 화면에서 선택 가능한 기능을 대조한다. |

### 13.25 스레드와 기기별 작업 대조 (2026-12-29)

대화 목록과 스레드의 개별·전체 중지 동작은 검수에서 제외합니다. 봇과 일정은 해당 설정에서 관리합니다. 검사 도구와 배포용 참조 차이는 #4303·#4304에서 확인합니다. 이전 메일 카드의 `testid:imap-personal-link`는 정적 색인에만 남겼습니다. 현재 메일 연결은 §2 이후의 개인 메일 계정 연결 행에서 확인합니다. 나머지 식별자는 기존 진입점입니다. 화면 배치 변경과 제안은 승인 후 검증합니다. #4295–#4300은 검사 도구, 중계, 저장, QA 전송 계층의 작업입니다. [근거와 수락 조건](../design/nara/SETTINGS-REVIEW.md)을 따릅니다.

| 표면 | 현재 진입점 또는 이슈 | 조건 | 확인할 내용 |
|---|---|---|---|
| Web · 스레드 | `testid:overview-flow-details`, `testid:flow-detail-save`, `testid:session-work-items-panel` | 작업이 있는 대화 | 실행 컴퓨터, 실행 서버, 진행, 결과, 할 일, 변경 파일, 이슈와 PR, 실행 화면을 연다. 흐름을 편집해 저장한다. 넓은 창에서는 오른쪽 스레드를 기본으로 연다. 미러와 함께 보며 상단 스레드 버튼으로 스레드만 숨기거나 복원한다. |
| Mac · 스레드 | `gpui-id:overview-flow-detail-btn`, `gpui-id:overview-running-servers`, `gpui-id:work-items-add-toggle` | 작업이 있는 대화 | 진행과 결과를 대화별로 확인한다. 할 일을 추가하고 변경 기록을 확인한다. 넓은 창은 대화·미러·스레드 순서다. 상단 스레드 버튼으로만 기본으로 열린 스레드를 숨기고 복원한다. 상세와 스크롤을 유지한다. |
| iPhone · 스레드 | `ios-id:overview-flow-detail-button`, `ios-id:overview-artifacts-row`, `ios-id:overview-work-items-row`, `ios-id:overview-diff-row`, `ios-id:overview-github-row`, `ios-id:overview-live-surface-row`, `ios-id:session-work-items-history-button`, `ios-id:session-work-items-refresh-button` | 연결한 iPhone | 진행, 산출물, 할 일과 변경 기록, 파일, 검토, 실행 화면을 열고 원래 대화로 돌아간다. 미러를 닫으면 스레드에서 보던 위치와 초안을 복원한다. |
| Android · 스레드 | `android-tag:overview-flow-detail`, `android-tag:overview-artifacts-row`, `android-tag:overview-work-items-row`, `android-tag:overview-diff-row`, `android-tag:overview-github-row`, `android-tag:overview-live-surface-row`, `android-tag:work_items_open_add_btn`, `android-tag:work_items_title_input`, `android-tag:work_items_history_btn` | 연결한 Android | 할 일 추가와 기록, 자료, 변경 파일, 검토, 실행 화면을 확인한다. 뒤로 가면 기존 대화와 초안을 유지한다. 실행 화면은 전체 화면으로 열고 닫을 때 스레드의 상세 위치를 유지한다. |
| 대화 탐색 | #4275 · 시안 | 대화 선택 전후 | 상태 집계와 중지 동작을 목록에서 제거한다. 선택한 대화 상태만 스레드에 보인다. 빈 대화와 응답 대기를 구분한다. |
| 연결 끊김 | #4276 · 시안 | 작성 중 서버 연결 유실 | 안내는 한 화면에 한 곳만 둔다. 초안을 보존하고 자동 전송하지 않는다. |
| 배운 것 직접 추가 | `testid:self-improvement-lesson-add-toggle`, `testid:self-improvement-lesson-form`, `testid:self-improvement-lesson-input`, `testid:self-improvement-lesson-save` (#4290) | 수집을 허용한 프로젝트 (`self-improvement.tsx`) | `testid:self-improvement-lesson-add-toggle`로 `testid:self-improvement-lesson-form`을 열어 `testid:self-improvement-lesson-input`에 적고 `testid:self-improvement-lesson-save`로 저장한다. |
| 기기별 배정 | `testid:host-switcher-remote-work-open`, `testid:execution-computer-refresh`, `testid:execution-computer-select-lane-cloud-web`, `testid:execution-computer-select-lane-mac-device`, `testid:execution-computer-mode-auto`, `testid:execution-computer-mode-manual`, `testid:execution-computer-executor-select`, `testid:execution-computer-dispatch-btn`, `testid:execution-computer-manage-channels` (#4291 · #4292) | `capabilities`의 `remote.encrypted` 사용 가능 및 로컬 소유자 loopback 인증 (`host-location-row.tsx:59, 235`, `execution-computer-panel.tsx:226-234`) | `testid:host-switcher-remote-work-open`으로 패널을 열고 `testid:execution-computer-refresh`, 경로(`testid:execution-computer-select-lane-cloud-web`, `testid:execution-computer-select-lane-mac-device`), 모드·실행기(`testid:execution-computer-mode-auto`, `testid:execution-computer-mode-manual`, `testid:execution-computer-executor-select`), 채널 관리(`testid:execution-computer-manage-channels`)를 확인한다. `testid:execution-computer-dispatch-btn`은 `disabled` 하드코딩(`onClick` 없음, "검사 배정 (비활성)", `execution-computer-panel.tsx:711-719`)이며 실제 배정은 아직 비활성이다(후속 `#4291`/`#4292`). |
| 진행과 결과 회수 | `testid:execution-computer-plans-retry`, `testid:execution-computer-sweep-btn`, `testid:execution-computer-leases-retry` (#4291 · #4292) | `remote.encrypted` 사용 가능 및 로컬 소유자 loopback 인증 (`execution-computer-panel.tsx:226-234`) | 기기별 계획·임대 조회 오류 시 `testid:execution-computer-plans-retry`, `testid:execution-computer-leases-retry`로 재시도하고 소유자 권한에서 `testid:execution-computer-sweep-btn`으로 회수한다. 한 기기의 응답이 늦어도 재실행하지 않는다. 부분 결과와 전체 완료를 구분한다. |
| 기기 간 이어보기 | #4293 · #4294 · 제안 | 같은 원본 서버와 프로젝트 | 접근 가능한 기기와 권한이 필요한 기기를 나눈다. 다른 서버의 같은 이름 대화와 합치지 않는다. |
| 외부 봇 등록과 대화 열기 | `testid:external-bot-open-room-btn` (#4301) · #4302 · 제안 | 외부 봇 사용 허용 | 참여 코드를 확인하고 등록한다. 연결된 대화로 이동한다. 메시지 전송이나 도구 실행 권한은 별도다. |

### 13.26 보완 Web 식별자 경로 분리 (2026-12-30, Refs #4287)

기존 548행의 줄 번호와 `+action*` 앵커를 보존하기 위해 별도 라우트·컴포넌트 경로 4건을 분리했습니다. 각 행은 코드 정적 대조 기준이며 실행 검증은 후속입니다.

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| Web (공급자 실행 설정 탭) | `testid:provider-tab-runtime`, `testid:runtime-provider-select`, `testid:runtime-project-select`, `testid:runtime-command-input`, `testid:runtime-config-dir-input`, `testid:runtime-args-input`, `testid:runtime-env-add-btn`, `testid:runtime-env-key-input`, `testid:runtime-env-value-input`, `testid:runtime-env-confirm-btn`, `testid:runtime-reset-btn`, `testid:runtime-account-select`, `testid:runtime-account-dir-input`, `testid:runtime-save-btn` | `/settings/providers` 3번째 탭, `useOwnerSettingsAccess() === "owner"` (`provider-accounts.tsx:496, 1062-1080`, `provider-runtime-settings.tsx`) | `testid:provider-tab-runtime`으로 실행 설정 탭을 연다. `testid:runtime-provider-select`·`testid:runtime-project-select`로 범위를 고르고 `testid:runtime-command-input`, `testid:runtime-config-dir-input`, `testid:runtime-args-input`, 환경 변수(`testid:runtime-env-add-btn`, `testid:runtime-env-key-input`, `testid:runtime-env-value-input`, `testid:runtime-env-confirm-btn`), 계정 폴더(`testid:runtime-account-select`, `testid:runtime-account-dir-input`), `testid:runtime-reset-btn`, `testid:runtime-save-btn`을 사용한다. (코드 정적 대조만 완료 · 실행 미검증) |
| 설정 모델 표시 | `testid:model-visibility-search` | `/settings/providers` 모델 표시 섹션(`providers.length > 0`, `sections-core.tsx:442`, `model-visibility.tsx:51`) | `testid:model-visibility-search`로 표시할 모델을 검색한다. (코드 정적 대조만 완료 · 실행 미검증) |
| 설정 개인정보·기기 권한 | `testid:privacy-diagnostics-preview-toggle`, `testid:privacy-diagnostics-copy-btn`, `testid:privacy-permissions-toggle`, `testid:privacy-perm-request-notifications` | `/settings/privacy`(`personal` 그룹, `settings.tsx:285-292`, `privacy-settings.tsx:325, 347, 410, 438`) | `testid:privacy-diagnostics-preview-toggle`로 진단 자료 미리보기를 펼치고 `testid:privacy-diagnostics-copy-btn`으로 복사한다. `testid:privacy-permissions-toggle`로 기기 권한을 펼치고 `testid:privacy-perm-request-notifications`로 알림 권한을 요청한다. (코드 정적 대조만 완료 · 실행 미검증) |
| HTML 결과 카드 확대 보기 (`HtmlResultCard.tsx`) | `testid:html-result-dialog` | 세션 귀속 HTML 산출물(`transcript.tsx:113` → `session-html-artifacts.tsx:311`) 또는 봇 페이지(`BotPagesViewer.tsx:583`, `StoredPage.tsx:117`)의 `HtmlResultCard`가 있을 때 | 카드의 확대 보기를 누르면 `testid:html-result-dialog`가 열리고 닫기/`Esc`로 트리거에 초점이 돌아온다. `genuiBlocks[]`의 `report.*` 인라인 보고서(832행)와는 별도 경로이며, 대화에서 이미 바로 보여 주는 인라인 HTML 응답(`screen=rendered`)은 그대로 대화 안에 유지한다. 명시적으로 결과 파일을 눌러 열 때의 데스크톱 웹·Mac 승인 A안(#4378·#4477 · `screen=desktopPreview`)은 넓은 창 기존 오른쪽 패널·좁은 창 한 화면씩 `←` 복귀로 구분한다. (제품 `html-result-dialog`는 코드 정적 대조만 완료 · 실행 미검증) |

### 13.27 첫 실행 온보딩 (First-run Onboarding)

시안: [도구 연결](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=onboardTools) · [음성과 알림(웹)](../design/nara/Nara-설정-비교.html?platform=web&layout=b&screen=onboardExtras) · [첫 프로젝트](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=onboardProject) · [저장 실패](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=onboardSaveError) · [다시 열기](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=onboardReopen) · [HTML 피처맵](../design/nara/Nara-피처맵.html?row=992) · [#4643](https://github.com/chonamdoo/agentflow-desk/issues/4643). 시안은 승인됐다(2026-12-30). 버튼, 원형 상태 표시, 단계 표시, 도구 줄, 단계 화면은 [함께 쓰는 기본 조각](../design/nara/PARTS.md#함께-쓰는-기본-조각)만 조합한다. Mac과 웹의 첫 실행 화면은 [#4656](https://github.com/chonamdoo/agentflow-desk/pull/4656)에서 `main`에 반영했다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Mac (첫 실행 온보딩) | `gpui-id:setup-refresh-btn`, `gpui-id:setup-skip-btn`, `gpui-id:setup-start-btn`, `gpui-id:setup-next-btn`, `gpui-id:setup-back-btn`, `gpui-id:setup-add-project-btn` | 새 상태 폴더로 Mac 앱을 처음 연다. | 왼쪽 목록과 머리줄 메뉴 없이 도구 연결과 첫 프로젝트 두 단계만 보인다. 준비된 도구가 없어도 다음 단계로 가거나 건너뛴다. 프로젝트를 추가하면 그 프로젝트의 새 대화를 열고, 추가하지 않으면 프로젝트 없는 새 대화를 연다. 다시 실행해도 온보딩이 나오지 않는다. |
| Mac (도구 상태 확인) | `gpui-id:setup-refresh-btn` | 도구 상태를 확인하는 중이거나 확인에 실패한다. | 확인 중, 준비됨, 로그인 필요, 깨진 설치, 미설치를 구분한다. 준비된 도구가 먼저 온다. 설치 명령은 해당 줄을 펼쳤을 때만 보인다. |
| Mac (온보딩 저장 실패) | `gpui-id:setup-start-btn`, `gpui-id:setup-retry-btn` | 추가한 프로젝트가 있고 초기 설정 저장이 실패한다. | 실패 안내와 다시 시도를 화면에 표시한다. 자동으로 다시 저장하지 않는다. 다시 시도하면 추가한 프로젝트의 새 대화를 연다. |
| Mac (온보딩 다시 열기) | `gpui-id:settings-open-cli-setup`, `gpui-id:setup-close-btn` | 초기 설정을 마친 뒤 설정에서 다시 연다. | 닫기나 `Esc`를 누르면 열기 전 화면으로 돌아간다. 완료 상태는 바뀌지 않는다. |
| Web (첫 실행 온보딩) | `testid:setup-wizard`, `testid:setup-stepper`, `testid:setup-checklist`, `testid:setup-tool-toggle`, `testid:setup-voice-list`, `testid:setup-primary`, `testid:setup-back`, `testid:setup-skip`, `testid:setup-add-project`, `testid:setup-close`, `testid:setup-save-retry` | 새 상태 폴더로 `/setup`을 연다. | 도구 연결, 음성과 알림, 첫 프로젝트 세 단계를 진행한다. 도구별 안내를 펼치거나 닫는다. 아래 버튼은 언제나 보인다. 다음과 이전으로 이동한다. 준비된 도구가 없으면 건너뛰기로 프로젝트 없는 새 대화를 연다. 기존 프로젝트가 있으면 목록에서도 프로젝트를 추가할 수 있다. 저장에 실패하면 화면에 남아 다시 시도한다. 완료 뒤 다시 열면 건너뛰기 대신 닫기를 쓴다. |

### 13.28 글자 중심 메뉴와 첫 프로젝트 안내 (`#4642`)

시안: [봇 메뉴](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=menuBot) · [대화 메뉴](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=menuThread) · [프로젝트 메뉴](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=menuProject) · [메시지 메뉴](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=menuMessage) · [첫 프로젝트 안내](../design/nara/Nara-설정-비교.html?platform=mac&layout=b&screen=firstProject) · [HTML 피처맵](../design/nara/Nara-피처맵.html?row=1006) · [#4642](https://github.com/chonamdoo/agentflow-desk/issues/4642)

구현 상태(2026-12-30): 아래 표는 시안의 목표 동작이다. 셀렉터는 현재 코드에 있는 진입점이다. 웹 구현은 `#4646`으로 `main`에 병합됐다. Mac, iPhone, Android 구현은 확인하지 않았다. 온보딩 안의 첫 프로젝트 단계는 §13.27을 따른다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| 봇 메뉴 | `testid:sidebar-bots-section`, `testid:ds-context-menu`, `testid:toggle-inspector-btn` (시안 전용 ID: `action579-archive-confirm`, `action579-pause-confirm`, `action822-more-btn`, `bot-header-menu-btn`, `bot-header-search-btn`) | 왼쪽 목록에 봇이 있거나 기존 봇 화면(`action579`·`action822`) 또는 목표 A안 개별 봇 대화 머리줄 시안(`botHeader`)을 연다. | 현재(`#4642`·`#4694`·`#4699`): 왼쪽 목록 `menuBot`은 기존 항목(대화 열기, 봇 ID 복사, 확인 기준 오른쪽 ✓)을 보존하고 `#4658` 항목(봇 설정, 봇 일시 정지/봇 재개, 구분선, 위험색 봇 삭제)을 같은 공용 메뉴에서 확인한다. `action579` 설정 버튼과 `action822` 고유 항목(복제, 작업 폴더 관리)·중복 보관 병합·보기 전용(`readOnly=1`) 잠금·취소/`Esc` 초점 복귀를 유지한다. 목표(`#4658` 2026-12-30 22:30 승인 A안 · 구현 전): 개별 봇 대화 머리줄 `⋯` 메뉴(`headerMode`)는 `봇 설정`을 첫 항목으로 두고 0건 작업 보드를 메뉴에만 배치하며, 오른쪽에는 공통 검색+`⋯` 두 버튼만 둔다. 왼쪽 목록 우클릭 메뉴(`menuBot`)와 일반 대화·그룹방·`#4397` 질문 카드는 바꾸지 않고 전체 봇 정지는 복구하지 않는다. 서버 `DELETE /api/bots/:id`는 보관(`archived`) 처리이며 대화·기억은 보존하고 이 봇이 차례를 맡은 그룹방만 중단되며 대기 요청은 거절(`denied`) 처리된다. 승인 대기·승인 완료 항목은 무효(`void`)가 되고 열린 문서 초안은 취소된다. 30일 삭제·복원 기한은 없다. |
| 대화 메뉴 | `testid:sidebar-projects`, `testid:sidebar-general-chats-section` | 왼쪽 목록에 대화가 있다. | 대화 줄에서 메뉴를 연다. 글자만 보이고 줄 앞 아이콘과 대상 이름 제목이 없다. `이름 바꾸기…`처럼 입력이 더 필요한 항목은 `…`로 끝나고 `영구 삭제…`는 맨 아래 빨간 글자다. |
| 프로젝트 메뉴 | `testid:sidebar-projects` | 왼쪽 목록에 프로젝트가 둘 이상 있다. | 프로젝트 줄에서 메뉴를 연다. 고정, 위로 이동, 아래로 이동을 쓴다. 옮길 수 없는 방향은 비활성이고 `프로젝트 삭제…`는 맨 아래 빨간 글자다. |
| 메시지 메뉴 | `gpui-id:thread-context-menu` | 대화에 답변이 있다. | 답변에서 메뉴를 연다. `이어서 하기`, `복사하기`, `봇` 묶음을 구분한다. 위·아래 화살표, `Enter`, `Esc`로 조작하고 닫으면 연 버튼으로 초점이 돌아간다. |
| 첫 프로젝트 안내 | `testid:first-project`, `testid:first-project-new-chat`, `testid:sidebar-add-project-btn` | 프로젝트가 0개이고 열린 대화가 없다. | 왼쪽 목록에는 `프로젝트`와 `+`만 보인다. 가운데 안내에서 `프로젝트 추가`나 `프로젝트 없이 시작`을 고른다. |

### 13.29 예약 시간대와 지역 시각 기준 (`#4398`)

시안: [목록·달력(`sc` → `detail64`)](../design/nara/Nara-설정-비교.html?screen=detail64&platform=mac&layout=b) · [새 예약(`scadd` → `detail65`)](../design/nara/Nara-설정-비교.html?screen=detail65&platform=mac&layout=b) · [기존 예약 상세(`sc1` → `detail66`)](../design/nara/Nara-설정-비교.html?screen=detail66&platform=mac&layout=b) · [반복 일정(`schedule`)](../design/nara/Nara-설정-비교.html?screen=schedule&platform=mac&layout=b) · [새 일정(`scheduleNew`)](../design/nara/Nara-설정-비교.html?screen=scheduleNew&platform=mac&layout=b) · [일정 상세(`scheduleDetail`)](../design/nara/Nara-설정-비교.html?screen=scheduleDetail&platform=mac&layout=b) · [봇 예약 편집(`action580`–`583`)](../design/nara/Nara-설정-비교.html?screen=action580&platform=mac&layout=b) · [부품 명세(`screens-3.js`)](../design/nara/screens-3.js) · [#4398](https://github.com/chonamdoo/agentflow-desk/issues/4398)

구현 상태(`#4659`, `#4374`–`#4376`)는 웹·Mac GPUI·Android·iOS에서 Rust 서버의 다음 실행 시각 미리보기와 예약 계산 규칙을 연결했다. 기기에서 저장한 값과 서버가 실제로 실행한 시각은 아래 기준으로 따로 확인한다.

- **한국 시간 강조와 서버 값**: 시안 첫 화면(`detail64`, `schedule`, `action580` 기본 목록)은 `매일 오전 9:00 · 한국 시간(서울)` 기준이다. 웹 `RoutineEditor`는 다른 기기 시간대에서도 `한국 시간(서울)`(서버 값 `Asia/Seoul`)을 상단에서 선택·저장·미리보기할 수 있다.
- **새 예약 기본 제안**: 웹 `RoutineEditor` 새 예약은 현재 기기 시간대를 기본 제안한다(5개 예시 목록 밖의 유효 IANA 지역도 보존하며 `Asia/Calcutta`→`Asia/Kolkata` 등 별칭을 정규화). 한국어 언어 설정만으로 `Asia/Seoul`을 강제하지 않는다. 새 봇 예약(`POST /api/bots/:id/routines`)과 새 cron 자동화(`POST /api/automations`)는 기본 `지역 시간대`(`local`) 규칙을 사용한다.
- **기존 미전환 예약 보존과 명시적 전환**: 기존 미전환 봇 예약·cron 자동화는 기본 `기존 규칙`(`legacy`)을 유지해 원문·실행 이력·커서를 보존한다. 사용자가 공용 `Select`(`testid:routine-timezone-rule-select`, 자동화 편집 화면 `SchedulePicker`의 규칙 선택 — 별도 testid 미부여)로 직접 바꿀 때만 전환되며, 누락분 재실행 없이 현재 시각 이후로 다음 실행을 맞춘다.
- **비시각 일정 제외와 단일 시간대 칸**: 웹 `RoutineEditor`는 `off`/`first_chat`일 때 규칙 선택·DST 안내·다음 3회 미리보기를 숨기고, 시각 예약에만 계산 규칙과 다음 3회를 표시한다. 자동화 `SchedulePicker`는 cron 트리거에서만 시간대·DST 안내·규칙 선택을 표시한다.
- **서머타임(DST) 예외(추가 확정 A)와 비노출**: DST를 쓰지 않는 `한국 시간(서울)`(`Asia/Seoul`)·`UTC`·`인도(콜카타)`(`Asia/Kolkata`, 예: `2026-07-15 09:00 = 03:30 UTC`)에서는 `testid:routine-dst-note`와 DST 안내를 드러내지 않는다. DST를 쓰는 지역(`America/New_York`, `Europe/London`)에서만 예외 안내를 표시하며, 매일·평일·매주·매월·Cron 공통으로 사라진 시각은 전환 직후 첫 유효 시각으로 조정하고(뉴욕 `2026-03-08 02:30` → `03:00 · 07:00 UTC`), 반복 시각은 첫 1회만 실행한다(뉴욕 `2026-11-01 01:30 EDT · 05:30 UTC`).
- **알 수 없는 지역 거절**: 웹 `RoutineEditor`와 서버 HTTP 경로(`POST`/`PATCH /api/bots/:id/routines`, `POST`/`PATCH /api/automations`) 모두 `local` 규칙 저장·전환 시 지원 밖 시간대 값을 `400 invalid_timezone`(`알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.`)으로 저장 전에 거절한다. 기존 `legacy` 예약·자동화의 무관 편집(제목·이름·일시정지 등)은 막지 않는다.
- **ID 상태 구분**: 웹 구현·검증 완료 `testid:routine-timezone-rule-select`, `testid:routine-dst-note`, `testid:settings-schedule-detail-timezone-rule`, 카드별 `routine-detail-timezone-rule-<routineId>`. Mac GPUI·Android·iOS에서는 일정 상세와 편집 화면의 실제 조작 이름을 따른다. 기존 계산 방식에서 지역 시간대로 전환할 때 사용자가 확인한 지역과 다음 실행 시각을 저장 후 다시 대조한다. 시각만 바꿔도 서버가 표시한 현재 시차가 새 지역으로 저장되면 실패다.

### 13.30 미등록 휴대폰 첫 실행 Mac 연결 안내 시안 (2026-12-30, #4660 결정 A)

시안과 피처맵은 [#4670](https://github.com/chonamdoo/agentflow-desk/pull/4670)에서 `main`에 먼저 반영했습니다. 제품에 없는 셀렉터는 추가하지 않으며, 두 행은 시안 전용 경로(`docs/design/nara/index.html?at=st_pair&dev=iPhone|Android` → `Nara-설정-비교.html?screen=pair&platform=phone&layout=b|a`)와 앱 구현 상태를 구분해 기록합니다. 기존 `pair`, `manual`, `check`, `lost`, `offline` 화면과 공통 부품(`.pairflow`, `.phoneinput`, `.emptyPhone`, 공용 버튼, `.negative`)만 사용합니다.

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| iPhone (구현 반영 · 실기기 미검증) | 시안 경로 (`docs/design/nara/index.html?at=st_pair&dev=iPhone` → `Nara-설정-비교.html?screen=pair&platform=phone&layout=b`, 제품 셀렉터 미부여) | 미등록 iPhone 첫 실행 시안 및 #4660 앱 반영 상태(`FirstRunPairingPolicy`, `AppRouter`, `RootView`, `PairingFlowView`, `QrScannerView`, `ConnectionModels`). iOS 시뮬레이터에서 미등록 첫 실행, 나중에 연결, 주소 입력, 연결 후 재시작을 확인했다. 실제 휴대폰의 카메라와 생체 인증은 확인하지 않았다. | 미등록 iPhone이 처음 열릴 때 기존 `PairingFlowView`에서 ‘Mac에서 QR 코드를 여세요’와 ‘Nara에서 설정 → 휴대폰과 기기 → 휴대폰 연결’, `QR 코드 스캔`, `주소와 코드로 연결`, `나중에 연결`을 안내한다. 카메라 권한은 `QR 코드 스캔` 선택 뒤에만 요청하며, 기존 사용자·등록 기기·건너뛴 상태는 첫 실행을 강제하지 않는다. 메뉴·설정·빈 화면의 기존 수동 진입을 유지하고, 취소·시스템 닫기·카메라 권한 거절·수동 오류(한국어 1회, 입력값 유지)·재시도를 확인한다. 다른 창을 연 상태에서 연결 링크를 받으면 호스트 확인을 연다. 연결 도중 받은 봇 링크는 연결을 마치거나 취소한 뒤 처리한다. |
| Android (구현 반영 · 실기기 미검증) | 시안 경로 (`docs/design/nara/index.html?at=st_pair&dev=Android` → `Nara-설정-비교.html?screen=pair&platform=phone&layout=a`, 제품 셀렉터 미부여) | 미등록 Android 첫 실행 시안 및 #4660 앱 반영 상태(`HostProfilesSnapshot`, `FirstRunPairingPolicy`, `DevicePrefs`, `AgentFlowAppShell`, `MainActivity`, `PairingScreens`, `TailscaleModels`). Android 에뮬레이터에서 미등록 첫 실행, 나중에 연결, 주소 입력, 연결 후 재시작을 확인했다. 실제 휴대폰의 카메라와 생체 인증은 확인하지 않았다. | 미등록 Android가 처음 열릴 때 기존 `PairingScreens`에서 ‘Mac에서 QR 코드를 여세요’와 ‘Nara에서 설정 → 휴대폰과 기기 → 휴대폰 연결’, `QR 코드 스캔`, `주소와 코드로 연결`, `나중에 연결`을 안내한다. 저장소 스냅샷 원자 로드 뒤에만 판정하고, 기존 사용자·등록 기기·건너뛴 상태·알림 딥링크 게이트 대기는 첫 실행을 강제하지 않는다. 시스템 뒤로 가기·취소·카메라 권한 거절·비-ENTRY 단계 잘못된 딥링크 복귀·오류 1회(한국어, 입력값 유지)를 확인한다. 잘못된 주소를 고쳐 다시 연결한다. |

### 13.31 갤러리 승인 시안 4종 (Mac, #4314 · #4361)

소유자 승인(2026-12-30 15:26 KST, 모두 구성 A). 화면 키는 Mac 전용(`gallerySwarm`, `galleryDraft`, `galleryFirstRun`, `galleryDecision`)이며 `docs/design/nara/gallery-screens.js`·`gallery-screens.css`에서 기존 `thread-approvals.css`·`common-parts.js`/`.css`·앱 셸을 재사용해 시안 전환만 구현한다. 기존 `action97`·`detail315`·`detail373`·`detail375`·`detail468` 및 구 상세 589경로는 그대로 보존한다. 실제 자동 삭제·실행·서버 호출·설정 저장은 없다. 승인본 기준 차이 및 미포함 사항: `galleryDecision`은 승인 이미지와 맞추려 높이 상한을 `0.66`(좁은 높이 `<=440px`에서는 `0.60`)으로 두었으며 `gallerySwarm`의 `0.45`(`THREAD_ACTIONS_FRACTION`)와 다르다. `galleryDraft`는 `이어 붙이기`를 주 버튼·`바꾸기`를 보조 문구로 쓰고 첨부 2개를 유지한다. 오른쪽 `새 대화` 패널은 1120×720에서 열린 채로 유지하고 폭 679px 이하에서는 접는다. 첨부 전용(`!show_append`) 분기는 포함하지 않았다. `galleryFirstRun` 상단 1줄은 실패(`tools_resolve_error`)와 안내가 섞여 있어도 일반 `info` 톤으로 묶었다.

| 화면 | 셀렉터 · 갤러리 키 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 병렬 작업 묶음 (`component.swarm-batches`) | `gallerySwarm` (시안 경로: `docs/design/nara/index.html?screen=gallerySwarm`, 시안 전용 ID: `swarm-batches-panel`, `swarm-batch-approve`, `swarm-batch-reject`, `swarm-batch-revise`, `swarm-batch-refresh`) | Mac 대화 화면 시안(`#4314`). 제품(`swarm_view.rs`) 반영 전 시안 전용. | 입력창 위 `45%` 상한 도크에 묶음 ID·2개 일(담당·범위·명령)과 `승인하고 실행`·`거절`·`계획 수정`·`새로고침`을 표시한다. 400×380에서 내부 스크롤로 두 번째 일 명령 줄과 버튼 3개에 도달한다. `계획 수정`은 예시 안내 문구만 표시한다. |
| 초안 충돌 보호 (`modal.project-home-draft`) | `galleryDraft` (시안 경로: `docs/design/nara/index.html?screen=galleryDraft`, 시안 전용 ID: `starter-overwrite-dialog`, `starter-overwrite-preview`, `starter-overwrite-keep`, `starter-overwrite-replace`, `starter-overwrite-append`, `composer-attachment-chip`) | Mac 새 대화 화면(`threadEmpty`) 시안(`#4314`). 기존 초안과 첨부 2개(`정산_로그.csv`, `실패_요약.md`)가 있는 대표 상태. | ‘글 다듬기’ 예시 확인창에서 기존 초안 미리보기와 첨부 2개 유지 안내를 보여 준다. `취소`·`Esc`는 기존 초안과 첨부를 유지하고, `바꾸기`·`이어 붙이기`는 입력창 값만 바꾼 뒤 초점을 입력창으로 돌린다. |
| 작업 도구 설정 안내 (`component.first-run-af`) | `galleryFirstRun` (시안 경로: `docs/design/nara/index.html?screen=galleryFirstRun`, 시안 전용 ID: `first-run-af-banner`, `first-run-af-dialog`) | Mac 대화 화면 시안(`#4361`). 항목 3건(`tools`, `path`, `scope`)이 대기 중인 대표 상태. | 상단 1줄 알림(`작업 도구 설정이 필요해요`, `확인할 항목 3개`, 버튼 `확인`)만 표시한다. `확인`으로 상세 대화상자를 열어 복사(`복사됨`)·다시 확인(항목 제거·건수 감소)·개별 닫기(건수 감소)·모든 항목 처리 시 알림 줄 제거와 `Esc` 닫기 후 초점 복귀를 확인한다. |
| 보관 방식 선택 (`decision.room-card`) | `galleryDecision` (시안 경로: `docs/design/nara/index.html?screen=galleryDecision`, 시안 전용 ID: `decision-room-panel`, `decision-option-auto-clean`, `decision-option-keep-original`, `decision-triangulate-btn`, `decision-triangulation-note`, `decision-unverified`, `decision-approve-btn`, `decision-dismiss-btn`, `decision-rerequest-btn`, `decision-reopen-btn`, `decision-copy-prompt`) | Mac 대화 화면 시안(`#4314`). 예시 질문(“업로드가 끝난 파일을 어떻게 보관할까요?”)과 선택지 2개. | 교차 확인 차이, 선택지별 영향·장점·단점·근거, `[미확인]` 안내를 표시한다. 선택지 전환 시 승인 버튼 문구가 바뀌고 `다른 모델로 확인`/`다시 비교`, 승인(`실행됨`), `닫기`(`취소됨`), `다시 요청하기`, `재요청 문구 복사`(입력창 채움)가 전환된다. 1120×720에서 스크롤 없이 보이고 400×380에서는 내부 스크롤한다. |

### 13.32 PM 작업 세션 A안 승인 정본 (`#4710` · `#2631` · `CONTRACTS.md §54.7`)

소유자 A안 승인 정본(가운데 한 대화 전환 + 데스크톱 오른쪽 기존 `.rail` 한 곳 + 휴대폰 기존 `.phonewrite` 위 한 줄 시트). 비교 B(`view=rail`)는 제거했다. 기존 `§13.17`(`action861`–`action864`, 862–865행)은 미지 상태 폴백(`mystery_backend_code`), `changedFiles`, `pastAttempts`(`지난 시도`), `새 답변 추가` 고유 확인용으로 보존한다. 아래 표의 ID는 **시안 전용 식별자**이며 실제 제품 구현·실서버 호출·외부 발송은 포함하지 않는다. 입력창은 별도 부품을 만들지 않고 기존 `.compose` / `.phonewrite`(`data-part="input"`)를 그대로 재사용한다.

| 화면 | 시안 키 · 시안 전용 식별자 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| PM 작업 목록 · 계획 승인 | `pmWorkTasks` (진입: `docs/design/nara/index.html?screen=pmWorkTasks&platform=mac\|web\|phone&layout=b\|a`, 시안 전용 ID: `pm-work-tasks-panel`, `pm-work-task-row-*`, `pm-plan-approval-card`, `pm-plan-approve-btn`, `pm-plan-reject-btn`, `pm-work-tasks-toggle`, `pm-msg-link-*`) | 공통 4개 작업(`앱 수정`, `포스터 시안`, `광고 문구`, `게시 준비`). 계획 승인 카드는 `&pmDemo=plan`에서 확인한다. | 데스크톱 오른쪽 기존 `.rail`에 한 줄 머리(`작업 목록 4`), 단일 필터(`전체 4`·`확인 필요`·`진행 중`), 얇은 구분선과 클릭 행(제목/단일 상태, `공급자 · 할 일 n/3 · 경과`)을 표시한다. 좁은 웹 화면에서는 `testid:pm-work-tasks-mobile-trigger`를 누르면 작업 목록이 열린다. 휴대폰 시안은 `.phonewrite` 위 한 줄(`작업 4`)을 눌러 같은 목록 시트를 연다. 왼쪽 대화 목록에는 작업 세션 0건을 유지한다. |
| PM 작업 세션 전환 · 결과·발송 승인 | `pmWorkTaskDetail` (진입: `docs/design/nara/index.html?screen=pmWorkTaskDetail&platform=mac\|web\|phone&layout=b\|a&pmTask=slice-poster\|slice-copy\|slice-mail\|slice-page&pmDemo=relay\|acked`, 시안 전용 ID: `work-task-back-to-pm`, `work-task-back-to-pm-count`, `pm-task-more-*`, `pm-relay-status-*`, `pm-relay-pending-line`, `pm-relay-ack-btn`, `pm-task-decision-*`, `pm-send-approve-*`, `pm-send-deny-*`, `pm-draft-attachments`) | `pmWorkTasks` 행이나 PM 메시지 링크 클릭, 또는 직접 URL 진입. | 가운데 대화만 전환하고 상단 `PM 대화`(실제 새 PM 답이 있을 때만 `+N`) 복귀 버튼·`⋯`(`멈추기`/`이어 가기`, `§54.7`)·할 일(`완료`/`진행`/`대기`)·직전 대화·기존 `.compose`/`.phonewrite` 입력창(추가·모델·마이크·원형 전송)을 표시한다. 직접 요청은 `PM에게 전달 대기`(허위 `읽음` 0건)로 남기고 이전 승인 카드를 숨긴다. 시안의 `다음 PM 응답 보기`는 예시 답변을 추가한다. `PM 응답에 포함`은 해당 지시가 포함된 예시에서만 보인다. 실제 수신·반영을 추측하지 않는다. 할 일은 담당 세션에 구조화된 목록이 있을 때만 세며 작업 완료와 구분한다. 발송 승인/거절은 계정·받는 곳·제목·본문 원문을 확인한 뒤 매건 별도로 처리한다. 한글 IME 조합 중 전송 금지, 휴대폰 `Enter` 줄바꿈, PM·작업별 초안과 첨부 분리를 유지한다. |
| PM 작업 결과와 근거 확인 (`#4782` · `#4781`) | `pmWorkTasks` / `pmWorkTaskDetail` (`pmDemo=results`, 진입: `docs/design/nara/Nara-설정-비교.html?screen=pmWorkTasks&platform=mac\|web\|phone&layout=b\|a&pmDemo=results`, 시안 전용 ID: `pm-results-overview`, `pm-results-summary-card`, `pm-results-overall-gate`, `pm-results-totals`, `pm-results-total-*`, `pm-results-task-list`, `pm-result-row-*`, `pm-result-detail-*`, `pm-result-outcome-*`, `pm-result-delivery-*`, `pm-result-retry-*`, `pm-result-open-*`, `pm-result-reset-btn`) | 승인된 계획 4개 필수 작업(`앱 수정`, `포스터 시안`, `광고 문구`, `게시 준비`). 초기값은 `필수 4 = 성공 1 + 실패 1 + 보류 1 + 누락 1`이며 `pmReset=1`로 초기화한다. | 기존 `.rail`·`.naraPmCard`·`.compose`/`.phonewrite`를 재사용하고 새 모달 구분선과 `X` 닫기를 두지 않는다(`#4805`). 전달 상태(`미전달`·`전달 성공`·`실패`·`관측 불가`), 확인 수준(`미전달`·`읽기 미확인`·`관측 불가`), 스킬 조회(지원함·선택형 미지원·확인 불가)와 결과 제출(지원함·결과 제출 불가), 실행 결과를 분리해 표시한다. 코드 작업은 `run.done`, 비개발 작업은 사람 선택·승인으로 구분하고 결과 없음·미검증 요약은 전체 완료로 세지 않는다. 다음 조치는 바로 표시한다. 폭 448 미만은 ‘근거 보기’를 누르면 펼친다. 열린 기록에는 받은 출처·버전·바이트 수·사유 코드·방식을 보여 준다. 민감한 경로·원문·추론은 노출하지 않는다. 실패 1건(`앱 수정`)만 `다시 시도`로 시도 번호를 올리고 이전 시도 성공을 재사용하지 않으며 `sessionStorage`로 새로고침 뒤 최신 기록(`필수 4 = 성공 1 + 실패 0 + 보류 2 + 누락 1`)을 유지한다. |

### 13.33 메시지 복사·답변 메뉴·선택 구절 인용 및 사이드 채팅 (`#4275` A안 승인, 2026-12-31)

시안 모듈: [message-actions.js](../design/nara/message-actions.js) · [message-actions.css](../design/nara/message-actions.css) · [PARTS.md](../design/nara/PARTS.md#글-msg) · [모바일 복사](../design/nara/Nara-설정-비교.html?screen=jump&platform=phone&layout=b&theme=light&size=390x844&attachDemo=1) · [넓은 화면 선택·인용](../design/nara/Nara-설정-비교.html?screen=action949&platform=mac&layout=b&theme=light&size=1440x900&quotePopover=1&attachDemo=1) · [#4275](https://github.com/chonamdoo/agentflow-desk/issues/4275)

모바일은 보낸 본문만 복사한다. 대화 바로가기는 가로와 세로 모두 숨기며 원래 북마크는 보존한다.

| 화면·기능 | 시안 전용 경로 · ID | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 모바일 보낸 메시지 복사 | 시안 전용 ID: `sent-msg-copy-btn`, `nara-msg-attachments`, `nara-toast` (제품 셀렉터 미부여) | iOS·Android·모바일 웹의 보낸 메시지(첨부+본문 예시 포함: `&attachDemo=1`) | 보낸 메시지 말풍선 바로 밑 오른쪽에 작은 회색 윤곽 문서 겹침 아이콘(`NaraIcons.icon("copy", 14)`)을 둔다. 두 상태 모두 배경색·테두리·그림자·원형·클릭 잔상이 없고 터치 영역은 iOS·웹 44×44px / Android 48×48px이며 키보드 `:focus-visible`만 유지한다. 첨부+본문 메시지는 고른 메시지 **본문만** 복사한다. `navigator.clipboard.writeText`가 실제 성공할 때만 같은 자리가 회색 윤곽 체크(`ok`, 14px)와 입력창 위 `복사했어요.` 토스트로 바뀐다. 권한 거절·미지원 시 체크 없이 오류 토스트(`role="alert"`)를 보인다. 원문 전역 변수는 두지 않는다. |
| 답변 중복 줄 제거·공통 메뉴 보존 | 시안 전용 ID: `answer-context-menu` (공용 `.naraPopupMenu` 재사용, 제품 셀렉터 미부여) | 웹·Mac·iOS·Android 대화의 어시스턴트 답변 | 답변마다 어시스턴트 옆 복사·더 보기(`.mm`) 중복 줄을 제거한다. 메뉴는 `이어서 하기`(이어 묻기·사이드 채팅에서 질문·새 작업)와 `복사하기`(선택 영역 복사·답변 복사·Markdown·JSON)로 중복 없이 구성하며 `봇` 묶음은 봇 대화(`botContext=1`)에서만 노출한다. 길게 누르기(450ms)·우클릭·화면 읽기(`aria-haspopup="menu"`, `aria-label`)·키보드(`Shift+F10`/`ContextMenu`)로 열고 `Esc`/배경 클릭 시 연 답변으로 초점이 돌아온다. |
| 선택 구절 팝오버 `[인용 \| 사이드 채팅에서 질문]` | 시안 전용 ID: `nara-selection-popover`, `nara-sel-quote`, `nara-sel-side-chat`, `nara-composer-quote`, `nara-side-chat-panel`, `nara-side-chat-quote`, `nara-side-chat-input` (제품 셀렉터 미부여) | 웹·Mac 답변 글자를 드래그해 선택(모바일은 OS 선택 후 같은 동작; 시안 재현: `&quotePopover=1&attachDemo=1`) | 선택 구절 가까이 작은 공통 팝오버 `[인용 \| 사이드 채팅에서 질문]`을 표시하고 열려 있던 질문 눈금 미리보기(`.questionPeek`)를 닫는다. `인용`은 선택한 구절만 주 대화 입력창에 인용 칩으로 넣고, `사이드 채팅에서 질문`은 공용 대화 입력(`[data-part="input"]`)을 쓰는 사이드 채팅에 선택 구절만 담는다(시안은 네트워크 전송 금지). 주 대화의 기존 초안과 첨부 파일(`기존_첨부.md`)을 보존하고 닫으면 초점을 복원한다. |
| 대화 바로가기 숨김·유지 경계 | 시안 경로: `screen=jump&platform=phone`, `screen=action949&platform=mac&size=1280x820`, `screen=action949&platform=mac&size=1440x900&touchOnly=1`, `screen=action949&platform=mac&size=1440x900&turns=1` | 모바일 전체, 터치 전용, 좁은 Mac·웹(`W < 792px` 또는 `H < 122px`), 질문 0~1개 vs 넓은 Mac·웹(`W ≥ 792px`, `H ≥ 122px`, 질문 2개 이상) | 모바일·터치 전용·좁은 Mac·웹·질문 0~1개는 눈금/목록/버튼/시트/상단 빈 공간이 모두 0px이다(`맨 아래로`·기기·작업·북마크 데이터 보존). 넓은 Mac·웹은 본문 왼쪽에만 눈금 레일을 표시하며 봇·그룹(`room=1`)·세션이 동일하게 동작한다. 시안은 대화 본문 크기로 판단한다. 터치 전용 환경을 제외하고 본문 너비 792px 이상, 높이 122px 이상, 질문 두 개 이상일 때만 보인다. 숨긴 눈금은 키보드 초점과 클릭 대상에서 빠진다. |

### 13.34 설정 4개 화면 승인 시안 (2026-12-31 04:18 KST, `#4725` · `#4726` · `#4727` · `#4729` · `#4730` · `#4743`)

소유자 승인(2026-12-31 04:18 KST, 설정 4개 화면 A안 및 `#4743` 신규 설치 기본값). 기존 설정 갤러리 경로([화면과 언어 Mac](../design/nara/Nara-설정-비교.html?screen=look&platform=mac&layout=b)·[웹](../design/nara/Nara-설정-비교.html?screen=look&platform=web&layout=b&size=1100x800), [업데이트 Mac](../design/nara/Nara-설정-비교.html?screen=updates&platform=mac&layout=b)·[웹](../design/nara/Nara-설정-비교.html?screen=updates&platform=web&layout=b&size=1100x800), [알림 Mac](../design/nara/Nara-설정-비교.html?screen=noti&platform=mac&layout=b)·[웹](../design/nara/Nara-설정-비교.html?screen=noti&platform=web&layout=b&size=1100x800), [대화 Mac](../design/nara/Nara-설정-비교.html?screen=conversation&platform=mac&layout=b)·[웹](../design/nara/Nara-설정-비교.html?screen=conversation&platform=web&layout=b&size=1100x800), [작업 흐름 Mac](../design/nara/Nara-설정-비교.html?screen=jobs&platform=mac&layout=b)·[웹](../design/nara/Nara-설정-비교.html?screen=jobs&platform=web&layout=b&size=1100x800), [서버와 기기](../design/nara/Nara-설정-비교.html?screen=server&platform=mac&layout=b))와 공용 부품(`.config`, `.settingsnav`, `.setpage`, `.row`, `.segment`, `.select`, `.switch`, `.netline`, `.releaseCenter`)만 사용한다. 예외·복귀 상태는 `?state=edge`로 확인한다. 제품·서버 반영은 후속 구현 PR에서 진행한다.

- **1. 화면과 언어 (`look`, `#4726`)**: `표시 언어`는 ‘같은 서버의 Mac·웹 메뉴와 봇·그룹방의 기본 답변에 적용돼요. 받아쓰기 언어는 그대로예요.’로 안내한다. 저장 거절 시 새로고침 없이 선택 버튼·문서 언어를 마지막 확정값(`한국어`)으로 복구하고 실패 안내와 `다시 시도`를 표시한다.
- **2. 업데이트 (`updates`·`server`·`jobs`·`action704`, `#4727`)**: `updates.mode` 3값(`끄기`·`알림 받기`·`버전 확인`)은 `업데이트` 화면 한 곳에서만 편집하고 기존 `auto`·`notify`를 보존한다. 다른 위치(`작업 흐름`, `서버와 기기`, `action704`)에는 현재 값과 `업데이트` 화면 이동 링크만 둔다. 확인 실패·미지원·직접 관리는 `최신`으로 보이지 않으며 실제 설치는 실행하지 않는다.
- **3. 알림 (`noti`, `#4725`·`#4743`)**: `웹 알림 채널`(Mac에서는 `웹 알림` · 이 서버에 연결한 웹에서만 적용)과 웹·모바일 공통 `알림 받을 항목`(`확인 필요`·`실패`·`팩토리 활동`·`자동화`, 기존 4키 유지)을 평면 행으로 구분한다. 승인·질문은 분류를 꺼도 확인 대기로 남으며, 전달 권한·기기 채널과 구분하고 실제 발송을 보장하지 않는다. Mac 분류 저장 실패 시 방금 바꾼 항목만 되돌린다. 웹은 활성 창 앱 안 우선·비활성 창 시스템 알림 성공 시 앱 안 미중복·차단 시 앱 안 대체·알림음 사건당 1회·권한과 테스트는 현재 브라우저 기준으로 안내한다. **신규 설치 기본값(`#4743` 승인)**: 신규 설치만 웹 앱 안 알림 켬·시스템 알림 끔·알림음 끔을 적용하며, 기존 저장값과 같은 서버에 새 기기를 추가할 때 기존 선택은 보존한다.
- **4. 대화와 작업 (`conversation`·`jobs`, `#4729`·`#4730`)**: `대화` 화면의 `자동 재시도`(`다시 시도하고 작업 이어가기` + `한도가 풀린 뒤`)는 **현행 서버의 단일 스위치(`sessions.autoRetry`)**용 안내이며, 일시 오류 재시도와 한도 후 자동 재개를 분리하는 `#4737` 지원 이후는 별도 시안으로 구분한다. `작업 흐름` 화면의 `작업 폴더`는 `대화를 보관하거나 영구 삭제할 때`(변경 없는 앱 생성 폴더 즉시 정리 가능, 7일 보존 미보장)와 `보관한 작업 폴더 다시 정리`(끄면 기간 정리만 중지, 기본 켬·7일·1~365일·보관 대화 마지막 갱신일 기준, 사용 중·변경 폴더 보존, 대화 복구≠폴더 복원)를 구분한다. 작업 폴더 삭제 권한·안전 검사와 게시·메일 승인 조건은 변경하지 않는다.

### 13.35 설정에서 확인하는 동작 8종 (2026-12-31 승인)

아래 화면은 공통 설정과 대화 부품을 사용한다. 이 절은 승인된 배치와 문구를 다룬다. 실제 권한 변경, 작업 재개, 외부 발송과 분기는 실행하지 않는다. 한도 해제 후 동작은 분리된 정책을 지원하는 경우를 보여 준다. 기존 단일 설정은 §13.34에서 확인한다.

| 화면·기능 | 시안 전용 경로 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 실행 권한과 적용 범위 (#4728) | `screen=permissionScope` | 설정이나 대화의 예시를 연다. | 선택한 권한과 실제 허용 범위를 비교하고 프로젝트 예외를 지운 뒤 상속된 설정을 확인한다. |
| 한도가 풀린 뒤의 동작 (#4740) | `screen=limitPolicy` | 설정이나 대화의 예시를 연다. | 일시 오류 재시도와 한도 해제 뒤 동작을 따로 고른다. 이번 예약만 취소해도 다음 동작 설정은 남는다. |
| 다음 질문과 추가 요청 (#4745) | `screen=suggestFollowup` | 설정이나 대화의 예시를 연다. | 질문 제안이 생기는 조건과 추가 요청을 확인한다. 기본 동작으로 초안만 채우고 직접 보낼 때까지 기다린다. |
| 답변 읽기와 정지 (#4746) | `screen=readReply` | 설정이나 대화의 예시를 연다. | 읽어 줄 답변과 처리 위치를 확인하고 읽기와 정지를 전환한다. 시안에서 음성이나 본문을 외부로 보내지 않는다. |
| 대화를 분기하기 전 확인 (#4747) | `screen=forkConfirm` | 설정이나 대화의 예시를 연다. | 기준 커밋과 작업 폴더, 포함할 변경을 확인하고 취소한다. 시안에서 브랜치와 작업 폴더를 만들지 않는다. |
| 앱과 서버 버전 및 기기 연결 (#4748) | `screen=aboutVersions` | 설정이나 대화의 예시를 연다. | 앱과 서버, 명령줄 도구의 버전을 따로 확인하고 기존 연결 설정을 열고 돌아온다. |
| 오픈소스 고지와 개인정보 (#4749) | `screen=aboutHelp` | 설정이나 대화의 예시를 연다. | 현재 배포본에 맞는 고지와 개인정보 안내를 확인한다. 버전을 확인할 수 없을 때는 일치한다고 표시하지 않는다. |
| 남은 한도와 초기화 시각 (#4750) | `screen=usageTime` | 설정이나 대화의 예시를 연다. | 사용량과 남은 양을 대조하고 날짜와 시간대를 확인한다. 오래된 기록과 값이 없을 때를 0%와 구분한다. |

### 13.36 계정 이름 입력과 모델 선택 (#4849)

시안은 `Nara-설정-비교.html?screen=accountBadge`에서 연다. `platform=mac`, `web`, `phone`과 밝은 테마·어두운 테마를 지원한다. 휴대폰은 `layout=b`로 iPhone, `layout=a`로 Android, `device=web`으로 모바일 웹을 확인한다. 시안에는 예시 이름만 사용한다.

공통 입력창의 `data-part="input"`과 제공자 아이콘을 쓴다. 사용 중인 계정은 제공자와 계정 키를 함께 대조한다. 한 계정은 배지 없이 표시한다. 여러 계정이면 첫 글자나 영문 두 글자를 아이콘 오른쪽 아래에 붙인다. 약자가 겹치면 계정 키 순으로 번호를 붙인다. 전체 이름은 선택기와 읽기 이름에서 확인한다. 이메일과 경로, 로그인 정보는 표시하지 않는다.

명시적 서버 기본 로그인과 계정 미확인은 구분한다. 같은 제공자 세션에서 `accountId` 없이 `hostLoginInUse === true`이거나 이전 버전의 `accountId`가 정확히 `default:<같은 제공자 ID>`인 경우에만 `서버 기본 로그인`(영문 `Server default login`)으로 표시한다. 서로 다른 제공자, 등록 계정 ID, 그 외 불명 상황은 추정하지 않는다. 시스템 전용 표시 `@`는 숫자·문자 별칭과 겹치지 않는다. 같은 제공자의 등록 계정이 하나라도 있고 서버 기본 로그인으로 대화 중이면 입력창에 `@`를 표시하고 선택기·접근성에 `서버 기본 로그인`을 명시한다. 같은 제공자에 등록 계정이 없는 기본 로그인만의 상황이나 등록 계정 한 개만 사용 중이면 기존 단일 배치를 유지한다. `서버 기본 로그인`은 표시에 한정하며 선택 가능한 새 가상 계정이나 권한 추가, 등록·전환 정책 변경을 하지 않고 ‘프로젝트 기본 계정’과 의미를 섞지 않는다. 미확인은 `?` 규칙을 유지하며 서버 확인 전에는 추론하지 않고 이후 실제 세션 갱신을 기다린다.

| 화면·시나리오 | 시안 전용 경로 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| 계정마다 다른 아이콘과 모델 선택 (#4849) | `screen=accountBadge&acctCase=multi&acctOpen=1` | 입력창에 작성 중인 글이 있다. | `nara-acct-rail-codex-co-1`과 `nara-acct-rail-claude-cl-2`를 차례로 고른다. ‘사용 중’은 그대로이고 `nara-acct-preview-status`에 적용할 모델과 계정이 나온다. 취소·닫기·Escape는 현재 계정과 초안을 유지한다. `nara-acct-apply`를 누르면 입력창의 배지와 읽기 이름이 갱신된다. |
| 단일 계정과 약자 충돌 (#4849) | `screen=accountBadge&acctCase=collision` | ‘이름 겹침’을 선택한다. | `nara-acct-trigger`를 열면 업무-모바일개발팀과 업무-결제정산팀에 각각 업1·업2가 보인다. ‘한 계정’에서는 `nara-acct-corner-badge`가 없다. |
| 계정 미확인 (#4849) | `screen=accountBadge&acctCase=unknown&acctOpen=1` | 현재 계정을 확인할 수 없다. | `nara-acct-current-summary`에 계정 미확인과 물음표가 보인다. 사용할 계정을 직접 고를 때까지 적용할 수 없다. |
| 서버 기본 로그인 구분 (#4849) | `screen=accountBadge&acctCase=host&acctOpen=1`, `acctCase=hostLegacy&acctOpen=1` | 등록 계정이 있고 같은 제공자의 세션에서 `accountId` 없이 `hostLoginInUse === true`이거나 이전 버전의 `accountId`가 정확히 `default:<같은 제공자 ID>`다. | 입력창과 `nara-acct-current-summary`에 `@`(`data-badge-kind="host"`)와 ‘서버 기본 로그인’이 보인다. 왼쪽 목록에는 실제 등록 계정만 있고 가상 계정은 없다. `nara-acct-host-notice`가 ‘프로젝트 기본 계정’과 별개임을 안내한다. 같은 제공자의 등록 계정 이름을 보여 준다. 모델만 바꿀 때도 `nara-acct-apply`가 활성화되며 서버 기본 로그인을 유지한다. 취소·닫기·Escape는 변경을 버린다. |
| 서버 기본 로그인 단독 · 단일 배치 (#4849) | `screen=accountBadge&acctCase=hostSingle` | 모든 제공자에 등록 계정이 없는 기본 로그인만의 상황이다. | 입력창은 기존 단일 배치를 유지하며 `nara-acct-corner-badge`가 없다. `title`·`aria-label`과 선택기 `nara-acct-current-summary`는 제공자와 모델만 읽어 준다. ‘서버 기본 로그인’ 문구와 안내는 숨긴다. 계정 목록에 `nara-acct-empty-rail`이 보이고 현재 로그인으로 모델을 바꿀 수 있다. |
| 새 계정 이름 필수 (#4849) | `screen=accountBadge&acctOpen=add` | `nara-acct-add`로 열거나 첫 계정을 등록한다. | `nara-acct-name`은 처음에 비어 있다. 공백, 자동 번호, 같은 서비스의 중복 이름은 거부한다. 14자 이내의 유효한 이름을 직접 입력하면 추가할 수 있다. 추가한 계정을 고른 뒤 적용 전에는 기존 계정이 유지된다. 기존 계정의 재로그인은 이름을 다시 묻지 않는다. |

### 13.37 받아쓰기 위치·한국어 경고(#4731)와 알림 분류 요약(#4742) 시안

시안 경로: [말하기 Mac](../design/nara/Nara-설정-비교.html?screen=voiceSettings&platform=mac&layout=b) · [말하기 웹](../design/nara/Nara-설정-비교.html?screen=voiceSettings&platform=web&layout=b&size=1100x800) · [말하기 웹 한국어+base.en](../design/nara/Nara-설정-비교.html?screen=voiceSettings&platform=web&layout=b&size=1100x800&state=edge) · [마이크 전 안내](../design/nara/Nara-설정-비교.html?screen=listen&platform=web&layout=b) · [알림 Mac](../design/nara/Nara-설정-비교.html?screen=noti&platform=mac&layout=b) · [알림 웹](../design/nara/Nara-설정-비교.html?screen=noti&platform=web&layout=b&size=1100x800) · [알림 거절·차단](../design/nara/Nara-설정-비교.html?screen=noti&platform=web&layout=b&size=1100x800&state=edge). 기존 공용 부품(`.netline`, `.netline.cached`, `.netline.isError`, `.row`, `.rowControls`, `.segment`, `.select`, `.switch`, `.soft`)만 재사용한다. 자동 다운로드, 실제 권한 변경, 유료 호출과 외부 전송은 하지 않는다. 이 절은 [§13.34](#1334-설정-4개-화면-승인-시안-2026-12-31-0418-kst-4725--4726--4727--4729--4730--4743)의 `screen=noti`(기존 4분류 평면 행)를 5분류와 파생 요약 선택으로 확장하며, [§13.35](#1335-설정에서-확인하는-동작-8종-2026-12-31-승인) `#4746`과 `#4653`·`#4289` 범위는 건드리지 않는다.

| 화면·시나리오 | 시안 전용 경로 | 사전 조건 | 조작과 확인할 결과 |
| --- | --- | --- | --- |
| Mac 기기 내 도우미와 서버 설정 분리 (#4731) | `screen=voiceSettings&platform=mac&layout=b` | Mac 설정의 `말하기` 화면을 연다. | 상단 `이 Mac 받아쓰기 (기기 내 도우미)`(`Dictation.swift` · `SFSpeechRecognizer(locale: .current)` · `requiresOnDeviceRecognition = true`)는 이 Mac 안에서만 처리하고 시스템 언어를 따른다. 하단 `웹 · 서버에 저장되는 받아쓰기 설정`은 연결한 서버에 저장되는 값으로 구분한다. |
| 녹음 전 처리 위치 4종과 한국어+`base.en` 경고 (#4731) | `screen=voiceSettings&platform=web&layout=b&size=1100x800&state=edge` · `screen=listen&platform=web&layout=b` | 연결 서버의 기본 모델이 `base.en`(영어 전용)이고 언어가 `한국어 (ko)`다. | `voiceSettings`는 웹 기본 엔진 `browser`를 유지하고, 마이크를 켜기 전에 이 Mac·브라우저 음성 기능(기기 내 전용 미보장)·연결한 서버(로컬 Whisper)·외부 제공자(OpenAI·ElevenLabs)를 구분한다. `listen` 권한 화면은 Mac(기기 내 도우미)·웹(선택 엔진 기준, 기본 `browser`)·Android(기기 또는 연결 음성 서비스)·iOS(기기 내 전용 미설정)를 구분한다. 평소에는 입력창 아래에 처리 위치나 빈 줄을 두지 않는다. Android와 iOS는 마이크와 ＋ 메뉴에서 처음 녹음하기 전에만 같은 확인창을 연다. 취소하면 다시 묻고 시작을 고르면 다음부터 바로 권한을 확인한다. ＋ 메뉴와 설정에 처리 위치를 남긴다. 한국어+`base.en` 조합에서는 녹음 전 경고 배너를 보이고, 설치된 다국어 모델(`base`)을 수동 선택으로만 안내한다(자동 교체·자동 다운로드·유료 호출 0건). 기본 언어 `자동(auto)`과 기존 설치를 보존한다. |
| 호스트 전환·보존·늦은 인식문 폐기 (#4731) | `screen=voiceSettings&platform=web&layout=b&size=1100x800` | `이 Mac 서버`와 `원격 작업 서버`를 전환하거나 예외 확인 버튼을 누른다. | 서버를 바꾸면 처리 대상·설치 모델·사용 가능 상태를 새로 표시한다. 미설치 로컬 모델을 고르면 `모델 미설치 · 사용 불가`로 표시한다. 사용 불가·권한 거부·다운로드 취소에도 기존 모델을 보존하고 외부 제공자로 전환하지 않는다. 대화 이동·계정 철회 뒤 도착한 늦은 인식문은 이전 대화나 새 초안에 넣지 않는다. 실제 한국어 정확도는 별도 미확인으로 구분한다. |
| `전체`·`확인 필요`·`직접 선택` 파생 요약과 바꾼 키만 저장 (#4742) | `screen=noti&platform=web&layout=b&size=1100x800` · `screen=noti&platform=mac&layout=b` | `알림 받을 항목`의 요약 선택과 세부 분류 스위치를 조작한다. | 요약 선택은 실제 분류 불리언에서 파생하며 별도 요약 키를 저장하지 않는다. 세부 분류가 하나라도 달라지면 즉시 `직접 선택`으로 바뀌고 다시 열어도 같다. Mac과 웹은 바꾼 키만 `PATCH /api/settings`로 보내 다른 화면의 수정을 보존한다. 예외로 5분류 서버에서 요약 선택으로 `needs_you`가 바뀌고 `needs_you`와 `turn_completed`의 목표값이 다르면, 서버의 `needs_you` 폴백으로 일반 완료 알림이 따라 켜지지 않도록 목표 `turn_completed` 값을 함께 보낸다. 저장 거절(`?state=edge`) 시 마지막 확정값을 유지한다. |
| 신규 서버(5분류)·구형 서버(4분류)와 설치 기준 (#4742) | `screen=noti&platform=web&layout=b&size=1100x800` | 서버 지원 범위(`신규 서버 (5분류)` / `구형 서버 (4분류)`)를 전환한다. | `capabilities.items["notifications.turn_completed_category"]`가 켜진 신규 서버만 `일반 대화 완료`(`turn_completed`)를 표시한다. 구형 서버에는 지원하는 4분류만 보여 준다. 신규 설치는 `turn_completed` 끔·웹 앱 안 알림만 켬(`toasts=true`, `browser=false`, `sound=false`)이고, 기존·불명 설치에는 신규 기본을 적용하지 않는다. |
| Mac·웹 채널 구분과 항상 대기 유지 (#4742) | `screen=noti&platform=mac&layout=b` · `screen=noti&platform=web&layout=b&size=1100x800&state=edge` | 모든 채널 또는 모든 분류를 끄고 Mac과 웹 화면을 대조한다. | Mac에서는 제목 `웹 알림`과 하단 설명 `이 서버에 연결한 웹에서만 적용돼요.`로 표시하며 웹 설정이 Mac 시스템 알림을 제어한다고 표시하지 않는다. 전달 권한이 있을 때 5분류 서버에서 `확인 필요`를 고르면 일반 성공 알림은 0건, 승인·질문은 각 대기 1건, 실패는 해당 채널 1건이다. 구형 4분류 서버에서는 일반 대화 완료도 `needs_you`에 포함된다. 모든 채널·분류를 꺼도 승인·질문 대기는 남고 승인 전 실행은 0건이다. |

**#4742 분류 구성표 (별도 저장 요약 키 없음 · 근거: `mobile_push_events.rs:863`, `af-desk-db-base/src/settings.rs:32`)**

- `needs_you` (확인 필요): 전체 `켬` · 확인 필요 `켬` · 신규 설치 기본값 `켬` · 구형 서버 `지원`
- `failure` (실패): 전체 `켬` · 확인 필요 `켬` · 신규 설치 기본값 `켬` · 구형 서버 `지원`
- `turn_completed` (일반 대화 완료): 전체 `켬` · 확인 필요 `끔` · 신규 설치 기본값 `끔`(기존·불명은 `needs_you` 유지) · 구형 서버 `미지원`(숨김, 완료가 `needs_you`에 포함)
- `factory` (팩토리 활동): 전체 `켬` · 확인 필요 `끔` · 신규 설치 기본값 `끔` · 구형 서버 `지원`
- `automation` (자동화): 전체 `켬` · 확인 필요 `끔` · 신규 설치 기본값 `켬`(`turn_completed`와 분리) · 구형 서버 `지원`
- `직접 선택`: 위 두 조합(`전체`·`확인 필요`)과 하나라도 다를 때 파생 표시하며 별도 요약 키를 저장하지 않는다.

- **항상 대기 (`always = true`)**: `session.tool_approval.requested`, `approval`, `spec_approval`, `question`은 분류·채널을 꺼도 확인함에 대기로 남고 승인 전 실행은 0건이다.
- **자동화 분류와 예외**: `started_by == "automation"` 또는 자동화 실행 세션의 완료는 `turn_completed`가 아니라 `automation`으로 분류한다. `interrupted == true`, 보관 세션, `af_bound`, `pm`/`orchestrator` 시작, 추가 작업 진행 중(`running`/`starting`/`queued`)은 완료 알림을 보내지 않는다. `attach_needs_interactive`, 예산 보류(`item_budget`), 한도 초기화(`limit_reset`)는 비차단 확인함 항목으로 처리한다.
- **현행 신규 설치 요약 상태**: 현행 서버 신규 설치 기본값(`needs_you=켬`, `failure=켬`, `turn_completed=끔`, `factory=끔`, `automation=켬`)은 `automation`이 켜져 있어 `전체`·`확인 필요`가 아닌 `직접 선택`으로 표시한다.
- **피처맵 원본 · 검사 안내**: `docs/qa/desk-feature-map.md`, `docs/design/nara/Nara-피처맵.html`, `docs/design/nara/Nara-설정-비교.html`은 별도 생성기 없이 원본을 직접 편집한다. 주 담당 검증 명령: `node docs/design/nara/check.mjs`, `node docs/design/nara/check-feature-links.mjs focused noti`, `node docs/design/nara/check-feature-links.mjs focused voiceSettings`, `node docs/design/nara/check-feature-links.mjs focused listen`.

### 13.38 설정·대화·봇·파일 보기의 빠진 조작 (Web)

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 정보 · 다른 설정으로 이동 | `testid:about-go-updates`, `testid:about-go-privacy`, `testid:about-go-setup`, `testid:about-go-safety` | `/settings/about`(`about-settings.tsx`) | 각 행의 ‘열기’를 누른다. 업데이트는 `/settings/updates`, 개인정보는 `/settings/privacy`, 초기 설정은 `/setup`, 안전·진단은 `/incidents`로 이동한다. 이동만으로 설정은 바뀌지 않는다. |
| 정보 · 기기 연결 요청 | `testid:about-go-pairing`, `testid:about-pairing-open-settings`, `testid:about-subview-back` | `/settings/about` | ‘열기’를 누르면 같은 화면에서 연결 요청 목록으로 바뀌고 제목에 초점이 간다. ‘기기 · 업데이트 열기’는 `/settings/updates`로 이동한다. ‘정보로 돌아가기’는 처음 화면으로 돌아간다. |
| 정보 · 오픈소스 고지 | `testid:about-open-notices`, `testid:about-notice-search`, `testid:about-notice-clear`, `testid:about-notice-mode-list`, `testid:about-notice-mode-raw`, `testid:about-notice-load-more` | `/settings/about`. 지우기는 검색어가 있을 때, 더 보기는 50건보다 많이 남았을 때만 보인다. | 고지를 열고 패키지 이름·버전·라이선스로 찾는다. 목록과 원문을 바꿔도 검색어는 유지된다. ‘더 보기’는 50건씩 더 보여 준다. 진단 복사나 외부 전송은 일어나지 않는다. |
| 개인정보 · 관련 화면 | `testid:privacy-go-about`, `testid:privacy-go-incidents` | `/settings/privacy`(`privacy-settings.tsx`) | ‘정보 · 오픈소스 고지’는 `/settings/about`, ‘안전·진단’은 `/incidents`로 이동한다. |
| 개인정보 · 진단 복사 확인 | `testid:privacy-diagnostics-copy-confirm`, `testid:privacy-diagnostics-copy-cancel` | 진단 미리보기를 펼치고 `testid:privacy-diagnostics-copy-btn`을 누른 상태 | ‘복사 확인’을 눌러야 미리보기 내용이 클립보드에 들어간다. ‘취소’는 클립보드를 바꾸지 않고 취소했다고 알린다. 두 경우 모두 외부로 전송하지 않는다. |
| 권한 범위 대상 | `testid:permission-scope-project-select`, `testid:permission-scope-session-select`, `testid:permission-scope-pm-project-select`, `testid:permission-scope-automation-select` | 권한 범위 설정(`permission-scope.tsx`)에서 범위를 고른 상태. 고를 대상이 없으면 보이지 않는다. | 프로젝트, 대화, PM, 무인 실행 중 고른 범위의 대상을 바꾼다. 아래에 그 대상의 권한이 나온다. PM은 ‘프로젝트 없음’을, 무인 실행은 기본 경로를 고를 수 있다. |
| 사용 한도 · 일시 오류 재시도 | `testid:limit-policy-transient-switch`, `testid:limit-policy-legacy-switch` | `limit-resume-settings.tsx`. 한도 뒤 이어 하기 방식을 따로 지원하는 서버는 앞의 스위치를, 지원이 확인되지 않은 서버는 뒤의 스위치를 보여 준다. | 스위치를 바꾸면 `sessions.autoRetry`를 저장한다. 앞의 스위치를 꺼도 한도 뒤 이어 하기 방식은 유지된다. 저장에 실패하면 오류 문구가 보인다. |
| 알림 · 저장 다시 시도 | `testid:notifications-retry-btn` | 알림 분류 저장이 실패했고 다시 보낼 변경이 남아 있는 상태(`sections-media.tsx`) | ‘다시 시도’를 누르면 실패한 변경만 다시 저장한다. 저장 중에는 비활성이다. |
| 사용 한도 카드 · 예약 | `testid:usage-limit-cancel-reservation`, `testid:usage-limit-change-reservation` | 한도로 멈춘 대화에 자동 이어 하기나 알림이 예약된 상태(`usage-limit-reservation.tsx`). 서버가 지원하는 동작만 보인다. | ‘이번 예약만 취소’나 ‘이번 알림만 취소’는 이 대화의 예약만 없앤다. 바꾸기는 자동 실행과 알림만 사이를 오간다. 연결이 끊겼거나 처리 중이면 비활성이다. |
| 사용 한도 카드 · 예외 | `testid:usage-limit-stop-turn`, `testid:usage-limit-recheck`, `testid:usage-limit-open-inbox` | 예약한 실행이 이미 시작됐거나, 요청이 실패했거나, 브라우저 알림이 거부된 상태 | ‘실행 중단’은 지금 도는 턴을 멈춘다. ‘상태 다시 확인’은 대화 상태를 다시 읽고 예약은 바꾸지 않는다. ‘확인함 보기’는 `/inbox`로 이동한다. |
| 모델 선택기 · 계정 적용 | `testid:model-picker-account-apply`, `testid:model-picker-account-cancel` | 모델 선택기에서 다른 계정을 골라 둔 상태(`model-picker.tsx`) | ‘적용’을 눌러야 계정과 고른 모델이 바뀐다. 계정이 끊겼거나 바뀐 내용이 없으면 비활성이다. ‘취소’는 선택기를 닫고 현재 계정과 초안을 유지한다. 시안은 좁은 입력창에서 ＋로 연다. `acctOpen=1`에서 끊김(disconnected), 삭제(removed), 중지(paused), 다른 곳에서 변경(changed), 작업 중 잠금(busy), 오프라인(offline)을 구분한다. 이유와 다음 행동을 같이 보여 준다. 선택을 취소하면 원래 계정을 유지한다. |
| 대화 갈라내기 | `testid:fork-confirm-btn`, `testid:fork-cancel-btn`, `testid:fork-recheck-btn` | 갈라내기 확인 창(`fork-confirm-dialog.tsx`) | 미리보기가 준비되면 ‘새 대화로 갈라내기’를 누를 수 있다. 확인 전에는 새 대화가 생기지 않는다. 확인할 수 있는 실패면 그 자리에 ‘다시 확인’이 보이고 미리보기를 새로 읽는다. 취소는 처리 중에만 비활성이다. |
| 답변 소리 내어 읽기 | `testid:answer-read-aloud-stop` | 답변 읽기를 준비 중이거나 재생 중인 상태(`answer-read-aloud-menu.tsx`) | ‘읽기 정지’를 누르면 준비나 재생이 멈추고 버튼이 사라진다. |
| 산출물 목록으로 | `testid:artifacts-back-to-list` | 산출물 패널에서 파일 하나를 연 상태(`artifacts-panel.tsx`) | 버튼을 누르면 확대 보기를 닫고 산출물 목록으로 돌아간다. |
| 봇 대화에서 찾기 | `testid:bot-header-search-btn`, `testid:bot-header-search-input`, `testid:bot-header-search-prev`, `testid:bot-header-search-next`, `testid:bot-header-search-close` | 봇 대화 머리줄(`bot-message-search.tsx`). 이전·다음은 결과가 없으면 비활성이다. | 불러온 대화에서만 찾는다. `Enter`는 다음, `Shift+Enter`는 이전 결과로 이동한다. 닫기나 `Esc`는 검색어를 지운다. 결과로 이동하지 않았으면 원래 읽던 위치로 돌아간다. |
| 봇 메뉴 · 작업 보드 | `testid:bot-header-board-item` | 봇 대화 머리줄의 더 보기 메뉴(`bot-workspace.tsx`) | 항목에 작업 수가 보인다. 고르면 작업 보드 창이 열린다. |
| 봇 설정 패널 닫기 | `testid:inspector-close-btn` | 봇 설정 패널을 연 상태(`bot-workspace.tsx`) | 닫기를 누르면 패널이 닫히고 초점이 대화 머리줄로 돌아간다. |
| 봇 화면 스크롤 영역 | `testid:bots-content-scroll` | `/bots`에서 목록이나 대화를 연 상태(`bots.tsx`) | 목록이나 대화를 위아래로 넘긴다. 봇 대화에서 찾기를 닫을 때 이 영역의 위치를 되돌린다. |
| 파일 크게 보기 | `testid:file-viewer-expand`, `testid:file-viewer-restore`, `testid:file-viewer-expand-dialog` | 크게 볼 수 있는 파일을 연 상태(`file-viewer.tsx`) | 크게 보기를 누르면 같은 파일이 큰 창에 열린다. 되돌리기, `Esc`, 창 바깥 누르기로 닫으면 초점이 크게 보기 버튼으로 돌아간다. |
| SVG 확대와 축소 | `testid:file-viewer-svg-zoom-in`, `testid:file-viewer-svg-zoom-out`, `testid:file-viewer-svg-zoom-reset` | SVG 파일의 미리보기 | 한 단계씩 키우거나 줄인다. 가장 크거나 작으면 그 버튼이 비활성이다. 가운데 버튼은 100%로 되돌린다. |

추가 조작은 [§13.47](#1347-웹의-추가-조작과-작업-승인)을 함께 본다.
### 13.39 대화와 공통 부품의 상태·크기

경로가 있다는 사실과 동작 성공을 구분한다. 아래 결과는 검증할 조건이다. 실제 실행 여부는 [대조 기록](../design/nara/START.md)에서 확인한다.

| 확인할 일 | 식별자 또는 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 대화 안에서 모델 변경 인계 (#4314) | `screen=modelHandoff` | 이미 메시지를 보낸 대화에서 다른 제공자를 선택한다. | 대기 중 변경 취소, 전달 중 중복 차단, 완료 후 모델명, 실패 시 이전 모델과 오른쪽 글자형 다시 시도를 확인한다. 같은 제공자와 빈 대화는 인계를 생략한다. |
| 보낸 지시 시각과 복사 (#4275) | `screen=modelHandoff&handoff=ready` | 보낸 메시지와 아직 보내지 않은 초안이 있다. | 보낸 시각은 복사 아이콘 왼쪽에 시·분으로 표시한다. 복사 결과는 본문만 포함한다. 화면 폭과 모델이 바뀌어도 시각이 달라지지 않는다. |
| 사용량 임박과 소진 (#4314) | `screen=sidebarStatus&usageState=several` | 두 계정의 남은 양과 경고 기준을 바꾼다. | 정상·한 계정 임박·여러 계정 임박·소진·혼합·값 없음·알림 끔을 구분한다. 미확인 계정은 정상 수치로 세지 않는다. |
| 앱 업데이트와 CLI 업데이트 (#4727) | `screen=sidebarStatus&updateState=both` | 앱만, 도구만, 둘 다 또는 확인 실패를 재현한다. | 확인된 업데이트 점을 한 곳에만 표시한다. 설정 안에서는 업데이트 행으로 옮긴다. 제품별 버전·미루기와 휴대폰의 읽기 권한을 유지한다. |
| 반응형 창과 접히는 화면 (#4314) | `screen=modelHandoff&size=1180x820` | 초안과 선택이 있는 대화를 좁혔다가 펼친다. | 최소 Mac 400×380, 웹 500×288, 휴대폰 세로 320×480·가로 568×320부터 확인한다. 폭과 경첩에 따라 메뉴와 스레드를 접는다. 기기별 중복 화면을 만들지 않는다. |

### 13.40 시안 목록에만 있던 기능의 진입과 복귀

경로가 있다는 사실과 동작 성공을 구분한다. 아래 결과는 검증할 조건이다. 실제 실행 여부는 [대조 기록](../design/nara/START.md)에서 확인한다.

| 확인할 일 | 식별자 또는 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 사용량 조회 단위와 한도 임박 (#4750) | `screen=accountDaily` · `screen=byProvider` · `screen=cost` · `screen=warning` | 계정 하나와 제공자 전체의 사용량을 볼 수 있다. | 표시 범위를 바꿔도 같은 계정의 수치가 섞이지 않는다. 토큰 수와 비용, 남은 한도는 단위와 기준 시각을 따로 표시한다. |
| 같은 제공자의 여러 계정 (#4280) | `screen=agyMulti` · `screen=grokMulti` · `screen=customMulti` · `screen=duplicate` | 같은 제공자에 두 계정을 추가하고 이미 연결한 계정을 다시 고른다. | 새 계정과 중복 연결을 구분한다. 이전 선택을 유지한다. 전환 전후 사용량과 응답이 다른 계정에 붙지 않아야 한다. |
| 제공자 등록과 로그인 (#4282) | `screen=manualProvider` · `screen=providerCreated` · `screen=envDemo` · `screen=terminalLogin` | 제공자를 직접 추가하고 필요한 환경과 인증 방식을 확인한다. | 등록 완료와 로그인 완료가 구별된다. 비밀 값이 목록과 기록에 보이지 않는다. 공급자가 지원하는 로그인만 연다. |
| 휴대폰 메뉴와 설정 (#4285) | `screen=drawerEnd` · `screen=prefs` | 모바일 앱이나 모바일 웹에서 메뉴 끝으로 이동한다. | 사용량과 설정을 찾고 설정 하위 메뉴에서 뒤로 돌아온다. 네트워크와 기기 권한에 따라 가능한 항목만 조작한다. |
| 프로젝트와 확인함 (#4306) | `screen=project` · `screen=confirm` | 대화에서 하단 탭을 누른다. | 프로젝트와 확인함으로 이동한 뒤 대화로 돌아가면 처음 보던 대화와 초안이 유지된다. |
| 휴대폰의 연결 끊김 (#4276) | `screen=dropDrawer` · `screen=dropConfirm` · `screen=dropProject` · `screen=dropCatalog` | 메뉴·확인함·프로젝트·내 봇 중 하나를 열어 둔 상태에서 연결이 끊긴다. | 연결 안내는 한 곳에만 보인다. 마지막으로 본 내용과 초안을 유지하고 재연결 전에는 변경을 막는다. |
| 데스크톱 연결 끊김 (#4276) | `screen=dropLogin` · `screen=dropPanel` | 로그인 또는 작업 패널을 열어 둔 상태에서 연결이 끊긴다. | 인증 결과와 작업 상태를 추측하지 않는다. 연결 복구 뒤 같은 대상인지 확인하고 다시 시도한다. |
| 고정 대화와 설치된 봇 (#4275) | `screen=pinned` · `screen=botInstalled` | 고정 목록이나 내 봇에서 항목을 연다. | 프로젝트와 봇을 구별해 선택한 대화로 들어간다. 돌아와도 이전 선택과 같은 캐릭터를 표시한다. |
| 작업 파일과 결과 미리 보기 (#4275) | `screen=file` · `screen=reportView` | 대화의 스레드에서 파일 또는 결과를 선택한다. | 현재 작업의 자료와 출처가 보인다. 미리 보기를 닫으면 같은 작업의 목록으로 돌아온다. |
| 실행 상태와 리뷰 요청 (#4346) | `screen=mirrorAgents` · `screen=prView` | 진행 중인 작업의 미러 또는 리뷰 요청을 연다. | 같은 작업의 진행 상태와 리뷰 대상을 확인한다. 창을 좁혔다가 돌아와도 대화와 요청이 뒤섞이지 않는다. |
| 코드 리뷰 설정 (#4287) | `screen=review` | 설정에서 코드 리뷰를 연다. | 리뷰어와 최대 횟수 등 실제로 선택할 수 있는 항목을 확인한다. 읽기 전용인 계정에서는 승인이나 작성 동작을 허용하지 않는다. |
| 대화칸 승인 목록의 최대 높이 (#4275) | `screen=threadApprovals` · `approvals=1` · `approvals=4` · `readOnly=1` | 여러 승인 요청이 쌓인 채로 입력창을 연다. | 승인 영역은 대화칸 높이의 45%를 넘지 않는다. 목록만 스크롤하고 입력창과 처리 중인 요청을 유지한다. 보기 전용에는 상세 입력과 승인·거절 동작을 표시하지 않는다. |

### 13.41 입력창과 모델별 모드

[선택 기준·플랫폼별 근거](../design/nara/MODEL-MODES.md) · [모든 상태](../design/nara/design-system.html?part=modelModes) · 앱 실행 여부와 시안 확인 결과를 구분한다. 기존 모델 선택기의 실행 권한과 추론 강도는 §13.6에 유지한다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 입력창의 모델과 모드 | `screen=modelModes&modeCase=fast` · `screen=modelModes&modeCase=ultra` · `screen=modelModes&modeCase=fastOff` · `screen=modelModes&modeCase=ultraOff` | 대화에서 현재 모델을 확인한다. | 공식 입력창에서 사용 가능한 모드와 선택한 모드를 구분한다. 모바일 크기는 Ultracode를 보이지 않는다. 입력 폭이 부족하면 말하기부터, 다음은 계정 표시를 포함한 모델 선택을 ＋로 옮긴다. 지원하는 Fast는 모델 선택에서 확인한다. |
| 모델 검색과 지원 모드 | `screen=modelModes&modeCase=list` · `screen=modelModes&modeCase=basic` | 입력창에서 모델 선택을 연다. | 모델·제공자·모드 이름으로 찾는다. 현재 계정에서 선택할 수 있는 모드만 보여 준다. 빈 검색 결과와 지원하지 않는 모델을 구분한다. |
| 응답 속도와 이용 한도 | `screen=modelModes&modeCase=speed` · `screen=modelModes&modeCase=fastOff` | 추가 속도를 지원하는 모델에서 계정을 고른다. | 기본과 지원하는 속도 등급 중 하나만 고른다. 사용량이 늘 수 있다는 안내를 표시한다. 기본을 선택하면 이전 속도를 남기지 않는다. |
| Ultracode와 자동 작업 분담 | `screen=modelModes&modeCase=workflow` · `screen=modelModes&modeCase=multiple` | 자동 작업 분담을 지원하는 환경에서 모델 설정을 연다. | 데스크톱 배치에서 지원이 확인된 경우에만 작업 분담을 표시한다. 휴대폰과 모바일 웹의 한 칸 배치에서는 표시·검색·스위치·읽기 이름에서 제외한다. 접고 펼쳐도 기존 모드와 초안이 유지된다. |
| 모드 확인 실패와 제한 | `screen=modelModes&modeCase=checking` · `screen=modelModes&modeCase=failed` · `screen=modelModes&modeCase=denied` · `screen=modelModes&modeCase=disabled` | 계정 권한 또는 연결 정보가 바뀐 대화에서 모델을 연다. | 확인 중에는 적용을 막는다. 실패하면 다시 시도 또는 기본을 고를 수 있다. 권한 없음과 이전 모드 사용 중단을 구분하고 같은 작업을 다시 보내지 않는다. |
| 모델 변경과 모드 복원 | `screen=modelModes&modeCase=changing` · `screen=modelModes&modeCase=list` | 모드를 켠 대화에 초안을 작성한 뒤 모델이나 계정을 바꾼다. | 새 대상에는 이전 옵션을 자동으로 켜지 않는다. 적용 전에는 원래 값을 보존한다. 인계 취소 시 이전 모델·계정·모드·초안을 복원한다. |

### 13.42 기기별 권한과 진단 자료

[설정 부품](../design/nara/design-system.html?part=settings&platform=mac) · [권한별 확인 범위](../design/nara/SETTINGS-COVERAGE.md#권한과-진단-자료-재대조) · 983행·1146행을 보완한다. 시안에서 실제 권한 요청, 초기화와 클립보드 변경은 수행하지 않는다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 서버와 도우미 권한 | `screen=server&controlCase=missing` | 이 Mac에 연결하고 서버와 기기를 연다. | 손쉬운 사용과 화면 기록을 따로 확인한다. 설정을 연 뒤 권한을 다시 읽는다. 설정을 연 것만으로 허용으로 표시하지 않는다. |
| 다른 기기와 미확인 상태 | `screen=server&controlCase=remote` | 원격 Mac과 연결 중인 기기, 지원하지 않는 기기를 바꿔 본다. | 읽을 수 있는 상태만 보여 준다. 기기 확인 전이나 연결이 바뀐 뒤에는 설정 열기와 초기화를 제공하지 않는다. 웹에서 기기 권한을 바꿀 수 없다. |
| 두 권한 초기화 전 확인 | `screen=server&controlCase=confirm` | 이 Mac에 연결한 뒤 도우미 권한 초기화를 선택한다. | 취소하면 권한을 유지한다. 확인 중에 연결이 바뀌면 실행하지 않는다. 두 권한을 다시 읽기 전에는 성공을 단정하지 않는다. |
| 사이트 권한별 요청 가능 여부 | `screen=permissions&browserCase=prompt` | 웹의 개인정보에서 사이트 권한을 펼친다. | 요청 전인 알림에만 권한 요청을 표시한다. 거절·알 수 없음·미지원을 구분한다. 녹음과 촬영을 여기서 시작하지 않는다. |
| 진단 자료와 검색 범위 | `screen=privacy&diagnosticCase=confirm` | 웹 또는 Mac에서 진단 자료를 펼치고 복사를 누른다. | 취소 뒤에는 복사되지 않는다. 확인한 내용만 복사한다. 실패·미지원이면 직접 선택할 수 있다. 외부 통계 전송과 기기별 검색 토글은 표시하지 않는다. |

### 13.43 PM의 팀 작업과 결과 확인

[설계와 판단 기준](../design/nara/TEAM-WORK.md) · [공통 부품과 상태 선택](../design/nara/design-system.html?part=orchestration) · [입력창 위 한 줄](../design/nara/Nara-설정-비교.html?platform=phone&layout=a&screen=teamWork&teamCase=mixed&teamView=chat) · §13.32의 기존 대화와 작업 전환을 유지한다. 같은 행에 적은 다른 값은 `teamCase`로 선택한다. 아래 예시는 실제 작업·발송·유료 모델을 실행하지 않는다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 혼합 업무의 계획과 승인 | `screen=teamWork` · `teamCase=plan` · `revise` · `reviewing` · `declined` · `mixed` | 예정한 작업과 각각의 시작 조건을 읽는다. | 문안과 시안은 함께 준비한다. 선택한 시안을 받을 작업과 발송 조건을 함께 보인다. 승인 전에는 시작하지 않는다. 수정 요청과 거절을 나눈다. |
| 시안 선택과 개발 작업 전달 | `screen=teamWork` · `teamCase=choice` · `designRedo` · `designPending` · `selected` · `changed` | 시안 두 개 중 하나를 고른다. | 확정 전에는 전달하지 않는다. 선택한 버전만 지정한 작업에 보낸다. 수정을 요청하거나 자료가 바뀌면 다시 확인한다. |
| 표시 누락과 자료 열람 중단 | `screen=teamWork` · `teamCase=legacy` · `private` · `sourceLimit` · `revoked` · `oldResult` · `scopeChanged` | 이전 앱, 민감한 자료, 20,001자, 선택 철회와 작업 구성 변경을 차례로 연다. | 표시 확인이 없으면 승인을 허용하지 않는다. 자료가 무효면 해당 열람을 막고 중단을 요청한다. 뒤늦은 결과는 지난 기록에만 남긴다. |
| 개발 작업의 실행과 완료 | `screen=teamWork` · `teamCase=dev` · `busy` · `conflict` · `reported` · `failed` · `retry` · `devDone` | 범위와 자리가 다른 두 작업을 확인한다. | 같은 범위를 동시에 고치지 않는다. 자기 보고와 실행 완료를 구분한다. 실패한 작업만 다시 시도하며 완료한 작업과 지난 기록은 보존한다. |
| 멈춤, 이어 가기와 연결 복구 | `screen=teamWork` · `teamCase=pausing` · `paused` · `resuming` · `lost` · `reconnecting` · `noResume` · `stopOne` · `stoppingOne` · `restarted` · `resumeCopy` · `unknownRequest` | 작업 한 건을 멈추고 연결과 서버 상태를 바꿔 본다. | 진행 중인 요청을 반복하지 않는다. 다시 확인과 재시도를 나눈다. 재개 불가, 중단 확인 중, 새로 시작한 서버와 모르는 상태를 구분한다. |
| 보관과 직접 지시 | `screen=teamWork` · `teamCase=interrupted` · `holdArchive` · `archived` · `archivedTask` · `ownerNote` · `confirmOwner` · `ownerConfirmed` · `answered` · `deniedOwner` | 작업을 유지하거나 멈춘 뒤 보관하고 다른 기기에서 답한다. | 중단 실패를 숨기지 않는다. 부모와 작업의 보관을 구분한다. 직접 받은 지시가 불완전하면 조건을 확인한다. 같은 답을 중복 처리하지 않는다. |
| 비개발 결과 검토와 선택 | `screen=teamWork` · `teamCase=office` · `officeRedo` · `officePending` · `officeChoice` · `copyRedo` · `copyPending` · `officeDone` | 설문 요약을 검토하고 소식지 문구를 고른다. | 내용 승인은 문구 선택과 분리한다. 각각 수정 요청이 가능하다. 승인하거나 한 가지를 골라도 외부로 보내지 않는다. |
| 선행 자료와 제출 경로 | `screen=teamWork` · `teamCase=fullAllowed` · `truncated` · `fullBlocked` · `noBridge` | 원문이 필수인 작업에 20,000자와 그보다 긴 요약을 넘긴다. | 20,000자는 끝까지 보인다. 초과하면 전체가 필수인 작업은 기다리고, 일부 허용이면 불완전한 자료임을 알린다. 제출과 격리 확인 전에는 실행하지 않는다. |
| 문안 확정과 발송 승인 | `screen=teamWork` · `teamCase=review` · `letterRedo` · `letterPending` · `send` · `noSend` · `sending` · `sent` | 내용과 수신자를 확인한다. | 문안 승인과 발송 승인은 다른 작업이다. 보내는 계정·주소·제목·본문 전체를 확인한다. 승인한 내용은 한 번만 보내고 결과를 기다린다. |
| 발송 결과와 실패 복구 | `screen=teamWork` · `teamCase=uncertain` · `sentConfirm` · `rejectedAnswer` · `noSent` · `sendFailed` · `sendStopped` · `invalidMail` | 발송 여부를 모를 때 보낸 편지함을 대조한다. | 보냄과 안 보냄을 사람이 답할 때까지 다시 보내지 않는다. 연결 오류, 승인 뒤 정지, 수신자 초과를 구분한다. 재발송에는 새 승인이 필요하다. |
| PM의 직접 조사와 팀 실행 | `screen=teamWork` · `teamCase=native` · `host` · `basic` · `denied` · `cannotTrack` | 읽기 전용 조사에서 실행 조건을 확인한다. | 한 번에 한 주체만 조사한다. 실행 조건 미확인과 정책 거절을 구분한다. 이미 시작한 팀을 볼 수 없더라도 중복 배정하지 않는다. |
| 팀원별 승인, 중단과 근거 | `screen=teamWork` · `teamCase=nativeApproval` · `nativeDenied` · `nativeFailure` · `ambiguous` · `missing` · `stopping` · `stopped` · `results` | 팀원이 답을 기다리거나 실행 종료를 알린다. | 요청자와 범위를 확인하고 한 번만 허용한다. 종료 주체가 없거나 결과가 비어 있으면 완료로 보이지 않는다. 중단 요청과 확인도 나눈다. |
| 팀 전체 사용량과 실행 한도 | `screen=teamWork` · `teamCase=near` · `cap` · `extra` · `usage` · `memory` · `outOfSlots` · `teamSlot` · `lateTeam` | 팀 사용량을 펼치고 전체 한도와 확인 범위를 읽는다. | 확인된 합계와 미확인을 분리한다. 80%에 한 번 알리고 100%에 같은 팀을 멈춘다. 메모리·동시 실행 한도는 새 작업만 대기시킨다. 진행 중 생긴 팀도 수에 넣는다. |

### 13.44 제공자 팀, 대기 글과 사용량 상한

최신 [ADR-0041 §7](../adr/0041-representative-pm-autonomous-orchestration.md)과 `docs/pm-provider-parity`의 계약 §7.4, §18.4, §33.3, §54.7–10을 기준으로 한다. [구현 전 결정과 코드 확인 범위](../design/nara/TEAM-WORK.md)를 함께 본다. §13.43과 같은 `teamCase`로 연다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 팀 명령으로 작업 하나 열기 | `screen=teamWork` · `teamCase=spinUp` · `teamRequested` · `teamRejected` · `workflow` · `unsupportedCommand` · `none` · `normalLanguage` · `observed` · `commandDenied` | PM 대화에서 지원하는 팀 명령을 첫 낱말로 보낸다. | 원문과 모델·계정을 유지한다. 권한에 따라 바로 시작하거나 승인을 기다린다. 지원하지 않는 명령은 일반 대화로 남긴다. 팀원을 본 때만 팀으로 센다. 팀원이 없거나 명령 거절 뒤 최종 답이 없으면 성공 처리하지 않는다. |
| 제공자 팀의 하위 항목 | `screen=teamWork` · `teamCase=waitingTurn` · `limitWait` · `failedLimit` · `childCancelled` · `missed` · `noEvidence` · `waitAfterReply` · `supportRoles` · `childResult` · `noOutput` · `privateOutput` | 팀원 행을 펼쳐 역할, 모델, 시간, 사용량, 마지막 글을 대조한다. | 팀원과 관찰·기록 역할을 나눈다. 대기, 취소, 읽지 못함, 정상 종료를 구분한다. 요약과 위치를 확인하고, 원문은 권한과 기록 유무에 따라 보여 준다. |
| PM 대화에서 팀 보기와 알림 | `screen=teamWork` · `teamCase=pmChildren` · `pmLimit` · `pmSummary` · `pmNotification` · `pmActiveAndPrevious` · `pmNone` · `pmNotObserved` · `pmOlder` · `pmCountRefresh` · `taskChildren` · `taskIncomplete` · `pmWakeOnce` · `pmWakeSkip` · `pmWakeFailed` · `pmWakeRestore` · `pmWakeResume` · `pmWakeStopped` · `pmWakeApproval` | PM 대화의 작업 목록·요약·알림을 같은 기록으로 읽고, 재시작과 권한 변경을 확인한다. | 작업 0건이어도 팀원이 보인다. 한 작업 안의 팀원도 별도로 센다. 확인한 양만 있으면 ‘일부’로 표시한다. 기록과 관찰 역할을 팀원 수에서 뺀다. 이전 서버, 0명, 확인할 수 없음을 나눈다. 여섯 번 뒤엔 호출하지 않고 변경 건수만 표시한다. |
| 리더의 마지막 답과 사람 확인 | `screen=teamWork` · `teamCase=teamReview` · `reviewNotes` · `teamRevise` · `teamReviseWait` · `teamDone` · `blockedPlan` | 모든 팀원이 끝난 뒤 리더의 최종 답을 받는다. | 결과 확인에서 빠진 근거를 본다. 수정하거나 승인한다. 계획 중 한 건이라도 시작 불가라면 이유를 보이고 승인하지 않는다. |
| 팀 중단과 실행 잔여 수 | `screen=teamWork` · `teamCase=stopTeam` · `remaining` · `stopTimeout` · `restartedTeam` · `unverifiedStop` · `retryStop` · `checkStop` · `pmUnverifiedPid` · `pmAllStopped` | 사용자 중단과 시간 초과, 서버 복구를 바꿔 본다. | 다시 멈추기는 중단을 재요청하고 다시 확인하기는 상태만 읽는다. 남은 실행이 0개일 때만 중단을 확정한다. 서버가 다시 켜지면 대상 리더만 이어 간다. 신원을 대조할 수 없으면 실행 번호와 확인 방법을 표시한다. 상태 재확인은 종료 요청을 보내지 않는다. |
| 팀 사용량 한도와 다음 선택 | `screen=teamWork` · `teamCase=budgetStopped` · `planCarried` · `extendBudget` · `estimated` · `precise` · `usageUnconfirmed` · `budgetQueued` · `cumCarry` · `cumTwice` · `cumNew` · `cumReset` · `cumLost` · `cumOmitted` · `cumAbsent` · `cumMissing` · `cumLimit` · `cumRepeated` · `planCombined` · `planContinue` · `pmAtLimit` · `pmFresh` | 팀 사용량, 중단 뒤 재개, 기준이 없는 옛 대화와 한도 도달을 확인한다. | 같은 작업의 임시값과 확정값을 더하지 않는다. 같은 계획은 합산한다. 옛 대화의 기준이 없으면 ‘약’과 과다 집계 가능성을 표시한다. 100만 소진 후 중단을 확인하면 ‘이어 하기’ 하나와 ‘100만을 더 쓸 수 있어요’를 보인다. 사람이 누르거나 새 말을 보내기 전까지 PM의 대기 글은 보내지 않는다. 같은 계획 안에서 두 작업이 각각 50만을 쓰면 둘 다 멈춘다. 사람의 재개로 0부터 다시 센다. |
| 대기 글과 지금 전하기 | `screen=teamWork` · `teamCase=queue` · `noSteer` · `steering` · `steered` · `steerDenied` · `steerLost` · `steerFailed` · `steerUnknown` · `steerDeleted` · `steerResend` | 팀원이 일하는 동안 직접 보낼 말을 대기 목록에 둔다. | 지금 전하기는 해당 모델과 버전이 지원할 때만 보인다. 응답 전에는 전달됨으로 표시하지 않는다. 권한 제한, 기기 분리, 실패와 미확인을 나눈다. |
| 지금 보내기와 팀 정지 | `screen=teamWork` · `teamCase=sendNow` · `queueStopping` · `queueStarted` · `keepWaiting` | 대기 중인 말에서 지금 보내기를 고른다. | 정지할 팀원 수를 확인한다. 취소하면 그대로 기다린다. 남은 실행을 확인한 뒤 다음 차례에 보낸다. |
| 팀원별로 승인 여러 건 처리 | `screen=teamWork` · `teamCase=approvalPair` · `approvalExpired` · `approvalStopped` · `approvalFull` · `serverDenied` | 승인 두 개를 열고 두 번째 요청부터 처리한다. | 결정 권한이 있는 사람이 대기 중인 요청에 한해 도구와 실제 입력을 확인한다. 처리 후에는 가린 내용만 보인다. 기한 만료와 사용자 거절, 중단, 정책 거절을 구분한다. 한 턴 32건이 대기하면 다음 요청은 추가하지 않는다. |

### 13.45 서버 재시작 뒤 이어 하기와 팀 수

[설계와 복구 조건](../design/nara/RECOVERY.md) · [작업 설정](../design/nara/Nara-설정-비교.html?screen=recovery&recoveryCase=settings&platform=web) · §30.9·§50.1·§54.7에 따른 설계다. 자동 시작·종료·모델 호출은 하지 않는다. 같은 행의 나머지 사례도 `recoveryCase`로 연다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 자동 이어 하기와 팀 수 설정 | `screen=recovery` · `recoveryCase=settings` · `off` · `small` · `large` · `closeQueue` | 설정에서 작업을 열어 자동 이어 하기를 끄고 다시 켠다. 동시에 실행할 팀 수를 바꾼다. | 기본은 켜짐과 4개다. 1~8개 정수만 허용한다. 끌 때 대기 중인 자동 시작을 닫고 다시 켜도 되살리지 않는다. |
| 설정 권한과 이전 서버 | `screen=recovery` · `recoveryCase=readonly` · `denied` · `legacy` · `invalid` · `pending` · `turnOnly` · `resumeOnly` · `saving` · `offline` · `badLimit` | 저장 권한·서버 지원 여부·응답을 바꾼다. | 지원하지 않는 설정은 숨긴다. 읽는 동안 실행하지 않는다. 거절과 잘못된 형식은 기존 값과 구분한다. |
| 대화·PM·팀의 자동 이어 하기 | `screen=recovery` · `recoveryCase=continued` · `pm` · `worker` · `team` · `attached` | 작업 중에 서버가 다시 켜졌다. | 대화에 자동 이어 하기 한 줄을 남긴다. PM의 답만 멈췄다면 승인한 작업은 계속한다. 팀은 리더만, 개발 작업은 실행 중인 일에 다시 연결한다. |
| 봇·예약·자동화 복구 | `screen=recovery` · `recoveryCase=bot` · `schedule` · `missed` · `routine` | 봇 답변이나 예약 실행 도중 서버가 꺼졌다. | 끊긴 요청만 한 번 이어 간다. 지난 예약을 새로 실행하지 않는다. |
| 봇의 외부 작업과 재시작 제한 | `screen=recovery` · `recoveryCase=botStop` · `botWaiting` · `botEffect` · `botUncertain` · `routineEffect` · `botSettled` · `botReleased` · `botTurnKey` · `botReserved` · `routineSent` | 기존 실행과 외부 요청 기록을 대조한다. | 사용자 중단과 대화 답변에만 남은 발송 시도도 확인한다. 외부 변경을 시도했거나 직접 요청을 보내지 않았음을 확인할 수 없을 때, 변경 도구를 연결했을 때는 자동 재실행하지 않는다. 전송 전 취소가 확인돼도 나머지 조건이 맞아야 이어 간다. |
| 시작 전 확인과 중복 방지 | `screen=recovery` · `recoveryCase=waiting` · `reading` · `checking` · `remaining` · `retryStop` · `checkOnly` | 빈자리·설정·이전 프로세스를 확인 중이다. | 종료 확인 전까지 시작하지 않는다. 다시 멈추기는 중단 요청을 보내고 다시 확인하기는 조회만 한다. |
| 직접 멈췄거나 정지 중 | `screen=recovery` · `recoveryCase=owner` · `stoppedTeam` · `emergency` · `project` · `archived` · `cleared` · `expiry` | 멈춘 범위와 해제 여부를 본다. | 팀 정지, 자동 작업 잠김, 프로젝트 멈춤, 보관과 시간 초과 뒤에는 자동 실행하지 않는다. 해제 뒤 직접 이어 한다. |
| 질문·승인·발송 대기 | `screen=recovery` · `recoveryCase=waitingAnswer` · `reply` · `received` · `previousWeek` · `approval` · `teamApproval` · `secret` · `sendCheck` · `delivered` · `noSend` | 사람의 답이나 승인을 기다리는 중 끊겼다. | 지속 질문은 다시 보여 준다. 도구 승인은 만료된다. 발송 여부를 확인해도 재발송 권한이 생기지 않는다. |
| 자동 시작을 닫고 직접 재개 | `screen=recovery` · `recoveryCase=manual` · `presses` · `cost` · `old` · `starting` · `renewed` | 꺼진 설정과 이전 기록, 반복 실패, 사용량 한도를 바꾼다. | 5분에 세 번 이어 한 작업이 또 끊기면 직접 이어 한다. 한도 카드는 100만 추가 안내를 한 번만 표시한다. |
| 다른 말·권한·자료 변경 | `screen=recovery` · `recoveryCase=replaced` · `queued` · `removed` · `provider` · `account` · `blocked` · `missing` · `refused` · `unavailable` | 새 말·계정·기기·실행 권한·첨부를 바꾼다. | 새 말이 시작되면 이전 재개 단추를 없앤다. 현재 권한과 기존 권한 중 좁은 범위를 적용한다. 자료와 권한이 없으면 거절을 표시한다. |

### 13.46 검사 명령과 실제 동작 확인

[검사와 사람의 확인 설계](../design/nara/VERIFICATION.md) · [상태를 바꾸는 공통 부품](../design/nara/design-system.html?part=verification) · §13.16의 설정과 결과 카드를 같은 부품으로 대조한다. 프로젝트 실행·실제 사진 업로드·모델 요청은 하지 않는다. `proofCase`를 바꿔 본다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 프로젝트별 명령 승인 | `screen=verification` · `proofCase=setup` · `duplicate` · `enabled` · `disabled` · `member` · `viewer` · `projectHidden` · `remoteProject` · `remoteEnabled` · `unsupported` · `loadingConfig` · `configOffline` | 웹 프로젝트 설정에서 소유자와 명령을 확인한다. | 처음은 꺼짐이다. 웹 소유자만 명령을 확인하고 켠다. 원격은 이전 승인만 취소한다. 다른 앱에서는 관리 위치를 안내한다. 서버에서 꺼 두면 이 섹션을 숨긴다. |
| 명령 변경과 승인 거절 | `screen=verification` · `proofCase=configChanged` · `configEmpty` · `configInvalid` · `configDenied` · `changed` · `empty` · `invalid` · `ownerOnly` · `revoked` · `configSaveFailed` · `removalFailed` · `configDeleted` · `configSessionExpired` · `configDisabled` | 승인 시점에 명령이나 사용자 권한을 바꾼다. | 서버가 다시 읽은 명령과 사유를 표시한다. 이전 확인란은 비운다. 사용할 명령이 없거나 권한을 잃으면 켜지지 않는다. 연결 만료, 프로젝트 없음, 쓰기 실패와 기능 꺼짐을 따로 보인다. |
| 명령 실행과 자동 재시도 | `screen=verification` · `testid:checks-menu` · `proofCase=pending` · `running` · `queued` · `retry` · `runningAgain` · `deliveryUpdate` · `automatic` · `automaticOff` · `automaticOne` · `automaticInvalid` · `automaticFailed` · `automaticLate` · `automaticBranch` · `automaticReadOnly` · `automaticHidden` | 대화별 검사 설정과 한 검사의 대기·실행·수정·보고를 차례로 본다. | 같은 검사는 한 장만 갱신한다. 자동 반환과 자동 턴을 나눈다. 승인된 프로젝트에서 기본은 켬·3회다. 웹의 5·10회 선택은 서버 상한 3회와 다르다. 진행 중 설정 변경은 다음 검사부터 적용한다. |
| 검사와 동작의 두 결과 | `screen=verification` · `proofCase=passed` · `confirmed` · `failed` · `failedButConfirmed` · `notRun` · `unknown` · `unknownBehavior` · `oldServer` · `hidden` · `behaviorHidden` · `unknownState` · `unknownReason` | 종료 코드, 사람의 확인 여부와 이전 응답을 바꾼다. | 검사 명령 통과와 동작 확인을 구분한다. 명령이 실패해도 사람이 확인한 항목은 구분해 보인다. 생소한 상태는 실행하지 못함, 확인 값이 빠지면 동작 확인 안 됨이다. 검사와 직접 확인은 각각 지원 여부를 확인한다. [제품 차이](../design/nara/VERIFICATION.md) · Android·iPhone 기존 카드에 확인 줄이 없다. |
| 상한·중단·실행 불가 | `screen=verification` · `proofCase=limit` · `noProgress` · `cannotRetry` · `interrupted` · `needApproval` · `remote` · `error` · `userMessage` · `cancelled` · `emergency` · `paused` · `providerOff` · `usageLimit` · `policy` · `changedApproval` · `featureOff` · `stopUnknown` · `manualRetryOff` · `lowerLimit` | 결과 카드의 중단 사유를 읽는다. | 상한, 동일 실패, 재시도 불가, 재시작, 승인·원격·명령 오류와 정지 주체를 나눈다. 정지 뒤 자동 턴을 시작하지 않는다. 이미 보낸 요청의 횟수는 상한을 낮춰도 줄이지 않는다. |
| 자동 턴 사용량 | `screen=verification` · `proofCase=usageKnown` · `usagePartial` · `usageUnknown` · `noAutomatic` | 사용량을 펼치고 실패 명령과 캐시를 확인한다. | 전체 대화 자동 턴과 이번 연쇄의 횟수를 구분한다. 일부만 알면 확인한 양과 모르는 턴 수를 함께 보인다. 모두 모르면 0 대신 모름이다. |
| 같은 코드와 최신 확인 목록 | `screen=verification` · `proofCase=stale` · `commitOnly` · `fingerprintMissing` · `staleAnswer` · `allPrevious` · `newerConflict` · `unboundDifference` · `noTree` · `otherSession` · `nestedProject` · `latestSkip` | 확인에 쓴 코드 또는 최신 목록이 바뀌었다. | 코드가 바뀌었거나 기록이 없으면 확인됨을 유지하지 않는다. 새 목록 이전의 성공을 물려받지 않는다. 나중에 남긴 다름도 무시하지 않는다. 다른 대화의 수정, 하위 저장소와 코드 기록 없는 건너뜀도 구분한다. |
| 직접 확인 요청과 응답 | `screen=verification` · `proofCase=ask` · `waiting` · `invalidList` · `ready` · `firstMatch` · `skipped` · `differs` · `matched` · `noAccess` · `previousList` · `manualOnly` · `missingVersion` · `oneQuestion` · `tenQuestions` | 확인할 목록을 요청하고 한 건씩 답을 저장한다. | 맞아요, 달라요, 건너뜀과 아직 확인하지 않음을 구분한다. 가장 최근 답이 현재 값이다. 저장만으로 수정 요청을 보내지 않는다. 명령 검사가 꺼져도 직접 확인을 쓸 수 있다. 버전이 없으면 확인 표시를 올리지 않는다. |
| 확인 내용·사진·다시 요청 | `screen=verification` · `proofCase=photo` · `noteTooLong` · `invalidPhoto` · `saveFailed` · `requestFix` · `fixQueued` · `fixChanged` | 사진과 한 줄 의견을 붙이고 최신 결과가 다른 항목에서만 다시 시킨다. | 한 줄 400자, 사진 4장·각 8MiB·합계 12MiB다. 거절해도 입력을 유지한다. 같은 요청을 두 번 보내지 않는다. |

### 13.47 웹의 추가 조작과 작업 승인

§13.38은 main의 #4960에서 보강한 기존 조작이다. 아래는 그 표에 포함되지 않았던 동작이다. 시안과 수락 조건을 대조하며 실제 실행 근거는 [시작점](../design/nara/START.md)에서 확인한다.

| 화면 | 셀렉터 | 사전 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 봇 연결과 복귀 (#4275) | `testid:bot-header-offline-btn`, `testid:bot-header-connection-status` | 연결이 끊긴 봇을 열고 다시 연결한다. | 확인한 연결 상태를 보여 준다. 다시 연결해도 초안을 자동으로 보내지 않는다. |
| 계정이 없을 때 설정 열기 (#4849) | `testid:model-picker-setup-shortcut` | 처음 모델을 연결하거나 로그인 만료 상태로 연다. | 미설정 상태에서는 설정을 연다. 서버를 바꾸면 늦게 도착한 이전 서버 응답을 적용하지 않는다. |
| 확대 창에서 파일 복사·저장·원문 보기 (#4287) | `testid:file-viewer-copy`, `testid:file-viewer-expanded-mode-preview`, `testid:file-viewer-expanded-mode-source`, `testid:file-viewer-expanded-copy`, `testid:file-viewer-expanded-download` | 같은 파일을 작게 연 뒤 큰 창으로 전환한다. | 복사는 선택한 파일의 원문이고 내려받기도 같은 파일이다. 큰 창에서 미리 보기와 원문을 바꾸고 다시 닫는다. |
| HTML 결과 보기와 닫기 (#4287) | `testid:html-result-mode-preview`, `testid:html-result-mode-raw`, `testid:html-result-expand-btn`, `testid:html-result-expanded-preview`, `testid:html-result-expanded-raw`, `testid:html-result-expanded-close` | 대화에 HTML 결과가 있다. | 카드와 확대 창에서 미리 보기와 원문을 모두 바꾼다. 닫으면 처음 연 카드에 초점이 돌아온다. |
| 잠금 해제의 대상 (#4287) | `testid:af-global-hold-clear`, `testid:af-hold-clear` | 전체 잠금과 프로젝트 잠금을 각각 건다. | 해제 대상이 전체인지 현재 프로젝트인지 보인다. 권한 부족과 처리 중에는 중복 실행을 막는다. |
| 실패 후 다시 하기와 다시 빌드 (#4287) | `testid:factory-rebuild`, `testid:factory-retry` | 실패한 작업의 복구 조건을 확인한다. | 처음부터 다시 빌드하는 경우와 실패한 단계만 다시 시도하는 경우를 나눈다. 대기 중 같은 요청을 다시 보내지 않는다. |
| Swarm 계획 승인과 거절 (#4710) | `testid:swarm-batch-approve`, `testid:swarm-batch-reject` | 승인을 기다리는 작업 묶음을 연다. | 대상과 의존 관계를 검토한다. 거절한 묶음은 시작하지 않는다. 승인 뒤에도 외부 발송과 권한 확대는 각각 별도 승인을 받는다. |

### 13.48 프로젝트 개선의 제안 검토와 교훈

[제안과 배운 것](../design/nara/design-system.html?part=projectProposals)을 대화와 프로젝트 설정에서 공유한다. 서버의 이전 검사 규칙 제안을 다시 그리지 않는다. 이 표는 시안 수락 조건이다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 제안 모으기와 기록 설정 | `screen=projectProposals` · `improveCase=closed` · `collectOff` · `captureOff` · `noProposals` · `collecting` · `refreshing` · `loadError` · `settingError` | 프로젝트 설정에서 프로젝트 개선을 펼친다. | 서버 전체에 적용되는 두 스위치를 나눈다. 꺼진 항목, 처리 중, 빈 목록과 저장 실패를 구분한다. 임의의 주기와 주간 한도를 만들지 않는다. |
| 다시 모으기와 건너뜀 | `screen=projectProposals` · `improveCase=noTool` · `legacy` · `notCoding` · `unclearScope` · `noGit` · `outside` · `unknownSkip` | 저장소 유형·저장 위치·도구 준비 상태를 확인한다. | 일반, 혼합 범위 미확인, 저장소 없음, 범위 밖을 나눈다. 도구가 없으면 서버에서 af tools resolve를 실행하도록 안내한다. 예전 검사 규칙 제안을 복구하지 않는다. |
| 제안 근거와 판단 저장 | `screen=projectProposals` · `improveCase=reviewList` · `reviewOpen` · `reviewReady` · `reviewSaving` · `reviewFailed` · `reviewed` · `evidenceMore` · `defect` · `hiddenSuggestion` · `copyFailed` | 작업 기록에서 모은 제안의 근거와 조건을 확인한다. | 부분 종류와 판단을 골라야 저장한다. 근거 요청·결함·초안·거절을 나눈다. 복사하거나 판단을 남겨도 저장소 파일은 바뀌지 않는다. |
| 독립 검토와 제안 차단 | `screen=projectProposals` · `improveCase=ownProposal` · `unknownAuthor` · `unverified` · `missingModel` · `wrongPart` · `coreDraft` · `unknownPart` · `proposalGone` | 작성자와 기록한 모델, 실제 변경 부분을 대조한다. | 본인 검토와 작성자를 모르는 검토를 막는다. 부분 종류가 다르면 다시 확인한다. 핵심 또는 모르는 부분은 초안으로 인정할 수 없다. |
| 배운 것 추가와 삭제 | `screen=projectProposals` · `improveCase=lessonList` · `lessonEmpty` · `lessonAdd` · `lessonLimit` · `lessonTooLong` · `lessonForgotten` · `lessonSaving` · `lessonFailed` · `lessonChanged` · `lessonSaved` · `lessonForget` · `lessonLowerBound` | 프로젝트 설정, 대화의 배운 것에서 같은 입력을 연다. | 공백과 300자 초과를 막는다. 잊은 내용, 중복, 전환 뒤 늦게 온 응답, 횟수의 하한을 구분한다. 저장한 문구가 규칙으로 자동 적용되지 않는다. |
| 교훈을 추가할 수 없는 경로 | `screen=projectProposals` · `improveCase=readOnly` · `archived` · `captureDisabled` | 권한·보관 상태와 기록 허용 여부를 확인한다. | 기존 기록을 보존한다. 읽기 전용·보관·교훈 저장 중지 사유를 보이고 변경을 유도하지 않는다. |

### 13.49 프로젝트 개선의 점검과 승인

[점검과 승인](../design/nara/design-system.html?part=projectStudy)에서 보는 예시다. 서버에서 모은 제안의 검토는 §13.48에 있다. P1·P2는 미정인 추가 설계다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 프로젝트와 읽기 권한 | `screen=projectStudy` · `studyCase=ask` · `automatic` · `mentioned` · `missingTarget` · `chooseTarget` · `unknownScope` · `mixed` · `mixedMissing` · `mixedOutside` · `gitMissing` · `accessDenied` · `unsafe` · `oldSkill` · `userName` | 사용자가 점검 봇을 골라 프로젝트와 원본 보호 여부를 확인한다. | 이름 언급만으로 시작하지 않는다. 코딩에서는 한 가지를 골라 진행한다. 혼합의 문서와 허용한 코드 폴더를 분리한다. 범위를 모르거나 보호할 수 없으면 멈춘다. |
| 점검 결과를 볼 수 있는 사람 | `screen=projectStudy` · `studyCase=disabled` · `viewer` · `ownerOnly` · `availableReportOnly` | 보고서와 전달 기능 상태를 각각 확인한다. | 닫힌 기능은 숨긴다. 읽기 전용과 다른 기기에서 결과를 읽되 소유자가 연결한 웹에서 한 건을 선택한다. 보고서만 지원하면 선택과 실행을 열지 않는다. |
| 코딩 프로젝트의 열 가지 점검 | `screen=projectStudy` · `studyCase=job1` · `job2` · `job3` · `job4` · `job5` · `job6` · `job7` · `job8` · `job9` · `job10` | 저장소와 권한이 확인된 코드 프로젝트에서 한 가지를 요청한다. | 항목마다 입력·결과·미확인 범위를 대조한다. 기록, 미사용 코드, 시험과 CI에서 현재 자료와 실행 계획을 가른다. 미사용 코드 조사는 삭제 없이 끝낸다. |
| 일반 프로젝트의 네 가지 점검 | `screen=projectStudy` · `studyCase=general` · `general1` · `general2` · `general3` · `general4` · `generalEmpty` · `generalPartial` · `generalReadOnly` · `generalResults` | 기록과 문서를 요청하거나 항목을 직접 지정한다. | 별도 지정이 없으면 네 항목 모두 확인한다. 미확인, 문제 없음, 제안 없음을 구분한다. 제안은 합쳐 세 건까지다. 한 건을 고르기 전 초안을 쓰지 않는다. |
| 보고서 등록과 조회 | `screen=projectStudy` · `studyCase=source` · `structured` · `invalid` · `plainMessage` · `importing` · `reportLoading` · `loadFailed` · `saveFailed` · `reportEmpty` · `noCandidates` · `report` | 소유자가 이 대화의 점검 결과 또는 측정 파일을 고른다. | 일반 메시지는 거절한다. 프로젝트·봇·출처·형식을 확인한다. 등록과 조회 실패·대기·빈 결과를 구분한다. 제안에는 근거, 예상 효과, 위험과 복구 방법을 포함한다. |
| 검토자와 원자료 대조 | `screen=projectStudy` · `studyCase=proposed` · `reviewing` · `reviewError` · `proceed` · `keep` · `uncertain` · `unverified` · `timeout` · `missingEvidence` · `changed` · `unknown` · `rankMissing` | 제안자와 다른 검토자가 원자료와 변경이 위험한 이유를 찾는다. | 검토가 끝나고 필수 근거가 있는 통과만 선택할 수 있다. 유지나 확인 필요는 승인하지 않는다. 자료가 바뀌면 새로 검토한다. |
| 보고서 한 건 선택과 승인 | `screen=projectStudy` · `studyCase=pick` · `selected` · `pending` · `denied` · `stale` · `expired` · `stopped` · `policyChanged` · `alreadySelected` · `consumed` · `conflict` · `shared` | 소유자가 후보 하나의 변경 원문과 범위를 확인한다. | 선택과 승인을 분리한다. 대화와 확인에서 같은 승인 한 건을 쓴다. 버전·권한·원본·정지·만료를 다시 확인한다. 공유 지침은 영향 범위를 분리하기 전까지 제안으로 둔다. |
| 개선 결과와 실측 | `screen=projectStudy` · `studyCase=submitted` · `working` · `codeDone` · `codeFailed` · `draft` · `lesson` · `instruction` · `sendRequired` · `unknownResult` · `measured` · `incomparable` · `noChange` | 코드 위임 또는 일반 변경을 승인하고 결과를 읽는다. | 제출, 코드 완료, 별도 문서 초안, 주의 사항과 지침 버전을 구분한다. 외부 전송은 별도 승인한다. 같은 조건에서 잰 값으로만 개선을 판단한다. |
| 예약과 내 작업 우선 | `screen=projectStudy` · `studyCase=plan` · `scheduled` · `quota` · `reserveAll` · `quotaMissing` · `busy` · `resume` · `idleOnce` · `idleTwice` · `paused` | 향후 설정과 대화에서 점검 시각, 보존할 구독량, 조사의 재개 여부를 확인한다. | 예약은 기본 끔이다. 사용량이 부족하거나 알 수 없으면 보류한다. 새 후보가 두 번 연속 없을 때 조사만 끝낸다. 사용자가 멈추면 재개하지 않는다. |
| 여러 건 정리와 확인 사례 | `screen=projectStudy` · `studyCase=batch` · `batchMissing` · `batchChanged` · `partial` · `batchDenied` · `evaluate` · `baselinePassed` · `afterEdit` · `regression` | 향후 묶음 정리와 반복 실수의 재현 조건을 검토한다. | 전체 목록과 사유 예시 20건, 댓글 초안 3건을 먼저 본다. 새 활동·누락·처리 불명은 멈춘다. 편집한 예시는 과거 점수를 쓰지 않는다. |

### 13.50 작업자가 고르는 스킬과 프로젝트 승인

[스킬 설계](../design/nara/SKILLS.md)와 [공통 부품](../design/nara/design-system.html?part=agentSkills)에서 확인한다. 승인·직접 지정·본문 전달·실제 읽기·결과 적용은 서로 다르다. 현재 서버 제한과 다음 설계의 차이를 남긴다. 제품의 기존 진입은 91·265·277·702·1054행에서 대조한다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 작업자가 고르는 스킬 | `screen=agentSkills` · `skillCase=auto` · `autoOff` · `autoPending` · `autoFailed` · `autoRetry` · `autoLocked` · `autoOld` · `autoSwitch` · `autoRevoked` | 설정 일반의 스킬을 켜고 끈다. 저장 중·실패·이전 서버와 권한 변경을 확인한다. | 필수와 직접 지정은 유지한다. 선택형은 작업자가 설명을 읽고 고른다. 설정을 저장하지 못하면 원래 값과 이유를 보인다. |
| 프로젝트의 스킬 승인과 철회 | `screen=agentSkills` · `skillCase=project` · `projectNone` · `candidates` · `approve` · `approvalSave` · `approved` · `approvalChanged` · `reviewFile` · `approvalRemoved` · `revoke` · `revoked` · `approvalsEmpty` · `approvalClosed` · `restoreArchived` | 프로젝트 설정에서 항목의 설명·출처·검토 범위를 확인하고 한 항목만 허용하거나 철회한다. | 소유자의 허용 전에는 프로젝트 자료를 노출하지 않는다. 파일 변경·삭제를 분리한다. 보관한 프로젝트는 전체 철회만 가능하다. |
| 승인 저장과 충돌 복구 | `screen=agentSkills` · `skillCase=trustLoading` · `trustFailed` · `trustDenied` · `trustReadonly` · `trustLegacy` · `trustInvalid` · `trustStale` · `trustRefresh` · `trustFailedSave` · `trustReconnect` · `trustSwitch` · `trustFull` · `trustTooMany` · `trustReject` · `trustOverflow` | 같은 프로젝트를 두 곳에서 열고 한쪽에서 철회한다. 다른 창에서 저장·연결 복구·프로젝트 전환을 확인한다. | 이전 승인으로 덮어쓰지 않는다. 충돌한 요청 전체를 거절한다. 최신 목록을 다시 확인한 뒤에만 저장한다. 이전 서버는 조회만 유지한다. |
| 같은 이름과 승인 제외 | `screen=agentSkills` · `skillCase=nameConflict` · `reserved` · `sourceMissing` · `tooMany` · `tooLarge` · `hiddenSource` · `invalidHeader` · `deletedSource` · `sameDisplay` · `optionalReplace` · `replaceReview` · `replaced` · `returnProduct` · `replaceExpired` · `lockedProduct` · `deviceOnly` · `overlap` | 저장한 출처가 사라지거나 같은 이름이 둘일 때 소유자가 기준을 확인한다. | 현재 계약은 예약 이름과 충돌을 제외한다. 대체는 지원을 확인한 경우만 소유자가 직접 선택한다. 실패·철회 뒤에는 다른 출처로 바꾸지 않는다. |
| 한 요청에 스킬 두 개 지정 | `screen=agentSkills` · `skillCase=draft` · `pick` · `pickOne` · `pickPair` · `pair` · `reversePair` · `noneSelected` · `slash` · `slashTwo` · `invalidCommand` · `emptyCommand` · `pickedDuplicate` · `pickSearch` · `pickedAll` · `noMatch` · `pickNext` · `longName` · `directlyOnly` | 입력창에서 스킬을 열어 두 출처를 순서대로 고른다. 지웠다가 다시 추가하고 취소와 전송을 확인한다. | 선택한 순서로 각 항목을 한 번만 보낸다. 두 번째 슬래시 명령을 고정한 것으로 표시하지 않는다. 첫 항목이 목록을 가리지 않는다. 첫 명령을 지우면 그 명령으로만 지정한 항목도 빠진다. 빈 이름과 확인할 수 없는 이름은 본문을 보존하고 전송을 막는다. |
| 선택 만료와 잘못된 전송 방지 | `screen=agentSkills` · `skillCase=pickCancel` · `pickFailed` · `pickRemoved` · `pickStale` · `pickMoved` · `pickProvider` · `pickSwitch` · `pickReadonly` · `pickOffline` · `pickUnavailable` · `pickLegacy` · `pickRequired` · `pickSent` · `pickMissing` · `partialSent` | 프로젝트·대화·계정·제공자를 바꾼다. 선택 뒤 권한을 철회하거나 연결을 끊고 다시 보낸다. | 다른 프로젝트에 선택이 붙지 않는다. 같은 범위에서 실패하면 초안은 남긴다. 지원하지 않는 클라이언트는 원래 입력을 유지한다. 지정과 실제 응답을 따로 기록한다. |
| 이름과 설명부터 확인 | `screen=agentSkills` · `skillCase=catalog` · `pageNext` · `noSelection` · `asked` · `body` · `reference` · `responseEmpty` · `responseCut` · `inline` · `responseLost` · `hostRead` · `requestFailed` · `referenceDenied` · `fileChanged` · `listedOnly` · `mixedSources` · `separateSource` · `fallbackDenied` | 허용 목록, 다음 쪽, 본문 요청, 본문 응답, 참고 파일 한 개를 차례로 확인한다. | 선택 전 선택형 자료 전송과 사본은 0건이다. 목록, 파일별 응답, 전송, 실제 읽기, 적용과 완료를 구분한다. 출처·버전·크기 외의 민감한 값은 표시하지 않는다. |
| 조회와 실행 제한 | `screen=agentSkills` · `skillCase=disabled` · `noTools` · `unattended` · `budgetDenied` · `versionDenied` · `integrityDenied` · `cancelled` · `responseRevoked` · `unfixedFolder` · `changedScope` · `policyUpdate` · `resume` · `compressed` · `retryFailed` · `retryLatest` · `noRoute` · `toolsSeparated` · `contentMismatch` · `permissionDowngraded` | 설정·격리·무결성·권한·남은 양이 바뀔 때와 재개·압축·취소 뒤의 기록을 확인한다. | 거절한 자료는 전달하지 않는다. 이전 성공을 다음 시도로 넘기지 않는다. 선택형 미지원만으로 일반 대화를 막지 않는다. 본문 일치 확인 전 새 경로로 바꾸지 않는다. |
| 봇 고정과 스크립트 승인 | `screen=agentSkills` · `skillCase=botPinned` · `botProject` · `botRevoked` · `botOutOfScope` · `everyday` · `scheduled` · `scheduledBlocked` · `botArchived` · `scriptReview` · `scriptRejected` · `scriptEnabled` · `scriptChanged` · `scriptExpired` · `scriptReadonly` · `scriptLimited` | 봇이 쓸 수 있는 사본과 연결한 프로젝트를 비교한다. 실행 파일이 든 스킬은 허용 범위를 읽고 승인·거절한다. | 등록한 사본만 사용한다. 승인한 파일 내용이나 정책이 달라지면 다시 확인한다. 보관·읽기 전용·허용 프로젝트 밖에서 실행할 수 없다. 활성화로 모델 호출을 시작하지 않는다. |
| PM과 작업자별 선택 근거 | `screen=agentSkills` · `skillCase=swarm` · `directTask` · `codingTask` · `designTask` · `writingTask` · `publishWait` · `workerRetry` · `mandatoryMissing` · `noSubmit` · `optionalMissing` · `bothMissing` · `noResult` · `declined` · `deliveryReview` | 개발과 문서 작업을 나눠 작업자의 허용 범위와 승인 전 대기, 결과 제출 지원을 확인한다. | PM의 권한·스킬을 복사하지 않는다. 필수 제출이 불가능하면 시작 전 멈춘다. 선택형 미지원은 따로 표시한다. 직접 지시·오류·결과 누락을 구분한다. |
| 선택 평가와 재검토 | `screen=agentSkills` · `skillCase=evaluation` · `evaluationSet` · `evaluationFailed` · `evaluationBlind` · `evaluationBadAccess` · `evaluationNoProof` · `evaluationRetest` · `evaluationChanged` · `evaluationBlocked` · `evaluationRole` | 같은 요청과 권한으로 원본과 변경안을 비교한다. 취소와 확인 불가, 작업자 실패, 잘못된 권한을 포함한다. | 선택 누락과 불필요 선택, 전송 크기, 위반과 관찰 불가를 분리한다. 합성 점수로 모델 품질이나 자동 적용을 확정하지 않는다. |
| 프로젝트별 자동 평가 설정 | `screen=agentSkills` · `skillCase=evalOff` · `evalOn` · `evalDraft` · `evalInvalid` · `evalPending` · `evalFailed` · `evalConflict` · `evalRestore` · `evalRestored` · `evalNoProject` · `evalLoading` · `evalLookupFailed` · `evalAccess` · `evalProviderGone` · `evalSaved` · `evalStopped` · 제품 `testid:skill-evaluation` | 설정의 권한과 안전에서 프로젝트·서비스·평가 시점, 유휴 시간과 월 한도를 정한다. | 프로젝트별 기본은 꺼짐이다. 유휴 1~120분, 월 1~100회다. 저장 중에는 잠그고 실패한 값은 유지한다. 복원과 끄기의 영향을 미리 보여 준다. |
| 실측 승인과 결과 가져오기 | `screen=agentSkills` · `skillCase=evalQueued` · `evalLimit` · `evalReserved` · `evalApprove` · `evalCliApprove` · `evalPlan` · `evalCliPlan` · `evalImportSize` · `evalImportFormat` · `evalExpired` · `evalImportDifferent` · `evalImportQA` · `evalImportPartial` · `evalImportProfile` · `evalImportSuccess` | 직접 재평가와 실측 계획을 구분한다. 두 종류의 계획을 확인한 후 실행 조건이 같은 결과를 가져온다. | 구독 호출 전 계획 승인만 한다. 24시간과 64 KiB, 종류·프로젝트·검사 기준·서비스별 4개 행을 확인한다. 마지막 1회는 가져오기에 쓴다. |
| 근거 수준과 유지 판단 | `screen=agentSkills` · `skillCase=evalHistory` · `evalNotEnough` · `evalKeep` · `evalWorse` · `evalConsider` · `evalCliConsider` | 프로젝트별 최근 결과와 이전 기록을 열고 변경 전후의 조건을 확인한다. | 근거가 부족하거나 악화되면 유지한다. 후보여도 자동으로 모드나 필수 검사를 바꾸지 않는다. |

### 13.51 실행 도구 설정과 스킬 출처

허용 범위, 파일 상태와 바꿀 수 있는 위치를 도구에서 받은 값으로 확인한다. 모든 도구에서 같은 상태를 표시하고 실제로 열리지 않은 기능은 이유를 알린다. 아래는 시안의 예시다. 파일 읽기·저장과 명령 실행은 발생하지 않는다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 실행 도구 설정과 출처 | `screen=providerSetup` · `configCase=index` · `providers` · `unlinked` · `future` · `readOnly` · `setupLoading` · `setupFailed` | 에이전트 설정에서 현재 도구의 설정과 다른 도구를 연다. | 같은 목록에서 자동 실행 규칙, 스킬, 파일을 찾는다. 확인하지 못한 기능은 이유와 다음 행동이 보인다. 확인을 위해 모델을 호출하지 않는다. |
| 자동 실행 규칙 모아 보기 | `screen=providerSetup` · `configCase=hooks` · `hookFirst` · `hookSecond` · `hookThird` · `hookFourth` · `hookDisabled` · `hookMissing` · `hookError` · `hookPlain` · `hookEmpty` · `hookUnsupported` · `hookWaiting` · `hookSimulation` · 제품 `testid:hooks-list` | 설정에서 자동 실행 규칙을 한 번 연다. 연결한 네 도구의 출처를 각각 누른다. | 도구·범위·설정 파일·시점과 활성 상태를 확인한다. 한 파일을 읽지 못해도 다른 출처가 남는다. 예시에서는 명령이 실행되지 않는다. |
| 스킬 표시와 사용 범위 | `screen=providerSetup` · `configCase=switches` · `hostOn` · `hostOff` · `cliOn` · `cliOff` · `nativeOn` · `nativeOff` · `switchLocked` · `switchSaving` · `switchFailed` · `switchUnavailable` | 스킬을 켜거나 끄고 이번 범위에서 바뀐 목록을 확인한다. | 앱 목록·조회만 바뀌는 경우와 도구 설정까지 바뀌는 경우를 구분한다. 직접 파일 읽기를 막지 못하는 한계가 남는다. 저장 실패는 마지막 저장값으로 돌아간다. |
| 허용 전 목록·본문·직접 호출 | `screen=providerSetup` · `configCase=untrusted` · `trustReview` · `trusted` · `trustChanged` · `trustExpired` · `trustRevoked` · `trustLegacy` · `extraProvider` | 프로젝트를 처음 열고 출처의 상태를 확인한다. 허용 후, 파일이 바뀐 후와 철회한 뒤 다시 본다. | 허용 전에는 작업자에게 프로젝트 스킬의 목록, 본문, 명령 후보를 제공하지 않는다. 직접 입력도 승인 확인을 지난다. 새 제공자도 확인 전에는 같은 상태다. |
| 같은 이름의 스킬 출처 선택 | `screen=providerSetup` · `configCase=product` · `device` · `project` · `self` · `deviceConfirm` · `projectConfirm` · `selfConfirm` · `deviceUse` · `projectUse` · `selfUse` · `undo` · `undoDone` · `sourceChanged` · `sourceLocked` · `sourceBlocked` · `sourceError` | 제품 기본값, 기기, 현재 프로젝트, 제품 자체를 고치는 저장소에서 같은 이름을 확인한다. | 소유자가 ‘제품 스킬 대신 쓰기’를 직접 확인한 범위에서만 바꾼다. 취소·복원·변경 뒤 재확인과 필수 스킬 보호를 구분한다. |
| 스킬과 하위 에이전트 추가 | `screen=providerSetup` · `configCase=create` · `newSkill` · `newAgent` · `invalidName` · `duplicate` · `noFolder` · `createFailed` · `created` · `readBack` · `readUnknown` | 종류와 저장 범위를 고른 뒤 파일을 저장하고 실제 도구가 읽은 목록과 대조한다. | 실제 폴더와 형식을 확인할 수 없으면 만들 수 없다. 저장과 다시 읽음을 별개로 표시한다. 실패할 때 입력을 보관한다. |
| 도구 설정 파일과 보호 범위 | `screen=providerSetup` · `configCase=files` · `unavailable` · `blocked` · `view` · `edit` · `fileInvalid` · `fileConflict` · `fileFailed` · `fileSaved` · `fileMissing` · `fileOffline` | 공개 가능한 설정 목록을 연다. 직접 고친 뒤 저장하거나 취소한다. | 민감한 파일의 이름·내용을 목록과 상세에 공개하지 않는다. 위치 미확인, 파일 없음, 형식 오류, 저장 충돌과 연결 끊김을 구분한다. |

### 13.52 PM 작업 시작, 승인과 팀 결과 보완

[PM과 Swarm](../design/nara/TEAM-WORK.md)의 같은 대화·목록·작업판에서 본다. 제품에서 실패가 보고된 조건과 시안의 목표 동작을 나눴다. 대기 카드의 원문은 가상의 입력이다. 화면에서는 실제 명령을 실행하지 않는다.

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 개발 한 건과 PM 진입 두 곳 | `screen=teamWork` · `teamCase=soloPlan` · `soloChat` · `soloRejected` · `soloRunning` · `soloDone` | 프로젝트와 대화에서 같은 한 건짜리 계획을 연다. | 양쪽에 같은 계획과 승인·거절 동작을 보인다. 승인 뒤 작업자 연결을 확인한다. 완료는 run.done 근거가 있어야 한다. |
| 진행 방식, 권한, 리뷰어 준비 | `screen=teamWork` · `teamCase=needFlow` · `flowOptions` · `flowUnavailable` · `noPermission` · `permissionInfo` · `noReviewer` | 계획에 진행 방식이 없거나 권한과 리뷰어가 준비되지 않았다. | 승인 전 이유를 보인다. 가능한 방식만 직접 고른다. 권한을 자동으로 높이지 않는다. 조건을 갖춘 다음 다시 확인한다. |
| 시작 거절, 결과 유실, 작업자 미연결 | `screen=teamWork` · `teamCase=startRefused` · `startUnknown` · `startFound` · `startAbsent` · `orphan` · `orphanInfo` | 시작 이후 실행이 없거나 아직 작업자가 붙지 않았다. | 시작 거절이 확실하면 파일 잠금을 푼다. 실행 여부를 모르면 보류한다. 작업자가 없으면 막힘과 다음 행동 한 개를 보인다. 다시 확인하면 같은 실행으로 돌아온다. |
| 같은 폴더의 다른 대화 | `screen=teamWork` · `teamCase=folderWaiting` · `folderPrior` · `folderReading` · `folderFree` · `folderChanged` | 다른 대화가 같은 폴더에 대한 승인을 기다린다. | 같은 파일에 쓸 위험이 있으면 대기 이유를 알린다. 쓰기 격리가 확인된 읽기 작업만 계속한다. 변경 기록이 있어야 충돌을 알린다. |
| PM 결과 제출과 빈 답변 | `screen=teamWork` · `teamCase=submitUnavailable` · `submitMissing` · `submitReceived` · `noFinalText` | 제출 도구가 없거나 최종 응답이 비어 있다. | 도구 연결 실패, 결과 유실, 결과만 있고 별도 답변 없음, 둘 다 없음을 나눈다. 받은 결과는 남기고 오류는 실제 도구 이름을 쓴다. |
| 도구 승인 원문과 처리 기록 | `screen=teamWork` · `teamCase=requestNow` · `requestReadonly` · `requestSent` · `requestLost` · `requestAllowed` · `requestDenied` · `requestRestarted` · `requestChanged` | 같은 요청을 결정 권한이 있는 기기와 보기 전용 기기에서 연다. | 결정 가능한 대기 요청만 입력 원문과 해당 턴의 요청을 보여 준다. 요청을 처리하거나 서버가 재시작한 뒤에는 가린 내용만 표시한다. 전송이 불확실하면 조회만 한다. |
| 요청별 기한, 중복 번호와 편집 권한 | `screen=teamWork` · `teamCase=requestShort` · `requestToolEnded` · `requestLate` · `requestCollision` · `requestWrite` · `requestVersion` | 실행 도구가 먼저 요청을 닫거나 두 프로세스에서 같은 번호를 보낸다. | 실행 도구가 알린 기한을 표시한다. 취소·늦은 응답·기한 만료·사용자 거절을 구분한다. 결정은 해당 요청에만 적용한다. 파일 버전이 바뀐 승인에는 다시 묻는다. |
| 팀 결과가 빠진 답과 묶은 답 | `screen=teamWork` · `teamCase=replyGap` · `replyOther` · `combinedReply` · `inputWaiting` · `inputSilent` | 먼저 온 답 뒤에 팀 결과 또는 사용자 응답을 기다린다. | 받은 답은 남긴다. 결과 없이 닫히면 ‘팀 결과가 빠졌을 수 있어요’를 보이고 완료로 세지 않는다. 한 답이 여러 결과를 포함할 수 있다. 600초 무응답에서 사용자 대기 시간은 뺀다. |
| 이어 하기와 팀원의 마지막 답 | `screen=teamWork` · `teamCase=resumedEmpty` · `childRecord` · `childPending` | 복구 첫 신호가 비어 있거나 팀원 상태와 마지막 답이 다르다. | 빈 신호는 답·사용량 0·입력 종료로 쓰지 않는다. 팀원 마지막 답과 PM의 결과 확정을 나눈다. 실행 상태를 확정할 수 없으면 미확인이다. |
| 한 명 중단과 개발 서버 | `screen=teamWork` · `teamCase=stopChild` · `stopAborted` · `stoppingChild` · `stoppedChild` · `stopUnavailable` · `devServerStop` · `devServerKeep` | 다른 팀원과 리더가 일하는 중 한 명만 멈춘다. | 개별 중단을 지원할 때만 한 명을 선택한다. 실행 중인 명령까지 끝난 뒤 취소로 표시한다. 대화 중단이면 그 대화의 개발 서버도 확인한다. 정상 완료면 유지한다. |
| 중단 구간의 토큰과 최종 집계 | `screen=teamWork` · `teamCase=resumePartial` · `recoveredLog` · `noLog` · `cumRecovered` · `cumCommand` · `cumRepeatedLoss` · `incompleteFinal` | 중단 전 사용량을 되찾아 다음 턴과 상한에 반영한다. | 임시값을 같은 구간의 기록으로 교체한다. 누적값은 변화량만 더한다. 팀원이 이미 포함됐거나 구분할 수 없으면 더하지 않는다. 불완전한 값은 ‘약’으로 남긴다. |

### 13.53 봇의 작업, 멈춤과 확인

사용자가 확인할 근거와 행동만 대화에 보인다. 실행 한도는 경로별로 적용한다. [판단 근거와 적용 순서](../design/nara/START.md) · [공통 부품](../design/nara/design-system.html?part=botLoop)

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 목표와 확인한 자료 | `screen=botLoop` · `loopCase=inspect` · `chooseScope` · `month` · `answer` · `evidence` · `mismatch` | 사용자가 의견 정리를 부탁한다. 범위가 빠지거나 근거가 다른 경우도 있다. | 자료 범위를 먼저 확인한다. 답변에는 확인한 수와 출처만 남긴다. 기간이 다르면 합치지 않는다. |
| 일부 확인과 스킬 사용 의사 | `screen=botLoop` · `loopCase=partial` · `partAnswer` · `unavailable` · `choiceKept` · `optional` | 자료 일부가 없거나 사용자가 스킬 사용을 정한다. | 확인한 부분과 남은 자료를 나눈다. 거부 의사를 다시 쓴 요청에도 유지한다. 선택한 본문만 읽는다. |
| 같은 실패와 새 자료 | `screen=botLoop` · `loopCase=retry` · `repeated` · `changed` · `noTool` | 조회가 실패하거나 확인할 자료가 추가된다. | 읽지 못한 범위만 다시 확인한다. 같은 실패가 반복되면 자동 재시도를 멈춘다. 새 자료는 먼저 중복을 확인한다. |
| 봇의 도구 요청과 권한 | `screen=botLoop` · `loopCase=safeRead` · `noAccess` · `approvedRead` · `denied` · `safeDenied` | 대화 중 자료 한 묶음의 읽기를 요청한다. | 승인 권한과 범위, 보기 전용, 거절과 정책 차단을 구분한다. 허용 범위를 넓히지 않는다. |
| 중복과 중단, 실행 한도 | `screen=botLoop` · `loopCase=duplicate` · `stopping` · `stopped` · `stopUnconfirmed` · `unknown` · `sharedStopped` · `cost` | 같은 조사, 사용자 중단, 중단 확인 지연 또는 사용 한도가 있다. | 중복을 시작하지 않는다. 중단 요청과 확인, 미확인과 자동 작업 잠김, 비용 한도를 나눈다. |
| 직접 API 한도와 권한 | `screen=botLoop` · `loopCase=rounds` · `tools` · `time` · `directAsk` · `directChanged` | 직접 API 실행이 한도에 닿거나 권한이 달라진다. | 모델 호출 8회, 도구 16회, 120초의 상한을 구분한다. 비대화형 외부 도구가 승인을 요구하면 실행과 승인 생성을 막는다. |
| 이미 허용한 검사 알림 | `screen=botLoop` · `loopCase=duplicateEvent` · `resolved` · `alert` · `ignored` · `observed` · `noWatch` | 허용한 프로젝트에서 검사가 실패했다. | 중복과 해결된 일은 기록에서만 확인한다. 새 문제만 사용자에게 제안한다. 사용자가 닫아도 작업을 배정하지 않는다. |
| 문서 초안과 확정 | `screen=botLoop` · `loopCase=invalidDraft` · `draft` · `rejected` · `expired` · `revised` · `nextDraft` · `rejectedNext` · `waitSeal` · `sealed` · `resealed` | 고객 안내 초안을 만들고 소유자가 검토한다. | 검증, 거절, 만료, 원본 변경, 새 승인, 확정 기록을 나눈다. 버전을 바꿔도 원본과 외부 발송에 영향을 주지 않는다. |
| 메일 발송과 응답 유실 | `screen=botLoop` · `loopCase=askSend` · `notSent` · `mailChanged` · `pendingSend` · `noReceipt` · `sent` | 확정한 안내를 외부에 보낼 때다. | 발신 계정과 받는 곳, 본문을 확인한다. 대상이 바뀌면 다시 확인한다. 발송 증거가 없으면 재전송하지 않는다. |
| 코드 작업과 실제 동작 | `screen=botLoop` · `loopCase=askCoding` · `codingDenied` · `coding` · `claimsDone` · `verifyFailed` · `issueDetail` · `done` · `disconnected` | 파일 변경이나 UI 확인이 필요한 개발 요청이다. | 승인 전에는 실행하지 않는다. 보고, 명령 통과, 실제 동작, run.done을 나누고 연결이 끊기면 기존 실행을 조회한다. |

### 13.54 웹 사용량과 채널 연결 관리

| 확인할 일 | 선택자 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| Web (사용량 기간 선택) | `testid:usage-range-day`, `testid:usage-range-week`, `testid:usage-range-month` | 사용량 오버레이(`nara-usage-overlay.tsx`)의 기간 버튼 묶음 | 일·주·월 중 하나를 누르면 `aria-pressed`가 선택된 항목으로 옮겨 가고 `onRangeChange`로 해당 기간 데이터를 다시 그린다. |
| 채널 연결 해제 | `testid:unified-disconnect-btn-*`, `testid:connector-disconnect-btn-*` | 채널 연결 목록(`disconnect-button.tsx`). 외부 커넥터는 `unified-disconnect-btn-<kind>`, 일반 커넥터는 `connector-disconnect-btn-<provider>`다. | 버튼을 누르면 연결 해제 확인 창이 열린다. 비활성·권한 없음·오프라인·식별자 없음 상태에서는 눌리지 않는다. |
| 상태 바 계정 한도 | `testid:statusbar-quota-*`, `testid:statusbar-quota-account-*` | 하단 상태 바(`ambient-bar.tsx`)에 제공자 한도 정보가 있을 때. 제공자별 첫 계정은 `statusbar-quota-<provider>`, 추가 계정은 `statusbar-quota-account-<accountKey>`다. | 한도 항목을 누르면 팝오버가 열려 계정 이름·상세 안내와 사용량 리포트(`/reports`), 계정·전환 설정(`/settings`) 링크를 보여 준다. |

### 13.55 현재 대화의 예약과 에이전트

| 확인할 일 | 시안 경로 | 진입 조건 | 조작과 확인할 결과 |
|---|---|---|---|
| 현재 대화의 예약 초안 | `screen=threadActivity` · `activityCase=confirm` | 이 대화에서 시간과 할 일을 말한다. | 초안에 할 일과 시간대, 다음 실행 3회를 표시한다. 한 번만 요청하면 반복할지 묻고 선택 전에는 시간을 제안하지 않는다. 시간이나 할 일이 모호하면 되묻는다. 확인 전과 취소 후 실행은 0회다. 한 번 확인하면 원래 대화에서만 켜진다. |
| 예약별 관리와 실행 결과 | `screen=threadActivity` · `activityCase=active` | 예약을 켜고 현재 대화에서 관리한다. | 선택한 예약만 편집·실행·정지·재개·삭제한다. 다른 작업 중이거나 서버가 꺼져 놓친 회차는 건너뛴다. 다른 작업 중 수동 실행과 무인 승인 요청은 거절한다. 사유를 보여 준다. 보관하면 끄고 복원해도 꺼 둔다. 켜진 예약이 있으면 목록을 보고 함께 삭제할지 확인한다. 목록이 바뀌면 다시 묻는다. 실행 조건은 다시 확인하며 이름만 바꾸면 바로 저장한다. 전체 자동화를 끄면 새 회차를 실행하지 않는다. |
| 예약 충돌과 연결 상태 | `screen=threadActivity` · `activityCase=conflict` | 확인 응답이 늦거나 다른 기기에서 일정을 바꾼다. | 이전 버전과 현재 버전을 구분한다. 응답이 없으면 다시 만들지 않고 상태를 조회한다. 권한이 없거나 연결이 끊기면 이전 값을 보호한다. 예약을 지원하지 않으면 실행 버튼을 숨긴다. PM 대화는 프로젝트 자동화로 안내한다. 설정의 대화 예약은 조회·이동·일시정지·삭제만 제공한다. |
| 이 대화의 에이전트와 이력 | `screen=threadActivity` · `activityCase=agents` | 오른쪽 스레드 또는 휴대폰 전체 화면에서 작업을 확인한다. | 진행·대기·이전 작업·실패 건수와 선택한 작업의 상세를 확인한다. 같은 실행은 한 번만 센다. 조회 중·조회 실패·미지원과 0건을 구분한다. 다른 대화의 예약과 작업은 보이지 않는다. |

### 13.56 웹 조작 요소의 식별자 찾기

고정된 글자로 시작하는 템플릿은 각 `${…}` 자리에 `*`를 하나씩 적는다. 예를 들어 `af-action-approve-${index}`는 아래 표에서 `af-action-approve-*`로 찾는다. 검사기는 별표 앞뒤의 글자와 별표 개수가 모두 같은지 확인한다. 특정 항목의 실제 값이나 더 짧은 접두사만 적으면 다른 식별자로 본다.

여러 항목이 있으면 대상 항목의 실제 값으로 별표를 바꿔 찾는다. 조작하기 전에 해당 항목의 이름과 선택한 대상을 대조한다. 조건에 따라 이름이 달라지면 각 조건에서 해당 이름을 확인한다.

#### 항목별 조작

| 확인할 곳 | 웹 식별자 |
| --- | --- |
| 도구 설치 | `testid:mcp-cfg-*`, `testid:mcp-provider-toggle-*`, `testid:mcp-secret-*` |
| 도구 마켓 | `testid:mcp-cat-*`, `testid:mcp-configure-*`, `testid:mcp-connector-open-*`, `testid:mcp-install-open-*`, `testid:mcp-test-*`, `testid:mcp-toggle-*`, `testid:mcp-uninstall-*` |
| 검증 자료 | `testid:qa-layer-filter-*` |
| 앱 정보 | `testid:about-dismiss-request-*` |
| 작업 요청 | `testid:ticket-row-*` |
| 작업 카드 승인과 제어 | `testid:af-action-approve-*`, `testid:af-action-decide-*-*`, `testid:af-action-spec-*` |
| 작업 카드 선택 | `testid:af-card-select-run-*`, `testid:af-card-title-*` |
| 작업 수신함 | `testid:af-inbox-decide-*` |
| 장애 보고 초안 | `testid:incident-occ-checkbox-*` |
| 장애 추적 | `testid:incident-track-*-build-sha256`, `testid:incident-track-*-build-version`, `testid:incident-track-*-issue`, `testid:incident-track-*-merge-sha`, `testid:incident-track-*-normal-confirmed`, `testid:incident-track-*-observed-build-ref`, `testid:incident-track-*-pr-merged`, `testid:incident-track-*-pr-url`, `testid:incident-track-*-premise-observed`, `testid:incident-track-*-provenance-verified`, `testid:incident-track-*-sample-id` |
| 검토 항목 | `testid:af-review-slot-effort-*`, `testid:af-review-slot-model-*` |
| 실행 내역 | `testid:af-run-tab-*` |
| 작업 시작 | `testid:af-start-flow-chip-*` |
| 작업 흐름 편집 | `testid:af-inspector-route-*`, `testid:af-stage-down-*`, `testid:af-stage-remove-*`, `testid:af-stage-up-*`, `testid:af-wf-default-provider-*`, `testid:af-wf-overview-item-*`, `testid:af-workflow-clone-*`, `testid:af-workflow-item-*` |
| 승인 검토 설정 | `testid:approval-file-toggle-*` |
| 프로젝트 보관 | `testid:archive-project-confirm-*` |
| 산출물 | `testid:artifact-strip-*` |
| 봇 카드 | `testid:af-link-only-*` |
| 봇 만들기 | `testid:create-bot-write-mode-*`, `testid:nl-chip-*` |
| 봇 생성 옵션 | `testid:blocked-host-resolve-*` |
| 봇 대시보드 | `testid:bot-dashboard-decision-confirm-*`, `testid:bot-dashboard-starter-*` |
| 봇 상태 | `testid:health-filter-*` |
| 봇 가져오기 안내 | `testid:bring-it-over-btn-*` |
| 봇 가져오기 | `testid:split-agent-*` |
| 봇 목록 | `testid:bot-row-menu-btn-*`, `testid:bots-attention-card-*`, `testid:bots-attention-paused-*` |
| 봇 기억 | `testid:bot-memory-approve-btn-*`, `testid:bot-memory-edit-btn-*`, `testid:bot-memory-edit-form-*`, `testid:bot-memory-forget-btn-*`, `testid:bot-memory-forget-confirm-btn-*` |
| 봇 언급 | `testid:bot-mention-option-*` |
| 봇 묶음 | `testid:install-pack-btn-*` |
| 봇 고정 스킬 | `testid:bot-unpin-skill-*` |
| 봇 연결 경로 | `testid:route-step-audio-*`, `testid:route-step-binding-*`, `testid:route-step-budget-*`, `testid:route-step-duration-*`, `testid:route-step-key-*`, `testid:route-step-media-kind-*`, `testid:route-step-resolution-*`, `testid:route-step-slot-*` |
| 봇 템플릿 | `testid:picker-my-bot-*`, `testid:template-category-*`, `testid:template-list-item-*`, `testid:use-template-btn-*` |
| 봇 동작과 대화방 답장 | `testid:autonomy-mode-btn-*`, `testid:bot-starter-chip-*`, `testid:bot-write-mode-*`, `testid:room-msg-reply-btn-*`, `testid:room-owner-card-commit-*-*`, `testid:room-owner-card-dismiss-*`, `testid:room-reply-option-bot-*` |
| 입력창의 스킬 제거 | `testid:composer-remove-skill-*` |
| 연결 안내 | `testid:wizard-kind-*` |
| 연결 목록 | `testid:channels-tab-*`, `testid:connections-channel-row-*`, `testid:connections-mcp-add-*`, `testid:connections-mcp-row-*`, `testid:connections-tab-*` |
| 연결 카드 | `testid:connector-configure-btn-*`, `testid:connector-dryrun-btn-*`, `testid:connector-save-btn-*`, `testid:connector-test-channel-*`, `testid:connector-test-toggle-*` |
| 연결 목록 | `testid:catalog-mcp-preset-btn-*`, `testid:catalog-mcp-test-btn-*` |
| 결정 지표 | `testid:decision-metrics-range-*`, `testid:decision-metrics-surface-*` |
| 메일과 소셜 계정 | `testid:unified-connect-btn-*` |
| 실행 컴퓨터 | `testid:execution-computer-stop-*`, `testid:execution-computer-worker-*` |
| 외부 봇 | `testid:external-bot-catalog-*`, `testid:external-bot-room-option-*`, `testid:external-bot-row-*` |
| 기능 설정 | `testid:feature-toggle-*` |
| 작업 흐름 상세 | `testid:flow-move-down-*`, `testid:flow-move-up-*`, `testid:flow-owner-input-*` |
| 상태 점검 | `testid:health-window-*d` |
| 프로젝트 요청 카드 | `testid:home-project-candidate-*` |
| 호스트 위치 | `testid:host-switcher-backend-*`, `testid:host-switcher-runner-*` |
| 수신함 항목 | `testid:inbox-open-detail-*` |
| 장애 목록 | `testid:incident-forward-diag-*`, `testid:incident-item-*` |
| 한도 복구 후 재개 | `testid:limit-policy-choice-*` |
| 검토 작업 트리 삭제 | `testid:review-worktree-removal-*` |
| 화면 미러링 | `testid:live-surface-switch-item-*` |
| 모바일 기기 점검 | `testid:mobile-inspector-node-*` |
| 모델 선택 | `testid:model-picker-account-*` |
| 질문 선택 | `testid:question-dock-option-*` |
| 보낸 메시지 | `testid:nara-sent-recall-*`, `testid:nara-sent-resend-*` |
| 실행 중지 | `testid:nara-stop-btn-*` |
| 대화 시작 항목 | `testid:starter-card-*`, `testid:starter-issue-draft-*`, `testid:starter-issue-view-*` |
| 장애 재현 | `testid:oncall-repro-item-*` |
| 담당자 자동 전환 | `testid:owner-auto-rotate-toggle-*` |
| 기기 연결 | `testid:confirm-code-input-*`, `testid:confirm-owner-toggle-*`, `testid:confirm-pairing-btn-*`, `testid:pairing-confirmation-code-dismiss-*`, `testid:pairing-scope-*`, `testid:revoke-pairing-btn-*` |
| 개인 작업 | `testid:personal-action-row-*` |
| 작업 관리 | `testid:pm-starter-issue-draft-*`, `testid:pm-starter-issue-view-*` |
| 작업별 질문과 승인 메뉴 | `testid:pm-choice-approve-*`, `testid:pm-choice-feedback-*`, `testid:pm-choice-revise-*`, `testid:pm-question-input-*`, `testid:pm-question-submit-*`, `testid:pm-result-approve-*`, `testid:pm-result-feedback-*`, `testid:pm-result-revise-*`, `testid:pm-send-approve-*`, `testid:pm-send-check-*-*`, `testid:pm-send-deny-*`, `testid:pm-send-note-*`, `testid:pm-task-menu-pause-*`, `testid:pm-task-menu-resume-*`, `testid:pm-task-more-*` |
| 작업 목록 필터와 이어가기 | `testid:pm-work-task-continue-*`, `testid:pm-work-tasks-filter-*` |
| 프로젝트 | `testid:project-tab-*` |
| 프로젝트 저장소 | `testid:github-page-*`, `testid:github-state-*`, `testid:issue-assignee-btn-*`, `testid:issue-detail-open-*`, `testid:issue-start-*` |
| 프로젝트 그룹 | `testid:sidebar-project-delete-*`, `testid:sidebar-project-new-task-*`, `testid:sidebar-project-task-*`, `testid:sidebar-project-task-delete-*`, `testid:sidebar-project-task-pin-*`, `testid:sidebar-project-task-rename-input-*`, `testid:sidebar-project-toggle-*` |
| 프로젝트 스킬 확인 | `testid:composer-skill-option-*`, `testid:project-skill-toggle-*-*` |
| 프로젝트 목록 | `testid:projects-list-item-*`, `testid:projects-pinned-unpin-*` |
| 프로젝트 전환 | `testid:promote-to-project-*` |
| 계정 목록 | `testid:add-account-provider-*`, `testid:pick-project-default-*`, `testid:provider-account-detail-btn-*`, `testid:provider-account-login-btn-*`, `testid:provider-index-item-*` |
| 명령줄 도구별 업데이트 | `testid:provider-cli-auto-consent-cancel-*`, `testid:provider-cli-auto-consent-confirm-*`, `testid:provider-cli-auto-toggle-*`, `testid:provider-cli-confirm-install-cancel-*`, `testid:provider-cli-confirm-install-confirm-*`, `testid:provider-cli-later-btn-*`, `testid:provider-cli-post-check-recheck-*-*`, `testid:provider-cli-refresh-btn-*`, `testid:provider-cli-reinstall-btn-*-*`, `testid:provider-cli-reinstall-reload-*`, `testid:provider-cli-update-btn-*` |
| 연결 진단 | `testid:provider-contract-toggle-*` |
| 실행 환경 설정 | `testid:runtime-env-inherit-toggle-*` |
| 로컬 검증 세션 | `testid:qa-local-browser-close-*` |
| 검증 환경 | `testid:qa-artifact-open-*`, `testid:qa-attempt-select-*-*`, `testid:qa-cancel-btn-*-*`, `testid:qa-rerun-btn-*` |
| 오른쪽 패널 | `testid:nara-overview-toggle-*` |
| 반복 작업 편집 | `testid:routine-confirm-delete-*`, `testid:routine-delete-btn-*`, `testid:routine-edit-btn-*`, `testid:routine-test-run-*`, `testid:routine-toggle-*`, `testid:routine-weekday-*` |
| 예약 목록 | `testid:schedules-bot-routine-*` |
| 예약 설정 | `testid:settings-schedule-row-*` |
| 검색 | `testid:search-recent-row-*` |
| 기본 설정 | `testid:provider-toggle-*` |
| 알림 분류 | `testid:notifications-cat-*` |
| 대화별 에이전트 이력 | `testid:session-agent-open-*` |
| 대화별 예약 확인 | `testid:session-schedule-confirm-*` |
| 사이드바 | `testid:sidebar-bot-menu-btn-*` |
| 묶음 승인 | `testid:swarm-slice-retry-*` |
| 묶음 수정 | `testid:swarm-revise-command-*`, `testid:swarm-revise-paths-*`, `testid:swarm-revise-task-*` |
| 작업 검증 | `testid:qa-create-platform-*` |
| 일상 모드와 관점 | `testid:everyday-lens-*`, `testid:everyday-mode-*` |
| 작업판 | `testid:work-board-bot-*`, `testid:work-board-tab-*` |
| 작업 목록 | `testid:work-item-block-*`, `testid:work-item-drop-*`, `testid:work-item-evidence-*`, `testid:work-item-reopen-*`, `testid:work-item-start-*`, `testid:work-item-verify-*` |
| 작업 흐름 구성 | `testid:handoff-approve-*`, `testid:handoff-reject-*`, `testid:workflow-bot-turn-assignee-*`, `testid:workflow-bot-turn-output-*`, `testid:workflow-bot-turn-prompt-*`, `testid:workflow-dry-run-*`, `testid:workflow-run-*`, `testid:workflow-run-inspect-*`, `testid:workflow-skill-toggle-*`, `testid:workflow-trial-start-*` |

#### 고정 이름으로 찾는 조작

| 확인할 곳 | 웹 식별자 |
| --- | --- |
| 알림 열기와 닫기 | `testid:attention-toast-dismiss-btn`, `testid:attention-toast-open-btn` |
| 자동화 시작 세트 | `testid:panel-add-starter-set-btn` |
| 봇 프로젝트 선택 | `testid:bot-project-select` |
| 입력창의 스킬 전환 | `testid:composer-promote-slash-skills-btn` |
| 대화 인계 재시도와 취소 | `testid:context-handoff-cancel`, `testid:context-handoff-retry` |
| 설치 출처 확인 | `testid:install-origin-cancel-btn`, `testid:install-origin-confirm-btn`, `testid:install-origin-confirm-checkbox`, `testid:install-origin-recheck-btn` |
| 대화 인계 방식 선택 | `testid:handoff-mode-fork`, `testid:handoff-mode-in-thread`, `testid:handoff-submit-btn` |
| 새 대화 설정과 도구 | `testid:new-session-settings-toggle`, `testid:new-session-tools-toggle` |
| 계획 검토와 수정 | `testid:plan-approval-approve-btn`, `testid:plan-approval-revise-btn`, `testid:plan-approval-revise-input`, `testid:plan-approval-revise-submit-btn`, `testid:plan-approval-stop-btn` |
| 작업 대화 이어가기 | `testid:work-task-session-continue` |
| 팀 작업 이어가기 | `testid:pm-team-continue-btn` |
| 프로젝트 스킬 확인 | `testid:new-session-skill-picker-refresh-btn`, `testid:project-skills-cancel-btn`, `testid:project-skills-refresh-btn`, `testid:project-skills-save-btn` |
| 기억 불러오기 | `testid:recall-memory-retry` |
| 오른쪽 패널의 에이전트 탭 | `testid:overview-agents-open-tab` |
| 대화별 에이전트 이력 | `testid:session-agents-load-more`, `testid:session-agents-refresh`, `testid:session-agents-scope-active`, `testid:session-agents-scope-past` |
| 대화별 예약 초안 | `testid:session-schedule-cadence-input`, `testid:session-schedule-create-draft-btn`, `testid:session-schedule-draft-form`, `testid:session-schedule-new-btn`, `testid:session-schedule-prompt-input`, `testid:session-schedule-title-input` |
| 상태를 읽지 못한 안내 닫기 | `testid:snapshot-unreadable-dismiss` |
| 시작 세트 추가 | `testid:add-starter-set-btn` |
| 음성 입력 대상 확인 | `testid:voice-accept-target` |
| 작업 흐름 시험 실행 | `testid:workflow-trial-adopt-btn`, `testid:workflow-trial-cancel-btn`, `testid:workflow-trial-close-btn`, `testid:workflow-trial-confirm-btn`, `testid:workflow-trial-delete-btn`, `testid:workflow-trial-load-tools-btn`, `testid:workflow-trial-lookup-btn`, `testid:workflow-trial-lookup-input`, `testid:workflow-trial-rerun-btn`, `testid:workflow-trial-run-immediately` |
