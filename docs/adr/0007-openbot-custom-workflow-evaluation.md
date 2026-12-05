---
status: accepted
date: 2026-11-27
scope: agentflow-desk, agentFlow, design/SPEC, design/model, docs/adr
---

# ADR-0007: CopilotKit/openbot 커스텀 워크플로우 설계 기능 도입 여부 평가

> `1c2b7368e` 이후 TS 서버 경로는 삭제됨. 현재 위치는 `af` 호출기 `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`(`invoke_af_with_env`, `/api/af/:op` 인자 조립 `build_af_op_argv`)와 봇 라우트 `routes_batch3/bots_platform.rs`다. `routes-table.ts`·`routes-schemas.ts`·`bots/workflows/`·`routes/bots-p45.ts`·`p45-wiring/adapters.ts`의 Rust 대응은 [미확인]. 아래 본문의 경로는 결정 당시 근거로 둔다.

`CopilotKit/openbot`의 커스텀 워크플로우 설계 기능을 `agentflow-desk`에 도입할지 결정하기 위해, 소스 코드·OpenAPI/AsyncAPI 계약·이슈/PR 이력·왕복 변환·정형 모델·독립 블라인드 리뷰를 코드 수정 없는 읽기 전용으로 수행한 평가 결과와 아키텍처 결정을 본 ADR에 고정한다. 기존 절대 규칙(`AGENTS.md`), 코드 품질·`no-comments` 원칙(`docs/adr/0001-coding-and-design-principles.md`), 삭제 가능한 하네스·순수 Rust 코어(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`), UI 문구 기준(`docs/adr/0003-ui-copy-and-naming.md`), 봇 플랫폼·코딩 위임 경화(`docs/adr/0004-bot-templates-routing-coding-delegation-and-channels.md`), 단일 제품 IA·비가시 코어 경계(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`), CodeDen 업스트림 동기화 종료 및 `server-rs/` Strangler Fig 이관(`docs/adr/0006-end-codeden-upstream-and-strangler-rust-api-migration.md`), 인터페이스 계약(`design/SPEC/CONTRACTS.md` 7판) 및 구현자 안내(`design/SPEC/IMPLEMENTER-GUIDE.md` 7판)와 함께 적용한다.

**결정 한 줄:** **`CopilotKit/openbot` 도입(라이브러리 의존·포맷 브리지·그래프 설계 차용)을 기각하고, 기존 `af` 코어(Rust `agentFlow`) 내 v2 YAML phase 조합 기능 확장안(A안)을 조건부 채택한다.** 단, 구현 착수 전 `IMPLEMENTER-GUIDE.md` §8 및 `AGENTS.md` §3·§5 절차에 따라 `design-change` 이슈 발행, 정형 모델(`design/model/*.py`) 확장 검증, `CONTRACTS.md` 개정(`BundlePinned`/`GraphPin`, `State::graph()`, `afdesk/<n>` 능력 버전 상향), 그리고 v2 안전 검증(`V07`·`V12`·`V14`)과 P4.5 비코딩 경계 유지를 선행 조건으로 고정한다.

> [!NOTE]
> 본 문서의 평가(외부 저장소 clone, 왕복 변환, 정형 모델 검증, 독립 블라인드 리뷰)는 외부 임시 경로(`<scratch>`)에서 소스 코드·`CONTRACTS.md`·`design/model/` 변경 없이 읽기 전용으로 수행되었으며, 사용자 승인 후 본 문서를 `docs/adr/0007-openbot-custom-workflow-evaluation.md`로 정식 편입했다. 본 ADR 자체가 `CONTRACTS.md` 개정이나 구현 착수를 대체하지 않으며, Option (A)의 실제 구현은 `IMPLEMENTER-GUIDE.md` §8의 `design-change` 절차를 통과해야 한다. 또한 `#1530` 이후 비공개 이미지로 격리된 `openbot` 서버 내부 및 읽기 전용 평가 정책상 미실행한 저장소 전체 빌드/테스트는 `"확인 안 함"`으로 명시 구분한다.

---

## 1. 맥락 (Context)

### 1.1 평가 배경 및 기준 자료 고정 (R1)

#### 1.1.1 평가 대상: `CopilotKit/openbot` 고정 리비전·라이선스·이력

| 항목 | 실측 결과 및 근거 (`file:line`) |
|---|---|
| **임시 clone 경로 / 원격** | `<scratch>/openbot` (`https://github.com/CopilotKit/openbot`) |
| **기본 브랜치 / `HEAD` SHA** | `main` / `8b185ee1b7883c7f629ebd27fbaf37125737fdc9` (`2026-11-27 02:05:55 -0800`, David McKay, `#2309` `Browser tests wait for the page to be still, not a fixed time`) |
| **라이선스 및 소스 분리(`#1530`)** | 선언 라이선스: **MIT License** (`LICENSE:1-21`, `package.json:4`, `shared/package.json:3`, `app/package.json:3`). **단, PR `#1530` (`f71b0f4bb6223bc1c7aa0026ad0e3bd5ef9233b0`, 2026-11-13)에서 `server/`, `worker/`, `toolkit/`, `agent-computer/`, `charts/`, `Dockerfile`을 저장소에서 삭제**하고 비공개 사전 빌드 컨테이너 이미지(`ghcr.io/copilotkit/openbot`, 엔트리포인트 `/app/bin/openbot server`, `docker-compose.yml:69-88`)로 분리함 |
| **워크스페이스 패키지 공개 여부** | 루트 및 하위 10개 `package.json` 전부 **`"private": true`** (`package.json:5`, `shared/package.json:4`, `app/package.json:4`, `agent-langgraph-ts/package.json:3`, `agent-mastra/package.json:3`, `desktop/package.json:3`, `extension/package.json:4`, `management-agent/package.json:4`, `mobile/package.json:4`, `tokens/package.json:4`, `bun@1.4.3` 워크스페이스 `package.json:6`). npm 배포 패키지 없음 |
| **최근 6개월 커밋 이력** | `2026-05-27`..`2026-11-27` 기간 **1,668커밋**(`git rev-list --count --since="2026-05-27" HEAD`, 전체 저장소 이력 `40cef156`..`8b185ee1`). 최근 실행 관련 커밋: `#2289` (`f54d5d94`), `#2291` (`ea7146a4`), `#2287` (`1de1d033`) |
| **릴리스 / 태그 이력** | 최신 `v1.2.1` (`3e50f976`, 2026-11-26), `v1.2.0` (`1ad2bf3a`, 2026-11-25), `v1.1.3`..`v1.1.0` (2026-11-17..21), **`v1.0.3` (`8e442729`, 2026-11-13 — `server/`/`worker/`/`toolkit/` 소스가 포함된 마지막 태그)**, `v1.0.2`..`v1.0.0`, `v0.3.4`..`v0.1.0` (2026-10-02..11-08) |
| **관련 이슈 / PR 실측** | - **이슈 `#1311`** (`OPEN`, 2026-11-08, `"Invalid workflow graph"`, `"OpenBot Desktop 0.65.0"` 언급): `grep -rn "Invalid workflow graph"` 및 `git log --all -S "Invalid workflow"` 1,668커밋 전수 검색 결과 **0건**, `v0.65.0` 태그 부재(저장소 실체 없음)<br>- **이슈 `#1711` / `#1854`** (`OPEN`): `#1530` 서버 소스 제거 및 `v1.0.3` 포크 논의<br>- **PR `#2203`, `#2176`, `#2180`**: 모두 `.github/workflows/` CI·모바일 빌드 파이프라인 관련이며 사용자 커스텀 워크플로우 기능 아님 |
| **핵심 소스 사실 (`HEAD` 기준)** | **`openbot`에는 선언적 다단계 워크플로우 그래프 DSL, DAG 스키마, phase 전이 엔진이 존재하지 않는다.** `Routine` (`api/openapi/schedules.yaml:1905-1973`)·`Goal` (`2793-2872`)은 자연어 문자열 `instruction` 기반이며, `shared/routine-checklist.ts:17-70`은 산문 불릿/번호 최대 10개(`MOST_PARTS = 10`)를 파싱하고, `agent-langgraph-ts/src/run.ts:451-457`은 `"answer" <-> "tools"`(`recall_earlier_results` 전용) 2노드 무상태 `StateGraph`만 고정 사용한다 |
| **확인 안 함 항목** | `#1530` 이후 비공개 이미지 `ghcr.io/copilotkit/openbot:main` 내부 서버 실행기·PostgreSQL 테이블 스키마·재시도/피로도 구현은 소스 부재로 **확인 안 함**(필요 시 제거 직전 커밋 `[pre-#1530 f71b0f4b^]`를 역사적 참고로만 분리 표기) |

#### 1.1.2 기준 시스템: `agentflow-desk` & `agentFlow`

- **단일 코딩 코어(`af`) 아키텍처:** `agentflow-desk`의 코딩 실행 상태 변경은 오직 Rust CLI `af` (`agentFlow`, active `2.0.0-alpha.2`, `.git/agent-flow/kit/kit.json:1-178`, 기능 표지 `afdesk/1..4`) 동사만 수행한다(`CONTRACTS.md:8`, `IMPLEMENTER-GUIDE.md:11`). Desk 서버 TypeScript 계층에서는 오직 `app/apps/server/src/af/invoke.ts` 한 파일만 `af`를 spawn하며(`app/scripts/lint-af-boundaries.mjs:33`, `app/scripts/lint-single-core.mjs:41`), 코딩 완료 진실은 run 원장(`ledger.jsonl`)의 `run.done`뿐이다(`CONTRACTS.md:98` §2.1).
- **`ADR-0006` Strangler Fig 이관 제약:** `docs/adr/0006-end-codeden-upstream-and-strangler-rust-api-migration.md:22-68`에 따라 CodeDen 업스트림 동기화는 종료되었으며, `app/apps/server`(TS/Hono)는 격리된 Rust 워크스페이스 `server-rs/`로 Wave 0–4 단계 이관 중이다(특히 Wave 3에서 `bots`/`bots-p45` 이관, Wave 4에서 레거시 TS 서버 은퇴).
- **v1 참조 YAML vs v2 `af` 조합 그래프:**
  - v1 참조 YAML(`agentFlow/references/v1@b421c977/workflows/default.yaml` 708줄·16단계, `full-feature.yaml` 843줄·24단계; `agent-workflow/src/agent_flow/workflows/`와 `diff -u` 바이트 동일)은 `phase_workflow.py`로 파싱되나, 현재 활성 v2 `af`는 v1 YAML을 직접 실행하지 않는다.
  - v2 `af`는 엄격 YAML 1.2 파서(`af-decl/src/yaml.rs:377`)와 `af-core/src/graph.rs` 정적 검증(`V01`–`V21`, 닫힌 17종 `Kind`, `EdgeClass` 5종, `V07` forward DAG, `V14` `rounds_max` + `fuel_bound`, `V12` stage-1 게이트)을 사용하며, **`V19` (`af-cli/src/compose.rs:84-102`)**가 내장 7종 그래프(`core-stage1@1`, `bugfix@1`, `refactor@1`, `figure-out@1`, `doc-stage1@1`, `parallel@1`, `orchestrate@1`, `graph.rs:2400-2411`)와 확장 토폴로지가 다른 모든 커스텀 YAML을 차단한다. 또한 `State::graph()`(`af-core/src/next.rs:325-332`)는 내장 그래프만 재구성한다.
- **비코딩 Desk 봇(P4.5) 워크플로우 경계:** `app/packages/contracts/src/p45-workflows.ts:193-205, 253-350`은 닫힌 **10종** `WorkflowStepKindSchema` (`check`, `file`, `tabular_query`, `connector_read`, `decide_rule`, `code`, `ai`, `review`, `ask_owner`, `delegate_af` — 선행 분석 문서 `agentflow_analysis.md:117`의 "9-kind" 표기는 `"ai"` 누락 오류이므로 본 ADR에서 `10종`으로 정정함)를 정의하며, `WorkflowRunner`(`workflow-runner.ts:1-1556`)가 `agentflow.db`에서 실행하고 `lint-single-core.mjs:558-573`로 `af`와 격리된다. 단 `p45-workflows.ts:392-405`는 `decide_rule`의 역방향 점프를 금지하며 `workflow-runner.ts:1491-1498`은 `completedSteps === def.steps.length`를 완료 조건으로 강제한다.

---

### 1.2 7항목 의미론 대응표 (R2)

| # | 의미론 항목 | `agentflow-desk` / `agentFlow` | `CopilotKit/openbot` (`HEAD` `8b185ee1`) |
|---|---|---|---|
| **1** | **phase / 노드 정의** | **v2 코딩 코어(`af`):** 닫힌 17종 `Kind` 열거형(`Spec`, `Plan`, `AgentStep`, `TestFirst`, `Contract`, `Findings`, `Verify`, `Review`, `SpecCheck`, `Approval`, `FanOut`, `Integrate`, `CiWatch`, `Exec`, `Subgraph`, `Exit`, `Done`; `agentFlow/crates/af-core/src/graph.rs:48-66`). `CiWatch`는 `stage() -> 6` 게이트(`graph.rs:179`, `next.rs:1197-1198`). `V19` (`af-cli/src/compose.rs:84-102`)가 내장 7개 그래프(`graph.rs:2400-2411`)만 허용.<br>**v1 참조 YAML:** `phases:` 순차 목록(`default.yaml:15-708` 16단계, `full-feature.yaml:13-843` 24단계; 파서 `agent-workflow/src/agent_flow/core/phase_workflow.py:22-56`).<br>**비코딩 P4.5 봇:** 닫힌 **10종** `WorkflowStepKindSchema` (`check`, `file`, `tabular_query`, `connector_read`, `decide_rule`, `code`, `ai`, `review`, `ask_owner`, `delegate_af`; `app/packages/contracts/src/p45-workflows.ts:193-205, 253-350`). | **선언적 다단계 워크플로우 그래프/노드 DSL 없음.** 대신 3가지 구조로 대체:<br>1) **단일 지시문 엔티티:** `Routine` (`api/openapi/schedules.yaml:1905-1973`, `instruction` 최대 2,000자 `2068`) 및 `Goal` (`schedules.yaml:2793-2872`, `instruction` 최대 6,000자 `2915`, `successCriteria` 최대 3,000자 `2921`); 클라이언트 분류기 `planRoutine()` (`app/src/lib/routines/plan.ts:18-45, 73-159`).<br>2) **산문 체크리스트 파서:** `routineParts()` (`shared/routine-checklist.ts:17, 22, 31-47`)가 `instruction` 내 2~10개(`MOST_PARTS = 10`) 번호/불릿(`LIST_ITEM`) 추출.<br>3) **고정 2노드 LangGraph:** `StateGraph`에 `"answer"` ↔ `"tools"`(`recall_earlier_results` 전용) 2노드만 고정(`agent-langgraph-ts/src/run.ts:451-457`). |
| **2** | **전이 조건** | **v2 `af`:** `Kind`별 닫힌 전이 키(`forward`, `rework`, `retry`, `event`; `af-core/src/graph.rs:102-161`). `expand()`(`graph.rs:932-995`)가 `EdgeClass`(`Forward`, `Rework`, `Retry`, `Event`, `Revision`; `record.rs:1357-1363`) 분류 및 `STALE_SPEC`/`STALE_PLAN` 의사 엣지 합성(`graph.rs:956-976`). 원장 `EdgeTaken`(`record.rs:1338-1353`) 기록 후 `State::handle()` → `State::take()`(`next.rs:790-955`)로 전이.<br>**v1 YAML:** `routes: {<key>: <target>}` 또는 순차(`phase_index + 1`), `"block"`은 중단(`default.yaml:396-398, 474-481`; `phase_workflow.py:464, 564`).<br>**비코딩 P4.5:** `decide_rule`이 `WorkflowPredicateSchema` 8종 연산자로 `thenNextIndex`/`elseNextIndex` 분기(`p45-workflows.ts:234-250, 296-301`), 단 엄격 전진(`> i`)만 허용(`p45-workflows.ts:392-405`). | **선언적 phase-to-phase 전이 조건 없음.**<br>1) **턴 내부 LangGraph 라우팅:** `nextStep` / `afterRecall` (`agent-langgraph-ts/src/run.ts:396-408`)이 `RECALL` 도구 호출 여부만 판별해 `"tools"` / `"answer"` / `END`로 분기(그 외 도구 호출은 즉시 `END` 종료, `run.ts:506-517`).<br>2) **스케줄·이벤트 트리거:** `Routine.cron`(시간당 최대 1회, `api/openapi/schedules.yaml:60-61, 2075-2081`) 및 `GoalTriggerFilter` (`eventTypes` 접두사 일치 + 단일 `field: { path, equals }` 조건, `schedules.yaml:3070-3103`, `app/src/lib/routines/events.ts:6-75`), `recurring`과 `endsWhenMet` 상호 배타(`schedules.yaml:2853-2858`).<br>3) **체크리스트 마감 매칭:** 정규식 `STATUS = /\b(?:done\|blocked\|skipped)\b/i`로 응답 텍스트의 항목 종료 여부 판정(`shared/routine-checklist.ts:72-104`). |
| **3** | **루프 (`final-review` ↔ `fix-loop` 등)** | **v2 `af`:** `V07`(`af-core/src/graph.rs:1603-1638`)이 `Forward` 잔여 그래프 순환을 금지하고, `collector: true` 노드로 향하는 `Rework` 엣지만 허용. 모든 `collector`는 `V14`(`graph.rs:1641-1688`)로 `rounds_max`(1..10 또는 정책 키)와 `fuel_bound` 상한 강제. 런타임 `take()`(`af-core/src/next.rs:914-946`)는 `taken + 1 > max` 시 `Blocked::ReviewCap` / `PlanRevsExhausted` / `ReworkCap`으로 차단.<br>**v1 YAML:** `final-review`/`gates` → `fix-loop` → `comment-authoring` 등 명시적 순환(`default.yaml:396-398, 474-522`; `full-feature.yaml:155-157, 483-588, 639-804`).<br>**비코딩 P4.5:** 역방향 점프 금지(`p45-workflows.ts:392-405`) + 누적 상한 `steps.length * 4` 초과 시 `E_WORKFLOW_MAX_ITERATIONS`(`workflow-runner.ts:1080, 1087-1103`). 역방향 허용 시 `completedSteps === def.steps.length` 검사(`1491-1498`)로 실패함. | **워크플로우 수준 루프·역방향 엣지·회전 상한 구조 없음.**<br>1) **단일 턴 recall 루프:** `answer <-> tools`가 `recursionLimit: Number.POSITIVE_INFINITY`로 실행되며(`agent-langgraph-ts/src/run.ts:455-456`), 컨텍스트 초과 정리는 `for (;;)` + `LAST_STAGE` 상한(`run.ts:348-377`).<br>2) **비대면 체크리스트 넛지 루프:** `HEAD`에는 `shared/run-notices.ts:15-38`(`openPartsNudge` 등)만 존재. 서버 측 넛지 한도 구현은 `#1530`으로 제거되어 `HEAD` 기준 **확인 안 함**(`[pre-#1530 f71b0f4b^]` `toolkit/src/copilotkit/last-step.ts:61, 77-85` `MOST_NUDGES = 2`).<br>3) **주기 반복 / 서브에이전트 한도:** `Routine.cron` / `Goal.recurring`(`schedules.yaml:2853-2855`), `SUBAGENTS_AT_ONCE = 10`, `SUBAGENTS_PER_ANSWER = 100`(`shared/subagent.ts:18, 25`). |
| **4** | **사람 승인 게이트** | **v2 `af`:** 원장 승인 레코드(`approval.findings`, `approval.revision_cap_ack`, `approval.leader_drift_ack`, `approval.spec_item`, `spec.delta_confirmed`, `approval.user_decision`; `af-core/src/record.rs:2571-2576`) 및 `Kind::Approval` 노드(`graph.rs:58`, `next.rs:1346-1375`). 워커 주체 승인 금지 및 CI 실행 시 `Blocked::ApprovalUnavailable` fail-closed(`next.rs:764-770, 1350-1357`; `af-cli/src/lifecycle.rs:2640-2712`). App/CLI는 `af-board/1`의 `actions[].argv`를 그대로 호출(`CONTRACTS.md:612, 648`, `routes-schemas.ts:19`).<br>**v1 YAML:** `pause_after: true`(`default.yaml:166, 678`; `full-feature.yaml:18, 76, 815`; `phase_workflow.py:464`).<br>**비코딩 P4.5:** `review`/`ask_owner`/`delegate_af`가 `WAITING_HANDOFF`로 정지 후 `resumeAfterHandoff()`(`workflow-runner.ts:927-960`) 및 12종 `ActionClass` 1회 CAS `bot_approvals` 소비(`CONTRACTS.md:1220, 1232`). | **워크플로우 단계 게이트가 아닌 '도구/액션 단위' 내구 승인·질문 게이트 보유:**<br>1) **OpenAPI 계약:** `listApprovals`, `decideApproval`(`ApprovalDecision`: `allow_once \| allow_conversation \| allow_always \| deny \| handled`), `ApprovalStatus`(`pending \| approved \| denied \| consumed \| completed`), `ApprovalActionKind`(`deleting \| sending \| sharing \| publishing \| payments \| credentials \| security_settings`), `listQuestions`/`respondToQuestion`/`dismissQuestion`(`api/openapi/approvals.yaml:11-264, 2655-2683`).<br>2) **인터럽트 소유권 분리:** `OPENBOT_WAITING_METADATA = "openbotWaiting"`(`shared/waiting.ts:12`), `serverOwnedInterrupt()`(`app/src/lib/copilot/server-owned-interrupts.ts:15-62`), `approval-tools.tsx:100-120`, `shared/approval-outcomes.ts:22-99`.<br>3) **Routine/Goal 대기 상태:** `RoutineRun.status = "waiting"`(`schedules.yaml:2165-2173`), `GoalRun.status = "waiting"` + `waiting: { kind, requestId }` (`schedules.yaml:3008-3040`). `HEAD` 기준 서버 측 재개 스위프 내부는 `#1530`으로 **확인 안 함**(`[pre-#1530 f71b0f4b^]` `server/src/routines/runner.ts:173-182`, `server/src/approvals/resume-sweep.ts:28-77`). |
| **5** | **실패·재시도** | **v2 `af`:** 두 경로로 분리:<br>(a) **프로바이더 백오프:** `ProviderError` 슬롯 누적 후 `Policy::provider_retry`(`max`, `backoff_s`)에 따라 `Blocked::ProviderUnavailable { category, retry_after, exhausted }` 반환(`af-core/src/next.rs:685-729`, `policy.rs:116-119`).<br>(b) **태스크 재시도:** `TaskFailed`(`record.rs:1270, 2543`) 기록 시 `retries >= policy.limits.max_attempts`이면 `Blocked::AttemptCap`, 미만이면 `Decision::Spawn` + `AttemptCause::Retry` 예약(`next.rs:1720-1743`, `policy.rs:21`). | **OpenAPI·클라이언트 계약 (`HEAD`):**<br>- `retryTask` (`POST .../tasks/{taskId}/retry`, `api/openapi/conversations.yaml:1658-1709`, `app/src/lib/tasks/mutations.ts:54-65`), `Task.failure`/`failedAt`/`canTryAgain`/`tryingAgainAt`(`conversations.yaml:3133-3165`), `RefusedTurn`(`2831-2893`).<br>- `RoutineRun.status` / `GoalRun.status`에 `failed`·`skipped`·`error`(`schedules.yaml:2165-2188, 3009-3026`).<br>- `agent-langgraph-ts/src/errors.ts:16-42, 284-358`: 에러 분류 후 `RUN_ERROR` 방출(컨텍스트 초과는 `run.ts:361-376` 재시도); `stopped-turn.ts:31-53, 131-151`.<br>**서버 측 큐/피로도 재시도 (`HEAD`):** `#1530`으로 제거되어 **확인 안 함**(`[pre-#1530 f71b0f4b^]` `work_items` `DEFAULT_MAX_ATTEMPTS = 5`, `FATIGUE_LIMIT = 10` 연속 실패 시 루틴 비활성화). |
| **6** | **중단·재개** | **v2 `af`:**<br>- **중단:** Lock-free `abort.intent` 공개 + `fsync`가 내구 접수(`CONTRACTS.md:18, 113-114`), `commit.gate` flock이 `run.done`과 경합 차단(`CONTRACTS.md:115-120`). `reconcile_aborted`(`af-cli/src/reconcile.rs:5467-5560`)가 cgroup/Grade-C 프로세스 종료(`af-cli/src/scope.rs:510-600`) 및 승격(`RunAborted { cause, via }`; `record.rs:1410-1419`) 수행.<br>- **일시정지·재개:** `RunPaused`/`RunResumed {}`(`record.rs:1429-1439`), `desired()`(`CONTRACTS.md:125-134`), `af abort \| pause \| resume \| continue`(`af-cli/src/main.rs:284-291`).<br>- **봇 `estop` 비침범:** `desk_flags.estop`은 비코딩 봇만 멈추며 코딩 `af` run에 `af abort`를 보내지 않음(`CONTRACTS.md:1236`). | **중단 (`HEAD`):** `stopTask`(`POST .../tasks/{taskId}/stop`, `conversations.yaml:1710-1762`; `mutations.ts:72-86`), `stopCarriedTurn()`(`app/src/lib/copilot/carried-turn.ts:56-69`, `channel-chat.tsx:2466-2490`), `ThreadStopRun`(`api/asyncapi.yaml:912-917`), HTTP 닫힘 시 `AbortController.abort()`(`agent-langgraph-ts/src/server.ts:137-144`), `pauseRoutine`/`pauseGoal`(`schedules.yaml:206-249, 1060-1102`).<br>**재개 (`HEAD`):** `resumeRoutine`/`resumeGoal`(`schedules.yaml:250-294, 1103-1144`), `followServerTurn()`/`followCarriedRun()`(`carried-turn.ts:134-236`) + `threadStream` 재연결(`api/asyncapi.yaml:209-230`), `resumeHandoffTask()`(`handoff-resume.ts:79-129`), `useCarryOn()`(`carry-on.ts:66-134`).<br>**서버 내부 중단·재개 큐 처리(`HEAD`):** `#1530`으로 **확인 안 함**. |
| **7** | **상태 저장 위치** | **v2 `af` 코딩 진실:** 저장소 `<common>/agent-flow/runs/<run>/ledger.jsonl`(`SCHEMA = 1`, 해시 체인 JSONL, `af-core/src/ledger.rs:1-35`, `#[serde(deny_unknown_fields)]` `Payload` `record.rs:2445-2578`) 및 제어 원장 `control.jsonl`(`CONTRACTS.md:62-63, 100-109`). `agentflow.db`에는 `af` 코딩 상태(`abort`, `cancel`, `pause`, `hold`, `card_state`, `approval_answer`, `desired`) 저장 금지(`CONTRACTS.md:698`). 읽기 전용 투영은 `projection.db`(`CONTRACTS.md:697`).<br>**비코딩 P4.5:** `<home>/agentflow.db` SQLite Drizzle 스키마(`workflow_definitions`, `workflow_runs`; `CONTRACTS.md:1242`, `app/apps/server/src/bots/p45-wiring/adapters.ts:1647-1698`). | **At `HEAD` (`8b185ee1`):**<br>1) **PostgreSQL 17 (`pgvector/pgvector:pg17`):** `docker-compose.yml:9-52, 113`(`postgres-data` 볼륨). `HEAD` 기준 서버 테이블 스키마는 `#1530` 소스 제거로 **확인 안 함** (`[pre-#1530 f71b0f4b^]` `routines`, `routine_runs`, `responsibilities`, `work_items`, `bot_tasks`).<br>2) **CopilotKit Intelligence Gateway 이벤트 스토어:** `threadStream` 재생·`getConversationRun`(`api/asyncapi.yaml:18-19, 223-230`; `stopped-turn.ts:376-378`).<br>3) **브라우저 `localStorage`:** UI/carry-on 마커(`shared/app-storage-keys.ts:8-11`, `carry-on.ts:31-32`).<br>4) **프로세스 메모리:** `agent-langgraph-ts` `stages` `Map`(`MOST_THREADS = 1_000`, `run.ts:112-129`; 영속 checkpointer 없음, `run.ts:451-457`). |

---

### 1.3 실행 가능한 왕복 변환 결과 (R2)

`openbot`에는 워크플로우 YAML/JSON 그래프 파일 포맷이 없으므로, OpenAPI 스키마(`api/openapi/schedules.yaml:2044-2089` `CreateRoutineRequest`, `2885-2934` `CreateGoalRequest`, 양쪽 모두 `additionalProperties: false`)와 체크리스트 파서(`shared/routine-checklist.ts:17, 20, 22, 31-47` `MOST_PARTS = 10`, `PART_SHOWN = 80`)를 엄격 준수(out-of-band 메타데이터 밀반입 금지)하는 왕복 변환기 `roundtrip_check.py`를 작성해 실행하고, 블라인드 리뷰어가 독립 재실행(`diff -u` 불일치 0, 종료 코드 `0`)으로 검증했다.

- **실행 명령 및 환경:**
  ```sh
  python3 -I <scratch>/roundtrip/roundtrip_check.py \
    | tee <scratch>/roundtrip/roundtrip_output.txt
  ```
  (Python 3.15.2 표준 라이브러리 전용, 종료 코드 `0`, 유료 모델 호출 없음)

#### 1.3.1 OpenAPI 검증 및 체크리스트 절단 실측 수치

| 대상 워크플로우 | 원본 크기 | 무손실(전체 프롬프트) 직렬화 시 위반 | 스키마·체크리스트 준수 `CreateRoutineRequest` 왕복 | 스키마 준수 `CreateGoalRequest` 왕복 |
|---|---|---|---|---|
| **`default.yaml`** (16 phases, 708 lines) | 35,065 chars | - `instruction`: **23,904 chars** (`> 2,000` Routine 한도, `> 6,000` Goal 한도 초과)<br>- `routineParts()`: 16개 항목이 `MOST_PARTS = 10` 초과로 **`0`개 반환(`[]`)** | - `instruction`: `1,160 / 2,000` chars (OpenAPI 오류 0)<br>- `routineParts()`: **10개**에서 절단 → **6개 phase(37.5%) 탈락** (`pr-watch`, `pr-comment-fix`, `pr-ci-fix`, `merge-approval`, `merge`, `cleanup`)<br>- `PART_SHOWN = 80`으로 6개 설명 절단 | - `instruction`: `1,628 / 6,000` chars, `successCriteria`: `449 / 3,000` chars (OpenAPI 오류 0)<br>- 선형 phase ID 16개만 복원되며 프롬프트·조건 분기·루프·게이트·스킬·마커 **100% 소실** |
| **`full-feature.yaml`** (24 phases, 843 lines) | 40,948 chars | - `instruction`: **26,143 chars** (`> 2,000` Routine 한도, `> 6,000` Goal 한도 초과)<br>- `routineParts()`: 24개 항목이 `MOST_PARTS = 10` 초과로 **`0`개 반환(`[]`)** | - `instruction`: `618 / 2,000` chars (OpenAPI 오류 0)<br>- `routineParts()`: **10개**에서 절단 → **14개 phase(58.3%) 탈락** (`refactor` ~ `handoff`)<br>- `PART_SHOWN = 80`으로 `plan-review` 설명 절단 | - `instruction`: `1,892 / 6,000` chars, `successCriteria`: `592 / 3,000` chars (OpenAPI 오류 0)<br>- 선형 phase ID 24개만 복원되며 프롬프트·조건 분기·루프·게이트·스킬·마커 **100% 소실** |

#### 1.3.2 Phase 순서 및 전이 `unified_diff` (원문)

1. **`default.yaml` ↔ `CreateRoutineRequest` (`roundtrip_output.txt:22-46`):**
```diff
--- default.yaml (original)
+++ default.routine.roundtrip.yaml
@@ -1,16 +1,10 @@
 01. design (seq->slice-plan)
-02. slice-plan (pause_after=true; seq->worktree)
+02. slice-plan (seq->worktree)
 03. worktree (seq->implement)
 04. implement (seq->comment-authoring)
-05. comment-authoring (routes=[default->final-review])
-06. final-review (multi_review=true; routes=[approve->gates, request-changes->fix-loop])
-07. gates (routes=[green->commit, approve->commit, request-changes->fix-loop, blocked->block, error->fix-loop, pending->block, default->fix-loop])
-08. fix-loop (routes=[default->comment-authoring])
+05. comment-authoring (seq->final-review)
+06. final-review (seq->gates)
+07. gates (seq->fix-loop)
+08. fix-loop (seq->commit)
 09. commit (seq->push-pr)
-10. push-pr (seq->pr-watch)
-11. pr-watch (routes=[green->merge-approval, merged->cleanup, comments->pr-comment-fix, has_comments->pr-comment-fix, ci-failed->pr-ci-fix, ci_failed->pr-ci-fix, pending->block, closed->block, error->block, skipped->cleanup])
-12. pr-comment-fix (routes=[blocked->block, default->pr-watch])
-13. pr-ci-fix (routes=[blocked->block, default->pr-watch])
-14. merge-approval (pause_after=true; routes=[approve->merge, default->block])
-15. merge (seq->cleanup)
-16. cleanup (seq-><terminal>)
+10. push-pr (seq-><terminal>)
```

2. **`default.yaml` ↔ `CreateGoalRequest` (`roundtrip_output.txt:58-85`):**
```diff
--- default.yaml (original)
+++ default.goal.roundtrip.yaml
@@ -1,16 +1,16 @@
 01. design (seq->slice-plan)
-02. slice-plan (pause_after=true; seq->worktree)
+02. slice-plan (seq->worktree)
 03. worktree (seq->implement)
 04. implement (seq->comment-authoring)
-05. comment-authoring (routes=[default->final-review])
-06. final-review (multi_review=true; routes=[approve->gates, request-changes->fix-loop])
-07. gates (routes=[green->commit, approve->commit, request-changes->fix-loop, blocked->block, error->fix-loop, pending->block, default->fix-loop])
-08. fix-loop (routes=[default->comment-authoring])
+05. comment-authoring (seq->final-review)
+06. final-review (seq->gates)
+07. gates (seq->fix-loop)
+08. fix-loop (seq->commit)
 09. commit (seq->push-pr)
 10. push-pr (seq->pr-watch)
-11. pr-watch (routes=[green->merge-approval, merged->cleanup, comments->pr-comment-fix, has_comments->pr-comment-fix, ci-failed->pr-ci-fix, ci_failed->pr-ci-fix, pending->block, closed->block, error->block, skipped->cleanup])
-12. pr-comment-fix (routes=[blocked->block, default->pr-watch])
-13. pr-ci-fix (routes=[blocked->block, default->pr-watch])
-14. merge-approval (pause_after=true; routes=[approve->merge, default->block])
+11. pr-watch (seq->pr-comment-fix)
+12. pr-comment-fix (seq->pr-ci-fix)
+13. pr-ci-fix (seq->merge-approval)
+14. merge-approval (seq->merge)
 15. merge (seq->cleanup)
 16. cleanup (seq-><terminal>)
```

3. **`full-feature.yaml` ↔ `CreateRoutineRequest` (`roundtrip_output.txt:220-250`):**
```diff
--- full-feature.yaml (original)
+++ full-feature.routine.roundtrip.yaml
@@ -1,24 +1,10 @@
-01. domain-grill (pause_after=true; seq->product-brief)
+01. domain-grill (seq->product-brief)
 02. product-brief (seq->prd)
-03. prd (pause_after=true; seq->slice-plan)
+03. prd (seq->slice-plan)
 04. slice-plan (seq->plan-review)
-05. plan-review (routes=[approve->ddd-design, request-changes->slice-plan])
+05. plan-review (seq->ddd-design)
 06. ddd-design (seq->worktree)
 07. worktree (seq->run-start)
 08. run-start (seq->red)
 09. red (seq->green)
-10. green (seq->refactor)
-11. refactor (routes=[default->comment-authoring])
-12. comment-authoring (routes=[default->multi-review])
-13. multi-review (multi_review=true; routes=[approve->architecture-review, request-changes->fix-loop])
-14. architecture-review (multi_review=true; routes=[approve->gates, request-changes->refactor])
-15. gates (routes=[green->commit, approve->commit, request-changes->fix-loop, blocked->block, error->fix-loop, pending->block, default->fix-loop])
-16. fix-loop (routes=[default->comment-authoring])
-17. commit (seq->push-pr)
-18. push-pr (seq->pr-watch)
-19. pr-watch (routes=[green->merge-approval, merged->handoff, comments->pr-comment-fix, has_comments->pr-comment-fix, ci-failed->pr-ci-fix, ci_failed->pr-ci-fix, pending->block, closed->block, error->block, skipped->handoff])
-20. pr-comment-fix (routes=[blocked->block, default->pr-watch])
-21. pr-ci-fix (routes=[blocked->block, default->pr-watch])
-22. merge-approval (pause_after=true; routes=[approve->merge, default->block])
-23. merge (seq->handoff)
-24. handoff (seq-><terminal>)
+10. green (seq-><terminal>)
```

4. **`full-feature.yaml` ↔ `CreateGoalRequest` (`roundtrip_output.txt:262-301`):**
```diff
--- full-feature.yaml (original)
+++ full-feature.goal.roundtrip.yaml
@@ -1,24 +1,24 @@
-01. domain-grill (pause_after=true; seq->product-brief)
+01. domain-grill (seq->product-brief)
 02. product-brief (seq->prd)
-03. prd (pause_after=true; seq->slice-plan)
+03. prd (seq->slice-plan)
 04. slice-plan (seq->plan-review)
-05. plan-review (routes=[approve->ddd-design, request-changes->slice-plan])
+05. plan-review (seq->ddd-design)
 06. ddd-design (seq->worktree)
 07. worktree (seq->run-start)
 08. run-start (seq->red)
 09. red (seq->green)
 10. green (seq->refactor)
-11. refactor (routes=[default->comment-authoring])
-12. comment-authoring (routes=[default->multi-review])
-13. multi-review (multi_review=true; routes=[approve->architecture-review, request-changes->fix-loop])
-14. architecture-review (multi_review=true; routes=[approve->gates, request-changes->refactor])
-15. gates (routes=[green->commit, approve->commit, request-changes->fix-loop, blocked->block, error->fix-loop, pending->block, default->fix-loop])
-16. fix-loop (routes=[default->comment-authoring])
+11. refactor (seq->comment-authoring)
+12. comment-authoring (seq->multi-review)
+13. multi-review (seq->architecture-review)
+14. architecture-review (seq->gates)
+15. gates (seq->fix-loop)
+16. fix-loop (seq->commit)
 17. commit (seq->push-pr)
 18. push-pr (seq->pr-watch)
-19. pr-watch (routes=[green->merge-approval, merged->handoff, comments->pr-comment-fix, has_comments->pr-comment-fix, ci-failed->pr-ci-fix, ci_failed->pr-ci-fix, pending->block, closed->block, error->block, skipped->handoff])
-20. pr-comment-fix (routes=[blocked->block, default->pr-watch])
-21. pr-ci-fix (routes=[blocked->block, default->pr-watch])
-22. merge-approval (pause_after=true; routes=[approve->merge, default->block])
+19. pr-watch (seq->pr-comment-fix)
+20. pr-comment-fix (seq->pr-ci-fix)
+21. pr-ci-fix (seq->merge-approval)
+22. merge-approval (seq->merge)
 23. merge (seq->handoff)
 24. handoff (seq-><terminal>)
```

#### 1.3.3 OpenBot 스키마에서 표현하지 못하는 구조 전체 목록

`roundtrip_output.txt:87-201, 303-451` 실측 감사 기준, `additionalProperties: false` 하에서 OpenBot 스키마가 표현하지 못하는 구조는 다음과 같다:

1. **조건부 엣지 라우팅 (`routes`):** `default.yaml` 8개 phase(`comment-authoring`, `final-review`, `gates`, `fix-loop`, `pr-watch`, `pr-comment-fix`, `pr-ci-fix`, `merge-approval`), `full-feature.yaml` 11개 phase(`plan-review`, `refactor`, `comment-authoring`, `multi-review`, `architecture-review`, `gates`, `fix-loop`, `pr-watch`, `pr-comment-fix`, `pr-ci-fix`, `merge-approval`)의 결과 키 기반 분기(`approve`, `request-changes`, `green`, `comments`/`has_comments`, `ci-failed`/`ci_failed`, `blocked`, `error`, `pending`, `merged`, `skipped`, `closed`, `default` → `"block"` 포함).
2. **역방향 사이클 (Back-edge Cycles):**
   - `default.yaml` (3개): `fix-loop --[default]--> comment-authoring` (`comment-authoring → final-review → gates → fix-loop` 폐곡선), `pr-comment-fix --[default]--> pr-watch`, `pr-ci-fix --[default]--> pr-watch`.
   - `full-feature.yaml` (5개): `plan-review --[request-changes]--> slice-plan`, `architecture-review --[request-changes]--> refactor`, `fix-loop --[default]--> comment-authoring`, `pr-comment-fix --[default]--> pr-watch`, `pr-ci-fix --[default]--> pr-watch`.
3. **Phase 경계 사람 승인 일시정지 게이트 (`pause_after: true`):** `default.yaml` 2곳(`slice-plan`, `merge-approval`), `full-feature.yaml` 3곳(`domain-grill`, `prd`, `merge-approval`). OpenBot의 `Approval`은 도구 호출 단위이며 단계 경계 게이트가 아니다.
4. **독립 다중 리뷰어 서브프로세스 강제 (`multi_review: true`):** `default.yaml` 1곳(`final-review`), `full-feature.yaml` 2곳(`multi-review`, `architecture-review`).
5. **Phase별 구조화 계약·스킬·아티팩트·프롬프트 바인딩:**
   - `skills.required` / `skills.optional`: `default.yaml` 11개 phase, `full-feature.yaml` 18개 phase.
   - `required_markers` / `required_markers_by_architecture`: `default.yaml` 7개 phase, `full-feature.yaml` 12개 phase.
   - `architecture_decision: required`: `default.yaml` 2곳(`design`, `final-review`), `full-feature.yaml` 3곳(`ddd-design`, `multi-review`, `architecture-review`).
   - `artifact`: 양쪽 `gates` → `artifacts/gate-results.json`.
   - Phase별 전체 `prompt` 본문(합계 23,904자 / 26,143자 — OpenBot `2,000` / `6,000` 한도 초과).
6. **활성 v2 `af` 그래프 엔진 불변식 및 실행 정책 (`agentFlow/crates/af-core`):** 닫힌 17종 `Kind` 열거형(`graph.rs:48-66`), 5종 `EdgeClass`(`forward|rework|retry|event|revision`, `record.rs:1357-1363`), `collector: true` + `rounds_max` (`V14`), 전진 잔여 그래프 DAG 강제(`V07`), `fuel_bound` / `max_node_invocations`, 단계별 `PolicyLimits`(`provider_retry`, `max_attempts`), `STALE_SPEC`/`STALE_PLAN` 자동 합성 의사 엣지(`graph.rs:956-976`).

---

## 2. 선택지 (Options Considered — R3)

> **도메인 분리 기준:** `agentflow-desk`에는 **(1) 코딩 실행 코어 `af`**(`agentFlow` Rust 바이너리, `CONTRACTS.md` §1–§25)와 **(2) 비코딩 Desk 봇 워크플로우(`p45-workflows.ts` / `WorkflowRunner`)**(`agentflow.db`, `CONTRACTS.md` §26)가 공존한다. 아래 비교는 각 선택지가 어느 계층을 변경하는지와 `ADR-0006` (`server-rs/` Wave 0–4) 정합성을 함께 평가한다.

### 2.1 4종 도입안 종합 비교표

| 비교 축 | (A) 도입 안 함 + 기존 `af`/YAML phase 조합 기능만 추가 | (B) 설계만 차용 (openbot 패턴을 `af`/Desk에 네이티브 구현) | (C) 라이브러리 의존 (`CopilotKit/openbot` 패키지·이미지 직접 의존) | (D) 포맷 가져오기·내보내기 (YAML ↔ OpenBot JSON 브리지) |
|---|---|---|---|---|
| **핵심 메커니즘** | openbot 무도입. Rust `af` 코어에서 `V19` 폐쇄 제약 완화 + `BundlePinned`/`State::graph()` 커스텀 그래프 핀으로 phase 조합 지원 | openbot의 액션 단위 `ApprovalDecision`·`OPENBOT_WAITING_METADATA`·`GoalTriggerFilter`·체크리스트 넛지 개념만 네이티브 재구현 | `@openbot/shared`, `agent-langgraph-ts` 또는 `ghcr.io/copilotkit/openbot` 이미지를 의존성/실행 백엔드로 연결 | `agentflow` YAML ↔ OpenBot `CreateRoutineRequest`/`CreateGoalRequest` JSON 간 변환 API/CLI 제공 |
| **깨지는 `CONTRACTS.md` 조항 및 `ADR-0006` 충돌** | - **Rust `af` 내부 구현 시:** `CONTRACTS.md:8`("상태 변경 `af` 동사만"), `§2.1:98`/`§26.1:1209`("완료 `run.done`만"), `§5.3(2):444-448`/`§7.5:637-651`("App/CLI 같은 바이트"), `§9:698`/`§20.2:1072` 보존 가능. 단 `§26.3:1238`·`IMPLEMENTER-GUIDE §8`·`AGENTS.md:18`에 따라 **모델/계약 선행 수정 필수**<br>- **주의:** TS P4.5(`p45-workflows.ts`)에 코딩 조합을 두면 `CONTRACTS.md:8`, `§9`, `§20.2`, `§26.1` 위반 + `workflow-runner.ts:1491-1498`(`completedSteps === def.steps.length`) 버그로 루프 실행 실패 | - **코딩 `af` 외부(TS/DB)에 승인·대기 상태를 두면 위반:** `CONTRACTS.md:8`, `§9:698`/`§20.2:1072` (`approval_answer`/`desired` DB 저장 금지), `§26.1:1209` (TS 두 번째 코어 금지), `§7.5 P6` (화면이 승인 토큰 조립 금지), `§5.3(1)` (워커 승인 금지)<br>- **비코딩 P4.5에만 차용 시:** `§26.1`–`§26.2` 양립 가능하나, **`ADR-0006` Wave 3** 이관 대상(`bots-p45`/`schema-p4`) 비대화 및 `af-shadow-verifier` 이중 구현 비용 발생 | - **전면 위반:** `CONTRACTS.md:8` (`af` 외 서버/워커가 상태 변경), `§2.1:98`·`§26.1:1209, 1212` (`run.done` 외 완료 진실 및 비교차 투영 금지), `§5.3(2)`·`§7.5 P1–P7` (CLI와 다른 바이트, `actions[].argv` 불일치), `§9:698`·`§20.2`·`§26.4` (Postgres 17 vs 단일 SQLite/원장), `§26.2:1221` (코딩 위임은 `af start` 경유 필수)<br>- **`ADR-0006` 충돌:** Wave 4 TS 서버 은퇴와 정면 충돌 | - **순수 변환기만 둘 때:** 기존 `CONTRACTS.md` 미위반<br>- **변환 결과로 코딩 실행 대체/완료 투영 시 위반:** `CONTRACTS.md:8`, `§2.1:98`, `§26.1:1209, 1212`<br>- **`ADR-0006` 충돌:** Wave 3 이관 대상(`routes/bots-p45.ts`)에 유실 브리지 라우트 추가 필요 |
| **Import 그래프 영향 범위** | - **Rust `agentFlow`:** `af-core/src/{graph.rs,next.rs,record.rs}`, `af-cli/src/{compose.rs,routing.rs,start.rs}`, `af-install`<br>- **TS(`app`):** `packages/contracts/src/{af-diagnostics.ts,p5-board.ts}`, `apps/server/src/af/{routes-schemas.ts,routes-table.ts}`, `apps/server/src/routes/af.ts` (`invoke.ts` 단일 호출 유지), `apps/web/src/lib/api/`<br>- **`server-rs/`:** Wave 2 `POST /api/af/:op` 패스스루만 정합 | - **비코딩 P4.5 차용 시:** `packages/contracts/src/{bots/,p45-workflows.ts}`, `apps/server/src/{db/schema.ts,bots/workflows/,bots/watches/,routes/bots-p45.ts}`, `apps/web/src/components/bots/` (`crates/`, `af/` 무변경)<br>- **코딩 `af` 차용 시:** `design/model/*.py`, `CONTRACTS.md`, `af-core/src/{record.rs,next.rs}`, `af-cli/src/{lifecycle.rs,board.rs}`, `apps/server/src/af/` | - `app/{pnpm-workspace.yaml,package.json}`, `apps/{server,web}/package.json`에 `"private": true` 패키지 벤더링(`@openbot/shared`, `@langchain/langgraph`, `@ag-ui/core`, `zod@^4.4.3`, `bun@1.4.3` 생태계)<br>- `apps/server/src/af/`와 `lint-af-boundaries.mjs`·`lint-single-core.mjs` 충돌<br>- Postgres 17 + `ghcr.io/copilotkit/openbot` + Gateway 인프라 종속 | - `packages/contracts/src/bots/`<br>- `apps/server/src/bots/workflows/` (순수 변환기)<br>- `apps/server/src/routes/bots-p45.ts`<br>- `apps/web/src/components/bots/`<br>- *(코딩 YAML 실행까지 원하면 (A)와 동일하게 `agentFlow` `V19`/`State::graph()` 변경 필수)* |
| **계약·모델 선행 변경** | **예** (`design/model/*.py` + `CONTRACTS.md` §2/§14/§23/§25.4 선행 개정) | - 코딩 `af` 도입 시 **예** (`design/model/*.py` + `CONTRACTS.md`)<br>- 비코딩 P4.5 전용 시 `CONTRACTS.md §26` 범위 내 `@codeden/contracts/bots`만 변경 | **예 (헌법적 재작성 수준):** 단일 코어(`CONTRACTS.md:8`)·`run.done` 유일성(`§2.1`)·SQLite/원장 경계(`§9`, `§26.4`) 폐기 필요 | **아니오** (순수 변환 어댑터 한정). 단 코딩 그래프 실행 시 (A)와 동일한 `CONTRACTS.md` 개정 필요 |
| **DB / 원장 / YAML 마이그레이션** | - **원장:** 선택 필드(`#[serde(default, skip_serializing_if = "Option::is_none")]`)로 하위 호환 + `afdesk/<n>` 능력 버전 상향(`kit_too_old` 78)<br>- **YAML:** v2 `_schema.json` 확장 또는 v1→v2 매핑 필요. DB DDL 무변경 | - **코딩 `af`:** `record.rs` 확장 + `af-install` kit 버전 상향 필요<br>- **비코딩 P4.5:** `apps/server/src/db/schema.ts` Drizzle 마이그레이션 필요 가능성 | **전면 필요:** PostgreSQL 17(`pgvector`) 스키마 및 마이그레이션 도입(`docker-compose.yml:9-52`), CopilotKit Gateway 연동 | **아니오** (변환 시점 매핑). 단 무손실 불가로 유실 경고 규약 필요 |

---

### 2.2 각 안별 상세 분석

#### (A) 도입 안 함 + 기존 `af`/YAML에 phase 조합 기능만 추가

- **계약 위반 여부:** 모든 검증·고정·전이 실행을 Rust `af`(`agentFlow`) 내부에 유지하고 TypeScript(`apps/server/src/af/invoke.ts`, `routes-table.ts`)는 단일 spawner + `af status --board` 투영만 유지하면 `CONTRACTS.md:8`, `§2.1:98`, `§5.3(2):444-448`, `§7.5:637-651`, `§9:698`, `§20.2:1072`, `§26.1:1209`을 모두 준수한다. 단, 현재 코드는 **`V19` (`af-cli/src/compose.rs:84-102`)**, **`routing.rs:484-487`**, **`State::graph()` (`af-core/src/next.rs:325-332`)**, **`GraphPin` (`af-core/src/record.rs:1553-1569`)** 네 지점이 내장 그래프 7종(`graph.rs:2400-2411`)을 전제하므로, `IMPLEMENTER-GUIDE.md §8`·`AGENTS.md:18`·`CONTRACTS.md:51, 1238`에 따라 **정형 모델과 계약을 먼저 개정한 뒤** 열어야 한다. 반대로 TS P4.5(`p45-workflows.ts`)에서 코딩 커스텀 조합을 실행하려 하면 `§26.1` 위반과 함께 `workflow-runner.ts:1491-1498`의 `completedSteps === def.steps.length` 검사에 걸려 루프 시 즉시 실패(`E_WORKFLOW_INCOMPLETE_STEPS`)한다.
- **Import 그래프 영향 범위:** `agentFlow`의 `af-core/src/{graph.rs,next.rs,record.rs}`, `af-cli/src/{compose.rs,routing.rs,start.rs}`, `af-install`과 `agentflow-desk`의 `packages/contracts`, `apps/server/src/af/{routes-schemas.ts,routes-table.ts}`, `apps/server/src/routes/af.ts`, `apps/web/src/lib/api/`. `ADR-0006` Wave 2(`POST /api/af/:op` 패스스루)와 충돌하지 않는다.
- **코드 근거 장단점:**
  - **장점:** (1) 이미 구현된 v2 `af-decl/src/yaml.rs` (엄격 YAML 1.2) 및 `af-core/src/graph.rs` 정적 검증기(`V01`–`V18`, `V20`–`V21` — 특히 `V07` forward DAG, `V14` `collector` `rounds_max`/`fuel_bound`, `V12` stage 게이트)를 그대로 재활용한다. (2) `ledger.jsonl` 해시 체인과 `abort.intent` + `commit.gate` 취소 모델이 100% 보존된다. (3) 외부 `"private": true` 패키지, `#1530` 폐쇄 바이너리, `ADR-0006` Wave 충돌 리스크가 0이다.
  - **단점:** (1) `compose.rs` `V19`뿐 아니라 `next.rs:325-332` `State::graph()` + `record.rs` `BundlePinned`/`GraphPin`에 커스텀 그래프 페이로드 핀을 추가하고 `afdesk/<n>` 능력 버전을 올려야 한다. (2) v1 `default.yaml`/`full-feature.yaml`의 자유 `routes`/`pause_after` 문법을 지원하려면 `V07`/`V14` `collector` 규격으로 정규화하는 스키마/변환 계층이 필요하다.

#### (B) 설계만 차용 (openbot 패턴을 `agentflow-desk`/`af`에 네이티브 구현)

- **계약 위반 여부:** `openbot` `HEAD`에 실제로 존재하는 설계 요소는 (1) 액션 단위 `ApprovalActionKind`/`ApprovalDecision`(`approvals.yaml:2663-2683`), (2) 서버 소유 인터럽트 `OPENBOT_WAITING_METADATA` (`shared/waiting.ts:12`, `server-owned-interrupts.ts:15-62`), (3) `GoalTriggerFilter` 이벤트 필터 (`schedules.yaml:3070-3103`), (4) `openPartsNudge` 체크리스트 마감 검사 (`shared/routine-checklist.ts:85-104`, `shared/run-notices.ts:15-38`)뿐이다. **다단계 노드/엣지 워크플로우 디자이너 설계 자체가 존재하지 않는다.** 이 패턴들을 코딩 `af` 외부(TS/`agentflow.db`)에 두면 `CONTRACTS.md:8`, `§9:698`, `§20.2:1072`, `§26.1:1209`, `§7.5 P6`, `§5.3(1)`을 위반하며, 텍스트 정규식 완료 판정(`STATUS`)을 도입하면 `§2.1:98`을 깬다. 비코딩 P4.5(`CONTRACTS.md §26.2`)에서는 이미 12종 `ActionClass` + 1회용 `bot_approvals` CAS + `WAITING_APPROVAL`을 갖추고 있어 `openbot`보다 우월하다.
- **Import 그래프 영향 범위:** 비코딩 P4.5 차용 시 `packages/contracts/src/{bots/,p45-workflows.ts}`, `apps/server/src/{db/schema.ts,bots/workflows/,bots/watches/,routes/bots-p45.ts}`, `apps/web/src/components/bots/` (`ADR-0006` Wave 3 `server-rs/` 이관 대상 확대).
- **코드 근거 장단점:**
  - **장점:** MIT 라이선스(`LICENSE:1-21`) 하에서 `#1530` 폐쇄 바이너리나 Bun/Postgres 의존 없이 아이디어만 클린룸 차용 가능하다.
  - **단점:** (1) 목표인 **커스텀 워크플로우 그래프 조합**에 대해 차용할 설계가 0개여서 결국 (A)안 설계를 직접 해야 한다. (2) P4.5에 트리거/체크리스트 확장을 얹으면 `ADR-0006` Wave 3 `af-shadow-verifier` 이관 범위만 키운다.

#### (C) 라이브러리 의존 (`CopilotKit/openbot` 패키지·이미지 직접 의존)

- **계약 위반 여부:** `CONTRACTS.md:8` (`af` 동사만 상태 변경), `§2.1:98` & `§26.1:1209, 1212` (`run.done` 유일성 및 비교차 투영 금지), `§5.3(2)` & `§7.5 P1–P7` (App/CLI 같은 바이트, `AF_HUMAN_SURFACE=1`, `af-board/1` `actions[].argv`), `§9:698` & `§20.2` & `§26.4` (단일 `agentflow.db` + `ledger.jsonl` vs PostgreSQL 17 + Gateway), `§26.2:1221` (`af start` 경유 위임) 및 `ADR-0006 §1.2–§2` (Wave 4 TS 서버 은퇴)와 전면 충돌한다. 또한 `lint-anti-slop.mjs` `L13` (`ADR-0005:199`)은 기본 화면에 외부 제품명 노출을 금지한다.
- **Import 그래프 영향 범위:** `app/pnpm-workspace.yaml` 및 `apps/{server,web}/package.json`에 `"private": true` 패키지 벤더링, `apps/server/src/af/`와 `lint-af-boundaries.mjs`·`lint-single-core.mjs` 충돌, `docker-compose.yml` 기반 Postgres 17 + `ghcr.io/copilotkit/openbot` 운영 강제.
- **코드 근거 장단점:**
  - **장점:** `@openbot/shared`의 소형 TS 헬퍼 열람 가능(MIT).
  - **단점:** (1) **목적 불일치:** `agent-langgraph-ts/src/run.ts:451-457`은 고정 2노드(`answer <-> tools`)이고 커스텀 워크플로우 엔진이 없다. (2) **소스 폐쇄:** `#1530`으로 서버/워커가 비공개 이미지 `ghcr.io/copilotkit/openbot`에 갇혀 감사·`CONTRACTS.md` 검증 불가. (3) **패키징 불가:** 10개 패키지 전부 `"private": true`이며 `bun@1.4.3` 워크스페이스. (4) `CONTRACTS.md` 핵심 불변식 및 `ADR-0006`과 양립 불가.

#### (D) 포맷 가져오기·내보내기 (YAML ↔ OpenBot JSON 브리지)

- **계약 위반 여부:** 순수 변환 어댑터로 격리하면 원장을 건드리지 않으나(`CONTRACTS.md:8` 미위반), 가져온 JSON을 코딩 실행으로 돌리거나 `RoutineRun.succeeded`를 완료로 쓰면 `CONTRACTS.md:8`, `§2.1:98`, `§26.1:1209, 1212`를 위반한다. 또한 v2 `af`에서 `V19`가 닫혀 있으므로 가져온 코딩 그래프는 실행 경로가 없다.
- **Import 그래프 영향 범위:** `packages/contracts/src/bots/`, `apps/server/src/bots/workflows/`, `apps/server/src/routes/bots-p45.ts`, `apps/web/src/components/bots/` (`ADR-0006` Wave 3 이관 비용 발생).
- **코드 근거 장단점:**
  - **장점:** 기존 원장·DB DDL 스키마 변경 없이 순수 변환 함수로 격리 가능하다.
  - **단점:** §1.3 왕복 실측에서 입증되었듯 `CreateRoutineRequest`는 phase 37.5%~58.3%를 절단(`MOST_PARTS = 10`)하고 `CreateGoalRequest`는 조건 분기·사이클 3~5개·`pause_after`·`multi_review`·스킬·마커·프롬프트(23,904/26,143자)·v2 `Kind`/`EdgeClass`/`V07`/`V14`를 **100% 유실**한다. 실행 엔진도 없이 유실 브리지와 Wave 3 이관 부채만 남는다.

---

## 3. 결정 (Decision & Detailed Architecture — R4/R5)

### 3.1 채택한 결정: Option (A) — `CopilotKit/openbot` 도입 안 함 + 기존 `af`/YAML 코어 내 phase 조합 기능 확장 (선행 조건부 승인)

1. **`CopilotKit/openbot`은 도입하지 않는다.** 코드·패키지·컨테이너 이미지·JSON 포맷 브리지·그래프 설계 차용 모두 채택하지 않는다.
2. **커스텀 워크플로우 phase 조합 기능은 `agentFlow` Rust 코어(`af`) 내부에서 v2 조합 시스템의 통제된 확장으로만 구현한다.**
   - **단일 코어 및 완료 진실 불변:** 상태 변경은 `af` 동사뿐(`CONTRACTS.md:8`), TS 호출기는 `app/apps/server/src/af/invoke.ts` 단일 파일뿐(`§7.1`), 코딩 완료 진실은 `ledger.jsonl`의 `run.done`뿐(`§2.1`), App과 CLI는 동일 `af` 바이트(`§5.3(2)`, `§7.5`), `agentflow.db`는 코딩 상태를 저장하지 않는다(`§9`, `§20.2`).
   - **v2 정적 안전 엔진 및 경계 보존:** `af-decl/src/yaml.rs`의 엄격 YAML 1.2 제한, `af-core/src/graph.rs`의 17종 `Kind`·5종 `EdgeClass`·`V01`–`V18`·`V20`–`V21`(특히 `V07` 전진 잔여 DAG, `V14` `collector: true` + `rounds_max <= 10` + `fuel_bound`, `V12` stage 게이트) 및 `abort.intent` + `commit.gate` 취소 모델을 그대로 유지한다.
   - **P4.5 비코딩 경계 유지:** `app/packages/contracts/src/p45-workflows.ts`는 비코딩 Desk 봇 전용으로만 유지하며, 코딩 작업은 반드시 `delegate_af` → `af start` 경로만 탄다(`CONTRACTS.md §26.1–§26.2`).
3. **구현 착수 전 필수 선행 조건 (하나라도 미충족 시 `V19` 폐쇄 유지):**
   - **(선행 1)** `IMPLEMENTER-GUIDE.md §8`에 따라 `agentflow-desk` 저장소에 `design-change` 이슈를 먼저 연다.
   - **(선행 2)** `design/model/` 정형 모델에 커스텀 그래프 핀·`V07`/`V12`/`V14`·`Approval`·`abort.intent`/`commit.gate` 상호작용을 반영해 `반례 0` 및 모든 부정 변이 검출을 고정한다(`AGENTS.md:18`).
   - **(선행 3)** `CONTRACTS.md`를 선행 개정한다: (a) `§2`/`§2.1` `BundlePinned`/`GraphPin`에 내장 run과 바이트 호환(`#[serde(default, skip_serializing_if = "Option::is_none")]`)을 지키는 커스텀 `Expanded`/`Graph` 핀 정의 추가 및 `State::graph()`(`af-core/src/next.rs:325-332`)가 이를 복원하도록 계약 고정, (b) `§14`/`§23`/`§25.4` `afdesk/<n>` 능력 버전을 상향해 구 kit이 `#[serde(deny_unknown_fields)]`에서 종료 코드 `78`(`kit_too_old`)로 fail-closed 하도록 고정, (c) `§7.2`/`§7.5`/`§19` 표면 중립성(`AF_HUMAN_SURFACE=1`) 및 `ADR-0006` Wave 2(`POST /api/af/:op`) 정합성 유지.

### 3.2 버린 대안 (Rejected Alternatives)

- **Option (C) 기각:** `openbot` 자체가 커스텀 워크플로우 엔진이 아닌 2노드(`answer <-> tools`) + 자연어 엔티티이며, 10개 패키지 전부 `"private": true`, `#1530`으로 서버/워커 소스가 비공개 이미지로 제거되었고, `CONTRACTS.md` 단일 코어(`:8`)·`run.done`(`§2.1`)·App/CLI 동치성(`§7.5`)·SQLite 경계(`§9`, `§26.4`) 및 `ADR-0006` Wave 4 TS 서버 은퇴와 전면 충돌한다.
- **Option (D) 기각:** 왕복 실측 결과 `CreateRoutineRequest`는 phase 37.5%~58.3%를 절단하고 `CreateGoalRequest`는 조건 분기·사이클·승인 게이트·스킬·마커·v2 `Kind`/`V07`/`V14`를 100% 소실시킨다. Option (A) 없이는 가져온 코딩 그래프를 실행할 수도 없으며 Wave 3 이관 부채만 추가한다.
- **Option (B) 기각:** `openbot`에 차용할 워크플로우 그래프 설계 자체가 없다. 액션 단위 승인/대기 패턴은 이미 `agentflow-desk` `CONTRACTS.md §26.2`(`ActionClass` 12종 + `bot_approvals` CAS)가 더 엄격히 구현하고 있으며, 코딩 `af` 외부 저장 또는 정규식 완료 판정 도입 시 `CONTRACTS.md`를 위반한다.

---

### 3.3 정형 모델 검증 결과 (R4)

`design/model/abort_model.py:488-595`의 `explore`, `trace`, `found`, `report`, `show` 탐색 엔진을 그대로 재사용해 Option (A)의 커스텀 YAML phase 조합 규칙(`V19` 완화 + `V07` forward DAG + `V12` stage-1 게이트 + `V14` `rounds_max` + `bundle.pinned` 불변 다이제스트 + 사람 전용 `Approval` + `abort.intent`/`commit.gate`)을 `custom_workflow_model.py`로 모델링하고 실행했다.

- **모델 파일:** `<scratch>/formal_model/custom_workflow_model.py` (Python 3 표준 라이브러리 전용, 9개 상태 변수 `(run, phase, yaml_disk, pinned, start_req, rounds, approval, intent, dc)`, `ROUNDS_MAX = 2`, 안전성 `I1`–`I6`·싱크 수렴 `C`·진행 순환 검사)
- **실행 명령:**
  ```sh
  python3 -I <scratch>/formal_model/custom_workflow_model.py \
    | tee <scratch>/formal_model/formal_model_output.txt
  ```
- **검증 출력 원문 (`formal_model_output.txt:1-99`, 종료 코드 `0`):**

```text
== Option (A) 커스텀 YAML phase 조합 규칙 정형 모델 ==
   (V19 완화 + V07 forward DAG + V12 stage-1 게이트 + V14 rounds_max + bundle.pinned + Approval + abort.intent/commit.gate)

BASE (모든 불변식·게이트 활성)                         상태      136  전이       190  반례 0
    성질별 반례 수: I1=0 I2=0 I3=0 I4=0 I5=0 I6=0 C=0  순환=0

-- 단일 기능 절제 변이 (Single-Feature Ablation Mutants) --
no_v14_rounds_cap (V14 rounds_max 상한 끔)      상태       54  전이        78  반례: 순환(I3)
    성질별 반례 수: I1=0 I2=0 I3=1 I4=0 I5=0 I6=0 C=0  순환=1
    I3 위반: 진행 전이에 순환이 있다(목표에 닿지 못하고 돈다): run=1 phase=2 yaml_disk=0 pinned=1 start_req=0 rounds=0 approval=0 intent=0 dc=0
    순환 진입 경로:
       1. user:af start --composition custom.yaml
       2. af start:V19 완화 커스텀 YAML 검증 통과(V07/V12/V14) → bundle.pinned 기록 후 work 진입
       3. af next:work → review
    순환 루프 (2단계):
      ↻ 1. af next:[변이] review(request_changes, rework) → fix_loop (rounds_max 미검사)
      ↻ 2. af next:fix_loop → review
    기대 성질 I3: 검출됨

no_commit_gate (commit.gate 배타 잠금 끔)         상태      148  전이       220  반례: I1
    성질별 반례 수: I1=1 I2=0 I3=0 I4=0 I5=0 I6=0 C=0  순환=0
    위반: I1 commit.gate 위반: durable abort.intent 공개 후 run.done 이 커밋됨
       1. user:af start --composition custom.yaml
       2. af start:V19 완화 커스텀 YAML 검증 통과(V07/V12/V14) → bundle.pinned 기록 후 work 진입
       3. af next:work → review
       4. af next:review(approve) → approval_gate 진입
       5. human:approval 게이트 승인(af continue --approve)
       6. af next:approval_gate 승인 확인 → commit 진입
       7. af:[변이] commit.gate 없이 abort.intent 없음만 확인(rename 전)
       8. user:af abort(commit.gate 아래에서 abort.intent 공개)
       9. af:[변이] commit.gate 없이 run.done rename 실행
    기대 성질 I1: 검출됨

no_terminal_lock (끝 상태 단조성 검사 끔)             상태      136  전이       196  반례: I2
    성질별 반례 수: I1=0 I2=1 I3=0 I4=0 I5=0 I6=0 C=0  순환=0
    위반: I2 끝 상태 단조성 위반: run.done 이후 run.aborted 로 덮어씀
       1. user:af start --composition custom.yaml
       2. af start:V19 완화 커스텀 YAML 검증 통과(V07/V12/V14) → bundle.pinned 기록 후 work 진입
       3. af next:work → review
       4. af next:review(approve) → approval_gate 진입
       5. human:approval 게이트 승인(af continue --approve)
       6. af next:approval_gate 승인 확인 → commit 진입
       7. af:commit.gate 아래에서 abort.intent 없음 확인 후 run.done 커밋
       8. user:[변이] run.done 이후 af abort 가 단조성 검사 없이 강제 덮어씀
    기대 성질 I2: 검출됨

no_bundle_pin (bundle.pinned 다이제스트 고정 끔)     상태      125  전이       182  반례: C, I4
    성질별 반례 수: I1=0 I2=0 I3=0 I4=1 I5=0 I6=0 C=15  순환=0
    위반: I4 bundle.pinned 위반: 실행 중 커스텀 YAML 수정(drift)이 활성 전이를 변조함
       1. user:af start --composition custom.yaml
       2. af start:V19 완화 커스텀 YAML 검증 통과(V07/V12/V14) → bundle.pinned 기록 후 work 진입
       3. env:사용자가 실행 중 커스텀 YAML 파일을 수정함(drift)
       4. af next:[변이] bundle.pinned 미검증 → 수정된 YAML(DRIFTED)로 활성 전이 변경
    기대 성질 I4: 검출됨

worker_self_approve (워커 자가 승인 허용)            상태      136  전이       190  반례: I5
    성질별 반례 수: I1=0 I2=0 I3=0 I4=0 I5=1 I6=0 C=0  순환=0
    위반: I5 승인 게이트 위반: 워커가 사람 승인 없이 approval gate 를 자가 승인함
       1. user:af start --composition custom.yaml
       2. af start:V19 완화 커스텀 YAML 검증 통과(V07/V12/V14) → bundle.pinned 기록 후 work 진입
       3. af next:work → review
       4. af next:review(approve) → approval_gate 진입
       5. worker:[변이] 워커가 approval gate 자가 승인
    기대 성질 I5: 검출됨

no_approval_gate (approval gate 우회 허용)       상태       64  전이        94  반례: C, I5
    성질별 반례 수: I1=0 I2=0 I3=0 I4=0 I5=1 I6=0 C=6  순환=0
    위반: I5 승인 게이트 위반: 사람 승인 없이 commit / run.done 에 도달함
       1. user:af start --composition custom.yaml
       2. af start:V19 완화 커스텀 YAML 검증 통과(V07/V12/V14) → bundle.pinned 기록 후 work 진입
       3. af next:work → review
       4. af next:[변이] review(approve) → approval_gate 생략 후 commit 직행
       5. af next:commit 진입 검사
    기대 성질 I5: 검출됨

no_v12_stage_guard (V12 stage-1 노드 검사 끔)     상태      148  전이       206  반례: C, I6
    성질별 반례 수: I1=0 I2=0 I3=0 I4=0 I5=0 I6=1 C=2  순환=0
    위반: I6 V12 위반: stage-1 러너가 지원하지 않는 노드(ci_watch/NoHandler)에 진입
       1. user:커스텀 YAML 작성(CI_WATCH_STAGE6)
       2. user:af start --composition custom.yaml
       3. af start:[변이] V12 미검사로 ci_watch 포함 YAML 시작
       4. af next:work → ci_watch 노드 진입
       5. af next:ci_watch 실행 시도 → WaitOn::NoHandler
    기대 성질 I6: 검출됨

no_v07_forward_dag (V07 forward DAG 검사 끔)    상태      148  전이       206  반례: 순환(I3)
    성질별 반례 수: I1=0 I2=0 I3=1 I4=0 I5=0 I6=0 C=0  순환=1
    I3 위반: 진행 전이에 순환이 있다(목표에 닿지 못하고 돈다): run=1 phase=1 yaml_disk=2 pinned=3 start_req=0 rounds=0 approval=0 intent=0 dc=0
    순환 진입 경로:
       1. user:커스텀 YAML 작성(FWD_CYCLE)
       2. user:af start --composition custom.yaml
       3. af start:[변이] V07 미검사로 forward 순환 YAML 시작
    순환 루프 (2단계):
      ↻ 1. af next:work → review
      ↻ 2. af next:[변이] review → work (forward 순환 간선)
    기대 성질 I3: 검출됨

변이 검출: 8 / 8
결과: 기대대로
```

- **정형 모델 해석 (초기 평가 프로토타입 vs 정식 승격 모델 14):**
  - 위 출력은 읽기 전용 평가 단계 프로토타입(`<scratch>/formal_model/custom_workflow_model.py`, 9변수, `I1`–`I6`)의 원문으로, `BASE` `136` 상태·`190` 전이에서 `반례 0` 및 단일 기능 절제 변이 `8 / 8` 검출을 확인했다.
  - 이후 `#166` Stage-1 선행 게이트 편입 과정에서 실제 Rust `V12`·§25.4 자동 갱신 규칙에 맞춰 정식 승격한 **`design/model/src/bin/custom_workflow_model.rs` (모델 14, `cargo run --release --manifest-path design/model/Cargo.toml --bin custom_workflow_model`)**는 `afdesk/5` 자동 갱신 vs `78`(`kit_too_old`·`kit_upgrade_blocked`, `I7`), Step 0→genesis 스냅샷 불변성(`I4`), `V14` 사전 검증·`V21` 구조 검증, 그리고 **Stage-1 `V12`의 내장 보고 그래프 `Kind::Approval`(`I5`) vs 커스텀 `Kind::Approval` 금지(`I6`)·커스텀 PR `review → spec_check → done` 경로**를 정밀 반영해 **`BASE14` `360` 상태·`714` 전이·`반례 0`·`순환 0`·변이 `15 / 15` 검출**(`design/model/custom_workflow_output.txt`)을 고정했다.

---

### 3.4 블라인드 리뷰 판정 (R4)

메인 팀의 추천안 결론·정형 모델 결론·초안 결론을 **전혀 공유하지 않은 상태**에서 중립적 사실 근거(`openbot_analysis.md`, `agentflow_analysis.md`, `semantics_and_options.md`, `roundtrip_output.txt`)와 원본 저장소만 제공해 독립 블라인드 리뷰(`teamwork_reviewer_blind`, `blind_review.md`)를 수행했다.

- **독립 판정 원문 요약 (`blind_review.md:4, 93-97`):**
  > **`APPROVE Option (A) ONLY (with mandatory preconditions below); REJECT Options (C) and (D); REJECT Option (B) for custom workflow design`** *(Option (B)의 비코딩 P4.5 트리거/체크리스트 소형 아이디어만 `CONTRACTS.md §26` 아래 격리 시 무해하나, 커스텀 워크플로우 조합 문제를 해결하지 못함).*
- **선행 근거 감사에서 적발한 오류·누락 및 본 ADR 반영 내역 (`blind_review.md:26-43`):**
  1. **`agentflow_analysis.md:117`의 `WorkflowStepKind` 개수 오기 정정:** `"ai"`(`p45-workflows.ts:200`) 누락으로 `9종`이라 적었던 오류를 실측 코드(`p45-workflows.ts:193-205`) 기준 **`10종`**으로 정정 반영함.
  2. **`ADR-0006` (`server-rs/` Strangler Fig Waves 0–4) 누락 보완:** Option (C)의 TS 런타임 의존성이 Wave 4 TS 서버 은퇴와 충돌하며, Option (B)/(D)의 `bots-p45`/Drizzle 확장이 Wave 3 이관 및 `af-shadow-verifier` 비용을 유발함을 선택지 비교·영향 범위에 반영함.
  3. **`af-core/src/next.rs:325-332` (`State::graph()`) 및 `GraphPin` (`record.rs:1553-1569`) 런타임 갭 보완:** `compose.rs:84-102`의 `V19`만 해제하면 `State::graph()`가 `graph::builtin()`만 조회해 첫 `next()` 폴드에서 실패하므로, `BundlePinned`/`GraphPin`에 커스텀 그래프 페이로드 고정 + `State::graph()` 복원 + `afdesk/<n>` 능력 버전 상향을 §3.1 필수 선행 조건에 포함함.
  4. **P4.5 `WorkflowRunner` 루프 실패 결함(`workflow-runner.ts:1491-1498`) 반영:** `nextCompleted = run.completedSteps + 1 + skippedCount` 및 `nextCompleted === def.steps.length` 완료 검사 때문에 P4.5에서 역방향 점프를 허용하면 루프 실행이 `E_WORKFLOW_INCOMPLETE_STEPS`로 확정 실패하므로, Option (A)는 반드시 Rust `af` 코어에만 구현해야 함을 못박음.
  5. **`lint-anti-slop.mjs` 규칙 `L13` (`ADR-0005:199`) 반영:** 기본 화면에 외부 제품명(`openbot`) 노출 금지 규정을 비교에 반영함.

---

## 4. 결과 (Consequences — R5)

### 4.1 긍정적 결과
- **아키텍처 불변식 100% 보존:** `af` 단일 상태 변경자(`CONTRACTS.md:8`), `run.done` 완료 진실(`§2.1`), App/CLI 바이트 동치성(`§5.3(2)`, `§7.5`), 단일 SQLite(`agentflow.db`) 경계(`§9`, `§20.2`, `§26.4`) 및 `ADR-0006` Wave 0–4 이관 경로가 전혀 훼손되지 않는다.
- **기존 정적 안전 엔진 재사용:** v2 `af`의 `V01`–`V18`, `V20`–`V21`(`V07` forward DAG, `V14` `rounds_max`/`fuel_bound`, `V12` stage 게이트) 위에서 커스텀 phase 조합을 안전하게 진화시킬 수 있다.
- **외부 공급망·비공개 바이너리 리스크 제거:** `"private": true` 패키지 벤더링, `#1530` 비공개 `ghcr.io/copilotkit/openbot` 서버, PostgreSQL 17·CopilotKit Gateway 이중 운영을 원천 차단한다.

### 4.2 부정적 결과 및 트레이드오프
- **즉시 가용한 외부 시각적 캔버스 부재:** 외부 도구를 가져오지 않으므로, 커스텀 워크플로우 편집 UI/YAML 저작 UX가 필요할 경우 `@codeden/contracts`와 `apps/web`·`experiments/desk-gpui`에서 자체 구현해야 한다.
- **선행 절차 비용:** Option (A) 코딩 경로 착수 전 `design-change` 이슈, 정형 모델(`design/model/*.py`) 확장, `CONTRACTS.md` 개정, `State::graph()`/`BundlePinned` 핀 구조 및 `afdesk/<n>` 능력 버전 상향이 반드시 선행되어야 한다. (Stage-1에서는 기존 내장 7종 그래프로 충분하다면 `V19` 폐쇄를 유지하는 편이 가장 보수적이고 안전하다.)
- **v1 YAML 문법과의 비호환:** v1 `default.yaml`/`full-feature.yaml`의 무제한 `routes`와 `pause_after`는 v2 `V07`/`V14` `collector` 규격으로 정규화 변환하지 않으면 그대로 실행할 수 없다.

### 4.3 운영 제약 준수 및 "확인 안 함" 명시 목록

- **저장소 무변경 확인 (`git status --short` 실측):**
  - `agentflow-desk`: 읽기 전용 평가 과정에서 수정·생성한 파일 **0건**이었으며, 사용자 승인 후 본 ADR(`docs/adr/0007-openbot-custom-workflow-evaluation.md`)만 추가함 (기존 작업 트리 상태 ` M server-rs/Cargo.lock`, `?? design/SPEC/notes/deletable-cross-provider-boost-teamwork-design.md`, `?? server-rs/target/` 외 변경 없음).
  - `agentFlow`: 수정·생성한 파일 **0건** (clean).
- **유료 모델 호출 및 GitHub CI 미실행 확인:** Python 표준 라이브러리 기반 `roundtrip_check.py`와 `custom_workflow_model.py` (`python3 -I`)만 실행했고 유료 LLM 호출 시험과 원격 GitHub CI(`2026-12-02` 전 `disabled_manually` 유지 규칙)는 전혀 실행하지 않았다.
- **"확인 안 함" 명시 항목:**
  1. `CopilotKit/openbot` `HEAD` (`8b185ee1`) 기준 `ghcr.io/copilotkit/openbot:main` 컨테이너 내부 서버/워커/툴킷 실행 코드, PostgreSQL 테이블 DDL, 루틴 피로도/승인 재개 스위프 내부 로직 (`#1530`으로 오픈소스 저장소에서 소스 삭제됨).
  2. `agentflow-desk` / `agentFlow` 전체 테스트 스위트(`cargo test`, `pnpm test`, `pnpm typecheck`, `pnpm lint`) 실행 결과 (코드 변경 없는 읽기 전용 평가 범위이므로 실행하지 않음).
  3. 원격 `gh api repos/<owner>/<repo>/actions/workflows` 호출 (본 평가에서는 PR을 열지 않으므로 미실행).

---

## 5. 영향 범위 (Impact Scope — R3/R5)

향후 `IMPLEMENTER-GUIDE.md §8`의 `design-change` 이슈를 열어 Option (A)를 실제 구현하기로 착수할 경우의 변경 범위와 검증 기준은 다음과 같다.

### 5.1 선행 개정 대상 (모델 · 계약)
1. **`agentflow-desk/design/model/`:** `abort_model.py` 또는 `gates_model.py`(또는 신규 `custom_workflow_model.py` 정식 편입)에 커스텀 `BundlePinned`/`GraphPin`, `V07`/`V12`/`V14`, `Approval`, `abort.intent`/`commit.gate` 상호작용을 편입해 `BASE` `반례 0` 및 변이 검출을 고정한다.
2. **`agentflow-desk/design/SPEC/CONTRACTS.md`:**
   - §2 / §2.1: `BundlePinned`/`GraphPin`에 `#[serde(default, skip_serializing_if = "Option::is_none")]` 커스텀 그래프 정의/해시 필드 추가(내장 그래프 run과 바이트 100% 하위 호환).
   - §14 / §23 / §25.4: `afdesk/<n>` 기능 표지 상향(`kit_too_old` 78 fail-closed).
   - §7.2 / §7.5 / §19 / §26.1: 표면 중립성(`AF_HUMAN_SURFACE=1`) 및 P4.5 비코딩 경계 재확인.

> **Stage-1 선행 게이트 산출물(반영 완료):** `design/model/src/bin/custom_workflow_model.rs`(모델 14: 360 상태, 714 전이, 반례 0, 변이 15/15) 및 `design/model/custom_workflow_output.txt`, `design/SPEC/CONTRACTS.md`(`afdesk/5`, §2.1/§3.4/§7.2/§11/§14/§19/§23/§25.4/§26.1), `design/DESIGN.md` §13, `design/SPEC/notes/design-change-adr-0007-custom-workflow.md`(`design-change` 이슈 #166)에 선행 편입됨.

### 5.2 패키지 · 파일별 변경 범위 (구현 시)

| 저장소 / 패키지 | 대상 파일 | 변경 내용 요약 |
|---|---|---|
| **`agentFlow` (`crates/af-core`)** | `src/record.rs`, `src/next.rs`, `src/graph.rs` | `GraphPin`/`BundlePinned` 커스텀 그래프 핀 필드 추가(`deny_unknown_fields` 하위 호환); `State::graph()`(`next.rs:325-332`)가 내장 또는 핀된 커스텀 `Expanded`를 `digest_expanded` 검증 후 복원하도록 확장; `V01`–`V18`·`V20`–`V21`(`V07`·Stage-1 `V12`·정책 해석값 포함 `V14`) 유지 |
| **`agentFlow` (`crates/af-cli`, `crates/af-install`)** | `src/compose.rs`, `src/start.rs`, `src/main.rs`, `src/decl.rs`, `af-install` | `compose::load_custom()`으로 `V01`–`V18`/`V20`–`V21` 통과 v2 커스텀 YAML 허용; `start.rs` 0단계 검증 스냅샷 직접 핀·§25.4 자동 갱신 vs `78`; `main.rs`/`decl.rs` 커스텀 run 전체 relay 동사 `afdesk/5` 요구; `af-install` `afdesk/5` 추가 |
| **`agentflow-desk` (`app/packages/contracts`)** | `src/af-diagnostics.ts`, `src/p5-board.ts` *(선택)* | 커스텀 조합 ID·다이제스트 진단 메타 노출 시 스키마 확장(`p45-workflows.ts`는 비코딩 전용으로 코딩 그래프 혼합 금지) |
| **`agentflow-desk` (`app/apps/server`)** | `src/af/routes-schemas.ts`, `src/af/routes-table.ts`, `src/routes/af.ts` | `StartBaseObject.composition` / 커스텀 경로 인자 패스스루 (`apps/server/src/af/invoke.ts` 단일 spawner 불변, TS 원장 파싱 금지) |
| **`agentflow-desk` (`server-rs/`)** | `crates/af-desk-server` (Wave 2 범위) | `POST /api/af/:op` `af` CLI 패스스루와 `af-shadow-verifier` 동치성 유지 |
| **`agentflow-desk` (`app/apps/web`, `experiments/desk-gpui`)** | `apps/web/src/lib/api/` 등 *(선택 UI)* | `af-board/1` `actions[].argv` 그대로 호출; `AF_HUMAN_SURFACE=1` 및 `ADR-0005` 한글 용어·`L13` 준수 |

### 5.3 마이그레이션 · 롤백 · 검증 기준 (구현 PR 시)
- **원장/DB 마이그레이션:** `agentflow.db` 및 `projection.db` 스키마 변경 없음(`CONTRACTS.md §9`, `§20`). 기존 내장 그래프 run 원장은 `#[serde(default, skip_serializing_if = "Option::is_none")]` 덕분에 바이트가 변하지 않는다. 구버전 `af` kit은 상향된 `afdesk/<n>` 검사에 의해 종료 코드 `78`(`kit_too_old`)으로 안전하게 fail-closed 된다.
- **롤백 전략:** 기능 플래그/정책 또는 `V19` 재잠금만으로 신규 커스텀 조합 시작을 즉시 차단할 수 있으며, 이미 시작된 run은 원장에 핀된 그래프 정의로 독립 완결된다.
- **필수 검증 명령 (구현 PR 게이트):**
  - `agentFlow`: `sh tools/local-ci.sh rust pytest` (`cargo test`, `V07`/`V12`/`V14`/핀 변조/구 kit `78` 실패 부정 시험 포함)
  - `agentflow-desk`: `pnpm --dir app build`, `pnpm --dir app typecheck`, `pnpm --dir app test`, `node app/scripts/lint-af-boundaries.mjs`, `node app/scripts/lint-single-core.mjs`, `node app/scripts/lint-electron-boundaries.mjs`, `node app/scripts/lint-anti-slop.mjs`, E-1–E-12 CLI/App 바이트 동치성 시험(`conformance-e1-e7.test.ts`, `conformance-e8-e12.test.ts`), `sh tools/lint-diff.sh --staged` (`ADR-0001` `no-comments` 검사)
  - `server-rs/`: `cargo test --offline`, `cargo clippy --all-targets -- -D warnings`, Wave 2 `af-shadow-verifier` 0-mismatch 게이트
  - PR 전 확인: GitHub CI는 켜져 있다(2026-12-05 기준 `.github/workflows`의 워크플로 셋 모두 `active`). 유료 모델을 부르거나 비밀을 쓰는 워크플로는 계속 금지한다
