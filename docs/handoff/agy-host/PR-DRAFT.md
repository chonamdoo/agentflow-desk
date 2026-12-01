# PR 초안 — 설계: agy(Antigravity CLI) host adapter (설계 v2.10.32, 코드 없음)

이 파일은 초안이다. PR은 열지 않았다(푸시도 없음). 열기 전 `AGENTS.md` 절대 규칙: `gh api repos/chonamdoo/agentflow-core/actions/workflows --jq '.workflows[].state'`의 결과가 전부 `disabled_manually`인지 확인하고, 아니면 PR을 열지 않고 사람에게 묻는다(2026-12-02 전). 리뷰는 `REVIEW.md`의 `MAX_REVIEW_ROUNDS = 3`(초기 1회 + 재리뷰 2회)을 넘기지 않으며, 3라운드에도 차단·주요 결함이 남으면 4라운드를 열지 않고 접근을 다시 검토해 사람에게 에스컬레이션한다.

## 제목

`docs(design): agy host adapter — 1단계 guard-only hook·3단계 ACP launcher·실측 필수 목록 (v2.10.32, §8.1·§8.2·§8.3·§13·§16.2·§27·§31·§33.8·§33.15·§37)`

## 변경한 설계 §번호

`docs/design/agent-flow-v2-design.md` 한 파일, 다른 줄은 건드리지 않았다(줄 reflow 없음; 기존 줄 변경은 열거 값·표 열 삽입·§13 (iv) 한 구절뿐이고 나머지는 새 줄 추가).

| § | 위치(편집 후 행) | 변경 |
|---|---|---|
| 헤더(상태) | 4행 | v2.10.32 항목 추가(직전 v2.10.31 이하 이력 보존) |
| §2·§3 | 68·122행 | host 닫힌 enum에 `agy` 추가(`{claude, codex, omp, pi, agy, generic}`) |
| §5 | 205행 | `render.emitted.placement` 열거에 `system_message` 추가(소유자 결정 Q2; 필드·레코드 타입 불변) |
| §8.1 | 407행(신규 문단) | ACP host의 spawn·cancel: `worker.started.session_id`는 첫 prompt 전 값, 한 attempt = `agy acp` 1 = 세션 1, 권한 `allow_once`만, 취소 절차(INV-4), 증거 매핑, launcher 상수(argv·env·금지 플래그·`home_isolation: unsupported`·clientInfo) |
| §8.2 | 410–431행 | enum 문장 + **agy 열**(표 15행 전부), 표 뒤 "agy 선언" 항(provides·역할·`degraded_delta`·host 상수 체크리스트) |
| §8.3 | 438행(신규 항) | agy 전달 채널·등급(1단계 `offered`, 3단계 첫 턴 `guaranteed`), `PreInvocation` 사용 범위 제한, 전송 상한 `null`, `system_message` |
| §13 | 658–659행 | (iv) provider CLI에 `agy`, 신규 항: agy 경로 pin·버전·digest·auto-update off·자격 증명 비접근, **host 무관 금지 조항**("도구 없는 모델 + 출력 태그 루프" 경로 없음) |
| §16.2 | 746행(신규 항) | agy 구독 host: 누적 usage 차분, `usd: null`, 모델 요청·관측 분리, 1단계 usage 미측정 |
| §21 | 1127행(신규 항) | agy 측정 전부 미실행 포인터 |
| §27 | 1239–1242행 | "R12 확장 — agy" 반영 기록(수용·정정·기각) |
| §31 | 1428–1433행(6행) | 소유자 결정 Q1–Q4, Linux 전용·HOME 예외(소유자 결정), 빌드 게이트(잠정) |
| §33.8 | 2782–2796행 | agy 칸: PreToolUse allow·deny만, PostToolUse 결속 불가·1단계 미등록, PreInvocation 미전달 render 1회, Stop 알림 전용·`fullyIdle`·1단계 미등록, SessionStart·comment-checker 비등록, `lastUserInput` 비수집 |
| §33.15(신규) | 2869–2896행 | **실 host 측정 — agy**: M-1~M-18 필수 목록(전부 미측정), conformance 기대 행, #174 agy 레인 |
| §37.1 | 3102행 | `host_kind`에 `agy` |
| §37.2 | 3361행(신규 문단) | agy 주석: trust 미부여와 발화 실패는 독립 증거로 구별 불가 → `confirmed_hook_not_invoked` 승격 없음 |

## 설계 검토 1라운드 반영(Opus, 차단 2·주요 4·경미 6)

B1 ACP launcher를 §7.1a managed CLI profile 확장·Linux 전용·exec 전 `worker.started`(session_id null)·L318 정지 절차 그대로·HOME 예외(소유자 결정)로 정정, B2 권한 응답 = PreToolUse 두 규칙(쓰기 격납은 Landlock, 사용자 규칙 우회 명시), M1 ACP 계약 고정(`clientCapabilities`·`mcpServers: []`·`ask_question`·`reject_once`·인자 4종 거절), M2 재주입 fail closed·기본 OFF·Q1과의 구분, M3 빌드 상수 게이트, M4 선언된 자격 증명 한계·`tool_call` 출력 `secret_shaped()`·"keychain/keyring 또는 HOME 아래 파일", m1 무동작 `{"decision":"allow"}`, m2 약관 §6(c) 규범 줄, m4 인증·trust 요청 무응답(M-3), m5 `exit status 1` `[문서: 예시]`, m6 SessionStart는 채널이 아니라 대상이 없음. (라운드 2: 문서 근거는 검토자가 antigravity.google/docs와 대조해 확인했다.) 라운드 2 반영: agy worker Landlock 집합 열거(READ `~/.gemini/**`·쓰기는 M-13 열거 목록만·config/`settings.json` 읽기 전용·그 밖 HOME 없음)와 file-only 자격 증명(`DBUS_SESSION_BUS_ADDRESS` 비전달), 측정 장소 규칙 정렬, 거절 고정 4종·`Subagents[]` 원소의 `Workspace` 정정.

## 요약

근거는 `docs/handoff/agy-host/PROPOSAL.md`(r0 조사, 공식 문서·변경기록 2026-12-01 수집)와 소유자 결정 4건이다. 새 host는 새 adapter + payload fixture + conformance + 상수 체크리스트 + 원장 처분표이고 코어 스키마는 불변이다(§8.2). 이 PR은 설계 정본만 바꾼다.

- **1단계는 session 역할만(degraded)**. PostToolUse 페이로드에 도구 출력이 없어 결속할 수 없고 → worker(1단계 bound 세션) unavailable(§33.8 (1) 그대로). 소유자 결정 Q1에 따라 agy가 도구 출력을 두는 부수 파일은 읽지 않는다. 1단계에서 hook이 실제로 하는 일은 PreToolUse guard뿐이다(`events.registered = {PreTool}`).
- **worker는 3단계 af 소유 ACP launcher로만, Linux 전용**: §7.1a managed CLI spawn profile을 확장하는 provider adapter(같은 supervisor·Landlock ABI ≥ 6·pre-exec admission)이고 빌드 상수 `AGY_SPAWN_ENABLED = false`로 `run-tasks --provider`에서 거부된다(M-11·M-12·M-13을 기록한 설계 개정 전 병합은 상수 false로만). `worker.started`는 exec 전 `session_id: null`, ACP sessionId는 late-id 경로. 권한 응답은 PreToolUse와 같은 순수 두 규칙 판정(`allow_once`/`reject_once`, `allow_always` 없음)이고 쓰기 격납은 Landlock — 사용자 agy 규칙이 묻지 않는 동작이 있어 자동 응답은 경계가 아니다. 정지 증거는 supervisor `waitpid ECHILD` 뒤 `managed.stopped(quiescent=true)`. `clientCapabilities` 전부 false·`mcpServers: []`·`ask_question`은 turn end·로그인·trust 요청 무응답. 핵심 도구 비활성·`--dangerously-skip-permissions`·`--json-schema` 금지. **깨끗한 세대별 HOME 규칙의 열거된 예외**(소유자 결정): 로그인을 복사·이동할 수 없어 호출한 사람의 HOME을 쓰며, D-Bus 없는 Linux에서 `~/.gemini` 자격 증명 파일을 agy의 `run_command` 자식이 읽고 `GEMINI_API_KEY`를 상속한다는 한계를 선언한다.
- **render 전달**: 1단계 `offered`(`continue` stdout 2 KiB + 전문 경로), 3단계 첫 `session/prompt` `guaranteed`. 압축 뒤 `PreInvocation` 재주입은 미전달 render 1회·3단계만·M-7 통과 전 비활성. 미문서 `_meta…systemPrompt.append`에는 의존하지 않는다(Q3). placement 값 `system_message` 추가(Q2).
- **§13**: agy는 provider CLI 등급(경로 pin + 버전·digest 기록, 차단 없음, `AGY_CLI_DISABLE_AUTO_UPDATE=true`). **host 무관 금지 조항** — provider를 도구 없는 모델로 부려 af가 출력 텍스트를 해석해 도는 경로를 두지 않는다(약관 §6 적합의 핵심; reviewer verdict·handoff의 스키마 1회 수집은 대상 아님).
- **§16.2**: 구독 host라 `usd: null`, headless 누적 usage는 차분.
- **§33.15**: 소유자 Mac에서 M-1~M-18이 전부 실행·기록되기 전에는 `measured: true`·`full`을 쓰지 않는다. 미실행은 통과가 아니다.
- **Q4**: Codex `.agents/skills` 사본이 agy에 보이는 것은 경고만(차단은 세 번째 사전 차단 규칙이라 금지).

불변: 새 사전 차단 규칙·lifecycle 면제·ledger 레코드 타입·완료 판정의 host 의존 없음. host 보고값은 표시·라우팅뿐이다. 등록은 기계 로컬·untracked 위치(`.agents/hooks.json` + `info/exclude`)뿐이고 af는 agy의 trust·설정·자격 증명을 읽지도 쓰지도 않는다.

### 조사 문서(`PROPOSAL.md`)와 달라진 점 — 대조 중 정정

1. **Stop은 1단계에서 동작하지 않는다.** stop-gate의 대상은 live owner binding 세션뿐(§32.x `feat/1b-hooks-3`)인데 1단계 agy는 결속할 수 없다. 조사 문서의 "1단계 hook = guard + Stop 안내"는 틀렸다 → 1단계 Stop 미등록, `stop_notice` ∈ `degraded_delta`, C11 `none`. 소유자가 정한 Stop 출력 규칙(알림 전용, `fullyIdle == false`·`continuationActive`면 0)은 adapter 규칙으로 고정해 둔다.
2. **PostToolUse도 1단계 미등록.** bind·tripwire·spool이 결속을 상속하므로 등록해도 기록 0이고 호출마다 지연만 더한다 → `events.registered = {PreTool}`, `declared = {PreTool, PostTool, PostToolFailure, Stop, SessionStart}`. 따라서 C05·C20은 spool 단계가 성립하지 않아 `degraded`(발견 = `/hooks` probe, 발화 = PreToolUse 차단 관측으로 대체).
3. **`degraded_delta`**: 조사 문서의 예시에 `stop_notice`·`r2`가 없었다 → `pre_block`만 뺀 10항.
4. **#174 agy 레인의 둘째 신호**: "PreToolUse hook spool"은 비결속 세션에 존재하지 않는다 → 측정 하네스가 따로 등록한 probe hook(`--capture`)의 payload로 바꿨다.
5. **원장 처분표**: #223은 매핑이 약하고, #181·#326의 v2 대응표 처분은 `변경`이며, #295 "세 host 동일" guard는 agy의 binding·tripwire·명시 재개 열에 성립하지 않는다 — `LEDGER.md`에 반영.
6. **placement**: "레코드 타입 불변"은 필드·스키마 불변이라는 뜻이고 코드의 닫힌 `Placement` enum(`af-host::caps`, `af-core::record`)은 P-b1에서 값을 더해야 한다(`af-core` 쪽은 `developer_message`도 아직 없다 — 이 변경의 범위 밖).

## 단계 계획

| 단계 | 내용 | 수락 | 비고 |
|---|---|---|---|
| **P-a(이 PR)** | 설계 정본 개정 + 원장 처분 + 조사 기록. 코드 0 | 리뷰 수렴(`REVIEW.md` 3라운드 상한), 사용자 승인 | Desk는 아래 문안을 별도로 반영 |
| **P-b1** hook adapter + fixture + conformance(`unmeasured`) | `af-host`: `Host::Agy`·`KNOWN_HOSTS`·`name()`, `event.rs` agy 어휘(중첩 키 `toolCall.name`·`toolCall.args`, `CommandLine`·`Path`), `decision.rs` agy JSON(allow·deny만, Stop 알림 규칙), `caps.rs` 선언(위 §8.2), `collect.rs` `error_kinds`·`response_start_events`, `usage.rs`; `af-install`: `--hosts agy`, `.agents/hooks.json` 그룹 writer(tracked·symlink 거부·exclude 한 줄), receipt, `doctor` probe(`agy -p "/hooks"`), deny 목록 상수; `Placement`에 `system_message`(두 enum); 문서 예시 fixture(`source: doc_example`); `assets/conformance.json` agy 행(`measured: false`·`last_verified_version: null`·모든 `lh: unmeasured`); 5-host → 6-host 열거 갱신(`tests/test_host_adapter.py`·`tests/conformance_ld.py`·`tests/test_conformance_graphs.py`) | `sh tools/local-ci.sh`, `sh tools/lint-diff.sh --staged`; 원격 CI 없음(2026-12-02 전) | guard는 `LEDGER.md` 끝 목록을 RED로 먼저 |
| **P-b2** ACP launcher | `af` 안 최소 ACP v1 클라이언트(kit 소유, 외부 크레이트 정책 준수), §7.1a managed profile 확장 adapter, 가짜 ACP 서버 fixture. **`run-tasks --provider`는 `claude\|codex` 그대로, `AGY_SPAWN_ENABLED = false`로만 병합** | 장치를 끄면 실패하는 guard(`LEDGER.md` 끝 목록): 상수 true 병합·`clientCapabilities`/`mcpServers` 위반·`allow_once` 부재 시 `reject_once`·`BypassSandbox` 등 허가·ECHILD 없는 정지 기록·비밀 모양 출력 append·`allow_always`·clientInfo 위장 | Linux 전용(Landlock ABI ≥ 6) — `start` 거부 문구에 명시. 상수를 켜는 것은 M-11·M-12·M-13을 기록한 설계 개정 뒤 |
| **P-c** 실측(1단계 session = 소유자 Mac, 3단계 = Linux) | §33.15 M-1~M-18 전부(M-11·M-12·M-13과 3단계 판정용 M-6·M-7·M-16은 Linux에서 잰 것만 인정), `--capture`로 fixture 교체, `conformance.json` `measured: true`·`last_verified_version`, §33.15 결과 기록, `[추정]` 해소, 필요 시 설계 개정 | 측정 기록·비용 기록, 미실행은 미실행으로 공개 | 모델 호출은 소유자 승인 뒤 자기 구독 쿼터, 항목당 n ≥ 3, 자동 시험·CI 없음. 그 뒤 Desk C-2 발효 PR과 #174 agy 레인 |

## Desk 쪽 후속 (agentflow-desk 저장소 — 이 PR은 Desk를 고치지 않는다; 아래는 Desk PR에 옮길 문안)

### ADR-0002 C-2 조건부 개정 문안 (발효는 P-c 통과 뒤)

> **C-2(개정, 2026-12-xx, 조건부 미발효): `afScope` 코딩 워커 프로바이더.** `af` 코딩 워커(`af start --provider`, `tools.lock.json`)는 `claude | codex`이며, **`agy`는 아래 조건을 모두 충족한 뒤 세 번째로 허용한다**: (1) `agentflow-core`에 `Host::Agy` adapter·payload fixture·`assets/conformance.json` `agy` 행이 병합되고, 설계 §33.15 M-1~M-18 전부가 측정 장소 규칙대로(1단계 session 항목은 소유자 Mac, 3단계 worker 항목 M-11·M-12·M-13은 Linux) 기록돼 `measured: true`다; (2) `agy` 워커는 `af`가 등록한 hook(`.agents/hooks.json`)과 `af`가 소유한 launcher(ACP)로만 돌고, Desk는 프로바이더 선택·표시만 한다 — Desk의 비-af 경로(서브에이전트 계획 태그·룸 태그 라우팅·심층 모드 재작성, #179 P1–P3)는 af 워커 세션에 붙지 않는다; (3) 권한 자동 응답은 `allow_once`만; (4) 사용자 자기 구독만, 계정 자동 전환·공유 없음, 소유자 외 발신자에게 응답 없음; (5) `tools.lock.json`에 `agy` 경로·sha256·버전, 워커 env에 `AGY_CLI_DISABLE_AUTO_UPDATE=true`; (6) **agy af 워커는 3단계 ACP launcher에서만 available이며 Linux 전용이다(Mac은 1단계 session만 — 결속 없음, session 역할·degraded)** — 카드는 render 전달을 `offered`로, 결속 없음·reviewer pool 밖을 표시한다; agy 워커는 "깨끗한 세대별 HOME" 규칙의 열거된 예외라 호출한 사람의 HOME을 쓰되 Landlock이 `~/.gemini`를 읽기, 열거된 상태 디렉터리만 쓰기(config·`settings.json` 읽기 전용, 그 밖 HOME 경로 없음)로 제한하고 자격 증명은 file-only(`DBUS_SESSION_BUS_ADDRESS` 비전달)이며, 선언된 자격 증명 한계(`~/.gemini` 파일을 `run_command` 자식이 읽을 수 있음)를 설정 화면에 표시한다; 개인 이용권은 호출한 사람 자신에게만 쓰고 공유 runner·CI에 쓰지 않는다(약관 §6(c)); (7) agy에 렌더가 Google로 전달된다는 데이터 고지를 `start` 배너·설정 화면에 표시한다(spec·criteria 포함, 약관상 Interactions 수집). `cursor`/`grok`/`opencode`/`generic-acp`는 여전히 비-af 봇/세션(`unscoped`) 전용이고 `gemini` CLI 프로바이더는 은퇴 상태다. **계약 처리 구분: 명시적 계약 개정(조건부 발효)**(`CONTRACTS.md` §3.2·§3.4·§14).

(조사 문서 §7.4의 문안에서 (6)을 소유자 결정 Q1에 맞게 고치고 (7)을 분리했다. Desk ADR의 현재 문구와의 대조는 Desk PR 작성자 몫이다.)

### `CONTRACTS.md` 접점

- **§3.4** `af start … [--provider claude|codex|agy]` — `agy`는 kit 기능 표지 신설값(예: `afdesk/6`)이 있는 kit에서만 허용하고 없으면 78 `kit_too_old`(§14 relay 규칙 그대로). kit 표지는 코어 P-b2가 병합된 뒤에 올린다(그 전까지 코어는 `--provider agy`를 거부한다).
- **§3.2** `af work` 기본 argv: `agy`(대화형 TUI, `--stdio inherit`); `exec_args`에서 `--dangerously-skip-permissions`·`--remote-agent`·`--remote-control` 금지(0단계 검증에서 rc 2). 설계 §8.1·§8.2의 launcher 금지 플래그 열거와 같은 집합이어야 한다.
- **§14** `tools.lock.json` `providers.agy{path, sha256, version}`, `af tools resolve --agy <경로>`; 워커 env에 `AGY_CLI_DISABLE_AUTO_UPDATE=true`. 경로 pin 규칙은 설계 §13 (iv)(대상 checkout·worktree·runtime root·`node_modules/` 아래 후보 배제, bare PATH 탐색 없음).
- **§15.2** `start.requested.provider` 값 집합에 `agy`(카드 필드는 문자열이라 스키마 불변).
- **Desk의 비-af agy 경로(#179)**: "도구를 거부하고 출력 태그를 해석하는 루프"(P1–P3)는 코어가 §13 host 무관 금지 조항으로 금지한 형태와 같다. Desk의 비-af 세션(`unscoped`)에서 그 경로를 어떻게 처분할지는 #179의 몫이고, C-2 발효 조건 (2)가 af 워커 세션에 그 경로가 붙지 않음을 요구한다.

## 회귀 원장 (`LEDGER.md` 참조)

`LEDGER.md`의 "PR 본문용 한 줄 목록" 25행을 그대로 붙인다(`변경` 처분 없음; #223 매핑 약함·#181·#326 대응표 처분 `변경` 표기 포함).

## 수락 명령

- `sh tools/lint-diff.sh --staged`(변경분만 안티패턴·주석 린트) — 커밋 전 실행 결과를 PR 본문에 붙인다.
- 줄 단위 변경 범위: 위 표의 줄 외에 diff 없음(`git diff -U0 e2fc2c8..HEAD -- docs/design/agent-flow-v2-design.md`의 hunk 목록이 위 표와 일치한다).
- 구현 PR은 `LEDGER.md` 끝 guard 목록을 RED로 먼저 쓴다(`AGENTS.md`: 유지하는 계약은 원문 guard 의미를 읽고 v2 `tests/`에 먼저).

## 열린 질문 (사람이 정할 것)

1. **Stop 1단계 미등록**(정정 1): stop-gate를 결속 없는 세션에도 적용하는 안은 stop-gate 대상 규칙(§32.x `feat/1b-hooks-3`)을 바꾸는 일이라 이 PR에서 하지 않았다. agy Stop이 필요하면 별도 설계다.
2. **`_meta.agy.disabledTools`로 subagent 계열 도구를 끄는 안(M-16)**: 문서에 없는 `_meta`에 의존한다. Q3의 정신과 같이 측정 뒤 별도 설계 개정으로만 한다. 그 전에는 subagent의 임시 worktree가 §7.2 보호 집합·보안 digest에 걸리는지가 미확인 위험이다.
3. **agy sandbox(`--sandbox`)**: af의 worker sandbox와 겹칠 때의 동작이 미측정(M-13)이라 launcher 기본은 af sandbox만이다. agy sandbox가 `.git`을 읽기 전용으로 막아 `af continue`가 실패하는 경우의 안내 문구(C23)는 P-b1이 정한다.
4. **principal 유도**: M-14 전까지 agy 세션 표지 env가 없어 agy 세션의 principal이 TTY 없는 도구 자식에서 `ci`가 될 수 있다(status 축 승인·recorder 거부). `AF_HOST_SESSION=1`을 사용자가 두는 우회가 generic과 같다 — 기본값을 바꾸려면 M-14 결과가 필요하다.
5. **약관 데이터 고지**: render(spec·criteria 포함)가 Google Interactions로 수집된다는 사실의 표시 위치(`start` 배너 문구)는 P-b2가 정한다.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01MG1HeAbQ6ZjXTxQ7Kz33Sn
