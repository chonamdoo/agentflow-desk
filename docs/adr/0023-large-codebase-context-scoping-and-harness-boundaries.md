# ADR-0023: 대규모 코드베이스 컨텍스트 스코핑, CLI 위임 및 하네스 경계 정책

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-04
- **기준 커밋**: 감사 기준 `main@3624cb49a` · Wave-4 반영 완료 `main@254a42775` (`dd4b7fbbf`, `0519dae3a`, `254a42775`)
- **적용 범위**: `server-rs` (`af-desk-server`, `af-desk-db`, `af-skill-bundle`), Mac GPUI (`desk-protocol`, `desk-gpui`), 저장소 규칙(`AGENTS.md`, `tools/`)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0010`](0010-skills-over-mcp-central-distribution.md), [`ADR-0012`](0012-unified-agent-instructions-and-workspace-permission-defaults.md), [`ADR-0014`](0014-declarative-architecture-ci-and-self-improvement-rules.md), [`ADR-0015`](0015-prompt-cache-and-context.md), [`ADR-0016`](0016-pm-readonly-briefing-mcp-and-codemode-experiments.md), [`ADR-0022`](0022-context-compaction-multisession-and-efficiency-gates.md)
- **비교 원전**: *대규모 코드베이스 에이전트 하네스 모범 사례(`2026-05-14`, 프로바이더 공식 가이드)* (`https://claude.com/ko/resources/articles/how-claude-code-works-in-large-codebases-best-practices-and-where-to-start`)
- **실측 프로바이더 CLI 버전**: `claude 2.1.336`, `codex-cli 0.173.0`, `agy 1.5.23`

**결정 한 줄:** 대규모 모노레포와 다중 레포에서 Agentic Search, 계층적 컨텍스트 스코핑, 결정적 훅·CI 강제, 온디맨드 스킬, 주기적 하네스 정리(Unship) 원칙을 `agentflow-desk` 3프로바이더(Claude·Codex·Antigravity(`agy`)) 아키텍처에 고정하고, 4분류 책임 경계(**Class A 영구 코어 / 프로바이더 CLI 네이티브 위임 / 3프로바이더 공통 Wave-4 채택 수정 / 보류 및 주기적 Unship 검토 대상**)와 개발자·에이전트 착수 체크리스트 5항목을 규범화한다.

---

## 1. 배경 및 오프라인 실측 근거

이 절의 수치와 파일 위치는 2026-12-04 기록이다. 선제 스킬 덤프와 `turn_context_dedup`은 그 뒤 지웠다(§2.6).

`main@3624cb49a` 시점에 *대규모 코드베이스 에이전트 하네스 모범 사례(`2026-05-14`, 프로바이더 공식 가이드)*의 7개 확장 계층(`CLAUDE.md` 계층화·Hooks·Skills·Plugins·MCP·LSP·Subagents)과 3대 운영 패턴(컨텍스트 스코핑·모델 진화별 하네스 정리·DRI/거버넌스)을 `agentflow-desk` 3프로바이더 구현과 대조 감사했다. 이어서 로컬 `claude-opus-5-5`(`--model opus --effort high`, 65턴, 읽기 전용)로 독립 적대적 교차 검토를 수행해 초안 지적(`BLOCKING 2`, `MAJOR 6`, `MINOR 11`) 전건을 원시 코드와 ADR로 재검증해 반영했다.

### 1.1 오프라인 바이트 실측 요약 (`main@3624cb49a`, 유료 LLM 호출 0회)

저장소 파일을 수정하지 않고 독립 오프라인 하네스에서 실제 공개 함수(`detect_workspace_stacks`, `resolve_workspace_auto_skills_injection`, `prepare_session_turn_context`, `render_open_work_items_block`, `SupportedProvider::{Claude, Codex, Agy}::launch`)를 본 저장소 대상으로 실행한 실측 결과는 다음과 같다.

| 관측 항목 | 실측 수치 (`main@3624cb49a` 기준) | 원인 및 코드 근거 |
|---|---|---|
| **모노레포 루트 스캔 오염** | 레포 루트에서 **12개 스택** 동시 감지(`rust`, `kotlin`, `android`, `compose`, `gradle`, `react_web`, `typescript`, `swift`, `ios`, `tailwind`, `tanstack_query`, `zod`). 순수 Rust(`server-rs/`) 작업에도 `android-guides`(원본 `2,190 B` / 포맷 `2,277 B`) + `android-clean-architecture`(원본 `4,089 B` / 포맷 `4,100 B`) = **포맷 `6,377 B`**(출력 `23,949 B`의 **26.6%**, 24 KiB 상한의 **25.9%**)가 주입되고 Rust 스킬 2종(`codebase-design`, `backend-api-contract`)이 탈락 | `resolve_session_project_metadata`가 프로젝트 지침 루트(`proj_path`)와 스킬 스캔 디렉터리(`workspace_dir`)를 한 변수로 결합해 명시 `session.cwd`가 `server-rs`여도 루트 기준으로 스캔 |
| **하위 `cwd` 단일 스캔 대조** | `server-rs` 및 `experiments/desk-gpui`: `rust` 단일 감지(Android 노이즈 `0 B`, Rust 스킬 2종 진입, 포맷 `24,505 B`). `app`: 웹 5스택(`24,527 B`). `mobile/android`: 4스택(`24,495 B`). `mobile/ios`: 2스택(`23,693 B`) | 작업 `cwd` 기준으로 스캔 루트를 분리하면 교차 스택 오염이 즉시 제거됨을 입증 |
| **64 KiB / 24 KiB 이중 예산 불일치** | Coding 6개 스킬 중 **3개 본문에 `[truncated to prompt budget]` 절단 표식 삽입**(`code-generation-discipline` `16,250 B → 4,145 B`, **74.5% 손실**)됐으나 `truncated_by_budget`가 `false`로 반환 | 선택 단계(`af-skill-bundle/src/auto_resolve.rs:17, 1782`, `64 KiB`)와 포맷 단계(`agent_instructions.rs:47`, `24 KiB`)의 예산 불일치 및 스킬 전체 탈락 시에만 플래그를 세우던 분기 |
| **Claude `T3` 리뷰 전환 이중 주입** | 단일 턴 호스트 주입 `system(26,487~31,822 B)` + `user(23,412 B)` = **`49,899 B`(기본 지침 `712 B`) ~ `55,234 B`(실측 전역 지침 `6,047 B`)**. `coding-and-review-principles`(`4,901 B`)와 `comment-authoring-discipline`(`4,009 B`)이 system·user 양쪽에 중복 | `ADR-0015 §2.2.1` PR-5 미이행으로 Claude `--append-system-prompt`에 auto-skills 섹션이 잔존하고, CLI spawn 전에 스킬 영수증을 선기록 |
| **기본 프로필 `/sync-cli` 중복** | 호스트 실측 `~/.agentflow-desk/INSTRUCTIONS.md` **`6,047 B`**가 기본 프로필 `$HOME` 파일(`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`)과 호스트 주입 양쪽에서 **100% 중복** | 격리 프로필(`CLAUDE_CONFIG_DIR`/`CODEX_HOME`/`AGY_HOME`)에서는 `$HOME` 파일이 미로드되나, 기본 프로필 계정에서는 중복 발생 |
| **`turn_context_dedup` 절감량** | `pm` 역할 `[Turn Context]` `44 B → 24 B`(**`20 B`/턴 절감**), 1개 프로젝트 `orchestrator` `139 B → 24 B`(**`115 B`/턴 절감**) | 다수 프로젝트 등록 Orchestrator 실측은 `[미확인]` |
| **필수 스킬 간 규칙 2중 반복** | `coding-and-review-principles`(본문 `4,800 B` / 파일 `5,141 B`)와 `comment-authoring-discipline`(본문 `5,109 B`)이 모든 Coding·CodeReview 턴에 동시 주입 | 두 스킬 모두 주석·린트 억제 금지 조항을 포함(`AGENTS.md`는 `ADR-0001` 포인터만 유지) |

### 1.2 미확인 범위 분리 (`AGENTS.md §8` 추론 금지)

아래 동작은 유료 라이브 호출이나 런타임 프로브를 수행하지 않아 `[미확인]`으로 기록하고 설계 가정으로 쓰지 않는다.

- Claude `-p` 모드 하위 디렉터리 `CLAUDE.md` 가산 로드 동작, `--system-prompt-snapshot=on` 라이브 `--resume` 재개 시 지침 변경 미반영 실측(`claude --help` 및 `ADR-0015 C5·G3` 문서 근거만 확인), `CLAUDE_SESSION_ISOLATION_ARGS` 하의 플러그인 LSP 및 사용자 설치 플러그인 잔존 여부 `[미확인]`.
- Codex `AGENTS.md` 계층 탐색 세부, `.ignore`·`permissions.deny` 동등성, LSP 지원 여부 `[미확인]`.
- Antigravity(`agy 1.5.23`) ACP 모드의 `~/.gemini/GEMINI.md` 자동 로드 및 하위 폴더 가산 탐색, 훅 플래그·LSP·ACP 서브에이전트 세부 스펙·자체 하네스 평가 CLI·조직 관리형 정책 게이트웨이 `[미확인]`.
- 다수 프로젝트가 등록된 Orchestrator 세션의 `turn_context_dedup` 실측 절감 바이트 `[미확인]`.

---

## 2. 확장 계층 및 책임 경계 (4분류 표준 — 개발 시 필수 참조표)

`agentflow-desk`에서 대규모 코드베이스 기능을 설계·수정·삭제할 때는 아래 4분류 표준표를 기준으로 책임 경계를 먼저 판정한다.

### 2.1 10축 총괄 참조표

| 축 (원전 계층·패턴) | **(a) Class A 영구 코어** (호스트 소유) | **(b) CLI 네이티브·저장소 위임** (호스트 미구현) | **(c) Wave-4 공통 채택 수정** (적용 완료) | **(d) 보류 및 주기적 Unship 검토** |
|---|---|---|---|---|
| **1. 지침 계층화** (`CLAUDE.md` / `AGENTS.md`) | 2단 심볼릭 안전 `INSTRUCTIONS.md` SSOT(`server-rs/crates/af-desk-server/src/agent_instructions.rs`의 `global_instructions_path`, `project_instructions_path`), Claude 정적 `StaticSystemPrompt`(`ADR-0015`) | 하위 디렉터리 `CLAUDE.md`/`AGENTS.md` 계층 탐색 | `/sync-cli` 기본 프로필 중복 안내 UI 정직화(`experiments/desk-gpui/crates/desk-gpui/src/agent_config_pane.rs`의 `CLI_SYNC_DEFAULT_PROFILE_NOTICE`) | `/sync-cli` 쓰기 경로(`server-rs/crates/af-desk-server/src/agent_instructions.rs`의 `sync_instructions_to_installed_clis`) Unship 검토(`ADR-0012 §1 결정 3항` 개정 필요) |
| **2. Hooks 및 결정론적 강제** | `tools/check-adr-ci.sh`(12단계), `tools/lint-diff.sh`, `af-arch-lint`(`ADR-0014`), `ADR-0001` 5단계 강제 계층, 읽기 전용 훅 API(`501 read_only_config`, `server-rs/crates/af-desk-server/src/routes_batch2/network_mobile_config.rs`의 `read_only_config`) | 프로바이더 CLI 런타임 훅 실행기(Claude settings/plugin 훅, Codex `hooks: stable true`) | — | (관측 참고: 읽기 전용 훅 인스펙터의 Codex·격리 프로필 미탐지는 경미한 관측 격차로 별도 추적) |
| **3. Skills** (경로 스코프·점진적 공개) | `server-rs/crates/af-desk-server/src/providers/mod.rs`의 `isolation_binding_args`(`--disable-slash-commands`, `--disable skill_search`, `--enable skip_host_skill_discovery`, `skills.config`), `ADR-0010` `skills.lock.json` SHA-256 digest 불변 배포(Ed25519 서명은 계획, 미구현 — §5) | CLI 네이티브 온디맨드 스킬 로딩 메커니즘 | ① `ADR-0015 §2.2` PR-5 Claude system 층 auto-skills 제거 + `prompt_dispatched` 후 영수증 기록 + `channel: "user_message"` + `compact_boundary`/`/compact` 영수증 리셋<br>② Desk 24 KiB 예산 일치 및 `truncated_by_budget` 정직화(`af-skill-bundle` 64 KiB `server-rs/crates/af-skill-bundle/src/verify.rs` 보존)<br>③ `skill_scan_dir` `session.cwd` 분리<br>④ `comment-authoring-discipline` 기본 자동 주입 Unship(`server-rs/crates/af-skill-bundle/src/auto_resolve.rs`, 키워드 온디맨드 유지) | 선제 스킬 덤프는 지웠다(§2.6). 명령줄 검증기가 쓰는 정적 `AFFINITIES`(`server-rs/crates/af-skill-bundle/src/auto_resolve.rs`)는 남아 있다 |
| **4. Plugins / 조직 배포** | 무인 `af` run용 서명 불변 스킬 배포(`ADR-0010`), 내장 확장 경계(`ADR-0002 §2.2`), Codex 세션 격리(`plugins={}`) | 범용 독자 플러그인 마켓플레이스·매니저(Claude·Codex·Agy 3종 모두 네이티브 `plugin` CLI 보유) | — | — |
| **5. MCP 서버** | 내부 스코프 MCP(`afdesk_work_items` `ADR-0022 §1.7`, 봇 `afdesk_ro` `ADR-0016`) 및 외부 `sess.mcp_servers` 차단 보안 불변식(`--strict-mcp-config`, `mcp_servers={}`, `server-rs/crates/af-desk-server/src/session_runner.rs`의 시험 `claude_invocation_never_exposes_mcp_config_or_tokens_in_argv`) | 외부 MCP 프로토콜 런타임(`claude mcp`, `codex mcp`, `agy mcp`) | `agent-config` MCP 탭 보안 격리 정직성 배너(`experiments/desk-gpui/crates/desk-gpui/src/agent_config_pane.rs`의 `MCP_SESSION_ISOLATION_NOTICE`) · `afdesk_ro`/`afdesk_pm` `_meta["com.agentflow.desk/budget"]` 읽기 예산/경과 시간 힌트 | 외부 MCP 명시 허용목록 패스스루(Class A 보안 불변식 변경이므로 별도 ADR 개정·소유자 승인 필수) · 프로바이더 런타임이 네이티브 턴 예산·경과 시간 텔레메트리를 모델에 직접 노출하면 `_meta` 예산 힌트 Unship |
| **6. LSP** (언어 서버 통합) | 언어 중립 호스트 경계(`ADR-0014 §1.2`: 언어별 파서·바이너리 서버 내장 금지, `af` 원장·`run.done` 불간섭) | 언어별 LSP 서버·파서 내장 및 무인 자동 설치 금지(기설치 외부 LSP 우선, CLI 네이티브 위임 원칙 유지) | — | **승인 예외 (`#1015` LS0, `CONTRACTS.md §36`)**: 언어 중립 외부 LSP 수퍼바이저 + 삭제 가능 Class B 읽기 전용 브리지(`afdesk_lsp`, `AFDESK_B_OFF=1`·`AFDESK_LSP_OFF=1` 격리, 사용자 명시 승인 후 SHA-256 검증 설치만 허용) |
| **7. Subagents** | 봇 하위 에이전트 read-only 경계(`SUBAGENT_MAX_SLOTS=3`, `SUBAGENT_EXECUTION_BOUNDARY`), Claude 사이드체인 사용량 분리 집계(`server-rs/crates/af-desk-server/src/providers/claude.rs`의 `is_claude_sidechain_event`) | 세션 내부 탐색 서브에이전트(Claude `--agents`, Codex `multi_agent_v2`, Agy `--agent`) | 은퇴 확정 `LegacySubagentHarness::Gemini` Unship(`server-rs/crates/af-desk-server/src/bot_shared.rs`의 `LegacySubagentHarness`. `LegacySubagentHarness::Cursor`·`SupportedProvider::Agy` 유지) | 교차 프로바이더 격리 read-only child 세션(`ADR-0022 §2` `R2-1 본체` 보류) |
| **8. 패턴 1: 컨텍스트 스코핑** | 심볼릭 링크·`..`·프로젝트 경계 이탈 차단(`server-rs/crates/af-desk-server/src/session_runner.rs`의 `resolve_session_project_metadata`), API 명시 `cwd` 전달 | `.ignore`, `.claude/settings.json` `permissions.deny`, 루트 코드베이스 맵(대상 저장소 Git 관리) | `skill_scan_dir`(작업 `cwd`)과 `instructions_dir`(`proj_path`) 분리(`server-rs/crates/af-desk-server/src/session_runner.rs`의 `SessionProjectMetadata`) | GPUI/워크트리 하위 `subdir` 선택 UI(`StartSessionRequest` 상대 `subdir` 보류) |
| **9. 패턴 2: 주기적 하네스 정리 (Unship)** | `ADR-0002 §2.3` Class A/B 분리 규율, `AFDESK_B_OFF=1` 게이트 | 프로바이더별 기능 수명주기(`claude plugin eval`, `codex features list`) | `LegacySubagentHarness::Gemini` 삭제 및 `ADR-0015` PR-5 중복 제거 | 3~6개월 또는 메이저 모델·CLI 출시 시 `auto_mode_fallback`·`/sync-cli`·`work_items` 컴팩션 재주입 재평가 |
| **10. 패턴 3: DRI / 거버넌스** | `REVIEW.md` 3라운드 상한(`MAX_REVIEW_ROUNDS=3`), `AGENTS.md §9` 듀얼 병렬 리뷰, `tools/check-adr-ci.sh` 메타 정책 약화 차단, `M7/G7` 인간 승격 차단 | 다인 엔터프라이즈 DRI·관리형 정책 게이트웨이(개인 구독 로컬-퍼스트 제품 범위 밖, `ADR-0010 §1`) | `AGENTS.md` 규칙 10 및 본 ADR로 거버넌스 고정 | — |

### 2.2 (a) Class A 영구 코어 (호스트 소유 — 삭제 금지)

모델이나 프로바이더 CLI 역량이 높아져도 `agentflow-desk` 호스트가 영구 소유해야 하는 불변식이다.

1. **결정론적 CI·린트 게이트**: `tools/check-adr-ci.sh`(12단계), `tools/lint-diff.sh`, `af-arch-lint`(`ADR-0014`), `ADR-0001` 5단계 강제 계층(주석 금지·`#[allow(...)]` 금지·스킵 테스트 금지·외부 경쟁 제품명 0건).
2. **리뷰 수렴 상한 및 듀얼 리뷰**: `REVIEW.md`(`MAX_REVIEW_ROUNDS = 3`)와 `AGENTS.md §9` 듀얼 병렬 리뷰 규율.
3. **불변 스킬 배포**: `skills.lock.json` 기반 `desk-tree-v1` SHA-256 digest 자가 검증과 철회 판정(`server-rs/crates/af-skill-bundle/src/registry.rs`, `server-rs/crates/af-skill-bundle/src/lock.rs`). Ed25519 서명 검증은 **계획, 미구현**이다(`ADR-0010`, §5 개정 기록).
4. **권한·세션 격리 경계**: `server-rs/crates/af-desk-server/src/providers/mod.rs`의 `isolation_binding_args`(`server-rs/crates/af-desk-server/src/providers/claude.rs`의 `CLAUDE_SESSION_ISOLATION_ARGS`가 `--disable-slash-commands`, `server-rs/crates/af-desk-server/src/providers/codex.rs`의 `CODEX_SESSION_ISOLATION_ARGS`가 `mcp_servers={}`·`--disable skill_search`·`--enable skip_host_skill_discovery`·`skills.config`), `ADR-0012` 권한 상한, `ADR-0016` 봇 격리, `server-rs/crates/af-desk-server/src/session_runner.rs`의 외부 `sess.mcp_servers` 유출 차단 시험(`claude_invocation_never_exposes_mcp_config_or_tokens_in_argv`). 이 격리 인자들은 Class B 보완이 아니므로 Unship 대상에 넣지 않는다.
5. **작업 원장 액터 분리**: `ADR-0022 §1.7`의 `WorkItemActor::UserHost`(완료 확정·원문 제약 수정·종결 재개방)와 `WorkItemActor::AgentMcp`(비종결 상태 전용, 교차 세션·`user_confirmed`·`verified_done`·원문 덮어쓰기 차단) 분리 및 로컬 스코프 MCP `afdesk_work_items` 경계.
6. **Class A/B 격리 스위치**: `ADR-0002 §2.3` 및 `AFDESK_B_OFF=1` 패스스루 경계.

### 2.3 (b) 프로바이더 CLI 네이티브 위임 (호스트 중복 구현 금지)

아래 5개 영역은 프로바이더 CLI 또는 대상 저장소의 설정 계층이 소유한다. Desk 호스트에 중복 구현하지 않는다.

1. **하위 디렉터리 `CLAUDE.md`/`AGENTS.md` 계층 탐색**: 대상 저장소 하위 디렉터리 지침의 탐색·병합은 각 프로바이더 CLI 네이티브 로직에 맡긴다.
2. **런타임 훅 실행기**: Desk 호스트는 결정론적 린트·CI 게이트와 Claude 설정 읽기 전용 인스펙터(`POST`는 `501 read_only_config`, `server-rs/crates/af-desk-server/src/routes_batch2/network_mobile_config.rs`)만 유지하고, 별도 런타임 훅 실행 엔진을 만들지 않는다.
3. **독자 플러그인 마켓플레이스**: Claude(`claude plugin`), Codex(`codex plugin`), Antigravity(`agy plugin`) 모두 네이티브 플러그인 관리 CLI를 제공하므로 4번째 범용 플러그인 매니저를 호스트에 추가하지 않는다.
4. **다국어 LSP 데몬 내장**: `ADR-0014 §1.2`의 언어 중립 원칙에 따라 Desk 호스트(`server-rs/`)에 언어별 LSP 서버 바이너리나 언어 파서를 내장하거나 무인 자동 설치하지 않는다. 단, Class A 세션 격리(`--strict-mcp-config`, `--disable plugins`, `plugins={}`, `mcp_servers={}`) 하에서 3프로바이더 균일 CLI 위임이 성립하지 않는 문제를 해소하기 위한 승인 예외(`#1015` LS0, `#797#issuecomment-7665281267`)로, **언어 중립 외부 LSP 수퍼바이저와 삭제 가능 Class B 읽기 전용 브리지(`afdesk_lsp`)**에 한해 `CONTRACTS.md §7.6·§28·§36` 경계 안에서 허용한다(기설치 우선, 사용자 명시 승인 후 SHA-256 검증 설치, 유휴·RSS·동시 상한 실측 적용, `AFDESK_B_OFF=1`/`AFDESK_LSP_OFF=1` 단일 격리).
5. **`.ignore`·`permissions.deny`·코드베이스 맵**: 탐색 노이즈 차단 파일과 저장소별 디렉터리 지도는 대상 저장소의 Git 버전 관리 설정 계층에 위임해 Desk 비침습 원칙(`ADR-0012`)을 지킨다.

### 2.4 (c) 3프로바이더 공통 채택 수정 (Wave-4 적용 완료: `dd4b7fbbf`, `0519dae3a`, `254a42775`)

오프라인 실측으로 입증된 이중 주입·예산 불일치·모노레포 오염·UI 정직성 격차·은퇴 하네스 5건은 Wave-4에서 3프로바이더 공통으로 반영 완료했다.

1. **`ADR-0015 §2.2` PR-5 완수 및 컴팩션 영수증 리셋 (`dd4b7fbbf`, `254a42775`)**:
   - Claude 정적 `StaticSystemPrompt`는 유지하되 `--append-system-prompt`에서 동적 auto-skills 섹션을 제거해(`server-rs/crates/af-desk-server/src/session_runner.rs`) `T3` 호스트 이중 주입(`55,234 B → ~24 KiB`, 56% 절감)을 해소했다.
   - `run_turn_with_evidence`(`server-rs/crates/af-desk-server/src/providers/drivers.rs`)로 실제 `prompt_dispatched`가 확인된 뒤에만 `persist_session_skill_receipts`(`server-rs/crates/af-desk-server/src/agent_instructions.rs`)를 기록해 spawn 실패·취소 턴의 허위 영수증을 차단했다.
   - 영수증 스키마에 `SESSION_SKILL_RECEIPT_CHANNEL_USER_MESSAGE = "user_message"`를 추가해(`server-rs/crates/af-desk-server/src/agent_instructions.rs`) 업그레이드 이전의 구형 영수증이나 비-`user_message` 영수증을 미발송으로 취급한다.
   - 수동 `/compact`(`server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs`) 및 자동 `compact_boundary`(`server-rs/crates/af-desk-server/src/session_runner.rs`의 `handle_non_success_compaction_boundary`, 실패·중단 턴의 `compact_boundary` 포함) 발생 시 `reset_session_skill_receipts`(`server-rs/crates/af-desk-server/src/agent_instructions.rs`)로 리셋 마커를 기록해 다음 턴에서 스킬 본문이 누락 없이 재주입되도록 고정했다.
2. **Desk 24 KiB 예산 일치 및 `truncated_by_budget` 정직화 (`dd4b7fbbf`)**:
   - Desk 프롬프트 경로(`server-rs/crates/af-desk-server/src/agent_instructions.rs`)는 `resolve_auto_skills_with_budget(..., policy.byte_budget)`(`MAX_AUTO_SKILLS_PROMPT_BYTES = 24_576`)으로 선택·포맷 예산을 일치시키고, 개별 스킬 본문이 절단될 때(`any_body_truncated`)도 `truncated_by_budget = true`를 정직하게 반환한다.
   - `server-rs/crates/af-skill-bundle/src/auto_resolve.rs`의 기본값 `DEFAULT_AUTO_SKILLS_BYTE_BUDGET = 64 * 1024`는 `server-rs/crates/af-skill-bundle/src/verify.rs`(`CHECK_NO_LINT_SUPPRESSION`)의 오프라인 검증 범위를 깨지 않기 위해 그대로 보존했다.
3. **스킬 스캔 루트(`skill_scan_dir`)와 프로젝트 지침 루트(`instructions_dir`) 분리 (`dd4b7fbbf`, `254a42775`)**:
   - `server-rs/crates/af-desk-server/src/session_runner.rs`(`SessionProjectMetadata`, `normalize_non_traversing_path`, `verify_dir_no_symlinks_from_root`, `verify_dir_within_allowed_root`, `resolve_session_project_metadata`)에서 `..`·심볼릭 링크·프로젝트 경계 이탈을 차단한 명시 `session.cwd`를 `skill_scan_dir`로 분리하고, `ADR-0012` 2단 프로젝트 `INSTRUCTIONS.md` 조회는 기존 `proj_path`(`instructions_dir`)를 유지했다.
4. **`agent-config` UI 정직성 안내 배너 (`0519dae3a`, `254a42775`)**:
   - `experiments/desk-gpui/crates/desk-gpui/src/agent_config_pane.rs`에 `MCP_SESSION_ISOLATION_NOTICE`(보안 격리 정책으로 일반 대화 세션에는 내장 작업 목록 도구만 자동 연결되며, 등록한 외부 MCP 서버는 참고 설정으로 저장되고 격리된 세션과 봇 실행에는 자동 전달되지 않음)와 `CLI_SYNC_DEFAULT_PROFILE_NOTICE`(기본 프로필 계정에서 외부 CLI 동기화 시 Desk 세션과 지침이 중복 적용될 수 있음) 배너·문구를 `ADR-0008` SSOT 토큰으로 배치하고, `pane_layout_audit.rs`에서 다크·라이트 테마 및 다중 해상도 레이아웃 실측을 통과시켰다.
5. **은퇴 확정 `LegacySubagentHarness::Gemini` Unship (`dd4b7fbbf`, `254a42775`)**:
   - `ADR-0002 C-2`에서 은퇴가 확정된 `gemini` CLI 분기를 `server-rs/crates/af-desk-server/src/bot_chat_runner.rs`에서 삭제하고, `is_retired_legacy_provider`·`unsupported_or_retired_provider_error`로 기존 DB 설정 유입 시 fail-closed 안내를 반환하도록 정리했다.
   - `ADR-0002 C-2`의 비-af(`unscoped`) 허용 목록인 `LegacySubagentHarness::Cursor`(`cursor`)와 1급 `SupportedProvider::Agy`(`agy`)는 그대로 유지했다.

### 2.5 (d) 보류 및 주기적 Unship 검토 대상 (3~6개월 주기 또는 메이저 모델·CLI 출시 시 재평가)

아래 8개 항목은 현재 보류하거나 정량 트리거 도달 시 단일 diff로 삭제(Unship)한다.

| 대상 | 분류 및 현황 | 보류 근거 또는 Unship 트리거 |
|---|---|---|
| **1. GPUI/워크트리 하위 `subdir` 선택 UI** | **보류** (`experiments/desk-gpui/crates/desk-protocol/src/sessions.rs`의 `StartSessionRequest`, `server-rs/crates/af-desk-db/src/write_sessions.rs`의 `resolve_session_cwd_from_project`) | API 경로 `cwd`와 `skill_scan_dir` 분리는 완료됨. GPUI `StartSessionRequest` 상대 `subdir` 피커와 `worktree_root.join(subdir)` 결합은 UI·경로 이탈 방어·워크트리 테스트 표면적이 크므로, 모노레포 하위 워크트리 직접 기동 수요가 검증될 때 별도 범위로 재평가한다. |
| **2. 외부 MCP 명시 허용목록 패스스루** | **보류 (소유자 승인 게이트)** (`server-rs/crates/af-desk-server/src/providers/claude.rs`, `server-rs/crates/af-desk-server/src/providers/codex.rs`, `server-rs/crates/af-desk-server/src/providers/agy.rs`, `server-rs/crates/af-desk-server/src/session_runner.rs`) | 외부 `sess.mcp_servers` 차단은 `ADR-0010`·`ADR-0016`·`ADR-0022 G9`와 부정 시험으로 고정된 **Class A 보안 불변식**이다. 허용목록 패스스루로 전환하려면 별도 ADR 개정, 비밀 분리·미승인 `.mcp.json` 차단 설계, 소유자 사전 승인이 모두 선행되어야 한다. |
| **3. 24 KiB 선제 스킬 덤프** | **지움** (§2.6) | 첫 턴에 스킬 본문을 미리 넣는 방식은 지웠다. 세션은 필요할 때 `af_skills`로 읽는다. 직접 지정한 스킬의 선택 규칙과 그 삭제 조건은 `ADR-0031` §5에 있다. `ADR-0010` 무인 `af` run의 고정 주입과 `isolation_binding_args`(Class A)는 그대로 둔다. |
| **4. `/sync-cli` 쓰기 경로·`auto_mode_fallback`·`com.agentflow.desk/budget` `_meta`·대용량 창 압축 스케일링** | **Class B 재평가 대상** (`server-rs/crates/af-desk-server/src/agent_instructions.rs`의 `sync_instructions_to_installed_clis`, `server-rs/crates/af-desk-server/src/providers/claude.rs`의 `auto_mode_fallback`, `server-rs/crates/af-desk-server/src/readonly_brief_mcp.rs`와 `server-rs/crates/af-desk-server/src/orchestration/pm_mcp.rs`의 `_meta`, `server-rs/crates/af-desk-server/src/bot_shared.rs`의 `compaction_token_threshold_for_window`) | • **`/sync-cli` 쓰기 경로**: 외부 터미널 동기화 수요 대비 기본 프로필 중복 혼동이 크면 `ADR-0012 §1 결정 3항`을 개정해 쓰기 경로를 폐기한다.<br>• **`auto_mode_fallback`**: 업스트림 Claude CLI가 대상 플랜 전반에서 `--permission-mode auto`를 정식 지원하거나 사전 capability 판별을 제공하고 연속 관찰 기간 발동 `0건`이면 삭제한다(`ADR-0022 §1.5`).<br>• **`com.agentflow.desk/budget` `_meta`**: 프로바이더 CLI/런타임이 네이티브 턴 예산·경과 시간 텔레메트리를 모델에 직접 노출하면 `readonly_brief_mcp.rs`·`pm_mcp.rs` `_meta` 주입을 단일 diff로 제거한다.<br>• **`> 200K` 창 비례 압축 스케일링 (`gemini`, `[1m]`, `-1m`)**: 프로바이더 네이티브 컴팩션·컨텍스트 손실 실측 데이터나 런타임 창 크기 조회가 확보되면 `compaction_token_threshold_for_window`를 재조정하거나 제거한다. |
| **5. 외부 LSP 수퍼바이저 및 읽기 전용 브리지 (`afdesk_lsp`, `#1015` LS0)** | **Class B 승인 예외 (`CONTRACTS.md §36`)** (`AFDESK_B_OFF=1` · `AFDESK_LSP_OFF=1` 격리, `lsp.manager` · `lsp.bridge` 기능 표지) | **Unship 트리거**: ① 3프로바이더(`claude`·`codex`·`agy`)가 모두 Class A 세션 격리 안에서 호스트 제어 가능한 네이티브 LSP를 제공하거나, ② 3~6개월 또는 200턴 이상 실측 평가에서 품질·지연·토큰 효용이 미미할 때 외부 LSP 수퍼바이저와 `afdesk_lsp` 브리지를 단일 diff로 삭제한다. 언어별 파서·바이너리 내장 금지(`ADR-0014 §1.2`)와 `af` 원장·`run.done` 불간섭(`CONTRACTS.md §7.5`)은 영구 유지한다. |
| **6. `qa` 스킬 본문과 참조 파일** | **Class B 재평가 대상** (`skills/desk/qa/1.1.0/SKILL.md`, `skills/desk/qa/1.1.0/references/`, `server-rs/crates/af-skill-bundle/src/auto_resolve.rs`; 기존 시험 `three_providers_enforce_readonly_skills_dir_no_write_and_no_mcp_leak`(`server-rs/crates/af-desk-server/tests/skills_auto_loader_e2e.rs`), `tools/skill-eval-loop/qa-behavior.test.mjs`; 담당 `#2527`·`#2528`·`#2529`) | **Unship 트리거**: 지원하는 프로바이더 모두에서 `qa` 스킬 본문과 참조 파일이 없을 때도 결함을 같은 수로 찾을 때 축소 또는 제거를 검토한다.<br>**끄는 방법**: `AFDESK_B_OFF=1`로 자동 스킬 전달 전체를 끄거나(`server-rs/crates/af-desk-server/src/agent_instructions.rs`), 설정 `skills.autoLoad = false` 또는 세션 `start_meta`의 `autoSkills: false`·`autoSkillsMode: "off"`로 자동 주입을 끈다(`server-rs/crates/af-desk-server/src/session_runner.rs`). 발행된 릴리스는 수정하거나 삭제하지 않는다. 줄일 때는 새 버전을 발행하거나 자동으로 붙이는 코드를 줄이고, 뺄 때는 자동으로 붙이는 코드를 없앤다(`#2529`). 릴리스 철회는 `ADR-0010`의 `revoked`·`purged` 절차를 따른다. |
| **7. 종료 훅과 서버 쪽 완료 검사 재시도** | **Class B 재평가 대상** (세 CLI 공통 개발 종료 훅 `tools/dev-stop-hook.sh`(`#2523`), 스모크 시험 `tools/test-dev-stop-hook-smoke.sh`; 고객 프로젝트 서버 쪽 완료 검사 재시도 `#2525`·`#2526`) | **Unship 트리거**: 재시도로 고쳐진 비율이 미미하거나, 지원하는 프로바이더 CLI가 모두 계속 시키는 횟수의 상한과 미검증 종료 판정을 자체 제공할 때 단일 diff로 제거를 검토한다.<br>**끄는 방법**: 개발 종료 훅은 `AF_DESK_DEV_HOOKS=1`도 `AF_VERIFY_*` 환경 변수도 설정하지 않으면 기본 꺼짐으로 바로 종료한다(`tools/dev-stop-hook.sh`). 서버 쪽 완료 검사(`server-rs/crates/af-desk-server/src/completion_checks.rs`)는 구현 완료(`#2526` 종료)됐으나, 일반 빌드에서는 `is_capability_enabled()`가 `false`를 반환하고(`server-rs/crates/af-desk-server/src/completion_checks.rs`, `test`·`feature = "test-support"` 전용) 기능 표지 `sessions.completion_checks`는 기본 `disabled`다(`server-rs/crates/af-desk-server/src/capability/sessions.rs`). 클라이언트 참조 파일 실측은 `app/` 15건·`mobile/android/` 19건·`mobile/ios/` 10건·`experiments/desk-gpui/` 0건(`#2548`은 종료됨)이며, 네 클라이언트의 실서버 증빙이 나올 때까지 출시를 막는다(통합 추적 `#2547`은 닫혔고 표지는 그대로 꺼져 있다). 계약(`CONTRACTS.md §51`, `ADR-0038`)은 기본 꺼짐과 `AFDESK_B_OFF=1` 차단, 최대 3번 상한을 요구한다. |
| **8. 코딩 턴 경과·남은 시간 표시 및 읽기 전용 환경·하네스 진단 (`CD-G6`)** | **Class B 격리 모듈** (`server-rs/crates/af-desk-server/src/turn_budget_diagnostics.rs`, `GET /api/diagnostics/harness`, `GET /api/sessions/:id`·`/snapshot`의 `turnTiming`, `CONTRACTS.md §60`) | **Unship 트리거**: 지원하는 모든 프로바이더 CLI가 턴 경과·남은 시간과 읽기 전용 환경 건강 진단을 네이티브로 제공하거나, 3~6개월 정기 감사에서 운영 의존도가 0건으로 확인될 때 단일 diff로 제거한다.<br>**끄는 방법**: `AFDESK_B_OFF=1`이면 세션 조회 응답에서 `turnTiming`을 생략하고 진단 엔드포인트는 `classBDisabled: true`, `turnTimingEnabled: false`, `activeTurns: []`를 반환한다. DB·`af` 원장·`run.done` 쓰기 권한은 0건이며 모바일 토큰은 `DeniedForMobile` + `owner_required`로 fail-closed 차단한다. |

- **공통 유지 기준**: 한 프로바이더라도 품질이 나빠지면 보완을 유지한다. 새 모델 하나의 결과만으로 모든 프로바이더에서 지우지 않는다.
- **제외 대상 (Class A 영구 불변식)**: 권한, 범위별·프로젝트별 정지(`host_boot_hold` > `scope_paused`(자동화 전체 끄기 `settings.automations.enabled = false`·공장 전역 `kill switch`·봇 일시정지 등) > `project_paused`(프로젝트 `kill switch`·프로젝트별 자동화 일시정지 등), `CONTRACTS.md` §30.3) 및 개별 봇·대화·작업 중단(전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지한다), 호출 상한, 원장(`af`), 완료 증거(`run.done`·`evidence_ref`)는 재검토·제거 대상에서 제외한다.

#### 모델이 새로 나왔을 때의 재평가 절차

비교 방법은 이미 [`tools/skill-eval-loop/ABLATION.md`](../../tools/skill-eval-loop/ABLATION.md)에 있다. 새 문서를 만들지 않고 아래 순서로 연결한다(`#2524`).

1. 모델 호출 없는 회귀 시험을 먼저 돌린다(`tools/skill-eval-loop/ABLATION.md`의 `skill_ablation`·`tools/skill-eval-loop/cases/check.mjs`·`tools/skill-eval-loop/qa-behavior.test.mjs` 등).
2. 뺄 후보를 한 번에 하나만 고른다. `/doctor prompt-audit`은 후보를 찾는 데 쓸 수 있지만 모델을 호출하며, 제안을 자동으로 적용하지 않는다.
3. 예상 모델 호출 수를 이슈에 적고 소유자 승인을 받는다(`design/SPEC/IMPLEMENTER-GUIDE.md` §3).
4. `tools/skill-eval-loop/ABLATION.md` 절차대로 같은 과제로 비교하고, 빼거나 유지한 이유와 근거를 `§2.6`에 남긴다.

### 2.6 주기적 Unship 실행 이력 (Unship Log)

메이저 모델·CLI 출시나 3~6개월 정기 재평가(`§2.5`)를 마치면 제거(Unship)한 항목뿐 아니라 **유지하기로 결정한 항목**도 비교 근거(`tools/skill-eval-loop/ABLATION.md`), 대상 프로바이더, 이유와 함께 이 표에 남긴다(`#2524`).

| 단계 · 날짜 | 대상 | 조치 내용 | 후속 조건 |
|---|---|---|---|
| **Stage 1 (`#360 4A` Option B, `360-unship-s1`, 2026-12-06)** | ① Gate G1 JS 대비 벤치 이관<br>② `af-skills-sync` 기본 비활성화 | ① `app/packages/contracts/src/evidence-sha256.ts`(4,096 B × 1,000) SHA-256 + 실측 `af-leader-mcp initialize` 시작 지연의 Rust < Bun/Node 엄격 `<` 검증을 `af-desk-tools size-speed-gate`에 이관했다(기존 `af-provider-exec-bench --strict-vs-js`는 Stage 2 전까지 병행 유지해 Gate G1 공백 0건 보장).<br>② `af-desk-server`에서 `af-skills-sync`를 기본 꺼짐(default-off) Cargo 피처 `skills-sync` 뒤로 옮겨 기본 빌드에서 라우트(`404 feature_disabled`), `boot_hold`, `desk-doctor` 연동을 격리했다(`--features skills-sync` 및 `skills_sync_e2e`는 유지, `ADR-0010 §2.6·§3 P1` 연동). | Stage 2(`360-unship-s2`)로 이어져 완료됨. |
| **Stage 2 (`#360 S2`, `360-unship-s2`, 2026-12-08)** | ① `crates/af-provider-exec/` + 루트 `Cargo.toml`/`Cargo.lock` 삭제<br>② `shim_firings` 테이블 삭제 마이그레이션<br>③ Gate G1·린트·ADR 동기화 | ① 런타임 호출자 0건을 확인한 뒤 루트 `Cargo.toml`·`Cargo.lock`·`crates/af-provider-exec/`를 삭제하고 `tools/check-adr-ci.sh` Stage 6, `.github/workflows/adr-dev-guide-ci.yml`, `.agent-flow/perf-budgets.json`, `af-desk-tools size-speed-gate`, `tools/test-check-adr-ci-ssot.sh`, `tools/test-g6-docs-structure.sh`에서 `af-provider-exec` 참조를 제거했다.<br>② `af-desk-db/src/`·`af-desk-server/src/` 호출자 0건을 확인하고 순방향 마이그레이션 `20261208020000_drop_shim_firings/migration.sql`(`DROP TABLE IF EXISTS shim_firings;`)을 추가했다.<br>③ `af-adr-lint`에서 `ADR-0006-PROVIDER-EXEC-ZERO-DEPS` 규칙과 `af-provider-exec` 픽스처를 제거하되 `NoStaticExtensionImport` 영구 가드는 유지했고, `ADR-0002`·`ADR-0006`·`AGENTS.md`를 동기화했다. | `#360` Stage 1–2 전 범위 완료(`ext-mcp-*` 잔재 0건 확인, `af-skills-sync` default-off 유지, `NoStaticExtensionImport` 및 `size-speed-gate` 영구 게이트 유지). |
| **`turn_context_dedup` (#754, 2026-12-12)** | `[Turn Context]` 중복 생략 | 모듈과 커밋·무효화 호출을 지웠다. 한 턴에 아끼는 양이 `20 B`였다. | `[Turn Context]`는 매 턴 그대로 보낸다. |
| **선제 스킬 덤프 (`ADR-0032` → #4819)** | 첫 턴 24 KiB 본문 주입 | 세션이 필요할 때 `af_skills`로 읽게 바꿨다. 비교 수치는 `ADR-0031` §6에 있다. | 직접 지정한 스킬은 계속 넣는다(`ADR-0031` §5). |
| **CD-G6 기준선 등록 (2026-12-27)** | `turn_budget_diagnostics.rs` (`turnTiming` + `GET /api/diagnostics/harness`) | Class B 격리 모듈과 `AFDESK_B_OFF=1` 킬스위치, 읽기 전용·무권한(`isRunDoneTruth: false`, DB·`af` 원장·`run.done` 쓰기 0건), 모바일 fail-closed 차단(`DeniedForMobile` + `owner_required`) 및 분기(3~6개월) Unship 감사 기준선을 등록했다. | 2027-03-27~2027-06-27 정기 재평가 또는 메이저 프로바이더 CLI 출시 시 §2.5 8번 행 트리거 대조. |

---

## 3. 개발자·에이전트 착수 체크리스트 (요약 5항목)

대규모 코드베이스 관련 기능이나 프롬프트·하네스 변경에 착수하기 전에 아래 5항목을 반드시 확인한다(`AGENTS.md` 규칙 1·10 연동).

1. **루트 지침은 얇게, 전문 워크플로는 온디맨드 스킬로 분리한다.**
   루트 `AGENTS.md`, `CLAUDE.md`, 전역 `INSTRUCTIONS.md`에는 핵심 불변식과 문서 포인터만 두고, 긴 절차·도메인 규칙은 작업 유형별 읽기 전용 스킬로 분리해 컨텍스트 비대화를 막는다.
2. **프로바이더 CLI가 네이티브로 제공하는 기능은 호스트에 중복 구현하지 않는다.**
   하위 지침 탐색, 런타임 훅 실행기, 범용 플러그인 매니저, 언어별 LSP 파서·바이너리 내장, `.ignore`/`permissions.deny`/코드베이스 맵은 Claude·Codex·Antigravity CLI 및 대상 저장소 설정 계층에 위임한다. 단, `#1015`(LS0) 승인 예외에 따른 언어 중립 외부 LSP 수퍼바이저와 Class B 읽기 전용 브리지(`afdesk_lsp`)는 `CONTRACTS.md §36`과 §2.5 Unship 조건 아래에서만 허용한다.
3. **결정적 규칙은 프롬프트가 아니라 코드·훅·CI·원장으로 강제한다.**
   주석·린트 억제 금지, 외부 경쟁 제품명 0건, 권한·세션 격리, `run.done`·`evidence_ref` 기반 완료 검증, 3라운드 리뷰 상한은 프롬프트 당부에 의존하지 않고 `check-adr-ci.sh`, `lint-diff.sh`, `af-arch-lint`, SQLite 제약, 부정 시험으로 강제한다.
4. **모노레포 스택 감지와 스킬 스캔은 작업 `cwd` 기준으로 수행한다.**
   프로젝트 지침(`instructions_dir`)과 스택 스캔 루트(`skill_scan_dir`)를 분리하고, 심볼릭 링크·`..`·프로젝트 경계 이탈 검증을 통과한 작업 `cwd`만 스캔해 타 스택 스킬 오염을 차단한다.
5. **메이저 모델·CLI 출시 시 또는 3~6개월 주기로 Class B 하네스를 점검해 과감히 Unship한다.**
   새 보완을 넣을 때는 반드시 `AFDESK_B_OFF=1` 격리 경계와 Unship 트리거를 함께 적고, 정기 점검에서 실측 이득이 없거나 업스트림 CLI가 해결한 Class B 하네스는 단일 diff로 삭제한다.

---

## 4. 대안 비교 요약 및 검증·준수 기준

### 4.1 핵심 설계 갈림길 대안 비교 (`AGENTS.md §8`)

| 갈림길 | 채택안 | 비교 대안 및 영향·장단점 |
|---|---|---|
| **스킬 주입 정책** | **Wave-4 PR-5 + 24 KiB 정합화 완료, 선제 덤프는 그 뒤 지움(§2.6)** | • *현행 유지*: Claude `T3` `49.9~55.2 KiB` 이중 주입과 74.5% 절단 오보고 지속(기각).<br>• *선제 덤프 즉시 전면 삭제*: 턴당 최대 `24~47 KiB` 절감 가능하나 `claude -p` 네이티브 MCP 스킬 미지원(`ADR-0010`)으로 대화형 스택 가이드 공백 발생 → 3~6개월 Unship 트랙으로 관리. |
| **외부 MCP 설정 UI-실행 불일치** | **격리 불변식 유지 + UI 정직성 배너(`MCP_SESSION_ISOLATION_NOTICE`)** | • *미사용 저장소 즉시 삭제*: 혼동은 완전히 사라지나 향후 허용목록 도입 시 저장소 재설계 필요.<br>• *명시 허용목록 패스스루*: 사내 MCP 활용 가능하나 Class A 보안 불변식·부정 시험(`session_runner.rs:7895-7985`) 변경이므로 별도 ADR·소유자 승인 게이트로 보류. |
| **기본 프로필 `/sync-cli` 중복** | **UI 중복 안내 보강(`CLI_SYNC_DEFAULT_PROFILE_NOTICE`)** | • *중복 감지 해시 가드 신설*: `6,047 B` 중복은 줄이나 프로필 환경변수와 CLI 로드 규칙 추정에 의존하는 새 Class B 분기 증가(`ADR-0002` 간결성 원칙과 긴장) → 비채택.<br>• *`/sync-cli` 쓰기 경로 폐기*: 중복 원천 제거 가능하나 `ADR-0012 §1 결정 3항` 개정 필요 → 주기적 Unship 검토 대상 유지. |
| **모노레포 `cwd` 스코핑** | **스캔 루트(`skill_scan_dir`) `cwd` 분리, GPUI `subdir` UI는 보류** | • *즉시 GPUI/워크트리 `subdir` 피커 도입*: GPUI·워크트리 하위 기동 가능하나 프로토콜·UI·경로 방어 표면적 증가 → 수요 검증 후 재평가. |

### 4.2 객관적 검증 및 준수 관문

본 ADR과 후속 변경은 다음 기계적 검증을 모두 통과해야 한다.

1. **`sh tools/check-adr-ci.sh`**: Stage 1 `af-adr-lint` 자가 시험을 포함한 전체 파이프라인 종료 코드 `0`.
2. **`sh tools/lint-diff.sh --staged`**: 종료 코드 `0`, 위반 `0건`.
3. **외부 경쟁 제품명 0건 (`ADR-0008`)**: 본 ADR 문서와 변경 diff 전체에서 외부 경쟁 제품명 매칭 `0건`(지원 프로바이더 `Claude`·`Codex`·`Antigravity`/`agy` 및 `ADR-0002 C-2` 코드 식별자 `LegacySubagentHarness::Cursor`·`cursor`만 허용).
4. **주기적 Unship 추적**: 메이저 모델·CLI 업그레이드 또는 3~6개월 점검 시 §2.5 표의 각 Class B 항목에 대해 실측 발동률·바이트 절감량을 기록하고, 트리거 충족 항목은 단일 diff로 삭제한다.

## 5. 개정 기록

- **2026-12-11 ([#669](https://github.com/chonamdoo/agentflow-desk/issues/669) Q5)**: §2.1 표(3번 축)와 §2.2 3항의 "`skills.lock.json` 기반 Ed25519 서명·철회 검증"을 "계획, 미구현"으로 고쳤다.
  - `reviewed_releases()`(`server-rs/crates/af-skill-bundle/src/registry.rs:181-194`)는 내장 락을 파싱하고 `verify_release_files`(`server-rs/crates/af-skill-bundle/src/lock.rs:312-318`)로 SHA-256 digest만 확인한다.
  - `skills/skills.lock.json`에 `signature` 필드는 0건이다.
  - Ed25519 서명 코드는 중앙 스킬 스토어(`server-rs/crates/af-skill-bundle/src/store/signing.rs:1-12`, `server-rs/crates/af-skills-mcp/src/admin.rs:6`)에만 있고, 내장 락·스테이징 경로에는 연결되지 않았다.
  - 서명 검증을 이 경로에 붙이기 전까지 이 항목은 digest 무결성만 Class A로 본다. 문서는 지우지 않았다(#669 결정 3).
- **2026-12-13 ([#1015](https://github.com/chonamdoo/agentflow-desk/issues/1015) LS0, 소유자 승인 [#797#issuecomment-7665281267](https://github.com/chonamdoo/agentflow-desk/issues/797#issuecomment-7665281267))**: §2.1 표(6번 축), §2.3 4항, §2.5 Unship 표(5번 행), §3 2항을 부분 개정했다.
  - `ADR-0014 §1.2`(언어별 파서·바이너리 내장 금지)와 `CONTRACTS.md §7.5`(`af` 원장·`run.done` 불간섭)를 유지하되, Class A 세션 격리(`--strict-mcp-config`, `--disable plugins`, `plugins={}`, `mcp_servers={}`) 하에서 3프로바이더 균일 LSP 위임이 성립하지 않는 문제를 풀기 위해 **언어 중립 외부 LSP 수퍼바이저 + 삭제 가능 Class B 읽기 전용 브리지(`afdesk_lsp`)**를 승인 예외로 편입했다.
  - 기설치 외부 LSP 우선, 무인 자동 설치 금지, 사용자 명시 승인 + SHA-256 검증 설치, 유휴·RSS·동시 상한 실측, `AfWorker` 연결의 선행 모델 검토(`swarm_board_model`), `AFDESK_B_OFF=1`/`AFDESK_LSP_OFF=1` 격리와 Unship 조건을 고정했다(세부 계약: `CONTRACTS.md §7.6·§28·§36`).
- **2026-12-22 ([#2524](https://github.com/chonamdoo/agentflow-desk/issues/2524))**: §2.5와 §2.6을 보완했다.
  - §2.5 Unship 재검토 표에 `qa` 스킬 본문과 참조 파일(6번 행), 종료 훅과 서버 쪽 완료 검사 재시도(7번 행)를 추가하고, 각 행에 제거 조건과 끄는 방법을 적었다.
  - 한 프로바이더라도 나빠지면 유지한다는 기준과 Class A 제외 대상(권한·정지·호출 상한·원장·완료 증거)을 명시하고, 새 모델 출시 시 재평가 절차를 `tools/skill-eval-loop/ABLATION.md`와 §2.6 기록 규칙으로 연결했다.
- **2026-12-27 (`CD-G6`)**: §2.5 Unship 재검토 표에 8번 행(코딩 턴 경과·남은 시간 표시 및 읽기 전용 환경·하네스 진단, `turn_budget_diagnostics.rs`)을 추가하고 §2.6에 분기(3~6개월) 정기 감사 기준선을 기록했다.
