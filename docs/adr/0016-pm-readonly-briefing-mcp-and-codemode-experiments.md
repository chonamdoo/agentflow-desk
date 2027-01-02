---
status: accepted
date: 2026-12-03
revised: 2026-12-06 (Lane 2 실험 하네스 Unship 완료 — 삭제 전 기준 커밋 8c3af9916 고정; 2026-12-03 ADR-0002 삭제 전제(Unship) 경계·트리거, MCP readOnly annotations 요건 및 라이브 CLI 실측 결과 반영)
scope: agentflow-desk (server-rs/crates/af-desk-db, server-rs/crates/af-desk-server; experiments/pi-codemode-harness·experiments/code-mode-bench는 8c3af9916 이후 삭제)
issue: chonamdoo/agentflow-desk#211
related: docs/adr/0002-deletable-harness-working-bots-and-rust-core.md
---

# ADR-0016: PM 봇 공통 읽기 전용 브리핑 MCP(`afdesk_ro`)와 Codex·Pi Code Mode 실험 경계

> `1c2b7368e` 이후 TS 서버 경로는 삭제됨. 현재 위치는 `qa.read` 판정 `server-rs/crates/af-desk-db-bots/src/skill_release.rs`(`is_host_only_capability`)와 `afdesk_ro` 서버 `server-rs/crates/af-desk-server/src/readonly_brief_mcp.rs`다. `project-discovery.ts`가 하던 프로젝트 읽기 권한 판정은 `server-rs/crates/af-desk-db-base/src/project_brief_read.rs`(`resolve_bot_project_readable_ids_with`)가 한다. 기존 `/mcp` 엔드포인트는 `features/realtime/mcp_endpoint.rs`로 옮겼다. 인용한 마이그레이션은 #219 뒤 `server-rs/crates/af-desk-db/migrations/20261126121645_af_delegation_approvals_run_step/`에 있다. `8c3af9916`(`8c3af991612f0c4ffb5c0e991a74e856040d4421`) 이후 `experiments/pi-codemode-harness/`·`experiments/code-mode-bench/`는 §2.4 Unship 절차에 따라 삭제했고, 계약 골든 픽스처 `afdesk-ro-contract.json`은 `server-rs/crates/af-desk-server/tests/fixtures/afdesk-ro-contract.json`으로 이관해 `shared_contract_snapshot_matches_live_rust_tools_and_output_schemas` 회귀 시험을 유지한다. 아래 본문의 삭제된 경로는 결정 당시 근거로 둔다.

**결정 한 줄:** PM 봇의 프로젝트 브리핑(QA·미완료 작업·AF Core 실행 상태)은 기존 `/mcp`가 아니라 **턴 수명 로컬 루프백 읽기 전용 MCP 서버(`afdesk_ro`)**로 통합 제공한다. 프로바이더 연결·권한·데이터 원천·완료 증거는 **`1A / 2B / 3B / 4A`** 조합으로 고정한다. Code Mode는 기본 기능으로 넣지 않고 P1(Codex 네이티브 `--enable code_mode` 실험)과 P2(격리된 Pi RPC·QuickJS-WASI 하네스)에서 정확도·권한 통과 후 토큰·왕복·지연 이득을 실측해 선택 채택한다. 본 ADR의 모든 실험 하네스·옵트인 플래그·전송 브리지는 [`ADR-0002`](./0002-deletable-harness-working-bots-and-rust-core.md)(삭제 가능한 하네스·Ship & Unship 적합성·Class A/B 경계)의 삭제 전제(Unship) 원칙을 따른다.

## 1. 배경과 확인된 사실

| 사실 | 근거 |
| --- | --- |
| 기존 `/mcp` 엔드포인트는 `HostInstallToken`으로 임의 `botId`를 수용하며 `computer_click`·`qa_mobile_boot`·`desk.bots.estop`*(과거 기록: `#5237`·`ADR-0035 §11`으로 전역 E-Stop 및 해당 MCP 도구 폐기)* 같은 상태 변경 도구를 같은 `tools/list`에 노출한다. `outputSchema`도 없다. | `server-rs/crates/af-desk-server/src/routes_batch4/mcp_endpoint.rs:36-248, 407-436` |
| `DeskDb::list_qa_requests`와 `get_qa_request`는 내부에서 `sweep_expired_qa_leases_on_conn`으로 DB를 수정하므로 읽기 전용 브리핑에 쓸 수 없다. | `server-rs/crates/af-desk-db/src/write.rs:1616-1637` |
| `compute_qa_overall_verdict`는 `QaAttemptState::Cancelled`를 `has_queued`에 묶어 전체 판정을 `Queued`로 계산한다. 브리핑이 플랫폼 원시 상태(`cancelled`)를 가리면 "iOS 취소"가 대기 중으로 오해될 수 있다. | `server-rs/crates/af-skill-bundle/src/qa_summary.rs:373-396` |
| `project.read` 권한은 이미 존재하며, 테스트가 `project.read`·`fs.read_project`·`*`만으로는 `qa.read`를 부여하지 않음을 고정하고 있다. `is_host_only_capability("qa.read")`는 비스킬 턴 MCP 필터에 `qa.read`가 새지 않게 막는다. | `app/apps/server/src/bots/runtime/project-discovery.ts:146-171`, `server-rs/crates/af-desk-db/tests/qa_summary_skills_p0.rs:116-131, 217-236`, `server-rs/crates/af-desk-db-bots/src/skill_release.rs:75-78` |
| `session_runner.rs`의 Claude `--mcp-config` 금지 테스트는 `IsolationScope::Session`과 사용자 `sess.mcp_servers` 유출 차단이 목적이다. `bot_chat_runner.rs`는 `--strict-mcp-config` 존재만 검사한다. ADR-0010은 `claude -p`의 네이티브 MCP 스킬(SEP-2640) 미지원과 `af` run 번들 고정을 다루며, 봇 턴은 `af` run이 아니다. | `server-rs/crates/af-desk-server/src/session_runner.rs:6157-6265`, `bot_chat_runner.rs:5571-5590`, `docs/adr/0010-skills-over-mcp-central-distribution.md:18, 25, 105` |
| `af status --board`는 `desired`·`card_state`·`prs[].sha`만 반환하며 `.summary.verify`와 `run.done` 이벤트 SHA를 포함하지 않는다. `IMPLEMENTER-GUIDE.md` §3.8은 "`af` 호출을 이어 붙이는 서비스"를 금지한다. | `design/SPEC/CONTRACTS.md:249-271`, `design/SPEC/IMPLEMENTER-GUIDE.md` §3.8 |
| `bot_deliverables` 테이블은 Drizzle 마이그레이션에 정의돼 있으나(컬럼 `receipt_state = 'SEALED'`, `type = 'af_run'`, `superseded_by IS NULL`), 기존 Rust `af-desk-db`에는 읽기 함수가 없었다. | `app/apps/server/drizzle/20261126121645_af_delegation_approvals_run_step/snapshot.json` |
| 로컬 설치 `codex-cli 0.173.0`에서 `code_mode`와 `code_mode_only`는 `under development / false`이고 `code_mode_host`·`code_mode_interrupt`·`code_mode_host_output_truncation`은 `stable / true`다. | 로컬 실측 `codex --version`, `codex features list` (2026-12-03) |
| 라이브 `codex-cli 0.173.0`은 `--sandbox read-only -c approval_policy="never"` 하에서 MCP `annotations`가 없는 `afdesk_ro` 도구를 6/6 실행(14/14 호출) 모두 `"MCP tool call requires approval, but approval policy is never"`로 클라이언트 측 거부했다. 표준 읽기 전용 `annotations`(`readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`)를 선언하면 샌드박스·승인 정책 완화 없이 6/6 실행이 통과한다. | 2026-12-03 라이브 CLI 벤치마크 실측 (`codex-cli 0.173.0` / `gpt-6.2-sol`) |
| `earendil-works/pi`(`4fcd17e9`, MIT)의 `packages/codemode`는 Pi 에이전트 의존성이 없는 독립 QuickJS-WASI 패키지(`quickjs-wasi@3.6.2`)이며, `coding-agent`의 `toScriptValue`는 MCP 도구에 `outputSchema`가 선언된 경우에만 `structuredContent`를 구조화 객체로 스크립트에 넘긴다. | `earendil-works/pi` `packages/codemode/package.json`, `packages/coding-agent/src/extensions/codemode/execute.ts:514-520` |

## 2. 결정 사항

### 2.1 P0 전송 표면: 턴 수명 로컬 루프백 읽기 전용 MCP (`afdesk_ro`)

- `RoutingMcpServer`(ADR-0011)의 보안 전송 규칙을 그대로 적용한 별도 읽기 전용 서버를 턴마다 `127.0.0.1:0`에 연다.
  - 32바이트 운영체제 난수 Bearer 토큰(상수 시간 비교), `Host`(`127.0.0.1:<port>`/`localhost:<port>`)·`Origin`(금지)·`POST`·`MCP-Protocol-Version` 검사, 본문 64 KiB 상한, 동시 연결 8개, 턴 상태(`Pending`/`Open`/`Closed`) 게이트, 턴당 6회 호출 상한.
  - `bot_id`는 모델 인자로 받지 않고 서버 턴 바인딩에서만 고정한다.
  - 서버가 모든 호출(`tool_name`, `project_id`, `outcome`, `duration_ms`, 출처별 상태)을 메모리 감사 로그에 기록해 벤치마크의 정본 하위 도구 호출 수(`subtool_calls_server`)로 쓴다.
- 노출 도구는 4종으로 고정하며 모든 입력은 `additionalProperties: false`, 모든 도구 디스크립터(`tools/list`)는 표준 MCP 읽기 전용 `annotations` (`{ readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false }`)를 선언해 Codex `--sandbox read-only -c approval_policy="never"`가 정책 완화 없이 호출할 수 있게 한다. 모든 도구는 `outputSchema` 선언 + `structuredContent` + 동일 JSON 텍스트 + `redact_mcp_output`을 반환한다:
  1. `get_project_brief({ projectId })` (`schema: "afdesk.project-brief/1"`, 하위 3개 서버 리더를 모델 왕복 없이 1회 합산)
  2. `get_qa_status({ projectId })`
  3. `list_incomplete_items({ projectId, limit?: 1..20 })`
  4. `get_af_runs({ projectId })`

### 2.2 핵심 기술 선택 (`1A / 2B / 3B / 4A`)

1. **Claude 연결 (`1A` — `IsolationScope::Bot` 전용 0600 임시 `--mcp-config`)**:
   - `IsolationScope::Session` 경로에는 `--mcp-config`를 절대 추가하지 않는다(`session_runner.rs:6157-6265`와 ADR-0010 불변식 0건 변경).
   - `IsolationScope::Bot` 턴에서 `afdesk_ro`가 붙을 때만 `0600` 권한 임시 설정 파일을 생성해 `--mcp-config <path>`와 `--allowedTools mcp__afdesk_ro__...`를 넘기고 `--strict-mcp-config`·`--tools ""`·`--permission-mode dontAsk`를 유지한다. 임시 파일은 RAII 가드로 턴 종료·취소 시 삭제한다.
   - Codex는 기존 봇 격리(`--sandbox read-only`, `approval_policy="never"`)를 유지한 채 `CODEX_BOT_ISOLATION_ARGS`의 `--` 구분자 **앞**에 `-c mcp_servers.afdesk_ro.*`와 환경변수 `AFDESK_RO_TOKEN`을 주입한다.
   - AGY는 기존 ACP `mcpServers` + `eagerMcpServers` 경로에 `afdesk_ro`를 연결하고 `--sandbox`를 유지한다.
2. **권한 모델 (`2B` — `project.read` 프로젝트 게이트 + `qa` 출처별 `qa.read` 교차 검사)**:
   - 모든 도구 호출 시작 시 `(project.read 스코프) ∩ (archived_at IS NULL 활성 프로젝트)`를 검사한다. 미허용·미등록·아카이브 프로젝트는 구분 없이 `project_not_readable`로 호출 전체를 거절하며 QA attempts·인박스·`af` 호출을 0회로 보장한다.
   - `qa` 출처는 추가로 기존 `qa.read` 스코프를 검사한다. `project.read`만 있고 `qa.read`가 없으면 `qa` 출처만 `error(qa_read_forbidden)`(attempts 쿼리 0회)로 격리하고 `work`·`afCore` 사실은 보존한다.
   - 기존 `skill_release.rs`의 `is_host_only_capability("qa.read")`와 `qa_summary_skills_p0` 테스트는 수정하지 않는다.
3. **미완료 작업 정본 (`3B` — 출처별 장애 도메인 완전 분리)**:
   - `sources.work`는 Desk DB `inbox_items(status = 'open', project_id = ?)`를 읽고, `sources.afCore`는 라이브 `af status --project <id> --board`의 `runs[]`·`requests[]`를 읽는다.
   - `sources.qa`는 lease sweep 없는 순수 읽기 전용 최신 QA 요청 쿼리(`get_scoped_latest_project_qa_brief`)를 쓰며, `Cancelled` 플랫폼이 있으면 원시 `state: "cancelled"`를 보존하고 `derived.qaAllRequiredPass = false`를 명시한다.
   - 세 출처(`qa` / `work` / `afCore`)의 장애 도메인이 겹치지 않으므로 한 출처가 실패해도 나머지 출처의 사실이 유지된다.
4. **AF Core 완료 증거 판정 (`4A` — `af status --board` 1회 + `bot_deliverables` `SEALED` 읽기 1쿼리)**:
   - `IMPLEMENTER-GUIDE.md` §3.8을 지켜 `af` 호출은 `af status --project <id> --board` 1회로 제한한다(프로젝트 미발견 시 `data_dir` 폴백 금지).
   - 같은 프로젝트의 run ID 목록에 대해 `bot_deliverables`에서 `type = 'af_run' AND receipt_state = 'SEALED' AND superseded_by IS NULL` 행을 읽기 전용으로 조회한다(테이블이 없는 최소 테스트 DB에서는 빈 맵 반환). 2026-12-09부터 코딩 위임의 봉인은 `af_run_seals`에 있으므로(CONTRACTS §26.2 변경 기록), 이 조회에서 봉인을 찾지 못한 run은 `af_run_seals`의 `DONE_VERIFIED` 위임 행도 같은 프로젝트 범위로 읽는다.
   - 봉인 영수증이 있으면 `evidence: "sealed_receipt"`(`sealedSha256` 포함), `desired == "done"`이지만 봉인 영수증이 없으면 `evidence: "board_only_unverified"`(`verifiedDoneRuns`에 미포함), 진행 중이면 `evidence: "in_progress"`로 표기한다.

### 2.3 Code Mode 실험 경계 (P1 · P2) 및 선택 채택 경로

- **Desk 코어 비오염**: Pi는 `SupportedProvider` 목록에 추가하지 않는다. 결정 당시에는 `experiments/pi-codemode-harness/`에 격리했고 지금은 그 폴더도 삭제했다(§2.4).
- **P1 (Codex 네이티브)**: 기존 `codex exec` 격리를 완화하지 않고 옵트인 플래그(`--enable code_mode` / `--enable code_mode_only`, 기본 꺼짐)와 로컬 프로브·4-arm 벤치마크 하네스(`experiments/code-mode-bench/`)로 실측한다.
- **P2 (Pi RPC 격리 하네스)**:
  - `--mode rpc --no-session --no-mcp --no-skills --no-tools --tools codemode,get_project_brief,get_qa_status,list_incomplete_items,get_af_runs --agent-dir <tmp>`로 기동한다.
  - 내장 `codemode` 확장을 `models: false`·`appendEntry` 생략(무영속 `store`)으로 교체하고, `user_bash` 훅과 RPC 발신 명령 허용 목록(`prompt`, `get_state`, `get_session_stats`, `abort`)으로 셸 실행을 이중 차단한다.
  - 자식 프로세스에는 전체 `process.env`를 상속하지 않고 최소 허용 변수만 주입하며, 프롬프트 전 `get_state`로 활성 도구를 검증하고 엄격한 LF 전용 JSONL 파서를 사용한다.
- **Stage 2 진화 경로 (벤치마크 통과 후에만 선택 채택)**:
  - P1/P2 실측에서 정확도·권한 테스트를 먼저 통과하고 토큰·왕복·지연 이득이 확인되면, `@earendil-works/pi-codemode`(QuickJS-WASI, 64 MiB 메모리 상한, 15초 시간 상한, 턴 6회 호출 상한 공유, `globals` 없음, `storeWrites` 폐기)를 `afdesk_ro` 뒤의 `run_readonly_codemode` 도구로 연결한다(Stage 2a: 격리 Node 워커 사이드카 → 배포 단일화·등급 A cgroup v2 고정 시 Stage 2b: `crates/af-codemode` `wasmtime + quickjs-wasi`, `design/SPEC/notes/code-mode-research.md` 정합).

### 2.4 삭제 전제(Unship) 경계 — ADR-0002 연결

[`ADR-0002`](./0002-deletable-harness-working-bots-and-rust-core.md)(§2.2 소유권 경계, §2.3 Ship & Unship 적합성, §2.4 2-레인 품질 규율, §2.6 디렉터리 구조 = 결정론적 컨텍스트)에 따라 `#211`의 모든 구성 요소를 **지속 유지하는 Class A 읽기 계약**과 **언제든 깨끗하게 삭제·교체할 수 있는 실험/옵트인/전송 심(Class B · Lane 2)**으로 물리·계약 분리한다.

| 구성 요소 | `ADR-0002` 계층 구분 | 삭제·교체 경계 | Unship 트리거 (삭제·철회 조건) |
| --- | --- | --- | --- |
| `experiments/pi-codemode-harness/` · `experiments/code-mode-bench/` *(Unship 완료 · 삭제 전 기준 `8c3af9916`)* | Lane 2 격리 실험 하네스 | Desk 런타임·빌드·DB·UI 코어 의존성 0개(`SupportedProvider`·`Cargo.toml`·`app/` 비연결, `AFDESK_EXPERIMENT_PI=1` 외부 게이트). 단일 `rm -rf`로 제거(`afdesk-ro-contract.json`은 `server-rs/crates/af-desk-server/tests/fixtures/`로 이관해 골든 시험 유지) | 4-arm 벤치마크 의사결정 확정(승격 또는 기각), 정확도·권한 회귀 또는 `brief` 대비 ROI 음수 실측, 업스트림 CLI 네이티브 Code Mode 안정화로 비교군 불필요 — **2026-12-06 Unship 실행(보존 커밋 `8c3af9916`)** |
| Codex `CodexCodeModeExperiment` 옵트인 플래그 (`--enable code_mode` / `code_mode_only`) *(Unship 완료 · 삭제 전 기준 `62b1a877d`)* | Lane 2 옵트인 심 (기본 `None`) | `providers/mod.rs` enum·필드와 `providers/codex.rs` 인자 주입 분기 1곳에만 국소화. 기존 `--sandbox read-only`·`approval_policy="never"` 무변경으로 단일 소규모 diff로 제거 | 업스트림 `codex-cli`의 `code_mode` 기본 안정화·플래그 폐기/변경, P1 벤치마크 정확도·권한 실패 또는 ROI 음수, `under development` 변경에 따른 적합성 회귀 — **2026-12-10 Unship 작성·2026-12-11 머지(보존 커밋 `62b1a877d`, 머지 `6c3b923b0`, 근거: §4.1 `:132` 및 [#678 머지 댓글](https://github.com/chonamdoo/agentflow-desk/pull/678#issuecomment-7606296119) 선택지 (가) — 코드 모드 강제 모델에서 `work items` 동작 확인 후 `codex`에 맡기고 Desk 스위치 제거; `D1=b` 직접 호출 여부는 `[판정 불가]`)** |
| 선택적 Stage 2a/2b (`run_readonly_codemode`) | Class B / Lane 2 확장 도구 | `afdesk_ro` 단일 도구 심(`run_readonly_codemode`) 뒤에만 배치. 도구 등록 1종과 사이드카/크레이트만 제거하면 기존 4종 읽기 도구 무변경 유지 | 주력 프로바이더 CLI(`claude`/`codex`/`agy`)의 네이티브 MCP Code Mode 안정화, 실사용 `get_project_brief` 대비 ROI 음수 또는 유효 노출 하 연속 미사용(사람 승인 Unship), WASI 런타임 보안·자원·번들 예산 위반 |
| P0 `afdesk_ro` 전송 브리지 vs `af-desk-db::project_brief_read` | 전송 브리지(교체 가능) / DB 읽기·`outputSchema`(Class A 코어) | `readonly_brief_mcp.rs` 루프백 HTTP 서버와 프로바이더별 `Option<ReadOnlyMcpAttachment>` 배선을 순수 읽기 쿼리(`project_brief_read.rs`)·`outputSchema`(`afdesk.project-brief/1`) 계약과 분리 | 지원 프로바이더 전체가 공통 표준 로컬 전송으로 수렴해 루프백 TCP·임시 `--mcp-config` 브리지가 불필요해진 시점, 상위 통합 읽기 전용 전송 계층으로 교체 시(코어 DB 쿼리·스키마 계약은 무변경 보존) |

1. **실험 하네스 (`experiments/pi-codemode-harness/`, `experiments/code-mode-bench/` — 2026-12-06 Unship 완료, 삭제 전 커밋 `8c3af9916`):**
   - `ADR-0002` §2.6의 "디렉터리 구조 = 결정론적 컨텍스트"에 따라 실험 코드를 `experiments/` 아래에 물리 격리한다. `server-rs/crates/af-desk-server/src/`, `af-desk-db`, `app/`, `experiments/desk-gpui/`, `SupportedProvider` enum 어디에도 정적·런타임 의존성을 두지 않는다.
   - 두 디렉터리는 `rm -rf experiments/pi-codemode-harness experiments/code-mode-bench` 한 번으로 Rust 서버·DB·UI를 수정하지 않고 제거할 수 있으며, 2026-12-06 비-웹 TS/JS 제거에서 삭제했다(전체 코드 보존 커밋: `8c3af9916`). 단, `afdesk-ro-contract.json`은 Rust 도구 정의·`outputSchema` 골든 회귀 감지를 위해 `server-rs/crates/af-desk-server/tests/fixtures/afdesk-ro-contract.json`으로 이관했고, `server-rs/crates/af-desk-server/tests/project_brief_mcp_e2e.rs`의 `shared_contract_snapshot_matches_live_rust_tools_and_output_schemas` 시험은 계속 활성 상태로 유지한다.
2. **Codex `CodexCodeModeExperiment` 옵트인 플래그 (2026-12-10 Unship 완료, 삭제 전 커밋 `62b1a877d`):**
   - `server-rs/crates/af-desk-server/src/providers/mod.rs`의 `CodexCodeModeExperiment`(`CodeMode` / `CodeModeOnly`)와 `ReadOnlyMcpAttachment::codex_code_mode`는 기본값 `None`인 순수 옵트인 경로이며, 실제 CLI 인자 주입은 `server-rs/crates/af-desk-server/src/providers/codex.rs`의 분기 1곳에 국한되어 있었다.
   - §4.1 실측(`codex-cli 0.173.0`에서 중첩 JS 호출 0회·직접 `mcp_tool_call` 3회 폴백으로 `brief` 대비 서버 호출·토큰·지연 전 항목 열위)에 이어, 2026-12-11 `#667` §5 실측(`codex-cli 0.175.0`, `main` `b68ec44e6`)을 근거로 PR `#678` 선택지 (가)를 채택해 `main`(`6c3b923b0`)에 Unship을 머지했다(삭제 전 기준 커밋: `62b1a877d`, [#678 머지 댓글](https://github.com/chonamdoo/agentflow-desk/pull/678#issuecomment-7606296119)). 기존 `#667` `D1=b`("`codex`가 도구를 직접 호출")는 Desk가 세션 턴 도구 호출을 저장하지 않아 `[판정 불가]`로 남았다(`codex 0.175.0`의 `exec --json` 출력 형식과 `codex-rs/core/src/tools/mod.rs:69-91`에 기댄 스위치 무효 해석은 Desk 쪽 `[미확인]`). 대신 "코드 모드 강제 모델에서 기능이 동작하는가"로 기준을 바꿔, `gpt-6.2-sol`(S3, 관측 모델 `null`·`modelExecuted=gpt-6.2-sol`은 Desk 전달값)에서 `work items` 동작을 확인하고 `gpt-5.5`(S2)는 소유자 계정에서 `unsupported_model`로 사용할 수 없음을 확인해 `codex`는 자체 코드 모드에 맡기고 Desk 스위치(`codex_code_mode.rs`·`CodexCodeModeExperiment`·`ReadOnlyMcpAttachment::codex_code_mode`·`providers/codex.rs` 분기)만 제거했다. 이 제거로 Desk가 맞춘 범위는 세 프로바이더 호출 시 CLI 인자(`argv`)에 코드 모드 플래그를 넣지 않는다는 점뿐이며, 세 프로바이더를 도구 직접 호출로 통일한 것은 아니다. 공용 Class B 끔 헬퍼(`is_class_b_disabled`, `is_class_b_disabled_values`)는 `server-rs/crates/af-desk-server/src/mcp_schema_compat.rs`로 옮겨 P0 `afdesk_ro`·`afdesk_work_items`·`AFDESK_B_OFF=1` 계약을 그대로 유지했다.
3. **선택적 Stage 2a/2b (`run_readonly_codemode`):**
   - 벤치마크 통과 후 채택하더라도 Desk 코어·DB·프로바이더 어댑터·UI가 QuickJS-WASI 런타임(Stage 2a Node 워커 사이드카 또는 Stage 2b `crates/af-codemode`)을 직접 참조하지 않고, 오직 `afdesk_ro`의 단일 도구 심(`run_readonly_codemode`) 뒤로만 연결한다.
   - 업스트림 CLI가 네이티브 MCP Code Mode를 제공하거나 실측 ROI가 음수로 돌아서면 `run_readonly_codemode` 도구 등록과 실행 백엔드만 삭제하고, 4종 읽기 전용 도구(`get_project_brief`, `get_qa_status`, `list_incomplete_items`, `get_af_runs`)는 그대로 유지한다.
4. **P0 `afdesk_ro` 전송 브리지 vs 순수 `af-desk-db::project_brief_read` 읽기 계약:**
   - 영속적 자산(Class A 코어)은 `server-rs/crates/af-desk-db-base/src/project_brief_read.rs`의 순수 읽기 전용 쿼리(lease sweep 없음, `project.read` / `qa.read` 권한 경계, `bot_deliverables` `SEALED` 조회)와 `afdesk.project-brief/1` `outputSchema`·장애 도메인 분리(`qa` / `work` / `afCore`) 계약이다.
   - `server-rs/crates/af-desk-server/src/readonly_brief_mcp.rs`의 턴 수명 루프백 HTTP MCP 서버와 프로바이더별 연결 어댑터(`claude` 0600 임시 `--mcp-config`, `codex` `-c mcp_servers.afdesk_ro.*`, `agy` ACP `mcpServers`)는 `Option<ReadOnlyMcpAttachment>` 경계 뒤에 격리된 교체 가능 전송 브리지다. 향후 공통 전송 계층으로 대체하거나 긴급 차단(`None`, fail-closed)할 때 순수 DB 읽기 계약과 `outputSchema`를 건드리지 않고 전송 브리지만 독립 교체·삭제한다.
5. **Unship 실행 규율 (`ADR-0002` §2.3 · §3 승계):**
   - 단순 호출 0회(트래픽 부재)만으로 자동 삭제하지 않고, 벤치마크·관측 증거(`subtool_calls_server`, `verifiedScope` / `unverifiedScope`)를 첨부해 **사람 승인 하에 Unship**한다. 삭제 후에는 코어 빌드·테스트 통과와 미지원 경로 fail-closed 동작을 확인한다.

## 3. 기각한 대안

- **기존 `/mcp` 엔드포인트 재사용**: 쓰기 도구와 `HostInstallToken`이 섞여 있고 `outputSchema`가 없어 읽기 전용 경계가 약해진다.
- **Claude만 `ResponseTags` 2턴 루프 또는 프롬프트 선주입 (`1B`/`1C`)**: 프로바이더별 동작이 갈리고 왕복·토큰이 2배로 왜곡되어 #211 비교군 공정성이 깨진다.
- **`qa.read` 단일 재사용 (`2A`) 또는 `project.brief.read` 신규 신설 (`2C`)**: `2A`는 최소 권한 위반 및 `is_host_only_capability` 충돌, `2C`는 DB·API·UI·시드 연쇄 변경과 `qa.read` 불변식 약화를 부른다.
- **`af` board만 미완료 작업으로 사용 (`3A`) 또는 `work`에 `af` 합산 (`3C`)**: `3A`는 비코딩 인박스 누락과 `af` 장애 시 동시 실패, `3C`는 이중 집계와 부분 실패 상태 복잡화를 일으킨다.
- **`desired == "done"` run마다 `af status --summary` 연쇄 호출 (`4C`)**: `IMPLEMENTER-GUIDE.md` §3.8 위반 및 N+1 프로세스 지연. CLI 직접 실행 run의 verify 요약까지 1회 호출로 보려면 포크 연쇄 호출 대신 추후 코어 `af status --board` 스키마 확장(`CONTRACTS.md` §8)으로 해결한다.
- **처음부터 Desk 전역 JS 실행기 도입 또는 Pi 기본 프로바이더 승격**: 이슈 #211 제약과 `code-mode-research.md`의 "측정 전 기본화 금지" 원칙에 어긋난다.

## 4. 결과와 후속 검증

- 이슈 #210의 캐시 TTL·컴팩션 정책과 기존 `IsolationScope::Session` 보안 테스트는 건드리지 않는다.
- 자동 회귀 테스트는 합성 픽스처와 가짜 `af`/프로바이더 바이너리만 사용해 유료 모델 호출 0회로 유지한다.
- 실모델 4-arm 비교(`individual` / `brief` / `codex_codemode` / `pi_codemode`)는 정확도·권한 테스트 통과 후 사람이 소유자 환경에서 실행한다.
- 각 `#211` 계층의 Unship은 `ADR-0002` §2.3·§2.5·§3에 따라 `verifiedScope` / `unverifiedScope` 실측 증거와 사람 승인을 거쳐 수행하며, 삭제 후 코어 빌드·테스트 및 fail-closed 불변식을 재검증한다.

### 4.1 라이브 CLI 실측 결과 (2026-12-03, `ADR-0002` §2.5 `verifiedScope` / `unverifiedScope`)

- **`verifiedScope` (14/14 실행, 루브릭 100% 5/5 통과, 샌드박스·승인 정책 완화 0건):**
  - 대상 CLI·고정 모델: `claude 2.1.334` (`claude-sonnet-4-6`), `codex-cli 0.173.0` (`gpt-6.2-sol`, `afdesk_ro` 표준 읽기 전용 `annotations` 적용 기준), `agy 1.5.22` (`gemini-4-neon`, `--sandbox` + `plan` + `eagerMcpServers`).

| 프로바이더 / 모델 | 캐시 | Arm (vs `individual`) | 모델 왕복 | 서버 호출 (`subtool_calls_server`) | 입력 토큰 Δ | 출력 토큰 Δ | 지연 Δ | 루브릭 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| `claude` / `claude-sonnet-4-6` | cold / warm | `brief` | `2 vs 2` / `2 vs 2` | `1 vs 3 (-67%)` / `1 vs 3 (-67%)` | `-812` / `-832` | `-126` / `-145` | `-3,771 ms` / `-4,778 ms` | `5/5` |
| `codex` / `gpt-6.2-sol` | cold / warm | `brief` | `2 vs 2` / `2 vs 2` | `1 vs 3 (-67%)` / `1 vs 3 (-67%)` | `-1,402` / `-10,925` | `-39` / `-113` | `-176 ms` / `-759 ms` | `5/5` |
| `codex` / `gpt-6.2-sol` | cold / warm | `codex_codemode` | `2 vs 2` / `2 vs 2` | `3 vs 3 (0%)` / `3 vs 3 (0%)` | `-787` / `-10,190` | `+5` / `-43` | `+84 ms` / `+128 ms` | `5/5` |
| `agy` / `gemini-4-neon` | cold / warm | `brief` | `2 vs 2` / `2 vs 2` | `1 vs 3 (-67%)` / `1 vs 3 (-67%)` | `-779` / `-715` | `-436` / `+698` | `-5,928 ms` / `+655 ms` | `5/5` |

- **실측 기반 기술 결정:**
  - `brief`(`get_project_brief`)는 3개 프로바이더 전 쌍에서 서버 호출을 `3 → 1(-67%)`로 줄이고 입력 토큰을 일관되게 절감했으며 6개 `(provider, cache)` 쌍 중 5개에서 지연을 단축해 P0 기본 브리핑 도구로 확정한다.
  - `codex_codemode`(`codex-cli 0.173.0`, `--enable code_mode` 및 `--enable code_mode --enable code_mode_only` 추가 프로브)는 중첩 JS Code Mode 호출을 **0회** 실행하고 3회 직접 병렬 `mcp_tool_call`로 폴백해 서버 호출·토큰·지연 모든 면에서 `brief`에 열위였다. 이에 따라 `CodexCodeModeExperiment`를 기본 꺼짐으로 두었다가 2026-12-11에 제거했다(§2.4).
  - **`unverifiedScope`:** 로컬 환경에 `pi` 바이너리와 `ANTHROPIC_API_KEY`·`OPENAI_API_KEY`가 없어 `pi_codemode` 실모델 arm은 미실행 상태다(향후 소유자 환경에서 `pi` 설치·키 제공 후 측정).
