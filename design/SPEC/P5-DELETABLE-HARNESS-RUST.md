# Phase 5 규범 명세: 삭제 가능한 하네스 및 순수 Rust 코어 (`P5-DELETABLE-HARNESS-RUST`)

- **상태:** Stage 3 아키텍처 정본 (`2026-11-25`)
- **적용 범위:** `crates/af-provider-exec` / `crates/af-harness-rt` (신설 Rust 코어), `app/` Desk 런타임·프로바이더·UI, `extensions/ext-mcp-{tasks,skills,files}/` (삭제 가능 능력 계층), 그리고 `~/.codeden` → `~/.agentflow-desk` 클린 슬레이트 경로 전환
- **상위 정본 관계:** 코딩 실행·상태 변경·원장·종료·보류 계약의 유일한 정본은 [`CONTRACTS.md`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/design/SPEC/CONTRACTS.md)이며, 비코딩 봇 플랫폼 전역 불변식 `I1`–`I10`과 Electron 메모리 규율 `E1`–`E5`의 정본은 [`P4-BOT-PLATFORM.md`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/design/SPEC/P4-BOT-PLATFORM.md)다. 본 문서는 Stage 3 구현의 규범이며, `CONTRACTS.md`와 충돌하는 경우 멈추고 `IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차를 따른다.
- **라이선스 및 클린룸 원칙:** 모든 외부 참조는 공개 OSS 저장소·표준 문서(`getpaseo/paseo` `Apache-2.0`, `elie222/rakazo` `Apache-2.0`, `earendil-works/pi` `MIT`, MCP `2026-07-28` 사양, Jediah Katz AI Engineer NYC 공개 발표 정리)로만 제한한다. 외부 비공개·상용 바이너리의 추출·역공학·식별자 차용을 일절 금지한다.
- **CLI 모델 확인 및 작성 출처 기록 (Provenance):**
  - 로컬 CLI 확인(`--version` / `--help` 읽기 전용 점검, 로그인/비밀 파일 미열람, 유료 API 호출 0회):
    - `/Users/namdoo/.local/bin/claude`: `2.1.332 (Claude Code)` — `--model <model>`(`'fable'`, `'opus'`, `'sonnet'` 별칭 또는 전체 모델명) 및 `--effort <level>`(`low, medium, high, xhigh, max`) 플래그 존재 확인.
    - `/Users/namdoo/.nvm/versions/node/v24.14.1/bin/codex`: `codex-cli 0.172.0` — `-m, --model <MODEL>` 및 `-c, --config <key=value>` 플래그 존재 확인.
    - `AGENTS.md` §3("유료 모델 호출 시험을 쓰지 않는다") 및 비밀 비접근 원칙에 따라 `fable-5.2` / `gpt-5.2` 원격 엔드포인트 호출 검증은 수행하지 않았다.
  - 본 명세서는 Antigravity 스웜 워커 `harness-architect`가 저장소 원문 코드·명세 및 공개 표준 문서를 직접 대조해 작성했다.

---

## Part 1 — Deep Invariants (물어보지 않은 핵심 불변식)

### 1.1 `getpaseo/paseo` (Apache-2.0) 클린룸 대조표: 무엇을 취하고 무엇을 버리는가

`getpaseo/paseo`(`LICENSE`: Apache License, Version 2.0)의 플러그인 서버 계약(`packages/plugin/src/server/contracts.ts`, `lifecycle.ts`)에서 **취하는 구조적 패턴**과 **거부하는 아키텍처 경계**를 명시적으로 분리한다.

| 구분 | Paseo 원형 (`packages/plugin/src/server/`) | AgentFlow Stage 3 판정 | 근거 및 제약 |
|---|---|---|---|
| **취함 (Take)** | `PluginSubscriptionContext<Event>`: `push(event)` + `signal: AbortSignal` 수명 결합(`signal` 중단 후 이벤트 드롭, 반환 Promise 종료 시 구독 닫힘) | **채택 (클린룸 Rust/TS 재설계)** | `trigger-pipeline.ts`와 `occurrence-outbox.ts`의 분산된 트리거 수명을 단일 `Subscription + AbortSignal` 파이프라인으로 수렴시킨다. |
| **취함 (Take)** | `PluginHookWorkspace.metadata` / `PluginHookAgent.metadata`: 플러그인 불투명 메타데이터(“Paseo never reads a key”) | **채택 (확장 계층 격리 경계)** | 코어는 확장(`ext-mcp-*`)의 내부 메타데이터를 정적 해석하지 않으며, 불투명 JSON 패스스루로만 다뤄 삭제 내성을 확보한다. |
| **거부 (Reject)** | `registerWorktreeManager`, `worktree.create.before` / `agent.create.before` / `agent.open.before` | **전면 거부** | 코딩 워크트리(`int-<run>`), `worktree-create.lock`, 실행 게이트, `af scope exec`는 오직 Rust `af` 코어만의 책임이다(`CONTRACTS.md` §3.4, §5.1). |
| **거부 (Reject)** | `PluginServerContext`의 중복 TypeScript 데몬형 `registerProvider` / `registerUsageSource` 라이프사이클 | **전면 거부** | TS 측 두 번째 코어 금지(`IMPLEMENTER-GUIDE.md` §1, `P4-BOT-PLATFORM.md` `I1`, `lint-single-core.mjs`). |
| **거부 (Reject)** | 플러그인 독자 UI DSL 및 렌더러 직접 구독 | **전면 거부** | UI는 Hyrum's Law 계약(§3.3) 및 Electron 메모리 불변식 `I8`(`E1`/`E2` 렌더러 타이머 0개)을 따른다. |

### 1.2 코딩 단일 코어(`af`) 및 비코딩 봇 경계 (`I1`, `I2`)

1. **상태 변경 단일 진입점:** `.agent-flow/` 원장(`ledger.jsonl`, `control.jsonl`, `abort.intent`, `aborted.json`, `tools.lock.json`, `run.lock`)을 쓰거나 코딩 워크트리를 관리하는 주체는 오직 `af` 바이너리뿐이며, Desk 서버는 [`apps/server/src/af/invoke.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/af/invoke.ts) 단일 경로만 통해 CLI를 호출한다(`lint-single-core.mjs` 강제).
2. **이중 완료 진실 분리:**
   - 코딩 실행 완료: 오직 `af` 원장의 `run.done`(`CONTRACTS.md` §2.1).
   - 비코딩 봇 산출물 완료: 오직 `deliverable.sealed`(`P4-BOT-PLATFORM.md` `I2`).
   - 모델의 완료 텍스트, 종료 코드 `0`, 또는 MCP `tasks/get`의 `completed` 단독 신호를 코딩 `run.done`이나 `deliverable.sealed`로 승격하지 않는다. MCP Task 완료는 해당 `bot_run_steps` 또는 `VALIDATED` 입력 증거로만 들어간다.

### 1.3 Rust ↔ TypeScript 차등 동치성 (Differential Parity)

- `crates/af-provider-exec`가 담당하는 3-tier 스코프 검증(`check-scope`), 양방향 하네스 해석(`resolve-harness`), 환경변수 비밀 제거(`sanitize-env`), 잠금 파일 해시·비밀 경로 검증(`verify-lock`), 상한 bounded NDJSON JSON-RPC 2.0 프레이밍(`frame-rpc`)은 [`app/packages/providers/src/util/execution-envelope.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/packages/providers/src/util/execution-envelope.ts) 및 [`agent-env.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/packages/providers/src/util/agent-env.ts)와 **동일한 골든 픽스처**에서 동일한 거부 코드(`unsupported`, `unknown_provider`, `unknown_harness`, `forbidden_path`, `line_too_long`)와 정규화 출력을 내야 한다.
- 현재 `execution-envelope.ts`는 `resolveNativeProviderExec()`가 `target/release/af-provider-exec`를 찾으면 `check-scope` 네이티브 검사를 선행 호출하고 미존재 시(`VITEST === "true"` 포함) TS 테이블(`SCOPE_TIER_BY_PROVIDER`)을 사용한다. Stage 3에서는 이 차등 동치성을 `Cargo` 크레이트 확장(`af-harness-rt` 또는 `af-provider-exec` 확장)에도 동일하게 확장한다.

### 1.4 1-폴더 삭제 적합성 시험 (1-Folder Deletion Fitness Test)

Jediah Katz 발표 정리(2026-10-19)의 **"Ship & Unship(설계부터 삭제 전제)"** 원칙을 구조적 불변식으로 승격한다:

> **불변식 (Unship Fitness):** `extensions/` 하위의 임의의 능력 폴리필/확장 폴더(`extensions/ext-mcp-tasks/`, `extensions/ext-mcp-skills/`, `extensions/ext-mcp-files/`, 또는 개별 shim 어댑터) 중 어느 하나를 `rm -rf`로 완전히 삭제해도,
> 1. Rust 코어(`cargo test --workspace && cargo build --release`)와 Desk 코어(`pnpm --dir app build && pnpm --dir app typecheck`)가 **오류 0건**으로 컴파일·통과해야 한다.
> 2. 코어는 해당 확장을 정적 `import` / `use` 하지 않는다(런타임 capability 협상 + 동적 레지스트리 등록으로만 연결).
> 3. 확장 부재 시 해당 기능은 조용한 실패가 아니라 **fail-closed capability 미지원(`unsupported` / `capability_unavailable`)**으로 격리된다.

---

## Part 2 — Raw Material Map (저장소 및 표준 원천 대조표)

### 2.1 현재 저장소 구현 경계 (직접 확인)

| 계층 / 영역 | 실제 경로 | 현재 책임 및 관측 사실 |
|---|---|---|
| **순수 Rust 실행 코어** | [`Cargo.toml`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/Cargo.toml), [`crates/af-provider-exec/src/*.rs`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/crates/af-provider-exec/src/main.rs) | Edition `2024`, `#![forbid(unsafe_code)]`, 외부 크레이트 0개(`std` 전용), `[profile.release]`(`opt-level="z"`, `lto="fat"`, `codegen-units=1`, `strip="symbols"`, `panic="abort"`). 릴리스 바이너리 실측 크기 **`420,912` 바이트(`~411.05 KiB` `< 1 MiB`)**. 7개 서브커맨드(`sha256`, `verify-lock`, `check-scope`, `sanitize-env`, `resolve-harness`, `frame-rpc`, `bench`)와 25개 단위 + 4개 CLI 통합 테스트 보유. |
| **프로바이더 실행 봉투** | [`app/packages/providers/src/util/execution-envelope.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/packages/providers/src/util/execution-envelope.ts), [`agent-env.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/packages/providers/src/util/agent-env.ts) | `ProviderScopeTier`(`scoped` = `claude`/`codex`, `unscoped` = `gemini`/`cursor`/`grok`/`opencode`/`generic-acp`, `external` = `agy`), `assertScopeSupported`가 네이티브 `af-provider-exec check-scope` 호출 후 TS 검증과 이중 집행. `agentEnv`는 `CODEDEN_*`/`AF_TEST_*`/비밀 접미사(`_KEY`, `_SECRET`, `_TOKEN`, `_PASSWORD`, `_PASS`, `_CREDENTIAL`, `_CREDENTIALS`, `_AUTH`) 제거. |
| **트리거 및 Outbox** | [`app/apps/server/src/bots/routines/trigger-pipeline.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/bots/routines/trigger-pipeline.ts), [`occurrence-outbox.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/bots/watches/occurrence-outbox.ts) | `TriggerSource`(`webhook`, `mcp_event`, `email`, `channel`, `watch`, `schedule`, `manual`), HMAC `timingSafeEqual`, 256 KiB 상한, `frameExternalData` 난수 경계 토큰(`taint=1`, `authorityCeiling <= 1`), `SqliteTriggerDedupStore` + `SAVEPOINT trigger_commit`, `enqueueOccurrenceAtomic` outbox 브리지. |
| **루프·워크플로 드라이버** | [`app/apps/server/src/bots/p45-wiring/run-driver.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/bots/p45-wiring/run-driver.ts) | `P45RunDriver`: 단일 서버 폴링 타이머(`pollIntervalMs = 5_000`, `unref?.()`, `draining` 재진입 가드), `OccurrenceOutbox.claimNextDue`, `HandoffDispatch`, `WorkflowRunner`, `ProgressiveSkillLoader`, `LazyToolCatalog`, `estop` fail-closed 검사, `AFDESK_B_OFF=1` Class B 스위치. |
| **MCP 서버 & 러너 프록시** | [`app/apps/server/src/mcp/endpoint.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/mcp/endpoint.ts), [`registry.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/mcp/registry.ts), [`app/apps/runner/src/mcp/proxy.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/runner/src/mcp/proxy.ts) | 러너 `handleMcpRequest`가 Bearer 세션 토큰 검증 후 `HttpMcpUpstream`/`LinkMcpUpstream`으로 서버 `/mcp`에 Streamable-HTTP 전달. 현재 서버 `endpoint.ts`는 `capabilities: { tools: { listChanged: false } }`만 선언하며 `extensions` (`tasks`, `skills`, `files`)와 `resources`는 미탑재 상태. |
| **스킬 및 보안 경계** | [`app/apps/server/src/bots/scenarios/progressive-skill-loader.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/bots/scenarios/progressive-skill-loader.ts), [`app/apps/server/src/bots/box/credential-broker.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/bots/box/credential-broker.ts) | `skill_search`/`skill_activate`/`skill_read_reference`/`skill_run_script` 메타 도구 4종, `bot_skill_catalog`(`git_commit` 40-hex + `tree_sha256` 64-hex + `pinned_by='owner'`). `CredentialBroker`는 `https:` 강제, `ALLOWED_AUTH_HEADER_NAMES` 허용 목록, `redirect: "manual"`, 재기동 시 `af_tok_*` 무효화. |
| **경로·DB 스키마** | [`app/apps/server/src/paths.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/paths.ts), [`app/apps/server/src/db/schema-p4.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/db/schema-p4.ts), [`schema-p45.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/db/schema-p45.ts) | 현재 `paths.ts`는 `CODEDEN_HOME` → `~/.codeden`, `codeden.db`를 사용. `schema-p4.ts`/`schema-p45.ts`에 `provider_bindings`, `bots`, `bot_approvals`, `bot_runs`, `bot_run_steps`, `bot_skill_catalog`, `bot_occurrences`, `bot_outbox_deliveries`, `workflow_runs`, `desk_flags` 존재. **`bot_mcp_tasks` 및 `shim_firings` 테이블은 Stage 3 신설 대상.** |
| **정적 린트·메모리 게이트** | [`app/scripts/lint-single-core.mjs`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/scripts/lint-single-core.mjs), [`lint-renderer-memory.mjs`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/scripts/lint-renderer-memory.mjs), [`bench-desk-memory.mjs`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/scripts/bench-desk-memory.mjs) | `lint-single-core.mjs`(`AF_SPAWN_ALLOWLIST`에 `invoke.ts` 단일 허용), `lint-renderer-memory.mjs`(전역 리스너/옵저버 누수 및 렌더러 폴링 금지), `bench-desk-memory.mjs`(`bots-10-idle`, `bots-3-active-fake`, `tray-only`, `--max-bounded-heap-mb 256`, `--max-server-heap-mb 512`). |

### 2.2 Stage 3 신설 영속 테이블: `bot_mcp_tasks` 및 `shim_firings`

기존 Drizzle 스키마(`app/apps/server/src/db/schema-p45.ts`, `P4-BOT-PLATFORM.md` `A-8`)에 통합하며, Drizzle 밖의 임시 `CREATE TABLE`을 금지한다.

```sql
CREATE TABLE bot_mcp_tasks (
  task_id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
  server_id TEXT NOT NULL,
  tool_name TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('working','input_required','completed','failed','cancelled')),
  status_message TEXT,
  ttl_ms INTEGER NOT NULL CHECK (ttl_ms > 0),
  poll_interval_ms INTEGER NOT NULL CHECK (poll_interval_ms >= 250),
  next_poll_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  input_requests_json TEXT CHECK (input_requests_json IS NULL OR json_valid(input_requests_json)),
  needs_you_card_id TEXT,
  result_sha256 TEXT CHECK (result_sha256 IS NULL OR (length(result_sha256) = 64 AND result_sha256 NOT GLOB '*[^0-9a-f]*')),
  error_json TEXT CHECK (error_json IS NULL OR json_valid(error_json)),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  terminal_at INTEGER,
  CHECK ((status IN ('completed','failed','cancelled')) = (terminal_at IS NOT NULL))
);
CREATE INDEX idx_bot_mcp_tasks_poll ON bot_mcp_tasks(status, next_poll_at);
CREATE INDEX idx_bot_mcp_tasks_run ON bot_mcp_tasks(run_id, status);

CREATE TABLE shim_firings (
  shim_id TEXT NOT NULL,
  bucket_day TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN ('mcp_shim','prompt_shim','provider_quirk','polyfill')),
  firings INTEGER NOT NULL DEFAULT 0 CHECK (firings >= 0),
  last_fired_at INTEGER NOT NULL,
  PRIMARY KEY (shim_id, bucket_day)
);
```

### 2.3 MCP `2026-07-28` 및 `Pi` RPC 와이어 포맷 계약

| 프로토콜 / 확장 | 핵심 메시지 및 필드 (원본 사양 직접 확인) | Stage 3 매핑 규칙 |
|---|---|---|
| **`io.modelcontextprotocol/tasks`** (SEP-2663) | 요청 `_meta["io.modelcontextprotocol/clientCapabilities"].extensions["io.modelcontextprotocol/tasks"] = {}`; 서버 `server/discover` 응답 선언; 비동기 생성 시 `CreateTaskResult` (`resultType: "task"`, `taskId`, `status`, `ttlMs`, `pollIntervalMs`); 상태 `working` \| `input_required` \| `completed` \| `failed` \| `cancelled`; `tasks/get`, `tasks/update` (`inputRequests` / `inputResponses`), `tasks/cancel`, `notifications/tasks`, `subscriptions/listen`. | 응답 수신 즉시 같은 SQLite 트랜잭션에서 `bot_mcp_tasks`에 영속화한 뒤 클라이언트 루프로 제어권을 돌려준다. |
| **`io.modelcontextprotocol/skills`** (SEP-2640) | 서버 `server/discover`에 `capabilities.resources: {}` + `capabilities.extensions["io.modelcontextprotocol/skills"]: { directoryRead?: boolean }` 동시 선언. `skills/list` / `skills/get`은 `resultType: "complete"`, `ttlMs`, `cacheScope`, `skills[].uri`, `frontmatter`, `resources[].{uri, digest: "sha256:<hex>", size}` 반환. 콘텐츠는 `resources/read` / `resources/directory/read`로 조회. | **사양 불변식:** `resources/read`로 `SKILL.md`를 읽는 것만으로 스킬이 활성화되지 않는다. 반드시 코어 `sha256` 무결성 검증 및 `owner` 승인(`bot_skill_catalog` / `bot_approvals` CAS) 통과 후에만 활성화한다. |
| **`io.modelcontextprotocol/files`** (Claude Connectors `2026-07-28`) | `server/discover`에 `io.modelcontextprotocol/files: { upload?: {} }`; 호출 `_meta`에 `{ upload?: {}, download?: {} }` (미선언 시 HTTP 400 + JSON-RPC `-32021` `data.requiredCapabilities`); 도구 스키마 최상위 `x-mcp-file` 인자; 업로드 1차 응답 `resultType: "upload_required"` + 업로드 타깃 + `requestState`, 바이트 전송 후 2차 동일 호출로 완료; 타깃은 `https://` 포트 443 + 승인 호스트(최대 50개) + `redirect: "manual"` + 거부 헤더(`Authorization`, `Cookie`, `Host`, `Content-Length`, `Date`, `User-Agent`) 차단. | **무비밀 로깅 규칙:** 타깃 URL, 타깃 헤더, 폼 필드, 인라인 파일 데이터, `requestState`를 로그·트레이스·오류 보고에 절대 기록하지 않는다. |
| **Pi RPC 모드** (`earendil-works/pi`, MIT) | `pi --mode rpc --no-session` 서브프로세스, strict JSONL over stdin/stdout (LF `\n` 전용 프레이밍 — Node `readline`의 `U+2028`/`U+2029` 분할 금지), 명령 `id` 상관관계, `prompt` 응답 `data.disposition`, 저수준 `agent_end` 대신 `agent_settled` 대기, stdout 역압 연속 소비, 진단은 stderr. | 코어의 bounded `af-provider-exec frame-rpc` (기본 4 MiB 줄 상한)로 감싸 Electron/Node OOM을 차단한다. |

---

## Part 3 — Architecture Specification (Stage 3 아키텍처 명세)

### 3.1 영구 순수 Rust 코어 (`crates/af-provider-exec` 확장 / `crates/af-harness-rt`)

- **빌드 제약:** `edition = "2024"`, `#![forbid(unsafe_code)]`, 외부 크레이트 0개(pure `std`)를 유지하며 기존 `[profile.release]` 설정 하에 단일 정적/독립 실행 바이너리 **`< 1 MiB` (`< 1,048,576` B)** 를 목표로 유지한다(현재 베이스라인 `420,912` B = 여유분 `~613 KiB`).
- **경계 원칙 (`P4-BOT-PLATFORM.md` `D1`·`I1`):** Rust 코어는 모델 추론 루프나 `af` 원장을 대체하지 않는다. `af-provider-exec`(또는 동일 워크스페이스 내 `af-harness-rt` 서브커맨드/라이브러리 확장)는 **영구 Class A 런타임 프리미티브** 5종만 결정론적으로 제공한다:

1. **통합 `Subscription + AbortSignal` 웨이크 파이프라인 (`subscribe` → `wake`)**
   - `TriggerPipeline`(`trigger-pipeline.ts`)과 `OccurrenceOutbox`(`occurrence-outbox.ts`)를 단일 수명 모델로 통합한다.
   - 모든 트리거 소스(`webhook`, `mcp_event`, `email`, `channel`, `watch`, `schedule`, `manual`)는 정규화된 `TriggerEnvelope`로 진입한 뒤 단일 `Subscription` 등록 계약에 바인딩된다.
   - **Paseo 패턴 클린룸 적용:** 각 활성 구독은 `AbortSignal`을 보유하며, 구독 해제·봇 `estop`·런타임 종료 시 `signal`이 즉시 abort된다. abort 이후 도착한 이벤트는 드롭(drop)하고, 핸들러 Promise가 settle되면 구독이 자동 종료된다.
   - 외부 입력(`trust === "untrusted"`)은 기존과 동일하게 `taint = 1`, `authorityCeiling <= 1`을 단조 전파한다(`I5`).

2. **`io.modelcontextprotocol/tasks` 영속 SQLite 상태 머신 (`bot_mcp_tasks`)**
   - 상태 전이:
     - 생성: MCP 도구가 `resultType: "task"`를 반환하면 `bot_mcp_tasks`에 `status = 'working'`, `next_poll_at = now + pollIntervalMs`, `expires_at = now + ttlMs`를 **먼저** 커밋한다.
     - 폴링/알림: 서버 측 단일 루프(`P45RunDriver` 또는 단일 코어 poll tick)가 `status IN ('working','input_required') AND next_poll_at <= now` 행을 스캔해 `tasks/get`을 호출하거나, `subscriptions/listen` 경유 `notifications/tasks` 스트림으로 상태를 갱신한다. **렌더러(`apps/web`, `apps/desktop` renderer)에는 MCP task 폴링용 `setInterval`/`setTimeout`을 단 1개도 두지 않는다(`I8`, `E1`/`E2`).**
     - 사람 개입(`working` ↔ `input_required`): `status == 'input_required'`와 `inputRequests`를 받으면 `bot_runs.state`를 `NEEDS_YOU`로 전이하고 `Needs you` 카드 1장을 생성한다. 소유자 응답이 `bot_approvals` CAS를 통과하면 `tasks/update`로 `inputResponses`를 전송하고 `working`으로 복귀한다.
     - 종결(`completed` | `failed` | `cancelled`): 종결 상태 도달 시 `terminal_at`과 `result_sha256` 또는 `error_json`을 고정하며 이후 재전이하지 않는다.
     - **E-Stop 연동:** `desk_flags.estop = '1'` 발동 시 활성 `bot_mcp_tasks` 전체에 대해 `tasks/cancel`을 협력적으로 송신하고 로컬 상태를 `cancelled` 또는 `ESTOPPED` 대기 중으로 닫는다(단, 코딩 `af` run에는 `af abort`를 호출하지 않는다 — `P4-BOT-PLATFORM.md` `M-07` 준수).

3. **`io.modelcontextprotocol/skills` 해시 검증 게이트 (`sha256` before activation)**
   - 코어 Rust `sha256` 엔진(FIPS 180-4)을 통해 원격 MCP `skills/list` / `resources/read` 또는 로컬 Git 트리에서 읽은 `SKILL.md` 및 `references/*`, `scripts/*` 바이트의 SHA-256 다이제스트를 계산·대조한다.
   - `resources/read` 호출만으로는 절대 스킬을 컨텍스트에 활성화하지 않는다.
   - 매니페스트의 `digest`(`sha256:...`) 및 `bot_skill_catalog.tree_sha256`가 일치하고 소유자 고정/승인(`pinned_by = 'owner'` 또는 `bot_approvals` CAS)이 확인된 경우에만 `bot_run_skill_activations`에 기록하고 활성화를 허가한다.

4. **`io.modelcontextprotocol/files` Vault 브리지 & 무비밀 로깅**
   - `CredentialBroker`(`credential-broker.ts`) 및 `SafeEgressGuard` 단일 판정 코어를 재사용해 승인된 호스트(`approved_hosts` 테이블/설정, 최대 50개, 사설 IP·메타데이터·리다이렉트 차단, `https:` 443 강제)로의 업/다운로드만 허용한다.
   - `credentials: "include"` 타깃은 커넥터 자체 origin(동일 scheme/host/port)에 한해서만 허용하고 다중 업로드/대용량 파일에는 `"omit"`(서명 URL)을 강제한다.
   - Rust `af-provider-exec`에 `redact-mcp-target` 또는 구조화 로그 스크러버 규칙을 추가해 타깃 URL, 타깃 헤더, 폼 필드, 인라인 파일 바이트, `requestState`가 서버/러너/Electron IPC 로그에 남지 않도록 컴파일·런타임 수준에서 차단한다(`I4`).

5. **`ShimRegistry` & Zero-Firing Unship 리포터 (`Firings by shim`)**
   - 모델의 일시적 약점(예: `await_none_task_id`, `mcp_argument_envelope` 등)을 메우기 위해 투입된 모든 Class B 임시 보정 코드(shim)는 고유 `shim_id`를 `ShimRegistry`에 등록해야 한다.
   - 보정이 실제로 발동할 때마다 `shim_firings(shim_id, bucket_day, category, firings, last_fired_at)`에 일별 카운터를 적산한다.
   - `af-provider-exec shim-report --zero-days <N>`(기본 14일) 명령 또는 주기 리포트가 최근 N일간 `firings == 0`인 shim 목록을 JSON으로 출력해 **자동 삭제 후보(Unship Candidate) 리포트/제안 PR**을 생성할 수 있게 한다(자동 병합 금지, 사람 승인 후 삭제).

### 3.2 삭제 가능한 능력 계층 (Deletable Capability Layer)

```
[Desk Server / Bot Runtime]
        │
        ▼
[Capability Gate]  ──(프로바이더가 capabilities 지원: server/discover & _meta 선언)──▶ [Native Delegation]
        │                                                                                  (추가 워커 없음)
        │ (미지원 / 부분 지원)
        ▼
[Optional Extension Router] ──▶ [Pi RPC Worker (`pi --mode rpc --no-session`)]
        │                           └─ `af-provider-exec frame-rpc` (4 MiB bounded JSONL)
        │
        └── (동적 로드, 코어 정적 import 금지)
            ├── extensions/ext-mcp-tasks/
            ├── extensions/ext-mcp-skills/
            └── extensions/ext-mcp-files/
```

- **Capability Gate:** 프로바이더/MCP 서버의 `server/discover` 응답과 요청 `_meta["io.modelcontextprotocol/clientCapabilities"].extensions`를 검사한다.
  - 프로바이더가 해당 확장(`tasks`, `skills`, `files`)을 네이티브로 지원하면 코어 프록시/폴리필을 건너뛰고 **네이티브 위임**한다.
  - 프로바이더가 미지원하거나 비코딩 로컬 워크플로 조립이 필요할 때만 **마운트된 `Pi` RPC 워커**(`pi --mode rpc --no-session`, strict LF JSONL, `af-provider-exec frame-rpc` 경계) 또는 `extensions/ext-mcp-{tasks,skills,files}/` 폴리필을 사용한다.
- **비정적 결합 규칙:** 코어 패키지(`crates/af-provider-exec`, `app/apps/server/src/bots/core`, `app/apps/server/src/bots/runtime`, `app/apps/server/src/af`)는 `extensions/ext-mcp-*` 경로를 정적 `import` / `require` / `mod` 하지 않는다. 확장은 기동 시 레지스트리 어댑터를 통해 선택 등록되며, 폴더가 없으면 해당 capability를 비활성화하고 코어는 정상 기동한다.

### 3.3 Hyrum's Law UI 계약 (노출 최소화 원칙)

Jediah Katz 발표 정리(6-2 Hyrum's Law) 및 `CONTRACTS.md` §19 안정/진단 필드 분리를 통합해 UI 계약으로 고정한다:

1. **기본 화면(1차 노출) 허용 항목 3종:**
   - **산출물 및 결과(`outcomes`):** 완료된 작업 결과 요약, `deliverable.sealed` / `run.done` 배지, 생성된 산출물 링크.
   - **평문 한국어 권한 요청:** 기술적 스키마/내부 훅 이름 대신 사람 중심 한국어 설명(예: `"외부 호스트 example.com 으로 보고서 파일 1건을 업로드하려고 합니다"`).
   - **`Needs you` 카드:** `input_required` 상태의 MCP Task 입력 요청, 승인(`bot_approvals` CAS), 또는 Bot-Wall Takeover 카드.
2. **접힌 진단(Folded Diagnostics) 격리:**
   - `extensions/ext-mcp-*` 활성 여부, `ShimRegistry` (`Firings by shim`), `bot_mcp_tasks` 폴링 주기·TTL, `Pi` RPC 프레임 통계, `scope.leaves`/`lock`/`self` 필드는 기본적으로 접힌 "진단(자세히)" 패널 뒤에만 노출한다. UI 테스트·자동화 스크립트가 진단 필드에 의존하는 것을 금지해 Hyrum's Law 고착화를 막는다.

### 3.4 클린 슬레이트 디렉터리 & 신원 레이아웃 (`~/.codeden` → `~/.agentflow-desk`)

레거시 CodeDen 브랜드 및 경로 잔재를 제거하되, **Rust `af` 코어의 상태 디렉터리와 절대 충돌하지 않는** 독립 레이아웃을 정의한다.

#### (1) 경로 분리 매트릭스 (충돌 방지 불변식)

| 구분 | 레거시 (CodeDen) | Stage 3 정본 (AgentFlow Desk) | `af` 코어 정본 (변경 금지, `CONTRACTS.md` §1, §25.1) |
|---|---|---|---|
| **환경 변수** | `CODEDEN_HOME` | `AFDESK_HOME` | `AGENT_FLOW_STATE_ROOT` |
| **사용자 홈 루트** | `~/.codeden` | **`~/.agentflow-desk`** | `~/.local/state/agent-flow` (또는 `$XDG_STATE_HOME/agent-flow`), `~/.agent-flow` 비사용 유지 |
| **개발용 홈** | `<repo>/.codeden-dev` | `<repo>/.agentflow-desk-dev` | 임시/테스트 `state_root` |
| **메인 SQLite DB** | `codeden.db` | **`agentflow.db`** | `<home>/projection.db` (읽기 투영 전용, Desk DB와 분리) |
| **저장소 설정 폴더** | `.codeden/` (`project.json`, `VISION.md`, `notes.md`, `automations/`) | **`.agentflow-desk/`** (`project.json`, `VISION.md`, `notes.md`, `automations/`) | `<git-common-dir>/agent-flow/` (`runs/`, `control.jsonl`, `kit/`, `project.json`) |
| **서버 락 / 임시파일** | `server.json`, `*.codeden-<pid>.tmp` | `server.json`, `*.agentflow-desk-<pid>.tmp` | `ledger.lock.owner`, `commit.gate`, `guard.lock` |
| **샌드박스 거부 목록** | `adapters.ts`의 `.codeden` 거부 | `.agentflow-desk` 및 `.codeden` **모두** 거부 | `.agent-flow` 및 `.git` 재귀 거부(`I1`, `M-13`) |

> **절대 충돌 방지 규칙:** `af` 코어는 저장소 `<common>/agent-flow/` 및 `$XDG_STATE_HOME/agent-flow`를 소유한다. Desk는 절대로 `~/.agent-flow`나 `<repo>/.agent-flow/`를 홈·설정 폴더로 사용하지 않으며, 오직 **`~/.agentflow-desk`** 와 **`.agentflow-desk/`** 만 사용한다.

#### (2) 무손실 읽기 폴백 & 명시적 마이그레이션 계획 (Zero-Data-Loss Migration Plan)

Stage 3 구현 시 [`app/apps/server/src/paths.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/paths.ts), [`apps/desktop/src/main/args.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/desktop/src/main/args.ts), [`backup-constants-and-schemas.ts`](file:///Users/namdoo/.gemini/antigravity-cli/worktrees/18424d21-c0aa-48a6-8428-ed06c527da08/swarm-harness-architect-8c8ae5c2/app/apps/server/src/bots/backup/backup-constants-and-schemas.ts) 등에 다음 4단계 절차를 적용한다:

1. **해석 우선순위 (Read-Fallback):**
   - 명시적 `--home <dir>` → `AFDESK_HOME` → `CODEDEN_HOME`(폐기 예정 경고 1회 로깅) → `~/.agentflow-desk`가 존재하면 사용 → `~/.agentflow-desk`가 없고 `~/.codeden`만 존재하면 **자동 덮어쓰기 없이** 읽기 전용 폴백 또는 마이그레이션 안내 상태(`migration_available: true`)를 보고한다.
   - 저장소 설정(`.agentflow-desk/` vs `.codeden/`): `.agentflow-desk/project.json` 우선, 미존재 시 `.codeden/project.json` 읽기 폴백(보호 경로 글롭 `ALWAYS_PROTECTED_GLOB`은 전환 기간 동안 `**/.agentflow-desk/**`와 `**/.codeden/**` 둘 다 보호).
2. **단일 락 기반 명시적 마이그레이션 (`afdesk migrate-home` / 앱 초기 배너):**
   - `<legacy>/desk.server.lock` 및 `<target>/desk.server.lock` 확인(실행 중 서버 0개 증명).
   - `PRAGMA wal_checkpoint(TRUNCATE)`로 `codeden.db` WAL 플러시 후 온라인 `VACUUM INTO`로 `~/.agentflow-desk/agentflow.db.staging` 생성.
   - `vault/`, `artifacts/`, `automations/`, `backups/` 등을 동일 파일시스템 내 임시 스테이징 디렉터리로 복사 + 파일별 SHA-256 검증(실패 시 즉시 중단 및 `~/.codeden` 무변경).
   - `agentflow.db.staging` → `agentflow.db` 원자적 `rename()` + 디렉터리 `fsync()`, 완료 영수증 `~/.agentflow-desk/migration-receipt.json` 기록.
   - 레거시 `~/.codeden`은 즉시 삭제하지 않고 `.migrated-to-agentflow-desk` 마커를 남긴 뒤 사용자가 `afdesk doctor --prune-legacy`로 정리할 때까지 보존한다(0-데이터 손실).
3. **백업/복원 호환 (`P4-8`):** `backup-constants-and-schemas.ts`는 복원 대상 파일명을 `agentflow.db`로 하되, 레거시 백업 아카이브(`codeden.db` 엔트리 포함) 복원 시 내부 매핑으로 `agentflow.db` 스테이징에 수용한다.
4. **식별자 치환 금지 구역:** 기존 DB 마이그레이션 히스토리 파일이나 이미 확정된 `CONTRACTS.md` 외부 프로토콜 호환 문자열을 임의 변경해 기존 원장을 깨뜨리지 않는다(`CONTRACTS.md` §2 호환 방침 준수).

---

## Part 4 — Verification, External Oracles & Stage 3 Execution Prompt

### 4.1 검증 게이트 및 외부 오라클 매트릭스

| 검증 축 | 실행 명령 / 오라클 | 통과 기준 (Pass Criteria) |
|---|---|---|
| **1. 순수 Rust 코어 & 바이너리 크기** | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --release && stat -f%z target/release/af-provider-exec` | 경고 0건, 단위+통합 테스트 전부 통과, `#![forbid(unsafe_code)]`, 릴리스 바이너리 **`< 1,048,576` B** (`< 1 MiB`). |
| **2. Rust ↔ TS 차등 동치성 오라클** | 공통 골든 픽스처(JSON 입력/기대 에러 코드/정규화 env/프레이밍)를 `af-provider-exec`와 `execution-envelope.ts` · `agent-env.ts` 양쪽에 동시 실행 | 모든 스코프(`scoped`/`unscoped`/`external`), 하네스 별칭, 비밀 키 스트립, 4 MiB 줄 초과 거부가 1바이트 오차 없이 일치. |
| **3. 1-폴더 삭제 적합성(Unship CI)** | 임시 작업트리에서 `rm -rf extensions/ext-mcp-tasks extensions/ext-mcp-skills extensions/ext-mcp-files` 실행 후 `cargo test --workspace && pnpm --dir app build && pnpm --dir app typecheck && pnpm --dir app test` | 정적 import 오류 0건, 코어 컴파일·테스트 100% 통과, 미설치 capability 호출 시 fail-closed `unsupported` 반환 확인. |
| **4. 형식 모델 검사** | `python3 -I design/model/abort_model.py && python3 -I design/model/gates_model.py` | 반례(Counterexample) 0건(중단·일시정지·보류·게이트 불변식 유지). |
| **5. Electron 메모리 및 경계 린트** | `pnpm --dir app run lint && node app/scripts/lint-single-core.mjs && node app/scripts/lint-af-boundaries.mjs && node app/scripts/lint-renderer-memory.mjs && node app/scripts/lint-electron-boundaries.mjs && node app/scripts/lint-bot-walls.mjs && node --expose-gc app/scripts/bench-desk-memory.mjs --ci-smoke --json` | 5종 린트 위반 0건(렌더러 폴링 타이머 0건, `invoke.ts` 외 `af` spawn 0건), 메모리 게이트(`max-bounded-heap-mb 256`, `max-server-heap-mb 512`, `bots-10-idle`/`bots-3-active-fake`/`tray-only`) 통과. |
| **6. 로컬 실제 테스트 오라클 (무유료 호출)** | `FakeHarness` 기반 MCP `tasks`/`skills`/`files` & `Pi` RPC JSONL 스트림 통합 테스트 + `drizzle-kit check` + `sh tools/lint-diff.sh --staged`(agentFlow 커밋 시) | 유료 LLM API 호출 0회, 로그인/비밀 파일 접근 0회, `bot_mcp_tasks` 크래시 재기동 폴링 재개·`Needs you` CAS·E-Stop `tasks/cancel`·`sha256` 변조 거부·무비밀 로깅 전부 검증. |
| **7. GitHub CI 비활성 확인** | `gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[].state'` | 2026-12-02 전 모든 워크플로 `disabled_manually` 확인. |

---

### 4.2 Stage 3 실행용 프롬프트 (Exact Stage 3 Execution Prompt)

아래 프롬프트를 그대로 Stage 3 구현 워커 또는 오케스트레이터에 전달해 실행한다:

```markdown
Implement Stage 3 of `design/SPEC/P5-DELETABLE-HARNESS-RUST.md` in clean-room style while obeying `AGENTS.md`, `docs/adr/0001-coding-and-design-principles.md` (strict `no-comments`), `design/SPEC/CONTRACTS.md`, and `design/SPEC/P4-BOT-PLATFORM.md` (`I1`–`I10`, `I8` Electron `E1`–`E5`).

Strict Invariants:
- NEVER modify `.agent-flow/` ledger files directly; `af` CLI via `app/apps/server/src/af/invoke.ts` is the sole coding state mutator, and `run.done` / `deliverable.sealed` remain strictly separated.
- NEVER read or commit auth/secret files (`~/.claude*`, `~/.codex*`, `~/.gemini*`, `auth.json`, keys, tokens) and NEVER add paid model API tests.
- Keep `crates/af-provider-exec` `#![forbid(unsafe_code)]`, zero external crates (`std` only), and release binary `< 1,048,576` bytes (`< 1 MiB`).
- Do NOT reference or inspect proprietary binaries; rely strictly on OSS clean-room patterns (`getpaseo/paseo` Subscription+AbortSignal only, rejecting worktree/daemon hooks; `elie222/rakazo`; `earendil-works/pi` MIT RPC JSONL; MCP `2026-07-28`).

Deliverables (slice into parallel non-overlapping ownership):
1. **Rust Core (`crates/af-provider-exec` / `crates/af-harness-rt`)**:
   - Add deterministic subcommands/modules for:
     - `verify-skill-manifest`: FIPS 180-4 SHA-256 verification of MCP `skills/list` / `resources/read` payloads prior to owner activation.
     - `redact-mcp-target`: secret/URL/header/`requestState` zero-logging filter for `io.modelcontextprotocol/files`.
     - `shim-report`: `ShimRegistry` counter evaluation flagging zero-firing shims (`--zero-days`) as unship candidates.
   - Maintain 100% differential parity with `app/packages/providers/src/util/{execution-envelope,agent-env}.ts`.
2. **DB & Server Core (`app/apps/server/src/db/schema-p45.ts`, `bots/routines/`, `bots/p45-wiring/`)**:
   - Add Drizzle tables `bot_mcp_tasks` and `shim_firings` (no ad-hoc `CREATE TABLE`).
   - Converge `trigger-pipeline.ts` and `occurrence-outbox.ts` on unified `Subscription + AbortSignal` lifecycle (abort drops post-signal events; settled promise closes subscription).
   - Wire server-side `bot_mcp_tasks` durable poll loop in `run-driver.ts` (0 renderer timers), `input_required` -> `Needs you` card + `bot_approvals` CAS -> `tasks/update`, and `estop` -> cooperative `tasks/cancel`.
3. **Deletable Capability Layer (`extensions/ext-mcp-{tasks,skills,files}/` + Capability Gate + Pi RPC)**:
   - Implement Capability Gate delegating natively when `server/discover` / `_meta` declares `io.modelcontextprotocol/{tasks,skills,files}`, otherwise routing to `Pi` RPC (`pi --mode rpc --no-session`, LF-only JSONL framed through `af-provider-exec frame-rpc`) and optional `extensions/ext-mcp-*` adapters.
   - Core MUST NOT statically import any file under `extensions/ext-mcp-*`; deleting any extension folder with `rm -rf` MUST leave core compiling and passing tests with fail-closed `unsupported` behavior.
4. **Hyrum's Law UI & Clean-Slate Path Migration (`~/.codeden` -> `~/.agentflow-desk`)**:
   - Update UI surfaces to expose only outcomes, plain-Korean permission prompts, and `Needs you` cards by default; move extension/shim/task internals behind folded diagnostics.
   - Migrate `paths.ts`, Electron `args.ts`, repo config `.codeden/` -> `.agentflow-desk/`, `CODEDEN_HOME` -> `AFDESK_HOME`, `codeden.db` -> `agentflow.db` without colliding with `af` core (`~/.local/state/agent-flow`, `<common>/agent-flow/`), with zero-data-loss read-fallback and lock-verified `afdesk migrate-home`.

Required Verification Commands (attach full observed outputs):
- `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --release && ls -la target/release/af-provider-exec`
- `python3 -I design/model/abort_model.py && python3 -I design/model/gates_model.py`
- `pnpm --dir app build && pnpm --dir app typecheck && pnpm --dir app test`
- `node app/scripts/lint-single-core.mjs && node app/scripts/lint-af-boundaries.mjs && node app/scripts/lint-renderer-memory.mjs && node app/scripts/lint-electron-boundaries.mjs && node app/scripts/lint-bot-walls.mjs`
- `node --expose-gc app/scripts/bench-desk-memory.mjs --ci-smoke --json`
- Unship CI Fitness Check: copy repo to temp worktree, run `rm -rf extensions/ext-mcp-tasks extensions/ext-mcp-skills extensions/ext-mcp-files`, and re-run `cargo test --workspace && pnpm --dir app build && pnpm --dir app typecheck`.
```
