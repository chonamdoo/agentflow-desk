# 삭제 가능한 크로스-프로바이더 `/boost` · `/teamwork` 동등 하네스 아키텍처 설계서

> **상태: 미출시·폐기된 제안 (Unshipped / Retired Proposal) — 현재 구현 지침이 아닙니다.**
>
> - 이 문서는 과거 초안(`2026-11-27`, `c02613f7` 기준)으로 **제품에 출시되지 않고 폐기된 제안**이며, 현재 저장소의 구현 지침이나 아키텍처 기준으로 사용하지 마십시오(`Refs #403`).
> - 본 초안이 전제한 대상 표면(`app/apps/server`, Python 형식 검증 스크립트, `BoundedHarnessPort` 확장 흐름)은 TS 서버 은퇴(`1c2b7368e`) 및 [`ADR-0023`](../../../docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md) Unship 규율에 따라 구현·채택되지 않았습니다.
> - 원문 본문, 파일 경로, 및 [`ADR-0007` 부록 기록](../../../docs/adr/0007-openbot-custom-workflow-evaluation.md#L467)은 역사적 기록 보존을 위해 그대로 유지합니다. `P5-DELETABLE-HARNESS-RUST.md`, `ADR-0002`, `extensions/ext-mcp-*`, `crates/af-provider-exec/`는 이번 문서 표시 범위 밖이며 `#397` 이후 `#360` Stage 2에서 별도 재평가합니다.

- **작성일:** 2026-11-27
- **기준 커밋:** `c02613f7` (`main`)
- **결정 기준:** **Option A — 계약 무변경 출발점 (Zero Contract Change)**
- **정본·규범 앵커:**
  - 저장소 절대 규칙: [`AGENTS.md`](../../../AGENTS.md), [`design/SPEC/IMPLEMENTER-GUIDE.md`](../IMPLEMENTER-GUIDE.md)
  - 계약·보장·형식 모델: [`design/SPEC/CONTRACTS.md`](../CONTRACTS.md), [`design/SPEC/P4-BOT-PLATFORM.md`](../P4-BOT-PLATFORM.md), [`design/SPEC/P5-DELETABLE-HARNESS-RUST.md`](../P5-DELETABLE-HARNESS-RUST.md), [`design/model/abort_model.py`](../../model/abort_model.py), [`design/model/gates_model.py`](../../model/gates_model.py)
  - 아키텍처 결정 정본: [`docs/adr/0001-coding-and-design-principles.md`](../../../docs/adr/0001-coding-and-design-principles.md) ~ [`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`](../../../docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md)
  - 외부 참조 기준: `에이전트_하네스는_사라지는가_역할_변화와_향후_전망_정리.html` (Jediah Katz, AI Engineer NYC 2026-10-19 발표 정리 — 2-계층 `459–479`, 벤치마크/선순환 `515–541`, 비흡수 3대 영역 `587–613`, 6가지 전망 `620–729`, 근거/미공개 조건 `752–805`)

> **설계 목적 한 줄:** Gemini/Antigravity가 없는 환경(`Claude` 단독, `Codex` 단독, `1 scoped + 1+ unscoped` 혼합, `Claude + Codex` 복수 구독)에서도 `/boost`(단일 고난도 문제의 심층 조사·적대적 반증·검증 루프) 및 `/teamwork`(사전 범위 인터뷰·승인·분할·병렬 실행·감사 게이트)와 **동등한 사용자 결과(outcome)**를 제공하되, **단일 코어(`af`)·3-토폴로지 인식론적 정직성·Ship & Unship 삭제 경계**를 처음부터 강제한다.

---

## 1. 코드·계약 정합 및 기존 결함 감사표

구현 착수 전 저장소(`agentflow-desk` 및 `../agentFlow`) 실코드와 스펙·실측치를 직접 대조한 결과, 설계 전제로 반드시 반영해야 할 **8건의 실측 사실**과 **`design-change` 판정**은 다음과 같다.

| # | 항목 | 확인된 실코드·실측 근거 | 설계 영향 및 조치 |
|---|---|---|---|
| **1** | **`parallel@1` `--managed` 사전 검사 3-파일 누락 (실버그)** | `../agentFlow/crates/af-cli/src/start.rs:3812`는 `("parallel", 1) \| ("orchestrate", 1)` 모두 `!opts.managed` 시 `managed_required`를 반환한다. 반면 Desk의 [delegation-capabilities.ts:190-193](../../../app/apps/server/src/bots/af-delegation/delegation-capabilities.ts#L190-L193), [af-delegation.ts:912-918](../../../app/apps/server/src/bots/af-delegation/af-delegation.ts#L912-L918), [adapters.ts:824-831](../../../app/apps/server/src/bots/p45-wiring/adapters.ts#L824-L831) 3곳은 `orchestrate@1 \|\| workerModel !== undefined`만 검사하고 **`parallel@1`을 누락**했다. 또한 `workerModel !== undefined` 역시 `--managed`(Linux Landlock ABI `>= 6`, `managed.rs:879`)를 강제한다. | 선행 버그 수정 패키지에서 3개 파일 모두 `parallel@1`을 포함해 `start.rs:3812`와 동기화한다. 로컬 macOS 호스트에서는 `orchestrate@1`, `parallel@1`, `--model worker=...`가 모두 `unsupported_platform`으로 차단되므로 원격 Linux 호스트/VM 분기를 명시한다. |
| **2** | **`P5` 스펙의 `agy` tier 표기 불일치** | [P5-DELETABLE-HARNESS-RUST.md:39,58](../P5-DELETABLE-HARNESS-RUST.md#L39)은 `agy`를 `external` tier로 적었으나, 실코드 [execution-envelope.ts:27-35](../../../app/packages/providers/src/util/execution-envelope.ts#L27-L35), [scope.rs:23-37](../../../crates/af-provider-exec/src/scope.rs#L23-L37), [ADR-0002 C-2](../../../docs/adr/0002-deletable-harness-working-bots-and-rust-core.md#L16)는 모두 `agy`를 `unscoped`로 판정한다(`claude`/`codex`만 `scoped`). | 본 설계는 실코드·`ADR-0002 C-2` 기준(`agy` = `unscoped`)을 정본으로 삼으며, `P5` 문서의 `external` 잔존 문구는 별도 문서 정합 시 정리 대상으로 기록한다. |
| **3** | **`figure-out@1` 적대적 반증자 부재** | `../agentFlow/assets/compositions/figure-out/1.yaml:13-24`는 `spec → explore (단일 agent_step) → findings → decide (human) → done(report)` 구조로 **challenger/critic/reviewer 노드가 없다**. | `figure-out@1`만으로는 `/boost`의 "한 에이전트가 원인을 찾으면 다른 에이전트가 반증·테스트" 루프를 대체할 수 없다. 읽기 전용 `/boost`는 `ADR-0005` 대화 계층 위의 유계 `D2-A`(`<= 3` 읽기 분기 + 결정론적 합성, `side_effect = 0`)에서 수행한다. |
| **4** | **`orchestrate@1`·`parallel@1` 상한 및 인터뷰 부재** | `../agentFlow/assets/compositions/opt-in/orchestrate/1.yaml:25`와 `parallel/1.yaml:17` 모두 **`max_tasks: 2`**로 팬아웃이 제한되며(opt-in/미측정), 사전 대화형 범위 인터뷰 노드가 없다(`spec`은 이미 합의된 스펙의 기준선화만 수행). | `/teamwork`의 대화형 사전 범위 인터뷰와 수락 기준 잠금(`WAITING_APPROVAL` + payload 해시 결속)은 `ADR-0005` 지속 대화(`D3`)에서 수행하고, 2-슬라이스 초과 작업은 순차 웨이브(`<= 2` disjoint slices/wave)로 분할해 `af start`에 위임한다. |
| **5** | **`ADR-0004 D2-A` 미구현 상태** | [room-router.ts:87-90](../../../app/apps/server/src/bots/rooms/room-router.ts#L87-L90)은 `ROUTABLE_TOOLS`에 `{ name: "handoff", mode: "single_target_sequential" }`만 노출해 `D2-A`(유계 읽기 전용 병렬 리뷰 `<= 3` 분기 + 종합)가 미구현 상태다. | 본 설계의 읽기 전용 `/boost`를 `ADR-0004 D2-A`의 Phase 2 Class B 삭제 가능 확장 구현 지점으로 구체화한다(TS 무제한 오케스트레이션은 여전히 영구 거부). |
| **6** | **`af-provider-exec` 바이너리 잔여 예산 `2.56 KiB`** | 로컬 실측 `stat -f%z target/release/af-provider-exec` = **`521,664` B (`509.44 KiB`)**, `cargo tree -p af-provider-exec` = 외부 크레이트 0개. `ADR-0002 §2.6`의 목표 상한 `<= 512 KiB` (`524,288` B) 대비 여유가 **`2,624` B (`2.56 KiB`)**뿐이다. | **신규 Rust 서브커맨드 0개 원칙**을 채택한다. 기존 `shim-report`, `validate-envelope`, `subscription-step`, `check-scope` 프리미티브만 재사용해 바이너리 예산 초과 위험을 원천 차단한다. |
| **7** | **프로바이더 어댑터 역량 비대칭** | [claude/adapter.ts:32-58](../../../app/packages/providers/src/claude/adapter.ts#L32-L58)(`fork: true`, `liveAutonomy: true`, `planMode: true`), [codex/adapter.ts:38-66](../../../app/packages/providers/src/codex/adapter.ts#L38-L66)(`fork: true`, **`liveAutonomy: false`**, `planMode: false`), [agy/adapter.ts:41-58](../../../app/packages/providers/src/agy/adapter.ts#L41-L58)(`subagents: false`, `fork: false`, `planMode: true`, `reasoningEffort: false`). | `codex`는 승인·샌드박스 정책 변경이 다음 턴부터 적용(`liveAutonomy: false`)되므로 `/boost` 중 권한 승격 시 턴 경계를 분리한다. `agy`는 `fork: false`이고 현재 ACP `/boost`·`/teamwork` capability 협상이 미연결이므로 독립 읽기 컨텍스트와 세션 capability 협상 확장이 필요하다. |
| **8** | **로컬 실버그 픽스처 #1 (Web vs GPUI 취소 QA 불일치)** | Web [qa-helpers.ts:105-119](../../../app/apps/web/src/components/qa/qa-helpers.ts#L105-L119)는 `latest?.state === "cancelled"` 분기가 없어 `effectiveStatus`가 `undefined`가 되고 최종 `return "queued"`(`"대기"`)로 폴스루한다. 반면 GPUI [qa_state.rs:177](../../../experiments/desk-gpui/crates/desk-gpui/src/qa_state.rs#L177)는 `QaJobState::Cancelled => has_blocked = true`로 `OverallQaVerdict::Blocked`(`"판정 못 함"`)를 반환한다. | 이 실버그를 **단일 패스 vs T1 1-LLM `/boost` vs T2/T3 교차 `/boost` 평가 픽스처 #1**로 고정하고, 별도 수정 이슈로 공통 재현 테스트 및 판정 정합을 구현한다. |
| **9** | **`shim_report.rs` `_bypassed` 미사용 결함 (실코드 결함)** | [crates/af-provider-exec/src/shim_report.rs:182-184,245-248](../../../crates/af-provider-exec/src/shim_report.rs#L182-L184)이 `bypassed`를 `let _bypassed`로 파싱만 하고 `qualifies_window`에서 `b.complete && b.firings == 0 && b.evaluations >= min_evals`만 검사한다. [shim-registry.ts:137-147](../../../app/apps/server/src/extensions/shim-registry.ts#L137-L147)은 `unavailable`에서도 `evaluations += 1`을 적산한다. | `AFDESK_B_OFF=1`이나 전부 `unavailable`인 상태(`bypassed == 0`)도 삭제 후보(`candidates`)로 오판할 수 있다. 신규 하네스 shim 도입 전에 Rust `shim_report.rs`와 TS 쌍둥이에 `bypassed >= min_bypasses`(또는 `bypassed > 0`) 게이트를 추가해야 한다(단, `2.56 KiB` 잔여 크기 예산 준수). |
| **10** | **7개 확장 잠금 지점 및 CLI `copy-assets.mjs` Unship 빌드 깨짐** | `ext-mcp-*` 잠금이 [p5-mcp-ext.ts:160-174](../../../app/packages/contracts/src/p5-mcp-ext.ts#L160-L174), [envelope.rs:18-25](../../../crates/af-provider-exec/src/envelope.rs#L18-L25), [envelope-validate.ts:33,49-53](../../../app/packages/providers/src/util/envelope-validate.ts#L33), [loader.ts:12-16](../../../app/apps/server/src/extensions/loader.ts#L12-L16), [shim-registry.ts:14-30](../../../app/apps/server/src/extensions/shim-registry.ts#L14-L30), [lint-anti-slop.mjs:35-36](../../../app/scripts/lint-anti-slop.mjs#L35-L36)·[lint-single-core.mjs](../../../app/scripts/lint-single-core.mjs), 패키징 스크립트 7곳에 걸려 있다. 게다가 [cli/scripts/copy-assets.mjs:50-56](../../../app/apps/cli/scripts/copy-assets.mjs#L50-L56)은 폴더 부재 시 `throw`로 빌드를 깨뜨리는 반면 [desktop/scripts/copy-assets.mjs:53-58](../../../app/apps/desktop/scripts/copy-assets.mjs#L53-L58)은 `existsSync`로 건너뛴다. | `ext-harness-*` 추가 시 7개 잠금 지점을 모두 등록하고, CLI `copy-assets.mjs`를 Desktop과 동일하게 `existsSync` 조건부 복사로 고쳐 N-Way Unship 패키징 빌드가 깨지지 않게 한다. |

### `design-change` 필요 여부 판정 (Option A 잠금)

| 대상 정본 | Option A 기준 변경 여부 | 판정 근거 |
|---|---|---|
| [`design/SPEC/CONTRACTS.md`](../CONTRACTS.md) | **변경 없음 (0줄)** | 코딩 상태·완료(`run.done`)·`af` 워커 2종(`claude \| codex`)·`review` 2-프로바이더 독립성(`min_approvals: 2`)을 그대로 유지한다. T1/T2의 코딩 결과는 `run.done`을 발행하지 않고 권고 패치 + 사람 확인/머지로 종결한다. |
| [`design/SPEC/P4-BOT-PLATFORM.md`](../P4-BOT-PLATFORM.md) | **변경 없음 (0줄)** | 읽기 전용 `/boost`와 `/teamwork` 사전 인터뷰는 `ADR-0005`의 `D3`·`DC2`(`WAITING_APPROVAL` CAS)·`DC3`(읽기 전용 도구 3종) 및 `ADR-0004 D2-A`(`<= 3` 분기, `side_effect = 0`) 범위 안에 수용된다. |
| [`design/model/abort_model.py`](../../model/abort_model.py), [`gates_model.py`](../../model/gates_model.py) | **변경 없음 (diff 0, 반례 0건)** | `af` 중단·게이트 상태 머신을 건드리지 않는다. 신규 하네스 라이프사이클·mid-flight unship 검증은 별도 모델 `design/model/harness_unship_model.py`로 분리 검증한다. |
| *향후 Option B (선택)* | *소유자 별도 승인 시에만* | T1/T2 단일·혼합 구독에서도 `af` 공식 `run.done`을 원할 경우, `D4-B`(동일 벤더 2표 위조 금지)를 지키기 위해 `IMPLEMENTER-GUIDE.md §8`의 `design-change`와 `gates_model.py` 확장을 거쳐 별도 `single_provider_human_reviewed` disposition을 신설해야 한다. |

---

## 2. Class A / Class B 아키텍처 및 3×2 실행 매트릭스

### 2.1 Katz 2-계층 분리 및 MCP vs Harness 확장 호스트 경계

Jediah Katz 발표 정리(HTML `459–479`, `515–541`, `587–613`, `620–729`)의 핵심인 **"모델이 흡수할 맥락·오케스트레이션 계층은 삭제를 전제(Ship & Unship)하고, 모델이 흡수 못 하는 런타임·신뢰·비용 효율 계층만 영구 코어로 남긴다"**를 저장소의 Class A / J / B 경계([IMPLEMENTER-GUIDE.md §3 #14](../IMPLEMENTER-GUIDE.md#L69), [ADR-0002 §2.2–§2.4](../../../docs/adr/0002-deletable-harness-working-bots-and-rust-core.md#L28-L42))에 사상한다.

기존 P5 확장 인프라는 **MCP 서버 능력 전용**이므로 그대로 혼용할 수 없다:
- [capability-gate.ts:8-68](../../../app/apps/server/src/extensions/capability-gate.ts#L8-L68): `DiscoveredServerCapabilities`의 `tasks | skills | files`만 검사한다.
- [loader.ts:12-47](../../../app/apps/server/src/extensions/loader.ts#L12-L47): `ALLOWED_BUILTIN_EXTENSION_IDS`가 `ext-mcp-{tasks,skills,files}` 3종으로 고정되어 있고, `ExtensionScopedPorts`는 `{ taskLedger, skillGate, fileBridge }`만 제공한다.
- [unship-guard.ts:167-284](../../../app/apps/server/src/extensions/unship-guard.ts#L167-L284): `bot_mcp_tasks`와 `bot_skill_staging` 행만 재조정한다.

따라서 MCP 확장 포트를 오염시키지 않고 **별도의 하네스 확장 경계**를 둔다.

| 계층 | 소유 모듈 / 위치 | 책임과 하드 경계 | 삭제(Unship) 영향 |
|---|---|---|---|
| **Class A (영구 코어)** | • `app/apps/server/src/af/invoke.ts`<br>• `app/apps/server/src/extensions/harness-gate.ts` *(신설)*<br>• `app/apps/server/src/extensions/harness-port.ts` *(신설)*<br>• `app/apps/server/src/extensions/shim-registry.ts` & `unship-guard.ts`<br>• `crates/af-provider-exec` (기존 프리미티브만 재사용) | 1. **단일 코딩 진실**: 모든 코딩 변이·워크트리·`run.done`은 `af`만 소유.<br>2. **프로바이더 ID 무분기 게이트 (`P5 L14`)**: 연결된 런타임이 협상한 네이티브 오케스트레이션 역량(`nativeDeepInvestigate`, `nativeTeamScoping`)만 검사해 `native` (`bypassed++`) / `extension` (`firings++`) / `capability_unavailable`을 판정.<br>3. **유계 Class A 포트 (`BoundedHarnessPort`)**: 하드 상한 강제 — `maxRounds <= 3`, `maxBranches <= 3`, `sideEffect === 0` (읽기 전용 `/boost` 시), `tokenBudget`, `wallClockMs`, `taint`·`authorityCeiling` 단조 전파, `codex` `liveAutonomy: false` 턴 경계 준수, `WAITING_APPROVAL` 1회 CAS 소비.<br>4. **비용 선차단 게이트**: 모델 호출 전 린트·타입체크·단위 테스트 등 결정적 기계 검사를 우선 실행.<br>5. **Mid-flight Unship 재조정**: 확장 누락/`AFDESK_B_OFF=1` 시 진행 중 하네스 라운드를 `NEEDS_YOU` (`capability_unavailable`)로 닫고 미결 범위 승인을 `void`. | **0건** (코어 컴파일·테스트·`af` 원장 완전 불변) |
| **Class J (판정기)** | • `../agentFlow/crates/af-review/` (`PROVIDERS = ["claude", "codex"]`)<br>• `app/apps/server/src/bots/af-delegation/` | • `review` 2-프로바이더 독립성(`distinct(pins)`, `ADR-0004 D4-B`: 동일 벤더 2표 영구 금지).<br>• `--managed` 사전 검사 (`delegation-capabilities.ts`, `af-delegation.ts`, `adapters.ts`에서 `orchestrate@1 \| parallel@1 \| workerModel` 통일). | **0건** |
| **Class B (삭제 가능 확장)** | • `extensions/ext-harness-boost/` *(신설)*<br>• `extensions/ext-harness-teamwork/` *(신설)* | • **신뢰된 내장 ESM 모듈 전용** (`ADR-0002 §2.2`: 외부 CLI 서브프로세스 spawn **0개**, `.agent-flow/` 직접 쓰기 **0개**, `invoke.ts` 직접 호출 불가 — 오직 `BoundedHarnessPort` 경유).<br>• `ext-harness-boost`: 읽기 전용 조사 + 익명화 R2 교차 반박 프롬프트 + 결정론적 `SHIP / HOLD / BLOCK` 합성.<br>• `ext-harness-teamwork`: 사전 스코핑 인터뷰 초안화 + 수락 기준 해시 요청 + `<= 2` 슬라이스 웨이브 계획 생성(승인 후 `BoundedHarnessPort`가 `af` 위임 경로로 전달). | `rm -rf extensions/ext-harness-*` 또는 `AFDESK_B_OFF=1` 시 코어 빌드·테스트 통과 및 안전 격리 |

### 2.2 최소 스키마 & 7개 잠금 지점 · 패키징 · 린터 배선
- **SQLite 스키마 무변경(또는 최소 추가):** `ShimRegistry` 적산은 기존 [schema-p5.ts:96-120](../../../app/apps/server/src/db/schema-p5.ts#L96-L120)의 `shim_firings` 테이블을 그대로 사용한다(`category IN ('mcp_shim', 'prompt_shim', 'provider_quirk', 'polyfill')`에 `harness_boost_loop`·`harness_teamwork_scope`를 `'prompt_shim'`으로 등록). 진행 중 하네스 라운드의 크래시·Unship 복구 상태는 기존 `bot_runs`·`bot_approvals` 메타데이터(또는 단일 Drizzle 마이그레이션의 전용 상태 행)로 관리하되 `CONTRACTS.md §9` 금지 열 이름(`abort`, `cancel`, `pause`, `hold`, `card_state`, `approval_answer`, `desired`)을 배제한다.
- **7개 확장 잠금 지점 & 패키징 정합:** `ext-harness-boost`·`ext-harness-teamwork` 등록 및 삭제 가능성을 보장하기 위해 ① [p5-mcp-ext.ts:160-174](../../../app/packages/contracts/src/p5-mcp-ext.ts#L160-L174), ② [envelope.rs:18-25](../../../crates/af-provider-exec/src/envelope.rs#L18-L25), ③ [envelope-validate.ts:33,49-53](../../../app/packages/providers/src/util/envelope-validate.ts#L33), ④ [loader.ts:12-16](../../../app/apps/server/src/extensions/loader.ts#L12-L16), ⑤ [shim-registry.ts:14-30](../../../app/apps/server/src/extensions/shim-registry.ts#L14-L30), ⑥ [lint-single-core.mjs](../../../app/scripts/lint-single-core.mjs) & [lint-anti-slop.mjs:35-36](../../../app/scripts/lint-anti-slop.mjs#L35-L36)(`ext-(?:mcp|harness)-*` 정적 import 및 확장 내부 `child_process`/`fs` 쓰기 차단), ⑦ [cli/scripts/copy-assets.mjs:50-56](../../../app/apps/cli/scripts/copy-assets.mjs#L50-L56)(누락 시 `throw` 제거 → `existsSync` 조건부 복사로 [desktop/scripts/copy-assets.mjs:53-58](../../../app/apps/desktop/scripts/copy-assets.mjs#L53-L58)과 정렬) 7곳을 일괄 동기화한다.
- **읽기 전용 `/boost` 진입 포트:** 프로젝트 읽기 전용 조사·테스트 제안 레인은 기존 `propose_code`(`autonomy: "read_only"`, `af` 호출 0회)와 `ADR-0005 DC3` 호스트 읽기 전용 도구(`list_registered_projects`, `inspect_project_status`, `read_project_file`)를 경유하며, 코딩 변경이 필요할 때만 `WAITING_APPROVAL` CAS → `invoke.ts` 경로로 승격한다.

### 2.3 3 구독 토폴로지 × 2 호스트 플랫폼 실행 매트릭스

| 구독 토폴로지 | 호스트 플랫폼 | 읽기 전용 `/boost` (`side_effect = 0`, `D2-A <= 3`) | 코딩 `/boost` (`bugfix@1` / 단일 패치) | 대규모 `/teamwork` (인터뷰 → 분업 → 통합) | UI 보장 표기 (1차 화면) |
|---|---|---|---|---|---|
| **T1: 1-LLM Scoped**<br>*(Claude 단독 또는 Codex 단독)* | **로컬 macOS**<br>(`Seatbelt`, `managed: false`) | **지원 (권고 등급)**: 격리 포크(`fork: true`) 기반 직교 페르소나 반증 + 결정적 테스트/명령 오라클. `fork` 미지원 시 fresh context 사용. | `core-stage1@1` / `bugfix@1` (`--model worker=...` 미사용)에서 코드 작성 + `test_first`/`verify` 가능. 단, `af` `review` 단계는 `unavailable:pool_below_min` → **Option A에 따라 권고 패치 + 사람 확인/머지로 종결 (`run.done` 미발행)**. | 사전 스코핑 인터뷰 + 수락 기준 승인(`WAITING_APPROVAL` CAS) + 아키텍처 분할 계획까지 지원. `parallel@1`/`orchestrate@1`은 macOS `unsupported_platform`으로 차단되므로 순차 단일 워커 실행 또는 원격 Linux 유도. | **`단일 모델 교차 점검`**<br>(`독립 교차 검증` 배지 표시 금지, `unverifiedScope`에 타 벤더 미검증 명시) |
| **T1: 1-LLM Scoped** | **Linux (`Landlock ABI >= 6`) / 원격 Linux VM** (`af --remote`) | **지원 (권고 등급)** (위와 동일) | `--model worker=...` 지정 가능. 단, `af` 공식 `review`는 동일하게 `pool_below_min` → 권고 패치 + 사람 확인/머지. | `--managed` 가용. 단, `review` 게이트는 동일하게 1-프로바이더 한계(`pool_below_min`) 적용. | **`단일 모델 교차 점검`** |
| **T2: Hybrid**<br>*(1 Scoped + 1+ Unscoped, 예: Claude + `agy`/Grok/OpenCode/Cursor)* | **로컬 macOS** | **완전 교차 반증 지원**: 1차 조사(`scoped`) + 적대적 반증(`unscoped`, `agy`는 `fork: false`이므로 독립 컨텍스트) + 익명화 R2 + 결정론적 합성(`SHIP/HOLD/BLOCK`) + 테스트 오라클. | 코딩 전·중 교차 권고 비평 가능. 단, `af-review/src/launch.rs:17`이 `["claude", "codex"]`만 허용하므로 `af` 공식 `review`는 **여전히 `pool_below_min`** → Option A 권고 패치 + 사람 확정. | 사전 스코핑 + 교차 설계 검토 + macOS 로컬 순차 코딩(또는 원격 Linux 실행). 공식 `af` `review` 2표는 T3만 충족. | **읽기 전용: `교차 모델 검증 (권고)`**<br>**코딩: `단일 코딩 프로바이더 · 사람 확인 필요`** |
| **T2: Hybrid** | **Linux (`Landlock ABI >= 6`) / 원격 Linux VM** | **완전 교차 반증 지원** | `--managed`·`--model worker=...` 가용. 공식 `af` `review`는 동일하게 `pool_below_min`. | `--managed` 웨이브 실행 가능하나 `af` 공식 2-리뷰어 게이트는 T3 필요. | 위와 동일 |
| **T3: 2+ Scoped**<br>*(`claude` + `codex`, + 선택적 unscoped)* | **로컬 macOS** | **완전 교차 `/boost`** (독립 실행 파일 기반 익명화 R2 + 테스트 오라클) | `bugfix@1` (`test_first` RED→GREEN + `verify` + `Seatbelt` 2-프로바이더 독립 `review` + `spec_check` → **`run.done`**). 단, `--model worker=...` 핀은 macOS에서 `managed_required` 차단. | 사전 스코핑 + 승인 후 순차 코딩 위임 가능. `orchestrate@1` / `parallel@1`은 `managed_required`로 원격 Linux VM(`bot_exec_hosts` / `af --remote`)으로 위임하거나 fail-closed. | **`교차 모델 검증`** (`M4` 보장 등급 배지 유지) |
| **T3: 2+ Scoped** | **Linux (`Landlock ABI >= 6`) / 원격 Linux VM** | **완전 교차 `/boost`** | **전체 `bugfix@1` (`--model/--effort` 포함) → `run.done`** | **전체 `orchestrate@1` / `parallel@1` (`max_tasks: 2` 웨이브 분할 + `integrate` + 2-리뷰어 `review` + `spec_check`) → `run.done`** | **`교차 모델 검증`** (`M4` 보장 등급 배지 유지) |

### 2.4 Hyrum's Law UI 경계 & `ADR-0005` 확정 한글 용어 매핑

발표 정리(HTML `679–680`)의 Hyrum's Law 원칙과 [ADR-0005 Appendix](../../../docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md#L220-L250), [P5 T8–T13](../P5-DELETABLE-HARNESS-RUST.md#L39)에 따라 1차 화면과 접힌 진단 서랍을 엄격히 분리한다.

| 구분 | 노출 규칙 | 적용 표현 |
|---|---|---|
| **1차 화면 (기본 노출)** | 내부 단계·shim·프로바이더 라우팅·슬래시 명령 명칭을 숨기고 **결과, 행동, 대상, 정직한 보장 배지**만 표시한다. | • 대기·승인·기준: **`확인`**, **`확인 필요`**, **`내용 보고 승인하기`** / **`나중에`**, **`승인`** / **`거절`**, **`확인 기준`**(`매번 확인` · `위험할 때만 확인` · `바로 실행`), **`작업 맡기기`**, **`안전 규칙`**<br>• 진행·제어: **`작업 진행 단계`**, **`답변 멈추기`**, **`작업 끝내기`** (`종료됨`), **`이 봇 멈추기`** (`멈춤`), **`전체 봇 멈춤`** / **`전체 봇 다시 켜기`**<br>• 검증 상태 배지: `M4` 보장 등급 배지 + `단일 모델 교차 점검` / `교차 모델 검증` 구분 |
| **접힌 `문제 해결 정보` 서랍** | 명시적으로 연 경우에만 기술 원문과 감사 증빙을 노출한다. | • `shimId`, `capabilityGate` 판정(`native` \| `extension` \| `unavailable`), 라운드 수, 비용/토큰 소모, `verifiedScope` vs `unverifiedScope` 원문, `af` `runId`/`sha256` 영수증 |

### 2.5 오픈소스 클린룸 차용 경계표 (`P5 L13` & `ADR-0002 §2.2`)

외부 오픈소스 코드는 **프로세스 의존성·직접 복사 없이** 검증된 프로토콜과 알고리즘 패턴만 클린룸 재구현한다.

| 참조 출처 (문서 전용, UI 카피 금지) | 차용할 검증 패턴 | 배제·폐기 대상 |
|---|---|---|
| `xntj-ai/cross-review` (MIT) | **R2 익명화 상호 반박 + 조기종료 + 동조 감사**: Round 2에서 모델명을 가리고 반박을 교환해 편향·동조를 줄인다. | 외부 API 키 직접 호출 구조 |
| `addyosmani/adverse` (`src/synthesis.mjs`, MIT) | **결정론적 합성기**: 교차 검증/합의/분쟁/단독 발견을 코드로 집계해 `SHIP / HOLD / BLOCK`을 결정론적으로 산출. | 단일 `--agent` stdin 래퍼(`agy` stdin 무시 비호환) |
| `johnlindquist/mdflow` (MIT) | **Eval 기반 Ablation (삭제 검증)**: 프롬프트/스킬/하네스를 끄고 켰을 때 결함 탐지율과 비용 차이를 회귀 평가. | 외부 CLI 직접 파이핑 런타임 |
| `openai/codex-plugin-cc` (Apache-2.0) | **구조화 리뷰 출력 스키마(`review-output.schema.json`)** 및 턴 종료 검증 게이트 아이디어. | 정체된 플러그인 코드 직접 번들링 |
| **전면 배제군** | — | 무라이선스(`claude-review-loop`, `llm-council`, `ng/adversarial-review`), `AGPL-3.0`(`claude-squad`), `SUL-1.0`(`oh-my-openagent`), `Archived`/`Sunsetting` 저장소, `extensions/` 내부 외부 CLI spawn(`claude-octopus`, `oh-my-claudecode`, `multi-agent-starter`) |

---

## 3. 수명주기 · 중단 · Unship 상태 기계 명세

### 3.1 하네스 상태 전이표 (`BoundedHarnessPort` + `bot_runs`)

```text
[scoping] ──(범위·수락기준 합의, payloadSha256 생성)──▶ [awaiting_approval]
   │                                                          │
   │ (abort / unship)                    (소유자 CAS 승인 1회 소비)
   ▼                                                          ▼
[terminal: stopped | needs_you]                     [executing (R1 조사/초안)]
                                                              │
                                        (기계검사 선행 통과 & 상한 내)
                                                              ▼
                                                    [challenging (R2 반증)]
                                                              │
                                           ┌──────────────────┴──────────────────┐
                               (읽기전용 / 권고 종결)                 (T3 코딩 위임 승인)
                                           ▼                                     ▼
                                    [verifying]                    [delegated_to_af (invoke.ts)]
                                           │                                     │
                                           ▼                                     ▼
                          [terminal: advisory_complete]          [af run.done | NEEDS_YOU]
```

### 3.2 중단 · 비상 정지(`estop`) · 크래시 · Mid-flight Unship 복구 규범

| 사건 | 즉각 동작 (Class A 강제) | 영속 상태 및 불변식 |
|---|---|---|
| **사용자 답변 멈추기 (`abort`)** | `AbortSignal`을 모든 활성 읽기 분기에 브로드캐스트하고 `subscription-step` FSM으로 늦은 push를 드롭(`drop_aborted`)한다. 활성 분기가 0개로 수렴할 때까지 종료를 대기한다. | 진행 중인 읽기 분기 고아 0개. 코딩 `af` run이 이미 위임된 경우 대화 큐가 아닌 `CONTRACTS.md §7.2` 직접 중단 경로만 사용한다. |
| **전체 봇 멈춤 (`estop`, `P5 L5`, `M-07`)** | 진행 중인 하네스 라운드에 협력 취소를 보내고 `stop_requested_at`을 기록한다. **코어 `af` run에 `af abort`를 절대 호출하지 않는다(`M-07`)**. | `estop` 해제 후에도 `stop_requested_at`이 찍힌 하네스 라운드는 자동 재개하지 않는다. `.agent-flow/` 트리 해시 무변경. |
| **서버 크래시 후 재기동 (`recoverAfterCrash`)** | `executing`/`challenging` 상태에서 비정상 종료된 읽기 전용 하네스 라운드는 재시도하지 않고 `NEEDS_YOU` (`uncertain`)로 닫는다. 이미 `af_delegations.af_run_id IS NOT NULL`로 위임된 스텝은 **`WAITING_DELEGATION`을 그대로 보존**한다(`ADR-0004 §2.3 #3`). | 재기동 시 부작용 재전송 0회, 활성 `af_run_id` 유실 0건. |
| **Mid-flight Unship (`rm -rf extensions/ext-harness-*` 또는 `AFDESK_B_OFF=1`)** | 기동/재조정 시 `unship-guard`가 확장 부재를 감지하면, 미종결 하네스 라운드(`route_mode = 'shim'`)를 다른 확장으로 우회하지 않고 즉시 종료한다. 미결 `bot_approvals`(`pending`, `approved`)를 `void`로 전이하고, 해당 `bot_runs`를 `NEEDS_YOU` (`reasonCode: "capability_unavailable"`)로 전이한다. | `P5 L3` 충족: 고아 승인 0건, 고아 읽기 분기 0개, `.agent-flow/` 원장 바이트 차이 0. |

### 3.3 형식 검증 대상 불변식 (`design/model/harness_unship_model.py` 신설 계획)
기존 `abort_model.py`와 `gates_model.py`는 **diff 0**을 유지하고, 하네스 전용 유한 상태 BFS 모델(`harness_unship_model.py`)로 다음 6대 불변식을 검증한다:
- `H-I1`: `side_effect = 0` 읽기 전용 `/boost`는 어떤 전이에서도 워크트리 변이 또는 `af` 코딩 위임을 0회 호출한다.
- `H-I2`: `maxRounds`, `maxBranches <= 3`, `tokenBudget`을 초과하는 전이는 존재하지 않는다.
- `H-I3`: `unship` 또는 `AFDESK_B_OFF=1` 발생 후 모든 활성 하네스 라운드는 고아 없이 `needs_you`(`capability_unavailable`) 또는 기존 `terminal`로 수렴하며, 미결 범위 승인은 `void`된다.
- `H-I4`: `estop` 전이는 `af_abort_calls == 0`을 불변으로 유지한다(`M-07`).
- `H-I5`: `T1`/`T2` 토폴로지에서는 `independentReviewerCount`가 절대 `>= 2`로 전이하지 않는다(`D4-B`).
- `H-I6`: `WAITING_APPROVAL` 소비는 `runId + stepId + payloadSha256 + policyEpoch` 일치 시 정확히 1회만 성립한다(CAS).

---

## 4. 버린 대안 (Rejected Alternatives)

| # | 버린 대안 | 거부 근거 |
|---|---|---|
| **1** | **T1(1-LLM)에서 동일 프로바이더에 독립 리뷰어 2표 부여** | `ADR-0004 D4-B` 및 `af-review` (`distinct(pins)`)의 상관 오류 방지 원칙 정면 위반. 동일 모델의 맹점을 감추고 거짓 안전감을 만든다. |
| **2** | **Desk TypeScript 계층에 무제한 멀티모델 오케스트레이터·코딩 상태 저장소 신설** | `AGENTS.md §3` 및 `IMPLEMENTER-GUIDE.md §1`("TypeScript에 두 번째 코어를 만들지 않는다"), `ADR-0004 D2` 위반. |
| **3** | **`extensions/` 내부에서 `claude`/`codex`/`agy` 외부 CLI를 RPC 워커로 직접 spawn** | `ADR-0002 §2.2·§3`에 의해 명시적으로 영구 폐기됨(설치 의존성, 2차 프로세스 수명 관리, 우회 실행 경로 차단; `lint-single-core.mjs` 위반). |
| **4** | **기존 MCP `ExtensionScopedPorts`에 하네스 오케스트레이션 포트를 혼입** | `capability-gate.ts`·`loader.ts`·`unship-guard.ts`는 MCP 서버(`tasks/skills/files`) 협상·재조정 전용이다. 혼입 시 MCP 계약과 봇 오케스트레이션 수명이 얽혀 Unship 경계가 무너진다. |
| **5** | **`if (providerId === 'gemini' \|\| providerId === 'agy')` 하드코딩 분기** | `P5 L14` 위반. 프로바이더 ID가 아니라 런타임이 협상한 역량(capability)과 `af` 스코프 tier로만 분기해야 미래 모델 업데이트 시 `bypassed`로 자연 흡수된다. |
| **6** | **단순 `firings == 0`만으로 자동 Shim 삭제 PR 병합** | HTML §8 미공개 조건 및 `P5 L1` 위반. 트래픽 0(`evaluations == 0`)과 모델 역량 내재화를 구분할 수 없으며, 완전한 일별 버킷 + 최소 노출 수 + 사람 승인을 거쳐야 한다. |
| **7** | **`crates/af-provider-exec`에 `/boost` 상태 머신용 신규 서브커맨드 다수 추가** | 현재 릴리스 바이너리가 `521,664` B(`509.44 KiB`)로 `<= 512 KiB` 목표까지 `2,624` B만 남았다. 기존 Rust 프리미티브 재사용으로 크기 예산을 지킨다. |

---

## 5. 수정 전 검증 우선 계약, 외부 오라클 (`O1`–`O11`), 부정 시험 & 픽스처 #1 평가 프로토콜

### 5.0 수정 전 검증 우선 계약 (Verification-First Pre-Modification Gate — Anthropic `migrating-api-to-rust` 방법론 적용)

코드 수정보다 **기존 동작의 기준선(Baseline) 검증과 차등 동치성 오라클**을 먼저 세워야, 수정 이후 기존 기능이 무너지지 않았음을 객관적으로 증명할 수 있다. Anthropic의 *Migrating our Messages API to Rust* (2026-11-25) 사례에서 드러난 검증 실패 패턴을 저장소 규율에 다음 4원칙으로 고정한다.

1. **거짓말하는 테스트(Lying Tests) 차단 원칙:**
   - 기존 통합 테스트 ~98%(~700건)를 통과하고도 실트래픽 일치율이 ~24%에 그쳤던 원인(코드와 함께 테스트를 이식하며 assertion 100건 이상이 약화됨 + 옵션 조합 폭발)을 차단한다.
   - [`AGENTS.md §3`](../../../AGENTS.md) 및 [`test-tamper-gate.ts`](../../../app/apps/server/src/security/test-tamper-gate.ts)에 따라 기존 테스트의 assertion 완화·삭제·`skip`/`xfail`을 금지하며, **코드 수정 전에 기준선 스냅샷을 먼저 실행·박제**해 수정 후 동일 명령 묶음의 회귀 0건을 비교 증명한다.
2. **모델 출력 리플레이 + 차등 그림자 검증 (Model-Output Replay & Differential Shadow Verification):**
   - LLM 응답의 비결정성으로 인한 diff 노이즈를 제거하기 위해 **입력(프롬프트·`argv`·envelope)과 1회 고정/녹화된 모델 출력 스트림**을 구 경로(`AFDESK_B_OFF=1` 또는 수정 전 코드)와 신 경로(Class B 확장 또는 수정 후 코드)에 동시 재생(replay)한다.
   - 각 경계 단계(`envelope`, `capability-gate`, `shim-report`, `delegation`, UI 판정)의 출력 지문(fingerprint)을 바이트·상태 단위로 대조해, 의도된 변경 지점 외 동작 발산 0건을 증명한다.
3. **2중 검증 루프 (Inner <1s Loop + Outer Regression/Shadow Loop):**
   - **Inner Loop (<1초, 유료 모델 호출 0회):**
     - (a) **입력 조립 동치 검사:** `af-provider-exec` vs TS 쌍둥이(`validate-envelope`, `shim-report`, `check-scope`), `delegation-capabilities` 사전 검사, `af start` `argv` 직렬화.
     - (b) **고정 출력 리플레이:** Web `summarizeQaOverallStatus()` vs GPUI `overall_qa_verdict()` 공통 JSON 픽스처 동치 검증, `FakeHarness` 5종 구독 토폴로지 리플레이.
   - **Outer Loop (수정 전·후 동일 실행 묶음):** Rust/GPUI 단위·통합 테스트 + 7종 정적 경계 린터(`pnpm --dir app lint`) + 핵심 Vitest 회귀·적합성(`conformance-e1-e12`) + 패키징 N-Way Unship 드릴.
4. **실측된 수정 전 기준선 스냅샷 (`main` `c02613f7`, 2026-11-27 직접 실행):**

| 기준선 명령 (수정 전 무변경 상태) | 실측 결과 | 의미 및 수정 전 조치 |
|---|---|---|
| `cargo test -p af-provider-exec` | **50 passed / 0 failed** (단위 42 + CLI 통합 8) | 통과 기준선 잠금 |
| `cargo test --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui qa_state` | **4 passed / 0 failed** (`192 filtered out`) | GPUI QA 상태 기준선 잠금 |
| `pnpm --dir app lint` | **exit 0** (`biome check .` 3,102 files / 24 warnings / 0 errors; `lint-af-boundaries` 통과; `lint-electron-boundaries` 676 files / 0; `lint-renderer-memory` 636 files / 0; `lint-single-core` 2,681 files / 0; `lint-bot-walls` 2,758 files / 0; `lint-anti-slop` 3,829 files / 0) | 7종 경계·안티슬롭 린터 기준선 잠금 |
| 7개 핵심 Vitest 기준선 스위트 (`packages/providers/test/{provider-exec-parity,execution-envelope}.test.ts`, `apps/server/test/{ext-unship-fitness,p5-wave2-integration}.test.ts`, `apps/server/test/bots/p1a-delegation-hardening.test.ts`, `apps/server/test/af/af-scope-fail-closed.test.ts`, `apps/web/test/qa-tab.test.tsx`) | **84 passed / 1 failed (총 85건)** — 6파일(`13+14+12+9+30+4`) 전부 통과, `p5-wave2-integration.test.ts` **2/3 통과** | **사전 포착된 기존 드리프트 실패 1건:** [`p5-wave2-integration.test.ts:91`](../../../app/apps/server/test/p5-wave2-integration.test.ts#L91) `expect(templatesJson.templates.length).toBe(17)` → `AssertionError: expected 35 to be 17` (`ADR-0004` 이후 템플릿 수 확장 드리프트). **수정 전 기준선 실행이 없었으면 후속 수정의 회귀로 오인하거나 실제 회귀를 가릴 수 있었음을 실증함.** |

### 5.1 외부 오라클 검증표 (`P5 O1`–`O10` 계승 + `O11` 신설)

| ID | 오라클 명칭 | 실행 명령 / 객관적 판정 기준 |
|---|---|---|
| **`O1`–`O2`** | 정적 단일 코어·안티슬롭·스 Thread 경계 | `cd app && pnpm build && pnpm typecheck && pnpm lint` 오류 0건 (`lint-single-core.mjs`, `lint-anti-slop.mjs`, `lint-electron-boundaries.mjs`, `lint-renderer-memory.mjs`, `lint-af-boundaries.mjs`, `lint-bot-walls.mjs`). |
| **`O3`** | 패키징 N-Way Unship 적합성 | 기준선(`native` 우회 + `ext-harness-boost`/`ext-harness-teamwork` 실제 발동 `firings > 0`) 증명 후, 임시 패키징 사본에서 개별/일괄 `rm -rf` 및 `AFDESK_B_OFF=1`마다 frozen install → build → start → call → restart 통과 + 진행 중 라운드 `NEEDS_YOU`(`capability_unavailable`) 수렴 + 고아 승인 0건. |
| **`O4`–`O5`** | Rust 크기·0-의존성·속도·차등 동치성 | `cargo tree -p af-provider-exec` 외부 크레이트 0개, `stat -f%z target/release/af-provider-exec` `<= 524,288` B (`512 KiB`) 목표 준수(절대 상한 `< 1,048,576` B), `./target/release/af-provider-exec-bench --iterations 1000` Bun/Node 대비 우위, parity 골든 픽스처 100% 통과. |
| **`O6`–`O7`** | 형식 모델·적합성·메모리 상한 | `python3 -I design/model/abort_model.py`, `gates_model.py` (diff 0, 반례 0건) + `harness_unship_model.py` 반례 0건, E-1–E-12 원장 바이트 차이 0, `bench-desk-memory.mjs --scenario bots-all --json` 상한 준수. |
| **`O8`** | Hyrum's Law UI DOM 오라클 | 1차 화면 DOM·접근성 트리에 내부 구현어(`shim`, `boost`, `teamwork`, `L0`–`L3`, 원시 `reasonCode`) 노출 0건 및 `ADR-0005` Appendix 확정 한글 용어 일치. |
| **`O9`** | `ShimRegistry` 2단계 Unship 오라클 | `af-provider-exec shim-report`가 무트래픽/미완성 UTC 버킷 및 `bypassed == 0`(`unavailable` 전용) 상태를 `insufficient_exposure`로 분류하고, 연속 N일 완전 버킷 + `evaluations >= min_evaluations` + `bypassed > 0` + `firings == 0`일 때만 삭제 후보를 출력(자동 삭제 0건). |
| **`O10`** | GitHub CI 비활성 준수 | `gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[].state'` 전부 `disabled_manually` (2026-12-02 전). |
| **`O11`** | **3-토폴로지 인식론적 정직성 & 비용 상한 오라클** *(신설)* | 합성 더블 테스트에서 T1/T2는 `single_vendor_self_critique` / `cross_model_advisory`로만 표기되고 `af` `run.done`을 위조하지 않으며, T3에서만 2-프로바이더 독립 `review`를 통과한다. `maxRounds`/`maxBranches <= 3`/`tokenBudget` 초과 시 fail-closed 정지. |

### 5.2 장치를 끄면 실패하는 6대 부정 시험 (Kill-the-Guard Negative Tests)

1. **1-프로바이더 2표 위조 가드 해제 시 실패:** T1(`claude` 단독)에서 `independentReviewerCount >= 2` 허용 시도 → 반드시 실패해야 함 (`ADR-0004 D4-B`).
2. **`parallel@1` / `workerModel` Linux 격리 가드 해제 시 실패:** macOS(`managed.supported === false`)에서 `parallel@1` 또는 `workerModel` 위임 시도 → 가드 off 시 허용되는 버그가 재발함을 증명하고 on 시 `unsupported_platform`으로 차단(`delegation-capabilities.ts`, `af-delegation.ts`, `adapters.ts`).
3. **Class A 예산/분기 상한 가드 해제 시 실패:** `branches = 4` 또는 `tokenBudget` 초과·`sideEffect = 1` 쓰기 도구 호출 → 즉시 거부(`0` 부작용) 확인.
4. **승인 CAS 및 `payloadSha256` 결속 가드 해제 시 실패:** 두 탭 동시 승인 또는 승인 후 `acceptance` 문구 변조 시 실행 0회 확인.
5. **`AFDESK_B_OFF=1` / 확장 삭제 가드 해제 시 실패:** 확장 부재 상태에서 우회 로드 또는 진행 중 라운드 고아 잔류 시 실패 확인.
6. **Hyrum UI 금지어 필터 해제 시 실패:** 기본 화면 토스트·카드에 `shim`/`L0`/`run.done` 주입 시 DOM 테스트 실패 확인.

### 5.3 로컬 실버그 픽스처 #1 평가 프로토콜 (Web vs GPUI 취소 QA 불일치)

- **픽스처 #1 근거 위치:**
  - Web: [app/apps/web/src/components/qa/qa-helpers.ts:105-119](../../../app/apps/web/src/components/qa/qa-helpers.ts#L105-L119) — `summarizeQaOverallStatus()`가 `latest?.state === "unknown"`만 확인하고 `latest?.state === "cancelled"`를 처리하지 않아 `"queued"`(`"대기"`)를 반환함.
  - GPUI: [experiments/desk-gpui/crates/desk-gpui/src/qa_state.rs:177](../../../experiments/desk-gpui/crates/desk-gpui/src/qa_state.rs#L177) — `overall_qa_verdict()`가 `QaJobState::Cancelled => has_blocked = true`로 `OverallQaVerdict::Blocked`(`"판정 못 함"`)를 반환함.
- **공통 재현 테스트 계약 (합성 입력 픽스처 1종으로 양쪽 검증):**
  - 입력: `requiredPlatforms = ["web", "gpui"]`, `web` 최신 attempt `state = "cancelled"`(또는 `"unknown"`/`"reported"` 조합) + `gpui` 동일 attempt `state = "cancelled"`.
  - 기대 불변식: 동일 QA 상태 JSON 입력에 대해 Web `summarizeQaOverallStatus()`와 GPUI `overall_qa_verdict()`의 정규화 판정이 **항상 1:1 일치**해야 한다(단, 취소 시 `"blocked"`로 통일할지 별도 `"cancelled"`로 통일할지는 해당 버그 수정 이슈의 계약에 따름).
- **Ablation(제거) 가치 입증 프로토콜 (사람 수동 실행 전용 — CI 유료 호출 금지):**
  - 동일 버그 질의("QA 실행을 취소했는데 Web은 대기, GPUI는 판정 못 함으로 표시하는 원인과 공통 재현 테스트 제안")를 **(a) 단일 패스(Class B OFF)**, **(b) T1 1-LLM `/boost`**, **(c) T2/T3 교차 `/boost`**로 각각 수동 실행한다.
  - 측정 지표: ① 두 파일(`qa-helpers.ts:105-119`, `qa_state.rs:177`) 동시 적중률, ② 거짓 양성(없는 심볼/경로 인용) 건수, ③ 작업당 토큰·비용(cost-per-task) 및 P90 지연 시간.
  - **Unship 판단 기준:** 단일 패스(a)가 (b)/(c)와 동일한 정확도를 더 낮은 비용으로 안정적으로 달성하면 해당 `prompt_shim`은 `ShimRegistry` 후보 검토를 거쳐 삭제한다.

### 5.4 본 설계 이후 별도 이슈·브랜치로 분리 실행할 선행 패키지 3건
0. **패키지 P-PRE-0 (기존 기준선 드리프트 100% 녹색화 — 최우선):** [`app/apps/server/test/p5-wave2-integration.test.ts:91`](../../../app/apps/server/test/p5-wave2-integration.test.ts#L91)(및 인접 `role-packs` 개수 검증 `:96`)의 드리프트 실패를 실제 `ADR-0004` 정본 카탈로그 수와 정렬해 수정 전 기준선을 85/85 통과 상태로 먼저 복구한다.
1. **패키지 P-PRE-1 (`parallel@1` `--managed` 사전 검사 정합):** `delegation-capabilities.ts`, `af-delegation.ts`, `adapters.ts` 3곳에 `parallel@1` 누락 보완 및 부정 시험 추가.
2. **패키지 P-PRE-2 (Web vs GPUI 취소 QA 판정 불일치 수정 + 공통 재현 픽스처):** `qa-helpers.ts`와 `qa_state.rs` 판정 일관성 계약 확정 후 수정 및 회귀 테스트 추가.

---

## 6. Review Alpha (`verifiedScope` vs `unverifiedScope`)

### `verifiedScope` (본 설계 작성 시 직접 확인한 파일·명령·수치)
- **Git 기준:** `main` 브랜치 `c02613f7` (`git status --short`, `git log -n 5 --oneline` 확인).
- **형식 모델 실행:** `python3 -I design/model/gates_model.py` 실행 — `결과: 기대대로`, `변이 검출: 5 / 5` (반례 0건).
- **Rust 바이너리 실측:** `stat -f%z target/release/af-provider-exec` = `521,664` bytes (`509.44 KiB`), `cargo tree -p af-provider-exec` = 외부 크레이트 0개.
- **수정 전 기준선 검증 실행 (`c02613f7`):**
  - `cargo test -p af-provider-exec` (50/50 통과: 단위 42 + CLI 통합 8)
  - `cargo test --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui qa_state` (4/4 통과, 192 filtered out)
  - `pnpm --dir app lint` (exit 0: `biome check .` 3,102 files / 24 warnings / 0 errors + 6종 경계/안티슬롭 린터 전부 0 violations)
  - Vitest 7개 기준선 파일 (84 passed / 1 failed: `provider-exec-parity` 13/13, `execution-envelope` 14/14, `qa-tab` 12/12, `p1a-delegation-hardening` 9/9, `af-scope-fail-closed` 30/30, `ext-unship-fitness` 4/4, `p5-wave2-integration` 2/3 — `:91` `expected 35 to be 17` 기존 드리프트 포착)
- **실코드 직접 열람 검증:**
  - `app/apps/server/src/extensions/{capability-gate.ts,loader.ts,unship-guard.ts,shim-registry.ts}`
  - `app/apps/server/src/bots/af-delegation/{delegation-capabilities.ts:175-205,af-delegation.ts:895-935}`
  - `app/apps/server/src/bots/p45-wiring/adapters.ts:805-850`
  - `app/apps/server/src/bots/rooms/room-router.ts:75-125`
  - `app/apps/server/src/db/schema-p5.ts:90-125`
  - `app/packages/contracts/src/p5-mcp-ext.ts:1-176`
  - `app/packages/providers/src/util/{execution-envelope.ts:1-60,envelope-validate.ts:1-60}`, `{claude,codex,agy}/adapter.ts`
  - `app/scripts/{lint-single-core.mjs:1-120,lint-anti-slop.mjs:1-55}`, `app/apps/{cli,desktop}/scripts/copy-assets.mjs`
  - `crates/af-provider-exec/src/{scope.rs:1-50,envelope.rs:1-45,shim_report.rs:175-260}`
  - `app/apps/web/src/components/qa/qa-helpers.ts:95-130`, `experiments/desk-gpui/crates/desk-gpui/src/qa_state.rs:140-215`
  - `../agentFlow/assets/compositions/{figure-out,bugfix}/1.yaml`, `opt-in/{orchestrate,parallel}/1.yaml`
  - `../agentFlow/crates/af-review/src/launch.rs:1-35`, `../agentFlow/crates/af-cli/src/{review.rs:410-445,1540-1570, start.rs:3805-3830, managed.rs:872-905}`
  - `docs/adr/0001`–`0005`, `design/SPEC/{IMPLEMENTER-GUIDE.md,CONTRACTS.md,P5-DELETABLE-HARNESS-RUST.md}`, 및 로컬 발표 정리 HTML 전문.

### `unverifiedScope` (본 설계 단계에서 미실행·향후 검증 항목)
- `python3 -I design/model/abort_model.py` (~20분 전수 탐색)은 본 세션에서 ~6분 경과 후 취소해 직접 완료 출력을 확인하지 않음(단, `abort_model.py` 파일 자체는 무수정).
- `pnpm --dir app test` 전체 스위트, `conformance-e1-e7.test.ts`, `conformance-e8-e12.test.ts`, `cargo test` 전체 워크스페이스 미실행(본 작업은 신규 설계 노트 1건 생성으로 프로덕션 코드 변경 없음).
- `agy acp --stdio` 실제 바이너리 기동 및 라이브 `initialize` JSON-RPC 페이로드 미캡처(유료/외부 계정 부작용 방지 원칙).
- 유료 LLM 실호출 기반의 픽스처 #1 Ablation 정량 벤치마크(단일 패스 vs T1 vs T2/T3의 실제 결함 탐지율·토큰 비용) 미실행(사람 수동 평가 범위).
- 신규 형식 모델 `design/model/harness_unship_model.py` 및 `extensions/ext-harness-{boost,teamwork}/` 구현 코드는 아직 미작성 상태이며, 후속 이슈·브랜치 단위로 착수해야 한다.
