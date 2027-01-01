# ADR-0024: 범위 지정 봇 작업 폴더 쓰기(B+ 계획) 및 격리 작업 공간 경계

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05 (2026-12-08 개정: 저장소 트리 `cwd`의 봇 쓰기를 닫음, §2.5 · 2026-12-28 부분 개정: 비-Git 프로젝트 연결 폴더의 봇 쓰기를 닫고 격리 출처를 강제, P0-00a)
- **적용 범위**: `server-rs` (`af-desk-db`, `af-desk-server`), Mac GPUI (`desk-protocol`, `desk-gpui`), Web (`app/apps/web`, `app/packages/contracts`)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0012`](0012-unified-agent-instructions-and-workspace-permission-defaults.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0033`](0033-agent-shapes-measurement-first-adoption.md)

**결정 한 줄:** 봇의 파일 수정 권한은 기본 닫힘(`read_only`)과 작업 폴더 한정 쓰기(`workspace_write`) 2단계(`BotWriteMode`)로만 노출하고, 실제 쓰기 허용 여부와 작업 디렉터리 격리·단일 쓰기 잠금은 `server-rs` Class A 코어(`ResolvedPermission::for_bot_turn`, `workspace_isolation`)가 결정적으로 강제한다. `cwd`가 저장소 트리이거나 프로젝트에 연결된 비-Git 폴더이거나 서버가 배정한 격리 공간임이 확인되지 않은 턴에는 `workspace_write` 봇에도 쓰기를 주지 않는다(`resolve_bot_turn_permission`, 2026-12-08 · 2026-12-28 개정, §2.5).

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
| 바인딩된 1:1 봇 | 명시적으로 바인딩된 `project_id` 디렉터리. 이 디렉터리가 저장소 트리이면 턴은 쓰기를 받지 않는다(2026-12-08 개정, §2.5) | `true` |
| 미바인딩 1:1 봇 | `<data_dir_name>-workspaces/bots/<bot_id>/` (최근 프로젝트 암묵 폴백 제거, 준비 실패 시 fail-closed) | `false` |
| 그룹 룸 턴 | 항상 `<data_dir_name>-workspaces/rooms/<room_id>/` (사용자 Git 저장소 미접근) | `false` |
| 프로젝트 없는 스크래치 세션 | `<data_dir_name>-workspaces/scratch/<session_id>/` (`"."`, `$HOME`, `/` 금지) | `false` |
| Claude `afdesk_ro` 임시 MCP 설정 | `$TMPDIR/afdesk-mcp` (`0700`, `$DATA_DIR/tmp` 미사용) | — |
| `BotWorkspaceWrite` 턴 첨부 전달 | `$TMPDIR/afdesk-turn-att-<id>/` (`0500` 디렉터리 / `0400` 읽기 전용 복사본, 턴 종료 시 RAII 자동 삭제, `$DATA_DIR/chat-attachments` 미전달) | — |

Batch 1에서는 실제 Git worktree 생성이 구현되기 전까지 새 세션 기본 작업 모드를 의도적으로 로컬 프로젝트 디렉터리(`repo_root`)로 고정하고 미구현 worktree 토글을 숨긴다(Batch 2에서 실제 worktree 생성과 함께 재개방).

(2026-12-08 개정) 위 표는 `cwd`를 어디로 잡는지만 정한다. 그 `cwd`에서 쓰기를 주는지는 `cwd` 종류가 따로 정한다(§2.5). 판정은 1:1 봇 턴, 그룹 룸 턴, 세션 `cwd`에서 도는 `@봇` 턴에 똑같이 적용한다. 격리 폴더라도 그 폴더에 `.agent-flow`가 있거나 그 폴더나 조상에 저장소 표지 `.git`이 있으면 턴은 쓰기를 받지 않는다. Batch 2의 worktree는 §2.5의 다시 여는 조건 1번이다.

### 2.3 컨텍스트별 결정적 권한 해석 (`ResolvedPermission::for_bot_turn`)

`BotWriteMode::WorkspaceWrite`가 설정된 봇이라도 다음 컨텍스트는 무조건 `TurnPermissionPolicy::ReadOnly`로 강제 하향(fail-closed)한다.

- **항상 `ReadOnly`**: `Routine`(예약 실행), `DeepDrillPass1`, `DeepDrillPass2`, `Subagent`, `Session`의 `plan_mode == true` 또는 세션 자체가 읽기 전용인 경우, `Room`의 비타깃 다중 홉(`targeted_single == false`) 또는 딥드릴.
- **`BotWorkspaceWrite` 허용**: `Direct` 1:1 대화, 쓰기 가능 세션의 `@봇` 핸드오프(`plan_mode == false`), 그룹 룸의 단일 타깃 비딥드릴 턴(`targeted_single == true && !is_deep_drill`). 세 경우 모두 `cwd` 종류가 서버가 해당 봇·방·세션에 배정한 실제 격리 공간(`Isolated`)일 때만이다. `RepoTree`, 비-Git 프로젝트 연결 폴더, 출처 미확인 또는 `Unverified`이면 `ReadOnly`로 내린다(2026-12-08 개정, 2026-12-28 P0-00a 부분 개정, §2.5).

### 2.4 프로바이더 강제 매핑 및 단일 쓰기 잠금

- **동일 `cwd` 직렬화**: `effective_permission.is_workspace_writable()`인 모든 세션·1:1 봇·그룹 룸 턴은 정규화된 `cwd` 키 기반의 `acquire_workspace_write_lease_with_state(&cwd, ..., heartbeat_interval, ...)`를 보유한다(일반 대기 시 `"작업 폴더 대기 중…"`, 앞 대화가 사용자 승인·질문 대기 중일 때는 `"앞 대화의 승인을 기다려요"` 진행 이벤트를 송출하고 `progress_heartbeat_interval`(기본 5초)마다 `heartbeat: true`로 재송출한다. 취소 및 120초 타임아웃을 지원하고 자리 주인이 승인이나 질문의 답을 기다리는 시간은 120초에서 제외하며, `Weak` 참조로 유휴 키를 자동 회수한다).
- **Claude**: `--tools Read,Edit,Write,Glob,Grep,WebSearch,WebFetch --permission-mode dontAsk` + 정규화된 절대 경로(`//`) 범위 지정 `--allowedTools Read(//<canon_cwd>/**),Edit(//<canon_cwd>/**),Write(//<canon_cwd>/**),Glob(//<canon_cwd>/**),Grep(//<canon_cwd>/**),Read(//<canon_staged>/**),WebSearch,WebFetch` (`Bash` 미허용, `--permission-mode acceptEdits`/`auto` 미사용, 무제한 `Read` 미허용). `--disallowedTools`로 `cwd` 아래 모든 깊이의 `.git`·`.agent-flow` 쓰기를 거부한다(`#606`). `NoTools` 첨부 시에도 `Read(//<canon_dir>/**)`로 경로를 한정한다. 이 쓰기 인자는 유효 권한이 `BotWorkspaceWrite`인 턴에만 붙는다. 저장소 트리 `cwd`의 턴은 읽기 전용 권한으로 내려가 이 인자를 받지 않는다(2026-12-08 개정, §2.5).
- **Codex**: `--search exec ... -c sandbox_mode="workspace-write" -c approval_policy="never" -c sandbox_workspace_write.network_access=false` (네이티브 Responses `web_search`만 허용, 셸 네트워크 이그레스 차단). 이 인자도 유효 권한이 `BotWorkspaceWrite`인 턴에만 붙는다. 저장소 트리 `cwd`의 턴은 받지 않는다(2026-12-08 개정, §2.5).
- **AGY ACP**: `--sandbox` 유지, `permission_outcome_for_policy_with_context`에서 `rawInput` 전 키(`from`/`to`/`source`/`destination`/`uri` 포함)의 경로를 정규화하고, 댕글링 심볼릭 링크를 만나면 즉시 거부(fail-closed)하며 `cwd` 내부만 허용(`execute` 및 빈 경로 `read`/`search` 거부), 읽기 전용 `fetch`/`web`/`think`와 첨부 디렉터리(`readable_dirs`) 읽기 허용. 편집 종류(`edit`·`write`·`delete`·`move`) 호출은 대상 경로의 구성 요소에 `.git`이나 `.agent-flow`가 있으면 `cwd` 안이어도 거부한다. 저장소 트리 `cwd`의 AGY 봇 턴은 macOS 샌드박스 안에서 읽기 전용으로 돌고, 샌드박스를 쓸 수 없으면 `capability_unavailable`(`providers.agy_read_only`)로 거절한다(§2.5).
- **재개 바인딩 해시(`af-resume-binding/2`)**: `write_mode`, `attachments_dir`, `afdesk_ro_enabled`를 해시에 포함해 권한·첨부·MCP 구성이 바뀌면 기존 CLI 세션을 재사용하지 않고 안전하게 재시드한다. `permission` 필드에는 `cwd` 종류까지 넣어 계산한 유효 권한이 들어간다. 그래서 같은 `workspace_write` 봇이라도 `cwd` 종류가 `Isolated`일 때와 `RepoTree`·`Unverified`일 때 해시가 다르다. 이 차이는 재개를 쓰는 AGY에서만 재시드로 이어진다(§2.5).
- **Grok(2027-01-01, `#4946` · `#5020`)**: ACP로 실행한다. 내려간 턴은 셸·편집·MCP·웹을 `--deny`로 막고 하위 에이전트를 끈다. ACP에서는 CLI가 `--tools`와 `--disallowed-tools`를 무시하므로 쓰지 않는다. 쓰기 턴(`BotWorkspaceWrite`)은 `--permission-mode default`에 셸·MCP 거부, 하위 에이전트 끄기, `cwd` 기준 `.git`·`.agent-flow` `Edit`·`Write`·`Delete` `--deny` 규칙을 더한다. 편집 요청은 `asks_user`와 무관하게 AGY ACP와 같은 판정 함수(`server_outcome(BotWorkspaceWrite, params)`)로 답해 `cwd` 안만 허용하고 `.git`·`.agent-flow`는 거부한다. 운영체제 샌드박스는 일반 세션에서 작업 폴더, 그 저장소의 `.git`, 임시 폴더, Grok 홈으로 쓰기를 제한하고, `BotWorkspaceWrite` 턴에서는 저장소 `.git` 디렉터리를 쓰기 허용 목록에서 제외한다. macOS `sandbox-exec` 프로필은 `cwd`와 임시 쓰기 경로(`/tmp`·`/var/tmp`·`TMPDIR` 등) 아래 모든 깊이의 `.git`·`.agent-flow`(대소문자 무시) 쓰기를 차단하며, `cwd` 엄격 경로 확인 실패·승인 질문 훅 누락·macOS `sandbox-exec` 미래핑·SBPL 표현 불가 문자 시 프로세스를 띄우지 않고 `capability_unavailable`로 거절한다. 리눅스는 CLI의 `--sandbox workspace`를 유지하며 그 자체의 `.git`·`.agent-flow` 차단 여부는 `[미확인]`이다.

### 2.5 저장소 트리 `cwd`의 쓰기 닫음 (2026-12-08 개정)

§2.2~§2.4가 연 쓰기는 `cwd` 종류가 `Isolated`일 때만 적용한다. `cwd`가 저장소 트리이거나 종류를 확인하지 못하면 봇 턴은 읽기 전용으로 돈다. AGY는 읽기 전용 샌드박스를 쓸 수 없으면 거절한다. 결정의 근거와 견준 대안은 [`ADR-0033`](0033-agent-shapes-measurement-first-adoption.md) §5의 H4(`:447`)와 H5(`:486`)에 있다. AGY 거절은 H4의 후속 결정(`:476`)이다. 후속 의무는 같은 문서 §5.6의 H5 (가)(`:527-534`)와 H4 (나)(`:536-550`)다. 이 절은 그 결정을 구현한 코드가 하는 일을 적는다. 코드 자리는 심볼 이름으로 적는다. 크레이트를 따로 적지 않은 경로는 `server-rs/crates/af-desk-server/src/` 아래다.

- **2026-12-28 부분 개정 (P0-00a: 비-Git 프로젝트 연결 폴더 쓰기 차단):** `Isolated → BotWorkspaceWrite`는 해당 봇·방·세션에 서버가 직접 배정한 격리 작업 공간(`BotCwdProvenance::Isolated`)으로 검증된 경우에만 적용한다. `RepoTree` 판정을 먼저 유지한 뒤, 프로젝트에 연결된 폴더와 그 하위 경로(`BotCwdProvenance::ProjectBound`), 출처 미확인(`BotCwdProvenance::Unknown`), 경로 불일치·심볼릭 링크·실행 직전 사라지거나 변조된 경로는 모두 `BotCwdKind::Unverified`로 분류한다. 기존 봇의 저장된 `writeMode=workspace_write`와 `BotWriteScopeReason::WorkspaceUnverified` 응답 형식은 바꾸지 않으며, 비-Git 프로젝트 폴더에서는 첫 호출부터 `ResolvedPermission::for_bot`으로 낮춘다(읽기 전용 잠금이 필요한 프로바이더는 그 표지가 닫혀 있으면 실행 전 거절). 1:1 대화(`planned_turn_cwd`), 세션 `@봇`(`session_runner.rs` · `bot_shared.rs`), 그룹 룸(`room_runner.rs`), 실행 패스 재검증(`narrow_bot_cwd_kind`), `effectiveWriteScope.direct`/`answeredBy`가 같은 판정을 공유한다.

**`cwd` 종류.** `BotCwdKind`(`workspace_isolation.rs`)는 셋이다.

| 종류 | 조건 | 쓰기 가능 맥락(§2.3)의 턴 |
|---|---|---|
| `RepoTree` | `cwd`에 `.agent-flow` 항목이 있다. 또는 `cwd`나 그 조상 디렉터리의 `.git`이 저장소 표지다. 표지는 `HEAD` 파일이나 `objects` 디렉터리를 가진 디렉터리, 또는 `gitdir:`로 시작하는 8,192바이트 이하 파일이다(`has_git_worktree_marker`) | 읽기 전용. 샌드박스를 쓸 수 없는 AGY는 거절 |
| `Unverified` | 항목 확인이 "없음"이 아닌 오류로 끝났다. `.git` 이름의 항목이 있는데 위 표지가 아니다. 경로를 풀다가 오류가 났다. 실행하려는 `cwd`가 디렉터리가 아니다. 사전 검사에서 데이터 디렉터리를 알 수 없다. **(2026-12-28 P0-00a 개정)** 프로젝트에 연결된 비-Git 폴더와 그 하위 경로(`BotCwdProvenance::ProjectBound`), 출처 미확인(`BotCwdProvenance::Unknown`), 경로 불일치·심볼릭 링크·권한/소유자/소유권 기록(`.owner`) 검증 실패 경로다 | `RepoTree`와 같다 |
| `Isolated` | 위 어느 것도 아니고, **(2026-12-28 P0-00a 개정)** 서버가 해당 봇·방·세션에 직접 배정한 격리 작업 공간(`BotCwdProvenance::Isolated`)으로 검증된 경로다 | `BotWorkspaceWrite` |

- `.agent-flow`는 `cwd` 자신에서만 찾고 `.git`은 `cwd`와 모든 조상에서 찾는다(`classify_cwd_path_with`). `cwd`의 하위 폴더는 보지 않는다.
- 조상을 모두 보므로 표지 하나가 넓게 닫는다. 격리 작업 공간은 `$DATA_DIR`의 부모 아래에 있다(`sibling_workspace_root`). 그 조상 가운데 하나에 저장소 표지가 있으면(예: 홈 디렉터리를 저장소로 쓰는 기기) 1:1 봇 폴더, 그룹 룸 폴더, 세션 스크래치 폴더가 모두 `RepoTree`가 된다. 닫히는 것은 격리 작업 공간의 턴과, 그 조상 아래에 `cwd`가 있는 턴이다. 그런 턴의 쓰기는 닫힌다. 바인딩한 폴더나 세션 `cwd`가 그 조상 밖에 있으면(예: 다른 볼륨의 프로젝트) 그 턴은 조상 판정에 걸리지 않는다. 이런 기기가 얼마나 있는지는 재지 않았다.
- 적힌 그대로의 경로와 심볼릭 링크를 푼 경로를 둘 다 판정한다. 한쪽이라도 `RepoTree`이면 `RepoTree`이고, 푼 경로를 얻지 못하면 `Unverified`다(`classify_cwd_markers`). 아직 만들지 않은 폴더는 존재하는 조상까지 풀어서 본다(`canonicalize_existing_prefix`).
- 요청 시점의 사전 검사는 계획된 `cwd`를 `classify_bot_cwd`로 본다(`precheck_cwd_kind`). 계획된 `cwd`는 1:1 턴이면 `planned_turn_cwd`, 그룹 룸 턴이면 `planned_room_workspace_dir`가 낸다. 이 검사는 `cwd`가 디렉터리인지 보지 않는다.
- 실행 시점에는 `classify_executed_cwd`를 쓴다. `cwd`가 디렉터리가 아니면 `Unverified`다. 1:1 턴, 예약 턴, 세션 `@봇` 턴, 그룹 룸 턴이 모두 이 함수를 부른다. 앞서 정한 종류와 다르면 `narrow_bot_cwd_kind`가 더 닫힌 쪽을 고른다.

**권한을 내리는 자리.** 봇 턴 권한은 `resolve_bot_turn_permission`(`providers/mod.rs`) 한 곳에서 정한다. §2.3의 계산 결과가 `BotWorkspaceWrite`인데 `cwd` 종류가 `Isolated`가 아니면 `ResolvedPermission::for_bot`의 권한으로 내린다. 봇을 `read_only`로 둔 것과 같은 권한이다. `cwd` 종류는 입력 구조체의 필수 필드라(`BotTurnPermissionInput`) 호출처가 빠뜨리면 컴파일되지 않는다. 내린 사유는 `repo_tree`나 `workspace_unverified`로 남고, 봇 응답의 `effectiveWriteScope.direct`가 `mode`·`reason`·`blockedBy`로 알린다(`bot_write_scope.rs`, `af-protocol` 크레이트의 `BotDirectWriteScope`).

여기서 "읽기 전용"은 정책 이름이다. 내려간 턴이 받는 도구는 봇의 도구 프로필을 따른다. `for_bot`은 `ReadOnlyExplorer` 프로필만 그대로 두고 나머지를 `NoTools`로 묶는다. 역할이 비었거나 `assistant`·`write_worker`인 봇의 프로필은 `NoTools`다(`tool_profile_for_bot`). 그런 Claude 봇의 내려간 턴은 첨부와 URL이 없으면 `--tools ""`를 받는다. 첨부가 있으면 `--tools`에 `Read`가, 프롬프트에 URL이 있으면 `WebFetch`가 더해진다. 이때 `Read` 허용 규칙은 첨부 폴더로 한정된다. 내려간 봇 턴에는 `--permission-mode`가 붙지 않으므로, 허용 규칙 밖의 `cwd` 파일 읽기를 CLI가 막는지는 `[미확인]`이다. Codex는 두 프로필 모두 읽기 전용 샌드박스로 돈다.

**Claude·Codex.** 두 어댑터는 유효 권한의 정책이 `BotWorkspaceWrite`일 때만 §2.4의 쓰기 인자를 만든다. 내려간 턴은 그 분기를 타지 않는다. 이 문서가 확인한 것은 Desk가 만드는 인자까지다. CLI가 읽기 전용을 실제로 집행하는지는 유료 호출 없이 시험할 수 없어 `[미확인]`이다.

**AGY 읽기 전용 샌드박스와 거절.** AGY CLI는 읽기 전용과 무인 권한을 스스로 집행하지 못한다(`AGY_READ_ONLY_UNAVAILABLE_MESSAGE`). 그래서 서버가 macOS 샌드박스로 감싸 돌리고, 감쌀 수 없으면 거절한다. 판정은 두 겹이고 같은 지원 상태를 읽는다.

1. 프로바이더 지원 검사(`read_only_lock_rejection`). 서술자의 `read_only`가 `Locked`이고 그 기능 표지가 `available`이 아니면, 읽기 전용·무인 권한의 턴을 `capability_unavailable`로 거절한다. `Locked`는 AGY뿐이고 Claude·Codex·Grok은 `Native`다. 표지는 `providers.agy_read_only`다. 소유자가 `providers.agyReadOnlySandbox`를 켜고(기본 꺼짐) macOS에 샌드박스 실행 도구가 있으면 `available`이다(`capability/misc.rs`의 `agy_pm_sandbox_capability_state_for`). 행을 찾지 못하면 `disabled`로 보고 거절한다(`lock_state_for_row`). 검사는 프로바이더 이름으로 분기하지 않는다. 내린 사유가 `repo_tree`이든 `workspace_unverified`이든 같은 저장소용 문구를 쓴다(`bot_turn_rejection_with_lock`).
2. AGY 전송의 검사(`run_agy_acp_turn`). 읽기 전용·무인 권한이면 명령을 샌드박스로 감싼다(`prepare_agy_pm_sandbox_command`). 감싸지 못하면 CLI를 띄우지 않고 같은 코드로 거절한다.

첫 겹은 요청 시점과 위임 대상 봇 확인(`gate_bot_turn`), 룸 대상 확인(`room_target_rejection`), 실행 준비(`resolve_with_spec`), 1:1 패스의 시작과 작업 폴더 재확인 뒤(`run_pass_output_with_evidence_and_overrides`), 그룹 룸 패스(`run_room_cli_pass`), 실행 직전(`try_launch_in`)에서 돈다. `cwd`가 `Isolated`인 `workspace_write` AGY 봇은 전과 같이 쓴다.

요청 시점의 검사는 `bot_provider_rejection_for_bot`이 한다. 사전 검사한 `cwd` 종류를 `gate_bot_turn`에 넘기고, 라우트는 그 결과로 HTTP 거절을 돌려준다. 1:1 메시지, 루틴 생성, 그룹 룸 라우트가 부른다. 예약 실행은 라우트를 거치지 않고 실행 준비 단계에서 같은 검사를 부른다(`schedule.rs`).

**AGY 보호 이름.** 보호 이름은 `.git`과 `.agent-flow`다(`BOT_PROTECTED_PATH_NAMES`). `BotWorkspaceWrite` 턴의 편집 종류 호출은 대상 경로를 `cwd` 기준 상대 경로로 놓고, 구성 요소 가운데 하나라도 보호 이름과 같으면(ASCII 대소문자 무시) 거부한다. 적힌 경로와 심볼릭 링크를 푼 경로 둘 다 본다(`path_has_protected_component`). 적힌 경로는 `.`과 `..`을 글자 수준에서 정리한 뒤에 본다(`lexically_normalized`). 디렉터리를 지우거나 옮기는 호출은 그 아래에 보호 이름이 있는지도 훑고, 있거나 확인할 수 없으면 거부한다(`#606`). AGY는 저장소 트리에서 쓰기를 받지 않으므로, 이 규칙이 막는 것은 격리 폴더 안에 생긴 중첩 저장소와 심볼릭 링크 우회다.

**재개 바인딩 해시.** `build_binding_hash_for_cli`가 같은 `resolve_bot_turn_permission`에 `cwd` 종류를 넣어 유효 권한을 얻고, 그 값이 해시의 `permission` 필드가 된다. `write_mode` 필드는 봇에 설정된 값 그대로다. `RepoTree`와 `Unverified`는 같은 권한으로 내려가므로 해시가 같다(`af-desk-server/tests/s8_bundle_4/bot_resume_reseed_e2e.rs`의 `repo_tree_demotion_changes_the_binding_hash_input`).

해시는 격리 봇 재개를 지원하는 프로바이더에서만 쓰인다. 그런 프로바이더는 AGY뿐이다(`af-policy/src/providers.rs`의 `supports_isolated_bot_resume`). 샌드박스를 켜지 않은 AGY의 내려간 턴은 재개 단계에 닿기 전에 거절된다. 샌드박스를 켜면 내려간 AGY 턴도 돌므로 이 필드가 재시드를 가른다. 해시를 보는 두 시험(위의 것과 `bot_chat_runner.rs`의 `repo_cwd_changes_the_resume_binding_hash_of_a_write_enabled_cli_bot`)은 Claude 입력으로 해시 함수를 직접 부른다. 운영 경로를 지나는 시험이 아니다.

**남은 차이.** 번호는 처음 적은 네 경우다. 2번과 4번은 닫혔고 1번과 3번은 일부 남았다. CLI 쪽 동작은 `[미확인]`이나 `[추정]`으로 표시했다.

1~3번의 원인은 종류 판정이 `cwd` 자신과 조상만 본다는 것이다. `cwd` 아래의 항목(하위 폴더, 심볼릭 링크)은 보지 않는다.

1. **격리 폴더 안의 중첩 저장소.** 격리 폴더 안에 `sub/.git`이 있어도 `cwd` 종류는 `Isolated`다. Claude는 거부 규칙으로(`claude_protected_name_deny_rules`, `#606`), AGY는 위의 보호 이름으로 막는다. Claude 매처의 대소문자 처리는 `[미확인]`이다. Codex에는 요청 시점 거부 수단이 없어 위험이 남는다(`CONTRACTS.md` §26.5).
2. **저장소가 아닌 프로젝트 폴더가 저장소들을 품은 경우.** **(2026-12-28 P0-00a 개정으로 해소)** 이전에는 프로젝트가 git 저장소가 아니어도 상위 폴더 판정이 `Isolated`여서 그 아래 저장소들의 작업 트리와 `.agent-flow/`에 쓰기가 열렸다. 2026-12-28 개정부터 비-Git 프로젝트 연결 폴더는 `BotCwdProvenance::ProjectBound`로 판정돼 `Unverified`로 닫힌다(읽기 전용, 샌드박스를 쓸 수 없는 AGY는 실행 전 거절).
3. **`Isolated` `cwd` 안에 저장소를 가리키는 심볼릭 링크가 있는 경우.** 판정은 `cwd` 자신의 링크만 푼다. Claude의 `Edit(//<canon_cwd>/**)` 규칙과 Codex의 샌드박스가 링크를 따라간 경로를 막는지는 `[미확인]`이다(ADR-0033 §5 H5도 두 CLI의 심볼릭 링크 처리를 미확인으로 둔다). Codex 봇이 턴 안에서 그런 링크를 만들 수 있다는 것은 `[추정]`이다. 그룹 룸 폴더는 그 룸의 봇들이 함께 쓴다. AGY는 대상 경로를 풀어 `cwd` 안인지 보므로(`path_is_within_root`) 이 경우에 해당하지 않는다.

4. **보호 이름을 품은 디렉터리의 삭제·이동.** **(`#606`으로 해소)** AGY가 `sub/.git`이 있는 `sub`를 통째로 지우거나 옮기는 호출도 거부한다. 승인과 실행 사이에 외부 프로세스가 보호 항목을 만드는 경합은 남는다.

**후속 작업.** `fix/adr-0033-wp6-followups`는 2026-12-09 `#606`으로 병합됐다. Claude 중첩 거부 규칙, AGY 디렉터리 삭제·이동 거부, `capabilities.readOnly` 값의 출처 통일을 담았다. Codex는 범위가 아니었다.

**다시 여는 조건.** 둘이다. 서로 다른 것을 연다. 1번은 남았고 2번은 충족됐다.

1. **격리 worktree.** `bot_worktrees`에 미러 기반 격리 worktree가 실제로 들어오면 그 worktree에 한해 봇 쓰기를 다시 연다(ADR-0033 §5 H4의 "다시 여는 조건", 이 문서 §2.2의 Batch 2). 지금 이 표에 행을 넣는 운영 코드는 없다. `INSERT`는 시험 한 곳(`af-desk-server/tests/gap_closure_integration.rs`)뿐이다. 지금 규칙에서는 worktree도 `gitdir:` 파일 때문에 `RepoTree`다. 다시 열려면 판정이 그 worktree를 가려내야 한다. 가려내는 방법은 그때의 구현 설계에서 정한다.
2. **`providers.agy_read_only` 잠금 해제 (충족).** 샌드박스를 켠 macOS에서는 표지가 `available`이 되고 전송도 읽기 전용을 집행한다(위 두 겹). 그래서 저장소 트리의 AGY 봇 턴이 거절되지 않고 읽기 전용으로 돈다. 쓰기가 열리는 것은 아니다. 다른 플랫폼이나 샌드박스를 끈 상태에서는 계속 거절한다.

---

## 3. 대안 및 영향 비교

| 대안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **전역 읽기 전용 유지** | `server-rs` | 파일 변경 사고 표면 최소 | `UI 디자인`·`코딩` 봇이 실제 결과물 파일을 생성·수정하지 못함 |
| **채택: B+ 범위 지정 쓰기 (`BotWriteMode` + 형제 작업 공간 + `cwd` 잠금)** | `af-desk-db`, `af-desk-server`, GPUI, Web | 사용자 의도대로 지정 폴더만 수정하면서 원장(`$DATA_DIR`)·셸·외부 경로 차단 유지 | 프로바이더별 플래그·ACP 경로 검사 및 바인딩 해시 유지보수 필요 |
| **봇에 세션과 동일한 `FullBypass`/`Bash` 개방** | `af-desk-server` | 구현 단순 | 루틴·그룹 룸·미바인딩 봇이 임의 명령 및 사용자 저장소 외부 경로를 변경할 위험 |

저장소 트리의 쓰기를 닫은 2026-12-08 개정의 대안 비교는 이 표에 옮기지 않았다. ADR-0033 §5 H4와 H5의 표에 있다.

---

## 4. 검증 및 Unship 경계

- **분류**: **Class A 영구 코어** (`ADR-0002 §2.3`). 권한 정책·작업 공간 격리·단일 쓰기 잠금·재개 바인딩 해시는 모델이 진화해도 걷어내지 않는다. 2026-12-08 개정의 `cwd` 종류 판정, 저장소 트리에서 권한을 내리는 규칙, AGY 보호 이름도 Class A이고 삭제 조건이 없다. 프로바이더 CLI가 같은 차단을 기본으로 제공하고 그 집행을 유료 호출 없이 확인할 수단이 생기면 ADR-0023 §2.3에 따라 집행을 CLI에 넘기되 거부 시험은 남긴다(ADR-0033 §4.3의 Class 문단, `:267`).
- **자동 검증**: `af-desk-db` `bot_write_mode` 테스트, `providers::tests::resolved_permission_for_bot_turn_enforces_fail_closed_b_plus_matrix`, `workspace_isolation::tests::*`, `agy_acp::tests::bot_workspace_write_enforces_cwd_containment_and_web_links_while_blocking_execute`, `tests/s8_bundle_4/provider_conformance.rs`, `tests/s8_bundle_4/bot_resume_reseed_e2e.rs`.
- **2026-12-08 개정의 자동 검증**: `workspace_isolation.rs`의 `classify_bot_cwd_*` 여덟과 `classify_executed_cwd_closes_on_missing_or_non_directory_cwd`, `providers/mod.rs`의 `resolved_permission_for_bot_turn_repo_tree_demotes_every_write_context_and_provider`와 `ensure_provider_supports_permission_follows_capability_row_state`, `agy_acp.rs`의 `bot_workspace_write_rejects_protected_names_in_every_path_form`과 `bot_workspace_write_protected_names_hold_for_canonical_absolute_targets`, `bot_chat_runner.rs`의 `repo_cwd_agy_write_bot_is_refused_at_resolve_and_at_pass_entry_without_spawning`과 `repo_cwd_changes_the_resume_binding_hash_of_a_write_enabled_cli_bot`, `room_runner.rs`의 `repo_cwd_room_pass_refuses_read_only_unsupported_provider`, `tests/s8_bundle_3/bot_write_scope_e2e.rs`, `tests/s8_bundle_1/agy_ro_failclosed_e2e.rs`의 `agy_write_bot_bound_to_a_repository_is_refused_with_repo_copy_and_zero_spawn`, `tests/s8_bundle_4/bot_resume_reseed_e2e.rs`의 `repo_tree_demotion_changes_the_binding_hash_input`. 이 시험들이 보는 것은 Desk 안의 판정과 Desk가 만든 인자다. 프로바이더 CLI의 집행은 보지 않는다. 해시를 보는 두 시험은 운영 경로가 아니라 해시 함수를 직접 본다(§2.5).

---

## 5. 개정 기록

- **2026-12-08 (저장소 트리 `cwd`의 쓰기 닫음):** §2.5를 새로 더했다. 고친 곳은 머리말의 날짜·관련 ADR·결정 한 줄, §2.2의 바인딩된 1:1 봇 행과 표 아래 문단, §2.3의 허용 목록, §2.4의 Claude·Codex·AGY·재개 바인딩 해시 줄, §3의 표 아래 문장, §4다. 이전 판은 바인딩된 프로젝트 디렉터리와 쓰기 가능한 세션의 `cwd`에서 세 프로바이더 모두에 쓰기를 열었다. 이 개정 뒤로 그 쓰기는 `cwd` 종류가 `Isolated`일 때만 남는다. 근거는 ADR-0033의 사람 결정 H4 (나)와 H5 (가), 그리고 H4의 후속 결정(AGY 거절)이다. 구현은 `design/SPEC/notes/adr-0033-implementation-plan.md`의 WP-6이고 이 개정문은 WP-7이다.
- **2026-12-28 (P0-00a: 비-Git 프로젝트 원본 쓰기 차단):** §2.3과 §2.5를 부분 개정해 `Isolated → BotWorkspaceWrite`를 서버가 배정한 실제 격리 작업 공간(`BotCwdProvenance::Isolated`)으로 제한하고, `.git`이 없어도 프로젝트에 연결된 폴더와 하위 경로(`ProjectBound`), 출처 미확인(`Unknown`), 심볼릭 링크 우회·경로 불일치·실행 시점 변조 경로를 `BotCwdKind::Unverified`로 강제했다. 기존 `BotWriteScopeReason` 열거값과 저장된 `writeMode` 설정은 유지한다. 근거는 [`ADR-0043`](0043-project-improvement-system.md) §1.2다.
- **2027-01-01 (현행 정리, 결정 변경 없음):** 줄 번호를 심볼 이름으로 바꾸고, 병합된 `#606`, AGY 읽기 전용 샌드박스, Grok 등록을 §2.4·§2.5에 반영했다.
- **2027-01-01 (`#4946`):** Grok 대화가 ACP로 바뀌어 §2.4의 Grok 줄을 고쳤다. 쓰기 턴의 셸·MCP·하위 에이전트를 막고 `.git`·`.agent-flow`를 보호해 남아 있던 차이를 없앴다.
