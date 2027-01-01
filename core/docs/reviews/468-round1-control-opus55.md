## 1. 핵심 판정

- §2와 부록 D는 runner의 lease·stale 검사·journal·복구를 하나로 묶어 설명합니다. 실제로 이 기능들이 지키는 범위는 짧게 끝나는 CLI 한 번이 쥔 phase cursor뿐입니다. 작업자 생존 확인·timer·poll은 runner에 없습니다. 반대로 `team`, attempt CAS, cleanup journal, 쓰기 범위를 가둔 provider 실행은 이미 있는데 이슈에서 빠졌습니다.
- 현재 binding 모델에서는 hook이 붙은 host 세션이 부모 제어기가 될 수 없습니다. 따라서 "제어기는 host 밖 프로세스, 작업자는 session id가 따로 있는 headless 프로세스"는 강제되는 결론입니다. 이슈는 이것을 선호하는 방향 정도로만 적었습니다.
- M1과 M2의 순서가 뒤집혀 있습니다. 복구 단위를 정하려면 CLI 사실이 먼저 필요합니다. §11 완료 기준 다수는 "명시·기록·설명"이라 문서만 쓰면 통과하므로 반증할 수 없습니다.

## 2. Findings

| # | sev | 위치 | 이슈의 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|---|
| 1 | critical | §2 상태 전이 행, 부록 D 1행 | runner에 lease·stale·journal·복구가 있으니 평가 없이 중복 구현하지 않는다 | lease는 비차단 `flock`이고 TTL·heartbeat가 없습니다(`worktree_isolation.py:571-603`). 잡는 구간도 lifecycle과 transition뿐입니다(`runner.py:510,563,1399,1625`). stale은 artifact mtime < `phase_entered_at` 비교입니다(`runner.py:2753-2766`). journal에는 phase 전이만 남고(`runner.py:1498-1519`), 복구는 마지막 전이를 마무리하는 것뿐입니다(`runner.py:1615-1682`). host가 작업하는 동안 runner는 이미 종료돼 있습니다(`hosted.py:229-230`, `runner.py:842-856`). | M1 비교표를 cursor 내구성(있음) / 작업자 생명주기(없음) / 대기·timer(없음)로 나눕니다. Temporal과 실제로 겹치는 칸은 첫 번째뿐임을 명시합니다. |
| 2 | critical | §5 목표 구조, 부록 D 1행 | 제어기가 준비된 작업을 배정하고 조회한다 | 지금 제어 루프를 움직이는 것은 host LLM이 `continue`를 다시 부르는 pull 방식뿐입니다(`runner.py:842-856`). headless 작업자를 poll할 장수 프로세스가 없습니다. 사용자가 채팅을 닫으면 DAG 전체가 멈춥니다. | M1의 첫 결정 항목으로 둡니다. 루프를 소유할 프로세스(로컬 daemon / Temporal worker / host 루프)와, 그 프로세스가 죽었을 때 재기동할 주체를 정합니다. |
| 3 | critical | §5 "부모 세션이 여러 workspace를 번갈아 주장하지 않게" | 피해야 할 구조(선호) | 이미 불가능합니다. 근거: (1) session당 binding은 하나이고 재결합을 거부합니다(`host_write_boundary.py:592-596`). (2) worktree selector가 붙은 첫 status/continue가 binding을 만듭니다(`:520-626`). (3) bound 세션은 run/start를 거부합니다(`:735-739`). (4) linked worktree 안에서 다른 `--worktree`나 `--run-dir`을 지정하면 거부합니다(`cli.py:2715-2783`). (5) 면제 목록은 테스트로 고정돼 있습니다(`tests/test_host_write_boundary.py:2284-2297`). unbound 세션은 lifecycle 명령을 검사 없이 통과하지만(`host_write_boundary.py:654-655`) 첫 호출로 그 child에 고정됩니다. | "부모 제어기는 hook 대상인 host 세션이 아니다"를 계약으로 적습니다. 새 `dispatch`·`collect` 명령을 `_LIFECYCLE_COMMANDS`에 넣지 않는다는 회귀 테스트를 추가합니다. |
| 4 | high | §10 "부모/자식이 같은 session id" | 깨뜨려 볼 시나리오 | 이미 확정된 사실입니다. Claude subagent의 tool hook은 메인 `session_id`에 `agent_id`를 더해 보냅니다([hooks.md:255,741-746](https://code.claude.com/docs/en/hooks.md)). 경계는 `sha256(session_id)`만 키로 씁니다(`host_write_boundary.py:2728-2731`). `agent_id` 처리는 grep 0건입니다. | 시나리오가 아니라 계약으로 둡니다. 격리 작업자 = 고유 session id를 가진 별도 OS 프로세스입니다. in-session subagent는 읽기 전용 조사에만 씁니다(`hosted.py:198-205`와 일치). |
| 5 | high | §5 "연결 확인 후 running", M2 | 두 CLI의 start/poll/resume/cancel/collect 차이를 측정한다 | 중요한 측정 축이 빠졌습니다. (a) Claude는 `--session-id <uuid>`로 id를 미리 지정할 수 있습니다(로컬 `claude --help`, 2.1.310). Codex `exec`에는 그런 옵션이 없고, 실행 후 `--json`의 `thread.started`로만 얻습니다([codex#15538](https://github.com/openai/codex/issues/15538) transcript). (b) binding은 PostToolUse에서 성공한 status 출력을 관측할 때만 생깁니다(`host_write_boundary.py:520-626`). 제어기가 미리 binding하려면 새 권한 경로가 필요합니다. (c) 연결 전 구간: unbound 세션은 active worktree에 쓰지 못합니다(`:896-904`). 하지만 동적 경로로 쓰는 것은 사전 차단되지 않고, unbound 세션에는 tripwire도 없습니다(`worktree-tripwire.py:65`). | M2 필수 항목: id를 미리 확보할 수 있는지, 첫 tool 호출 전에 binding할 수 있는지, headless에서 hook이 실행되는지(Codex `--dangerously-bypass-hook-trust`가 있다는 것은 hook trust 상태에 따라 달라진다는 뜻), resume 후 …
| 6 | high | §2 병렬 리뷰 행 | reviewer 병렬과 구현 작업자 병렬을 구분한다 | 방향은 맞지만 기존 패턴을 재사용할 수 없다는 근거가 빠졌습니다. reviewer 실행은 Codex `--ephemeral`, Claude `--safe-mode`·`--no-session-persistence`입니다(`multi_review.py:299,316-319`). 그래서 resume이 불가능하고 Claude hook도 꺼집니다(safe-mode 도움말). stdin은 DEVNULL이고, pgid는 메모리에만 있으며(`subprocess_pool.py:69-105,148-157`), 기본 timeout은 600s입니다(`multi_review.py:469`). 반면 구현 증거는 hook이 쓰는 `.agent-flow/commands-run.jsonl`이고(`record-command-run.py:1-37`), gate가 이를 읽습니다(`command_evidence.py:126-163`). | worker 계약에 "hook 활성 + session 영속"을 필수 조건으로 넣습니다. M2·M3에서 명령 기록부터 gate 판정까지 증거 경로를 끝까지 확인합니다. |
| 7 | high | §5 "종료 코드를 못 받으면 추측하지 않는다" | unknown 상태를 정의한다 | 기존 경로는 이미 추측합니다. `run_provider`는 미완료 시 `exit_code=None`, `failed=True`로 처리합니다(`providers/subprocess.py:399-402`). `team run-next`는 이를 그대로 `fail_task`로 넘깁니다(`cli.py:2177-2183`). `TaskStatus`에는 unknown이 없습니다(`team.py:17`). | unknown이면 workspace HEAD·diff와 transcript 마지막 이벤트를 대조한 뒤에야 failed/succeeded로 판정합니다. team 경로는 같은 계약으로 옮기거나 삭제합니다. |
| 8 | critical | §5 "timeout 뒤 이전 프로세스", §10 | 처리해야 한다 | 단일 writer를 보장하는 fencing이 없습니다. (1) 한 run에 여러 세션이 binding될 수 있습니다. 유효 조건이 "run active + checkout 일치"뿐입니다(`host_write_boundary.py:1384-1449`). `run_session_bindings`는 진단용입니다(`:2878-2901`). (2) provider 자식은 `start_new_session=True`라 runner가 죽어도 살아남고, pgid는 영속되지 않습니다(`subprocess_pool.py:69-105,154`). (3) 증거는 cwd와 시간으로만 거릅니다(`command_evidence.py:126-163`). 그래서 고아 writer가 늦게 돌린 테스트가 새 attempt의 증거로 인정됩니다. | attempt마다 새 workspace를 쓰거나, hook이 generation token을 검사합니다. pgid와 시작 시각은 attempt ledger에 영속합니다. 증거에 attempt id를 붙이고, 새 attempt가 시작되면 이전 binding을 폐기합니다. |
| 9 | high | §5 계획·실행 계약, AGENTS.md "runner가 권위" | 제어기가 계획을 검증하고 버전을 기록한다 | 제어 상태가 작업자의 쓰기 범위 안에 있습니다. `SessionScope.owns`는 자기 `runtime_root`를 포함합니다(`host_write_boundary.py:421-424`). runner 스스로 journal을 phase agent가 쓴다고 적어 둡니다(`runner.py:1524-1525`). child의 `meta.json`을 근거로 합류하면 위조된 완료를 받아들일 수 있습니다. | plan revision과 attempt ledger는 작업자 scope 밖에 두고 digest로 pin합니다(`workflow_pin.py:28-56` 방식). child 완료는 runner가 다시 계산한 terminal status만 인정합니다(`RUNNER_OWNED_PHASES` 원칙, `runner.py:222-227`). |
| 10 | high | §5 제어기 후보, 부록 D 2행 | Temporal + "Agent Flow 검증 로직" | 검증 로직은 따로 떼어 쓸 수 있는 라이브러리가 아닙니다. stale·marker·architecture·승인·전이 커밋이 한 루프에 섞여 있습니다(`runner.py:629-945`). 판정 과정이 파일·git I/O를 하므로 Temporal workflow 코드가 될 수 없고 전부 Activity가 됩니다. Temporal 제한도 맞지 않습니다: history 51,200 events/50MB([limits](https://docs.temporal.io/workflow-execution/limits)), payload 2MB·transaction 4MB([cloud limits](https://docs.temporal.io/cloud/limits)). provider 출력 상한은 8MB입니다(`providers/subprocess.py:36`). Activity는 heartbeat를 보내야 취소를 받습니다([docs](https://docs.temporal.io/activity-execution)). | 권위를 층으로 나눕니다. plan·DAG·attempt·timer는 제어기가 갖고, phase route는 runner만 씁니다(불변식 유지). Activity 결과는 참조로만 넘깁니다. |
| 11 | high | §5 "merge 권한을 새로 만들지 않는다", M5 | 통합 공간에서 순차 반영한다 | 통합 대상이 profile 전역 `pr.target_branch`입니다(`runner.py:2855-2876`). 그래서 child run의 `integration_proof`(`worktrees.py:84-90,1984-2076`)는 parent branch로의 통합을 증명하지 못하고 `cleanup_pending`에 고착됩니다. leader는 run이 active인 동안 모든 세션에 닫혀 있으므로(`host_write_boundary.py:1452-1470,896-904`) 통합 공간이 될 수 없습니다. | run별 integration target을 plan에서 pin합니다. 통합 공간은 전용 integration run/worktree로 둡니다. |
| 12 | high | M5·M6, 자식 workflow | (누락) | 사람이 답해야 하는 게이트가 있습니다. `pause_after`(`default.yaml:166,678`, `full-feature.yaml:18,76,815`), SPEC 변경 확인, phase 승인은 현재 채팅의 사용자 응답이 필요합니다(`SKILL.md` SPEC Change Confirmation·Behavior). headless child는 여기서 교착합니다. | 계획 검증기가 child에 사람 게이트가 있는 workflow를 금지하거나, 승인 요청을 parent 채널로 올리는 계약을 둡니다. |
| 13 | medium | M4 | 두 독립 작업 동시 실행을 검증한다 | 이미 동작하는 경로(세션 분리 + worktree별 state root, `cli.py:950-971`)의 baseline이 없습니다. binding 비용은 active run 수에 비례하며, 3 run에서 10.7~11.6s로 제한 8s를 넘긴 실측이 코드 주석에 있습니다(`host_write_boundary.py:554-556`). PreToolUse마다 checkout survey를 합니다(`:629-640`). | M4를 "현행 경로 baseline + N=2/4/8 hook 지연 측정 + 합격선"으로 정의합니다. |
| 14 | medium | §5 실행 식별 | 경로·표시명만 권위로 쓰지 않는다 | run_id는 초 단위 시각에 state root 안 suffix를 붙인 값입니다(`artifact.py:411-414`). fan-out 때 worktree끼리 충돌합니다. active run이 여럿이면 조용히 최신 것을 고릅니다(`artifact.py:315-327`). attempt는 벽시계 `phase_entered_at`(`runner.py:1774-1793`)과 mtime 비교에 기대므로, 컨테이너나 VM 공간에서는 깨집니다. | 키는 UUID + registration identity, attempt는 단조 증가 generation, stale 판정은 내용 digest로 합니다. |
| 15 | medium | §10 누락 | — | bound worker는 자기 run을 abort할 특권이 있습니다(`host_write_boundary.py:799-824`). child가 일방적으로 종료하면 합류 쪽은 "사라진 child"와 "aborted"를 구별해야 합니다. | 부모 아래 run에서도 이 특권을 유지할지와, terminal 상태 분류를 정책으로 정합니다. |
| 16 | high | §9 순서 | M0→M1→M2→… | M1이 runner냐 Temporal이냐를 정하지만, 복구 단위는 M2 사실에 달려 있습니다. 예: Codex resume이 조용히 새 thread를 연 버그([#15538](https://github.com/openai/codex/issues/15538)). M5의 "오래된 결과 거부"는 M6의 plan revision 스키마가 있어야 합니다. 설치 제약은 M8에만 몰려 있습니다: active run이 하나라도 있으면 install 차단(`installation.py:71-82`), snapshot 형식이 바뀌면 모든 binding이 무효(`host_write_boundary.py:1421-1430`). | §5의 재배치안을 따릅니다. |
| 17 | medium | M0, §11 | M0 선행, 완료 기준 | 에픽 전체가 인증 상태라는 설계 밖 요인에 묶여 있습니다. 이슈 본문은 수정할 수 있는데 본문 digest가 없어 "동일 revision"을 고정할 수 없습니다. "명시/기록/설명" 기준은 문서만 쓰면 통과합니다. | M0는 결정 기록에만 blocking으로 둡니다. 본문 digest를 고정합니다. 필수 capability와 수치 합격선을 미리 등록합니다. |
| 18 | low | §2 진입·선택 행 | 새 작업과 재개를 구별하는 UX가 필요하다 | 구별 규칙은 이미 있습니다(`SKILL.md` Dispatch 3). 실제 제약은 bound 세션이 두 번째 run을 열 수 없다는 점입니다(`host_write_boundary.py:735-739`). | 요구 4를 "A/B = 별도 host 세션"으로 명시하고 UX 범위를 줄입니다. |

## 3. 영향 범위

**A. runner 확장 + worker/workspace adapter**
- 코드: `runner.py`(parent run, join phase, run별 통합 대상), `artifact.py`(id 유일성, parent 필드), `host_write_boundary.py`(binding generation, attempt), `cli.py`(새 옵션은 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류해야 함), `core/team.py`(흡수하거나 삭제), `providers/subprocess.py`(장시간 쓰기 작업자. 실행 backend는 macOS `sandbox-exec`뿐, `:474-492`), `record-command-run.py`(attempt 태그).
- 설치 자산: `scripts/`는 배포되는 트리이자 digest root라서(AGENTS.md) 바꾸면 모든 설치 프로젝트에서 stale 경고가 납니다.
- in-flight run: workflow YAML에 필드를 추가하면 digest가 바뀝니다. 기존 run은 이전 pin을 유지합니다(`workflow_pin.py:59-99`). `_BINDING_VERSION`(`host_write_boundary.py:118`)을 올리면 진행 중인 세션 전부가 unbind됩니다.
- AGENTS.md 불변식: 사전 차단 2개, 좁은 lifecycle 면제, launcher 특권은 own-abort 하나, runner가 라우팅 권위. 넷 모두 유지할 수 있지만 F3의 "제어기 = host 밖 프로세스" 전제가 있어야 합니다.

**B. Temporal**
- A의 영향 전부에 더해 서버 의존이 생기고, 설치기(`bin/agent-flow-kit.mjs`)와 Python 의존성이 바뀝니다.
- "runner가 라우팅 권위"를 다시 써야 합니다. 층 분할(F10)을 하면 유지할 수 있습니다.
- in-flight run은 옮기지 않으므로, 가장 긴 run이 끝날 때까지 엔진 두 개가 공존합니다. `status`는 두 원천을 합쳐 보여 줘야 합니다.

**C. Deep Agents/Agno/Mastra**
- workflow YAML, gate, pin, 경계 불변식을 대부분 다시 써야 합니다. Mastra는 TS라서 Python runner와 언어가 갈립니다.

## 4. 후보 비교

| 옵션 | 장점 | 위험 | 판정 |
|---|---|---|---|
| A runner 확장 | pin·gate·경계 불변식을 보존합니다 | 장수 프로세스·timer·fencing을 새로 만들어야 합니다(F1·F2·F8) | 층 분할 전제에서 유력 |
| B Temporal | 재시도·timer·child workflow를 제공합니다 | runner 루프가 I/O라 workflow 코드로 옮길 수 없습니다. payload·history 한도, heartbeat 기반 취소, 서버 운영 부담(F10) | parent DAG 층에만 한정해 다시 비교 |
| C 프레임워크 | 계획과 위임을 함께 다룹니다 | 임의 CLI 작업자 지원과 기존 계약 이전 비용이 큽니다 | M2 전까지 보류 |
| D **(누락) `team` 확장** | claim_token, heartbeat, mailbox, shutdown, task별 worktree, confined provider가 이미 있습니다(`team.py:17-36,440-504`, `cli.py:2039-2197`) | 의존성 필드가 없고, `in_progress` 상태를 회수할 수 없습니다. PID 기반 lock 회수(`team.py:1150-1200`)는 flock 규약(`worktree_isolation.py:145-147`)과 충돌합니다 | M1에서 확장할지 삭제할지 결정. 그대로 두면 병렬 메커니즘이 세 갈래가 됩니다 |
| E **(누락) 현행 독립 A/B만 공식화** | 새로 만들 것이 없습니다(`cli.py:950-971`) | 하위 작업 병렬화는 하지 않습니다 | 비교 기준선으로 필수 |
| F **(누락) 얇은 로컬 제어 프로세스 + SQLite attempt ledger, runner 불변** | 권위가 단순합니다. 서버가 필요 없습니다 | daemon 수명 관리 | B와 직접 비교할 대상 |

## 5. 우선순위 재제안

**먼저 할 것**
1. **M1a 권위 분할표.** 상태 필드마다 writer를 하나로 정합니다. 제어 루프 프로세스 소유자(F2), 부모 = 비-host(F3), `team` 처분(D), 설치·binding migration 제약(F16)을 여기서 결정합니다.
2. **M2 확대**, M1 결정보다 앞서 진행합니다. 확인할 것: id 사전 확보, headless에서 hook 실행 여부, resume 후 id 동일성, 취소 후 workspace 상태, 명령 기록→gate 증거 경로(F5·F6·F7).
3. **현행 독립 A/B baseline과 hook N-scaling 측정.** 기존 코드로 바로 할 수 있습니다(F13).
4. **M3 합격선을 장애 주입 지점으로 고정.** 지점: journal append 전, append 후 cursor 기록 전, 제어기만 사망, 작업자만 사망, 외부 효과 후 기록 전, timeout 후 고아 writer. 각 지점의 기대 결과를 미리 적습니다(F8).

**잘라낼 것**
- M1의 memory 경계와 M7 전체 → 별도 에픽(#316 연계).
- LangGraph·C 후보 → M2 결과가 나올 때까지 보류.
- Temporal 비교 범위 → "parent DAG·attempt·timer 층"으로 좁힙니다.

**합칠 것**
- M6의 plan 스키마와 검증기 → M5 앞으로(F9·F12·F16).
- M8의 migration 제약 → M1으로.
- M3·M4·M5의 장애 주입 목록 → 하나로 공통화.
- §11의 "명시/기록" 기준 → 필수 capability 목록과 수치 합격선으로 바꿉니다.
- 회귀 확인 대상은 고정 테스트 4개로 지정합니다: `test_pre_block_surface_stays_two_rules`, `test_lifecycle_exemption_stays_narrow`, `test_cli_options_that_could_name_a_checkout_are_classified`, `test_recovery_command_passes_in_every_blocked_state`.

## 6. 미검증·불확실 항목

- [추정] headless Codex `exec`가 새 managed worktree에서 hook을 실행하는지 모릅니다. `--dangerously-bypass-hook-trust` 옵션이 있다는 것만 확인했습니다.
- [추정] Claude `-p` 모드에서도 project hook이 실행된다고 봤습니다. `--safe-mode`에서 hook이 꺼진다는 것만 도움말로 확인했습니다.
- codex#15538이 0.164.0에서 해결됐는지 실행해 보지 않았습니다. 근거는 maintainer의 "fixed" 코멘트뿐이고, 재발 보고도 있습니다.
- [추정] tracked-only sweep이 gitignored `.agent-flow/commands-run.jsonl`을 제외한다면, bound worker가 동적 경로로 증거를 위조할 수 있습니다. 확인하지 않았습니다.
- binding 8s 제한과 10.7~11.6s 수치는 코드 주석 근거이며, 다시 측정하지 않았습니다.
- [추정] 기본 provider slot 8개(`worktree_isolation.py:71`)를 작업자와 reviewer가 나눠 쓰면 기아나 교착이 생길 수 있습니다.
- Temporal 로컬 dev server의 운영 비용은 확인하지 않았습니다.
- 읽기 전용 검토라 테스트·빌드는 실행하지 않았습니다. 실행한 것은 `claude --help`, `codex exec --help`, 문서 조회뿐입니다.

[Some lines truncated to 768 chars. Use agent://FableControl:raw:15-15 to read line 15 whole]