<!--
date: 2026-12-05
author: claude-fable-5-2 (설계 전용. 두 저장소의 코드, 계약, 모델, git 상태를 바꾸지 않았다. 로그인 파일과 토큰은 읽지 않았다)
baselines: agentflow-desk@2eb90c729 (origin/main, 2026-12-05 14:44 병합분까지), agentFlow@53c92c3a (origin/main, `git ls-remote`로 원격 head와 같음을 확인), 로컬 agy 1.5.24
revision: r2 (2026-12-05). 결정 기록(§17)을 더했고 §10의 개정 문구를 확정했다. 조사는 agentflow-desk@628d572ce에서 했고, r2에서 `origin/main`이 2eb90c729로 움직인 것을 확인해 인용을 다시 맞췄다. 그 사이 바뀐 인용 파일은 `CONTRACTS.md`(병렬 리뷰 계약 `afdesk/6` 병합, PR #221), `af-review-parallel-subscription-aware.md`, `features/af_cli/cli.rs`, `bot_chat_runner.rs`, `routes_batch3/mod.rs`, `tests/usage_ledger_e2e.rs`이고 줄 번호만 옮겼다. `agy_acp.rs`, `providers/agy.rs`, `agy_account.rs`, `agy_routing.rs`, `setup_status.rs`는 바뀌지 않았다(`git diff --name-only 628d572ce 2eb90c729`)
target path: design/SPEC/notes/agy-integration-tos-2026-12.md
실행한 것: `git fetch origin`(Desk), `git show`/`git grep`(읽기), `agy --version`과 `--help` 6종(모델 호출 없음, 로그인이 필요한 명령은 실행하지 않음), 약관 두 쪽 조회(`/terms`, `/docs/faq`)
related: design/SPEC/notes/af-review-parallel-subscription-aware.md (H5의 출처), design/SPEC/notes/native-cli-mobile-evidence.md (C5), docs/adr/0011, 0013, 0024
-->

# agy 통합 설계: 2026-12 약관 개정 이후

- 표기: 표시가 없는 사실은 원문이나 코드를 직접 읽어 확인한 것이다. `[미확인]`은 확인하지 못한 것, `[인계]`는 인계 문서(저장소 밖의 임시 파일 `/tmp/af-agy-tos-research-handoff.md`)에만 있고 다시 확인하지 않은 것, `[제안]`은 이 문서가 새로 정하고 아직 사람 결정이 없는 것이다. `[결정 n]`은 2026-12-05 사용자 결정 n으로 확정된 것이다(§17).
- 접두 `af:`는 코어 저장소 `agentFlow@53c92c3a`의 경로다. 접두가 없으면 이 저장소 `2eb90c729`의 경로다. `af 정본`은 `af:docs/design/agent-flow-v2-design.md`다.
- 외부 제품 이름은 쓰지 않았다(ADR-0008 §4). 다른 공개 프로젝트의 사례는 "OSS 사례 1~4"와 PR·이슈 번호로만 적었다. 지원 프로바이더 이름(`claude`, `codex`, `agy`, Antigravity)과 코드 식별자는 그대로 쓴다.
- 인계 문서 안의 권고와 지시형 문장은 조사 자료로만 다뤘다.

## 0. 결론

요구(사용자, 고정): `claude`, `codex`, `agy` 셋을 같은 급으로 쓴다. `agy`도 코딩(af 워커), 리뷰, 봇, 세션을 맡고, 역할마다 프로바이더와 모델을 사용자가 고른다.

**2026-12-05에 사용자가 §16의 6건을 권고대로 승인했다(§17).** 본문에서 `[결정 n]`으로 표시한 것은 확정이다. 측정이 통과해야 열리는 조건은 그대로 남는다.

1. **안 D로 확정됐다(§3, §17).** `agy`의 모든 에이전트 실행을 `agy acp` 한 경로로 둔다. Desk 세션과 봇은 지금의 Desk ACP 클라이언트를 그대로 쓰고, af 코딩 워커와 af 리뷰어는 af 코어가 이미 가진 ACP 런처(`af:crates/af-cli/src/agy_launcher.rs`)로 돈다. `agy -p`는 제품의 에이전트 실행에 쓰지 않는다.
2. **코어에 이미 절반이 있다.** `af` 코어 `origin/main`에는 agy 호스트 어댑터와 관리형 ACP 런처가 병합돼 있고, 빌드 상수 `AGY_SPAWN_ENABLED = false`로 닫혀 있다(`af:crates/af-host/src/agy.rs:8`). 선행 설계의 H5("agy 리뷰어 제외")는 63커밋 뒤처진 로컬 체크아웃(`7860e265`)을 기준으로 내려졌다. 남은 일은 새로 만드는 것보다 측정, 배선, 계약 개정이 크다.
3. **agy 코딩은 관리형 워커로만 연다.** `af start --provider agy --managed`. 1단계(호스트 세션을 hook으로 결속하는 방식)의 agy 워커는 소유자 결정으로 닫혀 있다(af 정본 `:1441`). 여는 조건은 사람이 Mac에서 하는 측정 M-11·M-12·M-13의 기록이다.
4. **H5는 다시 연다. 다만 조건부다.** agy 리뷰어는 ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출한 사람의 HOME을 그대로 쓰는 예외로 넣는다. 토큰이나 로그인 파일을 격리 HOME으로 옮기는 길은 설계하지 않는다. §6의 측정 R-1~R-6이 통과하기 전에는 지금처럼 풀 밖이다.
5. **로그인 확인은 `agy usage --json`으로 바꾼다.** 지금은 `logged_in: None`("세션 시작 시 확인")이다. 호출은 수동 새로 고침과 300초 캐시로 묶는다. 출력 모양은 사람이 먼저 잰다.
6. **약관의 금지 셋은 코드와 CI로 막는다(§8).** 닫힌 argv 목록, 자격 증명 경로 접근 금지 규칙, 응답 글로 다음 실행을 정하는 경로 금지, 구독 프로바이더의 소유자 전용 실행. 프롬프트 당부로 두지 않는다.
7. 계약과 ADR의 개정 문구는 §10에 확정했다. 유료 호출이 드는 확인은 전부 사람 측정 단계로 뺐다(§13). 측정 절차는 `agy-measurement-runbook.md`에 있다.

## 1. 확인한 사실

### 1.1 약관 (2026-12-05 조회)

`https://antigravity.google/terms` 6절과 `https://antigravity.google/docs/faq`를 조회했다. 조회 도구가 원문을 짧게 끊어 돌려줘서 절 전체를 한 번에 대조하지는 못했다. 아래는 돌려받은 원문 조각이 뒷받침하는 범위다.

| 구분 | 내용 | 근거 조각 |
|---|---|---|
| 허용 | 수정하지 않은 하네스를 지원 인터페이스로 실행. 예시는 ACP로 서드파티 UI를 씌우는 것, 다른 하네스가 도구나 하위 에이전트로 부르는 것, 헤드리스 모드, 지원되는 사용자화 수단 | "running the unmodified Antigravity harness through its supported interfaces", "wrapping it with a third-party user interface (e.g., via agent client protocol)", "using the Antigravity CLI in headless mode" |
| 금지 (a) | 이용권과 자격 증명(OAuth 토큰 등)을 공식 런타임 밖에서 직접 쓰는 것 | "using entitlements or credentials (such as OAuth tokens) provided by the Antigravity service" |
| 금지 (b) | 런타임을 고치거나 우회하는 것, 하네스를 외부 에이전트 루프나 추론 백엔드의 모델 프록시로 쓰는 것 | "modifying or bypassing the Antigravity runtime", "raw model proxy for an external agent loop or inference backend" |
| 금지 (c) | 개인 이용권을 여러 사용자가 나눠 쓰거나 모으거나 되파는 것 | "sharing, pooling, or reselling individual entitlements across multiple users" |
| 제재 | Antigravity 접근 정지, 재활성화 이의 절차. Google 계정 전체에는 영향 없음 | "suspension of your Antigravity access with an appeal path", "no impact on your broader Google account" |

- `/terms`에는 발효일이 인쇄돼 있지 않다. 개정 시점은 `[인계]`의 2차 보도(11/30~12/01)와 `docs/adr/0011-agy-routing-through-per-turn-desk-mcp-tools.md` §1(2026-12-01 확인, 2026-11-26 판과 비교)에 기댄다.
- FAQ에는 한 사용자의 여러 계정이나 계정 자동 전환을 다루는 항목이 없다. `native-cli-mobile-evidence.md` C5가 인용한 예전 FAQ 주소에는 "automate account switching"이 들어 있었다. 지금 판의 태도는 `[미확인]`이다.

**2027-01-01 다시 읽음 (`#4943`).** 두 주소 모두 HTTP 200으로 열렸다. 위 표의 허용과 금지 (a), (b), (c)는 그대로다. 대화 제목 같은 짧은 글을 만드는 일을 금지한다고 분명히 적은 문구는 찾지 못했다. 아래는 뜻이 분명하지 않은 문구다. 법률 판단이 아니라 읽은 사실만 적는다.

- "repurposing the Antigravity harness to act as a raw model proxy for an external agent loop or inference backend": 화면에 보일 글을 한 번 받는 호출이 "inference backend"에 드는지는 설명이 없다.
- 그래서 ADR-0028 §2.7은 받은 글을 화면에만 쓰고, 다음 실행과 지시문에는 넣지 않고, 밖에 내주지 않는다.

### 1.2 Desk의 현재 상태와 인계 주장의 검증

| 인계의 주장 | 확인 결과 | 근거 |
|---|---|---|
| Desk는 `agy acp --stdio --process-per-session`으로 부른다 | 맞다. 다만 파일 위치는 `server-rs/crates/af-desk-server/src/agy_acp.rs:36`이다. 인계가 적은 `features/agent_runtime/` 경로는 `origin/main`에 없다 | `agy_acp.rs:36`, `providers/agy.rs:202` |
| 환경 변수 5개를 지우고 자동 갱신을 끈다 | 맞다 | `agy_acp.rs:38-46`, `providers/agy.rs:199-225` |
| 봇 격리 세션 재개 | 맞다. `session/resume`이 없으면 `session/load`로 가고, 봇 범위에서는 세션을 못 찾으면 새 세션으로 조용히 넘어가지 않는다 | `providers/agy.rs:105`, `:181`, `agy_acp.rs:2500-2527`, `:2553-2606` |
| loopback HTTP MCP로만 위임과 룸 전달을 받는다 | 맞다. agy가 HTTP MCP를 알리지 않으면 그 턴은 실패한다 | `providers/agy.rs:100`, `agy_acp.rs:1468-1484`, `agy_routing.rs:30-35`, ADR-0011 |
| ADR-0024 3중 방어 | 맞다. (1) `--sandbox` 인자, (2) `plan` 모드 전환이 확인되지 않으면 실패, (3) 권한 요청마다 경로가 `cwd` 안인지 보고 `execute`는 거절. `Supervised`는 거절만 한다 | (1) `providers/agy.rs:115-128`, `:203-205` (2) `agy_acp.rs:2741-2813` (3) `agy_acp.rs:994-1033`, `:1050-1055` |
| 격리 플래그가 `acp`에만 있다 | 일부만 맞다. `--process-per-session`, `--app-data-dir`, `--gemini-dir`, `--cli_dir_name`, `--disable-telemetry`는 `agy acp --help`에만 있다. `--sandbox`와 `--add-dir`는 최상위(`-p`)에도 있다. Desk가 실제로 쓰는 `acp` 전용 플래그는 `--process-per-session` 하나다 | §1.4 |
| 여러 계정 격리 | 맞다. 계정마다 `AGY_HOME`을 따로 두고 파일 저장을 강제한다. 코드는 경로가 있는지만 보고 자격 증명 파일을 읽지 않는다 | `agy_account.rs:24-26`, `:68-85`, `:88-124` |
| 사전 로그인 확인이 없다 | 맞다. `logged_in: None`, 문구 "세션 시작 시 확인" | `providers/agy.rs:61`, `:237-260` |

같은 범위에서 더 확인한 것:

- **세션 수준 코딩은 이미 된다.** `WriteWorker` 프로필에 `WorkspaceAutoEdit`나 `FullBypass` 정책이면 `--sandbox` 없이 돈다(`providers/agy.rs:120-125`). 빠져 있는 것은 af run(원장, 검사, `run.done`) 수준의 코딩이다. Desk는 agy의 `af start`를 `unsupported_af_coding_provider`로 거절한다(`features/af_cli/cli.rs:836-847`, `providers/agy.rs:103`).
- **구독 봇의 채널 연결은 이미 소유자 전용이다.** 구독 로그인을 쓰는 봇의 채널 바인딩은 `ownerOnlyChat=true`가 아니면 DB 층에서 `subscription_owner_only_required`로 거절된다(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:1455-1486`, `server-rs/crates/af-desk-db-bots/src/read_bots.rs:585-656`).
- **계정은 명시로만 고른다.** 확인한 두 경로(`session_runner.rs:2775-2820`, `bot_chat_runner.rs:1989-2035`)는 지정한 계정을 못 찾거나 바뀌었으면 실패한다. 다른 경로에 자동 전환이 있는지는 `[미확인]`이다. agy의 프로바이더 자동 대체는 꺼져 있다(`providers/agy.rs:101`).
- **한 번 묻고 글만 받는 호출은 agy에 없다.** `text_only_one_shot: false`. 2027-01-01부터 화면에 보일 짧은 글만 예외다(ADR-0028 §2.7).
- **`FullBypass`는 `allow_always`를 고를 수 있다.** 후보 순서가 `allow_once`, `allow_always`, `reject_once`라서 `allow_once`가 제시되면 그것을 고르고, 없을 때만 `allow_always`로 간다(`agy_acp.rs:79`, `:680-687`, `:1050`). af 코어는 어떤 경우에도 `allow_always`를 고르지 않는다(af 정본 `:411`).

### 1.3 af 코어의 현재 상태 (선행 설계를 바로잡는다)

`af-review-parallel-subscription-aware.md`는 코어 기준을 `agentFlow@7860e265`로 적었다. 그 커밋은 로컬 체크아웃의 HEAD이고 `origin/main`(`53c92c3a`, 2026-12-03)보다 63커밋 뒤다. 그 사이에 agy 호스트 어댑터가 설계(#239), 1단계(#243), 3단계(#244)로 병합됐다.

| 주제 | `origin/main`의 사실 | 근거 |
|---|---|---|
| 호스트 집합 | 닫힌 enum에 `agy`가 있다. 관리형 호스트는 `Claude`, `Codex`, `Agy` | `af:crates/af-host/src/launcher.rs:5-9`, af 정본 `:122` |
| 제어기가 띄우는 agy | `agy acp`다. `agy -p --output-format stream-json`은 측정 하네스, 프로브, 진단 전용이다 | af 정본 `:408` |
| 빌드 게이트 | `AGY_SPAWN_ENABLED = false`, `REINJECT_ENABLED = false`. `managed` 실행은 꺼진 프로바이더를 거절하고, ACP 전송은 "run 할당에 아직 배선되지 않았다"로 거절한다 | `af:crates/af-host/src/agy.rs:8-10`, `af:crates/af-cli/src/managed.rs:878-890` |
| `--provider` 검사 | `valid_provider`는 켜진 관리형 프로바이더만 받는다. 상수가 꺼져 있어 `agy`는 거절된다. 관리형 워커 모델의 `provider:` 접두는 `claude`, `codex`만 받는다 | `af:crates/af-cli/src/control.rs:78-80`, `start.rs:2132` |
| 플랫폼 | 관리형 `claude`, `codex`는 Linux Landlock 전용이다. `agy`는 macOS Seatbelt와 Linux Landlock을 지원한다고 선언돼 있다. 실행부의 백엔드 검사는 아직 Landlock만 본다 | `launcher.rs:84`, `:92`, `:100`, `managed.rs:891-896` |
| HOME | agy 워커는 호출한 사람의 HOME을 쓴다(소유자 결정 2026-12-01). 이유: 로그인은 키체인이나 HOME 아래 파일에 있어 새 HOME으로 옮길 수 없고 복사와 이동은 금지다. 대신 OS 샌드박스가 읽기 `~/.gemini/**`, 쓰기 `~/.gemini/antigravity-cli/` 아래 열거 목록만 허용한다. 그 목록은 측정 M-13이 정한다 | af 정본 `:416`, `:1445`, `launcher.rs:99` |
| 런처 상수 | argv는 `<고정된 절대 경로> acp`. 금지 플래그 12개에 `--process-per-session`, `--add-dir`, `--json-schema`, `--dangerously-skip-permissions`가 들어 있다. `session/new`는 `mcpServers: []`다. `clientInfo`는 `agentflow`로 정직하게 적는다 | `af:crates/af-host/src/agy_acp.rs:33-46`, `:155`, `:182`, af 정본 `:412`, `:415` |
| 정지 | ACP `session/cancel`은 요청일 뿐 정지의 증거가 아니다. 프로세스 그룹에 `SIGTERM` 뒤 `SIGKILL`을 보내고 남은 구성원이 0임을 확인해야 `worker.exited`를 적는다 | af 정본 `:413`, 가짜 상대 시험 `af:crates/af-cli/src/agy_launcher.rs:1158` |
| 리뷰어 | agy는 풀 밖이다. 이유: hook, 규칙, 스킬, MCP를 끄는 플래그가 문서에 없고, HOME을 바꾸면 로그인이 깨진다 | af 정본 `:433`, `:441`, `af:crates/af-review/src/launch.rs:17`, `af:crates/af-decl/src/profile.rs:629` |
| 고정(pin) | 프로바이더 pin 목록은 `claude`, `codex`, `omp`다. `af tools resolve`에 `--agy`가 없다. 정본은 agy를 설치 때 고정한다고 적었다 | `af:crates/af-install/src/toolchain.rs:42-46`, `af:crates/af-cli/src/tools.rs:128-136`, af 정본 `:671` |
| 약관 줄 | "agy spawn은 호출한 사람 자신의 로그인만 쓴다. 공유 러너, CI, 다른 사람의 요청에 쓰는 경로를 두지 않는다." "도구 없는 모델로 부리고 출력 글을 다음 행동으로 해석하는 루프를 어떤 호스트에도 두지 않는다." | af 정본 `:671` |
| 측정 | M-1~M-18 전부 미측정. 소유자의 Mac에서 직접 재고, 모델 호출 항목은 자동 시험과 CI에서 돌리지 않는다 | af 정본 `:2922-2946` |
| 독립성 | `distinct()`는 실행 파일의 경로, (dev, inode), sha256 가운데 하나라도 같으면 같은 리뷰어로 버린다. 승인 하한은 `.max(2)` 세 곳이다 | `af:crates/af-cli/src/review.rs:421-445`, `:756`, `af:crates/af-core/src/next.rs:713`, `:2173` |

### 1.4 로컬 agy 1.5.24의 `--help` 실측

실행한 것은 `agy --version`, `agy --help`, `agy acp --help`, `agy usage --help`, `agy conversations --help`, `agy conversations clean --help`, `agy models --help`다. 플래그의 존재만 확인했고 동작은 재지 않았다.

| 항목 | 결과 |
|---|---|
| 최상위(`-p` 포함) | `--sandbox`, `--add-dir`, `--mode (accept-edits, auto, plan)`, `--model`, `--effort (low\|medium\|high\|xhigh\|max)`, `--settings`(이 세션에만 적용, 저장 안 함), `--disable-slash-commands`, `--json-schema`, `--print-timeout`, `--conversation`, `--continue`, `--output-format`, `--dangerously-skip-permissions`, `--remote-agent`, `--remote-control` |
| `agy acp`에만 | `--process-per-session`, `--app-data-dir`, `--gemini-dir`, `--cli_dir_name`, `--disable-telemetry`, `--include-default-customizations`(기본 true), `--login`, `--override_user_agent_name`, `--cloud_code_endpoint` |
| 어디에도 없음 | hook을 끄는 플래그, 세션 저장을 끄는 플래그, `--safe-mode`, `--bare`, `--ephemeral` |
| `agy usage` | `--json`, `--output-format (text, json, stream-json)` |
| `agy conversations clean` | `[id...]`, `--yes`, `--dry-run`, `--older-than`, `--min-size`, `--keep-recent` |

### 1.5 다른 공개 프로젝트의 사례 `[인계]`

다시 확인하지 않았다. 설계의 근거로 쓰지 않고 방향이 같은지만 본다.

| 사례 | 에이전트 실행 | 12/01 이후 바뀐 것 |
|---|---|---|
| OSS 사례 1 | `agy acp` | #47750: `agy usage --json`(1.5.22 이상, 5분에 한 번 이하). #46929, #47463, #49158: ACP의 HTTP MCP 개선 |
| OSS 사례 2 | `agy acp` | #55733: 공유 ACP 서버, 권한 자동 승인 플래그 제거. #53523: 사용량 조회를 `-p`로(선택 기능) |
| OSS 사례 3 | `agy acp` | #11585: 사용량 조회 복원(수동 전용). #10885, #11535, #11894: ACP 안정화 |
| OSS 사례 4 | 미지원 | 이슈 #566만 열려 있음 |

세 사례 모두 세션 실행을 `-p`로 옮기지 않았다.

## 2. 설계가 답할 질문과 답의 자리

| 질문 | 답 |
|---|---|
| Desk 세션과 봇에서 agy의 최종 형태 | §4.1 |
| agy를 af 코딩 워커로 여는 방법 | §5 |
| H5 재개와 §D2의 격차 4건 | §6 |
| `agy -p`와 `agy usage --json` 채택 | §4.2, §7 |
| 세 프로바이더의 역할, 모델 배정과 H6, `review_floor` | §4.3, §4.4 |
| 약관 준수의 구조적 배제 | §8 |
| Class A/B와 Unship 트리거 | §9 |
| 계약과 ADR 변경 | §10 |
| 기존 후속 작업 4건 | §11 |

## 3. 선택지 비교

| 안 | 닿는 범위 | 장점 | 단점 | 요구 충족 |
|---|---|---|---|---|
| **A. 지금대로** (Desk는 `agy acp`, af는 `claude`, `codex`만) | 없음 | 코드와 계약 변경 0. 관측된 세 사례와 같은 경로 `[인계]` | agy가 af 코딩과 af 리뷰를 맡지 못한다 | **못 한다** |
| **B. 전부 `agy -p`로** | `agy_acp.rs`(7,362줄), `providers/agy.rs`, `agy_routing.rs`, ADR-0011, ADR-0024 | 실행기가 단순해진다. `--settings`로 세션 한정 설정을 줄 수 있다 | 권한 요청에 답할 길이 없어 ADR-0024의 방어 (2)와 (3)이 사라진다(`agy_acp.rs:994-1033`, `:2741-2813`가 기대는 왕복이 `-p`에는 없다). 도구가 거절돼도 종료 코드 0으로 끝날 수 있다(`native-cli-mobile-evidence.md` A3, 2026-11-22 문서 근거). af 코어의 결정(정본 `:408`)과 어긋난다. 채택 사례 0 `[인계]` | 코딩은 되지만 안전 장치를 잃는다 |
| **C. 섞어 쓰기** (세션과 봇은 `acp`, 리뷰어와 하위 에이전트는 `-p`) | C-1: `REVIEW.md`, `providers/agy.rs`. C-2: af 코어 리뷰 경로와 계약 | Desk 기능을 잃지 않는다. 리뷰어 실행기가 `claude`, `codex`의 `-p` 실행기와 모양이 같다 | 같은 실행 파일에 경로가 둘이다. af 코어에는 ACP 런처가 이미 있어 `-p` 리뷰어 실행기는 두 번째 구현이 된다. `-p`의 읽기 전용은 `--mode plan`, `--sandbox`, `--settings`의 조합에 기대는데 셋의 병합 동작이 `[미확인]`이고 실패가 조용하다. 코딩 워커는 여전히 없다 | 리뷰만 채운다 |
| **D. ACP 한 경로, 실행 주체는 둘 (확정)** | Desk: `providers/agy.rs` 두 필드, 프로브, 검사 규칙. af: 배선, 상수 전환, 리뷰어 프로필, pin. 계약: ADR-0002 C-2와 `CONTRACTS.md` 네 절 | 요구를 전부 채운다. 방어 장치(권한 왕복, OS 샌드박스, 그룹 정지)가 워커와 리뷰어에 같은 코드로 걸린다. af 코어에 병합된 런처와 가짜 상대 시험을 그대로 쓴다. Desk에 두 번째 코딩 실행기를 만들지 않는다 | 사람 측정이 선행 조건이다(M-11, M-12, M-13, R-1~R-6). 계약 개정이 두 저장소에 걸친다. macOS의 관리형 워커는 agy가 처음이라 화면의 진행 표시를 새로 확인해야 한다 `[미확인]` | **충족** |

D를 권했고 2026-12-05에 확정됐다(§17). 이유는 셋이다.

1. A는 요구를 채우지 못한다.
2. B와 C는 권한 왕복이 없는 경로에 읽기 전용이나 쓰기 범위의 보장을 맡긴다. Desk와 af 코어 둘 다 그 왕복 위에 방어를 지어 놓았다.
3. D의 새 코드는 주로 배선이다. 런처, 샌드박스 프로필, 정지 절차, 가짜 상대 시험은 af 코어에 이미 있다(`agy_launcher.rs:480-522`, 시험 `:890`, `:1158`, `:1285`).

D가 성립하지 않는 경우도 적어 둔다. M-12(정지 뒤 후손 0)나 M-13(샌드박스 아래 로그인 유지)이 실패하면 agy 코딩 워커는 열 수 없다. 그때 남는 것은 A에 프로브와 약관 검사만 더한 형태다. 리뷰어는 R-1이나 R-4가 실패하면 풀 밖으로 남는다.

## 4. 최종 형태

### 4.1 실행 경로

| 쓰임 | 실행 주체 | 호출 | 쓰기 경계 | 상태 |
|---|---|---|---|---|
| Desk 세션(대화, 세션 수준 코딩) | Desk `af-desk-server` | `agy acp --stdio --process-per-session [--sandbox] [--add-dir …]` | 권한 정책과 프로필(`providers/agy.rs:115-128`), 권한 요청 응답 | 지금 그대로 |
| Desk 봇, 룸, 하위 에이전트 | Desk | 위와 같다. 위임과 룸 전달은 턴마다 여는 loopback MCP 도구로만 받는다 | ADR-0024의 3중 방어. 하위 에이전트, 루틴, 딥 드릴은 항상 읽기 전용(ADR-0024 §2.3) | 지금 그대로 |
| af 코딩 워커 | `af` 코어 (Desk는 `af` 동사만 부른다) | `<고정 경로> acp` | OS 샌드박스(macOS Seatbelt, Linux Landlock), 권한 요청의 두 규칙 판정, 프로세스 그룹 감독 | 닫혀 있음. §5 |
| af 리뷰어 | `af` 코어 | `<고정 경로> acp` | OS 샌드박스의 리뷰어 프로필(체크아웃 읽기 전용) | 풀 밖. §6 |
| 로그인, 사용량 확인 | Desk | `agy usage --json` | 모델 호출 없음(측정 P-1로 확인) | 새로. §7 |
| 모델 목록 | Desk | `agy models` | 수동 새로 고침만(`providers/agy.rs:69`) | 지금 그대로 |

지키는 규칙:

- Desk는 af run의 워커나 리뷰어를 자기 ACP 클라이언트로 띄우지 않는다. af 코어는 Desk의 봇 턴을 돌리지 않는다. 두 ACP 클라이언트의 상수가 다른 것(`--process-per-session`, `--add-dir`, `mcpServers`)은 쓰임이 달라서다. Desk는 첨부와 라우팅 도구가 필요하고, af 워커는 제어기가 소유한 한 번의 시도다.
- Desk의 `--process-per-session`은 유지한다. af 측정 M-12가 이 플래그의 유무를 비교한다. 차이가 없다고 나오면 Desk에서도 뺀다(§9 B5).

### 4.2 `agy -p`와 보조 하위 명령

| 대상 | 결정 | 근거 |
|---|---|---|
| `agy -p`로 읽기 전용 하위 에이전트나 리뷰어를 돌린다 | **채택하지 않는다** | 권한 왕복이 없다(§3의 B). af 코어가 제어기 실행을 ACP로 정했다(정본 `:408`). 경로가 하나면 방어 코드도 하나다 |
| `agy -p`를 측정과 진단에 쓴다 | 유지(af 코어의 기존 결정) | 정본 `:408`, §33.15의 M-2, M-3, M-7 |
| `agy -p`를 이 저장소의 자체 개발 리뷰에 쓴다 | 제품 밖의 일이다. 이 설계는 바꾸지 않는다 | `AGENTS.md` 9항은 로컬 CLI 리뷰를 사람과 에이전트의 개발 절차로 둔다 |
| `agy usage --json` | **채택**(§7) | 공식 하위 명령이고 `--json`이 있다(§1.4) |
| `agy conversations clean --yes <id>` | 채택(§5 W2, §6 ②) | 공식 하위 명령이고 id 지정과 `--dry-run`이 있다(§1.4) |

### 4.3 역할, 프로바이더, 모델 배정

요구는 "역할마다 프로바이더와 모델을 사용자가 고른다"이다. 정하는 곳은 af이고, Desk는 고르는 화면과 전달만 맡는다.

| 역할 | 정하는 곳 (진실) | 지금 | agy를 넣은 뒤 `[결정 1, 2]` |
|---|---|---|---|
| af 워커 | `af start --provider`, `--model worker=…`, `--effort worker=…`. 제어 원장의 `start.requested.provider`에 남는다 | `claude`, `codex` | `--provider agy --managed`. 모델은 `--model worker=agy:<모델 id>`(예: `agy:gemini-4-neon`). `start.rs:2132`의 접두 집합에 `agy`를 더한다. `--managed` 없이 `agy`를 주면 0단계에서 거절한다 |
| af 병렬 작업의 가지 | `af run-tasks --run … --provider … --task …`. 가지마다 프로바이더를 준다(`af:crates/af-cli/src/managed.rs:85-97`) | `claude`, `codex` | `agy`를 더한다. macOS에서는 관리형 `claude`, `codex`가 안 되므로(`launcher.rs:84`, `:92`) Mac의 병렬 작업은 agy 가지만 뜬다 |
| af 리뷰어 | 프로젝트 프로필의 `execution.reviewers[]`(`provider`, `model`, `effort`). 선행 설계의 `af review set`이 개인 덮어쓰기에 쓴다 | `claude`, `codex`(`profile.rs:629`) | `agy`를 더한다. 슬롯 규칙은 §4.4 |
| PM, Orchestrator 역할 세션 | Desk 호스트 세션(계약 §18.4). 세 프로바이더 모두 가능 | 그대로 | 그대로 |
| Desk 봇과 하위 에이전트 | `provider_bindings`의 하네스와 계정, 하위 에이전트 슬롯 | agy 포함 | 그대로 |
| Desk 세션 | 세션 시작 요청의 `provider`, `model`, `effort` | agy 포함. agy의 `effort`는 거절된다(§11.3) | §11.3 |

모델을 고르는 수단:

- **Desk 세션과 봇.** ACP `session/set_config_option(configId=model)`을 먼저 쓰고, 안 되면 `session/set_model`로 간다. 응답의 현재 값이 고른 값과 다르면 실패한다(`agy_acp.rs:2815-2917`). 고른 모델이 사라져도 기본 모델로 조용히 바뀌지 않는다.
- **af 워커와 리뷰어.** af 런처의 세션 설정에는 아직 모델 칸이 없다(`af:crates/af-cli/src/agy_launcher.rs:77-88`). 정본은 ACP의 모델 지정 수단과 관측 필드를 M-11이 정한다고 적었다(`:759`). M-11 뒤에 Desk와 같은 순서(`set_config_option`, 응답 값 대조)를 런처에 넣는다 `[결정 1]`. 요청 모델과 관측 모델은 따로 기록하고(정본 `:759`), 다르면 그 시도는 실패다.
- **모델 목록.** Desk는 `agy models`의 탭 구분 출력을 읽는다(`providers/agy.rs:480-512`). 자동 갱신은 없다.

Desk가 내보이는 방식. 시작 창은 `[결정 1]`이고 나머지 셋은 `[제안]`이다:

- **시작 창.** `af_start_modal.rs`는 `af_coding_delegation`이 참인 프로바이더만 고르게 한다(`:39-49`). agy를 그 목록에 넣고, 고르면 `--managed`를 함께 보낸다. 쓸 수 없는 이유는 §7.3의 낱말로 보인다.
- **워크플로 기본값.** 이미 있는 `af.workflowDefaults[흐름]{provider, model, effort, steps{…}}`(`af_workflow_codec.rs:62-70`, `session_runner.rs:1471-1492`)에 agy 값을 그대로 담는다. 저장 구조는 바꾸지 않는다.
- **역할 배정 패널.** 프로젝트마다 한 화면에 워커, 리뷰어 슬롯, 동시 실행 수, 독립성을 한 표로 보인다. 새 저장소는 두지 않는다. 워커 줄은 `af.workflowDefaults`를, 리뷰어 줄은 `af review show`와 `af review set`을 읽고 쓴다.
- **미리 채운 조합.** "구현 agy, 리뷰 claude와 codex", "구현 claude, 리뷰 codex와 agy", "구현 codex, 리뷰 claude와 agy". 누르면 위 두 저장소에 값을 채울 뿐이다. 이것은 Class B다(§9 B6).

### 4.4 독립성: H6, `review_floor`, 프로바이더 셋

선행 설계의 용어를 그대로 쓴다. 독립 단위는 `distinct()`를 통과한 고정된 프로바이더 실행 파일 하나다.

| 규칙 | 내용 | 근거, 상태 |
|---|---|---|
| 독립 단위의 최대 수 | 2에서 3으로 는다. agy 실행 파일은 `claude`, `codex`와 경로, inode, 해시가 다르다 | `review.rs:421-445`. 코드 변경 없음 |
| H6 유지 | agy의 모델 둘, agy 계정 둘은 독립 단위 하나다. 승인 2로 세지 않는다 | `pool()`은 프로바이더당 한 명이다(`launch.rs:114-131`). 변경 없음 |
| 모델 계열 | agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다. 다른 계열의 모델 id가 요청되거나 관측되면 그 슬롯은 `unavailable`이다 | `[결정 4]`. agy의 모델 목록에 다른 회사 계열 모델이 섞일 수 있는지 `[미확인]`(측정 O-1). 섞이면 "서로 다른 실행 파일"이 "서로 다른 모델 계열"을 뜻하지 않게 된다 |
| `review_floor` | `cross_provider`는 세 단위 가운데 서로 다른 둘의 승인이다. `single`의 뜻은 선행 설계 H1 그대로다. 구독이 셋이면 강등이 필요 없다 | 선행 설계 §D1. 변경 없음 |
| 기본 슬롯 | 프로필 선언이 없고 독립 단위가 3이면, 풀 순서(`claude`, `codex`, `agy`)에서 **그 run의 워커 프로바이더를 맨 뒤로 보낸 뒤 앞의 2개**를 띄운다. 셋째 슬롯은 프로필에 적었을 때만 뜬다 | `[결정 3]`. 지금 코드는 풀 전체를 띄운다. agy를 고정하는 것만으로 리뷰 호출이 한 번 늘지 않게 하려는 것이다. 입력은 원장의 `start.requested.provider`와 pin뿐이라 같은 원장이면 같은 결과다 |
| 동시 실행 수 | 선택지가 1, 2, 3이 된다. 슬롯 수 이하에서 고른다 | 선행 설계 §D3의 `review.max_parallel` |
| 기록 | board의 `independence`는 `single`, `cross_provider` 두 값 그대로다. 슬롯 수는 `review.slots[]`의 길이로 읽는다 | 선행 설계 H2. 값 추가 없음 |

워커가 agy이고 리뷰어가 `claude`, `codex`인 조합은 리뷰어 쪽 변경 없이 성립한다. 그래서 §5(워커)와 §6(리뷰어)은 서로 기다리지 않는다.

## 5. agy 코딩 워커: 격차마다 닫는 방법과 측정

여는 형태는 관리형 ACP 워커 하나다. 측정 번호 M-n은 af 정본 §33.15의 것이다. "가짜 상대"는 셸 스크립트로 흉내 낸 ACP 상대이고 유료 호출이 없다.

| # | 격차 | 닫는 방법 | 자동 시험 (유료 호출 없음) | 사람 측정 |
|---|---|---|---|---|
| W1 | hook | agy에서는 hook을 끌 수 없다. 끄지 않고 가둔다. af가 넣는 것은 `<checkout>/.agents/hooks.json`의 `PreToolUse` 보호 둘뿐이다(`af:crates/af-install/src/agy.rs:16-21`). 사용자와 프로젝트의 hook은 agy의 자식으로 OS 샌드박스 안에서 돈다. `~/.gemini/config/**`와 `settings.json`은 쓰기 거부라 모델이 부른 명령이 hook이나 영구 승인을 바꾸지 못한다(정본 `:416`). 3단계에서는 hook이 없어도 권한 요청 응답이 같은 두 규칙을 건다(정본 `:411`) | `agy_launcher.rs:920`(두 규칙, 고정 거절 4종), `:1285`(Seatbelt 아래 보호 경로 쓰기 차단) | M-2(등록 발견), M-3(새 워크트리 경로의 trust), M-9(거부 사유가 모델에 보이는가). 추가 W-M1: 탐침 hook이 찍은 부모 프로세스 사슬이 agy 프로세스 그룹 안인가. 밖이면 샌드박스가 hook을 가두지 못하므로 워커를 열지 않는다 |
| W2 | 세션 저장 | 워커는 저장이 필요하다. 재개는 같은 시도의 `session/resume` 뒤 `session/load`이고, 다시 돌리면 시도 번호가 오른다(정본 `:417`). af는 `--continue`를 쓰지 않는다. 남는 문제는 사용자가 터미널에서 `agy -c`를 치면 af 워커의 대화가 "가장 최근 대화"로 잡히는 것이다. run이 끝 상태가 되면 그 run이 만든 대화 id만 `agy conversations clean --yes <id>`로 지운다 `[결정 1]`. 실패하면 `af doctor`에 남은 id를 보인다 | 런처의 ACP 메서드 허용 목록 시험(`--continue`, `--conversation` 인자 0). 정리 명령의 인자 조립 시험 | M-8(재개), M-11(`sessionId`가 대화 id와 같은가). 추가 W-M2: `agy conversations list`에 그 id가 보이고, `clean --dry-run <id>`가 그 하나만 고르고, `clean --yes <id>` 뒤 사라지는가 |
| W3 | 샌드박스 쓰기 범위 | 경계는 OS 백엔드다. 쓰기는 워커 작업 공간과 agy 상태 디렉터리의 열거 목록뿐이고, `.git`과 런타임 루트는 보호 루트다. 권한 요청 응답은 경계가 아니다(사용자의 agy 규칙이 이미 허용한 동작은 묻지 않는다, 정본 `:411`). agy 자체의 `--sandbox`를 겹쳐 쓸지는 M-13이 정한다(정본 `:415`). `managed.rs:891-896`의 백엔드 검사를 프로바이더의 선언(`supported_backends`)을 읽게 고친다 | `agy_launcher.rs:1285`. 목록이 비면 세션이 성립하지 않는 것이 정상이라는 시험(정본 `:416`) | M-13: 쓰기가 필요한 상태 디렉터리 열거, Seatbelt 아래 로그인 유지와 토큰 갱신의 쓰기 경로, `af continue`와 `git commit`이 막힐 때의 오류 문구 |
| W4 | 워크트리 격리 | 관리형 할당이 준 워커 작업 공간이 `session/new`의 `cwd`다. `--add-dir`와 추가 루트는 금지다(`agy_acp.rs:33-46`). 하위 에이전트가 다른 작업 공간을 요구하는 호출(`invoke_subagent`의 `Workspace`), `schedule`, `manage_task`, `BypassSandbox: true`는 권한 거절이다(정본 `:411`). 남은 일은 `managed.rs:886-890`의 "배선되지 않음"을 run 할당에 잇는 것이다 | 세션 `cwd`와 샌드박스 프로필 `cwd`가 다르면 거절(`agy_launcher.rs:496-498`). 고정 거절 4종 시험(`:920`) | M-16(하위 에이전트의 임시 워크트리 위치). 추가 W-M3: 실제 agy로 리더 체크아웃의 파일을 고치라고 시켜 Seatbelt가 막는지 확인 |
| W5 | 중단과 정지 | `af abort`의 순서는 바꾸지 않는다. macOS는 등급 D 호스트다(계약 §21). 프로세스 0은 보증하지 않고 워커 프로세스 그룹까지만 끝내며 `af abort` 출력에 `"guarantee":"best_effort"`가 붙는다. agy 워커도 이 등급 계약을 그대로 따른다. `session/cancel`은 요청일 뿐이고, 정지의 증거는 프로세스 그룹에 남은 구성원 0이다. 확인하지 못하면 `worker.exited`를 적지 않고 실패로 끝난다(정본 `:413`). Desk 봇의 `estop`은 af run을 건드리지 않는다(계약 §26.3, 변경 없음). 사람은 `af abort`로 멈춘다 | `agy_launcher.rs:1158`(시간 초과 때 그룹과 손자까지 정지, 정지를 꾸미지 않음), `:1234`(멈춘 stdin에서도 기한을 지킴) | M-12: 긴 명령과 배경 작업 도중 취소한 뒤 `ps`로 후손 0. `--process-per-session` 유무 비교 |
| W6 | 인증 | 옮기지 않는다. 호출한 사람의 HOME을 쓰는 예외(§1.3). `authenticate`, 터미널 로그인, trust 요청에는 응답하지 않고 그 시도를 끝낸다(정본 `:412`, `AcpExitKind::AuthOrTrustRefused`) | `agy_launcher.rs:1040` | M-13, M-17(미인증 오류 문구) |
| W7 | 실행 파일 고정 | pin 목록과 `af tools resolve`에 agy를 더한다(§1.3의 격차). 자동 갱신은 상수로 끈다 | 고정 시험. pin이 없으면 78 | M-1(하루 간격 해시 2회) |
| W8 | 모델과 사용량 | §4.3. 사용량은 `usd: null`로 적는다(구독은 토큰당 청구가 없다, 정본 `:759`) | 요청 모델과 관측 모델이 다르면 실패하는 가짜 상대 시험 | M-11 |

여는 순서 `[결정 1]`:

1. 사람 측정(M-1, M-2, M-3, M-8, M-9, M-11, M-12, M-13, M-14, M-16, M-17, W-M1~3)을 정본에 기록한다.
2. pin과 배선을 넣는다. 상수는 꺼진 채다.
3. M-13을 af의 실제 샌드박스 프로필로 한 번 더 잰다. 1의 M-13은 런북의 손으로 쓴 프로필로 재므로 쓰기 목록과 로그인 유지 여부를 미리 보는 데까지다. af의 프로필은 규칙이 다르므로 키체인 접근과 토큰 갱신은 이 단계에서 확정된다.
4. 마지막에 `AGY_SPAWN_ENABLED`를 켠다.

정본은 측정 기록 뒤에만 켜도록 이미 요구한다(`:409`, `:1446`). M-12나 M-13이 실패하면 2 이후를 하지 않는다.

`design/model/src/bin/abort_model.rs`는 고치지 않는다. 중단의 순서가 그대로이기 때문이다. 구현하다가 순서를 바꿔야 할 것 같으면 `AGENTS.md` 5항대로 모델을 먼저 고친다.

## 6. agy 리뷰어: H5 재개와 격차 4건

### 6.1 형태

- 실행: af의 ACP 런처를 리뷰어 프로필로 돈다. 워커와 다른 점은 셋이다. 체크아웃이 읽기 전용이다. `session/new`만 쓰고 재개하지 않는다. 읽기 종류가 아닌 권한 요청은 거절한다.
- 인증: 워커와 같은 호출자 HOME 예외를 쓴다. 격리 HOME으로 무엇도 옮기지 않는다.
- 판정 줄과 장애 분류: `claude`, `codex` 리뷰어와 같은 판정 줄 해석을 쓴다. 인증 실패는 `unavailable`이다(선행 설계 §1의 G).
- 정본의 "agy 리뷰어는 풀 밖"(`:433`, `:441`)을 "측정 R-1~R-6의 기록이 있고 kit에 기능 표지가 있으면 풀에 든다"로 고친다. 이것은 af 정본의 개정이다(§10 K11, 결정 2).

### 6.2 격차마다 닫는 방법과 측정

| # | 격차 | 닫는 방법 | 자동 시험 | 사람 측정 (손으로) |
|---|---|---|---|---|
| ① | `--no-hooks`가 없다 | 셋으로 나눠 닫는다. **(1) 부작용**: hook은 agy의 자식이라 리뷰어 프로필의 샌드박스 안에서 돈다. 쓸 수 있는 곳이 스크래치와 agy 상태 목록뿐이다. **(2) 리뷰 대상이 리뷰어를 조종하는 길**: 리뷰받는 변경이 `.agents/hooks.json`, 규칙, 스킬, `AGENTS.md`를 고쳐 리뷰어의 판단을 바꿀 수 있다. 리뷰어의 `cwd`를 체크아웃이 아니라 그 **부모 스크래치 디렉터리**로 둔다. 체크아웃은 `checkout/` 아래에서 읽을 수는 있지만 작업 공간의 뿌리가 아니라서 자동으로 읽히지 않는다 `[결정 2]`. 이 가정은 R-1과 R-2가 확인한다. **(3) 사용자 수준 hook**(`~/.gemini/config/hooks.json`): 끌 수 없다. 사용자가 직접 둔 설정이고 샌드박스가 가두므로 선언된 한계로 두고, 파일이 있는지만 `evidence.review`의 출처 칸에 적는다. `claude` 리뷰어의 "관리 정책 hook은 그대로 돈다"(`launch.rs:7-8`)와 같은 처분이다 | 리뷰어 프로필의 쓰기 거부 시험(가짜 상대가 hook 흉내로 스크래치 밖에 쓰기를 시도). `cwd`가 체크아웃이면 런처가 거절하는 시험 | **R-1**(쿼터 0): 탐침 hook을 `checkout/.agents/hooks.json`에 두고 `checkout/` 안과 부모 디렉터리에서 각각 `agy -p "/hooks"`. 부모에서 탐침 그룹이 안 보여야 한다. **R-2**(소): 부모를 `cwd`로 한 실제 세션에서 `checkout/` 안 파일을 읽게 한 뒤 탐침의 표지 파일이 없는지, `checkout/AGENTS.md`의 지시(무해한 암호 낱말)가 답에 나오지 않는지 본다. **R-3**(소): 탐침 hook의 부모 프로세스 사슬이 agy 프로세스 그룹 안인지 본다(W-M1과 같은 측정). R-1이나 R-3이 실패하면 agy 리뷰어는 풀 밖으로 남는다 |
| ② | `--no-session-persistence`가 없다 | 저장을 끌 수 없으니 영향을 없앤다. **(1)** 리뷰어는 `session/new`만 보낸다. `session/load`, `session/resume`, `--continue`, `--conversation`을 쓰지 않는다. 저장된 대화가 다음 리뷰에 들어올 길이 없다. **(2)** 판정을 받은 뒤 런처가 그 대화 id를 `agy conversations clean --yes <id>`로 지운다. 실패해도 판정은 유효하고, 남은 id는 출처 칸과 `af doctor`에 보인다. **(3)** agy가 대화 사이에 기억을 넘기는 기능을 가졌는지 `[미확인]`. 넘긴다면 워커 세션의 내용이 같은 계정의 리뷰어에 닿는다 | ACP 메서드 허용 목록 시험. 정리 실패가 판정을 바꾸지 않는 시험 | **R-4**(소): 세션 A에 무작위 낱말을 알려 주고 닫는다. 같은 HOME, 같은 `cwd`의 새 세션 B에 그 낱말을 묻는다. 답하면 끄는 설정을 찾고, 못 찾으면 풀 밖. **R-5**(0): W-M2와 같다(목록, `--dry-run`, 삭제) |
| ③ | 격리 HOME이나 샌드박스로 구독 OAuth를 건네는 길 | **건네지 않는다.** 호출한 사람의 HOME을 쓰고 샌드박스가 범위를 좁힌다. 읽기 `~/.gemini/**`, 쓰기는 M-13의 목록, 그 밖의 HOME은 보이지 않는다(§1.3). 설계하지 않는 것: 로그인 파일의 복사와 이동, 키체인 조회, 토큰을 환경 변수로 주입. 사용자가 스스로 둔 `GEMINI_API_KEY` 같은 값은 af가 읽지 않고 통과만 시킨다(`af:crates/af-host/src/agy_acp.rs:56`). 선언된 한계는 워커와 같다. agy가 로그인하려면 `~/.gemini`를 읽어야 하므로 agy의 자식 명령도 그 파일을 읽을 수 있다. 리뷰어는 실행 종류 권한을 거절하므로 이 면이 워커보다 좁다 | 환경 변수 허용 목록 시험(`agy_acp.rs:117-140`의 기존 시험을 리뷰어 프로필에 반복) | **R-6**(소): 리뷰어 프로필(Seatbelt) 아래에서 `initialize`와 `session/new`가 `authenticate` 요청 없이 되는지 본다(측정 도구 요약의 `refused_requests`에 인증 요청이 없다). 한 턴 동안 체크아웃 파일에 쓰기를 시도하게 하고, 쓰기 요청이 거절되고(`permission_requests`), `errors`가 비고, 체크아웃이 바뀌지 않았는지(`git status --short`의 변경 0) 본다. 샌드박스 거부 로그로는 판정하지 않는다. 이 macOS에서는 `log show`에 거부 줄이 나오지 않았다(U17). 파일 내용은 열지 않는다. M-13과 함께 한다. 절차는 런북의 R-6이다 |
| ④ | 사전 로그인 확인 | Desk가 `agy usage --json`으로 확인한다(§7). af는 미리 확인하지 않는다. 띄워 보고 인증이 안 되면 `unavailable`로 닫는다. 화면의 판정은 안내이고 승인의 근거는 원장의 `evidence.review`뿐이다(선행 설계 §6.1) | 가짜 `agy`의 출력 세 가지(로그인됨, 안 됨, 형식 오류)로 판정 표 시험 | **P-1, P-2**(§7.4) |

대안으로 본 것: agy 리뷰어 전용 프로필 디렉터리(`agy acp --gemini-dir <전용 경로>`)를 만들고 사용자가 거기에 한 번 로그인하는 방식. 사용자 hook, 규칙, 대화 기록이 섞이지 않아 ①의 (3)과 ②가 한 번에 닫힌다. 다만 `--login`이 `--gemini-dir`를 따르는지, 로그인이 키체인에 있으면 그 디렉터리와 무관한지 `[미확인]`이다. af 코어는 문서에 없는 `AGY_HOME`을 설정하지 않기로 했다(정본 `:671`). 그래서 지금은 권하지 않는다. R-6에서 호출자 HOME 방식이 실패할 때의 다음 후보로 둔다.

## 7. 로그인과 사용량 확인, 기능 표지

### 7.1 `agy usage --json` 프로브 `[결정 6]`

- **부르는 곳.** `AgyAdapter`의 `SetupProbe`(`providers/agy.rs:237-260`)와 `QuotaProbe`(`:270-280`, 지금은 `None`).
- **빈도.** 수동 새로 고침, 그리고 설정 상태 캐시의 300초(`setup_status.rs:18`). 배경에서 주기적으로 부르지 않는다. 계정마다 따로 센다.
- **실행.** 표준 입력을 닫고 5초 기한(`setup_status.rs:19`)으로 부른다. 환경은 세션과 같은 계정 환경과 `AGY_CLI_DISABLE_AUTO_UPDATE=true`를 쓴다.
- **판정.** 종료 코드와 출력으로 `logged_in: Some(true)`, `Some(false)`를 정한다. 기한 초과, 형식 오류, 낮은 버전은 지금과 같은 `None`("세션 시작 시 확인")이다. 로그인됨으로 올려 잡는 일은 없다.
- **출력 다루기.** 한도와 남은 양만 읽는다. 계정 식별자가 출력에 있으면 저장하지도 로그에 남기지도 않는다(`af-redact`를 거친다).
- **끄기.** `AFDESK_B_OFF=1`이면 프로브를 부르지 않고 지금 동작으로 돌아간다.

### 7.2 af 쪽

af는 네트워크에 묻는 사전 확인을 넣지 않는다. `af review show --json`(선행 설계 H4)의 agy 항목은 `credential: "unknown"`이다. Desk가 그 출력과 자기 프로브 결과를 합쳐 "쓸 수 있음"을 보인다.

### 7.3 기능 표지와의 관계

`capability_unavailable`에 `reason`(`not_built`, `unsupported_platform`, `missing_dependency`, `disabled`)을 싣는 봉투는 `origin/main`에 없다. 로컬 브랜치 `worktree-agent-ade22c360b8b5cbeb`(`8d888b6b8`)의 `docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`(`8d888b6b8`에서는 `0026`)와 `CONTRACTS.md` §28에 있다. 아래는 그 ADR이 병합된다는 전제의 `[제안]`이다.

| 표지 id | `available` | `unsupported_platform` | `missing_dependency` | `disabled` | `not_built` |
|---|---|---|---|---|---|
| `providers.agy.usage_probe` | agy가 있고 버전이 하한 이상 | 없음 | agy 없음, 버전이 하한 미만 | `AFDESK_B_OFF=1`, 사용자가 agy를 끔 | 이 판의 서버에 프로브가 없음 |
| `af.worker.agy` | kit에 agy 워커 표지가 있고 OS 백엔드가 있음 | macOS Seatbelt도 Linux Landlock ABI 6 이상도 아님 | agy가 고정되지 않음, kit에 표지 없음 | 사용자가 agy를 끔 | kit의 빌드 상수가 꺼져 있음 |
| `af.reviewer.agy` | kit에 agy 리뷰어 표지가 있고 백엔드가 있음 | 위와 같음 | 위와 같음 | 위와 같음 | 위와 같음 |

- **로그인 상태는 표지가 아니다.** 표지는 "이 판이 할 수 있는가"이고(ADR-0027 §2.3), 로그인은 설정 상태(`SetupCheck.logged_in`)다. 섞지 않는다.
- 선행 설계 §6.1의 리뷰어 사유 낱말은 이렇게 옮긴다. `no_launcher`는 `not_built`, `no_backend`는 `unsupported_platform`, `not_pinned`는 `missing_dependency`, `disabled`는 `disabled`. `no_credential`, `logged_out`, `unknown`은 설정 상태에 남긴다.
- ADR-0027의 관문은 경로와 메서드만 본다. 요청 본문의 프로바이더에 따라 갈리는 거절(`POST /api/af/start`의 `provider: agy`)은 핸들러가 같은 `unavailable_response()`를 부른다(ADR-0027 §2.1). 지금의 `unsupported_af_coding_provider`(`cli.rs:839-847`)를 그 응답으로 바꾼다.
- ADR-0027이 병합되지 않으면 표는 버리고, 지금의 오류 코드와 `SetupCheck`만 쓴다.
- **2026-12-06 갱신:** ADR-0027이 `origin/main`에 병합돼 K14를 `docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md` §2.4·§3에 반영했다. 반영 시 ADR-0027 §2.3과 `CONTRACTS.md` §28("두 표지는 서로의 값을 읽거나 섞지 않는다")에 맞춰 위 `[제안]` 표의 kit 조건(`afdesk/7`·`afdesk/8`·kit 빌드 상수)은 `af` 층에 남기고 Desk 표지는 서버·호스트 수준 조건(배선, OS 백엔드, 호스트 `tools.lock.json` 고정, 사용자 끄기)만으로 확정했다.

### 7.4 측정 (사람이 손으로)

| # | 절차 | 보는 것 |
|---|---|---|
| P-1 | 로그인된 상태에서 `AGY_CLI_DISABLE_AUTO_UPDATE=true agy usage --json </dev/null`을 1분 안에 두 번 | 종료 코드, 걸린 시간, 최상위 키 이름(값과 계정 식별자는 기록하지 않는다), 두 번의 한도 수치가 같은가(호출이 한도를 쓰지 않는가), 디스크에 새로 생긴 파일 |
| P-2 | 빈 임시 디렉터리를 HOME으로 주고 같은 명령을 20초 기한으로 | 로그인 안 됨을 어떻게 알리는가(종료 코드, 출력), 브라우저를 열거나 멈추는가. 여기서 "로그인됨"이 나오면 로그인이 HOME과 무관하게(키체인에) 있다는 뜻이고 ③의 근거가 된다 |
| P-3 | Desk의 격리 계정 프로필 환경(`AGY_HOME`, 파일 저장 강제)에서 P-1을 반복 | 계정마다 다른 결과가 나오는가 |

하한 버전은 `[인계]`의 1.5.22를 출발값으로 두고 P-1의 결과로 고친다.

## 8. 약관 준수: 구조로 막고 검사로 확인한다

ADR-0023의 원칙대로 결정적 규칙은 코드, CI, 원장이 강제한다. 아래 불변식마다 "어디서 막는가"와 "무엇으로 확인하는가"를 적는다. 검사 규칙은 `.agent-flow/arch-rules.toml`의 `check_adapter` 형식(명령, 양성과 음성 픽스처)을 따르고 `tools/check-adr-ci.sh` 9단계에서 돈다.

| # | 불변식 (약관 조항) | 구조 | 검사 |
|---|---|---|---|
| T1 | 토큰과 로그인 파일을 읽지도 옮기지도 복사하지도 않는다 (a) | Desk는 agy 디렉터리에 `exists()`만 부른다(`agy_account.rs:24-26`). 자식에 넘기는 환경은 닫힌 목록이다(`agy_acp.rs:38-46`). af는 허용 목록 환경만 넘긴다(`af:crates/af-host/src/agy_acp.rs:117-140`) | 새 규칙 `agy-no-credential-io` `[제안]`: `server-rs/crates/**`에서 `.gemini`나 `antigravity-cli`가 든 경로에 파일 읽기, 복사, 이름 바꾸기 호출이 있으면 실패. 키체인 조회 API와 `security` 명령 호출도 실패. 허용 목록은 `is_agy_dir_initialized` 하나. 기존 시험 `agy_acp.rs:3293`(환경 제거와 `AGY_HOME` 보존) |
| T2 | 수정하지 않은 실행 파일을 공식 인터페이스로만 부른다 (b) | agy를 띄우는 argv를 한 곳에서만 만든다(§11.2로 중복을 지운 뒤). 하위 명령은 `acp`, `usage`, `models`, `conversations`, `--version`으로 닫는다. Google의 엔드포인트를 Desk가 직접 부르지 않는다 | 새 규칙 `agy-argv-allowlist` `[제안]`: agy 실행 파일을 띄우는 곳이 허용된 모듈 밖에 있으면 실패. 금지 플래그가 소스에 있으면 실패: `--dangerously-skip-permissions`, `--override_user_agent_name`, `--cloud_code_endpoint`, `--use_stubby_auth`, `--worker`, `--remote-agent`, `--remote-control`, `--json-schema`. af는 kit CI의 금지 플래그 시험이 이미 있다(`af:crates/af-host/src/agy_acp.rs:33-46`, `:83-113`) |
| T3 | agy를 모델 프록시로 쓰지 않는다 (b) | agy 턴의 응답 글로 위임이나 다음 봇을 정하지 않는다. 결정은 MCP 도구 호출로만 받는다(ADR-0011). 한 번 묻고 글만 받는 호출은 agy에 없다(예외: ADR-0028 §2.7). Desk의 HTTP API와 `/mcp`는 agy를 "프롬프트를 넣으면 글이 나오는 모델"로 밖에 내주지 않는다. af는 핵심 도구를 끄지 않고 `--json-schema`를 쓰지 않는다(정본 `:671`) | `tests/provider_conformance.rs`에 줄을 더한다 `[제안]`: agy의 `text_only_one_shot`이 거짓이고, agy 응답에 태그가 있어도 위임과 전달이 일어나지 않는다. 새 규칙 `agy-no-text-driven-loop` `[제안]`: `parse_subagent_plan`, `parse_room_response`를 부르는 곳이 agy 분기에 닿으면 실패 |
| T4 | 한 사람의 구독을 여러 사람에게 내주지 않는다 (c) | (1) 구독 봇의 채널 바인딩은 소유자 전용(§1.2). (2) 실행 시점에도 본다 `[결정 5]`: 턴을 시작한 쪽이 소유자가 아니면 구독 로그인 계정으로 풀리지 않고 `subscription_owner_only_required`로 끝난다. 대상은 채널로 들어온 다른 사람의 메시지와 소유자 승인이 없는 외부 이벤트다. (3) 원격과 모바일: LAN 비밀번호 방식은 꺼져 있고, 헤드리스 호스트의 진입은 소유자가 짝지은 기기 세션뿐이다(계약 §7.6). 초대나 팀 공유 기능을 구독 프로바이더에 잇지 않는다. (4) 같은 프로바이더의 계정 사이 자동 전환을 하지 않는다. (5) af: agy 실행은 호출한 사람의 로그인만 쓰고 주체가 `ci`면 거절한다(정본 `:671`의 규범 줄을 코드 검사로) | DB 시험(이미 있음). 실행 시점 시험 `[결정 5]`: 소유자가 아닌 발신자의 채널 메시지가 agy 구독 봇을 깨우지 못한다. 사용량 원장에 시작한 쪽의 종류를 적고 `[제안]`, "agy 구독 행 가운데 소유자가 아닌 것 0건"을 시험으로 고정한다. 자동 전환 금지: 한도 오류 뒤 다른 agy 계정으로 다시 시도하지 않는다는 시험 |
| T5 | 자동 호출을 묶는다 | `agy usage`는 수동과 300초 캐시(§7.1). 모델 목록은 수동. 자동 갱신은 상수로 끈다(`agy_acp.rs:46`) | 프로브가 캐시 수명 안에서 한 번만 실행된다는 시험(가짜 `agy`의 호출 횟수 파일) |
| T6 | 정체를 속이지 않는다 | `clientInfo`는 `agentflow-desk`(`agy_acp.rs:51-53`), af는 `agentflow` | 상수 시험. `--override_user_agent_name` 금지(T2) |

한계도 적는다. 소유자가 짝지은 기기나 사설망을 다른 사람에게 넘기는 것은 코드가 알 수 없다. 이 부분은 짝짓기 화면의 문구로 알리는 데 그친다. Desk에 여러 사용자 계정 모델이 없다는 것은 계약 §7.6의 진입 표에서 읽은 것이고 코드 전체를 훑어 확인하지는 않았다 `[미확인]`.

## 9. Class A/B와 Unship 트리거

ADR-0002 §2.3의 구분이다. Desk 쪽 B는 `AFDESK_B_OFF=1`로 꺼진다. af 쪽은 af의 부류 규칙(`IMPLEMENTER-GUIDE.md` §3의 14)을 따른다.

**Class A (영구).** 모델이나 CLI가 좋아져도 그대로 둔다.

| 대상 | 위치 |
|---|---|
| ADR-0024의 권한 해석, 3중 방어, 작업 폴더 격리, 단일 쓰기 잠금 | `providers/agy.rs:115-128`, `agy_acp.rs:945-1057`, `:2741-2813` (ADR-0024 §4가 이미 A로 분류) |
| 닫힌 argv와 환경 목록, 정직한 `clientInfo` (T1, T2, T6) | `agy_acp.rs:36-53`, 새 검사 규칙 |
| 응답 글로 실행을 정하지 않는 규칙 (T3) | ADR-0011, `agy_routing.rs` |
| 구독 프로바이더의 소유자 전용 실행 (T4) | `server-rs/crates/af-desk-db-bots/src/write_bots.rs:1455-1486`, 실행 시점 검사 |
| af의 OS 샌드박스 프로필, 호출자 HOME의 열거 집합, 그룹 정지, 빌드 게이트 | af 코어 (정본 §8.1) |
| 기능 표지의 관문과 거절 응답 | ADR-0027 §3 (병합되면) |

**Class B (지울 수 있음).**

| # | 대상 | 꺼졌을 때 | Unship 트리거 |
|---|---|---|---|
| B1 | 리뷰어의 "부모 디렉터리 `cwd`" 배치 (§6 ①의 2) | agy 리뷰어가 풀 밖으로 나간다(닫는 쪽) | agy에 hook, 규칙, 스킬, MCP를 끄는 플래그가 생기고 측정으로 확인되면 그 플래그로 바꾼다 |
| B2 | 끝난 뒤 `agy conversations clean` 정리 (§5 W2, §6 ②) | 대화가 남는다. 판정과 완료에는 영향 없음 | `agy acp`에 저장을 끄는 플래그가 생기면 지운다 |
| B3 | `agy usage --json` 출력 해석 (§7.1) | `logged_in: None`으로 돌아간다 | agy가 인증 상태를 문서화된 방식(ACP `initialize`의 필드나 전용 상태 명령)으로 알리면 바꾼다. 또는 출력 형식이 두 번 연속 깨지면 다시 본다 |
| B4 | agy 오류 글의 문구 분류 (`agy_acp.rs:380-422`, 기존) | 분류가 일반 실패로 뭉친다 | ACP가 구조화된 오류 코드를 주면(M-11, M-17) 지운다 |
| B5 | Desk의 `--process-per-session` | 한 프로세스가 세션을 맡는다 | M-12에서 유무에 따른 후손 정리 차이가 없으면 뺀다 |
| B6 | 역할 배정의 미리 채운 조합 (§4.3) | 조합 버튼이 사라진다. 직접 고르기는 남는다 | 정기 점검(ADR-0023 §2.5)마다 지난 30일에 시작한 run 가운데 미리 채운 조합을 고치지 않고 그대로 쓴 비율을 잰다(조합 id는 D-O1, D-O2가 시작 기록에 남긴다). 이 비율이 10% 미만이면 지운다. af가 배정 권고를 스스로 내면 비율과 상관없이 지운다 |
| B7 | 리뷰어 모델의 `gemini-` 접두 제한 (§4.4) | agy 리뷰어가 풀 밖으로 나간다(닫는 쪽) | ACP가 모델의 계열을 알려 주면 그 값으로 독립성을 계산한다 |
| B8 | 워커 프로바이더를 뒤로 보내는 기본 슬롯 순서 (§4.4) | 풀 순서 그대로 앞의 2개 | R 계열 측정이나 30일 사용 자료에서 슬롯 순서에 따른 리뷰 품질 차이가 기준 안이면(슬롯별 `request-changes` 비율의 차이가 5%p 미만이고, 승인 뒤 다시 연 run 수의 차이가 ±1 이내) 기본 순서를 지우고, 풀 안의 프로바이더를 run마다 돌려 쓰는 순서(round-robin)로 바꾼다 |

트리거와 보류 항목은 새 ADR에 옮겨 적는다(§10 K9). ADR-0023 §2.5의 정기 점검(3~6개월, 주요 모델이나 CLI 출시)에 이 표를 더한다.

## 10. 계약과 ADR 변경: 확정 문구

> **2026-12-22: 작업자 부분은 대체됐다.** K1, K2, K3a, K4, K5, K10, K15와 `afdesk/7`은 쓰지 않는다. [`CONTRACTS.md`](../CONTRACTS.md) §53.9의 교체 표가 대신한다. 이유는 세 이름의 새 목록이 다음 프로바이더에서 또 막기 때문이다([`ADR-0039`](../../../docs/adr/0039-provider-neutral-coding-workers.md) §7.2). 리뷰어 부분 K3b, K7은 그대로다. 아래 원문은 기록으로 남긴다.

2026-12-05 결정(§17)으로 아래 문구가 확정됐다. 구현자는 "원문"을 찾아 "교체문"으로 바꾼다. 원문과 교체문은 파일에 있는 글자 그대로다(표 안의 `\|` 포함).

- 줄 번호는 `origin/main` `2eb90c729` 기준이다. `origin/main`은 2026-12-05 하루에도 여러 번 움직였다. 원문이 한 글자라도 다르면 바꾸지 말고 멈춰서 묻는다(`AGENTS.md` 3항).
- 능력 표지 번호는 agy 관리형 워커가 `afdesk/7`, agy 리뷰어가 `afdesk/8`이다. `afdesk/6`은 병렬 리뷰가 쓴다(`CONTRACTS.md:825`).
- 새 ADR 번호는 `0028`이다. `origin/main`의 마지막 번호는 `0025`이고, `0026`은 갤러리용으로 예약돼 있으며, `0027`은 병합되지 않은 브랜치 `worktree-agent-ade22c360b8b5cbeb`가 `docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`로 쓰고 있다. 병합 시점에 `0028`이 차 있으면 다음 빈 번호를 쓴다.

반영 시점은 셋으로 나뉜다.

| 묶음 | 항목 | 반영 조건 | 슬라이스 |
|---|---|---|---|
| 바로 | K6, K9, K12, K13 | 없음 | D-C0a(K6, K9), D-DOC(K12, K13) |
| 워커 측정 뒤 | K1, K2, K3a, K4, K5, K10, K15 | M-12와 M-13이 통과한다. 실패하면 반영하지 않는다 | D-C0b |
| 리뷰어 측정 뒤 | K3b, K7 | R-1~R-6이 통과한다. 실패하면 반영하지 않는다 | A-R2와 같은 때 |
| 변경 없음 | K8 | | |
| 반영 완료 (2026-12-06) | K14 | ADR-0027이 병합된다 (충족) | K14 |
| 다른 저장소 | K11 | 그 저장소의 설계 개정 절차 | A-W0, A-R0 |

K15는 결정 당시의 목록(§16)에 없었다. r2에서 `CONTRACTS.md` §18.1과 ADR-0002 C-3이 "`claude | codex` 코딩 워커 스코프"를 따로 적고 있는 것을 확인해 더했다. 결정 1의 귀결이지만 승인받은 목록 밖이므로 D-C0b의 PR에서 사람이 한 번 더 확인한다.

### K1. `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` §1 표의 C-2 행 (`:16`)

둘째 칸의 첫 문장. 원문:

```text
`af` 코딩 워커(`af start --provider`, `tools.lock.json`)는 **`claude \| codex` 2종**으로 확정한다.
```

교체문:

```text
`af` 코딩 워커(`af start --provider`, `tools.lock.json`)는 **`claude \| codex \| agy` 3종**으로 확정한다. `agy`는 `af`가 소유한 관리형 ACP 워커(`--managed`)로만 돌고, kit에 능력 표지 `afdesk/7`이 있는 저장소에서만 시작된다.
```

둘째 칸의 둘째 문장: 비-af 전용 프로바이더 목록의 첫 항목 `` `agy`/ ``(백틱 두 개와 빗금까지 여섯 글자)를 지운다. 나머지는 그대로 둔다.

셋째 칸. 원문:

```text
**현 계약 유지** (`CONTRACTS.md` §3.4, §14)
```

교체문:

```text
**계약 개정 2026-12-05** (`CONTRACTS.md` §3.4, §14, §18.1, §26.2, §26.6)
```

넷째 칸. 원문:

```text
ACP/MCP 지원 여부만으로 `unscoped` 프로바이더를 `af` 코딩 워커로 승격하지 않는다.
```

교체문:

```text
ACP/MCP 지원 여부만으로 `unscoped` 프로바이더를 `af` 코딩 워커로 승격하지 않는다. `agy`의 승격 근거는 ACP 지원이 아니라 `af` 코어의 OS 샌드박스, 프로세스 그룹 감독, `af` 정본 §33.15의 측정 기록이다(ADR-0028).
```

### K2. `design/SPEC/CONTRACTS.md` §3.4 (`:179`, `:185`, `:186`)

사용법 첫 줄(`:179`). 원문:

```text
af start … [--request-id <uuid>] [--origin <origin>] [--title <글>] [--provider claude|codex]
```

교체문:

```text
af start … [--request-id <uuid>] [--origin <origin>] [--title <글>] [--provider claude|codex|agy]
```

첫 항목(`:185`). 원문:

```text
- `--provider`는 `claude | codex` 2종으로 고정한다(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` C-2).
```

교체문:

```text
- `--provider`는 `claude | codex | agy` 3종으로 고정한다(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` C-2). `agy`는 `--managed`와 함께만 받는다. `--managed` 없이 주면 0단계에서 종료 코드 `2`(`provider_requires_managed`)로 끝나고 제어·run 원장에 아무것도 적지 않는다. `agy`로 시작하려면 대상 저장소 kit에 능력 표지 `afdesk/7`이 있어야 한다(§14). 없으면 §25.4의 표를 따르고, 거부되면 아무것도 적지 않는다.
```

둘째 항목(`:186`)의 끝 문장. 원문:

```text
`orchestrate@1` 조합 또는 `--model worker=...`에는 `--managed`(Linux Landlock ABI >= 6 호스트)가 필요하다.
```

교체문:

```text
`orchestrate@1` 조합 또는 `--model worker=...`에는 `--managed`가 필요하다. `--managed`가 요구하는 호스트는 프로바이더마다 다르다: `claude`, `codex`는 Linux Landlock ABI >= 6, `agy`는 macOS Seatbelt 또는 Linux Landlock ABI >= 6. 관리형 워커 모델의 `provider:` 접두는 `claude`, `codex`, `agy`를 받는다(예: `--model worker=agy:<모델 id>`).
```

### K3a. `design/SPEC/CONTRACTS.md` §14, 워커 부분 (`:814`, `:820`, `:825`, `:827` 뒤)

`tools.lock.json` 예시의 둘째 줄(`:814`). 원문:

```text
 "providers":{"claude":{"path":"/abs/claude","sha256":"…"},"codex":{"path":"/abs/codex","sha256":"…"}},
```

교체문:

```text
 "providers":{"claude":{"path":"/abs/claude","sha256":"…"},"codex":{"path":"/abs/codex","sha256":"…"},"agy":{"path":"/abs/agy","sha256":"…"}},
```

만드는 동사(`:820`). 원문:

```text
- 만드는 것은 `af tools resolve [--af <경로>] [--claude <경로>] [--codex <경로>]`다(사람이 부른다. **M0에 들어간다**). 찾는 순서: 인자 → 지금 `PATH` → `getpwuid`의 로그인 셸로 `-lc 'command -v <이름>'`. 못 찾은 항목은 비우고 종료 코드 2.
```

교체문:

```text
- 만드는 것은 `af tools resolve [--af <경로>] [--claude <경로>] [--codex <경로>] [--agy <경로>]`다(사람이 부른다. **M0에 들어간다**. `--agy`와 `providers.agy`는 `afdesk/7`). 찾는 순서: 인자 → 지금 `PATH` → `getpwuid`의 로그인 셸로 `-lc 'command -v <이름>'`. 못 찾은 항목은 비우고 종료 코드 2. `agy`는 선택 항목이다. 못 찾으면 비우되 그것만으로 종료 코드 2가 되지 않고, `agy`를 쓰는 동사만 78로 끝난다.
```

기능 표지 문장(`:825`). 원문(문장의 한 부분):

```text
§19의 `review` 필드). 판 번호로는 가릴 수 없다
```

교체문:

```text
§19의 `review` 필드), `afdesk/7`(agy 관리형 워커: §3.4의 `--provider agy`, 이 절의 `providers.agy`와 `af tools resolve --agy`). 판 번호로는 가릴 수 없다
```

`:827`의 "**`afdesk/6`이 필요한 곳.**" 항목 바로 뒤에 새 항목을 더한다. 삽입문:

```text
  - **`afdesk/7`이 필요한 곳.** `af start --provider agy`는 대상 저장소 kit에 `afdesk/7`이 없으면 §25.4의 표를 따른다(끝나지 않은 run이 없으면 올리고, 있으면 78 `kit_upgrade_blocked`, 기계 층이나 relay 대상이 `afdesk/7`을 모르면 78 `kit_too_old`). 거부되면 아무것도 쓰지 않는다. `afdesk/7`이 있는 kit는 `af` 정본 §33.15의 M-11·M-12·M-13 기록 뒤에 빌드 상수가 켜진 판이다.
```

### K3b. `design/SPEC/CONTRACTS.md` §14, 리뷰어 부분 (K3a 반영 뒤)

K3a가 넣은 문장의 한 부분. 원문:

```text
`af tools resolve --agy`). 판 번호로는 가릴 수 없다
```

교체문:

```text
`af tools resolve --agy`), `afdesk/8`(agy 리뷰어: 프로필 `execution.reviewers[].provider`의 `agy`, §4.4 영수증의 `provider: agy`). 판 번호로는 가릴 수 없다
```

K3a가 넣은 "**`afdesk/7`이 필요한 곳.**" 항목 바로 뒤에 더한다. 삽입문:

```text
  - **`afdesk/8`이 필요한 곳.** `af review set --slot agy…`는 relay 대상에 `afdesk/8`이 없으면 78(`kit_too_old`)로 끝나고 아무것도 쓰지 않는다(옛 kit는 프로필의 `provider: agy`를 모르는 값으로 거부한다). agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다. 다른 계열의 모델 id가 요청되거나 관측되면 그 슬롯은 `unavailable`이다. 프로필에 리뷰어 선언이 없고 독립 단위가 셋이면 그 run의 워커 프로바이더를 맨 뒤로 보낸 순서에서 앞의 둘만 띄운다.
```

### K4. `design/SPEC/CONTRACTS.md` §26.2 (`:1283`)

같은 줄 안의 두 곳이다. 원문 1:

```text
`af start --composition <name> [--provider claude|codex]
```

교체문 1:

```text
`af start --composition <name> [--provider claude|codex|agy]
```

원문 2:

```text
`--provider`는 `claude | codex` 한정(ADR-0002 C-2)
```

교체문 2:

```text
`--provider`는 `claude | codex | agy` 한정(ADR-0002 C-2, `agy`는 `--managed` 필수)
```

### K5. `design/SPEC/CONTRACTS.md` §26.6 (`:1332`)

원문:

```text
`af` 코딩 위임 `--provider`는 계속 `claude | codex`로 제한하고(`C-2`)
```

교체문:

```text
`af` 코딩 위임 `--provider`는 `claude | codex | agy`로 제한하고(`C-2`)
```

### K6. `design/SPEC/CONTRACTS.md` 새 절 §26.7

§26.6의 마지막 항목(`:1340`) 뒤, 구분선 `---`(`:1342`) 앞에 더한다. 삽입문:

```text
### 26.7 구독 로그인 프로바이더의 소유자 전용 실행 (약관 경계, ADR-0028)

- **소유자 전용.** 구독 로그인으로 도는 프로바이더 턴은 이 Desk 설치의 소유자가 시작한 요청에서만 실행한다. 소유자가 아닌 발신자의 채널 메시지와 소유자 승인이 없는 외부 이벤트는 그 턴을 시작하지 못한다. 거절 코드는 `subscription_owner_only_required`이고 프로바이더를 띄우기 전에 거절한다.
- **공유 기능의 범위.** 한 사용자의 구독을 여러 사용자에게 내보내는 기능(초대, 팀 공유, 공용 호스트의 대리 실행)은 API 키 인증 바인딩에서만 켠다.
- **계정 전환.** 같은 프로바이더의 계정 사이 자동 전환을 하지 않는다. 한도 오류나 인증 오류 뒤에 다른 계정으로 다시 시도하지 않는다. 계정은 사용자가 고른 것만 쓴다.
- **실행 방식 (`agy`).** `agy` 실행 파일은 수정하지 않고 공식 인터페이스로만 부른다. `agy`의 로그인 파일, 키체인 항목, 토큰을 읽거나 옮기거나 복사하지 않는다. `agy`를 도구 없는 모델로 부려 응답 글을 다음 실행으로 해석하는 경로를 두지 않는다. `claude`, `codex`의 응답 태그 경로(`BotRouting::ResponseTags`, ADR-0011)는 이 항목의 대상이 아니다.
- **범위.** 이 절은 Desk가 띄우는 프로바이더 턴(세션, 봇, 룸)에만 적용한다. `af` 코딩 워커와 리뷰어의 실행과 호출자 규칙(§3.4, §5.3)은 이 절로 바뀌지 않는다. 소유자 전용, 공유 기능의 범위, 계정 전환은 `agy`만이 아니라 `authMode: "host_cli_login"`으로 도는 프로바이더 전부에 적용하고, 실행 방식은 `agy`에만 적용한다(사람 결정 5, 설계 노트 §8의 T3). 이 절은 영구 코어(Class A)다.
```

`CONTRACTS.md`의 "변경 기록" 절 맨 끝에 더한다(D-C0a). 삽입문:

```text
### 2026-12-05, 설계 결정 (구독 로그인 프로바이더의 소유자 전용 실행, ADR-0028, 사람 결정 5, 이슈 번호는 PR 발행 시 연결)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7을 더했다: Desk가 띄우는 구독 로그인 프로바이더 턴은 소유자가 시작한 요청에서만 실행하고, 계정 자동 전환을 하지 않는다. `agy`는 실행 파일을 공식 인터페이스로만 부르고 자격 증명을 읽지 않으며 응답 글로 다음 실행을 정하지 않는다. 실행 방식을 `agy`로 한정하고 `af` 워커 규칙(§3.4, §5.3)을 범위에서 뺀 것은 결정 5 범위 정합이다(`claude`, `codex`는 응답 태그 경로로 돈다, ADR-0011) | Antigravity 추가 약관 6절이 금지한 이용권 공유, 자격 증명의 런타임 밖 사용, 모델 프록시를 코드와 시험으로 확인할 수 있는 계약으로 두기 위함(`SPEC/notes/agy-integration-tos-2026-12.md` §8) | `server-rs/crates/af-desk-server`, `server-rs/crates/af-desk-db` |
```

D-C0b의 PR은 같은 절에 아래를 더한다. 삽입문:

```text
### 2026-12-05, 설계 변경 (agy 관리형 코딩 워커, `afdesk/7`, ADR-0002 C-2 개정, 사람 결정 1, 이슈 번호는 PR 발행 시 연결)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §3.4, §26.2, §26.6의 `--provider`를 `claude \| codex \| agy`로 넓혔다. `agy`는 `--managed` 필수이고 없으면 `2`(`provider_requires_managed`)다 | 사용자가 세 프로바이더를 같은 급으로 쓰고 `agy`도 코딩을 맡는다는 요구(`SPEC/notes/agy-integration-tos-2026-12.md` §0). 결속 세션 방식의 agy 워커는 `af` 정본의 소유자 결정으로 닫혀 있어 관리형으로만 연다 | agentFlow A-W1~A-W3, `server-rs/crates/af-desk-server` |
| 2 | §14에 `providers.agy`, `af tools resolve --agy`, 능력 표지 `afdesk/7`과 그것이 필요한 곳을 더했다 | agy 실행 파일을 고정하고, 측정 기록이 없는 kit에서 agy 워커가 시작되지 않게 하기 위함 | agentFlow A-W1, A-W3 |
| 3 | §18.1의 "코딩 워커 스코프"를 §3.4를 가리키게 고쳤다 | §3.4와 어긋나지 않게 하기 위함. macOS의 종료 보장(프로세스 그룹까지, §21 등급 D)은 바꾸지 않았다 | 없음 (문구) |
```

### K7. `design/SPEC/CONTRACTS.md` §4.4, §4.5 (`:366`, `:388`)

§4.4의 영수증 문장(`:366`). 원문:

```text
(그 슬롯의 프로바이더 이름, `claude`·`codex`)
```

교체문:

```text
(그 슬롯의 프로바이더 이름, `claude`·`codex`, `afdesk/8`부터 `agy`)
```

§4.5의 채택 순서 문장(`:388`). 원문:

```text
그래서 `review.max_parallel`이 1이든 2든, 어느 슬롯이 먼저 끝나든 원장의 레코드는 종류, 순서, 내용이 같다.
```

교체문:

```text
그래서 `review.max_parallel`이 1이든 2든 3이든, 어느 슬롯이 먼저 끝나든 원장의 레코드는 종류, 순서, 내용이 같다.
```

§19의 `review` 필드는 바꾸지 않는다. `slots`는 배열이고 `independence`는 `single`, `cross_provider` 두 값 그대로다.

### K8. `design/SPEC/CONTRACTS.md` §26.3

변경 없음. Desk 봇의 `estop`은 af run을 멈추지 않는다는 규칙이 agy 워커에도 그대로 적용된다.

### K9. 새 파일 `docs/adr/0028-agy-first-class-provider-and-terms-boundary.md`

머리와 결정 절의 확정 문구:

```text
# ADR-0028: agy 1급 프로바이더 편입과 약관 경계

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05
- **적용 범위**: `server-rs` (`af-desk-server`, `af-desk-db`), GPUI·Web의 시작 창과 리뷰 패널, `af` 코어와의 계약(`CONTRACTS.md` §3.4, §14, §18.1, §26.2, §26.6, §26.7)
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0011`](0011-agy-routing-through-per-turn-desk-mcp-tools.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0024`](0024-scoped-bot-workspace-write.md)
- **설계 근거**: `design/SPEC/notes/agy-integration-tos-2026-12.md` (결정 기록 §17)

**결정 한 줄:** `agy`를 `claude`, `codex`와 같은 급의 프로바이더로 두고 코딩 워커, 리뷰어, 봇, 세션에 쓰되, 모든 에이전트 실행은 수정하지 않은 `agy acp` 한 경로로 하고, 약관이 금지한 자격 증명의 런타임 밖 사용, 모델 프록시, 이용권 공유는 코드와 CI 검사로 막는다.

---

## 1. 배경 및 문제

- Antigravity 추가 약관 6절은 수정하지 않은 하네스를 지원 인터페이스(ACP로 씌운 UI, 다른 하네스의 도구나 하위 에이전트 호출, 헤드리스 모드)로 실행하는 것을 허용하고, 자격 증명을 런타임 밖에서 쓰는 것, 모델 프록시로 쓰는 것, 개인 이용권을 여러 사용자가 나눠 쓰는 것을 금지한다(2026-12-05 조회).
- 사용자는 `claude`, `codex`, `agy` 셋을 같은 급으로 쓰고 역할마다 프로바이더와 모델을 고르기를 요구했다. 이전 계약은 `af` 코딩 워커와 리뷰어를 `claude`, `codex`로 닫았다(ADR-0002 C-2).
- `agy`에는 hook과 세션 저장을 끄는 플래그가 없고, 로그인은 키체인이나 HOME 아래 파일에 있어 새 HOME으로 옮길 수 없다.

## 2. 핵심 결정

### 2.1 실행 경로 (`Class A`)

1. `agy`의 에이전트 실행은 `agy acp` 하나다. Desk 세션과 봇은 `af-desk-server`의 ACP 클라이언트가, `af` 코딩 워커와 리뷰어는 `af` 코어의 관리형 ACP 런처가 띄운다. Desk는 `af` run의 워커나 리뷰어를 직접 띄우지 않는다.
2. `agy -p`는 제품의 에이전트 실행에 쓰지 않는다. 권한 요청에 답할 길이 없어 ADR-0024의 방어를 걸 수 없기 때문이다.
3. 로그인과 사용량 확인은 `agy usage --json`으로 한다. 수동 새로 고침과 300초 캐시로만 부른다. 이 해석기는 `Class B`다.

### 2.2 개방 조건

1. `af` 코딩 워커: `af start --provider agy --managed`로만 연다. `af` 정본 §33.15의 M-11·M-12·M-13 기록과 kit 능력 표지 `afdesk/7`이 조건이다.
2. `af` 리뷰어: ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출한 사람의 HOME을 그대로 쓰는 예외로 넣는다. 설계 근거 문서의 측정 R-1~R-6 기록과 `afdesk/8`이 조건이다. 그 전에는 풀 밖이다.
3. 인증은 옮기지 않는다. 격리 HOME으로 로그인 파일이나 토큰을 복사하는 길을 두지 않는다.

### 2.3 독립성과 배정

1. 같은 프로바이더의 모델 둘, 계정 둘은 독립 리뷰어 하나다. agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다.
2. 프로필에 리뷰어 선언이 없고 독립 단위가 셋이면, 그 run의 워커 프로바이더를 맨 뒤로 보낸 순서에서 앞의 둘만 띄운다.
3. 역할마다의 프로바이더와 모델은 `af`가 정한다(`af start --provider`·`--model`, 프로필의 `execution.reviewers`). Desk는 고르는 화면과 전달만 맡는다.

### 2.4 약관 불변식 (`Class A`)

아래 표는 설계 근거 문서 §8의 T1~T6에서 옮겼다. 표 안의 절 번호와 `[제안]`, `[결정 n]`, `[미확인]` 표시는 그 문서의 것이다. 구독 로그인 프로바이더의 소유자 전용 실행과 계정 자동 전환 금지는 `CONTRACTS.md` §26.7이 정본이다. §26.7은 Desk가 띄우는 턴에만 적용하고 `af` 워커와 리뷰어의 규칙(`CONTRACTS.md` §3.4, §5.3)은 바꾸지 않는다. 실행 방식(공식 인터페이스로만 부르기, 자격 증명을 읽지 않기, 응답 글로 다음 실행을 정하지 않기)은 `agy`에만 적용하고, `claude`, `codex`의 응답 태그 경로(ADR-0011)는 대상이 아니다.

## 3. 대안 및 영향 비교

아래 표는 설계 근거 문서 §3의 표(안 A, B, C, D)에서 옮겼다. 표 안의 절 번호와 표시는 그 문서의 것이다.

## 4. Class A/B 경계 및 Unship 조건

아래 두 표(Class A 6행, Class B의 B1~B8과 Unship 트리거)는 설계 근거 문서 §9에서 옮겼다. 표 안의 절 번호는 그 문서의 것이다.
```

ADR 본문에는 외부 제품 이름을 쓰지 않는다(ADR-0008 §4).

### K10. `docs/adr/0013-provider-adapter-interface-and-registry.md` (`:119`)

원문:

```text
(기본 `false`, `Claude`/`Codex`만 `true`, `CONTRACTS.md` 기준)
```

교체문:

```text
(기본 `false`, `Claude`/`Codex`/`Agy`가 `true`, `CONTRACTS.md` §3.4 기준. `Agy`는 요청에 `--managed`를 함께 보내고, 대상 저장소 kit에 `afdesk/7`이 없으면 `af`가 거절한다)
```

`:147`의 9번 행(새 프로바이더 점검표)은 바꾸지 않는다.

### K11. af 정본 `af:docs/design/agent-flow-v2-design.md` (다른 저장소)

코드보다 먼저 고친다. 줄 번호는 `agentFlow@53c92c3a` 기준이다. 그 저장소의 판 올림과 개정 기록 형식은 그쪽 관례를 따른다.

| 곳 | 원문(한 부분) | 교체문 | 슬라이스 |
|---|---|---|---|
| §31 결정 표의 빌드 게이트 행(`:1446`) | ``잠정 — `run-tasks --provider`는 `claude\|codex` 그대로, launcher는 빌드 상수 `AGY_SPAWN_ENABLED = false`로 `agy`를 거부하고 M-11·M-12·M-13을 기록한 설계 개정 뒤에만 켠다`` | ``확정(소유자 결정 2026-12-05) — M-11·M-12·M-13을 기록한 설계 개정 뒤 `AGY_SPAWN_ENABLED = true`로 켠다. 켠 뒤 `start`·`run-tasks --provider`는 `claude\|codex\|agy`이고 `agy`는 `--managed` 필수다`` | A-W0 |
| §8.2 리뷰어 격리 행의 agy 칸(`:433`) | ``→ **pool 밖**(OMP와 같은 처분, 상수 `home_isolation: unsupported`)`` | ``→ **조건부 pool**(소유자 결정 2026-12-05): 제어기가 띄우는 ACP 런처를 reviewer 프로필(체크아웃 읽기 전용, `cwd`는 체크아웃의 부모 스크래치, `session/new`만, 읽기 종류가 아닌 권한 요청은 거절)로 돌리고 HOME은 §8.1의 열거된 예외를 그대로 쓴다. §33.15의 R-1~R-6 기록이 없으면 pool 밖이다`` | A-R0 |
| §13 agy 항목(`:671`) | ``reviewer는 pool 밖, spawn worker는`` | ``reviewer는 §8.2의 조건부 pool, spawn worker는`` | A-R0 |
| §13 pin 목록 | 프로바이더 pin이 `claude`, `codex`, `omp`인 서술 | `agy`를 더한다. `af tools resolve --agy`. agy는 선택 항목이다 | A-W0 |
| §16.2 리뷰어 풀 | (더한다) | ``agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다. 프로필에 리뷰어 선언이 없고 독립 단위가 셋이면 그 run의 `start.requested.provider`를 맨 뒤로 보낸 순서에서 앞의 둘만 띄운다`` | A-R0 |
| §33.15 측정 표 | (행을 더한다) | W-M1~W-M3, R-1~R-6, O-1. 절차는 `agy-measurement-runbook.md` | A-W0, A-R0 |

§8.1의 HOME 예외, 권한 응답의 두 규칙, 정지 절차(INV-4)는 바꾸지 않는다.

### K12. `design/SPEC/notes/af-review-parallel-subscription-aware.md`

H5의 번복을 그 문서의 결정 표 두 곳과 본문 세 곳에 반영한다.

§4 표의 H5 행(`:153`). 원문:

```text
| H5 | 없음(범위 확정) | agy 리뷰어는 이번에 넣지 않는다 | 동시 실행 수 선택지는 1, 2 |
```

교체문:

```text
| H5 | `agy-integration-tos-2026-12.md` §10의 K3b, K7, K11 | **2026-12-05 번복.** agy 리뷰어를 조건부로 넣는다: ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출자 HOME 예외. 측정 R-1~R-6이 통과하고 kit에 `afdesk/8`이 있는 저장소에서만 풀에 든다. 그 전에는 풀 밖이다 | 동시 실행 수 선택지는 `afdesk/8` 전에는 1, 2. 뒤에는 1, 2, 3 |
```

§10 결정 기록의 H5 행(`:372`). 원문:

```text
| H5 | agy 리뷰어는 이번 범위에서 뺀다 | §3 D2 |
```

교체문:

```text
| H5 | **2026-12-05 번복.** agy 리뷰어를 조건부로 넣는다. 측정 R-1~R-6 통과와 능력 표지 `afdesk/8`이 조건이고, 그 전에는 풀 밖이다. H6(같은 프로바이더의 모델 2개, 계정 2개는 승인 2로 세지 않는다)은 그대로다 | `agy-integration-tos-2026-12.md` §6, §17의 결정 2 |
```

§0의 3번(`:21`). 원문:

```text
agy는 이번 범위에서 리뷰어가 아니다. 그래서 지금 슬롯은 최대 2개이고 동시 실행 수 선택지는 1과 2다.
```

교체문:

```text
agy 리뷰어는 `agy-integration-tos-2026-12.md` §6의 조건(측정 R-1~R-6, 능력 표지 `afdesk/8`)이 채워진 저장소에서만 슬롯이 된다(2026-12-05 결정). 그 전에는 슬롯이 최대 2개이고 동시 실행 수 선택지는 1과 2다. 채워지면 슬롯은 최대 3개이고 선택지는 1, 2, 3이다.
```

§1 표(`:47`, `:48`의 E, F 행)는 고치지 않고 표 바로 아래에 한 줄을 더한다. 삽입문:

```text
2026-12-05 갱신: E, F 행의 agy 제외는 `afdesk/8`이 없는 저장소에만 해당한다. `afdesk/8`이 있으면 E는 독립 단위 2(D와 같다), F는 독립 단위 3이다(`agy-integration-tos-2026-12.md` §4.4).
```

§3 D2 문단(`:109`)의 끝에 더한다. 삽입문:

```text
**2026-12-05 갱신:** 이 절은 `agy-integration-tos-2026-12.md` §6으로 대체됐다. 네 선행 조건의 닫는 방법과 측정은 그 문서에 있다.
```

### K13. `design/SPEC/notes/native-cli-mobile-evidence.md` C5 (`:45`)

C5 항목은 지우지 않는다. 바로 아래에 §11.4의 인용 문단("**2026-12-05 갱신.**"으로 시작하는 문단)을 그대로 더한다.

### K14. ADR-0027 §2.4의 초기 표 (2026-12-06 반영)

ADR-0027이 병합되면 §7.3의 세 행을 더한다. 병합되지 않으면 하지 않는다.

- **2026-12-06 갱신:** ADR-0027 병합 뒤 `docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md` §2.4·§3·§5에 반영했다. `CONTRACTS.md` §28과 ADR-0027 §2.3의 층 분리에 따라 kit 조건(`afdesk/7`·`afdesk/8`)은 `af` 층에 두고, Desk 표지는 서버·호스트 수준 조건으로 확정했다.

### K15. `design/SPEC/CONTRACTS.md` §18.1 (`:1031`)과 ADR-0002 C-3 행 (`:17`)

`CONTRACTS.md` §18.1. 원문:

```text
Linux cgroups v2 역할 범위와 `claude | codex` 코딩 워커 스코프(§3.4, §14, §21)는 변경하지 않는다.
```

교체문:

```text
Linux cgroups v2 역할 범위는 변경하지 않는다. 코딩 워커 스코프는 §3.4의 `claude | codex | agy`다(§14, §21). `agy` 관리형 워커는 macOS에서 Seatbelt 샌드박스와 워커 프로세스 그룹 감독 아래에서 돌고, 그 종료 보장은 §21의 등급 D 그대로다.
```

ADR-0002 C-3 행의 둘째 칸. 원문:

```text
Linux cgroups v2 역할 범위와 `claude \| codex` 코딩 워커 스코프는 그대로 유지한다.
```

교체문:

```text
Linux cgroups v2 역할 범위는 그대로 유지한다. 코딩 워커 스코프는 C-2를 따른다.
```

## 11. 기존 후속 작업의 자리

### 11.1 `tests/usage_ledger_e2e.rs:988`의 실패 (조사 시점 `628d572ce`에서는 `:897`)

- 확인한 것: 과제가 가리킨 `:897`의 단언은 `2eb90c729`에서 `:988`에 있다. `codex` 인터럽트 세션의 `totalTokens`가 160이라는 단언이다. agy의 thinking 토큰 단언(`:990-1015`)은 같은 시험 함수(`:894`) 안에서 그 뒤에 있다. 그래서 이 단언이 실패하면 agy 구간은 실행되지 않는다.
- 확인하지 못한 것: 실패의 재현과 원인. 이 설계에서 시험을 돌리지 않았다 `[미확인]`.
- 자리: 슬라이스 D-F1. 다른 것에 의존하지 않고 맨 먼저 한다. 시험 함수를 세 흐름(대기열, codex 인터럽트, agy thinking)으로 나눠 agy 단언이 혼자 돌게 하고, `:988`은 원인을 찾아 고친다. 단언을 지우거나 느슨하게 하지 않는다. 나누는 것은 약화가 아니다.

### 11.2 `agy_acp.rs:154-165`의 중복

- 확인한 것: `build_agy_acp_invocation`(`agy_acp.rs:145-188`)을 부르는 곳은 같은 파일의 시험 넷뿐이다(`:3297`, `:3337`, `:3360`, `:6690`). 실제 실행은 `AgyAdapter::launch`(`providers/agy.rs:136-231`)가 만든다. 샌드박스를 붙일지의 판단이 두 곳에 있다(`agy_acp.rs:154-165`, `providers/agy.rs:115-128`). 지금은 두 식의 결과가 같다.
- 위험: 실행 쪽 판단을 고쳐도 시험은 옛 식을 보고 통과한다.
- 자리: 슬라이스 D-F2. 시험 넷을 `AgyAdapter::launch`를 거치게 옮기고 `build_agy_acp_invocation`을 지운다. 이것이 T2의 "argv를 한 곳에서만 만든다"의 전제다.

### 11.3 `reasoning_effort: false`

- 확인한 것: 기술자가 거짓이라(`providers/agy.rs:70`) 서버가 agy 세션의 `effort`를 지원 안 함으로 거절한다(`routes_batch3/mod.rs:252`, `:401`). 모델 목록의 `efforts`는 늘 빈 배열이다(`providers/agy.rs:505`). 반면 ACP 경로는 `thought_level` 설정을 적용하는 코드를 가졌고(`agy_acp.rs:74`, `:2826-2847`), CLI에는 `--effort`가 있다(§1.4). 닿지 않는 코드다.
- 자리: 슬라이스 D-O3. "역할마다 모델과 강도를 고른다"는 요구의 일부다. 수동 새로 고침 때 프롬프트 없는 ACP 세션(`initialize`, `session/new`, 닫기)으로 모델별 `thought_level` 선택지를 읽어 `efforts`를 채운다. 그 뒤 기술자를 참으로 바꾼다. 선택지가 빈 모델은 지금처럼 거절된다(`routes_batch3/mod.rs:259-261`의 분기가 이미 그렇게 한다). 프롬프트 없는 세션이 한도를 쓰지 않는지는 측정 O-2로 먼저 확인한다.

### 11.4 C5 문서 갱신

- 확인한 것: `native-cli-mobile-evidence.md` C5(2026-11-22)는 "소비자 플랜으로 agy를 제3자 앱 안에 감싸는 것은 지원 대상이 아니다. 제품 제안에서 소비자 로그인 재사용을 제외한다"고 적었다. 지금 약관은 감싸기를 허용한다(§1.1).
- 자리: 슬라이스 D-DOC. 옛 판정을 지우지 않고 날짜를 붙여 남긴 뒤 아래를 더한다.

> **2026-12-05 갱신.** 위 판정은 2026-11-22의 약관과 FAQ를 근거로 했다. 지금의 Antigravity 추가 약관 6절은 수정하지 않은 하네스를 지원 인터페이스(ACP로 씌운 서드파티 UI, 다른 하네스의 도구나 하위 에이전트 호출, 헤드리스 모드)로 실행하는 것을 허용하고, 자격 증명을 런타임 밖에서 쓰는 것, 모델 프록시로 쓰는 것, 이용권을 여러 사용자가 나눠 쓰는 것을 금지한다. 그래서 "소비자 로그인 재사용 제외"는 철회하고 `agy-integration-tos-2026-12.md`의 경계(T1~T6)로 바꾼다. 약관은 Desk에 대한 보증이 아니라는 점은 그대로다.

## 12. 슬라이스

> **2026-12-22: 작업자 슬라이스 A-W1, A-W2, A-W3, D-C0b, D-C1은 ADR-0039 §9의 W3, W4, W12, W12b, W13이 대신한다.**

이슈 하나가 패키지 하나, 브랜치 하나, PR 하나다. 접두 D는 이 저장소, A는 af 코어, M은 사람 측정(코드 없음, 기록만)이다. 수락 명령 가운데 새로 만들 시험의 이름은 `[제안]`이다.

| # | 저장소 | 내용 | 의존 | 수락 명령 |
|---|---|---|---|---|
| D-F1 | Desk | §11.1: 사용량 시험 분리와 `:988` 수리 | 없음 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test usage_ledger_e2e` |
| D-F2 | Desk | §11.2: 시험 전용 argv 조립 삭제 | 없음 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server agy_acp::tests` 그리고 `git grep -c build_agy_acp_invocation -- server-rs`가 0 |
| D-DOC | Desk | 이 문서와 `agy-measurement-runbook.md`를 `design/SPEC/notes/`에 넣고, K12, K13 | 없음 | `sh tools/lint-diff.sh --staged` |
| D-T1 | Desk | T1, T2, T6: 검사 규칙 `agy-no-credential-io`, `agy-argv-allowlist`와 픽스처 | D-F2 | `bash tools/check-adr-ci.sh` (9단계에서 새 규칙이 음성 픽스처를 통과하고 양성 픽스처에서 실패) |
| D-T2 | Desk | T3: 적합성 시험 줄과 `agy-no-text-driven-loop` | D-T1 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test provider_conformance` |
| D-C0a | Desk | 계약 개정 가운데 측정과 무관한 것: K6, K9 | 없음 | `bash tools/check-adr-ci.sh` |
| D-C0b | Desk | 계약 개정 가운데 워커 개방에 딸린 것: K1, K2, K3a, K4, K5, K10, K15 | M-W 통과 | `bash tools/check-adr-ci.sh` |
| D-T3 | Desk | T4: 실행 시점의 소유자 전용 검사, 사용량 원장의 시작 주체 칸, 계정 자동 전환 금지 시험 | D-C0a (K6) | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test subscription_owner_only` `[제안]` |
| M-P | 사람 | P-1~P-3 | 없음 | 기록을 이 문서 §7.4 아래에 붙인다 |
| D-P1 | Desk | §7.1: `agy usage --json` 프로브와 T5 시험 (가짜 `agy`) | M-P | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test agy_usage_probe` `[제안]` |
| M-W | 사람 | M-1, M-2, M-3, M-8, M-9, M-11, M-12, M-13, M-14, M-16, M-17, W-M1~3 | 없음 | af 정본 §33.15에 기록 |
| A-W0 | af | 정본 개정 K11 가운데 워커 부분 | M-W | 그 저장소의 설계 검사 `[미확인: 명령]` |
| A-W1 | af | agy pin, `af tools resolve --agy`, `tools.lock.json` | A-W0 | `sh tools/local-ci.sh rust pytest` |
| A-W2 | af | 관리형 ACP 실행을 run 할당에 배선, 백엔드 검사를 선언에서 읽기, 모델 지정, 대화 정리. 실제 샌드박스 프로필로 agy를 띄워 보는 사람 전용 측정 진입점 `[제안]`(M-W2가 쓴다) | A-W1 | `cargo test -p af-cli --test agy_host` 그리고 `sh tools/local-ci.sh rust pytest` |
| M-W2 | 사람 | M-13을 af의 실제 샌드박스 프로필로 다시 측정 (§5의 여는 순서 3) | A-W2 | af 정본 §33.15에 기록 |
| A-W3 | af | `AGY_SPAWN_ENABLED` 전환, `--provider agy`의 `--managed` 요구, 모델 접두, 기능 표지 `afdesk/7` | A-W2, M-W2 | 위와 같다. 상수가 꺼진 빌드에서 거절되는 시험이 그대로 통과 |
| D-C1 | Desk | `af_coding_delegation`을 agy에 켜고, 시작 요청에 `--managed`를 더하고, 시작 창에 사유를 보인다 | D-C0b, A-W3 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server build_af_op_argv` 그리고 GPUI 시작 창 단위 시험 |
| M-R | 사람 | R-1~R-6, O-1 | 없음 | af 정본 §33.15에 기록 |
| A-R0 | af | 정본 개정 K11 가운데 리뷰어 부분 | M-R, 선행 설계의 A-2(슬롯 실행기) | 위 A-W0과 같다 |
| A-R1 | af | agy 리뷰어 런처: 리뷰어 프로필, 부모 `cwd` 배치, `session/new`만, 정리, 판정 줄. 병합 전에 사람이 실제 리뷰어 프로필로 R-6을 한 번 더 잰다 | A-R0 | `cargo test -p af-cli --test agy_host` |
| A-R2 | af | 프로필의 `provider`에 agy, 기본 슬롯 순서, 모델 계열 제한, 기능 표지 `afdesk/8`. Desk 쪽 K3b, K7은 이 슬라이스와 같은 때 반영 | A-R1 | `sh tools/local-ci.sh rust pytest` |
| D-R1 | Desk | 리뷰 패널의 슬롯 3과 동시 실행 수 1~3 (선행 설계 D-4~D-6의 확장) | A-R2 | 선행 설계 T-D4, T-D5 |
| M-O | 사람 | O-2 | 없음 | 기록을 이 문서에 붙인다 |
| D-O1 | Desk | 역할 배정 패널 (GPUI). 토큰만 쓰고 다크와 라이트를 확인한다(ADR-0008) | D-C1 | GPUI 레이아웃 실측 시험, `sh tools/lint-diff.sh --staged` |
| D-O2 | Desk | 역할 배정 패널 (Web) | D-C1 | Web 단위 시험 |
| D-O3 | Desk | §11.3: agy의 모델별 강도 | M-O | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server model_discovery` |
| D-QA | Desk | 기능 지도와 `docs/qa/regression-scenarios.md` 갱신 | D-C1, D-R1 | `bash tools/check-skills-ci.sh` |

- 결정은 2026-12-05에 모두 닫혔다(§17). 지금 바로 시작할 수 있는 것은 D-F1, D-F2, D-DOC, D-T1, D-T2, D-C0a, M-P, M-W, M-R, M-O다.
- 워커 줄기(M-W, A-W*, D-C1)와 리뷰어 줄기(M-R, A-R*, D-R1)는 서로 기다리지 않는다.
- 주요 변경의 리뷰는 `REVIEW.md`의 3라운드 상한을 따른다.

## 13. 사람이 직접 측정할 항목

모델 호출이 들거나 로그인 상태가 필요해서 시험과 CI에 넣지 않는다(`IMPLEMENTER-GUIDE.md` §3의 10, 선행 설계 H9의 선례). 에이전트는 절차서와 가짜 상대 시험까지 준비한다.

| 묶음 | 항목 | 쿼터 | 막는 것 |
|---|---|---|---|
| 프로브 | P-1, P-2, P-3 (§7.4) | 0 (P-1이 확인) | D-P1 |
| 워커 | M-1, M-2, M-3, M-8, M-9, M-11, M-12, M-13, M-14, M-16, M-17 (af 정본 §33.15), W-M1, W-M2, W-M3 (§5) | 소~중 | `AGY_SPAWN_ENABLED` 전환 |
| 리뷰어 | R-1 (0), R-2, R-3, R-4, R-6 (소), R-5 (0) (§6.2) | 0~소 | agy 리뷰어의 풀 편입 |
| 배정 | O-1: `agy models` 목록에 `gemini-`로 시작하지 않는 모델이 있는가. O-2: 프롬프트 없는 ACP 세션이 한도를 쓰는가, 모델마다 `thought_level` 선택지가 무엇인가 | 0 (확인 대상) | 결정 4가 실제로 닿는 범위, D-O3 |
| 약관 | X-1: `/terms` 6절과 FAQ 전문을 직접 읽고 §1.1의 표와 대조. 여러 계정에 대한 문구가 있는지 확인 | 0 | K6 문구의 재확인 |
| 끝까지 | X-2: 실제 프로바이더 셋으로 "구현 agy, 리뷰 claude와 codex" run 하나를 `run.done`까지 | 유료 호출 여러 번 | 출시 판단 |

절차, 복사해 쓸 명령, 통과 기준, 결과가 설계에 뜻하는 것, 기록 서식은 `agy-measurement-runbook.md`에 있다. 항목은 27개다(P 3, M 11, W-M 3, R 6, O 2, X 2). W-M1과 R-3, W-M2와 R-5는 같은 측정이라 한 번 재면 둘 다 채운다.

측정할 때 지킬 것: 부모 세션의 표지 환경 변수를 지우고, `AGY_CLI_DISABLE_AUTO_UPDATE=true`를 주고, 버전과 실행 파일 해시를 기록한다(정본 `:2924`). 기록에는 경로 이름과 종료 코드만 남기고 로그인 파일의 내용이나 계정 식별자는 남기지 않는다.

## 14. 미확인 목록

| # | 미확인 | 영향 | 닫는 방법 |
|---|---|---|---|
| U1 | 약관 6절과 FAQ의 전문. 조회 도구가 조각만 돌려줬다. 발효일은 인쇄돼 있지 않다 | §1.1의 표가 놓친 조건이 있을 수 있다 | X-1 |
| U2 | 한 사용자의 여러 계정과 자동 전환에 대한 약관의 태도 | T4의 (4)가 과한지 모자란지 | X-1. 그때까지 자동 전환 금지 |
| U3 | `agy usage --json`의 출력 모양, 로그인 안 됨의 표현, 한도 소모 여부 | 프로브 설계 전체 | P-1, P-2 |
| U4 | hook, 규칙, `AGENTS.md`가 `cwd`의 하위 디렉터리에서 자동으로 읽히는가. hook이 agy 프로세스 그룹 안에서 도는가 | §6 ①의 (2), §5 W1 | R-1, R-2, R-3 |
| U5 | agy가 대화 사이에 기억을 넘기는가 | §6 ②의 (3) | R-4 |
| U6 | Seatbelt 아래에서 로그인이 유지되는가, 토큰 갱신이 어디에 쓰는가 | 워커와 리뷰어 둘 다 | M-13, R-6 |
| U7 | `agy models`에 다른 계열 모델이 있는가 | §4.4의 모델 계열 제한 | O-1 |
| U8 | ACP의 모델 지정 수단과 관측 필드가 af 런처에서도 Desk와 같은가 | §4.3 | M-11 |
| U9 | `:988`(조사 시점 `:897`) 실패의 재현과 원인 | D-F1의 크기 | D-F1의 첫 단계 |
| U10 | Desk의 실행 경로 전체에 구독 계정의 자동 전환이나 소유자 아닌 시작이 없는가. 두 경로만 읽었다 | T4의 구현 범위 | D-T3의 첫 단계에서 전수 확인 |
| U11 | 관리형 워커의 진행을 Desk 화면이 어떻게 보이는가. macOS에서는 agy가 첫 관리형 워커다 | D-C1의 화면 범위 | D-C1 착수 때 `af status --board`의 관리형 run 출력으로 확인 |
| U12 | ADR-0027(기능 표지)이 병합되는가 | §7.3 | 닫힘(2026-12-06): ADR-0027 병합 및 K14 반영 완료 |
| U13 | `-p`에서 `--settings`가 사용자 설정과 어떻게 합쳐지는가 `[인계]` | 없음(`-p`를 채택하지 않는다) | 측정하지 않는다 |
| U14 | `[인계]`의 OSS 사례 PR 번호와 내용 | 없음(근거로 쓰지 않았다) | 필요하면 다시 조회 |
| U15 | `--include-default-customizations=false`가 무엇을 끄는가 | §6 ①의 대안이 될 수 있다 | R-1 때 함께 본다 |
| U16 | af의 실제 샌드박스 프로필 아래에서 키체인 접근과 토큰 갱신이 되는가. 런북의 M-13은 손으로 쓴 프로필(기본 허용, 쓰기만 제한)로 잰다 | 워커와 리뷰어의 개방 | M-W2 (A-W2 뒤) |
| U17 | Seatbelt가 거부한 경로를 로그로 볼 방법. macOS 27.2.1에서 `sandbox-exec`로 쓰기를 거부시킨 뒤 `log show`에 거부 줄이 나오지 않았다(직접 확인) | M-13에서 쓰기 목록을 찾는 방법 | 런북은 제한 없이 한 번 돌려 바뀐 디렉터리를 세는 방법을 쓴다 |
| U18 | `CONTRACTS.md` §21의 등급 D 계약(프로세스 0 미보증, `best_effort`)을 agy 관리형 워커에 그대로 적용하는 데 빠진 칸이 없는가. §21의 표와 약속 문구는 읽었고 M4 문서의 한계 목록은 읽지 않았다 | K15의 문구 | D-C0b 착수 때 `design/SPEC/M4.md` §5와 대조 |

## 15. 위험

| # | 위험 | 결과 | 다루는 방법 |
|---|---|---|---|
| R1 | M-12나 M-13이 실패한다 | agy 코딩 워커를 열 수 없다 | §3 끝의 대체 형태. 계약 개정 K1~K5, K10, K15는 측정 뒤에 병합한다(D-C0b) |
| R2 | 약관은 허용 목록을 주지만 Desk를 보증하지 않는다. 정지 사례의 원인은 밖에서 알 수 없다(ADR-0011 §1) | 사용자의 Antigravity 접근이 정지될 수 있다. Google 계정 전체는 아니다 | T1~T6. 시작 창과 설정에 "개인 구독, 본인 사용"을 적는다. 이의 절차가 있음을 안내한다 |
| R3 | 호출자 HOME 예외의 선언된 한계: agy의 자식 명령이 `~/.gemini`를 읽을 수 있다 | 워커가 돌리는 임의 명령이 로그인 파일을 볼 수 있다 | af의 `start` 배너와 `doctor`가 이미 알린다(정본 `:416`). Desk 시작 창에도 같은 한 줄을 보인다. 리뷰어는 실행 종류를 거절한다 |
| R4 | Mac에서 관리형 병렬 작업이 agy만 된다 | 병렬 가지가 한 구독의 한도에 몰린다 | 역할 배정 패널이 이 사실을 보인다. `policy.max_parallel`은 af의 값 그대로 |
| R5 | agy CLI가 플래그나 출력 형식을 바꾼다 | 프로브나 정리 명령이 깨진다 | 둘 다 B이고 꺼지면 닫는 쪽으로 간다. 자동 갱신은 상수로 끈다 |
| R6 | 두 저장소에 걸친 개정의 순서가 어긋난다 | Desk가 `--provider agy`를 보내는데 kit이 모른다 | kit 기능 표지와 78(`kit_too_old`). Desk의 D-C1은 A-W3 뒤에만 켠다 |

## 16. 결정 필요 (2026-12-05에 모두 닫힘)

6건 모두 권고안 (a)로 결정됐다. 기록은 §17에 있다. 아래 표는 결정 당시의 선택지를 남긴 것이다.

| # | 결정 | 선택지 | 권고 |
|---|---|---|---|
| 1 | agy를 af 코딩 워커로 연다 (K1~K5, K9, K10, K11의 워커 부분) | (a) 연다: 관리형 ACP 워커 한정, M-11·M-12·M-13 기록 뒤 상수 전환 (b) 열지 않는다 | **(a).** (b)는 요구를 채우지 못한다. 런처와 샌드박스는 코어에 이미 있다 |
| 2 | H5 재개: agy를 af 공식 리뷰어로 (K3, K11의 리뷰어 부분, K12) | (a) 조건부 편입: ACP, 리뷰어 프로필, 호출자 HOME 예외, R-1~R-6 통과 뒤 (b) 풀 밖 유지 (c) `agy -p` 리뷰어 | **(a).** (c)는 권한 왕복이 없고 코어 결정과 어긋난다. 통과 전에는 (b)와 같다 |
| 3 | 독립 단위가 셋일 때의 기본 리뷰어 슬롯 | (a) 워커와 다른 프로바이더부터 2개, 셋째는 프로필에 적을 때만 (b) 풀 전체 3개 | **(a).** agy를 설치한 것만으로 리뷰 호출이 늘지 않고, 구현자와 리뷰어가 겹치지 않는다 |
| 4 | agy 리뷰어의 모델을 `gemini-` 계열로 제한한다 | (a) 제한한다 (b) 제한하지 않는다 | **(a).** O-1에서 다른 계열이 없다고 나오면 규칙은 남기되 영향이 없다 |
| 5 | 구독 프로바이더의 소유자 전용 실행과 계정 자동 전환 금지를 계약에 올린다 (K6) | (a) 올리고 실행 시점에도 검사한다 (b) 지금의 DB 검사만 둔다 | **(a).** 약관의 금지 (c)를 코드로 확인할 수 있게 된다. 범위는 agy만이 아니라 구독 로그인 프로바이더 전부다 |
| 6 | `agy usage --json` 프로브와 `agy -p`의 자리 | (a) 프로브 채택(수동과 300초 캐시), `-p`는 제품 실행에 쓰지 않는다 (b) 프로브 없이 지금대로 (c) `-p`도 읽기 전용 실행에 쓴다 | **(a).** P-1~P-3이 먼저다 |

## 17. 결정 기록 (2026-12-05, 사용자)

사용자는 §16의 6건에 "권장안대로 진행"을 지시했다. 이 지시는 코디네이터가 전달했다. 아래는 그 지시로 닫힌 항목이다.

| # | 결정 | 근거 |
|---|---|---|
| 1 | (a) agy를 af 코딩 워커로 연다. 관리형 ACP 워커(`af start --provider agy --managed`)로만 열고, M-11·M-12·M-13 기록 뒤에 `AGY_SPAWN_ENABLED`를 켠다. M-12나 M-13이 실패하면 열지 않는다. 능력 표지는 `afdesk/7` | §3의 안 D, §5, `af:crates/af-host/src/agy.rs:8`, af 정본 `:1446` |
| 2 | (a) H5를 번복한다. agy 리뷰어를 조건부로 넣는다: ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출자 HOME 예외. R-1~R-6이 통과하고 kit에 `afdesk/8`이 있는 저장소에서만 풀에 든다. 그 전에는 풀 밖이다. `agy -p` 리뷰어는 만들지 않는다 | §6, af 정본 `:433` |
| 3 | (a) 프로필에 리뷰어 선언이 없고 독립 단위가 셋이면, 그 run의 워커 프로바이더를 맨 뒤로 보낸 순서에서 앞의 2개만 띄운다. 셋째 슬롯은 프로필에 적을 때만 뜬다 | §4.4, `af:crates/af-cli/src/review.rs:421-445` |
| 4 | (a) agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다. H6(같은 프로바이더의 모델 2개, 계정 2개는 승인 2로 세지 않는다)은 그대로다 | §4.4, 측정 O-1 |
| 5 | (a) 구독 로그인 프로바이더의 소유자 전용 실행과 계정 자동 전환 금지를 계약(`CONTRACTS.md` §26.7)에 올리고 실행 시점에도 검사한다. 범위는 구독 로그인 프로바이더 전부다 | §8 T4, `server-rs/crates/af-desk-db-bots/src/write_bots.rs:1455-1486` |
| 6 | (a) `agy usage --json` 프로브를 채택한다(수동 새로 고침과 300초 캐시). `agy -p`는 제품의 에이전트 실행에 쓰지 않는다. P-1~P-3이 먼저다 | §7, §4.2 |

이 결정으로 함께 정해진 것:

- 선택지는 안 D로 확정됐다(§3).
- 번호를 고정했다: 새 ADR은 `0028`, agy 관리형 워커의 능력 표지는 `afdesk/7`, agy 리뷰어는 `afdesk/8`(§10).
- 계약과 ADR의 개정 문구는 §10의 K1~K15로 확정했다. K15는 결정 당시 목록에 없던 귀결 개정이라 D-C0b의 PR에서 사람이 한 번 더 확인한다.
- 결정 뒤에도 `[제안]`으로 남은 것: 검사 규칙과 새 시험의 이름(§8, §12), 사용량 원장의 시작 주체 칸(§8 T4), 역할 배정 패널과 미리 채운 조합(§4.3), ADR-0027 병합을 전제로 한 기능 표지 표(§7.3).

**H5 번복의 반영.** 이 결정은 `design/SPEC/notes/af-review-parallel-subscription-aware.md`의 H5("agy 리뷰어는 이번 범위에서 뺀다")를 뒤집는다. 그 문서의 결정 표에도 반영해야 한다. 고칠 곳은 §4 표의 H5 행(`:153`)과 §10 결정 기록의 H5 행(`:372`)이고, 문구는 §10의 K12에 원문과 교체문으로 적었다. §10 결정 기록의 H5 행은 아래와 같이 바뀐다.

```text
| H5 | **2026-12-05 번복.** agy 리뷰어를 조건부로 넣는다. 측정 R-1~R-6 통과와 능력 표지 `afdesk/8`이 조건이고, 그 전에는 풀 밖이다. H6(같은 프로바이더의 모델 2개, 계정 2개는 승인 2로 세지 않는다)은 그대로다 | `agy-integration-tos-2026-12.md` §6, §17의 결정 2 |
```

같은 문서의 H1~H4, H6~H9, Q1, Q2는 바뀌지 않는다.

아직 열려 있는 것은 측정뿐이다. 순서와 절차는 `agy-measurement-runbook.md`를 따른다. 슬라이스 순서는 §12를 따르고, 측정과 무관한 D-F1, D-F2, D-DOC, D-T1, D-T2, D-C0a가 먼저다.
