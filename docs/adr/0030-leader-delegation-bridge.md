# ADR-0030: 터미널 코디네이터 위임 브리지(`af-leader-mcp`) 및 Class A/B 경계

- **상태**: 폐기 / 선제 Unship (Unshipped; superseded by `afdesk_pm` contract, 2026-12-09)
- **날짜**: 2026-12-06 (2026-12-09 선제 Unship)
- **적용 범위**: `server-rs/crates/af-leader-mcp` (삭제됨), `server-rs/Cargo.toml`, `docs/adr/README.md`
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0016`](0016-pm-readonly-briefing-mcp-and-codemode-experiments.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md)

> **선제 Unship 기록 (2026-12-09, 소유자 승인 `HD-3 (가)` / `WP-S5a` / `ADR-0002 §2.3`):** Desk PM 세션 루프백 MCP `afdesk_pm` 5-도구 계약(`design/SPEC/CONTRACTS.md §18.4`) 확정 및 후속 서버 롤아웃에 맞춰, 소유자 승인으로 `server-rs/crates/af-leader-mcp` 크레이트와 관련 Gate G1 `leader_mcp` 항목을 워크스페이스에서 선제 제거(Unship)했다(`afdesk_pm` 서버 구현은 별도 후속 패키지에서 통합). 아래 본문은 당시 설계 및 검증 기록으로 보존한다.

**결정 한 줄:** 체크아웃 바깥에서 `Bash` 없이 동작하는 터미널 코디네이터를 위해 7개 동사(`bridge_worktree_create`, `bridge_worker_start`, `bridge_worker_prompt`, `bridge_worker_read`, `bridge_handover_write`, `bridge_pr_read`, `bridge_pr_merge`)만 여는 격리 Rust `stdio` MCP 서버(`af-leader-mcp`)를 추가하고, 1턴 스모크를 통과한 Claude 코디네이터부터 우선 지원한다. `agentFlow`(`af`)와 `design/SPEC/CONTRACTS.md`는 건드리지 않는다.

---

## 1. 배경 및 선결 스모크 결과

기존 `herdr` 터미널 코디네이터는 메인 체크아웃 `cwd`와 `Bash`/편집 도구를 그대로 지녔다. 옵션 A(`af` CLI)는 `Bash` 없이는 호출 불가이므로 기각하고, 옵션 B(`af-leader-mcp` `stdio` MCP 서버)를 채택했다. 비체크아웃 `cwd`(`/tmp/af-leader-smoke-cwd`) 1턴 스모크 결과는 다음과 같다.

- **Claude (`2.1.337`) — PASS:** `--tools Read,Grep,Glob --strict-mcp-config --mcp-config <0600> --allowedTools Read,Grep,Glob,mcp__... --permission-mode dontAsk`로 `Bash`/`Edit`/`Write` 제거 및 비체크아웃 읽기·MCP `tools/call` 통과.
- **Codex (`v0.174.0`) — BLOCKED:** `-s read-only -C <dir> -c features.shell_tool=false` 및 인라인 `-c mcp_servers...`로 `initialize`·`tools/list`는 동작했으나 계정 사용 한도(`2027-01-03`) 및 모델 제한으로 `tools/call` 실측 미완료.
- **`agy` (`1.5.25`) — FAIL:** `--mode plan --sandbox`에서도 `run_command`·`write_file`·`edit_file` 16개 도구가 유지·실행되었고, `--settings`는 `mcpServers`를 거부했으며, `AGY_HOME`은 무시됨(`agy mcp add`는 사용자 전역 설정을 건드리므로 즉시 제거 후 `agy mcp list`로 원상 확인).

---

## 2. Class A 영구 코어 vs Class B 삭제 가능 하네스

### 2.1 Class A (`server-rs/crates/af-leader-mcp`, 훅/트립와이어 0건)

1. **`bridge_worktree_create`**: `/tmp/af-*` 정준 경계, `..`·심볼릭 링크·메인 체크아웃 중첩 거부, `git`은 `GIT_OPTIONAL_LOCKS=0 -c core.fsmonitor=false -c core.hooksPath=/dev/null`로 실행.
2. **`bridge_worker_start`**: `/tmp/af-*` 내부 연결 워크트리(`git-dir != git-common-dir`, `git` 오류 시 fail-closed)만 허용하고 메인 체크아웃 자체·내부·정준 일치를 거부. 선택적 초기 프롬프트 지원.
3. **`bridge_worker_prompt`**: `bridge_worker_start`가 시작한 워커 또는 동일 `cwd` 검사를 통과하는 `herdr` 에이전트 패인에만 전송.
4. **`bridge_worker_read`**: 동일 패인 소유권 검사 후 상태·출력을 `af-redact`로 마스킹.
5. **`bridge_handover_write`**: `/tmp/af-handover` 아래 일반 파일에만 쓰기(`..`·심볼릭 링크 거부, `O_NOFOLLOW`, 쓰기 전 `af-redact` 마스킹).
6. **`bridge_pr_read`**: 비대화형 `gh`(`GH_PROMPT_DISABLED=1`, `GIT_TERMINAL_PROMPT=0`, null stdin), 크기 상한, `af-redact` 마스킹, `gh` 자격 증명 비노출.
7. **`bridge_pr_merge`**: 40-hex `approved_head_sha` 필수, `OPEN` 및 `headRefOid` 일치 확인 후 `gh pr merge --merge --match-head-commit <sha>` 실행(`--admin`·`--delete-branch` 금지).

모든 도구는 MCP `annotations`(`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`)를 선언하며 `.agent-flow/` 원장을 건드리지 않는다. 모든 하위 프로세스(`git`·`herdr`·`gh`)는 `env_clear()`와 도구별 최소 환경 변수 허용 목록으로 실행해 `GIT_*` 우회 변수 및 `GH_TOKEN`/`GITHUB_TOKEN` 등 호스트 자격 증명을 전달하지 않는다(`gh`는 OS 키체인 또는 `GH_CONFIG_DIR` 인증 사용).

### 2.2 Class B (프로바이더 실행 레시피 및 Unship 트리거)

- **Claude 코디네이터 우선 레시피:** 체크아웃 바깥 `cwd`에서 `0600` MCP 설정 파일과 함께 아래 명령으로 실행한다(`dontAsk`에서 비체크아웃 읽기를 위해 `Read,Grep,Glob`도 `--allowedTools`에 포함).
  ```sh
  claude --tools Read,Grep,Glob --strict-mcp-config --mcp-config /path/to/leader-mcp.json \
    --allowedTools Read,Grep,Glob,mcp__af_leader__* --permission-mode dontAsk
  ```
  - **첫 실행 신뢰 대화상자:** 대화형 `herdr agent start` 시 `Accessing workspace` 프롬프트(`agent_status: "blocked"`)가 뜨므로 코디네이터 폴더를 최초 1회 사전 신뢰(pre-trust)하거나 `-p` 모드를 사용한다.
- **Codex:** 설계(`-s read-only -C <dir> -a never -c features.shell_tool=false`, 도구 `annotations`)는 유지하되 계정 한도 해제 후 1턴 스모크를 통과하기 전까지 미지원·미검증 상태로 둔다.
- **`pJ`(`agy`) 규약 유지 및 잔존 위험:** `AGENTS.md` 규약으로만 운영하며 절대 도구 격리로 기술하지 않는다. 잔존 위험은 현 `agy` CLI가 도구 제거 플래그 및 세션 단위 격리 MCP를 제공하지 않는다는 점이다(제품 슬라이스 1 `leader-ro-pm`은 `agy acp` `permission_outcome`에서 쓰기/실행을 거절함).
- **Unship / 업그레이드 트리거:** (1) `herdr`가 범위 제한 코디네이터 RPC를 네이티브 제공하거나 모든 코디네이터가 `agentflow-desk` 세션으로 통합되면 `af-leader-mcp`와 레시피를 통째로 삭제한다. (2) `agy` 릴리스에 도구 제거 또는 세션 격리 MCP가 추가되면 1턴 스모크를 재실행한다.

---

## 3. 검증 근거

`server-rs/crates/af-leader-mcp/tests/leader_mcp_e2e.rs`의 T0 `stdio` E2E 시험(가짜 `herdr`·가짜 `gh`·임시 git 저장소)과 가드별 disable-to-fail 변이 증명으로 7개 동사 연속 흐름, 부정 보안 경계, `af-redact` 마스킹을 유료 모델 호출 0회로 검증한다.
