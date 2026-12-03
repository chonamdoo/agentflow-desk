---
status: accepted
date: 2026-12-03
scope: agentflow-desk (server-rs/crates/af-desk-db, server-rs/crates/af-desk-server, experiments/pi-codemode-harness, experiments/code-mode-bench)
issue: chonamdoo/agentflow-desk#211
---

# ADR-0016: PM 봇 공통 읽기 전용 브리핑 MCP(`afdesk_ro`)와 Codex·Pi Code Mode 실험 경계

**결정 한 줄:** PM 봇의 프로젝트 브리핑(QA·미완료 작업·AF Core 실행 상태)은 기존 `/mcp`가 아니라 **턴 수명 로컬 루프백 읽기 전용 MCP 서버(`afdesk_ro`)**로 통합 제공한다. 프로바이더 연결·권한·데이터 원천·완료 증거는 **`1A / 2B / 3B / 4A`** 조합으로 고정한다. Code Mode는 기본 기능으로 넣지 않고 P1(Codex 네이티브 `--enable code_mode` 실험)과 P2(격리된 Pi RPC·QuickJS-WASI 하네스)에서 정확도·권한 통과 후 토큰·왕복·지연 이득을 실측해 선택 채택한다.

## 1. 배경과 확인된 사실

| 사실 | 근거 |
| --- | --- |
| 기존 `/mcp` 엔드포인트는 `HostInstallToken`으로 임의 `botId`를 수용하며 `computer_click`·`qa_mobile_boot`·`desk.bots.estop` 같은 상태 변경 도구를 같은 `tools/list`에 노출한다. `outputSchema`도 없다. | `server-rs/crates/af-desk-server/src/routes_batch4/mcp_endpoint.rs:36-248, 407-436` |
| `DeskDb::list_qa_requests`와 `get_qa_request`는 내부에서 `sweep_expired_qa_leases_on_conn`으로 DB를 수정하므로 읽기 전용 브리핑에 쓸 수 없다. | `server-rs/crates/af-desk-db/src/write.rs:1616-1637` |
| `compute_qa_overall_verdict`는 `QaAttemptState::Cancelled`를 `has_queued`에 묶어 전체 판정을 `Queued`로 계산한다. 브리핑이 플랫폼 원시 상태(`cancelled`)를 가리면 "iOS 취소"가 대기 중으로 오해될 수 있다. | `server-rs/crates/af-skill-bundle/src/qa_summary.rs:373-396` |
| `project.read` 권한은 이미 존재하며, 테스트가 `project.read`·`fs.read_project`·`*`만으로는 `qa.read`를 부여하지 않음을 고정하고 있다. `is_host_only_capability("qa.read")`는 비스킬 턴 MCP 필터에 `qa.read`가 새지 않게 막는다. | `app/apps/server/src/bots/runtime/project-discovery.ts:146-171`, `server-rs/crates/af-desk-db/tests/qa_summary_skills_p0.rs:116-131, 217-236`, `skill_release.rs:74-77` |
| `session_runner.rs`의 Claude `--mcp-config` 금지 테스트는 `IsolationScope::Session`과 사용자 `sess.mcp_servers` 유출 차단이 목적이다. `bot_chat_runner.rs`는 `--strict-mcp-config` 존재만 검사한다. ADR-0010은 `claude -p`의 네이티브 MCP 스킬(SEP-2640) 미지원과 `af` run 번들 고정을 다루며, 봇 턴은 `af` run이 아니다. | `server-rs/crates/af-desk-server/src/session_runner.rs:6157-6265`, `bot_chat_runner.rs:5571-5590`, `docs/adr/0010-skills-over-mcp-central-distribution.md:18, 25, 105` |
| `af status --board`는 `desired`·`card_state`·`prs[].sha`만 반환하며 `.summary.verify`와 `run.done` 이벤트 SHA를 포함하지 않는다. `IMPLEMENTER-GUIDE.md` §3.8은 "`af` 호출을 이어 붙이는 서비스"를 금지한다. | `design/SPEC/CONTRACTS.md:249-271`, `design/SPEC/IMPLEMENTER-GUIDE.md` §3.8 |
| `bot_deliverables` 테이블은 Drizzle 마이그레이션에 정의돼 있으나(컬럼 `receipt_state = 'SEALED'`, `type = 'af_run'`, `superseded_by IS NULL`), 기존 Rust `af-desk-db`에는 읽기 함수가 없었다. | `app/apps/server/drizzle/20261126121645_af_delegation_approvals_run_step/snapshot.json` |
| 로컬 설치 `codex-cli 0.173.0`에서 `code_mode`와 `code_mode_only`는 `under development / false`이고 `code_mode_host`·`code_mode_interrupt`·`code_mode_host_output_truncation`은 `stable / true`다. | 로컬 실측 `codex --version`, `codex features list` (2026-12-03) |
| `earendil-works/pi`(`4fcd17e9`, MIT)의 `packages/codemode`는 Pi 에이전트 의존성이 없는 독립 QuickJS-WASI 패키지(`quickjs-wasi@3.6.2`)이며, `coding-agent`의 `toScriptValue`는 MCP 도구에 `outputSchema`가 선언된 경우에만 `structuredContent`를 구조화 객체로 스크립트에 넘긴다. | `earendil-works/pi` `packages/codemode/package.json`, `packages/coding-agent/src/extensions/codemode/execute.ts:514-520` |

## 2. 결정 사항

### 2.1 P0 전송 표면: 턴 수명 로컬 루프백 읽기 전용 MCP (`afdesk_ro`)

- `RoutingMcpServer`(ADR-0011)의 보안 전송 규칙을 그대로 적용한 별도 읽기 전용 서버를 턴마다 `127.0.0.1:0`에 연다.
  - 32바이트 운영체제 난수 Bearer 토큰(상수 시간 비교), `Host`(`127.0.0.1:<port>`/`localhost:<port>`)·`Origin`(금지)·`POST`·`MCP-Protocol-Version` 검사, 본문 64 KiB 상한, 동시 연결 8개, 턴 상태(`Pending`/`Open`/`Closed`) 게이트, 턴당 6회 호출 상한.
  - `bot_id`는 모델 인자로 받지 않고 서버 턴 바인딩에서만 고정한다.
  - 서버가 모든 호출(`tool_name`, `project_id`, `outcome`, `duration_ms`, 출처별 상태)을 메모리 감사 로그에 기록해 벤치마크의 정본 하위 도구 호출 수(`subtool_calls_server`)로 쓴다.
- 노출 도구는 4종으로 고정하며 모든 입력은 `additionalProperties: false`, 모든 도구는 `outputSchema` 선언 + `structuredContent` + 동일 JSON 텍스트 + `redact_mcp_output`을 반환한다:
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
   - 같은 프로젝트의 run ID 목록에 대해 `bot_deliverables`에서 `type = 'af_run' AND receipt_state = 'SEALED' AND superseded_by IS NULL` 행을 읽기 전용으로 조회한다(테이블이 없는 최소 테스트 DB에서는 빈 맵 반환).
   - 봉인 영수증이 있으면 `evidence: "sealed_receipt"`(`sealedSha256` 포함), `desired == "done"`이지만 봉인 영수증이 없으면 `evidence: "board_only_unverified"`(`verifiedDoneRuns`에 미포함), 진행 중이면 `evidence: "in_progress"`로 표기한다.

### 2.3 Code Mode 실험 경계 (P1 · P2) 및 선택 채택 경로

- **Desk 코어 비오염**: Pi는 `SupportedProvider` 닫힌 enum(`Claude | Codex | Agy`)에 추가하지 않고 `experiments/pi-codemode-harness/`에 격리한다(`AFDESK_EXPERIMENT_PI=1` 환경변수 게이트).
- **P1 (Codex 네이티브)**: 기존 `codex exec` 격리를 완화하지 않고 옵트인 플래그(`--enable code_mode` / `--enable code_mode_only`, 기본 꺼짐)와 로컬 프로브·4-arm 벤치마크 하네스(`experiments/code-mode-bench/`)로 실측한다.
- **P2 (Pi RPC 격리 하네스)**:
  - `--mode rpc --no-session --no-mcp --no-skills --no-tools --tools codemode,get_project_brief,get_qa_status,list_incomplete_items,get_af_runs --agent-dir <tmp>`로 기동한다.
  - 내장 `codemode` 확장을 `models: false`·`appendEntry` 생략(무영속 `store`)으로 교체하고, `user_bash` 훅과 RPC 발신 명령 허용 목록(`prompt`, `get_state`, `get_session_stats`, `abort`)으로 셸 실행을 이중 차단한다.
  - 자식 프로세스에는 전체 `process.env`를 상속하지 않고 최소 허용 변수만 주입하며, 프롬프트 전 `get_state`로 활성 도구를 검증하고 엄격한 LF 전용 JSONL 파서를 사용한다.
- **Stage 2 진화 경로 (벤치마크 통과 후에만 선택 채택)**:
  - P1/P2 실측에서 정확도·권한 테스트를 먼저 통과하고 토큰·왕복·지연 이득이 확인되면, `@earendil-works/pi-codemode`(QuickJS-WASI, 64 MiB 메모리 상한, 15초 시간 상한, 턴 6회 호출 상한 공유, `globals` 없음, `storeWrites` 폐기)를 `afdesk_ro` 뒤의 `run_readonly_codemode` 도구로 연결한다(Stage 2a: 격리 Node 워커 사이드카 → 배포 단일화·등급 A cgroup v2 고정 시 Stage 2b: `crates/af-codemode` `wasmtime + quickjs-wasi`, `design/SPEC/notes/code-mode-research.md` 정합).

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
