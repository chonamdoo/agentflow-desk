---
status: accepted
date: 2026-12-01
scope: agentflow-desk (server-rs/crates/af-desk-server, experiments/desk-gpui)
---

# ADR-0012: AgentFlow 단일 공통 지침(`INSTRUCTIONS.md`) SSOT 및 워크스페이스 권한 기본값(옵션 1)

`agentflow-desk`의 Rust 서버(`server-rs/crates/af-desk-server`)와 네이티브 GPUI 데스크톱 앱(`experiments/desk-gpui`)에서 여러 코딩 도구(`claude`, `codex`, `agy`)에 걸친 지침 관리 파편화를 해소하고, 사람이 연 코딩 세션의 기본 권한과 원클릭 전체 허용(`full`) 정책을 일관된 단일 계약으로 고정한다. 기존 절대 규칙(`AGENTS.md`), 기본 점검 기준·설계 원칙(`ADR-0001`), UI 문구 기준(`ADR-0003`), 실시간 모델 탐색·역할 프롬프트 주입(`ADR-0009`), 스킬 배포 경계(`ADR-0010`), `agy` 턴 단위 라우팅 MCP 도구(`ADR-0011`)와 함께 적용한다.

**결정 한 줄:** **AgentFlow는 전역(`<data_dir>/INSTRUCTIONS.md`)과 프로젝트(`<project>/.agent-flow/INSTRUCTIONS.md`) 단일 공통 지침을 SSOT로 삼아 `claude`·`codex`·`agy` 턴 실행 시 DB 원문 불변으로 자동 주입하고, 호스트 CLI 파일 동기화는 심볼릭 링크를 차단하는 명시적 수동 버튼으로만 제공하며, 사람이 연 코딩 세션의 기본 권한은 워크스페이스 자동 편집(옵션 1)으로 두고 전체 허용(`full`)은 원클릭 전환으로 분리하되 읽기 전용 역할과 무인 비-`full` 세션은 계속 격리한다.**

---

## 1. 단일 공통 지침(`INSTRUCTIONS.md`) SSOT 및 턴 실행 자동 주입

### 맥락 (Context)

- 기존 에이전트 설정 화면은 `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md` 등 각 도구별 레거시 파일을 따로 편집하게 두어 사용자가 같은 지침을 도구마다 중복 작성해야 했다.
- 반면 `GET /api/sessions/:id/agent-config/loaded`, `POST /api/agent-config/diff`, `GET /api/agent-config/hooks`, `GET /api/agent-config/skills`, `POST /api/agent-config/mcp/diff`, `POST /api/agent-config/mcp/test`가 빈 배열 또는 고정 스텁을 반환해 실제 로드된 설정이 있어도 UI가 `파일 0 · 훅 0 · 스킬 0`으로 표시되는 문제가 있었다.
- 또한 사용자가 명시적으로 요청하지 않았는데 서버가 백그라운드에서 `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/.gemini/GEMINI.md`를 몰래 덮어쓰면 호스트 환경이나 심볼릭 링크 대상 파일이 손상될 위험이 있다.

### 결정 (Decision)

1. **단일 공통 지침 저장 위치 및 기본 내장 정본 (`server-rs/crates/af-desk-server/src/agent_instructions.rs`)**
   - 정본 파일명은 `AGENTFLOW_INSTRUCTIONS_FILENAME = "INSTRUCTIONS.md"`로 고정한다.
   - 전역 공통 지침: `<data_dir>/INSTRUCTIONS.md` (`global_instructions_path`)
   - 프로젝트 공통 지침: `<project_dir>/.agent-flow/INSTRUCTIONS.md` (`project_instructions_path`)
   - **기본 내장 10항목 + 8원칙 정본 (`DEFAULT_AGENTFLOW_INSTRUCTIONS_MD`)**: 전역 `<data_dir>/INSTRUCTIONS.md` 파일이 디스크에 아직 없을 때도 일반인 포함 모든 사용자에게 첫 턴부터 **기본 점검 기준 10항목**(코드 일관성, 분량 조절, 회귀 방지, 보안성, 기능 정확도, 작업 범위, 코드 품질, 유지보수성, 중복 코드, 코드를 더 의심하라)과 **8가지 설계·작성 원칙 (1~8)**(SRP, 부수 효과 최소화, DRY, 매개변수 최소화, Fail-Fast, 가드 절, SLAP, 수신 객체 명시)이 `claude`·`codex`·`agy` 모두에 기본 글로벌 지침으로 자동 적용된다.
   - 사용자가 전역 `INSTRUCTIONS.md`를 저장하면 디스크 파일이 기본 내장 지침보다 우선하며(`isDefault: false`), 프로젝트 `.agent-flow/INSTRUCTIONS.md`가 있으면 함께 결합된다. `discover_agent_config_files`와 `discover_loaded_session_config`도 디스크 미생성 시 `role: "primary"`, `isDefault: true`를 일관되게 보고한다.
   - `load_effective_instructions(data_dir, project_dir)`는 전역 및 프로젝트 `.agent-flow` 디렉터리·파일에 대해 `fs::symlink_metadata`로 심볼릭 링크 여부를 검사해 거부하고, 크기 상한(2 MiB)과 UTF-8 검증을 통과한 비어 있지 않은 본문만 `[Global Instructions]` / `[Project Instructions]` 구간으로 결합한다.
2. **턴 실행 시점 비침습 자동 주입 (`session_runner.rs`, `bot_chat_runner.rs`, `room_runner.rs`)**
   - `ADR-0009`·`ADR-0010` 원칙에 따라 DB의 사용자 메시지·봇 `SOUL`/지침 원문은 변경하지 않고, CLI 호출 인자 조립 단계에서만 `load_effective_instructions` 결과를 결합한다.
   - 일반 세션(`session_runner.rs`):
     - `claude`: `--append-system-prompt`에 역할 프롬프트와 공통 지침을 함께 전달해 최초 턴과 `--resume` 턴 모두에 일관되게 반영한다.
     - `codex`·`agy`: `resume_token`이 없는 첫 턴(및 `agy` `session/new` 폴백 프롬프트)의 `[Role & Workspace Context]`에 역할 프롬프트와 공통 지침을 비침습 결합하고, 정상 재개 턴에는 중복 부착하지 않는다.
   - 봇 채팅(`bot_chat_runner.rs`) 및 그룹 룸(`room_runner.rs`):
     - 봇 정체성·개별 지침 뒤에 `load_effective_instructions`의 `[Global Instructions]` / `[Project Instructions]` 구간을 결합하되, 봇·룸 격리 경계(직접 실행 제한·외부 도구 금지·`ToolProfile` 상한)는 그대로 유지한다.
3. **명시적 수동 CLI 동기화·전역 전용 내보내기·`.bak-<ts>` 백업 및 심볼릭 링크 차단 (`sync_instructions_to_installed_clis`)**
   - 호스트 CLI 파일(`claude` → `~/.claude/CLAUDE.md`, `codex` → `~/.codex/AGENTS.md`, `agy` → `~/.gemini/GEMINI.md`) 쓰기는 `POST /api/agent-config/sync-cli` 수동 요청 시에만 실행한다.
   - `load_global_instructions_for_cli_sync`는 전역 `<data_dir>/INSTRUCTIONS.md`(없으면 `DEFAULT_AGENTFLOW_INSTRUCTIONS_MD`) 원문만 반환하며, `[Global Instructions]` 래퍼나 프로젝트별 `.agent-flow/INSTRUCTIONS.md`는 전역 CLI 설정 파일로 내보내지 않는다.
   - 대상 정규 파일이 이미 존재할 때 기존 본문과 동기화 본문이 같으면 덮어쓰기와 백업 없이 `status: "unchanged"`를 반환하고, 다르면 `<파일명>.bak-<unix_ms>` 형제 백업 파일을 심볼릭 링크 검사 후 먼저 원자적으로 생성(`backupPath` 반환)한 뒤 새 본문을 원자적으로 교체한다.
   - 각 대상에 대해 부모 디렉터리가 설치되어 있지 않으면 생성하지 않고 `status: "skipped"`로 건너뛴다.
   - 루트(`data_dir`, `proj_dir`), 부모 디렉터리, 백업 경로, 대상 파일 모두 `fs::symlink_metadata`로 심볼릭 링크를 거부(`status: "error"`)하며, 정규 파일 쓰기는 동일 디렉터리 내 임시 파일 생성 + `sync_all` + `fs::rename` 원자 쓰기로만 수행한다.
4. **에이전트 설정 탐색·스텁 실구현 (`discover_*`, `compute_unified_diff`)**
   - `discover_agent_config_files`: `files` 배열 최상단에 정본 `root: "agentflow"`, `path: "INSTRUCTIONS.md"`, `role: "primary"`, `provider: "all"`, `scope: "project"|"user"`를 배치하고, 보조 레거시 파일(`role: "legacy"`)과 `projectId` 범위를 반영한 `autoMemoryDir`을 반환한다.
   - `discover_hooks_readonly`: `~/.claude/settings.json`과 `<project>/.claude/settings.json`·`settings.local.json`에서 `hooks`를 읽기 전용으로 파싱한다(심볼릭 링크 차단, 누락/손상 JSON 안전 무시).
   - `discover_skills_readonly`: `<data_dir>/skills-cache`, `<data_dir>/skills`, `<project>/.agent-flow/skills`, `<project>/.claude/skills`에서 스킬 목록을 읽기 전용 수집한다.
   - `discover_loaded_session_config`: 세션의 프로바이더·프로젝트 기준으로 실제 `files`, `hooks`, `skills`, `mcpServers`를 채워 `GET /api/sessions/:id/agent-config/loaded`가 항상 `0`을 반환하던 결함을 해소한다.
   - `compute_unified_diff`: 실제 줄 단위 LCS 기반 unified diff(`--- a/...`, `+++ b/...`, `@@ ... @@`)를 생성한다.

### 계약·불변식 (Contracts & Invariants)

- `INSTRUCTIONS.md` 읽기 및 `/sync-cli` 쓰기는 심볼릭 링크 경로나 심볼릭 링크 파일을 절대 따라가지 않는다.
  - 등록한 프로젝트 폴더 자체는 예외다. 그 폴더나 윗폴더가 링크면 세션을 실행할 때 먼저 실제 위치로 바꾼다. 프로젝트 안에서는 링크를 계속 따라가지 않는다. 등록한 경로에 `..`이 있으면 바꾸지 않는다(소유자 승인 2026-12-23, `#2585`).
- 턴 실행 중 DB `items` 테이블의 사용자 입력 원문과 봇 설정 원문은 수정되지 않는다.
- `/sync-cli` 외의 경로(서버 기동, 스냅샷 조회, 턴 실행)는 `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/.gemini/GEMINI.md`를 자동으로 수정하지 않는다.

---

## 2. 워크스페이스 권한 기본값(옵션 1) 및 원클릭 전체 허용(`full`)

### 맥락 (Context)

- 사람이 직접 연 코딩 세션에서 매 파일 편집과 워크스페이스 내 명령마다 승인 대기 상태가 걸리면 작업 흐름이 끊긴다.
- 반대로 모든 세션에 무조건 무제한 우회 플래그를 켜면 읽기 전용 탐색·오케스트레이터 역할이나 무인 스케줄·외부 채널 봇 실행의 안전 경계가 무너진다.
- 또한 설치된 `codex exec` / `codex exec resume` CLI는 `--full-auto` 플래그를 지원하지 않으므로, 검증된 `-c sandbox_mode="workspace-write" -c approval_policy="never"`와 `--dangerously-bypass-approvals-and-sandbox`를 정확히 구분해 전달해야 한다.

### 결정 (Decision)

1. **명시적 권한 정책 열거형 및 우선순위 체인 (`TurnPermissionPolicy`, `resolve_effective_session_autonomy` in `session_runner.rs`)**
   - 허용되는 워크스페이스 권한 수준(`normalize_autonomy_level`)은 `'read_only'`, `'supervised'`, `'auto'`, `'full'` 4종이며(`'readonly'`/`'read-only'` 입력은 `'read_only'`로 정규화, `'assisted'` 등 레거시 값은 `None`으로 무시), `default_settings_json()`의 기본값은 `"autonomy": { "default": "auto" }`이다.
   - 세션 생성(`resolve_session_body_with_enabled_provider`, `write_sessions.rs`, `session_lifecycle.rs`), 세션 포크(`fork_session` 시 요청 명시 또는 원본 `autonomyExplicit == true`만 명시 고정, 미명시 세션 포크는 `autonomyExplicit: false` 상속 유지), 턴 실행(`resolve_effective_session_autonomy`) 모두 다음 우선순위 체인을 공유한다:
     - **무인 세션(`automation_run_id` 존재 또는 비-인간 `started_by`)**: 오직 세션 자체 `session.autonomy`만 사용하며, 생략 시 `"supervised"`로 저장해 `project.autonomy`·`settings.autonomy.default`의 `"read_only"`/`"full"` 등 설정 상속과 무관하게 `UnattendedReject` 격리를 유지한다.
     - **세션 명시 설정(`start_meta.autonomyExplicit == true`)**: 사용자가 세션 단위로 직접 지정·변경한 `session.autonomy`를 최우선 적용한다.
     - **미명시 인간 세션(동적 상속)**: `projects.autonomy_mode`에 세션 권한 값이 남아 있던 레거시 행은 DB 마이그레이션 시 1회 `projects.autonomy`로 이관하고 `projects.autonomy_mode`는 `'assisted'`로 초기화한다. 런타임 세션 권한 해석은 `projects.autonomy_mode`로 폴백하지 않고 오직 `normalize_autonomy_level(project.autonomy)` → `normalize_autonomy_level(settings["autonomy"]["default"])` → `normalize_autonomy_level(Some(&session.autonomy))` → `"auto"` 순으로만 해석해, 이미 열려 있던 PM·세션에도 Settings·Project의 `'read_only'`/`'supervised'`/`'auto'`/`'full'` 전환이 즉시 반영된다.
   - `CliTurnInvocationInput`에 `permission_policy: TurnPermissionPolicy`를 두고, 세션의 `ToolProfile`, 무인 여부(`is_unattended_session`), 해석된 `effective_autonomy`를 조합한 `resolve_turn_permission_policy_with_effective(session, tool_profile, effective_autonomy)`로 정책을 단일 결정한다.
   - `TurnPermissionPolicy` 변형과 프로바이더별 CLI 매핑:

| 정책 (`TurnPermissionPolicy`) | 적용 대상 | `claude` | `codex` | `agy` (ACP) |
| --- | --- | --- | --- | --- |
| `ReadOnly` | `ToolProfile::ReadOnlyExplorer` (`orchestrator`, `explorer`, `researcher`, `readonly`, `read-only`), `plan_mode`, 또는 인간 `WriteWorker` 중 `autonomy == "read_only"` | 세션(`IsolationScope::Session`): `--tools Read,Grep,Glob` (로컬 읽기 전용만 허용); 봇·룸(`IsolationScope::Bot` + `ReadOnlyExplorer`): `--tools Read,Grep,Glob,WebSearch,WebFetch --allowedTools Read,Grep,Glob,WebSearch,WebFetch` | `--sandbox read-only` (재개 턴 `-c sandbox_mode="read-only"`) | `--sandbox` + `plan` 모드 + 읽기 전용 도구만 `allow_once` |
| `UnattendedReject` | 무인 실행(`automation_run_id` 존재 또는 비-인간 `started_by`) 중 `autonomy != "full"` (`ToolProfile::NoTools`) | `--tools "" --permission-mode dontAsk` | `--sandbox read-only` (재개 `-c sandbox_mode="read-only"`) + `-c approval_policy="never"` | `--sandbox` + `plan` 모드 + 일반 권한 요청 즉시 `reject_once` (`interaction_*`는 `cancelled`) |
| `Supervised` | 사람이 연 `WriteWorker` 중 `autonomy == "supervised"` | 자동 편집/우회 플래그 없음 (승인 프롬프트/수동 경로 유지) | 자동 편집/우회 플래그 없음 | `WriteWorker` 기본 가드(`interaction_*` 취소, `toolCallId` 부재 거절, 일반 요청 `allow_once`/`reject_once`) |
| `WorkspaceAutoEdit` (옵션 1 기본) | 사람이 연 `WriteWorker` 중 `autonomy`가 `auto`·빈 값·기타 기본 | `--permission-mode auto` (헤드리스 `-p`에서도 워크스페이스 내 빌드·테스트·QA 명령 허용, 자동 모드 안전 경계 유지) | `-c sandbox_mode="workspace-write" -c approval_policy="never"` | 워크스페이스 작업 허용 (`WriteWorker` 가드 유지) |
| `FullBypass` (원클릭 Dangerous) | `autonomy == "full"` (`WriteWorker`) | `--dangerously-skip-permissions` | `--dangerously-bypass-approvals-and-sandbox` | 전체 도구 허용 (비활성/세션 불일치/`cancelling`/잘못된 요청 가드 유지) |

2. **보호 대상 격리 유지**
   - `ReadOnlyExplorer`는 `autonomy` 값과 무관하게 항상 `TurnPermissionPolicy::ReadOnly`로 고정해 오케스트레이터·탐색기 역할이 임의로 파일을 수정하지 못하게 막는다.
   - 무인 비-`full` 세션(`is_unattended_session(session) && !session.autonomy.eq_ignore_ascii_case("full")`)은 `effective_session_tool_profile`에서 `ToolProfile::NoTools`로 낮추고 `TurnPermissionPolicy::UnattendedReject`를 적용해 예기치 않은 권한 요청이 행 걸리지 않고 즉시 거절되도록 유지한다.
   - `bot_chat_runner.rs`와 `room_runner.rs`는 기존대로 `IsolationScope::Bot` 아래 `ToolProfile::ReadOnlyExplorer` 또는 `ToolProfile::NoTools`만 허용하며 `WriteWorker`로 승격하지 않는다. Claude의 `WebSearch,WebFetch` 허용은 `IsolationScope::Bot`의 `ToolProfile::ReadOnlyExplorer`에만 한정하며, 코딩 세션(`IsolationScope::Session`)의 `ReadOnly`·`plan_mode`·`explorer`·`orchestrator`는 계속 로컬 전용 `--tools Read,Grep,Glob`로 격리한다.
   - `agy_acp.rs`는 `FullBypass`에서도 `cancelling`, `!capture_updates`, `!matches_active_session(params)`, `!has_tool_call_id` 요청을 계속 거절/취소하고, `WriteWorker`에서 `interaction_*` 요청이 무한 대기하지 않도록 즉시 `cancelled` 응답을 유지한다(`ADR-0011` 라우팅 예외는 기존 조건 그대로 보존).

### 계약·불변식 (Contracts & Invariants)

- `codex` 호출에 미지원 플래그 `--full-auto`를 사용하지 않는다.
- `ReadOnlyExplorer`와 무인 비-`full` 세션은 `WorkspaceAutoEdit`나 `FullBypass`로 승격되지 않는다.
- `agy_acp.rs`의 비활성 턴·세션 불일치·취소 중 권한 요청 거절 가드는 어떤 권한 정책에서도 비활성화되지 않는다.
- `FullBypass`는 명시적으로 `autonomy == "full"`이 지정된 경우에만 활성화된다.
- **2026-12 개정 (Claude 헤드리스 `WorkspaceAutoEdit` 정합화):** Rust 원샷 헤드리스(`claude -p`) 경로는 레거시 TS SDK의 대화형 `canUseTool` 콜백이 없어 `--permission-mode acceptEdits`에서 모든 `Bash`(빌드·테스트·QA·`git`) 호출이 무조건 거부됐다. `WorkspaceAutoEdit`(`autonomy = "auto"`)의 Claude 매핑을 공식 분류기 기반 `--permission-mode auto`로 전환해 Codex(`workspace-write` + `approval_policy="never"`)와 워크스페이스 내 실행 동등성을 확보하고, CLI 버전·플랜·정책으로 `auto` 모드가 거부되면 1회 `--permission-mode acceptEdits`로 안전 폴백한다. `ReadOnly`·`UnattendedReject`·`Supervised`·`FullBypass` 및 봇·룸 격리 경계는 변경하지 않으며, 프로젝트 세션의 `cwd = "."`는 반드시 활성 `project.path`로 해석(실패 시 fail-closed 거절)해 서버 프로세스 디렉터리 실행을 원천 차단한다.

---

## 3. 결과 및 검증 기준 (Consequences)

- 사용자는 `INSTRUCTIONS.md` 한 곳에서 전역·프로젝트 지침을 관리해 `claude`, `codex`, `agy` 모두에 일관되게 적용할 수 있고, 별도 설정 파일이 없어도 기본 내장 10항목+8원칙 지침이 첫 턴부터 자동 적용되며, 원할 때만 수동 동기화로 기존 CLI 설정 파일에 내보낼 수 있다.
- 사람이 연 코딩 세션은 기본값(`WorkspaceAutoEdit`)으로 워크스페이스 내 작업을 매끄럽게 진행하면서도, 필요 시 원클릭으로 `FullBypass`(`full`)를 전환하거나 `Supervised`·`ReadOnly`로 제한할 수 있다.
- **후속 아키텍처 통합 방향 (Worktree G · `SupportedProvider` 단일 레지스트리):** 현재 여러 모듈(`session_runner.rs`, `model_discovery.rs`, `setup_status.rs`, `agent_instructions.rs`, GPUI 피커·모달)에 흩어져 있는 프로바이더 문자열 분기는 후속 리팩터링에서 서버 정본 `enum SupportedProvider { Claude, Codex, Agy }` 단일 레지스트리와 와일드카드 없는 Exhaustive `match`로 통합하고, GPUI는 `/api/snapshot` `providers[]` 서버 메타를 그대로 렌더링하며 `SupportedProvider::ALL` 공통 적합성 테스트로 신규 프로바이더 누락을 컴파일 타임에 차단한다.
- 모든 구현과 후속 변경은 `docs/adr/0001-coding-and-design-principles.md`의 10항목·8원칙·주석 금지·레이아웃 실측 검증 기준과 `docs/adr/0003-ui-copy-and-naming.md`의 평이한 한국어 문구 기준을 따른다.
