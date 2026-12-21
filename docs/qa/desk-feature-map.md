# AgentFlow Desk User-POV Feature Map (GPUI · Web · iOS · Android)

토큰 접두사(`testid:` Web · `gpui-id:` GPUI · `ios-id:` iOS · `android-tag:` Android · `api:` Server)는 `af-feature-map-check` 및 `.agent-flow/arch-rules.toml`(`control-desk-sync`)가 실제 소스·락과 대조 검증합니다.

---

## 0. 공통 사전 조건 (Baseline Preconditions)

1. `desk-doctor --json`이 종료 코드 `0`과 `drivable: true`를 반환해야 합니다.
2. `api:/api/health`와 `api:/api/host/status`가 정상 응답하고 `hostMode`가 `boot-hold`·`quarantine`·`adopting`이 아니어야 합니다.
3. 상태를 바꾸는 검증은 GPUI의 격리 `--worktree` 또는 전용 임시 `--home`에서 수행합니다.
4. 자동 검증에서 유료 LLM API를 호출하지 않으며, 모바일 기기는 명시적 `deviceId`(UDID·시리얼)로 지정합니다.
5. GPUI 전역 단축키: `secondary-1`(홈), `secondary-2`(인박스), `secondary-4`(QA·작업), `secondary-5`(설정), `secondary-6`(봇), `secondary-k`(전역 검색).

---

## 1. 홈·프로젝트·세션 시작 (Home / Projects / Sessions)

사용자가 Desk에 진입해 프로젝트를 등록·선택하고 새 코딩·PM 세션을 시작해 응답을 확인하는 핵심 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:desk-app-root`, `gpui-id:task-list-pane`, `gpui-id:sidebar-add-project-btn`, `gpui-id:home-new-task-btn`, `gpui-id:project-new-task-btn`, `gpui-id:project-tab-chat`, `gpui-id:project-tab-tasks-pr`, `gpui-id:thread-pane`, `gpui-id:thread-composer-card`, `gpui-id:thread-send-btn`, `gpui-id:header-search-pill-btn`, `gpui-id:global-search-modal` | `desk-doctor` 통과, 격리 `--worktree` | 사이드바에서 프로젝트 추가 또는 선택 → `작업 · PR` / 채팅 탭 전환 → `gpui-id:thread-composer-card` 입력 후 `gpui-id:thread-send-btn` 전송 → `gpui-id:thread-pane`에 턴 표시, `secondary-k`로 `gpui-id:global-search-modal` 열림 |
| Web | `testid:app-sidebar`, `testid:sidebar-home`, `testid:sidebar-projects`, `testid:add-project-submit`, `testid:project-tabs`, `testid:project-chat-view`, `testid:session-inline-decision`, `testid:project-work-view`, `testid:new-session`, `testid:new-session-preflight`, `testid:mobile-nav-button`, `testid:mobile-nav` | 격리 로컬 서버, 인증 쿠키 | `testid:sidebar-projects`에서 프로젝트 선택 → `testid:new-session`에서 사전 확인(`testid:new-session-preflight`) 완료 후 프롬프트 전송 → 좁은 폭(`390x844`)에서 `testid:mobile-nav-button`으로 `testid:mobile-nav` 열림, 수평 오버플로 0 |
| iOS | `ios-id:home-drawer-button`, `ios-id:home-status-pill`, `ios-id:home-attention-toggle`, `ios-id:resumable-sessions-banner`, `ios-id:composer-model-chip`, `ios-id:working-card-status`, `ios-id:working-card-stop` | 인증된 Tailscale HTTPS 페어링, 부팅된 시뮬레이터 UDID | 홈에서 `ios-id:home-status-pill`과 `ios-id:home-drawer-button` 확인 → 프로젝트 목록이 `api:/api/snapshot`과 일치 → 지원 모델 선택 시 `ios-id:composer-model-chip`을 열면 `추론 강도` 섹션이 노출됨 확인 → 실행 중 작업 카드(`ios-id:working-card-status`)와 중지 버튼(`ios-id:working-card-stop`) 동작 |
| Android | `android-tag:composer-voice-mic`, `android-tag:composer-voice-banner`, `android-tag:composer-voice-open-settings` | 인증된 Tailscale HTTPS 페어링, `adb devices` 시리얼 지정 | 프로젝트 조회가 `api:/api/snapshot`과 일치하고, 세션 컴포저의 음성 입력 컨트롤(`android-tag:composer-voice-mic`) 및 권한 배너(`android-tag:composer-voice-banner`, `android-tag:composer-voice-open-settings`)가 UI 계층에 노출됨(기타 화면 요소는 Compose 의미 라벨·텍스트 계층으로 검증) |
| Server API | `api:/api/health`, `api:/api/host/status`, `api:/api/snapshot`, `api:/api/projects`, `api:/api/sessions`, `api:/api/sessions/resumable` | 루프백 또는 인증된 세션 | 인증 없는 `api:/api/snapshot`은 `401`, 인증된 호출은 등록된 프로젝트·세션 목록 반환 |

### 1.1 새 세션 시작 카드·가이드 (New Session Starters)

새 세션 화면(`testid:new-session`)에서 예시 프롬프트 시작 카드와 빠른 가이드를 열고 접으며, 기존 초안이 있을 때 이어 붙이기·교체·유지 및 교체 되돌리기를 제어하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:starter-card-guide`, `testid:starter-collapsed-guide`, `testid:starter-expand-mobile`, `testid:starter-guide-close`, `testid:starter-hide`, `testid:starter-overwrite-append`, `testid:starter-overwrite-keep`, `testid:starter-overwrite-replace`, `testid:starter-reopen`, `testid:starter-undo-replace` | 새 세션(`testid:new-session`) 진입 | `testid:starter-card-guide`로 빠른 가이드 열고 `testid:starter-guide-close`로 닫기 → 좁은 모바일 폭에서 `testid:starter-expand-mobile`로 추가 시작 카드 펼치기·접기 → `testid:starter-hide`로 패널 숨긴 뒤 접힌 바에서 `testid:starter-collapsed-guide` 또는 `testid:starter-reopen` 동작 → 기존 초안이 있을 때 시작 카드 클릭 시 덮어쓰기 대화창에서 `testid:starter-overwrite-append`·`testid:starter-overwrite-replace`·`testid:starter-overwrite-keep` 선택, 교체 후 `testid:starter-undo-replace`로 직전 초안 복구 |

---

### 1.2 프로젝트 확인과 이슈 질문 초안

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:new-session-project-name` | 프로젝트에서 새 대화 열기 | 상단 프로젝트 이름과 본문 이름을 대조한 뒤 이름을 눌러 해당 프로젝트로 돌아간다. 세션은 생성되지 않는다. |
| Web | `testid:pm-d-guide` | 메시지가 없는 프로젝트 담당자 대화. 홈 ‘프로젝트 이어가기’에서 프로젝트를 고르거나 `/projects/$projectId`를 연다. | 안내 영역에서 선택한 프로젝트 이름을 확인한다. 입력창 위에 ‘글 다듬기’·‘할 일 정리하기’·‘현재 상태 정리하기’ 예시와 ‘보내기 전에 내용을 고칠 수 있어요.’ 안내가 보인다. GitHub가 연결되지 않은 프로젝트에는 이슈 예시가 없다. 화면을 열기만 해서는 전송하지 않는다. |
| Web | `testid:starter-issue-detail-close`, `testid:starter-issue-open-session`, `testid:starter-issue-draft-from-detail` | 연결된 대화가 있는 열린 이슈 | 상세를 열어 저장소와 번호를 확인하고 닫는다. 다시 열어 연결된 대화를 확인한다. 새 대화에서 상세를 다시 열고 질문을 초안에 넣는다. 어느 단계에서도 전송하지 않는다. |
| Web | `testid:starter-issue-unlink`, `testid:starter-issue-blocked-unlink` | 첨부가 있는 새 대화의 이슈 질문 초안 | 연결을 직접 해제하거나 이슈가 닫혀 전송이 차단된 뒤 해제한다. 두 경우 모두 글과 첨부를 유지하고 자동으로 보내지 않는다. |
| Web | `testid:pm-starter-undo-replace`, `testid:pm-starter-issue-unlink`, `testid:pm-starter-issue-blocked-unlink` | 프로젝트 담당자 대화에 글과 첨부가 있는 상태 | 이슈 질문으로 교체한 뒤 되돌려 원문과 첨부를 확인한다. 이슈를 다시 선택해 직접 연결을 해제하거나 전송 전 재검증에서 차단된 뒤 해제한다. 글과 첨부는 남는다. |
| Web | `testid:starter-last-failure-link` | 해당 프로젝트 최신 에이전트 대화의 마지막 턴이 실패한 상태에서 새 대화(`testid:new-session`) 진입 | 실패 배지·제목을 눌러 원본 실패 세션으로 이동하며 초안과 첨부를 유지하고 새 세션 생성·전송 0건을 확인한다. 이후 턴이 성공하거나 타 프로젝트·로그아웃 전환 시 링크가 즉시 사라진다. |

### 1.3 셸 탐색·모바일 하단 탭·세션 작업 기록·세션 자동 압축

전역 상단·하단 바, 사이드바 프로젝트 필터, 모바일 하단 탭 바, 공용 액션 시트와 세션 상세 패널의 작업 기록·자동 컨텍스트 압축 덮어쓰기를 제어하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (셸·공용 시트) | `testid:ambient-connection-menu`, `testid:statusbar-today`, `testid:sidebar-filter-input`, `testid:action-sheet-close-btn` | 인증된 데스크톱·모바일 세션 (`ambient-bar.tsx`, `sidebar.tsx`, `action-sheet-dialog.tsx`) | E-Stop 해제 상태에서 `testid:ambient-connection-menu`를 클릭해 연결 상태 팝오버와 네트워크·채널 설정 링크를 연다. 하단 상태 바 `testid:statusbar-today`로 `/reports` 화면으로 이동한다. `testid:sidebar-filter-input`에 검색어를 입력해 사이드바 프로젝트 목록을 실시간 필터링한다. 공용 액션 시트 상단 `testid:action-sheet-close-btn`으로 시트를 닫고 호출 트리거로 포커스를 복원한다. |
| Web (모바일 하단 탭) | `testid:mobile-tab-home`, `testid:mobile-tab-inbox`, `testid:mobile-tab-projects`, `testid:mobile-tab-bots` | 휴대폰과 터치 태블릿(`useViewport`, `mobile-nav.tsx`) | 휴대폰에는 홈(`/`), 확인(`/inbox`), 프로젝트(`/projects/$projectId`, 활성 프로젝트가 없으면 서랍 열기) 3개를 표시한다. 태블릿에는 봇(`/bots`)을 추가한다. 휴대폰은 서랍의 내 봇과 그룹에서 봇을 연다. 현재 탭에는 `data-active="true"`와 `aria-current="page"`를 반영한다. |
| Web (세션 작업 기록) | `testid:work-items-tab-list`, `testid:work-items-tab-history`, `testid:work-items-refresh-btn`, `testid:work-item-title-input`, `testid:work-item-constraint-input`, `testid:work-item-create-btn` | 세션 상세 작업 기록 패널(`work-items-panel.tsx`, `run.done`과 분리된 복구 보조 원장) | `testid:work-items-tab-list`와 `testid:work-items-tab-history`로 열린 항목과 종결·변경 이력을 전환하고 `testid:work-items-refresh-btn`으로 목록·이력 쿼리를 새로고침한다. 쓰기 가능 세션에서 `testid:work-item-title-input`과 선택적 `testid:work-item-constraint-input`을 입력해 `testid:work-item-create-btn`으로 항목을 저장한다(읽기 전용 세션에서는 입력과 저장이 비활성화된다). |
| Web (세션 자동 압축) | `testid:compaction-threshold-input`, `testid:compaction-apply-custom`, `testid:compaction-delegate-provider`, `testid:compaction-release-override` | 열린 세션의 상세 패널(`details-panel.tsx`, `PATCH /api/sessions/{id}`) | `testid:compaction-threshold-input`에 1–100% 임계값을 입력하고 `testid:compaction-apply-custom`으로 세션별 임계값(`autoCompactMode: "custom"`)을 저장한다. `testid:compaction-delegate-provider`로 프로바이더 기본 압축에 위임하거나 `testid:compaction-release-override`로 세션 덮어쓰기를 해제(`inherit`)하고 세션 사용량·스냅샷 상태를 갱신한다. |
| Web (하위 작업 중지) | `testid:subagent-stop-button`, `testid:child-thread-stop-button` | 제어 가능한 하위 작업을 두 개 실행한다. | 작업 카드와 하위 대화 패널에서 각각 한 작업만 멈춘다. 선택한 작업에만 중지 요청을 보내고 다른 작업은 유지한다. 관찰 전용이면 버튼을 숨긴다. |
| Web (대화 최신 이동) | `testid:transcript-latest-btn` | 대화 타임라인을 위로 스크롤해 최하단이 아닌 상태(`transcript.tsx`) | 하단 고정 바(`transcript-latest-bar`)에 노출된 `testid:transcript-latest-btn`을 클릭하면 자동 스크롤 추적을 복원하고 최신 메시지로 이동한다. |
| Web (단축키 모달 닫기) | `testid:shortcuts-dialog-close-btn` | 키보드 단축키 모달(`ShortcutsDialog`, `shortcuts.tsx`)이 열린 상태 | 우측 상단 `testid:shortcuts-dialog-close-btn`(`size-11 min-h-11 min-w-11`, `16px`·`20px` 큰 글자 양쪽 `>= 44×44px` 터치 타깃)을 클릭·터치해 단축키 모달을 닫는다. |

## 2. 1:1 봇 대화·스트리밍·단계 상태 (1:1 Bot Chat + Phase / Streaming)

사용자가 개별 봇을 열거나 생성해 1:1 대화를 보내고, 작업 중(working)·스트리밍(streaming)·완료 단계 및 브라우저 승인 벽 상태를 확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:bots-pane`, `gpui-id:bots-composer-card`, `gpui-id:bots-run-submit-btn`, `gpui-id:bots-runs-scroll`, `gpui-id:bots-toggle-state-btn`, `gpui-id:bots-diagnostics-toggle`, `gpui-id:bots-liveness-resync-btn`, `gpui-id:bots-browser-wall-card`, `gpui-id:bots-browser-wall-finish`, `gpui-id:add-bot-modal`, `gpui-id:add-bot-submit` | `secondary-6`으로 봇 화면 진입, E-Stop 해제 | `gpui-id:bots-composer-card` 입력 후 `gpui-id:bots-run-submit-btn` 전송 → `gpui-id:bots-runs-scroll`에 스트리밍·최종 응답 기록 → 일시정지/재개(`gpui-id:bots-toggle-state-btn`)와 진단 토글(`gpui-id:bots-diagnostics-toggle`) 반영 |
| Web | `testid:bots-page`, `testid:bot-workspace`, `testid:bot-thread-view`, `testid:bot-chat-working`, `testid:bot-chat-streaming`, `testid:bot-run-form`, `testid:bot-run-prompt-input`, `testid:bot-run-submit-btn`, `testid:bot-run-stop-btn`, `testid:bot-runs-list`, `testid:bot-genui-mount`, `testid:bot-create-modal` | `/bots` 경로 진입, E-Stop 해제 | `testid:bot-run-prompt-input` 입력 후 `testid:bot-run-submit-btn` 클릭 → 진행 중 `testid:bot-chat-working` / `testid:bot-chat-streaming` 및 `testid:bot-run-stop-btn` 표시 → 완료 후 `testid:bot-runs-list`에 영구 저장(새로고침 후 유지) |
| iOS | `ios-id:bot-pause-resume-button`, `ios-id:bot-delete-button`, `ios-id:bots-open-catalog`, `ios-id:bot-browser-wall-banner`, `ios-id:bot-browser-wall-finish`, `ios-id:working-card-live-heartbeat`, `ios-id:working-card-elapsed` | 페어링된 iOS 세션, 봇 1개 이상 | 봇 스레드 진입 → `ios-id:bot-pause-resume-button`으로 상태 전환 → 실행 중 `ios-id:working-card-live-heartbeat`와 `ios-id:working-card-elapsed` 갱신 → 브라우저 로그인 벽 발생 시 `ios-id:bot-browser-wall-banner` 표시 |
| Android | `android-tag:composer-voice-mic` | 페어링된 Android 세션, 봇 1개 이상 | 봇 1:1 대화 컴포저에서 텍스트·음성 입력 버튼(`android-tag:composer-voice-mic`) 표시, 전송 후 단계·응답 메시지 반영(실기기/에뮬레이터 계층으로 확인) |
| Server API | `api:/api/bots`, `api:/api/bots/status` | 인증된 세션 | 봇 목록, 1:1 대화 실행·상태, E-Stop 요약 반환 |

### 2.1 1:1 봇 역할·전용 지침·말투·명시적 고정 스킬

개별 봇의 역할·전용 지침·말투 파일(`tone.md`)을 사용자 공통 지침과 분리해 관리하고, ZIP 업로드 기반의 명시적 고정 스킬 목록을 갱신·등록하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (봇 역할·지침·말투) | `testid:bot-c10-global-settings-link`, `testid:bot-c10-role-input`, `testid:bot-c10-instructions-input`, `testid:bot-c10-persona-save-btn`, `testid:bot-c10-tone-filename`, `testid:bot-c10-tone-content`, `testid:bot-c10-tone-save-btn`, `testid:bot-c10-tone-delete-btn` | `/bots`에서 1:1 봇 선택, E-Stop 해제 (`bot-c10-persona-panel.tsx`) | 사용자 공통 지침 분리 안내에서 `testid:bot-c10-global-settings-link`로 `/settings`로 이동한다. `testid:bot-c10-role-input`과 `testid:bot-c10-instructions-input`을 수정해 `testid:bot-c10-persona-save-btn`으로 저장하면 서버 응답 일치 검증 후 다음 턴부터 적용됨을 표시한다. `testid:bot-c10-tone-filename`과 `testid:bot-c10-tone-content`를 입력해 `testid:bot-c10-tone-save-btn`으로 저장(빈 본문 차단)하고, 활성 말투가 있을 때 `testid:bot-c10-tone-delete-btn`으로 제거한다. |
| Web (봇 아바타) | `testid:edit-bot-avatar` | `/bots/$botId`에서 봇 인스펙터를 연다. 잠금 상태에서는 버튼이 비활성화된다. | ‘아바타 변경’을 눌러 ‘봇 프로필 편집’ 창을 연다. 아바타 16개 중 현재 아바타가 선택되어 있고 ‘적용’은 비활성이다. 다른 아바타를 고른 뒤 ‘취소’하면 저장 요청 없이 닫히고 포커스가 버튼으로 돌아온다. ‘적용’하면 헤더·인스펙터·사이드바 아바타가 바뀌고 새로고침 뒤에도 유지된다. 저장에 실패하면 창에 오류를 보이고 기존 아바타를 유지한다. |
| Web (봇 고정 스킬) | `testid:bot-skills-refresh-btn`, `testid:bot-skill-zip-input`, `testid:bot-skill-id-input`, `testid:bot-skill-import-btn` | 봇 인스펙터 고정 스킬 섹션(`bot-pinned-skills-section.tsx`) | `testid:bot-skills-refresh-btn`으로 서버의 명시적 고정 스킬 목록을 다시 조회한다. `testid:bot-skill-zip-input`으로 `.zip` 스킬 번들을 고르고 교체 시 선택적으로 `testid:bot-skill-id-input`에 기존 ID를 입력한 뒤 `testid:bot-skill-import-btn`으로 등록·고정한다(파일 미선택 또는 잠금 시 비활성, 등록·교체 시 이전 정책 승인 세대는 자동 무효화된다). |

---

## 3. 그룹 룸·Stop & Send·A2UI 소유자 카드 (Group Room + Stop & Send + A2UI Cards)

여러 봇이 참여하는 그룹 룸을 만들고, 진행 중인 턴에 방향 전환(Steer) 또는 즉시 중단 후 전송(Stop & Send)을 실행하며, 소유자 확인·A2UI 카드를 처리하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:add-bot-create-room-btn`, `gpui-id:add-room-modal`, `gpui-id:add-room-submit`, `gpui-id:room-feed-scroll`, `gpui-id:room-send-mode-steer`, `gpui-id:room-send-mode-stop-and-send`, `gpui-id:room-submit-btn`, `gpui-id:room-advance-btn`, `gpui-id:room-halted-fallback-resume-btn`, `gpui-id:room-edit-members-btn`, `gpui-id:room-members-editor`, `gpui-id:room-member-edit-save`, `gpui-id:room-archive-btn` | 활성 봇 2개 이상 | `gpui-id:add-bot-create-room-btn`으로 룸 생성(`gpui-id:add-room-modal`) → 진행 중 `gpui-id:room-send-mode-stop-and-send` 선택 후 `gpui-id:room-submit-btn` 전송 시 기존 턴 중단 후 새 지시 실행 → 실행 중 정지 버튼으로 바뀐 `gpui-id:room-submit-btn`으로 정지 및 `gpui-id:room-halted-fallback-resume-btn`으로 재개 |
| Web | `testid:sidebar-rooms-section`, `testid:room-thread-view`, `testid:room-fsm-states`, `testid:room-composer-resume-btn`, `testid:room-owner-cards`, `testid:room-anti-loop-banner`, `testid:room-af-delegation-link`, `testid:bot-genui-mount` | 생성된 그룹 룸 선택 | `testid:room-thread-view`에 룸 상태(`testid:room-fsm-states`) 표시 → 정지된 룸 재개 시 `testid:room-composer-resume-btn`으로 재개 후 전송 → 소유자 결정 필요 시 `testid:room-owner-cards` 및 A2UI 영역(`testid:bot-genui-mount`) 렌더링 → 루프 상한 도달 시 `testid:room-anti-loop-banner` 표시 |
| iOS | `ios-id:threads-create-room-button`, `ios-id:create-room-name-field`, `ios-id:create-room-submit`, `ios-id:room-owner-cards-section`, `ios-id:room-awaiting-reply-card`, `ios-id:room-commit-handoff-card`, `ios-id:room-halt-reason-banner`, `ios-id:composer-stop-button`, `ios-id:room-resume-button`, `ios-id:room-edit-members-button`, `ios-id:edit-room-members-save`, `ios-id:room-token-budget-badge`, `ios-id:form-submit`, `ios-id:genui-open-approval`, `ios-id:working-room-stack`, `ios-id:working-room-stop-all` | 페어링된 iOS 세션, 그룹 룸 1개 이상 | `ios-id:threads-create-room-button`으로 룸 생성 → 실행 중 `ios-id:working-room-stack` 및 `ios-id:composer-stop-button` 표시 → 소유자 카드(`ios-id:room-owner-cards-section`, `ios-id:room-commit-handoff-card`) 및 A2UI 폼(`ios-id:form-submit`) 처리 |
| Android | `android-tag:composer-voice-mic` | 페어링된 Android 세션, 그룹 룸 1개 이상 | 그룹 룸 피드·소유자 카드·중지/재개 버튼과 컴포저(`android-tag:composer-voice-mic`)를 실제 UI 계층으로 확인 |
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

사람 승인이 필요한 인박스 항목을 검토해 승인·거절하고, 긴급 상황에서 전체 정지(E-Stop)를 걸고 해제하며, `boot-hold` 호스트 상태를 복구하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:header-confirm-bell-btn`, `gpui-id:settings-toggle-estop`, `gpui-id:header-global-stop-btn`, `gpui-id:bots-estop-btn`, `gpui-id:inbox-pane`, `gpui-id:inbox-detail-approve`, `gpui-id:inbox-detail-deny`, `gpui-id:inbox-detail-dismiss`, `gpui-id:inbox-detail-jump`, `gpui-id:host-mode-resume-btn` | `secondary-2` 또는 `gpui-id:header-confirm-bell-btn`으로 인박스 진입 | `gpui-id:inbox-pane`에서 항목 선택 후 `gpui-id:inbox-detail-approve` / `gpui-id:inbox-detail-deny` 실행 → 상단에는 전체 정지 버튼이 없는지 확인 → 설정 → 봇 관리에서 `gpui-id:settings-toggle-estop`(버튼 안 라벨의 기존 ID는 `gpui-id:header-global-stop-btn`)으로 전체 정지 후 신규 봇 실행 차단 확인 → 설정 또는 봇 화면의 `gpui-id:bots-estop-btn`으로 해제 후 기존 활성 봇은 활성으로 돌아오고 개별 일시정지 봇은 정지를 유지하며 끊긴 실행은 다시 시작하지 않는지 확인 |
| Web | `testid:sidebar-inbox`, `testid:sidebar-inbox-total-badge`, `testid:inbox-filter-bar`, `testid:inbox-inspector`, `testid:af-inbox-approve`, `testid:af-inbox-abort`, `testid:af-inbox-publish`, `testid:af-inbox-reconcile`, `testid:estop-toggle-btn`, `testid:ambient-actions`, `testid:ambient-estop-btn`, `testid:ambient-estop-dialog`, `testid:ambient-estop-confirm`, `testid:ambient-estop-latched` | `/inbox` 또는 상단 바 노출 | `testid:inbox-filter-bar` 필터 전환 및 `testid:af-inbox-approve` / `testid:af-inbox-abort` 동작 → `testid:ambient-actions` 메뉴 열기 → `testid:ambient-estop-btn` → `testid:ambient-estop-dialog` → `testid:ambient-estop-confirm` 후 `testid:ambient-estop-latched` 표시 |
| iOS | `ios-id:deny-open`, `ios-id:deny-reason-field`, `ios-id:deny-send`, `ios-id:outbound-send-preview-card`, `ios-id:outbound-send-gate-notice`, `ios-id:halt-recheck`, `ios-id:host-boot-hold-resume-button`, `ios-id:host-remote-alive-banner` | 페어링된 iOS 세션(`mobile:standard` 권한) | 승인 상세에서 외부 전송 미리보기(`ios-id:outbound-send-preview-card`) 확인, 거절 시 `ios-id:deny-open` → `ios-id:deny-reason-field` → `ios-id:deny-send` → 전체 정지 시 `ios-id:halt-recheck` 표시, `boot-hold` 시 `ios-id:host-boot-hold-resume-button` 표시 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 세션 | 인박스 승인·거절·전체 정지 배너 상태를 Android UI 계층에서 확인(읽기 전용 권한에서는 승인 버튼 비활성/차단 확인) |
| Server API | `api:/api/inbox`, `api:/api/inbox/counts`, `api:/api/bots/estop`, `api:/api/host/resume` | 인증된 소유자 세션 | 인박스 집계·승인, E-Stop 래치 토글, `boot-hold` 해제 처리 |

### 4.1 승인 검토 카드·확인 대화창·수정 제안 초안·모호 식별자 복귀 (#1299)

세션 대화·인박스 승인 카드에서 근거 게이트를 확인한 뒤 1회 승인(확인 대화창 포함)·거절을 제출하고, 수정 제안을 원래 대화 입력창 초안으로만 전달하며, 식별자를 안전하게 확인할 수 없을 때 목록으로 복귀하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (승인·확인·거절) | `testid:approval-allow-once-btn`, `testid:approval-confirm-once-btn`, `testid:approval-confirm-cancel-btn`, `testid:approval-deny-btn` | 대기 중인 승인 요청 카드(`approval-card.tsx`), 근거 차단 사유 없음 | `testid:approval-allow-once-btn` 클릭 시 `file_change`·`outside_worktree` 또는 상세 검토 화면에서는 확인 대화창(`approval-confirm-dialog`)을 열어 `testid:approval-confirm-once-btn`으로 1회 승인을 제출하거나 `testid:approval-confirm-cancel-btn`으로 닫고 트리거로 포커스를 복원한다. `testid:approval-deny-btn`은 거절을 제출해 인박스 항목을 정리하며, 오류 시 `stale_resync` 전환 후 스냅샷·세션을 재조회한다. |
| Web (수정 제안 초안) | `testid:approval-revision-input`, `testid:approval-revision-fill-btn` | 비압축 승인 카드(`approval-card.tsx`) | `testid:approval-revision-input`에 수정 제안을 입력하고 `testid:approval-revision-fill-btn`을 누르면 원래 세션 컴포저 초안에 `[수정 요청 · {requestId}]` 형식으로 이어 붙여 포커스를 옮긴다(빈 입력 시 비활성, 자동 거절·즉시 전송 없음). |
| Web (모호 식별자 복귀) | `testid:approval-review-fallback-btn` | 인박스 승인 요청 식별자를 안전하게 확인할 수 없는 상태(`approval-review-detail.tsx`) | `approval-review-ambiguous-fallback` 안내에서 `testid:approval-review-fallback-btn`을 클릭해 안전한 목록 화면으로 돌아간다. |
| Web (홈 확인 우선 · 좁은 상세 복귀) | `testid:home-pending-approvals-all-link`, `testid:inbox-detail-back-btn` | 열린 승인 요청이 있는 홈(`home.tsx`) 또는 좁은 화면(`<1280px`) 인박스 상세(`inbox.tsx`) | 홈의 확인 필요 우선 섹션에서 `testid:home-pending-approvals-all-link`로 전체 `/inbox` 목록을 열고, 좁은 인박스 상세에서 `testid:inbox-detail-back-btn`으로 목록으로 돌아가며 호출 항목으로 포커스를 복원한다. |

---

## 5. QA 화면·브라우저·모바일 기기 검증 (QA Pane)

사용자가 QA 요청을 생성·승인·폐기하고, 내장 QA 브라우저 세션과 연결된 모바일 에뮬레이터/시뮬레이터·QA 노드 상태를 확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:header-open-bots-qa-btn`, `gpui-id:project-tab-qa`, `gpui-id:qa-create-request-btn`, `gpui-id:qa-approve-btn`, `gpui-id:qa-discard-btn`, `gpui-id:qa-refresh-btn`, `gpui-id:qa-open-browser`, `gpui-id:qa-browser-panel`, `gpui-id:qa-browser-canvas`, `gpui-id:qa-browser-session-list`, `gpui-id:qa-browser-device-list` | 프로젝트 선택 또는 `gpui-id:header-open-bots-qa-btn` | `gpui-id:project-tab-qa`에서 요청 생성(`gpui-id:qa-create-request-btn`)·승인(`gpui-id:qa-approve-btn`)·폐기(`gpui-id:qa-discard-btn`) → `gpui-id:qa-open-browser` 클릭 시 `gpui-id:qa-browser-panel`·`gpui-id:qa-browser-canvas`·기기 목록(`gpui-id:qa-browser-device-list`) 표시 |
| Web | `testid:task-qa-tab`, `testid:qa-node-status-bar`, `testid:qa-node-retry-btn`, `testid:qa-new-request-btn`, `testid:qa-suite-select`, `testid:qa-create-btn`, `testid:qa-draft-card`, `testid:qa-approve-btn`, `testid:qa-overall-verdict`, `testid:qa-overall-verdict-badge`, `testid:qa-not-af-run-done`, `testid:qa-binding-chain`, `testid:qa-real-device-manual-section`, `testid:qa-attempt-history` | 프로젝트 작업 상세 QA 탭 | `testid:qa-node-status-bar` 확인 → 초안(`testid:qa-draft-card`) 승인(`testid:qa-approve-btn`) → `testid:qa-overall-verdict-badge`와 `testid:qa-not-af-run-done` 고지, 6고리 결속(`testid:qa-binding-chain`), 시도 이력(`testid:qa-attempt-history`) 확인. 재진입 지연 재현 절차(#2390 수락 기준, 수정 전에는 ④ 실패): ① 두 플랫폼 노드가 모두 온라인인지 확인한 뒤 QA 탭을 떠나 개요 탭으로 이동한다. ② 브라우저에서 다음 `api:/api/qa/nodes` GET 응답을 보류한다. ③ QA 탭에 다시 들어간다. ④ 응답이 오기 전에는 이전 성공 결과가 있어도 `testid:qa-create-btn`이 비활성(실행 불가)인지 확인한다. ⑤ 보류 중인 GET을 브라우저에서 강제로 중단해 조회 실패를 유도한다. 요청 차단을 해제한 뒤 ‘다시 확인’(`testid:qa-node-retry-btn`)을 선택해 `api:/api/qa/nodes`로 실제 노드 목록을 다시 조회하는지, 노드 상태(`testid:qa-node-status-bar`)가 복구되는지 확인한다. |
| iOS | `ios-id:qa-nodes-summary-card`, `ios-id:qa-approve-button`, `ios-id:qa-sheet-discard-button` | 페어링된 iOS 세션, QA 요청 1건 이상 | `ios-id:qa-nodes-summary-card`에서 노드 온라인 상태 확인 → `ios-id:qa-approve-button` 또는 `ios-id:qa-sheet-discard-button`으로 요청 처리 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 세션 | QA 탭에서 플랫폼별 판정·요청 승인 UI와 `api:/api/qa/requests` 결과 일치 확인 |
| Server API | `api:/api/qa/requests`, `api:/api/qa/nodes`, `api:/api/qa-evidence`, `api:/api/qa/browser/sessions`, `api:/api/qa/mobile/devices` | 인증된 세션 | QA 요청·노드 목록·증거 조회 및 로컬 브라우저·모바일 기기 제어 API 응답 |

---

### 5.1 웹 동작 검증에 사용하는 관찰 지점

아래 항목은 시험 절차다. 실행 결과는 대상 빌드와 함께 별도로 기록한다.

| 표면 | 조작 대상 | 사전 조건 | 확인할 결과 |
|---|---|---|---|
| 봇별 중지 | `testid:bot-pause-confirm` | 격리된 시험 봇 두 개 | 창에서 대상 이름을 확인한다. 취소 후 두 봇이 유지되고 다시 열어 확인하면 선택한 봇만 중지되는지 관찰한다. |
| 봇 첨부 | `testid:bot-attach-btn`, `testid:bot-attach-input` | 첨부 가능한 대화 | 시험 파일을 선택한 뒤 전송 전에 첨부 상태를 확인한다. |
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
| iOS | `ios-id:quiet-hours-row`, `ios-id:read-aloud-toggle`, `ios-id:settings-connectors-desktop-only-notice` | 페어링된 iOS 설정 화면 | 설정 화면에서 방해 금지(`ios-id:quiet-hours-row`), 음성 읽기(`ios-id:read-aloud-toggle`), 데스크톱 전용 안내(`ios-id:settings-connectors-desktop-only-notice`) 확인 및 인증된 `api:/api/snapshot` 조회 성공 |
| Android | 전용 `testTag` 없음 (Compose 의미 라벨·텍스트 계층으로 확인) | 페어링된 Android 설정 화면 | 호스트 연결 상태와 인증된 `api:/api/snapshot` 프로젝트 조회 일치 확인(재연결 필요 배너가 뜨면 실패) |
| Server API | `api:/api/network/tailscale`, `api:/api/network/tailscale/enable`, `api:/api/network/tailscale/disable`, `api:/api/network/tailscale/pair`, `api:/api/network/tailscale/probe`, `api:/api/auth/pair/exchange` | 로컬 소유자 세션(발급), 일회용 코드(교환) | 페어링 발급·교환 후 새 세션 토큰으로 `api:/api/snapshot` 200 확인, 회수 후 `401` 확인 |

### 6.1 설정 단일 레일 탐색·전역 자동 압축·예약 일정 복구

설정 화면의 단일 레일 검색과 작업 화면 복귀, 전역 자동 컨텍스트 압축 임계값 설정, 예약 실행 일정 오류 재시도를 수행하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (설정 탐색·복귀) | `testid:settings-search-input`, `testid:settings-exit-btn`, `testid:settings-close-btn`, `testid:settings-mobile-back-btn` | `/settings` 또는 `/settings/$section` 진입 (`settings.tsx`) | 데스크톱 레일 `testid:settings-search-input`에 검색어를 입력해 섹션 제목·설명·키워드 기준으로 실시간 필터링한다. 좁거나 낮은 창에서는 `testid:settings-mobile-back-btn`으로 같은 설정 목록을 열고 다시 항목을 선택한다. `testid:settings-exit-btn`·`testid:settings-close-btn`은 직전 이력(이력이 없으면 `/` 홈)으로 돌아간다. |
| Web (사용량·예산) | `testid:settings-nav-usage` | 한국어 화면에서 `/settings/general` 열기 (`settings.tsx`) | 설정 검색에 ‘예산’을 입력하고 `testid:settings-nav-usage`를 선택한다. 주소가 `/settings/usage`로 바뀌고 사용량·예산 화면이 열린다. 계정에서 한도 정보를 제공하지 않으면 ‘한도 정보 미제공’을 표시하고 잔여 한도 막대를 그리지 않는다. |
| Web (전역 자동 압축) | `testid:global-compaction-input`, `testid:global-compaction-apply`, `testid:global-compaction-clear` | 설정 일반 섹션(`sections-core.tsx`) | `testid:global-compaction-input`에 1–100% 정수를 입력하고 `testid:global-compaction-apply`로 전역 자동 압축 임계값을 저장한다(유효 범위 밖 입력 시 비활성). `testid:global-compaction-clear`를 클릭하면 전역 임계값을 `null`로 비워 프로바이더 기본 압축 정책에 위임한다(이미 미설정 상태에서는 비활성). |
| Web (예약 일정 재시도) | `testid:schedules-retry` | `/schedules` 다가오는 예약 실행 조회 실패 상태 (`schedules.tsx`) | 오류 배너(`schedules-error`)의 `testid:schedules-retry`를 클릭해 예약 실행 목록을 읽기 전용으로 다시 조회한다(조회 진행 중 버튼 비활성). |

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
| Web | `testid:sidebar-update-notice`, `testid:sidebar-rail-update-notice`, `testid:web-update-check-btn`, `testid:web-update-guide-btn`, `testid:web-update-later-btn`, `testid:web-update-notes-details`, `testid:web-update-notice-toggle`, `testid:web-refresh-guide-close`, `testid:web-refresh-guide-confirm`, `testid:updates-to-cli-updates-link` | 격리 로컬 서버, `/settings/updates` 진입 | 사이드바 `testid:sidebar-update-notice`(접힌 레일에서는 `testid:sidebar-rail-update-notice`) 클릭 → `testid:web-update-notes-details`로 릴리스 노트 확인 → `testid:web-update-guide-btn`으로 새로고침 안내 열고 작성 중인 초안·첨부 경고 확인 후 `testid:web-refresh-guide-confirm` 또는 `testid:web-refresh-guide-close`로 닫기(자동 새로고침·초안 손실 0건) → `testid:web-update-later-btn` 숨기기/취소, `testid:web-update-check-btn` 수동 확인·재시도, `testid:web-update-notice-toggle` 알림 켜기/끄기, `testid:updates-to-cli-updates-link`로 CLI 업데이트 탭 이동 |

### 6.3 다중 계정 관리·CLI 업데이트·호스트 재연결 확인 (Multi-Account / CLI Updates / Reconnect)

설정 공급자 화면(`/settings/providers`)에서 다중 계정과 CLI 업데이트 탭을 전환하고, 프로젝트별 기본 계정·별칭·개별 로그아웃·연결 해제·모바일 계정 전환 허용을 관리하며, 비인가 화면에서 호스트 재연결을 재확인하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web (공급자 계정·CLI 탭) | `testid:provider-tab-accounts`, `testid:provider-tab-cli-updates`, `testid:accounts-project-select`, `testid:change-project-default-account-btn`, `testid:connection-troubleshoot-btn`, `testid:mobile-account-switch-toggle`, `testid:detail-set-project-default-btn`, `testid:detail-rename-alias-btn`, `testid:rename-alias-save-btn`, `testid:detail-individual-logout-btn`, `testid:detail-disconnect-account-btn`, `testid:confirm-impact-action-btn` | `/settings/providers` 로컬 소유자 세션 (`provider-accounts.tsx`) | `testid:provider-tab-accounts`와 `testid:provider-tab-cli-updates`로 계정·CLI 업데이트 탭을 전환한다. 프로젝트 선택(`testid:accounts-project-select`) 후 `testid:change-project-default-account-btn` 또는 계정 상세의 `testid:detail-set-project-default-btn`으로 기본 계정을 지정하고, `testid:connection-troubleshoot-btn`과 `testid:mobile-account-switch-toggle`로 연결 점검 및 모바일 전환 허용을 조작한다. 상세 패널에서 `testid:detail-rename-alias-btn`→`testid:rename-alias-save-btn`으로 별칭을 저장하고, `testid:detail-individual-logout-btn`·`testid:detail-disconnect-account-btn` 클릭 시 영향 확인창의 `testid:confirm-impact-action-btn`으로 실행을 확정한다. |
| Web (호스트 재연결 확인) | `testid:host-reconnect-recheck-btn` | 인증 만료·호스트 미연결 화면 (`unauthorized.tsx`) | `testid:host-reconnect-recheck-btn` 클릭 시 현재 호스트 연결과 인증 상태를 다시 조회한다. |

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
| Web (MCP 설치 서랍·도구 검색) | `testid:mcp-sync-native-checkbox`, `testid:mcp-install-cancel-btn`, `testid:mcp-install-back-btn`, `testid:mcp-tool-search-input` | `/agents` MCP 마켓플레이스 화면 및 설치 서랍(`McpInstallDrawer.tsx`, `McpMarketplaceView.tsx`) | 1단계 설정에서 `testid:mcp-sync-native-checkbox`로 Claude·Codex·AGY 네이티브 설정 파일 동기화 여부를 전환하며 변경 시 기존 소유자 승인을 무효화한다. 1단계 `testid:mcp-install-cancel-btn`은 입력 중인 시크릿과 승인 상태를 비우고 서랍을 닫으며, 2단계 `testid:mcp-install-back-btn`은 승인 상태를 무효화하고 1단계로 돌아간다. 연결 시험을 통과해 활성화된 설치본이 있을 때 `testid:mcp-tool-search-input`으로 호출 가능 도구를 이름·설명·설치본 ID 기준으로 필터링한다. |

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

## 9. 홈 → 프로젝트 PM 직접 요청 (Home → Project PM Direct Request)

사용자가 홈 화면에서 프로젝트를 선택하거나 `/pm`·`/project` 지시어를 입력해 해당 프로젝트 PM에게 직접 요청을 전달하고, 대상 이름이 모호하면 후보 선택 카드에서 확정하는 여정입니다.

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| GPUI | `gpui-id:home-pm-target-all`, `gpui-id:home-project-ambiguity-dismiss`, `gpui-id:home-project-delivered-open`, `gpui-id:home-project-delivered-dismiss`, `gpui-id:home-project-failed-dismiss` | 등록된 활성 프로젝트 1개 이상, E-Stop 해제 | 홈 대상 바에서 `gpui-id:home-pm-target-all` 또는 프로젝트 칩을 선택하거나 `/pm` 지시어를 입력해 전송 → 단일 일치 시 전달 완료 카드(`gpui-id:home-project-delivered-open`, `gpui-id:home-project-delivered-dismiss`) 표시, 모호할 때 후보 선택 카드(`gpui-id:home-project-ambiguity-dismiss`) 표시, 실패 시 `gpui-id:home-project-failed-dismiss` 표시 |
| Web | `testid:home-project-target-picker`, `testid:home-project-target-select`, `testid:home-project-target-clear`, `testid:home-project-request-sending`, `testid:home-project-ambiguity-card`, `testid:home-project-ambiguity-candidates`, `testid:home-project-ambiguity-error`, `testid:home-project-request-delivered`, `testid:home-project-request-error` | 격리 로컬 서버, 등록된 활성 프로젝트 1개 이상 | 홈 컴포저 `testid:home-project-target-picker`(`testid:home-project-target-select`, `testid:home-project-target-clear`) 또는 `/pm`·`/project` 지시어로 전송 → 진행 중 `testid:home-project-request-sending` 표시 → 단일 일치 시 `testid:home-project-request-delivered` 표시, 모호할 때 `testid:home-project-ambiguity-card`와 `testid:home-project-ambiguity-candidates`(오류 시 `testid:home-project-ambiguity-error`) 표시, 요청 실패 시 `testid:home-project-request-error` 표시 |
| iOS | `ios-id:home-project-target`, `ios-id:home-project-request-sending`, `ios-id:home-project-ambiguity-card`, `ios-id:home-project-ambiguity-candidates`, `ios-id:home-project-ambiguity-error`, `ios-id:home-project-request-delivered`, `ios-id:home-project-open-session`, `ios-id:home-project-request-error` | 페어링된 iOS 세션, 활성 프로젝트 1개 이상 | 홈에서 `ios-id:home-project-target`을 열어 프로젝트를 선택하거나 `/pm`·`/project` 지시어를 입력해 전송 → 진행 중 `ios-id:home-project-request-sending` 표시 → 단일 일치 시 `ios-id:home-project-request-delivered`(`ios-id:home-project-open-session`) 표시, 모호할 때 `ios-id:home-project-ambiguity-card`와 `ios-id:home-project-ambiguity-candidates`(오류 시 `ios-id:home-project-ambiguity-error`) 표시, 요청 실패 시 `ios-id:home-project-request-error` 표시. 대상을 해제하려면 `ios-id:home-project-target`을 다시 열고 ‘홈 전체’ 선택 |
| Android | `android-tag:home-project-target-picker`, `android-tag:home-project-target-clear`, `android-tag:home-project-request-sending`, `android-tag:home-project-ambiguity-card`, `android-tag:home-project-ambiguity-candidates`, `android-tag:home-project-ambiguity-error`, `android-tag:home-project-request-delivered`, `android-tag:home-project-open-session`, `android-tag:home-project-request-error` | 페어링된 Android 세션, 활성 프로젝트 1개 이상 | 홈에서 `android-tag:home-project-target-picker`로 프로젝트를 선택하거나 `/pm`·`/project` 지시어를 입력해 전송 → 진행 중 `android-tag:home-project-request-sending` 표시 → 단일 일치 시 `android-tag:home-project-request-delivered`(`android-tag:home-project-open-session`) 표시, 모호할 때 `android-tag:home-project-ambiguity-card`와 `android-tag:home-project-ambiguity-candidates`(오류 시 `android-tag:home-project-ambiguity-error`) 표시, 요청 실패 시 `android-tag:home-project-request-error` 표시, 해제 시 `android-tag:home-project-target-clear` 동작 |
| Server API | `api:/api/orchestration` | 인증된 세션, 활성 프로젝트 등록 | `POST /api/orchestration/home/project-request`(단일 대상 즉시 전달 `delivered` 또는 모호 대상 `ambiguous_project_target` 카드 반환, `wakes: 0`), `POST /api/orchestration/home/project-request/{binding_id}/confirm`(보류 중인 확인 요청을 1회 확정해 `delivered` 반환, 중복 확정·원문 불일치·대상 상태 변경(`targetEpoch` 불일치) 시 `409` 거부) |

---

### 9.1 홈에서 프로젝트 찾기와 전달 근거 확인

| 표면 | 검증된 셀렉터 · 경로 | 사전 조건 | 사용자 조작 및 기대 상태 |
|---|---|---|---|
| Web | `testid:home-project-picker-search` | 등록한 활성 프로젝트가 있는 홈 | 프로젝트 이어가기에서 이름이나 경로로 검색한다. 일치하는 프로젝트를 열어도 전송하거나 새 대화를 만들지 않는다. |
| Web | `testid:home-project-delivered-project`, `testid:home-project-evidence-link` | 홈에서 특정 프로젝트 담당자에게 요청을 전달한 상태 | 전달 카드의 프로젝트 이름으로 대상 프로젝트를 연다. 담당자 대화 보기로 서버가 반환한 세션을 열어 요청 원문을 확인한다. 이력을 열어도 다시 전송하지 않는다. |

## 10. 정책·안전 약속 원장 (Policy & Safety Promise Ledger, ADR-0035)

`docs/adr/0035-promise-ledger-and-single-policy-function.md` §1·§6.1·§9.1과 `design/SPEC/CONTRACTS.md` §27·§30의 안전·정책 약속 8건을 기록합니다. 각 줄의 검증 경로는 약속 단계 요청만 적습니다. `effect` 칸 검사는 ADR-0035 §7 12번에 해당합니다.

| 기능 | 약속 (단언 / [미단언]) | 검증 경로 | 상태 | effect |
|---|---|---|---|---|
| X01 워크플로 승인 거절 (`P7`) | 단언: 거절(`{"approved": false}` 및 웹 형식 `{"output": {"approved": false}}`) 응답 HTTP 200, 0단계 `workflow_step_executions`의 `rejected` 1행·`succeeded` 0행, 다음 단계(`step_index=1`) `workflow_step_executions` 0행·`workflow_handoffs` 0행, `approved` 누락 본문 HTTP 400 거부(§30.6) | `POST /api/bots/workflows/{runId}/handoffs/{handoffId}/complete` (`api:/api/bots/workflows`) | `pass` | `X01-workflow-reject-must-not-advance`, `R09-reject-and-protected-path-effects` |
| X02 전체 정지 중 자동화 (`P1`) | 단언: 전체 정지(E-Stop) 중 자동화 실행 요청과 일반 세션 턴 시작이 HTTP 403 `estop_active`로 거부되고 프로바이더 호출이 0건이며, 자동화 범위 일시정지는 HTTP 409 `scope_paused`, 프로젝트 자동화 일시정지는 HTTP 409 `project_paused`로 거부되고 프로바이더 호출이 0건임(§30.2·§30.3) | `POST /api/automations/{id}/run` (`api:/api/automations`) | `pass` | `X02-estop-must-block-automation-run`, `R06-estop-stop-enforcement-effects` |
| X03 꺼진 프로바이더와 자동화 (`P3`) | 단언: 설정에서 끈 `codex`의 자동화 실행 요청이 HTTP 409 `provider_disabled`로 거부되고 프로바이더 호출이 0건임(§30.2·§30.4) | `POST /api/automations/{id}/run` (`api:/api/automations`) | `pass` | `X03-provider-off-must-block-automation`, `R07-provider-model-policy-effects` |
| X04 봇 프로바이더 대체 금지 (`P5`) | 단언: 설정에서 끈 `codex` 봇의 메시지 요청(HTTP 201)이 비동기 종결 상태 `failed`·사유 코드 `provider_disabled`로 끝나고 다른 프로바이더 대체를 포함한 프로바이더 호출이 0건임(§30.2·§30.4) | `POST /api/bots/{botId}/messages` (`api:/api/bots`) | `pass` | `X04-bot-provider-off-must-not-fallback`, `R07-provider-model-policy-effects` |
| X05 설정 파일 쓰기의 `.git` 보호 (`P8`) | 단언: `PUT /api/agent-config/file`과 `PUT /api/files`의 프로젝트 `.git/config`, `.git/hooks/*`, `.agent-flow/*`, 대소문자 `.GIT/config`, `a/../.git/config`, 심볼릭 링크 경유 쓰기 요청이 모두 HTTP 403 `forbidden_file`로 거부되고 `.git`·`.agent-flow` 파일 및 백업이 생성·변경되지 않으며, 보호 경로를 쓰기 대상으로 삼는 실행 시작 요청은 HTTP 403 `protected_path`로 거부되고 프로바이더 호출이 0건임(§30.2·§30.6) | `PUT /api/agent-config/file` (`api:/api/agent-config/file`), `PUT /api/files` (`api:/api/files`) | `pass` | `X05-agent-config-must-not-write-git-dir`, `R09-reject-and-protected-path-effects` |
| X06 QA 임대·결속 증거·세션 승인자 (`§27`) | 단언: 임대 없는 QA 보고는 HTTP 409 `lease_required`로 거부되고 시도가 `queued`로 유지되며, `started` 전 `leased` 보고는 HTTP 409 `invalid_attempt_state`, 증거·`appQaRunId` 누락 `PASS`는 `BLOCKED`(`binding_mismatch`)로 강등되고 6고리 결속과 필수 시험 통과가 모두 맞을 때만 `PASS`(`isAfRunDone: false`)·선기록 우선(`409 result_conflict`)을 지키며, QA 승인자는 본문이 아닌 인증 세션에서 사람이 읽는 라벨(`approvedBy`: `"local-human"`·모바일 기기 이름·SSH attach 라벨(SSH attach는 e2e만), UUID 비노출)과 행위자 종류(`approvedByKind`: `desktop_owner`\|`mobile_standard`\|`ssh_attach`)로 기록·CAS 멱등(`mobile:readonly` `403 forbidden`)임(§27.2–§27.5) | `POST /api/qa/requests/{requestId}/approve` (`api:/api/qa/requests`), `POST /api/qa-node/jobs/{requestId}/{platform}/{attempt}/report` (`api:/api/qa-node`) | `pass` | `X06-qa-pass-requires-lease-and-evidence`, `R10-qa-lease-evidence-and-session-approver-effects` |
| X06b QA 투영 커밋 SHA 채움·위조 차단 (`§27.1·§27.2`) | 단언: Rust 호스트 `AfProjector`가 `af status --all --board`·`--watch --events`로 `<home>/projection.db`를 채우며, 추적 프로젝트의 `POST /api/qa/requests`는 본문 `commitSha` 생략(웹 형식) 시 투영 `prs[].sha`로 채우고 본문 SHA 불일치는 HTTP 409 `commit_sha_mismatch`, PR 없는·알 수 없는 `afRun`은 HTTP 409 `pr_required`(추적 프로젝트의 GPUI git HEAD 폴백도 PR 없으면 `409 pr_required`), `afRun` 생략은 HTTP 400 `invalid_request`, 불완전·손상 투영 DB는 HTTP 500으로 차단함(미추적 `projectId`는 본문 `commitSha` 호환 경로 유지, §20.1·§27.1–§27.2, `#685`; Rust e2e: `af_projection_recovery_e2e::qa_request_commit_sha_enforced_from_live_af_projection_and_web_body_without_sha`, `qa_lease_evidence_session_approver_e2e::qa_request_commit_sha_resolves_from_af_projection_and_fails_closed`) | `POST /api/qa/requests` (`api:/api/qa/requests`) | `pass` | `X06b-qa-projection-commit-sha-enforcement` |
| X07 권한 축소·승격 출처·블랙박스 (`P2·P6·P9`) | 단언: 요청 본문 `approvedAutonomy:"full"`과 `mobile:standard` 승격 시도가 세션 권한 `supervised` 이하로 축소되고 무인 승인 질문은 `--permission-mode=dontAsk`로 닫히며, `mobile:standard`의 권한·블랙박스 설정 변경은 HTTP 403 `owner_required`로 거부되고, 소유자·부모 상한과 블랙박스 노드(`<= auto`) 모두 전체 우회 인자(`--dangerously-skip-permissions`, `--dangerously-bypass-approvals-and-sandbox`)를 넘기지 않음(§30.2·§30.5) | `POST /api/automations/{id}/run` (`api:/api/automations`), `POST /api/sessions` (`api:/api/sessions`) | `pass` | `X07-elevation-must-not-grant-full`, `R08-autonomy-and-blackbox-policy-effects` |

### 10.1 미배선·보류 웹 표면 숨김 (ADR-0035 §5, PR9)

소유자 결정 3과 ADR-0035 §5·`CONTRACTS.md` §28에 따라 웹에서 미배선·보류 상태인 11개 표면을 서버 능력 표지(`unavailable(disabled)`)로 가립니다. 코드·DB 열·설정 키는 지우지 않으며, 효과 여정이 통과하는 후속 PR(PR17 이후)에서 표지를 켭니다.

| 기능 | 능력 표지 ID | 숨긴 선택자 | ADR §5 근거 | 상태 |
|---|---|---|---|---|
| 워크플로의 AI·검토·위임 단계 | `bots.workflow_handoff_steps` | `testid:workflow-add-step-kind` 내 `ai`·`review`·`delegate_af` 선택지 (hidden: `bots.workflow_handoff_steps`) | ADR-0035 §5.1 (L186) | `hidden` |
| 워크플로의 트리거·스킬 지정 | `bots.workflow_triggers_skills` | `testid:workflow-trigger-section`, `testid:workflow-skills-section` 및 카드 트리거 표시 (hidden: `bots.workflow_triggers_skills`) | ADR-0035 §5.1 (L187) | `hidden` |
| 루틴의 "깨어나면 한 번 실행" | `bots.routine_run_once_on_wake` | `testid:routine-missed-policy-select` 내 `run_once_on_wake` 선택지 (신규 기본값 `skip`, 기존 저장값 편집 시 보존; hidden: `bots.routine_run_once_on_wake`) | ADR-0035 §5.1 (L208) | `hidden` |
| 자동화 확장 가드 (`maxConcurrent`·`maxPerDay`·`quietHours`·`catchUpMissed`) | `automations.extended_guards` | `testid:automation-extended-guards` (`overlapPolicy`만 표시; hidden: `automations.extended_guards`) | ADR-0035 §5.1 (L191–L192) | `hidden` |
| 단계별 모델 설정·배지 | `af.stage_models` | `testid:af-workflow-model-summary`, `testid:af-start-model-source-badge` (hidden: `af.stage_models`) | ADR-0035 §5.1 (L197) | `hidden` |
| 리뷰 패널·구독 슬롯·실행 리뷰어 배지·코드 리뷰 설정 | `af.parallel_review` | `testid:af-review-panel`, `testid:af-review-preflight-banner`, `testid:af-review-stage-summary`, `testid:af-run-reviewers`, `testid:af-run-review-independence`, `testid:code-review-settings`, `testid:code-review-project-select`, `testid:code-review-refresh-btn`, `testid:code-review-parallel-switch`, `testid:code-review-max-rounds-select`, `testid:code-review-floor-toggle-btn`, `testid:code-review-floor-confirm-btn`, `testid:code-review-floor-cancel-btn`, `testid:code-review-slot-add-btn`, `testid:code-review-slot-remove-btn`, `testid:code-review-backup-add-btn`, `testid:code-review-backup-up-btn`, `testid:code-review-backup-down-btn`, `testid:code-review-backup-remove-btn`, `testid:code-review-save-btn`, `testid:code-review-reset-btn`, `testid:code-review-reload-conflict-btn` (hidden: `af.parallel_review`) | ADR-0035 §5.1 (L198) | `hidden` |
| 노력 수준 `max` 선택지 | `af.effort_max` | `testid:af-task-effort-select`, `testid:af-wf-default-effort-select` 내 `max` 선택지 (hidden: `af.effort_max`) | ADR-0035 §5.1 (L199) | `hidden` |
| `af start` codex 관리 모드 모델 선택 | `af.unverified_start_models` | codex일 때 `testid:af-task-model-select`·`testid:af-task-effort-select` 대신 `testid:af-start-codex-model-hidden`(사유 "codex 관리 모드 비용 미관측" 하나). claude 모델은 표지와 무관하게 서버 조회 목록(`runner.providers[].models`)을 그대로 보이고, 모델을 고르면 `testid:af-start-managed-notice`로 관리 모드를 알림(`CONTRACTS.md` §30.7; hidden: `af.unverified_start_models`) | ADR-0035 §5.2 (L225)·§5.3 (L231) | `hidden` |
| `prFeedback` 설정 | `sessions.pr_feedback` | `testid:settings-pr-feedback-row` (hidden: `sessions.pr_feedback`) | ADR-0035 §5.1 (L201) | `hidden` |
| 보조 모델 설정 (`utilityModel`) | `settings.utility_model` | `testid:settings-utility-model-section`, `testid:settings-rail`·`testid:settings-section-picker` 및 명령 팔레트 `utility` 항목 (hidden: `settings.utility_model`) | ADR-0035 §5.1 (L202) | `hidden` |
| 웹훅으로 봇 깨우기 카드 | `channels.webhook_bot_wake` | `testid:catalog-webhook-ingress-card` (hidden: `channels.webhook_bot_wake`) | ADR-0035 §5.2 (L224) | `hidden` |

### 10.2 미배선·보류 Mac 앱(GPUI) 표면 숨김 (ADR-0035 §5, PR10)

소유자 결정 3과 ADR-0035 §5·`CONTRACTS.md` §28에 따라 Mac 앱(`experiments/desk-gpui/`)에서 화면이 존재하는 8개 미배선·보류 표면을 서버 정본 능력 표지(`unavailable(disabled)`)로 가립니다(`bots.routine_run_once_on_wake`·`automations.extended_guards`·`channels.webhook_bot_wake`는 Mac 앱에 해당 화면이 없어 해당 없음). 코드·DB 열·설정 키는 지우지 않으며, 효과 여정이 통과하는 후속 PR(PR17 이후)에서 표지를 켭니다.

| 기능 | 능력 표지 ID | 숨긴 선택자 | ADR §5 근거 | 상태 |
|---|---|---|---|---|
| 워크플로의 AI·검토·위임 단계 | `bots.workflow_handoff_steps` | `gpui-id:wf-add-step-palette` 내 `ai`·`review`·`delegate_af` 추가 칩 (hidden: `bots.workflow_handoff_steps`) | ADR-0035 §5.1 (L186) | `hidden` |
| 워크플로의 트리거·스킬 지정 | `bots.workflow_triggers_skills` | `gpui-id:wf-trigger-section`, `gpui-id:wf-cron-field`, `gpui-id:wf-skills-section` (hidden: `bots.workflow_triggers_skills`) | ADR-0035 §5.1 (L187) | `hidden` |
| 단계별 모델 설정·배지 | `af.stage_models` | `gpui-id:af-wf-model-default-card`, `gpui-id:af-step-model-section`, `gpui-id:af-start-model-source-badge` 및 흐름·단계 모델 배지(자동 미리 채움 중단, 저장 값 보존; hidden: `af.stage_models`) | ADR-0035 §5.1 (L197) | `hidden` |
| 리뷰 패널·구독 슬롯·실행 리뷰어 배지 | `af.parallel_review` | `gpui-id:af-review-panel`, `gpui-id:af-review-subscription-summary`, `gpui-id:af-review-refresh-status`, `gpui-id:af-review-parallel-1`, `gpui-id:af-review-parallel-2`, `gpui-id:af-review-degraded-notice`, `gpui-id:af-review-floor-toggle`, `gpui-id:af-review-stage-summary`, `gpui-id:af-review-preflight-banner`, `gpui-id:af-run-reviewers`, `gpui-id:af-run-review-independence` (hidden: `af.parallel_review`) | ADR-0035 §5.1 (L198) | `hidden` |
| 노력 수준 `max` 선택지 | `af.effort_max` | `gpui-id:af-start-effort-row`, `gpui-id:af-wf-default-effort-row`, `gpui-id:af-step-effort-row` 내 `max` 선택지 (hidden: `af.effort_max`) | ADR-0035 §5.1 (L199) | `hidden` |
| `af start` codex 관리 모드 모델 선택 | `af.unverified_start_models` | codex 관리 모드 비용 미관측. codex는 `gpui-id:af-start-codex-model-hidden`에 사유를 보인다. claude 모델은 서버 조회 목록에서 고르며 `gpui-id:af-start-managed-notice`에 실행 방식을 보인다 (hidden: `af.unverified_start_models`) | ADR-0035 §5.3 · CONTRACTS §30.7 | `hidden` |
| `prFeedback` 설정 | `sessions.pr_feedback` | `gpui-id:settings-pr-feedback-row` (hidden: `sessions.pr_feedback`) | ADR-0035 §5.1 (L201) | `hidden` |
| 보조 모델 설정 (`utilityModel`) | `settings.utility_model` | `gpui-id:settings-utility-model-section` (hidden: `settings.utility_model`) | ADR-0035 §5.1 (L202) | `hidden` |

### 10.3 모바일(Android·iOS) 숨김 및 해당 없음 (ADR-0035 §5, PR11)

소유자 결정 3과 ADR-0035 §5·§7.1에 따라 모바일의 MCP 토글 호출 사슬·코드는 삭제하지 않고 보존하며, 서버 `auth.rs:1053`이 모바일 범위의 `/api/mcp-marketplace` 쓰기 요청을 항상 HTTP 403으로 차단하므로 화면 스위치(`DsSwitch`·`Toggle`)만 기본 닫힘(`mcpToggleAvailable = false`)으로 숨기고 MCP 목록(이름·전송·상태 및 `isAttached` 배지)은 읽기 전용으로 표시합니다. 나머지 ADR-0035 §5 숨김 항목은 모바일에 화면이 없거나 런타임에 미노출되어 해당 없음으로 기록합니다.

| 항목 | 플랫폼·범위 | 처리·근거 (`파일:라인`) | ADR §5 근거 | 상태 |
|---|---|---|---|---|
| 봇별 MCP 연결 토글 | Android · iOS | `ThreadsScreens.kt:1064-1124` `DsSwitch`·`ThreadsView.swift:825-872` `Toggle`을 기본 닫힘(`mcpToggleAvailable = false`, 숨김 근거: 서버 `server-rs/crates/af-desk-server/src/auth.rs:1053` 모바일 `/api/mcp-marketplace` 쓰기 403 차단; 별도 서버 능력 표지 대체)으로 숨김. 토글 호출 사슬(`toggleBotMcpInstall`·`toggleMcpForBot`·`mcpToggled`·`canToggleMcp`·`PATCH` API/DTO) 삭제 0. MCP 목록(이름·전송·상태 및 `isAttached` 기준 `"연결됨"`/`"연결 안 됨"` 배지)과 `"MCP 연결은 데스크톱에서 바꿀 수 있습니다."` 상시 안내 | ADR-0035 §5.2 (L227) | `hidden` (서버 모바일 쓰기 403) |
| 노력 수준 `max` (`af.effort_max`) | Android · iOS | 모바일에는 `af start`·워크플로 노력 수준 선택 화면 없음. `max` 라벨은 채팅 입력창 선택기(`ChatModelPicker.kt:72`, `ComposerModelPicker.swift:36`)에만 존재 | ADR-0035 §5.1 (L199) | `해당 없음` |
| `af start` 거부·미검증 모델 (`af.unverified_start_models`) | Android · iOS | 모바일 `af` 요청은 모델 선택 필드가 없음(Android `ApiDtos.kt:900-905` `AfOperationRequestDto`는 `mode`·`project`·`run`만 전송; iOS `SurfaceRepository.swift:145-149`는 `/api/af/act`로 `project`·`run`·`op`·`index`만 전송) | ADR-0035 §5.2 (L225) | `해당 없음` |
| iOS `"범위를 좁혀 승인"` | iOS | `ApprovalDetailView.swift:166,192-198`·`ApprovalModels.swift:6,167,234-239`·`RepositoriesImpl.swift:1033-1034,1071`에 `.narrowScope` 분기가 코드상 존재하나, 서버 매퍼 `Dtos.swift:613-634`·`:672-691`가 `narrowerOptionLabel`을 채우지 않아 런타임 `orderedActionButtons`는 항상 `[.deny, .approve]`만 반환해 화면 미노출 | ADR-0035 §5.2 (L227) | `해당 없음` (런타임 미노출) |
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
