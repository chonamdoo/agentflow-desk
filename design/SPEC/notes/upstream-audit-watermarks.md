# 업스트림 감사 워터마크 및 TS 은퇴 틈 기록

- **기준 커밋 (`agentflow-desk` `origin/main`)**: `5f770b0fb` (2026-12-06)
- **정책 경계 (`ADR-0006 §1.1`, `ADR-0008 §4`, Rust 전용 제약)**:
  - 2026-12-06 감사는 **사용자 요청으로 수행한 일회성 감사**다. `docs/adr/0006-end-codeden-upstream-and-strangler-rust-api-migration.md:19`에서 종료한 `leonvanzyl/codeden` 정기 업스트림 추적·동기화를 재개하는 것이 아니다.
  - 기존 동결 문서(`design/SPEC/notes/codeden-upstream-issues-guard.md`, `app/UPSTREAM`)와 2026-12-01 고정 리비전 UX 비교 문서(`design/SPEC/notes/desktop-chat-ux-comparison.md`)는 수정하지 않고 그대로 둔다.
  - `docs/adr/0008-design-system-ssot-and-shared-components.md:105-107`에 따라 외부 참고 저장소 이름과 리비전은 설계·감사 노트에만 기록하며, 소스 코드·UI 문자열·테스트·HTML 산출물에는 남기지 않는다.
  - Rust 전용 개발 제약(2026-12-06)에 따라 TypeScript(`app/apps/runner`, `app/packages/providers`) 경로에서 확인된 잔여 항목은 TypeScript에서 수정하지 않고 TS 은퇴 틈으로만 기록한다.
- **표기 원칙**:
  - 모든 40자 커밋 SHA, 커밋 시각(UTC), PR/이슈 상태는 2026-12-06 읽기 전용 `gh api` 출력으로 확인했다.
  - 로컬 `file:line` 근거는 `origin/main` (`5f770b0fb`)에서 직접 읽어 확인했다.
  - 확인하지 못했거나 `gh api`에서 찾지 못한 항목은 해당 자리와 §3에 `[미확인]`으로 분리 표기했다.

---

## 1. 2026-12-06 일회성 업스트림 감사 워터마크

| 저장소 | 기본 브랜치 | 40자 커밋 SHA (단축) | 커밋 시각 (UTC) | 커밋 제목 | 병기 이슈·PR 컷오프 (`gh api` 확인) |
|---|---|---|---|---|---|
| `leonvanzyl/codeden` | `main` | `e386e20003f96274d8d3e007948b50f7b24f1bc4` (`e386e20`) | `2026-12-04T09:00:51Z` | `chore(release): 0.7.13` | 감사 메모 병기 `#705` `[미확인]`: `gh api repos/leonvanzyl/codeden/{issues,pulls}/705` 모두 `HTTP 404 Not Found`. 2026-12-06 조회 기준 최신 공개 이슈는 `#704` (`open`, `2026-12-04T10:07:15Z`, `"Containers are not deleted after agent sessions complete"`). |
| `pingdotgg/t3code` | `main` | `deb56a054c02aa9cffd3f5e0c5d6615fae2eb437` (`deb56a054c02`) | `2026-12-06T00:51:59Z` | `fix(client-runtime): a server update keeps its progress after its screen closes (#49662)` | PR `#49679` (`merged`, `2026-12-06T00:22:43Z`, merge commit `4be5c8b524c2df589c902dc870e5e66f1a6394fa`, `"fix(server): moving a thread outside git is refused instead of leaving its files behind"`). |
| `getpaseo/paseo` | `main` | `705d0e13fb58fd807941574aa3906618ebe83ed1` (`705d0e13fb58`) | `2026-12-06T00:12:55Z` | `Keep workspace status when the root agent's parent is on another host (#12166)` | PR `#12171` (`merged`, `2026-12-05T21:32:07Z`, merge commit `51f22b3d42103e0df69908a5b38da7dafee48389`, `"Reuse one worktree for the first-terminal browser checks"`). |
| `stablyai/orca` | `main` | `8bfea22ce0a9e5806c3f9de56bb38b16e9292912` (`8bfea22ce0a9`) | `2026-12-06T00:52:03Z` | `fix(gitlab): check the default-branch guard before closed-MR commit membership (#58079)` | — |
| `CopilotKit/OpenBot` | `main` | `6ada9238efea6035412602754fc49f25c95d469a` (`6ada9238efea`) | `2026-12-05T23:51:20Z` | `Bots take the newest item that has what the request names, name the newer ones passed over, and know the calendar says which meetings happened (#3038)` | — |

---

## 2. 2026-12-06 감사에서 확인된 TS 경로 잔여 항목 (TS 은퇴 틈)

`server-rs/`에는 `app/apps/runner` 참조가 없다(`git grep -n "app/apps/runner" server-rs/` 결과 0건). `deploy/vm/systemd/user/afdesk-runner.service:5,16`에 `ConditionPathExists=/opt/afdesk/app/apps/cli/dist/runner.js` 조건부 레거시 유닛이 남아 있으나 `app/apps/cli/` 소스는 `1c2b7368e`에서 제거되었다. 그 외 다른 경로가 여전히 `app/apps/runner`를 기동하는지는 **`[미확인]`**이다.

아래 3건은 TypeScript 경로(`app/packages/providers/`)에 남은 항목이며, TS에서 수정하지 않고 TS 은퇴 틈으로 추적한다.

| # | 업스트림 참조 (`gh api` 확인) | TS 경로 (`origin/main` `5f770b0fb`) | Rust 경로 (`origin/main` `5f770b0fb`) | 상태 |
|---|---|---|---|---|
| 1 | `pingdotgg/t3code` PR `#43087` (`merged`, `2026-11-26T15:42:39Z`, `"fix(server): Antigravity always identifies as T3 Code and refuses agy 1.5.0"`) | `app/packages/providers/src/agy/probe.ts:26,44-56`: `agyClientInfo`가 `version`이 없거나 `AGY_OPEN_CLIENT_INFO_MIN_VERSION`(`"1.5.1"`) 미만일 때 `clientInfo`로 `{ name: "zed", version: "0.0.0" }`을 보낸다. | `server-rs/crates/af-desk-server/src/agy_acp.rs:50-52,2946-2950`: 항상 자체 이름(`ACP_CLIENT_NAME = "agentflow-desk"`, `ACP_CLIENT_TITLE = "AgentFlow Desk"`, `ACP_CLIENT_VERSION = "0.7.14"`)을 전송한다. | TS 은퇴 틈 기록 (Rust 경로 정상) |
| 2 | `pingdotgg/t3code` PR `#45978` (`merged`, `2026-11-30T09:13:45Z`, `"fix(claude): keep the first answer above a late-read steer"`) | `app/packages/providers/src/claude/session.ts:290-300`: `steer()`가 `:298` `emitUserMessage(turnId, input)` 뒤 `:299` `this.prompts.push({ ...message, uuid })`를 호출한다. late-read steer가 잘못된 위치에 놓이는지 여부는 **`[미확인]`**이다. | Rust Claude 경로 동치성 **`[미확인]`**. | TS 은퇴 틈 기록 (`[미확인]`) |
| 3 | `getpaseo/paseo` PR `#11152` (`merged`, `2026-11-28T08:04:35Z`, `"fix(acp): wait for cancel settlement and retire hung ACP subprocesses"`) | `app/packages/providers/src/acp/session.ts:164-179`: `interrupt()`가 `:172`에서 `session/cancel`을 통지한 뒤 `:174-178` 타이머 만료 시 `this.mapper.endTurn({ type: "interrupted" })`로 턴을 로컬에서 닫고 기존 prompt를 정리하지 않는다. | `server-rs/crates/af-desk-server/src/agy_acp.rs:2347-2400`: `cancel_session`이 `:2364`에서 `session/cancel`을 통지한 뒤 `:2362-2396`의 `tokio::time::timeout(grace, ...)` 안에서 `prompt_id` 응답(`:2391-2393`)을 받을 때까지 대기한다. 취소·타임아웃 뒤에는 `:3155-3158`에서 `close_session`, `:3166`에서 `close_stdin`, `:3198-3208`에서 `reap_child_process_group(child_pgid, reap_grace)`와 `pgid_guard.disarm()`으로 하위 프로세스 그룹을 회수한다. | TS 은퇴 틈 기록 (Rust 경로: 유예 대기 및 프로세스 그룹 회수 확인) |

---

## 3. `[미확인]` 항목 및 확인 방법

1. **`leonvanzyl/codeden` `#705` 번호 실존 여부**: 2026-12-06 감사 메모에 `#705 / e386e20`으로 기록되었으나, `gh api repos/leonvanzyl/codeden/issues/705` 및 `pulls/705`가 모두 `HTTP 404 Not Found`를 반환했다(최신 공개 이슈 `#704`).
   - **확인 방법**: `gh api repos/leonvanzyl/codeden/issues?state=all&per_page=5&sort=created&direction=desc` 재조회 또는 감사 당시 원본 조회 로그 대조.
2. **`app/apps/runner`의 외부 기동 경로 존속 여부**: `server-rs/`에는 참조가 없고 `deploy/vm/systemd/user/afdesk-runner.service:5,16`은 제거된 `app/apps/cli/dist/runner.js` 조건부이나, 저장소 밖 운영 스크립트·배포 환경이 러너를 실행하는지는 확인하지 못했다.
   - **확인 방법**: 실제 배포 호스트와 외부 실행 스크립트 점검.
3. **`pingdotgg/t3code` PR `#45978`의 TS 결함 재현 및 Rust 경로 동치성**: `app/packages/providers/src/claude/session.ts:290-300` 코드 위치만 확인했고, late-read steer 위치 결함 실재 여부와 Rust Claude steer 처리 동치성은 확인하지 못했다.
   - **확인 방법**: `pingdotgg/t3code` PR `#45978` diff 확인 후 `server-rs/crates/af-desk-server/src/providers/claude.rs`와 `session_runner.rs`의 steer 처리 대조.
