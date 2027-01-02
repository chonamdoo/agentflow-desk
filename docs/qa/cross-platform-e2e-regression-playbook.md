# AgentFlow Cross-Platform E2E Regression Playbook

이 문서는 AgentFlow Desk(`af-desk-server`, Mac GPUI, Android, iOS)의 기능 수정·추가 시 반복 실행하는 **전 플랫폼 실기·에뮬레이터·통합 회귀 테스트 시나리오와 기준 결과**를 정리한 표준 플레이북입니다.

- **기준 버전**: Desk `v0.7.10`, Android `v0.7.10 (24)`, iOS `build 20`, `af` kit `2.0.0-alpha.2` (`2026-12-04`)
- **안전·정적 게이트**: 격리 `AFDESK_HOME`/임시 포트(`4392`~`4399`), 비밀 파일 보호, 유료 LLM 호출 금지는 [`AGENTS.md`](../../AGENTS.md) §3을 따르며 정적 게이트는 `sh tools/lint-diff.sh --staged` · `bash tools/check-adr-ci.sh`로 강제합니다.

---

## 1. 플랫폼별 E2E 회귀 스위트 (공통 CI 게이트 외)

```bash
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --lib schedule::tests
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --lib auth::cds_denied_path_tests
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --lib features::af_cli::compositions::tests
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support \
  --test schedule_calendar --test deep_drill_bot_e2e --test room_runner_e2e \
  --test mobile_pair_e2e --test mobile_bot_chat_tailscale_e2e --test mobile_qa_contract \
  --test host_boot_hold_and_adopt --test security_fs_cors_repairing --test tailscale_serve_pairing \
  --test session_chat_runner --test user_regression_cases --test pm_session_perf_and_display \
  --test bot_message_phase_e2e --test bot_runner_mcp_4axis \
  --test bot_runtime_4axis_routes --test bot_skill_health_api --test batch4_realtime_cutover \
  --test desk_ux_reliability_wave_b --test oncall_repro_e2e --test qa_browser_cdp \
  --test qa_mobile_local_e2e --test qa_summary_e2e --test runtime_reliability_hardening
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test s8_bundle_4 -- bot_resume_reseed_e2e::
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features skills-sync,test-support --test skills_sync_e2e
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml --features desk-gpui/test-support --tests
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml --features desk-gpui/test-support --test pane_layout_audit
ANDROID_HOME="$HOME/Library/Android/sdk" ./mobile/android/gradlew -p mobile/android \
  :core:model:test :core:network:testDebugUnitTest :domain:test :data:testDebugUnitTest :app:assembleDebug
(cd mobile/ios/Packages/AgentFlowKit && swift test)
xcodebuild -project mobile/ios/AgentFlow.xcodeproj -scheme AgentFlow -destination 'platform=iOS Simulator,name=iPhone 18 Pro' build
```

---

## 2. 기능 시나리오 매트릭스 (Groups A–H)

### Group A · 예약 스케줄 허브 & 딥 드릴 (Schedules & Deep Drill)

| ID | 시나리오 | 검증 대상 / API / 화면 | 기준 결과 |
|---|---|---|---|
| **A1** | 자연어 스케줄 파싱 + 딥드릴 자동 감지 | `POST /api/schedules/parse` (`매일 밤 10시 딥드릴로 ...`) | PASS (`cron: 0 22 * * *`, `deepDrill: true`) |
| **A2** | **실시간 1분 뒤 딥드릴 자동 발화** (`single_pass` 봇에서 루틴 `deepDrill: true` 강제 2-pass) | `POST /api/bots/{id}/routines` → 스케줄러 틱 → `GET /api/bots/{id}/runs` & `/messages` | PASS (`state: DONE`, 1단계 재작성 + 2단계 심층 실행 2-pass 확인) |
| **A3** | 스케줄 즉시 실행(`지금 실행`) + 중복 가드 + 버튼 복구 | `POST /api/bots/{id}/routines/{rid}/run`, Android `SchedulesScreen` | PASS (`201`, 서버 런 생성, 버튼 `처리 중…` 고착 없음) |
| **A4** | 주간/월간 스케줄 편집 시 `daysOfWeek` 보존 + `deepDrill: false` 명시 오버라이드 | `PATCH /api/bots/{id}/routines/{rid}` (`cron: 30 14 * * 1,3,5`, `deepDrill: false`) | PASS |
| **A5** | 전역 캘린더 스냅샷(활성/전체/다가오는 실행/딥드릴 배지) + 모바일 봇 스레드 `+ 스케줄 추가` | `GET /api/schedules/calendar?tzOffsetMinutes=540`, Android `SchedulesScreen` & `BotThreadScreen`, iOS `SchedulesView` | PASS (데스크톱 전용 잠금 문구 제거 확인) |

### Group B · 보안·권한·승인·비상정지 (Security, Approvals, E-Stop, HostMode)

| ID | 시나리오 | 검증 대상 / API | 기준 결과 |
|---|---|---|---|
| **B6** | 봇 승인 대기열 조회 및 생체 서명 티켓 발행/디스패치 | `GET /api/bots/approvals`, `ApprovalRealServerJourneyRunner`, `AndroidWiringServerTest` | PASS |
| **B7** | 외부 채널 커넥터 목록/상태 조회 및 발신 정책 | `GET /api/connectors` | PASS |
| **B8** | 전체 봇 멈춤(E-Stop) 시 루틴 실행/재개 차단 및 해제 후 복구 | `POST /api/bots/estop` (`enabled: true` → `run` `403` → `enabled: false`). 해제(`enabled: false`)는 #225 뒤 `desktop_owner:`·`ssh_attach:` 주체(루프백 설치 토큰 Bearer·쿠키, SSH attach)만 되고, 그 밖의 세션은 403 `biometric_required`다(`server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`의 `/estop`, `oncall_repro.rs`의 `is_owner_approval_actor`) | PASS |
| **B9** | `HostMode` (`normal` / `boot_hold`) 상태 조회 및 부트 홀드 차단·재개 | `GET /api/host/status`, `host_boot_hold_and_adopt` | PASS |
| **B10** | `mobile:readonly` 스코프 읽기 허용 및 모든 쓰기 경로 `403` 차단 (8개 경로) | `GET /api/schedules/calendar` (`200`), `POST parse/routine/run/room`, `PATCH routine`, `DELETE routine/bot` (전부 `403`) | PASS (`8/8`) |

### Group C · 멀티 봇 그룹 대화방 (Rooms)

| ID | 시나리오 | 검증 대상 / API | 기준 결과 |
|---|---|---|---|
| **C11** | 그룹방 생성(`standup`) 및 멤버·모드 편집(`coordinator`, `coordinatorBotId`) | `POST /api/bots/rooms` (`201`), `PATCH /api/bots/rooms/{roomId}` (`200`) | PASS |
| **C12** | 그룹방 멘션 메시지 전송 (`sendMode: "steer"` / `"stop_and_send"`) 및 체인 핸드오프 | `POST /api/bots/rooms/{roomId}/messages`, `room_runner_e2e` (`10/10`) | PASS |
| **C13** | 그룹방 특정 봇/전체 실행 중지 및 복구 | `POST /api/bots/rooms/{roomId}/stop` (`200`), `/halt` | PASS |

### Group D · 첨부·음성·GenUI·실시간 동기화 (Media, GenUI, Realtime)

| ID | 시나리오 | 검증 대상 / 테스트 스위트 | 기준 결과 |
|---|---|---|---|
| **D14** | 첨부 파일 전용 메시지 및 첨부 컨텍스트 주입 | `session_chat_runner` (`empty_message_returns_400_without_interrupting_and_attachment_only_executes`) | PASS |
| **D15** | GenUI 프로토콜 렌더링·카드 커밋 계약 | GPUI `genui_protocol` (`7/7`), `bots_protocol` (`8/8`) | PASS |
| **D16** | 브라우저 월/CDP QA 세션 제어 | `qa_browser_cdp` (`2/2`) | PASS |
| **D17** | 실시간 WebSocket / SSE 이벤트 동기화 및 재연결 복구 | `batch4_realtime_cutover`, `realtime_sync_regressions` (`5/5`), `desk_ux_reliability_wave_b` (`3/3`) | PASS |

### Group E · 워크플로우·QA 파이프라인·건강 스튜디오 (Workflows, QA, Health Studio)

| ID | 시나리오 | 검증 대상 / API / 테스트 | 기준 결과 |
|---|---|---|---|
| **E18** | 봇 워크플로우 조회 및 스텝/핸드오프 계약 | `GET /api/bots/workflows?botId=...`, `bot_runtime_4axis_routes` (`3/3`) | PASS |
| **E19** | QA 요청·노드 목록·모바일/클라우드 QA 요약 계약 | `GET /api/qa/requests`, `GET /api/qa/nodes`, `mobile_qa_contract`, `qa_mobile_local_e2e`, `qa_summary_e2e` (`3/3`), GPUI `cloud_remote_qa` (`6/6`) | PASS |
| **E20** | 봇·스킬 건강 스튜디오 (건강 요약 + 온콜 재현 플랜 생성 + 힐클라임 목록) | `GET /api/bots/health-summary?days=7`, `POST /api/oncall/repro-plan` (`201`), `GET /api/bots/hill-climb-runs`, `bot_skill_health_api` (`2/2`), `oncall_repro_e2e`, GPUI `health_studio_protocol` (`2/2`), Android UI 탐색 | PASS |

### Group F · 프로젝트 PM/오케스트레이터·Diff·충돌·복구 (Sessions & Recovery)

| ID | 시나리오 | 검증 대상 / API / 테스트 | 기준 결과 |
|---|---|---|---|
| **F21** | 홈 오케스트레이터 ↔ 프로젝트 PM 역할 프롬프트 주입 (ADR-0015 정적 시스템 프롬프트 + 동적 `[Turn Context]`) | `POST /api/sessions`, `session_chat_runner` (`20/20`), `user_regression_cases` (`19/19`), `pm_session_perf_and_display` (`13/13`) | PASS |
| **F22** | 세션 Git Diff 조회 및 턴별 패치 격리 | `POST /api/sessions/{id}/diff`, `turn_diff_*` | PASS |
| **F23** | 충돌 목록 조회 및 재개 가능 세션 복구 / 봇 재시드 | `GET /api/conflicts`, `GET /api/sessions/resumable`, `bot_resume_reseed_e2e` (`13/13`) | PASS |
| **F24** | 라이브 모델 디스커버리·프로바이더 전환 시 `resume_token` 초기화 및 핸드오프 | `GET /api/bots/{id}/chat-models`, `user_regression_cases::regression_2`, `regression_5` | PASS |

### Group G · MCP·템플릿·다중 기기 페어링/해지·Mac GPUI 레이아웃

| ID | 시나리오 | 검증 대상 / API / 테스트 | 기준 결과 |
|---|---|---|---|
| **G25** | MCP 마켓플레이스 설치 목록·봇별 MCP 프리뷰·스킬 동기화 | `GET /api/mcp-marketplace/installs`, `GET /api/mcp/preview?botId=...`, `bot_runner_mcp_4axis` (`3/3`), `skills_sync_e2e` (`--features skills-sync`, `5/5`) | PASS |
| **G26** | 봇 템플릿 카탈로그·다중 기기 페어링·기기 해지 즉시 `401` 무효화 | `GET /api/bots/templates`, `GET /api/mobile/devices`, `DELETE /api/mobile/devices/{id}` → `401`, `mobile_pair_e2e`, `tailscale_serve_pairing` (`17/17`), `security_fs_cors_repairing` (`4/4`) | PASS |
| **G27** | Mac GPUI 전체 팬 실측 레이아웃 감사 (Dark/Light, 좁은 창 폭 클리핑·겹침 0건) | `pane_layout_audit` (`schedule_pane`, `inbox_pane`, `qa_pane`, `bots_pane`, `thread_pane+diff`, `task_pane`, `mcp_marketplace`, `working_card`, `turn_diff`, `media_preview`, `settings_computer_control`) | PASS |

### Group H · 커스텀 워크플로우 생성 & 멀티 모델(`AGY` / `Codex` / `Claude`) 혼합 기능 개발

| ID | 시나리오 | 검증 대상 / API / 실 CLI | 기준 결과 |
|---|---|---|---|
| **H28** | `af install --no-hooks` 저장소에서 커스텀 워크플로우 2종 YAML 검증(`af decl check`) + 저장 + 목록 조회 | `POST /api/af/compositions/check`, `PUT /api/af/compositions/feature-mix-flow`, `PUT /api/af/compositions/enhance-mix-flow`, `GET /api/af/compositions?project={id}` | PASS (`check: ok=true`, `PUT: 200`, `customs` 목록 2종 노출) |
| **H29** | 워크플로우별·스텝별 서로 다른 모델(`agy`, `codex`, `claude`) 혼합 라우팅 해석 | `PATCH /api/settings` (`af.workflowDefaults`) → `POST /api/af/compositions/resolve-models` (`feature-mix-flow`: `spec=agy, work=codex, review=claude, spec_check=codex`; `enhance-mix-flow`: `plan=claude, work=agy, review=codex, spec_check=claude`) | PASS |
| **H30** | 실 CLI 혼합 실행으로 Bookmark & Tag CLI 기능 생성 + 단위 테스트·스모크 검증 | 워크플로우 1(`AGY` `SPEC.md` 작성 → `Codex` `bookmarks.py` 구현 → 리뷰/테스트 작성) + 워크플로우 2(`ENHANCE_PLAN.md` → `AGY` `stats`/`export --format markdown` 구현 → `Codex` 리뷰/테스트 확장) → `python3 -m unittest discover -s tests -v` + CLI 6종 실행 | PASS (`18/18` unittest 통과, CLI `add/list/search/stats/export` 전부 `exit 0`; 단 호스트 로컬 `claude` CLI OAuth 만료 상태는 `auth_required`로 정상 분류·안내됨) |

### Group I · 딥 드릴 통합 정책(ADR-0021)·멀티 프로바이더 MVP 파이프라인·OAuth 재로그인·QA 기기 ON/OFF

| ID | 시나리오 | 검증 대상 / API / 화면 | 기준 결과 |
|---|---|---|---|
| **I31** | 1:1 봇 통합 `딥 드릴` 토글 (일반 봇 OFF/ON + 전용 `deep-drill` 봇 `deepDrill: false` 1-pass 오버라이드) | `POST /api/bots/{id}/messages`, `af-desk-server --lib deep_drill` (`5/5`), `deep_drill_bot_e2e` (`7/7`), Android `BotThreadScreen`, iOS `ThreadsView` | PASS |
| **I32** | 그룹 대화 `딥 드릴` 4-Case 정책 (Case 1 일반 OFF / Case 2 딥드릴 봇 2명 초대 시 체인 상한 1회 / Case 3 그룹 ON Hop-0 1회 / Case 4 딥드릴 봇 포함 ON 이중 재작성 차단) | `POST /api/bots/rooms/{id}/messages`, `room_deep_drill_policy` (`1/1`), 격리 서버(`4391`) 4개 케이스 실측 | PASS |
| **I33** | 스케줄 전용 봇(`roomEligible: false`) 그룹방 초대 UI 제외 + 서버 `400 room_member_not_eligible` 강제 거부 | `af-desk-db --lib rooms::tests` (`6/6`), `POST /api/bots/rooms` (`400`), Mac/Android/iOS 피커 필터 | PASS |
| **I34** | 1클릭 추천 그룹 `아이템 발굴 → PRD → 심플 앱/웹 빌드` (3프로바이더 혼합: `claude` + `agy` + `codex`) 실행 및 심플 웹 MVP 생성 검증 | `five_team_room_presets`, 격리 서버(`4391`) 4봇 파이프라인 완주 + `FocusNote` 웹 MVP 생성 | PASS |
| **I35** | 기존 `deepDrill=false` 예약 편집 시 OFF 상태 보존 (Android 빌드 23 회귀 수정) | Android `SchedulesScreen.kt` (`:app:testDebugUnitTest` 94/94), iOS `SchedulesView.swift` (`swift test` 267/267) | PASS |
| **I36** | OAuth 세션 만료 `auth_required` 분류 + 설정 `설치된 프로바이더` `재로그인 필요` 배지 & `다시 로그인` 버튼 | `session_runner.rs`, `working_card.rs`, `provider_accounts_view.rs` | PASS |
| **I37** | 모바일 QA 트리거 → Mac GPUI 우측 `QA · 기기` 자동 열기 + 가상 기기 `켜기`/`끄기`(`POST /api/qa/mobile/devices/:platform/:id/shutdown`) + QA UI 간소화 | `af-desk-server qa_browser` (`28/28`), `desk-protocol qa_browser` (`5/5`), `desk-gpui features::qa` (`14/14`), `pane_layout_audit` (ALL PASS) | PASS |
| **I38** | 전체 18개 퀵 프리셋·34개 봇 템플릿·9개 추천 그룹(19명 봇) 4단계 딥드릴 상세 지침 업그레이드 및 외부 경쟁 제품명 0건 가드 | `desk-gpui add_bot_modal` (`17/17`) | PASS |

---

## 3. 실기·에뮬레이터 UI 체크리스트 (Android & iOS)

### Android (`Medium_Phone` 에뮬레이터, `v0.7.10 (22)`)

| ID | 검증 항목 | 기준 결과 |
|---|---|---|
| **AND-1** | 딥링크(`agentflow://pair?...`) → `adb reverse` **직접 연결(프록시 없음)** → SAS 4단계 페어링(`코드가 같습니다` → `호스트 확인하고 연결` → `이 권한으로 연결` → `완료` → `홈으로`) | PASS |
| **AND-2** | `봇` 탭 → `예약 스케줄` 허브 진입 → 자연어 빠른 생성 카드 + `예정된 실행` 타임라인 + `딥 드릴` 배지 렌더링 | PASS |
| **AND-3** | `+ 추가` → `새 스케줄 만들기` 시트 → `기능 비교 딥드릴 프리셋` 원탭 채움 → `저장` → 리스트 반영 | PASS |
| **AND-4** | `전체 스케줄` 스크롤 → `지금 실행` 탭 → 서버 런 생성(`serverRuns >= 1`) 및 버튼 상태 정상 복구(`처리 중…` 고착 없음) | PASS |
| **AND-5** | `봇·스킬 건강 스튜디오` 및 `봇 템플릿 카탈로그` 네비게이션 및 뒤로가기 | PASS |
| **AND-6** | 개별 봇 스레드 진입 → `예약 스케줄` 섹션 `+ 스케줄 추가` 표시 및 데스크톱 전용 잠금 문구 미노출 | PASS |
| **AND-7** | 전 구간 `logcat -s AndroidRuntime:E` 치명적 크래시(`FATAL EXCEPTION`) 0건 | PASS |
| **AND-8** | **[자동화됨]** `mobile/android/app/src/androidTest/kotlin/com/agentflow/mobile/e2e/McpReadOnlyRealServerE2eTest.kt` (`cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform android`): 실서버(`af-desk-server`, 격리 빈 dir·모델 호출 0회) `POST /api/bots` + `POST /api/mcp-marketplace/install` 2종(연결됨/비활성) 시드 후 봇 스레드 `연결된 MCP 도구` Compose UI 트리 검증: `Role.Switch` 0건·스레드 `ToggleableState` 0건, `Attached MCP`(`stdio · 미점검`, `연결됨`) vs `Unattached MCP`(`stdio · 비활성`, `연결 안 됨`) 구분 노출, `"MCP 연결은 데스크톱에서 바꿀 수 있습니다."` 노출, `logcat` `FATAL EXCEPTION` 0건 | PASS (단독 실행 `OK (1 test)`, 치명적 크래시 0건. iOS 동시 실행에서는 봇 행 대기 중 실패, #773) |

### iOS (`iPhone 18 Pro` 시뮬레이터, `build 20`)

| ID | 검증 항목 | 기준 결과 |
|---|---|---|
| **IOS-1** | `AgentFlowKit` 전체 스위프트 단위 테스트 (`SchedulesView`, `ScheduleComposer`, 파싱·정책·모델 전체) | PASS (`267/267`) |
| **IOS-2** | `xcodebuild` 시뮬레이터 빌드·설치·런치 및 첫 화면(`홈`/`확인`/`프로젝트`/`봇` 플로팅 탭바, `기기 연결`, 모델 선택기) 시각 확인 | PASS |
| **IOS-3** | **[자동화됨]** `mobile/ios/UITests/McpReadOnlyRealServerUITests.swift` (`cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform ios`): 실서버(`af-desk-server`, 격리 빈 dir·모델 호출 0회) `iPhone 18 Pro` 시뮬레이터 딥링크 페어링 후 봇 스레드 `연결된 MCP 도구` XCUITest(`AgentFlowUITests`) 접근성 트리 검증: `app.switches.count == 0`, `Attached MCP`(`stdio · 미점검`, `연결됨`) vs `Unattached MCP`(`stdio · 비활성`, `연결 안 됨`) 구분 노출, `"MCP 연결은 데스크톱에서 바꿀 수 있습니다."` 노출 | FAIL (pre-existing: `MCP Verify Bot row must exist`, `xcodebuild` exit 65) |

---

## 4. 이번 실기 검증에서 발견·수정한 결함 기록

추후 유사 회귀를 막기 위해 실제 테스트에서 잡아낸 결함과 대응 회귀 테스트를 기록합니다.

1. **`af install` 심볼릭 링크로 인한 커스텀 워크플로우 검증 `502 tools_lock_missing` (`server-rs`)**
   - **원인**: `af install`은 `.agent-flow/bin/af`를 `<repo>/.git/agent-flow/kit/bin/af` 심볼릭 링크로 설치하지만 `compositions.rs::resolve_af_binary_for_compositions`가 모든 심볼릭 링크를 일괄 거부함.
   - **수정**: [`compositions.rs`](../../server-rs/crates/af-desk-server/src/features/af_cli/compositions.rs)에 `resolve_project_af_executable`을 추가해 정규화 경로가 저장소 내부 `.git/agent-flow/kit/bin` 또는 `.agent-flow/bin`에 포함되는 일반 실행 파일 심볼릭 링크만 허용하고 외부 탈출 심볼릭 링크는 계속 거부.
   - **회귀 테스트**: `features::af_cli::compositions::tests::resolve_project_af_accepts_contained_kit_symlink_and_rejects_escape`.
2. **Android 페어링 시 `GET /.well-known/afdesk/environment` 직후 `POST /api/auth/pair/exchange` Keep-Alive 풀 재사용 실패 (`mobile/android`)**
   - **원인**: `@UnauthenticatedClient` OkHttp가 `retryOnConnectionFailure(false)` + `OneShotJsonRequestBody(isOneShot = true)` 상태에서 기본 Keep-Alive 커넥션 풀을 사용해, 직전 `GET` 소켓이 반닫힘(`adb reverse`/네트워크 전환) 상태일 때 `POST /api/auth/pair/exchange`가 실패(`Mac에 연결할 수 없어요`).
   - **수정**: [`NetworkModule.kt`](../../mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/di/NetworkModule.kt)의 `@UnauthenticatedClient`에 `ConnectionPool(0, 1, TimeUnit.MILLISECONDS)`를 적용하고 [`AgentFlowApiService.kt`](../../mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt)의 `UnauthenticatedAgentFlowApiService` 페어링 요청에 `@Headers("Connection: close")`를 추가해 매 요청 새 연결을 사용하도록 보장 (`versionCode 22`).
   - **회귀 테스트**: [`UnauthenticatedPairingClientTest.kt`](../../mobile/android/core/network/src/test/kotlin/com/agentflow/mobile/core/network/UnauthenticatedPairingClientTest.kt) + 에뮬레이터 `adb reverse` 직접 페어링 통과.
3. **ADR-0010 / ADR-0015 반영 이후 구 프롬프트 단언 불일치 3건 (`server-rs` 테스트)**
   - **원인**: ADR-0015(프롬프트 캐시 분리)로 오케스트레이터의 등록 프로젝트 목록이 정적 `--append-system-prompt`에서 동적 `-p` `[Turn Context]`로 이동했고, ADR-0010으로 재개 턴에 `[Active Stack Skills Reminder]`가 붙도록 변경됐으나 구 테스트 3건이 이전 포맷을 기대함.
   - **수정**: [`user_regression_cases.rs`](../../server-rs/crates/af-desk-server/tests/user_regression_cases.rs) 및 [`session_chat_runner.rs`](../../server-rs/crates/af-desk-server/tests/session_chat_runner.rs)의 단언을 약화 없이 신규 계약(`[Turn Context]` 프로젝트 목록 확인, 재개 턴 전체 컨텍스트 미재주입 + `[User Message]` 보존)으로 정렬.

---

## 5. 환경 참고 사항 (재실행 시 체크)

- **실 `claude` CLI 테스트 전**: `claude auth status`에서 `"loggedIn": true`인지 먼저 확인합니다. OAuth 세션이 만료된 경우 AgentFlow는 `cli_error` (`Failed to authenticate: OAuth session expired`)를 정상 반환합니다.
- **실 `codex`/`agy` 멀티 스텝 타임아웃**: 코드 리뷰·테스트 작성처럼 파일 읽기+테스트 실행이 포함된 복합 스텝은 단발 턴당 180초를 넘길 수 있으므로 온디맨드 실 CLI 검증 시 240~300초 타임아웃을 권장합니다.
- **Android 에뮬레이터 `uiautomator dump`**: 페어링 화면의 1초 카운트다운(`QR 유효 시간 ...초 남음`)이 Compose 재구성을 유발하므로 `uiautomator dump --compressed` 옵션을 사용해야 지연 없이 UI 트리를 덤프할 수 있습니다.
