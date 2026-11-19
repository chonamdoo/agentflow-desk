# 단계 A 조사: CodeDen식 운영 + agentFlow 워크플로

작성: 조사 세션, 2026-11-19. 원래 지시와 입력 자료(발표 정리, CodeDen 이슈 원자료, agentFlow 이슈 사본)는 비공개 저장소 `chonamdoo/agent-flow-evals-private` 브랜치 `design/codeden-af-20261119`의 `design-codeden-af/`에 있다.
이 문서는 단계 B(설계)의 입력이다. 설계안이나 구현은 담지 않는다. 항목마다 실제 방식, 근거, 장단점을 적고, 설계 쪽 함의는 "설계 입력"으로 따로 표시한다.

## 0. 결론 먼저

1. **CodeDen의 30초 틱은 상태를 알아내는 주된 수단이 아니라 안전망이다.**
   - 내부 변화는 이미 이벤트로 전달된다. 세션이 바뀌거나(`session.updated`) PR 이벤트(`pr.*`)가 오면 500 ms 디바운스로 틱을 당겨 돈다.
   - 외부(GitHub)만 poll한다. 주기는 PR이 열린 동안 15초, 유휴 때 60초로 바뀐다. 이슈 목록에는 ETag를 붙이고, PR은 GraphQL로 묶어 읽고, 실패하면 최대 15분까지 지수 백오프한다.
   - t3code와 Codex도 같은 결론이다. 내부는 전부 push(PubSub나 JSON-RPC 알림과 시퀀스 이어 받기)이고, 외부 PR·CI만 poll한다. t3code는 여기에 더해 에이전트가 `git push`를 실행한 것을 감지하면 바로 다시 읽는다.
   - 세 시스템 모두 웹훅은 쓰지 않는다.
   - **설계 입력:** "내부 push, 외부 적응형 poll(이벤트로 당기고, 조건부 요청, 백오프), 고정 틱은 재시작·누락 보정용 안전망"이 세 시스템의 공통 형태다.
2. **CodeDen 코드를 쓰더라도 완료 판정과 상태기계는 agentFlow로 바꿔야 한다.** 두 가지가 근본적으로 다르다.
   - CodeDen 병합 게이트 `evaluateChecks` 8종은 서버가 테스트를 직접 돌리지 않는다. GitHub CI 결과, 리뷰어 LLM의 판정, PR 본문의 `## Test results` 제목(자기 신고)으로 통과를 정한다.
   - 반면 agentFlow verify는 원장에 핀으로 고정된 게이트를 사적 체크아웃과 Landlock 안에서 직접 실행한다.
   - CodeDen의 `factory_items` 상태기계(`loop.ts`)는 그 자체가 정본처럼 동작한다. 그래서 그대로 두면 agentFlow 원장과 함께 **정본이 둘** 생긴다.
   - CodeDen의 이벤트 저장소, 실시간 허브, 러너 journal, 데스크톱 포장, 프로바이더 어댑터는 원장의 투영(읽기 모델)이나 조작면으로 재사용하기 좋은 구조다(§3, §4).
3. **경계는 지금 있는 것으로 시작할 수 있다.**
   - agentFlow에는 JSON-RPC가 없다. `af <동사>`의 JSON 영수증과 `ledger.jsonl`, `af status --watch`(JSONL)만 있다.
   - CodeDen 서버는 이미 외부 프로세스(러너, 프로바이더 CLI, `gh`, `git`)를 띄우고 그 출력을 이벤트로 바꾸는 구조다.
   - 그래서 "서버가 `af`를 하위 프로세스로 부르고, 원장 tail을 CodeDen 이벤트로 투영하는" 어댑터가 가장 작은 경계다.
   - 다만 agentFlow 쪽 관측은 지금 **파일 poll**이다(`--watch` 500 ms, `--wait-max` 100 ms `fstatat`). 서버가 직접 `af`를 부르면 호출이 끝나는 시점이 곧 이벤트가 되므로, 이 poll은 사람이 CLI로 진행한 변경을 잡는 데만 필요하다.

### 사용자 결정 항목 (실험으로 정할 수 없는 것)

| # | 결정 | 선택지와 조사 결과 |
|---|---|---|
| U1 | 2026-11-15 `harness-make-or-adopt` 결정을 바꿀지 | 그 결정은 "GUI 직접 제작 배제, 계층 (c) 병렬·오케스트레이션 2026-12-15까지 동결"이다(#152 §3). 이번 요청(데스크톱 앱, CodeDen식 운영)은 두 조항과 충돌한다. #151의 F1·F6(fork 보류)도 함께 바뀐다. |
| U2 | 포크 방식 | (a) GitHub fork 후 upstream 추적, (b) 특정 sha 벤더링 후 독자 유지, (c) 필요한 패키지만 발췌. CodeDen은 하루에도 여러 번 바뀐다(`docs/` 날짜 마이그레이션 34개, 0.7.7). 그래서 (a)는 병합 비용이 계속 들고, (b)는 보안 수정을 놓친다. |
| U3 | Factory 모드(Level 3–4: GitHub 이슈 자동 수거, 자동 병합, revert)를 쓸지 | 쓰면 GitHub poll·CI 관측·자동 병합이 필요하다. 쓰지 않으면(Level 1–2) GitHub 관측은 PR 표시용으로만 남고 30초 틱은 필요 없다. |
| U4 | 원격 접속(휴대폰·태블릿) | CodeDen은 LAN + 비밀번호(scrypt) + PWA이고, 외부에서는 사용자 VPN을 쓴다(`docs/remote-access.md`). t3code는 Tailscale, 페어링, 중계를 쓴다. "모바일 앱을 개발한다"와 "모바일에서 도구를 쓴다"는 다른 요구다. 이번 요청에는 뒤의 것이 명시돼 있지 않다. |
| U5 | 데스크톱 프레임워크 | CodeDen(Electron 45)과 t3code(Electron 44)는 둘 다 Electron이 서버를 Node 하위 프로세스로 띄운다. 프레임워크를 바꾸면 "코드를 그대로 쓴다"는 이점이 사라진다. |
| U6 | Claude 구독 로그인을 서드파티 도구에서 써도 되는지 | CodeDen은 사용자의 Claude Code 실행 파일을 Agent SDK로 구동한다(`packages/providers/src/claude/options.ts:62-65`). 약관 확인은 #151에서도 미확인이다. 법적 확인 항목이고 조사로 정할 수 없다. |
| U7 | CodeDen lessons 자동 주입 | 24시간 뒤 측정 없이 자동 주입된다(#151). agentFlow 원칙(측정으로만 승격)과 충돌한다. 끌지, 사람 승인 뒤 주입할지 정해야 한다. |
| U8 | 지원 OS | agentFlow 격리는 Linux에서 Landlock과 `CLONE_NEWNET`, macOS에서 Seatbelt(`af-sandbox/src/seatbelt.rs`)를 쓴다. Windows 백엔드는 없다. CodeDen과 t3code는 Windows도 지원한다. iOS 빌드는 macOS가 필요하다. |
| U9 | 라이선스 고지와 이름 | §8 참고. MIT 고지 유지는 의무다. "CodeDen" 이름과 로고를 계속 쓸지는 선택이다. |

### 확인하지 못한 것

- agentFlow #12(v2 정본)와 #149 본문은 받지 못했다. #149는 #153 §2.1의 요약만 보았다.
- `research/harness-make-or-adopt` 원문도 보지 못했다. 그 결정 내용은 #152 §3의 인용으로만 안다.
- CodeDen 위험 분류기의 "`node script.mjs` 우회"(#152)는 코드를 실행해 재현하지 않았다. 구조상 그렇다는 근거는 §5에 적었다.
- 유료 실행이나 모델 호출은 하지 않았다. 외부 저장소는 `--depth 1`로 받았다.

### 기준 판

| 저장소 | sha | 비고 |
|---|---|---|
| leonvanzyl/codeden | `911551159b30` (2026-11-17, 0.7.7) | #151·#152와 같은 판 |
| pingdotgg/t3code | `0226239a41e1` (2026-11-18) | |
| openai/codex | `d1d1ba0b837d` (2026-11-19) | |
| chonamdoo/agentFlow | main `4543c89`; `claude/continue-attach-wait` `332afd3`; `claude/agent-flow-auto-assemble` `5ff1a69`; `claude/fix-149-plan` `5ea15df` | 조정 세션이 올린 bundle(`inputs/agentflow/`) |

경로 표기는 다음과 같다.
- CodeDen 서버: `cd:server/…` = `apps/server/src/…`
- t3code 서버: `t3:server/…` = `apps/server/src/…`
- Codex: `cx:…` = `codex-rs/…`
- agentFlow: `af:…` = `crates/…`

### #152 기록과 다른 점 (정정)

- **CodeDen 줄 번호.** #152는 `sandboxes.ts:111-113`, `urls.ts:243`, `policy/risk.ts:276-355`를 적었는데, 같은 sha에서 맞지 않는다.
  - `apps/runner/src/browser/urls.ts`는 29줄이다. `file:` 허용은 3줄에 있다.
  - Docker 4b 거절 문구는 `apps/server/src/execution/sandboxes.ts:60-62`에 있고, 검사는 `:164`, `:195`에 있다.
  - 갭의 **내용**은 맞다. 정정한 근거는 §5에 있다.
- **"CodeDen 이벤트는 영구 보존"**은 맞다. 프루닝 코드는 찾지 못했다.
- **t3code의 "24시간 프루닝"**은 정확히는 `RETAINED_EVENT_HISTORY = Duration.days(1)`(`t3:server/orchestration-v2/ProjectionMaintenance.ts:42`)이고, 정리는 6시간 주기다(`t3:server/persistence/DatabaseStorage.ts:24`).

---

## 1. 상태 갱신 방식

### 1.1 CodeDen

| 무엇 | 방식 | 근거 |
|---|---|---|
| Factory 틱 | `setInterval(tickAll, tickMs ?? 30_000)`, 재시작 1초 뒤 한 번 | `cd:server/services/factory/factory-service.ts:197-209` |
| 이벤트로 당기기 | 저장소 구독 → `session.updated`(factory 세션), `pr.*` → `soon(projectId)`(500 ms 디바운스) | 같은 파일 `:198`, `:303-313`, `:841-871` |
| 틱 병합 | 프로젝트별 직렬화. 대기 중인 틱이 있으면 새 요청은 그 틱을 공유한다(밀린 틱이 쌓이지 않는다) | 같은 파일 `:227-239` |
| 틱 본문 | 저장된 상태를 읽어 앞으로 진행한다(재시작에 안전). 순서는 watching → building → verifying → 소유 단계 → 병합 큐 → 정리 → intake → 배정 → scout | `cd:server/services/factory/loop.ts:47-195` |
| main CI | 틱마다 한 번만 GitHub에서 다시 읽는다 | `loop.ts:91-92`, `services/factory/main-ci.ts:17` |
| GitHub poll | 5초마다 스케줄러가 기한이 된 프로젝트를 sync한다. 간격은 세션 PR이 열려 있으면 15초, 아니면 60초 | `cd:server/services/github/sync.ts:23-29`, `:61-65`, `:142` |
| 조건부 요청 | 이슈 목록은 `If-None-Match`(304는 rate limit을 쓰지 않는다). PR은 바뀐 것과 checks가 pending인 것만 GraphQL 배치로 읽는다 | `sync.ts:48-53`, `:236`; `services/github/client.ts:95-112` |
| 백오프 | rate limit이면 reset까지 기다린다. 그 밖의 실패는 유휴 간격 × 2^(n-1), 최대 15분 | `sync.ts:42`, `:148-155` |
| 즉시 sync | PR 생성이나 병합 뒤 `soon(projectId)`로 다음 스케줄러 틱에 읽는다 | `sync.ts:88-96` |
| 웹훅 | 없다(코드 전체를 검색해도 0건) | — |
| 러너 → 서버 | 러너 journal(`journal.jsonl`)에 seq를 붙여 ack까지 보관한다. 재연결 시 `resume`이 `lastAckedSeq` 뒤를 재전송한다 | `apps/runner/src/journal.ts:36-48`; `apps/runner/src/connection.ts:99-108` |
| 서버 → UI | 커밋 뒤 구독자에게 알린다. WebSocket 허브는 seq 커서로 이어 받는다. 너무 뒤처지면 `resync`(스냅숏 재로딩)한다 | `cd:server/events/store.ts:10-15`, `:70-82`; `cd:server/realtime/hub.ts:166-195` |

- **장점**
  - 내부는 이미 push다.
  - 틱이 멱등이라 재시작, 누락 이벤트, 외부 변화(사람이 GitHub에서 직접 병합 등)를 모두 같은 코드로 흡수한다.
  - GitHub 비용을 ETag와 적응형 간격으로 줄인다.
- **단점**
  - 30초 틱은 이벤트가 없는 상태 변화(예산 일자 변경, CI 시간 초과 판정 `ciGraceMs` 10분)도 맡는다. 그래서 틱을 없애면 시간 기반 전이를 따로 예약해야 한다.
  - PR GraphQL에는 ETag가 없다. pending checks가 있는 PR은 매번 읽는다.

### 1.2 t3code

| 무엇 | 방식 | 근거 |
|---|---|---|
| 내부 이벤트 | 한 트랜잭션에 커밋한 뒤 `PubSub.publishAll`. 발행 순서는 세마포어 1개로 직렬화한다("순서가 바뀌면 클라이언트가 이전 시퀀스를 버린다") | `t3:server/orchestration-v2/EventSink.ts:290-350` |
| 구독 | `afterSequence`부터 256개 페이지로 따라잡은 뒤 라이브 스트림으로 붙는다 | `EventSink.ts:982-1010`; `LiveStreamBudget.ts`(`replayAndBufferProjectedLiveEvents`) |
| 클라이언트 | Effect RPC over WebSocket. `subscribeThread`, `subscribeShell` | `t3:server/ws.ts:907`, `:1140`, `:3653-3654` |
| 프루닝 뒤 재동기화 | 커서가 `prunedThroughSequence`보다 작으면 스냅숏으로 resync한다 | `t3:server/persistence/OrchestrationEventStore.ts:36-38`, `:100-101` |
| 부수효과 | `EffectOutbox`에 요청을 적고, 임대형 `EffectWorker`가 claim해서 실행한다. 워커는 빈 outbox도 반복해서 확인한다 | `t3:server/orchestration-v2/EffectWorker.ts:895-906`; `EffectOutbox.ts` |
| 프로바이더 이벤트 | 프로바이더 프로세스(Codex는 `codex app-server`, 그 밖에는 ACP)의 스트림을 `ProviderEventIngestor`가 도메인 이벤트로 바꾼다 | `t3:server/provider/codexLaunchArgs.ts:14`; `orchestration-v2/ProviderEventIngestor.ts` |
| PR poll | 1분 스윕(`Schedule.spaced("1 minute")`). 30분 넘게 바뀌지 않은 PR은 5분 주기로 읽는다. 읽을 수 없는 PR(CLI 없음, 로그아웃)은 15분 주기다. 병합되었거나 닫힌 지 24시간이 지난 PR은 읽지 않는다 | `t3:server/orchestration-v2/PullRequestSyncReactor.ts:42-52`, `:381-406`, `:890` |
| 명령으로 당기기 | 에이전트가 실행한 셸 명령에서 `git push`, `gh pr create`, `gh stack push` 등을 정규식으로 감지하면 해당 PR을 즉시 다시 읽는다 | 같은 파일 `:55-84`, `:145` |
| 백오프 | 읽기에 실패하면 60초부터 두 배씩 늘리고 최대 15분이다 | 같은 파일 `:52`, `:642` |
| GitHub 접근 | `gh config get http_unix_socket`으로 `gh`의 인증 HTTP 소켓을 쓰고, GraphQL로 읽는다. ETag는 없다 | `packages/source-control-github/src/server/GitHubHttpClient.ts:15-25`; `gitHubPullRequestJson.ts:114`, `:883` |
| 웹훅 | PR에는 없다. 예약 작업에는 webhook relay 테이블이 있다 | `t3:server/persistence/Migrations/058_WebhookRelayDeliveries.ts` |

- **장점**
  - 내부 push와 시퀀스 이어 받기가 엄밀하다(발행 순서 보장, 프루닝 경계 resync).
  - 외부 poll은 "에이전트가 push했다"는 내부 신호로 당겨 오고, 조용한 PR은 덜 읽는다.
  - 인증은 `gh`에 위임한다(토큰을 서버가 보관하지 않는다).
- **단점**
  - 조건부 요청이 없다.
  - 명령 감지는 정규식이라, 우회 형태(스크립트 안의 push)는 1분 스윕까지 늦어진다.

### 1.3 Codex

| 무엇 | 방식 | 근거 |
|---|---|---|
| 프로토콜 | app-server JSON-RPC. 요청은 `thread/start`·`thread/resume`·`turn/start`·`thread/read`·`thread/list` 등이다 | `cx:app-server-protocol/src/protocol/common.rs:575`, `:581`, `:814`, `:923`, `:1136` |
| 알림(push) | `thread/started`, `thread/status/changed`, `turn/started`, `turn/completed`, `item/started`, `item/completed`, `item/agentMessage/delta`, `item/commandExecution/outputDelta`, `turn/diff/updated`, `serverRequest/resolved`, `account/rateLimits/updated`, `fs/changed` 등 80여 종 | `common.rs:2070-2200` |
| 순서와 유실 | 인프로세스 클라이언트는 "순서 있고 무손실인 이벤트 소비, 요청 처리를 막지 않음"을 보장한다. 소비자 큐는 무한이다 | `cx:app-server-client/src/lib.rs:1-20`, `:355-371` |
| SDK | TypeScript SDK는 턴마다 `codex exec --experimental-json`을 띄우고, stdout JSONL을 `runStreamed()` async generator로 흘린다 | `sdk/typescript/src/exec.ts:95`, `:203`; `sdk/typescript/src/thread.ts:66-99` |
| 외부(GitHub CI) | **관측하지 않는다.** PR이나 CI를 감시하는 루프는 core에 없다. 클라우드 작업은 별도 크레이트다 | `cx:cloud-tasks` |

- **장점**: 내부는 전부 push이고 형식이 고정된 프로토콜이다. 같은 프로토콜을 TUI·exec·IDE와 CodeDen·t3code가 함께 쓴다.
- **단점**: 워크플로 게이트나 외부 관측은 호스트(호출자) 몫이다.

### 1.4 agentFlow

| 무엇 | 방식 | 근거 |
|---|---|---|
| 정본 이벤트 | `af`가 원장에 레코드를 append한다(단일 writer, 실행 lock) | `af:af-cli/src/store.rs:4` |
| 관측 1 | `af status --watch`: 500 ms마다 run 디렉터리를 `fstatat`하고, `(dev, ino, size, mtime)`이 바뀔 때만 원장을 읽는다. JSONL로 출력한다 | `af:af-cli/src/watch.rs:1-11`, `:28` |
| 관측 2 | `af continue --wait-max`(미병합 `claude/continue-attach-wait`): 다른 프로세스가 가진 verify·review job을 최대 100초 기다린다. 100 ms마다 `fstatat`하고 마지막 offset부터 tail한다. lock은 잡지 않는다. 대기한 호출은 `wait-max + 15 s` 안에 끝난다 | `af:af-cli/src/attach.rs`(브랜치) `:1-41`, `:48`, `:61` |
| stop-gate | 소유 세션의 Stop을 한 번만 막는다. 조건은 `af continue`가 누구의 답 없이 run을 진행시킬 수 있을 때(제어기 단계가 기한이 됐거나 run이 모르는 커밋이 있을 때)뿐이다. 프로세스는 띄우지 않고 쓰기도 하지 않는다. 브랜치는 `finish_pending`을 진행 중으로 본다 | `af:af-cli/src/stopgate.rs:1-12`; 브랜치 `stopgate.rs:95` |
| 외부(GitHub) | **관측하지 않는다.** verify는 로컬에서 직접 돌린다. 원장 바깥에서 `gh`를 쓰는 곳은 비밀 검사 시험의 예시뿐이다 | `af:af-core/src/secret.rs:1066` |
| 남은 문제 | 5차 판 Codex 검토 blocking 4건. 해법 D10("waiter는 읽기만 하는 관찰자")은 미구현이다 | #153 §2.2 |

**설계 입력(상태 갱신)**

- 원장이 정본이면 내부 "push"의 근원은 원장 append 하나다. 서버가 `af`를 직접 부르면 반환 시점이 곧 이벤트다. 사람이 터미널에서 `af`를 부른 변경은 서버가 모른다. 이것을 잡으려면 원장 디렉터리 감시(inotify/FSEvents, 또는 지금처럼 `fstatat` poll)가 필요하다.
- `--wait-max`와 stop-gate는 "에이전트 턴 안에서 기다리는" 장치다. 서버가 상주하면 기다림은 서버가 맡고, 에이전트에게는 "결과 도착" 이벤트로 새 턴을 주는 방식(CodeDen `soon()`)으로 바꿀 수 있다.
  - 그러면 D10(waiter는 읽기만 한다)과 같은 방향이다. 진행은 다음 `continue`(서버 호출)가 한다.
  - 다만 CLI만 쓰는 형태에서는 `--wait-max`가 여전히 필요하다. 두 형태(CLI, 데스크톱)가 같은 코어를 쓰는 근거다.
- GitHub CI 관측은 Factory 모드(U3)를 쓸 때만 필요하다. 그 경우 CodeDen `GithubSync`(ETag, 적응형 간격, 백오프)에 t3code의 "push 명령 감지로 당기기"를 더하는 것이 확인된 최선의 조합이다. 웹훅은 세 시스템 모두 쓰지 않는다. 로컬 데스크톱 앱이 공인 엔드포인트를 갖지 않기 때문이다.

---

## 2. 프로세스 구조와 데스크톱 포장

| 시스템 | 구조 | 재시작 중 세션 유지 | CLI와 데스크톱의 공통 코어 | 근거 |
|---|---|---|---|---|
| CodeDen | 서버(Hono, SQLite) + **분리 러너 데몬**(에이전트 프로세스, PTY, 브라우저, git) + 웹 SPA | 러너는 `detached: true` + `unref()`로 서버보다 오래 산다. journal과 ack로 이벤트를 잃지 않는다 | `codeden` CLI는 서버를 띄우고 브라우저를 연다. 데스크톱(Electron 45)은 같은 `dist/server.js`를 `fork`(`ELECTRON_RUN_AS_NODE`)한다. 클라이언트는 둘 다 같은 웹 UI다 | `cd:server/runner/launcher.ts:55-73`; `apps/cli/src/main.ts:1-12`; `apps/desktop/src/main/server-process.ts:58-79`; `apps/desktop/package.json:32` |
| t3code | 서버(Effect, SQLite) + 웹 + Electron 44 + Expo RN 모바일 | 서버를 부트 서비스(launchd/systemd)로 둘 수 있다. 서버 소유권은 SQLite lock으로 하나만 갖는다. 프로바이더 프로세스를 잃으면 `ProviderRuntimeRecoveryService`가 복구한다 | 데스크톱이 서버를 `ChildProcess`로 띄운다(`ELECTRON_RUN_AS_NODE`) | `t3:server/serverOwnership.ts`(cloud/bootService 사용); `apps/desktop/src/backend/DesktopBackendConfiguration.ts:570`, `DesktopBackendManager.ts:480` |
| Codex | Rust. `codex-app-server` 프로토콜 하나. TUI와 exec는 `InProcessAppServerClient`로 같은 런타임을 프로세스 경계 없이 쓴다. `app-server-daemon`이 관리형 데몬 수명을 맡는다 | daemon `thread_recovery.rs` | 같은 프로토콜을 프로세스 안에서 쓰거나 stdio·WebSocket으로 쓴다 | `cx:app-server-client/src/lib.rs:2-20`, `:366`; `cx:exec/src/lib.rs`, `cx:tui/src/lib.rs`; `cx:app-server-daemon/src/lib.rs` |
| agentFlow | 상주 프로세스가 없다. `af` 호출마다 원장을 읽고, 결정하고, append한다. verify·review job은 호출한 프로세스가 소유한다 | 원장과 lock이 전부다. `af replay`로 바이트를 재현한다 | — | `af:af-core/src/next.rs:3783`(`next(bytes, run)`) |

**설계 입력**

- "CLI와 데스크톱이 같은 코어"를 쓰는 방식은 세 가지가 확인됐다.
  - (가) Codex식: 라이브러리를 프로세스 안에 둔다.
  - (나) CodeDen·t3code식: 서버 하나에 클라이언트가 둘이다.
  - (다) agentFlow 지금: 상주 없는 CLI 하나다.
- agentFlow 코어는 `next()`가 순수 함수이고 정본이 파일이다. 그래서 데스크톱 서버가 `af`를 하위 프로세스로 쓰면, CLI 사용자와 데스크톱 사용자가 **같은 원장과 같은 바이너리**를 쓰게 된다.
- CodeDen 러너 분리는 "서버를 업데이트하거나 재시작해도 에이전트가 계속 돈다"는 운영 이점이 있다. 이는 agentFlow에 없는 기능이다.

---

## 3. 상태 저장소

| 시스템 | 정본 | 투영 | 보존 | 근거 |
|---|---|---|---|---|
| CodeDen | `codeden.db` `events`(seq AUTOINCREMENT). 이벤트, 투영, 파생 이벤트를 한 트랜잭션에 쓴다 | Drizzle 테이블(세션, factory_items, github_prs 등) | 영구(프루닝 코드 없음) | `cd:server/events/store.ts:10-15`, `:35-39`, `:70-94`; `events/projector.ts` |
| t3code | `statev2.sqlite` `orchestration_v2_events` + 투영 + `CommandReceiptStore`(멱등) + `EffectOutbox` | 정규화 투영 | 이벤트 1일, 정리 6시간 주기. 각 스트림의 최신 행과 참조된 행은 남긴다 | `t3:server/config.ts:151`; `ProjectionMaintenance.ts:42`, `:97-140`; `DatabaseStorage.ts:24` |
| Codex | `rollout-*.jsonl`(thread 하나에 파일 하나) | SQLite 7개 파일(state, logs, goals, memories 2개, queue, thread_history) | rollout은 자동 삭제 없음(7일 뒤 압축), 로그는 상한 | §3.1(다시 확인함, `d1d1ba0`) |
| agentFlow | `<common>/agent-flow/runs/<run>/ledger.jsonl`. 정규 JSON 줄, `seq` 연속, `prev_hash` → `hash`(sha256) 체인, 첫 레코드는 `run.created` | 없음(`status`·`render`가 매번 fold) | 영구. 손상되면 유효 접두부와 `blocked(ledger_corrupt)`가 남는다 | `af:af-core/src/ledger.rs:1-23`; `af:af-cli/src/store.rs:4` |

**agentFlow 원장을 정본으로, CodeDen DB를 투영으로 둘 수 있는가**

- **가능한 부분.** CodeDen `EventStore.append(newEvents)`는 임의의 `NewEvent`를 받아 투영까지 한 트랜잭션에 쓴다(`store.ts:35-39`). 원장 레코드를 `NewEvent`로 바꾸는 ingest를 두면 run 진행 상태를 UI 테이블로 투영할 수 있다.
  - 원장은 `seq`가 연속이고 해시 체인이 있다. 그래서 "어디까지 투영했는가"를 `(run, seq, hash)`로 기록하면, 재시작 후 이어서 투영하거나 불일치를 탐지할 수 있다.
  - CodeDen 러너 journal의 `lastAckedSeq`가 같은 패턴이다(`apps/runner/src/journal.ts`).
- **충돌하는 부분.** CodeDen Factory의 `factory_items`·`factory_loops`는 투영이 아니라 **스스로 진행하는 상태기계**다(`loop.ts:119-130`가 단계를 전이시킨다). agentFlow `next()`와 함께 두면 같은 작업의 "다음 단계"를 두 곳이 정한다. 투영으로 쓰려면 Factory의 단계 전이(building → verifying → merge)를 `af next()`의 Decision으로 대체해야 한다.
- **t3code와의 차이.** t3code는 이벤트를 1일 뒤 지운다. 투영이 오래 남는 정본이고, 이벤트는 라이브 재생용 커서다. agentFlow는 반대로 원장이 영구 정본이고 투영은 버려도 된다. 이 구조가 감사·재현(`af replay`)과 맞는다.

### 3.1 Codex 저장 구조 (다시 확인함, openai/codex `d1d1ba0b837d`)

경로는 모두 `codex-rs/` 기준이다.

**rollout JSONL (정본)**

| 항목 | 내용 | 근거 |
|---|---|---|
| 경로 | `<codex_home>/sessions/YYYY/MM/DD/rollout-<시각>-<thread_id>.jsonl`. 보관하면 `archived_sessions/`로 간다. 7일 넘은 파일은 `.jsonl.zst`로 압축될 수 있다 | `rollout/src/lib.rs:88-89`; `recorder.rs:1711-1712`; `rollout_file_name.rs:41`, `:67-70`; `compression.rs:93`, `:371` |
| 한 줄 형식 | `RolloutLine { timestamp, ordinal?: u64, item }`. `item`(`RolloutItem`)의 종류는 `SessionMeta`, `DynamicToolsUpdated`, `ResponseItem`, `InterAgentCommunication(+Metadata)`, `Compacted`, `TurnContext`, `TokenUsageRecord`, `WorldState`, `SecurityRiskScore`, `RetainedContext`, `EventMsg`, `RealtimeItem`이다 | `history/src/lib.rs:413-434`, `:628-634` |
| 순번 | `ordinal`은 paginated 모드에서만 붙는 연속 번호다(legacy 모드는 없음). 넘치면 오류다 | `rollout/src/ordinal.rs:16-40` |
| 쓰기 | 백그라운드 writer가 `pending_items`에 모았다가 append하고 `flush`한다. 항목은 쓰기에 성공해야 큐에서 빠지고, I/O가 실패하면 핸들을 버린 뒤 다음 barrier에서 다시 연다. **`sync_data`(fsync)는 realtime 항목이 있을 때만** 하고, 그때 디렉터리도 sync한다. 일반 턴 기록은 OS 버퍼에 맡긴다 | `rollout/src/recorder.rs:1772-1830`, `:1920-1930` |
| 손상·잘림 | 읽을 때 JSON으로 파싱할 수 없거나 해석할 수 없는 줄은 **건너뛰고 `parse_errors`만 센다**. 빈 파일은 오류다. 해시·체인 같은 무결성 장치는 없다 | `recorder.rs:1160-1222` |
| 재개 | `load_rollout_items`, `get_rollout_history`가 파일 전체를 읽어 `InitialHistory`를 만든다. 첫 `SessionMeta`가 thread id를 정한다 | `recorder.rs:1160`, `:1203-1209`, `:1228` |
| 포크 | 원본 history 항목을 새 rollout에 복사한다(그래서 뒤쪽에 다른 `SessionMeta`가 있을 수 있다). paginated 포크는 따로 있다 | `core/src/thread_manager.rs:1878`, `:1928`; `recorder.rs:1188-1190`; `thread-store/src/local/paginated_fork.rs` |

**SQLite (투영·색인과 보조 상태)**

| 파일 | 역할(마이그레이션 디렉터리 기준) | 손상 시 |
|---|---|---|
| `state_5.sqlite` | threads 메타(목록, 정렬, 이름, 섹션, 프로젝트, 첨부, 읽음 상태), backfill 상태, remote control 등. 64개 마이그레이션이 있고, logs, goals, memories, agent_jobs 테이블은 **이미 다른 파일로 옮기고 drop했다**(`0023`, `0034`, `0035`, `0042`) | 백업 후 재생성 |
| `logs_2.sqlite` | 로그. 별도 logs 디렉터리에 둔다 | 백업 후 재생성, 백그라운드 회수 |
| `goals_1.sqlite` | `/goal` 목표와 지연 기록 | 백업 후 재생성 |
| `memories_1.sqlite`, `memories_v2_1.sqlite` | 메모리 | 백업 후 재생성 |
| `queue_1.sqlite` | 대기 중인 입력 항목 | 백업 후 재생성 |
| `thread_history_1.sqlite` | paginated history 투영(thread items, turn과 rollout 위치, realtime 항목) | **복구 불가(Unavailable)** |

- 근거: `state/src/sqlite.rs:49-54`, `:86-160`; `state/migrations/`, `*_migrations/`.
- **나눈 이유**(코드 주석): "Logs and paginated thread history live in dedicated files to reduce lock contention with the rest of the state store"(`state/src/runtime.rs:122-123`). 로그 트랜잭션은 먼저 쓰므로 writer lock을 바로 잡는다(`sqlite.rs:102`).
- **정본과 투영**: rollout JSONL이 정본이다.
  - legacy rollout을 paginated로 옮길 때 "staged JSONL로 정규화 → SQLite에 투영 → **투영 검증** → 원자적 게시"를 하고, 언제나 원래 rollout이나 복구 가능한 rollout 중 하나가 남도록 `.pending` journal을 둔다(`thread-store/src/local/rollout_migration.rs:1-10`).
  - thread history는 "durable history를 완전한 레코드 단위 배치로 읽어 투영"한다(`thread_history_materialization.rs:1`, `:46`, `:156`).
  - state DB의 threads는 rollout 파일을 훑는 **backfill**(lease, watermark 체크포인트)로 다시 채운다(`rollout/src/metadata.rs:193-251`; `state/src/runtime/backfill.rs:5-106`).
  - DB가 손상되면 quick check로 감지해 원본을 백업하고 새로 만든다. 새로 만든 DB는 backfill 상태가 처음이므로 rollout에서 다시 채워진다(`state/src/sqlite.rs:509-550`). 이 연결은 코드 흐름에서 추론했다.
- **마이그레이션**: sqlx migrator를 쓴다. SQLx의 SQLite 마이그레이션 잠금이 no-op이라, 버전 확인과 변경을 한 트랜잭션에 넣고 busy면 새 스냅숏에서 다시 시도한다. NFS에서는 DELETE 저널, 그 밖에는 WAL이다(`state/src/sqlite.rs:1-6`, `:413-425`).

**동시성과 정리**

- **동시성**: 같은 thread의 writer는 Codex home 아래 `thread-writer-locks/`의 파일 잠금(`try_lock`)으로 하나만 허용한다. 두 번째 writer는 `WouldBlock`("thread … already has an active writer")을 받는다. 읽기는 막지 않는다. rollout을 교체하는 작업(압축, 마이그레이션)은 별도의 home 단위 maintenance lock을 쓴다. 근거: `rollout/src/writer_lock.rs:1-3`, `:20-21`, `:45-83`; `rollout/src/maintenance.rs:1-8`.
- **정리·보존**:
  - rollout 자동 삭제 코드는 **찾지 못했다**. 압축(7일 이상, 6시간 run marker), 보관 이동, 명시적 `delete_thread`(참조 확인 뒤 파일 삭제)만 있다(`rollout/src/compression.rs:46-50`, `:369-373`; `thread-store/src/local/delete_thread.rs:108`, `:248`, `:349`).
  - logs DB는 삽입하는 트랜잭션 안에서 thread별, 프로세스별 바이트·행 상한으로 오래된 행을 지운다(`state/src/runtime/logs.rs:40-57`).

### 3.2 네 시스템 저장 방식 비교

| | agentFlow `ledger.jsonl` | CodeDen `codeden.db` | t3code `statev2.sqlite` | Codex rollout + SQLite |
|---|---|---|---|---|
| 정본 | JSONL 원장(run 하나에 파일 하나) | SQLite `events` | SQLite 투영(이벤트는 1일 뒤 정리) | JSONL rollout(thread 하나에 파일 하나) |
| 투영 | 없음(매번 fold) | 같은 트랜잭션의 Drizzle 테이블 | 정규화 투영, 영수증, outbox | SQLite 7개 파일(목록·색인, history 페이지, 큐, 목표, 메모리, 로그) |
| 순번·무결성 | `seq` 연속 + `prev_hash` sha256 체인. 손상되면 유효 접두부와 `blocked(ledger_corrupt)` | `seq` AUTOINCREMENT, 트랜잭션 원자성 | `sequence`, 커맨드 영수증(멱등) | `ordinal`(paginated만). 해시 없음. 깨진 줄은 건너뜀 |
| 쓰는 쪽 | 단일 writer `af`(run lock). 파일 전체를 rename으로 교체 | 서버 프로세스 하나 | 서버 프로세스 하나(소유권 lock) | thread별 파일 lock으로 writer 하나. 버퍼 append, fsync는 일부만 |
| 재생·재구성 | `af replay`로 바이트 재현. `next(bytes)`가 순수 함수 | 투영을 다시 만드는 코드는 확인하지 못함 | 프루닝 경계 아래는 스냅숏으로 resync | backfill과 materialization으로 SQLite를 rollout에서 다시 만든다. 투영을 검증한 뒤 게시한다 |
| 보존 | 영구 | 영구 | 이벤트 1일 | rollout 영구(7일 뒤 압축), 로그는 상한 |

**설계 관점: "정본 JSONL + 투영 DB"를 고를 때 Codex에서**

- **가져올 점**:
  - 투영을 버리고 정본에서 다시 만드는 경로(backfill, materialization)를 처음부터 둔다.
  - 손상된 DB는 백업한 뒤 새로 만든다.
  - 투영을 게시하기 전에 검증한다.
  - 잠금 경합이 큰 것(로그, history 페이지)은 별도 DB 파일로 나눈다.
- **피할 점**: 무결성 장치가 없는 JSONL, 즉 깨진 줄을 조용히 건너뛰는 읽기와 일부만 하는 fsync는 판정 정본에 맞지 않는다. agentFlow의 해시 체인과 "손상되면 blocked"를 유지해야 한다.
- **판단**: 투영 DB가 여러 개면 스키마와 마이그레이션 수가 빠르게 늘어난다(state DB에만 64개, 그중 다른 파일로 옮겨 drop한 테이블 4종). 투영은 하나로 시작하고, 경합이 측정되면 나누는 편이 맞다.

---

## 4. 프로바이더 연결과 인증 분리

| 시스템 | 방식 | 근거 |
|---|---|---|
| CodeDen | `packages/providers`에 claude(Agent SDK로 사용자의 Claude Code 실행 파일 구동), codex(app-server 프로토콜 v2 타입 내장), acp, gemini, opencode, cursor, fake가 있다. 에이전트가 CodeDen에 말하는 길은 **세션별 MCP 토큰** `cdm_`이다. 토큰은 무작위 32바이트이고 DB에는 sha256 해시만 둔다. 프로바이더 프로세스마다 하나씩 발급하고, 세션이 끝나면 모두 폐기한다. 설치 토큰과 MCP 토큰은 서로 받아 주지 않는다 | `packages/providers/src/{claude,codex,acp,…}`; `packages/providers/src/claude/options.ts:62-65`; `cd:server/mcp/tokens.ts:8-58` |
| t3code | `effect-codex-app-server`, `effect-acp`, `provider-*`(cursor, grok, kiro, opencode, pi 등). 프로바이더 세션을 떼어낼 때 MCP 자격 증명을 폐기하는 효과가 있다 | `packages/`; `t3:server/orchestration-v2/EffectOutbox.ts`(`provider-session.detach` `revokeMcpCredential`) |
| Codex | 자체가 프로바이더다. 인증은 `codex-home`/`login`에 둔다. `network-proxy`의 `credential_broker`가 있다 | #152 댓글 4 §1.4 |
| agentFlow | 호스트(Claude Code, Codex)가 에이전트를 돌린다. `af`는 모델 자격 증명을 다루지 않는다. 원장에 들어가는 값은 `secret_shaped()`로 사전 차단한다 | `af:af-core/src/secret.rs` |

**설계 입력**

- CodeDen 프로바이더 패키지는 "Claude·Codex·기타를 하나의 이벤트 형식으로 바꾸는" 부분이다. agentFlow에 없는 부분이므로 그대로 재사용할 가치가 가장 크다.
- 자격 증명 분리는 세 층으로 이미 나뉘어 있다.
  - 프로바이더 로그인: 각 CLI의 홈. CodeDen 정책이 이 파일들의 읽기와 쓰기에 승인을 요구한다(`docs/security.md:178`).
  - 도구 ↔ 서버: 세션별 `cdm_` 토큰.
  - UI ↔ 서버: 설치 토큰이나 기기 세션.
- 거래 키 같은 업무 비밀은 이 세 층 어디에도 넣지 않는 것이 원칙이다. CodeDen은 비밀 env를 세션에서 빼는 설정을 권하고(#151 F2), agentFlow는 verify에 env 허용 목록과 scratch HOME을 쓴다(`af:af-cli/src/verify.rs:1-40`).

---

## 5. 격리와 샌드박스

### 5.1 CodeDen 갭 3건 (9115511에서 다시 확인)

| 갭 | 근거(정정) | 의미 |
|---|---|---|
| Docker 4b 차단 | `apps/server/src/execution/sandboxes.ts:60-62`("Provider sign-in in containers isn't available yet (phase 4b)"), 검사는 `:164`, `:195`(`credentialFree`가 아니면 거절). `docs/remote-runners.md:526-527`: 4b는 사용자 결정을 기다리는 중 | 실제 프로바이더(Claude·Codex 등)는 컨테이너에서 못 돌고 호스트에서 돈다 |
| 비-Codex 커널 샌드박스 없음 | `docs/security.md:91`("Claude's commands run outside any sandbox"), `:93`(OpenCode는 OS 샌드박스 없음), `:178`(분류기는 파일을 직접 여는 프로그램을 보지 못한다). Codex만 workspace-write 또는 read-only 샌드박스를 쓴다(`packages/providers/src/codex/config.ts:38-46`) | 위험 분류기(`packages/providers/src/policy/risk.ts:80` `classifyCommand`)는 **명령 텍스트**를 판정한다. 에이전트가 워크트리에 쓴 스크립트를 실행하면 내용은 보지 못한다. #152의 `node script.mjs` 우회 주장과 구조가 맞는다(실행 재현은 안 했다) |
| 브라우저 `file:` 허용 | `apps/runner/src/browser/urls.ts:3` `ALLOWED_SCHEMES = {http, https, file, data, about}` | 러너의 Playwright가 로컬 파일(비밀 포함)을 열 수 있다 |
| (추가) 보호 경로 기본값이 비어 있음 | `packages/contracts/src/factory.ts:102` `protectedPaths … default([])` | 작업자가 시험이나 CI 설정을 바꾸는 것을 기본으로는 막지 않는다(agentFlow #149와 같은 문제) |
| (추가) ChecksLoop 실행 위치 | `packages/contracts/src/checks.ts:16-25`: 명령은 세션 생성 시 프로젝트 폴더에서 읽어 고정한다(워크트리에서 읽지 않는다). 하지만 실행은 러너의 세션 워크트리에서 OS 격리 없이 한다 | 명령 고정은 agentFlow의 "게이트는 bundle에서"와 같은 발상이다. 격리는 없다 |

### 5.2 비교

| 시스템 | 커널 격리 | 근거 |
|---|---|---|
| Codex | Linux: 내장 bubblewrap(`--unshare-user`/`-ipc`/`-pid`, 필요하면 `--unshare-net`) + seccomp. macOS: Seatbelt. Windows도 지원 | `cx:linux-sandbox/src/bwrap.rs:115`, `:280-286`; `cx:bwrap/build.rs:14-15`(`vendor/bubblewrap`) |
| agentFlow | Linux: Landlock(ABI ≥3, 6부터 scope), capability drop, `PR_SET_NO_NEW_PRIVS`, `unshare(CLONE_NEWNET)`(실패하면 `CLONE_NEWUSER|CLONE_NEWNET`, 한 단계라도 실패하면 실행하지 않는다). macOS: Seatbelt(`sandbox-exec`). **격리 없이 실행하는 대체 경로는 없다.** verify와 reviewer에 적용한다 | `af:af-sandbox/src/lib.rs:1-16`; `network.rs:1-17`; `seatbelt.rs:1-4` |
| CodeDen | Codex 프로바이더만 Codex 자체 샌드박스를 쓴다. 나머지는 정책 훅과 위험 분류기다. Docker 백엔드는 4a(Fake 프로바이더만) | §5.1 |
| t3code | 자체 격리는 확인하지 못했다(이번 범위 밖). Codex 프로바이더는 Codex 샌드박스를 쓴다 | — |

**설계 입력**

- 격리 대상은 둘이다.
  - 판정 실행(verify, 리뷰어): agentFlow가 이미 격리하고 있다.
  - 작업 에이전트 실행: CodeDen에서는 격리되지 않고, agentFlow도 맡지 않는다(호스트 몫).
- CodeDen 코드를 가져오면 "작업 에이전트 격리"는 Codex 프로바이더를 기본으로 두거나, 러너를 Docker·VM 안에서 돌리거나(4b 해결 필요), agentFlow `af-sandbox`로 러너의 자식 프로세스를 감싸는 세 길이 있다.
- `file:`과 보호 경로 기본값은 설정만 바꾸면 되는 갭이다.

---

## 6. 작업 유형과 플랫폼별 검증

### 6.1 agentFlow 스택 프로필 (main `assets/profiles/`)

| 프로필 | 게이트(필수 여부는 파일 참고) | 해당 대상 |
|---|---|---|
| `spring`, `ktor` | `./gradlew test` | 백엔드(Kotlin/Spring) |
| `android` | `./gradlew test`, `./gradlew lint` | 모바일(Android) |
| `react-native` | `npm test`, `npm run lint` | 모바일(RN) |
| `flutter` | `flutter test`, `flutter analyze` | 모바일 |
| `ios` | `swift test` | 모바일(macOS 필요) |
| `nextjs` | `npm test`, `npm run lint`, `npm run build` | 웹 |
| `typescript`, `node` | `npm test`, (`typecheck`), `lint` | 웹, 백엔드 |
| `python`, `generic` | `pytest`, `ruff`, `mypy` / 없음 | — |

- 게이트는 run 시작 때 bundle로 고정한 프로필에서만 읽는다. 리더나 체크아웃에서는 읽지 않는다(`af:af-cli/src/verify.rs:37-40`).
- JVM 스택(`provision.gradle`)은 다음을 한다(`verify.rs:22-30`, `:62`).
  - 핀으로 고정한 `java`·`android-sdk`와 읽기 전용 의존성 캐시를 쓴다.
  - run 범위의 Gradle home을 따로 둔다.
  - `java -version` 탐침에 실패하면 `unavailable(toolchain_unreadable)`로 처리한다.
- 네트워크를 격리하므로 Gradle과 npm 의존성은 미리 받아 두어야 한다. #153 §3.4 "오프라인 Gradle"이 남은 과제다.
- spring 프로필은 `test_config_paths`로 Gradle 빌드 스크립트를 test_first 바인딩에 포함한다(`assets/profiles/spring.yaml`).

### 6.2 CodeDen `evaluateChecks` 8종과의 대응

| CodeDen 검사 | 판정 근거 | 근거 줄 | agentFlow 대응 |
|---|---|---|---|
| `protected_paths` | 변경 경로와 PR 텍스트가 보호 경로·주제에 걸리면 사람에게 넘김(escalate) | `checks.ts:162-179` | #149 `verification_target_changed`(미병합)와 스택 `test_config_paths` |
| `size` | 줄·파일 수 상한 | `:181-186` | 없음 |
| `ci` | GitHub checks 결과(성공·실패·대기·없음, 시작 안 하면 실패) | `:191-214` | **verify가 직접 실행**(사적 체크아웃, Landlock) |
| `review` | 리뷰어 판정이 `approve`이고 `approvedHead === pr.headSha` | `:216-236` | 독립 리뷰(`af-review`) |
| `tests` | 코드를 바꿨으면 시험 파일 변경, 또는 리뷰어의 "시험 불필요" | `:238-261` | `test_first`(RED → GREEN 바인딩) |
| `test_results` | **PR 본문 `## Test results` 제목**, 또는 `attach_evidence` | `:264-280`, `:91-93` | verify 영수증(`runs/<run>/verify/<seq>.json`) |
| `security` | 감사 명령 결과, 또는 리뷰어의 보안 우려 | `:283-308` | 없음(스택 게이트로 추가 가능) |
| `ui_evidence` | UI 파일을 바꿨으면 스크린샷 첨부 | `:310-321` | 없음 |

- **핵심 차이**
  - CodeDen은 `ci`를 GitHub에 맡긴다. `test_results`는 PR 본문 텍스트로도 통과한다(자기 신고).
  - #152가 짚은 대로 Bug `Reproduce`와 Feature `Analyze`는 빌더가 보고한 `reproduced: boolean`을 그대로 믿는다(`pipeline.ts:73-220`, #152. 이번에 줄을 다시 확인하지는 않았다).
  - agentFlow는 판정 입력에 "에이전트가 쓴 것"을 넣지 않는다(`verify.rs:37-40` #193·#378).
- **CodeDen에만 있는 것**
  - `size`, `ui_evidence`(웹·모바일 화면 증거), 병합 뒤 120분 main CI 감시와 자동 revert(#152).
  - 이 셋은 웹·앱 개발에 직접 쓸모가 있다. agentFlow 쪽에서는 스택 게이트나 증거 종류로 흡수할 후보다.

---

## 7. 원격 접속과 모바일

| 시스템 | 방식 | 근거 |
|---|---|---|
| CodeDen | `codeden network on` + 비밀번호(15자 이상, scrypt) → LAN 주소와 QR, PWA, 기기 세션 90일. 외부에서는 사용자 VPN | `docs/remote-access.md:1-62` |
| t3code | Tailscale 엔드포인트, SSH, 페어링 링크와 기기 승인, 중계, peer 링크. Expo RN 앱(expo 58, RN 0.88) | `apps/desktop/src/backend/tailscaleEndpointProvider.ts`; `t3:server/auth/PairingGrantStore.ts`; `t3:server/relay/`, `peer/`; `apps/mobile/package.json:87`, `:129` |
| Codex | app-server `remoteControl/status/changed`, `app-server-daemon/src/remote_control_client.rs` | `common.rs`의 알림 목록 |

- **판단**: 요청은 "모바일 앱을 **개발**한다"이다. 모바일에서 이 도구를 **조작**한다는 요구는 명시돼 있지 않다.
  - CodeDen의 LAN/PWA는 이미 코드에 있다. 그래서 "끄고 시작해서 필요할 때 켜기"가 비용이 가장 낮다.
  - t3code식 중계나 페어링은 외부 서비스가 필요하다. 지금 필요한 근거는 없다(U4).

---

## 8. 라이선스

| 대상 | 라이선스 | 그대로 가져올 때의 조건 | 근거 |
|---|---|---|---|
| CodeDen | MIT, © 2026 Leon van Zyl | 저작권 고지와 허가 문구를 사본에 포함한다. 변경 표시 의무는 없지만 관례상 남긴다. 상표권 조항은 없다. 그래도 "CodeDen" 이름과 로고로 배포하면 원저작자의 제품으로 오인될 수 있으므로 이름은 바꾸는 쪽이 안전하다 | `LICENSE`; `apps/desktop/package.json:6` |
| t3code | MIT, © 2026 T3 Tools Inc. | 같다. `third-party-licenses/`에 의존성 고지를 모으는 구조가 있다 | `LICENSE`; `third-party-licenses/`, `third-party-licenses.config.json` |
| Codex | Apache-2.0, `NOTICE` 있음(Ratatui MIT 포함) | 라이선스 사본, `NOTICE` 유지, **변경한 파일에 변경 표시**(§4(b)), 상표 사용권 없음(§6), 특허 보복 조항 | `LICENSE`; `NOTICE` |
| Codex 내장 bubblewrap | LGPL-2.0-or-later | 정적으로 빌드해 배포하면 LGPL 의무(소스 제공, 재링크 가능성)가 생긴다. 시스템 `bwrap`을 쓰거나 별도 실행 파일로 두면 부담이 작다 | `codex-rs/vendor/bubblewrap/COPYING`; `bubblewrap.c:3` |
| agentFlow | MIT, © 2026 조남두 | — | `LICENSE` |
| 의존성 전체 | 확인하지 않음 | CodeDen·t3code의 npm 의존성 고지(Electron 포함)는 배포 전에 SBOM으로 확인해야 한다 | — |

- MIT 코드를 MIT 저장소(agentFlow)에 들이는 데에는 충돌이 없다. 고지 파일(`THIRD_PARTY_NOTICES` 또는 vendored 디렉터리의 `LICENSE`)을 유지하면 된다.
- CodeDen 저장소에는 `CONTRIBUTING.md`, `SECURITY.md`가 있다. 포크해서 공개하면 보안 신고 경로를 바꿔야 한다(U9).

---

## 9. 입력 자료 5건에서 바로 쓸 수 있는 것

수치는 모두 발표자나 글쓴이의 주장이다. 외부 감사를 거친 값이 아니다(각 정리 문서의 근거 구분표 참고). 아래 마지막 두 행은 단계 A 도중 조정 세션이 추가한 자료다(`inputs/blog-claude-code-verification.md`, `inputs/ai-coworkers-2026-11-15/`).

| 자료 | 바로 쓸 것 | 이번 설계와의 연결 |
|---|---|---|
| poteto(pstack): "All Code Is Slop" | (1) 같은 실수가 반복되면 **린트 규칙을 먼저** 추가해 새 유입을 막는다. (2) 구조 제약(디렉터리 경계)과 린트를 문서 규칙보다 앞에 둔다. (3) "내부 루프가 슬롭을 내는 상태에서 외부 자동화(팩토리)를 씌우면 슬롭만 대량 생산"한다 → **자동화 전에 고신뢰 내부 루프** | 스택 프로필에 lint·구조 게이트를 필수로 둔다. Factory 모드(U3)는 내부 루프(verify)가 정착한 뒤에 켠다. 발표자 주장: 월 병합 10,926건, 되돌림 0.47%, 린트·구조 차단 7 → 167개 |
| Cognition: 40배 PR | (1) **단일 VM 안 전체 스택**(Docker Compose로 DB·캐시를 띄우고 외부 서비스는 모킹), 운영·스테이징 서버에 닿지 않는다. (2) 매시간 VM 스냅숏 재빌드. (3) 테스트 절차 문서(SKILL.md)도 에이전트가 직접 실행해 보고 유지한다. (4) 수정 전후 **녹화 증거**로 확인한다 | 백엔드·웹 verify의 오프라인 전제(§6.1)와 맞다. `ui_evidence`(CodeDen)와 같은 방향이다. 자격 증명을 개인 노트북에서 VM으로 옮기는 보안 논리가 §4의 비밀 분리와 이어진다. 발표자 주장: 엔지니어 2.7배, 병합 PR 40.4배, Android PR 1,134건 중 999건 무승인 병합 |
| Arize: Stop Vibe-Testing | (1) 성공 조건을 형용사 없이 문장으로 적는다. (2) 코드로 정할 수 있는 조건은 LLM 판정기에 맡기지 않는다. (3) LLM 판정기는 사람 기준 데이터로 검증한다. (4) pass@k가 아니라 **pass^k**(매번 성공). (5) 에이전트의 완료 진술과 실제 시스템 상태 변경을 구분한다 | (2)와 (5)는 CodeDen `test_results`(PR 본문 텍스트)와 `reproduced: boolean`(자기 신고)을 agentFlow verify로 바꾸는 근거다. (3)은 리뷰어 게이트(#153 mutant 평가)의 전제다 |
| Claude Code 팀 블로그: 검증(2026-11-16) | (1) 검증은 **변경을 실제로 실행하는 것**이다. 웹은 브라우저, 모바일은 iOS·Android 시뮬레이터, 백엔드는 로컬 서비스로 실행한다. 이 절차를 저장소 안 `verify` 스킬로 둔다. (2) 검사가 **세 라운드** 뒤에도 실패하면 사람을 부른다. (3) **변경은 자기를 판정하는 검사를 바꿀 수 없다**. REVIEW.md는 기본 브랜치에서 읽는다. (4) 리뷰는 커밋 단위다. 옛 커밋에 대한 통과는 의미가 없다. (5) 싼 검사(시험, 빌드, 린트)를 PR 전에 한다. (6) 새 게이트는 off → observe → enforce 순으로 켜고, 커밋마다 검증 방식("none" 포함)을 찍는다. (7) 리뷰어를 겹쳐 쌓지 말고 하나를 다듬는다. (8) 놓친 사례를 규칙으로 만들 때는 두 PR 이상에서 나와야 하고, 반박 시도와 사람 승인을 거친다. (9) 불안정한 시험은 재시도나 sleep으로 넘기지 않는다. (10) property 시험과 differential 시험 | (1)은 백엔드·웹·앱 verify 프로필에 E2E 실행 게이트를 두는 근거다(§6.1의 단위 시험 위주 게이트에 없는 부분). (2)는 CodeDen `DEFAULT_CHECK_ROUNDS = 3`(`packages/contracts/src/checks.ts`)과 같다. (3)·(4)는 agentFlow의 "게이트는 bundle에서"(`verify.rs:37-40`)와 tree_hash, CodeDen의 `approvedHead === headSha`와 같은 원칙이다. (6)은 새 게이트(예: #149) 도입 순서에 쓸 수 있다. (7)은 #152 §3의 2인 리뷰 비용 2.81배 문제와 이어진다. (8)은 CodeDen lessons 자동 주입(U7)에 대한 반대 근거다. 글쓴이 주장: 코드의 약 90%를 Claude가 쓰고 리뷰한다. 별도 채점기가 최대 10점 개선했다 |
| YC "The Rise Of AI Coworkers" 분석(2026-11-15, poteto 외) | (1) 자기 실행·검증 루프는 출발점이지 충분조건이 아니다. 작성자와 다른 검증자, 실제 사용자 경로, **검증 결과와 현재 patch의 연결**이 더 필요하다(공개 pstack shipping 절차). (2) 반복되는 리뷰 지적은 구조 제약으로 옮기고, 남은 지적은 재현으로 판정한다. 리뷰를 없애는 것이 아니다. (3) 권한은 읽기 전용에서 시작해 역할과 신뢰에 따라 넓힌다. (4) PR 개수 대신 채택된 변경, 결함·롤백·재작업, 전체 비용, 사람 개입을 기록한다 | (1)은 agentFlow verify의 tree_hash 결합(INV-5)이 이미 하는 일이다. CodeDen의 PR 본문 자기 신고와 대비된다. (3)은 CodeDen 권장 기본값(autonomy `supervised`, #151 F2)과 같은 방향이다. (4)는 #151 F3(`af metrics`)의 측정 항목 후보다. 분석 문서도 "월 4,000 PR"과 비용 절감은 미검증이라고 적었다 |

### 9.1 검증 블로그 ↔ agentFlow verify·리뷰 게이트 대조

블로그 쪽은 글쓴이의 주장이다. agentFlow 쪽은 main 4543c89 코드 기준이다.

| 블로그 항목 | agentFlow 현재 | CodeDen 현재 | 차이와 설계 입력 |
|---|---|---|---|
| E2E: 실제 앱을 띄워 사용자 흐름을 돌린다(브라우저, 시뮬레이터, 로컬 서비스) | 없음. 11개 프로필 게이트는 `test`·`lint`·`build`·`typecheck` 명령이다(`assets/profiles/*.yaml`). 네트워크 격리 아래에서 돈다 | `ui_evidence`가 스크린샷 **첨부 여부**만 본다(`checks.ts:310-321`). 러너에 Playwright 브라우저가 있다(`apps/runner/src/browser`) | 가장 큰 공백이다. 웹은 격리 안에서 로컬 서버와 헤드리스 브라우저를 띄우는 게이트로 만들 수 있다. 모바일 에뮬레이터와 시뮬레이터는 KVM·macOS가 필요하다(U8) |
| Property 시험(fast-check, Hypothesis, proptest) | 게이트 종류로는 없다. 프로젝트 시험 안에 있으면 `test` 게이트로 돈다. agentFlow 자체 개발에는 fuzz·kani가 있다(`fuzz/`, #152 §4) | 없음 | 별도 게이트가 아니라 "검증 대상에서 property 시험을 요구할지"의 문제다. 프로필 옵션 후보 |
| Differential 시험(옛 시스템이 기준) | `refactor@1` 흐름의 `contract`(#152 §3)가 가장 가깝다 | 없음 | 리팩터링·마이그레이션 흐름에 연결할 후보 |
| 세 라운드 실패하면 사람을 부른다 | rework·fuel 상한(#153 §2.1 S2 언급) | ChecksLoop 기본 3, 최대 10(`packages/contracts/src/checks.ts:5-7`) | 같은 장치가 이미 있다 |
| 변경은 자기 검사를 바꿀 수 없다(규칙은 기본 브랜치에서 읽는다) | 게이트는 `start`가 bundle에 고정한 프로필에서만 읽는다. 에이전트가 쓴 것은 입력이 아니다(`verify.rs:37-40`). 남은 구멍은 시험 러너 설정 변조이고, #149가 미병합이다 | 명령은 세션 생성 시 프로젝트 폴더에서 고정한다(`packages/contracts/src/checks.ts:19-25`). `protectedPaths` 기본값은 빈 목록이다 | agentFlow가 더 엄격하다. #149 병합이 전제다 |
| 리뷰는 커밋 단위다 | verify가 체크아웃의 content tree를 sha의 tree와 대조하고, 실행 뒤 다시 대조한다(`verify.rs` 모듈 문서). `(sha, stack)` 결과가 새로 오면 옛 결과는 버린다 | `approvedHead === headSha`(`checks.ts:228-235`) | 둘 다 있다 |
| 싼 검사를 먼저 한다 | 게이트 `phase: pre-push` | PR 이후 CI | agentFlow 쪽이 맞다 |
| 새 게이트는 off → observe → enforce 순으로 켠다. 검증 방식을 커밋에 찍는다 | 게이트는 `required: true/false`뿐이고 observe 모드는 없다. 원장에 verify 영수증은 남는다 | 없음 | 새 게이트(#149, E2E)를 도입할 때 observe 단계를 두는 설계 후보 |
| 리뷰어를 겹쳐 쌓지 말고 하나를 다듬는다 | 2인 리뷰 게이트. 비용 2.81배이고, 정답 5건을 막고 오답 1건을 막았다(#152 §3, 자체 측정) | 다른 프로바이더 리뷰어 1명 | 블로그 주장과 자체 측정이 같은 방향이다. 리뷰어 수를 사용자 결정 후보로 올릴 만하다 |
| 리뷰어를 리뷰한다: 과거 사고와 revert로 평가 세트를 만들고, 튜닝 세트와 시험 세트를 분리한다 | mutant 평가 사전 등록(양성 29, 음성 20), 미실행(#153 §3.2) | 없음 | 이미 같은 설계가 있다. 실행은 사용자 승인 대기다 |
| 놓친 사례를 규칙으로 만든다(두 PR 이상, 반박 시도, 사람 승인) | 측정해서만 승격한다는 원칙이 있다(#151) | lessons를 측정 없이 24시간 뒤 자동 주입한다 | U7의 근거다 |
| 불안정한 시험은 재시도로 넘기지 않는다 | `rerun_on_fail`이 fail을 새 체크아웃에서 다시 돌린다(`verify.rs` 모듈 문서) | 없음 | 블로그 원칙과 충돌할 수 있다. 재실행으로 통과한 기록을 따로 남기는지 설계에서 확인해야 한다 |

---

## 10. 설계 단계에 넘길 요약 (모듈 단위 1차 분류, 조사 근거만)

| CodeDen 모듈 | 조사에서 본 성격 | 1차 분류 |
|---|---|---|
| `apps/runner`(journal, 세션 호스트, PTY, 브라우저, git) | 서버와 분리된 실행 데몬, 무손실 이벤트 | 재사용 후보(브라우저 `file:` 수정 필요) |
| `packages/providers`(claude, codex, acp, …) + `policy/*` | 프로바이더를 하나의 이벤트 형식으로 정규화, 위험 분류기 | 재사용 후보(분류기는 텍스트 판정이라 격리를 대신하지 못한다) |
| `apps/server/src/events`, `realtime` | 단일 트랜잭션 이벤트와 투영, WS 이어 받기 | 재사용 후보. 원장 투영을 담는 그릇 |
| `apps/server/src/services/github` | ETag, 적응형 poll, 백오프 | 재사용 후보(Factory 모드일 때) |
| `apps/server/src/services/factory`(loop, pipeline, checks, lessons) | 독자 상태기계, 자기 신고 판정, 무측정 lessons | **agentFlow로 대체**할 핵심(정본 충돌) |
| `apps/server/src/services/sessions/checks-loop.ts` | 고정한 명령을 매 턴 뒤 비격리 실행 | agentFlow verify로 대체 후보 |
| `apps/desktop`, `apps/cli`, `apps/web` | Electron이 서버를 fork, CLI가 서버를 띄움, 공통 웹 UI | 재사용 후보 |
| `apps/server/src/execution/docker` | 4a, 실제 프로바이더 불가 | 보류 |
| `apps/server/src/mcp`(`cdm_` 토큰, 역할별 도구) | 세션별 토큰, 해시 저장 | 재사용 후보. factory 도구는 af 동사로 대체 |

| agentFlow 부분 | 조사에서 본 성격 | 1차 분류 |
|---|---|---|
| `af-core`(`next`, ledger, policy) | 순수 결정기, 해시 체인 정본 | 정본으로 유지 |
| `af-cli` verify, review, stopgate, watch | 격리 판정 실행, 턴 안 대기 | 유지. 서버가 상주하면 기다림은 서버가 맡는다 |
| `af-sandbox` | Landlock, `CLONE_NEWNET`, Seatbelt | 유지. 러너의 자식 프로세스 격리에 쓸 수 있는지 설계에서 검토 |
| `assets/profiles` | 11개 스택 | 백엔드·웹·앱 프로필의 출발점 |
| `claude/continue-attach-wait` | 미병합, blocking 4건 | CLI 형태에는 필요하다. D10 방향이 서버 형태와 맞는다 |

---

## 11. 3단 운영 구조(Orchestrator → PM → 워커)와 INBOX에 해당하는 CodeDen 코드

이 절은 `inputs/ui-structure-2026-11-19/` 요청에 맞춰 보탠 위치 목록이다. 새로 조사한 것이 아니라 코드 위치만 짚는다(CodeDen 9115511).

| 화면 요소 | CodeDen 코드 | 근거 |
|---|---|---|
| 3역할 | `Role = z.enum(["orchestrator", "pm", "agent"])` | `packages/contracts/src/common.ts:16` |
| Orchestrator와 프로젝트 PM | 오래 사는 역할 세션이다. orchestrator 1개(cwd `<home>/orchestrator/`)와 프로젝트마다 PM 1개(cwd는 프로젝트 루트, 읽기 전용)가 있다. 처음 쓸 때 만들고, 러너가 더 이상 그 세션을 갖고 있지 않으면 프로바이더의 resume 토큰으로 이어 간다. **역할별 프로바이더·모델·effort**는 `settings.providers.<role>`에서 온다 | `apps/server/src/services/orchestration/role-sessions.ts:12-17` |
| 역할별 권한 | MCP 도구는 호출자의 역할로 거른다(`forRole`). 도구는 `tools/orchestrator/`(projects, messaging)와 `tools/pm/`(sessions, status, questions, github, automations, notes, issue-trust)로 나뉜다. 세션별 `cdm_` 토큰이 역할을 담는다(§4) | `apps/server/src/mcp/registry.ts:36`, `:53-57`; `apps/server/src/mcp/define.ts:20`; `apps/server/src/mcp/tools/{orchestrator,pm}/` |
| PM → 워커 위임 중복 방지 | `deriveWorkKey`로 같은 작업을 중복 위임하지 않는다. `LoopGuard`는 역할 세션의 턴이 사용자 요청에서 온 것인지 기록한다 | `apps/server/src/services/orchestration/conflicts.ts`; `services/sessions/conflicts.ts`; `services/orchestration/loop-guard.ts:22-33` |
| 역할 세션 깨우기 | 알림(notice)을 구조화 데이터 카드로 묶어 다음 턴에 넣는다. wake는 busy이면 백오프로 재시도한다(`maxWaitMs` 30초) | `services/orchestration/cards.ts:11-13`; `notices.ts`; `wake-scheduler.ts:1-4`, `:65` |
| 워커 카드 상태(WORKING) | 세션 상태는 `created`·`queued`·`starting`·`running`·`waiting`·`idle`·`interrupted`·`completed`·`failed`·`stopped`다 | `packages/contracts/src/entities/session.ts:31-42` |
| READY TO MERGE | Factory 항목의 단계는 `candidate`·`ignored`·`backlog`·`building`·`verifying`·`watching`·`merged`·`reverted`·`rejected`·`failed`·`escalated`다. "ready to merge"는 `verifying` 안에서 병합 검사(`evaluateChecks`)가 통과한 상태다. autoMerge가 꺼져 있거나 작성자가 신뢰되지 않으면 여기서 멈추고 사람이 GitHub에서 병합한다 | `packages/contracts/src/factory-api.ts:53-74`; `packages/contracts/src/factory.ts:107`; §6.2 |
| 사람 INBOX | "사용자를 기다리는 모든 것"이다. 종류는 `question`·`approval`·`pr_review`·`run_failed`·`triage`·`automation_result`·`message`·`conflict`·`cleanup_failed`·`spec_approval`·`spot_check`·`setup_change`다. 상태는 open·resolved·dismissed, 우선순위는 3단계, 알림 등급은 `needs_you`·`failure`·`factory`·`automation`이다. 정리와 재시도 코드는 따로 있다 | `packages/contracts/src/entities/inbox.ts:5-66`; `apps/server/src/services/inbox-service.ts`, `inbox-settle.ts`, `inbox-retry.ts` |

**설계 입력(사실만)**

- CodeDen에서 READY TO MERGE를 켜는 조건은 §6.2의 `evaluateChecks` 결과다. agentFlow로 판정을 바꾸면 이 조건이 agentFlow run의 완료 Decision에 해당한다.
- 역할별 프로바이더 선택은 이미 설정 한 곳(`settings.providers.<role>`)에 있다. 작업별로 고르는 코드는 Factory `agent-choice.ts`와 `reviewer-choice.ts`에 있다(`apps/server/src/services/factory/`).
- PM과 Orchestrator는 읽기 전용 세션이고 MCP 도구로만 행동한다(`docs/security.md:78`). 그래서 "PM은 분해와 배정만 하고 완료 판정은 af만"이라는 경계와 구조가 맞는다.

---

## 12. 상태 저장 위치와 중단(abort·stop) 경로

조정 세션의 질문 Q1–Q4에 답한다. CodeDen은 9115511, agentFlow는 main 4543c89, t3code는 0226239, Codex는 d1d1ba0 기준이다. 모두 코드를 읽어 얻은 결과다. "추론"이라고 표시한 것은 실행으로 재현하지 않았다.

### 12.0 요지

1. **CodeDen 저장.** 워크플로 상태는 전부 `codeden.db`(SQLite) 하나에 있다. factory 항목, 루프, 세션, 턴, 인박스, 충돌 기록이 여기 있고 이벤트 저장소를 거쳐 쓴다. 서버가 재시작하면 1초 뒤 루프를 다시 돌린다. 러너가 재시작해 끊긴 턴은 자동 "continue" 메시지로 이어진다. **WorkKey는 잠금이 아니다.** 실행 중이거나 대기 중인 세션과만 비교하므로 남아서 새 작업을 막지 않는다.
2. **CodeDen 중단.**
   - 세션 Stop은 다음을 한다: 러너에 정지 요청 → 프로바이더 세션 `close()`(Codex는 stdin을 닫고 1.5초 뒤 자식 하나에 SIGTERM만 보낸다. 그룹 SIGKILL은 없다. 아래 정정 참고) → 워크트리에 남은 프로세스 종료 → MCP 토큰 폐기 → 열린 질문 닫기 → DB `stopped`. **[정정 2026-11-19, 단계 C 리뷰 B2]**
   - 워크트리와 브랜치는 남는다.
   - **진행 중인 Factory 항목 하나를 바로 취소하는 API는 없다.** 빌더를 멈추면 다음 틱에 항목이 `failed`가 되고, 그 뒤에 dismiss할 수 있다. GitHub 이슈를 닫아도 항목이 멈춘다. 전체 정지(kill switch)는 PR이 없는 항목을 backlog로 되돌린다. 취소가 아니라 보류다.
3. **CodeDen에서 중단이 되살아나거나 새는 경로(코드상)는 셋이다.**
   - (a) **멈춘 세션은 메시지 하나로 되살아난다.** PM의 `message_session`도 막지 않는다.
   - (b) 서버가 러너 정지 뒤 DB에 쓰기 전에 죽으면, 재시작 복구가 그 세션을 "끊긴 턴"으로 보고 자동으로 continue한다(추론).
   - (c) 러너가 응답하지 않을 때 Stop하면 DB만 `stopped`가 된다. 러너가 다시 붙을 때 그 프로세스를 끝내는 대조 코드는 찾지 못했다. 러너가 강제 종료되면 남은 자식 프로세스를 정리하는 시작 시 정리 코드도 찾지 못했다.
   - 모두 사람이 DB를 손대지 않고 UI나 API(Stop, Archive, Dismiss)로 풀 수 있다.
4. **CodeDen CLI는 서버 관리용이다.** 시작, doctor, update, stop, password, network, runner-link만 있다. 작업 시작, 상태 확인, 중단, 승인은 **HTTP API**(`/api/sessions/:id/stop` 등, 설치 토큰 Bearer)로 할 수 있고, UI도 같은 API를 쓴다. 터미널 전용 명령은 없다.
5. **agentFlow 중단.**
   - `af abort`는 run lock 아래에서 원장에 `run.aborted` **한 레코드**를 붙인다. 원장이 손상됐으면 원장은 그대로 두고 `aborted.json`을 쓴다.
   - 그다음 claim 해제, 리뷰 고아 정리, verify 디렉터리 삭제, 관리형 워커에 정지 요청(원래 supervisor에게만)을 한다.
   - 늦게 도착한 verify 결과는 run이 끝났으면 버린다.
   - 되살리는 경로는 없다(끝난 run은 `already_ended`).
   - 대신 호스트(Claude Code 등)의 에이전트 프로세스는 agentFlow가 소유하지 않으므로 끄지 못한다.
   - t3code와 Codex의 interrupt는 **턴** 단위다. 둘 다 "끝났다"는 신호를 기다려 확인한다. Codex의 `Op::Interrupt`는 백그라운드 터미널 프로세스를 끄지 않는다고 명시한다.

### 12.1 Q1. CodeDen은 워크플로 상태를 어디에 저장하는가

| 상태 | 위치 | 재시작 뒤 | 근거 |
|---|---|---|---|
| factory 루프 | `factory_loops`(project_id, state, loop JSON) | 서버가 시작하고 1초 뒤 `tickAll`로 이어 간다. 틱은 저장된 상태만 읽는다 | `apps/server/src/db/schema-factory.ts:13-18`; `services/factory/factory-service.ts:197-209`; `loop.ts:47-57` |
| factory 항목 | `factory_items`(stage, work_key, item JSON). 쓰기는 이벤트 저장소를 거친다(투영) | 같다 | `schema-factory.ts:20-35`; `services/factory/store.ts:133`, `:361`, `:390` |
| 세션·턴·항목 | `sessions`(work_key 포함), `threads`, `turns`, `items` | 러너가 살아 있으면 턴이 계속된다. 러너가 재시작해 끊긴 턴(`running`·`waiting`·`interrupted`)은 자동으로 `RESTART_CONTINUE_MESSAGE`를 받아 이어진다 | `db/schema-core.ts:94-185`; `services/sessions/recovery.ts:11-12`, `:29-30`, `:62-110` |
| 인박스 | `inbox_items` | 영구 | `schema-core.ts:205` |
| 위임 중복 | WorkKey는 **잠금이 아니다**. 시작 요청마다 실행 중·대기 중인 세션과 비교한다. 충돌하면 `conflicts` 행과 인박스 `conflict`(사람 결정 대기)가 생긴다 | 끝난 세션은 비교 대상이 아니다 | `services/sessions/conflicts.ts:50-53`, `:79-81`; `db/schema-orchestration.ts:32-41` |
| 역할 세션 턴 출처 | LoopGuard가 "이 턴이 사용자 요청에서 왔는가"를 세션 시작 메타데이터에 둔다. 재시작에도 유지된다 | 유지 | `services/orchestration/loop-guard.ts:21-33`, `:71-84` |
| 러너 쪽 | `journal.jsonl` + `state.json`(ack 위치) | 재연결하면 ack 뒤를 재전송한다 | `apps/runner/src/journal.ts:36-48` |

- 사람이 턴을 중단하면 세션은 `idle`이 되고 자동으로 이어지지 않는다. `interrupted`가 되는 것은 `runner_restart` 사유일 때뿐이다(`events/reducer/agent.ts:164-165`, `events/reducer/process.ts:36-43`).

### 12.2 Q2. CodeDen에서 중단하면 무엇이 일어나는가

**세션 Stop (`POST /api/sessions/:id/stop`)**

| 단계 | 동작 | 근거 |
|---|---|---|
| 서버 | 대기 메시지 비움 → 러너에 `session.stop`(15초) 요청 → MCP 토큰 폐기 → 열린 질문과 승인 닫기 → DB `stopped`(이미 completed·failed면 유지). 러너가 `unknown_session`이나 `runner_unavailable`을 돌려줘도 DB는 `stopped`가 된다 | `services/sessions/session-service.ts:451-476` |
| 러너 | 체크 실행 취소 → `host.stop` → 세션 브라우저 컨텍스트 종료 → **세션 워크트리에 남은 프로세스 종료**(에이전트 셸로 띄운 개발 서버 등). 사용자 터미널은 남긴다 | `apps/runner/src/commands.ts:196-205`; `workspace/leftover-processes.ts:13-29` |
| 프로세스 | **[정정, 단계 C 리뷰 B2]** 세션 Stop은 러너 `host.stop` → 프로바이더 세션 `close()`이다. Codex는 stdin을 닫고 1.5초 뒤 `killTree`를 부르는데, POSIX에서 이 함수는 자식 하나에 `SIGTERM`만 보낸다(그룹 kill이나 SIGKILL이 아니다). Claude는 SDK `close()`다. 처음에 적었던 "그룹 SIGTERM → 2초 → SIGKILL"은 체크·setup 명령을 돌리는 `runShell`과 supervisor의 동작이고, 세션 Stop의 동작이 아니다. 러너가 연결은 됐지만 응답하지 않으면 요청이 timeout 예외를 던지고, 그러면 토큰 폐기와 DB 갱신까지 가지 않는다 | `apps/runner/src/session-host.ts:253-259`; `packages/providers/src/codex/rpc.ts:82-97`; `packages/providers/src/util/exec.ts:247-262`; (runShell) `process/supervisor.ts:82`, `:99-143`; `process/tree.ts:27-45`; `apps/server/src/runner/client.ts:224-229`; `session-service.ts:463-466` |
| 워크트리·브랜치 | Stop은 워크트리를 지우지 않는다. **Archive**하면 바로 지운다(커밋 안 된 변경이 있으면 강제하지 않는 한 남긴다). 매시간 스윕이 오래 쉰 세션을 지운다. 브랜치와 체크포인트는 남는다 | `services/sessions/worktree-cleanup.ts:82-89`; `apps/runner/src/workspace/removal.ts:125`, `:146-147` |
| 턴만 중단 | `interrupt`는 러너에 `session.interrupt`를 보내고, 세션은 `idle`이 된다 | `session-service.ts:387-397` |

**Factory 항목**

| 조작 | 동작 | 근거 |
|---|---|---|
| Kill switch "Stop now" | 프로젝트의 factory 세션을 모두 멈춘다. `building`이면서 PR이 없는 항목은 **`backlog`로 되돌린다**(다시 시작하면 또 빌드한다). 나머지는 메모만 남기고, 루프는 `stopped`가 된다 | `services/factory/controls.ts:34-71` |
| 빌더 세션 하나를 멈춤 | 다음 틱에 "The builder session stopped without a pull request"로 `failed`가 된다(kind는 `checks`, 연속 실패 수에 들어간다). 자동 복구 대상은 아니다 | `services/factory/progress.ts:86-98`; `outcomes.ts:11-35`; `recover.ts:55` |
| Dismiss | `failed`이면서 열린 PR이 없을 때만 `rejected`가 된다. 다른 단계는 `not_failed` 409로 거절한다 | `services/factory/decisions.ts:182-215`; `routes/factory.ts:86-90` |
| GitHub 이슈 닫기 | 진행 중인 항목도 멈추고 정리된다(자동 revert는 예외) | `services/factory/closed-issues.ts:1-18` |
| Retry | 실패한 항목을 다시 큐에 넣는다 | `routes/factory.ts:81-85`; `decisions.ts` |

**막히거나 되살아나는 경로**

| 경로 | 근거 | 확실성 |
|---|---|---|
| **멈춘 세션은 메시지 하나로 되살아난다.** `send`는 끝난 상태를 거절하지 않는다. `deliver`가 상태를 `running`으로 바꾸고 프로바이더 resume으로 다시 연다. PM의 `message_session` 도구도 같은 `send`를 쓰므로, 사람이 멈춘 워커를 PM이 되살릴 수 있다 | `session-service.ts:326-370`, `:600-625`; `mcp/tools/pm/sessions.ts:129-153` | 코드상 확실하다(실행 안 함) |
| 끝난 세션은 WorkKey 비교에서 빠지므로 PM은 같은 작업으로 새 세션을 시작할 수 있다 | `sessions/conflicts.ts:50-53` | 확실 |
| 서버가 러너 정지와 DB `stopped` 쓰기 사이에 죽으면, 재시작 복구가 `running`인데 러너가 갖고 있지 않은 세션을 끊긴 턴으로 보고 continue를 보낸다 | `recovery.ts:62-110` | 추론 |
| 러너가 응답하지 않을 때 Stop하면 DB만 `stopped`가 된다. 러너가 다시 붙을 때 hello의 `sessions` 목록과 DB를 대조해 끄는 코드를 찾지 못했다. 늦게 오는 이벤트는 상태를 바꾸지 않는다(`TERMINAL`). MCP 토큰은 폐기돼 도구 호출은 실패한다 | `session-service.ts:465`; `apps/runner/src/connection.ts:88`; `events/reducer/agent.ts:275-281` | "없음"은 검색 결과다 |
| 러너가 정상 종료 신호(SIGINT·SIGTERM·SIGHUP)를 받으면 추적 중인 프로세스와 자손을 모두 끝낸다. **러너가 강제 종료되면** 그룹 리더로 띄운 자식이 남을 수 있다. 다음 시작 때 정리하는 코드는 찾지 못했다(시작 때는 휴지통의 워크트리만 지운다) | `apps/runner/src/main.ts:49-54`; `runner.ts:289`, `:304`; `process/supervisor.ts:195-201` | "없음"은 검색 결과다 |
| 사람이 풀 수 있는가: 세션 Stop·Archive, 항목 Dismiss·Retry, kill switch, 이슈 닫기는 모두 UI와 HTTP API에 있다. 수동 DB 편집은 필요 없다 | 위 표 | 확실 |

**"stuck" 보고**

- CodeDen GitHub 이슈 검색 결과는 `stuck` 12건, `hang` 4건이고 모두 닫혀 있다. 예:
  - #311: scout 라운드가 `planning`에 걸린다.
  - #415: 항목별 비용 상한 때문에 승인된 PR이 stuck이 된다.
  - #293: GitHub 보조 rate limit을 병합 거절로 오인한다.
  - #535: revert가 로그아웃된 프로바이더로 3회 시작한다.
- 중단 자체의 버그로는 #243(Cursor·Gemini CLI가 시작하는 중에 누른 Stop이 무시되고 프롬프트가 실행된다)과 #116(끝난 세션에도 Stop 메뉴가 나와 Done이 Stopped로 바뀐다)이 있다. 둘 다 닫혔다.
- 열린 이슈 중 중단 관련은 없다(#550, #557, #558은 다른 주제).
- CHANGELOG에는 stuck 관련 수정이 16건 있다. 예: "Quitting the desktop app can no longer hang"(`CHANGELOG.md:623`).
- 시험: Factory 쪽 정지 처리는 `services/factory/stuck.ts:1-9`("truly stuck"은 rebuild를 다 쓴 항목, 보호 영역, CI가 시작될 수 없는 저장소 셋뿐이고, 인박스와 PM으로 간다)에 있다.

### 12.3 Q3. `codeden` CLI만으로 무엇을 할 수 있는가

| 명령 | 하는 일 | 근거 |
|---|---|---|
| `codeden [--port --home --no-open]` | 서버를 시작한다(서버가 러너를 확보한다). 브라우저를 연다 | `apps/cli/src/main.ts:1-12`; `args.ts:6-20` |
| `doctor`, `update`, `stop`, `password`, `network on/off`, `runner-link` | 설치 점검, 업데이트, **서버와 러너 종료**, 원격 비밀번호, LAN 접속, 샌드박스 러너 연결 | `args.ts:8-16` |

- 작업 시작, 상태 확인, 중단, 승인을 하는 CLI 명령은 **없다**.
- 같은 일을 하는 HTTP API는 있다.
  - 세션: `POST /api/sessions`(시작), `GET /:id`, `/:id/messages`, `/:id/interrupt`, `/:id/respond`(승인과 답변), `/:id/stop`, `/:id/archive`
  - factory: `/:id/kill-switch`, `/factory/tick`, `/factory/items/:itemId/{retry,dismiss,spec}`
  - `routes/inbox.ts`
  - 근거: `apps/server/src/routes/sessions.ts:37-110`, `routes/factory.ts:40-101`
- 인증은 다음과 같다(`apps/server/src/security.ts:106-108`, `:151`; `token.ts:8-16`).
  - 루프백 요청은 설치 토큰(`Authorization: Bearer`, 사용자만 읽을 수 있는 파일)이 필요하다.
  - 원격 요청은 비밀번호 세션 쿠키가 필요하다.
- UI도 같은 라우트를 쓰므로, API를 직접 부르면 데스크톱 UI와 같은 서비스 메서드가 돈다. UI 전용 상태는 확인하지 못했다.

### 12.4 Q4. agentFlow, t3code, Codex의 중단

| 시스템 | 중단 단위와 기록 | 진행 중인 job·프로세스 | 근거 |
|---|---|---|---|
| agentFlow `af abort` | run 단위다. run lock 아래에서 `run.aborted` 한 레코드를 append한다. 원장이 손상되었거나 읽을 수 없으면 원장을 고치지 않고 봉인 사본과 `aborted.json` 표지만 쓴다. 이미 끝난 run은 `already_ended`다. 시작 도중 멈춘 run은 journal을 닫는다 | append 뒤에 순서대로 다음을 한다. ① claim 해제. ② `end_budget_orphans`: 죽은 owner의 리뷰 호출 정리. 실패하면 PID 영수증을 남겨 재시도한다. ③ `verify::remove_run_dirs`: run의 verify 디렉터리 전부 삭제. ④ append 전에 `managed::abort_stop`: 관리형 워커의 원래 supervisor에게만 정지 요청을 보내고 `attempt.cancelled`를 기록한다. supervisor가 프로세스 그룹을 끝내고 정지 영수증을 쓴다. 생성물을 지우거나 다시 띄울 권한은 없다. 늦게 끝난 verify 결과는 run이 끝났으면 붙이지 않는다 | `af:af-cli/src/lifecycle.rs:2936-3110`(문서 `:2936-2941`, `managed::abort_stop` `:3008`, append `:3086-3095`, claim·verify `:3105-3109`); `af:af-cli/src/managed.rs:2510-2525`, `:2595-2599`; `af:af-cli/src/review.rs:581-583`; `af:af-cli/src/verify.rs:30-35`, `:2812-2823`; `af:af-sandbox/src/lib.rs:12-14`(setsid, SIGTERM→5초→SIGKILL, subreaper) |
| agentFlow 복구 분류 | 모든 `blocked` 사유는 resume-closed(`continue`, `--approve`, git 조작 등으로 같은 run이 다시 나아간다)이거나 고정된 abort-only 목록에 속한다. 목록은 `attempt_cap`, `budget`, `ledger_corrupt`, `timeout` 등 13개와 조건부 `revision_cap`이고, 상태 셋(`git_missing`, `managed_unknown`, `runtime_replaced`)이 더 있다. 분류는 표시용이고 `next()`의 입력이 아니다 | — | `af:af-core/src/recovery.rs:1-65` |
| agentFlow 권한 | `abort`는 hook 사전 차단 예외인 lifecycle 동사가 아니다. 대신 "자기 run 중단" 권한(`OWN_ABORT`)을 갖는다. 링크된 체크아웃에서는 원장이 할당한 run만 중단할 수 있다 | — | `af:af-boundary/src/lib.rs:23-31`; `lifecycle.rs:2936-2938` |
| agentFlow 한계 | 호스트 세션(Claude Code, Codex)의 에이전트 프로세스는 agentFlow 소유가 아니므로 abort가 끄지 못한다. stop-gate는 끝난 run에서 세션 종료를 막지 않는다 | — | `af:af-cli/src/stopgate.rs:1-12` |
| t3code | 턴 단위 `interrupt`·`restart`·`steer`. `interruptAndAwaitTerminal`이 종료 신호를 기다린다. 살아 있는 프로바이더 세션이 없으면 "이미 멈춤"으로 보고 실패 처리하지 않는다(내구성 effect가 5번 재시도하지 않도록). 프로세스를 잃었을 때 다시 실행해도 안전한 effect와 프로세스에 묶인 effect를 나눠 재큐하거나 종결한다 | 백그라운드 작업 정지는 통합 시험이 따로 있다 | `t3:server/orchestration-v2/ProviderTurnControlService.ts:41`, `:98-105`, `:185-200`; `EffectOutbox.ts:142`, `:155`; `EffectWorker.ts:885-893`; `BackgroundWorkStop.integration.test.ts`, `ThreadStop.test.ts` |
| Codex | `turn/interrupt`(thread_id, turn_id). 활성 턴 id가 다르면 거절하고, 대상 턴이 완료되거나 중단될 때 응답한다. 시작 전 중단은 즉시 승인한다. 코어는 `Op::Interrupt`를 받아 `TurnAborted`(사유 포함)를 보낸다. **"백그라운드 터미널 프로세스는 끄지 않는다"**고 명시한다 | 셸 프로세스 수명은 별도다 | `cx:app-server-protocol/src/protocol/common.rs:1155`; `cx:app-server/src/request_processors/turn_processor.rs:1535-1575`; `cx:protocol/src/protocol.rs:735-741`, `:4711-4720` |

**설계 입력(사실만)**

- agentFlow의 중단은 "원장 한 줄 + 정리 단계들"이고 되돌릴 수 없다. CodeDen의 세션 Stop은 "DB 상태 + 프로세스 종료"이고 메시지 하나로 되돌릴 수 있다.
- 두 모델을 묶으면 CodeDen 쪽에 다음 세 가지가 필요하다. 지금 코드에는 없다.
  - af run이 끝났으면 그 워커 세션에 메시지를 보내지 않는 장치.
  - 러너가 다시 붙을 때 hello의 세션 목록과 DB를 대조하는 장치.
  - 러너가 강제 종료된 뒤 남은 프로세스를 정리하는 장치.
- Factory kill switch의 "backlog로 되돌림"은 보류다. 사용자가 말하는 "중단"이 취소인지 일시정지인지 설계에서 구분해야 한다.
