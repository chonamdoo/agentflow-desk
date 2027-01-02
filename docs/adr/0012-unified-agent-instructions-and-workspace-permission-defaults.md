---
status: accepted
date: 2026-12-01
scope: agentflow-desk (server-rs/crates/af-desk-server, experiments/desk-gpui)
---

# ADR-0012: AgentFlow 단일 공통 지침(`INSTRUCTIONS.md`) SSOT 및 워크스페이스 권한 기본값(옵션 1)

`agentflow-desk`의 Rust 서버(`server-rs/crates/af-desk-server`)와 네이티브 GPUI 데스크톱 앱(`experiments/desk-gpui`)에서 여러 코딩 도구(`claude`, `codex`, `agy`, `grok`)에 걸친 지침 관리 파편화를 해소하고, 사람이 연 코딩 세션의 기본 권한과 원클릭 전체 허용(`full`) 정책을 일관된 단일 계약으로 고정한다. 기존 절대 규칙(`AGENTS.md`), 기본 점검 기준·설계 원칙(`ADR-0001`), UI 문구 기준(`ADR-0003`), 실시간 모델 탐색·역할 프롬프트 주입(`ADR-0009`), 스킬 배포 경계(`ADR-0010`), `agy` 턴 단위 라우팅 MCP 도구(`ADR-0011`)와 함께 적용한다.

**결정 한 줄:** **AgentFlow는 전역(`<data_dir>/INSTRUCTIONS.md`)과 프로젝트(`<project>/.agent-flow/INSTRUCTIONS.md`) 단일 공통 지침을 SSOT로 삼아 등록된 모든 프로바이더의 턴 실행 시 DB 원문 불변으로 자동 주입하고, 호스트 CLI 파일 동기화는 심볼릭 링크를 차단하는 명시적 수동 버튼으로만 제공하며, 사람이 연 코딩 세션의 기본 권한은 워크스페이스 자동 편집(옵션 1)으로 두고 전체 허용(`full`)은 원클릭 전환으로 분리하되 읽기 전용 역할과 무인 비-`full` 세션은 계속 격리한다.**

---

## 1. 단일 공통 지침(`INSTRUCTIONS.md`) SSOT 및 턴 실행 자동 주입

### 맥락 (Context)

- 기존 에이전트 설정 화면은 `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md` 등 각 도구별 레거시 파일을 따로 편집하게 두어 사용자가 같은 지침을 도구마다 중복 작성해야 했다.
- 반면 `GET /api/sessions/:id/agent-config/loaded`, `POST /api/agent-config/diff`, `GET /api/agent-config/hooks`, `GET /api/agent-config/skills`, `POST /api/agent-config/mcp/diff`, `POST /api/agent-config/mcp/test`가 빈 배열 또는 고정 스텁을 반환해 실제 로드된 설정이 있어도 UI가 `파일 0 · 훅 0 · 스킬 0`으로 표시되는 문제가 있었다.
- 또한 사용자가 명시적으로 요청하지 않았는데 서버가 백그라운드에서 `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/.gemini/GEMINI.md`를 몰래 덮어쓰면 호스트 환경이나 심볼릭 링크 대상 파일이 손상될 위험이 있다.

### 결정 (Decision)

1. **단일 공통 지침 저장 위치와 빈 기본값 (`server-rs/crates/af-desk-server/src/agent_instructions.rs`)**
   - 정본 파일명은 `AGENTFLOW_INSTRUCTIONS_FILENAME = "INSTRUCTIONS.md"`로 고정한다.
   - 전역 공통 지침: `<data_dir>/INSTRUCTIONS.md` (`global_instructions_path`)
   - 프로젝트 공통 지침: `<project_dir>/.agent-flow/INSTRUCTIONS.md` (`project_instructions_path`)
   - **기본값은 빈 지침이다 (`DEFAULT_AGENTFLOW_INSTRUCTIONS_MD = ""`, 2026-12-04 `9e63bfba44` 개정)**: 처음에는 10항목 + 8원칙을 모든 사용자에게 기본 적용했다. 지금은 전역 파일이 없으면 `[Global Instructions]` 구간을 넣지 않는다. 응답 말투, 프로젝트 지침, 주석 금지 지침, 출력 절약 지침 등은 조건에 따라 별도 구간으로 들어간다.
   - 사용자가 전역 `INSTRUCTIONS.md`를 저장하면 그 본문을 쓰고, 프로젝트 `.agent-flow/INSTRUCTIONS.md`가 있으면 함께 결합한다. 설정 파일 목록(`discover_agent_config_files`)은 파일이 없어도 `INSTRUCTIONS.md`를 `role: "primary"`, `isDefault: false`로 보고한다. 세션 로드 목록(`discover_loaded_session_config_with_context`)은 내용이 있는 전역 파일과 존재하는 프로젝트 파일만 넣는다. `isDefault: true`는 이 목록의 기본 응답 말투 항목에만 쓴다.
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
   - `load_global_instructions_for_cli_sync`는 응답 말투와 전역 `<data_dir>/INSTRUCTIONS.md` 원문을 합쳐 반환한다. 파일이 없으면 응답 말투만 반환한다. `[Global Instructions]` 래퍼나 프로젝트별 `.agent-flow/INSTRUCTIONS.md`는 내보내지 않는다. 쓸 때는 관리 구간 표시(`wrap_cli_sync_managed_section`)로 감싼다.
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
     - **무인 세션(`automation_run_id` 존재 또는 비-인간 `started_by`)**: 오직 세션 자체 `session.autonomy`만 사용하며, 생략 시 `"supervised"`로 저장해 `project.autonomy`·`settings.autonomy.default`를 상속하지 않는다. 승인 질문은 즉시 거절한다.
     - **세션 명시 설정(`start_meta.autonomyExplicit == true`)**: 사용자가 세션 단위로 직접 지정·변경한 `session.autonomy`를 최우선 적용한다.
     - **미명시 인간 세션(동적 상속)**: `projects.autonomy_mode`에 세션 권한 값이 남아 있던 레거시 행은 DB 마이그레이션 시 1회 `projects.autonomy`로 이관하고 `projects.autonomy_mode`는 `'assisted'`로 초기화한다. 런타임 세션 권한 해석은 `projects.autonomy_mode`로 폴백하지 않고 오직 `normalize_autonomy_level(project.autonomy)` → `normalize_autonomy_level(settings["autonomy"]["default"])` → `normalize_autonomy_level(Some(&session.autonomy))` → `"auto"` 순으로만 해석해, 이미 열려 있던 PM·세션에도 Settings·Project의 `'read_only'`/`'supervised'`/`'auto'`/`'full'` 전환이 즉시 반영된다.
   - 위 체인이 낸 값은 요청 권한이다. 실제 권한은 `effective_autonomy`(`CONTRACTS.md` §30.5)가 소유자 상한(`ownerCap`)·무인 상한(`unattendedCap`)·부모·승격 출처·실행 형태로 좁힌 최솟값이다. `ResolvedPermission::from_session_policy*`가 이 결과로 `ToolProfile`과 `TurnPermissionPolicy`를 정한다.
   - `TurnPermissionPolicy` 변형과 프로바이더별 CLI 매핑:

| 정책 (`TurnPermissionPolicy`) | 적용 대상 | `claude` | `codex` | `agy` (ACP) | `grok` |
| --- | --- | --- | --- | --- | --- |
| `ReadOnly` | `ToolProfile::ReadOnlyExplorer` (`orchestrator`, `pm`, `explorer`, `researcher`, `readonly`, `read-only`), `plan_mode`, 또는 유효 권한이 `read_only`인 `WriteWorker` | 세션·PM·봇·룸 공통(`#5015`): `--tools Read,Grep,Glob,WebSearch,WebFetch --allowedTools`(세션·PM은 폴더 범위 `Read`/`Grep`/`Glob` + `WebSearch,WebFetch`, 봇·룸은 `Read,Grep,Glob,WebSearch,WebFetch`). `--permission-mode dontAsk`는 세션·PM·`AfWorker`, 그리고 MCP가 붙은 봇·룸(및 무인 거절 실행)에 적용 | `--sandbox read-only` (재개 턴 `-c sandbox_mode="read-only"`) + `--search` | 서버가 macOS 샌드박스로 감싼다. 쓸 수 없으면 거절한다(`providers.agy_read_only`, ADR-0024 §2.5). 코드상 `plan` 모드 + `fetch`/`web` 허용 | `default` + `--sandbox workspace` + 셸·편집·MCP 거부(`--deny Bash\|Edit\|MCPTool`), 하위 에이전트 끔, 웹 검색·가져오기 허용(`--disable-web-search` 미전달; Grok CLI 기본값 `features.web_fetch = false`, `#5015`) |
| `UnattendedReject` | `ToolProfile::NoTools`로 좁힌 실행. 세션 역할은 이 프로필을 쓰지 않는다 | `--tools "" --permission-mode dontAsk` | `--sandbox read-only` (재개 `-c sandbox_mode="read-only"`) + `-c approval_policy="never"` + 아래 `NoTools` 인자 | `ReadOnly`와 같은 샌드박스 + 권한 요청 즉시 `reject_once` (`interaction_*`는 `cancelled`) | `default` + 모든 도구 거부(`--deny *`) |
| `Supervised` | 유효 권한이 `supervised`인 `WriteWorker` | 승인 질문을 Desk로 넘긴다(`--permission-prompt-tool stdio`). 승인 거절 실행은 `--permission-mode dontAsk` | `--sandbox read-only`(재개 `-c sandbox_mode="read-only"`) + `-c approval_policy="never"` | `--sandbox` + `WriteWorker` 기본 가드(`interaction_*` 취소, `toolCallId` 부재 거절) | `default`, 승인 질문을 Desk로 넘긴다. 승인 거절 실행은 `default` + 셸·편집·MCP·웹 가져오기 거부 |
| `WorkspaceAutoEdit` (옵션 1 기본) | 유효 권한이 `auto`인 `WriteWorker` | 대화형 `Session`은 `--permission-mode acceptEdits --input-format stream-json --permission-prompt-tool stdio`로 작업 폴더 안 편집을 자동 허용한다. `acceptEdits`가 자동 허용하지 않는 `Bash`(작업 폴더 안 `cargo test` 포함)는 `stdio` 기본 질문으로 승인 카드를 띄우고, `acceptEdits`가 자동 허용하는 `rm`/`rmdir`/`mv`는 `permissions.ask`로 승인 카드를 띄우며, 작업 폴더 밖 파일 편집은 CLI(`blockWritesOutsideWorkingDirectories`)가 거부한다. `--add-dir` 편집 제한은 아래 개정 항목을 따른다. 비대화형·`AfWorker`·`Bot`은 `--permission-mode auto`를 쓰고 거절 시 한 번만 `acceptEdits`로 재시도한다. | `-c sandbox_mode="workspace-write" -c approval_policy="never"` (`codex app-server` 대기 `#4996`) | 대화형 `Session`은 서버 소유 리뷰 홈(`toolPermission: "request-review"`)에서 작업 폴더 안의 안전한 편집과 읽기를 자동 허용하고 명령과 밖 작업을 승인 카드로 묻는다. 무인 턴은 사용자 홈과 기존 자동 판정을 유지하되 민감 경로 접근을 거절한다. | `default`, 작업 폴더 안 편집은 서버가 `allow_once`로 답하고 남은 승인 질문을 Desk로 넘긴다. 승인 거절 실행은 `Supervised`와 같다 |
| `FullBypass` (원클릭 Dangerous) | 유효 권한이 `full`인 `WriteWorker` | `--dangerously-skip-permissions` | `--dangerously-bypass-approvals-and-sandbox` | 전체 도구 허용 (비활성/세션 불일치/`cancelling`/잘못된 요청 가드 유지) | `default` + 요청마다 서버가 `allow_once`로 답한다 |
| `BotWorkspaceWrite` | 격리 작업 폴더의 봇 턴(ADR-0024 §2.3) | ADR-0024 §2.4 | ADR-0024 §2.4 | ADR-0024 §2.4 | ADR-0024 §2.4 |

   - **Codex `NoTools` (#4998, #5049):** 읽기 전용 샌드박스는 셸 실행과 파일 읽기를 막지 않는다. 그래서 정책과 무관하게 `ToolProfile::NoTools`이면 `-c features.view_image=false`, `-c features.image_generation=false`, `-c agents.enabled=false`, `-c features.multi_agent_v2=false`, `-c features.shell_tool=false`, `-c features.unified_exec=false`, `-c web_search="disabled"`를 더한다. Codex 0.180.0 실측에서 셸을 실제로 끄는 것은 `features.shell_tool=false`다(`features.unified_exec=false`는 `codex features list`에서 `true`로 남아 효과가 없음). `#5049`에서 비이미지 첨부 턴의 셸 예외를 없앴고, `NoTools`일 때는 `extra_readable_dirs`를 포함한 `--add-dir` 블록 전체를 건너뛴다. 대신 `UnattendedReject`가 아닌 `NoTools` 턴에 비이미지 첨부가 있으면 턴의 정규화된 비이미지 일반 첨부 파일만 허용하는 읽기 전용 stdio MCP 서버(`afdesk_attachments`, 예약 내부 이름 등록, 단일 도구 `read_attachment_file`)를 붙인다. 열기 시 `openat`(`O_NOFOLLOW | O_NONBLOCK`)와 `fstat`(`dev`, `ino`, 정규 파일 여부, 8 MiB 상한)을 재검증하고, 허용 목록 밖 경로(미존재·비정규·외부 일반 파일·상위 경로 `..`·심볼릭 링크·같은 폴더의 다른 파일)는 모두 단일 오류 문구로 거부한다. 큰 UTF-8 파일은 `offset`·`limit`(최대 200,000자)으로 이어 읽는다. 서버 빌드에 PDF/ZIP 해제 의존성이 없어 PDF·Office(`.docx`/`.xlsx`/`.pptx`/`.zip`) 등 비-UTF-8 바이너리 본문 추출은 현재 지원하지 않으며 형식별 오류 문구로 알린다. 웹 주소가 함께 있는 턴은 `--search`를 유지하면서 셸은 계속 끄고 `afdesk_attachments` 경계를 그대로 유지한다. `UnattendedReject`에는 웹 검색과 `afdesk_attachments`를 모두 붙이지 않는다. Codex는 모르는 기능 이름이면 오류로 끝나지만, 폐기(`removed`)한 이름은 오류 없이 무시할 수 있다. `shell_tool`이 폐기되면 셸을 막아 줄 것이 없으므로, **Codex 버전을 올릴 때 확인 항목**으로 (1) `codex -c features.shell_tool=false features list`에서 `shell_tool`이 `removed`가 아니라 `false`인지 확인하고, (2) `NoTools` 실행의 도구 목록에 셸 도구가 없는지 다시 확인한다. 연결한 제품 MCP 도구와 이미지 첨부(`-i`)는 그대로 쓴다.

2. **보호 대상 격리 유지**
   - `ReadOnlyExplorer`는 `autonomy` 값과 무관하게 항상 `TurnPermissionPolicy::ReadOnly`로 고정해 오케스트레이터·탐색기 역할이 임의로 파일을 수정하지 못하게 막는다.
   - 무인 세션은 승인 질문을 즉시 거절해 멈추지 않는다. 읽기 도구는 유지하고 `NoTools`로 낮추지 않는다(`CONTRACTS.md` §30.5, ADR-0035 `#671` 개정. 처음에는 무인 비-`full` 세션을 `NoTools`로 낮췄다).
   - 봇과 룸은 기본으로 `ToolProfile::ReadOnlyExplorer` 또는 `ToolProfile::NoTools`만 받는다. 소유자가 `workspace_write`로 바꾼 봇만 ADR-0024 조건에서 `BotWorkspaceWrite`를 받는다. **`#5015` 개정 (4제공자 읽기 전용 웹 검색 패리티):** 기존에는 Claude 코딩 세션의 `ReadOnly`·`plan_mode`·`explorer`·`orchestrator`를 로컬 전용 `--tools Read,Grep,Glob`로, Grok `ReadOnly`를 `--disable-web-search`와 `WebSearch`/`WebFetch` 거부로 제한했으나, 소유자 패리티 결정(`#5019`, `#5015`)에 따라 일반 `ReadOnly` 대화에서는 Claude·Codex·Grok·agy 모두 웹 검색·가져오기를 허용한다(`ResolvedPermission::allows_read_only_web_search()`). **트레이드오프:** 작업 폴더 읽기와 외부 웹 요청을 함께 허용하면 프롬프트 인젝션이나 모델 질의·URL에 따른 간접 유출 위험이 생긴다. 이 위험을 (1) `NoTools`와 `UnattendedReject`의 웹 검색 포함 전체 차단(기존 `T3` 비-`UnattendedReject` HTTP URL 예외만 유지), (2) 닫힌 로그인·자격증명 폴더(`LoginDirs`) 거부, (3) 쓰기·편집·삭제는 네 제공자 모두 차단; 셸은 Claude·Grok·agy에서 막고 Codex는 `--sandbox read-only` 안에서 허용; 하위 에이전트는 Claude(`--tools` 미포함)·Grok(`--no-subagents`, `GROK_WORKFLOWS=0`)에서 막고 agy는 별도 CLI 플래그 없이 `subagents: false`·`plan` 모드·`READ_ONLY_TOOL_KINDS` 밖 요청 거부로 제한하며 Codex는 `NoTools`에서만 막음; 외부 설치 MCP는 차단하되 서버가 붙이는 제품 MCP(`afdesk_pm`, 스킬 MCP 등)는 유지, (4) 비-읽기 전용 승인 거절(`WriteWorker`) `DENY_CHANGES` 유지로 통제하고, 일반 읽기 전용 대화의 조사 편의와 4제공자 패리티를 채택한다.
   - `agy_acp.rs`는 `FullBypass`에서도 `cancelling`, `!capture_updates`, `!matches_active_session(params)`, `!has_tool_call_id` 요청을 계속 거절/취소하고, `WriteWorker`에서 `interaction_*` 요청이 무한 대기하지 않도록 즉시 `cancelled` 응답을 유지한다(`ADR-0011` 라우팅 예외는 기존 조건 그대로 보존).
   - Grok은 `FullBypass`가 아닌 모든 정책에서 서버가 넘긴 `PreToolUse` 훅으로 먼저 묻게 한다(`#4946`). CLI가 `~/.claude/settings.json`과 Grok `config.toml`의 상시 허용을 읽어 `--permission-mode default`에서도 묻지 않고 실행하기 때문이다. 대화를 열 때 `_x.ai/hooks/list`로 훅이 켜졌는지 확인하고, 꺼져 있으면 시작하지 않는다. 사용자의 설정 파일은 고치지 않는다. 작업 폴더 안의 단순 읽기 명령만 CLI 판정에 맡긴다(`CONTRACTS.md` §26.7).

### 계약·불변식 (Contracts & Invariants)

- `codex` 호출에 미지원 플래그 `--full-auto`를 사용하지 않는다.
- `ReadOnlyExplorer`는 `WorkspaceAutoEdit`나 `FullBypass`로 승격되지 않는다. 무인 세션은 `unattendedCap`을 넘지 않는다.
- `agy_acp.rs`의 비활성 턴·세션 불일치·취소 중 권한 요청 거절 가드는 어떤 권한 정책에서도 비활성화되지 않는다.
- `FullBypass`는 요청 권한이 `full`이고 §30.5의 어느 상한도 이를 좁히지 않은 경우에만 활성화된다.
- **2026-12 개정 (Claude 헤드리스 `WorkspaceAutoEdit` 정합화):** Rust 원샷 헤드리스(`claude -p`) 경로는 레거시 TS SDK의 대화형 `canUseTool` 콜백이 없어 `--permission-mode acceptEdits`에서 모든 `Bash`(빌드·테스트·QA·`git`) 호출이 무조건 거부됐다. `WorkspaceAutoEdit`(`autonomy = "auto"`)의 Claude 매핑을 공식 분류기 기반 `--permission-mode auto`로 전환해 Codex(`workspace-write` + `approval_policy="never"`)와 워크스페이스 내 실행 동등성을 확보하고, CLI 버전·플랜·정책으로 `auto` 모드가 거부되면 1회 `--permission-mode acceptEdits`로 안전 폴백한다. `ReadOnly`·`UnattendedReject`·`Supervised`·`FullBypass` 및 봇·룸 격리 경계는 변경하지 않으며, 프로젝트 세션의 `cwd = "."`는 반드시 활성 `project.path`로 해석(실패 시 fail-closed 거절)해 서버 프로세스 디렉터리 실행을 원천 차단한다.
- **2027-01 개정 (대화형 `WorkspaceAutoEdit` 승인 카드 정합화, `#5090`):** 제품 `--settings` 없는 bare `claude 2.1.358` 실측에서 `--permission-mode auto --input-format stream-json --permission-prompt-tool stdio`는 작업 폴더 밖 `Bash cat`과 밖 절대 경로 `Write`에도 `control_request`(`can_use_tool`)를 0건 보내 승인 카드를 띄우지 못했다. 반면 `--permission-mode acceptEdits --input-format stream-json --permission-prompt-tool stdio`는 작업 폴더 안 편집을 묻지 않고 허용하면서 `Bash` 명령에 `control_request`를 보내고 `deny` 응답으로 차단했다. `acceptEdits`가 자동 허용하지 않는 `Bash`(작업 폴더 안 `cargo test` 포함)는 `stdio` 기본 질문으로 승인 카드를 띄우고, `acceptEdits`가 자동 허용하는 `rm`/`rmdir`/`mv`는 `permissions.ask`로 승인 카드를 띄우며, 작업 폴더 밖 파일 편집은 CLI(`blockWritesOutsideWorkingDirectories`)가 거부한다. `permissions.ask` 규칙은 `Bash(rm *)`, `Bash(rmdir *)`, `Bash(mv *)`다. `--add-dir` 폴더는 `cwd`와 그 상위를 제외한 원본·정규화 별칭에 글롭 메타문자(`\`, `*`, `?`, `[`, `]`)를 이스케이프해 `settings["permissions"]["deny"]`의 `Edit(...)` 규칙으로 편집을 거부한다. 비대화형(`unattended`)·`AfWorker`·`Bot` 경로만 `--permission-mode auto`와 1회 `acceptEdits` 폴백을 유지한다. 대화형 `agy`는 리뷰 홈에서 안전한 `edit`/`write`/`read`/`search`/`think`를 자동 허용한다. `answer_request`는 닫힌 로그인 폴더를 먼저 차단하고 ADR-0011 §2.4에 따라 확인한 내부 Desk MCP 도구를 허용한다. 무인 `WorkspaceAutoEdit`에서도 `interaction_*`는 취소하고 나머지 요청에만 `check_tool_hard_deny`를 적용한다.

---

## 3. 결과 및 검증 기준 (Consequences)

- 사용자는 `INSTRUCTIONS.md` 한 곳에서 전역·프로젝트 지침을 관리해 모든 프로바이더에 일관되게 적용할 수 있고, 원할 때만 수동 동기화로 기존 CLI 설정 파일에 내보낼 수 있다.
- 사람이 연 코딩 세션은 기본값(`WorkspaceAutoEdit`)으로 워크스페이스 내 작업을 매끄럽게 진행하면서도, 필요 시 원클릭으로 `FullBypass`(`full`)를 전환하거나 `Supervised`·`ReadOnly`로 제한할 수 있다.
- **프로바이더 분기 통합:** 여러 모듈에 흩어져 있던 프로바이더 문자열 분기는 ADR-0013의 `SupportedProvider` 등록부로 통합했다.
- 모든 구현과 후속 변경은 `docs/adr/0001-coding-and-design-principles.md`의 10항목·8원칙·주석 금지·레이아웃 실측 검증 기준과 `docs/adr/0003-ui-copy-and-naming.md`의 평이한 한국어 문구 기준을 따른다.
