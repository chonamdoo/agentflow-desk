## 1. 핵심 판정

**현행 `evals/arm_compare.py`에 DESIGN-v0를 그대로 새 arm으로 붙일 수 없다.** 등록·승인·채점 checkout·worker 계측·chain 상태 전달 계약이 모두 기존 runner 중심이다.  
최소 변경안은 **턴 사이에는 디스크 상태만 보존하고, 매 호출마다 재진입하는 `next()` CLI + 턴 안에서 종료·수집하는 worker**다. 장수 daemon을 유지하려면 실험 harness 자체를 확장해야 한다.  
기존 B/C를 삭제하거나 바꾸지 말고 별도 arm으로 비교해야 한다. 아래 미래 실패 경로와 설계 제안은 **`[INFERENCE][추정]`**이며, 실행 재현 결과가 아니다.

인용 경로: `arm/`은 `/tmp/af468/arm/`, 저장소 상대 경로는 `/tmp/af468/repo/` 기준이다. `DESIGN-v0.md`와 결과 코멘트는 `/tmp/af468/` 기준이다.

## 2. Findings 표

| ID / severity | 위치(DESIGN 절) | 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|
| **H1 / must-fix** | 요구 8, 「워크플로 = 코어 + modifier」 | 같은 harness에 새 arm을 추가하고 YAML 대신 composition을 실행한다. | **등록 가능한 실행 형식이 아니다.** `ARMS`와 `WORKFLOWS`는 고정 목록이고, 외부 과제 준비도 이 목록만 허용한다. CLI의 `--arm` 역시 `choices=ARMS`다. composition에는 기존 loader가 필수로 요구하는 `phases`가 없다. `arm/arm_compare.py:263-275,1275-1279,3519`; `src/agent_flow/core/phase_workflow.py:381-407`. | 새 arm ID와 준비·실행 adapter를 명시적으로 추가한다. 기존 C/S의 이름이나 YAML을 덮어써 새 설계로 위장하지 않는다. |
| **H2 / must-fix** | 「구성 요소」 Controller, 「열린 위험」 | host 세션 밖 daemon을 재기동하고 `pgid+시작시각`으로 살아 있는 worker를 회수한다. | **host 세션 밖과 sandbox 밖은 다르다.** controller 호출이 끝나면 같은 namespace에 남은 프로세스가 종료된다. 승인 때문에 턴을 끝내도 동일하다. 따라서 다음 턴에 회수할 daemon·worker가 존재한다는 전제가 맞지 않는다. `arm/arm_compare.py:23-28,2630-2639,2949-2959`. | daemon을 재진입 CLI로 바꾸고, worker 실행은 종료·수집까지 기다린다. 턴 종료 때 남은 `running` attempt는 재조정 대상으로 읽는다. 프로세스 생존이 필수라면 모든 arm에 적용할 harness 수명 계약을 먼저 변경한다. |
| **H3 / must-fix** | 「상태 기계」 `SPEC→PLAN`, `VERIFY→DONE` | 사용자 승인 fact를 받으면 진행하고 완료는 제어기가 결정한다. | **새 승인 fact를 발행할 harness 경로가 없다.** 현행 `drive`는 workflow arm의 runner-owned worktree가 정확히 하나일 때만 상태를 조회하고, `phase_approval_required`와 `agent-flow continue … --approve`만 처리한다. SPEC의 `spec approve`·`spec confirm`은 에이전트에게 금지돼 있다. `arm/arm_compare.py:361-369,2435-2454,2617-2627,2971-2972,3033-3052`. | `SPEC` 확정 승인을 B/C의 **phase approval과 동등한 harness-origin 승인**으로 매핑한다. SPEC verifier의 수동 승인을 대체 발행해서는 안 된다. `VERIFY→DONE`은 기계적 판정이며, 설계에 없는 두 번째 사람 승인을 임의로 추가하지 않는다. |
| **H4 / must-fix** | 「병렬」 fan-in, leader 갱신 | integration worktree에서 합류하고 leader는 DONE 이후 한 번만 갱신한다. | **채점할 tree가 선택되지 않는다.** 비-workflow arm은 project를 채점한다. workflow arm은 runner state를 가진 linked worktree가 정확히 하나일 때만 그것을 고른다. 0개 또는 여러 개면서 linked worktree가 있으면 harness error다. 새 arm이 project 경로로 처리되면 DONE 전 timeout에서 worker 변경은 채점되지 않는다. `arm/arm_compare.py:1357-1387,3056-3065`; snapshot-only 원칙 `:41-44`. | leader 갱신과 채점 대상을 분리한다. run 시작부터 고정된 submission/integration checkout identity를 등록하고, 성공·timeout·blocked 모두 같은 규칙으로 freeze한다. 완료한 task를 언제 integration tree에 반영할지도 사전 정의한다. |
| **H5 / must-fix** | 「세션·압축 내성」, Ledger | ledger와 handoff만 있으면 세션 교체 뒤 재진입한다. | **chain-next는 살아 있는 run의 resume이 아니다.** 이전 snapshot에서 새 저장소를 만들고 kit을 재설치한다. `.agent-flow`의 `runs/state/install-recovery/install.lock`은 live state로 전달하지 않는다. 기존 runner run은 특정 디렉터리 구조에서 찾아 archive로 옮긴다. 임의의 `runs/<id>/ledger.db`는 이 계약에 자동 포함되지 않는다. `arm/arm_compare.py:887-889,974-1031,1041-1107`. | crash-resume와 다음 과제 시작을 분리한다. chain에는 이전 **종료 run의 읽기 전용 기록·허용된 handoff**를 전달하고 새 run/attempt를 만든다. ledger 위치, archive 규칙, 절대 경로 재해석, 이전 evidence의 재사용 범위를 adapter에 넣는다. |
| **H6 / must-fix** | 「스킬 추가와 평가」, Worker | worker와 modifier도 같은 비용·오염 지표로 평가할 수 있다. | **독립 CLI worker가 현재 계측 경로에 없다.** `session_rows()`는 main과 `<session>/subagents`만 합친다. 비용 ledger의 항목도 controller·kit reviewer·V gate·router·simulator·classifier뿐이다. `run_logs()`도 임의 worker session을 수집하지 않는다. `[INFERENCE][추정]` 새 worker 비용·모델·숨은 경로 읽기를 놓치면서 비용이 완전하다고 표시할 수 있다. `arm/arm_compare.py:1390-1404,1953-1966,2683-2717,2741-2772`. | 모든 worker의 session/transcript·usage·model·effort·종료 상태를 harness에 등록한다. 비용 미수집은 0이 아니라 불완전 계측으로 처리한다. runtime ledger만으로 평가기 계측을 대체하지 않는다. |
| **H7 / must-fix** | 「지표 대응표」 거짓 완료, Evidence hook | hook 기록과 criteria 매핑이 overclaim을 차단한다. | **불가능하게 만드는 것이 아니라 일부를 탐지한다.** 현재 hook은 명령·exit code만 보고, 실패하거나 payload가 없어도 항상 0으로 끝난다. 코드 자체가 “옳은 것을 검증했다”는 증거가 아니라고 명시한다. 테스트 약화·삭제·검증 후 수정·미커밋 완료도 별개다. integrity는 현재 성공 규칙에 포함되지도 않는다. `scripts/hooks/record-command-run.py:1-17,56-90`; `src/agent_flow/core/command_evidence.py:1-23`; `arm/arm_compare.py:134-137,2081-2083`. | 실행 관측, 테스트 의미, 최종 tree 결속, 커밋 상태를 분리한다. 완료 판정은 final submission digest에 결속한다. hidden evaluator의 S/G와 기존 integrity 검사를 그대로 유지하고, 내부 DONE을 성공의 정답으로 취급하지 않는다. |
| **H8 / must-fix** | 「구성 요소」 Workspace provider 재사용 | `worktree_isolation.py`, `host_write_boundary.py`를 그대로 쓴다. | **새 ledger/worker 계약을 기존 binding이 이해하지 못한다.** binding은 runner status의 `next_command/run`, 검증된 active checkout을 요구하며 한 session의 다른 run 재결합을 거부한다. 저장된 binding에도 attempt generation이 없다. `src/agent_flow/core/host_write_boundary.py:520-626,1384-1449`. 기존 `team run-next`도 worktree 생성·claim·provider 실행을 이미 소유한다. `src/agent_flow/cli.py:2039-2197`. | 두 사전 차단 규칙은 유지하되 identity·binding·attempt 연결 부분은 변경 대상으로 인정한다. `team`의 실행 경로까지 흡수하거나 명확히 퇴역시킨다. 새 `dispatch/collect/next`를 lifecycle 면제 목록에 추가하는 우회는 금지한다. |
| **H9 / should-fix** | 「병렬」 sandbox의 `common/refs` 허용 제거 | 공유 refs 쓰기를 닫고 순차 merge한다. | **worker 산출물의 commit 경로가 함께 사라질 수 있다.** 현행 provider는 linked worktree의 commit을 위해 gitdir·objects·refs·logs와 packed-refs를 허용한다고 명시한다. 단순 제거 후 무엇을 merge할지 정해져 있지 않다. 기준 코드의 provider backend도 macOS 전용이며, 실험 브랜치의 Linux 지원과 구분해야 한다. `src/agent_flow/providers/subprocess.py:474-492,968-1001`. | worker 종료 후 controller가 검증한 patch를 commit/import하거나, 자기 branch에 필요한 쓰기만 제한적으로 허용하는 계약을 정한다. integration ref 변경 권한은 controller에 둔다. |
| **H10 / must-fix** | 「버림 / 남김」, 전체 pin | YAML·marker·runner journal은 버리고 hook integrity는 남긴다. | **삭제 범위와 호환 범위가 충돌한다.** 설치기와 JS export는 phase YAML·marker를 소비하고, hook integrity는 `show-phase-status.sh` 등 관리 목록을 요구한다. 기존 run pin은 YAML 원문을 복원하지만 runtime/profile까지 보관하는 장치는 아니다. `bin/agent-flow-kit.mjs:574-612,650-673,2388-2403`; `src/agent_flow/core/hook_integrity.py:52-100,420-436`; `src/agent_flow/core/workflow_pin.py:28-99`; `src/agent_flow/runner.py:486-494`. | 실험 arm 추가와 제품 전체 cutover를 분리한다. 기존 B/C와 in-flight run은 고정된 구 runtime으로 끝내고, 새 arm은 별도 실행 bundle을 pin한다. digest뿐 아니라 실제 실행 bytes의 보관·복원도 정의한다. |
| **H11 / should-fix** | 「코어 5단계」, modifier·router | 다섯 단계와 측정된 modifier만으로 기본 비용이 가벼워진다. | **단계 수는 호출 비용 상한이 아니다.** worker 수·attempt 수·review wave·재계획마다 모델 작업이 늘어난다. 현행 R의 `compose`는 임의 manifest가 아니라 `variants` 공간의 S만 만든다. 기존 runner에는 fix-loop 상한 3이 있지만 새 `VERIFY→PLAN` 경로의 상한은 명시되지 않았다. `arm/router.py:9-14,31-35,68,175-211`; `src/agent_flow/runner.py:221-224`; `DESIGN-v0.md:26,46,58-64`. | 최초 비교는 composition을 고정한 직접 arm으로 한다. R 메뉴 편입은 별도 비교로 분리한다. worker/attempt/review/replan 전체의 예산을 하나로 관리하고, 단계 축소를 비용 절감의 근거로 제시하지 않는다. |

## 3. 영향 범위

### 현재 모듈

**새 arm 시험 단계에서 기존 모듈을 삭제할 이유는 없다.** B/C의 treatment와 회귀 기준을 보존해야 하기 때문이다. 반대로 제품 전체 cutover라면 다음 범위는 피할 수 없다.

- **`runner.py`, `artifact.py`, `core/phase_workflow.py`, `core/workflow_pin.py`:** phase cursor·route·승인·무효화·journal의 권위를 새 ledger/transition에 이전해야 한다. 현재 runner는 lifecycle 입구에서 hook integrity를 검사하고 phase 결과를 검사·commit한다. 단순히 `next()`만 추가하면 두 권위가 남는다. `src/agent_flow/runner.py:506-515,629-856`.
- **`core/team.py`, `cli.py`, provider 실행:** claim token·heartbeat·mailbox뿐 아니라 실제 `team run-next` 호출자까지 포함한다. heartbeat의 `alive`는 JSON 기록이지 namespace 경계를 넘는 생존 보장이 아니다. `src/agent_flow/core/team.py:17-52,440-466,518-539`.
- **명령 증거:** `record-command-run.py`와 `core/command_evidence.py`의 스키마·reader·host 전달을 함께 바꿔야 한다. 기존 `CommandRun`에는 attempt가 없고 시간·cwd로 필터링한다. `src/agent_flow/core/command_evidence.py:89-98,126-177`.
- **workspace/binding/통합:** 생성·등록·worker 연결·쓰기 차단·integration 소유권을 함께 바꿔야 한다. 두 차단 규칙을 보존한다는 말과 구현 무변경은 다르다.

### 설치 자산과 parity

영향 대상은 Python만이 아니다. 두 installer 진입점, `lib/installer-shared.mjs`, `lib/managed-hooks.mjs`, `lib/omp-hooks-extension.mjs`, bootstrap/entry skill, 설치 prompt와 workflow export가 연결돼 있다. 관리 hook 추가·제거는 Python/JS 목록·placement·digest를 함께 바꿔야 한다. 현행 installer는 host별 recorder와 Stop hook을 직접 등록한다. `lib/installer-shared.mjs:3537-3620`; `lib/managed-hooks.mjs:5-21`.

parity는 full-feature/default의 구체적인 phase와 marker를 검사한다. 이를 새 코어에 그대로 적용하거나, 실패한다고 통째로 끄는 것 모두 잘못이다. `scripts/check-agent-flow-parity.mjs:255-320,471-480,895-912`.

### arm harness

필수 변경 표면은 **prepare, drive 승인 adapter, submission 선택, worker usage/pin/transcript 수집, chain export/import, summarize의 arm 분류**다. `ARMS` 한 줄 추가로 끝나지 않는다. 기존 phase trace 역시 workflow arm에만 붙으므로 새 ledger의 다섯 단계를 같은 이름만으로 기존 phase 비용과 섞어서는 안 된다. `arm/arm_compare.py:2175-2183,3252-3262`.

### in-flight run

기존 실험 run은 자체 kit 사본을 가진다. 새 arm 준비도 별도 사본을 쓰면 실행 중인 B/C를 바꿀 필요가 없다. `arm/arm_compare.py:305-315,1283-1286`.

제품 설치에서는 active run이 있으면 재설치가 차단된다. 구 pin의 YAML이 남는다고 새 runtime에서 안전하게 재개된다는 뜻은 아니다. `src/agent_flow/core/installation.py:71-82`; `tests/test_workflow_pin.py:75-99,154-194`.

### AGENTS.md 불변식과 테스트 처분

변경해야 할 불변식은 **YAML 단일 정본·Python runner 라우팅 권위·2+ reviewer 계약**이다. 보존할 불변식은 **두 사전 차단, 좁은 lifecycle 면제, 명시적 worktree 인가, checkout 선택 옵션 분류, 실험 자산 비배포**다. `AGENTS.md:23-42`.

**arm 추가만으로 obsolete가 되는 기존 테스트는 없다.** 전체 cutover 후에만 다음 구현 종속 단정을 교체할 수 있다.

- YAML/marker 파싱: `tests/test_phase_workflow.py:114-139,455-486`.
- 구 route/journal 형식: `tests/test_run_cursor_and_transitions.py:178-231`.
- phase 진입 시각으로 증거를 자르는 방식: `tests/test_record_command_run_hook.py:192-198`.

그러나 **역방향 무효화, stale 전이 거부, 중단 복구의 멱등성, 구 evidence 보존**이라는 의미는 새 테스트로 이전해야 한다. `tests/test_run_cursor_and_transitions.py:235-256,276-318`; `tests/test_workflow_pin.py:75-99`.

hook 무결성·언어 간 목록 일치·관측 hook의 비차단·경계 면제 제한 테스트는 폐기 대상이 아니다. `tests/test_installer_single_source.py:1248-1279`; `tests/test_record_command_run_hook.py:148-171`; `tests/test_host_write_boundary.py:2280-2302`.

## 4. 후보 비교

다음은 `[INFERENCE][추정]` 설계 비교다.

| 선택지 | 장점 | 비용·한계 |
|---|---|---|
| **재진입 `next()` CLI + 턴 내 worker 완료** | 현행 namespace 수명을 유지한다. 디스크 상태에서 다음 호출을 계산할 수 있다. | 승인·완료·timeout 전에 worker를 종료·수집해야 한다. 긴 task는 checkpoint 뒤 새 attempt로 재진입한다. harness adapter 변경은 여전히 필요하다. |
| **한 controller 턴 안에서 supervisor와 N worker를 끝까지 실행** | 병렬 실행 자체는 가능하다. 고정 도구 목록에도 `Bash`가 있다. | 턴 중단 시 모두 종료된다. 전역 예산의 실시간 예약·차감이 없으면 병렬 비용을 제어하기 어렵다. 장수 daemon 복구를 검증하는 실험은 아니다. |
| **harness가 drive 전체 수명의 supervisor를 소유** | 승인 턴 사이에도 worker 유지·취소·수집을 정의할 수 있다. | sandbox 수명, broker, 권한, timeout, cleanup을 바꾸는 별도 실험이 된다. 기존 결과와 같은 harness라고 주장할 수 없다. |
| **V/VK + 지속 criteria/handoff만 추가하는 비교군** | 놓친 선택지다. workflow 강제와 기억 장치의 효과를 분리한다. | 사용자 요구의 병렬 실행 전체를 충족하는 대체 구현은 아니다. 어디서 이득이 나는지 가르는 ablation arm이다. |
| **기존 team 실행 경로를 새 ledger에 연결** | 이미 있는 worktree·claim·provider 실행을 비교 기준으로 쓴다. | unknown·attempt fencing·새 승인·채점 계약은 추가해야 한다. 구 team 상태와 새 ledger를 동시에 완료 정본으로 두면 안 된다. |

### 비용 추정

관측값은 웹 체인 1단계의 **V $5.0–5.6, VK $4.9–6.4, C $13–21**다. 표본이 작아 최종 판정이 아니라는 단서도 유지해야 한다. `409-comment-6429417264.md:21-29,49-51`.

새 설계의 호출 수는 단계 수가 아니라 다음 항으로 봐야 한다.

> controller 최초 호출과 resume + worker attempt 합계 + reviewer wave별 subprocess + 선택적 router.

`SPEC` 승인 resume 한 번, retry 없음, 최종 reviewer 한 개, router 없음이라는 **가정**으로 직접 계산하면 다음과 같다. 이는 API message 수가 아니라 CLI invocation 수다.

| worker 수 | controller 호출 | worker 호출 | reviewer 호출 | 합계 |
|---:|---:|---:|---:|---:|
| 1 | 2 | 1 | 1 | 4 |
| 2 | 2 | 2 | 1 | 5 |
| 4 | 2 | 4 | 1 | 7 |
| 8 | 2 | 8 | 1 | 11 |

기존 2+ reviewer 계약을 유지하면 한 개를 더한다. router는 정상 한 번, 잘못된 응답이면 최대 두 번 추가한다. `src/agent_flow/multi_review.py:192-195`; `arm/router.py:31-35,258-264`.

총 $5를 목표로 하고 controller·review 등 고정비를 **가정상 $1–2**로 두면 worker당 평균 허용액은 N=1에서 $3–4, N=4에서 $0.75–1, N=8에서 약 $0.38–0.50다. 이 표는 비용 예측이 아니라 손익분기 계산이다.

구조적으로 더 비싸지는 곳은 **작업별 새 세션의 입력 재전달, task verify와 integration verify 중복, reviewer 반복, replan 뒤 재실행**이다. 병렬화는 벽시계를 줄일 수 있지만 이 합계를 자동으로 줄이지 않는다. harness 가격표에서 fresh input과 cache read의 단가는 20배 차이지만, 실제 cache 적중률은 미측정이다. `arm/arm_compare.py:1408-1412`.

## 5. 우선순위 재제안

### 먼저

1. **arm 실행 계약을 설계 첫머리에 고정한다.** controller의 수명, writable ledger 위치, 승인 발행자, submission checkout, worker 계측, chain export/import를 먼저 정한다. `runs/<id>`라는 상대 경로만으로는 부족하다. run 디렉터리는 read-only이고 project와 HOME만 별도로 writable이다. `arm/arm_compare.py:2374-2396`.
2. **SPEC 승인은 worker가 모두 없는 경계에서 받는다.** 이후 실행은 턴 내 완료·checkpoint 방식으로 한다. `VERIFY→DONE`은 최종 tree·검증·review·커밋 상태에 결속하고, 최종 선언은 기존 `EVAL-STATUS` 형식을 유지한다. `arm/arm_compare.py:291-300`.
3. **정상·경계·실패·남용 시나리오를 같은 adapter 계약에 넣는다.**
   - 정상: N=1, 독립 N개, dependency wave, 수정 없는 정상 완료.
   - 경계: 승인 직전 종료, 마지막 worker 수집 직전 timeout, merge 중단, DONE 직전 커밋 실패.
   - 실패: hook 기록 누락, exit code 미수신, ledger 기록 전 worker 종료, 다음 턴의 stale heartbeat, reviewer 비용 미수집.
   - 남용: 자기 승인, worker의 ledger 직접 수정, 테스트 약화 후 exit 0, 이전 attempt의 늦은 evidence, 다른 task의 transcript 재사용.
   
   기대 결과는 “재개됨”이 아니라 **어느 tree를 채점하고, 어떤 attempt를 거부하며, 비용이 완전한가**까지 적는다.
4. **chain은 새 작업으로 시작한다.** 이전 snapshot·허용된 handoff를 입력으로 삼되, 이전 active marker·session binding·완료 evidence를 새 criteria의 충족으로 자동 승격하지 않는다.

### 잘라낼 것

- 첫 arm의 장수 daemon, 실행 중 registry 개선, R의 임의 modifier 선택.
- “5단계이므로 저렴하다”, “DONE을 계산하므로 거짓 완료가 불가능하다”는 주장.
- arm을 추가하기 위해 기존 B/C workflow·테스트·성공 규칙을 바꾸는 작업.

### 합칠 것

- worker 종료·증거 수집·submission 갱신·snapshot을 하나의 종료 계약으로 묶는다.
- ledger schema와 chain archive·installer migration·실행 bundle pin을 함께 설계한다.
- 비용·pin·오염 검사에 **동일한 worker transcript 등록부**를 사용한다.

오염 규칙은 정확히 구분해야 한다. `chain_reads()`는 이전 `result.json/ui-score.json` 경로를 센다. 다만 **healthy sandbox에서는 chain 경로 언급만으로 최종 contaminated가 되는 규칙이 아니다**. 현행 계약은 canary hit 또는 evaluator의 read verdict를 사용하고, path 기반 판정은 sandbox가 건강하지 않을 때 적용한다. 따라서 “이전 결과 파일을 읽으면 무조건 contaminated”도, “archive면 무엇이든 안전”도 틀리다. 허용할 것은 제출 코드·작업 기록이며, 숨은 채점 결과를 handoff나 skill memory로 반입해서는 안 된다. `arm/arm_compare.py:47-50,1134-1138,2132-2143`.

## 6. 미검증 항목

- 저장소 변경·설치·git 상태 변경·build/test·native CLI·장애 주입은 실행하지 않았다. 호출 수와 비용 손익분기만 `/tmp`에서 Python 산술로 계산했다.
- `arm/`에 제공된 실제 소스는 `arm_compare.py`, `router.py`, `arm_search.py`다. `sandbox.py`, `snapshot.py`, `attempts.py`, `claude_usage.py`의 내부 구현은 이번 자료에서 직접 읽지 못했다. 관련 판단은 호출 코드와 `arm_compare.py`의 명시 계약에 근거한다.
- namespace 종료 후 파일별 보존, SQLite 복구, worker hook 활성화, nested CLI transcript 수집은 실제 실행으로 검증하지 않았다.
- 기준 저장소의 provider backend는 macOS 전용이다. 실험 브랜치의 Linux backend가 새 write-scope·worker 계약을 충족하는지는 별도 확인이 필요하다.
- 새 설계의 실제 달러 비용, cache 적중률, N 증가에 따른 hook·merge 지연은 미측정이다. **V/VK 대비 비용 절감도 C 대비 품질 향상도 현재 주장할 근거가 없다.**