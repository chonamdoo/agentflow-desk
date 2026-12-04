# 개발 후·릴리스 전 회귀 점검 시나리오

이 문서는 기능 개발 완료 후와 릴리스 직전에 반복 확인하는 **실사용 회귀 점검 체크리스트**다. 전 플랫폼 E2E 기준은 [`cross-platform-e2e-regression-playbook.md`](cross-platform-e2e-regression-playbook.md)를 함께 참고한다.

- **적용 대상**: `server-rs` (`af-desk-server`, `af-desk-db`, `af-skill-bundle`, `af-skills-mcp`), Mac GPUI (`desk-protocol`, `desk-gpui`), Web UI (`app/apps/web`, `app/packages/contracts`), macOS 배포 번들
- **필수 안전 수칙 (`AGENTS.md` §3)**
  - 로컬 E2E·HTTP 검증은 반드시 격리된 임시 데이터 디렉터리(`/tmp/af-*`)와 임시 포트(`--port 0`)에서만 실행한다. 사용자 프로덕션 `~/.agentflow-desk/`와 상주 서버(`4317`)는 건드리지 않는다.
  - 자동화 테스트 코드에는 유료 모델 호출을 넣지 않는다. 실제 프로바이더(Claude, Codex, Antigravity) 응답 비교와 워크플로우 실 실행은 온디맨드 수동 점검으로 분리한다.
  - 토큰, 로그인 파일, 서명 인증서, 공증 자격 증명은 읽거나 옮기거나 커밋하지 않는다.

---

## 빠른 자동 검증 명령 (개발 직후 필수)

```bash
# 1) 변경분 린트·주석·외부 경쟁 제품명 차단 검사 (위반 0건 필수)
sh tools/lint-diff.sh --staged

# 2) ADR·스킬 정합성 CI 검사
bash tools/check-adr-ci.sh
bash tools/check-skills-ci.sh

# 3) 서버 핵심 회귀 스위트 (응답 말투, 빈 INSTRUCTIONS.md, 스킬 자동 주입, 세션/봇/실시간 동기화)
cargo test --manifest-path server-rs/Cargo.toml -p af-skill-bundle -p af-skills-mcp
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server \
  --test agent_config_unified_api \
  --test skills_auto_loader_e2e \
  --test session_chat_runner \
  --test model_switch_and_realtime_fixes \
  --test stream_drain_resilience \
  --test user_regression_cases \
  --test batch4_realtime_cutover \
  --test desk_ux_reliability_wave_b \
  --test bot_resume_reseed_e2e \
  --test room_runner_e2e

# 4) Mac GPUI 프로토콜 + 실측 레이아웃 감사 (5개 창 크기 × 다크/라이트)
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-protocol --tests
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui \
  --test agent_config_scroll_layout \
  --test pane_layout_audit \
  --test project_header_layout \
  --test settings_pane_layout \
  --test ux_reliability_layout

# 5) Web 계약·단위 테스트 및 프로덕션 번들 빌드
pnpm --dir app --filter ./apps/web typecheck
pnpm --dir app --filter ./apps/web test
pnpm --dir app --filter ./apps/web build
```

---

## 1. 응답 말투, 빈 `INSTRUCTIONS.md` 스타터, CLI 동기화

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **RS-1** | 신규·빈 상태 기본값 | 격리 `AFDESK_DATA_DIR`로 서버 기동 후 `GET /api/settings`, `GET /api/snapshot`, `GET /api/agent-config/files`, `GET /api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md` | `responseStyle`가 `{ preset: "default", customText: "" }` (`쉬운 설명 · 간결체`)이고, `INSTRUCTIONS.md`는 `exists: false`, `content: ""`이며 UI에 `비어 있음` 배지가 표시된다. |
| **RS-2** | 5종 프리셋 전환과 새로고침 복원 | `default`, `concise`, `friendly`, `custom`, `none` 순서로 `PATCH /api/settings` 및 Web/GPUI `설정 → 일반 → 응답 말투` 전환 후 전체 새로고침(`page.reload()`) | 모든 프리셋이 HTTP `200`으로 저장되고 새로고침 후 선택한 프리셋과 `customText`가 그대로 복원된다. 프리셋만 바꾼 부분 `PATCH`에서도 기존 `customText`가 유지된다. |
| **RS-3** | 입력 제한 및 빈 `직접 입력` 저장 차단 | `invalid-style` 프리셋 전송, `customText` 4,001자 전송, UI에서 `직접 입력` 선택 후 빈 값·공백만 입력 | 잘못된 프리셋과 4,000자 초과는 HTTP `400` (`invalid_settings_patch`)을 반환하며 기존 설정이 깨지지 않는다. UI에서 `직접 입력`을 눌렀을 때 조기 빈 `PATCH`가 발생하지 않고, 빈 값·공백 입력 시 `말투 적용` 버튼이 비활성화된다. |
| **RS-4** | 손상 `settings.json` 자동 복구 | 임시 데이터 디렉터리에 잘못된 JSON 문법의 `settings.json`을 배치한 뒤 `af-desk-server` 기동 | 서버가 크래시 없이 기본 설정(`responseStyle.preset = "default"`)으로 자동 복구해 정상 응답한다. |
| **RS-5** | 사용자 `INSTRUCTIONS.md` 공존 및 삭제 복귀 | `PUT /api/agent-config/file`로 사용자 지침 저장 → `GET /api/sessions/<sid>/agent-config/loaded` 확인 → `DELETE /api/agent-config/file`로 삭제 | 저장 후 `loaded` 목록에 숨김 `response_style`(`settings.json#responseStyle`)과 `primary`(`INSTRUCTIONS.md`)가 함께 나타난다. 삭제 후 `비어 있음` 배지로 돌아가고 `file_diff` 미리보기가 남지 않는다. |
| **RS-6** | `none` 전환 후 `sync-cli` 관리 블록 정리 | 사용자 기존 내용이 들어 있는 외부 CLI 지침 파일 준비 → `responseStyle`을 `none`으로 변경 → `sync-cli` 실행 | AgentFlow가 삽입한 관리 블록만 제거되고 사용자의 기존 지침 내용은 손상 없이 보존된다. |
| **RS-7** | 실제 모델 출력 A/B 비교 *(온디맨드 수동)* | 동일 질문(예: `"HTTP 429 에러가 뭐야?"`)을 `default`, `friendly`, `custom`(예: `"모든 답변을 딱 1문장으로 끝내고 문장 끝에 [STYLE_CUSTOM_OK]를 붙여라."`)으로 각각 실행 | `default`(핵심 요약·쉬운 설명), `friendly`(친근한 협업 톤), `custom`(정확히 1문장 + `[STYLE_CUSTOM_OK]` 포함) 간 출력 차이가 분명히 드러난다. |

- [ ] **RS-1 ~ RS-6** 자동화·로컬 서버 검증 통과
- [ ] **RS-7** 온디맨드 실 모델 A/B 확인 *(프롬프트·응답 말투 변경 시 필수)*

---

## 2. MCP-over-Skills 영문 스킬 2종 및 워크플로우 자동 주입 격리

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **SK-1** | `coding-and-review-principles@1.1.0` 불변성 및 비노출 | `git diff HEAD -- skills/desk/coding-and-review-principles/1.0.0/SKILL.md`, `GET /api/agent-config/skills`, `desk-skills` stdio JSON-RPC (`initialize`, `tools/list`, `skills_get`) | `1.0.0` 파일 diff `0건`. UI 스킬 목록 API에서 `coding-and-review-principles`와 `database-design`이 숨김·읽기 전용으로 유지된다(`count=0` 또는 미노출). `skills_get`은 영문 전용 `coding-and-review-principles@1.1.0`(10 Core Checks + 8 Design Principles)을 반환한다. |
| **SK-2** | 코드 개발·리뷰 턴 0순위 주입 및 격리 | 언어·매니페스트 유무가 다른 저장소에서 코드 개발, 코드 리뷰, 순수 DB 설계, 일반 대화 턴 실행 후 `session-skill-receipts/<sid>.jsonl` 확인 | 코드 개발과 코드 리뷰 턴에는 언어·매니페스트와 무관하게 `coding-and-review-principles@1.1.0`이 0순위로 주입된다. 순수 DB 설계 턴과 일반 대화 턴에는 주입되지 않는다. |
| **SK-3** | `database-design@1.0.0` 양성 매칭 | `desk-skills` `search_skills`에 `"postgresql index deadlock migration"`, `"mongodb redis cache"`, `"디비 스키마 인덱스 트랜잭션"` 질의 및 `skills_get` 호출 | 관계형·비관계형·한국어 DB 질의 3종 모두 상위 5건 안에 `database-design@1.0.0`이 포함되고 `SKILL.md` 본문이 정상 반환된다. |
| **SK-4** | `database-design@1.0.0` 비-DB 오탐 0건 | `search_skills`에 `"zod schema"`, `"JSON schema"`, `"GraphQL 스키마"`, `"Explain React hooks"`, `"Fix index.ts"`, `"Update Cargo.lock"`, `"React Native migration"`, `"HTTP browser cache"`, `"UI pagination component"`, `"이미지 캐시 추가"`, `"배열 인덱스 버그"`, `"샌드박스 격리"` 12종 질의 | 12종 모두에서 `database-design`이 반환되지 않는다(오탐 `0건`). |
| **SK-5** | DB+코드 복합 턴 동시 로드 | DB 스키마 설계와 애플리케이션 코드 구현을 함께 요청하는 복합 턴 실행 | `coding-and-review-principles`와 `database-design` 2종이 함께 로드된다. |
| **SK-6** | 7단계 워크플로우(`core-stage1`) 모델 라우팅 및 영수증 *(실 실행은 온디맨드)* | `GET /api/af/compositions?project=<id>`, `PATCH /api/settings`(`af.workflowDefaults["core-stage1"]`에서 `work=agy`, `review=claude`), `POST /api/af/compositions/resolve-models` + 실 실행 영수증 확인 | `core-stage1` 7단계(`spec`, `plan`, `work`, `verify`, `review`, `spec_check`, `done`)가 노출된다. `work=agy`(`inherited: false`), `review=claude`(`inherited: false`), 나머지 스텝은 기본 프로바이더(`inherited: true`)로 해석된다. 실 실행 시 `session-skill-receipts/<sid>.jsonl`에 각 단계별 의도한 스킬만 기록된다. |

- [ ] **SK-1 ~ SK-5** `desk-skills` stdio JSON-RPC 및 `skills_auto_loader_e2e` 통과
- [ ] **SK-6** `core-stage1` 라우팅 검증 완료 *(실 CLI 실행은 워크플로우·스킬 변경 시 온디맨드 수행)*

---

## 3. 모델 전환, `@멘션`, `다시 하기`, 실패 후 대화 맥락 보존

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **MS-1** | 미지원·구버전 고정 모델 사전 폴백 | 라이브 모델 목록(`provider-models-cache.json`, `status == "live"`)에 없는 모델(예: 구버전 Codex 모델 `gpt-6.2-astra`)이 `bot_provider_pref` 또는 `settings.json`에 저장된 상태에서 턴 시작 | 존재하지 않는 `-m` 인자를 그대로 넘기지 않고 라이브 기본 모델로 사전 폴백해 실행된다. |
| **MS-2** | `unsupported_model` 런타임 분류 및 자동 복구 | CLI가 `"model is not supported"` 또는 `"not supported when using codex"` 오류를 반환하는 상황 재현 | 일반 `cli_error`로 묻히지 않고 `unsupported_model`로 분류되며, 고정 `-m`을 해제한 자동 재시도로 복구하거나 재실패 시 모델 변경 안내를 명확히 표시한다. |
| **MS-3** | 입력창 모델 변경 후 `@봇 멘션` 전송 | 세션 입력창에서 모델을 변경(예: `Opus 5.5 · 중간`)한 직후 `@봇` 멘션 메시지 전송 | 요청에 변경된 `modelSelection`이 전달되어 봇의 구버전 고정 모델이 아니라 사용자가 선택한 모델로 실행된다. |
| **MS-4** | 실패 후 모델 변경 → `다시 하기` 및 첨부 보존 | PNG·파일을 첨부한 `@봇` 턴이 실패한 뒤 입력창 모델을 변경하고 `다시 하기` 클릭 | 변경된 모델이 실제 적용되고, 원본 첨부 파일이 유실되지 않는다. 재전송 본문에 화면 표시용 문자열(`📎 파일명 · 📎 파일명`)이 덧붙어 오염되지 않는다. |
| **MS-5** | 실패(`cli_error`)·`@봇` 턴 직후 후속 지시 맥락 보존 | 1턴 일반 대화 → 2턴 실패(`cli_error`) 또는 `@봇` 멘션 + 첨부 → 모델 또는 프로바이더 전환 → 3턴 `"지시한거 다시 실행해줘"` 전송 | 이전 CLI `resume_token`만 이어받아 2턴을 잊어버리지 않는다. 직전 사용자 지시와 첨부 정보(파일명·저장 경로)가 다음 턴에 전달되어 2턴 요청을 정상 인지한다. |

- [ ] **MS-1 ~ MS-5** 서버 단위·통합 테스트 및 GPUI 재전송 경로 확인 완료

---

## 4. 실시간 UI 동기화 및 삭제 후 즉시 반영 (GPUI, Web, Server)

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **RT-1** | 프로젝트 하위 대화 삭제(0ms 낙관적 제거·롤백) | 사이드바에서 프로젝트 하위 대화 삭제 확인(대화 2개 이상인 경우, 마지막 1개인 경우, API 강제 실패 경우) | 확인 클릭 즉시(0ms) 사이드바와 채팅 화면에서 제거된다. 남은 대화가 있으면 다음 대화로 전환되고, 마지막 대화면 `WorkspaceEmpty`로 즉시 전환된다. API 실패 시 목록·화면을 롤백하고 오류를 안내한다. |
| **RT-2** | 서버 세션 아카이브 즉시 WS 푸시 | `POST /api/sessions/:id/archive` 호출(워크트리가 있는 세션 포함) | DB 아카이브 커밋 직후(git worktree 정리 완료 전) `sync_db_events_and_notify`가 호출되어 다른 클라이언트에도 즉시 반영되며, HTTP 응답 `{ session, worktree, seq }` 계약은 그대로 유지된다. |
| **RT-3** | Web 활성 세션 삭제 이탈 및 원격 삭제 정리 | Web `/sessions/$sessionId`에서 스레드 메뉴·목록·커맨드 팔레트로 삭제하거나, 타 클라이언트에서 프로젝트·세션·봇·봇 대화·그룹방·자동화·설정 파일 삭제 | 삭제된 대화·프로젝트·그룹방·자동화 화면에 고착되거나 빈 화면이 되지 않고 안전하게 이탈한다. 죽은 선택 ID(`selected_session_id`, `selectedRoomId` 등)와 오래된 `file_diff` 미리보기가 남지 않는다. |
| **RT-4** | 봇 승인·사이드바 배지·그룹방 카드 즉시 반영 | 타 클라이언트/API에서 봇 승인 생성·승인(`bot.approval.approved`)·거절, 그룹방 액션 카드 생성·확정·예산 중단(`room.card_created`, `room.card_settled`, `room.halted_budget`) 발생 | GPUI `BotsPane`/`InboxPane` 카드, 사이드바 `확인할 일` 미확인 배지, 열린 그룹방 카드 목록이 수동 새로고침 없이 즉시 갱신된다. |
| **RT-5** | 자동화·운영 점검·MCP 마켓·설정·GitHub 해제 반영 | 예약/자동화 생성·수정·실행·취소(`automation.*`), 운영 점검, MCP 마켓플레이스 설치·토글·제거, 설정 변경, GitHub 로컬 전환(`project.updated`) | 열린 `AutomationsPane`, `SchedulePane`, `ThreadPane`/`BotsPane` MCP 미리보기, `AgentConfigPane`, Web 사이드바·목록이 즉시 동기화된다. |
| **RT-6** | WS 재연결 및 보존 갭(retention gap) 복구 | WS 단절 후 재연결(`fromSeq` 이어받기) 및 이벤트 보존 구간 갭 강제 유발 | 일반 재연결에서는 놓친 이벤트를 이어받고 GPUI(`RealtimeResynced`)가 열린 화면을 재동기화한다. 이벤트 보존 갭 발생 시 서버가 `{ "type": "resync", "reason": "gap", "seq": ... }` 프레임을 전송하고 GPUI와 Web이 스냅샷을 재동기화한다. |
| **RT-7** | 라이브 모델 탐색 후 `GET /api/snapshot` 계약 파싱 | 백그라운드 라이브 모델 탐색 완료 후(Codex raw `ultra` 등 신규 effort 값, 홈 러너 미연결 `responsive`/`capabilities`, `claude`/`codex` agent-config root 포함) Web 클라이언트 로드 | `app/packages/contracts` `Snapshot.safeParse`와 `agent-config` 파싱이 오류 없이 통과하고 UI 설정 변경·저장이 정상 동작한다. |

- [ ] **RT-1 ~ RT-7** GPUI, Web, Server 실시간 동기화 회귀 검증 통과

---

## 5. 전 화면 UI 레이아웃 실측 (`ADR-0001`, 5개 창 크기 × 다크/라이트)

스타일 코드만 읽고 추측하지 않는다. GPUI는 CoreText+Taffy 바운딩 박스 실측 테스트로, Web은 실제 헤드리스 Chromium DOM 측정으로 확인한다.

- **필수 창 크기 5종**: `900×640`, `1024×700`, `1120×720`, `1280×800`, `1440×900`
- **필수 테마 2종**: 다크(Dark), 라이트(Light) (총 10개 조합)

| ID | 점검 화면 / 영역 | 실측 확인 항목 | 합격 기준 |
|---|---|---|---|
| **UI-1** | `설정 → 일반` (`응답 말투`) | 5종 프리셋 버튼, `직접 입력` 입력란, `말투 적용` 버튼, 다크/라이트 대비 | 모든 창 크기·테마에서 버튼 겹침·클리핑 `0건`, 대칭 패딩 오차 `|top - bottom| <= 1.5px`. |
| **UI-2** | `에이전트 구성 → 메모리·파일` | `공통 지침` 1줄 제목, `비어 있음` 배지, 안내 배너, 스크롤 뷰포트 | `공통 지침` 제목이 세로로 한 글자씩 찌그러지지 않는다(`width < 28px && height > 44px` 검사 `0건`). 목록이 늘어나도 하단 잘림이나 과도한 빈 여백이 없다. |
| **UI-3** | **프로젝트 상단 탭 바 & 최상단 헤더** | 좌측 탭(`대화`, `작업 · PR`, `QA`, `팩토리 · 장애`), 브랜치 배지, 우측 액션 버튼(`프로젝트 제거`), 최상단 `■ 전체 정지` (사이드바 열림 및 좁은 창 폭 포함) | `900×640`·`1024×700`을 포함한 모든 창 크기에서 **`프로젝트 제거` 잘림(`프로젝트 제` 등) `0건`**, 탭·버튼 겹침 `0건`, `■ 전체 정지` 잘림 `0건`. |
| **UI-4** | Web UI DOM 오버플로 및 무오류 | 실제 `af-desk-server --web-dir app/apps/web/dist` 대상으로 Chromium에서 `설정 → 일반`, `에이전트 → 메모리`, 주요 세션 화면 검증 | 가로 overflow `0건` (`scrollWidth <= clientWidth`), `console` 오류 `0건`, `pageerror` `0건`, 예상 외 HTTP 4xx/5xx `0건`. |

- [ ] **UI-1 ~ UI-3** `pane_layout_audit`, `agent_config_scroll_layout`, `settings_pane_layout`, `ux_reliability_layout` 전 조합 통과
- [ ] **UI-4** 실제 브라우저 DOM 오버플로 `0건` 확인

---

## 6. 배포·서명·공증·캐시 정리 검증

macOS 릴리스 직전과 직후에 순서대로 확인한다.

| ID | 단계 | 실행 확인 명령 / 기준 | 합격 기준 |
|---|---|---|---|
| **RL-1** | `.app` 내부 서명 및 선(先) 공증·스테이플링 | 번들 바이너리 + `AgentFlowComputerUse.app` + `AgentFlow.app` hardened runtime 서명 → `codesign --verify --deep --strict --verbose=2 <AgentFlow.app>` → `xcrun notarytool submit` → `xcrun stapler staple <AgentFlow.app>` → `xcrun stapler validate <AgentFlow.app>` | `.dmg` 패키징 **이전에** `AgentFlow.app` 자체가 공증·스테이플링 통과(`The validate action worked!`). |
| **RL-2** | `.dmg` 패키징·공증·이중 스테이플링 | 스테이플링된 `AgentFlow.app`으로 `.dmg` 생성 → `.dmg` 서명 → `xcrun notarytool submit` → `xcrun stapler staple <AgentFlow.dmg>` → `xcrun stapler validate <AgentFlow.dmg>` | `.app`과 `.dmg` 양쪽 모두 공증 티켓이 스테이플링된다. |
| **RL-3** | 라이브 GitHub 다운로드 사후 검증 | GitHub 릴리스에서 실제 `.dmg`를 임시 경로로 다운로드 → `shasum -a 256` 대조 → 마운트 후 `xcrun stapler validate`, `spctl --assess --type execute --verbose=4`, `codesign --verify --deep --strict` 실행 | README/릴리스 노트의 SHA-256과 일치하고 `.dmg` 및 내부 `AgentFlow.app`이 `stapler`·`spctl`·`codesign`을 모두 통과한다. |
| **RL-4** | `/api/health` 버전 일치 | 배포된 앱 기동 후 `curl -fsS http://127.0.0.1:4317/api/health` 확인 | 응답 버전이 릴리스 태그, `Info.plist`, README 표기 버전과 일치한다. |
| **RL-5** | 프로세스·임시 파일·빌드 캐시 정리 (`AGENTS.md` §9) | 테스트용 서버·에뮬레이터·시뮬레이터·헤드리스 브라우저 종료, `/tmp/af-*` 제거, 무거운 빌드 캐시(`server-rs/target/`, `experiments/desk-gpui/target/`, `app/apps/web/dist/`, `native/computer-use-macos/.build/`, `mobile/android/**/build/`) 정리 | 잔류 테스트 프로세스 `0건`, `/tmp/af-*` `0건`, 불필요한 대용량 빌드 산출물 정리 완료. |

- [ ] **RL-1 ~ RL-4** 릴리스 배포 파일 서명·이중 공증·라이브 검증 완료
- [ ] **RL-5** 프로세스·`/tmp/af-*`·빌드 캐시 정리 완료
