<!--
date: 2026-12-05
author: claude-fable-5-2 (설계 전용. 코드, 빌드, git 상태를 바꾸지 않았다. af 실행·모델·네트워크·gh 호출 없음. 로그인 파일을 읽지 않았다)
baselines: agentflow-desk 작업 트리 HEAD 2dc8c42f4 (작성 중 main이 bf281b7b9 → 1c2b7368e → 2dc8c42f4로 움직였다. 옛 TS는 삭제 전인 bf281b7b9에서 읽었다), agentFlow@7860e265 (코어, 읽기만)
method: 소스 읽기와 `git show bf281b7b9:<path>`. 실행해서 확인한 것은 없다
-->

# Rust 서버의 붙이기 루프 설계 (`af scope exec`로 워커 붙이기)

- 표기: 표시가 없는 사실은 이 문서를 쓰면서 파일을 열어 확인한 것이다. `[제안]`은 이 문서가 새로 정하는 것, `[미확인]`은 확인하지 못한 것이다.
- 접두 `af:`는 코어 저장소 `agentFlow@7860e265`의 `crates/af-cli/src/` 아래 경로다. `server:`는 `server-rs/crates/af-desk-server/src/`, `ts:`는 `bf281b7b9:app/apps/server/src/af/`다. 접두가 없으면 이 저장소의 경로다.
- "워커"는 run의 워크트리에서 도는 프로바이더 CLI 프로세스, "감독자"는 그 워커를 띄우고 지켜보는 `af scope exec` 프로세스다.

## 0. 결론

1. **필요하다.** 관리형이 아닌 `af start`는 원장만 쓰고 끝난다. 워커를 띄우는 코드가 없다(§1 E1). 누가 `af scope exec`나 `af work`를 부르기 전까지 카드는 `IDLE`이다. 실제 `af`로 돌려 본 기록은 없다 `[미확인: 실행하지 않음]`.
2. **`--managed`는 대안이 아니다.** 관리형 run도 밖에서 `af run-tasks`를 불러 줘야 하고(진행 루프), 그 루프도 Rust에 없다. Linux Landlock ABI 6 이상에서만 돈다.
3. **1차 출하는 A1+A2다(§5).** Desk가 시작하는 run에 `--host <이 호스트 id>`를 붙이고, 서버 안의 루프가 `IDLE`이고 호스트가 자기인 카드에 `af scope exec`로 워커를 하나 붙인다. 화면 연결 없이 헤드리스로 돈다.
4. **중단 절차는 바뀌지 않는다.** Desk는 워커를 직접 끝내지 않는다. `abort_model.rs`는 호스트의 붙이기를 이미 환경 동작으로 갖고 있어 새 속성이 필요 없다(§2.9).
5. **시험은 상태를 가진 가짜 `af`로 쓴다.** 지금의 가짜는 `status` 호출 횟수로 완료를 내므로 루프가 없어도 통과한다.
6. **사람이 정할 것이 6건이다(§6).** D1(`--host` 전달)과 D4(헤드리스 워커의 권한 방식)가 닫혀야 A2를 시작한다. 위임 origin이 코어 문법에 맞지 않는 인접 결함도 찾았다(§1 E9).

## 1. 근거

| # | 대상 | 확인한 것 | 위치 |
|---|---|---|---|
| E1 | 코어: `af start` | `start::run`은 요청 등록 → 계획 → 워크트리와 genesis 기록 → 보고서 출력으로 끝난다. 이 파일이 `scope`에서 부르는 것은 `read_abort_intent`, `needs_systemd_reexec`, `reexec_via_systemd`, `pin_run_scope`뿐이고, `Command::new`는 시험 코드에만 있다. `--managed`는 `run.created.managed_worker = true`만 적는다 | `af:start.rs:8165-8656`, `:6717`, `:7218-7221`, `:7814`, `:9487`, `:4936-4944` |
| E2 | 코어: 카드 상태 | `WORKING`은 "구성원이 있는 잎이 하나라도 있다"일 때뿐이고 그 밖의 살아 있는 run은 `IDLE`이다 | `af:board.rs:55-91`, `design/SPEC/CONTRACTS.md:696-697` |
| E3 | 코어: 워커 게이트 | 워커 게이트(`execute_gated`)를 부르는 곳은 `af scope exec`(`run_exec`)와 `af work`(`run_work`) 둘뿐이다 | `af:scope.rs:5505`, `:5564`, `:5584`, `:5686`, `:5746` |
| E4 | 코어: 관리형 | `af run-tasks`는 워커 잎 밖에서 불러야 하고, 거부 문구가 "데스크톱이면 진행 루프가 부른다"이다. board는 관리형·fan-out run의 다음 명령으로 `run-tasks --run … --provider …`를 낸다. 관리형 워커는 Landlock ABI 6 이상이 아니면 뜨지 않는다 | `af:managed.rs:3737`, `:3761`, `:879-881`, `af:project.rs:875-889`, `CONTRACTS.md:993-995` |
| E5 | 계약: 붙이기 루프 | `card_state == "IDLE"`이고 `host`가 이 데스크톱의 호스트 id인 카드에 `af scope exec`로 워커를 붙인다. 거부는 건너뛴다. 원본은 제어 원장이다 | `CONTRACTS.md:637-639`, `:1081` |
| E6 | 계약: 호스트 | 카드의 호스트는 가장 최근 `host.claimed.host`, 없으면 `start.requested.host`, 없으면 "없음(아무 데스크톱도 붙이지 않는다. 사람이 `afx work`로 붙인다)". 코어 구현도 같다. 호스트 id는 `<state>/host-id`이고 `af host id`가 낸다 | `CONTRACTS.md:849`, `:858`, `af:control.rs:258-263`, `af:host.rs:84`, `:147-151` |
| E7 | 옛 TS | 5초마다 한 바퀴. `af host id`로 자기 id를 얻고, 투영 DB에서 `IDLE`이고 호스트가 자기인 카드를 골라 러너에 `afScope`가 붙은 세션을 시작한다. 첫 입력은 고정 문장이다. `scope_refused`는 세션을 `stopped`로만 둔다. 10초 안에 끝나는 일이 3번 이어지면 5분 쉰다. `AFDESK_B_OFF=1`이면 쉬지 않는다 | `ts:attach-loop.ts:306`, `:581`, `:501`, `:801`, `:822`, `:340-343`, `:348`, `ts:runtime.ts:99-101` |
| E8 | Rust 서버 | `scope exec`, `"IDLE"`, `run-tasks`, `af host id` 호출부가 없다. `af start` 인자 조립에 `--host`와 `--exec-arg`가 없다. 위임은 `af start` 뒤 2초마다 `af status --board --run`만 읽는다. 호출기는 끝날 때까지 기다리는 형태뿐이고 `kill_on_drop(true)`다. `tools.lock.json`에서는 `af.path`만 읽는다 | `server:features/af_cli/cli.rs:624-760`, `:905-939`, `:1302-1348`, `server:features/af_cli/delegation.rs:26`, `:537`, `:691`, `:1183`, `:1221-1227` |
| E9 | Rust 서버: origin (인접 결함) | 위임은 origin을 `room:<room>:card:<card>`나 `bot:<bot>:conv:<conv>`로 만들어 그대로 `--origin`에 넣는다. 코어는 `:` 뒤에 영숫자·`_`·`-` 64자까지만 받는다. 카드 id나 대화 id가 있으면 실제 `af`는 `invalid_origin`(2)으로 거절한다. 그 사이의 정규화 코드는 찾지 못했다. 계약은 `bot:<stepId>`다 | `delegation.rs:591-620`, `cli.rs:686-693`, `af:control.rs:48-60`, `af:start.rs:5886-5894`, `CONTRACTS.md:1235` |
| E10 | 시험 | 가짜 `af`는 `status`가 불린 횟수로 `desired`를 `done`으로 바꾼다. `scope exec`를 모른다 | `server-rs/crates/af-desk-server/tests/s8_bundle_3/af_delegation_and_room_reply_target_e2e.rs:88`, `:218-240` |
| E11 | 모델 | F1 모델에 "host: 실행 요청을 냄(… 붙이기. 원장을 안 봐도 됨)", 호스트가 죽으면 감독자도 끝나는 변형(`die_with_host`), 공정성 "F4: 호스트가 워커 붙이기를 다시 시도", 살아 있는 run에 워커가 붙어 있어야 한다는 L2가 있다 | `design/model/src/bin/abort_model.rs:250-256`, `:390-401`, `:964-968`, `:1038-1042` |
| E12 | 감독자 | 0.5초마다 `abort.intent`를 본다. 부모가 죽으면 run lock 아래에서 자기 잎을 끝낸다. 신호를 받으면 자식을 2초 기다린 뒤 정리한다. 감독자는 시작할 때의 부모 pid를 기억한다 | `CONTRACTS.md:374-378`, `af:scope.rs:5506`, `:6924` |
| E13 | 기동 모드 | `boot-hold`는 `afRuntime.start()`(붙이기·대기열·진행 루프)를 막는다. Rust는 `StartupStep`으로 같은 구분을 하고, 위임 재개는 `Normal`에서만 한다 | `CONTRACTS.md:1271`, `server:boot_hold.rs:11-52`, `server:server.rs:411-420` |
| E14 | E-STOP | Desk 봇의 `estop`은 봇 도메인만 멈추고 진행 중인 코딩 run에 중단이나 취소 신호를 보내지 않는다. Rust는 `estop` 중에 새 위임 시작을 막는다 | `CONTRACTS.md:1250`, `delegation.rs:546-556` |

확인하지 못한 것:

- `[미확인]` 실제 `af`와 실제 프로바이더로 관리형이 아닌 run이 `IDLE`에 머무는지. 코드로는 그렇다(E1~E3). §4.3의 1단계가 비용 없이 확인한다.
- `[미확인]` 기본 조합 `core-stage1@1`에서 워커 한 턴이 `af continue`로 검증·리뷰 단계까지 미는지, 아니면 `waiting.kind == "controller"`에서 진행 루프를 기다리는지. §4.3의 2단계가 가른다.
- `[미확인]` `tools.lock.json`의 `providers.claude`·`providers.codex` 항목의 안쪽 모양(`af:tools.rs:549-551`에 키만 확인).
- `[미확인]` 등급 D(macOS)에서 감독자가 SIGKILL로 죽었을 때 워커가 어떻게 되는지. 그래서 설계는 감독자에 SIGKILL을 보내지 않는다(§2.6).
- `[미확인]` Rust의 one-shot 턴이 도구 승인 질문에 어떻게 답하는지(D4).

## 2. 설계 `[제안]`

### 2.1 위치와 소유

| 위치 | 내용 | 입출력 |
|---|---|---|
| `server:features/af_cli/cli.rs` (기존 호출기에 더한다) | `spawn_af_supervised()`: 실행 파일·상태 뿌리·환경 정리·`af-calls.jsonl` 기록은 기존 호출과 같고, 기한 없이 자식 핸들을 돌려준다. `scope_exec_argv(run, task, attempt, status_file, argv)` | 프로세스 |
| `server:features/af_cli/attach_plan.rs` (새 파일) | `plan_attach(board, host_id, local, now) -> Vec<AttachDecision>`. 순수 함수. 대상 선택, 건너뜀 사유, 되풀이 제한 | 없음 |
| `server:features/af_cli/attach.rs` (새 파일) | `AfAttachSupervisor`: 루프 태스크, 붙인 감독자 목록, 상태 조회 `attach_status()` | 호출기, 시계 |
| `server:boot_hold.rs` | `StartupStep::SpawnAfAttachLoop`. `BOOT_HOLD_ALLOWED_STARTUP_STEPS`에 넣지 않는다 | — |

- `af`를 실행하는 곳은 호출기 한 파일이라는 규칙(`design/SPEC/IMPLEMENTER-GUIDE.md:63`)을 지키려고 감독자 띄우기도 `cli.rs`에 둔다. 계약의 호출기 절에 `scopeExecArgv`가 이미 있고(`CONTRACTS.md:603`), 같은 절이 `af`를 띄우는 곳을 `server-rs` 하나로 모은다고 적는다(`:595`).
- 붙이기 루프는 계약이 이름을 적은 호스트 루프다(`CONTRACTS.md:1059`의 "붙이기·대기열·진행 루프"). 매 바퀴의 입력은 직전 호출의 결과가 아니라 board다. `af` 호출을 이어 붙이는 서비스가 아니다.
- **소유자는 하나씩이다.** "이 호스트에서 붙일지"는 `AfAttachSupervisor`만 정한다(서버 프로세스는 `<home>/desk.server.lock`으로 홈마다 하나다, `CONTRACTS.md:1258`). "run에 워커가 하나인지"는 코어 게이트의 4단계(`already_running`)가 정한다(`CONTRACTS.md:401`). 위임 폴러와 공장 루프는 워커를 띄우지 않는다.
- 서버 DB에 새 표나 열을 만들지 않는다. 루프의 기억(붙인 감독자, 되풀이 횟수)은 메모리에만 있다(`design/SPEC/M1.md:299`와 같다).

### 2.2 주기와 깨우기

- 5초마다 한 바퀴(옛 값, E7). 앞 바퀴가 끝나지 않았으면 건너뛴다.
- 바로 깨우는 경우 둘: Desk가 부른 `af start`가 0으로 끝났을 때, 붙인 감독자가 끝났을 때(1초 뒤).
- 한 바퀴: (1) 기동 모드가 `Normal`인지 본다(`server.rs:757`) → (2) `af status --all --board`를 읽는다(읽기 기한 10초. 최상위는 `projects`와 `global`이다, `af:board.rs:1504-1505`) → (3) `plan_attach` → (4) 결정마다 붙인다. board를 못 읽으면 아무것도 하지 않는다.
- Rust에는 투영기가 없어(`--all --board`를 읽는 곳은 `server:host_cli.rs:1131`뿐) 매 바퀴 board를 직접 읽는다. `--watch` 구독으로 바꾸는 것은 뒤로 미룬다.

### 2.3 호스트 id와 `--host`

- 뜰 때 `af host id`를 한 번 불러 메모리에 둔다. 실패하면 루프는 붙이지 않고 `attach_status().reason = "host_id_unavailable"`을 낸다.
- **Desk가 부르는 `af start`에 `--host <그 id>`를 붙인다**(D1). 지금은 붙이지 않으므로 카드의 호스트가 "없음"이고, 계약대로라면 루프를 옮겨도 아무 카드에도 붙이지 않는다(E6, E8). `--host`는 kit 능력 `afdesk/2`를 요구한다(`af:main.rs:1487-1491`).
- 이미 시작된 호스트 없는 카드는 사람이 "여기에 붙이기"(`af host claim --origin …`, `M1.md:341`)를 눌러야 붙는다. 루프가 대신 claim하지 않는다.

### 2.4 대상과 호출

대상은 `cards[]`에서 `card_state == "IDLE"`, `host == <자기 id>`, `run`이 있고, 그 run의 `worktree`가 있는 디렉터리인 것이다. 이미 붙인 감독자가 살아 있는 run은 뺀다. 쓰는 필드는 모두 안정 필드다(`CONTRACTS.md:1063`).

```
af scope exec --run <run> --role worker [--task <attempt.task>] --attempt <attempt.n>
              --status-file <home>/af-attach/<run>-<uuid>.json -- <프로바이더 경로> <인자…>
```

- 작업 디렉터리는 그 run의 워크트리다. `AF_HUMAN_SURFACE`를 붙이지 않는다(`CONTRACTS.md:608`). `attempt`는 `runs[].attempt`의 `{task, n}`이다(`af:board.rs:759`, `:1927`). 낡았으면 게이트가 `stale_attempt`로 거른다.
- 프로바이더는 `claude`와 `codex`뿐이다(`server:providers/claude.rs:822`, `codex.rs:185`의 `af_coding_delegation`). 그 밖이면 `af`를 부르지 않고 자체 거부 `unsupported`로 적는다(E7의 `:653`).
- 프로바이더 경로는 `tools.lock.json`의 것이다(`CONTRACTS.md:851`). 인자는 `start.requested.exec_args`(board의 `exec_args`)에 헤드리스 실행 인자와 첫 입력을 더한 것이고, 기존 `TurnLauncher`가 만든 `ProcessSpec`을 쓴다(`server:providers/mod.rs:501`, `:930`). 붙이기 모듈이 프로바이더 인자를 스스로 조립하지 않는다(D4).
- 첫 입력은 옛 문장 그대로다: "Resume work on the existing run in this worktree using the agent-flow entry skill. Start with `af status` and follow the current run's instructions."(E7). "continue"라는 말을 넣지 않는다(`M1.md:294`).
- 상태 파일에 `{"scope":"admitted",…}`가 오면 시작 시각을 적고, `{"scope":"refused","code":…}`가 오거나 그 전에 프로세스가 끝나면 §2.5로 간다.

### 2.5 거부와 종료

| 관측 | 처리 |
|---|---|
| `busy`(3) | 건너뜀. 다음 바퀴에 다시 본다 |
| `run_not_live`, `on_hold`, `already_running`, `attempt_cancelled`(2) | 건너뜀. 실패로 적지 않고 INBOX를 만들지 않고 되풀이 횟수에 넣지 않는다(`CONTRACTS.md:730-734`, `:966`, `M1.md:255`) |
| `stale_attempt`(2) | 건너뜀. 다음 바퀴가 board를 다시 읽는다 |
| `no_scope`(78) | 그 run에는 다시 붙이지 않는다(run이 바뀌거나 서버가 다시 뜰 때까지). 코어 문구가 "`af scope init` 뒤에 새로 시작하라"다(`af:scope.rs:5625`). `attach_status()`에 안내를 낸다 |
| 통과 뒤 워커 종료(코드 무관) | 실패가 아니다(`CONTRACTS.md:655`의 P3). 위임 상태를 `failed`로 바꾸지 않는다. 카드가 다시 `IDLE`이면 다음 바퀴가 붙인다 |
| 통과 뒤 10초 안에 끝남이 같은 카드에서 3번 이어짐 | 5분 동안 붙이지 않고 `attach_failed`(마지막 종료 코드와 표준 오류 끝)를 보인다. B 장치다. `AFDESK_B_OFF=1`이면 끈다(`M1.md:299`, E7) |
| 워커가 5번 이어서 끝났는데 `(attempt, waiting.kind, card_state)`가 그대로임 | 그 카드에 붙이기를 멈추고 `attach_stalled`를 보인다. 사람이 "다시 붙이기"로 푼다. 옛 TS에 없던 B 장치다(D6). 진전 없는 유료 턴이 끝없이 도는 것을 막는다 |

### 2.6 프로세스 감독과 세션 입출력

- 감독자는 **서버의 직접 자식**이다. 감독자가 부모 pid를 기억하고 부모가 죽으면 자기 잎을 정리하기 때문이다(E12).
- **붙이기 모듈은 SIGKILL을 보내지 않고, 워커나 그 프로세스 그룹에 신호를 보내지 않는다.** `kill_on_drop(false)`로 띄우고, 기존의 그룹 정리 함수(`server:providers/drivers.rs:1916`)를 쓰지 않는다. 워커는 코어의 잎 안에 있고, 정리는 감독자가 run lock 아래에서 한다(`CONTRACTS.md:375`). 표지가 있는 동안 감독자는 조정을 마치기 전에 끝나면 안 된다(`CONTRACTS.md:374`).
- 서버가 정상 종료할 때는 자기 자식인 감독자에게 SIGTERM을 보내고 5초까지 기다린 뒤 그냥 끝난다. 남은 감독자는 부모가 죽은 것을 보고 스스로 정리한다.
- 표준 입력은 닫고, 표준 출력과 오류는 `<home>/af-attach/logs/<run>-<n>.log`에 크기 상한을 두고 적는다. 비밀 가리기는 기존 `af-redact`를 지난다.
- **계약 §7.4(메시지, steer, interrupt, 도구 승인 응답)는 1차에 없다.** 1차의 워커는 화면에서 볼 수만 있고 말을 걸 수 없다. A4가 붙인 워커를 Desk 세션(`af_run`이 있는 세션)으로 잇고, 그때도 메시지는 `af`를 부르지 않는다(`CONTRACTS.md:643`). 턴마다 새 프로세스이므로 메시지로 시작한 턴도 같은 `scope_exec_argv`를 지난다.

### 2.7 죽음과 부팅 복구

- 루프는 디스크에 상태를 두지 않는다. 서버가 죽으면 감독자들이 1초 안에 알아채고 자기 잎을 끝낸다(E12). 카드는 `IDLE`로 돌아간다.
- 다시 뜨면(`Normal`): 호스트 id를 읽고, `<home>/af-attach/`의 옛 상태 파일을 지우고(자기 디렉터리만), 첫 바퀴가 board를 읽어 붙인다. 정리 중인 옛 감독자가 남아 있으면 게이트가 `already_running`을 내고 다음 바퀴가 다시 본다.
- 서버 DB를 지워도 같다. 대상의 원본은 board다(E5).
- **옛 TS와 다른 점:** 러너가 따로 살던 TS에서는 서버를 다시 띄워도 워커가 그대로였다(`M1.md:293`). Rust에서는 서버가 내려가면 그 턴이 끊긴다. 원장은 그대로이고 다음 워커가 `af status`에서 이어 간다(D2).

### 2.8 다른 루프와의 관계

| 상대 | 하는 일 | 겹침과 맞출 것 |
|---|---|---|
| 위임 폴러(`delegation.rs:1183`) | `af status --board --run`을 읽고 `desired == "done"`에서만 완료로 적는다 | 겹치지 않는다. 맞출 것은 둘: 시작 인자에 `--host`(D1), 워커 종료를 위임 실패로 적지 않는 것(P3). 폴러의 4시간 상한(`delegation.rs:29`)은 그대로다 |
| 부팅 재개(`delegation.rs:1050`) | 끝나지 않은 위임의 폴러를 다시 띄운다 | 순서 의존이 없다. 둘 다 `Normal`에서만 돈다 |
| 공장 루프(`design/SPEC/notes/dark-factory-rust-loop.md` §3.4, S6) | `af start --origin issue:<번호>` → board 관측 → `af publish` | 공장은 워커를 띄우지 않고 `--host`만 붙인다. 공장의 `worker{attached, reason}`(S1)은 `attach_status()`를 읽는다. 그 문서의 C3 "kill switch 뒤 새 `af` 호출 0건"은 공장 루프의 호출로 좁혀 적어야 한다(붙이기 루프의 board 읽기는 계속된다) |
| 사람의 `afx work` | 같은 게이트를 지난다 | 먼저 지난 쪽이 워커다. 루프는 `already_running`으로 건너뛴다 |
| 진행 루프(`M2.md:161`, Rust에 없음) | `waiting.kind == "controller"`인 run에 `waiting.argv`를 그대로 한 번 부른다 | 이 문서의 범위 밖이다. `--managed`·fan-out에는 반드시 필요하다(E4). A5로 둔다 |

진행 중인 "Phase 2A: af Delegation + Group Room" 작업이 맞출 접점은 `build_af_op_argv("start", …)`의 `host` 필드, origin 문자열(E9), 위임 e2e의 가짜 `af`(§4.1)다. `server-rs/crates/af-review-gate`는 건드리지 않는다.

### 2.9 정지 장치와 중단

- **기동 모드.** `Normal`에서만 돈다. `boot-hold`·`quarantine`·`adopting`에서는 붙이지 않는다(E13). 바퀴마다 현재 모드를 다시 본다.
- **코어의 보류·일시정지·취소.** 루프는 `IDLE`만 보므로 `PAUSED`·`ABORTING`·`CANCELLED`·`NEEDS_YOU`에는 붙이지 않는다. 검사를 꺼도 게이트가 거부한다(`CONTRACTS.md:399`, `:403`).
- **E-STOP과 공장 kill switch(D3).** 붙이기를 막는 판단을 `attach_suppressed(origin) -> Option<사유>` 한 곳에 둔다. `bot:`·`room:` origin 카드는 `desk_flags.estop`이 켜져 있으면(읽기 실패도), `issue:` origin 카드는 그 프로젝트나 전체의 공장 kill switch가 켜져 있으면 붙이지 않는다. 이미 도는 워커는 건드리지 않는다. 새 저장 상태는 없다. 계약 §26.3의 범위를 넓히는 것이므로 결정 전에는 넣지 않는다.
- **중단.** 길은 지금 그대로 `af abort` 하나다(화면의 취소, `delegation.rs:885-937`). 감독자가 0.5초 안에 표지를 보고 잎을 끝낸 뒤 조정한다. 루프가 할 일은 "아무것도 끝내지 않는 것"과 "다시 붙이지 않는 것"이다.
- **`abort_model.rs`.** 고치지 않는다. 호스트의 붙이기, 호스트 죽음에 따른 감독자 종료, 다시 시도의 공정성이 이미 있다(E11). 이 설계는 게이트를 지나는 `af scope exec`만 부르고 끝내는 길을 더하지 않는다. 오히려 지금의 Rust 서버가 모델의 가정 F4를 채우지 못하고 있다. **다음 가운데 하나를 하려면 코드보다 모델을 먼저 고친다:** Desk가 워커나 잎에 직접 신호를 보낸다, 서버가 죽어도 워커가 살아남게 한다(별도 러너), 게이트 밖에서 워크트리에 프로세스를 띄운다.

### 2.10 부류와 삭제 조건

- 루프 본체는 계약이 정한 호스트 역할이고 코어 상태 기계에 얽히지 않는 단일 경계(`attach*.rs`와 호출기 함수 둘)다. 코어가 스스로 워커를 띄우게 되면(§3의 다) 통째로 지운다.
- 되풀이 제한 10초·3번·5분과 정체 상한 5번은 B다. 호스트 설정에만 두고 `AFDESK_B_OFF=1`로 끈다(`IMPLEMENTER-GUIDE.md:69`). B를 다 꺼도 §4.2의 T1~T12가 통과해야 한다.

## 3. 대안 비교

| 안 | 영향 범위 | 장점 | 단점 | 근거 |
|---|---|---|---|---|
| 가. 붙이기 루프를 Rust로 옮긴다 **(추천)** | `server:features/af_cli` 파일 셋, `boot_hold.rs`, 시험. 코어·계약 본문 변경 없음(§6의 문구 보완만) | 계약 §7.3 그대로다. macOS에서도 돈다. 중단 모델이 그대로다 | 헤드리스 1차에는 세션 입출력이 없다. 서버 재기동 때 턴이 끊긴다 | E5, E7, E11, E12 |
| 나. `--managed`만 허용한다 | 위임 기본값, 호스트 요건 | 코어의 격리(Landlock)를 얻는다 | 혼자서는 돌지 않는다: `af run-tasks`를 부를 진행 루프가 필요하고 그것도 없다. Linux Landlock ABI 6 이상만 된다. 이 개발 기계(Darwin)에서는 안 된다 | E4, `CONTRACTS.md:186` |
| 다. 코어가 스스로 돈다(`af start`가 워커까지 띄우는 동사를 코어에 더한다) | agentFlow, `CONTRACTS.md` §3.4·§4.5·§7.3, `abort_model.rs`(감독자의 부모가 누구인지) | 터미널과 앱이 같은 길을 쓴다. Desk 루프를 지울 수 있다 | 코어와 모델을 먼저 고쳐야 한다. 세션 입출력(§7.4)을 Desk가 잡을 통로가 없어진다. 저장소 둘에 걸친다 | E1, E11 |
| 라. 사람이 터미널에서 `afx work`로 붙인다(지금 상태) | 없음 | 코드 변경 없음 | 봇·룸 위임의 "완료 회신"이 사람 손 없이는 오지 않는다. 공장은 무인으로 못 돈다 | E6, `docs/adr/0025-room-reply-target-and-af-delegation.md:58` |
| 마. Desk 세션 러너가 게이트 없이 워크트리에서 프로바이더를 띄운다 | `session_runner.rs` | 세션 입출력이 바로 된다 | 워커가 잎 밖에 있어 카드가 `WORKING`이 되지 않고 `af abort`가 끝낼 수 없다. 계약 위반이다 | E2, E3, `M1.md:254` |

추천은 **가**다. 나는 가를 대신하지 못하고 A5(진행 루프)와 함께 뒤에 얹는 것이다. 다는 장기적으로 가를 지우는 길이므로 §2.10의 삭제 조건으로만 적는다. 라는 A2가 끝날 때까지의 임시 상태이고, 마는 버린다.

## 4. 시험

### 4.1 상태를 가진 가짜 `af`

`server-rs/crates/af-desk-server/tests/fixtures/fake_af_stateful.sh`와 가짜 프로바이더 스크립트. 상태는 시험마다의 임시 디렉터리에 둔다. 모델을 부르지 않는다.

| 호출 | 가짜의 동작 |
|---|---|
| `host id` | 고정 uuid |
| `start … --request-id R --origin O [--host H]` | origin 문법이 코어와 다르면 2(`invalid_origin`). run 파일을 만든다: `desired=live`, `host=H 또는 없음`, `attempt={task:"t1", n:1}`, `turns=0` |
| `status --all --board`, `status --board --run` | 상태에서 board를 만든다. lock 디렉터리가 있으면 `WORKING`, 없고 살아 있으면 `IDLE`, `desired=done`이면 `READY_TO_MERGE` |
| `scope exec … --status-file F -- argv…` | 살아 있지 않으면 `refused`를 쓰고 2. `mkdir`로 lock을 잡지 못하면 `already_running`. 잡으면 `admitted`를 쓰고 `argv`를 실행한다. 끝나면 `turns`를 올리고, 정한 턴 수에 닿으면 `desired=done`을 적고 lock을 지운다. TERM을 받으면 받은 것을 기록하고 정리한 뒤 끝난다. 받은 `argv`와 환경(`AF_HUMAN_SURFACE`)을 기록한다 |
| `abort --run` | `desired=aborted`. 도는 `scope exec`는 표지 파일을 보고 스스로 끝난다 |
| 시험 손잡이 | 다음 `scope exec`의 거부 코드, 워커 수명, 완료까지의 턴 수 |

`IDLE → 붙이기 → WORKING → (턴 종료) → IDLE → … → done`이 `scope exec` 호출로만 진행한다. **루프를 끄면 `turns`가 0에 머물고 `desired`가 `done`이 되지 않는다.**

### 4.2 시나리오

파일은 `tests/af_attach_loop_e2e.rs`. 루프는 시험에서 `tick_once()`와 가짜 시계로 민다.

| # | 시험 | 보는 것 | 끄면 실패하는 장치 |
|---|---|---|---|
| T1 | `attach_idle_and_hosted_here` | 호스트가 자기인 `IDLE` 카드에 `scope exec` 한 번 | 루프 |
| T2 | `attach_skips_no_host_and_other_host` | 호스트가 없거나 다르면 0번 | 호스트 비교 |
| T3 | `attach_refusals_are_skips` | `run_not_live`·`on_hold`·`already_running`·`busy`에서 위임 상태가 그대로이고 INBOX가 0건이며 `busy`는 다음 바퀴에 다시 부른다 | 거부 처리 |
| T4 | `attach_no_scope_reported_once` | 78 뒤 같은 run에 다시 부르지 않고 `attach_status()`에 안내가 있다 | `no_scope` 처리 |
| T5 | `attach_worker_exit_is_not_failure` | 워커가 0이 아닌 코드로 끝나도 위임이 `failed`가 아니고 다음 바퀴가 붙인다 | P3 처리 |
| T6 | `attach_delegation_done_only_via_attach` | 위임 → 두 턴 → `DONE_VERIFIED`. **같은 시나리오를 루프 없이 돌린 쌍둥이 시험**이 `turns == 0`, 상태 `running`임을 확인한다 | 루프 전체 |
| T7 | `attach_start_passes_host` | `af start` 인자에 `--host <id>`가 있다 | D1의 변경 |
| T8 | `attach_survives_db_wipe_and_restart` | 서버 DB를 지우고 다시 띄워도 같은 카드에 붙인다 | 원본이 board인 것 |
| T9 | `attach_blocked_in_boot_hold_and_quarantine` | 두 모드에서 `scope exec` 0번 | `StartupStep` |
| T10 | `attach_shutdown_terms_supervisor_only` | 종료 때 감독자가 TERM을 받고, 워커 pid는 Desk로부터 신호를 받지 않는다(가짜 워커가 받은 신호를 기록한다) | §2.6의 규칙 |
| T11 | `attach_abort_goes_through_af` | `WORKING` 중 취소 → `af abort` 한 번, 그 뒤 다시 붙이지 않는다 | 중단의 길 |
| T12 | `attach_no_human_marker_and_first_input` | `host id`·`status`·`scope exec`에 `AF_HUMAN_SURFACE`가 없고, 워커의 첫 입력에 "continue"가 없으며 `exec_args`가 그대로 간다 | 호출기 규칙 |
| T13 | `attach_fast_exit_backs_off` | 10초 안 종료 3번 뒤 5분 안에 네 번째가 없고 `attach_failed`가 보인다. `AFDESK_B_OFF=1`이면 네 번째가 있다 | 되풀이 제한 |
| T14 | `attach_stalled_after_five` | 진전 없는 5턴 뒤 멈추고 `attach_stalled` | 정체 상한(D6) |
| T15 | `attach_suppressed_by_estop_and_kill_switch` | D3이 승인됐을 때만 쓴다 | 억제 판단 |

순수 함수 시험은 `attach_plan.rs`에 둔다: 같은 board에 같은 결정, 결정 순서의 안정성, 표의 건너뜀 사유.

### 4.3 사람 측정 (선택, 수락 조건 아님)

A2의 수락은 §4.1의 상태를 가진 가짜 `af`와 가짜 프로바이더로 도는 §4.2 시험만으로 한다(비용 0). 아래는 유료 프로바이더 턴이 드는 확인이라 시험과 수락에 넣지 않는다. 실제 프로바이더 확인을 사람이 터미널에서 한 번 하고 시험·CI에서 빼는 선례는 `af-review-parallel-subscription-aware.md`의 H9다.

준비: 연습용 저장소, `af doctor`가 범위 등급을 낸다(이 기계는 등급 D, 없으면 `af scope init`), 프로바이더 로그인은 사람이 해 둔 상태.

1. **비용 0.** `af start --request-id $(uuidgen | tr A-Z a-z) --origin card:livecheck1 --host $(af host id) --composition core-stage1@1 "README에 한 줄을 더한다"` 뒤 2분 동안 `af status --board --run <run>`을 세 번 본다. 기대: `card_state`가 내내 `IDLE`이고 `scope.leaves`가 비어 있다. 모델 호출이 없다. 이것이 E1의 실행 확인이다.
2. **유료.** 같은 run에 `af work --run <run>`으로 사람이 붙이거나(A2 전), A2를 켠 Desk로 붙인다. 기대: `WORKING` → 턴이 끝나면 `IDLE` 또는 `NEEDS_YOU` → 끝에 `desired == "done"`. `waiting.kind == "controller"`에서 멈추면 A5가 1차 출하에 들어와야 한다. 비용은 프로바이더 턴 1회 이상이고 금액은 `[미확인]`이다. 작은 작업으로 한다.
3. 끝나면 `af abort --run <run>`(끝나지 않았을 때)과 워크트리 정리를 한다. 1·2의 출력은 사람이 측정했을 때만 A2의 PR에 참고로 붙인다. 없어도 A2의 수락에는 영향이 없다.

## 5. 슬라이스

이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나다. 모든 PR은 커밋 전에 `sh tools/lint-diff.sh --staged`가 0 위반이어야 한다. 아래 `cargo test`에는 `--manifest-path server-rs/Cargo.toml`이 붙는다.

| # | 내용 | 사용자가 얻는 것 | 수락 명령 | 의존 |
|---|---|---|---|---|
| A1 | 호출기의 `spawn_af_supervised`·`scope_exec_argv`, `af host id` 읽기, `af start`에 `--host`, 상태를 가진 가짜 `af`, origin을 코어 문법에 맞춤(E9) | 실제 `af`가 위임의 `start`를 거절하지 않는다. 카드에 호스트가 찍힌다 | `cargo test -p af-desk-server --test af_attach_loop_e2e invoker_` (T7, 가짜 `af` 자체 시험), `cargo test -p af-desk-server features::af_cli::cli` | D1. E9의 origin 형식은 Phase 2A 작업과 맞춘다 |
| A2 | `attach_plan.rs`, `attach.rs`, `StartupStep::SpawnAfAttachLoop`, 헤드리스 워커, 거부·P3·부팅·종료 | **봇·룸 위임이 사람 손 없이 `run.done`까지 간다** | `cargo test -p af-desk-server --test af_attach_loop_e2e attach_` (T1~T6, T8~T12. 상태를 가진 가짜 `af`와 가짜 프로바이더, §4.1, 비용 0). §4.3은 사람 측정(선택)이고 수락 조건이 아니다 | A1, D2, D4, D5 |
| — | **여기까지가 1차 출하다** | | | |
| A3 | 되풀이 제한, 정체 상한, `attach_failed`·`attach_stalled`의 INBOX 표시, `attach_status()`를 `GET /api/af/state`에 싣기. 계약과 하위 슬라이스 A3a~A3g는 `af-attach-a3-contracts.md` §8을 따른다 | 왜 안 붙는지 화면에서 안다 | `cargo test -p af-desk-server --test af_attach_loop_e2e backoff_` (T13, T14) | A2, D6 |
| A4 | 붙인 워커를 Desk 세션으로 잇기(§7.4: 보기, 메시지, interrupt, 도구 승인) | 붙은 워커에 말을 걸 수 있다 | `cargo test -p af-desk-server --test af_attach_loop_e2e session_` `[제안: 시험 목록은 그때 정한다]` | A2 |
| A5 | 진행 루프: `waiting.kind == "controller"`에 `waiting.argv`를 그대로 한 번(`continue`, `run-tasks`만) | `--managed`와 fan-out 조합이 돈다 | `cargo test -p af-desk-server --test af_progress_loop_e2e` | A2. §4.3의 2단계가 멈추면 1차 출하 안으로 당긴다 |
| A6 | `attach_suppressed`(E-STOP, 공장 kill switch) | 멈추면 새 워커가 붙지 않는다 | T15 | A2, D3 |

기대는 것:

- **봇·룸 위임(ADR-0025, Phase 2A):** A1과 A2. 그 전까지 위임은 실제 `af`에서 `start` 거절(E9) 또는 `IDLE` 정지로 끝난다.
- **공장 S6(빌드):** A2. 공장 문서의 H4는 길 (나)로 닫힌다. S1의 "작업자 미연결"은 A3의 `attach_status()`를 읽고, S8의 kill switch는 A6을 쓴다.

## 6. 계약 변경과 사람의 결정

각각 하려던 것, 막는 것, 길을 적는다(`AGENTS.md` 3·4항).

**D1. Desk가 시작하는 run에 `--host`를 붙인다.**
- 막는 것: 위임의 호출 형태가 계약에 인자까지 적혀 있고 `--host`가 없다(`CONTRACTS.md:1235`). 호스트가 없으면 아무 데스크톱도 붙이지 않는다(`:849`).
- 길: (가) `:1235`에 `--host <호스트 id>`를 더한다(추천. 루프가 켜져 있든 아니든 붙인다). (나) 루프가 켜진 서버만 붙인다(꺼진 서버가 시작한 카드는 사람이 claim해야 한다). (다) 붙이지 않고 카드마다 사람이 "여기에 붙이기"를 누른다(무인 위임이 안 된다).

**D2. 서버를 다시 띄우면 도는 워커가 끊긴다.**
- 막는 것: 옛 시험 `does not touch live worker`(`M1.md:293`)는 러너가 따로 사는 구조를 전제한다.
- 길: (가) 1차는 받아들이고 그 시험 줄을 "다시 뜬 뒤 같은 카드에 다시 붙인다"로 고친다(추천). (나) 별도 러너 프로세스를 먼저 만든다(모델의 `die_with_host` 변형을 먼저 돌린다).

**D3. E-STOP과 공장 kill switch가 붙이기를 막는가.**
- 막는 것: `estop`은 봇 도메인만 멈춘다고 적혀 있다(`CONTRACTS.md:1250`). 멈춘 사이에 유료 워커가 새로 붙는 것은 사용자의 기대와 다를 수 있다.
- 길: (가) origin별 억제(§2.9. 추천. 이미 도는 워커와 사람이 시작한 카드는 그대로다). §26.3에 한 줄을 더한다. (나) 계약 그대로 붙이기는 `estop`을 보지 않고, 코딩을 멈추려면 `af hold`를 쓴다. (다) 모든 카드에 억제한다.

**D4. 헤드리스 워커의 실행 인자와 권한 방식.**
- 막는 것: 계약은 워커의 실행 인자를 `<경로> <exec_args…>`라고 한다(`:851`). 헤드리스로 띄우려면 전송 인자와 첫 입력이 더 붙는다. 옛 기본 자율 수준은 `supervised`였고(`ts:attach-loop.ts:740`) 도구 승인 질문에 답할 통로가 1차에는 없다.
- 길: (가) 1차는 `exec_args`가 비대화형 권한 방식을 정한 카드만 붙이고 나머지는 자체 거부 `needs_interactive_session`으로 보인다(추천). (나) A4(세션 연결)를 A2보다 먼저 한다. (다) 워크트리 안 자동 승인을 기본으로 한다(자율 범위가 넓어진다). 어느 길이든 "전송 인자는 `exec_args` 규칙의 밖"이라는 한 줄을 §15.2에 더한다.

**D5. 수동 라이브 확인(§4.3)을 누가 언제 하는가.** 2단계는 유료다. 사람이 하고 출력을 A2의 PR에 붙인다(`IMPLEMENTER-GUIDE.md:65`). 1단계만 먼저 하면 이 문서의 `[미확인]` 첫 줄이 닫힌다.

**D6. 정체 상한(진전 없는 5턴)을 넣는가.** 옛 TS에 없던 B 장치다. 길: (가) 넣는다(추천. 기본 5, 호스트 설정). (나) 되풀이 제한만 둔다(10초 넘게 돌고 진전 없이 끝나는 워커는 계속 다시 붙는다).

문구 보완(새 결정은 아니지만 계약 파일을 고치므로 A2 전에 승인을 받는다):

- `CONTRACTS.md:639`의 "러너가"를 "호스트(서버 또는 러너)가"로. `:603`의 `scopeExecArgv` 옆에 감독자를 띄우는 호출(`spawn_af_supervised`)이 기한 없이 도는 예외임을 한 줄로.
- `design/SPEC/notes/dark-factory-rust-loop.md`의 H4와 R1에 이 문서를 가리키는 줄, C3의 범위를 공장 루프의 호출로.
- `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`에 §2.10의 삭제 조건.

## 7. 결정 기록 (2026-12-05, 사용자)

사용자는 §6의 권장안대로 진행하라고 지시했다.

| # | 결정 |
|---|---|
| D1 | (가) `CONTRACTS.md:1235`의 위임 호출에 `--host <호스트 id>`를 더한다. 루프가 켜져 있든 아니든 Desk가 시작하는 run에 붙인다 |
| D2 | (가) 1차는 서버 재시작 시 워커가 끊기는 것을 받아들이고, `M1.md:293`의 시험 줄을 "다시 뜬 뒤 같은 카드에 다시 붙인다"로 고친다 |
| D3 | (가) origin별 억제(§2.9). `bot:`·`room:`은 E-STOP, `issue:`는 공장 kill switch를 본다. 이미 도는 워커와 사람이 시작한 카드는 그대로다. §26.3에 한 줄을 더한다 |
| D4 | (가) 1차는 `exec_args`가 비대화형 권한 방식을 정한 카드만 붙이고, 나머지는 `needs_interactive_session`으로 보인다. "전송 인자는 `exec_args` 규칙의 밖"을 §15.2에 더한다 |
| D5 | 수동 라이브 확인(§4.3)은 사람이 하고 출력을 A2의 PR에 붙인다 |
| D6 | (가) 정체 상한을 넣는다. 기본 5턴, 호스트 설정 |
