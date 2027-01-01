---
status: accepted
date: 2026-11-26
scope: agentflow-desk
---

# ADR-0004: 봇 템플릿·모델 라우팅·코딩 위임 단일 코어 경화·채널 보안 및 업스트림 동기화 결정

> `1c2b7368e` 이후 TS 서버 경로는 삭제됨. 현재 위치는 봇 라우트 `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`, 채널·웹훅·인바운드 이메일·커넥터 라우트 `routes_batch3/channels_connectors.rs`, `af` 호출기 `af_exec.rs`, 코딩 위임 `features/af_cli/delegation.rs`(`start_af_delegation`)와 `af-desk-db/src/af_delegations.rs`다. 템플릿·역할 팩 목록(`GET /api/bots/templates`, `/api/bots/role-packs`)은 `routes_batch3/bot_templates.rs`가 `bot_templates_catalog.json`에서 읽어 돌려준다. 지금 목록은 템플릿 37종, 분류 7개, 역할 팩 6종, 추천 팩 8종이다. 아래의 25종·6개 분류는 결정 당시 수다. 내장 스킬 자동 핀은 `af-desk-db-bots/src/bot_home_skills.rs`, 행동 정책은 `af-desk-db-bots/src/bot_policy.rs`(`decide`), 모델 단가는 `af-desk-db-base/src/read.rs`(`PRICE_CATALOGS`), 메신저 송신 검사는 `routes_batch3/connectors_runtime.rs`(`guarded_connector_request`)에 있다. `wake-provenance.ts`의 Rust 대응은 [미확인]. `crates/af-provider-exec`는 삭제됐다(ADR-0002). `app/apps/web` 경로는 그대로 있다. 아래 본문의 경로는 결정 당시 근거로 둔다.

3-모델 적대적 리뷰(GPT-6.2-Astra High, Opus 5.5 High, 소유자·장기 유지보수자 관점 Fable 5.2 High)에서 확정한 봇 팩·템플릿, 역할별 모델 라우팅, 코딩 위임 단일 코어 경화, 채널·커넥터 보안, CodeDen 업스트림 동기화 및 순수 Rust 핫패스 적용 결정을 본 ADR로 고정한다. 기존 절대 규칙(`AGENTS.md`), 코드 품질·`no-comments` 원칙(`docs/adr/0001-coding-and-design-principles.md`), 삭제 가능한 하네스·순수 Rust 코어(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`), UI 문구·명칭 기준(`docs/adr/0003-ui-copy-and-naming.md`), 코딩 계약(`design/SPEC/CONTRACTS.md` §3.4·§26), 비코딩 봇 불변식(`design/SPEC/P4-BOT-PLATFORM.md` §0–§2.1)과 함께 적용한다.

## 1. 핵심 결정 요약표 (`D1`–`D5`, 업스트림·Rust 게이트)

| 항목 | 확정 채택안 | 보류·영구 거부 | 핵심 근거 및 적용 경계 |
|---|---|---|---|
| **D1: 봇 팩·템플릿, 스킬 자동 핀, 한국어 UX** | 추천 팩 8종·템플릿 갤러리 25종(6개 분류) 전체에 SHA-256 트리 검증된 비실행 Markdown `SKILL.md`를 포함한다. 소유자 승인 설치 경로에서만 검증된 내장 스킬을 `pinned_by = 'owner'`로 자동 핀하고, UI 다국어와 런타임 한국어 작성 지침은 저장된 `SOUL`·`packSha256`·`policy_epoch`를 변경하지 않는다. | 비내장·가져온 스킬 자동 핀 거부, 스타터 칩 자동 제출 금지, 저장 `SOUL` 변이 금지 | `builtin-packs.ts`, `builtin-template-catalog.ts`, `builtin-skill-autopin.ts`, `locale-instructions.ts`, `routes/bots.ts`, `bot-pack-copy.ts` |
| **D2: 역할별 모델 라우팅 UX (`D2-B`)** | `bot-routing-panel.tsx`에 `bot_turn` 슬롯 노출, `bindings[0]` 묵시 선택 제거, 공용 바인딩 인플레이스 수정 경고 및 봇 전용 복사본 생성을 채택한다. | `D2-A` 유계 읽기 전용 병렬 리뷰(`<= 3` 분기 + 종합, `side_effect = 0`)는 Phase 2 보류; Desk TS 무제한 다중 모델 오케스트레이션 영구 거부 | `bot-routing-panel.tsx`, `bot-routing-copy.ts`, `bot-store.ts`(`upsertProviderBinding` 교차 봇 `policy_epoch` 무효화 방지) |
| **D3·D4: 코딩 위임 경화 (`Phase 1a`) 및 `af` 배선 (`Phase 1`)** | 4대 코어 결함 수정 후 `invoke.ts` 단일 진입점으로 `--composition`·`--provider`·`--model worker=...`·`--effort worker=...`·`--managed`를 `ADR-0002 C-2`(`claude \| codex`) 범위 안에서 배선한다. Linux Landlock managed와 macOS Seatbelt reviewer 가용성을 분리한다. | `D4-B` 영구 거부: Desk 자체 코딩 `DONE` 판정 금지(`I1`·`run.done` 단일성), 동일 프로바이더에 독립 리뷰어 2표 부여 금지 | `af-delegation.ts`, `delegation-capabilities.ts`, `adapters.ts`, `run-driver.ts`, `run-fsm.ts`, `bot-live-run.ts`, `CONTRACTS.md` §3.4·§26.2, `P4-BOT-PLATFORM.md` §2.1 |
| **D5: 채널·커넥터 보안 경화 및 확장** | 메신저 송신을 IP 고정 HTTPS(`SafeEgressGuard`)로 교체하고, 읽기 전용 인바운드 이메일 트리거(`taint = 1`, `authorityCeiling = 1`, 승인 명령 `403`)와 기존 `SignedWebhookIngress` 상태·소유자 설정 MCP/커넥터 카탈로그 UI를 노출한다. | 메신저 bare `fetch` 제거, 이메일 승인·외부 송신 금지, 외부 제품 코드·식별자·브랜드명 혼입 금지(`P4-BOT-PLATFORM.md:6`) | `connector-types.ts`, `inbound-email-trigger.ts`, `webhook-ingress.ts`, `routes/channels.ts`, `routes/channels.tsx`, `connector-catalog.tsx` |
| **CodeDen 업스트림 동기화 (`#672`–`#677`)** | `#677`(GPT-6.2 가격) 반영, `#676`(지연 응답 큐 정체 복구 + 비사용자 중복 큐잉 시 기존 `queuedMessageId` 반환) 포크 적응, `app/UPSTREAM` 기록 및 가드 워터마크 `#671 → #677` 상향. | Factory/`T9`(`#672`, `#674`/`#673`) 및 프로젝트 간 공유 상태(`#596`) 거부 | `prices.ts`, `session-service.ts`, `af/wake-provenance.ts`, `queued-messages.tsx`, `app/UPSTREAM`, `codeden-upstream-issues-guard.md` |
| **순수 Rust 핫패스·크기·속도 게이트** | 단일 크레이트 `crates/af-provider-exec`(`#![forbid(unsafe_code)]`, `std` 전용, `< 1 MiB` 상한 / `<= 512 KiB` 목표, `bench --iterations 1000`에서 `bun`·`node`/TSRS보다 빠름) 재확인 및 신규 핫패스 프리미티브 재사용·`*.hot.ts` 할당 0 강제. | 두 번째 Rust 크레이트 신설 거부, Rust 내 SQLite·상태 기계 배치 거부, JS 중복 검증 거부 | `crates/af-provider-exec`, `@codeden/providers`, `*.hot.ts`, `ADR-0002` §2.6 |

---

## 2. 세부 아키텍처 결정

### 2.1 D1: 봇 팩·템플릿 기본값, 스킬 자동 핀, 한국어 설명·응답 (`write-for-work` / `ADR-0003`)

- **실제 비실행 Markdown 스킬 기본 탑재:** 내장 추천 팩 8종(`research_watch`, `content_studio`, `inbox_triage`, `ops_incident`, `data_analyst`, `coding_coordinator`, `tinkerbot`, `eggbot`, `app/apps/server/src/bots/scenarios/builtin-packs.ts`)과 템플릿 갤러리 25종(17종에서 25종으로 확장, `BOT_TEMPLATE_CATEGORIES` 6개 분류 전체 포괄 — 지원·문의 분류, 배포 상태 감시, 기획·문서 최신화, 범용 코디네이터 포함, `app/apps/server/src/bots/scenarios/builtin-template-catalog.ts`) 모두에 SHA-256 트리가 검증된 실제 비실행 Markdown `SKILL.md`를 묶는다. 빈 `skills: []`와 실행 가능 스크립트 파일은 허용하지 않는다.
- **내장 스킬 한정 자동 핀 (`builtin-skill-autopin.ts`):** `app/apps/server/src/routes/bots.ts`의 `provisionFromPack`은 소유자가 승인한 설치 경로(`createBot` 직후) 안에서만 `autoPinBuiltinPackSkills`를 호출한다. 자동 핀 대상은 `BUILTIN_SKILL_EXPECTED_TREES`에 등록되고, `treeSha256`·`gitCommit`·`scriptsInert === true` 및 디스크 트리 검증(`scanSkillTreeOnDisk` · `@codeden/providers` `verifySkillManifest` / `af-provider-exec verify-skill-manifest`)을 모두 통과한 내장 스킬로 한정한다. 검증을 통과한 스킬만 `SkillCatalogStore.pinSkillMetadata`로 `pinned_by = 'owner'`를 기록하며, 재실행 시 중복 행을 만들지 않는다. 변조된 `treeSha256`이나 디스크 불일치는 fail-closed(`409`)로 거부하고, 비내장·외부 가져오기 스킬은 스테이징(`bot_skill_staging`) 비신뢰 상태로 남긴다.
- **설치 불변식 및 스타터 칩 비자동 실행:** 모든 내장 팩·템플릿은 `autonomyLevel: 0`, `bindingId: null`(`providerBinding: null`), `routines[].paused: true`, `scriptsInert: true`, `enabledCapabilities: []`를 불변식으로 유지한다. 대화가 비어 있을 때(`botRuns.length === 0`) 표시하는 스타터 프롬프트 칩(`bot-workspace.tsx`)은 입력창 텍스트(`runPrompt`)만 채우며 절대 자동 제출하지 않는다. 단, 설치 이후 L0 실행 게이팅은 `docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`(`DC2`)에 따라 모델 호출 일괄 선차단이 아니라 제안 도구별 닫힌 `ActionClass`·`decide()` 행동 단위 정책으로 적용한다(활성 봇의 일반 대화·허용 읽기 허용, 부작용·L0 미검증 원격 읽기·파일 초안 저장은 `WAITING_APPROVAL` 확인 및 1회 CAS 소비 후 실행 재개; 위 팩 설치 fail-closed 불변식은 그대로 보존한다).
- **저장 해시 불변 UI 다국어화:** `app/apps/web/src/lib/i18n/messages/en-pages.ts`, `ko-pages.ts`, `app/apps/web/src/components/bots/bot-pack-copy.ts`는 `ADR-0003`과 `write-for-work` 기준에 맞춰 8종 추천 팩·봇 설명과 스타터 문구를 `en`/`ko`로 표시한다. 커스텀·가져오기 팩은 원본 `title`/`summary`를 그대로 표시한다. 언어 전환은 표시 계층에만 적용되며 저장된 `SOUL`(`soul_sha256`), `packSha256`, `policy_epoch`를 변경하지 않는다.
- **런타임 한국어 작성 지침 주입 (`locale-instructions.ts`):** `POST /:botId/runs`는 `settings.appearance.language === "ko"`일 때 `app/apps/server/src/bots/runtime/locale-instructions.ts`의 `applyUiLocaleInstructions`를 호출해 결정적 `ADR-0003`·`write-for-work` 한국어 작성 규칙 블록(`localeBlockSha256`)을 실행 시점 지침에만 덧붙인다. 표시 언어 경계는 `docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`(`DC5`) 및 개정된 `ADR-0003` 원칙 2·5를 따라 기본 화면·일반 응답에서 내부 프로토콜 식별자·해시·원문 영수증 노출을 격리한다(접힌 `진단` 서랍 및 명시적 기술 요청 원문에서만 보존). 저장된 `SOUL`, 팩 해시, `policy_epoch`는 수정하지 않으며, 영어(`"en"`) 및 기타 로케일에서는 `instructionsMd`를 바이트 단위로 그대로 유지한다(`localeBlockSha256: null`).

### 2.2 D2: 역할별 모델 라우팅 UX (`D2-B`) 및 단계적 병렬 리뷰 (`D2-A` 보류)

- **채택 (`D2-B`, DB 스키마 무변경):** `app/apps/web/src/components/bots/bot-routing-panel.tsx`(및 로컬 복사·문구 헬퍼 `bot-routing-copy.ts`)를 아래 4가지로 개편한다.
  1. `STEP_SLOT_OPTIONS`에 `bot_turn`을 추가해 `bot_turn`, `bot_draft`, `bot_polish`, `bot_media` 4개 슬롯 전체(`app/apps/server/src/routes/bots.ts:222`, `app/packages/contracts/src/routing.ts`)를 노출하고, `image`·`video`·`speech`·`document`·`text` 등 미디어·문서·텍스트 역할 역량 요구(`requiredCaps`·미디어 파라미터)와 함께 명시적으로 구분한다.
  2. `handleAddStep`의 묵시적 `bindings[0]` 사전 선택을 제거하고 `bindingId: ""`로 초기화해 사용자가 바인딩을 직접 고르기 전까지 저장을 막는다.
  3. `app/apps/server/src/bots/core/bot-store.ts`의 `upsertProviderBinding`은 기존 `bindingId`를 수정할 때 해당 바인딩을 참조하는 모든 비아카이브 봇의 `policy_epoch`를 올리고 미결 승인을 무효화한다. 이를 막기 위해 기존 공용 바인딩 인플레이스 수정 시 경고를 띄우고, 봇 범위의 새 `bindingId`를 생성하는 원클릭 복사본 생성(`buildBotScopedBindingId`)을 제공한다.
  4. 단일 모델(`bot_turn`)·2단계 작성/검토(`bot_draft` → `bot_polish`) 같은 빠른 역할 프리셋을 제공하되 기존 `data-testid` 호환성을 유지한다.
- **Phase 2 보류 (`D2-A`):** 비코딩 분석·리뷰 전용 유계 읽기 전용 병렬 팬아웃(`<= 3` 분기 + 종합, `side_effect = 0` 강제, 코딩 `run.done` 경로 배제)은 Phase 2로 미룬다. Desk TypeScript 계층에 무제한 다중 모델 오케스트레이션을 두는 안은 영구 거부한다.

### 2.3 D3·D4: 코딩 위임 단일 코어 경화 (`Phase 1a`) 및 `af` 오케스트레이션 배선 (`Phase 1`)

- **Phase 1a — 4대 코어 결함 경화:**
  1. **대상 `(runId, stepId)` 결속 승인 검증:** `app/apps/server/src/bots/af-delegation/af-delegation.ts`의 `OwnerApprovalVerifier`와 `app/apps/server/src/bots/p45-wiring/adapters.ts`가 DB 행의 `row.run_id`를 맹신해 소비하던 결함을 닫는다. 호출 시점의 `(runId, stepId)`를 명시 전달하고 `row.run_id === input.runId`(저장 시 `row.action_id === input.stepId` 포함) 일치를 검증한 뒤에만 CAS 소비한다.
  2. **결정적 CLI 거부 vs 타임아웃/`uncertain` 분리 및 고아 `PENDING` 정리:** `af start`의 결정적 거부(`composition_required`, 인자 오류 등)는 `reasonCode`와 함께 `FAILED`로 확정하고, 전송 타임아웃·불확실 오류만 `P4-BOT-PLATFORM.md` `I9`에 따라 `uncertain`·`NEEDS_YOU`로 분류한다. `app/apps/server/src/bots/p45-wiring/run-driver.ts`는 `af_run_id IS NULL` 상태로 남은 `PENDING` 위임 행을 드레인·재조정하며, `af-delegation.ts`의 `isAutomationDelegationProvenance`는 `channel:<provider>` 출처를 자동화 위임 출처로 정확히 분류한다.
  3. **재기동 크래시 복구 시 활성 `af_run_id` 보존:** `app/apps/server/src/bots/runtime/run-fsm.ts`의 `recoverAfterCrash`는 `executing` 스텝이 `kind === 'af_delegate'`이고 `af_delegations`에 null이 아닌 `af_run_id`가 기록되어 있으면 `uncertain`/`NEEDS_YOU`로 뒤집지 않고 `WAITING_DELEGATION`을 유지한다. 복구 중에도 `af abort`는 호출하지 않으며(`I1`, `M-07`), 다음 폴링이 새 `af status` CLI 읽기로 실제 상태를 수렴한다.
  4. **단일 소유자 승인 (`WAITING_APPROVAL`):** `app/apps/server/src/bots/runtime/bot-live-run.ts`에서 `delegate()`가 `outcome === "ask"`를 반환하면 `NEEDS_YOU`가 아니라 `WAITING_APPROVAL`(`ALLOWED_RUN_TRANSITIONS`: `RUNNING → WAITING_APPROVAL → RUNNING`)로 전이한다. 이로써 1회의 `af_delegate` 승인만으로 재개되며 별도 `resume_run` 이중 승인을 요구하지 않는다(`NEEDS_YOU`는 `uncertain`·실패·taint 복구 전용으로 유지한다). 이 `WAITING_APPROVAL` 1회 CAS 소비 후 실행 재개 모델은 `docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`(`DC2`)에 따라 L0 행동 단위 승인 전반에도 동일하게 적용한다(확인 대기 중 독립 대화 턴 허용, 대기 중인 run의 새 스텝 실행 금지).
- **Phase 1 — `af` CLI 오케스트레이션 배선 (`D3-B` / `D4-Phase-1`):**
  - `AfDelegationRequest`, `ControlBridgePort.submitRun`, `adapters.ts`가 `app/apps/server/src/af/invoke.ts` 단일 진입점을 통해 `--composition`(미지정 시 기본 `core-stage1@1`), `--provider`, `--model worker=<model>`, `--effort worker=<level>`, `--managed`를 전달한다.
  - `ADR-0002 C-2`를 엄격히 준수해 `workerProvider`는 **`claude | codex` 2종만** 허용하며 `unscoped` 프로바이더를 거부한다. `agentFlow/crates/af-cli/src/start.rs` 규칙에 맞춰 `--effort worker=...`는 `--model worker=...`가 있을 때만 전달하고, `orchestrate@1` 또는 `--model worker=...`에는 `--managed`를 강제한다.
  - `app/apps/server/src/bots/af-delegation/delegation-capabilities.ts`를 신설하고 `app/apps/server/src/routes/bots.ts`의 읽기 전용 `GET /api/bots/delegation/capabilities` 및 `app/apps/server/src/af/containment.ts`(`landlockAbi` 보존)와 연결해, 호스트의 Linux Landlock ABI `>= 6` 기반 `managed` 가용성(`managed.rs:879`)과 Linux Landlock / macOS Seatbelt 기반 공식 `reviewer` 가용성(`doctor.rs:653`)을 분리 판정한다. 웹 UI가 OS 이름만으로 기능을 추정하지 않는다.
  - 계약 보완: `design/SPEC/CONTRACTS.md` §3.4·§26.2에 `--composition`·`--model`·`--effort`·`--managed` 인자 규약을 보완하되 3-튜플 원문 승인 해시 `JSON.stringify([repoId, rawTask, rawAcceptance])`는 그대로 유지한다. `design/SPEC/P4-BOT-PLATFORM.md` §2.1에 크래시 복구 시 비-null `af_run_id` 위임의 `WAITING_DELEGATION` 보존 규칙을 보완한다. 중단·게이트 모델(지금 `design/model/src/bin/abort_model.rs`, `gates_model.rs`)은 변경하지 않는다.
- **영구 거부 (`D4-B`):** Desk가 자체 판단으로 코딩 `DONE`을 선언하는 안(`AGENTS.md` §3·`I1` 위반: 코딩 완료는 `af` `run.done`뿐)과 동일 프로바이더에 독립 리뷰어 2표를 부여하는 안(`CONTRACTS.md` 교차 프로바이더 리뷰어 독립성 위반; Fable 5.2가 단일 코어 소유권과 `claude | codex` 엄격 분리를 최종 확정)은 영구 폐기한다.

### 2.4 D5: 채널·커넥터 보안 경화 및 확장

- **메신저 DNS 리바인딩 방어 (`connector-types.ts`):** `app/apps/server/src/channels/connector-types.ts`의 `createDefaultMessengerTransport`에서 검사 후 DNS를 재조회하는 전역 `fetch` 호출을 제거한다. 대신 `node:https` 요청과 `createSafeEgressGuard`(`pinned-https-stream` 패턴, `lookup: guard.lookup`, `agent: false`, SNI `servername`) 기반 IP 고정 HTTPS 송신으로 교체하고, 3xx 리다이렉트 엄격 거부(`redirect_blocked`), 전체 요청 타임아웃, 응답 바이트 상한(`maxResponseBytes`)을 강제한다. 단위 테스트용 주입 `transport` 호환성은 유지한다.
- **읽기 전용 인바운드 이메일 트리거 가드 및 미리보기 엔드포인트 (`inbound-email-trigger.ts`):** `app/apps/server/src/channels/inbound-email-trigger.ts`는 결정적 정규화·가드로 동작하며 항상 `taint = 1`, `authorityCeiling = 1`(`read_and_draft`), `canApprove = false`, `canSendOutbound = false`를 강제한다. 현 단계에서는 `POST /api/channels/inbound/email/preview` 검증·시뮬레이션 엔드포인트와 `assertInboundEmailActionAllowed` 가드 모듈을 제공하며, 실 메일함(IMAP/SMTP) 수집 배선은 후속 단계에서 본 가드를 경유해 연결한다. 봉투 검증은 Rust/TS 쌍둥이 `@codeden/providers` `validateSubscriptionEnvelope`에 위임한다. 이메일은 암호학적 발신자 서명 승인 채널이 아니므로 슬래시·접두사·괄호·단독·중첩/들여쓰기 인용·NFKC 전각·불투명 `act_*` 참조를 포함한 모든 승인·티켓·재개·서명 명령을 `403 email_approval_channel_forbidden`으로 거부한다.
- **Webhook Ingress 공개 상태 및 소유자 설정 MCP/커넥터 카탈로그 UI:** 기존 `SignedWebhookIngress`(`app/apps/server/src/channels/webhook-ingress.ts`)를 복제하지 않고 비밀이 빠진 `getPublicStatus()`와 로컬 전용 라우트(`app/apps/server/src/routes/channels.ts`)로 Webhook Ingress와 인바운드 이메일 트리거 상태를 노출한다. `app/apps/web/src/routes/channels.tsx`와 `app/apps/web/src/components/channels/connector-catalog.tsx`는 기존 4개 메신저 탭을 유지한 채 `커넥터·MCP` 탭을 추가해 Webhook Ingress 카드, 인바운드 이메일 읽기 전용 카드, 소유자 설정 범용 HTTPS/SSE/stdio MCP 슬롯 카탈로그를 제공한다. 외부 프로젝트 코드·식별자·브랜드명은 일절 넣지 않는다(`P4-BOT-PLATFORM.md:6`).

### 2.5 CodeDen 업스트림 동기화 정책 (`#672`–`#677`)

> 대체([`ADR-0006`](./0006-end-codeden-upstream-and-strangler-rust-api-migration.md)): 2026-11-27부로 CodeDen 업스트림 PR·`app/UPSTREAM` 정기 동기화를 종료하고 필요 기능만 선별 체리픽 또는 클린룸 도입한다.

- **채택 (`#677`):** `leonvanzyl/codeden` PR `#677`의 `gpt-6.2-astra`(`[8, 40, 0.4, 0]`)와 `gpt-6.2-sol`(`[2, 10, 0.1, 0]`) 단가를 `app/apps/server/src/services/usage/prices.ts`, `usage-units.test.ts`, `app/changes/gpt-6.2-prices.md`에 반영한다.
- **포크 적응 (`#676`, `#657` 수정):** `app/apps/server/src/services/sessions/session-service.ts`에 지연 응답 송신 복구(`mayHaveStarted` + `turnCount` 검사)와 비사용자 중복 큐잉 제거를 이식하되, 포크의 `app/apps/server/src/af/wake-provenance.ts`가 의존하는 `queuedMessageId` 계약이 깨지지 않도록 중복 스킵 시 `undefined`가 아닌 **기존 대기 메시지의 `queuedMessageId`**를 반환한다. `app/apps/web/src/components/thread/queued-messages.tsx`에 대기 경과 시간 표시를 반영한다.
- **추적 메타데이터 및 워터마크:** `app/UPSTREAM`에 `#676`과 `#677`의 40자 전체 커밋 SHA를 `upstream-unmerged` 항목으로 기록하고, `design/SPEC/notes/codeden-upstream-issues-guard.md` 워터마크를 `#671`에서 `#677`로 올린다(`#668`·`#669`·`#671`·`#675`는 포크 기반영).
- **거부:** `T9` 정책상 비활성화된 Factory 관련 항목(`#672`, `#674`/`#673`)과 프로젝트 상태 격리(`S-1`–`S-4`)를 깨는 프로젝트 간 공유 상태(`#596`)는 유입하지 않는다.

### 2.6 순수 Rust 핫패스·속도·크기 게이트 (`ADR-0002 §2.6` 연계 재확인)

> 이 절의 `af-provider-exec`와 TS 쌍둥이, `*.hot.ts`는 모두 삭제됐다. 지금 크기 검사는 `tools/check-adr-ci.sh` Stage 6(Gate G1)이 맡는다. 남는 규칙은 하나다. 같은 검증 로직을 두 언어로 나눠 쓰지 않는다.

- **단일 크레이트·무의존성·크기 상한 재확인:** `crates/af-provider-exec`는 `#![forbid(unsafe_code)]`, 외부 크레이트 0개(`std` 전용), `[profile.release]` 크기 최적화 설정을 유지한다. 릴리스 바이너리 크기는 절대 상한 **`< 1 MiB` (`< 1,048,576` B)**, 목표 **`<= 512 KiB`**(기준선 `471,056` B / `460.0 KiB`)를 게이트로 집행한다.
- **속도 게이트 (`af-provider-exec-bench --iterations 1000`):** `./target/release/af-provider-exec-bench --iterations 1000`은 결정적 핫패스 프리미티브 전반에서 `bun`과 `node`/TSRS 양쪽보다 엄격히 빨라야 하며 성능 회귀 0건을 유지한다.
- **신규 핫패스 재사용 및 `*.hot.ts` 할당 0 규율:** 채널·이메일·스킬·코딩 위임 경로는 `af-provider-exec` 프리미티브 및 `@codeden/providers` 쌍둥이(`check-egress-ip`, `validate-envelope`, `verify-skill-manifest`, `check-scope`, `redact-mcp-target`)를 단일 원천(`ssrf-policy.ts` 위임 포함)으로 재사용하며 동일 검증 로직을 JS로 중복 작성하지 않는다. 고빈도 TS 루프(보드 투영, 틱 드레인, 스냅샷 델타 등)는 `*.hot.ts`로 격리하고 틱당 힙 할당과 타이머 생성을 0으로 유지한다(`lint-renderer-memory.mjs`, `lint-anti-slop.mjs`).

---

## 3. 버린 대안 (Rejected Alternatives)

1. **Desk 자체 코딩 `DONE` 판정 (`D4-B`):** `AGENTS.md` §3과 `P4-BOT-PLATFORM.md` `I1`의 `run.done` 단일 완료 진실 원칙을 정면 위반하므로 영구 폐기한다.
2. **동일 프로바이더에 독립 리뷰어 2표 부여 (`D4-B`):** `CONTRACTS.md`의 교차 프로바이더 리뷰어 독립성과 `ADR-0002 C-2`(`claude | codex` 분리)를 훼손하므로 영구 폐기한다.
3. **Desk TypeScript 내 무제한 다중 모델 오케스트레이션 (`D2-A` 범위 확대):** 단일 코어 경계와 비용·루프 통제를 무너뜨리므로 폐기한다(비코딩 읽기 전용 `<= 3` 분기 팬아웃만 Phase 2 보류).
4. **비내장·가져온 스킬 자동 핀 및 저장 `SOUL` 변이를 통한 한국어화 (`D1`):** 미검증 외부 지침의 자동 신뢰 승격과 `soul_sha256`·`packSha256`·`policy_epoch` 무결성 훼손을 유발하므로 폐기한다.
5. **메신저 송신 전역 `fetch` 유지 및 이메일 승인·송신 허용 (`D5`):** DNS 리바인딩 TOCTOU 취약점과 비서명 이메일 채널을 통한 권한 탈취 경로를 남기므로 폐기한다.
6. **CodeDen Factory(`#672`, `#674`/`#673`) 및 프로젝트 간 공유 상태(`#596`) 이식:** `T9` 비활성 경계와 프로젝트 격리(`S-1`–`S-4`)를 위반하므로 폐기한다.
7. **두 번째 Rust 크레이트 신설 또는 JS 중복 검증 경로 유지:** `ADR-0002` §2.6의 `<= 512 KiB`·0 의존성 예산과 단일 검증 원천을 깨뜨리므로 폐기한다.

---

## 4. 결과 및 검증 기준 (Consequences)

- **계약·모델 무결성:** `design/SPEC/CONTRACTS.md` §3.4·§26.2와 `design/SPEC/P4-BOT-PLATFORM.md` §2.1 보완은 본 ADR 및 후속 `docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`(`DC2`·`DC5`, 팩 설치 fail-closed 불변식 보존)와 동기화하며, `design/model/src/bin/abort_model.rs`와 `gates_model.rs`는 반례 0건·변경 0을 유지한다.
- **정적·경계·안티슬롭 게이트:** 웹 변경은 `cd app && pnpm typecheck && pnpm lint`를 통과해야 한다(`biome check`, `lint-electron-boundaries.mjs`, `lint-renderer-memory.mjs`, `lint-e2e-route-mocking.mjs`). 단일 코어와 `af` 경계는 `sh tools/lint-diff.sh --check-repo-guards`, 외부 영감 프로젝트 명칭 0건은 `sh tools/lint-diff.sh --staged`가 막는다.
- **부정·가드 해제 회귀 시험:** 스킬 변조 거부, `(runId, stepId)` 승인 오용 차단, `C-2` 비스코프 프로바이더 거부, DNS 리바인딩·3xx 리다이렉트 차단, 이메일 `403` 승인 거부는 가드를 끄면 반드시 실패하는 부정 시험으로 검증한다.
- **`verifiedScope` / `unverifiedScope` 분리 보고:** 모든 QA 보고서, 봇 산출물, PR 검증 기록은 `ADR-0002` §2.5에 따라 실제 실행한 명령·커밋 SHA·관측 수치를 담은 `verifiedScope`와 미실행·미관측 범위를 담은 `unverifiedScope`를 반드시 분리 표기한다.
- **GitHub CI 사용 기준:** 2027-01-01 기준 저장소의 GitHub Actions는 꺼져 있다(저장소 설정 `enabled: false`). 같은 검사를 로컬에서 `tools/check-adr-ci.sh`로 돌리고 결과를 PR에 적는다. Actions를 다시 켜도 유료 모델을 부르거나 비밀을 쓰는 워크플로는 금지한다.
