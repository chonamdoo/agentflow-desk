---
status: accepted
date: 2026-11-29
scope: agentflow-desk (server-rs, desk-gpui, desk-protocol)
---

# ADR-0009: 무턴 실시간 모델 탐색, 워크플로우·단계별 모델 라우팅, 역할 프롬프트 주입, 스케줄 캘린더 및 빈 워크스페이스 상태

`agentflow-desk`의 Rust 서버(`server-rs/crates/af-desk-server`)와 네이티브 GPUI 데스크톱 앱(`experiments/desk-gpui`)에서 모델 목록 최신성, 멀티-스텝 `af` 워크플로우 모델 제어, 대화 역할 정체성(PM·홈 오케스트레이터), 반복 루틴 캘린더·자동 실행, 비파괴적 제거 및 빈 워크스페이스 전환에 관한 5가지 아키텍처 결정을 본 ADR로 고정한다. 기존 절대 규칙(`AGENTS.md`), `docs/adr/0001-coding-and-design-principles.md`의 **기본 점검 기준 10항목(특히 기준 10 "코드를 더 의심하라")·8가지 설계·작성 원칙(SRP, 부수 효과 최소화, DRY, 매개변수 최소화, 빠른 실패, 가드 절, SLAP, 수신 객체 명시)·`no-comments`·UI 레이아웃 실측 검증 원칙**, UI 문구·명칭 기준(`docs/adr/0003-ui-copy-and-naming.md`), 단일 제품 IA·비가시 코어 경계(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`), 디자인 시스템 SSOT(`docs/adr/0008-design-system-ssot-and-shared-components.md`)와 함께 적용한다.

**결정 한 줄:** **AgentFlow는 정적 모델 표 없이 무턴(Zero-Turn) 실시간 CLI 탐색과 SWR 캐시로 신규 모델을 자동 반영하고, 워크플로우·단계별 모델 라우팅을 서버·GPUI 1:1 동일 규칙으로 해석하며, PM·홈 오케스트레이터 역할 프롬프트를 DB 원문 변조 없이 CLI 호출 시점에만 주입하고, 순수 `chrono` 스케줄 캘린더·30초 백그라운드 루틴 스케줄러와 비파괴적 `WorkspaceEmpty` 상태 전이를 단일 계약으로 고정한다.**

---

## 1. 무턴(Zero-Turn) 실시간 CLI 모델 탐색 및 신규 모델 자동 반영

### 맥락 (Context)

- 프로바이더 CLI(`claude`, `codex`, `agy`)는 신규 모델과 추론 강도(reasoning effort) 단계를 수시로 추가한다. 코드에 정적 모델·강도 허용 목록을 하드코딩하면 신규 모델이 즉시 노출되지 않고, 유료 추론 턴을 호출해 모델을 확인하는 방식은 비용과 지연, 테스트 금지 규칙(`AGENTS.md`)에 어긋난다.
- Finder 실행 환경에서는 `PATH`가 최소화되어 CLI 탐색이 누락되기 쉽고, `agy` 모델 ID는 `-high`·`-medium` 등 추론 강도를 ID 자체에 내장하는 경우가 있어 별도 `--effort` 플래그를 함께 넘기면 CLI 오류가 발생한다.
- 또한 Home 오케스트레이터 디렉터리(`~/.agentflow-desk/orchestrator`)나 Git 저장소가 아닌 일반 프로젝트 폴더에서 `codex exec`를 실행하면 신뢰 디렉터리 검사로 실패하는 문제가 발생했다.

### 결정 (Decision)

1. **무턴 CLI 프로토콜 직접 탐색 (`server-rs/crates/af-desk-server/src/model_discovery.rs`)**
   - `claude`: `--print --verbose --input-format stream-json --output-format stream-json --setting-sources "" --no-session-persistence --tools "" --strict-mcp-config`로 프로세스를 띄운 뒤 `control_request`(`subtype: "initialize"`)를 전송하고 `control_response`를 `parse_claude_control_models`로 파싱한다.
   - `codex`: `codex app-server`에 JSON-RPC `initialize` → `notifications/initialized` → `model/list`(최대 `CODEX_MAX_PAGES = 10` 페이지, `hidden: true` 제외)를 호출하고 `parse_codex_model_list_page`로 파싱한다.
   - `agy`: `agy models`의 탭 구분 stdout을 `parse_agy_models_output`으로 파싱하며, 각 모델에 `efforts: []`, `defaultEffort: null`(프로바이더 메타 `capabilities.reasoningEffort = false`)을 부여한다.
   - 탐색 자식 프로세스는 `build_enriched_path`로 보강된 `PATH`·`HOME`·`USER`와 활성 `agy` 계정 환경(`resolve_agy_account_env`)을 전달받고, 프로바이더당 `DISCOVERY_TIMEOUT = 12s` 타임아웃과 개별 비동기 락(`claude_lock`, `codex_lock`, `agy_lock`)으로 직렬화한다.
2. **정적 허용 목록 제거 및 미래 추론 강도 보존**
   - 서버와 GPUI(`experiments/desk-gpui/crates/desk-gpui/src/model_picker.rs`) 모두 정적 모델·강도 허용 목록을 두지 않는다.
   - GPUI `effort_label_ko`는 알려진 강도(`minimal`·`low`·`medium`·`high`·`xhigh`·`max`·`ultra`)를 한국어 라벨로 매핑하되, 새로 추가된 미등록 강도 토큰도 잘라내지 않고 원형 그대로 표시한다. `session_runner.rs`의 `codex` 실행 경로도 고정 열거형 대신 안전한 ASCII 토큰 검사(`is_safe_effort_token`)로 `-c model_reasoning_effort=<token>`을 전달한다.
3. **v2 영속 캐시와 SWR 자동 갱신 (`model_discovery.rs`, `routes_batch1/snapshot.rs`, `server.rs`)**
   - 탐색 결과는 `<data_dir>/provider-models-cache.json`에 스키마 버전 2(`CACHE_SCHEMA_VERSION = 2`)로 원자적 저장(`write_json_atomic`)한다.
   - 각 캐시 항목(`CachedProviderModels`)은 `BinaryFingerprint`(`binaryPath`, `fileSizeBytes`, `mtimeUnixSecs`, `activeAgyHome`)와 `fetchedAt`을 기록한다.
   - **SWR 및 백그라운드 갱신 주기:**
     - 정상 캐시 유효 기간: `MODEL_CACHE_TTL = 15분`
     - 실패 항목 및 재검증 실패 쿨다운: `FAILED_RETRY_COOLDOWN = 60초`
     - 서버 기동 시 `cache.warmup` 실행 후 **30분 주기** 백그라운드 타이머(`MissedTickBehavior::Delay`)로 `cache.refresh_stale_providers`를 반복 수행한다(`AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1`로 테스트 격리 가능).
   - **비차단 `/api/snapshot` 재검증:** `GET /api/snapshot`은 `cache.snapshot_providers`로 즉시 현재 캐시를 반환하고, 바이너리 지문이 바뀌었거나 `is_entry_stale`인 항목에 한해 `cache.trigger_background_refresh_if_needed`를 호출해 `in_flight` 중복 방지 가드 아래 백그라운드 재탐색을 시작한다.
   - **직전 정상 캐시 보존 (Last-Known-Good):** 백그라운드 재검증 중 일시적 오류가 나더라도 기존 캐시가 `status == "live"`, 동일 지문, 비어 있지 않은 모델 목록을 갖고 있으면 덮어쓰지 않고 유지하며 `failed_revalidation_cooldowns`에 60초 쿨다운만 기록한다.
   - **수동 즉시 갱신:** `POST /api/providers/:id/refresh-models`(`routes_batch2/providers_secrets.rs`, `desk-protocol` `refresh_provider_models`)를 통해 사용자가 모델 피커 팝오버 헤더 인라인 새로고침 버튼(`model_picker.rs` `on_refresh`)이나 워크플로우·시작 모달에서 즉시 재탐색을 트리거할 수 있다.
4. **`agy` ACP v1 stdio JSON-RPC 실행 및 `codex exec --skip-git-repo-check` (`agy_acp.rs`, `session_runner.rs`)**
   - `agy` 턴 실행은 헤드리스 `-p`/`--print` 경로를 완전히 제거하고 네이티브 Rust ACP v1 클라이언트(`server-rs/crates/af-desk-server/src/agy_acp.rs`)로 `agy acp --stdio --process-per-session`을 통해 수행한다(`AGY_HOME` 보존, `AGY_CLI_DISABLE_AUTO_UPDATE=true`, 개인 구독 캐시 로그인 사용).
   - `session/new`가 반환하는 `configOptions`(`id="model"` 기본 모델 ID, `id="thought_level"`)를 읽어, 결합형 모델 ID(예: `gemini-4-neon-high`)는 접미사를 분리해 `model`과 `thought_level`을 `session/set_config_option`으로 각각 설정하고, 일반 모델이나 미등록 조합은 `session/set_config_option` 또는 `session/set_model`로 폴백한다.
   - `codex` 호출은 홈 오케스트레이터(`~/.agentflow-desk/orchestrator`)와 비-Git 프로젝트 폴더에서도 신뢰 디렉터리 검사로 실패하지 않도록 신규 `codex exec`와 재개 `codex exec resume` 모두에 `--skip-git-repo-check`를 포함한다(스웜 결정 `#325`).

### 계약·불변식 (Contracts & Invariants)

- 모델 탐색은 어떤 경우에도 유료 추론 턴을 생성하지 않는다(Zero-Turn).
- `GET /api/snapshot`은 CLI 하위 프로세스 완료를 기다리며 블로킹되지 않는다.
- 바이너리 교체(`fileSizeBytes`/`mtimeUnixSecs` 변경) 또는 활성 `agy` 홈 경로(`activeAgyHome`) 변경 시 기존 캐시는 즉시 무효화(`pending`)되고 백그라운드 재탐색 대상이 된다.
- 일시적 네트워크·CLI 오류가 이미 검증된 `live` 모델 목록을 비우지 않는다.
- `agy` 모델은 탐색 UI 메타에서 `efforts: []`·`defaultEffort: null`을 유지하며, 실행 시에는 `agy acp --stdio --process-per-session`의 `configOptions`(`model`·`thought_level`) 또는 `session/set_model`을 통해 모델과 사고 강도를 전달하고 `-p`/`--print`를 호출하지 않는다.

### 결과 (Consequences)

- 프로바이더 CLI 업데이트나 계정 권한 변경으로 신규 모델이 열리면 앱 배포 없이 15분 SWR·30분 주기 갱신 또는 모델 피커 인라인 새로고침으로 즉시 선택할 수 있다.
- 비-Git 작업 폴더와 홈 오케스트레이터에서도 `codex` 대화가 안정적으로 실행된다.

---

## 2. 워크플로우 및 단계별 모델 라우팅 (`af` Compositions)

### 맥락 (Context)

- 멀티-스텝 `af` 워크플로우에서는 계획·구현·검증·리뷰 단계마다 비용·속도·추론 특성이 다르므로 워크플로우 단위 기본 모델과 단계별 개별 모델 덮어쓰기가 모두 필요하다.
- 서버 실행기와 데스크톱 UI가 서로 다른 우선순위·상속 규칙으로 모델을 계산하면 화면에 표시된 모델과 실제 실행되는 모델이 어긋나는 치명적 불일치가 생긴다.

### 결정 (Decision)

1. **단일 우선순위 규칙 1:1 공유 (`session_runner.rs` ↔ `af_workflow_codec.rs`)**
   - 워크플로우 모델 설정은 `settings.af.workflowDefaults[<normalizedFlowKey>]`에 저장하며, 키는 양쪽 모두 `normalize_workflow_default_key`로 `./.agent-flow/compositions/` 또는 `.agent-flow/compositions/` 접두어와 `.yaml` 확장자를 제거해 정규화한다.
   - 해석 우선순위는 **`workflowDefault.steps[stepId] > workflowDefault > fallbackProvider`**로 고정한다.
   - 서버(`server-rs/crates/af-desk-server/src/session_runner.rs`의 `resolve_workflow_models`, `resolve_workflow_step_invocation`, `ResolvedWorkflowStepModel` 및 `POST /api/af/compositions/resolve-models`)와 GPUI(`experiments/desk-gpui/crates/desk-gpui/src/af_workflow_codec.rs`의 `AfWorkflowModelDefault`, `AfStepModelOverride`, `EffectiveStepModel`, `resolve_effective_step_model`)가 동일한 상속 규칙을 적용한다.
     - 단계 덮어쓰기에 프로바이더가 워크플로우 기본과 다르게 지정되면, 워크플로우 기본의 `model`·`effort`는 상속하지 않고 비워 프로바이더-모델 불일치를 막는다.
     - 동일 프로바이더에서 모델만 바꾸거나 강도만 바꿀 때도 규칙에 맞춰 `effort` 상속 여부를 정규화하고 `inherited` 플래그를 일관되게 계산한다.
2. **전 프로바이더 단계별 선택 및 별칭 정규화**
   - 워크플로우 기본 모델과 각 단계(`steps[stepId]`) 모두 `claude`, `codex`, `agy`를 동등하게 선택할 수 있다(`claude-code` → `claude`, `antigravity` → `agy` 정규화).
3. **내장 흐름 복제 시 모델 기본값 승계 (`af_workflow_modal.rs`)**
   - `clone_builtin_template`으로 내장 흐름을 커스텀 흐름으로 복제할 때, 원본 내장 흐름에 설정된 워크플로우 기본 모델과 단계별 덮어쓰기(`AfWorkflowModelDefault` + `steps`)를 함께 복제하고 `model_default_dirty = true`로 표시해 새 커스텀 흐름 저장 시 모델 라우팅이 유실되지 않도록 한다.

### 계약·불변식 (Contracts & Invariants)

- 동일한 `settings.af.workflowDefaults`와 `flowKey`/`stepId` 입력에 대해 `session_runner::resolve_workflow_models`와 `af_workflow_codec::resolve_effective_step_model`은 동일한 `(provider, model, effort, inherited)` 결과를 산출한다.
- 단계별 덮어쓰기에서 프로바이더가 변경되면 이전 프로바이더의 `model`이나 `effort`가 누수되지 않는다.
- 실행 중인 `af` 런은 불변이며, 변경된 워크플로우·모델 설정은 다음 실행부터 적용된다(`ACTIVE_RUN_IMMUTABILITY_NOTICE_KO`).

### 결과 (Consequences)

- 사용자가 단계별로 서로 다른 프로바이더(`claude`/`codex`/`agy`)와 모델을 조합해 배치할 수 있으며, UI 미리보기(`af_workflow_modal.rs`, `af_start_modal.rs`)와 서버 실행(`af_compositions.rs`, `session_runner.rs`)이 항상 일치한다.

---

## 3. PM 및 홈 오케스트레이터 역할 프롬프트 주입

### 맥락 (Context)

- 프로젝트 대화(`role = "pm"`)와 홈 대화(`role = "orchestrator"`)는 AgentFlow 내부에서 서로 다른 책임을 갖지만, `session_runner.rs`가 사용자 입력 원문만 프로바이더 CLI에 전달하면 모델이 자신의 PM·오케스트레이터 역할을 인지하지 못해 "정해진 PM 역할이 없다"고 응답하는 문제가 발생했다.
- 반면 역할 컨텍스트를 사용자 메시지 자체에 섞어 DB에 저장하면 대화 기록 UI가 오염되고, 재개 턴마다 컨텍스트를 반복 결합하면 토큰 낭비와 프롬프트 중복이 발생한다.

### 결정 (Decision)

1. **순수 역할 프롬프트 생성기 (`session_runner.rs`, 스웜 결정 `#325` · `ADR-0001` 원칙 4·7 적용)**
   - `ADR-0001` 원칙 4(매개변수 최소화)와 원칙 7(SLAP)에 따라 입력을 `RolePromptContext<'a>`(`role`, `project_name`, `cwd`, `projects`) 구조체로 묶고 `build_role_system_prompt(ctx: &RolePromptContext<'_>) -> Option<String>`가 단일 추상화 수준의 전용 헬퍼(`build_pm_role_prompt`, `build_orchestrator_role_prompt`, `format_registered_projects`)에 위임해 AgentFlow 브랜드 기준 역할 지침을 생성한다.
   - `role == "pm"`: 해당 프로젝트(`<project_name>`, `cwd`)의 전담 **프로젝트 매니저(PM)**로서 사용자 목표 파악, 작업 범위 정리, `af` 워크플로우·작업 조율, 진행 상황 추적, 사용자 언어(한국어 질의 시 한국어) 응답 책임을 명시한다. 아울러 `ADR-0001` 엔지니어링 규율(요청 **범위 집중**·무관한 리팩터링 배제, **명확한 위임**, 잘못된 가정에 대한 **빠른 실패(Fail-Fast)**, 추정 대신 **테스트 기반 경계값·회귀 검증**)을 간결하게 내재화한다.
   - `role == "orchestrator"`: AgentFlow의 **홈 오케스트레이터**로서 등록된 활성 프로젝트 목록(`(name, path)` 쌍)을 바탕으로 교차 프로젝트 현황 파악, 적합한 프로젝트 PM으로의 작업 라우팅, 사용자 언어 응답 책임을 명시한다.
   - `role == "agent"` 및 기타 워커 역할: `None`을 반환해 워커 세션에 불필요한 PM/오케스트레이터 지침을 주입하지 않는다.
2. **프로바이더별 비침습 주입 및 가드 절 (`spawn_session_turn` → `build_cli_turn_invocation`)**
   - `CliTurnInvocationInput<'a>`(`provider`, `prompt`, `resume_token`, `model`, `effort`, `agy_env`, `role_prompt`)와 `build_cli_turn_invocation(input: &CliTurnInvocationInput<'_>) -> CliInvocation`을 정본 진입점으로 두고 기존 `build_cli_invocation`은 얇은 호환 래퍼로 유지한다(`ADR-0001` 원칙 4).
   - `spawn_session_turn`은 `ADR-0001` 원칙 6(가드 절)에 따라 `codex`·`agy`의 재개 턴(`resume_token` 존재)에서는 불필요한 DB 조회를 건너뛰고, 역할 프롬프트가 필요한 경우에만 `run_db`로 비차단 프로젝트명(`pm`) 또는 등록 프로젝트 목록(`orchestrator`)을 조회해 `role_prompt`를 생성한다.
   - `claude`: `--append-system-prompt <role_prompt>` 플래그로 최초 턴과 재개(`--resume`) 턴 모두에 네이티브 주입한다.
   - `codex`: `resume_token`이 없는 첫 턴(또는 프로바이더 전환 직후 첫 턴)에만 CLI 프롬프트 인자 앞에 `[Role & Workspace Context]\n{role_prompt}\n\n[User Message]\n{prompt}` 형식으로 결합하고, 재개 턴(`resume_token: Some(...)`)에서는 중복 주입하지 않는다.
   - `agy`: `AcpTurnPlan`을 통해 첫 턴의 `session/prompt`에는 `[Role & Workspace Context]\n{role_prompt}\n\n[User Message]\n{prompt}`를 전달하고, `resume_session_id` 재개 턴(`session/resume` → `session/load`)이 실패해 `session/new`로 폴백할 때만 `fallback_prompt`에 역할·핸드오프 컨텍스트를 포함해 문맥을 보존한다.
3. **DB 저장 원문 불변성**
   - SQLite `items` 테이블에는 사용자가 입력한 원문(`prompt`)만 그대로 기록하며, 역할 프롬프트 결합은 CLI 실행 인자 조립 단계에만 한정한다.

### 계약·불변식 (Contracts & Invariants)

- `role = "pm"`과 `role = "orchestrator"` 세션은 3개 프로바이더(`claude`, `codex`, `agy`) 모두에서 AgentFlow 역할 정체성과 작업 컨텍스트를 일관되게 전달받는다.
- `role = "agent"` 워커 세션은 `build_role_system_prompt(...) == None`을 유지한다.
- `codex`·`agy` 재개 턴(`resume_token: Some(...)`)에는 역할 컨텍스트 헤더가 중복 부착되지 않는다.
- DB `items`에 저장된 사용자 메시지 본문은 역할 프롬프트 문자열을 포함하지 않는다.

### 결과 (Consequences)

- 프로젝트 PM과 홈 오케스트레이터가 첫 질문부터 AgentFlow 내 자신의 역할과 프로젝트 맥락을 정확히 이해하고 응답하며, 대화 기록 UI와 재개 턴 컨텍스트가 깔끔하게 유지된다.

---

## 4. 스케줄 캘린더 API, 백그라운드 루틴 스케줄러 및 GPUI 캘린더 뷰

### 맥락 (Context)

- 봇 루틴이 늘어나면 각 루틴이 언제 실행되었고 앞으로 언제 실행될지 한눈에 확인하는 캘린더 화면과, 서버 프로세스가 설정된 주기에 맞춰 안전하게 루틴 실행을 트리거하는 백그라운드 스케줄러가 필요하다.
- 외부 cron 의존성을 무분별하게 추가하거나 다운타임 이후 누락된 슬롯을 한꺼번에 폭주 재생하면 예기치 않은 중복 실행과 비용·안전 사고로 이어진다.

### 결정 (Decision)

1. **캘린더 조회 API (`GET /api/schedules/calendar`, `schedule.rs`, `routes_batch3/mod.rs`)**
   - 인증 게이트 뒤에서 `handle_calendar_route` → `build_schedule_calendar`로 처리한다.
   - 쿼리 파라미터:
     - `startMs`, `endMs`: 조회 구간 UTC epoch 밀리초(기본 `DEFAULT_CALENDAR_WINDOW_MS = 7일`, 최대 `MAX_CALENDAR_WINDOW_MS = 62일`, 역전 시 기본 7일 보정).
     - `tzOffsetMinutes`: 동경 양수(east-of-UTC) 분 단위 오프셋(`-720..=840` 클램프, 예: `Asia/Seoul` = `540`).
     - `upcomingLimit`: 우측 예정 목록 상한(기본 `20`, `1..=100` 클램프).
   - 응답은 `{ timezone, startMs, endMs, routines, occurrences, upcoming }`를 반환한다. `occurrences`는 조회 구간의 과거 실행 이력(`historical_runs`)과 현재 시각 이후 투영 슬롯(`projection_start = max(start_ms, now_ms)`)을 병합하되, 같은 `(bot_id, routine_id)`에서 `RUN_DEDUP_WINDOW_MS = 60초` 이내 중복 슬롯은 제거한다. `upcoming`은 현재 실행 중인 런(`running`)을 우선 배치한 뒤 향후 30일(`UPCOMING_LOOKAHEAD_MS`) 예정 슬롯을 채운다.
2. **순수 `chrono` 5필드 cron 및 프리셋 확장기 (`schedule.rs`)**
   - `ParsedCron`은 외부 cron 크레이트 없이 `*`, `*/n`, `a,b`, `a-b`, `a-b/n`, 일요일 `0`/`7`, 영문·한글 요일/월 토큰을 파싱한다.
   - `expand_routine_occurrences`는 `daily`, `weekdays`, `weekly`, `monthly`, `interval`, `custom`, `first_chat`, `off` 모드를 지원하며, 프리셋 메타에 `timeOfDay`나 `dayOfMonth`가 비어 있을 경우 `cron` 필드에서 안전하게 폴백한다. 루틴당 `MAX_OCCURRENCES_PER_ROUTINE = 500` 및 탐색 스텝 상한(`20_000`)으로 연산 폭주를 막는다.
3. **누락 슬롯 안전 전진 및 30초 백그라운드 스케줄러 (`schedule.rs`, `server.rs`)**
   - `spawn_routine_scheduler`는 서버 기동 시 `RoutineSchedulerState::new(now_millis())`로 현재 시각에 앵커링한 뒤 `SCHEDULER_TICK_SECS = 30`초 간격(`MissedTickBehavior::Delay`)으로 `run_scheduler_tick_sync`를 실행한다(`AFDESK_DISABLE_ROUTINE_SCHEDULER=1`로 테스트 격리 가능).
   - 커서는 `(bot_id, routine_id)` 복합 키(`last_dispatched_slot_ms`)로 추적한다.
   - `select_due_slots`는 기본 `missedPolicy = "skip"`에서 `DEFAULT_MISSED_GRACE_MS = 90초` 이내 최신 슬롯만 실행하고 오래된 누락 슬롯은 건너뛰어 폭주 재생을 방지한다. 명시적으로 `run_once`(최신 1건) 또는 `catch_up`(`MAX_CATCH_UP_SLOTS = 5` 상한)을 지정한 루틴만 추가 보충한다.
   - 매 틱마다 ① 전역 봇 정지 `db.get_estop()`(`desk_flags.key = 'estop'`, 전역 `bots_estop`), ② 루틴별 `paused`·`watchDisabled`·`state == "paused"`, ③ 실행 중 중복 방지 가드 `db.has_active_bot_routine_run(bot_id, routine_id)`를 순서대로 통과한 경우에만 `db.create_bot_run`을 생성하고 `sync_db_events_and_notify`로 클라이언트에 알린다.
4. **GPUI 스케줄 캘린더 뷰 (`schedule_pane.rs`, `desk-protocol/src/schedule.rs`)**
   - `SchedulePane`은 `ScheduleViewMode::Day`(`일간`)·`Week`(`주간`)·`Month`(`월간`) 뷰와 우측 `예정된 실행` 사이드바를 제공한다.
   - 월간 뷰와 사이드바는 `ui_components::render_block_scroll_viewport`로 스크롤 클리핑을 보장하고, 날짜 이동·모드 전환 시 이전 비동기 응답이 최신 화면을 덮어쓰지 않도록 요청 세대 가드(`should_apply_calendar_response(current_gen, response_gen)`)를 적용한다.

### 계약·불변식 (Contracts & Invariants)

- `db.get_estop()`(전역 `bots_estop`)이 활성화되어 있거나 루틴이 `paused`/`watchDisabled` 상태이면 백그라운드 스케줄러는 단 한 건의 런도 생성하지 않고 틱 시각(`last_tick_ms`)만 전진시킨다.
- 동일 `(bot_id, routine_id)`에 이미 활성 런이 있으면 중첩 실행을 생성하지 않는다(Overlap Guard).
- 서버 재기동이나 절전 복귀 직후 과거 누락 슬롯이 기본 정책(`skip`)에서 일괄 폭주 실행되지 않는다.
- `GET /api/schedules/calendar`의 시간대 파라미터 `tzOffsetMinutes`는 항상 east-of-UTC 분 단위 부호 규약을 따른다.

### 결과 (Consequences)

- 사용자가 모든 봇의 반복 실행 이력과 예정 일정을 일·주·월 단위로 한 화면에서 확인하고, 안전 가드가 보장된 백그라운드 스케줄러로 무인 반복 작업을 신뢰성 있게 운영할 수 있다.

---

## 5. 비파괴적 제거 확인 대화상자 및 깨끗한 빈 워크스페이스 상태 (`WorkspaceEmpty`)

### 맥락 (Context)

- 프로젝트나 대화를 사이드바에서 제거할 때 디스크의 실제 소스 파일까지 지워지는지 사용자가 불안해할 수 있으며, 활성 프로젝트를 제거하거나 프로젝트의 마지막 대화를 삭제·초안 폐기할 때 `새 작업 [초안]`이 자동으로 생겨나면 지워도 남는 "유령 초안"처럼 느껴진다.
- 또한 선택된 워크스페이스가 없는 상태에서 우측 `DiffPane`이 오류 문구나 빈 Git 도구 모음을 노출하면 화면 노이즈가 커진다.

### 결정 (Decision)

1. **비파괴적 제거 확인 모달 (`experiments/desk-gpui/crates/desk-gpui/src/main.rs`)**
   - `PendingDeleteConfirm` → `build_delete_confirm_copy`는 프로젝트 제거 시 `"이 작업은 <프로젝트명>을(를) AgentFlow에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다."`를 표시하고, 소속 작업 수(`workspace_count > 0`)가 있으면 `"이 프로젝트의 작업 N개도 AgentFlow에서 제거됩니다."` 보조 안내를 함께 보여 준다.
   - 대화 삭제 시에도 `"이 작업은 <작업명> 대화만 삭제합니다. 파일은 디스크에 그대로 남아 있습니다."`로 디스크 파일 비파괴를 명확히 안내한다.
2. **`CenterMode::WorkspaceEmpty` + `SidebarSelection::None` 전환 (`main.rs`, `task_pane.rs`)**
   - 활성 프로젝트 제거(`should_enter_workspace_empty_on_project_remove`) 또는 활성 프로젝트의 마지막 대화 삭제·초안 폐기(`resolve_empty_project_session_fallback == EmptyProjectSessionFallback::EnterWorkspaceEmpty`) 시, 유령 `새 작업 [초안]`을 생성하지 않고 `enter_workspace_empty`를 호출해 `CenterMode::WorkspaceEmpty`와 `SidebarSelection::None`으로 전환한다.
   - 사용자가 홈·봇·일정·설정 등 다른 화면에 있을 때 백그라운드에서 프로젝트·세션이 정리되면 현재 탭을 빼앗지 않고 활성 참조만 정리한다(`EmptyProjectSessionFallback::ClearSessionOnly`).
   - `render_workspace_empty_body`는 등록된 프로젝트 유무에 따라 안내 문구(`workspace_empty_subtitle`)와 액션 버튼(`프로젝트 추가`, 프로젝트 보유 시 `새 작업 만들기` — 좁은 폭에서 `flex_wrap` 대응) 및 단축키 힌트 행(`render_shortcut_hint_row`)을 중앙 배치한다.
3. **조용한 `DiffPane` 빈 상태 (`diff_pane.rs`)**
   - `DiffPane::is_no_workspace_state()`가 참이면 Git 헤더·탭·오류 배너를 숨기고 `"파일을 찾아보려면 프로젝트를 선택하세요."` 단일 안내만 표시한다. `enter_workspace_empty`는 사용자가 열어 둔 Diff 패널 표시 여부(`keep_diff_open`)를 유지한다.
4. **프로젝트 순환 단축키 (`main.rs`)**
   - `secondary-shift-up`(`⌘⇧↑` → `SelectPrevProject`)과 `secondary-shift-down`(`⌘⇧↓` → `SelectNextProject`)을 바인딩해 `cycle_project_id`로 등록 프로젝트 목록을 양방향 순환 전환한다.

### 계약·불변식 (Contracts & Invariants)

- 프로젝트 제거 및 대화 삭제 UI 액션은 사용자의 로컬 소스 파일이나 Git 작업 디렉터리를 삭제하지 않는다.
- 활성 프로젝트 제거 또는 마지막 대화 삭제·초안 폐기 직후 `새 작업 [초안]` 유령 세션이 자동 생성되지 않는다.
- `CenterMode::WorkspaceEmpty`에서는 `SidebarSelection::None`이 유지되며, 다른 상위 탭(`Home`, `Bots`, `Schedule`, `Settings`, `Confirm`, `Connections`)에 있을 때는 불필요하게 `WorkspaceEmpty`로 강제 전환되지 않는다.

### 결과 (Consequences)

- 삭제·제거 흐름이 예측 가능하고 안심할 수 있으며, 활성 작업이 없는 상태에서도 유령 초안이나 불필요한 오류 배너 없이 차분한 시작 화면과 키보드 중심 프로젝트 탐색(`⌘⇧↑`/`⌘⇧↓`)을 제공한다.

---

## 6. 적용 및 확인 기준 (Overall Consequences)

- 본 ADR에 명시된 5개 영역의 모든 구현·수정·리뷰는 `docs/adr/0001-coding-and-design-principles.md`의 **기본 점검 기준 10항목(특히 기준 10 "코드를 더 의심하라")** 및 **8가지 설계·작성 원칙(SRP, 부수 효과 최소화, DRY, 매개변수 최소화, 빠른 실패, 가드 절, SLAP, 수신 객체 명시)**, `no-comments`, UI 레이아웃 실측 검증 원칙을 필수 게이트로 적용한다.
- 아울러 `ADR-0003`(한국어 평문 UI 문구), `ADR-0005`(단일 제품 IA·비가시 코어 경계), `ADR-0008`(디자인 시스템 SSOT·raw hex 금지·다크/라이트 테마 검증)을 동시에 충족해야 한다.
- 서버와 GPUI 간에 공유되는 계약(실시간 모델 메타 스키마, `workflowDefault.steps[stepId] > workflowDefault > fallbackProvider` 해석 규칙, `GET /api/schedules/calendar` 쿼리/응답 스키마)은 한쪽만 단독 변경하지 않고 양쪽 테스트와 함께 동기화한다.
