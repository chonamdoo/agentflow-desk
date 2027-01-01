<!--
date: 2026-12-06
author: ncp-design (설계 전용. Rust 코드, TS 코드, CONTRACTS.md, git 주 체크아웃을 수정하지 않았다. 유료 모델·네트워크·af 실행 없음)
baseline: origin/main 642fb3dfd620b05c03cd7fc83787a0824c4f28da
method: 소스 직접 열람, git grep, stdin rustfmt 실측 (`rustfmt --edition 2024 --check < file | wc -c`)
approval: /tmp/af-handover/approved-2026-12-06-c.md (2026-12-06 사용자 승인: 옵션 B, 기본 OFF, Rust 전용)
-->

# 사용자 프로젝트 주석 금지 정책 (`ncp`) 설계 노트

- 표기: 별도 표기가 없는 사실은 `origin/main` (`642fb3dfd620b05c03cd7fc83787a0824c4f28da`)에서 직접 확인한 `파일:라인`과 실측 결과다. `[승인]`은 2026-12-06 사용자가 승인한 결정(`/tmp/af-handover/approved-2026-12-06-c.md`)이고, `[미확인]`은 이 설계 단계에서 실행·관측하지 않아 가정으로 쓰지 않는 항목이다.
- 경로 약칭: `db:`는 `server-rs/crates/af-desk-db/`, `server:`는 `server-rs/crates/af-desk-server/`, `lint:`는 `server-rs/crates/af-adr-lint/`, `proto:`는 `experiments/desk-gpui/crates/desk-protocol/`, `gpui:`는 `experiments/desk-gpui/crates/desk-gpui/`다.
- 범위: **Rust 전용**(`af-adr-lint`, `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui`). `app/` TypeScript 패키지와 웹 UI, `af` 코어 CLI, `design/model/src/bin/abort_model.rs`는 건드리지 않는다. 이 PR은 설계 문서 전용이며 Rust 코드와 `design/SPEC/CONTRACTS.md`는 구현 PR에서 바꾼다.

---

## 0. 결론 `[승인]`

1. **프로젝트별 선택 설정 (`noCommentPolicy: bool`, 기본 `false`).** 기존 `<home>/agentflow.db`의 `projects` 테이블 패턴(`agent_ci_env`)을 그대로 따른다. 새 컬럼 `no_comment_policy INTEGER DEFAULT 0 NOT NULL`을 추가하고 `GET /api/snapshot`(`projects[]`)과 `PATCH /api/projects/:id`로 노출·수정한다. 값이 없거나 `null`이면 `false`로 읽으며, 꺼져 있을 때 기존 프로젝트 동작은 바이트 단위로 지금과 같다.
2. **조립 시점 지침 주입 (짧은 단일 블록, 저장소 파일 쓰기 금지).** 토글이 켜진 프로젝트의 코딩 세션(`session_runner.rs`)과 `af` 헤드리스 붙이기 워커(`features/af_cli/attach.rs`)에만 `agent_instructions.rs` 조립 단계에서 ADR-0001 주석 금지 규칙과 허용 예외 5가지를 짧은 블록 1개로 덧붙인다. 사용자 저장소의 `.agent-flow/INSTRUCTIONS.md`, `CLAUDE.md`, `AGENTS.md`에는 쓰지 않으며 `af` 동사만 상태를 바꾼다.
3. **결정적 diff 검사 (`af-adr-lint` 라이브러리 재사용, 두 번째 구현 금지).** `af-adr-lint`는 이미 라이브러리 크레이트(`lint:src/lib.rs`)를 갖추고 있다. `af-desk-server`가 `af-adr-lint`를 워크스페이스 경로 의존성으로 추가하고, `lint:src/comments.rs`와 `lint:src/lexer.rs`의 CI와 동일한 코드 경로·예외 목록으로 diff 추가 줄만 검사한다. 지원 언어는 렉서가 지원하는 5종(Rust, TS/JS, Kotlin, Swift, Python) 전부다.
4. **1차 결과 표시 (GPUI, 읽기 전용·표시 전용).** 승인된 단일 읽기 전용 검사 결과 필드는 `POST /api/sessions/:id/diff`(`DiffResult.commentPolicy`)에 둔다. 토글이 꺼져 있으면 검사를 실행하지 않고 필드를 생략한다. GPUI는 `DiffPane` 변경 탭 상단 카드와 연결된 `af` 실행 상세 서랍(`workflow_progress.rs`, `inspect_workflow`에서 캐시 재사용 또는 동일 `POST /api/sessions/:id/diff` 온디맨드 조회)에 위반 `file:line`과 종류(`kind`)를 테마 토큰(`ADR-0008`)만으로 표시한다. `run.done`을 막지 않으며 자동 수정하지 않는다.
5. **2차 후속(범위 밖).** Dark Factory의 `held(comment_policy)`와 세션이 없는 터미널 단독 `af` 실행에 대한 별도 조회 경로는 1차 승인 범위 밖이므로 후속 항목(§8)으로 기록한다.
6. **실행 레인 분할.** `af-adr-lint`·`af-desk-db`·`af-desk-server`·`desk-protocol` 및 `CONTRACTS.md` 3곳 개정은 **Lane 2**에서 바로 진행할 수 있다. GPUI 토글(`settings_pane.rs`)과 결과 카드(`diff_pane.rs`, `main.rs`, `workflow_progress.rs`, 신규 `comment_policy_card.rs`)는 대상 파일이 모두 `rustfmt` 0B로 깨끗하지만 `T1-b(b)`·`dc1 GPUI`와 파일이 겹치므로 **Lane 1에서 `dc1 GPUI` 병합 뒤**에 진행한다.

---

## 1. 코드베이스 실측 근거 (`origin/main` `642fb3dfd`)

| # | 직접 확인한 사실 | 근거 (`파일:라인` / 실측 출력) |
|---|---|---|
| E1 | 프로젝트별 불리언 설정 정본은 `<home>/agentflow.db`의 `projects` 테이블이다. 기존 `agent_ci_env`는 마이그레이션(`ALTER TABLE projects ADD agent_ci_env integer DEFAULT true NOT NULL`)으로 추가됐고, `ProjectRecord`(`#[serde(rename_all = "camelCase")]`)·`PROJECT_SELECT`·`row_to_project`로 직렬화된다. | `db:migrations/20261113232208_project_agent_ci_env/migration.sql:1`, `db:src/models.rs:14-43`, `db:src/read.rs:29,41-78` |
| E2 | `apply_drizzle_migrations`는 `migrations/<이름>/migration.sql`을 사전순으로 실행하며, `ALTER TABLE ... ADD COLUMN ...` 구문은 `parse_alter_table_add_column`으로 멱등하게 건너뛴다. 최근 마이그레이션(`20261205120000_factory_loop_rs`)은 `migration.sql` 단독으로 구성된다. | `db:src/migrate.rs:327-409`, `db:migrations/20261205120000_factory_loop_rs/migration.sql:1-42` |
| E3 | `PATCH /api/projects/:id`는 `routes_batch2/projects_settings.rs`가 입력 검증 뒤 `db.update_project(&id, &body)`를 호출하고 갱신된 `ProjectRecord`와 `project.updated` 이벤트를 낸다. 주의: 현재 `update_project`에는 `pinned`·`killSwitch` 등은 있으나 `agentCiEnv` 분기가 누락돼 있다. | `server:src/routes_batch2/projects_settings.rs:195-231`, `db:src/write.rs:348-467` |
| E4 | `desk-protocol`에는 이미 `Project`(스냅숏), `ProjectSettingsPatch`(`PATCH` 요청), `ProjectPatchResult`(`PATCH` 응답), `DeskClient::patch_project_settings`, `deserialize_null_default`가 있다. | `proto:src/types.rs:359-393,706-712`, `proto:src/settings_ext.rs:789-814,843-859,1376-1393` |
| E5 | `SettingsPane` 환경 탭(`render_environment_tab`)의 "프로젝트별 에이전트 환경 · 기본 모델" 카드에 `render_setting_row`와 `render_toggle_button`으로 프로젝트별 토글 행(`agentCiEnv`)이 구현돼 있고 `on_patch_project`로 `PATCH /api/projects/:id`를 호출한다. | `gpui:src/settings_pane.rs:885-899,1551,1601,3047,3187-3265`, `gpui:src/main.rs:5031-5033` |
| E6 | 프로젝트 지침 경로는 `project_instructions_path`(`<project_dir>/.agent-flow/INSTRUCTIONS.md`)이고, 실행 시 조합은 `load_effective_instructions`가 메모리에서 `[Response Style]`·`[Global Instructions]`·`[Project Instructions]`를 합쳐 반환한다(디스크 쓰기 없음). `load_global_instructions_for_cli_sync`는 전역 지침만 다룬다. | `server:src/agent_instructions.rs:637-646,712-772,774-809` |
| E7 | `session_runner.rs`의 `resolve_session_project_metadata`는 이미 `db.get_project(&pid)`를 호출한다. 반환된 `EffectiveInstructions`는 `TurnInstructions::compose`를 거쳐 Claude(`--append-system-prompt`), Codex(`frame_prompt`), Agy(`frame_prompt`) 3종 프로바이더에 전달된다. | `server:src/session_runner.rs:3016-3020,3121-3187,3802-3826`, `server:src/providers/mod.rs:718-787`, `server:src/providers/claude.rs:995-998`, `server:src/providers/codex.rs:284-292,403-407`, `server:src/providers/agy.rs:146-175` |
| E8 | 헤드리스 `af` 붙이기 워커(`build_headless_worker_argv`)는 현재 `TurnInstructions::empty()`를 넘겨 `provider.launch(&request)`(`IsolationScope::AfWorker`)를 호출하며, Claude와 Codex는 `AfWorker` 범위에서도 `request.instructions`를 그대로 인자/프롬프트에 싣는다. `server.rs:321-336`에서 `self.db`가 이미 존재한다. | `server:src/features/af_cli/attach.rs:322-377,794-843`, `server:src/server.rs:321-339`, `server:src/providers/claude.rs:990-998`, `server:src/providers/codex.rs:284-292,403-407` |
| E9 | `af-adr-lint`는 이미 `src/lib.rs` 라이브러리 타깃을 가지며 `af-arch-lint`가 경로 의존성으로 사용한다. 작성 당시 `af-desk-server`는 `af-arch-lint`에 의존해서(2027-01-01에 제거) `af-adr-lint` 추가 시 신규 서드파티 의존성이 0개다. 아키텍처 규칙 `af-adr-lint-zero-workspace-deps`는 `af_adr_lint`에서 상위 크레이트로의 의존만 막는다. | `lint:Cargo.toml:1-16`, `lint:src/lib.rs:1-145`, `server-rs/crates/af-arch-lint/Cargo.toml:14-15`, `server:Cargo.toml:13-20`, `.agent-flow/arch-rules.toml:59-70` |
| E10 | `lint:src/lexer.rs`는 5개 언어(`Rust`, `TsJs`, `Kotlin`, `Swift`, `Python`)의 확장자·주석·문자열(Python 삼중 따옴표·raw·f-string 포함)을 렉싱한다. `lint:src/comments.rs`의 `check_comments_and_doc_attrs`는 `first_added_in_span`으로 diff 추가 줄만 검사하고, CI 예외 5종(`is_license_header`, `is_pure_formatter_directive`, `is_external_constraint_tag`, `is_url_or_concise_pointer`, 공개 API doc 검사)과 주석 기반 린트 억제(`is_comment_lint_suppression`)를 판정한다. | `lint:src/lexer.rs:4-25,306-315,328-371,1286-1360,1623-1637`, `lint:src/comments.rs:16-183,496-596,612-708,822-906` |
| E11 | `lint:src/rules.rs`의 `check_file_diff`는 AgentFlow 저장소 전용 규칙(레거시 TS 동결, GPUI 디자인 토큰, UI 문구, 경쟁 제품명 등)을 함께 실행하며, `:63-66`에서 `.py`를 조기 반환해 `check_comments_and_doc_attrs`를 건너뛴다. 따라서 사용자 프로젝트 검사는 `check_file_diff`가 아니라 `comments.rs` + `lexer.rs` + `diff.rs`를 직접 호출하는 라이브러리 진입점을 써야 한다. | `lint:src/rules.rs:20-105`, `lint:src/lib.rs:99-133` |
| E12 | `POST /api/sessions/:id/diff`는 `uncommitted`/`fromRef` 범위에서 `git diff --patch --no-color`와 미추적 파일(`append_untracked_files_to_diff`)로 완전한 unified diff를 생성하고, `turn`/`session` 범위에서 기록된 `FileEvidence`로 `historical_diff`를 생성한다. GPUI `DiffPane`이 `DiffResult`를 받아 변경 탭(`render_changes_tab`)을 그린다. | `server:src/routes_batch3/studios_workbench_factory.rs:875-1266`, `proto:src/types.rs:906-977`, `gpui:src/backend.rs:1474-1489,8209-8262`, `gpui:src/diff_pane.rs:452-496,3120-3444` |
| E13 | `GET /api/snapshot`과 `GET /api/af/state`는 `ProjectionReader::build_af_state_json`으로 `projection.db`를 읽고 호스트 계산 키(`attach`)만 덧붙인다. `workflow_progress.rs`는 `af` 실행 연결 대화의 요약 띠(`summary`)와 상세 서랍(`detail`)을 그린다. 터미널에서 `af start`로만 시작한 실행은 `session_id: None`이다. | `server:src/features/read_api/snapshot.rs:17-23,106-112,168-182`, `db:src/projection.rs:40-178`, `gpui:src/features/workflows/workflow_progress.rs:286-501`, `gpui:src/main.rs:10446-10476,14399-14454` |
| E14 | GPUI 후보 파일 stdin `rustfmt --edition 2024 --check` 실측 및 디자인 토큰 기준선(`design-token-baseline.json`): `settings_pane.rs` **0 B**(`P1=178`), `diff_pane.rs` **0 B**(`P1=98, P4=141`), `main.rs` **0 B**(`P1=344, P2=4, P4=2`), `workflow_progress.rs` **0 B**(`P1=1`), `backend.rs` **0 B**(기준선 0). 반면 `workbench_git_pane.rs`(24,843 B), `working_card.rs`(3,190 B), `turn_diff.rs`(7,370 B), `ui_components.rs`(15,583 B), `thread_pane.rs`(93,704 B)는 비정형 상태다. | `rustfmt --edition 2024 --check < f \| wc -c` 실측, `experiments/desk-gpui/design-token-baseline.json` |

### 미확인 항목 (`[미확인]`)

- `[미확인]` 외부 `agentFlow` 코어 저장소(`af` CLI)의 v1 훅 `comment-checker.py`가 사용자 프로젝트에서 현재 어떻게 동작하는지는 이 저장소 밖에 있어 확인하지 않았다(`gpui:src/add_project_modal.rs:1463-1465` 문자열 참조만 관측). 이 설계는 `af` 코어 훅에 의존하지 않고 Desk 호스트가 독립적으로 지침 조립과 결정적 검사를 수행한다.
- `[미확인]` `settings_pane.rs` 신규 토글 행과 `comment_policy_card.rs`의 실제 CoreText + Taffy 렌더링 바운딩 박스 수치(`|top_padding - bottom_padding| <= 1.5px`, 다크·라이트 테마)는 GPUI 구현 단계에서 갤러리·레이아웃 테스트로 실측해야 한다.

---

## 2. 설정 모양과 저장 (기존 프로젝트별 설정 패턴 준수)

새 설정 메커니즘을 만들지 않고 기존 `projects` 테이블 + `PATCH /api/projects/:id` + `Snapshot.projects` 경로를 그대로 따른다(E1–E5).

### 2.1 데이터 모양

| 계층 | 이름 | 타입 | 기본값 / 부재 시 | 근거 위치 |
|---|---|---|---|---|
| SQLite (`<home>/agentflow.db`) | `projects.no_comment_policy` | `INTEGER NOT NULL DEFAULT 0` | `0` (`false`) | 신규 `db:migrations/<ts>_project_no_comment_policy/migration.sql` |
| `af-desk-db` `ProjectRecord` | `no_comment_policy` (`noCommentPolicy`) | `bool` (`#[serde(default)]`) | `false` | `db:src/models.rs:14-43`, `db:src/read.rs:29,41-78` |
| `PATCH /api/projects/:id` 본문 | `noCommentPolicy` | 선택 `bool` | 미전달 시 기존 값 유지; 비불리언(`null`, 문자열, 숫자 등)은 `400 invalid_no_comment_policy` 거절 | `server:src/routes_batch2/projects_settings.rs:195-231`, `db:src/write.rs:348-467` |
| `POST /api/projects` 본문 | `noCommentPolicy` | 선택 `bool` | 생략 시 `false` (`0`); 비불리언은 `400 invalid_no_comment_policy` 거절 | `db:src/write.rs:310-334` |
| `desk-protocol` `Project` | `no_comment_policy` (`noCommentPolicy`) | `bool` (`#[serde(default, deserialize_with = "deserialize_null_default")]`) | 부재·`null` 모두 `false` | `proto:src/types.rs:359-393,706-712` |
| `desk-protocol` `ProjectSettingsPatch` / `ProjectPatchResult` | `no_comment_policy` (`noCommentPolicy`) | `Option<bool>` | 생략 시 전송 안 함 / 응답 부재 시 `None`(`false` 취급) | `proto:src/settings_ext.rs:789-814,843-859` |

### 2.2 마이그레이션 및 스키마 규칙 확인

- 마이그레이션 SQL 한 줄:
  ```sql
  ALTER TABLE `projects` ADD COLUMN `no_comment_policy` integer DEFAULT 0 NOT NULL;
  ```
  `ADD COLUMN` 구문을 써서 `migrate.rs:361-366,387-409`의 멱등 검사가 그대로 작동하게 한다.
- `CONTRACTS.md §9` (`:745`) 금지 열 이름(`abort`, `cancel`, `pause`, `hold`, `card_state`, `approval_answer`, `desired`)을 포함하지 않는다.
- 기존 `projects` 행과 기존 `INSERT INTO projects` 호출(`server-rs/crates/af-desk-db/src/write.rs:311`, `server-rs/crates/af-desk-db/src/session_lifecycle_tests.rs:29-102`)은 모두 `DEFAULT 0`을 받아 `noCommentPolicy == false`가 된다.
- **구현 주의(E3):** `db:src/write.rs:348-467`의 `update_project`에 `agentCiEnv` 분기가 빠져 있으므로 그대로 복붙하지 않는다. `noCommentPolicy`는 `routes_batch2/projects_settings.rs`와 `db:src/write.rs::update_project` 양쪽에서 엄격한 불리언 검증(`!val.is_bool()` → `DbError::InvalidInput { code: "invalid_no_comment_policy", ... }` → HTTP `400`) 뒤 `UPDATE projects SET no_comment_policy = ?1, updated_at = ?2 WHERE id = ?3`을 실행하고 기존 `project.updated` 이벤트를 발행한다.
- 이 설정은 `<home>/agentflow.db`에만 저장되며, DB를 삭제해도 `af` 코어 원장과 `<home>/projection.db`는 변하지 않는다(`CONTRACTS.md §20.2:1154`).

---

## 3. 조립 시점 지침 주입

### 3.1 주입할 단일 짧은 블록 (`agent_instructions.rs`)

`server:src/agent_instructions.rs`에 다음 상수를 둔다(외부 제품명 0건, `ADR-0001:44-55`와 `lint:src/comments.rs:612-708,822-906`의 허용 예외 5종과 정확히 일치):

```rust
pub const NO_COMMENT_POLICY_SECTION_HEADER: &str = "[Project Policy: No-Comments]";

pub const NO_COMMENT_POLICY_INSTRUCTION_BLOCK: &str = r#"[Project Policy: No-Comments]
Do not add explanatory comments, section banners, commented-out code, or comment-based lint/type suppression directives (e.g. `eslint-disable`, `biome-ignore`, `@ts-ignore`, `@ts-expect-error`, `@ts-nocheck`, `swiftlint:disable`, `# noqa`, `# type: ignore`, `# pyright: ignore`, `# pyre-ignore`) to newly added or modified code. Express intent through clear names, structure, and types.
Allowed exceptions only (remove if unclear):
1. Legal or license headers (`SPDX-License-Identifier:`, `Copyright ...`).
2. Non-obvious behavior forced by an external vendor, OS, kernel, or protocol with an explicit citation (`VENDOR(<name>):`, `OS(<name>):`, `KERNEL(<name>):`, `PROTOCOL(<name>):` plus URL, RFC, CVE, POSIX, `rdar://`, or `FB<n>`).
3. Pure formatter directives only (`prettier-ignore`, `prettier-ignore-start`, `prettier-ignore-end`, `rustfmt::skip`).
4. Public API doc comments (`///`, `//!`, `/** ... */` on public declarations only; never inside function/closure/init/getter bodies or on non-public items).
5. Standalone concise issue, RFC, ADR, SPEC, or URL pointers without surrounding prose."#;
```

### 3.2 조립 경로와 비침습 경계

1. **`agent_instructions.rs` (`:637-646, 774-809`):**
   - `project_instructions_path(project_dir)` (`:642-646`)는 읽기 전용으로 그대로 둔다.
   - `load_effective_instructions_with_options(data_dir: &Path, project_dir: Option<&Path>, no_comment_policy: bool) -> Option<String>`을 추가하고, 기존 `load_effective_instructions(data_dir, project_dir)`는 `no_comment_policy = false`로 위임한다.
   - `no_comment_policy == false`이면 기존과 바이트 단위로 동일한 `Option<String>`을 반환한다.
   - `no_comment_policy == true`이고 `project_dir.is_some()`이면, `<project_dir>/.agent-flow/INSTRUCTIONS.md` 파일이 디스크에 없더라도 `sections` 끝에 `NO_COMMENT_POLICY_INSTRUCTION_BLOCK`을 메모리상에서 덧붙인다.
   - 사용자 저장소 파일(`.agent-flow/INSTRUCTIONS.md`, `CLAUDE.md`, `AGENTS.md`)이나 `/sync-cli` 대상(`load_global_instructions_for_cli_sync`, `:712`)에는 절대 쓰지 않는다.
2. **Desk 코딩·PM 세션 (`session_runner.rs:3016-3020, 3121-3187, 3802-3826`):**
   - `SessionProjectMetadata`에 `no_comment_policy: bool`을 추가하고 `resolve_session_project_metadata`의 기존 `d.get_project(&pid)` 결과(`:3152`)에서 채운다(추가 DB 조회 0회).
   - `providers/mod.rs:722-730`에 `EffectiveInstructions::load_for_project(data_dir, project_dir, no_comment_policy)`를 추가하고 `session_runner.rs:3822`에서 호출한다. `"orchestrator"` 역할(`project_dir = None`, `:3812-3819`)에는 주입하지 않는다.
   - 3종 프로바이더(Claude `--append-system-prompt`, Codex `frame_prompt`, Agy `frame_prompt`)가 모두 이 경로를 탄다(E7).
3. **`af` 헤드리스 붙이기 워커 (`features/af_cli/attach.rs:322-377,794-843,1427-1461`, `attach_plan.rs:36-42,89-100`, `server.rs:321-339`):**
   - `AfAttachSupervisor::new`에 `db: Option<Arc<DeskDb>>`를 선택 전달한다(`server.rs:329`에 이미 `self.db`가 있다). `AttachTarget`에 `BoardProject.path`에서 온 `project_path: Option<String>`을 함께 실어 둔다.
   - 워커 기동 직전(`attach.rs:1456`) `db.get_project(&target.project_id)`를 우선 조회하고, `af` 보드 프로젝트 id와 Desk DB 프로젝트 id가 다를 때(`gpui:src/features/workflows/workflow_progress.rs:166,168-180`과 같은 규칙) `archived_at.is_none()`이면서 비어 있지 않은 `project_path`가 유일하게 일치하는 활성 프로젝트로 보조 조회해 `no_comment_policy`를 읽는다. `false`이거나 조회 불가면 기존과 똑같이 `TurnInstructions::empty()`를 넘긴다. `true`이면 `TurnInstructions::empty().with_section(NO_COMMENT_POLICY_INSTRUCTION_BLOCK)`을 `build_headless_worker_argv`에 넘겨 Claude(`claude.rs:995-998`)와 Codex(`codex.rs:289,403-407`)가 조립 시점 인자/프롬프트로 받게 한다.
   - `features::af_cli`가 `af_desk_db::DeskDb`와 최상위 `crate::agent_instructions`를 참조하는 것은 `.agent-flow/arch-rules.toml:201-212`(`server-features-af-cli-no-later-batches`)를 위반하지 않는다.
   - `af` CLI 동사나 워크트리 파일은 건드리지 않으며, `af` 동사만 코딩 상태를 바꾼다.
4. **비코딩 봇·룸 (`bot_chat_runner.rs`, `room_runner.rs`):** 비코딩 봇은 사용자 프로젝트 코드 저장소를 직접 편집하지 않고 코딩 위임은 `af` 붙이기 루프(위 3번)를 통하므로 기존 `EffectiveInstructions::load(..., project_dir)`(`false`)를 유지한다.

### 3.3 Class A / Class B 경계 (`ADR-0002 §2.3`, `ADR-0023`)

| 구성 요소 | 분류 | 경계 및 Unship 트리거 |
|---|---|---|
| `projects.no_comment_policy` 설정 + `af-adr-lint` 결정적 diff 검사기 | **Class A** | 사용자 정책 영속화 및 결정적 정적 검사(`ADR-0001` 5단계 강제 계층 2단계). 모델이 진화해도 유지한다. |
| `NO_COMMENT_POLICY_INSTRUCTION_BLOCK` 조립 시점 주입 | **Class B** | 단일 상수·조립 분기 한 곳(`agent_instructions.rs`)에 격리. 프로바이더 CLI가 프로젝트 정책을 네이티브 지침으로 안전하게 전달하고, 오프라인 회귀 평가에서 주입 유무 간 주석 위반율 차이가 사라질 때 단일 diff로 제거한다. |

---

## 4. 결정적 diff 검사 흐름 (`af-adr-lint` 라이브러리 재사용)

### 4.1 라이브러리 진입점 설계 대안 비교

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **가. `af-adr-lint`에 주석 전용 공용 라이브러리 함수 추가 (`lint_comments_in_diff_with_files`) + `comments.rs` 내부를 `CommentFinding` 1개로 공유 (추천)** | `lint:src/comments.rs`(내부 수집 함수 + `CommentViolationKind`), `lint:src/lib.rs`(공용 함수 1개), `server:Cargo.toml`(+1줄) | ① CI(`check_comments_and_doc_attrs`)와 사용자 프로젝트 검사가 100% 같은 예외·렉싱 코드 경로를 탄다. ② `rules.rs:63-66`의 `.py` 조기 반환과 AgentFlow 저장소 전용 규칙(TS 동결, GPUI 토큰 등)을 피하면서 5개 언어 전부를 검사한다. ③ `kind`를 문자열 파싱 없이 강타입 enum으로 얻는다. ④ 외부 의존성 0개 추가. | `comments.rs`에 얇은 내부 분류 구조체(`CommentFinding`)를 둔다(기존 CI `Violation` 출력과 자가 시험은 100% 유지). |
| 나. 기존 `af_adr_lint::lint_diff_text_with_files`를 호출해 규칙명으로 필터 | `server:Cargo.toml`, `server:` 필터 코드 | `af-adr-lint` 코드 수정 0줄 | ① `rules.rs:63-66`이 `.py`에서 `check_comments_and_doc_attrs`를 건너뛰어 Python 일반 `#` 주석이 누락된다(E11). ② 사용자 프로젝트 diff에 불필요한 `syn` GPUI AST 순회·시크릿·TS 동결·거부 테스트 페어링 검사를 전부 돌린 뒤 버려야 한다. ③ `kind`를 영문 메시지 문자열 매칭으로 추측해야 한다. |

**추천 및 근거:** **안 가**를 채택한다. `rules.rs:63-66` 실측(E11)으로 확인됐듯 `lint_diff_text_with_files`는 Python 일반 주석을 검사하지 않고 저장소 전용 규칙이 섞여 있다. 안 가는 `comments.rs`의 단일 진실 코드 경로를 CI와 100% 공유하면서 5개 언어와 강타입 `kind`를 정확히 제공한다.

### 4.2 `af-adr-lint` 공용 라이브러리 계약

1. **타입 (`lint:src/comments.rs` 및 `lint:src/lib.rs` 재수출):**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
   pub enum CommentViolationKind {
       LintSuppression,
       ExplanatoryComment,
       DocInBody,
       InnerDocInPrivateMod,
       DanglingDoc,
       NonPublicDoc,
   }

   impl CommentViolationKind {
       pub const fn as_str(self) -> &'static str {
           match self {
               Self::LintSuppression => "lint_suppression",
               Self::ExplanatoryComment => "explanatory_comment",
               Self::DocInBody => "doc_in_body",
               Self::InnerDocInPrivateMod => "inner_doc_in_private_mod",
               Self::DanglingDoc => "dangling_doc",
               Self::NonPublicDoc => "non_public_doc",
           }
       }
   }

   #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
   pub struct CommentFinding {
       pub path: String,
       pub line: usize,
       pub kind: CommentViolationKind,
       pub rule: &'static str,
       pub message: String,
   }
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct CommentLintOutcome {
       pub findings: Vec<CommentFinding>,
       pub used_hunk_fallback: bool,
   }
   ```
   - `check_comments_and_doc_attrs` (`lint:src/comments.rs:16`)는 내부 `collect_comment_findings(path, lexed, added_lines, &mut findings)`를 호출해 `Violation`으로 변환한다. 따라서 CI와 사용자 프로젝트 검사의 예외 판정(`is_allowed_non_doc_comment`, `is_comment_lint_suppression`, `is_allowed_rust_doc_target`, `has_explicit_non_public_visibility`, `check_rust_doc_attributes`)은 문자 하나 다를 수 없는 단일 코드 경로다.
2. **함수 (`lint:src/lib.rs`):**
   ```rust
   pub fn lint_comments_in_diff_with_files(
       diff_text: &str,
       files: &BTreeMap<String, String>,
   ) -> CommentLintOutcome
   ```
   - `diff::parse_unified_diff(diff_text)` (`lint:src/diff.rs:507`)로 파일별 diff를 파싱한다.
   - `FileStatus::Deleted`, `is_binary`, `added_lines.is_empty()`인 파일은 건너뛴다.
   - `Language::from_path(path)` (`lint:src/lexer.rs:13-25`)로 5개 언어(`.rs`, `.ts/.js/.mjs/.cjs/.mts/.cts/.tsx/.jsx`, `.kt/.kts`, `.swift`, `.py/.pyi`)만 검사하고, 지원하지 않는 확장자(`.md`, `.json`, `.toml`, `.css` 등)는 건너뛴다.
   - 파일 본문은 `files.get(path)`가 있고 diff 추가 줄과 일치(`diff::content_matches_added_lines`, `lint:src/diff.rs:469`, `pub(crate)` 공개)할 때 전체 본문을 쓰고, 없거나 불일치하면 `file_diff.synthesize_content()` (`lint:src/diff.rs:84`)로 폴백하면서 `used_hunk_fallback = true`로 표시한다. 전체 본문을 넘기는 이유는 함수 본문 내부(`lexed.is_in_body`)와 `pub` 컨테이너 문맥(`innermost_container`)을 정확히 판정하기 위함이다.
   - `lexer::lex_source(language, src)` (`lint:src/lexer.rs:169`) 후 `collect_comment_findings(path, &lexed, &added_lines, &mut findings)`를 실행하고 정렬·중복 제거(`sort` + `dedup`)한 뒤 `CommentLintOutcome { findings, used_hunk_fallback }`을 반환한다.
3. **5개 언어 및 예외 동작 명세 (직접 확인한 `lexer.rs`·`comments.rs` 기준):**
   - **diff-only:** `first_added_in_span(start_line, end_line, added_lines)` (`comments.rs:43,71,558`)로 추가된 줄에 걸치는 주석만 보고한다. 건드리지 않은 기존 주석은 보고하지 않는다.
   - **허용 예외 (CI 동일):** 라이선스 헤더(`comments.rs:658-667`), 순수 포매터 지시어(`prettier-ignore`, `prettier-ignore-start`, `prettier-ignore-end`, `rustfmt::skip`, `:669-674`), 인용이 붙은 `VENDOR/OS/KERNEL/PROTOCOL(...):` 태그(`:676-708`), 단독 URL·이슈·RFC·ADR·SPEC 포인터(`:822-906`), 공개 API doc 주석(`:123-183,377-461`), TS `/// <reference ... />`(`:650-656`), Swift 1행 `// swift-tools-version:`(`:636-648`).
   - **Python 세부 동작 (E10):** `lexer.rs:306-315,1286-1360`이 `#` 주석을 `CommentKind::Line`으로, 삼중 따옴표 docstring(`"""..."""`/`'''...'''`)을 문자열 리터럴로 스캔한다. 따라서 Python 공개 API docstring은 위반으로 잡히지 않고, 새 `# 설명 주석`은 `explanatory_comment`, 새 `# noqa`/`# type: ignore`/`# pyright: ignore`/`# pyre-ignore`는 `lint_suppression`, `# SPDX-License-Identifier: MIT`는 허용 예외로 통과한다.
   - **명시적 경계:**
     - `comments.rs:612-674`에는 현재 Python 1행 shebang(`#!/usr/bin/env python3`)이나 `# fmt: off` 예외가 없다. 향후 예외 보강이 필요하면 두 경로가 공유하는 `comments.rs` 한 곳만 수정한다.
     - Rust `#[allow(...)]`/`#[expect(...)]`와 Kotlin `@Suppress*`는 주석이 아니라 속성/애노테이션 검사(`rules.rs:262-293,805-826`) 영역이므로 1차 주석 전용 검사기(`comments.rs`)의 검사 대상이 아니다. 이에 맞춰 §3.1 주입 블록에서도 해당 속성 항목을 제외하고 UI 카드 문구에도 주석 기반 규칙 기준임을 명시해 지침·검사기·UI 간 불일치를 없앤다.
     - **부분 문맥 한계 (`synthesize_content`):** 파일 본문 없이 diff 변경 구간(hunk)만으로 렉싱하면 `lexed.is_in_body`와 `innermost_container`가 변경 구간 밖의 함수 `{`나 `pub` 선언을 보지 못해 문서 주석(`non_public_doc`, `doc_in_body`, `inner_doc_in_private_mod`)을 오판할 수 있다. 이 경우 `used_hunk_fallback == true`를 응답 `partialContext: true`로 전달해 UI가 부분 문맥 제한을 함께 안내한다.

### 4.3 서버 검사 실행 흐름 (`af-desk-server`)

- **새 단일 모듈:** `server:src/comment_policy.rs` (단일 책임, `af-adr-lint` 호출과 안전한 워크트리 파일 읽기 캡슐화).
- **호출 지점:** `server:src/routes_batch3/studios_workbench_factory.rs`의 `POST /api/sessions/:id/diff`:
  1. `uncommitted` / `fromRef` 라이브 diff 경로(`:1196-1266`): 세션의 `project_id`로 `db.get_project(&pid)` 조회. `project.no_comment_policy == false`(또는 프로젝트 없음)이면 검사를 실행하지 않고 응답에 `commentPolicy` 키를 넣지 않는다.
  2. `no_comment_policy == true`이면 `tokio::task::spawn_blocking` 안에서 `diff_text`에 언급된 지원 언어 `new_path` 파일들을 `workdir` 안에서 안전하게 읽는다:
     - `workdir`을 1회 `fs::canonicalize`한 뒤 각 상대 경로의 세그먼트를 `Component::Normal`로만 허용(`..`·`/`·`\`·`\0`·`.git` 차단)하고, `canonical_workdir` 아래 **모든 중간 디렉터리와 말단 세그먼트**를 `fs::symlink_metadata`로 순회해 심볼릭 링크(`is_symlink()`)와 비디렉터리 중간 경로를 차단한다(사용자 저장소에 `agent-flow` 폴더가 있어도 오거절하지 않도록 `af_skill_bundle::fs_no_follow::read_regular_file_no_follow`의 `FORBIDDEN_PATH_SEGMENTS` `:11,44-47` 대신 전용 검증을 쓰고, 말단 열기·바이트 상한 읽기는 `af_skill_bundle::fs_no_follow::read_opened_regular_no_follow` `:474-486`의 `O_NOFOLLOW` 경로를 그대로 호출한다).
     - **읽기 상한:** 파일당 최대 `2 MiB`(`MAX_COMMENT_POLICY_FILE_BYTES`), 요청당 전체 누적 읽기 최대 `16 MiB`(`MAX_COMMENT_POLICY_TOTAL_BYTES`), 전체 본문 읽기 대상 최대 `256`파일(`MAX_COMMENT_POLICY_FULL_FILES`).
     - **상한 초과·257번째 이후·읽기 거부 처리:** 257번째 이후 파일, 단일 파일 `2 MiB` 초과, 남은 누적 예산(`16 MiB`) 초과, 심볼릭 링크 거부 또는 디스크 부재 파일은 검사를 건너뛰지 않고 `files` 맵에서만 제외한다. 그러면 `lint_comments_in_diff_with_files`가 diff 패치의 `synthesize_content()`로 해당 파일의 추가 줄을 계속 검사하면서 `used_hunk_fallback = true`를 돌려준다. 단일 파일 `2 MiB`·누적 `16 MiB`·`256`파일 본문 상한 중 하나라도 초과한 경우 `partialContext: true`와 `truncated: true`를 함께 설정한다(심볼릭 링크·디스크 부재 폴백은 `partialContext: true`).
  3. `historical_diff` 경로(`kind: "turn" | "session"`, `:1061-1131`): `handle_workbench`는 `:1130`에서 `:1133`의 `db.get_session(&session_id)`보다 먼저 `historical_diff`로 반환하므로, `historical_diff`가 기존 `run_db` 클로저(`:1080-1083`) 안에서 `db.historical_file_evidence(&sid, tid.as_deref())`와 함께 `db.get_session(&sid)` → `project_id` → `db.get_project(&pid)`의 `no_comment_policy`를 조회한다. `false`이면 검사하지 않고 `commentPolicy` 키를 생략한다. `true`이면 `applied_diff_file`로 추린 비바이너리·미절단 패치들을 `diff --git a/<p> b/<p>\n--- a/<p>\n+++ b/<p>\n` 헤더가 없을 때만 보강해 통합 diff 문자열을 만들고 빈 `files` 맵으로 같은 `lint_comments_in_diff_with_files`를 호출한다. 전체 본문이 없으므로 검사된 지원 언어 파일이 1개 이상이면 `used_hunk_fallback == true`가 되어 `partialContext: true`로 표시되며, `evidence["truncated"] == true`이거나 절단된 파일이 있으면 `truncated: true`도 함께 설정한다.
- **응답 상한:** 위반 배열은 최대 `200`건(`MAX_COMMENT_POLICY_VIOLATIONS = 200`)으로 자르고 전체 건수 `totalCount`, `truncated: bool`, `partialContext: bool`을 함께 실어 메모리·렌더 폭주와 부분 문맥 오해를 막는다.

---

## 5. 결과 표시 위치와 데이터 계약 (1차: 표시 전용)

### 5.1 읽기 전용 결과 필드 위치 대안 비교

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **가. `POST /api/sessions/:id/diff` 응답 `DiffResult.commentPolicy` 1개 필드 추가 + GPUI `DiffPane` 카드 표시 + `workflow_progress::detail` 직접 표시 (`inspect_workflow` 캐시 재사용 또는 온디맨드 조회) (추천)** | `server:studios_workbench_factory.rs`, `proto:types.rs`, `gpui:backend.rs`, `gpui:diff_pane.rs`, `gpui:workflow_progress.rs`, `gpui:main.rs`, 신규 `gpui:comment_policy_card.rs` | ① 승인 범위("새 선택 프로젝트 설정 1개 + 읽기 전용 검사 결과 필드 1개")에 정확히 맞는다. ② `DiffPane`에서는 이미 계산된 `git diff`를 그대로 써서 추가 `git` 프로세스가 0이고, `af` 실행 상세 서랍(`inspect_workflow`, `gpui:src/main.rs:14254-14287`)을 `DiffPane` 없이 바로 열어도 동일 `POST /api/sessions/:id/diff`(`DiffScope::Uncommitted`)를 `get_factory_state`와 병렬로 1회 온디맨드 조회해 위반 내역을 바로 표시한다(백그라운드 폴링·`GET /api/snapshot` DB 락 지연 0). ③ 일반 Desk 코딩 세션과 `af` 연결 세션 모두 동작한다. ④ `af` 코어·`projection.db`·`<home>/agentflow.db` 쓰기 0건. | 터미널에서 `af start`로만 띄워 Desk `Session`이 없는 실행(`session_id: None`, E13)은 `POST /api/sessions/:id/diff` 대상이 없어 1차 범위에서 제외된다. |
| 나. `GET /api/snapshot` `af` / `GET /api/af/state`에 호스트 계산 키(예: `af.comment_policy`) 추가 | `server:snapshot.rs`, `server:attach.rs`(백그라운드 diff 캐시), `proto:types.rs`, `gpui:workflow_progress.rs` | 터미널 단독 `af` 실행에도 `DiffPane`을 열지 않고 표시 가능 | ① `af` 실행 없는 일반 Desk 코딩 세션을 전부 놓친다. ② `GET /api/snapshot` 안에서 `git diff`를 동기 실행할 수 없어 서버 메모리에 워크트리별 캐시·무효화 워커를 새로 만들어야 한다. |
| 다. 가 + 나 둘 다 구현 | 위 두 경로 모두 | 모든 세션·터미널 단독 실행 전부 포함 | 승인 범위("읽기 전용 검사 결과 필드 1개")를 넘어 별도 의사결정(`decisions/`)과 새 엔드포인트/캐시가 필요하다. |

**추천 및 근거:** **안 가**를 채택한다. 추가 폴링·캐시 없이 기존 `POST /api/sessions/:id/diff` 파이프라인(E12)에 정확히 1개의 선택 읽기 전용 필드를 얹어 일반 세션과 `af` 연결 세션을 모두 덮고, `af` 코어 읽기 전용 원칙과 1차 승인 범위를 지킨다. 터미널 단독 `af` 실행 지원은 §8 후속으로 분리한다.

### 5.2 읽기 전용 응답 JSON 모양 (`DiffResult.commentPolicy`)

```jsonc
// POST /api/sessions/:id/diff 응답 (프로젝트 noCommentPolicy == true 일 때만 포함, false 이면 키 생략)
{
  "scope": { "kind": "uncommitted" },
  "files": [ /* 기존 동일 */ ],
  "turns": [ /* 기존 동일 */ ],
  "commentPolicy": {
    "checked": true,
    "violations": [
      {
        "file": "src/auth.rs",
        "line": 42,
        "kind": "explanatory_comment",
        "rule": "ADR-0001-NO-COMMENTS",
        "message": "explanatory comment is forbidden (...)"
      }
    ],
    "totalCount": 1,
    "truncated": false,
    "partialContext": false
  }
}
```

- `proto:src/types.rs:969-977`의 `DiffResult`에 `#[serde(default, skip_serializing_if = "Option::is_none")] pub comment_policy: Option<CommentPolicyReport>`를 추가한다(`CommentPolicyReport`의 `truncated`·`partial_context`도 `#[serde(default)]`로 호환성을 유지한다).
- `gpui:src/backend.rs:8209-8262`의 `cap_diff_result`는 `comment_policy`를 보존하고, `is_no_checkpoints_error` 폴백은 `comment_policy: None`을 넣는다.
- `CommentViolationKind` 문자열 값(닫힌 집합, 클라이언트는 모르는 값을 `"기타 주석 위반"`으로 표시): `lint_suppression`, `explanatory_comment`, `doc_in_body`, `inner_doc_in_private_mod`, `dangling_doc`, `non_public_doc`.

### 5.3 GPUI UI 설계 (`ADR-0008` 테마 토큰 전용, `ADR-0001` 레이아웃 실측)

1. **프로젝트 설정 토글 (`gpui:src/settings_pane.rs:3187-3265`, `render_environment_tab`):**
   - 기존 `agentCiEnv` 토글 행(`:3238-3265`) 바로 아래에 `render_setting_row` + `render_toggle_button`으로 배치한다.
   - 표시 문구(평이한 한국어, 경쟁 제품명·내부 필드명 노출 금지):
     - 제목: `"새 코드 주석 금지 정책"`
     - 설명: `"켜면 에이전트 지침에 주석 금지 규칙을 덧붙이고 변경 내역에서 새 주석을 표시합니다. 완료를 막거나 자동 수정하지 않습니다."`
     - 토글 상태: `"켜짐"` / `"꺼짐"` (기본값 `false`, `proj.no_comment_policy` 기준)
   - 클릭 시 `(this.callbacks.on_patch_project)(pid, ProjectSettingsPatch { no_comment_policy: Some(next), ..Default::default() })`를 호출하고 `apply_project_patch_result` (`:886-899`)가 응답값으로 `proj.no_comment_policy`를 갱신한다.
   - 신규 줄에는 원시 숫자·색 리터럴(`px(6.0)` 등)을 절대 쓰지 않고 `theme.rs` 토큰(`space::*`, `radius::*`, `type_scale::*`, `ThemePalette`)만 사용해 Stage 2 diff 검사와 `design-token-baseline.json` 래칫 위반을 0건으로 유지한다.
2. **신규 순수 카드 컴포넌트 (`gpui:src/comment_policy_card.rs`, `main.rs`에 `mod comment_policy_card;` 선언):**
   - 새 파일이므로 디자인 토큰 기준선 부채가 0건이어야 하며, 모든 여백·모서리·글자 크기·줄 높이·색을 `theme.rs`(`space::*`, `radius::*`, `type_scale::*`, `ThemePalette`, `well_surface`, `status_pill`, `palette.badge_colors`)에서만 가져온다.
   - `.flex_shrink_0()` 배지 옆 텍스트에는 단독 `.min_w_0()`을 쓰지 않고 `.min_w(px(space::S8U)).flex_1()` 또는 줄바꿈 안전 배치를 써서 세로 찌그러짐(`ADR-0001:73`)을 막는다.
   - **상태별 표시:**
     - `None` (정책 꺼짐 또는 구버전 서버): 아무것도 그리지 않는다.
     - `Some(report)` & `total_count == 0`: `StatusTone::Done` 배지 `"주석 규칙 통과"` + 짧은 안내 `"새로 추가된 주석 위반 없음 (주석 기반 규칙 기준)"`.
     - `Some(report)` & `total_count > 0`: `StatusTone::Needs` 배지 `"주석 규칙 확인 {total_count}건"` + 표시 전용 안내 `"표시 전용 · 완료를 막지 않으며 자동 수정하지 않습니다"` + 위반 목록(항목마다 고정폭 `type_scale::FONT_MONO`로 `"{file}:{line}"` + 평이한 한국어 종류 라벨 예: `"설명 주석"`, `"린트 억제 주석"`, `"함수 본문 문서 주석"`, `"비공개 문서 주석"`, `"대상 없는 문서 주석"`, `"비공개 모듈 내부 문서 주석"`).
     - **범위·문맥 제한 배너(0건·N건 공통 적용):**
       - `violations.len() < total_count`이면 하단에 `"상위 {len}건만 표시했습니다 (전체 {total_count}건)"`을 붙인다.
       - `truncated == true`이면서 `violations.len() == total_count`이면 `"일부 변경·파일 상한으로 확인 범위가 제한되었습니다"`를 붙인다.
       - `partial_context == true`이면 `"일부 파일은 변경 구간만 확인해 문서 주석 위치 판정이 제한될 수 있습니다"`를 함께 표시해 부분 문맥의 `non_public_doc` 등이 전체 파일 확정 사실처럼 보이지 않게 한다.
3. **마운트 위치 2곳:**
   - **`gpui:src/diff_pane.rs` (`render_changes_tab`, `:3419` 직후):** `DiffPane`에 `comment_policy: Option<CommentPolicyReport>` 필드를 두고 `apply_result` (`:452`)에서 저장, `begin_session_load` (`:320`)·`clear_session` (`:356`)에서 `None` 초기화한다. 변경 탭에서 툴바·턴 바 바로 아래에 `comment_policy_card::render(...)`를 마운트한다.
   - **`gpui:src/features/workflows/workflow_progress.rs` (`WorkflowDrawer`, `:50-72`, `detail`, `:338-501`) + `gpui:src/main.rs:14254-14287,14432`:** `WorkflowDrawer::Open`에 `CommentPolicyObservation` (`Disabled | Loading | Unavailable | Observed(Option<CommentPolicyReport>)`)과 `Arc::ptr_eq` 가드 메서드 `accept_comment_policy`를 추가한다(`accept_factory` `:58-71`와 같은 패턴). `inspect_workflow` (`main.rs:14254-14287`)는 실행 상세 서랍을 열 때:
     - `progress.project.no_comment_policy == false`이면 `CommentPolicyObservation::Disabled`로 두고 추가 호출을 하지 않는다.
     - `no_comment_policy == true`이고 `self.diff_pane.read(cx).comment_policy_for_session(&progress.session.id)`에 이미 결과가 있으면 즉시 `Observed(Some(report))`로 재사용한다(추가 API 호출 0회).
     - 캐시가 없으면 `CommentPolicyObservation::Loading`으로 시작한 뒤 기존 `DeskClient::post_session_diff(&request.session, &DiffScope::Uncommitted)` (`proto:src/client.rs:786`, `proto:src/types.rs:915`)를 `get_factory_state`와 병렬로 1회 호출해 응답의 `comment_policy`를 `accept_comment_policy`로 반영한다. 따라서 사용자가 `DiffPane`을 먼저 열지 않고 실행 상세 서랍만 열어도 위반 `file:line`과 `kind`가 바로 표시된다(`Loading` 시 `"주석 규칙 확인 중"`, `Unavailable` 시 `"주석 규칙 결과를 불러오지 못했습니다"`).

### 5.4 GPUI 대상 파일 `rustfmt` 및 Lane 1 겹침 점검표

| 대상 파일 | `rustfmt --edition 2024 --check` 실측 | 기준선(`design-token-baseline.json`) | Lane 1 선행 슬라이스와 겹침 | 배치 결론 |
|---|---|---|---|---|
| `gpui:src/settings_pane.rs` | **0 B** (통과) | `P1=178` (`:46`) | `T1-b(b)` 9개 대상 포함(`lanes-2026-12-06.md:7`, `README.md:98`) | `T1-b(b)` 이후 |
| `gpui:src/diff_pane.rs` | **0 B** (통과) | `P1=98, P4=141` (`:16`) | `T1-b(b)` 9개 대상 포함 | `T1-b(b)` 이후 |
| `gpui:src/main.rs` | **0 B** (통과) | `P1=344, P2=4, P4=2` (`:32`) | `T1-b(b)` 및 `dc1 GPUI`(신규 모듈 선언)와 겹침 | `dc1 GPUI` 이후 |
| `gpui:src/features/workflows/workflow_progress.rs` | **0 B** (통과) | `P1=1` (`:25`) | 없음 (`main.rs` 배선 의존) | `dc1 GPUI` 이후 |
| `gpui:src/backend.rs` | **0 B** (통과) | 없음 (`0`) | 없음 | `dc1 GPUI` 이후 |
| `gpui:src/gallery/fixtures/settings_general.rs` | **0 B** (통과, `Project` 리터럴 필드 1개 추가) | `src/gallery/**` 제외 | `settings_pane.rs` 연동 | `dc1 GPUI` 이후 |
| `gpui:src/comment_policy_card.rs` (신규) | **0 B** (신규) | 없음 (`0` 강제) | 없음 | `dc1 GPUI` 이후 |

- **결론:** GPUI 대상 파일 중 `rustfmt` 비정형 차단 파일은 **0개**지만(`thread_pane.rs`, `workbench_git_pane.rs`, `ui_components.rs`를 건드리지 않음), `settings_pane.rs`·`diff_pane.rs`·`main.rs`가 Lane 1의 `T1-b(b)` 및 `dc1 GPUI`와 겹치므로 GPUI 슬라이스는 승인 지침(`approved-2026-12-06-c.md:40`)대로 **Lane 1에서 `dc1 GPUI` 병합 직후** 순차 실행한다.

---

## 6. `design/SPEC/CONTRACTS.md` 변경 대상 줄 (승인 범위 내 최소 개정)

이 설계 PR에서는 `CONTRACTS.md`를 수정하지 않는다. Lane 2 서버 구현 PR에서 아래 3곳만 정확히 수정한다(새 선택 프로젝트 설정 1개 + 읽기 전용 검사 결과 필드 1개, 그 밖의 계약 변경 0건).

| # | 대상 위치 (`origin/main` `642fb3dfd`) | 변경 내용 | 비고 |
|---|---|---|---|
| 1 | `design/SPEC/CONTRACTS.md:677-680` (`### 7.4 세션 입출력`, `:679` 직후 불릿 1개 추가) | `POST /api/sessions/:id/diff` 응답의 선택적 읽기 전용 필드 `commentPolicy?` (`{ checked: true, violations: [{ file, line, kind, rule, message }], totalCount, truncated, partialContext }`) 정의: 프로젝트 `noCommentPolicy == true`일 때만 `af-adr-lint` 주석 검사기로 diff 추가 줄을 검사해 싣고, `false`/부재 시 검사하지 않고 필드를 생략한다. 표시 전용이며 `af` 동사를 호출하지 않고 `run.done`을 막지 않는다. | 기존 `:679` 문장 유지, `§7.1–§7.3`·`§7.5` 무변경 |
| 2 | `design/SPEC/CONTRACTS.md:1151-1158` (`### 20.2 서버 DB`, `:1153` 문구 범위 명확화 + `:1157` 직후 불릿 1개 추가) | ① `:1153`의 기존 문장("더하는 것은 `sessions`의 표시용 열 셋뿐이다…")이 새 `projects.no_comment_policy`(및 기존 `projects.agent_ci_env`)와 모순되지 않도록 "`sessions`에 더하는 af 투영 표시용 열은 셋뿐이다: `af_run TEXT`, `af_task TEXT`, `af_attempt INTEGER`."로 범위를 명확히 고친다. ② `:1157` 직후에 `<home>/agentflow.db` `projects.no_comment_policy` (`INTEGER NOT NULL DEFAULT 0`, JSON `noCommentPolicy?: bool`, 기본·부재 `false`, `PATCH /api/projects/:id` 비불리언 거절 `400 invalid_no_comment_policy`) 및 조립 시점 전용 지침 주입(사용자 저장소 파일 무수정, `af` 동사만 상태 변경) 불릿을 추가한다. | 승인 범위 내 일관성 정리; `§9` 금지 열 이름 해당 없음, `§19` `af-board/1`·`§20.1` `projection.db` 무변경 |
| 3 | `design/SPEC/CONTRACTS.md:1465-1467` (`## 변경 기록`, `:1467` 위에 날짜별 표 1건 추가) | 위 `§7.4`·`§20.2` 추가 사유와 닿는 패키지(`af-adr-lint`, `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui`) 기록. | TS 패키지(`app/`) 무변경 |

---

## 7. 필수 시험 및 부정 변이 증명 (유료 모델 호출 0회)

모든 시험은 `AGENTS.md §3`에 따라 **해당 장치를 끄면 반드시 실패**해야 하며, 스킵·xfail·유료 모델 호출을 쓰지 않는다. 구현 PR에서는 백업·복원 방식(`git checkout --` 금지)으로 각 장치별 disable-to-fail 변이 증명을 실행한다.

| ID | 검증 대상 | 크레이트 / 테스트 위치 | 검증 내용 | 장치를 끄면 실패하는 근거 (변이 증명) |
|---|---|---|---|---|
| T1 | 설정 기본값·부재·기존 프로젝트 무영향 | `af-desk-db`, `af-desk-server`, `desk-protocol` | 신규/기존 DB 행 기본값 `no_comment_policy == false`; 구형 JSON(키 부재·`null`) 역직렬화 시 `false`; `PATCH /api/projects/:id` 토글 왕복(`false → true → false`); 비불리언(`"yes"`, `null`, `1`) `400 invalid_no_comment_policy` 거절; `false`일 때 지침 출력 바이트 동일 및 `POST /api/sessions/:id/diff` 응답에 `commentPolicy` 키 부재(검사기 미호출). | 기본값을 `true`로 바꾸거나 `no_comment_policy` 가드를 빼면 `false` 프로젝트 응답에 `commentPolicy`나 지침 블록이 나타나 즉시 실패. |
| T2 | 조립 시점 지침 주입 & 비침습성 | `af-desk-server` (`agent_instructions.rs`, `session_runner.rs`, `attach.rs`) | `noCommentPolicy == true` 프로젝트에서 `load_effective_instructions_with_options`, `prepare_session_turn_context`(코딩·PM), `build_headless_worker_argv`(Claude·Codex) 모두 `[Project Policy: No-Comments]` 블록을 포함한다. `"orchestrator"` 역할과 `noCommentPolicy == false` 프로젝트에는 포함하지 않는다. 조립 전후 대상 프로젝트 임시 디렉터리의 파일 목록·mtime이 변하지 않는다(저장소 파일 쓰기 0건). | `agent_instructions.rs` / `session_runner.rs` / `attach.rs` 주입 분기를 빼면 블록 존재 단언이 실패. |
| T3 | diff 새 주석 보고 (설명 주석 + 린트 억제) | `af-adr-lint` + `af-desk-server` (`POST /api/sessions/:id/diff`) | 추가된 줄의 설명 주석(`// explain`)과 주석 린트 억제(`// eslint-disable-next-line`, `# noqa`)가 정확한 `file`, `line`(1-based), `kind`(`explanatory_comment`, `lint_suppression`), `rule`로 보고된다. 라이브 `git diff`(`partialContext: false`)와 `historical_diff`(`run_db`에서 프로젝트 설정 조회, `partialContext: true`) 양쪽 모두 검증. | `lint_comments_in_diff_with_files` 호출을 빼거나 빈 벡터를 반환하면 위반 건수·`file:line`·`kind` 단언이 실패. |
| T4 | 기존 주석 미보고 (diff-only) | `af-adr-lint` + `af-desk-server` | 파일에 이미 존재하던 금지 주석이 diff 컨텍스트 줄에만 있고, 다른 줄만 수정한 경우 위반 0건으로 통과한다. | `added_lines` 필터(`first_added_in_span`)를 끄고 전체 주석을 검사하면 기존 주석이 잡혀 실패. |
| T5 | 허용 예외 미보고 (CI 동일 코드 경로) | `af-adr-lint` + `af-desk-server` | 라이선스 헤더(`// SPDX-License-Identifier: MIT`, `# SPDX-License-Identifier: MIT`), 공개 API 문서 주석(`/// Public API` on `pub fn`, `/** Public */` on `export function`, Python `"""Public doc."""`), 순수 포매터 지시어(`// rustfmt::skip`, `// prettier-ignore`), 인용 태그(`// OS(macos): ... (FB123456)`), 단독 포인터(`// See ADR-0001`)는 추가된 줄이어도 위반 0건. 반대로 함수 본문 내부 `///`와 비공개 `fn` 위의 `///`는 위반으로 보고. | 예외 분기를 빼면 허용 케이스에서 위반이 생겨 실패하고, 문서 주석 위치 검사를 빼면 본문/비공개 부정 케이스가 통과하지 못해 실패. |
| T6 | 5개 언어별 최소 1건 이상 (양성 + 허용/기존 대조) | `af-adr-lint` + `af-desk-server` | ① **Rust (`.rs`)**: 새 `// explain` 보고, `pub fn` `///`·`// rustfmt::skip` 통과. ② **TS/JS (`.ts`/`.tsx`)**: 새 `// explain`·`// @ts-ignore` 보고, `export function` `/** */`·`// prettier-ignore` 통과. ③ **Kotlin (`.kt`)**: 새 `// explain`·`private fun` `/** */` 보고, 공개 `class` `/** */` 통과. ④ **Swift (`.swift`)**: 새 `// explain`·`// swiftlint:disable` 보고, `public func` `///`·1행 `// swift-tools-version:6.0` 통과. ⑤ **Python (`.py`)**: 새 `# explain`·`# noqa`·`# type: ignore` 보고, `# SPDX-License-Identifier: MIT`·`"""Public docstring"""` 통과. | `Language::from_path`에서 어느 언어 1종이라도 빼거나 `.py`를 건너뛰면 해당 언어 양성 케이스가 0건이 되어 즉시 실패. |
| T7 | 표시 전용·비차단·읽기 전용·상한 안전 불변식 | `af-desk-server` | 위반이 있는 워크트리에서 `POST /api/sessions/:id/diff`가 HTTP `200`으로 `commentPolicy.violations`를 반환하며, 워크트리 파일 해시가 전후 동일하고(자동 수정 없음), `af-calls.jsonl`에 쓰기 호출 0건이며(`af` 코어 무호출), 말단 및 중간 디렉터리 심볼릭 링크 탈출 시도를 거부하고 `synthesize_content()` 폴백(`partialContext: true`)으로 안전하게 처리한다. 257개 이상 파일 또는 누적 `16 MiB` 상한 초과 시에도 257번째 이후 파일을 `synthesize_content()`로 검사하고 `partialContext: true`·`truncated: true`를 설정한다. | `comment_policy`가 오류 코드를 내거나 워크트리를 수정하거나 심볼릭 링크/상한 가드를 빼면 단언 실패. |
| T8 | GPUI 토글·카드 표시·테마·토큰 검사 | `desk-protocol`, `desk-gpui` | `SettingsPane` 프로젝트 토글이 `noCommentPolicy: Some(true/false)` 패치를 보내고 응답을 반영한다; `comment_policy_card`가 `None`(미표시), `0건`(통과 배지), `N건`(`file:line` + `kind` + 표시 전용 안내), `truncated`(상한 안내), `partialContext`(부분 문맥 안내)를 다크·라이트 테마 양쪽에서 렌더링한다; `workflow_progress::detail`이 `CommentPolicyObservation` 상태(`Disabled`/`Loading`/`Unavailable`/`Observed`)를 표시하고 `inspect_workflow`가 `noCommentPolicy == true`일 때 캐시 미보유 시 `post_session_diff`를 1회 호출한다; `sh tools/lint-diff.sh --base origin/main --check-manifests --check-design-tokens` 0 위반 및 `sh tools/gallery-gate.sh --only '*'` 통과. | 토글 콜백·`comment_policy_card` 마운트·`CommentPolicyObservation` 배선을 제거하면 GPUI 단위 테스트가 실패. |

---

## 8. 2차 후속 항목 (이번 승인 범위 밖)

1. **Dark Factory `held(comment_policy)` (2차 — 2026-12-06 안 A 설계 승인 완료, `approved-2026-12-06-n.md`):**
   - `CONTRACTS.md` §7.7 개정 없이(§7.7이 이미 허용한 읽기 전용 `git diff`만 사용, `run.done`·`af publish` 비차단, 새 `af` 동사 0건) `design/SPEC/notes/dark-factory-rust-loop.md`에 `HeldReason::comment_policy`(§3.3), 전이표·게이트 우선순위(`protected_path > diff_incomplete > too_large > comment_policy`, §3.3·§4), 연속 실패 정지 제외 및 I5 비대상(§3.3·§4), T9b–T9d 시험 행렬(§5.2), Class A·정책 값 경계(§8)를 확정 반영했다.
   - `af-factory-core`의 입출력 없는 경량 경계를 유지하기 위해 호스트(`server:src/factory/loop_task.rs`)가 프로젝트 `no_comment_policy == true`일 때 읽기 전용 `git diff`에 `af-adr-lint::lint_comments_in_diff_with_files`를 실행해 순수 결과를 `GateEvalInput`으로 전달하고, `af-factory-core`가 `HeldReason::CommentPolicy`로 판정하는 형태로 **S7 직후 별도 Phase 2 PR(`S7b`)**에서 구현한다.
2. **세션 없는 터미널 단독 `af` 실행(`session_id: None`) 조회 표면:**
   - 1차에서는 단일 읽기 전용 필드(`DiffResult.commentPolicy`) 승인 범위를 지키기 위해 Desk `Session`이 연결된 실행만 다룬다. 터미널 단독 `af start` 실행의 워크트리 diff를 검사·표시할 필요가 생기면 별도 계약 승인(`decisions/`)으로 `GET /api/af/runs/:run/comment-policy` 또는 `Snapshot.af` 확장을 검토한다.
3. **공용 예외 목록 보강 시 단일 출처 원칙:**
   - 향후 사용자 프로젝트 피드백으로 Python 1행 shebang(`#!/usr/bin/env python3`)이나 `# fmt: off` 허용이 필요해지면 `af-desk-server`에 별도 우회 분기를 만들지 않고 `af-adr-lint/src/comments.rs`의 단일 예외 함수에 추가해 CI와 사용자 프로젝트 정책을 항상 일치시킨다.

---

## 9. 구현 슬라이스 분할 계획

| 순서 | 레인 | 슬라이스 | 변경 범위 | 선행 조건 |
|---|---|---|---|---|
| 1 | Lane 2 | `ncp-design` (이 PR) | `design/SPEC/notes/user-project-no-comment-policy.md` 단독 | 없음 |
| 2 | Lane 2 | `ncp-server` | `CONTRACTS.md`(§6 3곳), `af-adr-lint`(`comments.rs`, `lib.rs`, `diff.rs`), `af-desk-db`(마이그레이션 + `models.rs`/`read.rs`/`write.rs`), `af-desk-server`(`Cargo.toml`, `agent_instructions.rs`, `comment_policy.rs`, `providers/mod.rs`, `session_runner.rs`, `features/af_cli/attach.rs`, `server.rs`, `routes_batch2/projects_settings.rs`, `routes_batch3/studios_workbench_factory.rs`), `desk-protocol`(`types.rs`, `settings_ext.rs`) + 시험 T1–T7 | `ncp-design` 병합 |
| 3 | Lane 1 | `ncp-gpui` | `gpui:src/comment_policy_card.rs`(신규), `settings_pane.rs`, `diff_pane.rs`, `workflow_progress.rs`, `main.rs`, `backend.rs`, `gallery/fixtures/settings_general.rs` + 시험 T8·갤러리 게이트 | `ncp-server` 및 Lane 1 `dc1 GPUI` 병합 |
