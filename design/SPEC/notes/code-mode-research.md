# Code Mode 심층 조사 및 AgentFlow Desk Rust 구현 타당성 평가

- **작성일**: 2026-11-19
- **대상 저장소**: `agentflow-desk` (설계 7판 최종본 기준) 및 `agentFlow` (Rust v2)
- **조사 범위**: Claude/Anthropic(Programmatic Tool Calling · MCP Code Execution · Claude Code Tool Search), OpenAI Codex(`codex-code-mode` · `codex-code-mode-host` · V8 gRPC 아키텍처), Pi(`earendil-works/pi` `@earendil-works/pi-codemode` QuickJS-WASI) & Oh-My-Pi(`can1357/oh-my-pi` 영속 Bun/Python eval 커널), 보조 비교(`@cloudflare/codemode`, `with-hide/hide`), 그리고 AgentFlow Desk 네이티브 Rust 구현 타당성·불변식 정합성·마일스톤 로드맵.
- **표기 원칙**: `[코드 확인]`은 원격/로컬 원본 소스·바이너리에서 직접 확인한 사실, `[문서 확인]`은 공식 엔지니어링 글·문서·PR 기록에서 확인한 사실, `[추정]`은 정적 분석 기반 추정이다. 로그인 파일·자격 증명(`~/.claude*`, `~/.codex*`, `auth.json`)은 일절 읽거나 접근하지 않았다.

---

## 0. 핵심 결론 (Executive Summary)

1. **타당성 판정: 기술적으로 구현 가능(Feasible)하나, v7 M0–M6 코어 `af`에 직접 넣지 않는 것이 타당하다.**
   - **기존 결정(`DESIGN.md` §0.6 T17, §10.1)의 재확인 + 정교화**: AgentFlow Desk는 자체 LLM 추론 루프를 갖지 않고 공식 프로바이더 CLI(`claude`, `codex`)를 `af scope exec`로 감싸 실행한다(`IMPLEMENTER-GUIDE.md` §1). 따라서 턴 내부의 다중 도구 연쇄를 대체하는 Code Mode는 기본적으로 **프로바이더 하네스의 책무**이며, Codex는 이미 Rust+V8 기반 `codex-code-mode-host`를 내장하고 있고 Claude Code는 `ENABLE_TOOL_SEARCH=auto:10` 지연 로딩을 제공한다.
   - **자체 Rust Code Mode가 가치를 갖는 조건**: M2–M3 이후 다수 프로젝트·브라우저·외부 MCP 도구가 누적되어 **비-Codex 프로바이더(Claude Code 등)나 PM/Orchestrator 세션에서 MCP 스키마 토큰 점유율과 왕복 지연이 실측 병목으로 확인될 때**(M7+ 착수 조건), 코어 `af`가 아닌 **별도 선택 바이너리(`af-codemode`, Class B 능력 보조)** 형태의 **Code Mode MCP 프록시 서버**로 도입하는 것이 유일하게 아키텍처 경계를 해치지 않는 경로다.
2. **권장 Rust 런타임 및 프로세스 모델**:
   - **엔진 1순위(보안·결정성·musl 균형)**: **`wasmtime` + 사전 컴파일된 `quickjs-wasi` WASM 모듈** (Pi `@earendil-works/pi-codemode`의 이중 격리 + 결정적 WASI 시계/PRNG 패턴을 네이티브 Rust로 구현). 순수 Rust 호스트, 네이티브 fuel metering/epoch interruption(무한 루프 및 `while(true) await null` 차단), WASI 무권한(zero-capability) 격리, `musl` 정적 빌드 호환(~8–15 MiB).
   - **엔진 2순위(초경량 필요 시)**: **`rquickjs` (QuickJS-NG)** — ~2–6 MiB `musl` 정적 바이너리, 1 ms 미만 기동. 단, C FFI 메모리 안전성 보완을 위해 반드시 잎 안의 일회성 하위 프로세스 + Landlock/seccomp로 감싸야 한다.
   - **비권장**: **`v8` / `deno_core`** — Codex가 채택한 엔진이지만 로컬 실측 기준 `codex-code-mode-host` 단독 바이너리만 **67 MiB**(`aarch64-apple-darwin`)에 달하며 `musl` 정적 크로스컴파일 비용이 극심하다(`agentFlow/AGENTS.md`의 "단일 정적 musl 바이너리 `af`" 제약과 정면 충돌).
   - **프로세스 모델(필수)**: 상주 공유 데몬이 아니라 **워커/역할/task 잎(`run-<run>/worker-*` 등) 내부에서 띄우는 일회성 하위 프로세스 + stdio 파이프 IPC**여야만 등급 A cgroup v2 `cgroup.kill`의 "프로세스 0"(`P1a`/`P1b`) 보증을 지킨다.
3. **M1 즉시 반영 권장(코드 모드 구현 없이 얻는 안전성 보강)**:
   - Codex 워커를 `af scope exec`로 띄울 때 **`--no-daemon`** 및 로컬 `grpc+stdio://` 모드를 강제해야 한다. Codex가 공유 백그라운드 `app-server` 데몬(`daemon_auto_start = true`)이나 외부 `--code-mode-host` URL에 붙으면 그 호스트 프로세스가 워커 cgroup 잎 밖에 떠 있어 `CONTRACTS.md` §0의 범위 탈출 예외에 빠진다.
   - `DESIGN.md` §10.1의 무비용 원칙(CodeDen MCP 도구 축소, PM 요약 도구 단일화)과 Claude Code의 `ENABLE_TOOL_SEARCH=auto:10`을 우선 활용하고, 실제 토큰 점유율을 측정한 뒤 M7+에서 `af-codemode` 도입을 재검토한다.

---

## 1. Code Mode 패러다임의 기원과 4대 생태계 총괄 비교

전통적 LLM 도구 호출("표준 핑퐁 루프")은 두 가지 구조적 한계에 부딪힌다:
1. **정의 팽창(Definition Bloat)**: 수십 개 MCP 서버(수백~수천 개 도구)의 JSON 스키마를 프롬프트에 선적재하면 대화 시작 전부터 30K~150K+ 토큰을 소모하고 도구 선택 정확도가 급락한다.
2. **중간 결과 오염(Intermediate Context Pollution) 및 왕복 지연**: `모델 → 도구 A → 원시 결과 전체를 컨텍스트에 주입 → 모델 → 도구 B`가 반복되어 불필요한 로그·대용량 JSON이 컨텍스트를 채우고 추론 왕복 지연이 선형 증가한다.

Cloudflare가 2025년 `@cloudflare/codemode`와 V8 Isolate(`DynamicWorkerExecutor` + Workers RPC)로 대중화한 **Code Mode**는 도구 집합을 **코드 API(TypeScript/JS 또는 Python)** 로 가상화하여 모델이 짧은 스크립트 한 편으로 루프·분기·병렬 호출(`Promise.all` / `asyncio.gather`)·로컬 필터링을 수행하고 **최종 정제 결과만 컨텍스트로 반환**하게 만든다.

### 4대 생태계 (+ Cloudflare · Hide) 구조 비교표

| 축 | Claude / Anthropic (API PTC & Claude Code) | OpenAI Codex (`openai/codex`) | Pi (`earendil-works/pi`) | Oh-My-Pi (`can1357/oh-my-pi`) | Cloudflare (`@cloudflare/codemode`) | Hide (`with-hide/hide`) |
|---|---|---|---|---|---|---|
| **핵심 메커니즘** | ① API **Programmatic Tool Calling** (`code_execution_20260120`) + **Tool Search** (`defer_loading`)<br>② CLI **MCP Tool Search** (`ENABLE_TOOL_SEARCH=auto:10`) + `Bash` | 네이티브 Rust gRPC **Code Mode Host** (`codex-code-mode-host`) + V8 셀(Cell) 실행(`exec`/`wait`/`terminate`) | 공식 패키지 **`@earendil-works/pi-codemode`** v1.5.2 (QuickJS-WASI 샌드박스 + `coding-agent` 내장 확장) | 영속 상태형 **`eval` 도구** (Python IPython/러너 + Bun JS 영속 커널 + 호스트 도구 브리지) | `createCodeTool` + `search()`/`execute()` 프로그레시브 디스커버리 | 자체 Code Mode 없음. **Rust 워크스페이스/PTY 홀더**(`hide-holder`)로 Claude/Codex/Pi/OMP CLI 감싸기 |
| **스크립트 언어** | API: Python (`asyncio`)<br>Claude Code: Bash / (실험적 JS Code Mode) | JavaScript (ESM 모듈 + 호스트 프리로드) | JavaScript (async 함수 본문 + `// @options:` 헤더, Lark 문법 지원) | Python (`py`) 및 JavaScript/TS (`js`, Bun) | TypeScript / JavaScript | 해당 없음 (CLI 위임) |
| **런타임 엔진** | API: Anthropic 클라우드 컨테이너<br>CLI: 로컬 OS 셸 + bubblewrap/Seatbelt | **V8** (`v8` crate, `v8_enable_sandbox`, `--jitless` 선택, `deno_core_icudata`) | **`quickjs-wasi` 3.6.2** (WASM으로 컴파일된 QuickJS) | **Bun** 프로세스/워커 + **Python** 영속 커널 | **Cloudflare Workers V8 Isolate** | 해당 없음 (OS 프로세스 + `portable-pty`) |
| **실행 격리 모델** | API: 원격 컨테이너<br>CLI: OS 샌드박스 + `PreToolUse` 훅 | 별도 OS 바이너리(`codex-code-mode-host`, 67 MiB) + V8 글로벌 제거(`Atomics`/`SAB`/`Wasm`/`console` 삭제) + env 스크럽 | 실행당 새 `node:worker_threads` + **WASI 무권한** + JS 내장 프로토타입 동결(lockdown) + Cloudflare DO 호환 | 영속 하위 프로세스/워커 (패키지 설치 가능, 격리보다 기능성 우선; 타임아웃 시 강제 종료로 VM 상태 소실) | 요청당 V8 Isolate (FS 없음, env 없음, 기본 `fetch` 차단) | 계정 폴더 격리(`CODEX_HOME`, `PI_CODING_AGENT_DIR`) + PTY/화면 규칙 관측 |
| **호스트↔도구 IPC** | API: 컨테이너 일시정지 → `tool_use` 반환 → `tool_result` 재주입 | **HTTP/2 gRPC over stdio** (`grpc+stdio://`) 또는 원격 `grpc://IP:PORT` (`codex.code_mode.v1.proto`) | `worker_threads` `postMessage` + `SharedArrayBuffer` 인터럽트 플래그 (JSON 직렬화) | 호스트 내부 도구 브리지(`tool-bridge.ts`, `shell-bridge`, `agent-bridge`, `mcp/eval-namespaces`) | Workers RPC 바인딩 | PTY 입출력 및 훅/어댑터 계약 |
| **상태 유지** | `code_execution_20260120`에서 REPL 상태 유지 | 세션 내 `store()`/`load()` 및 셀(`cell_id`) `yield_control()`/`wait` | 트랜잭션형 `store()`/`load()` (성공 시에만 `storeWrites` 반환; 값 256 KiB / 총 1 MiB 상한) | 영속 Python/Bun 커널 메모리 유지 (스페큘레이티브 섀도 셀 포함) | Isolate 단명 (외부 상태/DO 위임) | 세션별 외부 CLI `--resume`/`--session` |
| **결정적 재생** | 미지원 | 롤아웃 트레이스 기록(PR #60122, #61338) | **네이티브 `deterministic` 모드** (`vm.ts`: 가상 WASI 시계, 시드 `mulberry32` PRNG, UTC, `seq` 순차 전달, prelude 해시 지문) | 미지원 | 미지원 | 해당 없음 |
| **주요 근거** | Anthropic Engineering (2025-11-04, 2025-11-24), 로컬 `claude 2.1.327` | `openai/codex` `codex-rs/code-mode*`, 로컬 `codex-cli 0.170.0` | `earendil-works/pi` `packages/codemode/*` | `can1357/oh-my-pi` `packages/coding-agent/src/{tools/eval.ts,eval/*}` | `@cloudflare/codemode` | `with-hide/hide` `Cargo.toml`, `hide-agent-adapter/agents/*.toml` |

---

## 2. 생태계별 심층 분석

### 2.1 Claude / Anthropic: Code Execution with MCP · Programmatic Tool Calling · Claude Code

Anthropic은 **플랫폼 API 레벨**과 **로컬 CLI(Claude Code) 레벨**에서 서로 다른 보완적 기제를 발전시켰다.

#### (1) "Code execution with MCP" (2025-11-04) 및 "Advanced Tool Use" (2025-11-24) `[문서 확인]`
- **출처**:
  - Anthropic Engineering, *"Code execution with MCP: Building more efficient agents"* (2025-11-04): `https://www.anthropic.com/engineering/code-execution-with-mcp`
  - Anthropic Engineering, *"Introducing advanced tool use on the Claude Developer Platform"* (2025-11-24): `https://www.anthropic.com/engineering/advanced-tool-use`
- **핵심 3대 기능**:
  1. **Tool Search Tool (`defer_loading: true`)**: 도구 정의를 초기 컨텍스트에 싣지 않고 Regex/BM25 기반 검색으로 필요 시점에만 주입한다. 보고된 절감치는 도구 정의 토큰 **~85% 감소**(~72K → ~8.7K 토큰).
  2. **Programmatic Tool Calling (PTC)**: `code_execution_20250825`(초기 Bash/파일/PTC)에서 **`code_execution_20260120`**(REPL 상태 유지 및 최적화)으로 진화. 도구 정의에 `"allowed_callers": ["code_execution_20260120"]`를 지정하면 Claude가 단일 턴에서 Python `asyncio.gather` 스크립트를 작성해 Anthropic 호스팅 샌드박스 컨테이너에서 실행한다.
     - 컨테이너가 도구를 호출하면 실행이 일시정지되고 API가 클라이언트에 `tool_use` 블록을 반환하며, 클라이언트가 돌려준 결과는 **모델의 메인 컨텍스트가 아니라 실행 중인 스크립트 메모리로만 주입**된다. 최종 `stdout` 요약만 모델 컨텍스트에 도달한다.
     - 공식 벤치마크: BrowseComp/DeepSearchQA 등 에이전트 검색 과제에서 **정확도 +11%, 입력 토큰 -24%**, 대용량 MCP 워크플로 예시에서 **150,000 → 2,000 토큰** 절감.
  3. **Tool Use Examples**: JSON Schema만으로 표현하기 어려운 호출 관례를 예시로 보강.
- **중요한 보안 주석 `[문서 확인]`**: Anthropic 공식 문서 자체가 `allowed_callers`는 **모델 행동 유도 및 토큰 최적화 수단일 뿐 하드 API 보안 경계가 아니므로**, 클라이언트 핸들러가 직접 호출 거부 및 권한 검증을 별도로 수행해야 한다고 명시한다.

#### (2) Claude Code CLI (로컬 확인: `2.1.327`, `/Users/namdoo/.local/bin/claude`) `[코드 확인]`
- Claude Code CLI는 로컬 터미널 환경에서 실행되며, API의 클라우드 Python 컨테이너(`code_execution_20260120`) 대신:
  - **MCP Tool Search (`ENABLE_TOOL_SEARCH`)**: `auto` / `auto:10`(기본값: MCP 도구 설명이 컨텍스트의 10%를 넘으면 자동 지연 로딩 활성화) / `true` / `false`로 대량 MCP 서버의 컨텍스트 세금을 차단한다.
  - **`--mcp-config`, `--allowedTools`, `--disallowedTools`, `--bare`, `--permission-mode`**: CLI 옵션으로 도구 표면을 제어한다(로컬 `claude --help` 확인).
  - **로컬 실행 및 훅**: 실제 코드/명령 실행은 `Bash` 도구와 OS 샌드박스(Linux bubblewrap, macOS Seatbelt), 그리고 `PreToolUse`/`PostToolUse` 훅 경계로 통제한다.
- **AgentFlow Desk 함의**: `DESIGN.md` §0.5 UD2에 따라 AgentFlow Desk는 API 키 직접 호출이 아닌 **사용자의 로컬 공식 Claude Code CLI**를 하위 프로세스로 띄운다. 따라서 Claude 워커는 Anthropic API의 클라우드 PTC 컨테이너를 자동 사용하지 않으며, 로컬 MCP 도구가 많아질 때 `ENABLE_TOOL_SEARCH=auto:10` 또는 MCP 레이어에서의 Code Mode 프록시가 유효한 레버가 된다.

---

### 2.2 OpenAI Codex: Rust + V8 + gRPC-over-stdio (`codex-code-mode-host`)

OpenAI Codex(`https://github.com/openai/codex`)는 **Rust 생태계에서 상용 수준으로 공개된 가장 완성도 높은 네이티브 Code Mode 구현**이다. 로컬 `codex-cli 0.170.0`과 `openai/codex` 최신 소스를 직접 분석한 결과는 다음과 같다.

#### (1) 크레이트 구조 및 바이너리 실측 `[코드 확인]`
`openai/codex/codex-rs/`는 Code Mode를 4개 크레이트로 명확히 분리했다:
1. **`codex-code-mode-protocol`** (`codex-rs/code-mode-protocol/src/grpc/codex.code_mode.v1.proto`):
   - `service CodeModeHost`: `OpenSession`(스트림 임대; 드롭 시 세션 및 활성 셀 자동 종료), `CloseSession`, `SubscribeToToolCalls`(도구 이름 필터링 독립 HTTP/2 스트림), `CompleteToolCall`(응답별 독립 HTTP/2 스트림 — 대용량 출력의 head-of-line blocking 방지), `Execute`(스트림: `ExecutionStarted` → `ExecutionOutcome{yielded|terminated|completed}`), `Wait`, `YieldObservation`, `CancelWait`, `Terminate`, `GetProcessMetrics`.
   - `SessionCellExecutionLimits{max_yield_time_ms, max_heap_size_bytes}`, `max_pending_delegate_calls`(기본 1,024), `heartbeat_interval_s`(PR #61385), `catalog_revision`(PR #61846 도구 카탈로그 재사용).
2. **`codex-code-mode-runtime`** (`codex-rs/code-mode-runtime/`):
   - 핵심 의존성: **`v8 = { workspace = true, features = ["v8_enable_sandbox"] }`**, `deno_core_icudata`, `tokio`, `serde_json`.
   - **`v8_init.rs`**: 프로세스 전역 V8 초기화. `V8JitMode::Enabled | Disabled`(`--jitless` 플래그 지원), 특정 V8 내장 정렬 버그 회피용 `--no-maglev --no-turbolev --no-turbo-inline-array-builtins` 고정.
   - **`runtime/globals.rs`**: 새 V8 컨텍스트에서 **`console`, `Atomics`, `SharedArrayBuffer`, `WebAssembly`를 전역에서 명시 삭제**한다. 대신 `tools`, `ALL_TOOLS`(지연 데이터 프로퍼티 — PR #61845), `text`, `content`, `image`, `audio`, `generatedImage`, `store`, `load`, `notify`, `yield_control`, `exit`, `setTimeout`/`clearTimeout`만 노출하고, 도구별 신뢰 JS 프리로드(`ToolPreload`, PR #62430)를 평가한다.
   - **Yield/Wait 셀 모델**: 단일 스크립트가 오래 걸리거나 비동기 대기할 때 `yield_control()` 또는 `yield_time_ms` 초과로 셀(`cell_id`)을 살려 둔 채 모델에 제어권을 돌려주고, 모델이 이후 `wait`/`terminate`로 관측을 이어간다.
3. **`codex-code-mode-host`** (`codex-rs/code-mode-host/src/main.rs`):
   - 별도 실행 파일 `codex-code-mode-host`로 빌드된다. `--listen` 인자로 `grpc+stdio://`(기본 `stdio`) 또는 `grpc://IP:PORT`를 받는다(PR #62476 *"Use gRPC for all code-mode host connections"*).
   - **로컬 바이너리 크기 실측** (`@openai/codex-darwin-arm64`, `codex-cli 0.170.0`):
     - `codex`: **271 MiB**
     - `codex-code-mode-host`: **67 MiB** (V8 + ICU + tonic/axum/otel 포함)
4. **`codex-code-mode` & `codex-core/src/code_mode_host.rs`**:
   - **`ProcessOwnedGrpcCodeModeSessionProvider`**: `HostConnection::spawn()`이 `codex-code-mode-host --listen grpc+stdio://`를 자식 프로세스로 띄우고 `tokio::io::join(stdout, stdin)` 위에 HTTP/2 gRPC 채널을 올린다.
   - 보안·수명 조치: `command.process_group(0)`, `kill_on_drop(true)`, `scrub_non_inheritable_env_vars()`, 핸드셰이크/메트릭 실패 시 `Status::unavailable` 분리, 새 세션 수락 시에만 죽은 호스트 재생성.
   - **기능 플래그 현황** (로컬 `codex features list` 실측):
     - `code_mode_host`, `code_mode_host_grpc`, `code_mode_host_output_truncation`, `code_mode_interrupt`: **`stable` / `true`**
     - `code_mode`, `code_mode_only`, `code_mode_tool_search`, `code_mode_prewarm`: **`under development` / `false`**
   - 주요 관련 PR: `#26063`(V8 런타임 격리 리팩터), `#45915`(Guardian 정책에 Code Mode 래퍼 투명화), `#59590`(공유 호스트 용량 안전 확장), `#60157`(증분 도구 정의), `#61845`/`#61846`(카탈로그 지연 구성·재사용), `#62430`(도구별 JS 프리로드), `#62476`(전 연결 gRPC 통일).

#### (2) AgentFlow Desk 등급 A 격리 관점의 결정적 발견 `[코드 확인]`
`codex-rs/app-server/src/code_mode_host.rs`와 `codex --help`를 보면 Codex는 **두 가지 호스트 토폴로지**를 갖는다:
1. **`CodeModeHostTransport::Local` (`--no-daemon`)**: `codex` 프로세스가 `codex-code-mode-host --listen grpc+stdio://`를 **자기 직계 자식**으로 띄운다. AgentFlow Desk가 `af scope exec`로 `codex --no-daemon`을 `run-<run>/worker-<attempt>` cgroup 잎 안에서 실행하면, `codex-code-mode-host` 역시 **자동으로 같은 잎의 구성원**이 되어 `cgroup.kill` 한 번에 원자적으로 소멸한다(`P1a`/`P1b` 유지).
2. **공유 백그라운드 데몬(`daemon_auto_start = true`) / 원격 호스트(`--code-mode-host http://...`, `--remote`)**: 이미 잎 밖에 떠 있는 공유 서버나 외부 호스트에 작업을 위임한다. 이는 `CONTRACTS.md` §0의 *"이미 떠 있는 다른 서비스에 부탁해 만든 프로세스는 담기지 않는다"* 위반 경로가 되어 취소 후 잔여 실행이 남을 수 있다.
- 또한 `agentFlow/docs/design/proposals/multi-host.md:50`이 지적하듯, Codex에서 `PostToolUse` 훅이 exit 2를 내면 code-mode 중첩 프라미스가 거절될 수 있으므로, agentFlow 훅의 **"post 훅 무조건 exit 0"** 규약은 Codex Code Mode 활성화 시에도 반드시 지켜야 한다.

---

### 2.3 Pi (`earendil-works/pi`) & Oh-My-Pi (`can1357/oh-my-pi`)

Pi 생태계는 두 갈래로 분화되어 있으며, 둘은 Code Mode 구현 철학이 선명하게 다르다.

#### (1) Pi (`earendil-works/pi`, 구 `badlogic/pi-mono`) — `@earendil-works/pi-codemode` v1.5.2 `[코드 확인]`
Mario Zechner가 만든 Pi는 원래 4개 기본 도구(`read`, `write`, `edit`, `bash`)와 1,000토큰 미만의 극소 시스템 프롬프트("Bash is all you need")로 유명했으나, 현재 모노레포(`https://github.com/earendil-works/pi`)는 `packages/codemode`, `packages/mcp`, `packages/durable`을 일급 패키지로 포함한다.

- **핵심 구현 (`packages/codemode/package.json`, `README.md`, `src/runtime/{vm.ts,host.ts,prelude-source.ts}`)**:
  - **엔진**: **`quickjs-wasi@3.6.2`** (QuickJS를 WASI/WebAssembly로 컴파일). 의존성이 `quickjs-wasi` **단 하나**이며 pi 코어에 의존하지 않는 독립 MIT 패키지다.
  - **실행 모델 3종**:
    - `CodemodeSandbox` (Node/Bun): **실행당 새 `node:worker_threads` 워커 + 새 QuickJS WASM 인스턴스** (`host.ts`). 폭주 스크립트(마이크로태스크 루프 포함)를 `SharedArrayBuffer` 인터럽트 플래그 + `worker.terminate()`로 격리 종료한다.
    - `RemoteCodemodeSandbox` (Cloudflare Workers/Durable Objects): 원격 DO에서 동일 VM 실행.
    - `InlineCodemodeSandbox`: 호출 스레드 인라인 실행.
  - **이중 보안 격리 (`prelude-source.ts`, `vm.ts`)**:
    1. **WASM/WASI 무권한**: FS·네트워크·환경변수·타이머 일체 없음. 대기 중인 호스트 호출이 없는데 스크립트가 끝나지 않으면 `stalled()`로 즉시 감지.
    2. **JS 영역 잠금(Lockdown)**: 스크립트 실행 전 모든 내장 글로벌과 프로토타입(`Array.prototype.toJSON` 등)을 재귀 동결하되, JS "override mistake"(`this.name = ...` 등)를 회피하는 접근자(accessor)로 안전하게 처리한다. 호스트 브리지 함수는 클로저 내부에 은닉.
    3. **자원 상한**: `MAX_STACK_SIZE` 512 KiB, `MAX_OUTPUT_CHARS` 16 MiB, `MAX_OUTPUT_ITEMS` 100,000, `store` 키당 256 KiB / 전체 1 MiB. `shouldInterrupt()`는 QuickJS 옵코드 카운터뿐 아니라 **프라미스 잡 배치 사이에서도 폴링**해 `while (true) await null` 공격을 차단한다.
  - **트랜잭션형 `store`/`load`**: VM 자체는 영속 저장소를 갖지 않는다. 호스트가 스냅샷(`options.store`)을 넘기고, 스크립트가 **성공했을 때만** 변경분 `result.storeWrites = { set, delete }`를 반환한다(실패 시 무효).
  - **결정적 재생 모드(`vm.ts` `data.deterministic`) — AgentFlow Desk와 가장 닮은 설계**:
    - `packages/durable` 재시작 재생을 위해 WASI `clock_time_get`(가상 단조 시계 `startedAt` / `now`, 컨텍스트 생성 시 `seed + 1` 고정)과 `random_get`(`mulberry32` 시드 PRNG), UTC 타임존, `WeakRef`/`FinalizationRegistry` 제거, `seq` 순차 결과 전달 버퍼링, 그리고 `FNV-1a` prelude 해시 + 엔진 버전 지문(`fingerprint`)을 구현했다.
  - **소스 포맷**: 첫 줄 `// @options: {"max_output_tokens": 2000, "timeout_ms": 30000}` 지원 + 문법 제약 프로바이더용 Lark 문법(`CODEMODE_SOURCE_GRAMMAR`).
  - **코딩 에이전트 결합**: `packages/coding-agent/src/extensions/codemode/`가 내장 확장으로 등록되며 `packages/mcp` 도구들을 `tools.*` 네임스페이스로 노출한다.

#### (2) Oh-My-Pi (`can1357/oh-my-pi`, `omp`) — 영속 Bun/Python `eval` 커널 `[코드 확인]`
Can Bölük(Stencil Labs)의 배터리 포함 포크 `oh-my-pi`는 Pi의 QuickJS-WASI `codemode`와 다른 길을 택했다:
- **구현 (`packages/coding-agent/src/tools/eval.ts`, `eval-backends.ts`, `src/eval/{js,py}/`)**:
  - 단일 `eval` 도구가 **`"py"`(Python 영속 커널)** 와 **`"js"`(Bun 영속 커널)** 두 백엔드를 제공한다.
  - 커널 내부에서 호스트의 에이전트 도구를 호출하는 방대한 브리지 계층을 둔다: `tool-bridge.ts`, `shell-bridge.ts`, `agent-bridge.ts`, `workpool-bridge.ts`, `budget-bridge.ts`, `judgment-bridge.ts`, `mcp/eval-namespaces.ts`, `speculation/cell-session.ts`(추측 실행 섀도 셀).
  - `package-installer.ts`로 런타임 패키지 설치까지 허용한다.
- **트레이드오프**: 데이터 분석·복합 자동화·스페큘레이션에는 강력하지만, **격리 경계가 약하다**(전체 Bun/Python 런타임). `executor.ts` 주석에 드러나듯 동기 코드 무한루프 시 워커를 강제 종료해야 하고 영속 VM 상태가 통째로 유실된다. 또한 AgentFlow Desk의 단일 코어·결정성·비밀 분리 원칙과는 정반대 방향(호스트 안에 또 하나의 거대 실행/판단 엔진 구축)이다.

#### (3) Hide (`with-hide/hide`) — Rust 워크스페이스/프로세스 홀더 참조 패턴 `[코드 확인]`
`with-hide/hide`는 25개 크레이트(`hide-holder`, `hide-host`, `hide-agent-adapter`, `hide-agent-hooks`, `hided` 등)로 구성된 순수 Rust 데스크톱 터미널 워크스페이스다.
- 자체 LLM Code Mode 런타임을 만들지 않고, **`hide-agent-adapter/agents/{claude-code,codex,pi,omp,...}.toml`** 선언적 매니페스트로 외부 CLI를 감싼다.
- 계정·자격 증명을 폴더 단위로 분리(`CODEX_HOME`, `PI_CODING_AGENT_DIR`, `isolated_home = true`)하고, `hide-holder`가 PTY 프로세스 수명과 화면 상태(`working`/`blocked`/`idle`)를 추적한다.
- **교훈**: Rust 데스크톱/하네스가 여러 프로바이더 CLI를 통합 제어할 때는 **프로바이더 내부의 도구 실행 엔진을 복제하지 않고 프로세스 격리·자격 증명 분리·수명 관리에 집중**하는 것이 유지보수성과 안전성 면에서 압도적으로 유리하다(AgentFlow Desk의 T3/T5/T17과 합치).

---

## 3. AgentFlow Desk 네이티브 Rust Code Mode 타당성 평가

### 3.1 AgentFlow Desk 불변식 및 제약 조건 대조

AgentFlow Desk(설계 7판) 및 `agentFlow` Rust v2의 핵심 불변식은 다음과 같다:

| 불변식 / 계약 | 근거 | Code Mode 도입 시 충돌 위험 | 필수 충족 조건 |
|---|---|---|---|
| **단일 코어 (`af` 동사만 상태 변경)** | `IMPLEMENTER-GUIDE.md` §1·§3.1, `CONTRACTS.md` §7.5, `INV-6` | Code Mode 스크립트가 원장(`ledger.jsonl`, `control.jsonl`, `abort.intent`)을 직접 읽거나 쓰면 두 번째 코어가 생김 | VM에 원장/상태 경로 FS 접근 **0**. 상태 조회·전이는 오직 호스트 브리지가 핀 고정된 `af` 바이너리를 호출하는 것으로 제한 |
| **등급 A cgroup v2 격리 (`P1a`/`P1b`)** | `CONTRACTS.md` §0, §4.1–§4.5, `M0.md` §6 | 상주 공유 `codemode-host` 데몬(예: `app-server` 공유 호스트)을 범위 밖에 띄우면 `cgroup.kill` 시 프로세스 0 보증 붕괴 | **공유 데몬 금지.** Code Mode 프로세스는 반드시 워커/역할/task 잎(`run-*/worker-*` 등)의 직계 자식으로 띄워 cgroup 상속 보장 |
| **Landlock cgroup2 쓰기 차단 & §5.3 주체 유도** | `CONTRACTS.md` §5.3, §5.4 | 잎 안 스크립트가 `af continue --approve`, `sweep`, 감시자 떼기, 승격, `run-tasks`를 우회 호출하려 시도 | 잎 안에서 실행되므로 Landlock과 `/proc/self/cgroup` 기반 §5.3 주체 판정이 OS 레벨에서 자동 적용(환경변수 위조 불가). 호스트 브리지도 잎 밖 권한 승격 금지 |
| **자격 증명 분리 (`K1`–`K5`) & 비밀 검사** | `DESIGN.md` §9.3, §10.1, `agentFlow/AGENTS.md` `secret_shaped()` | 모델 생성 스크립트가 환경변수·토큰·`~/.claude*`·`~/.codex*`를 직접 읽어 유출 | VM 내 env 완전 비움(WASI zero-cap / `scrub_non_inheritable_env_vars`). 자격 증명은 호스트 밖/어댑터에 머물고 VM은 도구 인자/정제된 결과만 주고받음(Cloudflare/Pi 브리지 모델) |
| **Class B(능력 보조) 분리** | `DESIGN.md` §3.6, `IMPLEMENTER-GUIDE.md` §3.14, `M2.md` M2-9 | Code Mode가 안전·중단·판정 경로에 섞이면 모델 발전 시 은퇴 불가 및 행렬 붕괴 | Code Mode는 **순수 Class B**. A 경로(`abort`, `reconcile`, `scope`, `next()`)는 Code Mode 설정을 읽지 않음. Code Mode를 꺼도 M0–M2 행렬 100% 통과 |
| **결정적 실행·재생 (`INV-1`, `INV-2`, `M0.md` §7)** | `agentFlow/AGENTS.md`, `M0.md` §7 | 스크립트 내부 비결정성(시각·난수)이 원장 바이트에 새어 들어가면 `af replay` / 바이트 비교 실패 | 스크립트 실행 흔적은 세션 I/O이며 원장에 적지 않음(`CONTRACTS.md` §5.3(2), T18). 필요 시 Pi식 결정적 WASI 시계/PRNG로 감사 로그까지 결정화 가능 |
| **정적 `musl` 단일 바이너리 `af`** | `agentFlow/AGENTS.md` §환경 | `v8`/`deno_core`를 `af`에 링크하면 +50–80 MiB 팽창 및 `musl` 정적 크로스빌드 파괴 | **`af` 본체에 JS/WASM 엔진을 링크하지 않는다.** 별도 선택 바이너리(`af-codemode`) 또는 독립 크레이트(`crates/af-codemode`)로 분리 |

### 3.2 Rust 런타임 옵션 상세 비교

AgentFlow Desk가 향후 자체 Rust Code Mode 런타임을 구축할 경우의 4가지 선택지 비교:

| 평가 기준 | 옵션 A: `wasmtime` + `quickjs-wasi` (Pi 패턴의 Rust화) | 옵션 B: `rquickjs` (QuickJS-NG C 바인딩) | 옵션 C: `v8` / `deno_core` (Codex 패턴) | 옵션 D: `boa_engine` (순수 Rust JS) |
|---|---|---|---|---|
| **호스트 메모리 안전성** | **최상** — 순수 Rust 호스트 + WASM 선형 메모리 소프트웨어 결함 격리(이중 벽) | **중하** — C 코드베이스(QuickJS) FFI 경계. OS 프로세스 격리 필수 | **상** — V8 샌드박스(`v8_enable_sandbox`), 단 거대 C++ 공격면 | **최상** — 100% 순수 Rust, C/C++ FFI 없음 |
| **무한루프·자원 제어** | **최상** — 네이티브 **fuel metering** + **epoch interruption** (마이크로태스크 폭주 포함 정확 차단), 선형 메모리 상한 | **중상** — `set_memory_limit` + `set_interrupt_handler` (프라미스 잡 루프 별도 폴링 필요) | **상** — `heap_limits` + `terminate_execution` + `--jitless` | **하** — 세밀한 fuel/선점 인터럽트 훅 부족 |
| **결정적 재생 지원** | **최상** — WASI `clock_time_get`/`random_get` 호스트 임포트 교체만으로 Pi `vm.ts`와 동등한 결정성 달성 | **중** — `Date`/`Math.random` JS 글로벌 패치 필요(엔진 내부 시드 주의) | **중** — V8 내부 시드·시간 훅 별도 작업 필요 | **중** — 커스텀 호스트 훅 필요 |
| **`musl` 정적 바이너리 크기** `[추정]` | **~8–15 MiB** (Cranelift JIT 포함; Pulley 인터프리터·사전컴파일 시 더 축소) + `quickjs.wasm` (~1 MiB) | **~2–6 MiB** (가장 가벼움. `musl-gcc`/`zig cc` 필요) | **~50–80 MiB** (실측 `codex-code-mode-host` 67 MiB). `musl` 정적 빌드 극난 | **~15–25 MiB** (ICU 유니코드 테이블 내장). `musl` 빌드 가장 단순 |
| **콜드 스타트 / 실행 속도** | 수 ms (사전 컴파일된 WASM 모듈 캐시 시 1 ms 내외) / 인터프리터 속도 | **< 1 ms** / 빠른 인터프리터 | 수~수십 ms / **최고(JIT)** (단, 도구 I/O 지배 워크로드에선 체감 미미) | 수 ms / 상대적으로 느림 |
| **표준 호환성 (ES2023+)** | **상** (QuickJS ES2023 `async/await` 완비) | **상** (QuickJS-NG ES2023 + Tokio 비동기) | **최상** (최신 V8 + ESM 모듈) | **중상** (지속 개선 중) |
| **AgentFlow Desk 적합도** | **★★★★★ (1순위 권장)** | **★★★★☆ (초경량 대안)** | **★★☆☆☆ (`af` 철학·크기와 부적합)** | **★★★☆☆ (순수 Rust 강제 시)** |

> **핵심 통찰**: Code Mode 스크립트는 CPU 집약 연산기가 아니라 **도구 호출 오케스트레이션 접착제(glue code)** 다. 전체 지연의 95% 이상은 하위 도구(파일 I/O, `git`, 브라우저, MCP 네트워크) 대기에서 발생하므로 V8의 JIT 이점(67 MiB 비용)보다 **`wasmtime + quickjs-wasi`의 이중 샌드박스 + fuel metering + 결정적 WASI + `musl` 친화성**이 AgentFlow Desk 요구에 압도적으로 맞는다.

### 3.3 프로세스 아키텍처: "잎 내부 일회성 stdio 하위 프로세스" (Anti-Daemon 원칙)

엔진 선택과 **독립적으로**, AgentFlow Desk에서 가장 중요한 설계 결정은 **프로세스 수명과 cgroup 소속**이다:

```text
[호스트: 터미널 또는 데스크톱 러너]  (범위 밖)
   └─ af scope exec --run <run> --role worker --attempt 1 -- <provider CLI>
        └─ [cgroup v2 잎: <root>/run-<run>/worker-1]  + Landlock(cgroup2 쓰기 차단)
             ├─ <provider CLI> (예: claude / codex --no-daemon)
             │    ├─ (Codex 사용 시) codex-code-mode-host --listen grpc+stdio://   ← 같은 잎!
             │    └─ (향후 M7+ 선택 시) af-codemode mcp-server (stdio)              ← 같은 잎!
             │         └─ [실행당 일회성 자식 프로세스 또는 Wasmtime 인스턴스]       ← 같은 잎!
             │              ├─ WASI 무권한 (FS 0, Net 0, Env 0)
             │              ├─ fuel / memory / wall-timeout 상한
             │              └─ JSON-RPC over stdio ←→ af-codemode 브리지 ←→ 허용된 MCP/읽기 도구
             └─ (취소 시) af abort → <root>/run-<run>/cgroup.kill = 1
                  ⇒ worker + codex-code-mode-host + af-codemode + 모든 손자 프로세스 원자적 0!
```

**이 구조가 모든 불변식을 구조적으로 강제하는 이유**:
1. **원자적 중단 (`P1a`/`P1b`)**: `af-codemode`가 워커(또는 역할 세션)의 MCP stdio 자식으로 뜨므로, 별도 범위 가입이나 `cgroup.procs` 쓰기가 전혀 필요 없다(잎 안 프로세스는 cgroup에 쓸 수 없다는 `CONTRACTS.md` §4.3·§5.3 준수). `af abort`의 `cgroup.kill` 한 번에 모든 스크립트 실행이 0이 된다.
2. **자격 증명 분리 (`DESIGN.md` §10.1 우려 해소)**: `DESIGN.md` §10.1이 우려한 *"모델이 쓴 스크립트가 도구의 자격 증명을 쥐고 돈다"*는 문제는 **VM 내부에 자격 증명을 넣지 않고 호스트 브리지(MCP 서버 측)가 도구 호출만 대행**하는 Pi/Cloudflare 모델로 해결된다. 단, 브리지가 호출하는 외부 도구 자체가 자격 증명을 갖는다면 그 도구의 권한 경계(예: GitHub 읽기 전용 vs 쓰기, `file:` 스킴 차단)는 여전히 브리지 정책으로 고정해야 한다.
3. **권한 에스컬레이션 원천 차단 (§5.3)**: 설령 스크립트가 브리지를 통해 `af`를 호출하더라도, 브리지와 그 자식 모두 `run-<run>/worker-*` 또는 `role-pm-*` 잎 안에 있으므로 `af`가 `/proc/self/cgroup`에서 자동으로 워커/역할 주체로 판정한다(`approve`, `merge`, `promote`, `sweep`, `run-tasks` 일괄 거부).
4. **단일 코어 & 결정적 재생 (`M0.md` §7)**: `af-codemode`는 `af-core`·`ledger.jsonl`과 완전히 분리된 **MCP 어댑터 계층(Class B)** 이다. `enabled: false`로 끄면 프로바이더가 기존 개별 MCP 도구를 직접 호출할 뿐 `af` 원장 바이트와 상태 기계는 1바이트도 달라지지 않는다.

---

## 4. 성능 · 토큰 · 지연 트레이드오프 분석

| 시나리오 | 표준 도구 호출 | Tool Search (`defer_loading` / `ENABLE_TOOL_SEARCH`) | Code Mode (`af-codemode` / `codex-code-mode` / `pi-codemode`) |
|---|---|---|---|
| **단발성 도구 호출 (1–2회)**<br>예: 파일 1개 읽기·수정, `af status` | **최적** (추가 코드 생성·VM 기동 오버헤드 없음) | 동등 | **손해** (래퍼 JS 작성 출력 토큰 + 샌드박스 기동 지연 추가) |
| **대규모 도구 카탈로그 (30–500+ MCP 도구)**<br>예: 브라우저 12개 + GitHub + 다중 프로젝트 도구 | **최악** (30K–150K 토큰 선적재, 선택 정확도 저하) | **매우 우수** (~85% 정의 토큰 절감, 샌드박스 불필요) | **최적** (`search` + `execute` 2개 도구 ~1K 토큰으로 압축) |
| **다단계 팬아웃·필터링·집계**<br>예: 20개 파일/이슈 조회 후 조건 필터링, 브라우저 다단계 DOM 검사 | **나쁨** (20회 모델 왕복 + 원시 데이터 컨텍스트 오염) | **보통** (정의만 줄고 중간 결과 오염·왕복 지연은 그대로) | **최적** (1–2턴 완료, 입력 토큰 24–90% 절감, 중간 노이즈 격리) |
| **AgentFlow Desk 현재(M0–M2) 워커 표면** | 이미 최소 표면 (`af continue` 요약 ≤2 KiB, `--routing --brief` 348 B, 워커 MCP 2개) | Claude Code 기본 `auto:10`으로 충분 | **현재 ROI 낮음** — 도구 수가 적고 `Bash` + Codex 자체 Code Mode가 이미 존재 |

---

## 5. 권장 통합 로드맵 (M0–M7)

v7 설계(`IMPLEMENTER-GUIDE.md` §8)는 **마지막 설계 회차**이며, M0–M6 계약을 불필요하게 흔들지 않는 것이 최우선이다.

| 단계 | Code Mode 관련 조치 | v7 계약 변경 필요 여부 | 근거 및 검증 |
|---|---|---|---|
| **M0** | **아무것도 추가하지 않음.** `af` 범위·게이트·중단·결정적 실행 완성에 집중. | 없음 | `DESIGN.md` T17, `M0.md` |
| **M1** (C6, C1) | ① **무비용 원칙 적용**(`DESIGN.md` §10.1): 워커 기본 CodeDen MCP 도구 축소(진행 보고·질문만 기본, 브라우저 12종은 작업 요구 시 활성).<br>② **Codex 격리 보장**: `af scope exec`가 Codex CLI를 감쌀 때 **`--no-daemon`**(로컬 `grpc+stdio://` 호스트 강제)을 확인해 Codex 내장 `codex-code-mode-host`가 `worker-*` 잎 밖으로 탈출하지 않게 검증.<br>③ **Claude Code**: MCP 도구 연결 시 `ENABLE_TOOL_SEARCH=auto:10` 동작 확인. | 없음 (C6 래퍼 인자·관측 범위 내) | `CONTRACTS.md` §0·§4.3, `openai/codex` `code_mode_host.rs` |
| **M2–M3** | **측정만 수행** (`agentFlow` 원칙 6 "측정 없이는 기본값이 아니다"). PM·Orchestrator·다중 프로젝트 환경에서 `af-host/src/usage.rs` 트랜스크립트 관측으로 도구 정의 토큰 비율과 다단계 도구 왕복 횟수를 축적. | 없음 | `DESIGN.md` §10.1 "다시 볼 조건", `M2.md` M2-9 |
| **M4–M6** | 변경 없음. (참고: 등급 C·D/macOS에서는 cgroup v2 프로세스 0 보증이 없으므로, 추후 Code Mode 프로세스 도입 시에도 등급 A에서 먼저 검증하고 등급 D는 프로세스 그룹 `setpgid` + 부모 사망 감시로 한정.) | 없음 | `CONTRACTS.md` §21 |
| **M7+** (조건부 착수) | **착수 조건 충족 시** (`af metrics`에서 비-Codex 워커/PM의 MCP 스키마가 컨텍스트의 ≥10–15%를 점유하거나 다중 MCP 왕복이 실측 병목일 때):<br>• 독립 크레이트/바이너리 **`crates/af-codemode`** (`wasmtime` + `quickjs-wasi`, 별도 `musl` 정적 바이너리) 구현.<br>• **Code Mode MCP Server** (`codemode_search`, `codemode_exec`)로 노출하여 Claude/Codex/PM 모두에 동일 적용.<br>• **Class B 등록표(`DESIGN.md` §0.8, §3.6)** 에 정식 등재: `policy.pinned`로 run별 고정, `off` 시 행렬 100% 통과, 일회성 잎 내부 자식 프로세스 실행, Pi식 `deterministic` WASI 옵션 내장. | `policy.pinned` 키 추가 시 `IMPLEMENTER-GUIDE.md` §8 `design-change` 절차 경유 (단, 순수 호스트 MCP 설정으로만 두면 코어 계약 변경 0) | `DESIGN.md` §0.8·§3.6, `earendil-works/pi` `packages/codemode` |

---

## 6. 참고 자료 및 1차 출처 목록

### 공식 문서 및 엔지니어링 글
- Anthropic Engineering (2025-11-04), *Code execution with MCP: Building more efficient agents*: `https://www.anthropic.com/engineering/code-execution-with-mcp`
- Anthropic Engineering (2025-11-24), *Introducing advanced tool use on the Claude Developer Platform*: `https://www.anthropic.com/engineering/advanced-tool-use`
- Cloudflare Agents SDK (`@cloudflare/codemode`), V8 Isolate & DynamicWorkerExecutor 패턴

### 오픈소스 저장소 · 코드 · PR (직접 확인)
- **OpenAI Codex (`https://github.com/openai/codex`)**:
  - `codex-rs/code-mode-protocol/src/grpc/codex.code_mode.v1.proto`
  - `codex-rs/code-mode/Cargo.toml`, `codex-rs/code-mode/src/lib.rs`
  - `codex-rs/code-mode-runtime/Cargo.toml` (`v8` + `v8_enable_sandbox`, `deno_core_icudata`), `src/v8_init.rs`, `src/runtime/globals.rs`, `src/service.rs`
  - `codex-rs/code-mode-host/Cargo.toml`, `src/main.rs`
  - `codex-rs/core/src/code_mode_host.rs` (`ProcessOwnedGrpcCodeModeSessionProvider`, `grpc+stdio://`, `process_group(0)`, `kill_on_drop(true)`)
  - `codex-rs/core/src/tools/code_mode/execute_handler.rs`, `codex-rs/tools/src/code_mode.rs`, `codex-rs/app-server/src/code_mode_host.rs`
  - PRs: `#26063`, `#45915`, `#59590`, `#60122`, `#60157`, `#60496`, `#61338`, `#61385`, `#61845`, `#61846`, `#61854`, `#62423`, `#62430`, `#62476`
  - 로컬 실측: `codex-cli 0.170.0` (`codex` 271 MiB, `codex-code-mode-host` 67 MiB, `codex features list`)
- **Pi (`https://github.com/earendil-works/pi`, 구 `badlogic/pi-mono`)**:
  - `packages/codemode/package.json` (`@earendil-works/pi-codemode` v1.5.2, `quickjs-wasi` 3.6.2), `packages/codemode/README.md`
  - `packages/codemode/src/runtime/vm.ts` (결정적 WASI 시계/PRNG, `shouldInterrupt`, `fingerprint`)
  - `packages/codemode/src/runtime/host.ts` (실행당 `worker_threads`, `SharedArrayBuffer` 인터럽트)
  - `packages/codemode/src/runtime/prelude-source.ts` (글로벌/프로토타입 lockdown, `store`/`load`·출력 상한)
  - `packages/coding-agent/src/extensions/codemode/*`, `packages/coding-agent/src/core/tools/*`, `packages/mcp/*`
- **Oh-My-Pi (`https://github.com/can1357/oh-my-pi`)**:
  - `packages/coding-agent/src/tools/eval.ts`, `eval-backends.ts`
  - `packages/coding-agent/src/eval/js/tool-bridge.ts`, `packages/coding-agent/src/eval/js/executor.ts`, `packages/coding-agent/src/eval/py/*`
- **Hide (`https://github.com/with-hide/hide`)**:
  - `Cargo.toml`, `contracts/agent-adapters.json`, `hide-holder/src/*`, `hide-agent-adapter/agents/{pi,codex}.toml`

### 로컬 설계 및 저장소 기준 문서 (읽기 전용 참조)
- `design/SPEC/IMPLEMENTER-GUIDE.md` (§1, §3, §8)
- `design/SPEC/CONTRACTS.md` (§0, §4, §5, §6, §7.5, §14, §18, §21, §25)
- `design/DESIGN.md` (§0.5 UD2, §0.6 T3/T5/T17, §0.8 M7, §3.6 A/J/B 부류, §10.1 코드 모드)
- `design/SPEC/M0.md` (§6.5, §7 결정적 실행)
- `/Users/namdoo/Developer/Aiproject/agentFlow/AGENTS.md` (`INV-1`–`INV-9`, 정적 `musl` 바이너리)
- `/Users/namdoo/Developer/Aiproject/agentFlow/docs/design/proposals/multi-host.md` (Codex `PostToolUse` exit 2 ↔ code-mode 중첩 프라미스 계약)
