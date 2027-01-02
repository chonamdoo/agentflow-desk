# 개발 후·릴리스 전 회귀 점검 시나리오

이 문서는 기능 개발 완료 후와 릴리스 직전에 반복 확인하는 **실사용 회귀 점검 체크리스트**다. 전 플랫폼 E2E 기준은 [`cross-platform-e2e-regression-playbook.md`](cross-platform-e2e-regression-playbook.md)를 함께 참고한다.

- **적용 대상**: `server-rs`, Mac GPUI (`desk-protocol`, `desk-gpui`), Web UI (`app/apps/web`, `app/packages/contracts`), macOS 배포 번들
- **병합 전 확인**: PR마다 실제 화면 표시·동작·권한·연관 경로 회귀 네 칸을 [`REVIEW.md`](../../REVIEW.md) §9 기준으로 닫는다. 적용 대조 결과는 아래 §11에 있다.
- **공통 불변식 · 기계 게이트 포인터**: 격리 실행(`/tmp/af-*`, `--port 0`), 유료 LLM 호출 금지, 비밀 보호는 [`AGENTS.md`](../../AGENTS.md) §3을 따르며, 기본 정적·스킬·아키텍처·계약 검사는 아래 게이트로 일괄 강제한다.

| 게이트 / 지침 포인터 | 대체된 수동 명령 범위 |
|---|---|
| `sh tools/lint-diff.sh --staged` · `bash tools/check-adr-ci.sh` | diff 린트·주석·경쟁 제품명·rustfmt·workspace clippy·TS 계약·`af-arch-lint` |
| `bash tools/check-skills-ci.sh` | `af-skill-bundle`/`af-skills-mcp` 시험·스킬 락·MCP 중복·`af-feature-map-check` |
| `server-rs/AGENTS.md` · `experiments/desk-gpui/AGENTS.md` · `app/AGENTS.md` | 영역별 빌드·타입체크·단위 시험 기본 명령 |

## 핵심 회귀 관리

자동 검사와 실제 모델·화면 검수의 근거를 구분한다.
`room_summary_e2e`, `room_runner_e2e`, `bot_resume_reseed_e2e`는 PR 검사에서 실행한다.
관련 변경에서는 `user_regression_cases`의 단계별 모델 선택만 추가로 실행한다. 나머지 사례는 아래 전체 시험으로 확인한다.

## 추가 회귀 스위트 (게이트 외 개별 E2E)

```bash
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support \
  --test agent_config_unified_api --test skills_auto_loader_e2e --test session_chat_runner \
  --test model_switch_and_realtime_fixes --test stream_drain_resilience --test user_regression_cases \
  --test batch4_realtime_cutover --test desk_ux_reliability_wave_b \
  --test mobile_auth_surface --test bots_fail_closed --test af_abort_target --test dark_factory_integration
bash experiments/desk-gpui/scripts/test-codesign-identity.sh
swift test --package-path native/computer-use-macos --filter CodeSigningTests
sh tools/gallery-gate.sh
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui --features test-support \
  --test settings_pane_layout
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
| **SK-1** | `coding-and-review-principles@2.1.0` 불변성·비노출 및 퇴역 스킬 4종 | `git diff HEAD -- skills/desk/coding-and-review-principles/1.0.0/SKILL.md skills/desk/coding-and-review-principles/1.1.0/SKILL.md skills/desk/coding-and-review-principles/1.2.0/SKILL.md skills/desk/coding-and-review-principles/2.0.0/SKILL.md`, `GET /api/agent-config/skills`, `desk-skills` stdio JSON-RPC (`initialize`, `tools/list`, `skills_get`) | `1.0.0`·`1.1.0`·`1.2.0`·`2.0.0` 파일 diff `0건`. UI 스킬 목록 API에서 `coding-and-review-principles`와 `database-design`이 숨김·읽기 전용으로 유지된다(`count=0` 또는 미노출). `skills_get`은 영문 전용 `coding-and-review-principles@2.1.0`(10 Core Checks + 8 Design Principles + No Over-Testing and Test Lifecycle + Mock boundaries)을 반환하고, 퇴역한 `tdd`·`solid-architecture-review`·`code-generation-discipline`·`comment-authoring-discipline`은 발행 목록과 자동 선택에서 제외된다(`skills/skills.lock.json` 기존 항목은 `revoked: true`로 유지). |
| **SK-2** | 프로젝트 규칙 유지와 일반 원칙 선택 | 프로젝트 `.agent-flow/INSTRUCTIONS.md`에 실패 처리 규칙을 적는다. 개발·리뷰·일반 대화에서 기본값, 자동 로드 끄기, 슬래시 명령, `pinnedSkills`를 비교한다. | 기본값과 자동 로드 끄기에서 프로젝트 규칙은 남고 `coding-and-review-principles`는 프롬프트와 해당 턴의 로드 기록에 없다. 직접 요청하면 `owner_pin`으로 한 번 기록한다. `maxAutoSkills=1`일 때도 작업 스킬을 선택할 수 있다. |
| **SK-3** | `database-design@1.0.0` 양성 매칭 | `desk-skills` `search_skills`에 `"postgresql index deadlock migration"`, `"mongodb redis cache"`, `"디비 스키마 인덱스 트랜잭션"` 질의 및 `skills_get` 호출 | 관계형·비관계형·한국어 DB 질의 3종 모두 상위 5건 안에 `database-design@1.0.0`이 포함되고 `SKILL.md` 본문이 정상 반환된다. |
| **SK-4** | `database-design@1.0.0` 비-DB 오탐 0건 | `search_skills`에 `"zod schema"`, `"JSON schema"`, `"GraphQL 스키마"`, `"Explain React hooks"`, `"Fix index.ts"`, `"Update Cargo.lock"`, `"React Native migration"`, `"HTTP browser cache"`, `"UI pagination component"`, `"이미지 캐시 추가"`, `"배열 인덱스 버그"`, `"샌드박스 격리"` 12종 질의 | 12종 모두에서 `database-design`이 반환되지 않는다(오탐 `0건`). |
| **SK-5** | DB 설계와 코드 구현을 함께 요청 | DB 스키마 설계와 마이그레이션 코드 구현을 요청한다. | `database-design`을 선택한다. `coding-and-review-principles`는 직접 지정한 경우에만 선택한다. |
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
| **MS-6** | 대화 계정 비활성화·삭제 시 `account_unavailable` 안내와 초안 보존 | 대화에서 쓰던 계정을 끈 뒤 메시지·후속 제안·`Retry`·선택지 답 전송(`409 account_unavailable`), 줄 선 말의 마지막 턴 실패, `@봇` 계정만 꺼진 경우, 쓰던 계정 재활성화 후 30초 경과, 오른쪽 옆 대화에서 `계정 고르기` 클릭 | 적은 글이 입력창에 남고 오류 토스트 대신 안내와 `계정 고르기`·`계정 관리`(켜진 계정이 없으면 `계정 추가`·`꺼 둔 계정 보기`, `/settings/providers`)가 표시된다. 다른 계정을 고르거나 쓰던 계정을 다시 켜면(30초 지나도) 안내가 사라지고, 다시 끄고 목록이 갱신되면 다시 뜬다. `@봇` 계정만 꺼진 경우와 지난 턴 실패는 서버 오류 문구 그대로 표시되며, 오른쪽 옆 대화의 `계정 고르기`는 `/sessions/$sessionId`로 이동한다. |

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
| **RT-8** | 팀 결과가 빠진 채 끝난 턴의 알림과 작업 요청 (#5062) | 화면을 연 채 팀원을 띄운 작업 턴이 결과를 낸 뒤, ① 후속 답 없이 끝남 ② 실패하거나 멈춤 ③ 줄 선 다음 턴에서만 팀 결과가 빠짐 (`pm_work_tasks_e2e`의 `a_result_handed_in_without_its_team_is_told_and_not_counted`, `only_the_turn_that_lost_its_team_loses_its_request`) | ①은 새로고침 없이 답 **아래**에 `팀 결과가 빠졌을 수 있어요`가 보이고 그 턴의 요청을 거둔다. ②도 요청을 거두며, 팀이 없던 턴의 요청은 남는다. ③에서 앞 턴의 요청은 그대로 승인할 수 있다. 팀이 도는 턴의 요청은 `409 team_still_working`이다. |
| **RT-9** | 팀원까지 합친 사용량과 끊긴 턴 (#4988) | 팀원을 띄운 턴에서 대화의 사용량을 연 채 ① 도는 중에 본다 ② 정상으로 끝난다 ③ 도는 중에 서버를 강제로 끄고 다시 켠 뒤 이어 한다 ④ 멈춘다 ⑤ `agy` 봇이 답하는 방을 멈춘다 (`pm_team_usage_e2e`) | ① 도는 값에 `약`이 붙고 까닭이 한 줄 보인다. ② 확정값 하나로 바뀌고 `약`이 사라진다. 팀원 몫을 두 번 더하지 않는다. ③ 꺼지기 전의 몫이 남고, 다음 턴은 늘어난 만큼만 더하며, `약`은 남는다. ④·⑤ 그때까지 쓴 값이 `0`으로 바뀌지 않고 `약`이 붙는다. |
| **RT-10** | 보드와 PM 요약의 팀원 수와 팀 상태 (#4991) | ① 작업이 0개인 PM 대화에서 팀원을 띄운다 ② 같은 팀원이 다음 턴에 다시 나온다 ③ 끝난 팀원의 늦은 진행이 온다 ④ 작업 세션이 팀원을 띄운다 ⑤ 팀이 없는 대화를 연다 (`pm_work_tasks_e2e`의 `one_team_count_reaches_the_list_the_summary_and_the_notice_even_without_tasks`) | ①·④ 목록, 대화 상세, PM 요약의 수와 상태가 같고 알림의 `revision`이 목록과 같다. ② 한 번만 센다. ③ 끝난 팀원이 일하는 중으로 돌아가지 않는다. ⑤ `team`은 `null`이고 PM 요약에 팀 줄이 없다. 다른 프로젝트의 휴대폰은 `404`, 잘못된 토큰은 `401`이다. 실패한 턴의 팀은 `stopped`, 꺼졌는지 확인 못 한 CLI가 남으면 `stopping`, `estop`은 `policy_stop`이면서 오류 코드가 없거나 `estop_active`일 때만이다. |
| **RT-11** | 팀원까지 멈춘 것을 확인하고 답하기 (#4989) | ① 도는 팀원이 있는 대화를 멈춘다 ② 신호 없이 남는 프로세스가 있는 PM 대화(작업 0개 포함)를 `"workTasks":"stop"`으로 보관한다 ③ 그 상태로 서버를 다시 켠다 ④ `checkOnly: true`로 다시 확인한다 ⑤ 작업 둘을 멈추는 중에 서버를 강제로 끈다 (`pm_work_tasks_e2e`의 `a_conversation_without_tasks_is_put_away_only_after_its_whole_team_ended`, `checking_again_sends_no_signal_even_to_a_proven_teammate`, `a_server_killed_while_stopping_leaves_no_task_half_stopped`) | ① 팀원까지 끝난 뒤 답한다. 정상으로 끝난 턴의 개발 서버는 남는다. ② `409 work_tasks_not_stopped`이고 보관은 0건이며 PID와 끝내는 방법이 보인다. ③ `stopping`이 그대로다. ④ 신호를 보내지 않고, 사람이 직접 끝내면 풀린다. ⑤ 일부만 멈춘 작업이 없고 다시 켜도 시작하지 않는다. |
| **RT-12** | 대화의 에이전트 목록 (#5231) | ① 일반 대화에서 팀원 둘을 띄우고 한 명이 끝난 뒤 늦은 진행이 온다 ② 다음 턴에 같은 팀원이 다시 나온다 ③ PM 대화에서 작업 셋을 시작하고 그 안에서 팀원을 띄운다 ④ 첫 페이지를 읽은 뒤 목록이 바뀐다 ⑤ 팀원을 볼 수 없는 제공자의 대화를 연다 ⑥ 휴대폰으로 프로젝트 대화와 프로젝트 없는 대화를 읽는다 ⑦ 다시 시도한 작업의 앞 시도 대화를 보관한다 (`pm_work_tasks_e2e`의 `prior_attempt_is_read_only_and_detail_adds_attempts_without_changing_list`, `every_conversation_lists_its_agents_once_and_says_what_it_cannot_see`) | ① 끝난 팀원이 진행으로 돌아가지 않고 `session_agents`의 `revision`이 목록과 같다. ② 두 번 세지 않는다. ③ 작업 세션과 run은 따로 세지 않고 팀원의 `parentKey`가 작업이다. 모든 페이지의 줄 수가 `counts`와 같다. ④ `409 agents_cursor_stale`이다. ⑤ `counts`가 `null`이고 `0`으로 보이지 않는다. ⑥ 허용 프로젝트와 프로젝트 없는 대화는 `200`이고 `accountLabel`이 없다. 다른 프로젝트는 `404`이고 알림도 오지 않는다. ⑦ 앞 시도의 `target`이 지금 시도의 작업을 가리키고, 팀원을 볼 수 없으면 `counts`가 `null`이다. |
| **RT-13** | 도는 팀에 지금 전하기 (#4994) | ① 대기 턴과 일반 대기 메시지를 각각 전달한다 ② 수신 확인 전에 같은 말을 지우거나 다시 보낸다 ③ 응답이 늦거나 끊긴 뒤 중단하고 서버를 다시 켠다 ④ 휴대폰 A를 해제한 뒤 B로 앞지르기를 시도한다 ⑤ 보관 후 A를 해제하고 삭제한다 ⑥ 첫 답과 후속 답에서 오류를 내고 팀 작업은 3초 넘게 유지한다 (`pm_team_usage_e2e`의 `delivery_` 시험) | ① 팀은 멈추지 않고 대상 턴에 한 번 기록한다. ② `409 delivery_unsure`이며 대기 메시지가 남는다. ③ 주 요청의 완료와 사용량을 보존한다. 미확인 항목이 있으면 앞뒤 대기 항목을 모두 멈추고 재시작 후에도 `idle`이다. 마지막 미확인 항목을 지우면 실행할 턴이 있을 때 `queued`다. ④ B의 `send-now`와 `deliver`는 `403 owner_required`다. ⑤ 해제 전에는 `409 session_archived`, 해제 후에는 소유자만 삭제한다. ⑥ 오류 코드를 유지하고 6초 안에 닫는다. 팀이 일하는 동안 후속 답의 유예 시간은 흐르지 않는다. |

- [ ] **RT-1 ~ RT-13** GPUI, Web, Server 실시간 동기화 회귀 검증 통과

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
| **UI-5** | 네 제공자 훅 설정 조회 및 경계 차단 (`#5006`) | 격리 홈·프로젝트에 `claude`(`.claude/settings.json`), `codex`(`.codex/hooks.json`·`.codex/config.toml`), `agy`(`.gemini/config/hooks.json`·`.agents/hooks.json`), `grok`(`.grok/hooks/*.json`·`.grok/config.toml`) 훅을 배치하고 `GET /api/agent-config/hooks`, `GET /api/sessions/:id/agent-config/loaded`, `/agents?tab=hooks` 확인 | 모델 호출 `0회`로 네 제공자 훅이 각 출처 파일과 함께 모두 표시되고, 세션별 조회는 해당 제공자 훅만 반환한다. 심볼릭 링크·중간 조상 링크·잘못된 JSON/TOML은 오류로 분리되며 다른 제공자 훅 조회는 깨지지 않는다. TOML 오류 원문 줄과 민감 키/커스텀 헤더/배열 값/URL/matcher 비밀 값은 마스킹된다. |

- [ ] **UI-1 ~ UI-3** `sh tools/gallery-gate.sh`, `settings_pane_layout` 전 조합 통과
- [ ] **UI-4** 실제 브라우저 DOM 오버플로 `0건` 확인
- [ ] **UI-5** 네 제공자 훅 조회·경계 차단·비밀 마스킹(`#5006`) 확인

---

## 6. 배포·서명·공증·캐시 정리 검증

macOS 릴리스 직전과 직후에 순서대로 확인한다.

| ID | 단계 | 실행 확인 명령 / 기준 | 합격 기준 |
|---|---|---|---|
| **RL-1** | `.app` 내부 서명 및 선(先) 공증·스테이플링 (사람만) | 서명 신원은 `experiments/desk-gpui/scripts/codesign-identity.sh`가 고른다: `CODESIGN_IDENTITY`가 있으면 그 값(`-`는 임시 서명), 없으면 키체인의 `Developer ID Application`이 정확히 하나일 때 그것, 0개나 여럿이면 임시 서명. **에이전트가 빌드나 서명을 돌릴 때는 `CODESIGN_IDENTITY=-`로 임시 서명을 강제하고, Developer ID 서명과 아래 공증은 사람이 릴리스할 때만 한다.** 번들 바이너리 + `AgentFlowComputerUse.app` + `AgentFlow.app` hardened runtime 서명 → `codesign --verify --deep --strict --verbose=2 <AgentFlow.app>` → `xcrun notarytool submit` → `xcrun stapler staple <AgentFlow.app>` → `xcrun stapler validate <AgentFlow.app>` | `.dmg` 패키징 **이전에** `AgentFlow.app` 자체가 공증·스테이플링 통과(`The validate action worked!`). |
| **RL-2** | `.dmg` 패키징·공증·이중 스테이플링 | 스테이플링된 `AgentFlow.app`으로 `.dmg` 생성 → `.dmg` 서명 → `xcrun notarytool submit` → `xcrun stapler staple <AgentFlow.dmg>` → `xcrun stapler validate <AgentFlow.dmg>` | `.app`과 `.dmg` 양쪽 모두 공증 티켓이 스테이플링된다. |
| **RL-3** | 라이브 GitHub 다운로드 사후 검증 | GitHub 릴리스에서 실제 `.dmg`를 임시 경로로 다운로드 → `shasum -a 256` 대조 → 마운트 후 `xcrun stapler validate`, `spctl --assess --type execute --verbose=4`, `codesign --verify --deep --strict` 실행 | README/릴리스 노트의 SHA-256과 일치하고 `.dmg` 및 내부 `AgentFlow.app`이 `stapler`·`spctl`·`codesign`을 모두 통과한다. |
| **RL-4** | `/api/health` 버전 일치 | 배포된 앱 기동 후 `curl -fsS http://127.0.0.1:4317/api/health` 확인 | 응답 버전이 릴리스 태그, `Info.plist`, README 표기 버전과 일치한다. |
| **RL-5** | 프로세스·임시 파일·빌드 캐시 정리 (`AGENTS.md` §9) | 테스트용 서버·에뮬레이터·시뮬레이터·헤드리스 브라우저 종료, `/tmp/af-*` 제거, 무거운 빌드 캐시(`server-rs/target/`, `experiments/desk-gpui/target/`, `app/apps/web/dist/`, `native/computer-use-macos/.build/`, `mobile/android/**/build/`) 정리 | 잔류 테스트 프로세스 `0건`, `/tmp/af-*` `0건`, 불필요한 대용량 빌드 산출물 정리 완료. 병합 뒤 작업 트리와 `/tmp/af-<번호>*`는 [`tools/reclaim-merged.py`](../../README.md#reclaim-merged)로 근거를 보존한 뒤 휴지통으로 옮기고, 남긴 항목의 이유와 전후 여유 공간을 병합 기록에 붙인다. |
| **RL-6** | 이전 판으로 되돌릴 때 새 판의 DB 보호 | 새 마이그레이션이 적용된 DB를 옛 `af-desk-server`로 연다(`cargo test -p af-desk-server --features test-support --test s8_bundle_5 -- personal_host_recovery::unknown_migration_`) | 서버가 종료 코드 `78`로 끝나고 `agentflow.db`와 `-wal` 내용이 그대로다. Desk 앱은 재시작을 멈추고 연결 끊김 배너에 모르는 마이그레이션과 할 일을 보여 준다. 새 판으로는 다시 열린다. |

- [ ] **RL-1 ~ RL-4** 릴리스 배포 파일 서명·이중 공증·라이브 검증 완료
- [ ] **RL-5** 프로세스·`/tmp/af-*`·빌드 캐시 정리 완료

---

## 7. 이미지 첨부 전달, macOS 폴더 권한 차단, 멘션 버블·작업 카드 안정성

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **IMG-1** | 신규 대화 첫 턴·후속·스티어 이미지 첨부 수집 및 저장소 정제 | Web/GPUI 포맷(`source: { type: "base64", data }`) PNG 첨부로 `POST /api/sessions`, `POST /api/sessions/:id/messages`, `POST /api/sessions/:id/steer` 전송 후 SQLite `items`/`events`와 `chat-attachments/`, `GET /api/artifacts/:id` 확인 | 원본 PNG 바이트가 `chat-attachments/sessions/<sid>/`에 저장되고 `artifacts` 테이블에 등록되어 `GET /api/artifacts/:id`로 썸네일이 정상 반환된다. SQLite `items`/`events`와 WS 이벤트에는 대용량 raw base64가 남지 않으며, `type`/`mediaType`/`path`/`source.artifactId` 메타데이터가 Web `Snapshot.safeParse`와 GPUI 프로토콜을 모두 통과한다. |
| **IMG-2** | 3종 프로바이더(Claude·Codex·AGY) 및 `@봇` 멘션 실 이미지 전달 | PNG 첨부 턴을 Claude, Codex(신규 실행·이어가기), AGY ACP, 세션 내 `@봇` 멘션 및 대기열/복구 턴으로 각각 실행 | Codex는 신규·이어가기 모두 `-i <image_path>`를 전달하고, Claude는 `--add-dir <attachments_dir>`·`Read` 허용·저장 경로 블록을 포함하며, AGY ACP는 `session/prompt`에 `image` 콘텐츠 블록과 `--add-dir`을 함께 전달한다. `@봇` 핸드오프는 `bot_chat_messages.content`에 디스크 경로 문자열을 노출하지 않고 구조화된 첨부 목록을 `bot_chat_runner`로 전달한다. |
| **IMG-3** | `$HOME` 폴더 목록 조회 시 macOS TCC 권한 팝업 0건 | macOS에서 `GET /api/fs/list`(기본 `$HOME`) 호출 — `Desktop`, `Downloads`, `Documents`, `Pictures`, `Movies`, `Music`, `Library` 하위에 `.git`가 존재하는 환경 포함 | `$HOME` 직하 TCC 보호 폴더 7종에 대해 `.git` 내부 `stat` 탐색을 건너뛰어 macOS 폴더 접근 권한 팝업이 뜨지 않는다(`isGitRepo: false`). 일반 작업 폴더(`Projects` 등)와 하위 디렉터리 진입 시 `.git` 감지는 정상 유지된다. |
| **IMG-4** | 다중 줄 중간 `@멘션` + 첨부 사용자 버블 겹침 및 작업 카드 완료 전환 | 여러 줄 입력 중간에 `@봇` 멘션과 이미지를 함께 첨부해 전송하고, 스트리밍 진행 중 카운터·작업 카드가 완료(`agent.turn.completed`, `session.updated`) 시점에 전환되는지 실측·회귀 확인 | 다중 줄 텍스트·멘션 칩·첨부 썸네일 간 겹침·잘림이 `0건`이다. 응답 완료 이벤트 수신 시 작업 카드가 중간 초수(예: `16초 응답 생성 중...`)에 고착되지 않고 완료 상태와 최종 응답으로 즉시 전환된다. |

- [ ] **IMG-1 ~ IMG-3** 서버 첨부 수집·3종 프로바이더 전달·`@봇` 핸드오프·macOS TCC 차단 자동 테스트 통과
- [ ] **IMG-4** 다중 줄 중간 멘션·첨부 버블 레이아웃 및 작업 카드 완료 전환 회귀 확인 완료

---

## 8. B+ 범위 지정 봇 쓰기, 첫 설치 TCC 차단, 전체 첨부 포맷·웹 링크, 실시간/대기열/Diff 회귀 (`ADR-0024`)

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **T1** | 첫 설치 macOS TCC 팝업 0건(심볼릭 링크·하위 경로 포함) | `GET /api/fs/list`를 `$HOME`, `$HOME/Library`, `$HOME/Desktop`으로 향하는 심볼릭 링크가 포함된 프로젝트 폴더에서 호출 | `$HOME/{Desktop,Downloads,Documents,Pictures,Movies,Music,Library}` 및 그 하위·심볼릭 링크 해석 대상에 대해 `.git` 탐색을 건너뛰어 macOS 폴더 접근 권한 팝업이 `0건`이다(`isGitRepo: false`). |
| **T2** | 표준 첨부 포맷 전체 검증(이미지·비디오·오디오·오피스·압축·코드) | `.png/.jpg/.gif/.webp/.heic/.tiff/.bmp/.svg`, `.mp4/.mov/.webm`, `.mp3/.wav/.m4a/.ogg/.flac/.aac`, `.pdf/.docx/.xlsx/.pptx/.rtf/.zip`, `.ts`(`video/mp2t` 정규화 포함)·`.rs/.py/.toml/.yaml/.diff` 업로드 및 위조 `.mp4`/`.docx` 업로드 | 유효 매직 바이트·UTF-8 파일은 `8 MB` 단일 / `12 MB` 합계 / 최대 `4`개 한도 내에서 `0700`/`0600` 권한으로 저장되고, 비이미지(비디오·오디오·문서 등)는 `is_image = false`로 유지되어 Codex `-i`에 전달되지 않는다. Codex `NoTools`(비-`UnattendedReject`) 턴은 `extra_readable_dirs` 포함 `--add-dir`와 셸(`features.shell_tool=false`)을 모두 끄고 정규화된 비이미지 일반 첨부 파일만 허용하는 `afdesk_attachments`(`read_attachment_file`, `offset`/`limit` 이어 읽기 지원) MCP 도구로만 읽는다. PDF·DOCX·XLSX·PPTX는 본문을 반환한다. 일반 ZIP, 손상 문서, 압축 폭탄, 허용 목록 밖 경로는 각각 `ATTACHMENT_UNSUPPORTED_FORMAT`, `ATTACHMENT_PARSE_FAILED`, `ATTACHMENT_LIMIT_EXCEEDED`, `ATTACHMENT_BOUNDARY_DENIED`로 구분한다. 위조된 `.mp4`/`.docx`는 HTTP `415 unsupported_attachment_type`으로 거부된다. |
| **T3** | 3종 프로바이더 웹 링크(`https://...`) 읽기 전용 탐색 | URL이 포함된 프롬프트를 Claude(`NoTools`/`BotWorkspaceWrite`), Codex(`exec`/`exec resume`), AGY ACP로 실행 | Claude는 `WebFetch`(및 `BotWorkspaceWrite`에서 `WebSearch,WebFetch`, `Bash` 제외)를 허용하고, Codex는 최상위 `--search` 플래그를 `exec` 앞에 전달하며, AGY ACP `NoTools` URL 잠금 해제는 읽기 전용 `fetch`/`web` 도구만 허용(`search` 제외)한다. |
| **T4** | B+ 2단계 봇 쓰기 권한(`read_only` / `workspace_write`) 및 fail-closed 강제 | `PATCH /api/bots/:id`로 `writeMode` 전환, 잘못된 값(`full_bypass`) 전송, Routine/DeepDrill/Subagent/PlanMode/비타깃 그룹 룸에서 `workspace_write` 봇 실행 | 기본값은 `read_only`, 유효하지 않은 값은 `400 invalid_bot_write_mode`로 거부된다. Routine·DeepDrill·Subagent·PlanMode·비타깃 그룹 룸·읽기 전용 세션은 `workspace_write` 봇이라도 항상 `ReadOnly`로 하향된다. |
| **T5** | 형제 작업 공간 격리 및 동일 `cwd` 단일 쓰기 잠금 | 미바인딩 1:1 봇, 그룹 룸 봇, 프로젝트 없는 스크래치 세션 실행 및 동일 `cwd` 동시 쓰기 턴 실행 | 모든 격리 작업 공간이 `$DATA_DIR` 외부 형제 경로(`<data_dir_name>-workspaces/{bots,rooms,scratch}/...`, `0700`)에 생성되고 사용자 Git 저장소·`$DATA_DIR`·`$HOME`·`/`를 쓰기 `cwd`로 사용하지 않는다. `BotWorkspaceWrite` 첨부는 `$TMPDIR/afdesk-turn-att-*` (`0500`/`0400`)로 격리 복사된다. 동일 `cwd` 쓰기 턴은 취소·타임아웃 가능한 `WorkspaceWriteLease`로 직렬화된다. |
| **T6** | 신규 생성(untracked) 파일 Diff 및 역사적 파일 증거 노출 | Git 저장소에서 추적되지 않은 신규 파일 생성 후 `POST /api/sessions/:id/diff`(uncommitted) 및 `applied_diff_file`(`action: "add"`) 조회 | `git ls-files --others --exclude-standard` 기반 신규 파일이 `change: "add"`와 통합 패치로 반환되고, 일반 응답(`file_evidence: None`)에서는 오류 문구가 출력되지 않는다. |
| **T7** | 대기열 첨부 수집·수정 보존·`send-now` 실 스티어 디스패치 | `POST /api/sessions/:id/queue`, `PATCH /api/sessions/:id/queue/:mid`(첨부 생략 시 보존), `POST /api/sessions/:id/queue/:mid/send-now` 호출 | 대기열 추가·수정 시 base64가 디스크·아티팩트로 정제되고, PATCH가 기존 첨부를 유실하지 않으며, `send-now`가 가짜 `running` 플립 대신 실제 `steer` 턴을 디스패치한다. |
| **T8** | 실시간 WS 재기동 리싱크·종료 룸 진행 차단·1:1 봇 정지 | 서버 재기동 후 클라이언트가 높은 `fromSeq`로 `subscribe`, 종료된 `chainId`의 지연 `room.progress` 발행, `POST /api/bots/:botId/conversations/:convId/stop` 호출 | `cursor_seq > head_seq` 시 `resync` (`reason: "server_restarted"`)를 전송하고, 종료된 룸 체인의 잔여 `room.progress`를 드롭하며, 1:1 봇 정지 엔드포인트가 활성 턴을 취소한다. |
| **T9** | 턴 취소·비활성 타임아웃·프로바이더 전환 시 `resume_token` 격리 | Claude 자동 폴백 중 취소, AGY 무응답 타임아웃, 턴 실행 중 세션 프로바이더/계정 변경 후 이전 턴 완료 | 취소 시 프로세스 그룹과 자식 `wait()`가 정리되고, AGY는 실제 JSON-RPC 프레임 기준 비활성 타임아웃을 적용하며, 이전 프로바이더/계정 턴이 새 세션의 `resume_token`을 덮어쓰지 못한다. |
| **T9a** | 답변 완료와 계정 저장 중단 (#5027) | 신원 저장을 실패시킨 뒤 같은 턴을 다시 저장한다. 저장 직후 서버를 재시작하고 같은 계정과 다른 계정으로 각각 이어 본다. | 실패하면 턴 상태와 재개 정보가 모두 이전 값으로 남는다. 성공하면 재개 토큰·대화 위치·발급 계정·확인한 신원이 함께 남는다. 다른 계정에서는 해당 토큰을 쓰지 않는다. |
| **T10** | 저장소에 연결된 Claude 봇의 1:1 턴은 읽기 전용이고 안내가 보인다 | 저장소(`.git`)를 가진 프로젝트에 연결한 `workspace_write` Claude 봇에 1:1 메시지 전송(`ADR-0033` D5) | 가짜 CLI argv에 쓰기 도구·쓰기 샌드박스가 없고(Claude `Edit,Write` 없음, Codex `--sandbox read-only`), 봇 응답의 `effectiveWriteScope`가 `read_only`/`repo_tree`이며 Web·GPUI 권한 탭에 저장소 읽기 전용 안내가 보인다. |
| **T11** | 저장소에 연결된 AGY 봇의 1:1 턴은 이유와 함께 거절된다 | 같은 조건의 `workspace_write` AGY 봇에 1:1 메시지 전송 | 프로바이더 프로세스를 띄우기 전에 `providers.agy_read_only` 사유와 저장소 읽기 전용 문구로 거절되고(스폰 0건), Web·GPUI에 "사용할 수 없음"과 저장소 연결 안내가 보인다. |
| **T12** | 쓰기 가능 세션의 `@봇` 턴은 저장소 안에서 읽기 전용이다 | 저장소(`.git`)를 가진 폴더와 일반 폴더에서 각각 `workspace_write` 봇을 `@봇`으로 호출 | 저장소 폴더의 `@봇` 턴은 읽기 전용 argv로 실행되어 쓰기 도구·쓰기 샌드박스가 없고, 일반 폴더의 `@봇` 턴은 쓰기 argv를 유지한다. |
| **T13** | 그룹 룸 단일 타깃 턴은 룸 작업 폴더에 쓴다 | 그룹 룸에서 `replyTarget`으로 `workspace_write` 봇 한 명을 지정해 전송, 룸 작업 폴더가 저장소가 된 경우도 함께 확인 | 룸 작업 폴더가 격리 폴더인 동안은 쓰기 argv로 실행되고, 저장소 표식(`.git`)이 생기면 읽기 전용으로 강등된다. |
| **T14** | AGY는 격리 폴더 안의 `.git/…`·`.agent-flow/…` 쓰기를 거부한다 | 격리 `cwd`에서 AGY ACP `session/request_permission`으로 `.git/config`·`.agent-flow/x` 편집(상대·절대·심볼릭·대소문자 변형) 요청 | 모든 경로 형태가 거부(`reject`)되고 `.github/…`·`.gitignore` 같은 일반 파일 편집은 허용된다. |
| **T15** | 홈 디렉터리(또는 데이터 폴더의 상위)가 Git 저장소일 때 모든 봇 작업 공간이 읽기 전용이다 | `$HOME`에 `.git`을 두고 데이터 폴더를 그 아래에 둔 채 `workspace_write` Claude·Codex·AGY 봇에 1:1 메시지 전송 | Claude·Codex 봇은 읽기 전용 argv로 실행되어 `effectiveWriteScope`가 `read_only`/`repo_tree`이고, AGY 쓰기 봇은 스폰 전에 `providers.agy_read_only`로 거절된다. 작업 폴더가 없거나 디렉터리가 아니면 읽기 전용(`workspace_unverified`)으로 처리된다. |
| **T16** | Grok 짧은 글(`text_only_one_shot`) 격리 및 회복성(`#4943`) | Claude 비활성 상태에서 `utilityModel.provider = "grok"`으로 대화 제목 자동 생성, `session/request_permission` 거절, `grok` 실패 시 기본 제목 유지 확인 | `grok` `NoTools` 호출은 `--deny *`, `--disable-web-search`, `--no-subagents`, `GROK_WORKFLOWS=0`, `mcpServers: []`, `session/resume` 거절, 모든 권한 요청 거절로 동작하며, `UnattendedReject`는 답변 글이 있어도 거절 시 `tool_denied`로 실패해 기존 제목을 유지하고 대화를 막지 않는다. |

- [ ] **T1 ~ T16** B+ 봇 쓰기 격리·전체 첨부 포맷·웹 링크·Diff·대기열·실시간·취소·저장소 트리 쓰기 강등 회귀 테스트 통과

---

## 9. Phase 2A: `af` 코딩 코어 위임, 그룹 룸 `replyTarget`·작업 공간·소요 시간 회귀 (`ADR-0025`)

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **P2A-1** | `start_coding_new_branch` 카드 확정 → `af` 코어 위임 및 `run.done` 회신 | 실제 Git 저장소 프로젝트 + 잠금된 `af` 실행 파일 환경에서 `POST /api/bots/rooms/:id/cards/:cardId/commit` (`actionKind: "start_coding_new_branch"`) 실행 후 `af status --board --run <id>`가 `desired: "live"`(자기 신고 `card_state: "DONE"` 포함) → `desired: "done"`으로 전이 | 단일 `af_cli` 경로로 `af start`가 호출되고 `af_delegations`에 실제 `af_run_id`가 기록된다. `desired: "live"` 단계에서는 완료 처리하지 않으며, `desired: "done"`(`run.done`) 확인 시 `status = 'DONE_VERIFIED'`로 갱신되고 발신 그룹 룸에 `afRunId`·브랜치·워크트리가 포함된 한국어 완료 요약이 게시된다. |
| **P2A-2** | 1:1 봇·그룹 룸 직접 `af` 위임 및 우아한 프리필 폴백 | `POST /api/bots/:botId/delegate-af`, `POST /api/bots/rooms/:roomId/delegate-af`를 (a) 실제 Git 저장소 + `af` 가용 환경, (b) 비-Git 디렉터리, (c) `af` 바이너리 부재 환경에서 호출 | 가용 환경에서는 `delegated: true`와 `afRunId`를 반환하고 종료 시 원 발신 1:1 봇 대화/그룹 룸에 완료 요약을 게시한다. 비-Git·`af` 부재·거절 시에는 크래시 없이 HTTP 200 `{ delegated: false, reason, fallbackReasonCode, prefill }`을 반환한다. |
| **P2A-3** | 그룹 룸 `replyTarget` (`bot` 단일 타깃 B+ 쓰기 / `all` 순차 읽기 전용 / 잘못된 `botId` 400) | `POST /api/bots/rooms/:rid/messages`에 `{ mode: "bot", botId }`, `{ mode: "all" }`, 비멤버 `botId`를 각각 전송 | 비멤버/비활성 봇은 메시지 저장 전에 `400 invalid_reply_target`으로 거부된다. `mode: "bot"`은 `@멘션` 없이도 해당 1개 봇만 실행하며 `workspace_write` 봇에 B+ 룸 작업 폴더 쓰기를 부여한다. `mode: "all"`은 `coordinator` 룸에서도 로스터 순서대로 모든 활성 봇을 각 1회씩 순차 실행하며 항상 `ReadOnly`를 강제한다. |
| **P2A-4** | 그룹 룸 `durationMs`/`elapsedMs` 및 `workspacePath`/`workspaceLabel` | `GET /api/bots/rooms`, `GET /api/bots/rooms/:rid` 및 봇 응답 완료 후 메시지 목록 조회 | 룸 응답에 형제 격리 경로(`<data_dir_name>-workspaces/rooms/<room_id>`)의 `workspacePath`와 폴더 기준명 `workspaceLabel`이 포함되고, 봇 답장 메시지에 `durationMs`와 `elapsedMs`가 기록된다. |
| **P2A-5** | Round 3 마이너 수정: `BotWorkspaceWrite` 핸드오프 경로 제거 및 `conversationId` 트리밍 | `BotWorkspaceWrite` `@봇` 핸드오프 컨텍스트 생성 및 `GET /api/bots/:botId/messages?conversationId=%20id%20` 호출 | `BotWorkspaceWrite` 핸드오프 첨부 요약에는 파일명만 포함되고 원시 디스크 경로(`$DATA_DIR/...`)가 노출되지 않는다. `GET`의 `conversationId` 쿼리 파라미터 앞뒤 공백이 `POST`와 일관되게 제거된다. |

- [ ] **P2A-1 ~ P2A-5** `af` 위임·`run.done` 폴러·프리필 폴백·`replyTarget`·작업 공간·소요 시간·Round 3 경계 회귀 통과

---

## 10. 구독 기반 병렬 리뷰 슬롯·사전 점검·원장 스냅샷 (Q2)

| ID | 점검 항목 | 확인 경로 / 조건 | 합격 기준 |
|---|---|---|---|
| **Q2-1** | 구독 사용 가능 집계·오류 거부 (`T-D1`, `T-D2`) | `GET /api/af/review/status?projectId=<id>`, `PUT /api/af/review/config`, `POST /api/af/review/floor` | 미로그인·비활성·미설치 공급자 제외 후 `usableCount`와 `drift`(`fewer`/`none`/`more`)를 계산한다. `provider_unusable`(`409`), `invalid_effort`(`422`), `confirm: true` 누락(`400`)을 거부한다. |
| **Q2-2** | Web/GPUI 슬롯·병렬 제한·하한 확인 (`T-D3`, `T-D4`) | Web `af-workflow-dialog`/`af-start-dialog`, GPUI `AfWorkflowModal`/`AfStartTaskModal` | `usableCount < 2`이면 `af-review-parallel-2`를 숨기고 `af-review-degraded-notice`를 표시한다. `supportsEffort=false` 공급자는 강도 선택기를 숨기고, `af-review-floor-toggle`은 확인 후 `confirm: true`만 전송한다. |
| **Q2-3** | 실행 카드 원장 스냅샷 분리 (`T-D5`, `T-D6`) | `af-board/1` `runs[].review`, Web `AfRunReviewersView`, GPUI `render_run_reviewers`, `sh tools/gallery-gate.sh` | 실행 카드는 라이브 구독 캐시가 아닌 `run.review` 원장 스냅샷으로만 배지(`단일 리뷰` 포함)를 렌더링하며, 다크/라이트·창 크기별 `sh tools/gallery-gate.sh`와 `af-feature-map-check`를 모두 통과한다. |

- [ ] **Q2-1 ~ Q2-3** `af_review_q2_e2e`, Web 실서버 리뷰 슬롯 점검, `sh tools/gallery-gate.sh`, `af-feature-map-check` 통과

---

## 11. 병합 전 확인 목록 적용 대조 (#1494)

기준: [`REVIEW.md`](../../REVIEW.md) §9 네 칸. 네 PR 모두 §9 도입 전에 병합됐다. 아래 결과는 위반 판정이 아니라 기준을 시범 적용한 결과다.

- **표본**: 2026-12-16(UTC) `main`에 병합된 PR 중 영역이 서로 다른 4건(웹 UI, QA 서버·노드, 백업 복원 서버, Android)을 골랐다. 그날 병합된 PR 전체가 아니다. 예를 들어 `#1595`, `#1600`도 같은 날 병합됐다.
- **근거 출처**: `gh pr view <번호> --json body,files,headRefOid,mergeCommit,reviews` 출력, PR 본문, 병합 커밋의 시험 코드(`git show <병합 커밋>:<경로>`), GitHub compare API(`gh api repos/<owner>/<repo>/compare/<head>...<증거 커밋>`), 현재 `main`의 클라이언트 코드 검색.
- **용어**: `기록 누락`은 PR 본문에 적어야 할 내용이 없다는 뜻이다. `근거 누락`은 확인 근거가 없거나 §9 기준으로 무효라는 뜻이다. `일부`는 근거가 있으나 §9 필수 요소가 빠졌다는 뜻이다.
- **연관 경로 회귀 공통 기준**: 바꾼 파일의 시험 출력이 있어도 찾아본 호출자 목록과 이 문서 해당 행이 없으면 `일부`다. 네 PR 모두 둘 다 적지 않았다.

| PR | head → 병합 커밋 | 바꾼 영역 | 실제 화면 표시 | 동작 | 권한 | 연관 경로 회귀 |
|---|---|---|---|---|---|---|
| #1599 | `fbff1ed06` → `8c79afbf5` | `app/apps/web` 홈·사이드바 9개 파일 | **근거 누락(무효)**: 두 테마·다섯 너비 캡처와 실측표가 있으나 링크 커밋 `80c10025d`가 head에서 갈라짐(compare `diverged`, ahead 4·behind 4). `merge-base < evidence_sha <= head` 불충족 | 있음: `e2e/home-start-layout.spec.ts` 1건, 마우스·터치·가로 320px | 해당 없음 판단은 맞음(파일 목록에 인증·권한 경로 없음). **기록 누락**: 사유 | 일부: 웹 단위 39건, `tsc --noEmit`, `vite build`. **기록 누락**: 찾아본 호출자 목록·해당 행 |
| #1597 | `70e12158a` → `77e1f3407` | 계약 `§27.5`·모델·DB·서버·`af-qa-node` 11개 파일 | **근거 누락**: 클라이언트 파일 변경은 없음(파일 목록 확인). 그러나 늦은 보고의 최종 상태가 취소 요청 시 `unknown`에서 `cancelled`로 바뀌고, 웹 QA 카드는 두 상태를 다르게 표시함(`app/apps/web/src/components/qa/qa-platform-card.tsx:47`, `:56`). §9 해당 없음 조건 2 불충족. 화면 근거 없음 | 있음: 실서버 HTTP + 실제 `af-qa-node` E2E `qa_node_report_evidence_real_node_e2e` 10건 | 일부: 같은 `leaseId`·`nodeId` 허용 사례와 취소 요청 없는 대조 사례 있음. 다른 `leaseId`·`nodeId` 거부 사례는 본문과 시험 이름에서 찾지 못함 [미확인] | 일부: 모델 반례 0·변이 16/16, `qa_node_lease_and_room_dedup` 2건. **기록 누락**: 찾아본 호출자 목록·해당 행 |
| #1593 | `477b890e4` → `a680f2eb5` | 백업 복원 서버 3개 파일 | 해당 없음 조건 1 충족(클라이언트 파일 변경 없음, 파일 목록 확인). 조건 2 [미확인]: 복원 때 보관 처리된 계정이 웹 설정 계정 목록(`app/apps/web/src/components/settings/provider-accounts.tsx`)에서 바뀌어 보이는지 확인 안 함. **기록 누락**: 사유 | 있음: `bots_backup_onboarding_e2e` 4건 | 있음: E2E `c38_offline_restore_does_not_revive_revoked_accounts_keys_or_mcp_tokens`가 유지 계정(허용)과 보관 계정·폐기 MCP 토큰(거부)을 함께 확인 | 일부: 바꾼 파일의 단위·E2E 시험. **기록 누락**: 찾아본 호출자 목록·해당 행 |
| #1590 | `4732d287f` → `527334944` | Android `:domain`·`:data` 3개 파일 | **근거 누락**: UI 파일 변경은 없으나 오프라인 승인 목록 상태(`Loaded` → `Error`)가 바뀜. 실기기·에뮬레이터 화면 근거 없음 | **근거 누락**: 실서버 여정 없이 JVM 단위 시험(`ApprovalFeedOfflineCacheTest` 6건)만 있음(`REVIEW.md` §8 `BLOCKING` 조건) | 있음: `401` 비우기(거부)와 실패 뒤 복구(허용) 시험 | 일부: `:app:testDebugUnitTest` 392건. **기록 누락**: 찾아본 호출자 목록·해당 행 |

공통 기록 누락:

- 4건 모두 PR 양식의 `미실행 항목과 사유` 칸이 본문에 없다.
- 4건 모두 `af-arch-lint` 출력이 본문에 없다.

관찰: 4건 모두 GitHub 리뷰 기록(`reviews`)이 0건이고, 리뷰 결과는 PR 본문 문장에만 있다. §9 요구 사항은 아니다.

후속: #1590의 실서버 여정·화면 근거는 #1606, #1597의 다른 `leaseId`·`nodeId` 거부 사례는 #1607에서 추적한다. #1597의 QA 카드 화면 근거와 #1593의 계정 목록 화면 확인은 추적 이슈가 아직 없다.

## 12. Grok 그림 첨부·계획 모드 연관 경로 회귀 (#5003)

| ID | 점검 항목 | 호출자·공유 경로 | 합격 기준 |
|---|---|---|---|
| **G5003-1** | ACP 그림 첨부 공통 읽기 검증 | `chat_attachments::read_verified_image_attachment` → `agy_acp::build_acp_prompt_blocks` (`agy_acp.rs`, `grok_session.rs`, `bot_chat_runner.rs`, `room_runner.rs`) | `promptCapabilities.image == true`일 때만 `data_dir/chat-attachments` 또는 해당 턴의 `StagedReadOnlyAttachments::root_dir()` 안 일반 이미지(매직 바이트·8 MiB 이하)를 `image` 블록으로 보낸다. 허용 루트가 비어 있거나 중간 조상·파일 심볼릭 링크·경계 밖·크기 초과·형식 불일치이면 번호 있음=`AcpFailure`, 번호 없음=건너뛰기로 막는다. `agy`·`grok` `BotWorkspaceWrite` 봇·방 첨부 회귀 0건. |
| **G5003-2** | 계획 모드 읽기 전용 쓰기 거절 및 웹 검색 허용 | `providers::mod::ResolvedPermission` → `GrokAdapter::permission_plan` → `grok_session::GrokTurn::judge_permission`, 웹 `PlanToggle` | `planMode: true` 세션에서 `--deny Bash|Edit|MCPTool`, `--no-subagents`와 `judge_permission` 쓰기 거절이 함께 걸리고 `plan-mode-probe.txt`가 생기지 않으며, `--disable-web-search` 없이 웹 검색(`web`/`fetch`)만 허용된다(`#5015`). `target_file`은 파일 경로 키로만 다룬다. |
| **G5003-3** | 설명자·계약·갭 목록 정합 | `model_discovery::runner_provider_capabilities_json`, `capability_gaps.rs`, `tools/provider-capability-gaps.txt`, `@codeden/contracts` | `grok`의 `images`·`planMode`가 `true`이고 `tools/provider-capability-gaps.txt`에서 두 행이 제거되며 `provider-descriptor.test.ts`, `derived_sessions_e2e`, `every_closed_capability_of_every_registered_provider_names_an_issue`가 모두 통과한다. |

## 13. Grok·모든 agy 모델 시안 고르기 연관 경로 회귀 (#5005)

| ID | 점검 항목 | 호출자·공유 경로 | 합격 기준 |
|---|---|---|---|
| **G5005-1** | Grok·미등록 agy 모델 `horizontal` 시안 고르기 및 `boxing` 분리 | `ModelPolicy.{visual_decision,boxing_decision}` → `model_discovery.rs` → `routes_batch3/bots_platform.rs` → `bot_chat_runner/visual_decision.rs` → `agy_acp.rs` / `grok_session.rs` → 웹 `visual-decision.ts` | `grok`과 미등록 `agy` 모델이 `supportsHorizontal: true`로 동작하며 `agy` `gemini-4-neon`은 `supportsBoxing: true`·`supportsHorizontal: true`를 함께 유지한다. 웹 `runVisualDecision`은 `boxing` 지원 모델이라도 명시적으로 `visualDecision: "horizontal"`을 전송한다. |
| **G5005-2** | 그림 미지원·형식 오류 시 재호출 0회 및 이미지 경계 | `build_verified_acp_prompt_blocks`, `canonical_answer`, `visual-decision-panel.tsx` | `promptCapabilities.image != true`이면 `session/prompt` 호출 0회로 그림을 볼 수 있는 모델을 안내한다. 허용 루트 밖·심볼릭 링크 이미지는 거절한다. 응답 형식이 틀리면 CLI 재호출 0회로 `invalid_visual_decision` 실패 처리해 사용자가 직접 고르게 넘긴다. |
| **G5005-3** | Class B 스위치·샌드박스 유지·갭 목록 정합 | `is_acp_text_validation_disabled`, `ensure_provider_supports_permission`, `tools/provider-capability-gaps.txt`, `snapshot_providers.golden.json` | `AFDESK_B_OFF=1`·`AF_B_OFF=1`에서 ACP `ValidatedText` 경로가 닫힌다(`400 invalid_visual_decision`, CLI 스폰 0회). `agy`는 `AFDESK_AGY_PM_SANDBOX=1` 없이 읽기 전용 잠금을 우회하지 않는다. `tools/provider-capability-gaps.txt`에서 `agy`·`grok`의 `visual_decision` 두 행이 제거된다. |

## 14. Grok 추론 강도·공통 지침 동기화 및 agy·Grok 새 버전 확인 연관 경로 회귀 (#5014)

| ID | 점검 항목 | 호출자·공유 경로 | 합격 기준 |
|---|---|---|---|
| **G5014-1** | Grok ACP 모델별 추론 강도 수집 및 실행 옵션 일치 | `providers/grok.rs` (`discover_grok_acp_models`, `parse_grok_acp_models_response`) → `model_discovery.rs` → `session_runner.rs` → `agy_acp/grok_session.rs` | `grok` ACP `session/new`의 `models.availableModels[]._meta.reasoningEfforts`를 모델 호출 0회로 수집하며 `description: null`을 허용하고 미상 기본값은 `null`로 둔다. 선택 강도는 `session/set_config_option` (`reasoning_effort`)으로 전달되고 무효·미적용 값은 `invalid_effort` / `unsupported_effort`로 거절된다. ACP 실패 또는 `AFDESK_B_OFF=1`·`AF_B_OFF=1` 시 `grok models` 폴백(`efforts: []`, `defaultEffort: null`)으로 안전하게 떨어진다. |
| **G5014-2** | Grok 공통 지침 동기화(`cli_sync`) 보안 경계 | `GrokAdapter::DESCRIPTOR.cli_sync` → `agent_instructions::sync_managed_instructions_to_installed_clis` → `routes_batch2/network_mobile_config.rs` | `.grok/AGENTS.md`에 원자적 쓰기·`0600` 권한으로 동기화되고 `.grok` 디렉터리·`AGENTS.md` 심볼릭 링크는 거부(`error`)한다. `project_legacy_file: None`으로 `codex`의 `AGENTS.md` 프로젝트 항목과 중복되지 않으며 어댑터 밖 제공자 이름 분기 0건이다. |
| **G5014-3** | `agy`·Grok 새 버전 확인(오프라인·시간 초과 닫힘) | `OfficialVersionSource::{GithubReleases,CliCheckJson}` → `providers/{agy,grok}.rs` → `provider_update/{registry,lookup}.rs` → `agy_account.rs` | `agy`는 공식 `google-antigravity/antigravity-cli` GitHub Releases(`tag_prefixes: &["v", ""]`), `grok`은 `grok update --check --json`으로 모델 호출 0회로 최신 버전을 확인한다. 시간 초과·비정상 종료·손상 JSON·누락 필드는 `Unavailable`과 `new_version_available: None`으로 닫혀 `UpdateAvailable`로 오표시하지 않는다. `tools/provider-capability-gaps.txt`에서 `agy latest_version_check`, `grok cli_sync`, `grok latest_version_check` 3행이 제거된다. |

## 15. 읽기 전용 대화의 웹 검색 4제공자 통일 연관 경로 회귀 (#5015)

| ID | 점검 항목 | 호출자·공유 경로 | 합격 기준 |
|---|---|---|---|
| **G5015-1** | `read_only` 세션·봇·방·PM에서 웹 검색 허용 및 쓰기 거절 | `ResolvedPermission::allows_read_only_web_search` → `providers/{claude,codex,grok}.rs`, `agy_acp.rs`, `agy_acp/grok_session.rs` | Claude는 `--tools Read,Grep,Glob,WebSearch,WebFetch`, `--allowedTools`에 `WebSearch,WebFetch`를 포함하고 `Edit|Write|Bash`를 제외하며, `--permission-mode dontAsk`는 세션·PM·`AfWorker`, 그리고 MCP가 붙은 봇·룸(및 무인 거절 실행)에 적용된다. Codex는 `--search`와 `--sandbox read-only`를 유지한다. Grok은 `allows_read_only_web_search()`를 통해 `--disable-web-search`와 `WebSearch`/`WebFetch` 거부를 내리고 `--deny Bash|Edit`와 방 MCP가 없는 경우의 `--deny MCPTool`, `--no-subagents`, `--sandbox workspace`를 유지한다(단 Grok CLI 기본값은 `features.web_fetch = false`, 실측은 `web_search`만 수행하고 `web_fetch`는 `[미확인]`). AGY는 `plan` 모드와 `READ_ONLY_TOOL_KINDS`에서 `fetch`/`web`을 허용하고 쓰기·실행을 거절한다(`agy` 실CLI는 호스트 미로그인으로 `[미확인]`). |
| **G5015-2** | `no_tools` 및 `UnattendedReject` 웹 검색 차단 유지 | `ResolvedPermission::allows_read_only_web_search`, `providers/{claude,codex,grok}.rs`, `agy_acp/grok_session.rs` | `NoTools`·`UnattendedReject`에서는 웹 검색 포함 모든 도구가 계속 차단된다(기존 `T3`의 비-`UnattendedReject` HTTP URL 예외 계약만 유지). |

## 16. 대화 예약 연관 경로 회귀 (#5230)

| ID | 점검 항목 | 호출자·공유 경로 | 합격 기준 |
|---|---|---|---|
| **G5230-1** | 확인 전 실행 0회와 회차당 턴 1개 | `propose_schedule`·`POST .../schedule-drafts` → `confirm` → `session_schedules.rs` 5초 틱 → `append_host_turn_if_idle` | 제안만으로는 예약이 0개다. 같은 확인을 두 번 보내도 예약은 1개다. 재시작한 뒤 같은 회차가 다시 와도 턴은 늘지 않는다. 놓친 회차는 `missed`로 적고 실행하지 않는다. |
| **G5230-2** | 권한과 겹침 | `running_auto_turn_origin_autonomy` → `policy_shadow.rs`, `limit_resume.rs`, `restart_continue.rs`, `workspace_isolation.rs` | 확인한 뒤 대화 권한을 넓혀도 예약 턴은 확인 때 권한으로 돈다. 다른 턴이 돌면 정기 회차는 `skipped`, 지금 실행은 `rejected`다. `automations.enabled=false`면 `automations_paused`로 쉰다. 보호 경로 대화도 `read_only`로 확인했으면 돈다. 완료 검사의 `origin_autonomy`도 확인 때 권한이다. 같은 폴더의 두 회차는 하나만 돌고 하나는 `workspace_busy`다. |
| **G5230-3** | 보관·삭제·복원 | `sessions`·`projects`의 `archived_at` 트리거, `session_delete.rs`, `host_adopt.rs` | 보관하면 멈추고 보관을 풀어도 켜지지 않는다. 켜진 예약이 있는 대화 삭제는 `409`이고, 확인한 `schedulesRevision`이 맞을 때만 함께 지운다. 실행 기록과 `automations`는 남는다. 백업을 되돌리면 `host_restored`로 멈춘다. |
| **G5230-4** | 대화 사이 분리와 휴대폰 권한 | `session_schedule_routes.rs`, `mobile_project_scope.rs`, `encrypted_remote_ingress.rs` | 다른 대화의 예약 id는 `404`다. `mobile:readonly`는 읽기 `200`, 쓰기 `403`이고 비인증은 `401`이다. |
| **G5230-5** | 한도 예약 보존과 동시 실행 | `append_host_turn_if_idle`의 `LimitReservation::KeepPending`, `session_schedule_routes.rs` `run_now` | 대기 중인 `session_limit_resumes`·`session_limit_notifications`가 있으면 `limit_resume_waiting`으로 넘기고 행은 남는다. 같은 `지금 실행`을 동시에 두 번 보내면 실행 id가 같고 하나만 재생이다. 옛 `expectedRevision`은 `409`와 `current`다. |
| **G5230-6** | 시각을 추정하지 않음 | `schedule_text.rs` `stated_clocks` → `read_repeating_schedule`, `session_schedules.rs` `says_whole` | 시각이 둘 이상이거나, 읽지 못하거나, 간격 주기와 함께 있으면 `unsupported_cycle`이다. 날짜만 있으면 `missing_time`이다. 빈 원문, 잘린 숫자, 잘린 `시간`은 `schedule_source_unverified`다. 일상 대화에는 `propose_schedule`만 붙는다. |

실행: `python3 tools/dev-check.py --parallel --wait 240 server -p af-desk-server --test s8_bundle_1 session_schedules_e2e`

## 17. 같은 대화 내 컨텍스트 인계 및 누적 체인 연관 경로 회귀 (#5272)

| ID | 점검 항목 | 호출자·공유 경로 | 합격 기준 |
|---|---|---|---|
| **G5272-1** | 다중 전환 누적 체인·0턴 윈도우·동일 `session_id` 유지 | `POST /api/sessions/:id/context-handoff` → `context_handoff.rs` → `session_context_handoffs` → `GET /api/sessions/:id/snapshot?turns=N`, `GET /api/sessions`, `GET /api/sessions/resumable`, WS `session.updated` | `A → B → C → D` 전환 시 새 세션을 만들지 않고 같은 `session_id`를 유지하며, 누적 체인이 각각 `[A]→B`, `[A, B]→C`, `[A, B, C]→D`로 저장되고 재시작 후에도 `contextHandoff`와 루트 스레드 `code: "context_handoff"` `notice` 구분선이 복원된다. 0턴 구분선은 루트 턴이 없거나 가장 오래된 루트 턴이 포함된 `?turns=N` 페이지에만 중복 없이 내려 준다. |
| **G5272-2** | 스레드 분리·4,000자 `note` 주입·리시드 유지·연속 인계 정리·무변경 거절 | `session_runner.rs` 단일 헬퍼 → `sanitize_context_handoff_note` → `take_pending_context_handoff_note_if_matches` | `provider` 또는 `account_id` 변경 시 `resume_token`이 `NULL`로 초기화되고 `session_account_versions` 증분 및 `session_account_reseed`가 설정된다. `note`는 4,000자·개행 보존 상태로 `resume_token` 유무(모델 단독 전환 포함)·`fork` 여부·`session_not_found` 리시드 재시도·백업 재시도와 무관하게 1회 주입·소비되며, `note` 없는 연속 인계는 이전 대기 노트를 삭제한다. 동일 `(provider, model, accountId)` 전환은 `400 handoff_no_change`다. |
| **G5272-3** | 기존 포크 하위 호환·보관 세션·모바일 가드·감사·다중 계정 검증·별칭 비노출 | `derived_sessions.rs` `run_context_handoff`, `boot_hold.rs`, `ws_hub.rs`, `read_api/{sessions,projects,snapshot}.rs`, `item_search` | 기존 `POST /api/sessions/:id/handoff`는 새 세션 포크 동작을 유지한다. 보관된 일반·`orchestrator`·`pm` 세션은 `handoff_no_change`·정책 검사보다 먼저 `409 session_archived`로 거절된다. 비인증 `401`, `mobile:readonly` `403`, 모바일/암호화 원격 `allowConversationAccountSwitch == false` `403 mobile_account_switch_forbidden` 및 `true` 허용, 타 프로젝트 `404`, 활성 4상태 `409 turn_running`, 없는 계정 `404 provider_account_not_found`, 타 프로바이더 계정 `400 account_provider_mismatch`, `multiAccountLogin` `409 account_selection_required`·구독 계정 `verified` 강제(`api_key` 비차단), 비허용 모델 `409 model_not_allowed`, `note` 비밀 `400 secret_detected`, 감사 기록(`session_context_handoff`), 비소유자(`threads/:tid/items` 포함) 및 `item_search` 별칭 비노출이 모두 성립한다. |

실행: `python3 tools/dev-check.py --parallel --wait 240 server -p af-desk-server --test derived_sessions_e2e checkpoints_restore_handoff_and_review_real_server_journey`
