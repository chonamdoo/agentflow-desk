---
status: accepted
date: 2026-11-25
scope: agentflow-desk, server-rs, desk-gpui
---

# ADR-0002: 삭제 가능한 하네스, 동작하는 봇, 순수 Rust 코어 및 계약 정합 결정

> `1c2b7368e` 이후 TS 서버 경로는 삭제됨. 현재 위치는 `af` 호출기 `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`(`invoke_af_with_env`), DB 파일명 `af-desk-server/src/host_adopt.rs:17`(`agentflow.db`), 서버 잠금 `af-desk-server/src/host_cli.rs:37`(`desk.server.lock`)이다. Electron 셸(`app/apps/desktop`)은 `c23a631e8`에서 걷어냈고 데스크톱은 `experiments/desk-gpui/`다. `progress-loop.ts`·`run-driver.ts`·`copy-assets.mjs`의 Rust 대응은 [미확인]. `#360` Stage 2(`360-unship-s2`, 2026-12-08)에서 런타임 호출자 0건이 확인된 `crates/af-provider-exec/`, 루트 `Cargo.toml`·`Cargo.lock`, 및 `shim_firings` 테이블(`20261208020000_drop_shim_firings/migration.sql`)을 Unship했고, Gate G1 크기·지연·SHA-256 검증은 [`ADR-0023`](./0023-large-codebase-context-scoping-and-harness-boundaries.md) §2.6에 따라 `af-desk-tools size-speed-gate`로 일원화했으며 `NoStaticExtensionImport` 영구 가드는 유지한다. 아래 본문의 경로는 결정 당시 근거로 둔다.

Phase 5(`design/SPEC/P5-DELETABLE-HARNESS-RUST.md`) 구현에 앞서 Fable 5.2 통합 설계(`design/SPEC/notes/p5-full-design-fable52.md`)와 GPT-6.2-Astra xhigh 갭 리뷰(`design/SPEC/notes/p5-gap-review-astra62.md`)에서 도출된 소유자 승인 아키텍처·계약 결정을 본 ADR로 고정한다. 기존 절대 규칙(`AGENTS.md`), 코드 품질·`no-comments` 원칙(`docs/adr/0001-coding-and-design-principles.md`), 코딩 계약(`design/SPEC/CONTRACTS.md`), 비코딩 봇 불변식(`design/SPEC/P4-BOT-PLATFORM.md`)과 함께 적용한다.

## 1. 소유자 승인 계약 정합 결정표 (`C-1`–`C-4`, `E4`)

| 항목 | 결정 내용 | 계약 처리 구분 | 근거 및 적용 경계 |
|---|---|---|---|
| **C-1: 물리 DB 및 서버 상호배제 잠금** | Desk 서버 물리 DB의 정본 파일명을 `<home>/agentflow.db`로 확정한다(레거시 계약 명칭 `desk.db`와 레거시 파일명 `codeden.db`의 읽기·백업 복원 폴백은 유지). 서버 생존 기간 동안 `<home>/desk.server.lock`의 커널/PID 배타 잠금으로 온라인 백업·복원과의 상호배제를 보장한다. | **명시적 계약 개정 반영** (`CONTRACTS.md` §9, §20.2, §26.4) | `app/apps/server/src/paths.ts`·백업 모듈이 이미 `agentflow.db` + `codeden.db` 폴백을 구현 중이며, `O_EXCL` 잔존 잠금 위험을 커널/PID 상호배제 규범으로 닫는다. |
| **C-2: `afScope` 코딩 워커 프로바이더** | `af` 코딩 워커(`af start --provider`, `tools.lock.json`)는 **`claude \| codex` 2종**으로 확정한다. `agy`/`cursor`/`grok`/`opencode`/`generic-acp`는 비-af 봇/세션(`unscoped`) 전용이며 `gemini` CLI 프로바이더는 은퇴한다. | **현 계약 유지** (`CONTRACTS.md` §3.4, §14) | ACP/MCP 지원 여부만으로 `unscoped` 프로바이더를 `af` 코딩 워커로 승격하지 않는다. |
| **C-3: 비-Linux 등급 C·D 역할 범위** | cgroups v2가 없는 비-Linux 등급 C·D 호스트(macOS 등)에서 Orchestrator/PM 역할 세션은 호스트 출처·origin 격리(`CONTRACTS.md` §18.4) 하에서 실행하도록 명시 허용한다. Linux cgroups v2 역할 범위와 `claude \| codex` 코딩 워커 스코프는 그대로 유지한다. | **명시적 계약 개정 반영** (`CONTRACTS.md` §18.1) | macOS Darwin은 cgroups v2가 없으므로 역할 세션 우회를 비공식 구현으로 방치하지 않고 호스트 출처 격리 조건부 예외로 계약에 고정한다. |
| **C-4: `provider_backoff` `waiting.since` 임시 폴백** | `af`가 권위 있는 backoff deadline을 노출하기 전까지 호스트 진행 루프가 `waiting.since`를 `provider_backoff` 재시도 임시 폴백으로 사용하는 것을 허용한다. 사람 대기(`human`), 예산 정지, 보류/중단은 타이머로 재개하지 않는다. | **명시적 계약 개정 반영** (`CONTRACTS.md` §19) | `app/apps/server/src/af/progress-loop.ts`의 기존 재시도 가드와 `CONTRACTS.md` §19 진단 필드 분류 사이의 충돌을 임시 예외로 명시한다. |
| **E4: Electron 규율 항목** | `P4-BOT-PLATFORM.md`에 `E4`의 독립 정의가 존재하지 않는다. 원문 출처가 `P4`에 확정될 때까지 `E4`는 **미검증(unverified)** 상태로 남기고 `E1`, `E2`, `E3`, `E5`(`bench-desk-memory.mjs --scenario bots-all --json`)만 준수 판정한다. | **미검증 유지** (계약 변경 없음) | 존재하지 않는 기준에 대해 허위 통과 서명을 금지한다(Review Alpha 원칙). |

## 2. 핵심 아키텍처 결정

### 2.1 Dual MCP 트랜스포트 및 어댑터 (`2025-11-25` + `2026-07-28`)
- 설치된 `@modelcontextprotocol/sdk` (`1.32.2`)는 `2025-11-25`까지 지원하므로, `2026-07-28` 확장을 단일 SDK 업그레이드에 의존하지 않는다.
- Inbound `/mcp` 엔드포인트, 독립 Outbound MCP 클라이언트, Runner 프록시(`Mcp-Method`·`Mcp-Name`·`Mcp-Protocol-Version` 헤더 패스스루)에 버전별 어댑터를 두어 `tasks`·`skills`·`files`를 단일 내부 코어 포트로 정규화한다.
- Capability Gate는 연결별 `server/discover`와 요청 협상 결과만 읽으며 `provider.mcp === true`나 프로바이더 ID로 분기하지 않는다.

### 2.2 소유권 경계: `af` 코어 vs Rust 실행 코어 vs TypeScript 서버 vs 내장 확장
- **코딩 상태 단일 소유자 (`af`):** `.agent-flow/` 원장, 워크트리, 게이트, `run.done`은 오직 Rust `af` CLI(`app/apps/server/src/af/invoke.ts` 단일 진입점)가 소유한다. 비코딩 봇 산출물은 `deliverable.sealed`, MCP task `completed`는 입력 증거일 뿐이며 세 신호를 절대 혼합하지 않는다.
- **순수 Rust 실행 코어 (`crates/af-provider-exec` 단일 크레이트 — `#360` Stage 2 Unship 완료):** 결정 당시 `#![forbid(unsafe_code)]`, 외부 크레이트 0개, 릴리스 바이너리 `< 1 MiB` 제약 아래 결정적 프리미티브와 `Subscription` FSM을 소유했다. Wave 4 Rust 단독 이관 완료 후 런타임 호출자가 0건이 되어 `#360` Stage 2(`360-unship-s2`)에서 루트 `Cargo.toml`·`Cargo.lock`과 함께 삭제(Unship)했다.
- **SQLite 영속 상태 (Class A 코어):** SQLite 마이그레이션은 `server-rs/crates/af-desk-db/migrations/`에서 단일 관리하며(`bot_mcp_tasks` 복합 PK `(server_id, task_id)`, `bot_skill_staging`, `bot_mcp_file_hosts`, `bot_exec_hosts`), 미사용 `shim_firings` 테이블은 순방향 마이그레이션 `20261208020000_drop_shim_firings`(`DROP TABLE IF EXISTS shim_firings;`)으로 제거했다.
- **신뢰된 내장 확장 경계 (Class B → `NoStaticExtensionImport` 영구 가드 유지):** `extensions/ext-mcp-{tasks,skills,files}/` 폴더 삭제 후에도 코어(`app/`, `server-rs/`)가 `ext-mcp-*`를 정적 import/require/`mod` 하지 못하도록 `NoStaticExtensionImport` 영구 가드는 `af-adr-lint`에 그대로 유지한다. `From a link` 및 가져온 스킬은 절대 실행 코드로 로드하지 않고 데이터로만 처리한다.

### 2.3 Ship & Unship 적합성 (삭제를 전제한 설계)
- `tools/verify-guard-mutations.sh`는 격리된 작업 트리에서 가짜 프로바이더 여정으로 안전 가드 변이를 검사하는 Class B 야간 도구다. `AFDESK_B_OFF=1`이면 건너뛴다. 모델에서 생성한 시험이 정책의 모든 거부 분기를 덮고 세 달 연속 변이 생존이 0건이면 수동 변이 목록을 삭제한다.
- **QA 재생과 MCP 어댑터 (#754).** 화면 관측, 대상 찾기, 결과 검증과 기록 재생은 `af-journey-runner`가 맡는다(Class A). 세션별 `afdesk_qa` 연결은 `server-rs/crates/af-desk-server/src/qa_mcp.rs`와 그 하위 모듈(Class B)에 둔다. 세 프로바이더는 세션의 쓰기 권한이 허용할 때 같은 `af-desk-server qa-mcp` 프로세스에 표준 입출력으로 연결한다. `AFDESK_QA_MCP_OFF=1` 또는 `AFDESK_B_OFF=1`이면 이 연결을 끈다. **삭제 조건(Unship Trigger)** 세 프로바이더가 같은 `journey.v1`을 직접 기록하고 실행하며 재생 검사에 통과하면 `qa_mcp`와 연결 코드를 함께 삭제한다. 삭제 후에는 저장한 여정을 `--strict-replay`로 검증한다.
- CLI(`app/apps/cli/scripts/copy-assets.mjs`)와 Desktop(`app/apps/desktop/scripts/copy-assets.mjs`) 패키징 모두에 `af-provider-exec`와 `extensions/ext-mcp-*`를 포함한다.
- Unship 적합성 시험은 반드시 **패키징 상태에서 native + 3개 shim이 각각 실제 호출되는 기준선**을 먼저 증명한 뒤, 임시 사본에서 각 폴더 개별 삭제 3회 + 전체 삭제 1회(총 4회)마다 frozen install·build·start·call·restart를 검증한다.
- `ShimRegistry`는 노출(`evaluations`), 네이티브 우회(`bypassed`), shim 발동(`firings`)을 **완전한 일별 버킷** 단위로 집계하며, 연속 N일 동안 유효 노출 하에 `firings == 0`일 때만 사람 승인 삭제 후보로 제안한다.
- 프로젝트 학습 기록 주입·롤백 수집·리뷰 상한 도달 기록·재시도 명세 작성은 서버의 `self_improvement` 모듈에서 `AFDESK_B_OFF=1`로 끈다. 리뷰 3회 상한은 계속 적용한다. 재시도 명세는 실행 권한을 부여하지 않는다. 상위 코어가 같은 프로젝트별 기록과 검증 조건을 제공하면 이 Class B 경계를 제거한다.
- 결정 카드 삼각검증(`dc2`, `server-rs/crates/af-desk-server/src/triangulation.rs`)은 코어 상태 기계에 얽히지 않는 Class B 경계 모듈로 격리하고 `AFDESK_B_OFF=1`로 즉시 끌 수 있게 둔다. 독립성 등급(`cross_provider`, `same_provider`)별로 삼각검증을 거친 카드 **200건** 이상을 집계했을 때 `split` 비율이 **2% 미만**이면 해당 등급의 삭제(Unship) 후보로 올리며, 메이저 모델 릴리스마다 재점검한다.
- **Rust 붙이기 루프 경계 및 삭제 조건 (`af-attach-loop-rust.md` §2.10):** `server-rs/crates/af-desk-server/src/features/af_cli/attach*.rs`와 호출기의 `spawn_af_supervised`·`scope_exec_argv`는 코어 상태 기계에 얽히지 않는 단일 호스트 경계로 격리한다. **삭제 조건(Unship Trigger):** `af` 코어가 워커 기동과 수명주기를 직접 소유하게 되면 `attach*.rs`를 단일 diff로 제거한다. 되풀이 제한(10초·3회·5분)과 정체 상한(5턴)은 Class B 능력 보조로 호스트 설정에만 두며 `AFDESK_B_OFF=1`로 끈다. `attach_inbox.rs`의 계산 INBOX 계층과 `af:` 가드도 같은 경계의 Class B이며 `attach*.rs`와 함께 지운다.
- **Rust 공장 루프 경계 및 삭제 조건 (`dark-factory-rust-loop.md` §8, `CONTRACTS.md` §7.7):** 공장 루프(`server-rs/crates/af-factory-core`, `server-rs/crates/af-desk-server/src/factory/`)는 영구 코어(Class A)와 삭제 가능한 하네스(Class B)를 모듈 경계로 분리한다. **Class A 영구 경계:** `af-factory-core` 항목 상태 기계와 불변식 I1–I6, `boot-hold` > `estop` > `kill switch` 문지기, 일일 예산·항목 상한·크기·보호 경로·신뢰 작성자 가드의 존재, `af start` 전 `request_id` 선기록, 토큰에 접근하지 않는 `GithubPort` 경계. `af-factory-core`는 Class B 설정을 읽지 않으며, 정책 수치(동시 빌드·열린 PR·연속 실패·크기 상한·CI 유예)는 사람이 정하는 정책 값으로 분리해 값이 없어도 안전한 쪽으로 닫는다. **Class B 삭제 가능 경계 및 삭제 조건(Unship Trigger):** (1) `loop_task.rs`의 30초 폴링 pass — `af` 코어가 사건 흐름(`af status --all --watch --events`)으로 공장 구독을 제공하면 폴링을 제거하고 구독으로 바꾼다. (2) `github_gh.rs`의 `GhCli` 출력 해석 — `af` 코어가 이슈·PR·CI 상태를 board에 실어 내보내면 제거한다. (3) 키워드 기반 유형 분류 — 이슈 템플릿·라벨이 유형을 항상 제공하면 제거한다. (4) Desk 쪽 일일 예산 집계 — M7 코어 비용 천장이 들어오면 제거하고 코어 값을 읽는다. (5) 2차 웹 어댑터·라이브 평가 실행기(`tools/factory-eval/`) — 웹 공장 화면을 걷어내거나 프로바이더 공식 평가가 대체하면 제거한다.
- **AGY PM macOS Seatbelt OS 샌드박스 경계 및 삭제 조건 (`HD-1 (가)`):** `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs`는 `AFDESK_AGY_PM_SANDBOX=1` 명시 옵트인 하에서만 동작하며 `AFDESK_B_OFF=1`/`AF_B_OFF=1`, 비-macOS, `/usr/bin/sandbox-exec` 미존재 시 fail-closed로 닫히는 단일 Class B 경계다. 호스트 `data_dir`·`lock_home`·`token_file`과 `HOME` 민감 자격증명 경로(심볼릭 링크 대상 포함)를 기본 읽기 차단하고 `skills-readonly`·턴별 범위 첨부(`sessions/<id>`, `bots/<bot>/<conv>`, `rooms/<id>`)·턴별 `tmp/af-skill-mcp-<id>`·격리 `profiles/<id>`·`clones/<id>`만 Seatbelt 마지막 규칙 우선(last-match-wins)으로 좁게 허용하며, 루프백 아웃바운드는 와일드카드(`localhost:*`) 없이 해당 턴에 결속된 로컬 MCP 서버 포트만 허용하고 Desk `desk_port`·`attach_port` 루프백과 `AFDESK_TOKEN`·vault 키 환경을 차단한다(QA/라이브 브라우저 CDP 포트 등 비인가 루프백 포트 접근 원천 차단; `session_work_items_mcp`는 `desk_port`를 공유하는 동안 샌드박스 턴 연결 목록에서 제외한다). **잔여 위험:** (1) macOS Seatbelt는 아웃바운드 `tcp *:443`과 `udp *:53`에 호스트명 필터를 지원하지 않으므로 모델 API 외 HTTPS 엔드포인트 차단은 제공하지 않는다(단 `localhost:443`은 차단). (2) Seatbelt `(allow file-read*)` 기반이므로 `data_dir`·`lock_home`·`token_file`과 `HOME_SENSITIVE_CREDENTIAL_SUBPATHS` 밖의 일반 사용자 파일·이웃 작업 디렉터리는 계속 읽을 수 있다. (3) 호스트 Keychain 로그인(`AGY_CLI_FORCE_FILE_TOKEN_STORAGE!=1`) 시 `agy`가 OAuth 토큰 조회를 위해 `/usr/bin/security`와 `SecurityServer`/`securityd.xpc`를 호출하므로 호스트 Keychain 접근이 열려 있다(격리 파일 토큰 프로필과 `StrictLoopbackOnly`에서는 `/usr/bin/security`와 Keychain mach 서비스·`Library/Keychains`를 모두 차단한다). **삭제 조건(Unship Trigger):** 업스트림 `agy` CLI가 OS Seatbelt 래퍼 없이 파일시스템·네트워크 격리를 강제하는 네이티브 read-only 권한 잠금을 제공하면 `agy_sandbox_profile.rs`, `providers/mod.rs`·`providers/drivers.rs`·`routes_batch3/mod.rs`·`routes_batch3/sessions_inbox_orch.rs`·`server.rs`·`capability/misc.rs` 배선, `agy_routing.rs` `port()`·`agy_acp.rs` 래핑(원래 `CAPABILITY_UNAVAILABLE_CODE` 거부 복원), `tests/agy_pm_sandbox_e2e.rs`, 및 `tools/check-adr-ci.sh`·`tools/test-check-adr-ci-ssot.sh` 항목을 단일 diff로 제거한다.
- **`google/anneal` Lean 4 형식 검증 게이트 경계 및 삭제 조건:** `design/anneal/`과 `tools/check-anneal.sh`는 Class A 스칼라 커널 `server-rs/crates/af-desk-server/src/orchestration/hold_gate_scalars.rs`를 `GlobalHoldGate`와 중복 없이 직접 연결해 MIR->Lean 4 총정확성·불변식(전체 `BitVec 64`/`BitVec 8`/`Bool` 도메인에 걸친 생성 세대 단조 증가, 구 세대 E-STOP 무시 및 동일 세대 조건부 재적용(재기록 금지), `cancel` 보류 우회 불가, 구·동일 세대 `pause` 해제 거부, `mode_tag >= 3` 거부)을 검증하며 `AFDESK_B_OFF=1`/`AF_B_OFF=1`로 끌 수 있는 로컬/옵트인 전용 Class B 하네스다. 비활성 상태에서 단일 패키지 검사는 건너뛰고, 필수 검사인 `--all`은 종료 코드 2로 실패한다(`ADR-0029` §4 동결 및 Actions 일시 중단 기간 동안 `.github/workflows/**`와 `tools/check-adr-ci.sh`에는 미배선하며, 해당 파일 수정 PR에는 `sh tools/check-anneal.sh --all` 영수증 첨부를 수동 리뷰 규칙으로 둔다; Actions 재개 및 동결 해제 시 Linux CI 워크플로에 정식 편입한다; macOS에서는 `anneal-rustc-capture` 및 `ExecSeal` Linux 커널 요구 때문에 호스트 마운트 0건(`mounts: []`) `limactl` VM `af-anneal`로 스트리밍 위임한다). **삭제 조건(Unship Trigger):** (a) `GlobalHoldGate` 스칼라 규칙이 상위 `af` 코어 CLI 크레이트로 완전히 이전되거나 (b) 다른 형식 검증·모델 검증이 CI에서 동일 불변식을 대체 보장하면 `design/anneal/hold_gate_scalars/`만 제거한다(Class A `hold_gate_scalars.rs` 자체는 유지).
- **결정 카드 `file_line` 실재 검증의 중간 경로 TOCTOU 잔여 위험 (`dc3`, #621):** `server-rs/crates/af-desk-server/src/file_line_check.rs`는 마디별 `O_NOFOLLOW` 열기와 열린 fd·디스크 `dev`/`ino` 재대조로 경쟁을 좁히되 완전히 닫지는 못한다(`unsafe` 금지, `rustix` 미채택). 노출은 줄 수뿐이며 같은 사용자 권한이 필요하다. Windows 경로는 중간 디렉터리 정션을 다시 대조하지 못한다(`decision-card-core-grounding-a2ui.md` §3.2). **Unship Trigger:** 안전한 `openat2`/`rustix` 사용이 허용되면 fd 기준 `openat` 연쇄로 교체하고 재대조 단계를 삭제한다.
- **`google/anneal` 결정 카드 실재 검증 스칼라 커널 (`dc3`, #616):** 같은 하네스(`tools/check-anneal.sh`)가 `design/anneal/decision_grounding_scalars/`로 Class A `server-rs/crates/af-desk-server/src/decision_grounding_scalars.rs`(줄 범위 판정, 펜스 닫힘, 턴당 검사 파일 32개 상한, 항목당 결정 블록 8개·256 KiB 상한)를 전체 `BitVec 64`/`Bool` 도메인에서 증명한다. 운영 호출부는 `file_line_check.rs`·`decision_grounding.rs`·`session_genui.rs`다. 켜고 끄는 방법과 배선 동결 규칙은 위 항목과 같다. **삭제 조건:** 이 판정이 `af` 코어 크레이트로 흡수되거나 CI가 같은 불변식을 검증하면 `design/anneal/decision_grounding_scalars/`만 한 커밋으로 지운다(`decision_grounding_scalars.rs`는 Class A로 남는다).
- `design/anneal/policy_scalars/`는 Class B다. 상위 코어나 CI가 운영 코드의 중단·프로바이더·승인 규칙과 모든 자율성 상한을 동등하게 검증하면 이 패키지를 삭제한다.
- `design/anneal/swarm_provenance_scalars/`는 Class B다. 상위 코어나 CI가 운영 코드의 세대·디스패치·상태 전이·부모 권한·턴 권한 축소 규칙을 동등하게 검증하면 이 패키지를 삭제한다.
- `design/anneal/shared/`는 Class B다. 이 Lean 모듈을 쓰는 마지막 요청을 삭제하거나 이전하면 공유 모듈을 삭제한다. 마지막 증명 패키지를 삭제한 뒤에 `tools/check-anneal.sh`를 삭제한다. `af-policy`의 스칼라 커널은 Class A 영구 코어로 유지한다.
- **결과 기반 리뷰 정책 SZZ 측정 모듈 (`af-review-gate attribute`, #691 Stage 1):** `server-rs/crates/af-review-gate/src/attribute.rs`는 읽기 전용 git 이력 SZZ 귀속(제목 라벨과 병합 안쪽 상한 병렬 출력) 및 크기 비례 무작위 비교 기준(null)을 산출하는 Class B 경계이며 `AFDESK_B_OFF=1`/`AF_B_OFF=1`로 끈다. Class A 게이트 모듈(`tier.rs`·`judge.rs`·`eligibility.rs`·`rounds.rs`·`policy.rs`)은 이 모듈을 import하지 않는다. **삭제 조건(Unship Trigger):** `af-core` 원장이 `run.done` 이벤트에 제어기 계산 귀속 결과를 직접 기록하면 `attribute.rs`와 `attribute` 하위 명령을 단일 diff로 제거한다.

### 2.4 Anti-Slop Back Pressure 및 2-레인 품질 규율
- `dmmulroy/anti-slop`(MIT)과 Dex Horthy 12 Rules를 클린룸 적용해 `app/scripts/lint-anti-slop.mjs`를 `pnpm --dir app lint`에 편입한다.
- 모든 이탈 결함은 수정에 그치지 않고 타입/린터/차등 픽스처/회귀 시험으로 복리화한다.
- **Lane 1 (Class A 코어)**은 형식 모델·차등 동치성·적대적 리뷰·부정 시험을 강제하고, **Lane 2 (Class B 삭제 가능 확장)**는 비정적 결합·`AFDESK_B_OFF=1`·빠른 Unship으로 비용을 통제한다.

### 2.5 Hyrum's Law UI 계약 및 Review Alpha
- 1차 UI 표면에는 결과/산출물, 평문 한국어 권한 요청, `Needs you` 카드, 그리고 `M4` 보장 등급 배지만 노출하고 확장·shim·task·`CONTRACTS.md` §19 진단 필드는 접힌 `고급·진단` 서랍으로 격리한다.
- 모든 QA 보고서·봇 산출물·PR 검증 기록은 `verifiedScope`(실제 실행 명령·SHA·관측 수치)와 `unverifiedScope`(미실행·미관측 범위)를 명시적으로 분리한다.

### 2.6 순수 Rust 크기·성능 기준(vs Bun/TSRS) 및 Electron 메인·백그라운드 스레드 분리·메모리 규율
- **목표 ① 실행 파일 크기 예산 (Size Budget, `.agent-flow/perf-budgets.json`):** `crates/af-provider-exec`의 `< 1 MiB` / `<= 512 KiB` 게이트는 `#360` Stage 2 Unship으로 종료했고, 현재 Gate G1(`af-desk-tools size-speed-gate`)은 `af-desk-server`·`af-leader-mcp`·`desk-gpui` 바이너리 크기 상한과 `af-desk-server`/`af-leader-mcp` 시작 지연·RSS 예산을 강제한다.
- **목표 ② `bun` · `node`보다 빠르게 (Latency Gate):** Stage 1(`360-unship-s1`) 이관에 따라 `app/packages/contracts/src/evidence-sha256.ts` SHA-256 및 `af-leader-mcp initialize` 시작 지연의 Rust < Bun/Node 엄격 `<` 검증은 `af-desk-tools size-speed-gate`가 단독 수행한다.
- **Class B 우회 — `strip = "symbols"` 반복 (cargo #17678):** 현재 고정 툴체인(Cargo 1.94.1)은 `[profile.release]`의 `strip`을 `[profile.release.package.*]` 오버라이드로 상속하지 않아, 오버라이드된 패키지의 바이너리에 심볼 테이블이 남는다. `server-rs/Cargo.toml`의 모든 `[profile.release.package.*]` 표에 `strip = "symbols"`를 반복 기재하는 이유다. **Unship Trigger:** 고정 툴체인이 cargo #17678 수정을 포함하면 반복 줄을 모두 삭제한다.
- **Renderer(UI 스레드) 격리:** 렌더러에서 Electron·Node 내장 모듈·server/runner import를 전면 금지하고(`lint-electron-boundaries.mjs`: `renderer-no-electron-import`, `renderer-no-node-builtin`, `renderer-no-server-or-runner-import`), 렌더러 폴링 타이머·리스너 누수를 0건으로 유지한다(`lint-renderer-memory.mjs`).
- **Electron Main 스레드 비블로킹 규율:** Main 프로세스는 UI·창·트레이·IPC 라우팅만 전담하며, 기동 허용 목록 6개 파일 밖의 동기 파일·프로세스 I/O와 크로스 계층 import를 금지한다(`main-no-blocking-sync-io`, `main-no-renderer-import`, `preload-no-node-io`, `preload-no-app-cross-import`).
- **백그라운드 프로세스/스레드 분리:** SQLite I/O, MCP task 폴링(`run-driver.ts` 단일 타이머), 프로바이더 서브프로세스, 확장 호스트, 암호화 백업·복원, Rust 핫패스 검증은 반드시 백그라운드 프로세스(`apps/server`, `apps/runner`, 네이티브 `af-provider-exec`, 필요 시 `utilityProcess`/worker thread)에서만 실행하며 Main·Renderer 스레드에서 수행하지 않는다.
- **지속 메모리 상한 (`E1`, `E2`, `E3`, `E5`):** 창 파괴 전 flush 완료 및 `destroy()` 성공 후에만 핸들 해제(`E3`), `tray-only` 상태에서 활성 렌더러 0개 유지, `node --expose-gc app/scripts/bench-desk-memory.mjs --scenario bots-all --json`으로 `bots-10-idle` RSS 증가 `<= +15 MB`·기울기 `<= 1 MB/h`, `bots-3-active-fake` 증가 `<= +20 MB`를 상시 검증한다.
- **디렉터리 구조 = 결정론적 컨텍스트 (Directory structure as context):** 스레드·프로세스·삭제 경계를 물리 디렉터리로 고정한다 — `app/apps/web`(Renderer UI 스레드), `app/apps/desktop/src/main`(Electron Main), `app/apps/desktop/src/preload`(Preload 브리지), `app/apps/server`·`app/apps/runner`(백그라운드 프로세스), `crates/af-provider-exec`(순수 Rust 핫패스), `extensions/ext-mcp-*`(삭제 가능 능력 모듈). 에이전트와 린터가 디렉터리만 보고 실행 경계를 판정하고 월경을 기계적으로 차단한다(`lint-electron-boundaries.mjs`, `lint-single-core.mjs`).
- **핫패스 명시 (`*.hot.ts` / Rust 승격):** 매 틱·고빈도 실행 루프(WS 스냅숏 델타 투영, `drainOnce` 틱 평가, Work Board 버킷 투영 등)는 반드시 명시적 `*.hot.ts` 모듈로 격리하거나 순수 Rust(`crates/af-provider-exec`)로 승격하며, 틱당 불필요한 힙 할당·타이머 생성을 0으로 제한한다(Track 2에서 `lint-renderer-memory.mjs`·`lint-anti-slop.mjs`로 강제).

## 3. 버린 대안

- **외부 에이전트 CLI를 확장 RPC 워커로 spawn하는 안:** 설치 의존성, 2차 프로세스 수명 관리, 우회 실행 경로를 만들므로 폐기한다.
- **두 번째 Rust 크레이트(`af-harness-rt`) 신설 또는 Rust 내 SQLite 상태 기계:** 1 MiB·0 의존성 예산과 단일 코어 경계를 훼손하므로 폐기한다.
  > 부분 대체([`ADR-0006`](./0006-end-codeden-upstream-and-strangler-rust-api-migration.md)): 격리된 `server-rs/` 워크스페이스에 한해 Strangler Fig API 이관용 Rust 서버·검증 크레이트를 허용한다(루트 `Cargo.toml` 및 `crates/af-provider-exec` 불변식은 유지).
- **로컬 승인과 원격 `tasks/update` 네트워크 송신을 한 SQLite 트랜잭션에 묶는 안:** 네트워크 송신은 트랜잭션 원자성 밖에 있어 ACK 유실·중복 전송을 유발하므로 `send_intent` + 재조정 FSM으로 분리한다.
- **전역 `task_id` 단일 PK 및 `bot_run_skill_ref_reads`에 미승인 스킬 저장:** 서버 간 task ID 충돌과 기존 `references/%` SQLite CHECK 위반을 유발하므로 `(server_id, task_id)` 복합 PK와 `bot_skill_staging`을 채택한다.
- **발동 0회만으로 자동 삭제 PR 병합:** 트래픽 0과 모델 역량 내재화를 구분하지 못하므로 노출 게이트와 사람 승인을 유지한다.

## 4. 결과 및 확인 기준 (Consequences)

- `design/SPEC/CONTRACTS.md`의 `C-1`, `C-3`, `C-4` 최소 개정이 본 ADR과 동기화되며, `design/model/abort_model.py` 및 `design/model/gates_model.py`는 반례 0건·모델 diff 0을 유지한다.
- `extensions/ext-mcp-*` 중 어느 폴더를 삭제해도 코어 빌드·테스트가 통과하고, 미지원 경로는 fail-closed `capability_unavailable` 및 비종결 작업 `NEEDS_YOU`로 격리된다.
- Stage 3 구현 완료 판정은 `design/SPEC/P5-DELETABLE-HARNESS-RUST.md` Part 5의 전체 게이트와 외부 오라클 `O1`–`O10` 및 Reviewer 승인 후 `BUILD → TYPECHECK → LINT` 순서를 따른다.
