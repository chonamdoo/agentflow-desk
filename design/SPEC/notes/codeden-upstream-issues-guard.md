# CodeDen Upstream 이슈·PR(`#552`–`#678`) 전수 확인 및 예방 가드 명세

- **최종 갱신일**: 2026-11-27
- **확인 워터마크 (Cutoff)**: `leonvanzyl/codeden` `main` @ `b0b2a5a8a5e938efe1675dad2889507155fc2b3a` (`0.7.10`, `2026-11-25T13:51:25Z`), **`#678`까지 이슈·PR 감사 완료**. 다음 감사 시작점은 **`#679`**. upstream `main` HEAD와 기존 열린 PR(`#596`, `#604`, `#645`, `#667`, `#668`, `#669`, `#670`, `#671`, `#672`, `#674`, `#675`, `#676`, `#677`, `#678`)의 `headRefOid`도 다시 확인한다. `[이슈 확인]`
- **포크 동기화 브랜치**: `swarm-upstream-677-676-6905e32f` (`app/UPSTREAM`: `upstream-commit: b0b2a5a8a5e938efe1675dad2889507155fc2b3a`, `upstream-unmerged`: `#576 @ef08d7b8` [closed upstream; superseded by `#592`], `#604 @9390a101`, `#676 @84cbe672`, `#677 @1b3421ff`; `#646`은 `#664` 병합 완료로 `upstream-unmerged`에서 제거)
- **대상 저장소**: `agentflow-desk` (설계 7판 최종본 기준), `agentFlow` (`feat/afdesk-m0-integrated`), CodeDen 포크(`app/`, M1–M5)
- **upstream 기준선**: `leonvanzyl/codeden` `main` @ `b0b2a5a8a5e938efe1675dad2889507155fc2b3a` (`0.7.10`, `2026-11-25T13:51:25Z`) `[이슈 확인]`
- **표기 원칙 (추론 금지)**:
  - `[이슈 확인]`: `gh issue view` / `gh api repos/leonvanzyl/codeden/...` 출력에서 직접 확인한 사실
  - `[PR diff 확인]`: `gh pr view` / `gh pr diff` 출력에서 직접 확인한 사실
  - `[원본 코드 확인(gh api @ 9115511)]`: `gh api repos/leonvanzyl/codeden/contents/<path>?ref=911551159b30ae44367c1cea5f2ba3fa9f755346`에서 직접 읽은 사실
  - `[코드 확인]`: 기존 감사본(§2.2)에 기록된 `agentFlow` `feat/afdesk-m0-integrated:crates/af-cli/src/tools.rs` 읽기 전용 감사 사실 (Track U 격리 규칙상 이번 갱신에서는 `agentFlow` 저장소에 재접근하지 않았음)
  - `[문서 확인]`: `design/DESIGN.md`, `design/SPEC/*.md`에서 직접 확인한 사실
  - `~/.claude*`, `~/.codex*`, `auth.json`, 토큰/비밀 파일은 일절 읽거나 접근하지 않았다.

---

## 0. 핵심 결론 (Executive Summary)

1. **Upstream 기준선 유지 (`911551159b`)**: `leonvanzyl/codeden` `main`은 여전히 `911551159b30ae44367c1cea5f2ba3fa9f755346`이며, `#548` 이후 병합된 PR이 없다(`[이슈 확인]` `gh api repos/leonvanzyl/codeden/git/ref/heads/main`, 2026-11-22 재확인). `#552`–`#607` 중 `#587`은 `CLOSED`(미병합, `#577`로 단일화)되었고 나머지 열린 PR은 모두 `OPEN`(`mergeCommit: null`) 상태다.
2. **수정 PR과 `af` 단일 코어 충돌 점검 결과**:
   - **그대로/핵심 채택 적합 (`M1`/`M5`)**: `#559`(macOS 로그인 셸 `PATH`·`knownLocations`·Cursor 가드), `#560`/`#597`(`electronDist`, M5 `C24`), `#578`(`runner-link.test.ts` macOS 타임아웃 수정), `#580`(비-Latin-1/한글/macOS `U+202F` 아티팩트 파일명 `Content-Disposition` UTF-8 서빙). `#576`(macOS 내장 터미널 `-l`)은 `M1 C6`의 워크트리 PTY 409 거절 가드 선행 순서를 유지하며 반영 완료.
   - **채택 + 필수 보강 (`af` 단일 코어 / 보안 / 수명주기 경계)**:
     - `#590`(`#588` 수정): 교체·무응답 runner 강제 회수로 중복 세션/Codex 스레드 락을 막아 `M1 C6`/`C11`에 유익하나, `C11` attach loop의 runner 재기동 과도기 `fast exit backs off` 오발동 차단과 `af scope exec` 부모 사망 정리·공백 경로(`M5 S32`) 검증이 필요하며, `m1/upstream-codeden-sync` R10 리뷰 잔여 경합(`killTree` 세대 검증·`ftruncateSync` 제거 및 `#604` `appendError` 전환 포함)은 별도 정리 대상으로 추적한다.
     - `#599` / PR `#604`(`9bc3d124`, 2026-11-22 이식 완료): 기존 임시 하트비트(`lastError` 기반)와 건별 `fsyncSync`(타임아웃 유발)를 제거하고, `#604`의 스트리밍 `item.delta` 배치 저널 쓰기(16건/128 KiB, write-after-deliver, `appendError`/`onPersistError` 복구 정지, `#590` `isLockHeld` 펜싱 결합)·루프 지연 진단·`responsive` 하트비트(5s/10s) 및 사이드바 경고·유계 SQL `sessionSnapshot`/`focused` 딥링크를 `m1/upstream-codeden-sync`에 통합 이식하고 계약/러너/서버/웹 단위 시험을 통과했다.
     - `#584`(`#561` 수정): R16은 `ensureLocated()`로 러너의 첫 세션과 모델 조회 전에 CLI 버전을 확인한다. 버전 확인은 세션 범위 밖에서 실행하고 `M1 C3`의 `tools.lock.json` 고정 경로와 `C6`의 워커 실행 훅을 유지한다.
     - `#572`(`@anthropic-ai/claude-agent-sdk` `0.3.330` & `CLAUDE_MIN_VERSION` `2.1.290`): API 400 오류 예방을 위해 `M1 S7`/`S15` 첫날 확인과 함께 Commit 1 SDK 상향을 검토하되, **Commit 2(`findOrStartRunner`의 `requiredSdkVersion`)는 `startRunnerProcess`가 살아 있는 구 runner를 끄지 않아 `#590`/`lock.ts`의 `probeRunner`와 충돌(`Another runner ... is already running`)하므로 그대로 쓰면 안 된다.** 또한 `claude/detect.ts`에서 `#584`와 충돌한다.
     - `#581`(`#570`), `#582`(`#569`), `#583`(`#568`), `#577`(`#574`, `#587`은 미병합 종료): 모두 CodeDen의 서버 DB/Factory/Orchestrator 전제로 쓰여 **`af` 단일 코어(`S-1`–`S-4`) 및 `M1`–`M3` 계약과 직접 충돌하는 부분**을 갖고 있다(`#581`은 동일 프로바이더 모델 변경·`af scope end --role` 누락, `#582`는 `enum` 생략·`FactoryService` 의존, `#583`은 `K27` 고정 `exec_args`·`update_project` 부재, `#577`은 `e51481ed`에서 활성 세션 409 거부를 추가했으나 여전히 `DELETE /api/projects/:id` 서버 DB 아카이브이므로 `af project remove` 필수). 각각 UI/인프라 조각만 선별 채택하고 `af` 경계에 맞춰 재구현해야 한다.
   - **고위험 보안 가드 & 보안 감시**:
     - **`#589` / PR `#591`**(`2864b02a`): Codex 승인 분류기가 `p.cwd`(명령 작업 디렉터리)를 `RiskContext.dir`로 넘기지 않아 하위 폴더 상대 경로(`../...`)를 세션 루트 기준으로 오판하던 결함을 해결. `m1/upstream-codeden-sync`에 C14 심볼릭 링크/경계 하드닝과 함께 반영·검증 완료(`packages/providers/src/codex/approvals.ts`, `test/codex-policy.test.ts` 9 passed).
     - **`#601` (신규 보안 이슈, 상세 비공개)**: 명령 위험 분류기(`command risk classifier`) 보안 결함 보고 요청. 상세가 공개될 때까지 `M1 C14`/`DESIGN.md §9.2 G2`(`af` 워커 기본 `supervised`) 감시 항목으로 추적한다.
   - **병합 대기 / M2–M3 연계 / 거부**: `#563`(및 대체된 `#553`)은 upstream 병합본 대기(`IMPLEMENTER-GUIDE.md §2.2`), `#595`·`#598`(PM/Orchestrator 쿼터 시 모델 전환·새 대화) 및 `#603`(동시 활성 세션 수 상한·대기열)은 각각 `M2 C16`/`M3 C21` 및 `M2 K14`/`C17`(`max_live_runs` in `af`)으로 구조 연계, `#552`/`#571`/`#573`/`#579`/`#593`은 Factory 비활성(`T9`)으로 거부, `#605`/`#606`은 Automations 비활성(`T9`)으로 현재 비노출(활성화 전 선결 가드 기록), `#567`/`#600`/PR `#607`(Claude in Chrome `[Browser Operator]`)은 자격 증명 분리 원칙(`DESIGN.md §9.3`)상 기본 거부, `#594`(Tailscale Serve HTTPS) 및 `#596`(프로젝트 그룹 공유 스킬·메모리)은 범위 밖/상태 격리 위반으로 보류·거부, `#602`(토큰 세이버 훅)는 Class B 선택 보조 백로그, `#575`(`.github/` 템플릿)는 제거 대상, `#585`/`#586`(OpenCode) 및 `#554`/`#562`/`#564`/`#566`은 M1–M6 범위 외다.
3. **2026-11-22 신규 확인 (`#591`–`#607`) 및 포크 반영 현황**:
   - **포크 반영 완료 (`m1/upstream-codeden-sync`)**: `#591`(`approvals.ts` + `codex-policy.test.ts`), `#592`(`apps/desktop/src/main/server-process.ts` + `packages/providers/src/util/login-shell-path.ts` interactive login shell `-i -l -c`), `#597`(`apps/desktop/scripts/package.mjs` Electron `dist`), **`#599` / PR `#604`**(스트리밍 저널 배치 + 루프 지연 진단 + `RunnerClient` `responsive` 5s/10s 하트비트 + 사이드바 경고 + 유계 SQL 스냅숏/`focused` 딥링크).
   - **M2 `C16`/`K14`/`C17` · M3 `C21` 연계**: `#595`·`#598`(역할 cgroup `af scope end --role`), `#603`(프로젝트별/전역 동시 실행 제한은 `af` 원장 게이트 `max_live_runs`로 구현).
   - **감시·비활성·거부**: `#601`(보안 분류기 감시), `#587`(`CLOSED`), `#593`·`#594`·`#596`·`#600`·`#602`·`#605`·`#606`·`#607`.

4. **R16 추가 감사 (`#608`–`#611`)**. `#580`은 파일명 관련 설명을 갱신했고, `#584`는 러너 첫 세션·모델 탐색 전 CLI 버전을 확인한다. `#581 @fec91328`, `#582 @5c68f2e4`, `#583 @126c255b`의 감사 기준을 갱신했다. `#608`·`#609`는 범위 밖이며, `#610`은 Class B로 M1 이후에 검토한다. `#611`은 R16에서 해결했다.

---

## 1. `#552`–`#611` 통합 추적 표

| 번호 | 구분 / 상태 | 최신 `headRefOid` | 변경 파일 / 내용 요약 | AgentFlow Desk 대상 마일스톤/패키지 | 판정 |
|---|---|---|---|---|---|
| `main` | 기준 커밋 (`#548`) | `911551159b30ae44367c1cea5f2ba3fa9f755346` | `[이슈 확인]` 2026-11-17T13:15:41Z 이후 추가 병합 없음 | 기준선 (`DESIGN.md` §3.7) | 기준선 유지 |
| `#552` | 열린 PR (`#551`) | `9b3b77e872a74bf6662fea2759029513bbe3b741` | `[PR diff 확인]` `apps/server/src/services/factory/{availability,ci-kick,integrator,late-start,rebase,recover,sessions,verify}.ts`, `test/factory-integrator-*.ts` (13개 파일) — Factory PR 에이전트 거부 처리 | M1 `C1` (`T9` Factory 끔) | **거부/범위 밖** (`FM-28`/`C6`/`C11`로 구조 대체) |
| `#553` | 열린 PR (`#550`) | `ef00aca6158be1c8dc3780c5bc446ea44605fd90` | `[PR diff 확인]` `packages/providers/src/policy/{inline-scripts,locations,remote-scripts,risk,start-process}.ts`, `test/risk-start-and-pops.test.ts` (9개 파일) — Windows Auto 분류기 | M1 `C14` (`#563`에 의해 대체) | **병합 대기** (`#563`으로 통합) |
| `#554` | 열린 이슈 | — | `[이슈 확인]` 로그인 기반 Gemini 이미지 생성 기능 요청 | M1–M6 범위 외 | **거부/범위 밖** |
| `#555` | 열린 이슈 | — | `[이슈 확인]` macOS Gatekeeper 차단(서명·공증 부재) | M5 `C26` (`DESIGN.md` §0.4) | **채택(M5)** (`C26`에 이미 반영) |
| `#556` | 열린 이슈 | — | `[이슈 확인]` macOS Dock 기동 시 CLI 미탐지 및 화면 불일치 (`#559`가 수정) | M1 `C1`/`C3`/`C6`/`E-6` | **채택(M1)** (`#559`로 대응) |
| `#557` | 열린 이슈 | — | `[이슈 확인]` Cursor 브라우저 로그인 반복 팝업 (`#559`가 수정) | M1 `C1` (`#559` 동반 유입) | **채택(M1)** (`#559`로 대응) |
| `#558` | 열린 이슈 | — | `[이슈 확인]` macOS `pnpm desktop:build` `"corrupted Electron dist"` 오류 (`#560`이 수정) | M5 `C24` (`S33`) | **채택(M5)** (`#560`으로 대응) |
| `#559` | 열린 PR (`#556`, `#557`) | `548a9970bf03acd61297797a04699370dc326c82` | `[PR diff 확인]` `packages/providers/src/util/{login-shell-path,known-locations,system-path}.ts`, `apps/{cli,desktop,runner,server}`, `cursor/*` 등 33개 파일 — 로그인 셸 `PATH`, `knownLocations`, `resolveTool`(`gh`), Cursor `authGuard` | M1 `C1`/`C3`/`C6`/`E-6` | **채택(M1)** (`app/UPSTREAM` 고정 유입) |
| `#560` | 열린 PR (`#558`) | `e902bc9c5a67bb34808cf02ca78d29da02ab68a3` | `[PR diff 확인]` `apps/desktop/scripts/package.mjs`, `changes/desktop-build-macos-electron-dist.md` — macOS `electronDist` 경로 | M5 `C24` (`S33`) | **채택(M5)** (`C24` 착수 전 유입) |
| `#561` | 열린 이슈 | — | `[이슈 확인]` `/usr/local/bin` 구버전 `claude`/`codex`가 `~/.local/bin` 신버전 가림 + 유료 13초 `auth status` 타임아웃 (`#584` 개설) | M1 `C1`/`C3`/`K12`/`K26` | **채택+보강 필요** (§2.1, §2.2) |
| `#562` | 열린 이슈 | — | `[이슈 확인]` Pi.dev 프로바이더 지원 요청 | M1–M6 범위 외 | **거부/범위 밖** |
| `#563` | 열린 PR (`#550`) | `48b99fc6556868c86df644f71bc7bfeeeaa7f13e` | `[PR diff 확인]` `packages/providers/src/policy/{inline-scripts,locations,remote-scripts,start-process}.ts`, `test/risk-pops-and-start.test.ts` (7개 파일) — `#553` 대체 Windows Auto 분류기 | M1 `C14` / 보조 분류기 | **병합 대기** (upstream `main` 병합본 대기) |
| `#564` | 열린 이슈 | — | `[이슈 확인]` 웹 UI 다국어 i18n(`pt-BR`) 제안 | M1–M6 핵심 안정화 후 | **거부/범위 밖** |
| `#565` | 열린 이슈 | — | `[이슈 확인]` 작업 완료 후 2.8 GB+ RAM · ~47% CPU 점유 지속 | M0(cgroup) + M1 `C4`/`C6`/`C11` + M1/M6 QA | **가드/회귀시험 추가** (§2.6) |
| `#566` | 열린 이슈 | — | `[이슈 확인]` Google Antigravity CLI (`agy`) 내장 프로바이더 요청 | M1–M4 범위 외 | **거부/범위 밖** |
| `#567` | 열린 이슈 | — | `[이슈 확인]` Claude in Chrome (`mcp__claude-in-chrome__*`) 노출 요청 | 자격 증명 분리 위반 (`DESIGN.md` §9.3) | **거부/범위 밖** (**기본 거부**) |
| `#568` | 열린 이슈 | — | `[이슈 확인]` 프로젝트 자율 수준 변경이 실행 중 세션에 미적용 + `autonomyMode` 충돌 (`#583` 개설) | M1 `C13`/`C14`, M2 `K27`/`C17` | **채택+보강 필요** (§2.5) |
| `#569` | 열린 이슈 | — | `[이슈 확인]` PM `start_session` `provider` 매개변수 허용 목록·설치 상태 누락 (`#582` 개설) | M2 `C16` | **채택+보강 필요** (§2.4) |
| `#570` | 열린 이슈 | — | `[이슈 확인]` 모델 연결 오류 시 PM/Orchestrator 모델 변경 불가 (`#581` 개설) | M2 `C16`/`C20`, M3 `C21`/`C22` | **채택+보강 필요** (§2.3) |
| `#571` | 열린 이슈 | — | `[이슈 확인]` Factory `tests` 체크 오탐 및 연속 실패 시 루프 일시정지 (`#579` 개설) | M1 `C1` (`T9` Factory 끔) | **거부/범위 밖** |
| `#572` | 열린 PR | `221c299b942cc01b53d6e21186a96a517cafc11e` | `[PR diff 확인]` `packages/providers/{package.json,src/claude/detect.ts,src/claude/sdk/install.ts}`, `pnpm-lock.yaml`, `apps/server/src/runner/{client,hub,transport-loopback}.ts`, `server.ts` — SDK `0.3.330`·`CLAUDE_MIN_VERSION` `2.1.290`·`requiredSdkVersion` | M1 `C1`/`C6`(`S7`/`S15`), M5 `C28` | **채택+보강 필요** (§2.11: Commit 2 재시작 결함 제거 + `S7`/`S15` 재검증 필수) |
| `#573` | 열린 이슈 | — | `[이슈 확인]` Giga-Factory (다중 프로젝트 Factory 관리/뷰) 요청 | M1 `C1` (Factory 끔) / M3 `C21`–`C22` 대체 | **거부/범위 밖** |
| `#574` | 열린 이슈 | — | `[이슈 확인]` 프로젝트 목록에서 닫기/아카이브 UI 없음 (`#577`/`#587` 개설) | M1 `C7`/`C13`/`K12` | **채택+보강 필요** (§2.12: `af project remove`로만 구현) |
| `#575` | 열린 PR | `93b98696afee66e83b22773aa41bb9588294fa20` | `[PR diff 확인]` `.github/ISSUE_TEMPLATE/{bug_report,config,feature_request}.yml`, `docs/troubleshooting.md` | M1 `C1` (`.github/` 정리 대상) | **거부/범위 밖** |
| `#576` | 열린 PR | `ef08d7b842560baf509bb434e02de958079f8307` | `[PR diff 확인]` `packages/providers/src/util/shell-command.ts` (`defaultShellArgs`), `apps/runner/src/pty/terminal-host.ts`, `test/shell-command.test.ts` (6개 파일) — macOS 기본 PTY 로그인 셸(`-l`) | M1 Track D / `C6`, M4 `K18`, M5 `C24` | **채택(M1)** (`C6` worktree 409 가드 선행 순서 유지하며 반영 완료) |
| `#577` | 열린 PR (`#574`) | `e51481eda83a9d8418fc6f851e6df38f6c9bc945` | `[PR diff 확인]` `apps/server/src/services/projects/project-service.ts`, `sessions/{conflicts,worktree-cleanup}.ts`, `packages/contracts/src/entities/session.ts`(`ACTIVE_SESSION_STATUSES` 409 거절 추가), 웹 사이드바 아카이브 UI 등 19개 파일 | M1 `C7`/`C13`/`K12` | **채택+보강 필요** (§2.12: `DELETE /api/projects/:id` 거부, UI 패턴만 `af project remove`에 활용) |
| `#578` | 열린 PR | `b46192e5fed24ed0131fef8a78fc8f5e962d17f5` | `[PR diff 확인]` `apps/runner/test/runner-link.test.ts` (`socket.resume()`, 4줄 추가) — macOS 업그레이드 중단 테스트 타임아웃 수정 | M1 `C1` / macOS `pnpm test` | **채택(M1)** (반영 완료) |
| `#579` | 열린 PR (`#571`) | `40c476310f524647c628058f588ff3501b3fd150` | `[PR diff 확인]` `apps/server/src/services/factory/{policy.ts,test-files.ts}`, `test/factory-test-files.test.ts`, `changes/` (4개 파일) — Factory 테스트 파일 패턴 확장 | M1 `C1` (`T9` Factory 끔) | **거부/범위 밖** |
| `#580` | 열린 PR (`#68`) | `c71d3fe3bf543e284c451557411dd3659775ae41` | `[PR diff 확인]` `apps/server/src/routes/{content-disposition.ts,system.ts}`, `test/content-disposition.test.ts` (4개 파일) — 비-Latin-1 파일명 RFC 8187 `filename*` | M1 `C1`/`C13` | **채택(M1)** (한글·macOS `U+202F` 스크린샷 서빙 필수) |
| `#581` | 열린 PR (`#570`) | `fec913283a651c78dc871c553146ef07f8a02a1a` | `[PR diff 확인]` `apps/server/src/routes/api.ts`, `services/orchestration/role-sessions.ts`, `services/sessions/session-service.ts`, `apps/web/src/components/{composer,orchestration,settings,shell}/*` 등 17개 파일 — 설정 변경 시 역할 세션 은퇴 | M2 `C16`/`C20`, M3 `C21`/`C22` | **채택+보강 필요** (§2.3: 동일 프로바이더 모델 변경·`af scope end`·`starting` 고착 보강 필수) |
| `#582` | 열린 PR (`#569`) | `5c68f2e4a0efef00c093778437e9f1210d046944` | `[PR diff 확인]` `apps/server/src/mcp/{define,endpoint,registry}.ts`, `tools/{orchestrator/projects,pm/sessions,shared/provider-choices}.ts`, `services/factory/*` 등 13개 파일 — `describeInput`으로 loaded provider 나열 | M2 `C16` | **채택+보강 필요** (§2.4: `describeInput`만 채택, `z.enum` + `tools.lock.json` 필수, `FactoryService` 제거) |
| `#583` | 열린 PR (`#568`) | `126c255b709645a3e7a023929859459c945f9d69` | `[PR diff 확인]` `apps/server/src/mcp/tools/orchestrator/projects.ts`, `apps/web/src/{components/project/project-settings.tsx,lib/project-permissions.ts}`, `packages/providers/test/risk.test.ts`, `docs/*` (11개 파일) | M1 `C13`/`C14`, M2 `K27`/`C17` | **채택+보강 필요** (§2.5: `risk.test.ts` 채택, UI 안내를 `K27` 고정 `exec_args` 규약으로 재작성) |
| `#584` | 열린 PR (`#561`) | `c6f54c39e1c4eae70ef5ab7ee2b8d9f060b72cae` | `[PR diff 확인]` `packages/providers/src/{util/{locate,detect-exe},claude/detect,codex/detect,gemini/*,opencode/detect}.ts`, `apps/server/src/services/setup/*`, 테스트 (15개 파일) — `minVersion` 우선 탐색 및 조기 `version_unsupported` 반환 | M1 `C1`/`C3`/`K12`/`K26` | **R16 반영** (§2.1, §2.2: `tools.lock.json` 고정·runner `quickLocate` 틈 차단) |
| `#585` | 열린 이슈 | — | `[이슈 확인]` OpenCode 커스텀 `9Router` 모델 `"Model unavailable"` 및 접두사 없는 모델 ID 오작동 (`#586` 개설) | M1–M6 범위 외 (`opencode` 미사용) | **거부/범위 밖** |
| `#586` | 열린 PR (`#585`) | `85a93d144c67e11cd53f400e745f3e535cda3484` | `[PR diff 확인]` `packages/providers/src/opencode/{adapter,config,errors}.ts`, `test/opencode-*.test.ts` (7개 파일) | M1–M6 범위 외 (`M2 C17` 교훈만 참고) | **거부/범위 밖** |
| `#587` | **닫힌 PR** (`#574`, 미병합) | `246b69fedab9905c0a723ab3f98f4ec2ad68cc1a` | `[이슈 확인]` `#577` 초기 커밋 중복 PR로 `CLOSED` 처리됨(`#577`이 `e51481ed`로 승계) | M1 `C7`/`C13`/`K12` | **`CLOSED` (`#577`로 일원화)** |
| `#588` | 열린 이슈 | — | `[이슈 확인]` 앱 재기동 후 구 Runner 프로세스 잔존·중복 세션 기동·Codex 스레드 락 충돌 (`#590` 개설) | M1 `C6`/`C11`, M4 `K18`, M5 `C24` | **채택+보강 필요** (§2.7) |
| `#589` | 열린 이슈 (`bug`, `security`) | PR `#591` @ `2864b02a` | `[이슈 확인]` Codex 승인 분류기가 상대 경로를 명령 `cwd`(`p.cwd`) 대신 세션 워크트리 루트 기준으로 해석 (`approvals.ts`, `session.ts`) | M1 Track D / `C14`, M2 `K27`/`C17` (`DESIGN.md` §9.2 `G2`) | **채택(M1)** (§2.8/§2.13, PR `#591` 및 C14 하드닝으로 해결 완료) |
| `#590` | 열린 PR (`#588`) | `97593f948711e810021a3ed2b5a65031c941c2da` | `[PR diff 확인]` `apps/runner/src/{lock,runner,main,control,process/tree}.ts`, `test/runner-takeover.test.ts`, `docs/DESIGN.md`, `changes/` (8개 파일) — 락 교체 감지 자진 종료, 무응답 락 소유자 tree kill, `close()` 10s·signal 60s 마감 | M1 `C6`/`C11`, M4 `K18`, M5 `C24` | **채택+보강 필요** (§2.7) |
| `#591` | 열린 PR (`#589`) | `2864b02a78cacd608f0249d17afde2ceac4c6c4d` | `[PR diff 확인]` `packages/providers/src/codex/approvals.ts`, `test/codex-policy.test.ts` — 명령 `cwd` 기준 상대 경로 해석 및 워크트리 상위 이탈 차단 | M1 Track D / `C14` (`G2`) | **채택(M1)** (§2.13, 반영 완료) |
| `#592` | 열린 PR | `0c7d11b20ab908379bc92e4b32e58bdbdecdc486` | `[PR diff 확인]` `apps/desktop/src/main/server-process.ts`, `test/server-process.test.ts` — macOS 로그인 셸 `PATH` 비파괴적 상속 | M1 Track D / `C6` (`E-6`) | **채택(M1)** (§2.14, 반영 완료) |
| `#593` | 열린 이슈 | — | `[이슈 확인]` Factory PM hold 도구 및 stop 누적 auto-pause 차단 요청 | M1 `C1` (`T9` Factory 끔) | **거부/범위 밖** (§3) |
| `#594` | 열린 PR | `fbf0c9b3df5916bf92d9c6768beaf513c38312b7` | `[PR diff 확인]` Tailscale Serve HTTPS 프록시 멀티 오리진 지원 | M1–M5 범위 외 | **보류/거부** (§3) |
| `#595` | 열린 이슈 | — | `[이슈 확인]` 쿼터/비용 한도 도달 시 PM / Orchestrator 모델 전환 | M2 `C16` / M3 `C21` | **채택+보강 필요** (§2.17) |
| `#596` | 열린 PR | `70fc3b02f0af208769cddd9a4c544fdb67d48587` | `[PR diff 확인]` 프로젝트 그룹 공유 스킬·공유 메모리(84개 파일, `+7241/-19`, SQLite 스키마 포함) | M1–M4 범위 외 | **거부/범위 밖** (§3, 프로젝트 상태 격리 원칙·`S-1`–`S-4` 위반) |
| `#597` | 열린 PR (`#558`) | `9aa5210719e7f3e91d1d5a4b58aad80a17e5ed01` | `[PR diff 확인]` `apps/desktop/scripts/package.mjs` — macOS `electronDist` 패키징 경로 수정 | M1 Track D / M5 `C24` | **채택(M1/M5)** (§2.15, 반영 완료) |
| `#598` | 열린 이슈 | — | `[이슈 확인]` PM / Orchestrator 새 대화 시작 ("Start fresh") | M2 `C16` / M3 `C21` | **채택+보강 필요** (§2.17) |
| `#599` | 열린 이슈 (`bug`, `performance`) | PR `#604` @ `9bc3d124` | `[이슈 확인]` 7개 동시 스트리밍 중 macOS 데스크톱 프리즈·attached runner 단일 코어 100% CPU 점유 (`#604` 개설) | M1 (`runner`/`server`/`web`/`contracts`) | **채택(M1)** (§2.16, PR `#604` 이식 완료) |
| `#600` | 열린 이슈 (`enhancement`, `security`) | PR `#607` @ `89a3d0ef` | `[이슈 확인]` Claude in Chrome Browser Operator (`--chrome`) 세션 기동 요청 (`#607` 개설) | 자격 증명 분리 위반 (`DESIGN.md` §9.3) | **거부/범위 밖** (**기본 거부**, §3) |
| `#601` | 열린 이슈 (`security`) | — | `[이슈 확인]` 명령 위험 분류기(`command risk classifier`) 보안 취약점 비공개 보고 채널 활성화 요청 | M1 `C14` (`DESIGN.md` §9.2 `G2`) | **감시 필요(보안)** (§2.18: 상세 비공개, 기본 `supervised` 유지) |
| `#602` | 열린 이슈 (`enhancement`) | — | `[이슈 확인]` 워크트리 세션 전용 토큰 세이버 훅(`UserPromptSubmit`/`SessionStart`) 및 토큰 사용 분석 제안 | M1–M5 핵심 외 (Class B 선택 기능) | **거부/범위 밖** (백로그, §3) |
| `#603` | 열린 이슈 (`enhancement`) | — | `[이슈 확인]` 전역 동시 활성 세션 상한(`limits.maxActiveSessions`, 기본 4) 및 대기열(PM/Orchestrator 제외) | M2 `K14`/`C17`, M3 `C21` | **채택+보강 필요** (§2.18: `af` `max_live_runs`·단일 코어로 구현) |
| `#604` | 열린 PR (`#599`) | `9bc3d1240d1d8093e8ea4192a24bb213a3e6e157` | `[PR diff 확인]` `apps/{runner,server,web}`, `packages/contracts`, `docs/DESIGN.md` (20개 파일) — `queueDelta` 저널 배치(16/128KiB)·루프 지연 진단·`responsive` 하트비트(5s/10s)·유계 SQL `sessionSnapshot`/`focused` 딥링크 | M1 (`apps/runner`, `apps/server`, `apps/web`, `packages/contracts`) | **채택(M1)** (§2.16, `#590` 펜싱과 통합 반영 완료) |
| `#605` | 열린 이슈 (`bug`) | — | `[이슈 확인]` 전체 프로젝트 공유 Automation이 다른 프로젝트의 최근 run을 현재 프로젝트 상태에 표시 (`automation-service.ts:242`, `runs.ts:79`) | M1 `C1` (`T9` Automations 끔) | **비활성/범위 밖** (§3, 활성화 전 필수 수정 목록 기록) |
| `#606` | 열린 이슈 (`bug`) | — | `[이슈 확인]` 수동 Automation 실행이 launch 오류로 이미 `failed`인데 웹 UI가 `"Run started"` 성공 토스트 표시 (`automations.ts:110` 등) | M1 `C1` (`T9` Automations 끔) | **비활성/범위 밖** (§3, 활성화 전 필수 수정 목록 기록) |
| `#607` | 열린 PR (`#600`) | `89a3d0efe322d8d783648758dc2174689bd1cf34` | `[PR diff 확인]` 23개 파일(`+632/-33`, `SessionOptions.chrome`, `--chrome`) — `[Browser Operator]` 로컬 Claude 세션에 Chrome MCP 활성화 | 자격 증명 분리 위반 (`DESIGN.md` §9.3) | **거부/범위 밖** (**기본 거부**, §3) |
| `#608` | 이슈 | — | Windows Defender가 PowerShell에서 실행된 `CSC.exe`를 차단했다는 보고. | M4 §1 (Windows 제외) | **범위 밖** |
| `#609` | 이슈 | — | GitLab CLI 지원 요청. | M1–M6 범위 외 | **범위 밖** |
| `#610` | 미병합 PR (`#602`) | `9f79cfc68bcc28d970331db8cff8d30b974dd04f` | `feat: built-in token saver setting (#602)`. `launcher.ts`와 `settings.ts`에 닿는 선택 기능. | Class B | **M1 이후로 보류** |
| `#611` | 이슈 | — | Orchestrator가 첨부된 Markdown 파일을 읽지 못함. 첨부 바이트를 세션의 아티팩트로 저장하고, 실행 입력에 절대 경로를 전달하며 브라우저 응답에는 아티팩트 참조를 보낸다. | M1 Track D | **R16에서 해결** |

---

## 2. 패키지별 처리 지침, 예방 가드 체크리스트 및 필수 회귀 시험

### 2.1 `#561` + PR `#584` — 구버전 CLI 가림(Shadowing)·유료 13초 인증 타임아웃·Dock `PATH` (`M1 C1 / C3`)

- **근본 원인** `[이슈 확인]`:
  1. macOS 등에서 `/usr/local/bin/claude` (`2.0.8`), `/usr/local/bin/codex` (`0.42.0`)처럼 과거 npm 전역 설치본이 남아 있을 때, `~/.local/bin/claude` (`2.1.327`), `~/.local/bin/codex` (`0.170.0`)이 공존해도 `packages/providers/src/util/locate.ts`의 `findExecutable`이 `PATH` 순서상 **첫 `--version` 성공 바이너리만 선택**하고 중단했다.
  2. `claude 2.0.8`은 `auth status` 서브커맨드가 없어 `claude auth status`를 **채팅 프롬프트로 실행**하며 약 13초간 유료 모델 호출 후 타임아웃(`detect_failed`)에 걸린다.
  3. `codex 0.42.0`은 URL(streamable HTTP) MCP 설정이 들어 있는 현재 `config.toml`을 파싱하지 못해(`missing field 'command'`) `codex login status`가 exit 1을 내고 UI가 `"Not signed in"`으로 오진한다.
  4. `detectClaude`/`detectCodex`가 `CLAUDE_MIN_VERSION` (`2.1.250`)·`CODEX_MIN_VERSION` (`0.160.0`) 미만임을 알면서도 UI가 `version_unsupported`보다 인증 오류를 먼저 노출해 사용자가 `"Sign in"`으로 헛걸음했다.
  5. Dock/Finder로 띄운 GUI 앱은 `launchd` 최소 `PATH`(`/usr/bin:/bin:/usr/sbin:/sbin`)만 받아 `/opt/homebrew/bin/gh`나 `~/.local/bin/*`를 놓친다(`#556`, `#561` 댓글 `launchctl setenv PATH` 우회).

- **PR `#584` (`c6f54c39e1c4eae70ef5ab7ee2b8d9f060b72cae`) 실제 Diff 대조 감사** `[PR diff 확인]`, `[원본 코드 확인(gh api @ 9115511)]`:
  1. **충족한 항목**:
     - `packages/providers/src/util/locate.ts`: `LocateOptions.minVersion`을 추가해 `--version` 통과본이 `minVersion` 미만(또는 버전 미확인 `null`)이면 `outdated` 배열에 보류하고 `PATH` + `knownLocations` 나머지 후보를 끝까지 탐색한다. `minVersion` 이상 첫 후보를 찾으면 구버전 키를 `passedOver` Set에 기록하고 지원 후보를 반환하며, 지원 후보가 전혀 없을 때만 `outdated[0]`으로 fallback한다.
     - `packages/providers/src/claude/detect.ts`, `codex/detect.ts`, `apps/server/src/services/setup/checks.ts`: `minVersion`을 전달하고, `version < *_MIN_VERSION`이면 **`auth status` / `login status`를 호출하지 않고 즉시 `version_unsupported` / `warning`(`loggedIn: null`, 파일 경로 포함)** 을 반환한다. (유료 13초 호출 원천 차단.)
     - `#559`의 로그인 셸 경로와 설치 위치 탐색을 사용한다. R16의 `codex/adapter.ts` 변경은 첫 실행 전 버전 확인을 추가하며 기존 실행 훅은 유지한다.
  2. **확인된 차이 및 잔여 공백 (M1 `C1`/`C3`/`C6` 보강 필수)**:
     - **공백 A — R16에서 해결**. 이전 `quickLocate()`는 다른 프로세스의 `passedOver` 기록을 알 수 없었다. 각 러너에서 최초 버전 탐색을 공유해 첫 세션과 모델 조회부터 지원 버전을 선택한다.
     - **차이 B — "최신 버전"이 아니라 "최소 버전 이상 첫 후보"**: `#584` (`locate-min-version.test.ts:1172`)는 `>= minVersion`을 만족하는 후보 중 가장 최신 버전이 아니라 `PATH` 순서상 **첫 번째** 지원 버전을 고른다(`0.160.0`이 `0.170.0` 앞이면 `0.160.0` 선택). `PATH` 우선순위를 존중하는 동작이나, 더 신버전이 뒤에 있을 때 그 사실을 `af doctor`가 알릴 필요가 있다.
     - **충돌 C — `#572`와의 `CLAUDE_MIN_VERSION` 충돌**: `#584`와 `#572` 모두 `packages/providers/src/claude/detect.ts` 상단(`CLAUDE_MIN_VERSION = "2.1.250"` vs `"2.1.290"`)을 수정한다.
     - **공백 D — `gh` 및 `runTool`**: `#584`는 `gh`를 건드리지 않으므로, Dock `gh` 탐지는 반드시 `#559` (`resolveTool` + `knownLocations("gh")`)를 함께 들여야 충족된다.

- **예방 가드 체크리스트 (`M1 C1 / C3`, PR `#559` + PR `#584` + `locate.ts`)**:
  - [ ] **#559 + #584 동시 반영 및 순서 보장**: `applyLoginShellPath()`(`#559`) 완료 후에 `knownLocations`와 로그인 셸 `PATH`를 순회해 `findExecutable(..., { minVersion })`(`#584`)을 실행한다.
  - [ ] **미지원 구버전 인증 프로브 차단 (절대 규칙)**: `version < *_MIN_VERSION`인 바이너리에 대해서는 `auth status` / `login status` 등 인증 프로브를 절대 호출하지 않는다(`#584` 유지 확인, `IMPLEMENTER-GUIDE.md` §3.10).
  - [ ] **오류 우선순위 및 경로 안내**: `version < *_MIN_VERSION`이면 `"Not signed in"` / `detect_failed` 대신 `version_unsupported`(구버전 절대 경로 포함)를 우선 반환한다.
  - [x] **`runner` `quickLocate` 냉시작 차단 (`M1 C3 / C6`)**. 첫 세션과 모델 조회 모두 `ensureLocated()`를 거친다. 명시 실행 파일을 우선하며, 버전 탐색은 워커로 기록하지 않는다.
  - [ ] **`gh` 및 `runTool` 정합성 (`#559`)**: Dock 기동 앱에서도 `applyLoginShellPath()` 이후 `runTool`이 `/opt/homebrew/bin/gh` 등 `knownLocations`를 일관되게 찾는지 확인한다.

- **필수 회귀 시험 (`M1 C1 / C3`, 가짜 바이너리 사용)**:
  1. `locate prefers supported binary over stale PATH copy`: 가짜 `PATH` 앞단에 `claude 2.0.8`(실행 시 `auth status` 인자를 받으면 호출 로그+지연 기록) 및 `codex 0.42.0`을 두고, 뒤쪽 또는 `knownLocations`에 `claude 2.1.327`·`codex 0.170.0`을 둔 상태에서 신버전이 선택되고 구버전 auth 명령은 0회 호출됨을 단언한다.
  2. `locate skips auth probe and surfaces version_unsupported first when only stale copy exists`: `2.0.8`만 존재할 때 `auth status` 호출 로그가 **0건**이고 결과 상태가 `version_unsupported`(경로 포함)이며 `"Not signed in"`/`detect_failed`로 덮이지 않음을 단언한다.
  3. `ensure-located.test.ts`에서 탐색 기록이 비어 있는 상태로 첫 세션·모델 조회를 시작하고 구버전을 피하는지 확인한다. 동시 Codex 세션에서는 조회 공유와 워커의 `af scope exec` 경유를 함께 본다.
  4. `dock minimal env finds homebrew gh and local claude/codex`: `env -i HOME=... USER=... SHELL=... PATH=/usr/bin:/bin:/usr/sbin:/sbin` 조건(`E-6`)에서 `applyLoginShellPath()` 이후 `gh`, `claude`, `codex` 모두 탐지됨을 확인한다.

---

### 2.2 `#561` 관련 `crates/af-cli/src/tools.rs` 감사 결과 및 `M1 C3 / K12 / K26` 연계

*(기존 감사본의 `agentFlow` 읽기 전용 `git show feat/afdesk-m0-integrated:crates/af-cli/src/tools.rs` 감사 내용을 유지하며 `M1 C3` 연계를 명시한다.)*

1. **기존 `tools.rs` 구현 사실** `[코드 확인]` *(이전 감사본에서 `feat/afdesk-m0-integrated` 직접 조회)*:
   - `find_in_path(name)` (L162–174): `std::env::split_paths(&path_var)`를 순회하며 `is_executable_file(&cand)`(`meta.is_file() && (mode & 0o111 != 0)`)가 참인 **첫 번째 파일만 즉시 반환**한다.
   - `find_in_login_shell(name)` (L176–241): `find_in_path(name)`이 `None`일 때만 fallback으로 호출되며, `$SHELL -lc "command -v {name}"`을 실행해 단일 경로만 읽는다.
   - `resolve_one(explicit, name)` (L243–259): `explicit` (`--af`/`--claude`/`--codex`) → `find_in_path` → `find_in_login_shell` 순서이며, **후보들의 `--version`을 조회하거나 여러 후보 중 버전을 비교하는 로직이 없다.**
   - `run_resolve(opts)` (L453–501): `af`만 `probe_af_version(p)`(L261–280)로 `--version`을 검사하고, `claude`와 `codex`는 **`tool_entry(p, None)`으로 버전 검사 없이 즉시 SHA-256을 계산해 `tools.lock.json`에 기록**한다. (`path_env` 기록은 `CONTRACTS.md` §14 예고대로 M1 범위라 M0 파일에는 없다.)
   - `resolve_work_provider_fd` (L526–669) 및 `af work` (`scope.rs:2191`): 실행 시 `PATH`를 다시 보지 않고 `<state_root>/tools.lock.json`에 기록된 경로의 fd와 SHA-256만 검증해 실행한다.

2. **`#561` 및 `#584`가 `af tools resolve` (`M1 C3 / K12 / K26`)에 미치는 직접 영향**:
   - `/usr/local/bin/claude` (`2.0.8`) 또는 `/usr/local/bin/codex` (`0.42.0`)가 `PATH` 앞단에 있으면 인자 없는 `af tools resolve`는 구버전을 `tools.lock.json`에 고정해 버린다.
   - `M1 C3` (`apps/server/src/af/tools.ts`)와 `af work`는 `tools.lock.json`만 신뢰하고 `PATH`를 타지 않으므로(`[문서 확인]` `CONTRACTS.md` §14, `M1.md` C3), 포크의 `locate.ts`(`#584`)만 고치고 `tools.lock.json`을 재고정하지 않으면 실제 워커는 여전히 구버전으로 뜬다.

3. **M0 보류 적합성 및 M1 `C3 / K12 / K26` 필수 조치**:
   - **M0 긴급 수정 불필요**: M0 `tools.rs`는 `CONTRACTS.md` §14의 명시 탐색 순서(*인자 → 지금 `PATH` → 로그인 셸*)를 구현하고 `--claude`/`--codex` 명시 인자 우회를 이미 제공한다.
   - **M1 `C3 / K12 / K26` 필수 예방 가드**:
     - [ ] **M1 `C3` (`apps/server/src/af/tools.ts`)**: `applyLoginShellPath()`(`#559`) 완료 후 `#584`로 버전 인지된 `findExecutable(..., { minVersion })` 경로를 받아, `tools.lock.json` 생성/갱신 시 **`af tools resolve --claude <verified_path> --codex <verified_path>`** 로 명시 전달한다. 기존 `tools.lock.json`의 경로가 `--version` 기준 `*_MIN_VERSION` 미만이면 `version_unsupported`로 표기하고 재고정을 안내/실행한다.
     - [ ] **M1 `K12` (`path_env` in `tools.lock.json`)**: `CONTRACTS.md` §14에 따라 로그인 셸 `PATH`를 `path_env`로 저장하고 `E-6`에서 워커 `PATH` 일치를 검증한다.
     - [ ] **M1 `K26` / `af doctor` (읽기 전용 진단 보강, 계약 변경 없음)**: `crates/af-cli/src/doctor.rs`에서 `tools.lock.json`의 `claude`/`codex` 경로에 대해 **오직 `--version`만**(절대 `auth status` 금지) 확인해 최소 지원 버전 미만 또는 더 새 버전 가림이 감지되면 `Warning`과 함께 `af tools resolve --claude <newer> --codex <newer>` 안내를 출력한다. (`af tools resolve` 자체의 탐색 순서를 바꾸고 싶다면 `IMPLEMENTER-GUIDE.md` §8 `design-change` 절차를 선행한다.)

---

### 2.3 `#570` + PR `#581` — 모델 연결 오류 시 PM / Orchestrator 모델·프로바이더 변경 (`M2 C16 / C20`, `M3 C21 / C22`)

- **PR `#581` (`fec913283a651c78dc871c553146ef07f8a02a1a`) 실제 Diff 대조 감사** `[PR diff 확인]`:
  - `#581`은 `RoleSessions` (`apps/server/src/services/orchestration/role-sessions.ts`)에 `configuredProvider`, `movedTo`, `retireIfMoved`, `applyProviderSettings`를 추가하고 `PATCH /api/settings` (`apps/server/src/routes/api.ts:128`)가 `patch.providers` 변경 시 `applyProviderSettings()`를 호출하도록 고쳤다. UI에는 `roleSwitchHint`와 **Change provider** 링크를 추가했다.
  - **하지만 `#581`만 그대로 가져오면 다음 네 가지 심각한 공백·충돌이 남는다**:
    1. **동일 프로바이더 내 `model` / `effort` 변경 및 `auto` 복귀 미처리**: `movedTo` (`role-sessions.ts:2086-2093`)는 `wanted && wanted !== session.provider`만 검사한다! 따라서 `claude`의 잘못된 `model` ID로 연결 오류가 났을 때 같은 `claude`의 정상 `model`로 바꾸거나 `auto`로 되돌려도 `#581`은 세션을 은퇴시키지 않는다(오히려 `session.ts`의 기존 손상 세션 재사용·실패 상태에 묶일 수 있다).
    2. **`af scope end --role` 누락 (`M2 K21 / C16`, `M3 K15 / C21`)**: `[문서 확인]` AgentFlow Desk에서 PM·Orchestrator는 `af scope exec --role pm --project <id>` / `af scope exec --role orchestrator --project global`로 **역할 범위(`role-pm-*`, `role-orchestrator-global`)** 안에서 뜬다(`CONTRACTS.md §18.1`). `#581`은 `this.deps.sessions.stop(session.id)`(runner에 `SIGTERM` 요청만 보냄)만 부르므로, 역할 CLI가 hang이거나 `setsid` 자식을 남겼을 때 역할 cgroup 잎이 비지 않아 다음 `ensure()`가 `already_running`으로 실패한다. 반드시 **`invoke.ts`를 통해 `af scope end --role <pm|orchestrator> --project <id|global>`** 를 실행해 범위를 비워야 한다.
    3. **`BUSY`에 `"starting"`·`"waiting"` 포함으로 hang 세션 은퇴 불가**: `#581` (`role-sessions.ts:2021`)은 `BUSY = new Set(["created", "queued", "starting", "running", "waiting"])`일 때 은퇴를 건너뛴다. 모델 연결 오류로 `starting`에 고착된 역할 세션은 설정을 바꿔도 `applyProviderSettings()`가 은퇴시키지 못한다!
    4. **단일 진실 원천 및 워커 격리**: 역할 세션에는 run 원장이 없으므로 `settings.providers.<role>`이 유일한 설정 원본이며, 역할 범위 정리가 해당 프로젝트의 `run-*/worker-*` cgroup에 일절 닿아서는 안 된다(`M2 X32`, `M3 X35`).

- **예방 가드 체크리스트 (`M2 C16`, `M3 C21`)**:
  - [ ] **오류·단절·`starting` 고착 상태 편집 및 교체 허용**: PM/Orchestrator 세션이 연결 오류(`failed`), `starting` 타임아웃/고착, `crashed`, `disconnected` 상태여도 `settings.providers.<role>`(프로바이더·모델·effort 모두, `auto` 포함)을 항상 편집·영속 저장하고 기존 역할 세션을 은퇴·재기동할 수 있어야 한다.
  - [ ] **`af scope end --role` 기반 안전 종료 (`invoke.ts`)**: 프로바이더 또는 모델 변경(혹은 오류 세션 리셋) 시 `sessions.stop()`에만 의존하지 않고 **`apps/server/src/af/invoke.ts` 경유 `af scope end --role <pm|orchestrator> --project <id|global>`** 로 역할 범위를 비운 뒤 새 설정으로 기동한다(PM 잎 내부에서는 호출 금지 — 서버가 범위 밖에서 실행, `K21`).
  - [ ] **UI 안내 선별 채택 (`#581`)**: `model-picker`의 `switchHint`와 설정 바로가기 링크 패턴은 채택하되, 문구가 프로바이더뿐 아니라 모델/설정 변경 경로를 정확히 가리키게 맞춘다.
  - [ ] **워커 run 불간섭**: 역할 모델/프로바이더 변경과 `af scope end --role` 정리가 실행 중인 워커 cgroup(`run-*/worker-*`) 및 run 원장에 영향을 주지 않아야 한다.

- **필수 회귀 시험 (`M2 C20`, `M3 C22`)**:
  1. **M2 `C16` / `C20` (`pm-model-switch-on-connectivity-error`)**: PM 역할 세션을 잘못된 모델 또는 연결 오류 상태(가짜 프로바이더가 오류 반환 또는 `starting` 고착)로 만든 뒤 설정으로 **같은 프로바이더의 정상 모델** 및 **다른 프로바이더** 각각으로 변경한다 → (a) 설정 영속 저장 (b) `af scope end --role pm --project <id>`로 기존 `role-pm-<project>` 범위 정리 (c) 새 PM 세션이 새 모델로 정상 기동 (d) 기존 `run-*/worker-*` 워커 run이 중단 없이 계속됨(`X32`)을 단언한다.
  2. **M3 `C21` / `C22` (`orchestrator-model-switch-on-connectivity-error`)**: Orchestrator 역할 세션을 연결 오류 상태로 만든 뒤 모델/프로바이더를 변경한다 → `af scope end --role orchestrator --project global`로 `role-orchestrator-global` 정리 후 새 모델로 재기동되며 프로젝트 PM·워커 run에 영향이 없음을 확인한다(`X35`).

---

### 2.4 `#569` + PR `#582` — PM `start_session` `provider` 매개변수 허용 목록·설치 상태 (`M2 C16`)

- **PR `#582` (`5c68f2e4a0efef00c093778437e9f1210d046944`) 실제 Diff 대조 감사** `[PR diff 확인]`:
  - `#582`는 `ServerTool.describeInput` + `ToolRegistry.listNow` (`apps/server/src/mcp/{define,endpoint,registry}.ts`)를 추가해 MCP `tools/list` 시점에 파라미터 설명(`description`)을 동적으로 치환한다.
  - **하지만 `#582`에는 AgentFlow Desk `M2 C16`/`M3 C21` 규약과 정면으로 충돌하는 세 가지가 있다**:
    1. **JSON Schema `enum` 의도적 배제**: `#582`(`provider-choices.ts:1766`, `provider-choices.test.ts:1969`)는 `provider`를 의도적으로 **plain `string`(`enum: undefined`)** 으로 남겨 둔다. 반면 AgentFlow Desk는 워커 프로바이더가 `claude`, `codex`(및 `presets.json`의 프리셋 ID)로 **닫혀 있으며**(`DESIGN.md` §6.5), `antigravity`/`gemini`/`acp` 등이 스키마 검증 단계에서 즉시 거부되어야 한다.
    2. **비활성 `FactoryService` 의존**: `#582`는 `services.factory.providerChoices()` → `FactorySessions` → `ProviderAvailability` 경로를 탄다. AgentFlow Desk는 `M1 C1`(`T9`)에서 Factory를 끄므로 `FactoryService`에 의존하면 안 되며, 실제 설치·준비 상태 진실 원천은 **`<state>/tools.lock.json` + `af doctor` + `<home>/presets.json`** 이다.
    3. **Orchestrator 도구 충돌 & `control.jsonl` 오염 방어**: `#582`는 `orchestrator/projects.ts`의 `create_project`/`update_project`를 수정하나, `M3 C21`에서 Orchestrator는 `get_all_status`와 `message_pm` **두 도구만** 갖는다. 또한 `start_session` 핸들러가 `af start` 호출 **전에** `tools.lock.json` 준비 상태를 검증해 거절하지 않으면 `control.jsonl`에 버려지는 `start.cancelled{refused}` 묘비가 쌓인다.

- **예방 가드 체크리스트 (`M2 C16`, `apps/server/src/mcp/tools/pm/sessions.ts`)**:
  - [ ] **`describeInput`/`listNow` 인프라만 선별 채택**: `#582`의 `apps/server/src/mcp/{define,endpoint,registry}.ts` 동적 설명 메커니즘은 채택하되, `FactoryService`·`orchestrator/projects.ts` 변경은 제외한다.
  - [ ] **JSON Schema `enum` 강제 + `tools.lock.json` 기반 `describeInput`**: `start_session`의 `provider` 파라미터를 허용 프로바이더 ID(`claude`, `codex` 및 `presets.json`의 허용 프리셋 ID)의 **명시적 `enum`**(Zod `z.enum(...)`)으로 제한하고, `describeInput`(또는 읽기 전용 `list_providers`)은 **`tools.lock.json` / `af doctor` 기준** 상태(`installed`, `ready`, `version_unsupported`, `missing`)만 노출한다.
  - [ ] **제어 원장 오염 차단(Pre-invocation validation)**: `start_session` 핸들러가 `af start`를 호출하기 **전에** 프로바이더/프리셋 허용 여부와 `tools.lock.json` 준비 상태를 검증해 거절한다(`control.jsonl`에 묘비 생성 0건).
  - [ ] **기존 C16 불변식 유지**: `provenance === "user"` 검사, 턴 상한 3, 취소 origin 재시작 금지(`needs_human`), 안정 필드 전용 요약 규약을 우회하지 않는다.

- **필수 회귀 시험 (`M2 C16`, `apps/server/test/pm/`)**:
  1. `pm-start-schema-exposes-allowed-providers`: PM에게 노출된 `start_session` JSON 스키마(`listNow("pm")`)의 `provider` 필드에 명시적 `enum`이 존재하고 `antigravity`/`gemini`/`acp` 등 미지원 값이 스키마 검증에서 거부되며, `description`에는 `tools.lock.json` 기준 설치/버전 상태가 표시됨을 확인한다(Factory 비활성 상태에서 동작).
  2. `pm-start-rejects-uninstalled-provider-before-af-start`: `tools.lock.json`에 `codex`가 `null`이거나 `version_unsupported`인 상태에서 `start_session({ provider: "codex", … })` 또는 미지원 `provider: "gemini"` 호출 시 즉시 구조화된 거절을 반환하고 **`af-calls.jsonl`에 `af start` 호출이 0건, 제어 원장에 `start.requested`·`start.cancelled`가 0건**임을 단언한다.

---

### 2.5 `#568` + PR `#583` — 프로젝트 자율 수준·`autonomyMode` 충돌 및 변경 범위 (`M1 C13 / C14`, `M2 K27 / C17`)

- **원인 및 PR `#583` (`126c255b709645a3e7a023929859459c945f9d69`) 실제 Diff 대조 감사** `[이슈 확인]`, `[PR diff 확인]`, `[문서 확인]`:
  - `#568`은 프로젝트 자율 수준(`supervised` → `auto`) 변경이 실행 중 세션에 미적용되고 `sed -n`까지 승인을 물었으며, 프로젝트 설정의 숨은 `autonomyMode`(`assisted`) 필드가 충돌 원인으로 의심된 이슈다.
  - `#583`은 코드상 `autonomyMode`가 승인 분류기에 관여하지 않는다는 점을 확인하고, (1) `apps/web/src/lib/project-permissions.ts` (`sessionsKeepingLevel`)와 `project-settings.tsx` UI에 "다른 권한 수준으로 열려 있는 세션 목록 및 세션별 composer Permissions picker 안내"를 추가, (2) `orchestrator/projects.ts` (`update_project`) 설명/메모 보완, (3) `packages/providers/test/risk.test.ts`에 `sed -n` Auto 허용 회귀 시험을 추가했다.
  - **AgentFlow Desk 규약(`M1 C14`, `M2 K27`, `M3 C21`)과의 충돌 및 추가 보안 갭**:
    1. **`K27` `exec_args` 고정 원칙과 충돌하는 UI 안내**: `#583`의 `project-settings.tsx` 안내문(*"open it and use the Permissions picker under its message box: it applies while the session runs"*)은 실행 중 세션의 자율 수준을 러너/DB에서 실시간 변경하는 CodeDen 패턴이다. 반면 AgentFlow Desk `M2 K27`은 워커 실행 인자(`exec_args`)를 **`af start` 시점에 `control.jsonl`에 고정**하므로 실행 중 `af` 카드에 프로젝트 설정 변경이나 임의 live 변경을 얹으면 터미널 `af work`와 설정이 어긋난다(`CONTRACTS.md §7.5`).
    2. **서버 DB(`s.sessions`) 의존 vs `af` 투영 원천**: `sessionsKeepingLevel`이 CodeDen의 `s.sessions`를 직접 필터링하며, `orchestrator/projects.ts`의 `update_project`는 `M3 C21`에 존재하지 않는 도구다. `autonomyMode`는 Factory 전용 필드이므로 `M1 C1`(`T9`)에서 비활성/비노출된다.
    3. **`#583` PR 본문이 직접 공개한 분류기 보안 틈 (`C14` / `G2`)**: `#583` PR 설명은 **`auto`/`full` 수준에서 `sed -i 's/a/b/' /etc/hosts` 및 `sed -n 'w /etc/x' file`이 워크트리 외부 쓰기로 탐지되지 않는 별도 결함**이 있음을 명시했다(`sed -i`가 현재 allow-lists와 `.codeden/project.json`에만 추적됨). 이는 `M1 C14` / `DESIGN.md §9.2 G2`의 기본 `supervised` 유지 근거를 재확인해 주며, `sed -i` / `sed w` 명령을 `Auto`/`Full` 워크트리 외부 쓰기 가드에 추가해야 함을 뜻한다.

- **예방 가드 체크리스트 (`M1 C13 / C14`, `M2 K27 / C17`)**:
  - [ ] **단일 진실 원천 (이중 필드 제거)**: 프로젝트 설정에서 서로 충돌하는 이중 필드(`autonomy` vs Factory `autonomyMode`)를 노출·참조하지 않는다. 프로젝트 기본 자율 수준(또는 `presets.json` 단일 프리셋 튜플) 하나만 읽어 `af start` 시 `exec_args`(`K27`)로 확정한다.
  - [ ] **고정 설정 vs 프로젝트 기본값 명시 (`C13`/`C20`)**: `#583`의 "어느 실행 중 카드가 다른 수준인지 나열"하는 UI 가시성 패턴은 참고하되, 원천을 투영(`runs`/`cards`의 고정 `exec_args`)으로 삼고 문구를 **"변경 사항은 새 run부터 적용됩니다(실행 중인 카드는 시작 시 `exec_args`를 유지합니다; 변경하려면 일시정지/취소 후 새로 시작)"** 로 교정한다. (`orchestrator/projects.ts`는 `M3 C21`에서 제외.)
  - [ ] **C14 보안 경계 및 `sed -i` / `sed w` 틈 방어**: `M1 C14` af 카드 워커 기본값 `supervised`와 `G2` 경계(비-샌드박스 프로바이더 임의 승격 제한)를 유지한다. `packages/providers/test/risk.test.ts`(`#583`)의 `sed -n` 회귀 시험은 채택하되, **`sed -i ... /outside`와 `sed -n 'w /outside'`를 `outside_worktree` / `codeden` 위험으로 잡는 분류기 보강 가드**를 `C14` 체크리스트에 추가한다.

- **필수 회귀 시험 (`M1 C14`, `M2 K27 / C17`)**:
  1. `autonomy-single-source-no-hidden-mode-conflict`: 프로젝트 자율 수준을 `supervised` → `auto` 등으로 변경해 새 run을 시작할 때 제어 원장 `start.requested.exec_args`에 정확히 해당 모드의 인자만 기록되며, 과거 `autonomyMode` 잔여 값이 존재하더라도 새 run 인자를 덮지 않음을 단언한다.
  2. `running-card-keeps-pinned-autonomy-and-ui-discloses`: `WORKING` 상태 카드가 있을 때 프로젝트 기본 자율 수준을 변경해도 실행 중 카드의 `exec_args`와 화면 표시 고정 배지는 변하지 않고, 이후 시작한 새 카드만 새 `exec_args`를 받으며 UI가 `"새 run부터 적용"` 및 미적용 활성 카드를 표시함을 확인한다.
  3. `risk-classifier-sed-read-safe-and-sed-outside-write-asks`: `#583`의 `sed -n` Auto 허용을 유지하면서 `sed -i 's/a/b/' /etc/hosts` 및 `sed -n 'w /tmp/outside'`(또는 `$CODEDEN_HOME`)가 `Auto`/`Full`에서 `risky: true`로 승인을 요구함을 단언한다.

---

### 2.6 `#565` — 작업 완료 후 2.8 GB+ RAM 및 ~47% CPU 점유 지속 (`M0`, `M1 C4 / C6 / C11`, `M1 / M6 QA`)

- **현황 및 위험 분석**:
  - `[이슈 확인]` 에이전트 작업 완료 후에도 메모리 >2.8 GB, CPU ~47%가 유지되는 현상 보고(서버/러너 Node 프로세스, 워커 CLI 잔존, 또는 내장 Chromium/Electron 누수 가능성). 이후 `#588`/`#590`에서 재기동 후 고아 runner가 ~97% CPU 스핀 및 122–131개 자식 트리를 유지하던 사례가 추가로 확인됐다.
  - `[문서 확인]` **워커 프로세스 누수**는 M0에서 cgroup v2 `cgroup.kill = 1` + 감독자(`supervise.rs`) + `reconcile`로 구조적으로 차단(`P1a`: 완료·취소 후 워커/손자 프로세스 0)하며, `M1 C6` 표가 세션 후처리·Codex `archiveAfterExit`·`ChecksLoop`·브라우저 런처(`apps/runner/src/browser/launcher.ts:103`)·체크포인트를 끈다.
  - 그러나 **호스트(포크 서버/러너/Electron) 자체의 루프·버퍼·PTY 누수 및 고아 runner**는 cgroup 밖에서 발생할 수 있으므로 M1 `C4`/`C6`/`C11` + `#590`에서 반드시 감사·차단해야 한다.

- **예방 가드 체크리스트 (`M1 C4 / C6 / C11`)**:
  - [ ] **`C4` 투영기 감시 루프 (`apps/server/src/af/projector.ts`)**: `af status --all --watch --events`가 종료 코드 1(정상 상한)이 아닌 오류로 연속 종료될 때 즉시 무한 재기동(CPU 스핀)하지 않도록 지수 백오프/서킷 브레이커(`DESIGN.md` §7.1: 1회 재시도 후 재실패 시 INBOX 보고)를 강제하고, 10초 주기 refresh/reconcile 타이머가 이전 호출 종료 전에 중첩 실행되지 않게 직렬화(single-flight)한다.
  - [ ] **`C11` 붙이기 루프 & `M2 C17`/`C19` 루프**: `fast exit backs off`(10초 내 3회 연속 조기 종료 시 5분 대기)를 유지하고, `READY_TO_MERGE` / `PAUSED` / `ABORTED` / `CANCELLED` 카드에 대해 유휴 폴링·PTY 생성이 반복되지 않음을 보장한다.
  - [ ] **`C6` 러너 PTY/스트림·메모리 해제 (`apps/runner/src/session-host.ts`)**: `af_run` 세션 종료(`stopped`/`CANCELLED`/`READY_TO_MERGE`) 시 stdout/stderr 리스너, 이벤트 버퍼, 타이머, 미사용 브라우저 뷰/자식 핸들을 즉시 해제한다.
  - [ ] **고아 Runner 정리 (`#590`, §2.7)**: `runner.close()` 10초 마감 및 교체/hang runner 회수로 runner 레벨 97% CPU 스핀·자식 잔존을 차단한다.
  - [ ] **`C1`/`C6` 보조 브라우저·Factory 비활성 검증**: `afdesk-flags.ts`에서 Factory와 `runner/browser/launcher.ts`가 기본 비활성 상태를 유지한다.

- **필수 회귀 시험 및 QA 베이스라인 (`M1 C4 / C6 / C11`, `M1 / M6 QA`)**:
  1. `watch error exit backs off without cpu spin` (`C4`): 가짜 `af status --watch`가 즉시 non-1 exit로 실패할 때 5초 창 내 재기동 횟수가 상한(예: ≤ 2회)을 넘지 않고 INBOX 경고를 올리며 busy-loop에 빠지지 않음을 검증한다.
  2. `finished session releases buffers and timers` (`C6`): 대량 stdout/이벤트를 낸 가짜 세션 종료 후 스트림/타이머가 모두 닫히고 잔류 자식 PID가 0개(`spawn-log.jsonl`)임을 확인한다.
  3. **M1/M6 실측 QA 베이스라인**: 실제 run 1건 완료(`run.done` / `CANCELLED`) 후 10–30초 뒤 호스트(`server` + `runner` + `Electron`)의 RSS와 유휴 CPU%를 측정해 다중 GB 누적이나 지속적 고CPU 스핀이 없음을 QA 체크리스트에 기록한다.

---

### 2.7 `#588` + PR `#590` — 앱 재기동 후 구 Runner 잔존·중복 세션·Codex 스레드 락 (`M1 C6 / C11`, `M4 K18`, `M5 C24`)

- **원인 및 PR `#590` (`97593f948711e810021a3ed2b5a65031c941c2da`) 실제 Diff 확인** `[이슈 확인]`, `[PR diff 확인]`:
  - `#588`은 macOS 데스크톱 앱 재기동 시 (1) 기존 `runner`가 `/health` 3초 응답에 실패하면 `findOrStartRunner`가 기존 runner를 끄지 않고 새 runner를 띄웠고, (2) 교체된 구 runner는 락 교체 사실을 모른 채 PPID 1 아래에서 계속 살아남아 같은 워크트리에 중복 `claude` 프로세스를 띄우고 `codex app-server` 스레드 락(`Codex thread <id> is still open in another process`)을 붙들었으며, (3) `runner.close()`가 `host.closeAll()`을 기한 없이 기다려 `SIGTERM` 후에도 끝나지 않은 문제다.
  - `#590`은 `apps/runner/src/`만 수정해 다음 네 장치를 넣었다:
    1. `lock.ts` (`assertSingleInstance`, `isLockOwner`): 새 runner 시작 시 `lock.pid`가 살아 있고 `/health`에 **10초**(server의 3초 probe보다 김) 동안 답하지 않으면, `processTable()`에서 **`commandLine`이 정확히 해당 `home`을 전체 인자로 받았고(`passesHome`) `startedAt <= lock.startedAt + 2000ms`인 경우에만** `killTree` + `waitForExit`(각 5초)로 구 runner 트리를 끝낸다(PID 재사용 오폭 방지).
    2. `runner.ts` (`lockWatch`, `superseded`): 5초마다 `runner.json`을 읽어 다른 토큰으로 교체됐으면 `superseded = true`, `stopped = true`로 세팅해 `journal.close()` 덮어쓰기를 막고(`!superseded`), `finish()` → `close()`로 자진 종료한다.
    3. `runner.ts` (`close()`): `host.closeAll()`/`terminals.closeAll()`/`files.closeAll()`/`browserManager.shutdown()`에 `10_000ms`(`closeGraceMs`) 상한을 두고 초과 시 즉시 `supervisor.killAll(...)`을 실행한다.
    4. `main.ts`: 시그널(`SIGINT`/`SIGTERM`/`SIGHUP`/`SIGBREAK`) 수신 시 `60_000ms` `.unref()` hard exit 백스톱을 건다.

- **AgentFlow Desk 상호작용 분석 (`M1 C6 / C11`, `af scope exec`, `M5 C24`)** `[문서 확인]`:
  1. **`af scope exec`와 `M1 §8 R-2` 정합**: Linux Grade A의 `af` 카드 워커는 이미 `CONTRACTS.md §5.1` 실행 게이트(`already_running` 검사)와 감독자 부모 사망 감지(`PR_SET_PDEATHSIG` + `getppid()`)를 가지나, **macOS(Grade D, `M4 K18`/`M5`) 및 `C6` `SessionHost` 수준**에서 구 runner가 `host.closeAll()` hang으로 죽지 않거나 중복 `runner`가 `SessionHost`를 열어 `Codex` 스레드 락을 쥐면 새 runner의 `C11` attach loop가 매번 실패한다. `#590`이 구/교체 runner를 확실히 종료시켜 주면 `af scope exec` 감독자가 부모 사망을 보고 `worker-*` 잎을 비운 뒤 새 runner의 `C11` attach loop가 깨끗이 재부착할 수 있다(`M1 §8 R-2`).
  2. **`C11` attach loop 과도기 보호 (보강 필수)**: `#590`의 `assertSingleInstance`는 무응답 구 runner를 멈추기까지 **최대 `10s(probe) + 5s(killTree) + 5s(waitForExit)`** 가 걸릴 수 있다. 이 동안 `C11` `attach-loop.ts`가 `runner` 미연결/기동 중 오류(`runner_unavailable`)를 워커 10초 조기 종료로 세면 `fast exit backs off`가 오발동해 카드가 5분 잠기고 INBOX에 `attach_failed`가 뜬다!
  3. **`superseded` 종료 시 `af` 세션 `run_failed` 방지 (`C6`)**: `#590` `runner.ts:215-217`이 `superseded = true; stopped = true;`를 `finish()` 전에 켜므로 `journalEvent`가 교체된 구 runner의 늦은 `session.process` 이벤트를 저널에 쓰지 않는다. 여기에 `C6`의 "af 세션 종료는 실패 아님(`session-host.ts` / `reducer/process.ts`)"이 겹쳐 `run_failed` 오탐이 봉쇄된다.
  4. **러너 진입점과 `--home` 확인 (`M5 S32`)**: 직접 러너 바이너리, CLI의 첫 `runner` 서브커맨드, 런타임 옵션 바로 뒤의 러너 스크립트를 확인한다. `-r` 같은 로더 옵션의 값과 다른 스크립트 뒤의 인자는 진입점으로 보지 않는다. Linux는 `/proc`의 argv 경계를 보존하고 `main.ts`와 동일한 옵션 문법으로 `--home`을 읽는다. `--` 뒤의 인자는 홈으로 해석하지 않는다. 평탄화된 명령줄에서는 알려진 옵션의 전체 이름으로 값 경계를 찾고, 홈의 공백과 ` -old`, ` --fake-old` 같은 접미사를 보존한다.
  5. **교체 세대와 단일 쓰기**: 포크는 잠금을 작성한 시각 이전에 시작한 프로세스만 종료 후보로 삼고, 신호 전에 시작 시각을 다시 확인한다. 잠금 작성 시각 이전에 시작한 살아 있는 PID의 러너 신원을 확인하지 못하거나 확인 중 잠금 세대가 바뀌면 기동을 중단한다. 기동 예약은 PID가 살아 있는 동안 유지하고, PID를 확인할 수 있는 빈 예약은 소유자가 죽었을 때 회수한다. 소유자 정보 없이 남은 구버전 빈 예약은 기동을 차단한다. 러너 잠금 게시·삭제, 저널 배치 쓰기·롤백, 상태 교체·압축은 같은 프로세스 간 잠금으로 직렬화한다. 프로바이더 목록은 최초 게시에 포함한다. 이후 들어온 이전 러너의 쓰기는 세대 검사에서 거부한다.

- **예방 가드 체크리스트 (`M1 C6 / C11`, `M5 C24`)**:
  - [ ] **`#590` 채택 (병합 대기 또는 `M1 C1/C6` 선별 유입)**: `apps/runner/src/{lock,runner,main,control,process/tree}.ts` 변경을 채택한다.
  - [ ] **`C11` attach loop 비-워커 오류 분리**: `attach-loop.ts`의 `fast exit backs off`(3회 / 5분) 카운터는 **`af scope exec` 승인 후 워커가 실제 실행됐다가 10초 내 종료한 경우**에만 증가시키고, `runner` 연결 대기·교체(`#590` takeover 10–20초 구간)나 `scope_refused`(`busy` 등)에서는 증가시키지 않는다.
  - [ ] **구 runner 교체 시 `af` 세션 불오염 (`C6` + `#590`)**: `superseded` runner가 종료될 때 `session.process` `crashed`/`exited`가 `af` run에 `run_failed`를 남기지 않는지 검증한다.
  - [ ] **M5 `C24` 기본 동작 유지**: 일반 데스크톱 종료(runner가 정상 `/health` 응답 중)에서는 runner를 매번 강제 종료하지 않으며(`M5 C24`), 오직 교체(`lock` 토큰 변경) 또는 무응답 hang(`#590`) 시에만 회수한다.

- **필수 회귀 시험 (`M1 C6 / C11`, `M5 C24`)**:
  1. `replaced runner shuts down and new runner reattaches af worker cleanly` (`C6`/`C11`): 가짜 `af` 워커를 띄운 runner #1의 락 파일을 runner #2가 교체(또는 무응답 상태에서 `#590` takeover 발동)할 때 (a) runner #1과 그 자식 트리가 종료되고 (b) `af scope exec` 감독자가 `worker-1` 잎을 비우며 (c) runner #2의 `attach-loop`가 `run_failed`나 `attach_failed` 백오프 없이 새 `worker-2`를 붙임을 확인한다(`R-2` 정합).
  2. `hung session.close does not stall runner shutdown or af leaf cleanup` (`C6`): `close()`가 영원히 resolve되지 않는 가짜 프로바이더 세션이 `af scope exec` 아래에 있을 때 `runner.close()`가 `closeGraceMs` 후 종료되고 `spawn-log.jsonl` / `worker-*` 잔여 PID가 0개임을 단언한다.
  3. `passesHome handles home path with spaces and CJK` (`M5 S32`): 공백·한글이 포함된 `home` 경로에서 `isLockOwner`가 동일 `home` runner만 식별하고 형제 접두어 경로(`<home>-dev`)를 거부함을 확인한다.

---

### 2.8 `#589` — Codex 승인 분류기가 상대 경로를 명령 `cwd` 대신 세션 루트 기준으로 해석 (`M1 C14`, `M2 K27 / C17`, `DESIGN.md` §9.2 `G2`)

- **원인 및 코드 근거 (PR `#591` @ `2864b02a`로 해결 및 Track D 반영)** `[이슈 확인]`, `[PR diff 확인]`, `[원본 코드 확인(gh api @ 9115511)]`:
  1. `packages/providers/src/codex/session.ts:342-355`가 `handleServerRequest`에 넘기는 `ac.risk`는 `cwd: this.opts.cwd`(세션 워크트리 루트)만 설정하고 `dir`을 비워 둔다.
  2. `packages/providers/src/codex/approvals.ts:41-54`(`item/commandExecution/requestApproval`)는 `p.cwd`(Codex 요청의 실제 작업 디렉터리)를 `ApprovalItem.cwd` 표시용으로만 쓰고 `commandRisk([...], ac.risk)`에는 넘기지 않는다. **`approvals.ts:111,120`(`item/permissions/requestApproval`) 역시 `p.cwd`가 있음에도 `permissionsRisk(p.permissions, ac.risk)`에 `dir`을 넘기지 않는다.**
  3. `packages/providers/src/policy/paths.ts:139-144`(`resolveAgainst`)는 `const base = ctx.dir ?? ctx.cwd`를 사용하므로, 명령 `p.cwd`가 `<worktree>/frontend`일 때 `> ../.trioharness-direct/...` 같은 상대 경로가 `<worktree>` 기준 한 단계 위(`$CODEDEN_HOME/worktrees/...`)로 해석되어 `codeden: true` 오탐("Writes CodeDen's own home")이 `Full` 수준까지 모든 명령을 막는다.
  4. 반면 Claude 어댑터(`packages/providers/src/claude/hook.ts:23-24`, `session.ts:452-454`)는 이미 `PreToolUse` 훅의 `cwd`가 절대 경로일 때 `shell.dir = cwd`로 갱신해 `policy.denial`/`policy.gate`에 넘긴다.

- **`DESIGN.md` §9.2 `G2` 및 `M1 C14` 보안 영향** `[문서 확인]`:
  - `DESIGN.md` §9.2 `G2`는 비-Codex 프로바이더에는 커널 샌드박스가 없어 기본 자율 수준을 `supervised`로 고정하되, **자체 샌드박스가 있는 Codex 프로바이더는 `auto`·`full` 허용 대상**으로 규정한다. 따라서 `#589`는 AgentFlow Desk에서 `auto`/`full`을 켤 수 있는 유일한 프로바이더(Codex)의 승인 UX 및 보안 분류 경계에 직결된다.
  - **역방향 보안 우회 위험(단순 `dir: p.cwd` 적용 시 금지 사항)**:
    - `p.cwd`를 검증 없이 `ac.risk.cwd`에 덮어쓰면 워크트리 루트가 확장되어 외부 쓰기가 허용되므로 **절대 `cwd`를 바꾸지 말고 `dir`에만 넣는다.**
    - 만약 `p.cwd`가 **상대 경로**이거나, **워크트리 외부 경로**(예: `/etc`, `$CODEDEN_HOME`, `~/.codex`)이거나, 워크트리 내부 심볼릭 링크를 통해 외부로 이어질 경우, `cd` 없는 상대 파일 인자(`.env`, `foo.txt`, `.`)가 워크트리 내부로 오인되거나 `p.cwd` 자체가 차단되지 않을 위험이 있다.

- **예방 가드 체크리스트 (`M1 C14`, `M2 K27 / C17`)**:
  - [x] **`commandExecution` + `permissions` 양쪽 모두 `dir` 적용**: `packages/providers/src/codex/approvals.ts`의 `item/commandExecution/requestApproval`(`commandRisk`) **및** `item/permissions/requestApproval`(`permissionsRisk`) 모두에 검증된 `dir`을 전달하되, `ac.risk.cwd`(세션 워크트리 루트)는 절대 변경하지 않는다.
  - [x] **`p.cwd` 정규화·절대경로·경계 검증 (`hook.ts:24` 정합)**: `p.cwd`가 있을 때 (1) 절대 경로인지(`path.isAbsolute` / `path.win32.isAbsolute`) 확인하고(상대 경로면 `outside_worktree`로 즉시 승인 요청 분류), (2) `p.cwd`가 워크트리/허용 루트(`isInWorkspace(p.cwd, ac.risk)` 및 `realpath` 대조) 밖이거나 `$CODEDEN_HOME`·자격 증명 경로 아래면 `dir` 신뢰로 통과시키지 않고 `outside_worktree` / `codeden` 승인을 요구한다.
  - [x] **상대 탈출(`..`) 및 심볼릭 링크 방어**: `<worktree>/frontend`에서 `../../outside`처럼 워크트리를 벗어나는 상대 경로와 `$CODEDEN_HOME`/자격 증명 파일로 향하는 경로는 `dir` 적용 후에도 반드시 `risky: true`(`asksAtEveryLevel` 포함)로 판정한다.
  - [x] **기존 `commandActions` 병행 평가 유지**: `approvals.ts:41-44`의 `[p.command ?? "", ...(p.commandActions ?? []).map((a) => a.command)]` 전수 `mostSevere` 평가를 유지한다.

- **필수 회귀 시험 (`M1 C14`, `packages/providers/test/codex-approvals.test.ts` 신규 또는 확장)**:
  1. `codex commandExecution resolves relative path against request cwd inside worktree`: `session cwd = <home>/worktrees/s1`, `p.cwd = <home>/worktrees/s1/frontend`, 명령 `echo ok > ../.trioharness-direct/proof.log`를 `auto`·`full`에서 실행 시 `codeden: false`이고 정책 승인(`decision: "accept"`)됨을 단언한다.
  2. `codex commandExecution still asks when relative path from subdir escapes worktree or hits codedenHome`: 같은 `p.cwd = <worktree>/frontend`에서 `> ../../outside.txt` 또는 `> ../../codeden.db`는 `auto`·`full` 모두에서 승인 요청(`broker.request` 호출)됨을 단언한다.
  3. `codex refuses/asks when request cwd itself is outside worktree or symlinked outside`: `p.cwd = <codedenHome>` 또는 `/etc` 또는 워크트리 밖으로 향한 심볼릭 링크 하위에서 상대 명령 실행 시 `auto`·`full`에서도 정책 승인되지 않음을 단언한다.
  4. `codex permissions requestApproval resolves relative paths against request cwd`: `item/permissions/requestApproval`에서 `p.cwd = <worktree>/frontend`, `fileSystem.write = ["../shared"]` vs `["../../outside"]`가 각각 승인/차단됨을 단언한다.

---

### 2.9 PR `#580` — 비-Latin-1(한글·macOS `U+202F`) 아티팩트 파일명 서빙 500 오류 (`M1 C1 / C13`)

- **원인 및 PR `#580` (`c71d3fe3bf543e284c451557411dd3659775ae41`) Diff 확인** `[PR diff 확인]`:
  - `GET /api/artifacts/:id`(`apps/server/src/routes/system.ts:108`)가 파일명을 `Content-Disposition` 헤더에 그대로 넣어, macOS 스크린샷 이름의 `U+202F`(narrow no-break space)나 한글·CJK·이모지 파일명에서 Node HTTP `Headers`가 Latin-1 범위 초과 예외(`500`)를 냈다. `c71d3fe3`은 Latin-1 내 악센트는 정상이며 탭·줄바꿈을 제외한 제어문자에서도 500이 발생했음을 설명한다.
  - `#580`은 `apps/server/src/routes/content-disposition.ts`를 추가해 `filename="..."`은 인쇄 가능한 ASCII(`[^\x20-\x7e]|["\\]` → `_`)로 치환하고, 변경이 발생한 경우 RFC 8187 `filename*=UTF-8''...` (`name.toWellFormed()`, `*'()` 추가 퍼센트 인코딩)을 붙인다. `af` 원장·`S-1..S-4`와 무관하며 순수 HTTP 헤더 계층이다.

- **예방 가드 체크리스트 (`M1 C1 / C13`)**:
  - [ ] **`#580` 채택 (M1 C1/C13)**: `content-disposition.ts`와 `system.ts` 변경을 유입한다(Node 24+에서 `String.prototype.toWellFormed()` 지원).
  - [ ] **헤더 인젝션 방지 확인**: 따옴표(`"`), 역슬래시(`\`), CR/LF, 제어문자, lone surrogate가 `filename`이나 `filename*`을 탈출하지 않음을 유지한다.

- **필수 회귀 시험 (`M1 C1 / C13`)**:
  1. `contentDisposition` 기존 단위 시험(`apps/server/test/content-disposition.test.ts`: macOS `U+202F` 스크린샷, CJK/이모지, `"\r\n` 인젝션)에 **한글 파일명 사례(`"화면 캡처 2026-11-21 오전 9.00.00.png"`, `"설계_요약(최종).md"`)** 를 추가해 `new Headers({ "content-disposition": header })`가 예외 없이 생성되고 `filename*` 디코딩 결과가 원문과 일치함을 단언한다.

---

### 2.10 PR `#576` & PR `#578` — macOS 내장 터미널 로그인 셸(`-l`) 및 `runner-link` 타임아웃 수정 (`M1 C1 / C6`, `M4 K18`, `M5 C24`)

- **PR `#576` (`ef08d7b842560baf509bb434e02de958079f8307`) 확인 및 `C6` 정합 (Track D 반영 완료)** `[PR diff 확인]`, `[원본 코드 확인(gh api @ 9115511)]`:
  - `packages/providers/src/util/shell-command.ts`에 `defaultShellArgs(shell, platform)`을 추가해 macOS(`darwin`)에서 기본 셸(`zsh/bash/sh/ksh/dash/fish/tcsh/csh`)이 인자 없이 열릴 때 `["-l"]`을 넘긴다(`apps/runner/src/pty/terminal-host.ts:121`). Linux/Windows 및 사용자 지정 인자(`cmd.args` 또는 `cmd.shell`)는 변경 없음.
  - **보강/가드**: `M1 C6`는 `apps/runner/src/pty/terminal-host.ts`에 **"af run 워크트리(`int-<run>`)를 `cwd`로 여는 PTY 요청을 409로 거절"** 하는 가드를 넣는다(`terminal-host.ts:114-119` 부근). `#576` 병합 시 줄 번호가 4줄 밀리므로 반드시 **`int-<run>` 거절 검사가 `defaultShellArgs` + `ptyModule.spawn` 앞에 위치**하도록 유지한다. 셸 설정 파일(`~/.zprofile` 등)은 수정하지 않으므로 `M5 C24` 규칙(`first run does not edit shell rc`)과 충돌하지 않는다.
- **PR `#578` (`b46192e5fed24ed0131fef8a78fc8f5e962d17f5`) 확인** `[PR diff 확인]`:
  - `apps/runner/test/runner-link.test.ts:150`의 stall 테스트 서버가 upgrade 요청을 읽지 않아 macOS에서 소켓 버퍼가 비워지지 않고 `close`가 안 떠 40초 타임아웃이 나던 문제를 `socket.resume()` 한 줄로 해결했다. 단언(upgrade 무응답 중 abort 시 링크가 소켓을 끊음)은 약화되지 않으므로 **`M1 C1`에서 채택**해 macOS 로컬 `pnpm test` 신뢰성을 확보한다(`IMPLEMENTER-GUIDE.md §3.3` 준수).

- **필수 회귀 시험 (`M1 C1 / C6`)**:
  1. `terminal refuses worktree cwd` (`M1 C6`): `#576` 적용 후에도 `af` run 워크트리(`int-<run>`)를 `cwd`로 전달한 `pty.open`이 `ptyModule.spawn`에 닿기 전 거절(409)되고 `spawn-log.jsonl`에 셸 spawn이 0건임을 단언한다.
  2. `runner-link abort test passes without timeout on macOS` (`#578`): `pnpm --filter ./apps/runner test -- runner-link` 연속 실행 통과 확인.

---

### 2.11 PR `#572` — `@anthropic-ai/claude-agent-sdk` `0.3.330` 상향 및 `CLAUDE_MIN_VERSION` `2.1.290` (`M1 C1 / C6 / S7 / S15`)

- **PR `#572` (`221c299b942cc01b53d6e21186a96a517cafc11e`) 실제 Diff 감사** `[PR diff 확인]`, `[원본 코드 확인(gh api @ 9115511)]`:
  - **Commit 1**: `@anthropic-ai/claude-agent-sdk` `0.3.318` → `0.3.330`, `CLAUDE_SDK_VERSION = "0.3.330"` (`claude/sdk/install.ts`), `CLAUDE_MIN_VERSION` `"2.1.250"` → `"2.1.290"` (`claude/detect.ts`).
    - 배경: Anthropic API가 최신 모델(`claude-sonnet-4-6` 등)에서 SDK `0.3.318`(`2.1.141`)에 대해 `API Error: 400 ... version 2.1.290 or newer is required`를 반환함.
  - **Commit 2**: `apps/server/src/runner/{client,hub,transport-loopback}.ts` 및 `server.ts`에 `requiredSdkVersion`을 추가해 `<home>/deps`의 SDK 버전이 `CLAUDE_SDK_VERSION`과 다르면 `findOrStartRunner`가 살아 있는 runner를 "stale"로 간주하고 `startRunnerProcess`를 호출한다.
  - **확인된 두 가지 치명적 주의점**:
    1. **Commit 2의 `findOrStartRunner` / `assertSingleInstance` 교착 결함**: `[원본 코드 확인(gh api @ 9115511)]` `apps/server/src/runner/launcher.ts:135-196`의 `startRunnerProcess`는 `stale` 인자를 `isFreshLock` 비교에만 쓰고 **살아 있는 기존 runner를 종료하지 않는다.** 한편 `apps/runner/src/lock.ts`는 `#590` 유무와 무관하게 `/health`가 응답하는 기존 runner가 있으면 **`probeRunner`가 `true`를 반환하고 즉시 `throw new Error("Another runner (pid ...) is already running for this home")`** 로 새 runner를 죽인다! 따라서 Commit 2 상태 그대로는 SDK 버전 불일치 시 서버가 새 runner 기동에 반복 실패한다. 또한 `M5 C28`에서 도는 워커를 강제로 끊지 않는 원칙과도 충돌한다.
    2. **`DESIGN.md` §12.1 `R5` 및 `M1` §2 첫날 확인 `S7` / `S15` 영향**: SDK를 `0.3.318` → `0.3.330`으로 올리면 `pathToClaudeCodeExecutable`에 넘긴 `af scope exec` 래퍼 실행 방식(`executable: "node"` 포함)이나 SDK 내부 보조 서브프로세스 생성 여부가 바뀔 수 있다.

- **예방 가드 체크리스트 (`M1 C1 / C6`, `S7` / `S15`)**:
  - [ ] **Commit 1 선별 검토 + `S7`/`S15` 첫날 확인 선행**: `M1 C1`에서 `0.3.330` / `CLAUDE_MIN_VERSION = "2.1.290"`을 들일 경우(또는 모델 API 400 발생 시), **`M1` §2 `S7`(셸 래퍼 통과 + npm `executable: "node"`), `S15`(보조 호출 인자 로그)** 를 `0.3.330`으로 즉시 재확인한다. (실패 시 멈추고 묻는다 — `M1.md` §2 `S7`.)
  - [ ] **`#584`와 `claude/detect.ts` 병합 조정**: 두 PR 모두 `packages/providers/src/claude/detect.ts` 상단을 고치므로, `CLAUDE_MIN_VERSION` 값은 최신 요구선(`"2.1.290"`)으로 일원화한다.
  - [ ] **Commit 2(`requiredSdkVersion` 무중단 재시작) 미채택 또는 `shutdown` 선행 보강**: Commit 2의 결함 있는 `findOrStartRunner` 재시작 분기는 그대로 채택하지 않는다. 만약 SDK 교체 시 runner를 내려야 한다면 (a) 활성 `af` 워커가 없을 때만 `requestShutdown` / `drain`으로 기존 runner를 정상 종료한 뒤 새 runner를 띄우거나, (b) `M5 C28` 번들 갱신 시점에만 명시적으로 처리한다.

- **필수 회귀 시험 (`M1 S7 / S15 / C6`)**:
  1. `S7/S15 wrapper passthrough on sdk 0.3.330`: 가짜 `claude` 셸 래퍼(`exec "$@"`)와 npm 래퍼(`executable: "node"`)로 SDK `0.3.330` `query()`를 띄워 모든 자식 PID가 `af scope exec` 게이트를 거치고 보조 무인가 호출이 없음을 확인한다.
  2. `sdk upgrade restart stops existing runner cleanly before starting new one` (Commit 2 유사 경로 도입 시): 살아 있는 runner가 구 SDK를 쥔 상태에서 재기동 경로가 돌 때 `Another runner is already running` 실패 루프에 빠지지 않고 기존 runner 정상 종료 후 새 runner가 연결됨을 단언한다.

---

### 2.12 `#574` + PR `#577` (`#587` 종료) — 프로젝트 아카이브 vs `af project remove` (`M1 C7 / C13 / K12`)

- **실제 Diff 감사 및 충돌 분석** `[이슈 확인]`, `[PR diff 확인]`, `[원본 코드 확인(gh api @ 9115511)]`, `[문서 확인]`:
  - `#587`(`246b69fe`)은 미병합 상태로 `CLOSED` 되었고, 동일 저자의 **`#577` (`e51481eda83a9d8418fc6f851e6df38f6c9bc945`, 19개 파일)** 로 단일화되었다.
  - 동작 방식: 웹 UI 사이드바 메뉴에 `Archive project`와 확인 모달(`ArchiveProjectDialog`)을 달아 CodeDen의 **`DELETE /api/projects/:id`**(`apps/server/src/routes/projects.ts:72-75` → `ProjectService.archive`)를 호출해 서버 SQLite `EventStore`에 `project.archived`를 기록한다. `#577`은 `e51481ed`에서 `ACTIVE_SESSION_STATUSES`(`created`, `queued`, `starting`, `running`, `waiting`)가 있으면 `ProjectService.archive`가 `409 project_has_active_sessions`로 거절하도록 보강했다.
  - **AgentFlow Desk 계약(`S-2`, `S-4`, `M1 K12`, `E-11`)과의 정면 충돌**:
    1. AgentFlow Desk의 프로젝트 목록 진실 원천은 **`<state>/control.jsonl` (`project.added` / `project.removed`)** 이며(`CONTRACTS.md §15.2, §16.3, §25.3`), 서버 DB는 원본이 아니다(`S-4`, `M1 E-3`).
    2. `DELETE /api/projects/:id`(`project.archived`)를 그대로 호출하면: (a) `<state>/control.jsonl`에서 제거되지 않아 `af project list` 및 `af status --all --board`에 계속 남고, 서버 DB 삭제(`E-3`) 시 되살아나며(`P2`/`P7` 위반), (b) `WorktreeCleanup`이 CodeDen 방식으로 워크트리를 지우려 든다(`af project remove`는 **원장·run·워크트리·kit를 보존**, `CONTRACTS.md §16.3`). 반면 `af project remove`는 끝나지 않은 run과 `queued` 요청 모두를 `2 project_busy`로 거부한다(`M1 K12 test_project_remove_refuses_busy`).
    3. 또한 `#577` `useProjectActions().archive`는 `setProjects(...)`로 **낙관적 UI 삭제**를 수행해 `M1 C13` 규칙(*"화면은 상태를 만들지 않는다. 낙관적 표시를 하지 않고 다음 스냅숏을 기다린다"*)에 위배된다.

- **예방 가드 체크리스트 (`M1 C7 / C13`)**:
  - [ ] **`DELETE /api/projects/:id` 백엔드 경로 미사용/차단 (`C7`)**: CodeDen의 `project.archived` 경로를 `af` 프로젝트 목록 조작에 쓰지 않는다.
  - [ ] **UI 패턴만 `POST /api/af/project-remove` (`af project remove <id>`)로 이식 (`C13`)**: `#587`의 사이드바 row menu + 확인 모달 + 현재 열린 프로젝트 페이지 벗어나기(`showsProject` 패턴)만 채택하고, 실행은 `routes-table.ts`의 **`project-remove`**(`af project remove <id>`) 한 번만 부른다.
  - [ ] **정직한 안내 문구 및 무-낙관적 갱신**: 모달 설명에 *"목록에서 제외되며 원장·run·워크트리는 보존됩니다(다시 추가하면 같은 id로 복원)"* 을 명시하고, `af`가 `project_busy`(미완료 run 또는 `queued` 요청 존재)를 돌려주면 오류를 표시하며, 성공 시 즉시 로컬 배열을 덮어쓰지 않고 다음 `af status --all --board` 스냅숏을 기다린다.

- **필수 회귀 시험 (`M1 C7 / C13 / E-11`)**:
  1. `project remove route uses af project remove and forbids legacy archive`: 사이드바 프로젝트 제거 액션이 `POST /api/af/project-remove`만 호출(`af-calls.jsonl` 1줄: `project remove <id>`)하고 서버 SQLite에 `project.archived`를 기록하지 않으며, 미완료 run 또는 `queued` 요청이 있으면 `project_busy`로 거부됨을 확인한다(`E-11` 6번 정합).
  2. `removed project stays consistent across cli and ui after db wipe` (`E-3`/`E-11`): 앱에서 제거한 프로젝트가 `af project list`에서 사라지고, 두 DB 삭제 후 재기동해도 목록에서 빠진 상태를 유지하며, run/워크트리는 디스크에 보존됨을 확인한다.

---

### 2.13 `#589` + PR `#591` — Codex 승인 경로 명령 `cwd` 해석 정합 (`M1 Track D & C14`, `DESIGN.md §9.2 G2`)

- **원인 및 PR `#591` (`2864b02a78cacd608f0249d17afde2ceac4c6c4d`) 대조 감사** `[PR diff 확인]`:
  - `#589`에서 제기된 결함: Codex 승인 요청(`approvals.ts`)에서 상대 경로를 명령 `cwd`(`p.cwd`)가 아닌 세션 워크트리 루트(`this.opts.cwd`) 기준으로 오판해 하위 폴더 상대경로(`../...`)가 워크트리 상위 탈출로 오진되거나 반대로 허위 승인될 수 있었다.
  - PR `#591`은 `packages/providers/src/codex/approvals.ts`에서 명령 `p.cwd`를 안전하게 검증해 `RiskContext.dir`로 넘기고, 워크트리 상위 탈출(`../../x.log` 등)은 `auto`/`full`에서도 정확히 차단하며, 하위 디렉터리 내 상대경로(`../proof.log`)는 워크트리 내부로 정상 인정한다.
- **AgentFlow Desk 적용 및 검증**:
  - `packages/providers/src/codex/approvals.ts`의 C14 하드닝(`splitSegments`, `realRootPath`, `resolveRealPath`, `MAX_SYMLINK_HOPS`)을 온전히 보존하면서 `#591` 회귀 케이스를 `packages/providers/test/codex-policy.test.ts`에 추가해 검증 완료 (`9 passed`).

---

### 2.14 PR `#592` — macOS 데스크톱 로그인 셸 `PATH` 상속 (`M1 Track D`, `M1 C6 / E-6`)

- **원인 및 PR `#592` (`0c7d11b20ab908379bc92e4b32e58bdbdecdc486`) 대조 감사** `[PR diff 확인]`:
  - macOS GUI 앱(Dock/Finder)에서 띄운 Electron 데스크톱 앱은 `launchd` 최소 `PATH`만 상속받아 Homebrew, nvm, asdf 등 사용자 개발 도구 경로가 누락되는 문제가 있었다.
  - `#592`는 `apps/desktop/src/main/server-process.ts`에서 `macLoginPath()`를 실행하여 로그인 셸(`$SHELL -i -l -c "command printf '\0%s\0' \"$PATH\""`)의 `PATH`를 추출한 후 자식 서버 프로세스 fork 옵션의 `env.PATH`로 주입한다.
- **AgentFlow Desk 격리 및 불변식 준수**:
  - `process.env.PATH`를 프로세스 내에서 직접 변조하지 않고 오직 자식 프로세스 `fork` 옵션의 `env`에만 주입한다 (`expect(process.env.PATH).toBe(systemPath)` 불변식 검증).
  - `af` 카드 워커의 실행 `PATH`는 `E-6` 규약에 따라 run의 `scope.json`에 핀된 `path_env`(`CONTRACTS.md §5.4 L429`)를 엄격히 사용하므로 본 상속은 데스크톱 서버 기동 보조에 국한된다. `apps/desktop/test/server-process.test.ts` 통과 (초기 5개 테스트 + 신규 PATH/취소 회귀 테스트 포함 12개 테스트 전수 통과).

---

### 2.15 PR `#597` — macOS Electron 패키징 `dist` 경로 정합 (`M1 Track D / M5 C24`)

- **원인 및 PR `#597` (`9aa5210719e7f3e91d1d5a4b58aad80a17e5ed01`) 대조 감사** `[PR diff 확인]`:
  - `#558`에서 보고된 macOS `pnpm desktop:build` 시 "corrupted Electron dist" 오류를 해결하기 위해 `apps/desktop/scripts/package.mjs`의 `electronDist` 계산 방식을 `join(dirname(require.resolve("electron/package.json")), "dist")`로 교정.
- **AgentFlow Desk 검증**:
  - `apps/desktop/scripts/package.mjs`에 반영 완료. `lint-no-comments.py` 통과 (불필요한 주석 누락/추가 없음).

---

### 2.16 `#599` + PR `#604` — 러너 스트리밍 응답성·배치 저널·하트비트·유계 스냅숏 (`M1 Track D / runner / server / web`, `9bc3d124`)

- **원인 및 PR `#604` (`9bc3d1240d1d8093e8ea4192a24bb213a3e6e157`) 감사** `[이슈 확인]`, `[PR diff 확인]`, `[코드 확인]`:
  - `#599`: macOS arm64 환경에서 7개 동시 스트리밍 세션 실행 중 러너 메인 스레드가 스트림 읽기/저널 I/O에서 단일 코어 ~100% CPU를 지속하며 데스크톱 UI가 무응답 프리즈되는 현상.
  - 또한 포크의 `m1/upstream-codeden-sync`에 먼저 들어온 `#590` 건별 `append()` 내 `fsyncSync(fd)`가 `test/journal-cost.test.ts` (`do not rewrite the journal and its state on every ack`, 2,000건 append)에서 5초 타임아웃 실패를 유발하고 있었다.
- **PR `#604` + `#590` 락 펜싱 통합 반영 내역 (`m1/upstream-codeden-sync`)** `[코드 확인]`:
  1. **Runner 저널 배치 & 복구 정지 (`app/apps/runner/src/journal.ts`, `runner.ts`, `connection.ts`)**:
     - `queueDelta()`/`flushDeltas()`로 동일 이벤트 루프 턴의 `item.delta`를 최대 16건(`STREAM_BATCH_ENTRIES`) 또는 128 KiB(`STREAM_BATCH_BYTES`) 단위로 `writeSync` 배치 기록하고, 기록 성공 후에만 `onAppend`로 전송(비-delta 이벤트는 `append()`가 선행 flush해 순서 보존).
     - 짧은 쓰기는 남은 바이트부터 이어 쓴다. 쓰기 오류 시 온전히 기록된 이벤트 뒤의 불완전한 줄을 같은 잠금 안에서 잘라내며, 롤백 오류도 전파한다. `onAppendError` 또는 `onPersistError`로 실패한 러너를 종료하고, `disable()`에서 대기 중인 `flushTimer`/`pending`을 비운다.
     - `monitorEventLoopDelay({ resolution: 20 })` 기반 60초 간격 `runner diagnostics` 로그(`eventLoopMaxMs`, `appendCount`, `appendMaxMs`, `replayMaxMs`, `journalQueuedBytes`, `socketQueuedBytes`) 추가.
  2. **서버 `RunnerClient` `responsive` 하트비트 & 웹 상태 표시 (`app/packages/contracts/src/ws.ts`, `app/apps/server/src/runner/client.ts`, `app/apps/web/src/lib/runner-status.ts`, `sidebar-footer.tsx`)**:
     - 임시 `lastError` 변조를 제거하고 PR `#604`의 `RunnerConnectionStatus.responsive` 필드 및 5초 간격 `ping` / 10초 `pong` 타임아웃(`HEARTBEAT_INTERVAL_MS`/`HEARTBEAT_TIMEOUT_MS`, 최신 `heartbeatId` 일치 시에만 복구)으로 일원화. 연결 종료/중단 시 `responsive: undefined` 및 타이머 해제(`onResponsivenessChange` 중복 호출 방지).
     - 사이드바 푸터에 `role="status"` 및 `"Runner unresponsive"` 상태 표시.
  3. **유계 SQL 트랜스크립트 스냅숏 & 딥링크 (`app/apps/server/src/services/sessions/snapshot.ts`, `app/packages/contracts/src/ws.ts`, `app/apps/web/src/{components/inbox/inbox-entry,components/thread/thread-view,components/workbench/child-thread-panel,lib/queries}.ts`)**:
     - `sessionSnapshot()`이 `turns=N` 조회 시 전체 `turns`/`threads`를 싣지 않고 SQL `LIMIT`와 `(startedAt, rowid)` 커서로 페이지와 `earlierTurns`만 계산하며, 범위 밖 딥링크(`q.item`)는 별도 `SessionSnapshot.focused` 페이지로 반환(`Earlier turn` / `Back to latest` UI).
- **포크 검증 결과** `[코드 확인]`:
  - `packages/contracts/test/api.test.ts` (`23 passed`), `apps/runner/test/{journal-cost,runner-takeover,runner-link,workspace-fs}.test.ts` (`32 passed`, `journal-cost.test.ts` 10 tests 115ms), `apps/server/test/{content-disposition,runner-exec-transport,runner-heartbeat,session-snapshot-size}.test.ts` (`18 passed`), `apps/web/test/runner-status.test.ts` (`4 passed`), `pnpm -r run typecheck` 및 `lint-af-boundaries.mjs` 통과.

---

### 2.17 `#595` & `#598` — PM / Orchestrator 모델 전환 및 대화 새로고침 (`M2 C16 / M3 C21`)

- **이슈 분석** `[이슈 확인]`:
  - `#595`: 쿼터 초과(429/spend limits) 시 PM/Orchestrator가 실패한 프로바이더에 묶여 모델을 변경하지 못함 (`#570`/`#581` 연관).
  - `#598`: PM 및 Orchestrator 세션이 너무 길어지거나 고착되었을 때 내구성 있는 상태(노트, 일정, 인박스)를 유지하며 새 대화를 시작("Start fresh")할 수 있는 기능 요청.
- **AgentFlow Desk 설계 연계 (`M2 C16`, `M3 C21`)**:
  - AgentFlow Desk에서 PM과 Orchestrator는 `af scope exec --role pm` 및 `af scope exec --role orchestrator` cgroup 잎에서 실행된다.
  - 모델 변경 또는 새 대화 시작 시 `invoke.ts`를 경유해 **`af scope end --role <role>`** 로 역할 cgroup 잎을 명시적으로 종료하고, `ProjectionDb` 및 원장의 진행 중 워커 run(`run-*/worker-*`)에 일절 영향을 주지 않으면서(`X32`, `X35`) 새 모델/새 세션으로 클린 재기동한다.

---

### 2.18 `#601` (보안 분류기 감시) & `#603` (동시 활성 세션 상한 `max_live_runs`, `M1 C14`, `M2 K14 / C17`, `M3`)

- **`#601` (`security`, 비공개 취약점 보고 요청)** `[이슈 확인]`:
  - 명령 위험 분류기(`command risk classifier`) 보안 취약점 제보를 위해 upstream에 private vulnerability reporting 활성화를 요청한 이슈(세부 취약점은 비공개).
  - **AgentFlow Desk 방어 태세 (`M1 C14` / `DESIGN.md §9.2 G2`)**: `[문서 확인]` `af` 카드 워커는 기본적으로 `supervised`로 고정되어 모든 명령·파일 변경이 사용자 승인/게이트를 거치므로 `auto` 분류기 우회 노출이 차단되어 있다. 다만 upstream에서 `#601` 후속 패치 PR이 열리거나 보안 공지가 나오면 즉시 `packages/providers/src/policy/`와 `codex/approvals.ts`를 재감사해 선별 유입해야 한다.
- **`#603` (`limits.maxActiveSessions` + 대기열)** `[이슈 확인]`, `[문서 확인]`:
  - 사용자·PM·Orchestrator가 시작한 세션에 동시성 상한이 없어 여러 프로젝트에 걸쳐 수십 개가 동시에 뜨며 `#599` 러너 포화·데스크톱 프리즈를 재발시키는 문제.
  - **AgentFlow Desk 설계 매핑 (`M2 K14` / `C17` · `M3`)**:
    - [ ] **단일 코어 게이트 준수**: 동시성 상한과 대기는 CodeDen 서버 DB(`SessionLauncher`)가 아니라 **`af` 제어 원장/CLI (`af start` Step 7, `project.config` `max_live_runs` 기본 2)** 에서 집행한다(`S-1`–`S-4`).
    - [ ] **제어 계층 예외 유지**: `#603` 제안과 마찬가지로 `PM`/`Orchestrator` 역할 스코프는 동시 실행 상한에서 제외해 제어 계층 교착을 막는다.
    - [ ] **M3 다중 프로젝트 확장 유의**: 프로젝트별 `max_live_runs` 외에 전역 머신 보호용 합산 상한을 둘 경우에도 `ProjectionDb`나 서버 메모리가 아닌 `af` 전역 상태/설정 계약 확장(`design-change`)을 통해서만 추가한다.

---

## 3. 범위 외 / 병합 대기 / 거부 항목 (`#552`, `#553`, `#554`, `#562`, `#563`, `#564`, `#566`, `#567`, `#571`, `#573`, `#575`, `#579`, `#585`, `#586`, `#593`, `#594`, `#596`, `#600`, `#602`, `#605`, `#606`, `#607`)

| 번호 | 내용 | 판정 | 설계 근거 및 기록 사항 |
|---|---|---|---|
| **`#567`** | Claude in Chrome (`mcp__claude-in-chrome__*`) 노출 요청 | **거부/범위 밖** (**기본 거부**) | `[문서 확인]` `IMPLEMENTER-GUIDE.md` §3.5 및 `DESIGN.md` §9.3(자격 증명 분리 `K1`–`K5`): 로그인된 일상 Chrome 세션·쿠키를 자율 워커/PM에게 노출하는 것은 보안 경계 위반이다. `M1 C6`에서 러너 브라우저(`launcher.ts`)도 끄고 `DESIGN.md` §10.1에서도 브라우저 MCP 도구를 축소한다. 웹 검증은 M6 E2E의 격리된 브라우저 캐시(`PLAYWRIGHT_BROWSERS_PATH`)로만 수행한다. |
| **`#563`** (`#553`, `#550`) | Windows Auto 분류기(`popd`/`Pop-Location`, `cmd start` 타이틀·`/d`, `Start-Process` 셸 파이프) | **병합 대기** | `[PR diff 확인]` `[문서 확인]` `#563`이 `#553`을 대체했다. `IMPLEMENTER-GUIDE.md` §2.2 및 `DESIGN.md` §3.7 추종 규칙에 따라 **upstream `main` 병합본을 기다린 뒤** `risk.ts` 줄 인용과 함께 반영한다. |
| **`#552`**, **`#571`**, **`#579`**, **`#573`** | Factory integrator(`#552`), Factory `tests` 체크 오탐(`#571`/`#579`), Giga-Factory(`#573`) | **거부/범위 밖** | `[이슈 확인]` `[PR diff 확인]` `[문서 확인]` `DESIGN.md` §3.4 `T9` 및 `M1 C1` (`afdesk-flags.ts`)에서 Factory 전체를 비활성화한다. 에이전트 거부 복구는 `M1 C6`/`C11`로, 다중 프로젝트 오케스트레이션(`#573`)은 `M3 C21`/`C22`(`Orchestrator → PM → 카드`, 완료는 `run.done`)로 이미 대체됐다. |
| **`#575`** | `.github/ISSUE_TEMPLATE/*` 및 `docs/troubleshooting.md` | **거부/범위 밖** | `[PR diff 확인]` `[문서 확인]` `IMPLEMENTER-GUIDE.md` §2.2·`M1 C1`에 따라 포크 첫 커밋에서 `.github/workflows/`와 CodeDen 브랜딩 템플릿을 제거/정리한다. |
| **`#585`**, **`#586`** | OpenCode 커스텀 `9Router` 모델 `"Model unavailable"` 및 접두사 없는 ID | **거부/범위 밖** | `[이슈 확인]` `[PR diff 확인]` `[문서 확인]` `DESIGN.md` §6.5에 따라 af 워커 프로바이더는 `claude`, `codex`로 고정된다. 단, "접두사/형식 불일치 모델 ID를 기본 모델로 무음 fallback 금지 및 설정 오류를 일시적 재시도로 분류 금지" 교훈은 `M2 C17` 프리셋·어댑터 가드로 참고한다. |
| **`#566`** | Google Antigravity CLI (`agy acp --process-per-session`) 내장 프로바이더 | **거부/범위 밖** (M1–M4 범위 외 백로그) | `[문서 확인]` `DESIGN.md` §6.5는 M0–M4 워커를 `claude`, `codex`로 고정한다. 향후 검토 시 유의점: (1) `initialize` 시 `mcpCapabilities` 활성화를 위해 `--process-per-session` 필수, Gemini CLI 전용 플래그(`--acp`, `--admin-policy`) 전달 금지 (2) 자체 read-only 모드가 없어 호스트 정책 + OS 샌드박스 강제 필수 (3) **`#566` 본문은 스킬 경로를 `~/.gemini/config/skills/<name>/`로 적었으나 로컬 Antigravity CLI 설치 경로는 `~/.gemini/antigravity-cli/skills/<name>/`이므로 구현 시 실측 재확인 필요.** |
| **`#562`**, **`#554`** | Pi.dev 지원(`#562`), Gemini 로그인 기반 이미지 생성(`#554`) | **거부/범위 밖** (M1–M6 범위 외 백로그) | `[이슈 확인]` M0–M5 안정화 이후 추가 프로바이더 수요 시 `tools.lock.json` + `af scope exec` 계약에 맞춰 별도 검토. |
| **`#564`** | 웹 UI 다국어 지원(`react-i18next`, `pt-BR` 우선) | **거부/범위 밖** (M1–M6 핵심 안정화 후) | `[이슈 확인]` 도입 시에도 `entry-chunk` 제한을 유지하고, **`af` CLI 출력·원장·제어 원장·서버 오류 코드는 결정성·바이트 동일성(`E-1`–`E-12`)을 위해 영문/고정 코드로 유지**하며 번역은 순수 웹 프레젠테이션 레이어에 국한한다. |
| **`#593`** | Factory PM hold 도구 및 stop 누적 auto-pause 차단 요청 | **거부/범위 밖** | `[이슈 확인]` `DESIGN.md` §3.4 `T9` 및 `M1 C1`에서 Factory를 비활성화함. AgentFlow Desk는 `af` 원장과 카드 상태(`af start`, `card pause`, `card claim`)로 작업을 제어하므로 Factory auto-pause 메커니즘 자체가 불필요하다. |
| **`#594`** | Tailscale Serve HTTPS 프록시 멀티 오리진 지원 | **보류/거부** | `[PR diff 확인]` AgentFlow Desk는 데스크톱 로컬 루프백(`127.0.0.1`) IPC 중심 아키텍처이며, 외부 원격 HTTPS 프록시 확장은 M1–M5 범위 외다. 향후 검토 시에도 단일 코어 `af` 경계와 인증 격리를 침해하지 않아야 한다. |
| **`#596`** | 프로젝트 그룹 공유 스킬 및 공유 메모리 (PR `70fc3b02`, 84개 파일) | **거부/범위 밖** | `[PR diff 확인]` AgentFlow Desk의 프로젝트 간 상태 격리는 핵심 불변식이다(`K12` state root, `S-1`–`S-4`). 크로스 프로젝트 조율은 `M3 C21`의 Orchestrator를 통해서만 명시적으로 중계되며, 서버 SQLite 기반 공유 그룹·메모리는 허용되지 않는다. |
| **`#600`**, **PR `#607`** | Claude in Chrome Browser Operator (`--chrome`, `89a3d0ef`) 세션 기동 | **거부/범위 밖** (**기본 거부**) | `[이슈 확인]` `[PR diff 확인]` `[문서 확인]` `IMPLEMENTER-GUIDE.md` §3.5 및 `DESIGN.md` §9.3 자격 증명 분리 위반(`#567`과 동일). 사용자의 개인 Chrome 프로필·쿠키를 에이전트 세션에 노출하는 것은 금지된다. `#600` 본문 확인 결과 Claude Agent SDK(`sdk-ts`)는 `--chrome`/`CLAUDE_CODE_ENABLE_CFC=1` 없이는 `claudeInChromeDefaultEnabled`를 무시하므로 PR `#607`을 채택하지 않는 것만으로 차단된다. |
| **`#602`** | 워크트리 세션 전용 토큰 세이버 훅 (`UserPromptSubmit`/`SessionStart`) | **거부/범위 밖** (백로그) | `[이슈 확인]` `[문서 확인]` 불변식과 무관한 Class B 선택 보조 기능(`DESIGN.md` §3.6). M1–M5 범위 외이며 도입 검토 시에도 워커 프롬프트/훅 결정성·`S15` 규약을 해치지 않아야 한다. |
| **`#605`**, **`#606`** | Automations 공유 프로젝트 최근 run 혼선(`#605`) · launch 실패 시 거짓 `"Run started"` 토스트(`#606`) | **비활성/범위 밖** (`M1 C1 T9`) | `[이슈 확인]` `[코드 확인]` `apps/server/src/afdesk-flags.ts`에서 `DEFAULT_AFDESK_FLAGS.automations = false`(`T9`)로 비활성화되어 포크 UI·런타임에 노출되지 않는다. 향후 M3+에서 Automations를 켤 경우 착수 전 `automation-service.ts:242`/`runs.ts:79` 프로젝트 스코프 필터(`#605`)와 `automations.ts:110`/`use-automation-actions.ts:84`/`automation-new.tsx:100` 실패 결과 표시(`#606`) 수정을 필수 선결 조건으로 둔다. |

---

## 4. 미확인 — 추론 제외

다음 항목은 Track U의 격리 규칙 및 현재 저장소 상태(`app/` 포크 미반입) 때문에 직접 확인·실측하지 못했으며, 추론으로 채우지 않고 M1 착수 이후 실측 대상으로 유보한다.

1. **`git merge-tree` 실제 병합 충돌 실측**: 현재 `agentflow-desk`에는 CodeDen 포크(`app/`)가 아직 반입되지 않았으므로(`M1 C1`에서 `911551159b` 반입 예정), `#559` + `#584` + `#572` + `#576` + `#578` + `#580` + `#590` + 선별 보강분(`#581`–`#583`, `#587`)을 동시에 얹었을 때의 정확한 파일별 병합 충돌 및 SPEC 줄 번호 이동량은 **M1 `C1` 착수 시점에 `git merge-tree`로 실측**해야 한다(`IMPLEMENTER-GUIDE.md` §2.2, §5의 11번).
2. **`@anthropic-ai/claude-agent-sdk@0.3.330` (`#572`) 런타임 행위 (실측 완료 @ `0.7.8` 동기화)**:
   - `sdk@0.3.330` (`claudeCodeVersion: "2.1.330"`, Commit 2 `requiredSdkVersion` 제거본 `#572 @ e91ece8ce8`)을 설치해 `sdk.mjs:164`를 직접 확인했다: `pathToClaudeCodeExecutable`(`l`) + `executable`(`s`) 조합(`let vt=Rrt(l),un=vt?l:s,gt=vt?[...i,...ne]:[...i,l,...ne]`)을 `spawnClaudeCodeProcess(Ue)`로 그대로 전달해 `S7`/`S15` 규약을 유지한다.
   - 주의: `pnpm-lock.yaml`의 `@anthropic-ai/claude-agent-sdk` 버전만 `0.3.330`으로 갱신되었고, `CLAUDE_MIN_VERSION`은 `"2.1.290"`을 유지한다.
3. **`#589` upstream PR 동향**: 2026-11-22 기준 `#589`에 대한 수정 PR `#591` (`2864b02a`)이 확인되어 `M1 Track D` 및 `C14`에 선제 반영·검증을 완료했다.
4. **macOS 실기기 재현 (`#590`, `#576`, `#578`, `#580`, `#592`, `#597`, `#599`/`#604`)**: `#590`, `#592`, `#599`/`#604` PR/이슈 본문 자체도 실제 macOS 데스크톱 앱과 실 Claude/Codex 에이전트 조합은 미검증 상태임을 명시하고 있으며, 우리 쪽 M1/M4/M5 수락에서도 가짜 프로바이더·`AF_SEAM_BIN` 시험과 macOS 실기기(`K18`, `C26`) 확인을 분리해 검증해야 한다.
5. **로컬 포크 상태**: CodeDen 포크(`app/`)는 `m1/upstream-codeden-sync` 워크트리에 반입·동기화되어 있으며, §2.2의 `agentFlow:crates/af-cli/src/tools.rs` 감사 내용은 기존 문서에서 이관해 유지한 것이다.

---

## 5. 참고 자료 및 1차 출처

- R16 추가 감사 (2026-11-23): GitHub API에서 `refs/heads/main`과 `refs/pull/{580,581,582,583,584,610}/head`를 확인했다. [#608](https://github.com/leonvanzyl/codeden/issues/608), [#609](https://github.com/leonvanzyl/codeden/issues/609), [#610](https://github.com/leonvanzyl/codeden/pull/610), [#611](https://github.com/leonvanzyl/codeden/issues/611).

- **CodeDen `0.7.8` 선별 동기화 (2026-11-23 watermark `1341dd14d9e9bf05ec991e01f2f2ddfff8e28cbf`, PR `#616..#641`)**:
  - **반영 완료**: `#582` (`aaa88754be`), `#583` (`c7cdfadab0`), `#586` (`0929e159e0`), `#553` (`a33b082546`), `#577` 백엔드/사이드바(`5a3a38a007` — 단 `af` 프로젝트에서는 `Archive project` 메뉴·다이얼로그·`setProjects` 낙관적 제거 및 `DELETE /api/projects/:id` 호출을 차단하고 `legacyGuard.assertProjectDeleteAllowed` `409 af_project_managed`를 유지), `#618` (`0e2e98590a`), `#620` (`b166e349c2` — `LockGuard`/`RunnerOwnership`/`DeltaBatcher` 유지하면서 `handOver()`·closing takeover 무기록·`checkpointsStopped`·`superseded ? 0 : closeGraceMs`·`503` 통합), `#617` (`2a09bf9960`), `#619` (`cb36ab34ad` — `WINDOWS_CWDS`/`parseWindowsCwds` 제거 + `inside` 통합), `#572` (`e91ece8ce8`), `#630` (`9e67d05abb`), `#621` (`c2b4449386` — 단 `codex/approvals.ts`는 C14 `classifyRequestCwd` 외부 worktree 강제 차단(`outside_worktree`)을 유지), `#610` (`1dac711795`, `tokenSaver` 기본 `"off"`), `#581` (`8994e827f3` — `RoleSessions` `autonomy: "supervised"` 유지), `#631` (`d4464634a7`), `#633` (`d83b00fde9`), `#634` (`363c3fdfb8`), `#626` (`1cfb1c5bdd`), `#632` (`5b290ec4df` — `prepareAttachments`/`discardUncommitted`/`realFilePath` 원자성 + `safeFileName` 디렉터리 격리 통합), `#635` (`bbc44e05bd`), `#637` (`2523d7d1ae`), `#636` (`0005dc9b32`), `#638` (`f16f740d6a`), `#639` (`f29a397a52`), `#640` (`c44877c622`), `1341dd14d9` 버전 메타데이터(`0.7.8`). 기반영분 `#578`, `#580`, `#584`, `#590`, `#591`, `#592`, `#597`과 `app/UPSTREAM` 정합 완료; 미병합 포크 기능 `#576 @ef08d7b8`·`#604 @9bc3d124` 유지.
  - **제외(`afdesk-flags.ts` / 범위 외)**: `#616` (`0c422a607b`, automations), `#579` (`eb4d63a882`, factory), `#552` (`084d8f857d`, factory), `#628` (`4f2c04c68b`, factory), `#575` (`46599b6843`, issue template), `#594` (`5032caa6d1`, Tailscale remote), `#641` (`3a346cab80`, self-update npm env).

- **CodeDen `0.7.9` 및 신규 PR·이슈(`#642`–`#648`, `#604` 갱신, `#576` 종료) 후속 동기화·감사 (2026-11-24 watermark `774f02fafa9a13e6701e6350b3742d34e8995201`)** `[이슈 확인]` `[PR diff 확인]`:
  - **반영 완료 (`PORT / FIX`)**:
    - **`#642` (`217745ea05`, MERGED -> `0.7.9` `774f02fafa`)**: 인터프리터 원라이너(`python -c`, `node -e`, `ruby -e`, `perl -e`, `php -r`)·stdin 스크립트·PowerShell `System.IO` 경로 리터럴을 직접 읽기로 분류하고, Perl/Ruby/PHP 백틱/`qx`/`%x`/pipe `open`/`shell_exec`/`proc_open`/`Open3`, 패키지 매니저(`pnpm`/`yarn`/`bun`/`npm run`)의 파일·셸·인터프리터 도구, 추가 래퍼(`wsl`, `conda run`, `mise exec`, `hatch run`, `pipenv run`, `direnv exec`, `doppler run`, `cross-env`, `fakeroot`, `unshare`, `runuser`, `gosu`, `script -c/-qc`, `su -lc`, `tmux new`, `screen`, `dotenv`, GNU `parallel`, `at`, `batch`), `crontab` 변경 분류 및 정규식 역추적 방지 반영(`packages/providers/src/policy/*`, `risk-code-reads.test.ts`, `risk-runners-wrappers.test.ts`). `0.7.9` 버전 메타데이터(`packages/contracts/src/version.ts`, `apps/cli/package.json`, `apps/desktop/package.json`) 및 `app/UPSTREAM` 동기화 완료(의존성 변경 없음 -> `THIRD_PARTY_NOTICES.txt` 변경 불필요).
    - **`#604` 갱신 (`9bc3d124` -> `9390a1017e0a691edf8b6134983ca48a24cc2a5d`, OPEN)**: `1d00903c`(배치 픽스처 시딩) + `9390a101`(저널 append 실패 시 `cancelPersist()` 즉시 취소, 늦은 `ack()` 무시, `persist()` 조기 반환, 스트리밍 타이머 append 오류 시 깨끗한 runner 종료 회귀 시험) 반영 및 `app/UPSTREAM` 갱신.
    - **`#646` (`37df80f6c7c0dcfc97b1eed74ebdaf85d1fa3ba1`, OPEN, 선별 유입 + AgentFlow Desk 브랜딩 정합)**: 데스크톱 창 로드 재시도·렌더러 크래시 복구 페이지·`ServerProcess` fd 누수(`closeSync(out)`) 및 60초 시작 타임아웃·종료 진단 허용목록(`Diagnostics`, 비밀/로그/경로/URL 배제, `0o600`)·`Help > Export Diagnostics` / `Retry Loading AgentFlow Desk`·CLI/서버/러너 종료 코드 `1` 전파 및 중복 시그널 가드·`drain` 실패 처리·웹 루트 `AppErrorBoundary` 및 지연 로딩 폴백 반영(`M5 C25` AgentFlow Desk 브랜딩 및 기존 `connectAbort`/`startingServer`/`DEFAULT_AFDESK_FLAGS.selfUpdate`/`onShutdown(error)` 불변식 유지). `app/UPSTREAM`에 `upstream-unmerged: #646 @37df80f6c7c0dcfc97b1eed74ebdaf85d1fa3ba1` 고정.
  - **상태 갱신·감시**:
    - **`#576` (`ef08d7b8`, `CLOSED` unmerged, 2026-11-23T06:36:18Z)**: upstream이 `#592`(데스크톱 인터랙티브 로그인 셸 `PATH` 상속)로 대체하여 미병합 종료함. 포크의 기존 `defaultShellArgs` 및 테스트 호환성은 유지하되 `app/UPSTREAM`에 종료 사유를 명시했다.
    - **`#601` (OPEN, 2026-11-23T06:17:50Z)**: 소유자가 private vulnerability reporting을 활성화했으며, 이어진 보안 분류기 강화(`#637`, `#639`, `#640`, `#642`)를 모두 반영했다. `M1 C14`(`supervised` 기본 + `classifyRequestCwd`) 감시 유지.
  - **제외 / 가드 유지 (`EXCLUDE / GUARD`)**:
    - **`#643` (CLOSED) / PR `#644` (`3ab59d0b62`, OPEN)**: 프로젝트별 OpenCode 설정(`opencode.json`) 기반 모델·세션 탐색. AgentFlow Desk 워커 프로바이더는 `claude`/`codex` 고정(`DESIGN.md §6.5`)이므로 제외.
    - **`#645` (`09c15d63ad`, OPEN)**: 프로젝트별 Tech Debt 탭·`project_tech_debt` SQLite 마이그레이션·`list_tech_debt` MCP·직접 세션 기동(`services/tech-debt/start.ts`). TypeScript 두 번째 코어 금지(`IMPLEMENTER-GUIDE.md §3.1, §3.8`, `S-1`–`S-4`) 및 M1–M6 범위 외로 제외.
    - **`#647` (OPEN)**: 데스크톱 앱에서 원격 Tailscale CodeDen 서버 열기 요청. `afdesk-flags.ts` `remoteAccess: false` 및 로컬 루프백 아키텍처로 제외·가드 유지.
    - **`#648` (OPEN)**: Dark Factory 후속 제안 다중 선택 백로그 요청. `afdesk-flags.ts` `factory: false`(`T9`)로 제외·가드 유지.
    - **`#596` (`70fc3b02`, OPEN, SHA 변경 없음)**: 프로젝트 그룹 공유 스킬·메모리 — 기존 거부 유지.

- **신규 upstream 이슈(`#649`–`#654`) 감사 및 선제 반영 (2026-11-24, `main` @ `774f02fafa` 변동 없음)** `[이슈 확인]`:
  - **제외 / 가드 유지 (`EXCLUDE / GUARD`)**:
    - **`#649` (OPEN)**, **`#650` (OPEN)**: Dark Factory / Software Factory 전용 이슈. `afdesk-flags.ts` `factory: false`(`T9`)로 제외·가드 유지.
  - **반영 완료 (`fix/codeden-651-654-provider-bugs`)**:
    - **`#651` (OPEN)**: OpenCode 2.4.x `opencode serve --stdio`가 `{"url":...}` 출력 직후 `/api/model`을 비동기 로드해 초기 빈 배열 `[]`을 반환하는 문제. `packages/providers/src/opencode/probe.ts`에 유계 폴링(`OPENCODE_MODEL_WAIT_MS = 5_000`, `OPENCODE_MODEL_POLL_INTERVAL_MS = 200`, `server.exited`/`AbortSignal` 즉시 해제, 모델 도착 시 `/api/provider`·`/api/model/default` 1회 재조회)과 `opencode-detect.test.ts` 회귀 시험 추가.
    - **`#654` (OPEN)**: Codex 세션이 Details → Autonomy에 `Full`을 표시하면서도 초기/재개 턴에서 `sandbox_mode: read-only`로 실행되던 문제. `packages/providers/src/codex/session.ts`의 `send()`가 `autonomyChanged` 여부에 관계없이 모든 `turn/start`에 `approvalPolicy`·`sandboxPolicy`(`policyOverride()`)를 항상 전달하도록 수정하고, Codex가 `thread/settings/updated`로 `readOnly` 강제를 통지할 때 경고 `notice`(`sandbox_mismatch`)를 표면화하는 가드 및 `codex-autonomy.test.ts`·`read-only-level.test.ts` 회귀 시험 추가.
  - **반영 완료 (`feat/codeden-652-653-provider-disable-timestamps`)**:
    - **`#652` (OPEN)**: `Settings.providers.disabled` (`settings.json`, SQLite 마이그레이션 없음), `PATCH /api/providers/:id` 및 `PATCH /api/settings` 토글, `Settings → Providers` 프로바이더별 스위치, 자동 선택·기본 라우팅·역할 세션 폴백·유틸리티 모델·새 세션/프로젝트/핸드오프/리뷰 선택기 제외 및 기존 세션 유지.
    - **`#653` (OPEN)**: PM / Orchestrator 채팅 스레드 행(`UserMessage`, `SenderMessage`, `WakeLine`, `AssistantMessage`)에 기존 `ItemRecord.createdAt` / `TurnState` 타임스탬프와 `messageTimestamp()` 포맷터 표시.

- **CodeDen `0.7.10` (`b0b2a5a8a5e938efe1675dad2889507155fc2b3a`) 및 신규 PR·이슈(`#655`–`#671`) 전수 감사 및 동기화 (2026-11-26, Cutoff `#671`)** `[이슈 확인]` `[PR diff 확인]`:
  - **Wave A 반영 / 적용 (`APPLY / ADAPT`)**:
    - **`#665` (`3a049647`, MERGED -> `0.7.10`, fixes `#663`, refs `#655`)**: `APPLY` — 워크트리 내 일상 명령(`go test ./...`, `cd "$(pwd)"`, PowerShell `Set-Location (Get-Location)`) Full 오탐 해소 및 5종 경로·변수·장치경로 보안 우회 차단(`packages/providers/src/policy/*`). `#655`(Windows Claude Full 접근)은 부분 해소 후 감시 유지.
    - **`#664` (`138f787d`, MERGED -> `0.7.10`, 최종 리뷰 델타 `dafef235`)**: `APPLY` — 기반 `#646 @ 37df80f6`은 기반영 완료되어 최종 커밋 `dafef235`만 이식. `apps/desktop/src/main/server-plan.ts`의 `mayReconnect(home, deps)` 및 `desktop-app.ts` `retryLoading()` 연동으로 응답 지연 중인 attached 서버 옆에 두 번째 서버를 띄우지 않도록 차단(`ADR-0002` C-1 단일 서버 불변식 보강), `apps/cli/src/commands.ts`의 `stopping` 중복 시그널 가드 및 종료 시그널 로그 추가, `Retry Loading AgentFlow` 브랜딩·`recoverOrphanedBackend`·`RendererLifecycleController` 유지.
    - **`#660` (`39da685b`, MERGED -> `0.7.10`, fixes `#651`, 델타 `4b5a0945`)**: `ADAPT` — OpenCode 프로바이더/모델 settle 폴링(`readProviderCatalog`)은 이미 반영됨; `OpenCodeAdapterOptions`/`OpenCodeUtilityModel`의 `catalog` 테스트 속도 옵션만 보강하며 `assertScopeSupported("unscoped")` 및 `allowedMcpTools` fail-closed 가드 유지.
    - **`#670` (`669d0a6b`, OPEN)**: `APPLY` — `app/vitest.config.ts`에서 `capWorkersWhenBusy()` 프라미스를 `globalThis`에 캐시해 Vitest 5 병렬 실행 시 `maxWorkers` 불일치 방지.
    - **`#668` (`6f41f45c`, OPEN, refs `#599`)**: `ADAPT (부분 적용)` — 기존 `RunnerCommitBatcher`·`store.appendSteps`·`runner/client.ts`는 유지하고, `apps/server/src/events/ingest.ts`에 `mergeStreamedDeltas`(16 KiB 상한으로 O(n²) JSON 재기록 방지)와 배치 내 `pty.exited` 중복 추적만 선별 반영.
    - **`#671` (`57fe1174`, OPEN)**: `ADAPT` — 기존 `.git` 디렉터리/심볼릭 링크/후행 공백(`gitLine` + `--null`) 보안 검증과 `project_exists`·`afProjectView` 불변식을 유지하면서 `ProjectService.create()` 클론 경로의 기존 체크아웃 재사용 및 점유 저장소 안내 메시지(`holds a clone of ...`) 보강.
    - **Release `0.7.10` (`b0b2a5a8a5e938efe1675dad2889507155fc2b3a`) 메타데이터 동기화**: `app/UPSTREAM` 워터마크 갱신(`#646` 제거), `packages/contracts/src/version.ts`·`apps/cli/package.json`·`apps/desktop/package.json` 버전 `0.7.10` 상향(AgentFlow Desk 브랜딩 유지), 본 가드 문서 워터마크 `#671` 갱신.
  - **Wave B / 후속 연계 (`ADAPT / TRACK`)**:
    - **`#669` (`f54f89d4`, OPEN)**: `ADAPT (Wave B)` — 대형 diff 페이지네이션(50파일/페이지, 2,000줄/200KB 초과 파일 접기, 코멘트 파일 펼침 유지)으로 렌더러 OOM/프리즈 방지. UI 디자인 웨이브(`apps/web/src/components/workbench/*`)와 조율해 AgentFlow v2 토큰 및 한국어 카피로 적용.
    - **`#644` (`53628439`, MERGED -> `0.7.10`, fixes `#643`)**: `ADAPT (Phase 2 / UI 완료 후 선택 보류)` — 비-`af` unscoped OpenCode 세션에서 프로젝트 `opencode.json(c)` 사용 시 UI 웨이브 이후 검토(`agentflow`·`codeden` MCP 및 `AF_*`/`AGENT_FLOW_*` 환경변수 차단 필수).
    - **`#657` (OPEN)**: `ADAPT / TRACK (백로그)` — PM 작업 중 메시지 큐 정체 시 지연 표시·독립 중단(`af scope end --role pm`)·재시작 시 큐 보존·동일 프로브 병합 요구사항을 M2/M3 PM 안정화 백로그로 추적.
  - **기반영 / 제외 (`SKIP`)**:
    - **`#659` (OPEN)**: `SKIP (기반영)` — `packages/providers/src/codex/session.ts`의 `isThreadNotFound` 복구 + `codex-steer-recovery.test.ts`로 이미 해결 완료.
    - **`#604` (`9390a101`, OPEN)**: `SKIP (기반영)` — `headRefOid` 변동 없음.
    - **`#666` (`7c5ae340`, MERGED -> `0.7.10`)**, **`#656` (OPEN)**, **`#658` (OPEN)**: `SKIP` — `DEFAULT_AFDESK_FLAGS.factory = false`(`T9`)로 Factory 비활성.
    - **`#667` (`1c35c2ea`, OPEN, refs `#661`)**, **`#661` (OPEN)**: `SKIP` — AgentFlow 디자인 시스템 교체 작업과 충돌/대체됨(향후 WCAG 대비 테스트 하네스만 선택 참고 가능).
    - **`#645` (`09c15d63`, OPEN)**, **`#596` (`70fc3b02`, OPEN)**: `SKIP` — `headRefOid` 변동 없음; 각각 두 번째 코어 금지 및 프로젝트 상태 격리(`S-1`–`S-4`) 위반으로 제외 유지.

- **신규 upstream 이슈·PR(`#672`–`#677`) 전수 감사 및 동기화 (2026-11-26, Cutoff `#677`, `main` @ `b0b2a5a8a5e938efe1675dad2889507155fc2b3a` 변동 없음)** `[이슈 확인]` `[PR diff 확인]`:
  - **반영 완료 (`APPLY / ADAPT`)**:
    - **`#677` (`1b3421ff5213f1ac6cf93e3f08fbc4bbb8e73109`, OPEN)**: `APPLY` — `app/apps/server/src/services/usage/prices.ts`에 Codex `gpt-6.2-astra`(`$8 / $40 / $0.40 / $0`) 및 `gpt-6.2-sol`(`$2 / $10 / $0.10 / $0`) 단가 추가 및 `AS_OF = "2026-11-26"` 갱신, `app/apps/server/test/usage-units.test.ts` 검증, `app/changes/gpt-6.2-prices.md` 추가, `app/UPSTREAM`에 `upstream-unmerged: #677 @1b3421ff5213f1ac6cf93e3f08fbc4bbb8e73109` 고정.
    - **`#676` (`84cbe672502e6848640e876354edc7b18114969d`, OPEN, fixes `#657`)**: `ADAPT` — (1) `app/apps/server/src/services/sessions/session-service.ts`의 `deliver()`에 `mayHaveStarted(error) && this.deps.repo.turnCount(session.id) > turnsBefore` 복구를 이식해 응답 지연으로 턴이 이미 시작된 전송을 `idle` 되돌림/중복 재전송/30s hold 없이 전달 완료 처리 (`outbox-delivery.test.ts`·`pm-untrusted-issues.test.ts` 갱신) (2) `enqueue()`에 비-사용자(`from !== "user"`) 동일 발신자·동일 입력 중복 대기 병합을 이식하되, **포크 필수 적응으로 중복 건너뜀 시에도 기존 대기 메시지의 `queuedMessageId`를 반환(절대 `undefined` 반환 금지)** 해 `app/apps/server/src/af/wake-provenance.ts` 계약을 보존 (3) `app/apps/web/src/components/thread/queued-messages.tsx`에 1분 이상 대기 시 `next waiting <age>`(10분 이상 `text-status-waiting`) 표시 및 `queued-messages.test.tsx` 추가 (4) `app/changes/657-queue-stall.md` 추가 및 `app/UPSTREAM`에 `upstream-unmerged: #676 @84cbe672502e6848640e876354edc7b18114969d` 고정. (`#657` 해소)
  - **기반영 (`SKIP` — 포크에 이미 반영됨)**:
    - **`#668`**, **`#669`**, **`#671`**: 이전 `#671` 동기화 웨이브에서 포크에 반영 완료.
    - **`#675` (`fabf1a9ba8b344fede735ed536a3d34622a22a57`, OPEN)**: `SKIP (기반영)` — 트랜스크립트 턴 응답 시각 표시는 포크의 `#653`(`messageTimestamp()`)에 이미 반영 완료.
  - **제외 (`REJECT` — Factory `T9` 비활성)**:
    - **`#672` (`203dae46193d7f909693f4b111582689f97d7c28`, OPEN)**: `REJECT` — Factory 보류 이슈 및 병합 체크 수정. `DEFAULT_AFDESK_FLAGS.factory = false`(`T9`)로 Factory 비활성.
    - **`#673` (이슈, OPEN)** / **`#674` (`b875741c2fc97bc80f630f0cd5424dd782570c35`, OPEN)**: `REJECT` — Factory 트리아지 결정 자동 종료 및 PM 인박스 해결 도구. Factory 비활성(`T9`) 및 `af` 단일 코어(`S-1`–`S-4`) 경계로 제외.
  - **T9 선결 가드 (`SKIP / DEFER` — Automations `T9` 비활성)**:
    - **`#678` (`fec1319c2ff1af23d78d8878316ee13777fe7572`, OPEN)**: `T9 선결 가드` — `TriageService.act()`/`accept()`가 `workKey: issue:<n>`의 활성 작업 존재를 확인하지 않아 이미 작업 중인 이슈의 인박스 결정을 `open`으로 방치하던 충돌 수정(`TriageReportResult` `already_running`, `activeWork` 주입 + `inbox.settle()` 종료, `TriageCard` `"Already being worked on"` + Open session 안내). 현재 `app/apps/server/src/afdesk-flags.ts`에서 `automations: false`(`T9`)로 `/api/automations/*` 및 `report_triage` MCP가 차단되어 런타임 도달 불가하므로 포크 이식을 보류하며, 향후 M3+에서 Automations/Triage 활성화 시 `triage.ts`의 직접 `sessions.start()`를 `af` 단일 코어(`S-1`–`S-4`) 경계로 재설계하는 선결 요건으로 함께 반영한다. `[이슈 확인]` `[PR diff 확인]`

- **CodeDen upstream (`gh api` / `gh pr view` / `gh pr diff` / `gh issue view` on `leonvanzyl/codeden`, 2026-11-22 23:18 KST 조회 watermark `#607`, 2026-11-23 `0.7.8` @ `1341dd14d9` 동기화, 2026-11-24 `0.7.9` @ `774f02fafa` + `#648` 후속 감사)**:
  - `main` HEAD: `911551159b30ae44367c1cea5f2ba3fa9f755346` (`2026-11-17T13:15:41Z`)
  - PRs (`headRefOid`, `#587` 제외 모두 `OPEN`):
    - `#552` @ `9b3b77e872a74bf6662fea2759029513bbe3b741`
    - `#553` @ `ef00aca6158be1c8dc3780c5bc446ea44605fd90`
    - `#559` @ `548a9970bf03acd61297797a04699370dc326c82`
    - `#560` @ `e902bc9c5a67bb34808cf02ca78d29da02ab68a3`
    - `#563` @ `48b99fc6556868c86df644f71bc7bfeeeaa7f13e`
    - `#572` @ `221c299b942cc01b53d6e21186a96a517cafc11e`
    - `#575` @ `93b98696afee66e83b22773aa41bb9588294fa20`
    - `#576` @ `ef08d7b842560baf509bb434e02de958079f8307`
    - `#577` @ `e51481eda83a9d8418fc6f851e6df38f6c9bc945`
    - `#578` @ `b46192e5fed24ed0131fef8a78fc8f5e962d17f5`
    - `#579` @ `40c476310f524647c628058f588ff3501b3fd150`
    - `#580` @ `c71d3fe3bf543e284c451557411dd3659775ae41`
    - `#581` @ `fec913283a651c78dc871c553146ef07f8a02a1a`
    - `#582` @ `5c68f2e4a0efef00c093778437e9f1210d046944`
    - `#583` @ `126c255b709645a3e7a023929859459c945f9d69`
    - `#584` @ `c6f54c39e1c4eae70ef5ab7ee2b8d9f060b72cae`
    - `#586` @ `85a93d144c67e11cd53f400e745f3e535cda3484`
    - `#587` (`CLOSED`, unmerged) @ `246b69fedab9905c0a723ab3f98f4ec2ad68cc1a`
    - `#590` @ `97593f948711e810021a3ed2b5a65031c941c2da`
    - `#591` @ `2864b02a78cacd608f0249d17afde2ceac4c6c4d`
    - `#592` @ `0c7d11b20ab908379bc92e4b32e58bdbdecdc486`
    - `#594` @ `fbf0c9b3df5916bf92d9c6768beaf513c38312b7`
    - `#596` @ `70fc3b02f0af208769cddd9a4c544fdb67d48587`
    - `#597` @ `9aa5210719e7f3e91d1d5a4b58aad80a17e5ed01`
    - `#604` @ `9bc3d1240d1d8093e8ea4192a24bb213a3e6e157`
    - `#607` @ `89a3d0efe322d8d783648758dc2174689bd1cf34`
  - Open Issues: `#550`, `#551`, `#554`–`#558`, `#561`, `#562`, `#564`–`#571`, `#573`, `#574`, `#585`, `#588`, `#589`, `#593`, `#595`, `#598`–`#603`, `#605`, `#606`
  - CodeDen `911551159b30ae44367c1cea5f2ba3fa9f755346` 직접 확인 파일(`gh api contents`):
    - `packages/providers/src/codex/{approvals,approval-context,policy,session}.ts`, `protocol/v2/{CommandExecutionRequestApprovalParams,FileChangeRequestApprovalParams,PermissionsRequestApprovalParams}.ts`
    - `packages/providers/src/claude/{adapter,detect,hook,options,permissions,session}.ts`, `sdk/install.ts`
    - `packages/providers/src/policy/{codeden-command,codeden-home,paths,risk}.ts`
    - `apps/runner/src/{runner,session-host}.ts`, `pty/terminal-host.ts`
    - `apps/server/src/runner/{launcher,transport-loopback}.ts`, `services/setup/checks.ts`, `services/projects/project-service.ts`, `routes/projects.ts`, `mcp/tools/pm/sessions.ts`, `services/orchestration/role-sessions.ts`
- **로컬 `agentFlow` 코드 확인 (이전 감사본에서 `git show` 이관)**:
  - `feat/afdesk-m0-integrated:crates/af-cli/src/tools.rs` (`is_executable_file`, `find_in_path`, `find_in_login_shell`, `resolve_one`, `probe_af_version`, `run_resolve`, `resolve_work_provider_fd`, `VerifiedExecutable::reverify`)
  - `feat/afdesk-m0-integrated:crates/af-cli/src/scope.rs:2191`, `:3055`
- **로컬 설계 문서 (`agentflow-desk`)**:
  - [DESIGN.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/DESIGN.md) (§3.4, §3.6, §3.7, §4.8, §5.1, §6.5, §6.6, §7.1, §9.2–§9.4, §10.1–§10.2, §12.1)
  - [IMPLEMENTER-GUIDE.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/IMPLEMENTER-GUIDE.md) (§2.2, §3, §5, §8)
  - [CONTRACTS.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/CONTRACTS.md) (§3.4, §5.1, §5.4, §7.1–§7.5, §9, §14, §15.2, §16.3, §16.7, §18.1, §18.4, §19, §20, §23, §25)
  - [M1.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M1.md) (`S7`, `S15`, `S21`, `C1`, `C3`–`C7`, `C11`, `C13`, `C14`, `K12`, `K26`, `E-3`, `E-6`, `E-11`)
  - [M2.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M2.md) (`K14`, `K21`, `K27`, `C16`, `C17`, `C19`, `C20`, `X32`)
  - [M3.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M3.md) (`K15`, `C21`, `C22`, `X35`)
  - [M4.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M4.md) (`K18`, `C23`)
  - [M5.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M5.md) (`S32`, `S33`, `C24`, `C26`, `C28`)


---

## 2026-11-29 선별 감사 (`#678`–`#687`, `ADR-0006 §1.1` 순수 Rust 구현)

- **워터마크**: `leonvanzyl/codeden` `main` @ `b0b2a5a8a5e938efe1675dad2889507155fc2b3a` (`0.7.10`), 이슈·PR **`#687`까지 감사 완료** `[이슈 확인]`.
- **순수 Rust 채택·구현 (`server-rs/` + `experiments/desk-gpui/`)**:
  - **`#678`** (PR): 활성 작업(`workKey = issue:<n>`) 분류 중복 차단 (`session_lifecycle::report_triage_ready` / `accept_triage_inbox_item`, `automations_github_qa.rs`).
  - **`#679`** (PR, `#652` 수정): `settings.providers.disabled` 기반 프로바이더 ON/OFF 전환·신규 세션/자동 선택 409 `provider_disabled` 차단(기존 활성 세션 유지), GPUI 설정 스위치 및 신규 세션 필터 (`settings.rs`, `providers_secrets.rs`, `sessions_inbox_orch.rs`, `desk-protocol`, `desk-gpui`).
  - **`#684`** (이슈): `.codeden/project.json`(및 `.agentflow/project.json`) 침묵 실패 차단 — 심볼릭 링크 거부·문법/타입 오류·오타 제안(`check` → `checks` 등)·스키마 요약 API (`project_config.rs`, `GET /api/projects/config-schema`, `GET /api/projects/:id/config-diagnostics`).
  - **`#685`** (이슈): Runner 턴/세션 완료 이벤트(`turn.completed`, `turn.failed`, `turn.cancelled`, `session.idle`, `session.end`, `SessionEnd`) 수신 시 Orchestrator(`project_id IS NULL`) 포함 세션을 `idle`/`failed`/`interrupted`로 전환 (`session_lifecycle.rs`, `runner_hub.rs`).
- **미적용·범위 밖 (`#680`–`#683`, `#686`, `#687`)**:
  - `#680` / `#681`: 레거시 TS 서버 Vitest 타이밍 수정 (`app/` 무변경).
  - `#682`: Gitea/Forgejo 포지 지원 (범위 밖, `#609` GitLab과 동일).
  - `#683`: Node 26 V8 JS 정규식 `/u` 플래그 비-BMP 처리 (`app/apps/web` 대상; Rust/네이티브 클라이언트 해당 없음).
  - `#686`: Software Factory 토큰 캡 PR 핸드오프 (`T9` / `ADR-0004` Factory 비활성).
  - `#687`: 외부 모델 라우터(FreeLLMAPI 등, `ADR-0002 C-2` 범위 밖).
