---
status: accepted
date: 2026-12-01
scope: agentflow-desk (server-rs/crates/af-desk-server, experiments/desk-gpui)
---

# ADR-0013: 프로바이더는 정적 레지스트리와 계약 어댑터로만 추가한다

지원 AI CLI 프로바이더(`claude`, `codex`, `agy`, `grok`)의 메타데이터, 권한 매핑, 턴 실행, 설치·인증 진단, 모델 탐색, 계정 쿼터 프로브, 지침 주입, CLI 동기화 및 UI 표시 규칙을 호출부 문자열 분기가 아닌 닫힌 정적 enum 레지스트리(`SupportedProvider`)와 `Default` 구현 없는 필수 메타데이터(`ProviderDescriptor`) 및 5종 행위 계약 trait(`PermissionMapping`, `TurnLauncher`, `SetupProbe`, `ModelDiscoverer`, `QuotaProbe`) 조합(`ProviderAdapter`)으로 단일 진실 공급원(SSOT)화한다.

## 1. 맥락

기존 서버와 GPUI 클라이언트는 프로바이더별 차이를 문자열 비교(`"claude"`, `"codex"`, `"agy"`)와 분산된 상수·헬퍼에 흩어 두어 다음 결함이 누적되었다.

| 사실 | 근거 및 위험 |
| --- | --- |
| 문자열 분기 산재 | `session_runner.rs`, `setup_status.rs`, `model_discovery.rs`, `agent_instructions.rs`, `bot_chat_runner.rs`, `room_runner.rs`, `routes_batch1~4`, GPUI 뷰가 각각 독립된 `match provider.as_str()` 및 `if id == "agy"` 분기를 보유하여 누락 시 컴파일 오류 없이 침묵 오동작한다. 실제로 `routes_batch3/qa_summary_turn.rs`는 별칭 `"claude-code"`만 `true`로 처리하고 정식 ID `"claude"`를 누락했다. |
| 표시명·명령 불일치 | 프로바이더 표시명이 경로별로 4종(`Claude Code`, `Claude`, `Antigravity (agy)`, `Antigravity`)으로 갈라지고, GPUI(`setup_view.rs`, `add_bot_modal`, `agent_config_pane.rs`)가 서버와 무관하게 ID·레이블·경로·기능 지원 여부를 하드코딩했다. |
| 관대한 `_` 폴백 | 문자열 `match`의 와일드카드 `_` 팔이 알 수 없는 ID나 미구현 분기를 조용히 삼켜, 새 프로바이더 추가 시 일부 경로가 비어 있어도 빌드·테스트가 통과했다. |
| 사후 인자 패치 | `apply_unattended_cli_guards`와 `bot_chat_runner.rs`의 `args.splice`/`args.extend`처럼 `build_cli_turn_invocation` 생성 후 인자를 사후 변형해 `ResolvedPermission` 정책 검증을 우회할 위험이 있었다. |
| 공통 엔진 중복 | 일회성 CLI 실행(PGID 프로세스 그룹 격리·회수, stdout 1MiB / stderr 64KiB 상한, 타임아웃, 스트림 사용량·파일 증거 수집)과 바이너리 탐색이 개별 경로에 섞여 있었다. |

## 2. 결정

### 2.1 `SupportedProvider` 정적 레지스트리와 와일드카드 금지

- **공유 등록부(2026-12-22, `#2587`).** DB, 정책, 서버가 함께 읽는 사실은 `server-rs/crates/af-policy/src/providers.rs`의 `provider_registry!`에 한 번만 적는다. `af-policy`는 세 층이 이미 의존하는 가장 낮은 크레이트이며 `af-protocol`이 `af_protocol::providers`로 다시 내보낸다. 새 크레이트와 새 의존성은 없다. `af-desk-db`의 이름 목록(`KNOWN_PROVIDER_IDS`, `TRANSIT_PROVIDER_IDS`, `CLI_AUTO_UPDATE_PROVIDERS`, `ACCOUNT_FAILOVER_PROVIDERS`)은 이 등록부에서 계산한다.
- 서버의 `SupportedProvider`와 등록부의 `ProviderId`는 `provider_id()`와 `from_provider_id()`로 서로 빠짐없이 대응한다. 한쪽에만 추가하면 컴파일되지 않는다.
- `server-rs/crates/af-desk-server/src/providers/mod.rs`는 `supported_providers!` 매크로로 닫힌 enum `SupportedProvider::{Claude, Codex, Agy, Grok}`(`grok`은 2026-12-29 `#4244`), 정적 슬라이스 `SupportedProvider::ALL`, 그리고 어댑터 위임 메서드(`descriptor`, `launch`, `probe_setup`, `discover_models`, `probe_quota`)를 동시 생성한다.
- `SupportedProvider::from_id(raw)`는 공식 ID와 명시적 별칭(`"claude-code"` → `Claude`, `"antigravity"` → `Agy`)만 허용하고 그 외 모든 입력(`"gemini"`, `"cursor"`, `"unknown"` 등)에 대해 `Err(ProviderError::Unsupported)`로 즉시 실패(Fail-Fast)한다.
- `providers` 모듈 전체에 `#![deny(clippy::wildcard_enum_match_arm)]`를 적용해 `cargo clippy` 단계에서 enum `_ =>` 와일드카드 매칭을 차단하고, 매크로 위임이나 명시적 비-와일드카드 `match`의 누락 팔은 `rustc`(`E0004`)가 컴파일 타임에 차단한다.

### 2.2 `ProviderDescriptor` (NO `Default`)

- 각 어댑터는 `ProviderAdapter::DESCRIPTOR: ProviderDescriptor` 정적 상수를 제공해야 하며, `ProviderDescriptor`와 모든 하위 구조체는 `Default`를 구현하지 않는다.
- 새 프로바이더 추가 시 아래 필수 항목을 하나라도 누락하면 `rustc` 컴파일 에러(`E0063`)가 발생한다.

| 필드 | 용도 |
| --- | --- |
| `id`, `aliases`, `binary_name`, `display_name` | 정규 ID, 허용 별칭, 실행 파일명, 사용자 표시명 |
| `setup: SetupSpec` | 온보딩 라벨·부제목, 설치 안내, 로그인 명령(`login_command`, `login_args`), `LoginVerification::{CliStatusCommand, DeferredToSession, NotRequired}`, 레거시 계정 별칭(`legacy_account_aliases`). 로그인이 없는 프로바이더는 `NotRequired`로 적고 `login_command`와 `login_args`를 비운다. 둘이 어긋나면 컴파일이 실패한다. 이 프로바이더는 설치만 되면 준비된 상태이고, 스냅샷의 `loginCommand`는 `null`이며, 로그인 명령 요청은 `400`이다 |
| `instructions: InstructionPolicy` | `InstructionChannel::{SystemPromptEveryTurn, FirstTurnPrompt, FirstTurnPromptWithResumeFallback}`, `handoff_on_resume` |
| `models: ModelPolicy` | `ModelRefreshPolicy::{BackgroundStale, ManualOnly}`, `reasoning_effort`, `visual_decision: VisualDecisionSupport::{EveryModel, ListedModels, Unsupported}` |
| `quota_refresh: QuotaRefreshPolicy` | `NotTracked` / `AutomaticProbe` / `ManualOnly` / `LastTurnObserved` |
| `limit_scope: LimitScope` | 한도 창의 범위. `Account`이거나, 모델 하나에만 걸리는 창의 ID와 모델 낱말을 적은 `AccountAndModel` |
| `min_usage_interval_secs` | 같은 계정의 사용량을 다시 조회하기까지의 최소 시간(초) |
| `cli_sync: Option<CliSyncSpec>` | 수동 CLI 동기화 대상(`user_dir`, `file_name`, `project_legacy_file`) 또는 `None` |
| `config_root: Option<ConfigRootSpec>` | 설정 파일 브라우저 루트(`dir`, `blocked_files`, `editable_files`, 정책이 쓰는 `write_root`) 또는 `None`. 보호할 설정 폴더는 `config_root.dir`과 `cli_sync.user_dir`을 합친 `settings_dirs()`다. `config_root.dir`은 점으로 시작하는 소문자 여러 단계 경로를 허용하고, `cli_sync.user_dir`은 소문자 한 단계 폴더만 허용한다. 로컬 LLM처럼 설정 폴더가 없으면 둘 다 `None`으로 둔다(`#2588`, `#5064`) |
| `login_store: Option<LoginStoreSpec>` | `config_root` 밖에 있는 로그인 저장 위치(`home_dirs`, `files`, `data_dirs`) 또는 `None`. `data_dirs`는 서버 데이터 폴더 아래에 이 프로바이더가 계정 자료를 두는 하위 폴더다. 여기 적은 폴더는 다른 계정의 대화에서 막는다. 빈 배열도 컴파일되므로, 새 하위 폴더에 계정 자료를 두면 반드시 적는다. 이 값이 있으면 보호 목록을 만들 때 이 폴더와 `account_env.profile_dir` 환경 변수가 가리키는 폴더의 링크를 풀지 않고 이름으로 막는다. 로그인 파일 보호는 `credential_files()`, 폴더 보호는 `settings_dirs()`에 이 폴더를 더한 `private_home_dirs()`를 쓴다. DB의 봇 파일 단계는 서버가 `DeskDb::set_protected_login_dirs`로 넘긴 함수로 판정하고, 넘기지 않으면 거절한다(`#2588`) |
| `login_dir_rule: LoginDirRule` | 대화를 실행할 때 다른 계정의 로그인 폴더를 막는 방법(`#2757`). `Argv`는 CLI가 막는 규칙을 실행 인자로 받는 프로바이더가 고르고, 규칙을 넣는 함수를 준다. `ArgvWithWrapper`는 실행 인자와 함께 서버의 macOS 샌드박스로도 막는 프로바이더가 고른다. 그 안에서는 CLI가 자기 샌드박스를 켜지 못하므로 쓰기를 허용할 폴더도 함께 준다(`#4946`). `AcpSettings`는 ACP로 실행하며 서버가 설정 파일과 승인 응답으로 막는 프로바이더가 고른다. `NoFileTools`는 파일 도구가 없는 프로바이더만 고른다. 서버는 이 실행을 운영체제 샌드박스로 감싸지만 그 샌드박스는 macOS에만 있으므로, 파일 도구가 있는 프로바이더에는 쓰지 않는다 |
| `account_env: AccountEnvSpec` | 격리 프로필 디렉터리 환경 변수(`ProfileDirEnv`), 구독 실행 시 제거할 호스트 키(`subscription_env_removals`, `isolated_only_subscription_removals`), API 키 바인딩(`ApiKeyEnv`), 격리 구독 프로필 지원 여부 |
| `turn: TurnSpec` | 기동 타임아웃 정책(`StartupTimeout::{Standard, CodexAppServer}`), 출력 형식 `output: TurnOutput::{Stream(StreamDialect), AcpEvents}` |
| `capabilities: Capabilities` | `bot_routing`·`room_routing: BotRouting::{ResponseTags, DeskMcpTools}`, `read_only: ReadOnlySupport::{Native, Locked}`, `supports_session_continuation`, `auto_fallback`(지금은 하위 에이전트 자동 후보를 고르는 데만 쓴다), `af_coding_delegation`, `usage_mode`, `usage_tokens` 등. 전체 목록은 `providers/mod.rs`의 `struct Capabilities`가 정본이다 |
| `af_worker`, `isolation_args`, `unrecorded_worker`, `cli_update`, `skills` | `af` 작업자 인자, 격리 인자, 기록 없는 작업자 여부, CLI 갱신, 스킬 폴더. 정본은 `providers/mod.rs`의 `struct ProviderDescriptor`다 |

등록부 행(`ProviderRegistration`)도 `Default`가 없다. 아래 필드는 DB와 정책도 읽으므로 등록부에 두고, `ProviderDescriptor`는 같은 값을 가리킨다.

| 등록부 필드 | 뜻 |
| --- | --- |
| `id`, `aliases`, `display_name` | 정규 ID, 별칭, 표시명 |
| `bot_binding_harness` | `provider_bindings`에 저장하는 봇 연결 이름. 새 프로바이더는 `id`와 같은 값을 쓴다. 클라이언트가 스냅샷의 `id`를 그대로 보내기 때문이다. DB 제약 `provider_bindings_harness_chk`는 이름의 모양만 검사하므로 새 이름에 마이그레이션이 필요하지 않다 |
| `allowlist_enrollment` | `PredatesSeedRecord`는 채움 기록이 생기기 전부터 있던 프로바이더다. 새 프로바이더는 `FillOnce`를 쓴다(`CONTRACTS.md` §30.4) |
| `managed_local_cli` | 서버가 설치 상태와 갱신을 관리하는 로컬 CLI인지. 참이면 소유자의 자동 갱신 동의(`providers.cliAutoUpdate`)를 저장할 수 있다. 실제 자동 실행은 따로 `cli_update.opt_in_auto_update`가 막는다 |
| `stores_account_failover` | 예비 계정 설정을 저장하는 고정 필드가 있는지. 거짓이면 저장 요청을 거절한다 |
| `usage_mode`, `usage_tokens`, `limit_scope` | 토큰 합산과 한도 판단의 기준 |
| `in_default_review_pool`, `requires_review_opt_in` | 기본 리뷰 후보인지, 리뷰에 쓰려면 소유자 동의가 필요한지. 나머지 필드는 `providers.rs`의 `struct ProviderRegistration`이 정본이다 |

모델의 문맥 크기, 계열, 화면 판단 가능 여부는 프로바이더와 무관하므로 같은 파일의 `model_traits(model)` 표에 둔다. 표에 없는 모델은 모르는 값으로 남긴다.

### 2.3 행위 계약 5종과 6대 계약 대응

하나의 비대한 인터페이스로 인터페이스 분리 원칙(ISP)을 깨지 않기 위해 5개의 작은 trait을 조합한다. 아래는 핵심 모양만 보인다. 기본 구현이 있는 메서드와 상수는 `providers/mod.rs`에 있다.

```rust
pub trait PermissionMapping {
    type Plan;
    fn permission_plan(&self, permission: ResolvedPermission) -> Self::Plan;
}
pub trait TurnLauncher {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport;
}
pub trait SetupProbe {
    fn probe(&self, env: &SetupProbeEnv) -> impl Future<Output = SetupCheck> + Send;
}
pub trait ModelDiscoverer {
    fn discover(&self, ctx: &DiscoveryContext<'_>) -> impl Future<Output = Result<Vec<Value>, String>> + Send;
}
pub trait QuotaProbe {
    fn probe_quota(
        &self,
        data_dir: &Path,
        home: &Path,
        env_path: Option<&str>,
        account: Option<&Value>,
    ) -> impl Future<Output = Option<Vec<CliRateLimitWindow>>> + Send;
}
pub trait ProviderAdapter:
    PermissionMapping + TurnLauncher + SetupProbe + ModelDiscoverer + QuotaProbe
{
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport;
    const DESCRIPTOR: ProviderDescriptor;
}
```

6대 불변 계약의 컴파일·타입 강제 매핑은 다음과 같다.

1. **지침 주입(`EffectiveInstructions` · `TurnInstructions`)**: 호출부가 `EffectiveInstructions::load` → `TurnInstructions::compose`로만 `TurnRequest.instructions`를 구성하며 DB 원문을 변형하지 않는다. `InstructionChannel`이 매 턴(`--append-system-prompt`)·첫 턴(`FirstTurnPrompt`)·재개 폴백(`fallback_prompt`) 전달 방식을 결정한다.
2. **권한 정책(`ResolvedPermission`)**: 세션은 `ResolvedPermission::from_session_policy*`, 봇은 `resolve_bot_turn_permission`(ADR-0024)으로 권한을 정하고, 각 어댑터의 `PermissionMapping::permission_plan`이 `TurnPermissionPolicy` 6종을 전부 매치해 사후 인자 패치를 제거한다.
3. **무인 비-`full` 가드**: `ResolvedPermission::rejects_interactive_prompts()`를 통해 Claude(`--permission-mode dontAsk`), Codex(`approval_policy="never"`를 프롬프트 앞 위치에 배치), AGY(비대화식 ACP 거절), Grok(ACP, 거부 규칙과 `reject_once`. ACP에서는 CLI가 `dontAsk`를 무시한다)으로 원천 인코딩한다.
4. **턴 수명·PGID 회수**: `drivers::run_turn`이 `TurnTransport`에 따라 `drivers::run_one_shot`(PGID 격리·회수 `ProcessGroupGuard`, 1MiB/64KiB 상한, 기동 타임아웃) 또는 `run_agy_acp_turn`으로 라우팅한다.
5. **수동 CLI 동기화**: `agent_instructions.rs`가 `SupportedProvider::from_id` + `descriptor().cli_sync`만 조회하여 전역 전용 동기화·심볼릭 링크 차단·`.bak-<ts>` 백업을 수행한다.
6. **메타·진단 일관성**: `all_provider_dtos`(`/api/snapshot`), `setup_status::run_all_checks`(`/api/setup/status`), `model_discovery.rs`, `routes_batch*`가 모두 `SupportedProvider::ALL`과 `DESCRIPTOR`를 단일 출처로 읽는다. `#5328`(2027-01-03)부터 `setup_status::run_cli_command`도 `SupportedProvider::ALL` 서술자의 `account_env.subscription_removals(false)`를 문자열 분기 없이 일괄 제거해 API 키 환경 오염을 막고(서버가 상속한 호스트 기본 홈 env는 기본 로그인·세션과 일치하도록 유지), `is_setup_ready`는 `disabled_providers`를 제외하며, `GrokAdapter::probe`는 `grok whoami --format json` 파싱 및 `api_key_auth` 거부를 수행하고 `setup_status_broken_tests.rs`는 `SupportedProvider::ALL` 4종 전체를 검증한다.

### 2.4 `TurnTransport`와 공통 `drivers` 엔진

- `TurnLauncher::launch`는 `TurnTransport::OneShotCli { spawn, dialect, startup_timeout, interactive_control }` 또는 `TurnTransport::AcpSession { spawn, plan }`만 반환한다.
- **직접 HTTP 전송 (2026-12-15, `#1386`·`#1394`, 구현 `#2420`).** 전송 종류에 공급사 공개 HTTPS API를 직접 부르는 직접 HTTP를 더했다. `CONTRACTS.md` §26.6의 직접 API 런타임 3종(`anthropic-messages`, `openai-responses`, `google-generate-content`)이 쓰며, 정책 판정은 §30의 `effective_policy`가 모델 호출 시작마다 맡는다. `TurnTransport`의 변형이 아니라 별도 경로 `server-rs/crates/af-desk-server/src/direct_api/`로 두고, 서버 프로세스 안의 TLS 클라이언트(`reqwest`, 리디렉션과 재시도 0건)로 부른다. `SupportedProvider::ALL`에는 넣지 않는다.
- **직접 API 개방 조건 (`#2358`).** 승인된 계약(`#2418`), 비용 예약·정산(`#2419`), 호출별 어댑터 통제와 루프백 거절 시험(`#2420`), 런타임별 활성화 검증(`#2421`) 순서로 구현했다. 표지가 열리는 조건은 `ADR-0027` §2.4와 `CONTRACTS.md` §28이 정한다.
- 공통 바이너리 탐색(`ProviderCli::resolve`), 프롬프트 프레이밍(`frame_prompt`), 계정 환경 바인딩(`resolve_account_env_for_spec`, `bind_api_key_env_for_spec`), 스트림 사용량·파일 증거 수집(`StreamingUsageTracker`), PGID 회수(`reap_child_process_group`, `ProcessGroupGuard`)는 `providers/drivers.rs`에 모은다.

### 2.5 `/api/snapshot` `providers[]`와 `SetupCheck` 확장 (하위 호환)

- `/api/snapshot`은 최상위에 `providers: Vec<ProviderDescriptorDto>`를 `SupportedProvider::ALL` 순서로 무조건 방출하며, 기존 `runner.providers` 필드도 하위 호환을 위해 유지한다.
- 각 `ProviderDescriptorDto`는 camelCase로 `id`, `displayName`, `aliases`, `enabled`, `setupLabel`, `setupSubtitle`, `loginCommand`, `loginDeferredToSession`, `manualRefreshOnly`, `modelRefresh`(`"background"` | `"manual"`), `capabilities`(`reasoningEffort`, `routingTools`, `autoFallback`, `afCodingDelegation` 등), `cliSyncSupported`, `cliSyncPath`, `configRoot`를 포함한다. `#2587`에서 더한 필드의 이름과 뜻은 `CONTRACTS.md` §28.1이 정한다.
- `SetupCheck`는 `login_deferred_to_session: bool`(`#[serde(default)]`)을 추가해 온보딩 UI가 `"세션 시작 시 확인"` 상태를 문자열 비교 없이 판별하도록 한다.

### 2.6 GPUI 렌더링 원칙

- GPUI 클라이언트는 `experiments/desk-gpui/crates/desk-protocol`의 `Snapshot.providers`와 `SetupCheck.login_deferred_to_session`을 단일 진실 공급원으로 소비한다(`theme.rs`·`ui_components.rs`의 디자인 시스템 SSOT 준수, ADR-0008).
- GPUI 측에 프로바이더 ID, 표시명, 설정 루트, 동기화 경로, 로그인 지연 여부를 별도 하드코딩하지 않는다.

### 2.7 레거시 ID(`gemini`, `cursor`) 처리 경계

Choice A(공식 런타임 Fail-Fast + 최소 격리 호환 경계)를 채택한다.

- **공식 런타임 Fail-Fast**: `SupportedProvider`와 `SupportedProvider::from_id()`는 등록된 프로바이더와 별칭만 허용한다. 일반 세션(`session_runner.rs`), 셋업 진단(`setup_status.rs`), 모델 탐색(`model_discovery.rs`), CLI 동기화(`agent_instructions.rs`), 설정 루트 탐색(`network_mobile_config.rs`), 스냅샷 `providers[]`, `qa_summary_turn.rs`는 모두 `SupportedProvider`로 즉시 실패한다.
- **대화를 만들 때도 같은 등록부로 판정한다 (2026-12-23, `#2587`)**: 새 대화, 갈라 쓰기, 곁가지 대화, 자동화가 만드는 대화, 대화의 프로바이더 바꾸기는 `af-desk-db`의 `is_registered_provider_id`로 판정한다. 등록되지 않은 ID는 `400 unknown_provider`이고 대화가 생기지 않는다. 설정에 저장된 은퇴한 기본값은 지우지 않고 건너뛴다. 이미 저장된 대화는 읽고 이름을 바꾸고 등록된 프로바이더로 옮길 수 있다.
- **명시적 격리 호환 경계**: 기존 DB 설정 마이그레이션·이력 조회(`af-desk-db-base/src/settings.rs`의 `KNOWN_PROVIDER_IDS`, `read.rs`), `/api/providers*` GET/PATCH의 비활성화 토글(`is_known_provider_id`), `desk-protocol/src/mcp_marketplace.rs`의 `McpMarketplaceProviderTarget`(모르는 이름도 문자열로 보존), 그리고 `bot_chat_runner.rs` 내부의 `LegacySubagentHarness::{Gemini, Cursor}` 및 `legacy_readonly_subagent_invocation` 헬퍼(읽기 전용 `--approval-mode plan --sandbox` / `--mode plan` 전용)만 최소 격리 경계로 유지해 기존 회귀 테스트를 단언 약화 없이 보존한다. 레거시 코드는 `providers/` 모듈 내부로 섞지 않는다.

### 2.8 어댑터 밖 이름 비교는 줄어들기만 한다 (2026-12-22, `#2587`)

- `af-adr-lint`의 `provider-name-shrink-only` 규칙은 등록부에서 ID, 별칭, enum 변형 이름을 읽는다. 서버, 웹, Mac, Android, iOS 제품 코드에서 이 이름을 값으로 쓴 횟수를 파일마다 센다. 새 프로바이더를 등록하면 규칙을 고치지 않아도 그 이름까지 검사한다.
- 지금 있는 횟수는 `tools/provider-name-branch-pending.txt`에 `<경로> <횟수>`로 적는다. 횟수가 늘거나 새 파일이 생기면 실패한다. 횟수가 줄었는데 목록을 줄이지 않아도 실패한다. 목록은 줄이기만 하며, 파일 이름을 바꾼 때만 같은 횟수를 새 경로로 옮길 수 있다.
- 검사하지 않는 곳은 등록부, 서버 어댑터(`server-rs/crates/af-desk-server/src/` 아래에서 경로 조각이 `<ID>`이거나 `<ID>_`로 시작하는 파일), 시험 코드, 생성된 계약이다. `providers/mod.rs`와 `providers/drivers.rs` 같은 공용 코드는 검사한다.
- 이 규칙은 이름을 센다. 문자열을 이어 붙여 만든 이름, 앞글자만 비교하는 코드, 은퇴한 ID(`gemini`, `cursor`)는 잡지 못한다. 줄어든 목록은 `af-adr-lint --print-provider-name-pending`으로 뽑는다.
- 출력 형식(`TurnOutput`, `StreamDialect`)은 출력 해석에만 쓴다. 권한 플래그와 실행 인자는 출력 형식으로 고르지 않는다. 형식이 같은 새 프로바이더가 다른 CLI의 권한 우회 플래그를 물려받지 않아야 한다(`fourth_provider_e2e.rs`, `af-arch-lint`의 `agy-forbidden-flags`).

#### 세션 질문 카드 (#5001)

- 제공자가 질문을 직접 보내면 기존 제어 채널을 쓴다. 직접 보낼 수 없는 어댑터는 `ProviderAdapter::QUESTION_MCP`에 ACP 전송을 지정한다. 실측을 통과한 어댑터만 `interactive_question`을 연다.
- `providers/question_mcp.rs`가 Class B 도구 하나를 시도별로 제공한다. `AFDESK_B_OFF=1` 또는 `AF_B_OFF=1`이면 도구와 해당 기능 표시를 함께 끈다. 직접 질문하는 제공자의 기능은 유지한다. 실행 권한, 샌드박스, 답변 권한, 질문 저장과 만료는 Class A다.
- **Unship** 제공자가 직접 질문하고 답을 받으며 중단 후 열린 카드가 0개임을 확인하면 해당 선언을 지운다. 마지막 선언을 지울 때 소유자 확인 후 도구 모듈과 전송 배선을 함께 제거한다.

#### 대화 기록 분리 (#5010)

- `history_hide`가 열린 제공자 중 `isolated_history`가 참이면 새 대화를 만들 때부터 분리한다. 이미 분리한 대화에는 보관 명령을 보내지 않는다. 계정 선택과 승인 정책은 기존 경로가 맡는다.
- **Class B 삭제 조건**. `agy`가 로그인과 재개를 유지하는 공식 숨김 기능을 제공하고 기본 목록에서 비노출을 확인하면 `prepare_auto_history_home`과 호출 분기를 제거한다. 기존 분리 폴더의 재개 경로를 먼저 보존한다. `AFDESK_B_OFF=1` 또는 `AF_B_OFF=1`은 일반 대화의 추가 분리와 기능 표시만 끈다. 승인·샌드박스·계정 전용 폴더는 유지한다.

### 2.9 닫힌 능력은 이슈 번호와 함께만 둔다 (2027-01-01, `#5018`)

모든 프로바이더에서 모든 기능이 똑같이 동작해야 한다(소유자 지시, `#5019`). 닫힌 칸은 허용된 차이가 아니라 할 일이다.

- **개별 팀원 정지(`#5016`)**. Grok은 `CONTRACTS.md` §33.1에 따라 현재 ACP 연결의 지원을 확인한 뒤 리더의 직속 팀원만 제어한다. `2.0.31`에서 팀원 취소와 별개인 셸 정지에 `taskId`가 필요한 것을 확인했다. `agy 1.6.7`은 `subagent/cancel`, `session/subagent/cancel`, `_x.ai/subagent/cancel`, `_google/subagent/cancel`에 모두 `-32601`을 반환했다. `/swarm` 기록은 관찰에만 쓰며 `subagent_stop`은 닫아 둔다. 개별 취소를 표준 ACP가 제공하면 연결별 확장 메서드 확인과 응답 변환(Class B)을 교체하고 공통 권한·실행 세대 검사는 유지한다.
- **닫힌 칸 검사**: 닫힌 칸은 `tools/provider-capability-gaps.txt`에 `<프로바이더> <능력> #<이슈>`로 적는다. 시험 `every_closed_capability_of_every_registered_provider_names_an_issue`(`server-rs/crates/af-desk-server/src/providers/capability_gaps.rs`)가 `SupportedProvider::ALL`을 돌며 실제 값과 맞춰 본다. 목록에 없는 닫힌 칸, 열렸는데 남은 줄, 두 번 적은 줄, 형식이나 번호가 틀린 줄이 있으면 실패한다.
- **열린 칸 연결 검사 (`#5079`)**: 같은 시험이 `all_registered_capability_wiring_problems`로 `SupportedProvider::ALL` 각 어댑터의 열린(`true`/지원 선언) 기능에 실제 연결이 있는지도 네트워크·모델 호출 없이 확인한다. 모든 능력은 `ProviderCapabilityKey` 열거형(`CAPABILITY_COUNT`)으로 단일 구조 분해되며 `CapabilityVerification::{Checked, Partial(reason), Unverifiable(reason)}` 분류를 컴파일 타임에 강제한다(필드 추가 시 컴파일이 깨져 결정을 강제하며 `_`로 뺀 것은 리뷰에서 본다). 검사는 `ProviderAdapter` 트레이트 메서드(`checked_launch`, `launch`, `build_login_command_payload`, `format_headless_worker_args`, `probe_account_identity`, `logout_account_for_route`)와 설명자 필드(`cli_memory.turn_off`, `team.records`, `af_worker`, `hooks.sources`, `skills`, `cli_update`, `cli_sync`, `config_root`, `TODO_TRACKING_CAPABILITY`, `QUESTION_MCP`, `ORCHESTRATION_TRANSPORT`) 및 `AcpTurnPlan::allows_interactive_prompts`·`AcpDialect::allows_interactive_questions`만 쓰며 `StreamDialect` 대리 분기나 프로바이더 이름 분기를 쓰지 않는다.
- 가짜 어댑터 `FakeUnwiredAdapter`·`FakeConflictAdapter`가 구현 없이 열린 값을 선언하면 실패하는지는 `server-rs/crates/af-desk-server/tests/fourth_provider/missing_features.rs`의 `fake_unwired_open_capabilities_fail_wiring_check_while_real_providers_pass`가 확인한다.

정적 연결만 확인하고 런타임·원격·모델 동작은 기계로 확인하지 못하는 열린 칸은 `capability_gaps::PARTIAL_OPEN_CAPABILITIES`에 분리한다.

| 부분 검사 열린 칸 | 정적 검사의 한계 |
| --- | --- |
| `auto_fallback` | `auto_fallback_priority` 설정만 정적으로 확인하며 한도 초과 시 실제 전환은 런타임 통합 실행이 필요하다 |
| `text_only_one_shot` | `NoTools`·`UnattendedReject` 턴 인자가 `FullBypass`와 다르고 상호작용 채널을 열지 않는지만 정적으로 확인하며 실제 CLI가 도구를 쓰지 않는지는 런타임 실행이 필요하다 |
| `display_text` | `display_only_text.effort`가 비어 있지 않거나 `text_only_one_shot`인지만 정적으로 확인하며 실제 짧은 글 무도구 실행은 런타임 확인이 필요하다 |
| `live_todo_stream` | 할 일 추적 메타데이터만 정적으로 확인하며 실제 진행 항목 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다 |
| `live_subagent_stream` | `team.records` 연결만 정적으로 확인하며 실제 하위 작업자 스트림 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다 |
| `interactive_question` | 직접 질문 제어 채널 또는 시도별 MCP 설정을 정적으로 확인하며 질문 이벤트 왕복은 CLI·ACP 런타임 실행이 필요하다 |
| `subagents` | `team.records` 연결만 정적으로 확인하며 실제 하위 작업자 생성·종료는 CLI·ACP 런타임 실행이 필요하다 |
| `subagent_stop` | `subagents`·`team.records`·제어 채널 연결만 정적으로 확인하며 실제 중단 신호 처리 동작은 CLI 런타임 실행이 필요하다 |
| `history_hide` | `AppServerJsonRpc` 보관 또는 `AcpStdio` 분리 저장과 재개 선언을 확인한다. 실제 목록과 재개는 CLI 실행이 필요하다 |
| `hooks` | `hooks.sources`가 비어 있지 않고 보호 가능한 경로인지만 정적으로 확인하며 실제 훅 로드·실행은 런타임 확인이 필요하다 |
| `skill_switches` | `skills.override_store` 선언만 정적으로 확인하며 실제 설정 파일 쓰기·토글 반영은 런타임 실행이 필요하다 |
| `cli_memory` | `AutoSaves`는 `turn_off`의 `TurnTransport` 실제 변경과 `drops_resume` 거절을 확인하지만 `NeverSaves`는 선언만 믿는다 |
| `identity_verification` | 바이너리 없는 격리 환경에서 기본 미구현 반환과 다른지만 확인하며 실제 계정 신원 확인은 외부 CLI·로그인이 필요하다 |
| `individual_logout` | 바이너리 없는 격리 프로필에서 기본 미구현 반환과 다른지만 확인하며 임의 `Unsupported` 문구나 실제 로그아웃 성공은 외부 CLI·로그인이 필요하다 |
| `latest_version_check` | 설치 방식과 `version_source` 설정만 정적으로 확인하며 원격 릴리스·레지스트리 응답은 네트워크 없이 확인하지 못한다 |
| `visual_decision` | `images`와 `VisualDecisionSupport` 조합만 정적으로 확인하며 실제 화면 판독은 모델 호출이 필요하다 |
| `quota_refresh` | `min_usage_interval_secs` 설정만 정적으로 확인하며 실제 한도 창 조회는 외부 CLI나 원격 응답이 필요하다 |
| `cli_sync` | `cli_sync` 경로와 파일 이름 모양만 정적으로 확인하며 실제 동기화 쓰기·권한은 런타임 확인이 필요하다 |
| `config_root` | `config_root` 경로가 보호 가능한 모양인지만 정적으로 확인하며 실제 파일 탐색·편집은 런타임 확인이 필요하다 |
| `skills.user_dir` | `skills.user_dir` 상대 경로 모양만 정적으로 확인하며 실제 스킬 폴더 읽기는 CLI 런타임 확인이 필요하다 |
| `skills.project_dir` | `skills.project_dir` 상대 경로 모양만 정적으로 확인하며 실제 스킬 폴더 읽기는 CLI 런타임 확인이 필요하다 |
| `skills.subagent_dir` | `skills.subagent_dir` 상대 경로와 확장자 모양만 정적으로 확인하며 실제 하위 작업자 파일 읽기는 CLI 런타임 확인이 필요하다 |

정적 연결만으로 가짜 `true`를 구분하지 못하는 열린 칸은 `capability_gaps::UNVERIFIABLE_OPEN_CAPABILITIES`에 분리해 사람이 확인한다.

| 미검증 열린 칸 | 기계로 확인하지 못하는 까닭 |
| --- | --- |
| `per_account_usage_source` | 계정별 사용량 조회는 외부 CLI 실행이나 원격 응답을 해석하므로 네트워크와 바이너리 없이 기본 None 반환과 구분하지 못한다 |
| `reports_compaction` | 압축 알림 방출 여부는 실제 CLI 스트림·런타임이 만드는 이벤트를 받아야 확인한다 |

- 이 시험은 `-p af-desk-providers --lib`에 들어 있어 `tools/check-adr-ci.sh` Stage 10에서 돈다. 어댑터, 공용 능력 정의, 목록 가운데 하나만 바뀌어도 `tools/dev-check.py changed`가 이 시험을 고른다(`CAPABILITY_GAP_INPUTS`).
- 새 프로바이더를 등록하면 시험을 고치지 않아도 그 프로바이더까지 검사한다. `ProviderDescriptor`, `Capabilities`, `ModelPolicy`, `InstructionPolicy`, `SkillSpec`, `ProviderAccountCapabilities`, `TodoTrackingCapability`에 필드를 더하면 이 시험이 컴파일되지 않는다. 그때 기능인지 성질인지 정한다.
- 칸을 여는 PR은 어댑터 값을 바꾸고 목록에서 그 줄을 뺀다.

| 능력 | 닫힘의 뜻 |
| --- | --- |
| 참·거짓 값(`images`, `hooks`, 계정 능력 등) | `false` |
| `text_only_one_shot` | `false`. 답 글을 해석해 쓰는 짧은 호출(후속 제안, 인수인계 요약, QA 요약)을 부르지 못한다 |
| `display_text` | `text_only_one_shot`이 `false`이고 `display_only_text`도 `None`이다. 화면에 보일 짧은 글(대화 제목, 알림 요약, 개인 초안)도 만들지 못한다(`ADR-0028` §2.7) |
| `forbids_supervised_mutating_mcp` | `true`. 승인을 물을 수 없어 쓰는 MCP를 막은 상태다. 막는 규칙은 승인이 될 때까지 그대로 둔다 |
| `room_routing` | `DeskMcpTools`가 아니다. 꼬리표 방식에는 방의 지난 글을 찾는 도구가 없다 |
| `live_todo_stream`, `live_subagent_stream` | `Unsupported` |
| `auto_edit_tool_approval` | `false`. 자동 편집(`WorkspaceAutoEdit`) 중 위험 도구나 작업 폴더 밖 작업을 승인 카드로 묻는 기능이다. `live_tool_approval`이 전제이며 `claude`·`agy`·`grok`은 열려 있고 `codex`는 `codex app-server` 대기(`#4996`)로 닫혀 있다 |
| `mcp_sse` | `Unsupported`. 서버가 SSE를 바꿔 주는 `ServerRelay`는 열린 값이다. 공개 응답 `capabilities.mcpSse`는 `Native`일 때만 `true`라 이 목록과 다를 수 있다(`#5011`) |
| `cli_memory` | `Unknown`. 휴대폰에서 받은 글을 그 프로바이더에 보내지 않는다 |
| `visual_decision` | `EveryModel`이 아니다. 일부 모델만 되는 `ListedModels`도 닫힌 칸이다 |
| `quota_refresh` | `NotTracked`만 닫힌 값이다. `LastTurnObserved`는 마지막 턴에서 받은 한도와 시각을 보인다. `ManualOnly`는 사용자가 요청할 때만 조회한다. agy는 300초, Grok은 60초 간격을 지킨다(`ADR-0028` T5, `#5009`) |
| `per_account_usage_source` | 등록 계정에 귀속을 확인할 수 없으면 닫는다. agy는 호스트 사용량에 등록 계정을 식별할 값이 없어 닫아 둔다(`#5009`) |
| `reports_compaction` | `false`. agy는 CLI 알림이 없어 추정을 "추정"이라고 표시한다(`#5008`). 그때 참·거짓을 "CLI가 알림", "추정이라고 표시함", "없음" 세 값으로 바꾸고 "없음"만 닫힌 값으로 본다. 추정만으로 `true`를 쓰지 않는다. `response_style_delivery`가 `true`를 믿고 응답 방식을 다시 보내지 않기 때문이다 |
| `cli_sync`, `skills.user_dir`, `skills.project_dir`, `skills.subagent_dir` | `None` |
| `config_root` | `None`. 앱에서 설정 파일을 보거나 고치지 못한다 |
| `skills_mcp` | 선택형 스킬 조회가 꺼져 있거나 전송 방식이 `Host`다. 결과 제출과 별도로 판정한다 |
| `session_work_tools_mcp`, `todo_scoped_mcp` | 세션별 작업 도구, 할 일 도구를 MCP로 붙이지 못한다 |

**한도 조회와 제거 조건(`#5009`).** 계정 행, 조직, 인증 세대 확인과 무효화는 Class A다. Claude의 `LastTurnObserved`는 대화에서 받은 창을 사용한다. 새 작업 추천의 실시간 조회 대상으로 쓰지 않는다. Grok의 수동 조회 어댑터는 Class B다. `AFDESK_B_OFF=1`이면 `usage`를 실행하지 않는다. 공식 읽기 전용 명령이 인증을 갱신하지 않고 계정과 조직을 한도와 함께 반환하면 전후 `whoami` 대조와 보완 해석기를 제거한다. 그때까지 모델 목록도 수동으로만 갱신한다.

아래 값은 기능이 아니라 성질이라 목록에 넣지 않는다.

| 뺀 값 | 까닭 |
| --- | --- |
| `bot_routing` | 1:1 봇의 결정을 받는 방법이다. 두 방법 모두 답과 위임을 전달한다 |
| `auto_fallback_priority` | 후보의 순서다. 후보가 되는지는 `auto_fallback`으로 본다 |
| `supports_isolated_bot_resume` | 봇의 문맥을 잇는 방법이다. 닫힌 쪽은 대화를 다시 넣는다(`ADR-0015`) |
| `read_only` | `Locked`는 실행 중에 확인하고 여는 잠금이다. 정적 값만으로는 닫혔는지 모른다 |
| `usage_mode`, `usage_tokens`, `limit_scope`, `min_usage_interval_secs` | 사용량을 세고 조회하는 방식이다 |
| `opt_in_auto_update` | 공식 근거와 실측 뒤에만 여는 안전 스위치다(`CONTRACTS.md` §32.4). 지금은 모든 프로바이더가 꺼져 있다 |
| `models.refresh` | 모델 목록을 다시 읽는 때다. agy의 `ManualOnly`는 자동 호출을 줄이는 약관 경계다(`ADR-0028` T5). 사용자가 누르면 목록을 읽는다 |
| `native_availability`, `capture_kind`, `can_disable_native` | CLI가 만드는 할 일의 모양이다. 화면에 보이는지는 `live_todo_stream`으로 본다 |
| `subagent_format`, `override_store`, `af_worker`, `cli_update` | 각각 `skills.subagent_dir`, `skill_switches`, `af_coding_delegation`, `latest_version_check`를 구현하는 값이다 |
| `extra_user_dirs`, `user_command_dirs`, `project_command_dirs` | 그 CLI가 더 읽는 폴더의 위치다 |
| `display_only_text` | `text_only_one_shot`을 구현하는 값이다(화면 표시 전용 짧은 글의 추론 강도). 닫힘 여부는 `text_only_one_shot`으로 본다 |
| `teammate_approval_limit` | CLI가 팀원의 승인을 기다리는 시간이다. 승인 기능이 있는지를 뜻하지 않는다. 값이 없으면 Desk의 승인 기한만 쓴다(`#5056`) |
| `boxing_decision` | `visual_decision`의 게임 연속 동작 도구 방식이다. 닫힘 여부는 `visual_decision`으로 본다(`#5005`) |
| `config_dir_override` | `--gemini-dir`을 더한 팀 실행 1회(`docs/adr/0041-representative-pm-autonomous-orchestration.md:111`)와 같은 폴더 이어 하기 구현(`server-rs/crates/af-desk-server/src/agy_acp.rs:6075-6119`)은 있으나(기본 OS 키체인 로그인은 이번 조사에서 미재측정, `[미확인]`), `agy 1.6.7`에서 이 값을 열면 ① 승인·격리 턴(`server-rs/crates/af-desk-server/src/agy_acp.rs:6301-6328`)이 이미 `--gemini-dir`·`--app-data-dir`을 서버 격리 홈(`agy-gated`)으로 점유해 사용자 설정 폴더와 충돌하고, ② `agy mcp list`·`agy conversations list` 하위 명령은 `--gemini-dir`을 exit `1`로 거부하며(최상위 `agy --gemini-dir … --version`은 exit `2` 거부), ③ `AGY_HOME` 무시 및 `--app-data-dir` 절대 경로 거부(`-32603`)가 남는다(`#5091`). 상위 CLI가 격리 홈·하위 명령과 충돌 없는 설정 분리를 지원할 때까지 `agy`는 `config_dir_override: false`를 유지한다 |
| `handoff_on_resume`, `sdk_required`, 그 밖의 이름·로그인·격리·전송 값 | CLI를 다루는 방법을 적은 값이다 |

`OfficialVersionSource::CliCheckJson { argv }`(`#5014`)는 공식 공개 HTTP 릴리스 API 대신 CLI 자체의 `--check --json` 명령이 채널별 `latestVersion`을 반환할 때 사용한다. 시간 초과·비정상 종료·손상 JSON·누락 필드는 항상 `Unavailable`과 `new_version_available: None`으로 닫는다.

- **못 잡는 것.**
  - 값은 열려 있는데 실제 CLI·원격 프로토콜·모델 호출 없이는 알 수 없는 동작(`PARTIAL_OPEN_CAPABILITIES`, `UNVERIFIABLE_OPEN_CAPABILITIES`). 부록 A의 17단계로 실제 CLI에서 확인한다.
  - `ProviderAdapter`에서 기본값이 있는 상수(`RUNTIME_SAFE_ARGS` 등). 새 상수를 더해도 이 시험은 컴파일된다. 기능을 뜻하는 상수를 더하면 `capability_states_from_parts`에도 손으로 더한다.
  - `capability_gaps.rs`에서 `필드: _`로 뺀 필드. 기능을 이렇게 빼도 시험은 통과한다. 리뷰에서 위의 "뺀 값" 표와 대조한다.
  - 열려 있던 칸을 닫으면서 이슈 번호를 적는 일. 번호가 맞는지, 그 이슈가 열려 있는지도 확인하지 않는다. 리뷰에서 본다.
- **끄는 법.** 제품 코드는 목록을 읽지 않는다. 한 번만 건너뛰려면 시험 명령 끝에 `-- --skip capability_gaps`를 붙인다. 건너뛴 실행은 통과 근거가 아니다.
- **지울 조건.** 프로바이더별 기능 값이 없어질 때 목록, `capability_gaps.rs`, `fourth_provider/missing_features.rs`의 시험 하나, `dev-check.py`의 `CAPABILITY_GAP_*`, 이 절을 함께 지운다. 목록이 비어도 시험은 남긴다. 앞으로 들어올 프로바이더의 빈칸을 막는 것이 목적이기 때문이다.

### 계약·불변식

- **Class B `agy` MCP 입력 스키마 보정 경계 (`#5069`):** 프로바이더 이름 비교 없이 `agy_acp.rs` 어댑터 경계에서만 `mcp_schema_compat.rs`의 `McpHttpCompatProxy`·`--internal-mcp-compat-stdio-proxy`를 거쳐 `tools/list`의 `items` 누락 배열과 비-RE2 `pattern`·`patternProperties`를 보정한다(`AFDESK_B_OFF=1`·`AF_B_OFF=1`로 끔). `tools/call` 본문과 다른 프로바이더 스키마는 바꾸지 않는다. Unship 조건은 `ADR-0002` §2.3을 따른다.

- 호출부(`routes_batch*`, `session_runner.rs`, `room_runner.rs`, `setup_status.rs`, `model_discovery.rs`, `agent_instructions.rs`, `bot_chat_runner.rs` 공식 경로)에 프로바이더 ID 문자열 분기(`if id == "agy"` 등)를 두지 않는다.
- ADR-0012의 전역 전용 CLI 동기화, `.bak-<ts>`, 심볼릭 링크 차단, 권한 우선순위 체인, `read_only` 강제, 무인 비-`full` 보호 불변식을 유지한다.
- `af start --provider` 코딩 세션 위임 가능 여부는 `POST /api/af/start`의 `build_af_op_argv`가 `SupportedProvider::from_id` 및 `capabilities.af_coding_delegation`으로 `400` Fail-Fast 검증한다(기본 `false`, `Claude`/`Codex`만 `true`, `CONTRACTS.md` 기준). 반면 다중 프로바이더 워크플로 스텝(`resolve_workflow_step_invocation`)은 각 스텝에서 전체 `SupportedProvider`를 계속 사용할 수 있다.
- ADR-0001에 따라 일반 `//`·`/* */` 주석을 추가하지 않고 `///` rustdoc과 자기 서술적 타입으로 의도를 표현한다.

## 3. 결과

- **장점**: 신규 프로바이더 추가 시 누락 가능한 분기는 `rustc`의 구조체 필드·trait 구현·exhaustive `match` 검사(`E0063`, `E0277`, `E0004`)와 `clippy`의 `#![deny(clippy::wildcard_enum_match_arm)]`로 빌드/린트 단계에서 즉시 차단된다. 공통 CLI 실행·PGID 회수·스트림 상한이 `drivers.rs`로 통합되어 중복과 버그 편차가 사라진다.
- **남는 위험**: 컴파일러와 Clippy는 필드·trait 메서드·enum 팔의 **존재**를 강제하지만, 생성된 CLI 플래그가 ADR-0012 정책 표와 일치하는지, 무인 요청이 즉시 거절되는지, 취소 시 PGID와 손자 프로세스 및 `active_turns`가 실제로 해제되는지 같은 **행위 정확성**은 강제하지 못한다. 이는 `tests/s8_bundle_4/provider_conformance.rs`의 `SupportedProvider::ALL` 전수 적합성 테스트로 보완한다.

## 4. 검토한 대안

1. **`Box<dyn ProviderAdapter>` 런타임 동적 디스패치**: 연관 타입(`PermissionMapping::Plan`)을 직접 반환하기 어렵고, `ProviderAdapter::DESCRIPTOR`를 정적 상수로 컴파일 타임 검증하거나 `SupportedProvider::ALL`을 제로 코스트 배열로 순회하는 이점을 잃는다.
2. **무작위 JS 플러그인 / 동적 매니페스트 로드**: 런타임에 임의 JS 모듈이나 JSON 플러그인을 읽어 프로바이더를 등록하면, 미검증 인자 조합·권한 승격(`--full-auto` 혼입)·PGID 회수 누락·ADR-0012 비대화식 거절 불변식을 컴파일러나 정적 적합성 테스트로 검증할 수 없어 보안·안정성 경계를 훼손한다. 따라서 서버 측 정적 레지스트리만 허용한다.
3. **문자열 ID 유지 + 린트만 추가**: 오타와 누락을 빌드 타임에 막지 못하고, 호출부마다 정규화·표시명·기능 플래그 변환을 반복해야 한다.
4. **`strum` 등 외부 파생 매크로 추가**: `supported_providers!` 매크로(`providers/mod.rs`)로 `SupportedProvider`, `ALL`, `ordinal`과 5종 어댑터 위임 메서드(`descriptor`, `launch`, `probe_setup`, `discover_models`, `probe_quota`)를 0 의존성으로 생성하고(`from_id`, `by_config_root`는 매크로 밖 `impl SupportedProvider`에 배치), 불필요한 외부 크레이트 의존성을 늘리지 않는다.
5. **`SupportedProvider`를 `desk-protocol` 공용 크레이트로 이동**: GPUI가 서버 내부 enum을 직접 의존하면 서버가 소유한 드라이버/실행 정책과 와이어 계약이 결합된다. GPUI는 `/api/snapshot`의 `ProviderDescriptorDto`만 소비하는 편이 결합도가 낮다.

## 부록 A. 새 프로바이더 추가 체크리스트

모델 이름이나 프로바이더 ID로 호출부에서 분기하지 않는다는 규칙(계약·불변식)은 아래 종료 훅, 서버 쪽 완료 검사, 스킬 참조 파일, 사용량 항목에도 똑같이 적용한다(`#2524`).

| 단계 | 작업 | 컴파일러/테스트 피드백 |
| --- | --- | --- |
| 1 | `server-rs/crates/af-policy/src/providers.rs`의 `provider_registry!`에 `Foo => ProviderRegistration { .. }`를, `server-rs/crates/af-desk-server/src/providers/mod.rs`의 `supported_providers!`에 `Foo => FooAdapter`를 추가 | 한쪽만 추가하면 `from_provider_id`·`provider_id`가 `rustc`(`E0004`, `E0599`)로 실패, 등록부 필드 누락은 `E0063` |
| 2 | `providers/foo.rs` 생성 및 `FooAdapter` + `ProviderAdapter::DESCRIPTOR` 정의 | 필수 필드 누락 시 `rustc` `E0063` (no `Default`), 상수 누락 시 `E0046` |
| 3 | `PermissionMapping`, `TurnLauncher`, `SetupProbe`, `ModelDiscoverer`, `QuotaProbe` 구현 | trait 미구현(`rustc` `E0277`), `TurnPermissionPolicy`/`ToolProfile` 누락(`rustc` `E0004`), `_ =>` 사용(`clippy::wildcard_enum_match_arm`) |
| 4 | 새 전송 방식이 필요하면 `TurnTransport` 변형 추가 및 `drivers::run_turn` 분기 연결 | `drivers::run_turn` 누락(`rustc` `E0004`) |
| 5 | `server-rs/crates/af-desk-server/tests/s8_bundle_4/provider_conformance.rs` 기대값 표 함수에 `SupportedProvider::Foo` 팔 추가 | 테스트 컴파일 실패(`rustc` `E0004`) |
| 6 | DB 이름 목록은 손대지 않는다. 등록부의 `allowlist_enrollment`를 `FillOnce`로 두면 다음 기동 때 허용 목록에 한 번 들어간다 | `install_without_a_seed_record_keeps_removals_and_only_fills_later_providers`(`server-rs/crates/af-desk-db/tests/provider_allowlist_seed.rs`) |
| 7 | `server-rs/crates/af-desk-server/tests/fixtures/snapshot_providers.golden.json` 갱신 | 적합성 테스트 ⑥ 및 `desk-protocol` 스냅샷 역직렬화 실패 |
| 8 | GPUI 확인(`experiments/desk-gpui`: `setup_view.rs`, `add_bot_modal`, `agent_config_pane.rs`, `mcp_marketplace.rs`, `bots_pane.rs`) | 별도 프로바이더 하드코딩 추가 **0건 목표** — `/api/snapshot` `providers[]` 소비 확인(아이콘이 필요할 때만 `icons.rs` 보완, UI 실측 검증 수행) |
| 9 | `af start` 위임 여부 검토 | 기본 `af_coding_delegation: false`(`POST /api/af/start`는 `false` 시 `400` 거부, 워크플로 스텝과는 분리). 활성화하려면 먼저 `design/SPEC/CONTRACTS.md` 개정 및 합의 필요 |
| 10 | 종료 훅 확인: 지원 여부, 설정 파일, 계속 시키는 형식, 오류 시 막는지 여부, 제한 시간(미지원이면 재시도 없이 미검증 종료) | 세 CLI 공통 훅 `tools/dev-stop-hook.sh`의 어댑터 추가, 스모크 시험 `tools/test-dev-stop-hook-smoke.sh`, 목록에서 빠지면 실패하는 `tools/local-verification/provider-parity.test.mjs`(`#2523`) |
| 11 | 서버 쪽 완료 검사 확인: 같은 세션에 다음 턴을 보낼 수 있는지, 취소와 정지(`host_boot_hold`·`project_paused`·일시 정지·새 사용자 메시지; `server-rs/crates/af-desk-server/src/completion_checks.rs:1226`은 `scope_paused: false` 고정이며 전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지한다)가 되는지 | 필수 필드 `Capabilities.supports_session_continuation`을 빠뜨리면 `rustc` `E0063`. `SupportedProvider::ALL`을 순회하는 시험은 `server-rs/crates/af-desk-server/tests/completion_checks_e2e.rs`(`#2526`) |
| 12 | 스킬 참조 파일 확인: 읽기 전용 폴더 접근(`extra_readable_dirs`), MCP 자원 읽기(`resources/read`), 둘 다 없을 때의 동작(`NoTools`·`UnattendedReject` 폴백 포함) | 기존 격리 시험 `three_providers_enforce_readonly_skills_dir_no_write_and_no_mcp_leak`(`server-rs/crates/af-desk-server/tests/skills_auto_loader_e2e.rs`), `provider_adapters_attach_stdio_skill_mcp_for_session_and_bot_and_block_af_worker_and_no_tools`(`server-rs/crates/af-desk-server/tests/skill_mcp_bridge_e2e.rs`), 참조 파일 공통 읽기 시험은 담당 `#2528` |
| 13 | 사용량 확인: `Capabilities.usage_mode`(`UsageMode`, `server-rs/crates/af-policy/src/providers.rs`) 지정 및 입력·출력·캐시 토큰 기록 여부(관측값이 없으면 `unknown`으로 기록) | 필드·분기 누락 시 `rustc` `E0063`·`E0004`, 새 분기가 `None`만 돌려주면 컴파일러와 아래 시험이 잡지 못하므로 새 프로바이더의 사용량 사례를 `usage_ledger_e2e.rs`와 `c37_usage_unknown_vs_zero_e2e.rs`에 직접 추가한다. 기존 시험 `n02_response_style_and_usage_unknown_vs_zero_contract_holds_for_all_official_providers`(`server-rs/crates/af-desk-server/tests/s8_bundle_2/provider_contract_n02_e2e.rs`), `parses_claude_codex_and_agy_cli_usage_snapshots`(`server-rs/crates/af-desk-server/tests/usage_ledger_e2e.rs`), `c58_unknown_vs_zero_and_codex_model_switch_real_tokens_across_providers`(`server-rs/crates/af-desk-server/tests/s8_bundle_2/c37_usage_unknown_vs_zero_e2e.rs`) |
| 14 | 배포 뒤 감시와 되돌리기 확인: 모델을 부르지 않으므로 추가 구현 0건이 목표다. 프로바이더나 모델 이름 분기가 없어야 한다 | 담당 `#2568`, `#2569`(`SupportedProvider::ALL`을 순회해 상태, INBOX, `gh` 인자가 같은지 보는 시험은 두 이슈에서 만든다) |
| 15 | 처음 보는 프로바이더 경로 확인 | 시험 전용 프로바이더 두 개(기능 `synthetic-provider`, 기본 꺼짐). `synthetic`은 로그인이 있고, `synthetic-local`은 로그인·요금·구독 한도·MCP·도구 호출이 없다. 시험 `server-rs/crates/af-desk-server/tests/fourth_provider_e2e.rs`가 등록, 스냅샷, 허용 목록, 첫 답변과 "없음" 표시를 확인한다. 다른 기능의 시험은 `server-rs/crates/af-desk-server/tests/fourth_provider/`에 파일 하나와 `mod.rs`의 `mod` 한 줄로 더한다. 새 `match` 자리가 생기면 이 기능을 켠 빌드가 먼저 실패한다 |
| 16 | 통과 기준 확인 | `cargo test -p af-desk-db`, `-p af-desk-server --lib`, `provider_conformance` ①~⑥, 기존 회귀 테스트, `cargo clippy -- -D warnings`, `sh tools/lint-diff.sh --staged` 전부 통과 |
| 17 | 닫힌 칸마다 이슈를 단다. 값이 열린 칸은 실제 CLI로 한 번씩 확인한다: 팀 실행(팀원 표시, 한 명만 멈추기, 전체 취소), 서버 재시작 뒤 이어 하기, 실시간 승인(허용과 거절), 사용량(팀원까지 더한 토큰과 남은 한도), 도구 없는 실행에서 도구가 실제로 막히는지, 추론 강도 목록이 비어 있지 않은지, 읽기 전용의 웹 검색, `read_only`가 `Locked`이면 잠금이 실제로 열리는지 | 닫힌 칸은 `every_closed_capability_of_every_registered_provider_names_an_issue`(`§2.9`)가 잡는다. 실제 CLI 확인은 자동 시험과 CI에 넣지 않는다. 소유자 승인이 기록된 이슈에서 칸마다 한 번만 하고 결과를 PR에 적는다 |
| 별도 (직접 API) | 직접 API 런타임(`anthropic-messages`, `openai-responses`, `google-generate-content`)은 `SupportedProvider`가 아니다(`§2.4`, `CONTRACTS.md §26.6`). CLI 종료 훅·읽기 전용 스킬 폴더 대상에서 제외하고, 자동 완료 검사 재시도는 요금이 드는 호출이므로 별도 승인 없이 시작하지 않는다 | 표지 `direct_api_production_capabilities_fail_closed_without_probe_and_open_when_ready`(`server-rs/crates/af-desk-server/src/direct_api/tests.rs`)·`t8_direct_api_runtime_capabilities_track_dependencies_and_vault`(`server-rs/crates/af-desk-server/tests/capability_contract.rs`), 사용량 예약·정산·자동 재시도 금지 `direct_api_all_three_adapters_reserve_dispatch_and_settle_exact_micro_usd`(`server-rs/crates/af-desk-server/src/direct_api/tests.rs`)·`direct_api_redirect_and_post_dispatch_failures_retain_ceiling_without_retry`(`server-rs/crates/af-desk-server/src/direct_api/tests.rs`), 서버 쪽 완료 검사 미재시도는 `#2526`(활성화 순서 `#2420`·`#2421`) |
