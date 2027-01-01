# 제안 — `agy`(Google Antigravity CLI) host adapter: 1단계 hook adapter + 3단계 ACP launcher (§8.1·§8.2·§8.3·§13·§16·§27·§33.8·§33.13·§37)

상태: **r0 (설계 초안, 코드·저장소 변경 0) + r1 주석(2026-12-01 소유자 처분·정정, 아래 "r1 기록").** 2026-12-01 작성. 대상: `chonamdoo/agentflow-core` main `e2fc2c8`(커밋된 내용만 읽음), `chonamdoo/agentflow-desk` `23d6a3c`.
목적: 소유자 요구 — "#174의 hook·skill·task 시험이 Claude·Codex뿐 아니라 agy에서도 돌게". 정본 §8.2 "새 host = 새 adapter + payload fixture + conformance + host별 상수 체크리스트 + 원장 처분표 — 코어 스키마 불변"의 절차를 agy에 적용한다.

**표기.** `[문서]` = antigravity.google/docs 공식 문서(2026-12-01 직접 수집, CLI 최신 v1.5.16) · `[변경기록 CLI vX]` = 공식 changelog의 CLI 절 · `[변경기록 App/IDE확장 vX]` = 다른 제품 절(CLI에 같다고 가정하지 않음) · `[약관]` = antigravity.google/terms · `[moru 관측]` = `taehwandev/moru-core@c86cf87`(얕은 클론, 읽기만, 실행 0)의 주석·코드가 적은 실제 agy 1.x 동작 · `[Desk 구현]` = Desk 저장소 코드 · `[추정]` = 위 어느 것도 직접 말하지 않는 추론 · `[측정 필요 M-n]` = §8의 Mac 실측 항목. `[추정]`은 capability `provides`에 넣지 않는다(§33.8 (1)).

---

## r1 기록 (P-a 반영 시 추가 — 조사 본문 r0은 연구 기록으로 보존하고, 아래만 덧붙인다)

**소유자 처분(2026-12-01)** — 설계 정본 §31에 4행으로 들어갔다.
- Q1: agy의 문서에 없는 도구 출력 부수 파일을 읽지 않는다 → §3.1 "승격 경로"는 **기각**. 1단계 agy worker(결속)는 unavailable(session 역할만, degraded). worker는 3단계 af 소유 ACP launcher(ACP 스트림의 tool call)에서만 available.
- Q2: placement 값 `system_message`를 §5 `render.emitted.placement` 열거에 추가(스키마·필드 불변).
- Q3: `_meta.antigravity.systemPrompt.append`에 의존하지 않는다 — 첫 `session/prompt` 본문이 3단계의 보장 채널.
- Q4: Codex `.agents/skills` 사본이 agy에 보이는 것은 경고만(차단은 세 번째 사전 차단 규칙이라 금지).

**대조 중 찾은 사실 오류·불일치(정정 위치는 아래 인라인 `[r1 정정]` 표지)**
1. §3.1 "1단계 agy에서 hook이 실제로 하는 일은 guard와 Stop 안내뿐" — stop-gate 대상은 live owner binding 세션뿐(설계 §32.x `feat/1b-hooks-3`)이라 결속할 수 없는 1단계 agy의 Stop은 출력 0이다. 1단계 Stop 미등록·`stop_notice`는 `degraded_delta`·C11 `none`.
2. §3.1 `events.registered`의 PostToolUse·Stop — 결속 없이는 효과가 없다 → 1단계 registered는 PreToolUse뿐이고 C05·C20은 spool 단계가 성립하지 않아 `degraded`.
3. §3.1 `delta` 목록에 `stop_notice`·`r2`가 빠졌다(`pre_block`만 빠진 10항이 맞다).
4. §7.6의 둘째 로드 신호 "PreToolUse hook spool"은 비결속 세션에 존재하지 않는다 → 측정 하네스의 probe hook payload.
5. §7.3 원장 처분표: #223 매핑 약함, #181·#326의 v2 대응표 처분은 `변경`, #295 "세 host 동일" guard는 agy의 결속 열에 성립하지 않음, #87·#88·#89·#42·#164·#44·#62·#197·#200·#228·#321·#344 누락 → `LEDGER.md`가 정본.
6. §3.2 "레코드 타입 불변" — 필드·스키마는 불변이지만 코드의 닫힌 `Placement` enum(`af-host::caps`·`af-core::record`)은 P-b1에서 값을 더해야 한다.
7. §5.2 `skill_export_visible_to: agy` 경고의 코드 번호는 아직 없다(P-b1이 W- 코드를 배정).

8. (설계 검토 1라운드) §4 launcher 규칙 중 "`worker.started`를 prompt 전에 append"는 exec 전 admission 계약과 맞지 않아 `session_id: null` + late-id로, "write_scope 안 도구만 `allow_once`"는 PreToolUse와 같은 두 규칙 판정으로, "run별 새 HOME 미사용"은 managed profile 규칙의 열거된 예외(Linux 전용·소유자 결정)로, 취소 확인은 "그룹이 빔"이 아니라 §7.1a supervisor ECHILD 절차로, "시스템 키체인"은 keychain/keyring 또는 HOME 아래 파일로 고쳤다 — 정본이 우선한다.

정본은 `docs/design/agent-flow-v2-design.md` v2.10.32이고, 이 문서와 다르면 정본이 우선한다.

---

## 0. 결정 요약

| # | 결정 | 근거 § |
|---|---|---|
| A1 | `af-host` 닫힌 enum에 **`Agy`**를 더한다(`{claude, codex, omp, pi, agy, generic}`). 코어 레코드 스키마·`next()`·완료 판정은 불변 — host 필드는 문자열 + 검증표 값 `"agy"` 추가뿐이다. | §2, §7.1 |
| A2 | **1단계 역할 판정**: `session` = available(등급 degraded), `worker`(bound host 세션) = **unavailable**(PostToolUse 페이로드에 도구 출력 없음 `[문서]` → `post_tool_output` 미제공 → 결속 불가), `reviewer` = **pool 밖**(격리 플래그 없음 `[문서]`). 3단계 spawned worker는 ACP launcher로 별도(A4). | §3 |
| A3 | **render 전달 등급**: 1단계 agy 세션 = **`offered`**(결속이 없으므로 hook 채널이 본문을 나를 대상 세션이 없다). 3단계 ACP worker = 첫 턴 **`guaranteed`**, 압축 뒤 재주입은 `PreInvocation` `injectSteps`(`hook`), `retention: unknown`(측정 전). 전송 상한 `max_bytes = null`(미측정) — hook은 측정 전까지 Claude 측정값 10,000 B로 보수 축약한다(Codex와 같은 처분). | §3.2 |
| A4 | **spawn 모드는 ACP(`agy acp`)를 제어기가 소유**한다. headless(`agy -p --output-format stream-json`)는 #174 측정 하네스·probe 전용. 한 attempt = `agy acp` 프로세스 1개 = 세션 1개, 권한 응답은 `allow_once`만, 취소는 `session/cancel` → pgid SIGTERM/SIGKILL → 종료 확인(INV-4). | §4 |
| A5 | **등록 위치** = 세션 checkout 루트의 `.agents/hooks.json`(이름 붙은 그룹 `agent-flow` 하나) + `<common>/info/exclude`의 `/.agents/hooks.json`. `~/.gemini/config/hooks.json`(전역)은 Codex `$CODEX_HOME/hooks.json`과 같은 이유(프로젝트 비한정, #42·#164)로 비사용. workspace hook은 workspace trust 뒤에만 로드된다 `[변경기록 CLI v1.1.1]` → trust 없으면 hook 0 = degraded(Codex 동형), af는 `trustedWorkspaces`를 쓰지 않는다. untracked 보장·trust 게이트는 `[측정 필요 M-2·M-3]`. | §5 |
| A6 | **약관 §6 적합**: 무변조 agy를 지원 인터페이스(ACP·headless·hooks·skills)로 **도구를 가진 완결 에이전트**로 돌린다(“calling it as a tool or subagent from another harness” 허용 문구). 도구를 끄고 출력 태그를 af가 해석해 자체 루프를 돌리는 경로는 만들지 않는다(설계 금지 조항으로 고정). 자격 증명 비접근, `allow_once`만, clientInfo 정직 표기, 사용자 1인 자기 구독만. | §6 |
| A7 | Desk ADR-0002 **C-2를 조건부 개정**: `agy`를 af 코딩 워커 프로바이더로 허용하되 발효는 P-c(실기 conformance) 통과 뒤. CONTRACTS §3.2·§3.4·§14에 `agy` 항목을 더한다. | §7.4·§7.5 |
| A8 | **#174 agy 측정 레인**: headless stream-json의 도구 단계(`tool_info`)와 PreToolUse hook spool을 독립 두 신호로 써서 스킬 로드를 판정한다. 하나라도 없으면 `unknown`. | §7.6 |

---

## 1. 사실표 (조사 결과)

### 1.1 hook 이벤트·입출력 `[문서: /docs/hooks]`

| 이벤트 | 발화 | stdin 고유 필드 | stdout(JSON, camelCase) | af 대응 `EventKind` |
|---|---|---|---|---|
| `SessionStart` | 새 대화 시작 1회, 첫 모델 호출 전(matcher 무시) | 공통만 | `injectSteps[]` | `SessionStart`(`startup`만 — resume·compact 발화 근거 없음 `[측정 필요 M-8]`) |
| `PreToolUse` | 도구 실행 전(matcher = 도구 이름 정규식) | `toolCall{id,name,args}`, `stepIdx` | `decision`(**필수**): `allow`·`auto_approve`·`deny`·`ask`·`force_ask`·`deny_unless_prior_grant`; `reason`; `overwrite`(인자 얕은 병합); `permissionOverrides[]` | `PreTool` |
| `PostToolUse` | 도구 완료 뒤 | `toolCall{id,name,args}`, `stepIdx`, `error`(실패 시 상세 오류, 성공 시 빈 값) — **도구 출력 필드 없음** | `{}` 고정 | `PostTool` / `error` 비어 있지 않으면 `PostToolFailure` |
| `PreInvocation` | 모든 모델 호출 직전 | `invocationNum`(0부터), `initialNumSteps` | `injectSteps[]`, `terminationBehavior: "terminate"\|""` | (신규 매핑 없음 — 전달 채널로만 사용, §3.2) |
| `PostInvocation` | 모델 호출 직후 | 위와 같음 | `injectSteps[]`, `terminationBehavior: force_continue\|terminate\|""` | 비사용 |
| `Stop` | 실행 루프 종료 | `executionNum`, `terminationReason`(`NO_TOOL_CALL`·`MAX_INVOCATIONS`·`MAX_TOKEN_BUDGET_EXCEEDED`·`ERROR`·`USER_CANCELED`·…), `error`, `fullyIdle`(필수), `continuationActive` | `decision: "continue"` + `reason`(system message로 주입); 그 밖의 값은 종료 허용 | `Stop` |

- **공통 입력** `[문서]`: `conversationId`(UUID), `workspacePaths[]`, `transcriptPath`(`~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`), `artifactDirectoryPath`, `modelName`, `lastUserInput`, `hookEventName`, `cwd`(에이전트 기본 작업 디렉터리, hook 프로세스 cwd 아님). `hookEventName`·`cwd`·`toolCall.id`는 `[변경기록 CLI v1.5.4]`, `lastUserInput`은 `[변경기록 CLI v1.4.7]`, `continuationActive`는 `[변경기록 CLI v1.5.6]`부터.
- **주입 형식** `[문서]`: `injectSteps[]` 원소는 `systemMessage{systemMessage, metadata?}`(대역 외 system 지시) · `userMessage`(문자열) · `errorMessage{userMessage}`(모델에 안 보냄; `-p`에서 비영 종료). **주입한 단계는 대화 기록에 남는다** — 매 `PreInvocation`마다 같은 글을 넣으면 컨텍스트가 쌓이므로 "내용이 바뀔 때만" 넣으라고 문서가 권고한다.
- **크기 상한**: hook 주입에 대한 문서상 상한 **없음**. 관련 상한은 rules 전용 20,000 토큰 예산 `[변경기록 CLI v1.2.7]`, on-demand MCP 도구 출력 10 KB `[변경기록 CLI v1.4.7]`뿐이다 → `max_bytes = null` `[측정 필요 M-6]`.
- **핸들러** `[문서]`: `type: "command"`만, `timeout` 기본 30초; 시간 초과·취소 시 hook의 **프로세스 그룹 전체를 종료** `[변경기록 CLI v1.5.14]`. 실패한 hook은 세션을 끝내지 않고 오류로 보고 `[변경기록 App v2.12]`·`[moru 관측: "Every failure allows"]`. 알 수 없는 출력 필드는 agy가 hook 결과를 거부 `[moru 관측: agy_required_docs_hook.py:8-11]` → af 출력은 문서 필드만 쓴다.
- **Stop 반복 상한**: 연속 continuation이 설정 횟수를 넘으면 더는 막지 못한다 `[변경기록 CLI v1.1.9]`. `executionNum`은 누적되지 않는다 `[moru 관측: agy_hook_state.py:146-150]` → 루프 방지는 `continuationActive`로만 한다.
- **보안 이력**: `PreToolUse`의 `auto_approve`나 와일드카드 허용이 조직 관리자 검토를 우회하던 결함이 고쳐졌다 `[변경기록 CLI v1.5.7]` → af는 `allow`·`deny` 두 값만 쓴다(`auto_approve`·`overwrite`·`permissionOverrides` 0 — 기존 guard `no_output_rewrites_tool_input`과 같은 원칙).

### 1.2 등록 위치·discovery

| 위치 | 범위 | 근거 |
|---|---|---|
| `<workspace>/.agents/hooks.json` | workspace 폴더와 그 위 각 폴더 **저장소 루트까지**(아래 하위 폴더는 안 봄) | `[문서: /docs/hooks, /docs/customization-discovery]` |
| `~/.gemini/config/hooks.json` | 기계 전역(모든 프로젝트, App·CLI 공유) | `[문서]`; moru가 여기에 이름 그룹 `moru`로 등록 `[moru 관측: support/agy_setup.py:107-139]` |
| 플러그인 `hooks.json` | 플러그인 활성 시 | `[문서]` |
| custom agent 머리말 `hooks:` | 그 agent가 선택된 세션만 | `[변경기록 App v2.17.0]`·`[변경기록 CLI v1.3.1]`(상대 경로 해석 수정). 공식 frontmatter 표에는 없음(문서 불일치) |

- `~/.gemini/antigravity-cli/settings.json`의 hooks는 로드하지 않는다 `[문서]`. `hooks.json` 최상위는 **hook 이름 → 이벤트 설정** 맵이라 af는 자기 이름 그룹 하나만 소유·병합할 수 있다 `[문서]`.
- workspace hook은 폴더를 trust한 뒤 로드된다(trust 뒤 재로드 결함 수정 `[변경기록 CLI v1.1.1]`) `[추정: trust 게이트 존재]`. trust 기록은 사용자 설정 `trustedWorkspaces` `[문서: reference]`.
- `.gitignore`·`info/exclude`를 discovery가 존중하는지: 문서 언급 없음 `[측정 필요 M-2]`. workspace 매니페스트(`.agents/skills.json` 등)는 저장소 밖 경로를 무시 `[변경기록 CLI v1.5.2]`.
- `/hooks`는 `-p`에서 모델 호출·쿼터 없이 표 형식으로 응답 `[변경기록 CLI v1.1.12]` → **무료 등록 probe**.

### 1.3 세션 id·재개·압축

- 세션 id: hook `conversationId` `[문서]`; headless `conversation_id`(`init`·`result`) `[문서]`; ACP `session/new` 결과 `sessionId` `[Desk 구현: agy_acp.rs:1016-1048]`. 셋의 동일성 `[측정 필요 M-11]`. **사전 지정(`--session-id` 동형) 없음** — `--conversation <id>`(v1.5.16부터 `-r/--resume` 별칭)는 재개만 `[문서]`.
- 재개: headless `--conversation`/`--continue` `[문서]`, ACP `session/resume`(이력 재생 없음)·`session/load` `[문서: ide/extensions/acp]`. 재개 시 hook 이벤트 없음(SessionStart는 "새 대화"만) `[측정 필요 M-8]`.
- 압축: 자동 압축 + `/compact` `[문서]`; 임계값 `AGY_CLI_AUTO_COMPACT_OVERRIDE` `[변경기록 CLI v1.5.15]`. **압축 hook 이벤트 없음** `[문서]`. transcript에 `CHECKPOINT` 단계로 남는다 `[moru 관측: agy_hook_adapter.py:95-120, agy_required_docs_hook.py:13-16]`. 압축 요약이 주입된 systemMessage를 보존하는지 `[측정 필요 M-7]`.

### 1.4 headless `[문서: /docs/cli/headless]`

- `agy -p <prompt>`; `--output-format text|json|stream-json`; `--input-format stream-json`(한 프로세스 다중 턴, 턴마다 `result`, stdin 닫으면 종료 0); `--json-schema`; `--model`(모르는 모델이면 폴백 없이 비영 종료); `--effort`; `--agent`; `--conversation`; `--print-timeout`; `--sandbox`; `--mode`; `--disable-slash-commands`; `--dangerously-skip-permissions`.
- 종료 코드: 성공 0, 실패 비영 + stderr. `status ∈ {SUCCESS, ERROR, CANCELED, INTERRUPTED, INVALID, WAITING, RUNNING}`; 조기 종료 시 `finished_reason ∈ {print_timeout, interrupted, error}` `[변경기록 CLI v1.4.11]`. stream-json 입력 오류는 1 또는 2.
- **권한**: 승인 필요 도구는 headless에서 **soft-deny — 실행은 계속되고 종료 0**, stderr에 알림 `[문서]`. `agy -p`의 기본 모드는 `auto`(가능한 곳) 또는 `default` `[문서 v1.5.7+]`. `auto`는 terminal sandbox 필요, 비즈니스·엔터프라이즈 계정 불가 `[문서]`.
- 인증: 캐시된 자격 증명 사용, 비대화 환경에서 미인증이면 `authentication required`로 즉시 종료 `[문서]`.

### 1.5 ACP `[문서: /docs/cli/acp, /docs/ide/extensions/acp]`

- `agy acp`는 JSON-RPC over stdio, ACP protocol v1, 자기 식별 `Antigravity ACP Server`. 플래그: `--add-dir`·`--agent`·`--sandbox`·`--dangerously-skip-permissions`·`--process-per-session`(세션마다 격리 worker 프로세스)·`--ide-mcp-port`·`--login`·`--log-file`·`--disable-telemetry`. **`--stdio`는 문서 표에 없다**(Desk는 `["acp","--stdio","--process-per-session"]`로 운용 `[Desk 구현: agy_acp.rs:23]` — 수용 여부 `[측정 필요 M-11]`).
- 세션 load/resume/list/close, 취소 시 "열린 도구 호출을 끝내고 대기 중 권한 요청을 버린다", 실행 중 prompt는 steering, 권한 요청은 클라이언트 Allow/Deny(규칙으로 이미 정해진 것은 묻지 않음) `[문서]`.
- 인증 실패 `-32000 Authentication required`; 없는 세션 `-32002` `[변경기록 CLI v1.5.15]`. context window `usage_update` 알림 `[변경기록 CLI v1.5.8]`.
- `session/prompt` 결과의 `usage{inputTokens, outputTokens, thoughtTokens, cachedReadTokens, cachedWriteTokens}` `[Desk 구현: agy_acp.rs:673-684]`.
- `_meta.antigravity.systemPrompt.append`(클라이언트 제공 system 지시, 모델 전환에도 유지)와 `_meta.agy.enabledTools/disabledTools` `[변경기록 IDE확장(ACP 서버) v1.4.0·v1.2.1]` — **`agy acp`(CLI)에도 같은지는 `[추정]` → `[측정 필요 M-11]`**.

### 1.6 usage·비용
- headless `usage{input_tokens, output_tokens, thinking_tokens, cache_read_tokens, total_tokens}`; stream-json 다중 턴에서 **세션 누적** `[문서]` → 호출별 값은 차분(Claude `--resume` 처분 §33.13과 동형). USD 없음(구독 쿼터·크레딧) → `usd: null`.
- `/usage`는 쿼터 표시(모델 그룹별 주간·5시간 한도) `[문서]` — 비용 원장 입력 아님.
- 1단계 host 세션 usage를 transcript에서 관측할 수 있는지 `[측정 필요 M-18]`.

### 1.7 sandbox·권한
- terminal sandbox: macOS `sandbox-exec`(Seatbelt), Linux namespaces; 기본 네트워크 차단; `.git` 읽기 전용 규칙 `[문서: /docs/sandbox]`·`[변경기록 CLI v1.1.10]`. → **에이전트가 `run_command`로 부른 `af continue`가 runtime root(`<common>/agent-flow/…`)에 쓰지 못할 위험** `[측정 필요 M-13]`.
- 권한 규칙은 사용자 `~/.gemini/antigravity-cli/settings.json`의 `permissions.allow/ask/deny` `[문서]`. `--settings <file>` 플래그는 변경기록에만 등장 `[변경기록 CLI v1.5.8·v1.5.14]`(문서 플래그 표엔 없음).
- 자동 업데이트 끄기: `AGY_CLI_DISABLE_AUTO_UPDATE=true` `[문서: cli/troubleshooting]`.

### 1.8 skills·rules
- skills: `.agents/skills/<name>/SKILL.md`, `~/.gemini/config/skills/`, CLI 전용 `~/.gemini/antigravity-cli/skills/`·`~/.gemini/skills/`, v1.5.16부터 `~/.agents/skills/` `[문서]·[변경기록 CLI v1.5.16]`. 매 턴 이름·설명 목록 노출, 관련 있으면 에이전트가 본문을 읽음(progressive disclosure) `[문서]`. **암묵 활성 끄기 스위치 없음**(Codex `allow_implicit_invocation: false` 대응물 없음) `[문서상 부재]`.
- rules: `AGENTS.md`·`GEMINI.md`·`.agents/rules/*.md`(frontmatter `trigger` 필수) — 저장소 루트까지, 항상 누적 `[문서]`.

### 1.9 공식 문서에 없는 것
- `AGY_HOME`: 공개 문서 0건. Desk가 계정별 프로필 분리에 사용 `[Desk 구현: agy_account.rs:66-122; ADR-0009]`. `--gemini-dir`·`AGY_ACP_FORCE_FILE_STORAGE`: 문서 0건(T3 Code 사용, 이슈 #179 조사 요약; Desk는 `AGY_ACP_FORCE_FILE_STORAGE`를 자식 env에서 제거 `[Desk 구현: agy_acp.rs:25-30]`). af는 이 셋을 **설정하지 않고**, 사용자의 env에 있으면 그대로 통과만 시킨다.
- hook 프로세스·`run_command` 자식에 agy가 세션 표지 env를 주는지(Claude `CLAUDECODE`, Codex `CODEX_THREAD_ID` 대응) `[측정 필요 M-14]`.

### 1.10 2차 증거 요약
- **moru-core**(읽기만): agy hook을 `~/.gemini/config/hooks.json`에 이름 그룹으로 등록(`PreInvocation` 20s, `PreToolUse` `run_command|read_file|write_file|edit_file` 25s, `Stop` 600s), `PreInvocation`에서 `injectSteps[].systemMessage`로 필수 문서를 전달하고 transcript `CHECKPOINT`를 압축 표지로 써 재전달, `PreToolUse` deny·ask는 기본 "advisory"(엄격 모드에서만 deny), 인자 키 `CommandLine`·`Path`(구형 `AbsolutePath`·`TargetFile`), 도구 출력은 transcript가 아닌 **별도 파일**에 있음.
- **T3 Code·Orca·acpx**(이슈 #179 조사 요약, 이번에 재클론하지 않음): 셋 다 ACP로 도구 켠 에이전트를 돌린다. Orca의 clientInfo `zed` 위장·OAuth 사본은 **따르지 않는다**.

---

## 2. adapter 10 동사 판정

| 동사 | 판정 | agy 구현 | 근거 |
|---|---|---|---|
| `register` | 가능(조건부) | `.agents/hooks.json` 그룹 `agent-flow` 생성·병합 + `info/exclude`; tracked면 미등록(degraded) | §5 |
| `map_event` | 가능 | `hookEventName` → `SessionStart`·`PreTool`·`PostTool`/`PostToolFailure`(`error` 유무)·`Stop`. `PreInvocation`·`PostInvocation`은 매핑하지 않는다(사실 없음, 채널 전용) | §1.1 |
| `normalize` | 가능(어휘 확장 필요) | 중첩 키 `toolCall.name`·`toolCall.args`; 명령 `CommandLine`; 경로 `Path`(+`AbsolutePath`·`TargetFile` 구형); 세션 `conversationId`·`transcriptPath`·`cwd`; exit code = `error`가 정확히 `exit status N` 형태일 때만 N(`exit_source: failure_error`), 그 밖은 `null`(#196) | §1.1, `[moru 관측]`, 형태는 `[측정 필요 M-5]` |
| `session_id` | 가능 | payload `conversationId`; spawn은 `session/new`의 `sessionId`(첫 prompt **전**에 알 수 있음) | §1.3 |
| `decision_out` | 가능 | PreToolUse: `{"decision":"deny","reason":…}` / 무동작 `{"decision":"allow"}`(필수 필드); PostToolUse: `{}`; Stop: `{"decision":"continue","reason":…}`는 `continuationActive == false`일 때만; 판정기 오류 = allow(#203) | §1.1 |
| `inject_render` | 부분 | 1단계: 대상 결속 세션이 없어 출력 0 → `offered`(continue stdout). 3단계: 첫 `session/prompt` = `guaranteed`, 압축 뒤 `PreInvocation` 재주입 = `hook` | §3.2 |
| `spawn/resume/cancel` | 가능(3단계) | ACP `initialize`→`session/new`(또는 `session/resume`→`session/load`)→`session/prompt`; 취소 `session/cancel`→pgid 종료 | §4 |
| `reviewer_argv` | **미지원** | hook·rules·skills·MCP·`AGENTS.md`를 끄는 격리 플래그가 없다(`--bare`·`--safe-mode`·`--ignore-user-config` 대응 부재 `[문서]`). `HOME` 교체는 키체인 로그인을 깨고, 자격 증명 복사는 약관·AGENTS.md 금지 → pool 밖(OMP와 같은 처분) | §3.1 |
| `collect_usage` | 가능(spawn) / 미정(1단계) | spawn: ACP `usage`·headless `result.usage`(누적 → 차분), `usd: null`; 1단계: transcript `[측정 필요 M-18]` 전까지 `kind=host, usd=null` 결측 | §1.6 |
| `probe` | 가능 | `agy --version`, 경로 해석·sha256, `agy -p "/hooks"`(쿼터 0) 등록 발견, `agy acp --help` | §1.2 |

---

## 3. capability 선언

### 3.1 `provides`와 역할 (af-host `caps.rs` 형식)

```text
Host::Agy => Decl {
  provides: [hook_events, post_tool_failure_event, local_registration_file, session_id, headless],
  //  post_tool_output   : 미제공 [문서 — PostToolUse에 도구 출력 없음]  → worker(1단계) unavailable
  //  inject_render_hook : 미제공 [1단계 결속 불가]                       → 3단계 launcher에서만
  //  transcript_usage   : 미제공 [측정 필요 M-18]
  //  reviewer_isolation : 미제공 [문서]                                    → reviewer pool 밖
  //  subagent_start_event, portable_registration : 미제공
  registration: [{ file: ".agents/hooks.json", form: machine_local, scope: cwd,
                   local_only: false, exclude_needed: true, skill_links: [] }],
  events: { registered: [PreTool, PostTool, PostToolFailure, Stop],   // [r1 정정: registered = [PreTool]]
            declared:   [PreTool, PostTool, PostToolFailure, Stop, SessionStart] },
  block_signal: "json_decision_deny",
  session_id: "payload",
  post_tool_result: "host_reported",          // 단일 이벤트 + error 문자열
  usage: None,
  inject: { placement: SystemMessage, max_bytes: None, reinject_on: [] },
  delta: ["binding","spool","tripwire","takeover_exclusivity","guidance",
          "render_reinject","usage_budget","skill_export"],   // [r1 정정: + stop_notice, r2]
}
```

| 역할 | required | agy | 결과 |
|---|---|---|---|
| session | 없음 | — | **available** (degraded: 위 `delta`) |
| worker(1단계 bound 세션) | hook_events, local_registration_file, post_tool_output, session_id | post_tool_output 없음 | **unavailable** — `status`·`doctor` "agy 세션은 결속되지 않는다" |
| reviewer | headless, reviewer_isolation | isolation 없음 | **pool 밖** |
| worker(3단계 spawned) | (launcher 상수, af-host 역할표 밖) | ACP launcher | P-b2 구현, Linux managed 전용 |

- `spool`·`tripwire`는 결속을 상속하므로(§33.8) 결속이 없으면 기록 0이다. 1단계 agy에서 hook이 실제로 하는 일은 **guard(보호 경로 리터럴·파괴 명령 도달 차단)와 Stop 안내**뿐이다. 이것은 과장 없는 선언이다(§33.8 (3)). **[r1 정정: Stop 안내는 stop-gate가 결속 세션만 대상으로 하므로 1단계 agy에서 출력 0이다 — 1단계 hook이 하는 일은 guard뿐.]**
- **[r1 정정: 기각 — 소유자 결정 Q1. 아래 승격 경로는 채택하지 않는다]** **승격 경로(열린 질문 Q1)**: PostToolUse 뒤 hook이 agy가 도구 출력을 둔 별도 파일(transcript가 가리키는)을 **읽기만** 해서 알려진 머리 줄(`status_json`·`next_command`·`continue_receipt`·`binding_takeover`)을 얻을 수 있으면(`[측정 필요 M-5]`: PostToolUse 시점에 파일이 이미 쓰였는가, 경로가 안정적인가) `post_tool_output: transcript_side_file`로 provides에 넣고 worker 역할을 연다. host transcript 관측(읽기만·복사 없음)은 이미 허용된 범주다(AGENTS.md 측정 절).

### 3.2 render 전달 등급·상한·재주입·관측

| 항목 | 1단계 agy 세션 | 3단계 ACP worker |
|---|---|---|
| 채널 | (C) `continue` stdout 머리 2 KiB + render 전문 파일 경로·digest | (A) 첫 `session/prompt` 본문 = 안정 prefix + 가변 suffix. `_meta.antigravity.systemPrompt.append`가 `agy acp`에서 동작하면 prefix는 거기(system 층) `[측정 필요 M-11]` |
| 등급 | **`offered`** | **`guaranteed`**(첫 턴) |
| placement | `stdout_path` | `user_message`(또는 측정 뒤 `system_append`) |
| 전송 상한 | 해당 없음(2 KiB 요약 상수) | prompt는 제어기 소유 → render 예산(§33.13 (1))만 적용. hook 재주입은 `max_bytes = null`, 측정 전 10,000 B 축약 |
| 압축 뒤 재주입 | 없음 → `retention: unknown` | `PreInvocation`이 `transcriptPath`에서 마지막 `CHECKPOINT` 뒤 아직 재주입하지 않았음을 보면 `injectSteps[].systemMessage`로 `af render --task <id>` 원본(축약 규칙 적용) 1회. 결속은 hook이 아니라 launcher의 `worker.started.session_id == conversationId`로 확인(INV-7 — 귀속은 `(ws, attempt)`, payload 라벨은 확인용) `[측정 필요 M-7·M-11]` |
| `reinject_on` | `[]` | 측정 전 `[]`, M-7 통과 뒤 `["compact"]` |
| `render.submitted` | launcher·hook 아님 → `continue`가 낸 바이트만(`scope: pointer`급) | launcher가 자기 prompt 바이트를 spool에 기록(`scope: full`), 재주입 hook도 자기 출력 바이트 기록 — 둘 다 관측 가능 |
| `retention` | `unknown` | 재주입 뒤에도 측정 전 `unknown`(등급·`next()` 입력 아님, §33.1) |

- **PreInvocation 사용 범위 제한**: `PreInvocation`은 모든 모델 호출 직전에 발화하므로, 매 호출 상태 주입은 Claude `prompt-context` 기각(§8.3 R11 (5), #327 경계)과 같은 이유로 금지한다. 출력은 "결속된 attempt에 아직 넘기지 않은 render가 있을 때 1회"만이며 그 밖은 `{}`(출력 0). 문서가 권고하는 "내용이 바뀔 때만 주입"과 일치한다.
- **Placement 값 `system_message` 신설**: agy `systemMessage` 단계는 Claude `user_message`·Codex `developer_message`와 다른 층이다. 레코드 필드는 문자열 + 검증표이므로 검증표 값 하나를 더한다(레코드 타입 불변, §7.3 원장 처분).
- **Stop**: `fullyIdle == false`(배경 작업 진행 중)에는 Stop 안내를 내지 않는다. `decision: continue`는 `continuationActive == false`일 때 1회만. Stop은 완료 증거가 아니다(불변).

---

## 4. spawn 모드 — ACP를 제어기가 소유

| 기준 | ACP `agy acp` | headless `agy -p --output-format stream-json` |
|---|---|---|
| 세션 id를 첫 prompt 전에 앎 | **예**(`session/new`) → `worker.started{session_id}`를 prompt 전에 기록 | 아니오(`init` 이벤트 후행; Codex `thread.started`와 같은 공백) |
| 권한 | 요청이 제어기로 온다 → write_scope 안의 도구만 `allow_once`, 나머지 `reject_once`, 질문(`ask_question`)은 `cancelled` | soft-deny(종료 0) — 필요한 명령이 조용히 막힌다; 넓히려면 사용자 설정 편집이나 `--dangerously-skip-permissions`(금지)가 필요 |
| 취소 | `session/cancel`(문서화된 의미) → 프로세스 종료 | SIGINT → `INTERRUPTED` |
| 증거 | `tool_call` 갱신(명령·exit code·출력 `[변경기록 IDE확장 v1.0.0]`, CLI 동일 여부 측정) → `evidence.command{source: host_stream, exit_source: stream}`(§9 기존 열거값) | `step_update.tool_info`(`name`·`parameters`·`output`·`error`) `[문서]` → 같은 매핑 |
| usage | `session/prompt` 결과 + `usage_update` | `result.usage`(누적) |
| 구현 재사용 | Desk `agy_acp.rs`는 다른 저장소 — core는 자체 최소 ACP 클라이언트를 `af` 바이너리 안에 둔다(§13 (i) kit 소유, 외부 크레이트 정책 준수) | 단순 |

**결정**: 제어기가 소유하는 spawn은 ACP. headless는 (a) #174 측정 하네스, (b) `probe`·`/hooks` 무료 점검, (c) ACP를 쓸 수 없을 때의 진단에만 쓴다.

**launcher 규칙(INV-4·§13 (iv))**
1. argv: `<pinned agy 절대 경로> acp [--sandbox]`. `--process-per-session`은 쓰지 않는다(프로세스 1개 = 세션 1개라 불필요, 자식 프로세스 계층을 늘리지 않는다 — M-12 결과에 따라 재검토).
2. env: 최소 allowlist(HOME·USER·PATH(`tools.lock` `path_env`)·LANG·TMPDIR, 사용자가 이미 둔 `AGY_HOME`·`GEMINI_API_KEY`·`GOOGLE_CLOUD_*`·`AGY_ADC_AUTH`는 **값을 읽지 않고** 통과) + `AGY_CLI_DISABLE_AUTO_UPDATE=true`. 부모 세션 표지 env(`CLAUDECODE`·`CODEX_THREAD_ID`·`AF_HOST_SESSION`)는 제거(§33.13 자식 세션 격리). **run별 새 HOME은 쓰지 않는다** — agy 로그인은 시스템 키체인 `[README]`이라 HOME 교체 = 로그인 상실이고, 자격 증명 복사는 금지다. 이 차이를 adapter 상수 `home_isolation: unsupported`로 선언하고 C-행으로 고정한다.
3. 금지 플래그(launcher·kit CI guard, §8.2 "sandbox 우회 옵션" 행): `--dangerously-skip-permissions`, `--remote-agent`, `--remote-control`. `_meta.agy.disabledTools`는 subagent·swarm·schedule 계열(`invoke_subagent`·`define_subagent`·`manage_subagents`·`schedule`)만 끈다(측정 뒤; 아래 위험 R4) — 핵심 도구(`run_command`·`read_file`·`write_file`·`edit_file`)는 절대 끄지 않는다(§6 (b)).
4. `initialize.clientInfo = {name: "agentflow", title: "AgentFlow", version: <kit_version>}` — 정직 표기, 다른 클라이언트 이름 금지.
5. 취소(INV-4): `session/cancel` → 결과 `stopReason: cancelled`를 유한 대기(kit 상수) → 프로세스 그룹 SIGTERM → 유예 → SIGKILL → `waitpid` + 그룹 비어 있음 확인 후 token 폐기·`worker.exited`. 그룹 밖으로 빠져나간 후손(agy sandbox·배경 작업·`IsDaemon` 명령)이 있으면 `[측정 필요 M-12]` 결과로 처분: 빠져나가면 3단계 agy worker는 INV-4를 만족하지 못하므로 `available: false`.
6. resume = 같은 attempt(`session/resume`→`session/load`), 재실행 = attempt+1(§8.2 resume 행 그대로).

---

## 5. 등록 위치와 conformance fixture

### 5.1 후보 비교

| 안 | 위치 | 기계 로컬 | untracked | 프로젝트 한정 | 판정 |
|---|---|---|---|---|---|
| **R1** | `<checkout>/.agents/hooks.json` + `info/exclude` | 예 | exclude로 보장(단, 이미 tracked면 불가) | 예(저장소 루트까지) | **채택** — Codex `.codex/hooks.json` 처분과 동형 |
| R2 | `~/.gemini/config/hooks.json` | 예 | 예 | **아니오**(모든 agy 세션에서 발화) | 기각(#42·#164와 같은 이유; moru는 이 길을 택했다) |
| R3 | custom agent(`.agents/agents/agent-flow.md` 또는 `~/.gemini/config/agents/`)의 `hooks:` + `--agent agent-flow` | 예 | 예 | 선택된 세션만 | **보류** — frontmatter 표에 `hooks`가 없고(문서 불일치), 머리말 본문이 system prompt를 바꾼다. 3단계 launcher 전용 대안으로 M-15에서 측정 |

### 5.2 R1 규칙
- af는 `hooks.json`의 **그룹 `agent-flow` 하나만** 쓰고 다른 그룹은 바이트 보존(이름 그룹 병합은 moru와 같은 방식). 명령은 kit 설치본 절대 경로(`<common>/agent-flow/kit/bin/af hook --host agy <event>`) — untracked 파일이므로 절대 경로 허용(§8.2 "절대 경로를 tracked 파일에 merge하지 않는다").
- `.agents/hooks.json`이 이미 tracked이거나 `.agents`가 symlink면 repository-supplied → 그 host 미등록 + 안내(Claude tracked `settings.local.json` 처분과 같다). exclude 블록에 `/.agents/hooks.json` 한 줄(§`exclude.rs` host 패턴).
- matcher: `PreToolUse`·`PostToolUse`는 `run_command|write_file|edit_file|read_file`(정확한 현재 이름 — 구형 이름은 matcher가 재작성하지 않는다 `[문서]`), timeout 20초.
- **trust**: trust되지 않은 checkout은 hook 0 → `status` `host_compat`에 `registered: true, observed: false`, `doctor`에 "agy에서 이 폴더를 trust해야 hook이 돈다(af는 trust를 대신 기록하지 않는다)". int ws(새 worktree 경로)마다 trust가 필요한지 `[측정 필요 M-3]`.
- skill 사본(`skill_links`): agy에는 암묵 활성 끄기 스위치가 없으므로 **배포하지 않는다**(`degraded_delta.skill_export`; render 주입은 host 무관). 같은 checkout에 Codex가 `.agents/skills/<name>/`을 두면 agy도 그것을 본다 → `status`에 `skill_export_visible_to: agy` 경고(차단 0) `[측정 필요 M-15]`.
- scope: `cwd`(세션 checkout 루트; agy는 하위 cwd에서 저장소 루트까지 올라가며 찾는다 `[문서]`). int ws carry는 Codex와 같은 `host_registrations{agy→{file, digest, carry}}`.

### 5.3 필요한 fixture·conformance 행
- **payload fixture**(L-D): `SessionStart`·`PreToolUse`(run_command/write_file/edit_file/read_file)·`PostToolUse`(성공·`error` 있음)·`PreInvocation`·`Stop`(`continuationActive` 참/거짓, `fullyIdle` 거짓) — P-b는 문서 예시를 `source: doc_example`로 표시해 넣고, P-c에서 실제 캡처(`--capture`)로 바꾼다. 비밀·절대 사용자 경로는 치환.
- **stdout 기대값**: 각 verdict별 agy JSON(문서 필드만), 판정기 오류 = `{"decision":"allow"}`.
- **conformance.json `agy`**: `measured: false`, `last_verified_version: null`, 모든 `lh: unmeasured`. C01–C21 열 기대값: C01(등록)·C03·C04(guard)·C05(exit code: `error` 파싱 **[r1 정정: `degraded` — spool 단계 불성립]**)·C07·C08·C14·C15(금지 플래그)·C16(버전 drift)·C17·C20 = 대상 **[r1 정정: C20 = `degraded`]**; C10(SessionStart render) = `none`(결속 없음); C11(Stop) = 대상 **[r1 정정: `none`·`not_applicable` — 1단계 Stop 미등록]**; C12(session id·binding) = degraded(session 있음, binding 없음); C13 = degraded(`usd: null`); C09 = none(pool 밖); C19·C21 = not_applicable.
- **신설 check 제안**: C22 agy workspace trust 게이트(trust 전 hook 0 → `observed: false` 표시), C23 agy sandbox 안 `af continue`의 runtime root 쓰기(실패 시 `af`가 정직한 오류·복구 안내를 내는가), C24 ACP 취소 후 후손 0(INV-4).

---

## 6. 약관 §6 적합성 `[약관 §6 원문: "running the unmodified Antigravity harness through its supported interfaces—such as wrapping it with a third-party UI (e.g., via agent client protocol), calling it as a tool or subagent from another harness, using the Antigravity CLI in headless mode, or configuring it through supported customization and extension mechanisms (such as custom agents, MCP servers, skills, rules, hooks, plugins, or supported prompt extensions)—is permitted"]`

| 금지·조건 | 이 설계 | 고정 장치 |
|---|---|---|
| (a) agy 자격 증명을 공식 런타임 밖에서 사용 | af는 키체인·`~/.gemini/**` 자격 증명 파일을 읽지도 옮기지도 않는다. env 인증 변수는 값을 읽지 않고 통과만. HOME 교체 없음 | guard: launcher env 빌더가 파일을 열지 않음(정적 검사), `secret_shaped` argv 검사 |
| (b) 런타임 변조·우회 | 무변조 바이너리를 경로 pin + sha256 + 버전 기록(§13 (iv)), auto-update off로 pin 유지 | C16 drift 경고 |
| (b) 외부 에이전트 루프의 raw model proxy | agy가 **자기 도구로 과제를 끝까지 수행**한다. af는 agy 출력 텍스트를 파싱해 다음 행동을 정하지 않는다 — 완료는 커밋된 sha의 제어기 verify(`run.done`)뿐. render는 지시·컨텍스트이지 도구 프로토콜이 아니다. 핵심 도구 비활성화·`--json-schema` 기반 계획 루프 금지 | 설계 금지 조항(§7.1) + launcher guard: `disabledTools`에 핵심 도구 0, `--json-schema` 미사용 |
| (c) 이용권 공유·풀링·재판매 | 한 사용자의 자기 구독, 계정 자동 전환·풀 없음, 다른 사람의 요청에 사용자 구독으로 답하지 않음 | Desk C-2 개정 조건(§7.4) |
| 권한 응답 | `allow_once`만(사용자 agy 설정에 영구 승인 잔존 0, #179 P4) | ACP 클라이언트 단위 guard |
| clientInfo | `agentflow` 정직 표기(Orca의 `zed` 위장 금지) | 상수 + guard |
| 데이터 | agy Interactions는 Google이 수집한다 `[약관]` — render(spec·criteria 포함)가 Google로 간다는 사실을 `start` 배너·Desk 설정 화면에 표시 | 표시 전용 |

이 설계는 #179가 위험으로 지목한 P1–P3(도구 거부 + 태그 해석 루프)를 **af 경로에 하나도 만들지 않는다**. #179의 Desk 비-af 경로 처분은 그 이슈의 몫이며, C-2 개정 발효 조건에 "agy가 af 워커일 때 Desk의 P1–P3 경로가 그 세션에 붙지 않는다"를 넣는다.

---

## 7. 필요한 변경

### 7.1 core 설계 문서(`docs/design/agent-flow-v2-design.md`) — P-a에서 먼저 고친다
1. **§8.2**: 닫힌 enum에 `agy` 추가, capability 표에 `agy` 열(등록 R1·scope cwd·이벤트 4종·차단 신호 `{"decision":"deny"}`·PostToolUse `error`·session id `conversationId`·headless `-p`·resume `--conversation`·usage `result.usage` 누적/`usd: null`·reviewer 격리 없음(pool 밖)·우회 플래그 `--dangerously-skip-permissions`·render 층 `system_message`·skill 사본 없음·1단계 역할 session). 역할 판정 문장 뒤에 "agy: PostToolUse에 도구 출력이 없어 worker(1단계) unavailable" 한 줄.
2. **§8.1**: 3단계 spawn 동사에 ACP host의 `worker.started.session_id`가 prompt 전 값임을 명시, 취소 절차(§4 5) 추가.
3. **§8.3**: 전달 채널 (A)(B)(C)에 agy 행 — 1단계 `offered`, 3단계 첫 턴 `guaranteed`, `PreInvocation` 재주입의 사용 범위 제한 문장.
4. **§13**: provider CLI 등급 표에 `agy`(경로 pin + `agy --version` + sha256, `AGY_CLI_DISABLE_AUTO_UPDATE=true` 강제, 미문서 env는 통과만) + **금지 조항** "provider를 도구 없는 모델로 부리고 출력 태그로 루프를 돌리는 경로를 두지 않는다"(host 무관 문장으로).
5. **§16.2**: 구독 host의 `usd: null`·누적 usage 차분 규칙에 agy 사례.
6. **§27**: "R12 확장 — agy" 반영 기록(이 제안·리뷰 처분).
7. **§33.8**: hook 표에 agy 칸 재검토(guard 적합, bind 불가 → 처분 (1) 그대로 worker unavailable, 안내 채널 = PreToolUse `reason`만).
8. **§33.x 신설** "실 host 측정 — Antigravity CLI <버전>"(§33.13과 같은 형식, P-c에서 채움).
9. **§37**: 진단 사건의 host 필드 값에 `agy` 추가(스키마 불변), `confirmed_hook_not_invoked`가 trust 미부여와 구별되도록 사유 표 주석.

### 7.2 core 코드(P-b — 설계 병합 뒤)
- `af-host`: `Host::Agy`·`KNOWN_HOSTS`·`name()`·`session_markers()`(M-14 전까지 빈 목록); `event.rs` `AGY` 어휘 — 중첩 키 경로(`toolCall.name`·`toolCall.args`) 지원, `command_keys: ["CommandLine"]`·`path_keys: ["Path","AbsolutePath","TargetFile"]`를 **어휘별 상수**로(기존 host의 #319 우선순위 불변); `decision.rs` agy JSON 채널; `caps.rs` §3.1 선언; `collect.rs` `error_kinds(agy)`(ACP `-32000`→`Auth`, `invalid model selection`→`ModelNotFound`, `finished_reason: print_timeout`→`Timeout`, 쿼터 문구→`RateLimit`, `MAX_TOKEN_BUDGET_EXCEEDED`→`ContextLimit` — 실제 문구는 M-17 fixture로 확정), `response_start_events(agy)` = `agent_message_chunk`·`step_update{step_type: agent_response, state: ACTIVE}`; `usage.rs` agy 파서(누적 → 차분).
- `af-install`: `--hosts agy`, R1 writer(그룹 병합·tracked 거부·exclude), receipt, `doctor` probe(`agy -p "/hooks"`).
- P-b2(별도 PR): `af` 안 최소 ACP v1 클라이언트 + managed provider `agy:<model>`(현재 `start.rs`·`managed.rs`의 `claude|codex` 검사 확장). Linux Landlock managed 전용이므로 Mac에서는 동작하지 않는다는 점을 `start` 거부 문구에 둔다.

### 7.3 원장 처분표(초안 — P-a PR 본문에 그대로)
| 원장 | 처분 | 사유 |
|---|---|---|
| #295 session host 거부 등급 없음 | 유지 | agy session 역할 available |
| #203 판정기 오류 = allow | 유지 | agy hook 실패도 allow(`{"decision":"allow"}`·`{}`) |
| #195 도구 이름 정확 일치·미지 도구 `other` | 유지 | agy 이름 `run_command`·`write_file`·`edit_file`·`read_file`; 구형 이름은 matcher가 다시 쓰지 않음 |
| #319 명령 키 우선순위 고정 | 유지 + 확장 | 기존 host 우선순위 불변, agy 어휘에만 `CommandLine` 단일 키 |
| #196·#326 exit code 부재 = null, 성공 ≠ 0 | 유지 | `error` 빈 값 = `host_reported_success: true`, `exit_code: null` |
| #291·#327 결속은 도구 stdout 머리 줄·`continue_receipt:` | 유지 | agy는 제공 불가 → worker unavailable(결속 규칙을 agy용으로 완화하지 않는다) |
| #181 hook silent·retention unknown | 유지 | 1단계 agy는 항상 `retention: unknown` |
| #102 hook 값은 untrusted·라우팅 전용 | 유지 | `conversationId`·`modelName`·`error` 모두 표시용 |
| #223 inject 반드시 주입 | 유지 | render 산출은 host 무관, agy 1단계 전달은 `offered`로 정직 표시 |
| #162 계열(`input`·`before_agent_start` 비사용) + R11 (5) prompt-context 경계 | 유지 | `PreInvocation`은 미전달 render 1회 운반에만, 매 호출 상태 주입 금지 |
| (신규) Placement 검증표 값 `system_message` | 추가 | 레코드 타입·스키마 불변, 검증표 값만 |

### 7.4 Desk ADR-0002 C-2 개정 문안(제안)
> **C-2(개정, 2026-12-xx): `afScope` 코딩 워커 프로바이더.** `af` 코딩 워커(`af start --provider`, `tools.lock.json`)는 `claude | codex`이며, **`agy`는 아래 조건을 모두 충족한 뒤 세 번째로 허용한다**: (1) `agentflow-core`에 `Host::Agy` adapter·payload fixture·`assets/conformance.json` `agy` 행이 병합되고, 소유자 Mac에서 측정한 L-H 결과(`measured: true`)가 있다; (2) `agy` 워커는 `af`가 등록한 hook(R1)과 `af`가 소유한 launcher(ACP)로만 돌고, Desk는 프로바이더 선택·표시만 한다 — Desk의 비-af 경로(서브에이전트 계획 태그·룸 태그 라우팅·심층 모드 재작성, #179 P1–P3)는 af 워커 세션에 붙지 않는다; (3) 권한 자동 응답은 `allow_once`만; (4) 사용자 자기 구독만, 계정 자동 전환·공유 없음, 소유자 외 발신자에게 응답 없음; (5) `tools.lock.json`에 `agy` 경로·sha256·버전, `AGY_CLI_DISABLE_AUTO_UPDATE=true`; (6) 1단계 agy 세션의 render 전달은 `offered`, 결속은 성립하지 않음을 카드에 표시한다. `cursor`/`grok`/`opencode`/`generic-acp`는 여전히 비-af 봇/세션(`unscoped`) 전용이고 `gemini` CLI 프로바이더는 은퇴 상태다. **계약 처리 구분: 명시적 계약 개정(조건부 발효)** (`CONTRACTS.md` §3.2, §3.4, §14).

### 7.5 Desk CONTRACTS 접점
- **§3.4** `af start … [--provider claude|codex|agy]` — `agy`는 kit 기능 표지 신설값(예: `afdesk/6`)이 있는 kit에서만; 없으면 78 `kit_too_old`(§14 relay 규칙 그대로).
- **§3.2** `af work` 기본 argv: `agy`(대화형 TUI, `--stdio inherit`), `exec_args`에 `--dangerously-skip-permissions`·`--remote-agent` 금지(0단계 검증에서 2).
- **§14** `tools.lock.json` `providers.agy{path, sha256, version}`, `af tools resolve --agy <경로>`; 워커 env에 `AGY_CLI_DISABLE_AUTO_UPDATE=true`.
- §15.2 `start.requested.provider` 값 집합에 `agy`, 카드 필드는 문자열이라 스키마 불변.

### 7.6 #174 agy 측정 레인
- **조건**: A1-agy(로컬 `.agents/skills/qa-summary/`), A2-agy(같은 #167 stdio 서버를 workspace `.agents/mcp_config.json`으로), A3-agy(`/qa-summary` 직접 호출, 양성 대조). 같은 12개 과제 × 3회, 매 실행 새 대화(headless는 기본 stateless).
- **실행기**: `agy -p --output-format stream-json --model <pin> --effort <pin> --mode <pin> --sandbox`, 고정 fixture 사본 cwd, `AGY_CLI_DISABLE_AUTO_UPDATE=true`, 버전·sha256 기록. 테스트 전용 조회 도구 `get_qa_request`는 headless에서 soft-deny될 수 있으므로 **ACP 하네스(`allow_once`를 그 도구와 `read_file`에만)**로 돌리거나, soft-deny가 나면 `승인 차단`으로 분류한다(미선택으로 세지 않는다).
- **로드 신호(둘 다 있어야 `loaded`)**: (1) stream-json `step_update{step_type: tool, tool_name: read_file, tool_info.parameters.Path = …/qa-summary/SKILL.md}`(로컬) 또는 `call_mcp_tool`·`read_resource`(MCP); (2) 같은 실행의 PreToolUse hook spool 레코드(C20 동형) **[r1 정정: 비결속 세션에는 spool이 없다 — 측정 하네스가 따로 등록한 probe hook payload]**. 하나만 있거나 둘이 다르면 `unknown`. agy가 스킬 본문을 `read_file` 없이 내부 경로로 넣는지 `[측정 필요 M-15]` — 그렇다면 로컬 arm 로드율은 `unknown`이고 A1/A2 비교를 보류한다.
- **task 시험**: `af start → … → done`은 hook 없이도 도달해야 한다(K2 degraded 정식 상태) — agy 세션에서 C08·C18 동형으로 확인. hook 시험은 C03·C04·C05·C11·C20·C22·C23.
- 비용: 소유자 자기 구독 쿼터, 실행 전 소유자 승인, 자동 시험·CI 없음(유료 호출 시험 금지 규칙).

---

## 8. 위험·열린 질문, 소유자 Mac 실측 목록

### 8.1 위험
- **R1 결속 불가**: 1단계 agy는 guard 외 관측이 거의 없다. 사용자가 "agy도 Claude처럼 된다"고 기대하면 과장이다 → 카드·`doctor`에 degraded 사유를 명시.
- **R2 sandbox와 af**: agy sandbox의 `.git` 읽기 전용 규칙 때문에 에이전트가 부른 `af continue`·`git commit`이 실패하거나, 에이전트가 `BypassSandbox`를 요청해 사용자 승인 피로를 만든다.
- **R3 trust 마찰**: int ws 경로마다 trust가 필요하면 hook 0이 기본이 된다.
- **R4 subagent·worktree**: agy subagent가 임시 git worktree를 만들고 지운다 `[문서: subagents]` — `<common>/worktrees/` 변경이 보호 집합·보안 digest 관측(§7.2)에 걸릴 수 있다. 3단계에서는 subagent 계열 도구를 끄는 것을 측정 뒤 결정(핵심 도구는 끄지 않음).
- **R5 미문서 동작 의존**: `--stdio`, `AGY_HOME`, transcript 형식(`CHECKPOINT`), `_meta.*`는 공개 계약이 아니다 — 모두 `[측정]` 표지와 버전 pin으로만 쓴다.
- **R6 auto-update**: 끄지 않으면 같은 run 안에서 바이너리가 바뀐다(C16).
- **R7 데이터**: spec·criteria가 Google Interactions로 수집된다(사용자 고지).

### 8.2 열린 질문
- Q1 도구 출력 별도 파일 읽기로 결속을 열 것인가(§3.1) — M-5 결과로 결정.
- Q2 `Placement::SystemMessage` 신설 대 기존 `DeveloperMessage` 재사용 — 리뷰어 결정.
- Q3 3단계 prefix를 `_meta.antigravity.systemPrompt.append`(미문서·IDE 확장 기록)에 맡길지 — M-11 뒤.
- Q4 Codex와 `.agents/skills/` 공유로 생기는 agy 암묵 노출을 경고로 둘지 막을지.

### 8.3 소유자 Mac에서만 확인할 수 있는 것 (P-c)
쿼터 0 = 모델 호출 없음. 나머지는 소유자 승인 뒤 자기 구독으로, 항목당 n ≥ 3.

| # | 측정 | 절차(요지) | 판정 | 쿼터 |
|---|---|---|---|---|
| M-1 | 설치·버전·pin | `agy --version`, 실제 경로 해석, sha256 2회(하루 간격, auto-update off) | 경로·해시 불변 | 0 |
| M-2 | R1 발견 | untracked + exclude한 `.agents/hooks.json`, 메인 checkout·linked worktree·하위 cwd에서 `agy -p "/hooks"` | `agent-flow` 그룹 표시 | 0 |
| M-3 | trust 게이트 | trust 전/후, 새 worktree 경로에서 `-p "/hooks"`와 `agy acp` | trust 필요 여부·범위(상위 폴더 trust가 하위 worktree를 덮는가) | 0 |
| M-4 | payload 캡처 | 이벤트별 stdin 원문 저장(`--capture`) → fixture | 문서 필드와 일치, 추가 필드 목록 | 소 |
| M-5 | PostToolUse | 성공·실패 명령, soft-deny된 도구에서 발화 여부, `error` 문구 형태, 도구 출력 별도 파일의 존재 시점·경로 | exit code 파싱 규칙, Q1 | 소 |
| M-6 | 주입 상한 | `systemMessage` 끝 nonce, 2/8/10/16/32/64 KB | 모델이 nonce를 인용하는 최대 크기 → `max_bytes` | 중 |
| M-7 | 압축 | `agy -p "/compact" --conversation <id>` → transcript `CHECKPOINT`, 직후 `PreInvocation` 발화, 압축 전 주입 nonce 생존 | `reinject_on: compact`, retention | 중 |
| M-8 | 재개 | `--conversation <id>`·ACP `session/resume`: SessionStart 발화, `invocationNum` 재시작, `conversationId` 동일 | 재개 감지 수단 | 소 |
| M-9 | PreToolUse deny | 보호 경로 쓰기 시도 → `reason`이 모델에 보이는가, 잘못된 JSON·시간 초과 시 동작 | 차단·fail-open 확인 | 소 |
| M-10 | Stop | `continue` 1회, `continuationActive`, 반복 상한 | 루프 없음 | 소 |
| M-11 | ACP | `--stdio` 수용, `sessionId == conversationId`, `systemPrompt.append` nonce, 권한 option `kind`에 `allow_once` 존재, `tool_call` 갱신에 exit code·출력, `usage` 필드 | launcher 상수 확정 | 소 |
| M-12 | 취소(INV-4) | 긴 명령·`IsDaemon` 배경 작업 중 `session/cancel` → SIGTERM 그룹 → `ps -o pid,ppid,pgid` 후손 0? `--process-per-session` 유무 비교 | 후손 0이어야 3단계 available | 소 |
| M-13 | sandbox | sandbox on, `default`·`auto` 모드에서 에이전트가 `af continue`·`git commit` 실행 → runtime root·`.git` 쓰기 결과 | C23 | 소 |
| M-14 | 세션 표지 env | `run_command`로 `env` 출력, 부모 대비 추가 변수 | `session_markers` | 소 |
| M-15 | skills·agent hooks | excluded `.agents/skills/` 발견, 활성 시 `read_file` 발생 여부, Codex 공존, custom agent `hooks:`(R3) 발화 | skill 로드 신호·R3 | 소 |
| M-16 | subagent | subagent 안 도구에 hook 발화·`conversationId`, worktree 생성 위치 | R4 처분 | 중 |
| M-17 | 오류 분류 | 미인증·없는 모델·`--print-timeout`·쿼터 소진 문구 | `error_kinds` fixture | 0~소 |
| M-18 | transcript usage | `transcript.jsonl`에 단계별 usage 필드가 있는가 | 1단계 `collect_usage` | 0(기존 transcript 읽기) |

---

## 9. 단계 계획

| 단계 | 내용 | 산출·수락 | 비고 |
|---|---|---|---|
| **P-a** 설계 PR(core) | §7.1 1–9 정본 수정, §7.3 원장 처분표, 이 제안을 `docs/design/proposals/agy-host.md`로 | 리뷰 수렴(최대 3라운드, REVIEW.md), 사용자 승인 | 코드 0. Desk는 ADR-0002 C-2 개정안을 "조건부(미발효)"로 함께 PR |
| **P-b1** hook adapter + fixture(core) | §7.2 af-host·af-install, 문서 예시 fixture(`source: doc_example`), `conformance.json` `agy`(전부 `unmeasured`), guard: 선언 = 등록 집합, 출력은 문서 필드만, 판정기 오류 allow, tracked 거부, exclude 한 줄 | `sh tools/local-ci.sh` 통과, L-D C01–C21(+C22·C23 L-D 부분) | CI 원격 실행 없음(2026-12-02 전 규칙) |
| **P-b2** ACP launcher(core) | §4 launcher·최소 ACP 클라이언트·managed `agy:` provider, 가짜 ACP 서버 fixture로 취소·권한·usage guard | 장치를 끄면 실패하는 guard(예: `allow_always` 선택 시 실패, 핵심 도구 비활성 시 실패) | Linux managed 전용 |
| **P-c** 실기 conformance(소유자 Mac) | §8.3 M-1–M-18, `--capture`로 fixture 교체, `conformance.json` `measured: true`·`last_verified_version`, §33.x 측정 절 작성, 결과로 Q1–Q4 처분 | 측정 기록·비용 기록, 미실행 항목은 미실행으로 공개 | 그 뒤 Desk C-2 발효 PR과 #174 agy 레인 실행 |

---

## 부록 A. 출처
- 공식: `https://antigravity.google/docs/{hooks, cli/headless, cli/acp, ide/extensions/acp, cli/reference, customization-discovery, rules, skills, subagents, sandbox, commands/compact, cli/conversations, cli/commands/usage, cli/troubleshooting}/`, `https://antigravity.google/docs/changelog/`, `https://antigravity.google/terms`, `https://raw.githubusercontent.com/google-antigravity/antigravity-cli/main/README.md` (모두 2026-12-01 수집).
- 2차: `taehwandev/moru-core@c86cf87` `scripts/agy_required_docs_hook.py`, `scripts/agy_hook_adapter.py`, `scripts/agy_hook_state.py`, `scripts/support/agy_setup.py`(읽기만).
- core `e2fc2c8`: `AGENTS.md`, `docs/design/agent-flow-v2-design.md` §8.1–§8.3·§13·§27·§33.8·§33.13·§37, `crates/af-host/src/{lib,caps,event,decision,collect}.rs`, `crates/af-install/src/{install,exclude}.rs`, `crates/af-cli/src/{start,managed}.rs`, `assets/conformance.json`.
- Desk `23d6a3c`: `docs/adr/0002-…md` C-2, `docs/adr/0009-…md`, `server-rs/crates/af-desk-server/src/{agy_acp.rs, agy_account.rs}`, `design/SPEC/CONTRACTS.md` §3.2·§3.4·§14, 이슈 #179·#174.
