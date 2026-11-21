# `pingdotgg/t3code` TypeScript · Electron · Desktop 버그·PR 감사 및 예방 가드 명세

- **작성일**: 2026-11-21
- **동반 문서**: [codeden-upstream-issues-guard.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/notes/codeden-upstream-issues-guard.md) (CodeDen 상류 `leonvanzyl/codeden` `#552`–`#590` 감사)
- **대상 저장소**: `agentflow-desk` (설계 7판 최종본 기준: [DESIGN.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/DESIGN.md), [CONTRACTS.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/CONTRACTS.md), [M1.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M1.md)–[M5.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M5.md), [ADR-0001](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/docs/adr/0001-coding-and-design-principles.md))
- **감사 대상**: `pingdotgg/t3code` (2026-11-21 조회 시점 `open_issues_count: 3,647`) `[이슈 확인]`
- **표기 원칙 (추론 금지)**:
  - `[이슈 확인]`: `gh issue view` / `gh api repos/pingdotgg/t3code/issues/...` 출력에서 직접 확인한 사실
  - `[PR diff 확인]`: `gh pr view` / `gh pr diff` 출력에서 직접 확인한 사실
  - `[문서 확인]`: `design/DESIGN.md`, `design/RESEARCH.md`, `design/SPEC/*.md`, `docs/adr/0001-coding-and-design-principles.md`, `codeden-upstream-issues-guard.md`에서 직접 확인한 사실
  - 직접 확인하지 못한 사실·실측은 §5 `## 미확인 — 추론 제외`에 분리하고, 어떤 미확인 사항도 추론으로 메우지 않는다.

---

## 1. 핵심 결론 (Executive Summary)

1. **`codeden-upstream-issues-guard.md`와의 역할 분담**:
   - `codeden-upstream-issues-guard.md`가 포크 원본(`leonvanzyl/codeden` `911551159b30`)의 즉시 병합/차단 대상 PR(`#552`–`#590`)을 다룬다면, 본 문서는 동종 TypeScript + Electron + Node 서버 + 다중 프로바이더(Claude/Codex/ACP) 아키텍처를 대규모로 운영한 **`pingdotgg/t3code`의 실전 장애 사례**에서 추출한 **예방 가드와 자동 회귀 시험 명세**를 정리한다 `[문서 확인]`.
2. **`af` 단일 코어가 이미 구조적으로 막는 결함군**:
   - `t3code`에서 가장 치명적이었던 **상태/투영/중단/워크트리/DB 손상 결함** 중 상당수는 `agentflow-desk` 설계 7판의 `S-1`–`S-4` 및 `af` 원장·cgroup 경계로 인해 **구조적으로 원천 차단**된다 `[문서 확인]`:
     - `session/load` replay 누출로 `"background work"`가 영구 고착되는 결함(`#40319`), Stop/Force-stop과 프로바이더 상태 불일치(`#30989`, `#30986`, `#31038`) → `af`는 원장(`ledger.jsonl`)·표지(`abort.intent`)·`cgroup.kill`·`attempt` 회전이 유일한 진실 원천이며, 호스트는 `af_run` 세션 종료를 실패로 판정하지 않는다(`P3`, `M1 C6`) `[문서 확인]`.
     - 인앱 자가 업데이트 중 서버 중복 기동 + 구버전 런타임의 DB 재열기로 3 GB `statev2.sqlite`가 영구 손상된 사고(`#39177`) → `projection.db`는 버려도 `af status --all --board`로 즉시 재구축되는 캐시이고(`T7`, `S-3`, `S-4`, `CONTRACTS.md §20.1`), `af` 원장은 단일 기록자 lock + 해시 체인 + 저장소별 `kit` 고정으로 구·신 바이너리 혼용을 막는다 `[문서 확인]`.
     - 스레드 포크가 소스 워크트리를 공유·덮어쓰는 결함(`#27065`) → `M1 C7`에서 `af` 워크트리(`int-<run>`) 대상 `fork`/`handoff`/`review`/새 세션/PTY 열기를 전부 `409`로 거절한다 `[문서 확인]`.
3. **TypeScript 호스트 · React UI · Electron · 패키징이 여전히 직접 막아야 하는 5대 취약 축**:
   - **(A) UI · 스트리밍 · 입력 · 인코딩 (`M1 C1/C13`)**: 스레드 전환 시 스트리밍 fade 재재생(`#40301`) 및 그 수정 PR의 무한 성장 `Set` 메모리 누수, late-read steer 시 앞선 완료 응답 접힘(`#40265`), 턴 중 슬래시 커맨드 오조향(`#40316`), 파일 미리보기 스크롤 유실(`#40225`), read-only composer 입력 누수(`#40253`), 숨김/최소화 Electron 창의 캡처/클릭 무응답(`#40263`), 그리고 **비-UTF-8(GBK/GB18030/EUC-KR) 첨부 1건이 이후 턴 전체를 영구 파괴하는 Thread poisoning 결함(`#40310`)**.
   - **(B) 중복 Git 호출 · 인덱스 복사 지연 (`M1 C4/C13`, `M2 C17/C18`)**: 삭제·Pull·Push·Diff 패널 오픈·스크롤 시 클라이언트+서버 이중 갱신(`#40312`), 불필요한 worktree 전체 스캔(`#40313`, `#40305`), 추적 파일에도 `ls-files --others` 실행(`#40304`), 리모트 없는 저장소의 원격 조회(`#40277`), 파일별 merge-base 재계산(`#40216`), revalidation 중 패치 이중 fetch(`#40217`), 미추적 파일별 `.git/index` 전체 복사(`#40268`). M2 `C17` 겹침 감지(`git diff --name-only`)와 C13/Diff UI 구현 시 **단일 flight·경량 메타 조회·토큰 기반 재사용**이 필수다.
   - **(C) 프로바이더 · MCP 준비 경합 · 타임아웃 · 계정 안전성 (`M1 C6/C11`, `M2 C16/C17/C19`, `M3 C21`)**: 프로필 MCP 서버 로딩 전 첫 프롬프트 발사 race(`#40284`, `#40300`), 프로바이더 전환 시 이전 목표·맥락 유실(`#40317`), `model:<provider>/<model>` 구문 혼선(`#40224`, `#40228`), 커스텀 모델 컨텍스트/접미사 전달(`#40292`), 공유 Codex `app-server` 무응답·키링 잠금 시 무한 대기(`#24300`, `#25123`), Claude Max 계정 정지 보고(`#40285` vs [DESIGN.md §0.5 UD2](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/DESIGN.md#L201)).
   - **(D) Electron 메모리 누수 · 네이티브 크래시 (`M1 C1/C6`, `M5 C24`)**: 숨겨진 프리뷰 `<webview>` 미해제 누적(13–110탭, 2.7–16.7 GB RAM, `#15579`, `#38399`), Linux `t3 serve` 동시 실행 중 `SIGSEGV`(`#40262`), Linux AppImage 마운트 해제 시 자식 프로세스 `SIGBUS`(`#38568`, `#38580`).
   - **(E) 설치본 · OS 보안 프로필 · 버전 핸드셰이크 (`M5 C24/C28`)**: Linux `.deb` 업데이트 중단 시 `old-postrm`이 AppArmor 프로필을 지워 재실행이 `SIGTRAP`으로 영구 불능화(`#40294`), 업데이트 후 호스트 버전/인증 불일치 `not_authorized`·모순 출력(`#40322`).

---

## 2. 구조적으로 `af` 코어가 이미 막는 것 vs TypeScript 호스트/UI가 여전히 막아야 하는 것

`DESIGN.md §5.1` (`S-1`–`S-4`)과 `CONTRACTS.md §2, §4–§7, §14, §20, §23, §25` 기준으로 레이어별 방어 책임을 구분한다 `[문서 확인]`.

| 결함 영역 | `t3code` 실제 장애 사례 | `af` 코어가 구조적으로 막는 범위 (`S-1..S-4`, 원장·cgroup) | TypeScript 호스트 / UI / Electron / 패키징이 여전히 막아야 하는 범위 |
|---|---|---|---|
| **상태 원천 · Replay · Stop 정합성** | `#40319` (`session/load` replay가 `"background work"` 고착), `#30989` (Force stop 후 `running` 고아), `#30986` (Claude 10s close 미확인을 성공으로 처리), `#31038` (Force stop이 후속 턴 세션 종료) `[이슈 확인]` `[PR diff 확인]` | **완전 차단.** `af`는 원장(`ledger.jsonl`)과 `abort.intent`만 정본이며(`T1`, `CONTRACTS.md §2`), replay는 순수 함수 `next(bytes)`가 계산한다. 중단은 `abort.intent` + `cgroup.kill = 1` + `populated 0` 확인 + `attempt` 회전으로 종결된다. `S-4`에 따라 서버 DB에 카드·취소·승인 상태를 저장하지 않는다 `[문서 확인]`. | **여전히 호스트 책임:** `M1 C4` `projector.ts`가 `af status --all --board` 스냅숏으로 `projection.db`를 프로젝트 단위 통째 교체하고, `C6` `process.ts`와 `session-host.ts`가 `af_run` 세션 종료를 `failed`/`run_failed`로 오판하지 않아야 한다(`P3`). `C11` attach loop는 `card_state == "IDLE"`만 보고 붙이며, 재개/중단 중 낡은 UI 낙관적 상태(`C13`)를 만들지 않아야 한다 `[문서 확인]`. |
| **SQLite 손상 · 다중 프로세스 충돌 · 자가 업데이트** | `#39177` (자가 업데이트 중 중복 서버 기동 + 구버전 런타임이 마이그레이션된 DB 재열기 → `SQLITE_CORRUPT`), `#40322` (업데이트 후 stale 버전/인증 거절) `[이슈 확인]` | **원장 계층 차단.** `ledger.jsonl`과 `control.jsonl`은 파일 lock + `commit.gate` + 원자적 rename + SHA-256 해시 체인으로 보호된다(`CONTRACTS.md §2, §6.5`). 기계 층 `af`와 프로젝트 층 `kit`가 분리되어(`§25.1`), 새 기계 층 `af`도 `kit`가 모르는 레코드를 쓰지 않는다(`§14`, `M5 C28`) `[문서 확인]`. | **여전히 호스트 책임:** `projection.db` 손상/스키마 불일치 시 자동 삭제·재생성(`CONTRACTS.md §20.1`), CodeDen 서버/러너 단일 인스턴스 락(`codeden-upstream-issues-guard.md` §2.7 `#590`)과 `M5 C24/C28` 기계 층 버전 디렉터리(`install/<version>-<hash>/af`) 정합, 그리고 `T9` 자체 업데이트 비활성화 유지(`M1 C1`, `M5`) `[문서 확인]`. |
| **워크트리 격리 · 포크 · 준비 스크립트** | `#27065` (스레드 포크가 같은 워크트리 공유·덮어쓰기), `#40325` (`async: false` setup 스크립트가 에이전트를 막지 못함) `[이슈 확인]` | **부분 차단.** `af start`가 `worktree-create.lock`과 `start-<request_id>` cgroup 아래에서 워크트리 `int-<run>`을 생성하고, `af scope exec`가 `worker-<attempt>` 잎에서 단일 워커만 승인(`already_running`)한다 `[문서 확인]`. | **여전히 호스트 책임:** `M1 C7` 표(`M1.md §5`)가 `int-<run>` 대상 `POST /api/sessions`, `fork`, `handoff`, `review`, PTY 열기를 모두 `409`로 차단하고, `M1 C6` 표가 CodeDen `workspace/setup.ts`·`checks-loop.ts`를 꺼야 한다 `[문서 확인]`. |
| **UI · 스트리밍 · 입력 · 첨부 인코딩** | `#40301` (스레드 재오픈 fade 숨김 + 무한 `Set` 누수), `#40265` (late steer 시 본 답변 접힘), `#40316` (턴 중 슬래시 커맨드 오조향), `#40225` (미리보기 스크롤 리셋), `#40253` (dictation 중 입력 누수), `#40310` (비-UTF-8 첨부로 스레드 영구 파손) `[이슈 확인]` `[PR diff 확인]` | **무관(호스트 전담 영역).** `af`는 세션 입출력(`T18`: 메시지, steer, interrupt, 첨부, UI 렌더링)을 소유하지 않으며(`CONTRACTS.md §7.4`), 원장에 대화 본문/첨부 바이트를 넣지 않는다 `[문서 확인]`. | **전부 호스트/UI 책임:** 세션 입출력(`M1 C6/C7/C13`)과 프로바이더 어댑터가 직접 방어해야 한다. 특히 **비-UTF-8 첨부 실패가 후속 턴 replay/재재개를 영구 오염시키지 않도록** 턴 경계 격리·사전 UTF-8 검증·대체 플레이스홀더 처리를 호스트가 책임져야 한다 `[이슈 확인]`. |
| **MCP 준비 경합 · 컨텍스트 핸드오프 · 모델 구문** | `#40284`/`#40300` (프로필 MCP 로딩 전 첫 프롬프트 발사), `#40317` (프로바이더 전환 시 goal 유실), `#40224`/`#40228` (`model:<id>/<model>` 구문), `#40292` (커스텀 모델 접미사) `[이슈 확인]` `[PR diff 확인]` | **원장/인자 고정 부분 차단.** `M2 K27`은 워커 `exec_args`를 `start.requested`에 고정하고, `M2 C16` PM 도구는 `start_session`, `get_project_status`, `message_session` 3종, `M3 C21` Orchestrator는 `get_all_status`, `message_pm` 2종으로 닫혀 있다 `[문서 확인]`. | **여전히 호스트 책임:** `M2 C16` PM / `M3 C21` Orchestrator 역할 세션 및 `M1 C6` 워커 기동 시 **MCP 서버가 준비되기 전에 첫 프롬프트를 보내지 않는 게이트**, `M2 C17` 프리셋 해석 및 프로바이더 이어받기 시 `af` 카드 맥락/목표 비소실 전달, 커스텀 모델 ID/접미사(`#40292`) 무손실 전달을 호스트 어댑터가 지켜야 한다 `[문서 확인]`. |
| **Codex/프로바이더 무응답 · 계정 약관(UD2)** | `#24300`/`#25123` (공유 Codex `app-server` hang / keyring 잠금), `#40285` (Claude Max 계정 정지 보고) `[이슈 확인]` `[PR diff 확인]` | **부분 차단.** `af`는 모든 파일 lock 획득 기한(`5s`/`60s`, `CONTRACTS.md §12`)을 강제하고, `M0`/`M4`가 워커 환경에서 `DBUS_SESSION_BUS_ADDRESS`를 제거한다(`§5.4`, `M4 K16 G3`). `af` 코어는 모델 로그인 파일(`~/.claude*`, `~/.codex*`)을 읽지 않는다(`DESIGN.md` UD2, `§9.3 K1`) `[문서 확인]`. | **여전히 호스트 책임:** `M1 C11` `attach-loop.ts` 조기 종료 백오프(10s 내 3회 → 5분), `M2 C19` 한 턴 30분 기한 및 프로바이더 RPC/초기화 요청 유한 타임아웃(`#25123` 교훈), 그리고 **UD2 경계**(호스트가 Claude 구독 토큰을 추출·무인 공유·원격 중계하거나 무인가 백그라운드 호출을 남발하지 않음)를 호스트/세션 계층이 엄수해야 한다 `[문서 확인]`. |
| **Git 상태·Diff 중복 스캔** | `#40312`, `#40313`, `#40305`, `#40304`, `#40277`, `#40216`, `#40217`, `#40268`, `#40211` `[이슈 확인]` `[PR diff 확인]` | **무관(호스트 VCS/UI 계층).** `af`는 자체 체크아웃(`verify`)과 `status --board`만 실행한다 `[문서 확인]`. | **전부 호스트 책임:** `M1 C13` 워크트리/diff UI, `M2 C17` 겹침 계산(`git diff --name-only`), `M1 C4` 10초 주기 갱신에서 중복 `git status`/index 전체 복사/`ls-files --others`/무원격 repo 조회가 겹치지 않도록 single-flight + 경량 조회를 강제해야 한다 `[문서 확인]`. |
| **Electron 창/웹뷰 · 네이티브 크래시 · OS 패키징** | `#40263` (숨김 창 캡처 멈춤), `#15579`/`#38399` (숨은 프리뷰 웹뷰 RAM 누수), `#40262` (`t3 serve` `SIGSEGV`), `#38568`/`#38580` (AppImage `SIGBUS`), `#40294` (`.deb` AppArmor 소실) `[이슈 확인]` `[PR diff 확인]` | **워커 프로세스만 차단.** `af`는 `af` 워커·감독자만 `cgroup`으로 수거한다. 데스크톱 Electron, 서버, 러너, 웹뷰, `.deb`/`AppImage` 패키지는 `af` 범위 밖이다 `[문서 확인]`. | **전부 호스트/패키징 책임:** `M1 C6` 러너 브라우저 기본 비활성(`launcher.ts`), `M5 C24` AppImage에서 `af`를 `<state>/install/<version>-<hash>/af`로 선복사해 마운트 의존성 제거 + 서버/보조 프로세스 `PR_SET_PDEATHSIG`/in-process 처리, Linux `.deb` `postrm` upgrade 가드 및 비동기 업데이터 규칙(`T9` 자동 업데이트 끔)을 지켜야 한다 `[문서 확인]`. |

---

## 3. `pingdotgg/t3code` 고신호 버그 ↔ CodeDen 대응 ↔ M1–M5 패키지 매핑표

### 3.1 UI / React / 스트리밍 / 입력 / 인코딩 회귀

| `t3code` 이슈·PR | 상태 (조회일 2026-11-21) | 직접 확인된 파일 및 원인 요약 | CodeDen 대응 (`codeden-upstream-issues-guard.md`) | `agentflow-desk` 대상 패키지 |
|---|---|---|---|---|
| **`#40301`** (`fix(web): keep existing streaming text visible when reopening a thread`) | **OPEN PR** (`5b18d19fca`) | `[PR diff 확인]` `apps/web/src/components/{ChatMarkdown.tsx, ChatMarkdown.browser.test.tsx, chat/TimelineAssistantRows.tsx, chat/TimelineWorkEntryRow.tsx}`, `apps/web/src/index.css`. 스레드 전환 후 복귀로 스트리밍 마크다운이 재마운트될 때 `.chat-markdown[data-streaming]`의 600 ms entry fade(`opacity: 0` `@starting-style`)가 재실행되어 기존 텍스트가 잠깐 사라짐. 단, PR 본문과 diff 자체에서 모듈 전역 `shownStreamingIds = new Set<string>()`이 페이지 수명 동안 해제되지 않고 65 KB prefix 할당이 남는 점도 확인됨. | 직접 대응 이슈 없음 (웹 스트리밍 렌더링 레이어) | `M1 C1 / C13` |
| **`#40265`** (fixes `#40259`) (`fix(server): Claude's answer before a late-read steer stays visible`) | **MERGED PR** (`abfd129a7a`, `2026-11-21T10:40:14Z`) | `[PR diff 확인]` `[이슈 확인]` `apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts`, `ClaudeAdapterV2.test.ts` (이슈 `#40259`: `MessagesTimeline.logic.ts`). Claude가 본래 턴을 `end_turn`으로 끝낸 직후 대기 중이던 steer를 뒤늦게 읽어 같은 attempt에 합쳐지면, 앞선 3만 자 답변에 `phase: "final_answer"`가 없어 `"Continued for …"` 안으로 접혀 사라짐. `heldResult` 직전 `context.assistant.lastReply`에 `finalAnswer: true` 부여로 수정. | 직접 대응 PR 없음 (`packages/providers/src/claude/session.ts` + 웹 타임라인 접기 레이어) | `M1 C6 / C13` |
| **`#40316`** (refs `#32633`, `#32606`) (`fix(server): slash commands sent during a turn wait instead of steering`) | **OPEN PR** (`9cffa8f6f6`) | `[PR diff 확인]` `apps/server/src/orchestration-v2/{CommandPolicy.ts, Orchestrator.ts}`, `packages/shared/src/composerTrigger.ts`, `apps/web/src/components/chat/QueuedRunsControl.tsx`. 활성 턴 중 `/compact`·`/context` 같은 슬래시 커맨드를 steer로 보내면 Claude 등에서 현재 작업을 대체해 턴이 조기 종료되거나 거절됨. `isSlashCommand`로 순수 슬래시 커맨드만 `queue_after_active`로 대기시키고 일반 텍스트·`$skill`·파일 경로(`/home/me/x.ts`)는 steer 허용. | `M1.md §5` 라우트 표 (`steer` vs `compact` vs 큐 `send-now`) `[문서 확인]` | `M1 C7 / C13` |
| **`#40225`** (refs `#21564`, `#22300`, `#23503`) (`File preview resets to the top when switching away from a chat and back`) | **OPEN ISSUE** | `[이슈 확인]` `apps/web` 파일 미리보기 패널(HTML, PDF 등 모든 파일 유형)이 채팅 전환 후 복귀 시 스크롤 오프셋을 보존하지 못해 매번 최상단으로 초기화됨. 댓글은 `#21564`가 `(environment, thread, absolutePath)` 키로 스크롤 오프셋을 저장해 해결하려 했으나 `main`과 충돌 상태임을 기록. | 직접 대응 이슈 없음 (웹 패널 상태 관리) | `M1 C13` |
| **`#40253`** (fixes `#40245`) (`fix(web): typing and pasting no longer write into the read-only composer during dictation`) | **MERGED PR** (`9b5f73a5f7`, `2026-11-21T10:00:54Z`) | `[PR diff 확인]` `[이슈 확인]` `apps/web/src/components/chat/ChatComposer.tsx`. 음성 받아쓰기 중 에디터가 `contenteditable=false`, `aria-readonly=true`(`speechInput.freezesEditor`)인데도 대화 빈 공간 클릭 후 타이핑/붙여넣기 시 `insertComposerText`와 `pasteTextAtEnd`가 draft 끝에 문자를 추가하고 Backspace는 작동하지 않던 결함. 두 핸들러 앞단에 `speechInput.freezesEditor` 가드 절 추가. | 직접 대응 이슈 없음 (웹 composer 입력 가드) | `M1 C13` |
| **`#40263`** (refs `#23139`, `#39198`, `#36671`) (`fix(desktop): agent screenshots and clicks work while T3 Code is hidden or minimized`) | **OPEN PR** (`d718e78bf3`) | `[PR diff 확인]` `apps/desktop/src/preview/{DesktopBrowserHost.ts, DesktopBrowserHost.test.ts, Manager.ts}`. Electron 창이 숨김(`Cmd+H`) 또는 최소화(`!isVisible() || isMinimized()`)되면 `<webview>` guest가 프레임을 그리지 않아 `Page.captureScreenshot` 및 프레임 대기 클릭(`Input.dispatchMouseEvent`)이 타임아웃됨. `nudgedUntilSettled`가 250 ms 이후에도 대기 중인 요청에 `webContents.capturePage()`를 250 ms 주기(최대 2 s 타임아웃)로 호출해 프레임을 강제 생성. | `#565`·`#567`·`M1 C6` (`apps/runner/src/browser/launcher.ts` 기본 비활성화, `DESIGN.md §10.1` 브라우저 도구 축소) `[문서 확인]` | `M1 C1 / C6`, `M6` (E2E/브라우저) |
| **`#40310`** (`Antigravity: a GBK/GB18030 text attachment makes every later turn in the thread fail with a generic error`) | **OPEN ISSUE** | `[이슈 확인]` GBK/GB18030 CSV 첨부 1건이 첫 턴에서 `AcpRequestError(-32602): Attachment 'export.csv' is not a UTF-8 text file.`로 실패할 뿐 아니라, UI에는 일반 오류만 노출되고, 이후 모든 일반 텍스트 턴의 컨텍스트 복구(`Recovering provider context`) 시 문제 첨부가 반복 replay되어 **스레드 전체가 영구 사용 불능(thread poisoning)** 상태가 됨. | `#580` (비-Latin-1/한글/`U+202F` 아티팩트 서빙 500 오류 — `codeden-upstream-issues-guard.md` §2.9) `[문서 확인]` | `M1 C1 / C6 / C13` |

### 3.2 투영 / 상태 / 복구 / 동시성 / 중복 Git 호출

| `t3code` 이슈·PR | 상태 (조회일 2026-11-21) | 직접 확인된 파일 및 원인 요약 | CodeDen 대응 (`codeden-upstream-issues-guard.md`) | `agentflow-desk` 대상 패키지 |
|---|---|---|---|---|
| **`#40319`** (`Grok: session/load replay leaks into the V2 ACP projection, pins "background work" forever...`) | **OPEN ISSUE** | `[이슈 확인]` `packages/provider-acp/src/server/adapter.ts` (`projectAcpRuntimeSessionUpdateEffect`), `AcpSessionRuntime.ts`, `ProviderTurnStartService.ts`. `AcpSessionRuntime`의 `acp.handleSessionUpdate` 내부에만 있던 `sessionUpdateIsReplay` 필터가 V2 구독 경로(`wireAcpRuntimeHandlers` → `targetRuntime.handleSessionUpdate`)를 거치지 않아, 대형 세션 `session/load` 시 `_meta.isReplay: true` 알림이 `wakeBuffer`/`runningBackgroundTaskIds`를 오염시키고 모든 후속 턴이 `ContextHandoffBackgroundWorkError`로 실패(30분 유휴 해제도 `idle-release-deferred`로 계속 지연). | 원장 기반 상태 계산(`CONTRACTS.md §8, §19`) 및 `M1 C6` (`session-host.ts` / `process.ts`) `[문서 확인]` | `M1 C4 / C6 / C11` (및 `af` 원장 불변 구조로 원천 차단) |
| **`#40262`** (`Headless Linux x64 t3 serve 0.1.0 exits with SIGSEGV during concurrent agent runs`) | **OPEN ISSUE** | `[이슈 확인]` Ubuntu 26.04 컨테이너에서 동시 에이전트 실행 중 `t3 serve 0.1.0`(Node 26.8.2 SEA)이 OOM 없이(`2.81 GiB / 4 GiB`, `oom_kill=0`) 두 차례 무로그 `SIGSEGV`로 종료되고 라이브 run이 강제 종료됨. 네이티브 스택 트레이스 미확보(원인 미특정). | `#565` (리소스 폭주), `#590` (러너 크래시/교체 복구), `M1 §8 R-2/R-3` (`af` 재기동 복구) `[문서 확인]` | `M0`, `M1 C4 / C6 / C11` |
| **`#40312`** (`Deleting a thread with its worktree on Windows refreshes the project's git status twice in a row`) | **OPEN ISSUE** | `[이슈 확인]` `apps/web/src/hooks/useThreadActions.ts`, `apps/server/src/ws.ts` (`WS_METHODS.vcsRemoveWorktree`), `apps/server/src/vcs/VcsStatusBroadcaster.ts` (`shareQueuedRefreshStatus`). 서버의 `vcs.removeWorktree` 핸들러가 이미 `refreshGitStatus`를 시작한 상태에서 클라이언트가 반환 직후 `vcs.refreshStatus`를 호출해 `runQueuedRefreshes`가 동일한 상태 갱신을 연속 2회(55–67 git 호출) 수행. | `M1 C4` (`af status --all --watch --events` 스냅숏 디바운스/단일 flight) `[문서 확인]` | `M1 C4 / C13`, `M2 C17` |
| **`#40313`** (`Pull on Windows reads the full working-tree git status twice...`) | **OPEN ISSUE** | `[이슈 확인]` `apps/server/src/vcs/GitVcsDriverCore.ts` (`pullCurrentBranch`). `git pull --ff-only` 전후에 `readStatusDetailsLocal`(worktree 전체 `git status --porcelain=2` + `git diff --numstat` + `computeAheadCountAgainstBase`)을 2회 호출하면서 앞에서는 `branch`/`hasUpstream`, 뒤에서는 이미 알고 있던 `upstreamRef`만 쓰고 버림(총 22 git + 후속 broadcast 38 git). | 호스트 Git/VCS 유틸리티 경량화 | `M1 C13`, `M2 C17` |
| **`#40305`** (fixes `#40278`) (`perf(server): push and commit-and-push read the full git status once instead of three times`) | **OPEN PR** (`9377e334187b`) | `[PR diff 확인]` `[이슈 확인]` `apps/server/src/git/GitManager.ts`, `apps/server/src/vcs/{GitVcsDriver.ts, GitVcsDriverCore.ts}`. Push / Commit & push 시 `runStackedAction`·`pushCurrentBranch`·`buildCompletionToast`가 각각 `statusDetails`를 3회(최대 76 git) 실행하던 것을, 뒤 두 호출이 worktree 스캔 없는 `statusDetailsRemote(..., { includeAheadOfDefault: false })`를 쓰도록 변경. | `M1` `af publish` (원격 push는 `af`가 수행), 호스트 Git 상태 표시 경량화 `[문서 확인]` | `M1 C13`, `M2 C18` |
| **`#40304`** (fixes `#40279`) (`perf(server): a tracked file's Diff panel patch skips the untracked-file listing`) | **OPEN PR** (`528b90d9be9b`) | `[PR diff 확인]` `[이슈 확인]` `apps/server/src/vcs/GitVcsDriverCore.ts`, `apps/web/src/components/diffs/useReviewFilePatches.ts`, `apps/mobile/src/features/review/useReviewDiffData.ts`, `packages/contracts/src/review.ts`. 이미 추적 중인 수정 파일 패치 조회마다 `git ls-files --others`를 선행 실행하던 것을 `changeType !== "new"`일 때 실제 인덱스 `readStats` 확인으로 생략. | 호스트 Diff 패널 리뷰 경로 | `M1 C13`, `M2 C20` |
| **`#40277`** (fixes `#40249`) (`perf(server): status of a repository without a remote skips remote lookups`) | **MERGED PR** (`dbee98076981`, `2026-11-21T11:41:45Z`) | `[PR diff 확인]` `[이슈 확인]` `apps/server/src/git/GitManager.ts`, `apps/server/src/vcs/{GitVcsDriver.ts, GitVcsDriverCore.ts}`. remote가 없는 로컬 전용 저장소에서도 매 status refresh마다 `resolveHostingProvider`·`resolvePrimaryDefaultBranchName`·`lookupStatusPr` 등 ~11개 git 명령을 실행하던 것을 `hasAnyRemote`(`primaryRemoteExistsCache`)로 선차단(단 `exists=false`는 TTL 0으로 캐시하지 않아 외부 `git remote add`를 즉시 반영). | 로컬 전용 git 저장소 지원 (`af` 테스트·로컬 워크플로) `[문서 확인]` | `M1 C13`, `M2 C18` |
| **`#40216`** (fixes `#40182`) (`fix(server): per-file diff reads reuse the preview's merge base`) | **MERGED PR** (`933eb64bf183`, `2026-11-21T10:10:16Z`) | `[PR diff 확인]` `[이슈 확인]` `apps/server/src/vcs/GitVcsDriverCore.ts`, `useReviewFilePatches.ts`, `useReviewDiffData.ts`, `packages/contracts/src/review.ts`. 대용량 diff 스크롤 시 파일별 `getReviewDiffPreview`마다 `currentBranch`·`baseRef`·`merge-base` 3개 git 프로세스를 중복 실행하던 것을 preview가 내려준 `mergeBase`(OID/`HEAD` 정규식 제한) 재사용으로 절반 감축. | 호스트 Diff 패널 리뷰 경로 (`M2 C17` 겹침 감지에서도 base 재사용 고려) | `M1 C13`, `M2 C17 / C20` |
| **`#40217`** (fixes `#40184`) (`fix(client-runtime): opening the Diff panel reads each file patch once`) | **MERGED PR** (`e09eff62531a`, `2026-11-21T09:02:32Z`) | `[PR diff 확인]` `[이슈 확인]` `packages/client-runtime/src/state/{review.ts, runtime.ts, runtime.test.ts}`. Diff 패널 오픈 직후 파일 패치 요청과 `metadataOnly` preview 재검증이 동시에 나가고, 2초 뒤 재검증 응답이 오면 동일 4개 패치를 중복 fetch하던 문제를 `requestedAt` 타임스탬프 기반 `previewRevision` 비교로 차단. | 호스트 클라이언트 Atom/쿼리 캐시 중복 요청 방지 | `M1 C13` |
| **`#40268`** (fixes `#40247`) & **`#40211`** (fixes `#40183`) *(인덱스 복사·이중 stat)* | **MERGED PR** (`ec47b4fe02be`, `1d734f6570b3`, `2026-11-21`) | `[PR diff 확인]` `[이슈 확인]` `apps/server/src/vcs/GitVcsDriverCore.ts`, `packages/client-runtime/src/state/review.ts`, `packages/contracts/src/review.ts`. (`#40268`) 미추적 파일 단건 diff마다 4.5 MB `.git/index` 전체를 복사·확장(`expandSplitIndex`)·`diff --cached`하던 것을 단일 경로용 빈 임시 `GIT_INDEX_FILE`로 대체. (`#40211`) 2단계 Changes preview가 1단계 `trackedOnly` stat(9 git)을 2단계에서 통째 반복하던 것을 일회성 `completionToken`(TTL 30 s, 최대 16건)으로 재사용. | 호스트 Diff 패널 / 변경 파일 목록 경로 | `M1 C13`, `M2 C17` |

### 3.3 Claude / Codex / MCP / 다중 프로바이더 / 계정 안전성 및 선별 회귀 사례

| `t3code` 이슈·PR | 상태 (조회일 2026-11-21) | 직접 확인된 파일 및 원인 요약 | CodeDen 대응 (`codeden-upstream-issues-guard.md`) | `agentflow-desk` 대상 패키지 |
|---|---|---|---|---|
| **`#40285`** (`Claude Max 20x account suspended about 5 minutes after starting to use T3 Code`) | **OPEN ISSUE** | `[이슈 확인]` Claude Code CLI에 Claude Max 20x 구독 계정을 로그인한 뒤 T3 Code를 GUI로 사용한 지 약 5분 만에 계정이 정지되었다는 사용자 보고(로그·버전·환경 미기재, 인과관계 미증명). | `#561` / `#584` (구버전 `claude`가 `auth status`를 유료 프롬프트로 13초 실행하는 우발적 호출 차단) `[문서 확인]` | `DESIGN.md §0.5 UD2`, `M1 C1 / C3 / C6`, `M5 C24` |
| **`#40284`** + **`#40300`** (`Antigravity sessions start their prompt before profile MCP servers load...`) | **OPEN ISSUE** + **OPEN PR** (`86e6d72a138d`) | `[이슈 확인]` `[PR diff 확인]` `apps/server/src/orchestration-v2/Adapters/AntigravityAdapterV2.ts`, `apps/server/src/provider/acp/AntigravityAcpSupport.ts`, `AcpSessionRuntime.ts`, `Orchestrator.ts#L14859`. `session/new` 직후 38–160 ms 만에 `session/prompt`를 전송해 프로필 `mcp_config.json`의 MCP 서버가 로드·OAuth 갱신되기 전에 모델 첫 턴이 시작되어 도구가 누락됨. 특히 위임 스레드는 턴마다 프로세스를 재기동해 매 턴 도구 누락. `#40300`이 `create`/`load`/`resume`/`fork` 시 프로필 서버 목록을 `mcpServers`에 명시 전달해 프리로드를 강제(단, 자격 증명 헤더는 config에 남기고 빈 `headers: []`만 전달). | `#582` (`#569` PM `start_session` 도구/프로바이더 준비 검증 — `codeden-upstream-issues-guard.md` §2.4) `[문서 확인]` | `M1 C6`, `M2 C16` (PM), `M3 C21` (Orchestrator) |
| **`#40317`** (fixes `#30429`) (`fix(server): a provider switch tells the next provider about the goal the previous one owns`) | **OPEN PR** (`ac45429c2479`) | `[PR diff 확인]` `apps/server/src/orchestration-v2/{ContextHandoffDelivery.ts, ContextHandoffService.ts, Orchestrator.ts}`, `packages/contracts/src/orchestrationV2.ts`, `ProviderSwitch.integration.test.ts`. 프로바이더 전환 시 대화 이력만 넘기고 이전 프로바이더 스레드가 소유한 미완료 목표(`goal`: 목적·상태·소유 스레드·토큰 사용량)를 구조화 필드로 전달하지 않아, 긴 이력 트리밍 시 목표/소유권이 유실되고 새 프로바이더가 중복 목표를 생성함. `OrchestrationV2ContextHandoff.goals` 필드로 트리밍 밖에 고정 렌더링하고 재생성 금지를 명시해 해결. | `#581` (역할 모델/프로바이더 교체), `#583` (`K27` 고정), `DESIGN.md §10.2` (INBOX `"다른 프로바이더로 이어받기"`는 attempt 회전) `[문서 확인]` | `M2 C17` (이어받기/전환), `M2 C16`, `M3 C21` |
| **`#40224`** + **`#40228`** (`delegate_task fails with misleading model_unavailable when target.model uses model:<providerInstanceId>/<model> syntax...`) | **OPEN ISSUE** + **OPEN PR** (`9087f9a2b923`) | `[이슈 확인]` `[PR diff 확인]` `apps/server/src/mcp/OrchestratorMcpService.ts`, `OrchestratorMcpService.test.ts`. 에이전트가 composer 표기 `model:<providerInstanceId>/<model>`(또는 `<id>/<model>`)을 `target.model`에 넣고 `providerInstanceId`를 생략하면, `resolveTarget`이 부모 프로바이더 목록에서만 모델을 검사해 오해 소지가 있는 `model_unavailable` 오류를 냄. `#40228`의 `withInstancePrefixedModel`이 (1) 부모 프로바이더가 해당 문자열을 그대로 광고하거나(`opencode/big-pickle` 보존) 모델 목록이 비고 `model:` 접두사가 없는 경우를 먼저 보호한 뒤, (2) 첫 `/` 앞부분이 등록된 `instanceId`와 일치할 때만 분리 라우팅. | `#582` (`z.enum` + `tools.lock.json` 기반 프로바이더 열거), `#585`/`#586` (OpenCode 접두사 모델 ID 교훈) `[문서 확인]` | `M2 C16 / C17`, `M3 C21` |
| **`#40292`** (`Context window capped at 200K despite setting model to claude-fix[1M] (custom model)`) | **OPEN ISSUE** | `[이슈 확인]` 사용자가 1M 컨텍스트용 커스텀 모델 `claude-fix[1M]`을 설정했으나 실제 Claude Code `/context` 출력에는 `[1M]` 접미사 없는 `claude-fix`가 전달되어 200K로 제한된 보고. 유지보수자 댓글은 T3 Code가 UI picker에서 고른 모델 ID를 그대로 넘기며, 사용자 설정 위치(T3 Settings vs `~/.claude/settings.json` / `ANTHROPIC_MODEL`) 확인이 필요하다고 질의. | `#581` (`settings.providers.<role>`), `#583` (`K27` `exec_args` 고정), `#586` (모델 ID 무음 변조/fallback 금지) `[문서 확인]` | `M1 C6`, `M2 K27 / C16 / C17` |
| **`#24300`** + **`#25123`** *(선별: `codex`)* (`Shared Codex app-server backlogs or dies silently; thread/start hangs for hours`) | **OPEN ISSUE** + **OPEN PR** (`e4bb6c0d7d22`) | `[이슈 확인]` `[PR diff 확인]` `packages/effect-codex-app-server/src/protocol.ts`, `apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts`, `ProviderTurnStartService.ts`, `EffectWorker.ts`. (1) 공유 Codex `app-server`가 중단되거나 Linux Secret Service(`gnome-keyring`) 잠금으로 멈추어 요청에 답하지 않고 `skills/changed` 알림만 보낼 때, `Deferred.await`에 타임아웃이 없어 `thread/start`·`thread/resume`·`turn/start`가 수 시간 무한 대기. (2) `#25123`이 2분 `CODEX_APP_SERVER_REQUEST_DEADLINE`, transport 종료 전파, 2초 종료 에스컬레이션을 추가하고 타임아웃 시 새 native 스레드 fallback을 막음. | `CONTRACTS.md §12` (모든 lock/호출 유한 기한), `M1 C11` (10초 조기 종료 백오프), `M2 C19` (한 턴 30분 기한), `M4 K16` (`DBUS_SESSION_BUS_ADDRESS` 제거) `[문서 확인]` | `M1 C6 / C11`, `M2 C19`, `M4 K16` |
| **`#30989`**/`#31031` + **`#30986`**/`#31056` + **`#31038`** *(선별: `claude` · `abort`)* (`Force stop` & `Claude Stop` 고착/오판) | **OPEN PR** (`#31031`, `#31056`) + **MERGED PR** (`#31038`) | `[이슈 확인]` `[PR diff 확인]` `Orchestrator.ts`, `ThreadManagementService.ts`, `ClaudeAdapterV2.ts`, `ProviderSessionManager.ts`. (`#30989`/`#31031`) 프로바이더 턴이 이미 `completed`인데 런이 `running`으로 남았을 때 Force stop이 `run.interrupt`만 반복해 타임아웃 시 계속 `running`에 고착. (`#30986`/`#31056`) Claude foreground 턴 완료 후 백그라운드 작업이 남은 상태에서 Stop 시 10s close 미확인을 성공으로 처리해 Force stop 기회를 박탈. (`#31038`) Force stop 정리가 같은 세션의 후속 큐 턴까지 함께 파괴. | `#590` (교체·무응답 러너 회수 + `superseded` 처리), `CONTRACTS.md §2.3, §5.1, §6.4` (`abort.intent` + `cgroup.kill` + `attempt` 분리) `[문서 확인]` | `M0`, `M1 C6 / C11` (구조적 방어 검증 대상) |
| **`#27065`** + **`#40325`** *(선별: `worktree`)* (`Fork` 워크트리 덮어쓰기 및 `async: false` setup 무시) | **OPEN ISSUE** 둘 다 | `[이슈 확인]` (`#27065`) 워크트리 스레드를 `t3_thread_fork` / UI 포크 시 항상 원본 워크트리를 재사용해 두 스레드가 같은 파일을 동시 덮어씀. (`#40325`) `t3.json`에서 가져올 때 `async: false` 필드가 탈락하고, 저장해도 `runOnWorktreeCreate` 완료 전에 에이전트가 병렬 기동됨. | `M1.md §5` (`int-<run>` `fork`/`handoff`/`review` 409 거절), `M1 C6` 표 (`apps/runner/src/workspace/setup.ts` 비활성화) `[문서 확인]` | `M1 C6 / C7` |
| **`#39177`** *(선별: `sqlite`)* (`SQLITE_CORRUPT after in-app server self-update: duplicate server process during launcher handoff`) | **OPEN ISSUE** | `[이슈 확인]` `t3 __service-launcher`가 인앱 자가 업데이트(`0.1.9` → `0.1.11`) 인계 중 복수 서버 프로세스(심지어 구 `0.1.9` 런타임까지)를 기동해 이미 마이그레이션(89→99)된 ~3 GB WAL `statev2.sqlite`를 동시/역행 접근해 `database disk image is malformed` 발생. | `#588` / `#590` (중복 프로세스/락 회수), `S-3` / `S-4` / `CONTRACTS.md §20.1` (`projection.db` 캐시화), `M5 C28` (층 분리) `[문서 확인]` | `M1 C4 / C6`, `M5 C24 / C28` |
| **`#15579`** + **`#38399`** *(선별: `memory leak`)* (`Preview tabs from other threads stay alive as hidden, unthrottled webviews`) | **OPEN ISSUE** + **OPEN PR** (`5a71afe2abc9`) | `[이슈 확인]` `[PR diff 확인]` `apps/web/src/browser/{ElectronBrowserHost.tsx, HostedBrowserWebview.tsx, hostedBrowserWebviewStyle.ts}`, `apps/desktop/src/preview/Manager.ts`. 타 스레드의 프리뷰 탭이 패널을 닫거나 스레드를 옮겨도 `-100000px`로 숨겨진 live Chromium `<webview>` 렌더러로 남아 13–110개 렌더러가 2.7–16.7 GB RAM, Gamepad 245 Hz 폴링, 오디오 중복 재생을 유발. `#38399`가 미표시 10분 경과 `<webview>` DOM 제거(단 상태는 유지) 및 숨은 완료 탭 자동 마운트 차단을 도입. | `#565` (완료 후 2.8 GB RAM / 47% CPU 점유 — `codeden-upstream-issues-guard.md` §2.6), `M1 C6` (`runner/browser/launcher.ts` 비활성) `[문서 확인]` | `M1 C1 / C6`, `M1/M6 QA` |
| **`#38568`** + **`#38580`** *(선별: `electron`)* (`Linux AppImage child processes still receive SIGBUS after mount teardown`) | **OPEN ISSUE** + **OPEN PR** (`7fae3f9b1d14`) | `[이슈 확인]` `[PR diff 확인]` `apps/desktop/src/app/DesktopPreReadyPlatform.ts`, `apps/desktop/src/backend/DesktopBackendConfiguration.ts`, `native/resource-monitor/src/main.rs`. AppImage 메인 프로세스가 크래시/`SIGKILL`로 종료되면 `/tmp/.mount_*` FUSE 마운트가 즉시 해제되고, 그 안에서 실행 중이던 서버·모니터·Chromium `network-service` 유틸리티 자식이 `SIGBUS`(`BUS_ADRERR`)로 코어덤프. `#38580`이 `setpriv --pdeathsig KILL --` 및 `NetworkServiceInProcess2` 플래그로 대응. | `M5 C24` (`first-run.ts`가 번들 `af`를 `<state>/install/<version>-<hash>/af`로 복사 후 실행) `[문서 확인]` | `M5 C24` |

### 3.4 설치본 / 패키징 / 업데이트 / 버전 핸드셰이크 (`M4` / `M5`)

| `t3code` 이슈·PR | 상태 (조회일 2026-11-21) | 직접 확인된 파일 및 원인 요약 | CodeDen 대응 (`codeden-upstream-issues-guard.md`) | `agentflow-desk` 대상 패키지 |
|---|---|---|---|---|
| **`#40294`** (`Interrupted Linux .deb auto-update leaves AppArmor profile removed and T3 Code unable to launch`) | **OPEN ISSUE** | `[이슈 확인]` `apps/desktop/src/updates/DesktopUpdates.ts:957-960`, `DesktopLifecycle.ts:265-282`, `electron-updater` `DebUpdater.doInstall`. (1) 열린 창이 있는 상태에서 `pkexec ... dpkg -i`를 `child_process.spawnSync`로 메인 스레드에서 30초+ 동기 실행해 UI가 프리징되고 강제 종료 유발. (2) `electron-builder` 생성 `postrm`이 `$1`(`upgrade` vs `remove`)을 구분하지 않고 unpack 직후 `/etc/apparmor.d/t3code`를 삭제. (3) 트랜잭션이 `iU`에서 중단되면 Ubuntu 24.04+/26.04(`kernel.apparmor_restrict_unprivileged_userns=1`)에서 재실행 시 `chrome-sandbox` `0755` 폴백 후 `SIGTRAP` 무음 크래시. | `T9` 자동 업데이트 비활성 (`M1 C1`, `M5 §1`), `CONTRACTS.md §23` 수동 갱신, `M5 C24/C28` `[문서 확인]` | `M1 C1`, `M5 C24 / C28` |
| **`#40322`** (`T3 Connect link rejected with not_authorized on every start after 0.1.10 -> 0.1.11`) | **OPEN ISSUE** | `[이슈 확인]` headless Linux 호스트 `0.1.10` → `0.1.11` 업데이트 후 서버 시작마다 릴레이 인증 `not_authorized` 및 `ServerAuthCloudMintPublicKeyMissingError`로 거절되고 앱에는 `Host version: 0.1.10` stale 버전과 `endpoint_request_failed`가 표시됨. 또한 `t3 connect status`는 링크 폐기 상태인데도 `✓ Other devices can reach this machine` 모순 출력을 냄. | `T9` 원격 접속 비활성 (`M1 C1`), `CONTRACTS.md §14, §23, §25.4` (`af-board/1`의 `self` + `kit` 버전/해시 및 `kit_too_old` / `state_root_mismatch` 정직한 진단) `[문서 확인]` | `M1 C1 / C3`, `M5 C28` |

---

## 4. 카테고리별 예방 가드 체크리스트 및 자동 회귀 시험 명세

모든 체크리스트와 시험 명세는 **`S-1`–`S-4`**, **ADR-0001** (특히 Fail-Fast, Guard Clauses, SRP, 코드 의심하기, `no-comments`), **`IMPLEMENTER-GUIDE.md §3`** (가짜 프로바이더·`AF_SEAM_BIN` 사용, 유료 호출 0건, skip/완화 금지, 장치 끄기 실패 확인)을 준수하도록 설계했다 `[문서 확인]`.

---

### 4.1 UI · React · 스트리밍 · 입력 · 인코딩 (`M1 C1 / C6 / C13`)

**예방 가드 체크리스트**
- [ ] **`ChatMarkdown` 재마운트 opacity 보호 및 메모리 상한 (`#40301`, ADR-0001 코드 의심하기)**: 스레드 전환·가상화 스크롤로 스트리밍 마크다운이 재마운트될 때 이미 보인 블록에 entry fade(`opacity: 0`)를 재실행하지 않되, `#40301`의 무한 성장 `shownStreamingIds` `Set` 패턴을 그대로 들여오지 않고 **LRU/상한(예: 최근 256개 ID) 또는 완료(`isStreaming === false`) 시 정리**로 힙 누수를 막는다.
- [ ] **Late-read steer 응답 보존 (`#40265`)**: Claude 어댑터에서 턴 종료(`end_turn`/result) 직후 대기 steer로 같은 실행 구간이 이어질 경우, 직전 완료 답변을 `"Continued for …"` 아래로 접지 않고 최종 답변(`final_answer`)으로 보존한다.
- [ ] **활성 턴 중 슬래시 커맨드 오조향 차단 (`#40316`, `M1.md §5`)**: `af_run` 세션의 `desired == "live"` 턴 중 순수 슬래시 커맨드(`/compact` 등)는 `steer`로 바로 찔러 실행 중 작업을 덮어쓰지 않고 큐에 대기시키며, `desired != "live"`일 때 `messages`/`steer`/`compact`/`queue send-now`는 `M1.md §5`대로 `409`를 반환한다.
- [ ] **파일 미리보기 스크롤 상태 분리 (`#40225`)**: 파일 미리보기 스크롤 오프셋은 원장이나 서버 DB(`S-4`)가 아니라 웹 클라이언트 메모리/스토리지에 `(projectId, cardOrThreadKey, path)` 단위로만 보관(상한 적용)하고 스레드 전환·복귀 시 복원한다.
- [ ] **Read-only composer 입력 가드 (`#40253`, ADR-0001 가드 절)**: 받아쓰기(dictation) 또는 `af_run`의 읽기 전용/대기 잠금 상태(`freezesEditor`)에서는 type-to-focus, paste-to-focus, citation 삽입 경로 진입부에서 즉시 `return false`로 조기 반환한다.
- [ ] **비-UTF-8(GBK/GB18030/EUC-KR) 첨부 스레드 오염 차단 (`#40310`, ADR-0001 빠른 실패)**:
  - 첨부 텍스트 디코딩 시 UTF-8 실패 시 UTF-16 BOM뿐 아니라 한국어/중국어 레거시 파일(EUC-KR/CP949, GB18030) 또는 명시적 디코딩 실패 안내를 지원한다.
  - **절대 규칙 (Thread Poisoning 방지)**: 특정 첨부 1건의 인코딩/파싱 실패가 대화 이력에 남아 **후속 턴 또는 세션 재개(`replay` / handoff) 시마다 전체 턴을 반복 실패시키지 않도록**, 이력 재전달 경로에서는 실패한 첨부를 대체 안내 플레이스홀더(`[attachment omitted: non-UTF-8 file <name>]`)로 격리하고, UI에는 일반 오류 대신 실제 첨부 파일명과 인코딩 오류 원인을 그대로 표시한다.
- [ ] **숨김/최소화 Electron 창 캡처 규율 (`#40263`, `M1 C6`)**: `af` 카드 워커에서는 `apps/runner/src/browser/launcher.ts`가 꺼져 있으므로(`M1 C6`) 상시 영향은 없으나, 일반 세션 또는 향후 M6 E2E에서 Electron 프리뷰 host가 활성화된 경우 `!isVisible() || isMinimized()` 상태에서 캡처/입력 대기 시 유한 상한(2 s) 프롬프트 프레임 넛지(`capturePage`) 또는 headless 격리 경로만 허용한다.

**자동 회귀 시험 명세 (`apps/web/test/`, `apps/server/test/`, 가짜 프로바이더 사용)**
1. `streaming-markdown-remount-no-fade-and-bounded-cache` (`M1 C13`, `#40301`): 스트리밍 중인 `ChatMarkdown`을 언마운트 후 재마운트할 때 기존 문단 `opacity`가 즉시 `1`이고, 1,000개 이상의 서로 다른 `streamingId`를 순회해도 추적 캐시 크기가 상한 이내로 유지됨을 단언한다. (끄면 실패: `remounted` 추적 비활성 시 `opacity: 0` transition 발생.)
2. `claude-late-read-steer-preserves-prior-final-answer` (`M1 C6/C13`, `#40265`): 가짜 Claude SDK 스트림이 긴 답변과 `result`를 낸 뒤 19 ms 후 대기 중인 steer를 처리하는 시나리오에서 앞선 답변이 `final_answer`로 보존됨을 단언한다.
3. `slash-command-queues-instead-of-steering-and-nonlive-returns-409` (`M1 C7/C13`, `#40316`): 활성 턴 중 `/compact`는 steer로 치환되지 않고 대기열에 들어가며, `PAUSED`/`CANCELLED` `af_run` 세션에서는 `compact`·`steer`·`send-now` 모두 `409`를 냄을 확인한다.
4. `composer-ignores-type-and-paste-while-readonly` (`M1 C13`, `#40253`): `speechInput.freezesEditor = true` 상태에서 대화 영역 클릭 후 타이핑/붙여넣기 이벤트 발생 시 draft가 1바이트도 변하지 않음을 단언한다.
5. `non-utf8-attachment-does-not-poison-subsequent-turns` (`M1 C6/C13`, `#40310`): 가짜 EUC-KR/GB18030 바이트(`0xB0 0xA1` 등)를 담은 `.csv` 첨부를 보낸 뒤 (a) 오류 메시지에 파일명과 인코딩 원인이 노출되고 (b) 후속 평문 메시지 및 컨텍스트 재구성 턴이 영구 실패하지 않고 정상 진행됨을 단언한다. (끄면 실패: 이력 replay에서 원본 비-UTF-8 첨부를 무조건 재디코딩하면 2번째 턴도 실패.)

---

### 4.2 투영 · 상태 복구 · 동시성 · 중복 Git 호출 (`M1 C4/C11/C13`, `M2 C17/C18`)

**예방 가드 체크리스트**
- [ ] **`projection.db` 단방향 스냅숏 교체 및 손상 자동 복구 (`M1 C4`, `S-3`, `S-4`, `#39177`, `#40319`)**:
  - `apps/server/src/af/projector.ts`와 `projection-db.ts`는 오직 `af status --all --board` JSON 출력만 입력으로 받아 프로젝트 단위 단일 SQLite 트랜잭션으로 통째 교체한다(`CONTRACTS.md §20.1`).
  - 이벤트 스트림(`af status --all --watch --events`)은 **"다시 읽기 트리거"로만** 사용하며 이벤트 replay로 상태를 조립하지 않는다(`CONTRACTS.md §10` — `#40319` 구조적 차단).
  - `projection.db` 열기 실패·`SQLITE_CORRUPT`·스키마 불일치 시 복구를 시도하지 않고 즉시 기존 파일을 백업/삭제 후 `af status --all --board`로 재생성한다(`E-3`, `T7`).
  - `projector`의 10초 주기 refresh + `af reconcile --all --timeout 5` 및 `--watch` 이벤트 트리거는 **single-flight(진행 중이면 완료 후 최대 1회 coalesced 재실행)** 로 직렬화해 `#40312` 같은 중복 실행을 막는다.
- [ ] **호스트 Git 조회 중복·인덱스 복사 방지 (`M1 C13`, `M2 C17/C18`, `#40312`, `#40313`, `#40305`, `#40304`, `#40277`, `#40216`, `#40217`, `#40268`, `#40211`)**:
  - 워크트리 제거/상태 변경 RPC 완료 후 서버가 이미 `refreshStatus`를 시작한 경우 클라이언트가 뒤이어 중복 `vcs.refreshStatus`를 연쇄 큐잉하지 않도록 코얼레싱한다(`#40312`).
  - `git status` / `diff --numstat` / `merge-base` / `ls-files --others` 등 고비용 worktree 스캔은:
    1. branch/upstream만 필요하면 `statusDetailsRemote` 경량 조회만 호출(`#40305`, `#40313`),
    2. `hasAnyRemote` 확인(단 `false`는 캐시 금지)으로 로컬 전용 저장소에서 원격 조회 생략(`#40277`),
    3. Diff 패널 오픈 시 preview `mergeBase` 전달(`#40216`), `changeType` 기반 untracked listing 생략(`#40304`), single-file untracked diff는 전체 `.git/index` 복사 대신 단일 파일 빈 임시 인덱스 사용(`#40268`), `trackedOnly` 1차 결과를 2차 `complete` 패스가 토큰으로 재사용(`#40211`), 클라이언트 query revalidation 중 읽은 패치 중복 재요청 차단(`#40217`)을 적용한다.
  - `M2 C17` 겹침 감지(`git diff --name-only <base>..<HEAD>`)는 `card_state`가 살아 있는 run만 대상으로 single-flight 실행하고 전체 worktree `numstat`/untracked 스캔을 섞지 않는다.
- [ ] **워크트리 경계 및 포크/설정 스크립트 가드 (`M1 C6/C7`, `#27065`, `#40325`)**:
  - `af` 카드의 워크트리(`int-<run>`)를 대상으로 하는 CodeDen `fork`, `handoff`, `review`, `POST /api/sessions`, PTY 열기는 라우트 진입부에서 `409`로 거부한다(`M1.md §5`, `#27065` 차단).
  - `af` 카드 세션에서는 `apps/runner/src/workspace/setup.ts`(`runOnWorktreeCreate` 류)와 `checks-loop.ts`를 끄고, 비-`af` 일반 세션에서 `runOnWorktreeCreate`를 쓸 경우 `t3.json` import 시 `async` 필드 보존 및 `async: false` 완료 대기(`#40325`)를 보장한다.

**자동 회귀 시험 명세 (`apps/server/test/af/`, `apps/server/test/vcs/`, `apps/runner/test/`)**
1. `corrupt-projection-db-is-rebuilt-from-af-board` (`M1 C4`, `#39177`, `E-3`): `projection.db` 파일에 임의 바이트를 덮어써 `SQLITE_CORRUPT`를 유발한 뒤 투영기를 기동하면 크래시 없이 손상 DB를 폐기하고 `af status --all --board` 스냅숏으로 동일 테이블 행을 복구함을 단언한다.
2. `projector-coalesces-watch-and-periodic-refresh-single-flight` (`M1 C4`, `#40312`): `af status --all --board`가 지연되는 동안 `--watch` 이벤트 5줄과 10초 타이머가 겹쳐 들어와도 동시 실행은 최대 1개, 후속 coalesced 실행은 최대 1회만 호출됨(`af-calls.jsonl` 카운트)을 단언한다.
3. `git-status-and-diff-avoid-redundant-worktree-scans-and-index-copies` (`M1 C13`, `#40304`/`#40305`/`#40268`/`#40277`/`#40216`/`#40217`): (a) 리모트 없는 저장소 refresh 시 원격 git 명령 0건, (b) tracked 파일 패치 조회 시 `--others` 0건 및 `merge-base` 0건, (c) untracked 단건 패치 조회 시 `.git/index` 복사 0건, (d) preview 재검증 중 연 Diff 패널의 패치 요청 1회를 가짜/모의 git spawner 로그로 단언한다.
4. `af-worktree-refuses-fork-handoff-session-and-pty` (`M1 C6/C7`, `#27065`, `E-7`): `int-<run>` 경로로 `POST /api/sessions`, `/fork`, `/handoff`, `/review`, `pty.open` 호출 시 모두 `409`이고 `spawn-log.jsonl`에 새 프로세스가 0건임을 단언한다.

---

### 4.3 Claude / Codex / MCP / 다중 프로바이더 / 계정 안전성 (`M1 C3/C6/C11`, `M2 K27/C16/C17/C19`, `M3 C21`, `M4 K16`)

**예방 가드 체크리스트**
- [ ] **프로필/역할 MCP 서버 준비 완료 게이트 (`M2 C16`, `M3 C21`, `M1 C6`, `#40284`, `#40300`)**:
  - PM(`role-pm-*`), Orchestrator(`role-orchestrator-global`), 및 MCP를 쓰는 모든 워커 세션은 **MCP 서버 등록·핸드셰이크/프리로드 목록 주입이 완료된 뒤에만** 첫 모델 프롬프트를 전송한다(`#40300`처럼 세션 생성/재개/로드 시점에 필요한 MCP 서버를 명시 전달하거나 준비 완료를 확인).
  - 특히 `M2 C16` PM은 `get_project_status`·`start_session`·`message_session` 3종만, `M3 C21` Orchestrator는 `get_all_status`·`message_pm` 2종만 갖고, 역할 세션 재기동 시에도 매 기동마다 동일 MCP 도구 집합이 첫 턴부터 노출되어야 한다(`#40284` 재발 방지; 또한 `DESIGN.md §10.1`에 따라 워커에는 불필요한 브라우저 MCP 도구 12종을 기본 제외해 컨텍스트 낭비 차단).
- [ ] **프로바이더 전환·이어받기 시 목표/맥락 비유실 (`M2 C17`, `DESIGN.md §10.2`, `#40317`)**:
  - `af` 카드에서는 완료/단계 상태 정본이 `ledger.jsonl`과 `cards[]`이므로 대화 이력이 잘려도 카드 정본은 잃지 않는다. 다만 사용자가 INBOX에서 `"다른 프로바이더로 이어받기"`(`attempt` 회전 + 새 프로바이더 세션)를 실행할 때, 호스트가 넘기는 프롬프트/컨텍스트 요약 머리말(history trimming 대상 밖)에 **원장 기준 현재 카드 제목·run id·`worktree`·`waiting`/검증 상태(안정 필드만)** 를 구조화해 포함시켜 새 프로바이더가 이전 목표를 오인하거나 중복 작업을 시작하지 않게 한다.
- [ ] **모델/프리셋 식별자 무결성 (`M2 K27 / C16 / C17`, `#40224`, `#40228`, `#40292`)**:
  - `M2 C17` 프리셋(`<home>/presets.json`) 해석 및 `M2 C16` PM `start_session`의 `provider` 파라미터는 `z.enum` + `tools.lock.json` 검증으로 닫혀 있어야 한다(`codeden-upstream-issues-guard.md` §2.4).
  - `<provider>/<model>` 형태가 들어와도 부모/기본 프로바이더에 맹목 fallback해 오해 소지가 있는 `model_unavailable`를 내지 않고(`#40228`), 설정된 모델 ID의 접미사(예: `[1M]` 등)나 `exec_args`를 UI/어댑터가 임의로 절단·변조하지 않고 `start.requested.exec_args`에 원형 그대로 고정한다(`#40292`, `M2 K27`).
- [ ] **공유/장기 프로바이더 RPC 유한 데드라인 및 키링 hang 방어 (`M1 C11`, `M2 C19`, `M4 K16`, `#24300`, `#25123`)**:
  - Codex `app-server`의 `initialize`, `thread/start`, `thread/resume`, `turn/start`, `turn/steer` 등 모든 JSON-RPC 요청에 유한 데드라인(예: `#25123`의 2분 또는 설정된 기한)을 건다. 응답 없이 알림(`skills/changed`)만 오는 좀비 상태에서도 데드라인 초과 시 요청을 실패시키고 해당 세션을 은퇴(`close()` + 2초 뒤 강제 종료 에스컬레이션)시킨다.
  - `M0`/`M4 K16`의 워커 환경 `DBUS_SESSION_BUS_ADDRESS` 제거와 연계해, Linux headless 환경에서 잠긴 D-Bus 키링 대기로 프로세스가 `futex`/`epoll`에 영구 정지하더라도 무한 대기하지 않고 타임아웃 후 `attach-loop` 백오프(`10초 내 3회 → 5분 대기`) 또는 `M2 C19` 30분 턴 기한 → INBOX 알림으로 표면화한다.
- [ ] **Claude 구독 계정 안전성 및 UD2 격리 경계 준수 (`DESIGN.md §0.5 UD2`, `#40285`, `codeden-upstream-issues-guard.md` §2.1)**:
  - `#40285`는 인과관계가 미확정이나, `DESIGN.md §0.5 UD2` 및 `§9.3 K1`에 따라 AgentFlow Desk는 **항상 (1) 사용자 로컬 머신에서, (2) 공식 Claude Code CLI를, (3) 사용자 본인 로그인으로만 하위 프로세스 실행**한다.
  - 자격 증명 토큰(`~/.claude*`, `auth.json`, OAuth 토큰)을 읽거나 꺼내어 서버/타 프로세스/원격으로 옮기지 않고, 무인·원격·공유 실행을 차단한다(`T9` 원격 접속 끔, `UD2`).
  - 또한 `codeden-upstream-issues-guard.md` §2.1(`#561`/`#584`)대로 구버전 `claude` CLI에 `auth status`를 호출해 유료 채팅 프롬프트가 나가는 사고를 0회로 차단한다.
- [ ] **Stop / Force stop 오판 방지 (`#30989`, `#30986`, `#31038`, `M1 C6/C11`)**:
  - `af_run` 카드의 중단은 오직 `af abort --run` / `af abort --origin` (`abort.intent` + `cgroup.kill` + `attempt` 분리)으로만 수행하며(`S-1`, `S-2`), 러너 세션 종료 타임아웃이 나더라도 호스트가 `af` 원장 상태를 추측해 `"stopped"`로 덮어쓰지 않고 `af status --board`의 `card_state`(`ABORTING` / `CANCELLED`)와 `cleanup.pending`만 반영한다.
  - 비-`af` 세션 또는 러너 내부 `close()`에서도 query 종료 미확인 타임아웃을 성공으로 간주하지 않는다(`#30986`).

**자동 회귀 시험 명세 (`apps/server/test/`, `packages/providers/test/`, 가짜 프로바이더 사용)**
1. `role-session-waits-or-passes-mcp-tools-before-first-prompt` (`M2 C16`, `M3 C21`, `#40284`/`#40300`): 느리게 초기화되는 가짜 MCP 서버(또는 프로필 설정 MCP)를 붙인 PM/Orchestrator 역할 세션에서 첫 `prompt` 요청 이전에 MCP 서버 초기화/등록이 완료되고 첫 모델 요청부터 허용 도구(`get_project_status`·`start_session`·`message_session` / `get_all_status`·`message_pm`)가 전부 포함됨을 단언한다.
2. `provider-switch-handoff-preserves-card-goal-outside-trimmed-history` (`M2 C17`, `#40317`): 긴 가짜 이력이 트리밍되는 조건에서 `"다른 프로바이더로 이어받기"` 시 새 프로바이더 첫 입력에 현재 run의 목표·`worktree`·상태 요약이 유지됨을 단언한다.
3. `model-preset-preserves-suffix-and-rejects-ambiguous-provider-slug` (`M2 K27/C16/C17`, `#40224`/`#40292`): `claude-fix[1M]` 같은 접미사 포함 모델 문자열이 `start.requested.exec_args`와 가짜 프로바이더 `argv`까지 원형 보존되고, 미등록/교차 `provider/model` 입력은 무음 fallback 없이 명시 거절됨을 단언한다.
4. `codex-app-server-unanswered-request-times-out-and-retires-session` (`M1 C11`, `M2 C19`, `#24300`/`#25123`): `skills/changed` 알림만 주기적으로 보내면서 `thread/start`·`thread/resume`에 답하지 않는 가짜 Codex `app-server`를 상대로 유한 데드라인 후 요청이 실패하고 세션이 종료되며(타임아웃 0 → hang으로 테스트 실패) 후속 처리가 멈추지 않음을 단언한다.
5. `ud2-no-credential-file-read-and-no-auth-probe-on-old-cli` (`M1 C3/C6`, `#40285` 대응 + `#584`): `af` 워커·호스트 기동 및 `tools.ts` 검사 중 가짜 `~/.claude*`/`~/.codex*` 비밀 파일 접근 0건, 구버전 가짜 `claude` 대상 `auth status` 호출 0건, `session env` 허용 목록 외 `*_TOKEN`/`*_KEY` 누출 0건을 단언한다.

---

### 4.4 Electron 메모리 · 네이티브 크래시 · OS 패키징 · 버전 핸드셰이크 (`M1 C1/C6`, `M5 C24/C28`)

**예방 가드 체크리스트**
- [ ] **숨은 웹뷰/브라우저/타이머 누수 차단 (`M1 C6`, `M1/M6 QA`, `#15579`, `#38399`, `#565`)**:
  - `M1 C6`에서 `af` 카드의 러너 브라우저(`apps/runner/src/browser/launcher.ts`)는 꺼져 있다. 일반 세션이나 M6 웹 미리보기가 켜질 때도 숨겨진 탭(`!visible` 또는 완료된 스레드)을 `-100000px` CSS 오프스크린 상태로 무기한 방치하지 않고 유휴 타이머(예: 10분) 후 `<webview>` DOM/렌더러를 파괴하고 완료/취소 스레드 정리 시 즉시 닫는다(`#38399`).
  - 완료된 `af` 세션(`stopped`/`CANCELLED`/`READY_TO_MERGE`) 종료 시 stdout/stderr 리스너, 이벤트 버퍼, 타이머, 자식 핸들을 즉시 해제한다(`codeden-upstream-issues-guard.md` §2.6).
- [ ] **Linux AppImage 마운트 해제 `SIGBUS` 차단 (`M5 C24`, `#38568`, `#38580`)**:
  - `M5 C24` 규칙(`first-run.ts`)대로 번들된 `af` 바이너리를 AppImage FUSE 마운트(`/tmp/.mount_*`) 안에서 직접 실행하지 않고 **`<state>/install/<version>-<hash>/af`로 먼저 복사한 뒤** 그 경로를 `tools.lock.json`에 고정한다. 이로써 데스크톱 종료/크래시 후 마운트가 풀려도 `af` 감독자·워커는 `SIGBUS`를 받지 않는다.
  - 서버·모니터 등 AppImage 내부 경로에서 뜨는 호스트 자식 프로세스는 Linux AppImage 실행 시 `PR_SET_PDEATHSIG(SIGKILL)`(또는 `setpriv --pdeathsig KILL --`)를 걸고, Chromium 네트워크 서비스는 `NetworkServiceInProcess2` 등으로 마운트 해제 후 잔류 실행을 막는다(`#38580` 교훈 — 단, `M5 C24` "데스크톱을 닫아도 워커는 계속 돈다" 정책과 충돌하지 않도록 정상 종료 시 분리되는 러너와 AppImage 마운트 의존 프로세스를 구분해, AppImage 마운트 내 바이너리를 장수 러너로 재사용하지 않는다!).
- [ ] **Linux `.deb` 패키징 및 `T9` 자동 업데이트 차단 (`M1 C1`, `M5 C24 / C28`, `#40294`)**:
  - `M1 C1`·`M5 §1`에 따라 `electron-updater` 자동 내려받기·자동 교체(`T9`)를 완전히 끈다(갱신은 사람이 새 설치본을 받아 실행, `CONTRACTS.md §23`).
  - `M5 C24` Linux `.deb` 패키징 시 `electron-builder`가 생성하는 maintainer 스크립트(`postrm`)를 검사/오버라이드해 **`$1 = upgrade`일 때 `/etc/apparmor.d/<app>` 프로필을 삭제·언로드하지 않도록** 가드한다(`remove`/`purge`에만 제거). 또한 설치본 실행이 메인 스레드 `spawnSync`로 `dpkg`를 블로킹하지 않게 한다.
- [ ] **네이티브 crash 복구 · 호스트 버전/상태 뿌리 핸드셰이크 (`M5 C28`, `CONTRACTS.md §14, §23, §25`, `#40262`, `#40322`)**:
  - 서버/러너 프로세스가 예기치 않게 `SIGSEGV`로 죽더라도(`#40262`), `af` 원장 및 cgroup 잎의 감독자가 살아 있고 데스크톱/CLI 다음 호출이 `af reconcile`과 `projection.db` 재구축으로 무손실 복구된다(`M1 §8 R-2..R-4`).
  - 버전 변경(`M5 C28`) 시 기계 층 `af` 경로(`tools.lock.json`의 `af.path`)와 저장소 `kit`(`afdesk/<n>`)를 엄격히 분리하고, 상태 불일치/권한 거부(`kit_too_old`, `kit_upgrade_blocked`, `state_root_mismatch`) 시 `#40322`처럼 모순된 `"OK / Up to date"`를 출력하지 않고 두 버전·해시·경로(`self`, `kit`, `state_root`)를 정직하게 노출한다.

**자동 회귀 시험 명세 (`apps/desktop/test/`, `apps/server/test/`, `M5 C24/C28`)**
1. `appimage-copied-af-survives-bundle-dir-removal` (`M5 C24`, `#38568`): `first-run.ts`가 번들 임시 디렉터리의 `af`를 `<state>/install/<version>-<hash>/af`로 복사하고 `tools.lock.json`에 복사본 실제 경로를 적은 뒤, 원본 번들 디렉터리를 삭제(마운트 해제 모사)해도 `af status --board`와 `af scope exec`가 `SIGBUS` 없이 정상 동작함을 단언한다.
2. `deb-postrm-keeps-apparmor-profile-on-upgrade` (`M5 C24`, `#40294`): `.deb` 패키징 산출물(`dpkg-deb -I`/`dpkg-deb -e`로 `postrm` 추출)에 AppArmor 프로필 삭제 구문이 있다면 반드시 `if [ "$1" = "remove" ] || [ "$1" = "purge" ]` 분기로 보호되어 `postrm upgrade` 시 프로필이 삭제되지 않음을 정적/스크립트 실행 시험으로 단언한다. (끄면 실패: `electron-builder` 기본 무가드 `postrm`.)
3. `auto-updater-is-disabled-in-desktop-and-routes` (`M1 C1`, `M5`, `#40294`/`#39177`): 데스크톱 업데이트 자동 설치 경로 호출 시 비활성(`404`/`409` 또는 no-op 거부)되며 `pkexec`/`dpkg` 자동 실행이 0건임을 단언한다.
4. `version-handshake-surfaces-honest-mismatch-never-contradicts` (`M5 C28`, `#40322`): `afdesk/1`만 있는 구 kit 저장소, `state_root` 불일치 저장소, 기계 층 버전 상향 상태에서 `af doctor --all` 및 앱 UI 상태 모델이 모순된 정상(`OK`) 배지 대신 정확한 코드(`kit_too_old`, `state_root_mismatch`, `differs_from_machine`)와 실제 `self.version`/`kit.version`을 표시함을 단언한다.
5. `hidden-preview-tabs-and-finished-sessions-release-renderers` (`M1 C6`, `M1/M6 QA`, `#15579`/`#38399`): (런타임 브라우저 활성 환경 기준) 숨김/완료 상태 전환 후 타이머 경과 시 미표시 `<webview>` DOM과 리스너가 해제되며 잔류 렌더러/타이머가 0으로 수렴함을 단언한다.

---

## 5. 미확인 — 추론 제외

다음 항목은 본 조사 시점(2026-11-21)의 접근 조건 및 Track T 작업 격리 규칙에 따라 직접 확인하거나 실측 실행하지 못했으며, 추론으로 채우지 않고 후속 마일스톤(M1–M5)의 실측 확인 대상으로 남긴다.

1. **`pingdotgg/t3code` 전체 미해결 이슈 전수 미열람**: 조회 시점(`2026-11-21`) `pingdotgg/t3code`의 열린 이슈·PR 수는 `3,647`건(`open_issues_count: 3647`)이며 `[이슈 확인]`, 본 문서는 지시된 24개 핵심 번호와 7개 키워드 검색(`codex`, `claude`, `abort`, `worktree`, `sqlite`, `memory leak`, `electron`)에서 선별한 고신호 이슈·PR만 직접 열람·감사했다. 나머지 이슈는 미확인이다.
2. **`app/` 포크 미반입 및 로컬 TypeScript 런타임 미실행**: 현재 `agentflow-desk` 저장소에는 CodeDen 포크(`app/`)가 아직 들어오지 않았으므로(`M1 C1` 예정 `[문서 확인]`), `t3code`나 CodeDen의 실제 TypeScript 컴파일(`pnpm typecheck`), 테스트(`pnpm test`), `git merge-tree` 충돌 검사, Playwright E2E는 로컬에서 실행하지 않았다.
3. **`#40285` (Claude Max 20x 계정 정지) 근본 원인 미확인**: 이슈 본문에 버전, 환경, 로그, 스택 트레이스가 비어 있고(`_No response_`), 보고자 자신도 인과관계를 증명할 수 없다고 명시했다 `[이슈 확인]`. Anthropic 측 계정 제재 트리거의 정확한 원인은 미확인이다.
4. **`#40262` (`t3 serve` `SIGSEGV`) 네이티브 원인 미확인**: Ubuntu 26.04 컨테이너에서 Node 26.8.2 SEA 바이너리가 OOM 없이 `SIGSEGV`로 2회 종료되었으나 `systemd-coredump` 백트레이스가 아직 첨부되지 않아, 실패한 네이티브 컴포넌트(V8, libuv, 네이티브 애드온, SQLite 등)는 미확인이다 `[이슈 확인]`.
5. **`#40292` (커스텀 모델 `claude-fix[1M]` 200K 캡) 설정 경로 미확인**: 유지보수자(`juliusmarminge`)가 T3 Code Settings의 custom model ID인지 `~/.claude/settings.json`/`ANTHROPIC_MODEL`인지 추가 확인(`needs more info`)을 요청한 상태이며 보고자 응답이 없다 `[이슈 확인]`.
6. **`#40322` (0.1.10 → 0.1.11 `not_authorized` / `ServerAuthCloudMintPublicKeyMissingError`) 코드 원인 미확인**: 연결된 수정 PR이 아직 없으며 릴레이·클라이언트·호스트 간 정확한 토큰/공개키 불일치 코드 지점은 미확인이다 `[이슈 확인]`.
7. **PR 미연결 오픈 이슈의 코드 라인 교차 확인 유보**: `#40310`, `#40319`, `#40312`, `#40313`, `#40225`, `#39177`, `#40325`, `#27065`는 `pingdotgg/t3code` 저장소를 로컬에 클론하지 않고 GitHub 이슈/댓글 및 연결 PR diff로만 확인했으므로, 이슈 본문에 인용된 `t3code` 내부 파일·줄 번호 자체는 이슈 보고자/트리아지 기록(`[이슈 확인]`)에 근거한다.
8. **격리 규칙 준수 범위**: Track T 작업 격리 규칙에 따라 `/Users/namdoo/Developer/Aiproject/agentFlow`, `/tmp/af-lint-phase1-wt`, `/var/tmp/afdesk`, `colima`, `cargo` 명령 및 `~/.claude*`, `~/.codex*`, `auth.json` 등 자격 증명 파일에는 일절 접근·실행하지 않았다.

---

## 6. 1차 확인 출처

- **GitHub `pingdotgg/t3code` 직접 조회 (`gh issue view` / `gh pr view` / `gh pr diff` / `gh api`, 2026-11-21)**:
  - UI/스트리밍/입력/인코딩: `#40301` (`5b18d19fca`), `#40265` (fixes `#40259`, `abfd129a7a`), `#40316` (`9cffa8f6f6`), `#40225`, `#40253` (fixes `#40245`, `9b5f73a5f7`), `#40263` (`d718e78bf3`), `#40310`
  - 투영/상태/복구/동시성/Git 성능: `#40319`, `#40262`, `#40312`, `#40313`, `#40305` (fixes `#40278`, `9377e334187b`), `#40304` (fixes `#40279`, `528b90d9be9b`), `#40277` (fixes `#40249`, `dbee98076981`), `#40216` (fixes `#40182`, `933eb64bf183`), `#40217` (fixes `#40184`, `e09eff62531a`), `#40268` (fixes `#40247`, `ec47b4fe02be`), `#40211` (fixes `#40183`, `1d734f6570b3`)
  - 프로바이더/MCP/계정/선별 회귀: `#40285`, `#40284` + `#40300` (`86e6d72a138d`), `#40317` (fixes `#30429`, `ac45429c2479`), `#40224` + `#40228` (`9087f9a2b923`), `#40292`, `#40276`, `#40293`, `#24300` + `#25123` (`e4bb6c0d7d22`), `#30989` + `#31031` (`255699881387`), `#30986` + `#31056` (`6b619c0f4ef0`), `#31038` (`45f491e3876f`), `#27065`, `#40325`, `#39177`, `#15579` + `#38399` (`5a71afe2abc9`), `#38568` + `#38580` (`7fae3f9b1d14`)
  - 패키징/업데이트/버전 핸드셰이크: `#40294`, `#40322`
- **로컬 기준 문서 (`agentflow-desk`)**:
  - [RESEARCH.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/RESEARCH.md) (`t3code` 비교 절 전반)
  - [codeden-upstream-issues-guard.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/notes/codeden-upstream-issues-guard.md) (동반 문서)
  - [DESIGN.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/DESIGN.md) (§0.5 `UD2`, §3.6–§3.7, §5.1 `S-1..S-4`, §9.2–§9.4, §10.1–§10.3)
  - [CONTRACTS.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/CONTRACTS.md) (§0, §2, §3.4–§3.7, §4–§8, §10–§14, §16–§21, §23, §25)
  - [IMPLEMENTER-GUIDE.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/IMPLEMENTER-GUIDE.md) (§1–§3, §5)
  - [M1.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M1.md), [M2.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M2.md), [M3.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M3.md), [M4.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M4.md), [M5.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/design/SPEC/M5.md)
  - [0001-coding-and-design-principles.md](file:///Users/namdoo/Developer/Aiproject/agentflow-desk/docs/adr/0001-coding-and-design-principles.md)
