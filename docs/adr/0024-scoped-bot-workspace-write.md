# ADR-0024: 범위 지정 봇 작업 폴더 쓰기(B+ 계획) 및 격리 작업 공간 경계

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05
- **적용 범위**: `server-rs` (`af-desk-db`, `af-desk-server`), Mac GPUI (`desk-protocol`, `desk-gpui`), Web (`app/apps/web`, `app/packages/contracts`)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0012`](0012-unified-agent-instructions-and-workspace-permission-defaults.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md)

**결정 한 줄:** 봇의 파일 수정 권한은 기본 닫힘(`read_only`)과 작업 폴더 한정 쓰기(`workspace_write`) 2단계(`BotWriteMode`)로만 노출하고, 실제 쓰기 허용 여부와 작업 디렉터리 격리·단일 쓰기 잠금은 `server-rs` Class A 코어(`ResolvedPermission::for_bot_turn`, `workspace_isolation`)가 결정적으로 강제한다.

---

## 1. 배경 및 문제

기존 봇 런타임에는 세 가지 구조적 위험과 UX 불일치가 있었다.

1. **작업 디렉터리 경계 누출**: 프로젝트 미바인딩 봇이나 그룹 룸 봇이 `$DATA_DIR`(`~/.agentflow-desk`) 자체를 `cwd`로 쓰거나 최근 고정 프로젝트로 암묵 폴백해 SQLite 원장·비밀 저장소·무관한 사용자 저장소에 노출될 위험이 있었다.
2. **파일 수정 불가와 불명확한 `L0~L3` 표기**: `UI 디자인`·`코딩` 프리셋 봇조차 모든 경로에서 읽기 전용으로 고정되어 작업 폴더 내 파일 생성·수정을 수행할 수 없었고, UI에는 내부 용어인 `L0~L3`이 그대로 노출되었다.
3. **프로바이더별 쓰기 권한 강제 부재**: 봇에게 작업 폴더 쓰기를 허용하더라도 셸 실행(`Bash`/ACP `execute`) 차단, 작업 폴더 밖 경로 쓰기 거부, 동일 작업 폴더 동시 쓰기 직렬화가 3종 프로바이더(Claude·Codex·AGY) 전반에서 일관되게 보장되지 않았다.

---

## 2. 핵심 결정 (Class A 영구 코어)

### 2.1 2단계 쓰기 모드 (`BotWriteMode`) 및 기본 닫힘

- 저장 키: `desk_flags` 테이블의 `bot_write_mode:<bot_id>` (`"read_only"` | `"workspace_write"`).
- 미설정·손상 값·기존 봇 기본값은 항상 **`read_only`(fail-closed)**다.
- 허용 집합 외 값은 `400 invalid_bot_write_mode`로 거부한다.
- 외부 가져오기(`imported`, `externalTemplate`, `origin`/`source`가 외부 출처) 또는 `lockSafeTier`가 설정된 봇은 생성 시 강제로 `read_only`로 고정되고 `bot_write_mode_locked:<bot_id>`가 기록되며, 이후 `workspace_write` 전환 시 `403 bot_write_mode_locked`로 거부한다. 반면 1st-party 프리셋(`originTemplateId`)은 기본 `read_only`로 생성되더라도 소유자가 필요에 따라 `workspace_write`로 전환할 수 있다.
- UI(GPUI·Web)는 내부 `L0~L3` 표기를 숨기고 두 가지 평이한 한국어 선택지(`읽기 전용` / `작업 폴더 수정`)만 제공한다.

### 2.2 형제 격리 작업 공간 (`workspace_isolation`)

`$DATA_DIR` 아래에는 절대 쓰기 작업 공간을 두지 않고, `$DATA_DIR`의 형제 경로(`<parent>/<data_dir_name>-workspaces/`, Unix `0700`)에 격리한다.

| 실행 주체 | `cwd` 해석 규칙 | 프로젝트 바인딩 |
|---|---|---|
| 바인딩된 1:1 봇 | 명시적으로 바인딩된 `project_id` 디렉터리 | `true` |
| 미바인딩 1:1 봇 | `<data_dir_name>-workspaces/bots/<bot_id>/` (최근 프로젝트 암묵 폴백 제거, 준비 실패 시 fail-closed) | `false` |
| 그룹 룸 턴 | 항상 `<data_dir_name>-workspaces/rooms/<room_id>/` (사용자 Git 저장소 미접근) | `false` |
| 프로젝트 없는 스크래치 세션 | `<data_dir_name>-workspaces/scratch/<session_id>/` (`"."`, `$HOME`, `/` 금지) | `false` |
| Claude `afdesk_ro` 임시 MCP 설정 | `$TMPDIR/afdesk-mcp` (`0700`, `$DATA_DIR/tmp` 미사용) | — |
| `BotWorkspaceWrite` 턴 첨부 전달 | `$TMPDIR/afdesk-turn-att-<id>/` (`0500` 디렉터리 / `0400` 읽기 전용 복사본, 턴 종료 시 RAII 자동 삭제, `$DATA_DIR/chat-attachments` 미전달) | — |

Batch 1에서는 실제 Git worktree 생성이 구현되기 전까지 새 세션 기본 작업 모드를 의도적으로 로컬 프로젝트 디렉터리(`repo_root`)로 고정하고 미구현 worktree 토글을 숨긴다(Batch 2에서 실제 worktree 생성과 함께 재개방).

### 2.3 컨텍스트별 결정적 권한 해석 (`ResolvedPermission::for_bot_turn`)

`BotWriteMode::WorkspaceWrite`가 설정된 봇이라도 다음 컨텍스트는 무조건 `TurnPermissionPolicy::ReadOnly`로 강제 하향(fail-closed)한다.

- **항상 `ReadOnly`**: `Routine`(예약 실행), `DeepDrillPass1`, `DeepDrillPass2`, `Subagent`, `Session`의 `plan_mode == true` 또는 세션 자체가 읽기 전용인 경우, `Room`의 비타깃 다중 홉(`targeted_single == false`) 또는 딥드릴.
- **`BotWorkspaceWrite` 허용**: `Direct` 1:1 대화, 쓰기 가능 세션의 `@봇` 핸드오프(`plan_mode == false`), 그룹 룸의 단일 타깃 비딥드릴 턴(`targeted_single == true && !is_deep_drill`).

### 2.4 3종 프로바이더 강제 매핑 및 단일 쓰기 잠금

- **동일 `cwd` 직렬화**: `effective_permission.is_workspace_writable()`인 모든 세션·1:1 봇·그룹 룸 턴은 정규화된 `cwd` 키 기반의 `acquire_workspace_write_lease_cancellable(&cwd)`를 보유한다(대기 시 `"작업 폴더 대기 중…"` 진행 이벤트 송출, 취소 및 120초 타임아웃 지원, `Weak` 참조로 유휴 키 자동 회수).
- **Claude**: `--tools Read,Edit,Write,Glob,Grep,WebSearch,WebFetch --permission-mode dontAsk` + 정규화된 절대 경로(`//`) 범위 지정 `--allowedTools Read(//<canon_cwd>/**),Edit(//<canon_cwd>/**),Write(//<canon_cwd>/**),Glob(//<canon_cwd>/**),Grep(//<canon_cwd>/**),Read(//<canon_staged>/**),WebSearch,WebFetch` (`Bash` 미허용, `--permission-mode acceptEdits`/`auto` 미사용, 무제한 `Read` 미허용). `NoTools` 첨부 시에도 `Read(//<canon_dir>/**)`로 경로를 한정한다.
- **Codex**: `--search exec ... -c sandbox_mode="workspace-write" -c approval_policy="never" -c sandbox_workspace_write.network_access=false` (네이티브 Responses `web_search`만 허용, 셸 네트워크 이그레스 차단).
- **AGY ACP**: `--sandbox` 유지, `permission_outcome_for_policy_with_context`에서 `rawInput` 전 키(`from`/`to`/`source`/`destination`/`uri` 포함)의 경로를 정규화하고, 댕글링 심볼릭 링크를 만나면 즉시 거부(fail-closed)하며 `cwd` 내부만 허용(`execute` 및 빈 경로 `read`/`search` 거부), 읽기 전용 `fetch`/`web`/`think`와 첨부 디렉터리(`readable_dirs`) 읽기 허용.
- **재개 바인딩 해시(`af-resume-binding/2`)**: `write_mode`, `attachments_dir`, `afdesk_ro_enabled`를 해시에 포함해 권한·첨부·MCP 구성이 바뀌면 기존 CLI 세션을 재사용하지 않고 안전하게 재시드한다.

---

## 3. 대안 및 영향 비교

| 대안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **전역 읽기 전용 유지** | `server-rs` | 파일 변경 사고 표면 최소 | `UI 디자인`·`코딩` 봇이 실제 결과물 파일을 생성·수정하지 못함 |
| **채택: B+ 범위 지정 쓰기 (`BotWriteMode` + 형제 작업 공간 + `cwd` 잠금)** | `af-desk-db`, `af-desk-server`, GPUI, Web | 사용자 의도대로 지정 폴더만 수정하면서 원장(`$DATA_DIR`)·셸·외부 경로 차단 유지 | 프로바이더별 플래그·ACP 경로 검사 및 바인딩 해시 유지보수 필요 |
| **봇에 세션과 동일한 `FullBypass`/`Bash` 개방** | `af-desk-server` | 구현 단순 | 루틴·그룹 룸·미바인딩 봇이 임의 명령 및 사용자 저장소 외부 경로를 변경할 위험 |

---

## 4. 검증 및 Unship 경계

- **분류**: **Class A 영구 코어** (`ADR-0002 §2.3`). 권한 정책·작업 공간 격리·단일 쓰기 잠금·재개 바인딩 해시는 모델이 진화해도 걷어내지 않는다.
- **자동 검증**: `af-desk-db` `bot_write_mode` 테스트, `providers::tests::resolved_permission_for_bot_turn_enforces_fail_closed_b_plus_matrix`, `workspace_isolation::tests::*`, `agy_acp::tests::bot_workspace_write_enforces_cwd_containment_and_web_links_while_blocking_execute`, `tests/provider_conformance.rs`, `tests/bot_resume_reseed_e2e.rs`.
