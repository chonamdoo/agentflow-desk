# Phase 5 규범 명세: 삭제 가능한 하네스, 동작하는 봇, 순수 Rust 코어 (`P5-DELETABLE-HARNESS-RUST`)

> 상태: 완료·대체됨 (`1c2b7368e` TS 서버 은퇴). 수락 명령의 TS 경로는 실행되지 않는다. 현재 검증은 `crates/af-provider-exec/tests/cli_integration.rs`(8건), `server-rs/crates/af-desk-server/tests/provider_conformance.rs`(8건), 형식 모델 `design/model/src/bin/abort_model.rs`·`gates_model.rs`다(시험 두 파일은 2026-12-05 통과 확인). `extensions/ext-mcp-*`와 TS 쪽 Lane 수락 명령의 Rust 대응은 [미확인].

- **상태:** Stage 3 아키텍처 정본 (`2026-11-25`, Track 1.1 잠금)
- **적용 범위:** `crates/af-provider-exec` (단일 순수 Rust 크레이트), `app/` Desk 런타임·프로바이더·UI·린트, `extensions/ext-mcp-{tasks,skills,files}/` (신뢰된 내장 삭제 가능 확장 계층), `~/.codeden` → `~/.agentflow-desk` 클린 슬레이트 경로 전환
- **상위 정본 및 ADR 관계:**
  - 코딩 실행·상태 변경·원장·종료·보류 계약의 유일한 정본은 [`CONTRACTS.md`](CONTRACTS.md)다.
  - 비코딩 봇 플랫폼 전역 불변식 `I1`–`I10`과 Electron 메모리 규율 `E1`–`E3`, `E5`의 정본은 [`P4-BOT-PLATFORM.md`](P4-BOT-PLATFORM.md)다(**`E4`는 `P4-BOT-PLATFORM.md`에 독립 정의가 없어 본 문서에서 미검증으로 유지한다**).
  - 코드 품질·설계·`no-comments` 원칙은 [`docs/adr/0001-coding-and-design-principles.md`](../../docs/adr/0001-coding-and-design-principles.md), Stage 3 소유자 승인 결정(`C-1`–`C-4`, `D-T1`–`D-T5`, Dual MCP, Rust/TS 경계, Ship & Unship, Anti-Slop, Review Alpha)은 [`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`](../../docs/adr/0002-deletable-harness-working-bots-and-rust-core.md)에 기록한다.
  - 설계 근거 및 갭 리뷰 원문은 [`notes/p5-full-design-fable52.md`](notes/p5-full-design-fable52.md)와 [`notes/p5-gap-review-astra62.md`](notes/p5-gap-review-astra62.md)에 보존한다.
- **클린룸 및 라이선스 원칙:** 모든 외부 참조는 공개 OSS 저장소·표준 문서(`getpaseo/paseo` Apache-2.0, `elie222/rakazo` Apache-2.0, `dmmulroy/anti-slop` MIT, Dex Horthy 12 Rules, MCP `2025-11-25`·`2026-07-28` 사양, Jediah Katz AI Engineer NYC 공개 발표 정리)로만 제한한다. 외부 에이전트 CLI를 확장 런타임으로 spawn하지 않으며(외부 런타임 프로세스 0개), `app/**` 및 `extensions/**` 제품 카피·주석에 영감 출처 제품명을 넣지 않는다.

---

## Part 1 — 핵심 불변식 및 선행 잠금 (`L1`–`L14`, `T1`–`T13`)

### 1.1 아키텍처 선행 잠금 (`L1`–`L14`)

| ID | 불변식 및 잠금 규칙 | 근거 |
|---|---|---|
| `L1` | **0회 발동은 유효 노출이 있을 때만 Unship 후보다.** `shim_firings`에 `evaluations`·`bypassed`·`firings`를 함께 적산하며, 연속 N일 판정은 유효 노출이 확인된 **완전한 일별 버킷**에서 `firings == 0 AND evaluations >= 임계값`을 충족할 때만 후보로 올린다. 무트래픽·누락 버킷·강제 종료 전 미반영은 `insufficient_exposure`(판정 불가)로 분리한다. | 트래픽 0과 모델 역량 내재화를 구분해 성급한 삭제 회귀를 방지한다. |
| `L2` | **`shim-report`는 시계와 DB를 직접 읽지 않는다.** `today`, 레지스트리 목록, 집계 행을 모두 stdin JSON으로 받아 결정적으로 계산한다. | Rust ↔ TS 차등 동치성 검증과 미발동 등록 shim 검출을 가능하게 한다. |
| `L3` | **삭제 적합성의 핵심 위험은 컴파일이 아니라 살아 있는 내구 상태다.** `bot_mcp_tasks`·`shim_firings`·`bot_skill_staging`은 코어 소유 테이블이다. 확장이 삭제됐는데 그 shim 경로로 생성된 비종결 task·승인·staging이 남아 있으면 다른 shim으로 조용히 넘기지 않고 해당 봇 run을 `NEEDS_YOU` + `capability_unavailable`로 닫는다. | `I9`. 폴더 삭제가 진행 중 외부 작업을 고아로 만들거나 중복 실행하지 않게 한다. |
| `L4` | **영구 코어(Class A)와 삭제 가능 계층(Class B)은 책임 방향으로 가른다.** 내구 task 원장·폴링·승인 CAS·해시 검증·egress 판정·Rust 구독 FSM은 영구 코어다. 확장은 네이티브 capability가 없는 연결을 위해 동일 계약을 일반 도구로 노출하는 신뢰된 내장 폴리필 표면(Class B)뿐이다. | `rm -rf extensions/ext-mcp-*`가 내구 상태 기계와 보안 게이트를 건드리지 않게 한다. |
| `L5` | **`estop` 중에는 `drainOnce`가 돌지 않는다.** `tasks/cancel`은 폴 루프가 아니라 estop 전이 처리기가 활성 행마다 1회 협력 전송하고 `stop_requested_at`을 기록한다. estop 해제 뒤에도 `stop_requested_at`이 있는 행은 재개하지 않고 취소를 재확인한다. `af abort`는 호출하지 않는다(`M-07`). | `app/apps/server/src/bots/p45-wiring/run-driver.ts`의 estop 가드 및 `CONTRACTS.md` §26.3. |
| `L6` | **Subscription 통합은 수명 통합이며 dedup 키 유도는 1바이트도 바꾸지 않는다.** `trigger-pipeline.ts`의 `routineId:k:`/`:sig:` 24시간 창과 `occurrence-outbox.ts`의 `computeOccurrenceId`는 그대로 유지한다. | 업그레이드 직후 중복 발화 및 이벤트 유실을 막는다. |
| `L7` | **abort 후 드롭은 outbox 커밋 전까지만 적용한다.** 이미 커밋된 occurrence는 삭제하지 않고 디스패치 시점에 루틴 상태를 재확인해 비활성 시 재시도 없는 실패로 닫는다. 이미 정지한 작업은 실패나 재실행으로 집계하지 않는다. | `M-09`(큐 적재 실패 시 영구 유실 금지)와 구독 중단을 양립시킨다. |
| `L8` | **렌더러 타이머 0과 실시간 표시의 분리(`E1`/`E2`).** 경과 시간·상대 시각은 서버가 푸시한 스냅숏의 `(epoch, seq, asOf)`를 기준으로 렌더 시 계산하고, 갱신은 서버 WS 푸시로만 일어난다. 재귀 `setTimeout`·query polling도 금지한다. | [`app/scripts/lint-renderer-memory.mjs`](../../app/scripts/lint-renderer-memory.mjs), `P4-BOT-PLATFORM.md` `I8`. |
| `L9` | **무비밀 로깅은 에러 객체까지 포함한다.** `files`·`From a link` 경로의 오류는 구조화된 오류 코드로만 반환하고 upstream `Error.message`·서명 URL·타깃 헤더·`requestState`·파일 바이트를 로그·DB·IPC에 싣지 않는다. | `I4`. `endpoint.ts`·`proxy.ts`의 예외 메시지 전파로 인한 토큰 유출을 차단한다. |
| `L10` | **Rust ↔ TS 차등 동치성은 정의역과 비대칭 경계를 함께 고정한다.** 등록 8개 프로바이더 × `scoped` 및 미등록 프로바이더(`scopeUnknownCases`), `FAKE_*` 테스트 키 규칙, `frame-rpc`, 신설 서브커맨드를 모두 골든 fixture `version: 2`에 고정한다. | 정의역 모호성으로 인한 사일런트 분기를 차단한다. |
| `L11` | **자동화는 코딩을 자동 시작시키지 못한다.** `schedule`/`external`/`watch` 출처는 제안과 `Needs you` 승인 카드까지만 진행하며, 코딩 실행은 소유자 승인 CAS → `app/apps/server/src/af/invoke.ts` → `af start --request-id … --origin bot:<stepId>` 한 길만 따른다. 완료 진실은 코딩 `run.done`, 비코딩 `deliverable.sealed`로 엄격히 분리하며 MCP `completed`는 어느 쪽도 아니다. | `CONTRACTS.md` §18.4, §26.1–§26.2, `P4-BOT-PLATFORM.md` `I1`, `I2`, `I5`. |
| `L12` | **Stage 3 DB 마이그레이션은 단일 Drizzle 체인으로 1회 생성한다.** 운영 경로의 임시 `CREATE TABLE`을 금지하며 `drizzle-kit check`와 `migration-chain.test.ts`를 통과한다. | `app/AGENTS.md`, `CONTRACTS.md` §26.4 `F-04`. |
| `L13` | **클린룸 명명 경계.** `app/AGENTS.md`에 따라 영감 출처 제품명을 제품 카피·주석에 쓰지 않는다(실제 프로바이더·임포터 소스 식별 데이터 표는 예외). 출처 표기는 `design/SPEC`과 `docs/adr`에만 둔다. | `app/AGENTS.md`, `ADR-0001`. |
| `L14` | **Capability Gate는 프로바이더 id로 분기하지 않는다.** 연결별 `server/discover` 및 요청 협상 capability만 읽는다. `provider.mcp === true`를 `tasks`/`skills`/`files` 네이티브 지원으로 간주하지 않는다. | `app/AGENTS.md` Honest capabilities 원칙. |

### 1.2 템플릿·생성 모달 선행 잠금 (`T1`–`T13`)

- `T1`–`T3`: 템플릿은 기존 `ScenarioPackV1Schema`(`.strict()`)을 유지하고 갤러리 분류·한국어 카피는 별도 `BotTemplateListingV1Schema`에 둔다. 템플릿·`From a link`·`Bring it over`로 생성된 모든 봇의 초기값은 `autonomyLevel: 0`, `providerBinding: null`, `enabledCapabilities: []`, 모든 루틴 `paused: true`, 모든 스킬 `scriptsInert: true`다. `Off`와 `First chat` 모두 설치 직후 발화 0회다(`First chat`은 루틴 행을 만들지 않고 첫 채팅 안내 카드로 제안한다).
- `T4`–`T7`: `From a link`는 기존 `preview → install-approvals → approve → commit` 경로를 그대로 타며 preview와 commit은 동일한 `(owner, epoch, packVersion, sha256, 원문 bytes)`에 결속한다(commit 시 URL 재조회 금지). 링크 fetch는 서버 `SafeEgressGuard` 단일 코어만 수행한다. 해시 검증은 무결성 확인이지 작성자 증명이 아니다. `Bring it over` 감지는 허용 목록 경로의 `stat`만 수행하고, 실제 읽기는 소유자 클릭 뒤 open 시점의 root/symlink 검증과 비밀 거부 목록 우선 검사 아래에서만 진행한다.
- `T8`–`T13`: `에이전트` 선택 목록은 선언된 tier(`scoped`/`unscoped`)에서 파생하며 `external` tier(`agy`)를 제외한다. `컴퓨터` 선택은 비코딩 봇 런타임 위치만 지정하며 로컬 Mac을 기본으로 하고 실행 가능한 기존 paired host만 선택 허용한다(새 원격 pairing·SSH 키 수집 제외). 초안 생성기의 권한 제안은 칩 제안일 뿐 자동 반영하지 않는다(`I3`). 1차 화면 금지 토큰(`L0`–`L3`, `Class B`, `Arbiter`, `SOUL SHA-256`, `native_recipe_v2`, `Inert`)은 `고급·진단` 서랍에만 두되, **실제 보장 등급 배지(`M4`)는 1차 화면에 유지한다**.

### 1.3 `getpaseo/paseo` (Apache-2.0) 클린룸 경계

| 구분 | Paseo 원형 패턴 | Stage 3 판정 | 적용 경계 |
|---|---|---|---|
| **취함** | `PluginSubscriptionContext`: `open → push → abort/settle → closed` 수명 모델 | **채택 (순수 Rust FSM + TS I/O 어댑터)** | 상태 전이와 늦은 push 드롭은 `crates/af-provider-exec`가 결정하고, TS가 `AbortSignal`과 `TriggerPipeline`/`OccurrenceOutbox`를 연결한다. |
| **취함** | `metadata` 불투명 JSON 패스스루 | **채택 (확장 격리 경계)** | 코어는 확장 `metadata` 내부 키를 읽지 않는다. |
| **거부** | `registerWorktreeManager`, 중복 TS 데몬 `registerProvider`, 독자 UI DSL | **전면 거부** | 코딩 워크트리는 오직 `af`, TS 두 번째 코어 금지, UI는 Hyrum 계약 및 `E1`/`E2` 준수. |

---

## Part 2 — 착륙 현황, 차등 동치성, Dual MCP 와이어 계약

### 2.1 현재 저장소 착륙 상태 (`feat/provider-3tier-rust-arch`)

| 영역 | 상태 | 근거 경로 |
|---|---|---|
| 순수 Rust 실행 코어 (`af-provider-exec`) | 착륙 (`471,056` B `< 1 MiB`, `#![forbid(unsafe_code)]`, 0 외부 크레이트, 32 단위 + 6 CLI 통합 테스트) | [`Cargo.toml`](../../Cargo.toml), [`crates/af-provider-exec/src/main.rs`](../../crates/af-provider-exec/src/main.rs), [`crates/af-provider-exec/tests/cli_integration.rs`](../../crates/af-provider-exec/tests/cli_integration.rs) |
| 3-tier 스코프 & 이중 집행 | 착륙 (`scoped`: `claude`/`codex`, `unscoped`: `gemini`/`cursor`/`grok`/`opencode`/`generic-acp`, `external`: `agy`) | [`crates/af-provider-exec/src/scope.rs`](../../crates/af-provider-exec/src/scope.rs), [`app/packages/providers/src/util/execution-envelope.ts`](../../app/packages/providers/src/util/execution-envelope.ts) |
| 차등 동치성 픽스처 (`version: 1`) | 착륙 (Rust/TS 동시 실행: env, lock, secretPath, scope, harness) | [`app/packages/providers/test/parity/provider-exec-parity.json`](../../app/packages/providers/test/parity/provider-exec-parity.json), [`app/packages/providers/test/provider-exec-parity.test.ts`](../../app/packages/providers/test/provider-exec-parity.test.ts) |
| OpenCode readiness & Codex steer 복구 | 착륙 (5회 안정화·400ms·12초 한도 / stale turn 제거 후 다음 전송 복구) | [`app/packages/providers/src/opencode/ready.ts`](../../app/packages/providers/src/opencode/ready.ts), [`app/packages/providers/test/codex-steer-recovery.test.ts`](../../app/packages/providers/test/codex-steer-recovery.test.ts) |
| 홈 경로·DB 폴백 & Darwin mock Keychain | 착륙 (`--home` > `AFDESK_HOME` > `CODEDEN_HOME` > `~/.agentflow-desk` / 레거시 `~/.codeden` 폴백, `agentflow.db` + `codeden.db` 폴백, packaged release는 `__AFDESK_TEST_BUILD__ === true`만 mock 허용) | [`app/apps/server/src/paths.ts`](../../app/apps/server/src/paths.ts), [`app/apps/desktop/src/main/args.ts`](../../app/apps/desktop/src/main/args.ts), [`app/apps/desktop/src/main/security.ts`](../../app/apps/desktop/src/main/security.ts), [`app/apps/cli/src/launcher.ts`](../../app/apps/cli/src/launcher.ts) |
| Stage 3 신규 계층 (`bot_mcp_tasks`, `shim_firings`, `bot_skill_staging`, `extensions/`, Working Bots 2.0, `lint-anti-slop.mjs`) | **Stage 3 구현 대상** | 본 명세 Part 3–Part 6 |

### 2.2 Dual MCP 트랜스포트 및 와이어 계약 (`2025-11-25` + `2026-07-28`)

설치된 `@modelcontextprotocol/sdk` (`1.32.2`, [`app/apps/server/package.json`](../../app/apps/server/package.json))의 최신 지원 프로토콜 버전은 `2025-11-25`이며 Streamable HTTP 전송에 `2026-07-28` 헤더를 보내면 `400 / -32000 Unsupported protocol version`을 반환한다. 따라서 Stage 3은 단일 버전을 가정하지 않고 **Dual MCP Transport + 버전별 어댑터 + 양방향 클라이언트/엔드포인트 분리**를 규범으로 고정한다.

1. **경로 분리:**
   - **Inbound MCP Endpoint** ([`app/apps/server/src/mcp/endpoint.ts`](../../app/apps/server/src/mcp/endpoint.ts)): 로컬 에이전트 세션이 Desk 도구를 호출하는 경로. `2025-11-25`(설치 SDK)와 `2026-07-28`(버전 어댑터)을 협상해 동일 내부 포트로 정규화한다.
   - **Outbound MCP Client** (`app/apps/server/src/bots/mcp-client/` 신설): Desk 서버가 원격/외부 MCP 서버에 `server/discover`, `tools/call`, `tasks/get`, `tasks/update`, `tasks/cancel`, `skills/list`, `skills/get`, `resources/read`, `resources/directory/read`를 호출하는 독립 클라이언트.
   - **Runner MCP Proxy 헤더 경계** ([`app/packages/contracts/src/runner/mcp-link.ts`](../../app/packages/contracts/src/runner/mcp-link.ts), [`app/apps/runner/src/mcp/proxy.ts`](../../app/apps/runner/src/mcp/proxy.ts)): 허용 헤더 목록에 `Mcp-Protocol-Version`, `Mcp-Session-Id`, `Mcp-Method`, `Mcp-Name`을 명시적으로 추가해 task ID 및 확장 라우팅 메타데이터가 손실 없이 통과하도록 한다.

2. **버전별 와이어 필드 매핑표:**

| 확장 | `2025-11-25` (설치 SDK `1.32.2`) | `2026-07-28` (어댑터 정규화 대상) | 내부 정규화 불변식 |
|---|---|---|---|
| **Tasks** (`io.modelcontextprotocol/tasks`) | 중첩 `{ task: { taskId, status, ttl, pollInterval } }`, 결과 조회 `tasks/result` | 평평한 `resultType: "task"`, `taskId`, `status`, `createdAt`, `lastUpdatedAt`, `ttlMs: number \| null`, 선택 `pollIntervalMs`; 조회 `tasks/get` → `resultType: "complete"`; 입력 응답 `tasks/update({ taskId, inputResponses })`; 취소 `tasks/cancel` | `ttlMs`는 nullable, `pollIntervalMs`는 optional. `tasks/update` ACK는 완료 결과나 로컬 재개 승인이 아니다. `completed`에도 도구 `isError: true` 가능. `Mcp-Name` task ID와 입력 요청 키를 원형 보존한다. |
| **Resources & Skills** (`io.modelcontextprotocol/skills`, beta) | `resources/read({ uri })` → `contents[].{ uri, mimeType?, text \| blob }` | 요청 `_meta, uri` → 응답 `{ resultType, contents, ttlMs, cacheScope }`; `skills/list` → `skills[]`, `skills/get` → 단수 `skill`, 매니페스트 `resources[].{ uri, digest: "sha256:<hex>", size }` 또는 `dynamic`; `directoryRead: true`일 때만 `resources/directory/read` | 바이트는 동일 서버의 `resources/read`로만 획득해 `bot_skill_staging`에 스테이징한다. `dynamic` 리소스는 이전 승인을 승계하지 못한다. |
| **Files** (`io.modelcontextprotocol/files`, WG draft 고정 리비전) | 확장 미지원 시 Capability Gate가 `extension` 또는 `capability_unavailable` 분기 | 업로드: `tools/call` → `resultType: "upload_required"`, `uploads[]`, `requestState` → 바이트 전송 후 동일 도구·인자 + `requestState` 재호출. 다운로드: `result._meta["io.modelcontextprotocol/files"].downloads[]` | endpoint는 `text`/`image`만으로 결과를 재조립해 `_meta`를 떨어뜨리지 않는다. `url`/`path` 경로별 권한, `credentials: "include"`의 동일 origin 제한, 스트리밍 크기·SHA-256을 검증하며 서명 URL·헤더·`requestState`를 DB·로그에 남기지 않는다. |

---

## Part 3 — Stage 3 아키텍처 명세

### 3.1 순수 Rust 코어 확장 (`crates/af-provider-exec`)

단일 크레이트 `crates/af-provider-exec`를 유지하며 `#![forbid(unsafe_code)]`, 외부 크레이트 0개(`std` 전용), `[profile.release]`, 릴리스 바이너리 `< 1,048,576` B (`786,432` B 초과 시 경고)를 강제한다.

| 서브커맨드 | 입력 (stdin JSON / 플래그) | 출력 (stdout JSON) | 거부 코드 (종료 2) | 책임 경계 |
|---|---|---|---|---|
| `verify-skill-manifest --root <abs> --stdin` | 매니페스트 JSON (`resources[].{ uri, digest, size }`) | `{ ok, verified: [{ uri, sha256, size }] }` | `sha256_mismatch`, `forbidden_path`, `file_changed`, `invalid_manifest`, `size_mismatch`, `path_escape` | canonical 경로가 `--root` 하위에 있는지 검증, 심볼릭 링크 탈출 차단, 상한(매니페스트 1 MiB·자원 수·파일 크기) 강제. `lock::open_verified_regular_file`·`sha256::digest_file` 재사용. |
| `redact-mcp-target --stdin` | 로그/오류 레코드 JSON 1건 | 기본 거부 허용 목록 투영 (`capability`, `event`, `bytes`, `status_class`, `code`, `target_ref`) | `invalid_utf8`, `input_too_large` | `target_ref`는 URL SHA-256 앞 16 hex. `url`·`headers`·`form`·`requestState`·인라인 바이트는 어떤 중첩 깊이에서도 제거. |
| `shim-report --zero-days <N> --stdin` | `{ today, min_evaluations, registry[], rows[] }` | `{ ok, window_days, candidates[], insufficient_exposure[], unknown_shims[] }` | `invalid_args`, `invalid_report_input` | 시계·DB 무접근. 연속 N개 **완전한 일별 버킷**에서 `firings == 0 AND evaluations >= min_evaluations`인 항목만 `candidates`로 출력. |
| `validate-envelope --kind extension\|subscription --stdin` | 확장/구독 봉투 JSON | 정규화 봉투 (`taint`, `authority_ceiling` 단조 전파 포함) | `invalid_envelope`, `unsupported` | `trust == untrusted` 또는 `source == watch` → `taint = 1`, `authority_ceiling <= 1`. |
| `subscription-step --stdin` | `{ state, event }` (`state`: `open \| closing \| closed`, `event`: `push \| abort \| handler_settled`) | `{ next_state, action: "deliver" \| "drop_closed" \| "drop_aborted" \| "close_now" \| "noop", reason }` | `invalid_transition`, `invalid_envelope` | **순수 Rust Subscription 수명 FSM.** `open → push → abort/settle → closed`의 모든 허용 전이와 abort/settle 경합·늦은 push 드롭을 결정적으로 판정한다. TS는 `AbortSignal`과 I/O만 바인딩한다. |

- 모든 신규 서브커맨드는 `app/packages/providers/src/util/`의 TS 쌍둥이와 `provider-exec-parity.json` (`version: 2`) 차등 동치성 테스트를 가진다. `execution-envelope.ts`는 등록 8개 프로바이더 + `fake` 예외 + `scopeUnknownCases`까지 오류 코드 수준으로 정렬한다.
- **목표 ① 실행 파일 절반으로 (Size Budget):** `crates/af-provider-exec`는 `#![forbid(unsafe_code)]`, 외부 크레이트 0개(`std` 전용), `[profile.release]`(`opt-level="z"`, `lto="fat"`, `codegen-units=1`, `strip="symbols"`, `panic="abort"`)를 유지하며, 절대 상한 **`< 1 MiB` (`< 1,048,576` B)** · 목표 **`<= 512 KiB`**(현재 `471,056` B / `460.0 KiB`, 일반 바이너리 대비 >50% 경량, Bun/Node 단일 실행 런타임 대비 초경량)를 릴리스 게이트로 잠근다.
- **목표 ② `bun` · `tsrs`보다 빠르게 (Latency Gate):** 모든 결정적 핫패스(`sha256`, `sanitize-env`, `frame-rpc`, `verify-lock`, `verify-skill-manifest`, `redact-mcp-target`, `Subscription` FSM)를 `./target/release/af-provider-exec-bench --iterations 1000` 릴리스 게이트로 측정해 Bun 및 Node/TSRS wall-time 대비 엄격히 빠른 실행 시간과 핫패스 할당·회귀 0건을 유지한다.

### 3.1.1 Electron 메인·백그라운드 스레드 분리 및 메모리 규율 (`E1`, `E2`, `E3`, `E5`)

- **Renderer(UI 스레드) 격리:** `lint-electron-boundaries.mjs`(`renderer-no-electron-import`, `renderer-no-node-builtin`, `renderer-no-server-or-runner-import`)와 `lint-renderer-memory.mjs`(폴링 타이머·전역 리스너 누수 0건)를 강제한다.
- **Electron Main 스레드 비블로킹 규율:** Main은 UI·창·트레이·IPC 라우팅만 수행하며 기동 허용 목록 6개 파일 외 동기 파일·프로세스 I/O 및 크로스 계층 import를 차단한다(`main-no-blocking-sync-io`, `main-no-renderer-import`, `preload-no-node-io`, `preload-no-app-cross-import`).
- **백그라운드 프로세스/스레드 분리:** SQLite I/O, MCP task 폴링(`run-driver.ts` 단일 타이머), 프로바이더 서브프로세스, 확장 호스트, 암호화 백업·복원, Rust 핫패스 검증은 `apps/server`, `apps/runner`, 네이티브 `af-provider-exec`(또는 필요 시 `utilityProcess`/worker thread)에서만 실행한다.
- **지속 메모리 상한:** `destroy()` 전 flush 및 `destroy()` 성공 후 핸들 해제(`E3`), `tray-only` 렌더러 0개, `bench-desk-memory.mjs --scenario bots-all --json`(`bots-10-idle` RSS `<= +15 MB`·기울기 `<= 1 MB/h`, `bots-3-active-fake` `<= +20 MB`)을 상시 검증한다.
- **디렉터리 구조 = 결정론적 컨텍스트 (Directory structure as context):** `app/apps/web`(Renderer UI 스레드), `app/apps/desktop/src/main`(Electron Main), `app/apps/desktop/src/preload`(Preload 브리지), `app/apps/server`·`app/apps/runner`(백그라운드 프로세스), `crates/af-provider-exec`(순수 Rust 핫패스), `extensions/ext-mcp-*`(삭제 가능 능력 모듈)로 물리 디렉터리 경계를 잠가 에이전트와 린터(`lint-electron-boundaries.mjs`, `lint-single-core.mjs`)가 스레드·프로세스 경계 위반을 즉시 차단하게 한다.
- **핫패스 명시 (`*.hot.ts` / Rust 승격):** 모든 매 틱·고빈도 루프(WS 스냅숏 델타 투영, `drainOnce` 틱 평가, Work Board 버킷 투영)는 명시적 `*.hot.ts` 모듈로 격리하거나 `crates/af-provider-exec`로 승격하며 틱당 힙 할당·타이머 생성 0을 강제한다(Track 2에서 `lint-renderer-memory.mjs`·`lint-anti-slop.mjs` 검증 규칙 추가).

### 3.2 영속 SQLite 스키마 (`app/apps/server/src/db/schema-p5.ts`, 단일 마이그레이션)

`app/apps/server/src/db/schema.ts` 배럴에 연결하고 단일 Drizzle 마이그레이션(`app/apps/server/drizzle/`, #219 뒤 `server-rs/crates/af-desk-db/migrations/`)으로 생성한다. `CONTRACTS.md` §9에 따라 열 이름에 `abort`·`cancel`·`pause`·`hold`·`card_state`·`approval_answer`·`desired`를 넣지 않는다(비코딩 봇 도메인 허용 목록 외 신규 금지).

```sql
CREATE TABLE bot_mcp_tasks (
  server_id TEXT NOT NULL,
  task_id TEXT NOT NULL,
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
  step_id TEXT NOT NULL,
  tool_name TEXT NOT NULL,
  route_mode TEXT NOT NULL CHECK (route_mode IN ('native', 'shim')),
  shim_id TEXT,
  protocol_version TEXT NOT NULL CHECK (protocol_version IN ('2025-11-25', '2026-07-28')),
  status TEXT NOT NULL CHECK (status IN ('working', 'input_required', 'completed', 'failed', 'stopped')),
  status_message TEXT,
  ttl_ms INTEGER CHECK (ttl_ms IS NULL OR ttl_ms > 0),
  remote_poll_interval_ms INTEGER CHECK (remote_poll_interval_ms IS NULL OR remote_poll_interval_ms >= 0),
  effective_poll_interval_ms INTEGER NOT NULL CHECK (effective_poll_interval_ms >= 250),
  next_poll_at INTEGER NOT NULL,
  expires_at INTEGER,
  input_requests_json TEXT CHECK (input_requests_json IS NULL OR json_valid(input_requests_json)),
  needs_you_card_id TEXT,
  send_intent_id TEXT,
  send_intent_state TEXT CHECK (send_intent_state IS NULL OR send_intent_state IN ('pending', 'sent', 'acked', 'reconcile_required')),
  send_intent_payload_sha256 TEXT,
  stop_requested_at INTEGER,
  result_sha256 TEXT CHECK (result_sha256 IS NULL OR (length(result_sha256) = 64 AND result_sha256 NOT GLOB '*[^0-9a-f]*')),
  result_is_error INTEGER NOT NULL DEFAULT 0 CHECK (result_is_error IN (0, 1)),
  error_json TEXT CHECK (error_json IS NULL OR json_valid(error_json)),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  terminal_at INTEGER,
  PRIMARY KEY (server_id, task_id),
  CHECK ((status IN ('completed', 'failed', 'stopped')) = (terminal_at IS NOT NULL))
);
CREATE INDEX idx_bot_mcp_tasks_poll ON bot_mcp_tasks(status, next_poll_at);
CREATE INDEX idx_bot_mcp_tasks_run ON bot_mcp_tasks(run_id, status);

CREATE TABLE shim_firings (
  shim_id TEXT NOT NULL,
  bucket_day TEXT NOT NULL,
  capability TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN ('mcp_shim', 'prompt_shim', 'provider_quirk', 'polyfill')),
  evaluations INTEGER NOT NULL DEFAULT 0 CHECK (evaluations >= 0),
  bypassed INTEGER NOT NULL DEFAULT 0 CHECK (bypassed >= 0),
  firings INTEGER NOT NULL DEFAULT 0 CHECK (firings >= 0),
  bucket_complete INTEGER NOT NULL DEFAULT 0 CHECK (bucket_complete IN (0, 1)),
  last_fired_at INTEGER,
  PRIMARY KEY (shim_id, bucket_day)
);

CREATE TABLE bot_skill_staging (
  staging_id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  server_id TEXT NOT NULL,
  skill_uri TEXT NOT NULL,
  manifest_sha256 TEXT NOT NULL,
  tree_sha256 TEXT NOT NULL,
  is_dynamic INTEGER NOT NULL DEFAULT 0 CHECK (is_dynamic IN (0, 1)),
  files_json TEXT NOT NULL CHECK (json_valid(files_json)),
  status TEXT NOT NULL CHECK (status IN ('staged', 'verified', 'rejected', 'promoted')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  UNIQUE (bot_id, server_id, skill_uri, tree_sha256)
);

CREATE TABLE bot_mcp_file_hosts (
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  host TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (bot_id, host)
);

CREATE TABLE bot_exec_hosts (
  host_id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('local', 'ssh', 'remote_agentflow')),
  label TEXT NOT NULL,
  address TEXT,
  state TEXT NOT NULL CHECK (state IN ('ready', 'server_required', 'unreachable')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
```

- `bots` 테이블에 선택 열 `exec_host_id`, `origin_template_id`, `avatar_seed`를 추가한다.
- **봇별 루틴 격리:** 루틴 상태 행은 전역 `routine_id` 충돌을 막기 위해 봇 범위 고유 식별자(`${botId}:${catalogRoutineId}` 또는 `(bot_id, routine_id)` 복합 키)로 격리해, 두 봇이 같은 카탈로그 루틴을 설치해도 한쪽의 활성/시각 변경이 다른 봇에 번지지 않게 한다.

### 3.3 `tasks` 내구 런타임 (코어, Class A)

1. **생성:** MCP 도구 호출이 task를 반환하면 응답 수신 즉시 같은 SQLite 트랜잭션에서 `(server_id, task_id, bot_id, run_id, step_id, route_mode, shim_id)`를 커밋한다.
2. **폴링:** `P45RunDriver.drainOnce`의 단일 서버 타이머 안에서 틱당 최대 25건을 조회한다(`effective_poll_interval_ms = max(250, remote_poll_interval_ms ?? 250, pollIntervalMs)`). 만료(`expires_at <= now`)는 원격 실패로 단정하지 않고 `tasks/get` 재확인 후 응답 불가 시에만 `failed`로 기록한다. 늦은 poll 응답은 `WHERE terminal_at IS NULL` CAS로 종결 상태를 덮지 못한다.
3. **승인·송신·ACK·재조정 FSM (로컬 트랜잭션과 네트워크 송신 분리):**
   - `input_required` 수신 시 `bot_runs.state → NEEDS_YOU`, `Needs you` 카드 1장 생성(원격 문구는 `taint = 1`).
   - 소유자 답변 시 **1단계(로컬 SQLite 트랜잭션):** `bot_approvals` CAS(`policy_epoch`·원문 SHA-256·1회 소비)와 `send_intent_id`/`send_intent_state = 'pending'`을 함께 커밋한다.
   - **2단계(트랜잭션 밖 네트워크 송신):** `tasks/update({ taskId, inputResponses })` 전송 → `send_intent_state = 'sent'`.
   - **3단계(ACK / 불확실성 처리):** 원격 ACK 수신 시 `send_intent_state = 'acked'`로 기록하고 `tasks/get` 결과에 맞춰 `working` 또는 종결 상태로 전이한다. 송신 후 ACK 전 크래시·타임아웃 시 `send_intent_state = 'reconcile_required'`로 두고 재기동 시 무조건 재전송하지 않고 `tasks/get`으로 원격 상태를 먼저 대조한다.
4. **E-Stop 및 백업 복원:**
   - E-Stop 전이 처리기가 활성 task마다 `tasks/cancel`을 1회(상한 시간) 협력 전송하고 `stop_requested_at`을 기록한다. E-Stop 직후 늦게 도착한 `task_id`는 즉시 `stop_requested_at`을 찍고 취소 경로로 보낸다. `ESTOPPED`된 run은 원격 응답으로 되살리지 않는다.
   - 백업 복원(`CONTRACTS.md` §26.4) 시 미확정 `send_intent`와 비종결 task는 자동 재전송하지 않고 `reconcile_required` / `NEEDS_YOU`로 전환한다.

### 3.4 `skills` 해시 검증 게이트 (코어, Class A)

- `bot_run_skill_ref_reads`의 기존 SQLite `CHECK (rel_path LIKE 'references/%')`를 존중한다. 미승인 `SKILL.md`·스크립트·카드 미리보기는 `bot_skill_staging`에만 저장한다.
- 스테이징된 바이트는 `af-provider-exec verify-skill-manifest`로 정렬된 파일 목록·역할·SHA-256·크기를 검증한다.
- 저장소 내장 스킬은 검증된 Git commit(40-hex) + canonical `tree_sha256`(64-hex) + `pinned_by = 'owner'`로 고정한다(`D-T2`). 원격 MCP 스킬은 서버 발급 리소스 다이제스트로 검증하며 `is_dynamic = 1` 리소스는 기존 승인을 승계하지 못한다.
- `resources/read`만으로는 스킬을 활성화하지 않으며, 소유자 승인 후 `bot_run_skill_activations` 기록으로만 활성화한다. 스크립트는 `bot_skill_script_approvals` 전까지 inert다.

### 3.5 `files` Vault 브리지 및 무비밀 로깅 (코어, Class A)

- `CredentialBroker`와 `SafeEgressGuard` 단일 코어를 재사용해 `https:` 포트 443, `bot_mcp_file_hosts`(봇당 최대 50개, 트랜잭션 카운트 검사) 완전 일치, `redirect: "manual"`(3xx → `redirect_blocked`), 금지 헤더(`Authorization`, `Cookie`, `Host`, `Content-Length`, `Date`, `User-Agent`) 차단을 집행한다.
- `credentials: "include"`는 커넥터 동일 origin(scheme+host+port)에만 허용하며 대용량/다중 업로드는 `"omit"`을 강제한다.
- 모든 로그·트레이스·오류 응답·IPC는 `redact-mcp-target`을 통과한 허용 필드만 내보낸다.

### 3.6 통합 `Subscription + AbortSignal` 파이프라인

- `app/apps/server/src/bots/subscriptions/`가 `schedule`, `watch`, `webhook`, `channel`, `email`, `mcp_event`, `manual`의 수명을 단일 인터페이스로 통합한다.
- 상태 전이(`open → push → abort/settle → closed`, 늦은 push 드롭, abort/handler 종료 경합)는 Rust `subscription-step`과 동일 TS 쌍둥이가 판정한다.
- TS 어댑터는 루틴 pause/삭제·봇 `estop`·서버 종료 시 `AbortSignal`을 발화하고, 진행 중 `PrecheckExecutor`에 `signal`을 전달한다. `TriggerPipeline`과 `OccurrenceOutbox`의 기존 dedup 키·`SAVEPOINT`·`M-09` 내구성은 보존한다.

### 3.7 AgentFlow Native Removable Extension Host (Class B)

```
[Agent / Bot Runtime] ──MCP (2025-11-25 | 2026-07-28)──▶ [Desk MCP / Outbound Client]
                                                                 │
                                                          [Capability Gate] (순수 함수, evaluations++)
                                              ┌──────────────────┼────────────────────┐
                                      네이티브 협상 성공     신뢰된 내장 확장 존재      둘 다 없음
                                          native                 extension           unavailable
                                        bypassed++               firings++      capability_unavailable
                                                                 │
                                               extensions/ext-mcp-{tasks,skills,files}/
                                               (신뢰된 내장 ESM 모듈 + extension.json)
```

- **외부 런타임 프로세스 0개:** 확장은 서버 프로세스 내부에서 동적 `import()`되는 신뢰된 내장 ESM 모듈이다. 어떤 외부 CLI도 spawn하지 않는다.
- **신뢰 경계:** 동적 `import()` 대상은 패키지에 포함된 신뢰된 `extensions/ext-mcp-{tasks,skills,files}/`로만 한정한다. `From a link` 및 가져온 스킬은 **절대 ESM으로 로드하지 않고 데이터로만 다룬다.**
- **배포 패키징:** [`app/apps/cli/scripts/copy-assets.mjs`](../../app/apps/cli/scripts/copy-assets.mjs)와 [`app/apps/desktop/scripts/copy-assets.mjs`](../../app/apps/desktop/scripts/copy-assets.mjs)가 `af-provider-exec` 바이너리와 `extensions/ext-mcp-{tasks,skills,files}/`를 배포 산출물에 포함한다.
- **비정적 결합:** 코어(`crates/af-provider-exec`, `app/apps/server/src/`, `app/packages/`)는 `extensions/ext-mcp-*`를 정적 `import`/`require`/`mod` 하지 않는다(`lint-single-core.mjs`가 `extensions/` 스캔 및 정적 참조 0건을 강제). `AFDESK_B_OFF=1`이면 확장을 0개 로드한다.
- **`ShimRegistry` & 2단계 Unship:** 미등록 `shim_id`는 즉시 실패. 카운터는 `drainOnce`에서 `(shim_id, bucket_day)`로 upsert하며, 하루가 완전히 끝난 버킷(`bucket_complete = 1`)만 연속 N일 `firings == 0 AND evaluations >= min_evaluations` 후보 판정에 쓴다. 삭제는 사람 승인 후에만 수행한다.

### 3.8 Working Bots 2.0: 실제 실행 경로, Orca Tree/Board, 템플릿 갤러리 & New Bot

1. **실제 작동 봇 E2E 경로 (`bot-live-run.ts`, `run-driver.ts`, `runner`):**
   - `bot-live-run.ts`는 `bot.role` 요약 대신 전체 `instructionsMd`(SOUL)와 사용자가 선택한 명시적 `model`·`providerBinding`·봇별 허용 MCP 도구를 실행 경로에 전달한다.
   - 선택한 `providerBinding`/`model`이 해당 능력을 지원하지 않으면 다른 프로바이더로 조용히 대체하지 않고 fail-closed(`provider_binding_mismatch` / `capability_unavailable`)로 보고한다.
   - 코딩 위임은 `af_delegations` 테이블과 `af start --request-id <uuidv5> --origin bot:<stepId>`로 연결하며 완료는 오직 `run.done`이다.
2. **Rakazo 루틴 편집 및 안전한 테스트 실행:**
   - 루틴 편집기(Active 토글, 이름, 지시, 매일/요일/시각 스케줄, 실행 이력)와 안전한 테스트 실행 API(`POST /api/bots/:botId/routines/:routineId/run` — 루틴을 활성화하지 않고, 외부 쓰기 권한을 우회하지 않으며, 결과와 `Needs you` 카드를 동일 피드에 기록)를 제공한다.
3. **Orca Sidebar Tree & Work Board:**
   - 코딩 작업 소유권은 임시 `botId → sessionId`가 아니라 `af_delegations` 조인으로 연결한다.
   - WS 스냅숏은 `(epoch, seq, asOf)` 단조 순번을 가져 재접속 시 중복·역행을 차단한다.
   - `truth: "af" | "bot"` 판별 합집합을 강제하며, 공용 `done` 불리언을 두지 않는다. 헤더 요약(`1 needs you · 2 working`)은 활성 상태 계수로 계산하고 열 행 수(예: 진행 중 + 대기 행)와 의미를 분리한다. #ID·연령·읽지 않음·성공/취소·필터·`Show N more` cursor 정렬을 고정한다.
4. **멈춤 사유 4분리 & 보장 등급 배지:**
   - `provider_backoff`(유효 `retry_at` → 자동 재개 대상 / `retry_at == null` → 사람 필요), 예산 정지, 사람 보류/일시정지, 중단을 분리 표시한다.
   - `M4` 보장 등급 배지는 1차 화면에 유지한다.
5. **`Bot templates` 17개 갤러리 & `New bot` 모달 (`D-T1`–`D-T5` 반영):**
   - 기존 8팩(`GET /api/bots/packs`)과 승인된 6개 역할 팩(`qa_engineer`, `ci_watch`, `review_buddy`, `release_notes`, `standup`, `docs_helper`) + `coding_coordinator`를 보존하며, 신규 17개 템플릿(`coding` 6 · `releases_ci` 3 · `planning_docs` 2 · `ops` 2 · `personal_assistant` 4; `지원 및 분류`는 빈 분류 필로 표시 per `D-T1`)은 [`builtin-template-catalog.ts`](../../app/apps/server/src/bots/scenarios/builtin-template-catalog.ts)에 분리해 `release_notes` 등의 builtin unique index 충돌을 방지한다(`D-T5`).
   - 각 템플릿 연동 슬롯은 단일 `required` 불리언 대신 `requirement: "required" | "any_of" | "optional"`과 `groupId`를 지원해 대체 연동(`Pager/Linear/GitHub 중 1개`) 및 선택 연동을 정확히 표현하며, 봇별 실제 부여 권한 기준으로 연결 상태를 표시한다.
   - `New bot` 모달은 `컴퓨터`(로컬 Mac 기본 + 실행 가능한 기존 paired host per `D-T4`), `에이전트`(tier 파생, `external` 제외), `Bring it over`(stat 전용 감지 + open 시점 root/symlink 검증 + 비밀 거부 목록), UUID 6-hex salt 기반 한글/혼합 slug 생성, 기존 접근성 이름(`Bot role`, `Bot display name`, `Create Bot`)과 L0 설치 확인을 보존한다.

---

## Part 4 — Anti-Slop & 12-Factor Software Factory (Part D)

`dmmulroy/anti-slop`(MIT)과 Dex Horthy의 12 Rules를 AgentFlow Desk 개발·검증 파이프라인의 규범 계층으로 통합한다.

### 4.1 결정론적 Back Pressure 게이트 (`app/scripts/lint-anti-slop.mjs`)

`pnpm --dir app lint` 파이프라인에 결정론적 정적 게이트 `app/scripts/lint-anti-slop.mjs`를 추가해 AI 생성 슬롭이 리뷰 단계에 도달하기 전에 기계적으로 차단한다:

| 검사 축 | 차단 대상 | 허용 경계 |
|---|---|---|
| **ADR-0001 `no-comments` 강제** | 해설성 주석, 섹션 배너(`// ===`), 주석 처리된 코드, `TODO/FIXME` 변명, 정확성·안전성 린트 억제(`#[allow]`, `biome-ignore`, `@ts-ignore`, `@ts-expect-error`) | ADR-0001 허용 예외 5종(라이선스 헤더, 외부 OS/프로토콜 강제 비자명 동작, 공개 API JSDoc, 이슈/SPEC 링크)만 통과 |
| **사일런트 실패 차단** | 오류를 삼키는 빈 `catch {}` 블록(네트워크/DB/승인/경계 경로), 미사용 fallback 분기, 가짜 성공 반환(`return { ok: true }` 스텁) | 명시적 무시 사유가 타입/헬퍼로 인코딩된 종료 정리(`killTree`의 `ESRCH` 무시 등)만 허용 목록 관리 |
| **스펙·보안 경계 누수 차단** | `extensions/ext-mcp-*` 정적 참조, `app/**` 제품 카피 내 영감 출처 제품명, 1차 UI 금지 토큰 노출, 스키마 금지 열 이름 | 기존 5종 경계 린터(`lint-{single-core,af-boundaries,renderer-memory,electron-boundaries,bot-walls}.mjs`)와 결합해 단일 `pnpm --dir app lint`로 실행 |
| **죽은 코드·추측성 추상화 억제** | 미참조 export·미사용 helper·단일 구현체 과잉 인터페이스 래퍼 | 공개 패키지 배럴(`packages/contracts`, `packages/providers`)의 계약 export 제외 |

### 4.2 Forward Pressure / Back Pressure 루프 및 복리화 (Compounding)

- **Forward Pressure(생성 가속):** 병렬 워커 분할(Wave 0–2), 명확한 파일 소유권, 결정적 픽스처(`FakeHarness`, `provider-exec-parity.json`)로 구현 속도를 확보한다.
- **Back Pressure(자동 제동):** 모든 PR은 `cargo fmt/clippy/test/release-size` → `pnpm build/typecheck/lint` → `vitest` → `bench-desk-memory --scenario bots-all` → `abort_model`/`gates_model`(`design/model/src/bin/*.rs`)를 통과해야 다음 단계로 넘어간다.
- **복리화 규칙(Compounding Rule):** 리뷰·QA·운영에서 발견된 결함은 수정 커밋만으로 끝내지 않고, **같은 결함이 다시 들어올 수 없도록** 가장 저렴한 결정론적 방어선(1순위: 타입/스키마 → 2순위: `lint-anti-slop.mjs`/경계 린터 → 3순위: 차등 픽스처/회귀 테스트)에 영구 편입한다.

### 4.3 기대 고통도 기반 2-레인 품질 규율 (Two-Lane Quality by Expected Pain)

| 레인 | 대상 영역 | 변경 비용·고통도 | 적용 규율 |
|---|---|---|---|
| **Lane 1 — Class A 영구 코어** | `crates/af-provider-exec`, `app/apps/server/src/af/`, `bot_approvals` CAS, `CredentialBroker`/`SafeEgressGuard`, Drizzle 스키마/백업·복원, `Subscription` FSM | 매우 높음 (데이터 손실·보안 경계·원장 파손) | 형식 모델(`design/model/src/bin/abort_model.rs`, `gates_model.rs`), Rust/TS 차등 동치성 픽스처, 적대적 멀티모델 리뷰(`BLOCKING: 0, MAJOR: 0`), 장치를 끄면 실패하는 부정 시험 필수. |
| **Lane 2 — Class B 삭제 가능 계층** | `extensions/ext-mcp-{tasks,skills,files}/`, 일시적 모델 보정 shim, UI 탐색 실험 | 낮음 (`rm -rf`로 즉시 제거 가능) | 코어 비정적 결합, `AFDESK_B_OFF=1` 차단, `ShimRegistry` 노출 계수 및 연속 N일 0회 발동 시 사람 승인 삭제(Unship). |

### 4.4 시각 정렬 (`show-me` HTML), 통합 포지(Unified Forge), Review Alpha

- **Visual Alignment (`show-me` HTML):** Orca Tree/Board, `Bot templates` 17개 갤러리, `New bot` 모달처럼 상태 조합이 많은 UI는 구현 전·중에 상태별 매트릭스를 담은 독립 실행형 HTML(`show-me` 프리뷰)로 시각 정렬을 확인한 뒤 프로덕션 React 코드로 반영한다.
- **Unified Forge:** 이슈/스펙(`design/SPEC`) → 브랜치/구현 → 결정론적 Back Pressure 게이트 → 독립 리뷰어(`opus-reviewer` 등) → PR 증거 첨부 → 병합까지 단일 추적 사슬을 유지한다(하위 이슈 1개 = 패키지 1개 = 브랜치 1개 = PR 1개).
- **Review Alpha (`verifiedScope` vs `unverifiedScope`):** 모든 QA 보고서, 봇 산출물 영수증, PR 검증 섹션은 아래 두 필드를 **반드시 분리 명시**한다. 미실행·미관측 항목을 통과로 뭉개는 것을 금지한다:
  - `verifiedScope`: 실제 실행한 명령, 대상 Git SHA, 런타임/OS/기기, 관측된 수치·통과 건수.
  - `unverifiedScope`: 실행하지 못한 체크(예: 실 macOS 서명 패키지 Keychain 팝업, 유료 실모델 API, Windows/Linux 미실행 매트릭스, `P4` 미정의 `E4`).

---

## Part 5 — 계약 결정 요약, 검증 게이트 및 외부 오라클

### 5.1 소유자 승인 계약·설계 결정 (`ADR-0002` 연계)

| ID | 판정 | 반영 위치 |
|---|---|---|
| `C-1` | **명시적 계약 개정 반영:** Desk 물리 DB를 `<home>/agentflow.db`(레거시 계약 명칭 `desk.db` 및 `codeden.db` 읽기·백업 복원 폴백 보존)로, 상호배제 잠금을 `<home>/desk.server.lock` 커널/PID 배타 잠금으로 정합 | [`CONTRACTS.md`](CONTRACTS.md) §9, §20.2, §26.4 |
| `C-2` | **현 계약 유지:** `af` 코딩 워커는 `claude \| codex` 2종으로 확정. `unscoped` 5종은 비-af 봇/세션 전용 | [`CONTRACTS.md`](CONTRACTS.md) §3.4, §14 |
| `C-3` | **명시적 계약 개정 반영:** cgroups v2가 없는 비-Linux 등급 C·D 호스트의 Orchestrator/PM 역할 범위는 호스트 출처·origin 격리(`§18.4`)로 실행하며, Linux cgroups v2와 `claude \| codex` 코딩 워커 스코프는 유지 | [`CONTRACTS.md`](CONTRACTS.md) §18.1 |
| `C-4` | **명시적 계약 개정 반영:** `af`가 권위 있는 backoff deadline을 내기 전까지 `waiting.since`의 호스트 `provider_backoff` 재시도 임시 폴백을 명시 허용(사람 대기·예산·중단은 타이머 재개 금지) | [`CONTRACTS.md`](CONTRACTS.md) §19 |
| `E4` | **미검증 유지:** `P4-BOT-PLATFORM.md`에 독립 정의가 없으므로 `E1`–`E3`, `E5`만 준수 판정 대상 | `ADR-0002` |
| `D-T1`–`D-T5` | 17개 템플릿 유지(`지원 및 분류` 빈 필), 번들 스킬은 검증 커밋+canonical tree SHA 고정, 제품 카피 외 임포터 식별 허용, 로컬 Mac+실행 가능 paired host만 선택, 기존 8팩+6역할팩+`coding_coordinator` 보존 및 카탈로그 분리 | 본 명세 §3.8, `ADR-0002` |

### 5.2 검증 게이트 명령

| 축 | 명령 | 통과 기준 |
|---|---|---|
| **Rust 코어·크기·의존성** | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --release && stat -f%z target/release/af-provider-exec && cargo tree -p af-provider-exec` | 경고 0, 전 테스트 통과, 릴리스 `< 1,048,576` B, 외부 크레이트 0 |
| **형식 모델** | `cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model && cargo run --release --manifest-path design/model/Cargo.toml --bin gates_model` | 반례 0, 모델 diff 0 |
| **Desk 빌드·타입·린트·Anti-Slop** | `pnpm --dir app build && pnpm --dir app typecheck && pnpm --dir app lint` (`lint-anti-slop.mjs` 포함 6종 린터) | 오류·위반 0 |
| **스키마·테스트** | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db && pnpm --dir app test` (`@codeden/server`와 `drizzle-kit check`는 `1c2b7368e`에서 없어졌다. 마이그레이션은 `server-rs/crates/af-desk-db/migrations/`) | 단일 마이그레이션 체인, 실패 0, 신규 skip 0 |
| **Electron 메모리 (`E5`)** | `node --expose-gc app/scripts/bench-desk-memory.mjs --scenario bots-all --json` | quiet 10×600 tick RSS +15 MB 이하·기울기 ≤ 1 MB/h, 브라우저 3 + hibernation 2회 +20 MB 이하, tray 렌더러 0 |
| **4-Way Unship 적합성** | 패키징된 CLI·Electron에서 **기준선(native + 3개 shim 각각 실제 호출 성공)** 증명 후, 임시 사본에서 `rm -rf` 4회(개별 3회 + 전체 1회)마다 frozen install·build·start·call·restart 실행 | 매회 컴파일/테스트 통과, 남은 확장·native 정상 동작, 삭제 경로 `capability_unavailable`, 비종결 task → `NEEDS_YOU` 고아 0, 정적 참조 `ext-mcp-` 0건 |
| **GitHub CI 확인** | `gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[] \| .path + " " + .state'` | CI는 켜져 있다(2026-12-05 기준 워크플로 셋 모두 `active`). 유료 모델을 부르거나 비밀을 쓰는 워크플로는 없어야 한다 |

### 5.3 외부 오라클 (`O1`–`O10`) 및 장치를 끄면 실패하는 시험

- `O1`–`O2`: FIPS 180-4 벡터 + `shasum -a 256` + `node:crypto` 3자 일치; `stat`/`cargo tree` 파일시스템·Cargo 직접 측정.
- `O3`: 4-Way Unship 적합성 시험(기준선 shim 호출 성공 선행 + 삭제 후 frozen install/build/start/call/restart).
- `O4`: Canary 무비밀 검사 — URL 토큰·헤더·`requestState`·파일 바이트·`.env`/`auth.json`에 고유 canary를 심고 로그·DB·IPC 캡처 전체에서 0건 확인(차단을 끄면 실패).
- `O5`: `2025-11-25` SDK 및 `2026-07-28` 사양에서 캡처한 MCP 와이어 골든 픽스처로 양쪽 전송·어댑터 검증.
- `O6`: 재기동·복원 시험 — DB 핸들을 닫고 새 드라이버로 열어 `tools/call` 재전송 0건, `tasks/get` 재개 ≥ 1건, 복원된 과거 승인·미확정 `send_intent` 자동 재실행 0건 확인.
- `O7`: `.agent-flow/` 트리 해시 불변 및 봇 estop 구간 `af-calls.jsonl`의 `abort` 호출 0건.
- `O8`: 1차 화면 렌더 금지 토큰 0건(보장 등급 배지는 유지), 렌더러 폴링/재귀 타이머 0건.
- `O9`: `shimReportCases`의 "트래픽 0인 0회 발동"과 미완결 버킷이 `candidates`가 아닌 `insufficient_exposure`로 분류되는지 확인.
- `O10`: `FakeHarness` 기반 첫 작동 봇 E2E 수락 시나리오(실제 ingress `cron`/`watch`/`webhook` → 명시적 `bot`/`binding`/`model`·`instructionsMd`·봇별 MCP 도구 → 승인 또는 직접 답변 → 산출물 → Orca Tree/Board 반영; 코딩 예제는 `af_delegations` → `af start` → `run.done`까지 분리 검증; Rakazo 테스트 실행은 루틴 비활성 유지).

---

## Part 6 — 병렬 구현 계획 (Wave 0–2) 및 되돌리기 규칙

### 6.1 실행 웨이브

| Wave | 워커 / 방식 | 소유 범위 | 수락 명령 |
|---|---|---|---|
| **Wave 0** (직렬 1명) | 공유 계약·스키마·픽스처 | `app/packages/contracts/src/{p45-templates,p5-mcp-ext,p5-board}.ts`, `app/apps/server/src/db/schema-p5.ts` + 단일 Drizzle 마이그레이션, `provider-exec-parity.json` `version: 2` 골격, `app/scripts/lint-anti-slop.mjs`, MCP `2025-11-25`/`2026-07-28` 와이어 픽스처(`O5`) | `drizzle-kit check`, `migration-chain.test.ts`, `pnpm --dir app typecheck && pnpm --dir app lint` |
| **Wave 1** (병렬 4명) | `rust-harness-core` | `crates/af-provider-exec/**`, `Cargo.toml`, `Cargo.lock`, `app/packages/providers/test/parity/**`, `app/packages/providers/src/util/` TS 쌍둥이 | Rust 게이트 + `< 1 MiB` + `version: 2` 전수 parity |
| | `mcp-tasks-runtime` | `app/apps/server/src/bots/{mcp-client,mcp-tasks,subscriptions}/**`, `bots/p45-wiring/run-driver.ts`, `bots/routines/trigger-pipeline.ts`, `bots/watches/occurrence-outbox.ts`, `bots/bot-live-run.ts` | Dual MCP 양방향 시험, 승인/`send_intent`/ACK/estop/복원 FSM, `O6`, `O7`, 작동 봇 E2E(`O10`) |
| | `deletable-ext-host` | `extensions/ext-mcp-{tasks,skills,files}/**`, `app/apps/server/src/extensions/**`, `app/apps/server/src/mcp/endpoint.ts`, `app/apps/runner/src/mcp/proxy.ts`, `app/packages/contracts/src/runner/mcp-link.ts`, `app/apps/{cli,desktop}/scripts/copy-assets.mjs`, `app/scripts/lint-single-core.mjs` | 기준선 native+3 shim 호출 증명 + 4-Way Unship(`O3`), `O4` |
| | `orca-bots-ui-builder` | `app/apps/web/src/components/bots/**`, `app/apps/server/src/bots/{board,import,hosts}/**`, `bots/scenarios/{builtin-template-catalog,builtin-skills}/**`, `routes/bots-templates.ts`, `routes/bots.ts`(`CreateBotBodySchema`·루틴 테스트 실행) | `show-me` HTML 시각 정렬, `O8`, `N-TPL-1`–`6`, `bench-desk-memory.mjs --scenario bots-all --json` |
| **Wave 2** (직렬 1명) | 통합·배선·검증 | `services/container.ts`, `server.ts`, `AFDESK_B_OFF=1` 행렬, Part 5 전체 게이트 + Review Alpha(`verifiedScope`/`unverifiedScope`) 리포트 | Reviewer 승인 후 `BUILD → TYPECHECK → LINT → TEST → E5 → UNSHIP` |

### 6.2 실패 및 되돌리기 기준

| 조건 | 조치 |
|---|---|
| 릴리스 바이너리 `>= 1,048,576` B | 병합 금지. 마지막 추가 서브커맨드부터 되돌림 |
| Rust ↔ TS parity 불일치 1건 | 병합 금지. 픽스처를 약화해 맞추지 않음 |
| 4-Way Unship 시험 중 1회 실패 또는 기준선 shim 미호출 | 확장 호스트 PR 되돌림, 코어 유지 |
| Canary 1건 검출 (`O4`) | `files`/`Bring it over` 경로를 Class B 스위치 뒤로 내리고 출시 보류 |
| `abort_model`/`gates_model`(`design/model/src/bin/*.rs`) 반례 또는 계약 충돌 | 즉시 중단하고 `IMPLEMENTER-GUIDE.md` §8 설계 변경 절차 진행 |
| `E5` 메모리 게이트 초과 | UI PR 병합 금지(`I8`) |
| 검증 루프 3회 초과 | 사람에게 에스컬레이션 |
