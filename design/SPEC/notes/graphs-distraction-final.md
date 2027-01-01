<!--
model: claude-fable-5-2 (--effort high, --permission-mode plan, --tools Read,Grep,Glob)
pass: convergence-final
cli_usage: turns=90, duration_ms=481500, duration_api_ms=480839, total_cost_usd=6.1812608, inputTokens=28, outputTokens=52910 (thinkingTokens=24877), cacheReadInputTokens=2062384, cacheCreationInputTokens=228260
commit_baseline: agentflow-desk@0aff6a7, agentFlow@e4426127
session_id: 7064cdda-946f-4593-a8eb-f58df1db8e6e
-->

**최종 채택 2건(둘 다 문서 정정, 둘 다 사용자 알림 필요), 기각 25건, 저장소 밖 참고 1건이다. 새 장치·코드·계약 변경은 0건이다.**

- 채택 A1: `DESIGN.md`의 워커 승인 경로 낡은 두 줄(`D:234`, `D:1065`) 정정.
- 채택 S1: `agentFlow/AGENTS.md` 단일 원본화 + `CLAUDE.md` 포인터화. 현재 상태 문구는 사용자가 확정해야 한다.
- Neon 채택 2(`agentFlow/.ignore`)는 기각이다. 필수 대조 대상인 `references/v1@b421c977/tests/`를 기본 검색에서 숨긴다.

표기: `D`=`agentflow-desk/design/DESIGN.md`, `C`=`design/SPEC/CONTRACTS.md`, `G`=`design/SPEC/IMPLEMENTER-GUIDE.md`, `M<n>`=`design/SPEC/M<n>.md`, `af:`=`agentFlow/crates/`, `aF/`=`agentFlow/`, `GA`=`/tmp/primary-agent-distraction.txt`, `CR`=`/tmp/primary-context-rot.txt`, `FD`=`notes/self-improving-loop-final-design.md`.

---

## 0. 읽은 범위와 미확인 — 추론 제외

**직접 연 것 (이번 패스, Read/Grep/Glob)**

| 구분 | 범위 |
|---|---|
| 두 초안 | Fable 초안 전문(355줄), Neon 초안 전문(300줄) |
| `agentFlow` 지침 | `AGENTS.md` 전문(61줄), `CLAUDE.md` 전문(18줄), `CLAUDE_HANDOFF.md:1-40`, `references/v1@b421c977/README.md` 전문, `regression-ledger/guards-index.md:1-14`, `.gitignore` 전문 |
| `agentFlow` 코드 | `af-host/src/lib.rs` 전문, `af-cli/src/principal.rs:1-104`, `recorder.rs:640-697`, `lifecycle.rs:1118-1147`, `hook.rs:1-12`·`:1540-1611`, `af-review/src/launch.rs:1-110`, `prompt.rs:1-75`, `af-core/src/render.rs:1-80`·`:222-333`, `budget.rs:55-112`, `graph.rs:42-64`, `next.rs:1-24`·`:652-719`·`:1404-1439`, `af-boundary/src/comment.rs:36-59`·`:505-534`, `lib.rs:24-39`, `af-evidence/src/write_scope.rs:1-30`, `af-sandbox/src/profile.rs:1-60`, `tests/test_install.py:1335-1384` |
| `agentFlow` 목록·검색 | `docs/handoff/**` Glob 112건, `references/v1@b421c977/` Glob 366건(최상위 4 + 하위 362), 지침 파일 Glob, ignore 파일 Glob, `tests/`·`tools/`·`crates/`·`evals/` Grep 5회 |
| `agentflow-desk` | `CLAUDE.md`, `AGENTS.md`, `D:124-269`·`:320-349`·`:420-459`·`:1050-1109`·`:1200-1224`·`:1553-1574`·`:1735-1753`, `C:356-427`·`:588-611`·`:872-973`, `M0:240-251`, `M1:150-157`, `G:54-95`·`:156-175`, M1·M2·M3·`FD`·`software-factory-analysis.md:96-104` 인용 줄 |
| 외부 1차 | `GA:30-56`, `CR:33`·`:87`·`:236`·`:263`·`:274`·`:285-293`·`:433`·`:493` |
| 기준선 | `aF/.git/HEAD`(`refs/heads/main`), `.git/packed-refs:13`(`main` = `e44261277deb…`), `refs/heads/feat/afdesk-m0-integrated`(`b40fe5840c96…`). desk는 `0aff6a7`(세션 git 상태) |
| 저장소 밖 | `/Users/namdoo/CLAUDE.md` 전문(32줄) |

**미확인 — 추론 제외 (어떤 판정도 여기에 기대지 않는다)**

| # | 항목 | 사유 |
|---|---|---|
| V1 | ripgrep의 `.ignore` 처리. `grep`·`find`·`git grep`의 무시 여부. Claude Code·Codex·Gemini CLI 내장 검색의 ignore 처리 | 문서도 실행도 확인하지 못했다. 관측한 것은 "`aF/`에 `.ignore`·`.rgignore`·`.claudeignore`·`.geminiignore`가 없다"(Glob은 `.gitignore` 둘만 반환)뿐이다 |
| V2 | Codex·Gemini CLI가 루트에서 자동으로 싣는 지침 파일 이름 | 미확인. 관측: 이 Claude Code 세션은 desk `CLAUDE.md`의 `@AGENTS.md`와 `/Users/namdoo/CLAUDE.md`를 실었다. `launch.rs:49`의 `project_doc_max_bytes=0`은 파일 이름을 적지 않는다 |
| V3 | `main`에 #108–#131이 병합됐는지, 커밋 메시지 | git log 미열람. SHA만 확인 |
| V4 | `feat/afdesk-m0-integrated`의 코드(`landlock.rs:811-907`, `skill_cmd.rs` 등) | ref SHA만 확인. Neon·`FD`의 `m0:` 인용 전부 |
| V5 | 용량 수치(4.9MB, 6.4MB, 332KB, 8KB) | 잴 수단이 없었다. 파일 수(112, 366)만 확인 |
| V6 | `M3.md:22` 원문, `thinkrail-7c9150c.md:48`, `D:1272`, `hook.rs:324-419`, `graph.rs:889-934`·`:1388-1455` 본문과 다이제스트, `next.rs:1758-1892` 본문, `render.rs:1167-1196`·`:1521-1534` | 미열람 또는 Grep 적중 한 줄만 |
| V7 | 두 HTML, 영상 2편, Google ADK, BigQuery Graph 문서 | 미열람. 두 초안의 U1–U9 / U1–U7 그대로(U1–U7은 커밋 `d5cd91b3ba`의 `graphs-distraction-fable52.md`, U1–U9는 `graphs-distraction-neon-xhigh.md`) |
| V8 | Claude `--safe-mode`가 대상 레포 `CLAUDE.md` 로딩을 끄는지 | `launch.rs:7-8`은 "hooks and extensions off"만 적는다 |
| V9 | `test_worker_leaf_is_not_human` 등의 구현 존재 | SPEC 정의(`M0:247`, `M1:154`)만 확인 |
| V10 | `tools/local-ci.sh`의 인자(`rust pytest`) | 파일 존재만 확인 |
| V11 | "Codex·Gemini가 `AGENTS.md`의 중단 문구를 현재 지시로 오인해 작업을 거부한다"(Neon) | 모델 행동의 추론이다. 관측 기록이 없다 |
| V12 | CodeDen 포크의 프로바이더 계층 | 작업 디렉터리에 없다. `D:220`의 인용만 |

---

## 1. 두 초안 교차 대조 및 4대 쟁점 최종 판정

### 쟁점 1 — Fable A1: 채택 (`D:234`, `D:1065`만. `D:1078`은 제외)

| 줄 | 원문 | 방향 |
|---|---|---|
| `D:148` (6판→6.1판 표, 머리 `D:137-139`) | "워커가 건네받은 토큰으로 승인할 수 있다 \| 승인은 잎 밖에서 사람이 부른다(기준 코드가 그렇다)" | 승인 불가 |
| `C:397` | 워커 잎 "**사람 주체가 아니다**", 할 수 없는 것에 "승인" | 승인 불가 |
| `C:404` | "**승인은 범위 밖에서 사람이 부른다.** 워커가 건네받은 토큰으로 대신 승인하는 길은 없다" | 승인 불가 |
| `M0:247` | 잎 안의 `af continue --approve <잎 밖에서 받은 토큰>`도 거절. 같은 토큰을 잎 밖에서 내면 승인 | 승인 불가 |
| `M1:154` | 잎 안에서 `AF_HUMAN_SURFACE=1`을 달고 부른 `af continue --approve`는 거절 | 승인 불가 |
| **`D:234`** (T19 근거) | "사람이 채팅으로 건넨 토큰으로 워커가 승인을 적는 기존 흐름은 막지 않는다(M-15)" | **반대** |
| **`D:1065`** (§6.3) | 워커 동사에 "사람이 건넨 토큰으로 `continue --approve`" | **반대** |
| `D:1570` (리뷰 반영 이력) | "규칙을 좁혔다… 기존 흐름은 그대로" | 이력 행. 손대지 않는다 |

- **충돌은 실재한다.** 변경 목록·계약·시험 둘이 한 방향이고 `D:234`·`D:1065`만 반대다. 기준 코드도 승인에 `principal == Principal::Human`을 요구한다(`af:af-cli/src/lifecycle.rs:1144`).
- **정본은 `CONTRACTS.md`다.** desk `AGENTS.md:3`은 `DESIGN.md`를 "배경이 필요할 때만" 보게 하고, `AGENTS.md:17`·`G:66`은 계약을 기준으로 멈춘다.
- **Fable의 사유 한 줄은 과장이다.** "구현 에이전트가 이 줄을 만날 때마다 멈추고 묻는다"는 성립하지 않는다. 멈춤 조건은 "계약의 두 곳이 서로 다르거나"(`G:84`)다. 실제 해는 A부류 경계(T19, `D:440`)를 배경 문서가 반대로 설명한다는 것이다.
- **Neon은 이 모순을 놓쳤다.** `C:397-405`를 "Option A 잔존 없음"의 근거로만 인용했다.
- **`D:1078`("`af decision answer`. **사람만.**")은 정정 대상에서 뺀다.**
  - 뒤 문장("PM의 질문 답하기 도구는 af 출처에 답하지 못한다")과 함께 읽으면 "답의 출처는 사람"으로 읽힌다. 이는 `C:405`·`D:1065`의 "사용자의 말을 적는 `decision answer`"와 양립한다.
  - 기준 코드는 에이전트에게 사용자 답을 기록하라고 안내한다(`af:af-cli/src/project.rs:195`). `answer()` 본문에는 사람 주체 검사가 없다(`recorder.rs:649-697`). 이로써 Fable U10은 `main` 기준으로 해소된다.
  - 가를 자동 검증 기준이 없고, M-15(`D:1570`)의 의도적 결정을 다시 여는 일이 된다.
- **절차.** `DESIGN.md` 편집은 설계 변경 절차의 "문서의 불일치" 종류다(`G:167`). `design-change` 이슈를 열고, 모델 대신 재현 명령을 적고, `D:1748`의 "7판 뒤의 변경" 표에 한 줄을 더한다(`G:169`. 선례 #62 = `333a48b`, #63 = `1c2286e`). **사용자 알림이 필요하다.** 방향은 이미 고정돼 있어 새 사용자 결정은 없다(`D:191`).

### 쟁점 2 — Neon 채택 1 대 Fable R29: 채택(조건부, S1). H1은 저장소 밖 참고

**직접 확인한 사실**

| 위치 | 원문 |
|---|---|
| `aF/AGENTS.md:3` | 제목 "사용자 중단 — 2026-11-05 KST" |
| `aF/AGENTS.md:5` | "재개 갱신(2026-11-05)… 아래 중단 문구는 당시 기록이다" (N1 경계 범위) |
| `aF/AGENTS.md:7` | "**새로운 명시적 재개 요청 전에는 자동으로 개발·검증·배포를 재개하지 않는다.** 아래 기존 개발 순서보다 이 중단 지시가 우선한다" |
| `aF/AGENTS.md:8` | 기준 `62d3f0c2cc42…`, "미수용 N1 변경 `4834974`… 실행 코드로 활성화하지 않았다" |
| `aF/AGENTS.md` 전체 | `2026-11-08` **0건**. `자격`·`비용 지출`·`승인 뒤` **0건**(Grep) |
| `aF/CLAUDE.md:3` | "현재 상태(2026-11-08): 개발 재개(사용자 지시)… 자격 증명을 문서·로그·Git에 넣지 않는다, main 병합·비용 지출은 사용자 승인 뒤, 2026-12-02 전 GitHub CI 미사용" |
| `aF/CLAUDE.md:7`, `:11`, `:14-15` | "먼저 `AGENTS.md`와 `…/CLAUDE_HANDOFF.md`를 읽는다", "현재 상태는 **사용자 요청으로 중단**", `62d3f0c2…`, "미수용 N1: `4834974…`" |
| `CLAUDE_HANDOFF.md:5` | "**지금은 중단 상태이며 이 문서는 실행 지시가 아니다.**" |
| desk `CLAUDE.md:1-3` | `# Project instructions` + `@AGENTS.md` |
| `aF/tests/test_install.py:1360` | `claude = b"@AGENTS.md\n"` |

**판정 근거**

- **"정반대 지시가 주입된다"(Neon)는 과장이다.** `AGENTS.md:5`가 `:7`을 "당시 기록"으로 표시한다. 오인·거부는 V11이다.
- **"표지로 격리됐고 잔여는 안전 방향"(Fable R29)도 틀렸다.** 11-08 재개 줄뿐 아니라 현행 규칙 둘이 `CLAUDE.md:3`에만 있다: 자격 증명 금지, "main 병합·비용 지출은 사용자 승인 뒤". `AGENTS.md`만 읽는 에이전트는 이 둘을 받지 못한다. 덜 안전한 쪽의 비대칭이다.
- **이것은 하드 필터가 기각하라는 꼴이다.** "`CLAUDE.md` 단독 의존 규칙"이 지금 `agentFlow`에 있다. 고치는 수단(`AGENTS.md` 단일 원본 + 얇은 포인터)은 허용 계층이다.
- **"자동 검증 기준이 없다"(Fable)는 반박된다.** Grep 불변량으로 구조를 고정할 수 있다(§3).
- **Neon의 선례 인용은 약하다.** `test_install.py:1360`은 "설치가 사용자 root 바이트를 바꾸지 않는다"(원장 #168, `:1351-1367`)의 픽스처다. "포인터여야 한다"는 규범이 아니다. 직접 선례는 desk `CLAUDE.md:1-3`이고, 이 세션에서 실제로 `AGENTS.md`가 실린 것을 관측했다.
- **Neon 안에서 고칠 점 둘.**
  - "현재 상태" 문구는 사용자 지시의 기록이다(`AGENTS.md:7`, `CLAUDE.md:3`). 에이전트가 지어내지 않고 사용자가 확정한다. `aF/AGENTS.md:21`("요청하지 않은… 문서를 추가하지 않는다") 때문에도 사용자 요청이 전제다.
  - Gemini CLI가 `AGENTS.md`를 싣는지는 V2다. `GEMINI.md`는 지금 넣지 않는다.

**H1 정리.** `/Users/namdoo/CLAUDE.md:3-31`은 `<!-- agent-flow:start -->`–`<!-- agent-flow:end -->` 블록이다.
- `:6-13`은 v1 CLI `agent-flow status`를 먼저 돌리라고 하고, `:19`는 `push-pr → pr-watch → merge` 흐름을 적는다.
- 이 세션에 "프로젝트 지침"으로 실제 주입됐다.
- desk `AGENTS.md:11`(CI 금지, PR 전 확인)·`aF/AGENTS.md:14`("v1 `agent-flow` 개발은 하지 않는다")와 흐름이 다르다.
- **저장소 밖 사용자 환경 위생 경고일 뿐이다.** 채택 항목이 아니고 파일은 건드리지 않는다. Claude Code만 싣는 경로라 Claude 세션에만 생기는 비대칭이다.

### 쟁점 3 — Neon 채택 2 대 Fable R30: 기각

| 확인 항목 | 결과 | 근거 |
|---|---|---|
| `docs/handoff/` 파일 수 | 112 | Glob |
| `references/v1@b421c977/` 파일 수 | 366 | Glob(4 + 362) |
| 중첩 `AGENTS.md` | 1개 | `references/v1@b421c977/AGENTS.md` |
| `tests/`·`tools/`·`crates/`·`evals/`의 `rg`·`git grep` 호출 | **0건** | Grep "No matches found" |
| 같은 범위에서 두 경로를 가리키는 곳 | 주석·설명 2건 | `tests/test_uninstall.py:5`, `tests/fixtures/stack-detect/corpus.json:2` |

**기각 사유**

1. **필수 대조 대상을 숨긴다.**
   - `aF/AGENTS.md:23`은 "`guards-index.md`의 원문 guard를 읽고" v2 시험을 먼저 쓰게 한다.
   - `guards-index.md:7-14`의 정의 위치는 전부 `references/v1@b421c977/tests/…:<줄>`이다.
   - `README.md:10`은 `tests/`(97 파일)를 "원문 assertion 읽기"용으로, `:13`은 중첩 `AGENTS.md`를 "불변식의 원문"으로, `:14-19`는 `maintainer/`·`workflows/`·`profiles/`·`templates/`·`hooks/`·`skills/`를 용도와 함께 적는다.
   - Neon의 예외는 `README.md`와 `regression-ledger/`뿐이다. 자기 검증 기준 1번은 `tests/`·`AGENTS.md`·`skills/`·`hooks/`·`profiles/`·`workflows/`가 0건이기를 요구한다.
   - v2 시험이 그 경로를 실제로 인용한다(`tests/test_uninstall.py:5`).
2. **`docs/handoff/`도 지금은 가리키는 문서다.** `aF/AGENTS.md:5`·`:9`와 `CLAUDE.md:5`·`:7`이 그 안의 파일을 "따른다/읽는다"로 지시한다.
3. **도구 동작과 실익이 미확인이다.** 세 프로바이더에서 같게 듣는지는 V1이다. 근거로 든 "노이즈"는 이 감사의 TODO 검색뿐이다(24건 중 handoff 3 + references 10). 워커의 스텝·토큰 차이는 잰 적이 없다.
4. **구분은 이미 표지로 한다.** `aF/AGENTS.md:14`("보존된 인계 이력"), `:24`("읽기 전용 스냅샷"), `README.md:3`·`:30`.

Neon의 "의존성 0건" 주장은 호출 0건으로 맞다. 그러나 그것은 "무해하다"의 일부일 뿐 "필요하다"의 근거가 아니다.

### 쟁점 4 — 멀티에이전트 어댑터 현황: 새 어댑터 기각, `DESIGN.md §6.5` 정정 불필요

**사실**

| 위치 | 원문 |
|---|---|
| `af:af-host/src/lib.rs:26-32` | `enum Host { Claude, Codex, Omp, Pi, Generic }`. 닫힌 enum(`:3`, `:23`) |
| `lib.rs:35-44` | `KNOWN_HOSTS` 5종, `ADAPTERS = KNOWN_HOSTS` |
| `lib.rs:3-6` | Codex는 0.165.0 캡처 페이로드, OMP·Pi는 "unmeasured" |
| `lib.rs:74-81` | 세션 표지: `CLAUDECODE`, `CODEX_THREAD_ID`, generic `AF_HOST_SESSION`. OMP·Pi는 없음("no guessed markers", `:72-73`) |
| `af:af-review/src/launch.rs:17` | 리뷰어 풀 `["claude", "codex"]`. "OMP·Pi are outside the pool"(`:5-6`) |
| `af:af-cli/src/hook.rs:1551`, `:1601` | `comment_checker`는 `Host::Generic`이면 `Allow`. `prompt_context`는 `host != Host::Claude`면 `Allow` |
| `aF/crates/`의 `gemini` | 1건: `comment.rs:61`의 `MEMORY_DIRS`에 `".gemini"` |
| `D:1100` | "워커 프로바이더는 af 호스트 어댑터가 있는 것(claude, codex)만 고른다" (§6.5는 `D:1092-1102`) |
| `D:1210` (G2) | 비-Codex 프로바이더에 커널 샌드박스가 없다. 기본 `supervised`, `auto`·`full`은 Codex 샌드박스나 격리 러너(M7)에서만 |
| `D`·`C`·`G`·`M0`–`M6`의 `gemini` | **0건** |

**판정**

- **Gemini CLI는 코드와 정본 어디에도 이름으로 없다.** 닿을 수 있는 자리는 `Generic`뿐이고, Gemini CLI가 `AF_HOST_SESSION`을 내는지는 미확인이다.
- **새 어댑터 구현은 기각이다.** 닫힌 enum에 측정 없이 넣는 일이다. 코드 자체가 "no guessed markers"를 적는다.
- **A·J 경계는 이미 프로바이더 독립이다.** 호출자 유도는 cgroup 소속을 "환경 변수의 표지보다 먼저" 본다(`C:393`). 실행 게이트는 프로세스에 건다(`C:360-371`). 정본은 "host 종류·hook 유무에 따라 완료·경계 판정이 달라지는 코드 경로를 두지 않는다"(`aF/AGENTS.md:50`)고 적는다. 프로바이더마다 다른 것은 B 보조(주석 알림, `prompt-context`)와 선택 가능한 워커 목록뿐이다.
- **`D:1100`은 정합 오류가 아니라 M0–M6의 범위 결정이다.** 괄호 속 `claude, codex`는 `ADAPTERS` 5종보다 좁지만, 리뷰어 풀·`D:220`(T5)과 맞는다. 정본 안에 반대 서술이 없다. 범위를 넓히는 것은 사용자만 정할 수 있는 결정이고(`D:191`, `D:196`), 지금 넓히면 G2(`D:1210`)의 격리 전제를 함께 바꿔야 한다.
- **참고.** "Gemini CLI까지 동등 지원"은 현재 정본에 없다. 넣으려면 사용자 결정(UD급)과 설계 변경 절차가 따로 필요하다.

---

## 2. 공통 감사 영역 통합 검증 (원문 재대조 요약)

### 2.1 Claim-to-Code 역매트릭스·외부 1차 원문 대조

| 주장 | 재대조 | 근거 |
|---|---|---|
| 노출 13%, 94% 무시·6% 행동, 그중 83% 미요청 | 일치 | `GA:30-33` |
| 41% 닫힘(32% + 9%) + 2%, 57% 열림(61% 조회·39% 수정) | 일치 | `GA:34-37` |
| +70% 스텝, +77% 토큰, +105% 대기, p<0.0001 | 일치 | `GA:38-41` |
| 정리 에이전트: 6개월, 수천 건, 승인율 95% 초과 | 일치 | `GA:52` |
| Chroma 18개 모델, 길이에 따른 불균일 저하. 전 실험에 18개가 다 들어가지는 않음 | 일치 | `CR:33`, `CR:493` |
| 방해 문장 하나도 성능 저하 | 일치 | `CR:236` |
| focused ~300토큰 대 full ~113k | 일치 | `CR:285-293` |
| shuffled haystack이 더 낫다 | 일치. Fable의 `CR:264-265`는 실제 `CR:263`·`:274` | — |
| "실사용 전부는 아니다" | 일치 | `CR:433` |
| 코드 측 핵심 줄 | 일치 | `graph.rs:48-64`(kind 15종), `:1125-1150`(V12), `:1204`(V04), `:1265`(V07), `:1693`(fuel 110), `:1432`; `next.rs:10`, `:656-716`, `:1093`, `:1408-1438`, `:1831`; `render.rs:16-23`, `:44`, `:47`, `:257-268`, `:296-302`, `:325-327`; `comment.rs:44-46`, `:511-531`; `write_scope.rs:1-5`; `budget.rs:66`, `:83-85`; `launch.rs:29-60`; `prompt.rs:59-63` |

초안 수치 정정:
- `agentFlow`의 `TODO|FIXME|HACK|XXX`는 24건 / 17파일이다(Fable 일치). `references/` 몫은 10건이다. Neon의 "9건"은 자기가 나열한 줄 10개와 어긋난다.
- `(TODO|FIXME)\((bug|b)/`는 두 저장소에서 두 초안 파일 밖 0건이다.
- `design/SPEC/notes/`는 지금 10개다(두 초안 포함).

### 2.2 주의 분산 표면과 `af scope exec` 읽기·컨텍스트 경계

- **워커 잎의 읽기에는 경계가 없고 설계 결정이다.** Landlock은 쓰기 계열만 다룬다(`C:422`). "실행 범위(cgroup)는 격리가 아니다… 범위 안의 워커도 호스트의 파일을 읽을 수 있다"(`D:1219`).
- **verify·리뷰어만 열거한 읽기 집합이다**(`profile.rs:4-6`, `:17-23`). 허용한 하위 트리에서 일부만 도려낼 수 없다(`profile.rs:5`).
- **af가 조립하는 프롬프트는 닫혀 있다.** 사람·에이전트 문자열은 suffix의 태그 블록에만 들어간다(`render.rs:18-21`, `:47`).
- **호스트 세션 사용량은 제어기 예산 밖이다**(`budget.rs:66`, `:83-85`). 비용 천장은 M7에 A로 배치돼 있다(`D:265`).
- **최악은 재작업과 비용이다.** 거짓 완료는 생기지 않는다(`D:436`, `D:384`).

두 초안의 결론(공백은 실재하나 메우지 않는다)은 일치하고 원문과 맞다.

### 2.3 엔티티-관계 홉 반증

- 두 초안 모두 최대 2홉으로 결론 냈다(Fable 20행, Neon 14행).
- 재확인한 닻: `card_state`는 af 안의 순수 함수로 평평한 필드를 낸다(`C:592-608`). 투영은 테이블 4개에 스냅숏 통째 교체다(`C:960-967`). 표 밖의 저장은 결함이다(`D:326`). 투영 DB는 캐시다(`D:222`).
- Neon의 `M3.md:22` 인용은 V6이라 기대지 않았다. 결론은 위 네 줄로 선다.

### 2.4 제어 경계(Option A 대 B)와 멀티에이전트 필터

- **Option B는 이미 닫혀 있다.** `next()`의 보류(`next.rs:656-716`), 실행 게이트(`C:360-371`), 역할 동사 제한(`C:881`), 출처 검사(`C:899-908`, `M2:137-139`, `M3:82-84`), `actions[].argv` 그대로 호출(`C:937`, `M1:222-223`), "끄면 실패" 시험(`M1:294-295`, `M2:64`·`:66`), B-off 행렬(`M2:195`, `M2:209`).
- **잔여 둘은 제안 없음.** `main`의 사람 주체 유도는 환경 표지다(`principal.rs:5-7`, `:43-55`). M0 계약이 닫는다(`C:391-404`). 워커 잎의 `decision answer`는 M-15의 의도적 결정이다(`C:405`, `D:1570`).
- **`DC-1`은 이미 추적 중이다**(`FD:41`, `:344`). 중복 제안하지 않는다.
- **필터 적용.** Claude 전용 장치(`guard-archive.mjs`, `/sweep`, `prompt-context`)는 전부 기각이다. 살아남은 둘은 문서 계층뿐이다.

---

## 3. 최종 채택 항목 상세

### A1 — `DESIGN.md` 워커 승인 경로 서술 정정 (`D:234`, `D:1065`)

| 요건 | 내용 |
|---|---|
| 1. `§3.6` 분류 | 새 장치가 아니다. 서술 대상 "워커 잎은 사람이 아니다(T19)"는 **A**다(`D:440`) |
| 2. B 제거 트리거 | 해당 없음 |
| 3. 배치·무충돌 | **M0**(계약 §5.3, `M0:247`). 절차는 `G:159-175`의 "문서의 불일치"(`G:167`)이고 `D:1748` 표에 한 줄. `CONTRACTS.md`·`M0`–`M6`·코드 무변경이라 `abort_model.py`·`gates_model.py` 재실행 대상이 아니다. `render.rs` 미접촉(`RENDER_FORMAT` `two-layer/7` 불변). UD1(`D:200`)·R-1(`D:384`)·R1(`FD:285`)과 무관. desk `AGENTS.md:17`과 충돌 없음 |
| 4. 자동 검증 | ① `rg -n '건넨 토큰' design/DESIGN.md` → 0건(지금 2건: `:234`, `:1065`). ② `rg -c '건네받은 토큰으로 대신 승인하는 길은 없다' design/SPEC/CONTRACTS.md` → 1(계약 불변). ③ 정답을 고정하는 시험 `test_worker_leaf_is_not_human`(`M0:247`), `test_surface_marker_ignored_in_scope`(`M1:154`). 구현 여부는 V9 |
| 5. 정본 변경·알림 | **`DESIGN.md` 변경이다. 사용자 알림 필요**(`design-change` 이슈). 방향은 `D:148`·`C:404`가 이미 고정해 새 결정 승인은 필요 없다. 계약과 `M0`–`M6`은 바뀌지 않는다 |

### S1 — `agentFlow/AGENTS.md` 단일 원본화 + `CLAUDE.md` 포인터화

범위:
- `CLAUDE.md:3`에만 있는 현행 규칙(자격 증명 금지, main 병합·비용 지출 승인)과 현재 상태를 `AGENTS.md`로 옮긴다.
- 11-05 중단 문단과 낡은 기준을 두 파일에서 걷는다. 이력은 Git 기록에 남아 있다.
- `CLAUDE.md`는 `@AGENTS.md` 포인터로 줄인다.
- 불변식·"하지 않을 것"·측정·환경(`AGENTS.md:18-61`)은 그대로 둔다.

| 요건 | 내용 |
|---|---|
| 1. `§3.6` 분류 | **B**(저장소 문서 위생). `D:431`의 질문에 "아니오": 꺼도 `run.done`·중단·원장·비밀 보증이 깨지지 않는다 |
| 2. `remove_when` / B-off | `remove_when`: 포인터 `CLAUDE.md`는 Claude Code가 `AGENTS.md`를 직접 싣는 것이 확인되면 지운다(지금은 V2). B-off: 포인터를 지운 트리에서 `sh tools/local-ci.sh` 통과. 루트 지침 파일은 gate 입력이 아니어야 한다(`aF/AGENTS.md:50`) |
| 3. 배치·무충돌 | **`agentFlow` 병렬 위생**(문서만). `crates/` 미접촉이라 `render()` prefix 불변. desk의 모델·계약·UD1·R-1·R1과 무관. 지킬 것: `aF/AGENTS.md:21`(사용자 요청이 전제), `:15`(2026-12-02 전 원격 발행 중지 → 로컬). 코드·시험이 인용하는 문장(`:40`, `:42`, `:45`. 인용처 `af-boundary/src/lib.rs:24`·`:33`, `tests/test_hooks.py:1178`, `tests/test_composition.py:72`) 보존. `tests/test_package.py:11`의 `NON_DISTRIBUTED_FILES = ("AGENTS.md",)` 유지 |
| 4. 자동 검증 | ① `rg -Fxc '@AGENTS.md' CLAUDE.md` → 1, `CLAUDE.md` 3줄 이하. ② `rg -n '62d3f0c2\|미수용 N1\|사용자 중단 — 2026-11-05' AGENTS.md CLAUDE.md` → 0건. ③ `rg -c '^- INV-[1-9] ' AGENTS.md` → 9(지금 `:28-36`의 9줄). ④ `rg -c '자격 증명' AGENTS.md` ≥ 1, `rg -c '비용 지출' AGENTS.md` ≥ 1(지금 둘 다 0). ⑤ `sh tools/local-ci.sh` 통과(인자는 V10) |
| 5. 정본 변경·알림 | desk의 `CONTRACTS.md`·`DESIGN.md`·`M0`–`M6` 변경이 **아니다**. 그래도 **사용자 승인이 필요하다**: "현재 상태" 문구(재개 여부, 기준 SHA)는 사용자 지시의 기록이라 사용자가 확정한다 |

한계: Gemini CLI 등이 `AGENTS.md`를 싣는지는 V2다. 그 확인 전에는 `GEMINI.md`를 추가하지 않는다.

---

## 4. 최종 결론 요약표

**최종 채택 2건, 최종 기각 25건, 저장소 밖 사용자 환경 참고 1건.**

| ID | 항목 | 최종 판정 | 사유 한 줄 | 직접 근거 | 정본 변경·사용자 알림 |
|---|---|---|---|---|---|
| A1 | `DESIGN.md` 승인 경로 두 줄 정정 | **채택** | 변경 목록·계약·시험과 반대인 낡은 줄 | `D:148`, `D:234`, `D:1065`; `C:397`, `C:404`; `M0:247`; `M1:154` | `DESIGN.md` 변경. 알림 필요, 새 결정 없음 |
| S1 | `aF/AGENTS.md` 단일 원본 + `CLAUDE.md` 포인터 | **채택(조건부)** | 현행 규칙 둘과 재개 줄이 `CLAUDE.md`에만 있다 | `aF/CLAUDE.md:3`; `aF/AGENTS.md:3-8`(해당 문구 0건); desk `CLAUDE.md:1-3` | desk 정본 아님. 사용자 승인 필요 |
| X1 | 외부 워크플로우 그래프 패턴·ADK | 기각 | 이미 충족 | `graph.rs:48-64`, `:1204`, `:1265`; `next.rs:1-22`; `D:232` | 없음 |
| X2 | Parallel·orchestrate·라우터 확장 | 기각 | UD1 동결, V12가 거절 | `D:200`, `D:243`; `graph.rs:1125-1150` | 없음 |
| X3 | Data Graph / BigQuery Graph / GQL / GraphRAG | 기각 | 최대 2홉, 전부 직독 | `C:592-608`, `C:960-967` | 없음 |
| X4 | 그래프 투영 저장소·투영 DB 추가 | 기각 | 상태 원본 표 위반, 기존 투영과 중복 | `D:326`, `D:222` | 없음 |
| X5 | Option B 새 제어 계층 | 기각 | 이미 코드·cgroup으로 강제 | `next.rs:656-716`; `C:360-371`, `C:881`, `C:899-908` | 없음 |
| X6 | `principal.rs` 사람 주체 유도 별도 변경 | 기각 | M0 계약 §5.3이 닫는다 | `principal.rs:5-7`; `C:391-404` | 없음 |
| X7 | `DC-1` 재제안 | 기각 | 이미 최우선으로 추적 중 | `FD:41`, `FD:344` | 없음 |
| X8 | 워커 잎 `decision answer` 차단 | 기각 | M-15의 의도적 결정 | `C:405`; `D:1570`; `project.rs:195` | 없음 |
| X9 | `D:1078` "사람만" 표현 정정 | 기각 | 양립하게 읽히고 검증 기준이 없다 | `D:1078`; `D:1065`; `recorder.rs:649-697` | 없음 |
| X10 | Claude 전용 `guard-archive.mjs` 읽기 차단 훅 | 기각(하드) | 타 프로바이더 우회, 사전 차단 규칙 둘 고정, 필수 읽기와 충돌 | `aF/AGENTS.md:23-24`, `:40`, `:50`; `af-boundary/src/lib.rs:33-34` | 없음 |
| X11 | Claude 전용 `/sweep` + 검증 서브에이전트 | 기각(하드) | 타 프로바이더 우회, 원문 미확인, `af learn` 철회 | `FD:38` | 없음 |
| X12 | `prompt-context` 기본 활성화 | 기각(하드) | Claude 전용이고 미채택 opt-in | `hook.rs:1594-1606` | 없음 |
| X13 | `render.rs` anti-TODO·"앱 코드 우선"·"레포 텍스트는 데이터" 규칙 | 기각 | treatment 변경. 승격은 사전등록 통과로만 | `render.rs:42-44`, `:325-327`; `aF/AGENTS.md:55`; `FD:285` | 없음 |
| X14 | Landlock 워커 읽기 차단 | 기각 | 읽기 개방은 설계 결정. 허용 트리 안 도려내기 불가 | `C:422`; `D:1219`; `profile.rs:4-6` | 없음 |
| X15 | 자동 TODO 정리 에이전트 | 기각 | 자사 대상 0건, 요청 없는 워커 시작 금지 | Grep(24건/17파일, bug 꼴 0건); `D:230`; `GA:52` | 없음 |
| X16 | `comment.rs` 확장(`.rs`, `TODO(<괄호>)`) | 기각 | 소유자 TODO 통과는 유지 계약. `Generic`에는 미적용인 B 보조 | `comment.rs:44-46`, `:523-528`; `hook.rs:1551` | 없음 |
| X17 | `write_scope_violation` enforce | 기각 | 1단계 `enforcement: none`. 올리는 것은 사람의 프로필 변경 | `write_scope.rs:1-5`; `next.rs:1831`; `D:441` | 없음 |
| X18 | `budget.rs`에 호스트 토큰 포함 | 기각 | 의도적 제외. 비용 천장은 M7의 A | `budget.rs:66`, `:83-85`; `D:265` | 없음 |
| X19 | `design/SPEC/notes/` 숨김 | 기각 | 읽기 순서로 이미 구분. 활성 설계 노트 포함 | desk `AGENTS.md:3`; notes Glob 10건 | 없음 |
| X20 | M7 주의산만 신규 원장 스키마·측정 캠페인 | 기각 | 새 측정 계획 금지 | `D:454`, `D:264`, `D:1516` | 없음 |
| X21 | Context Rot 추가 장치·haystack 결과 적용 | 기각 | render 상한으로 충족. 과제 도메인 불일치 | `next.rs:1093`; `render.rs:51-65`; `CR:263`, `CR:433` | 없음 |
| X22 | 티켓 상태 줄·빌드마다 커밋·새 세션·메모리 만료 | 기각 | 이미 충족이거나 금지된 방향 | `D:326`, `D:336`, `D:228`; `next.rs:1408-1438`; `aF/AGENTS.md:46` | 없음 |
| X23 | `aF/.ignore`로 handoff·v1 스냅샷 검색 제외 | 기각 | 필수 대조 대상을 숨긴다. 도구 동작·실익 미확인 | `aF/AGENTS.md:23`; `README.md:10`, `:13-19`; `guards-index.md:7-14`; `tests/test_uninstall.py:5` | 없음 |
| X24 | 새 호스트 어댑터(Gemini CLI 등) 구현 | 기각 | 닫힌 enum에 측정 없는 추가 | `af-host/src/lib.rs:26-32`, `:72-81` | 없음 |
| X25 | `DESIGN.md §6.5` 프로바이더 범위 정정 | 기각 | 정합 오류가 아니라 범위 결정. 넓히면 G2 전제가 바뀐다 | `D:1100`, `D:1210`; `launch.rs:17`; 정본 `gemini` 0건 | 넓히려면 사용자 결정 필요 |
| H1 | `/Users/namdoo/CLAUDE.md:3-31`의 v1 `agent-flow` 블록 | **저장소 밖 참고** | Claude 세션에만 주입되는 다른 흐름의 지시 | `/Users/namdoo/CLAUDE.md:6-13`, `:19`; desk `AGENTS.md:11`; `aF/AGENTS.md:14` | 저장소 변경 없음. 처리 여부는 사용자 판단 |

**사용자에게 필요한 것은 둘이다.**
1. A1: `design-change` 이슈로 `D:234`·`D:1065`를 정정하는 것을 알림으로 받는다.
2. S1: `agentFlow`의 현재 상태 문구(재개 여부와 기준 SHA)를 확정해 준다.
