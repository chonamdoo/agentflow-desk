<!-- model: claude-fable-5-2 --effort high · 2026-11-25 -->

**설계안은 아래에 완성했어요. 다만 plan 파일은 못 썼어요: 이 세션에는 `Read`/`Grep`/`Glob`만 있어서 `Write`·`ExitPlanMode`·Explore 에이전트를 부를 수 없었어요.**

읽기만 했고 실행·빌드·측정은 0회예요. 기존 `design/SPEC/P5-DELETABLE-HARNESS-RUST.md`에는 금지된 `pi --mode rpc --no-session` 설계가 3곳에 있어서, 아래 문서가 그 부분을 대체해요.

---

# Part A — `design/SPEC/P5-DELETABLE-HARNESS-RUST.md` 통합본

## 0. 기존 P5 문서에서 바꾸는 것

| 기존 서술 | 판정 | 근거 |
|---|---|---|
| §2.3 Pi RPC 행, §3.2 `Pi RPC Worker` 도식, §4.2 실행 프롬프트의 `pi --mode rpc --no-session` | 삭제. §3.7 Native Extension Host로 대체 | 제약 4 |
| `file:///Users/namdoo/.gemini/antigravity-cli/worktrees/...` 절대 링크 전부 | 저장소 상대 경로로 교체 | 다른 워크트리를 가리킴 |
| `crates/af-harness-rt` 신설 | 하지 않는다. 크레이트는 하나로 유지 | `Cargo.toml:3-5` members는 `crates/af-provider-exec` 하나 |
| §3.1의 1·2: Rust 코어가 Subscription 파이프라인과 `bot_mcp_tasks` 상태 머신을 제공 | 정정. Rust는 결정적 검증 프리미티브만 제공하고, 수명·DB는 TS 서버가 가진다 | `main.rs`는 1회성 CLI이고 `std` 전용이라 SQLite를 열 수 없다 |
| `shim-report`가 `shim_firings`를 직접 읽는 듯한 서술 | 정정. 입력은 stdin JSON | 같은 이유 |
| §2.1 "`paths.ts`는 `CODEDEN_HOME` → `~/.codeden`, `codeden.db`" | 정정. 이미 착륙 | `app/apps/server/src/paths.ts:9-21` |
| "4개 CLI 통합 테스트" | 정정. `#[test]` 6개 | `crates/af-provider-exec/tests/cli_integration.rs` |

## Part 1 — 묻지 않았지만 먼저 잠그는 것

| ID | 잠금 | 왜 먼저인가 |
|---|---|---|
| L1 | **0회 발동은 노출이 있을 때만 Unship 후보다.** `shim_firings`에 `evaluations`(게이트 평가 횟수)를 함께 센다. 후보 조건은 `firings == 0 AND evaluations >= 임계값`이 N일 연속 | 발표 정리 §8이 "일시적 미사용과 역량 내재화를 구분하는 기준 기간은 미공개", "엣지 케이스 회귀 위험"을 명시한다. 트래픽 0과 학습 완료를 구분하지 못하면 리포터가 거짓 후보를 낸다 |
| L2 | **`shim-report`는 시계와 DB를 읽지 않는다.** `today`, 레지스트리 목록, 행을 전부 stdin으로 받는다 | 결정적이어야 TS 쌍둥이와 차등 비교가 된다. "등록됐는데 행이 없는 shim"은 레지스트리가 입력에 있어야 보인다 |
| L3 | **삭제 적합성의 실제 위험은 컴파일이 아니라 살아 있는 내구 상태다.** `bot_mcp_tasks`·`shim_firings`는 코어 소유 테이블이다. 확장이 없는데 그 경로의 비종결 행이 있으면 해당 봇 run을 `NEEDS_YOU` + `capability_unavailable`로 닫는다 | `I9`. 폴더 삭제가 진행 중 task를 조용히 고아로 만들면 안 된다 |
| L4 | **코어와 확장의 경계는 방향으로 가른다.** 내구 task 원장·폴링·승인·검증·egress는 코어(영구, Class A). 확장은 네이티브 지원이 없는 프로바이더에게 같은 능력을 일반 도구로 보여 주는 폴리필 표면(Class B)뿐 | 이 경계가 없으면 `rm -rf`가 내구 상태 기계를 같이 지운다 |
| L5 | **`estop` 중에는 `drainOnce`가 돌지 않는다.** `tasks/cancel`은 폴 루프가 아니라 estop 전이 처리기가 1회 보낸다 | `run-driver.ts:557`이 estop이면 즉시 반환한다. 폴 루프에 취소를 넣으면 영영 안 나간다 |
| L6 | **Subscription 통합은 수명 통합이다. dedup 키 유도는 1바이트도 바꾸지 않는다** | 두 층의 키가 다르다: `trigger-pipeline.ts:540-543`의 `routineId:k:`·`:sig:` 24시간 창, `occurrence-outbox.ts:21-36`의 `computeOccurrenceId`. 바뀌면 업그레이드 뒤 재발화 또는 유실 |
| L7 | **abort 뒤 드롭은 outbox 커밋 전까지만이다.** 커밋된 occurrence는 지우지 않고, 디스패치 시점에 루틴 상태를 다시 본다 | "abort 후 이벤트 드롭"과 `M-09`(큐 적재 실패 시 이벤트 영구 유실 금지)가 충돌한다 |
| L8 | **렌더러 타이머 0과 경과 시간 표시가 충돌한다.** 상대 시각은 서버가 푸시한 스냅숏의 `asOf`로 렌더 시점에 계산하고, 갱신은 서버 푸시로만 일어난다 | `lint-renderer-memory.mjs:494-499`가 `setInterval`을 잡는다 |
| L9 | **무비밀 로깅의 위협은 로그 호출이 아니라 에러 객체다.** files 경로의 오류는 코드로만 만들고 upstream `Error.message`를 싣지 않는다 | `endpoint.ts:96`과 `proxy.ts:75`가 `error.message`를 그대로 내보낸다. fetch 오류 메시지에는 URL이 들어간다 |
| L10 | **100% parity는 정의역을 못 박아야 참이 된다.** 정의역 밖 비대칭은 fixture로 고정한다 | 실제 비대칭 2건을 확인했다(§2.2) |
| L11 | **자동화는 코딩을 시작시키지 못한다.** schedule/event 출처는 제안과 `Needs you`까지만 | `CONTRACTS.md` §18.4: `schedule`·`external`은 `start_session` 불가. `I5`: taint면 `af_delegate` 강제 `ask` |
| L12 | **Stage 3 마이그레이션은 한 워커가 한 번에 낸다** | `app/AGENTS.md`: 스냅숏은 한 사슬이어야 하고 `migration-chain.test.ts`가 검사한다 |
| L13 | **`app/**`와 `extensions/**`에는 외부 제품명을 쓰지 않는다.** 출처 표기는 `design/SPEC`·`docs/adr`에만 | `app/AGENTS.md`: "Never mention other harnesses or products as inspiration anywhere" |
| L14 | **Capability Gate는 프로바이더 id로 분기하지 않는다.** 선언된 capability만 읽는다. tier는 af 범위 전용 | `app/AGENTS.md`: "Honest capabilities … never branch on a provider id" |

## Part 2 — 근거 지도

### 2.1 착륙 상태

| 항목 | 상태 | 근거 |
|---|---|---|
| 3-tier 스코프 | 착륙 | `crates/af-provider-exec/src/scope.rs:23-30`, `app/packages/providers/src/util/execution-envelope.ts:27-36` |
| 이중 집행(네이티브 선행 + TS) | 착륙 | `execution-envelope.ts:189-216`. `VITEST === "true"`면 네이티브 생략(`:105`) |
| 하네스 해석, env 정화, lock 검증, 프레이밍 | 착륙 | `harness.rs:22-93`, `env.rs`, `lock.rs`, `rpc.rs` |
| 차등 fixture | 착륙, `version: 1` | `app/packages/providers/test/parity/provider-exec-parity.json`. Rust는 `cli_integration.rs:22-23`, TS는 `provider-exec-parity.test.ts:66-68` |
| Codex `#659` | 착륙 | `app/packages/providers/test/codex-steer-recovery.test.ts:104` |
| OpenCode `#660` | **확인 안 됨** | 저장소에 `#660` 문자열이 없다 |
| `supportsHostRoleAfScope` | 착륙 | `app/apps/server/src/af/pm-af.ts:117-134`, 호출 `:164-166`, 시험 `test/pm/pm-role-scope-recovery.test.ts:103-123` |
| `allowFakeAfScope` | 착륙 | `services/sessions/launcher.ts:698-706`, `server.ts:254` |
| 홈 `~/.agentflow-desk`, `AFDESK_HOME` > `CODEDEN_HOME` | 착륙 | `paths.ts:9-14`, `apps/desktop/src/main/args.ts:47-49` |
| `agentflow.db` + 같은 홈의 `codeden.db` 읽기 폴백 | 착륙 | `paths.ts:16-21`, `test/paths.test.ts:42-57` |
| `~/.codeden` 홈에서 새 홈으로의 이전 | **미착륙으로 보임, 확인 안 함** | 폴백은 같은 홈 안의 파일명뿐이다 |
| Keychain 억제 | 착륙. 적용 조건은 확인 안 함 | `apps/desktop/src/main/main.ts:29`, `e2e/c24-quit-workers.spec.ts:104` |
| 코딩 `provider_backoff` 재개 가드 | 착륙 | `app/apps/server/src/af/progress-loop.ts:294-389` |
| `bot_mcp_tasks`, `shim_firings`, `ShimRegistry`, `extensions/` | 없음 | grep 결과 기존 P5 문서에만 등장 |
| MCP 서버 capability | `tools`만 | `app/apps/server/src/mcp/endpoint.ts:58-65`. SDK `1.32.2` |
| 역할 팩 | `coding_coordinator`만 존재 | `bots/scenarios/builtin-packs.ts:11-20, 289-327` |

### 2.2 확인한 parity 비대칭

| ID | 사실 | 조치 |
|---|---|---|
| P-GAP-1 | 미등록 프로바이더: Rust는 `unknown_provider`(`scope.rs:33-40`), TS는 `"unscoped"`로 기본 처리(`execution-envelope.ts:173-176`). TS 네이티브 검사는 `unsupported`만 반영한다(`:141-147`). `fake`는 TS에만 있다 | 정의역을 "등록 8개 id × `scoped`"로 선언한다. `scopeUnknownCases`로 양쪽 결과를 고정한다. `fake` 때문에 TS를 단순히 닫지 않는다 |
| P-GAP-2 | TS는 `VITEST`에서 `FAKE_*` 키를 허용한다(`agent-env.ts:87, 115`). Rust에는 없다 | `envCases`에 `FAKE_*` 금지 규칙을 fixture 자체 검사로 넣는다 |
| P-GAP-3 | `frame-rpc`는 fixture에 케이스가 없다. Rust 단독 시험뿐이다 | `rpcFrameCases` 추가. TS 대응 구현이 어디인지는 확인 안 함 |

### 2.3 본 세션에서 검증하지 못한 것

- MCP `2026-07-28`의 `tasks`·`skills`·`files` 와이어 필드. 기존 P5 §2.3 기재값이고 원문을 열지 못했다. SDK `1.32.2`의 지원 여부도 모른다.
- `getpaseo/paseo`의 계약 심볼. 기존 P5 §1.1 기재값이다.
- Orca UI. 저장소 노트에 없다(`grok-bot-oss-landscape.md`의 일치는 `egoist/lorca`뿐). 요구 원문만 근거다.
- 릴리스 바이너리 `420,912` B. 기존 P5 기재값이고 재측정하지 않았다.
- `CredentialBroker`·`SafeEgressGuard`·`skill-tree-verify`의 구현, `ScenarioPackV1Schema`의 열거형 닫힘 여부, `desk.server.lock` flock의 존재.
- pnpm이 워크스페이스 루트 밖 글롭 `../extensions/*`를 받는지, tsdown·electron-builder가 동적 로드 파일을 싣는 방법.
- 승인된 27개 항목의 원문 목록. 받지 못해 요청 본문의 범위 1–5 글머리표로 추적했다.
- `grok-bot-oss-landscape.md`는 105/297행까지 읽었다. 나머지는 순위표와 검색 결과 목록이다.

## Part 3 — 아키텍처

### 3.1 Rust 코어 추가분 (`crates/af-provider-exec`)

불변: `#![forbid(unsafe_code)]`, 외부 크레이트 0, 릴리스 `< 1,048,576` B, 기존 `[profile.release]` 유지.

| 서브커맨드 | 입력 | 출력 | 거부 코드(종료 2) | 재사용 |
|---|---|---|---|---|
| `verify-skill-manifest --root <abs> --stdin` | 매니페스트 JSON: 자원별 `uri`, `digest: "sha256:<hex>"`, `size` | `{ok, verified:[{uri,sha256,size}]}` | `sha256_mismatch`(기존), `forbidden_path`(기존), `file_changed`(기존), `invalid_manifest`, `size_mismatch`, `path_escape` | `lock::open_verified_regular_file`(`lock.rs:279`), `sha256::digest_file`(`sha256.rs:182`) |
| `redact-mcp-target --stdin` | 로그 레코드 JSON 1개 | 허용 목록으로 투영한 객체 | `invalid_utf8`, `input_too_large`(기존) | `env::read_bounded_utf8`(`env.rs:281`)을 일반화 |
| `shim-report --zero-days <N> --stdin` | `{today, registry[], rows[]}` | `{ok, window_days, candidates[], insufficient_exposure[], unknown_shims[]}` | `invalid_args`, `invalid_report_input` | `json.rs` |
| `validate-envelope --kind extension\|subscription --stdin` | 봉투 JSON | 정규화 봉투 | `invalid_envelope`, `unsupported` | `json.rs` |

- `verify-skill-manifest`: 자원 경로는 canonical 기준으로 `--root` 아래여야 한다. 심볼릭 링크 탈출은 `path_escape`. 상한(매니페스트 1 MiB, 자원 수, 파일 크기)은 상수로 두고 초과를 거부한다.
- `redact-mcp-target`: 기본 거부다. 모르는 키는 버린다. 통과 키는 `capability`, `event`, `bytes`, `status_class`, `code`, `target_ref`뿐. `target_ref`는 URL의 SHA-256 앞 16 hex. `url`·`headers`·`form`·`requestState`·인라인 바이트는 어떤 깊이에서도 출력에 없다.
- `shim-report`: 후보 = 창 안 `firings` 합 0 AND `evaluations` 합이 임계 이상. 미달은 `insufficient_exposure`. 레지스트리에 없는 `shim_id` 행은 `unknown_shims`. 자동 병합은 금지하고 사람 승인 뒤 삭제한다.
- `validate-envelope --kind subscription`의 정규화 규칙은 기존 TS 두 곳과 같다: `trust == untrusted` 또는 `source == watch`면 `taint = 1`, `taint = 1`이면 `authority_ceiling = min(값, 1)`(`trigger-pipeline.ts:405-407`, `occurrence-outbox.ts:396-398`). `source`는 7종.
- `main.rs:58-60`의 `usage_summary`와 `cli_integration.rs`를 같이 갱신한다.
- TS 쌍둥이는 각 프리미티브마다 하나씩 둔다. 집행은 `assertScopeSupported`와 같은 이중 구조다.

### 3.2 신설 영속 테이블

기존 P5 §2.2의 DDL을 유지하고 아래만 고친다. 위치는 신설 `app/apps/server/src/db/schema-p5.ts` + `schema.ts` 배럴(`app/AGENTS.md`의 `schema-*.ts` 규칙).

- `bot_mcp_tasks`에 `stop_requested_at INTEGER` 추가. `CONTRACTS.md` §9가 열 이름에 `cancel`·`abort`·`pause`·`hold`를 금지하므로 `cancel_requested`는 쓰지 못한다.
- `shim_firings`에 `evaluations`, `bypassed` 추가(둘 다 `INTEGER NOT NULL DEFAULT 0 CHECK (>= 0)`).
- files 승인 호스트 테이블 1개 신설. 봇당 50개 상한은 한 트랜잭션 안의 계수 후 삽입으로 집행한다.
- 운영에서 Drizzle 밖 `CREATE TABLE`은 금지다. 시험용 부트스트랩은 `bootstrapBotSchemaIfMissing`(`bots/core/ddl-bootstrap.ts:34-53`) 관례를 따른다.

### 3.3 `tasks` 런타임 (코어)

| 사건 | 동작 |
|---|---|
| 도구 응답이 task | 응답을 받은 같은 SQLite 트랜잭션에서 `status='working'`, `next_poll_at`, `expires_at`을 먼저 커밋 |
| 폴링 | `P45RunDriver.drainOnce`의 한 단계로 추가한다. 새 타이머는 만들지 않는다(`run-driver.ts:316-319`의 단일 타이머). 틱당 상한 25건. 실효 주기는 `max(poll_interval_ms, pollIntervalMs)` |
| `input_required` | `bot_runs.state → NEEDS_YOU`, 카드 1장. 원격 서버가 준 문구는 외부 데이터다(`taint = 1`) |
| 소유자 응답 | `bot_approvals` CAS 소비가 성공한 트랜잭션에서만 `tasks/update` 전송 후 `working` 복귀. 해시는 원문 무손실(`I6`). 승인의 `actionClass`는 원 도구 호출의 것 |
| 종결 | `terminal_at`과 `result_sha256` 또는 `error_json` 고정. 재전이 없음. `completed`는 `bot_run_steps`의 입력 증거일 뿐이고 `deliverable.sealed`도 `run.done`도 아니다 |
| E-Stop | estop 전이 처리기가 활성 행마다 `tasks/cancel` 1회(상한 시간 있음) + `stop_requested_at` 기록. 봇 run은 `ESTOPPED`. `af abort`는 호출하지 않는다(`M-07`) |
| E-Stop 해제 | `stop_requested_at`이 있는 행은 취소를 다시 보내고 `tasks/get`으로 확인한다. 재개하지 않는다 |
| 재기동 | `taskId`가 영속된 비종결 행은 `tasks/get`으로 이어받는다(읽기라서 재실행이 아니다). `expires_at` 경과 행은 `failed`. 호출은 나갔는데 `taskId`가 영속되지 않은 스텝은 기존 규칙대로 `uncertain` + `NEEDS_YOU` |

### 3.4 `skills` (코어)

- 원격 `skills/list`·`resources/read`의 바이트는 스크래치에 스테이징한 뒤 `verify-skill-manifest`를 통과해야 한다.
- `resources/read`는 `bot_run_skill_ref_reads`에만 남는다. 활성화는 `bot_run_skill_activations` 기록으로만 일어난다(`schema-p45.ts:137-160`).
- 스크립트는 `bot_skill_script_approvals`가 있을 때까지 inert다.
- **열린 결정**: `P4-BOT-PLATFORM.md` §1.3은 스킬을 40-hex `git_commit` + `tree_sha256`으로 고정한다. MCP 출처 스킬에는 커밋이 없다. 권고는 "원격 스킬은 설치 제안일 뿐이고, 기존 pin 경로를 거쳐야 카탈로그에 들어간다". CHECK 완화는 하지 않는다.

### 3.5 `files` (코어)

- `https:`만, 포트 443만, 승인 호스트 완전 일치만(와일드카드·IP 리터럴 거부). `redirect: "manual"`이고 3xx는 `redirect_blocked`.
- 금지 헤더: `Authorization`, `Cookie`, `Host`, `Content-Length`, `Date`, `User-Agent`.
- 판정은 P4 §3.4의 `CredentialBroker`·`SafeEgressGuard` 단일 코어를 재사용한다. 두 번째 판정기를 만들지 않는다.
- 로그·트레이스·오류·IPC에는 `redact-mcp-target`을 통과한 레코드만 나간다.

### 3.6 통합 `Subscription + AbortSignal`

- 신설 `app/apps/server/src/bots/subscriptions/`가 루틴 등록·abort 배선·wake를 하나로 가진다. `TriggerPipeline`과 `OccurrenceOutbox` 파일은 남고 조합된다. 연결점은 이미 있다: `TriggerOutboxBridgePort`(`trigger-pipeline.ts:337-354`).
- abort 출처는 셋: 루틴 `paused`/삭제, 봇 `estop`, 서버 종료.
- abort 뒤의 `ingest`는 기존 거절 경로(`routine_not_enabled`, `trigger-pipeline.ts:518-525`)로 떨어진다. 새 드롭 코드는 만들지 않는다.
- `PrecheckExecutor`(`trigger-pipeline.ts:86-89`)에 `signal` 인자를 더해 진행 중 precheck를 끊는다. precheck 뒤 상태 재확인은 이미 있다(`:601-609`).
- 디스패치 시점에 루틴 상태가 `enabled`가 아니면 재시도 없는 실패로 닫는다. `dispatchClaimedOccurrenceDefault`의 봇 상태 검사(`run-driver.ts:343-348`)와 같은 모양이다.
- 거부(기존 P5 §1.1 유지): 워크트리 관리자 등록, 중복 TS 데몬, UI DSL. 구독 목록·필터·라우팅 같은 일반 기계도 만들지 않는다(`CONTRACTS.md` §18.4).
- 확장 메타데이터는 불투명하다. 코어는 `metadata` 키를 읽지 않는다.

### 3.7 AgentFlow Native Extension Host

```
[provider CLI] ──MCP──▶ [Desk /mcp endpoint]
                              │
                       [Capability Gate]   순수 함수, evaluations++
                 ┌────────────┼──────────────────────┐
    클라이언트가 선언함   확장 폴더 있음            둘 다 없음
        native            extension               unavailable
      bypassed++          firings++          capability_unavailable
                              │
               extensions/ext-mcp-{tasks,skills,files}/
               (extension.json + 진입 모듈, 동적 로드)
```

- **외부 프로세스 0.** 확장은 서버 프로세스 안에서 도는 모듈이다. 어떤 CLI도 spawn하지 않는다.
- **발견**: 호스트가 `extension.json`을 `fs`로 읽고, zod와 `validate-envelope`로 이중 검증한 뒤 계산된 경로를 `import()`한다. 코어에는 `extensions/ext-mcp-*`를 가리키는 정적 `import`·`require`·`mod`가 없다.
- **봉투**: `schema`, `id`, `capability`, `entry`, `shims[]`, `metadata`. 코어가 읽는 것은 앞의 다섯뿐이다.
- **확장이 받는 것**: task 원장 포트, skill 게이트 포트, file 브리지 포트, `shim(shim_id)`, 정화된 로거.
- **확장이 받지 못하는 것**: DB 핸들, `af` 호출기, `child_process`, 프로바이더 세션, 워크트리, UI. `lint-single-core.mjs`의 스캔 범위에 `extensions/`를 넣어 강제한다.
- **Class B**: `AFDESK_B_OFF=1`(`run-driver.ts:309-311`)이면 호스트는 확장을 하나도 싣지 않는다. B-off 행렬이 곧 런타임 삭제 시뮬레이션이다.
- **`ShimRegistry`**: 코어에 둔다. 등록되지 않은 `shim_id`의 발동은 즉시 실패한다. 카운터는 메모리에 모았다가 `drainOnce` 틱에서 `(shim_id, bucket_day)`로 upsert한다. 새 타이머는 없다.
- **두 단계 Unship**: shim 단위는 `shim-report`. 폴더 단위는 그 확장의 모든 shim이 N일간 `firings == 0 AND bypassed > 0`일 때 `rm -rf` 후보. 둘 다 사람 승인이 필요하다.
- **위치**: 저장소 루트 `extensions/`. `app/pnpm-workspace.yaml`은 지금 `apps/*`, `packages/*`뿐이다. 루트 밖 글롭이 안 되면 `app/extensions/`로 옮기고 문구만 바꾼다(Wave 0에서 확정).

### 3.8 Working Bots UI

**데이터 계약.** 서버가 읽기 모델 스냅숏 하나를 만들어 기존 UI WebSocket으로 푸시한다. 코딩 행의 원본은 `af status --all --board` 투영뿐이고 봇 행의 원본은 Desk DB뿐이다. 합친 결과는 저장하지 않는다(`CONTRACTS.md` §7.5 P2, §9).

행은 판별 합집합이다: `truth: "af"` 또는 `truth: "bot"`. 공용 `done` 불리언은 두지 않는다. 버킷 함수는 §19의 안정 필드만 입력으로 받는 순수 함수다.

| 버킷 | `truth: "af"` (`card_state`) | `truth: "bot"` (`bot_runs.state`) |
|---|---|---|
| `Needs you` | `NEEDS_YOU`, `BLOCKED`, `READY_TO_MERGE`, `PR_OPEN` | `NEEDS_YOU`, `WAITING_APPROVAL`, `WAITING_HUMAN_WALL`, `AWAITING_SIGNOFF` |
| `In progress` | `WORKING`, `ABORTING` | `PRECHECK`, `RUNNING`, `VERIFYING`, `WAITING_DELEGATION` |
| `Planned` | `QUEUED`, `IDLE`, `PAUSED` | `QUEUED` |
| `Closed` | `MERGED`, `CANCELLED` | `DONE`, `QUIET_SKIP`, `FAILED`, `CANCELLED`, `ESTOPPED` |
| `Automations` | 해당 없음 | 루틴 목록. 상태는 `enabled`·`paused`·`needs_you`(`trigger-pipeline.ts:72`) |

`READY_TO_MERGE`·`PR_OPEN`을 `Needs you`에 둔 것은 병합이 사람의 일이기 때문이다. 뒤집을 수 있는 선택이다.

**사이드바 트리**

| 요소 | 원본 |
|---|---|
| 봇 행의 요약 또는 `3 working` / `1 needs you` | 위 버킷 함수의 봇별 계수 |
| 활성 링 배지 | `In progress` 계수 > 0 |
| 상대 시각, 경과 시간, age | 스냅숏의 `asOf`와 행 시각으로 렌더 시 계산. 렌더러 타이머 0 |
| `Home Chat` 아래 sub-worker 행 | 프로바이더 세션. af 워커는 `claude`·`codex`만이다. `gemini`·`cursor`·`grok` 행은 비-af 세션이고 `capacity.counted`에 넣지 않는다 |
| 연결 채널 스레드 | 기존 채널 게이트웨이의 읽기 전용 링크 |

**평문 한국어 UX**

- 1차 화면 금지 토큰: `L0`–`L3`, `Class B`, `Arbiter`, `SOUL SHA-256`, `native_recipe_v2`, `Inert`. 이 토큰들은 `고급·진단` 서랍에만 있다. 지금 `apps/web/src/components/bots`에는 금지 토큰과 타이머 패턴이 합쳐 18건(4개 파일) 있다.
- 권한 4단계 `항상 물어보기`·`초안만 작성`·`허용 범위 자동`·`팀 위임 실행`은 `AutonomyLevel` 0–3에 대응시킨다. 대응은 제안이고 `policy-engine` 레벨 행렬과 대조해 확정한다. `financial`·`destructive`는 단계와 무관하게 항상 묻는다.
- 프로젝트는 `project.path`의 폴더 이름으로 보인다. 이름이 겹치면 상위 폴더를 덧붙인다. 해시는 쓰지 않는다.
- 인스펙터 탭은 `개요·작업` / `루틴` / `설정` 셋이다.

**Bot Builder.** 한 문장에서 나오는 것은 `ScenarioPackV1` 초안이다. `ScenarioPackV1Schema.parse`를 통과해야 하고 기존 설치 승인 경로(`p45_install_intents`, `owner_install_approvals`)를 탄다. 강제값은 내장 팩과 같다: `autonomyLevel: 0`, `providerBinding: null`, `enabledCapabilities: []`, 루틴 `paused: true`. 모델 출력은 정책 입력이 아니다(`I3`). 시험은 `FakeHarness`만 쓴다.

**역할 팩 카드.** 카드 앞면에 허용 도구(`requestedCapabilities`), 실행 위치(`execTier`), 산출물(`deliverables`), 승인 조건(`signoffRequired`)을 먼저 보인다. 아래 값은 `builtin-packs.ts`에서 관측한 값만 썼다.

| `packId` | 허용 도구 | 산출물 | 트리거(전부 paused) | 비고 |
|---|---|---|---|---|
| `coding_coordinator` | `af.delegate`, `fs.read.inspect` | `af_run` | 없음 | 기존. `execTier: 2`, `af_delegate_only` |
| `qa_engineer` | `fs.read.inspect`, `fs.write.scratch` | `research_report`, signoff 필요 | `webhook` | QA 보고는 증거다. 완료 판정은 `af`다 |
| `ci_watch` | `connector.ops.read` | `research_report` | `watch`, ceiling 1 | 읽기 전용 |
| `review_buddy` | `fs.read.inspect` | `research_report` | `webhook` | 코드를 고치지 않는다 |
| `release_notes` | `fs.read.inspect`, `fs.write.scratch` | `research_report`, signoff 필요 | `cron` | |
| `standup` | `telemetry.read.usage` | `research_report` | `cron` `0 9 * * 1-5` | |
| `docs_helper` | `fs.read.inspect`, `fs.write.scratch`, `af.delegate` | `research_report` | 없음 | 저장소 문서 변경은 `af_delegate`로만 |

**멈춤 사유 4분리.** 한 "일시정지"로 합치지 않는다.

| 표시 | 판정 | 자동 재개 |
|---|---|---|
| 구독 한도 대기 | `waiting.kind == "provider_backoff"`이고 `retry_at`이 유효 | 서버가 `retry_at` 도달, `retries` 상한, `desired == live`, 호스트 일치를 다시 확인한 뒤(`progress-loop.ts:294-389`) |
| 한도 리셋 불명 | 같은 kind인데 `retry_at`이 null | 안 한다. 사람 필요 |
| 예산 정지 | Desk 거버넌스(`P4` §4.2) | 안 한다 |
| 사람의 보류 | `desired`가 `held` 또는 `paused` | 안 한다 |
| 중단 | `desired == aborted` | 안 한다 |

**PR과 QA 증거의 분리.** PR 상태는 af의 `prs[]`·`card_state`에서만 온다. QA 증거는 봇 산출물이고 검증한 SHA·기기·미검사 범위를 필드로 가진다. 증거는 카드 상태를 바꾸지 않는다.

**Hyrum's Law 계약.** 1차 화면에는 결과, 평문 권한 요청, `Needs you` 카드만 둔다. 확장·shim·task 내부값과 §19의 진단 필드는 접힌 서랍에만 둔다. 자동화 선택자는 결과 요소에만 붙인다.

**UI 컴포넌트와 상태 (OpenDesign HTML 대상)**

| 컴포넌트 | 상태 |
|---|---|
| `BotsSidebarHeader` | 기본, 검색 중, 필터 적용 |
| `BotRow` | idle, working(링), needs-you(계수), 선택됨, estopped |
| `HomeChatNode`, `SubWorkerRow`, `ChannelThreadRow` | 접힘, 펼침, 실행 중, 마지막 관측, 미지원 |
| `WorkBoardHeader`, `BucketSection` | 계수 배지, 접힘, 펼침, 빈 버킷, `Show N more` |
| `WorkRow` | needs-you(주황 원 + 미읽음 점), in-progress(링), planned(점선 링), closed(af 배지와 bot 배지는 별개) |
| `AutomationRow` | 이벤트형, 일정형, paused, needs-you |
| `StopReasonBanner` | 위 5종 |
| `NeedsYouCard`, `PermissionPrompt` | 승인 대기, 입력 요청, 만료, 소비됨 |
| `QuickActivationBar`, `UnifiedFeed`, `Composer` | 빈 상태, 전송 중, 프로바이더 미결속 |
| `InspectorTabs`, `DiagnosticsDrawer` | 3탭, 서랍 접힘(기본), 펼침 |
| `BotBuilder`, `RolePackCard` | 입력, 초안 검토, 검증 실패, 설치 승인 대기 |

## Part 4 — `CONTRACTS.md` 충돌과 사람 승인 항목

**`CONTRACTS.md` 변경 제안은 0건이다.**

| ID | 내용 | 권고 |
|---|---|---|
| C-1 | 계약(§9, §20.2, §26.4)과 P4는 서버 DB를 `<home>/desk.db`, 잠금을 `<home>/desk.server.lock`이라 쓴다. 코드는 `agentflow.db`(`paths.ts:17`)와 `server.json`(`:35`)이다 | `desk.db`를 논리 이름으로 두고 P5에만 대응 한 줄. 이름을 맞추려면 `IMPLEMENTER-GUIDE.md` §8 절차. 복원 안전(§26.4)이 기대는 커널 잠금의 실재는 별도 확인 |
| C-2 | `af start --provider`는 `claude\|codex`뿐이고(§3.4) `tools.lock.json`의 providers도 둘이다(§14). unscoped 5종은 af 워커가 될 수 없다 | Stage 3은 그대로 둔다. 이들을 af 코딩 워커로 올리는 것은 계약 변경이고 이번 범위 밖 |
| C-3 | §21 표에 등급 C·D의 역할 범위 행이 없다. 코드는 우회한다(`pm-af.ts:117-134`). macOS의 역할 세션에는 §18.1의 동사 제한이 af 쪽에서 걸리지 않는다 | `design-change` 이슈로 올릴지 결정 필요. 그 전까지 호스트 쪽 §18.4 출처 검사가 유일한 겹이다 |
| C-4 | 추정: `provider_backoff` 재개가 `waiting.argv`가 없을 때 `["continue","--run",run]`을 조립한다(`progress-loop.ts:371-375`). §7.5 P6과 §19는 `argv`를 `controller`용으로 적는다 | 기존 코드다. 일부만 읽었으므로 Stage 3 전에 확인 |

## Part 5 — 검증과 외부 오라클

### 5.1 명령

| 축 | 명령 | 통과 |
|---|---|---|
| Rust | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --release` | 경고 0, 전부 통과 |
| 크기 | `stat -f%z target/release/af-provider-exec` | `< 1048576`. `786432` 초과 시 경고 |
| 의존성 | `cargo tree -p af-provider-exec` | 자기 자신만 |
| Desk | `pnpm --dir app build && pnpm --dir app typecheck && pnpm --dir app test` | 오류 0 |
| 스키마 | `pnpm --filter @codeden/server exec drizzle-kit check`, `migration-chain.test.ts` | 한 사슬 |
| 린트 | `pnpm --dir app run lint` + `app/scripts/lint-{single-core,af-boundaries,renderer-memory,electron-boundaries,bot-walls}.mjs` | 위반 0 |
| 메모리 | `node --expose-gc app/scripts/bench-desk-memory.mjs --ci-smoke --json` | `bots-10-idle`, `bots-3-active-fake`, `tray-only` |
| 모델 | `python3 -I design/model/abort_model.py && python3 -I design/model/gates_model.py` | 반례 0, 모델 diff 0 |
| 커밋 전 | `sh tools/lint-diff.sh --staged` | 통과 |
| PR 전 | `gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[].state'` | 전부 `disabled_manually`. 아니면 PR을 열지 않고 묻는다 |

### 5.2 차등 fixture

`provider-exec-parity.json`을 `version: 2`로 올리고 섹션을 더한다: `skillManifestCases`, `redactCases`, `shimReportCases`, `extensionEnvelopeCases`, `subscriptionEnvelopeCases`, `scopeUnknownCases`, `rpcFrameCases`. TS의 `toBe(1)`(`provider-exec-parity.test.ts:105`)과 Rust 쪽을 같은 커밋에서 올린다.

### 5.3 Unship 적합성

1. 깨끗한 사본에서 세 폴더를 하나씩, 그리고 한꺼번에 지운다(4회).
2. 매번 `cargo test --workspace && pnpm --dir app build && pnpm --dir app typecheck && pnpm --dir app test`.
3. 네이티브 미선언 클라이언트의 해당 capability 호출이 `capability_unavailable`을 받는지 본다.
4. 비종결 `bot_mcp_tasks` 행을 둔 채 지우고 재기동해 해당 run이 `NEEDS_YOU`가 되는지 본다.
5. `git grep -n "ext-mcp-" -- app crates`의 정적 참조가 0인지 본다.

### 5.4 장치를 끄면 실패해야 하는 시험

- sha256 검증을 끄면 변조 스킬이 활성화되어 실패.
- redaction을 끄면 canary가 로그에 나와 실패.
- Capability Gate를 끄면 확장이 없는데 호출이 통과해 실패.
- estop 처리기의 취소를 끄면 `tasks/cancel` 0건으로 실패.
- 승인 CAS를 끄면 `tasks/update`가 승인 없이 나가 실패.
- 버킷 함수의 `truth` 판별을 지우면 봇 `DONE`이 af 배지로 그려져 실패.

### 5.5 외부 오라클

| ID | 오라클 | 우리 코드와 독립인 이유 |
|---|---|---|
| O1 | FIPS 180-4 벡터(`sha256.rs:195-211`) + 같은 파일에 대한 `shasum -a 256`·`node:crypto` 3자 일치 | 표준 벡터와 OS 도구 |
| O2 | 릴리스 바이너리 바이트 수와 `cargo tree` | 파일시스템과 Cargo가 낸다 |
| O3 | 5.3의 삭제 시험 | 컴파일러와 시험 러너가 판정 |
| O4 | canary: URL 토큰, 헤더 값, `requestState`, 파일 바이트에 고유 문자열을 심고 로그·DB·IPC 캡처 전체를 grep해 0건 | 문자열 검색 |
| O5 | MCP 와이어 fixture를 공식 사양·SDK에서 캡처해 고정. 캡처 전에는 확장의 와이어 작업을 시작하지 않는다 | 사양이 원본 |
| O6 | 재기동 시험: DB 핸들을 닫고 새 드라이버로 열어 `tools/call` 재전송 0건, `tasks/get` 재개 1건 이상을 fake 서버의 수신 기록으로 확인 | 상대편 기록 |
| O7 | `.agent-flow/` 트리 해시가 Stage 3 시험 전후로 같다. `af-calls.jsonl`에 봇 estop 구간의 `abort` 호출 0건 | 파일 해시와 호출 로그 |
| O8 | 1차 화면 렌더 결과에 금지 토큰 0건, `apps/web`·데스크톱 렌더러에 폴링 타이머 0건 | 린트와 문자열 검색 |
| O9 | `shimReportCases`에 "트래픽 0인 0회 발동"을 넣어 후보가 아닌 `insufficient_exposure`로 나오는지 확인 | 발표 정리 §8의 경고를 반례로 고정 |
| O10 | `app/**`·`extensions/**`에서 외부 제품명 0건 | 문자열 검색 |

## Part 6 — 병렬 구현 계획

**Wave 0 (직렬, 1명).** 공유 파일을 먼저 닫는다.
- `packages/contracts`의 새 타입(확장 봉투, board 스냅숏, mcp task)과 배럴.
- Stage 3 마이그레이션 1건(`schema-p5.ts`, 배럴, `app/apps/server/drizzle/`).
- fixture `version: 2` 골격과 양쪽 버전 단언.
- `extensions/` 위치 확정(pnpm 글롭 확인).
- MCP 와이어 fixture 캡처(O5).

**Wave 1 (병렬 4).**

| 워커 | 소유 파일 | 수락 명령 |
|---|---|---|
| `rust-harness-core` | `crates/af-provider-exec/**`, `Cargo.toml`, `Cargo.lock`, `app/packages/providers/test/parity/**`, `app/packages/providers/test/provider-exec-parity.test.ts`, `app/packages/providers/src/util/`의 신설 TS 쌍둥이 | 5.1의 Rust·크기·의존성 행, 5.2 |
| `mcp-tasks-runtime` | `app/apps/server/src/bots/mcp-tasks/**`(신설), `bots/subscriptions/**`(신설), `bots/p45-wiring/run-driver.ts`, `bots/routines/trigger-pipeline.ts`, `bots/watches/occurrence-outbox.ts` | 3.3 표의 행마다 시험, O6, O7 |
| `deletable-ext-host` | `extensions/**`, `app/apps/server/src/extensions/**`(신설), `app/apps/server/src/mcp/endpoint.ts`, `app/apps/runner/src/mcp/proxy.ts`, `app/pnpm-workspace.yaml`, `app/scripts/lint-single-core.mjs`, 신설 unship 스크립트 | 5.3, O4 |
| `orca-bots-ui-builder` | `app/apps/web/src/components/bots/**`, `app/apps/server/src/bots/board/**`(신설), `bots/scenarios/builtin-packs.ts` | O8, 버킷 함수 전수 시험, `bench-desk-memory` |

**Wave 2 (직렬, 1명).** `services/container.ts`·`server.ts` 배선, B-off 행렬, 5.1 전체, 5.3 전체.

**규칙**
- 다른 워커의 파일을 고쳐야 하면 멈추고 묻는다. 하려던 것, 막는 것(명령과 출력), 고를 수 있는 길을 적는다.
- 하위 이슈 하나 = 브랜치 하나 = PR 하나. 수락 명령의 출력을 PR에 붙인다.
- 유료 모델 호출 시험 0. 비밀 파일 접근 0. 시험 약화·skip 0.

**실패와 되돌리기**

| 조건 | 조치 |
|---|---|
| 바이너리 `>= 1,048,576` B | 병합 금지. 마지막으로 더한 서브커맨드부터 되돌린다 |
| parity 불일치 1건 | 병합 금지. fixture를 고쳐서 맞추지 않는다 |
| 삭제 시험 4회 중 1회 실패 | 확장 호스트 PR 되돌림. 코어는 유지 |
| canary 1건 검출 | files 경로 전체를 Class B 스위치 뒤로 내리고 출시 보류 |
| 모델 diff 발생 또는 `CONTRACTS.md`와 다르게 구현해야 할 때 | 멈추고 `design-change` 절차 |
| 메모리 게이트 초과 | UI PR 병합 금지(`I8`) |
| 검증 루프 3회 초과 | 사람에게 넘긴다 |

## 범위 추적표

| 요청 범위 | 절 |
|---|---|
| 1. 3-tier, Rust 확장, parity, upstream, role afScope, 홈, Keychain | §2.1, §2.2, §3.1, Part 4 C-3 |
| 2. 사이드바, Work Board, 평문 UX, Builder, 역할 팩, backoff, PR/QA 분리 | §3.8 |
| 3. `tasks`·`skills`·`files` | §3.2–§3.5 |
| 4. Subscription, Extension Host, `ShimRegistry`, 삭제 시험, Hyrum | §3.6, §3.7, §5.3, §3.8 |
| 5. 병렬 계획, UI 상태, 검증, 되돌리기 | Part 5, Part 6 |

---

# Part B — `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`

```markdown
---
status: proposed
date: 2026-11-25
scope: agentflow-desk
---

# ADR-0002: 삭제 가능한 하네스, 동작하는 봇, 순수 Rust 코어

## 맥락

모델이 흡수한 보조 장치는 지워야 하고, 런타임·보안 경계·비용은 하네스에 남는다.
지금 저장소에는 3-tier 스코프와 Rust↔TS 차등 fixture가 착륙해 있고,
MCP 확장 3종, 확장 호스트, shim 계수, 봇 작업 보드는 없다.
규범 명세는 design/SPEC/P5-DELETABLE-HARNESS-RUST.md다.

## 결정

1. 외부 에이전트 CLI를 확장 런타임으로 spawn하지 않는다. 확장은 서버 프로세스 안의 모듈이다.
2. 영구 코어(Class A)와 삭제 가능 계층(Class B)을 방향으로 가른다.
   내구 task 원장, 폴링, 승인 CAS, 해시 검증, egress 판정은 코어다.
   확장은 네이티브 지원이 없는 클라이언트를 위한 폴리필 표면뿐이다.
3. Capability Gate는 순수 함수이고 프로바이더 id로 분기하지 않는다.
   native / extension / unavailable 셋 중 하나를 내고 매번 계수한다.
4. Rust 크레이트는 crates/af-provider-exec 하나로 유지한다.
   forbid(unsafe_code), 외부 크레이트 0, 릴리스 1 MiB 미만.
   상태와 시계를 갖지 않는 결정적 프리미티브만 더한다.
5. 0회 발동은 노출(evaluations)이 충분할 때만 삭제 후보다. 삭제는 사람이 승인한다.
6. 완료의 진실은 둘이고 섞지 않는다. 코딩은 af 원장의 run.done, 비코딩은 deliverable.sealed.
   MCP task의 completed는 어느 쪽도 아니다.
7. Subscription 통합은 수명만 합친다. dedup 키 유도와 트랜잭션 outbox 순서는 바꾸지 않는다.
8. 봇 estop은 MCP task에 협력적 취소를 보내고 코딩 af run에는 손대지 않는다.
9. 렌더러에는 폴링 타이머를 두지 않는다. 화면은 서버가 푸시한 스냅숏으로만 갱신된다.
10. 1차 화면은 결과, 평문 권한 요청, Needs you 카드만 보인다. 내부값은 접힌 진단에만 둔다.
11. CONTRACTS.md는 고치지 않는다. 어긋난 곳은 P5의 Part 4에 적고 사람이 결정한다.

## 버린 대안

- 외부 CLI를 RPC 워커로 붙이는 안: 설치 의존과 두 번째 실행 경로가 생긴다.
- 두 번째 Rust 크레이트: 크기 예산과 의존성 0 규칙을 지킬 이유가 하나 더 늘 뿐이다.
- Rust에 SQLite 상태 기계를 두는 안: 외부 크레이트가 필요하고 두 번째 코어가 된다.
- 확장이 자기 테이블을 갖는 안: 폴더를 지우면 진행 중 상태가 고아가 된다.
- 발동 0만으로 자동 삭제 PR을 병합하는 안: 트래픽 0과 역량 내재화를 구분하지 못한다.
- unscoped 프로바이더를 af 코딩 워커로 올리는 안: af start와 tools.lock.json의 계약 변경이다.

## 결과

- extensions/ext-mcp-* 중 어느 폴더를 지워도 빌드와 시험이 통과하고,
  해당 능력은 capability_unavailable로 닫힌다.
- 확장이 없는 채 남은 비종결 task는 사람에게 보인다.
- Rust와 TS의 동치는 정의역을 선언한 fixture로 증명하고, 정의역 밖 비대칭도 fixture로 고정한다.
- 사용자에게 보이는 내부값이 줄어 디버깅 가시성이 낮아진다. 접힌 진단이 그 비용을 받는다.
- 검증 명령과 외부 오라클은 P5의 Part 5를 따른다.
```

---

**결정이 필요한 것 세 가지예요.**

1. **C-1**: `desk.db` 대 `agentflow.db` 이름 차이를 P5의 대응 한 줄로 둘지, 설계 변경 절차로 계약을 맞출지 정해 주세요. 저는 전자를 권해요.
2. **C-3**: macOS에서 역할 범위 우회가 계약에 없는 상태를 `design-change` 이슈로 올릴지 정해 주세요.
3. **파일 반영**: 쓰기 도구가 있는 세션에서 이 내용을 두 파일에 넣을지, 직접 붙여 넣으실지 알려 주세요.

---

# Part C — 부록: `Bot templates` 갤러리와 `New bot` 모달

Part A §3.8의 확장이다. Part 1의 L1–L14, Part 4, `P4-BOT-PLATFORM.md` `I1`–`I10`을 그대로 따른다. **`CONTRACTS.md` 변경 제안은 여전히 0건이다.**

## C.0 먼저 잠그는 것

| ID | 잠금 | 근거 |
|---|---|---|
| T1 | **템플릿 = `ScenarioPackV1` + 표시용 메타.** 팩 스키마는 바꾸지 않는다. 갤러리 분류와 한국어 문구는 별도 listing 타입에 둔다 | `ScenarioPackV1Schema`는 `strictObject`이고 `category`는 닫힌 9종이다(`app/packages/contracts/src/p45-scenarios.ts:60-70, 404-433`) |
| T2 | **템플릿·링크·가져오기로 만든 봇의 시작값은 스키마 리터럴이다.** `autonomyLevel: 0`, `providerBinding: null`, `enabledCapabilities: []`, 루틴 `paused: true`, 스킬 `scriptsInert: true` | `p45-scenarios.ts:322, 337, 429-431`. P4 §4.3 |
| T3 | **`Off`와 `First chat`은 표시 라벨이고 둘 다 설치 직후 발화 0이다.** `Off` = `paused: true`인 `cron` 루틴 행. `First chat` = 루틴 행을 만들지 않고 첫 채팅의 안내 카드로만 제안한다. 수락하면 `paused: true` 루틴이 생기고, 켜는 것은 별도의 소유자 동작이다 | `triggerKind`는 `cron\|watch\|webhook`뿐이고 `paused`는 `z.literal(true)`다(`:318, :322`) |
| T4 | **`From a link`는 기존 설치 경로의 새 입력원일 뿐이다.** preview → install-approvals → approve → commit을 그대로 탄다. 두 번째 설치 경로를 만들지 않는다 | `app/apps/server/src/routes/bots.ts:1862, 1890, 1942, 2000` |
| T5 | **링크 fetch는 서버만 한다.** 렌더러는 URL 문자열만 보낸다. 판정은 `SafeEgressGuard` 단일 코어다 | P4 §3.4, Part A §3.5 |
| T6 | **해시 검증은 무결성이지 작성자 증명이 아니다.** 화면은 검증 통과를 "신뢰할 수 있는 출처"로 표현하지 않는다 | 매니페스트가 자기 다이제스트를 스스로 싣는다 |
| T7 | **`Bring it over` 감지는 `stat`뿐이다.** 내용 읽기는 소유자가 버튼을 누른 뒤, 허용 목록 경로만, 거부 목록 우선이다 | `AGENTS.md` 절대 규칙(비밀 읽기 금지) |
| T8 | **`에이전트` 목록은 선언된 tier에서 파생한다.** id 문자열로 거르지 않는다. `external` tier는 실행 대상이 아니다 | L14, `crates/af-provider-exec/src/scope.rs:25-27` |
| T9 | **`컴퓨터`는 봇의 비코딩 런타임 위치다.** af 원장 위치와 af 동사를 바꾸지 않는다. 연결되지 않은 호스트는 선택할 수 없다 | `AGENTS.md`: 상태를 바꾸는 것은 `af` 동사뿐 |
| T10 | **초안 생성기의 권한 제안은 제안이다.** 모델 출력이 권한 선택값을 올리지 못한다 | `I3`(`P4-BOT-PLATFORM.md:32`) |
| T11 | **1차 화면 금지 토큰은 두 모달에도 적용된다.** `L0`–`L3`, `SHA-256`, `Tier`, `Inert`, slug 원문은 `고급·진단` 서랍에만 둔다 | Part A §3.8 |
| T12 | **연결 상태 갱신에 렌더러 타이머를 쓰지 않는다.** 모달을 열 때 1회 조회 + 서버 푸시 | L8 |
| T13 | **카탈로그 문구와 샘플은 새로 쓴다.** `app/**`에 출처 표기를 넣지 않는다 | L13 |

## C.1 `Bot templates` 갤러리 모달

**상단 바**: 제목 `Bot templates` · `From a link` · `+ Blank bot`(→ `New bot` 모달) · `×`.

**왼쪽 카탈로그**: `Search templates`(제목·요약 부분 일치, 클라이언트 필터) + 필터 필.

| 필 | `galleryCategory` |
|---|---|
| `모두` | 전체 |
| `</> Coding` | `coding` |
| `Releases & CI` | `releases_ci` |
| `지원 및 분류` | `support_triage` |
| `Planning & docs` | `planning_docs` |
| `Ops` | `ops` |
| `개인 비서` | `personal_assistant` |

**항목 17개.** 값은 제안이고 전부 `ScenarioPackV1Schema.parse`를 통과해야 한다. capability 문자열은 `builtin-packs.ts`에서 관측한 것만 쓴다.

| `templateId` | 제목 | 프로필 | 필수 연동 | 기본 트리거 |
|---|---|---|---|---|
| `pr_review` | PR 리뷰 | `standard` | 없음(GitHub 선택) | `First chat` · `PR 리뷰를 요청받을 때` |
| `bug_investigation` | 버그 조사 | `standard` | 없음 | 없음(채팅) |
| `dependency_update` | 의존성 업데이트 | `standard` | 없음 | `Off` · `매주 월요일 오전 9시` |
| `unreviewed_agent_work` | 검토 안 된 에이전트 작업 | `standard` | 없음 | `Off` · `평일 오후 5시` |
| `workspace_cleanup` | 워크스페이스 정리 | `standard` | 없음 | `Off` · 주 1회 |
| `security_check` | 보안 점검 | `standard` | 없음 | `Off` · 주 1회 |
| `release_readiness` | 릴리스 준비 상태 | `standard` | GitHub | `Off` |
| `release_notes` | 릴리스 노트 | `standard` | GitHub | `Off` |
| `ci_failure` | CI 실패 | `standard` | GitHub 또는 CI | `First chat` · `CI가 실패할 때` |
| `spec_draft` | 스펙 초안 작성 | `standard` | 없음(Linear 선택) | 없음(채팅) |
| `backlog_grooming` | 백로그 정리 | `standard` | 없음(Linear 선택) | `Off` · 주 1회 |
| `incident_log` | 장애 기록 | `standard` | Pager/Incident | `First chat` · `장애 알림이 올 때` |
| `oncall_handoff` | 온콜 인수인계 | `standard` | Pager/Linear/GitHub 중 1개 | `Off` · `평일 오전 9시` |
| `reply_queue` | 답장할 항목 | `read_and_draft` | 메일 | `Off` · `평일 오전 9시` |
| `daily_standup_note` | 데일리 스탠드업 노트 | `standard` | 없음 | `Off` · `평일 오전 9시` |
| `email_digest` | 이메일 요약 | `read_and_draft` | 메일 | `Off` |
| `meeting_prep` | 미팅 준비 | `read_and_draft` | 캘린더 | `Off` |

- 모든 템플릿의 산출물은 초안 또는 분석(`research_report`, `email_draft`)이다. 저장소를 고치는 일은 `af.delegate` 제안과 `Needs you`까지다(L11).
- `workspace_cleanup`은 정리 후보 목록만 낸다. 삭제는 `destructive`라 단계와 무관하게 항상 묻는다.
- **`Needs setup` 배지** = `required: true`인 연동 슬롯 중 연결되지 않은 것이 1개 이상. 배지는 표시일 뿐이고 `Use template...`를 막지 않는다. 필수 연동이 없어도 봇은 만들어지고 로컬 초안·채팅은 동작한다. 연동이 필요한 스텝만 `capability_unavailable` + `Needs you`로 닫힌다.

**오른쪽 미리보기**

| 블록 | 내용 | 원본 |
|---|---|---|
| 머리 | 아바타 + 한국어 제목 + `분류 · 출처` + 1줄 요약 + `Use template...` | listing |
| 샘플 카드(`in its chat`) | 봇이 채팅에 내는 결과의 예시. 마크다운 렌더, 읽기 전용 | `sampleChatMd` ≤ 8,192 B |
| `What it does first` | 평문 한국어 2–4줄. 반드시 포함: 무엇을 먼저 묻는지(대상 저장소 등), 초안·분석만 만든다는 것, **승인 없이 외부에 쓰거나 보내지 않는다는 것** | `firstStepsKo` |
| `Comes with` · 스킬 | 예: `상태 브리핑 (status-brief)`, `PR 리뷰 체크리스트 (pr-review-checklist)` | `verify-skill-manifest` 통과 + `bot_run_skill_activations` 기록 전에는 활성화되지 않는다(Part A §3.4) |
| `Comes with` · 루틴 | `평일 오전 9시 · Off` 또는 `PR 리뷰를 요청받을 때 · First chat` | T3 |
| `Comes with` · 연동 | `GitHub · Not connected`, `Linear · Not connected` | 서버 스냅숏의 `integrations[].state` |

`Use template...` → 기존 설치 미리보기 → 소유자 승인 → commit → 새 봇의 채팅이 열리고 첫 안내 카드가 뜬다.

## C.2 `From a link` (fail-closed)

| 순서 | 검사 | 거부 코드 |
|---|---|---|
| 1 | 스킴이 `https:`가 아니다(`file:`, `http:`, `data:`, `javascript:` 등) | `scheme_not_allowed` |
| 2 | `isPublicHttpsUrl` 실패(userinfo, 사설·루프백 주소, `localhost` 등), 포트 443 아님 | `non_public_host` |
| 3 | `redirect: "manual"`에서 3xx | `redirect_blocked` |
| 4 | 본문 > `524,288` B(`P45_SCENARIO_LIMITS.maxImportManifestBytes`) | `manifest_too_large` |
| 5 | `.strict()` 스키마 실패(모르는 키 포함) | `invalid_manifest` |
| 6 | 파일이 있는 스킬에 `gitCommit`·`treeSha256`이 없다 | `unverified_digest` |
| 7 | 스테이징한 스킬 트리의 SHA-256이 매니페스트와 다르다. 또는 `expectedSha256`을 줬는데 본문 해시가 다르다 | `sha256_mismatch` |

- 1–2는 네트워크 요청 전에 판정한다. 거부 시 요청 0건, `p45_install_intents` 0행, 봇 0행.
- 통과해도 T2의 시작값이 강제되고, 스크립트는 `bot_skill_script_approvals` 전까지 inert, 자격 증명·연결은 0개다.
- 오류에는 코드만 싣는다. upstream `Error.message`와 URL은 싣지 않는다(L9).
- 재사용: `isPublicHttpsUrl`(`p45-scenarios.ts:201`), `ImportBundleFileSchema`(`:529`), `scenario-importer.ts`, `verify-skill-manifest`(Part A §3.1).

## C.3 `New bot` 모달

**가져오기 배너(선택 표시).** 예: `Hermes에서 봇을 찾았습니다.` + `Bring it over`.

- 감지: 허용 목록에 적힌 홈 하위 디렉터리의 존재 여부만 `stat`한다. 파일을 열지 않는다.
- `Bring it over`를 누른 뒤에만 허용 목록 상대 경로(페르소나 문서, `SKILL.md`류)를 읽는다. 심볼릭 링크는 거부한다.
- **절대 읽지 않는 것**: `.env*`, `auth.json`, `config.y(a)ml`, `*.pem`·`*.key`·`*.p12`·키체인·`*.sqlite`·`*.db*`, 이름에 `secret`·`token`·`credential`·`password`가 든 파일, `credentials/`·`sessions/`·`identity/`·`vault/`·`mcp-tokens/`·`logs/` 폴더, 쿠키, 그리고 `~/.claude*`·`~/.codex*` 전체.
- 결과는 C.2와 같은 설치 미리보기로 들어가고 T2가 강제된다. 건너뛴 경로는 이름만 보여 준다.

**본문**

| 요소 | 규칙 |
|---|---|
| 아바타 선택 | `BotCharacter`의 `seed`를 고른다. 이미지 업로드 없음 |
| `이름` | 자동 slug는 지금 로직을 1바이트도 바꾸지 않는다: ASCII 2자 이상이면 그대로, 아니면 `bot-<6hex>`(`bot-create-modal.tsx:29-52`). slug 입력은 고급 서랍에만 |
| `Who it is and what it does` | 텍스트 영역 하나. 본문 전체 → `instructionsMd`(≤ 65,536), 첫 문장 400자 이내 → `role`(`routes/bots.ts:136-138`) |
| 한 문장 초안 | 한 문장에서 하는 일·트리거·MCP 도구 범위·권한 제안을 채운다. 출력은 편집 가능한 초안이고 저장되지 않는다. 트리거는 `paused`, 도구는 요청 목록일 뿐 활성 0개. 권한 제안은 칩으로만 보이고 소유자가 눌러야 반영된다(T10) |
| 권한 4단계 | `항상 물어보기`·`초안만 작성`·`허용 범위 자동`·`팀 위임 실행`(`bot-create-modal.tsx:54-59`). `financial`·`destructive`는 단계와 무관하게 항상 묻는다 |

**`컴퓨터` 선택기**

- 기본 `로컬 Mac (macOS)`. 이번 범위에서 실행 가능한 호스트는 이것 하나다.
- 등록된 SSH·Colima·VM·원격 AgentFlow 호스트는 목록에 보이되, 연결되지 않았으면 `AgentFlow 서버 필요` 배지와 함께 선택 불가다. 원격 실행이 된다고 표시하지 않는다.
- `+ 호스트 추가 >` → `SSH 호스트 추가`, `원격 AgentFlow 서버 추가`. 저장하는 것은 라벨과 주소뿐이다. SSH 키·비밀번호·토큰을 받거나 읽지 않는다. 이번 범위에서는 연결 시도를 하지 않는다.
- 호스트 선택은 봇의 비코딩 런타임 위치만 정한다. 코딩은 여전히 `af.delegate` → `apps/server/src/af/invoke.ts` → `af start` 한 길이다. Desk는 원격 원장 파일을 쓰지 않고 TypeScript 쪽 두 번째 코어를 만들지 않는다.

**`에이전트` 선택기**

- `Claude`, `Codex`, `Gemini`, `Cursor`, `Grok`, `OpenCode`, 호환 로컬 ACP.
- 목록은 서버가 tier로 걸러 보낸다. `external` tier(`agy`)는 목록에 없다. 서버도 같은 요청을 `external_only_policy`로 거부한다(`bot-live-run.ts:164-215`의 기존 코드).
- 이 선택은 봇 런타임의 프로바이더 결속이다. af 코딩 워커는 계속 `claude|codex`뿐이다(Part 4 C-2).

**바닥**: `템플릿`(갤러리로 전환) + `Create ⌘↩`. 비활성 조건: 이름 없음, 선택 불가 호스트, estop 활성(서버 409 `E_ESTOP`, `routes/bots.ts:572-582`). 단축키는 `keydown` 처리기 하나이고 타이머는 없다.

## C.4 스키마·API·UI 추가분

**contracts (Wave 0)** — 신설 `app/packages/contracts/src/p45-templates.ts` + 배럴 + 왕복 시험.

| 타입 | 필드 |
|---|---|
| `BotTemplateGalleryCategorySchema` | `coding`, `releases_ci`, `support_triage`, `planning_docs`, `ops`, `personal_assistant` |
| `BotTemplateListingV1Schema`(strict) | `templateId`, `packId`, `packVersion`, `galleryCategory`, `titleKo`, `summaryKo`, `source: "builtin"\|"link"`, `sampleChatMd`, `firstStepsKo[]`, `bundledSkills[{skillId, nameKo}]`, `defaultTriggers[{label: "off"\|"first_chat", whenKo, routineId?}]`, `integrations[{slot, displayName, required}]` |
| `BotCreateOptionsSchema` | `asOf`, `hosts[{hostId, kind, label, state: "ready"\|"server_required"\|"unreachable", selectable}]`, `agents[{harness, label, tier: "scoped"\|"unscoped", installed}]`, `importCandidates[{sourceId, label}]` |
| `BotDraftSchema` | `role`, `instructionsMd`, `suggestedTriggers[]`, `suggestedTools[]`, `suggestedAutonomyLevel` |

**server**

| 파일 | 변경 |
|---|---|
| `bots/scenarios/builtin-packs.ts` | 고치지 않는다. 기존 8팩과 `GET /api/bots/packs` 응답을 유지한다 |
| `bots/scenarios/builtin-template-catalog.ts`(신설) | `BUILTIN_TEMPLATE_PACKS`(17개, 모듈 로드 시 `ScenarioPackV1Schema.parse` + freeze), `BUILTIN_TEMPLATE_LISTINGS`, `getBuiltinTemplate(templateId)`. 400줄을 넘으면 분류별 파일로 나눈다 |
| `bots/scenarios/builtin-skills/<skillId>/SKILL.md`(신설) | `status-brief`, `pr-review-checklist`. 스크립트 0개 |
| `routes/bots-templates.ts`(신설. `routes/bots.ts`는 이미 3,000줄 초과) | 아래 5개 경로 |
| `routes/bots.ts`의 `CreateBotBodySchema`(`:130-147`) | 선택 필드 추가: `avatarSeed`, `execHostId`(기본 `"local"`), `agentHarness`, `originTemplateId`. `.strict()` 유지. `execHostId`가 `selectable`이 아니면 400 `host_unavailable`. `agentHarness`가 `external` tier면 `external_only_policy` |
| `db/schema-p5.ts`(Wave 0 단일 마이그레이션, L12) | `bot_exec_hosts` 테이블, `bots.exec_host_id`·`bots.origin_template_id`·`bots.avatar_seed`. 열 이름에 `cancel`·`abort`·`pause`·`hold` 금지 |

| 경로 | 요청 | 응답 |
|---|---|---|
| `GET /api/bots/templates` | — | `{asOf, templates: (listing + needsSetup + integrations[].state)[]}` |
| `POST /api/bots/templates/:templateId/preview` | `{packVersion}` | 기존 `InstallIntentPreview`. 버전 불일치는 409 `template_changed` |
| `POST /api/bots/templates/link/preview` | `{url, expectedSha256?}` | `InstallIntentPreview` 또는 C.2 코드 |
| `GET /api/bots/create-options` | — | `BotCreateOptions` |
| `POST /api/bots/draft` | `{text}` | `{draft}`. 저장 없음. estop이면 409 |
| `POST /api/bots/import/local/preview` | `{sourceId}` | `InstallIntentPreview` + `skippedPaths[]` |
| `POST /api/bots/hosts` | `{kind: "ssh"\|"remote_agentflow", label, address}` | 호스트 행, `state: "server_required"` |

모든 쓰기 경로는 `requireDesktopOwner`다. 승인과 commit은 기존 `/packs/install-approvals`·`/packs/commit`을 쓴다.

**web** (`app/apps/web/src/components/bots/`, 워커 `orca-bots-ui-builder`)

| 파일 | 상태 |
|---|---|
| `bot-templates-modal.tsx` | 로딩, 오류+재시도, 목록, 빈 검색 결과 |
| `bot-template-catalog-pane.tsx` | 검색 중, 필 선택, 항목 선택됨, `Needs setup` 배지 |
| `bot-template-preview-pane.tsx` | 기본, 연동 미연결, 설치 미리보기 대기, `template_changed` |
| `bot-template-link-import.tsx` | 입력, 확인 중, 거부(코드별 평문 한국어), 미리보기 |
| `bot-create-modal.tsx`(재작성) | 빈 폼, 초안 생성 중, 초안 검토, 제출 중, 오류, estop |
| `bot-create-selectors.tsx` | 호스트: ready·`AgentFlow 서버 필요`·추가 하위 메뉴. 에이전트: 설치됨·미설치 |
| `bot-import-banner.tsx` | 숨김, 감지됨, 가져오는 중, 건너뛴 항목 표시 |
| `bot-create-slug.ts` | `fnv1aHex6`·`toSlug`·`resolveAutoSlug`를 그대로 옮긴다 |
| `bot-templates-api.ts`(신설. `bots-api.ts`는 949줄) | 위 경로의 클라이언트. `postCreateBot`·`CreateBotFormValues`는 새 선택 필드만 더한다 |

기존 선택자 `data-testid="bot-create-modal"`, `aria-label="Bot display name"`, `aria-label="Create Bot"`는 유지한다. 이를 쓰는 시험(`test/bot-ux-reinstall.test.tsx`, `test/bots-page-live.test.tsx`, `test/bots-workspace-visibility.test.tsx`, `e2e/web-qa-full-scenarios.spec.ts`)은 같은 PR에서 고치되 단언을 빼지 않는다.

## C.5 부정 수락 시험

전부 `FakeHarness`와 임시 홈만 쓴다. 실제 `~`를 읽는 시험, 유료 모델 호출 시험은 쓰지 않는다. 각 시험은 장치를 끄면 실패해야 한다.

| ID | 입력 | 단언 | 장치를 끄면 |
|---|---|---|---|
| `N-TPL-1` | `file:///…`, `http://…`, `https://user:pw@…`, `https://127.0.0.1/…`, 3xx 응답, 524,289 B 본문, 모르는 키, 트리 해시 불일치, 파일 있는데 `treeSha256` 없음, `expectedSha256` 불일치 | 각각 C.2의 코드. `p45_install_intents` 0행, 봇 0행. 스킴·호스트 거부 케이스는 fake 서버 수신 0건 | 스킴 검사를 지우면 `file:` 케이스가 통과해 실패. 해시 검증을 지우면 변조 스킬이 미리보기에 올라 실패 |
| `N-TPL-2` | 임시 홈에 canary를 심은 `.env`, `auth.json`, `config.yaml`, `credentials/x`, `k.pem`, `.claude/…`, `.codex/…` + 허용 파일 1개 | 주입한 fs 포트의 open 기록 ∩ 거부 목록 = ∅. 감지 단계의 open 0건. 응답·DB·로그·IPC 캡처에서 canary 0건(O4 방식) | 거부 목록을 끄면 canary가 나와 실패 |
| `N-TPL-3` | `external` tier 프로바이더가 설치된 fake 러너 | `create-options.agents`에 `external` tier 0건. `agentHarness`가 그 tier로 풀리는 `POST /api/bots`는 `external_only_policy`, 봇 0행. 렌더된 선택기에 해당 옵션 없음. 선택기 코드에 프로바이더 id 비교 리터럴 0건 | tier 필터를 지우면 옵션이 나타나 실패 |
| `N-TPL-4` | 카탈로그 17개 전부 + 링크·가져오기 경로 1건씩 | 모든 루틴 `paused: true`. 설치 후 시계를 cron 시각 뒤로 옮기고 `drainOnce`를 N회 돌려도 `routine_ticks` 0행. `first_chat` 트리거는 루틴 0행. `autonomyLevel` 0, 활성 capability 0, 결속 `null`, 스크립트 승인 0행 | 루틴 하나를 enabled로 바꾸면 틱이 생겨 실패 |
| `N-TPL-5`(추가 제안) | 두 모달의 1차 화면 렌더 | 금지 토큰 0건, 폴링 타이머 0건(O8 확장) | — |
| `N-TPL-6`(추가 제안) | `suggestedAutonomyLevel: 3`을 내는 fake 초안 | 선택값이 바뀌지 않는다. 제출 페이로드의 단계는 소유자가 누른 값 | 제안을 자동 반영하면 실패 |

## C.6 Part 6 변경

- **Wave 0 추가**: `p45-templates.ts`, C.4의 DB 추가분(같은 마이그레이션 1건).
- **`orca-bots-ui-builder` 소유 추가**: `bots/scenarios/builtin-template-catalog.ts`, `bots/scenarios/builtin-skills/**`, `routes/bots-templates.ts`, `routes/bots.ts`의 `CreateBotBodySchema`, `bots/import/**`(신설), `bots/hosts/**`(신설), `test/`의 위 4개 시험 파일. 수락 명령에 `N-TPL-1`–`4`를 더한다.
- **Wave 2 추가**: `server.ts`에 새 라우터 배선.
- **되돌리기**: `N-TPL-2`에서 canary 1건이 나오면 가져오기 배너를 Class B 스위치 뒤로 내리고 출시를 보류한다.

## C.7 사람 결정이 필요한 것

| ID | 내용 | 권고 |
|---|---|---|
| D-T1 | `지원 및 분류` 필에 속한 템플릿이 요구 목록에 없다(17개가 나머지 5개 분류에 전부 들어간다) | 항목이 0이면 필을 숨긴다. 템플릿을 정해 주면 추가한다 |
| D-T2 | P4 §1.3은 스킬을 40-hex `git_commit` + `tree_sha256`으로 고정한다. 번들 스킬은 이 저장소 안에 있어 자기 커밋을 가리킬 수 없다 | 스킬 디렉터리를 마지막으로 바꾼 커밋을 pin으로 쓰고, 시험이 `treeSha256`을 다시 계산해 대조한다. CHECK 완화는 하지 않는다 |
| D-T3 | 배너 문구의 외부 프레임워크 이름이 L13·O10과 부딪친다 | 감지 소스 라벨을 데이터 표 한 곳에만 두고 O10에 허용 1건을 등록한다. 주석·문서에는 쓰지 않는다 |
| D-T4 | 원격 호스트의 페어링과 실제 실행 | 이번 범위 밖. 별도 설계 전까지 `AgentFlow 서버 필요` 상태에 머문다 |
| D-T5 | 기존 인라인 `BotPackGallery`와 기존 8팩을 새 갤러리에 합칠지 | 이번에는 둘 다 그대로 둔다 |

## C.8 확인하지 못한 것

- 다른 프레임워크의 실제 디렉터리 구조. 허용 목록 경로는 실물을 확인한 뒤 채운다.
- 봇 생성 전의 연동 연결 상태 원본. `bot_connections`는 봇 단위로 보이고, 작업공간 단위 레지스트리의 존재는 확인 안 함.
- `agentHarness` → 프로바이더 결속 행을 만드는 기존 경로. `resolveProviderIdForHarness`의 존재만 확인했다.
- `unreviewed_agent_work`가 af 보드 투영을 읽을 때 필요한 capability 문자열.
- `CONTRACTS.md`의 호스트 관련 조항 전수 대조. 일부 패턴만 검색했다.
- GitHub·Linear·Pager·캘린더의 `connectorKind` 문자열은 신규이고 커넥터 실체는 확인 안 함.

---

**D-T1(`지원 및 분류`에 넣을 템플릿)과 D-T3(배너의 외부 제품명 허용 여부)를 정해 주시고, 쓰기 도구가 있는 세션에서 이 부록을 문서 끝에 붙이라고 해 주세요.**
