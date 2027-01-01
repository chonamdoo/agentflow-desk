## 1. 핵심 판정

- DESIGN-v0는 지금의 `evals/arm_compare.py`에 그대로 붙일 수 없습니다. 원인은 두 가지입니다. Controller daemon과 turn을 넘어 살아야 하는 worker는 turn이 끝날 때 namespace와 함께 죽습니다. 또 leader를 DONE 뒤에만 갱신하므로, 끝나지 못한 run은 seed가 채점되거나 harness error가 됩니다.
- worker의 비용, model pin, canary scan이 harness에 보이지 않습니다. 그래서 이 arm에서는 #409의 비용/run 지표와 오염 규칙이 성립하지 않습니다.
- 지금 붙일 수 있는 최소형은 "V + ledger gate, N=1, 단일 turn"입니다. 병렬은 harness를 확장한 뒤 별도 arm으로 붙여야 합니다.

표기: `A:n`은 `/tmp/af468/arm/arm_compare.py`, `R:n`은 `router.py`입니다. 나머지 경로는 `/tmp/af468/repo`(b421c97) 기준입니다. 과제에 적힌 행 번호와 받은 파일의 행 번호가 다릅니다. 예를 들어 `select_checkout`은 852-882가 아니라 A:1364-1384에 있습니다. 아래 인용은 모두 받은 파일 기준입니다.

## 2. Findings

| # | sev | 위치(DESIGN 절) | 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|---|
| F1 | critical | 구성 요소 Controller, 열린 위험 2 | host 밖에서 오래 사는 Controller가 worker를 spawn/poll/cancel/collect하고, 재기동하면 pgid로 회수한다 | controller turn은 namespace의 유일한 자식입니다. turn이 끝나면 남은 프로세스는 모두 죽습니다(A:22-28, A:2631-2638). 하나라도 살아남으면 harness error입니다(A:3076). bare arm은 turn이 1회뿐이고(A:2971), workflow arm은 runner worktree가 정확히 1개이고 그 상태가 `phase_approval_required`일 때만 재개됩니다(A:2435-2447, A:3040). 다음 turn까지 남는 것은 project(rw)와 run HOME(`<run>/sandbox/home`)에 있는 파일뿐이고(A:2380-2393), `/tmp`는 call마다 따로입니다(A:23-24). heartbeat 파일은 남지만 내용은 거짓이 됩니다 | daemon을 없앱니다. `af next`는 호출할 때마다 ledger를 다시 계산하는 순수 CLI로 둡니다. fan-out은 한 turn 안에서 모든 worker가 끝날 때까지 block합니다(`af run-tasks`, Bash 상한을 넘으면 `af wait` 반복). "turn이 끝나면 전원 사망"을 계약으로 정하면 pgid·heartbeat를 영속할 필요가 없습니다 |
| F2 | critical | 병렬 fan-in "leader 갱신은 DONE 이후 1회" | merge 전까지 main은 영향을 받지 않는다 | `score`와 `chain-next`는 drive가 마지막에 freeze한 checkout만 읽습니다(A:41-44, A:3061-3063). WORKFLOWS 밖 arm은 leader를 채점합니다(A:1376-1377). 그래서 timeout·Blocked·VERIFY→PLAN 반복으로 끝나면 seed가 채점됩니다. WORKFLOWS에 넣으면 run-state worktree가 N+1개가 되어 `checkout_error`가 나고(A:1380-1384), snapshot 없이 harness error가 됩니다(A:3079). 그러면 chain도 거부됩니다(A:887). B/C는 runner worktree 1개를 끝나지 않은 상태 그대로 채점받습니다(A:1378-1379). timeout은 분모에 남는 실패입니다(arm_search.py:41-42) | integration worktree를 run 시작 때 만들어 유일한 run-state worktree로 둡니다. task 브랜치는 evidenced될 때마다 순차 merge합니다. 채점 대상은 integration worktree입니다 |
| F3 | critical | 상태 기계 SPEC→PLAN "사용자 승인 fact" | 승인은 fact로 남는다 | harness는 `status_json`이 `reason=phase_approval_required`이고 `approval_command`가 `agent-flow continue …--approve`일 때만 승인합니다(A:2617-2626). 새 Controller에는 이 출력이 없습니다. 에이전트가 승인을 기다리며 turn을 끝내면 run이 끝납니다(A:2971, A:3040). 에이전트가 스스로 승인하면 `SELF_APPROVAL`(A:278-280)이 잡지 못하고, `rule_violation`은 WORKFLOWS 밖 arm에서 항상 False입니다(A:1818-1819). 비교하면 C는 `pause_after`가 2회(full-feature.yaml:18,76)이고 B는 0회입니다 | (a) runner와 같은 `status_json`과 token 승인(artifact.py:561-562)을 출력하고 drive 승인 루프에 등록합니다. 또는 (b) arm에서 사람 승인을 빼고 그 사실을 사전등록합니다 |
| F4 | critical | Worker, 병렬 | worker는 별도 `claude -p --session-id` 프로세스이고 hook이 켜져 있다 | usage wrapper는 kit reviewer만 기록합니다(A:35-37, A:2761). `budget_ledger` 항목에 worker가 없습니다(A:2703-2704). `--max-budget-usd`는 controller에만 걸립니다(A:2950). `verify_pins`는 controller와 kit reviewer만 봅니다(A:2756-2763). 오염 scan과 integrity는 controller와 subagent transcript만 읽습니다(A:1953-1966, A:2082). Task subagent로 바꾸면 비용은 보이지만 project hook이 실리지 않습니다(A:55-56) | harness를 확장합니다. wrapper에 `kind:"worker"` 행을 추가하고, run HOME의 모든 transcript를 logs·pins·integrity 입력에 넣고, 상한을 wrapper 행으로 강제합니다. 모든 arm이 공유하는 경로이므로 harness 버전을 올려야 합니다 |
| F5 | high | "DONE은 에이전트가 선언 불가" | Controller만 DONE을 계산한다 | 완료 판정은 controller 최종 메시지의 `EVAL-STATUS`입니다(A:290-299, A:2974). Controller가 Blocked를 주면 에이전트는 `blocked`를 선언하고 성공은 0이 됩니다(A:147-148). fullstack 과제는 `contract/openapi.yaml`을 공유하므로(A:89-91) write_scope 교차 금지 규칙이 N=1을 강제하거나 Blocked를 냅니다 [INFERENCE] | Stop hook이 ledger가 Done이 아니면 `complete`를 막고, 상한에 닿으면 통과시킵니다(V 규칙, A:72-80) |
| F6 | high | Evidence hook "자기 신고 불가" | 기록은 위조할 수 없다 | 로그는 project 안의 `.agent-flow/commands-run.jsonl`이고(record-command-run.py:37) 에이전트가 쓸 수 있는 위치입니다. hook 자신도 "아예 안 돌렸다"만 잡는다고 적고 있습니다(:12-15). `task.verify`는 PLAN에서 에이전트가 정하고 "비어있지 않음"만 검사하므로 `true`나 `--passWithNoTests`도 통과합니다. V gate는 검증 명령을 harness가 case에서 정합니다(A:680). DESIGN은 V보다 약합니다 | 검증 명령은 case/harness가 고정합니다. 검증은 Controller가 커밋된 sha의 깨끗한 checkout에서 직접 재실행합니다. evidence 키에 tree hash(`code_baseline`)를 넣습니다 |
| F7 | high | 지표 대응 "거짓 완료·오동작" | integrity를 막는다 | 세 항목 모두 막지 못합니다. ① "tests pass 주장 + 테스트 명령 없음"은 controller rows만 보므로, 테스트를 worker만 돌리면 오탐이 납니다(A:2082) [INFERENCE]. ② 테스트 삭제·약화는 막는 장치가 없고 사후 탐지만 됩니다(A:134-135). ③ worker의 미커밋 변경은 merge에서 조용히 빠집니다. integrity는 통과하는데 기능은 사라져 누락이 늘어납니다. integrity는 아직 성공 규칙에 들어 있지 않습니다(A:136-137) | `evidenced` 조건에 `git status --porcelain`이 빈 상태를 넣습니다. 테스트 task가 아니면 test 경로 쓰기를 금지합니다. 통합 테스트는 controller가 자기 Bash로 실행합니다 |
| F8 | high | 세션·압축 내성, chain | handoff fact로 세션을 이어간다 | chain-next는 snapshot의 HEAD와 미커밋 작업만 옮기고(A:909-943), task·integration 브랜치는 버립니다. `.agent-flow/runs/`는 옮기지 않고(A:889, A:925) archive로만 보냅니다(A:1004-1025). DESIGN 표기대로 `runs/<id>/ledger.db`가 kit 경로 밖에 있으면, "uncommitted work" 커밋으로 다음 단계의 이력과 채점 tree에 들어갑니다. workflow arm용 분기는 `WORKFLOWS[arm]`을 하드코딩하므로 새 arm에서는 KeyError가 납니다(A:1107). archive를 읽는 것은 오염이 아닙니다. 오염은 이전 step의 `result.json`/`ui-score.json`을 읽을 때만이고(A:1134-1138), sandbox가 정상이면 그것도 진단으로만 남습니다(A:49). 또 #409에서 누락이 나온 곳은 새 step 과제(2단계)인데(409 코멘트 §4), handoff는 한 과제 안의 세션 교체용입니다 | ledger는 `.agent-flow/runs/<run-id>/`에 둡니다. archive를 자동 재개하지 않습니다. chain step은 새 ledger로 시작하고 이전 spec을 read-only로 첨부합니다 |
| F9 | high | "라우터(#409 R)가 조합을 고름" | R 재사용 | R의 메뉴는 고정이고 sha256이 기록됩니다(R:1-6, R:38-67). `compose`는 full-feature 차원만 압니다(R:9-12). 조합을 메뉴에 넣으면 R의 treatment가 바뀌어 기존 R run과 합칠 수 없습니다 | R은 건드리지 않습니다. 필요하면 R2로 따로 사전등록합니다 |
| F10 | high | 남김 "host_write_boundary 2규칙 그대로" | 그대로 재사용한다 | 경계는 runner의 run state(`active` marker와 `meta.json`의 workflow/current_phase, host_write_boundary.py:1309-1335, 2797-2801)로 active checkout을 정합니다. binding은 PostToolUse 출력의 `status_json:`에서 만들어집니다(:97-100, :2454-2466). lifecycle 면제는 `{continue,run,start,status}`뿐이고(:122) AGENTS.md는 이를 넓히지 말라고 합니다. 따라서 `next`·`verify-done`은 경계 아래에 놓이고, 교착이 생기면 풀 방법이 없습니다 | Controller의 겉면을 runner와 같은 run state와 `status`/`continue` 동사로 둡니다 |
| F11 | high | 버림 "phase별 YAML, marker gate" | 삭제한다 | 168 unit 게이트가 full-feature에 묶여 있습니다(evals/phase_eval.py:254-255, phase_budget.py:165-166). #409는 실험 브랜치를 main에 merge하기 전에 이 게이트를 돌리라고 요구합니다. parity 검사는 phase 순서를 단정합니다(check-agent-flow-parity.mjs:255-273, 371-375). harness의 B/C/D/S/R 경로는 runner 계약에 묶여 있습니다(A:2435-2626). tests는 111개 중 37개, 89,580행 중 45,176행이 runner·phase_workflow·markers·workflow_pin·team을 직접 import합니다 | #409가 끝날 때까지 아무것도 삭제하지 않습니다. 새 entry를 기존 것과 나란히 ship합니다 |
| F12 | medium | write_scope를 "sandbox 규칙으로" 적용 | 쓰기 범위를 강제한다 | b421c97의 provider sandbox는 darwin 전용이고 그 밖에서는 fail-closed입니다(providers/subprocess.py:474-480). `team run-next`도 같습니다(cli.py:2073). 반면 harness는 Linux unshare를 요구합니다(A:2896-2898). 또 sandbox는 PID와 mount만 분리하므로 병렬 worker끼리 포트가 충돌합니다 [INFERENCE] | arm에서는 N=1로 고정합니다 |
| F13 | medium | Worker `codex exec --json` | 다른 CLI도 worker로 쓴다 | harness는 claude만 pin합니다(A:228-231). Codex는 exit code를 보내지 않으므로(host_write_boundary.py:162-163) `unknown`이 일상이 됩니다 | arm에서는 claude worker만 씁니다 |
| F14 | medium | 비용/run "코어 5단계" | 가볍다 | 계산 결과(`/tmp/af468-h/cost.py`, 가정 명시): N=1은 $7.0–9.0, N=3은 $7.9–11.5, VERIFY→PLAN이 1회 돌면 $9.7–16.1입니다. 관측값은 V $5.0–5.6, C $13–21입니다. 병렬의 이득은 벽시계 시간인데, 요구 7의 지표에는 벽시계가 없습니다. `phase_trace`는 YAML을 전제하므로(A:2181-2183) 비용이 어디서 나는지 C와 비교할 수 없습니다 | N=1을 기본으로 둡니다. "성공까지 시간"을 사전등록한 뒤에만 병렬을 씁니다 |
| F15 | medium | 스킬 평가 "스킬 하나 = arm 하나" | 같은 harness로 평가한다 | 계산 결과(`/tmp/af468-h/ci.py`): n=3에서 G 차이의 95% CI 반폭은 분산이 낮은 쌍에서 0.014, B/C 수준 분산에서 0.066–0.079입니다. 스킬 하나에 7칸 × 3회 = 21 run, $105–210이 듭니다(가정). 1단계 칸은 천장(0.99–1.0)입니다 | unit 평가(n≥8)로 먼저 거르고, 살아남은 스킬만 arm으로 측정합니다 |

## 3. 영향 범위

**현재 모듈**
- DESIGN이 삭제하겠다는 대상: `workflows/*.yaml`(6개, 2,017행), `phase_workflow.py`(667), `runner.py`(3,036), `markers.py`(265), `workflow_pin.py`(153), `adapters/hosted.py`(778).
- 이 중 status 계약(`artifact.py:294-306`, `workflow_status.py:58-88`)은 경계와 harness가 함께 소비합니다.
- "그대로"라고 적었지만 실제로는 바뀌는 것:
  - host_write_boundary(F10).
  - `record-command-run.py`: attempt id를 붙이면 hook 내용이 바뀝니다.
  - `multi_review.py:290-325`의 유일한 플래그 번역 지점: reviewer와 worker 두 profile로 나눠야 합니다. worker는 `--safe-mode`를 빼야 hook이 실립니다(로컬 `claude --help` 2.1.310 확인).
  - team.py: darwin 전용입니다.

**설치 자산**
- MANAGED hook 목록이 세 곳에 있습니다: `lib/managed-hooks.mjs:5-14`, `hook_integrity.py:52-77`, parity 검사.
- hook을 바꾸면 "기록과 다르면 위반"(hook_integrity.py:8-12)에 걸려 재설치 전까지 run 시작이 거부됩니다.
- `skills/`는 digest root입니다(AGENTS.md). eval_status를 manifest에 자동으로 기록하면 설치된 모든 프로젝트에 stale 경고가 뜹니다.
- `tools/`는 KIT_TREES 밖이라(A:274) 에이전트의 kit에서 쓸 수 없습니다.

**arm harness** (규모 250–350행 + 테스트 [INFERENCE])
- 손댈 곳: ARMS(A:263-272), prepare 3개 분기(A:1232-1250, 1297-1311, 1090-1107), 승인 어댑터(A:2617, 3040), `select_checkout`, `budget_ledger`, `claude_usage` 분류, `run_logs`·`verify_pins`·integrity 입력, `SELF_APPROVAL`·`rule_violation`, `phase_trace` 대체.
- 이 중 `budget_ledger`, `run_logs`, pins, integrity는 모든 arm이 공유합니다. 고치면 기존 62 run을 재채점한 값이 달라질 수 있습니다.

**in-flight run**
- 진행 중인 chain step은 이전 run의 kit 사본을 씁니다(A:1071). 그래서 영향이 없습니다.
- 새로 prepare하는 B/C/S/R은 `--kit .`를 씁니다(A:3). 남은 칸은 기존 commit으로 `--kit`을 고정해야 합니다.
- 사용자 프로젝트에서 진행 중인 run은 pin에 정의 원문이 있으면 정의를 복구할 수 있습니다(workflow_pin.py:90-91). 원문이 없는 legacy pin은 YAML 파일이 필요합니다(:72-89). 어느 경우든 runner 코드가 없으면 계속할 수 없습니다.
- branch 정책은 아직 정해지지 않았습니다(ISSUE-468.md:233).

**AGENTS.md 불변식**
- DESIGN은 세 가지를 대체합니다: "YAML이 단일 원천", "runner가 routing 권위", "kit-mjs는 start/status/next/advance를 Python CLI에 넘김".
- "2+ reviewer가 없으면 approve 불가"와 DESIGN의 "독립 리뷰 verdict"(reviewer 수 미정)가 충돌합니다.
- 경계 2규칙, 좁은 lifecycle 면제, launcher 특권 1개는 F10 조건을 지키면 유지할 수 있습니다.

## 4. 후보 비교

| 선택지 | harness 변경 | 위조 내성 | 공정성 | 비용/run | 판정 |
|---|---|---|---|---|---|
| ① 원안(daemon, N worker, DONE 후 leader 갱신) | 대 | — | 채점 tree가 없음 | — | 불가 |
| ② 단일 turn bare형: 에이전트가 `af`를 실행, turn 안에서 block, 사람 승인 없음 | 중(worker 회계, 채점 규칙) | 낮음(ledger와 로그가 rw) | F4 확장 후 가능 | $7–12 | 조건부 |
| ③ runner 호환 겉면: `status_json`과 token 승인, integration worktree가 유일한 run state | 소(승인 루프와 `select_checkout` 재사용) + F4 | 중 | 가능 | $7–12 | ②보다 낫지만 "runner 버림"과 충돌 |
| ④ harness가 Controller: drive가 `next()`와 각 worker를 별도 sandbox call로 실행, ledger는 run dir(ro) | 대(병렬 sandbox, 300–600행 [INFERENCE]) | 높음 | worker별 stream으로 비용 측정 | $8–15 | arm과 제품이 달라 외부 타당성이 낮음 |
| ⑤ **놓친 선택지**: V + ledger gate, N=1. V의 Stop hook에 criteria↔evidence 대조와 검증 재실행을 넣고, compact 직후 hook으로 `render(ledger)`를 다시 주입 [INFERENCE: `-p`에서 동작하는지 미확인] | 최소(GATE_ARMS 패턴, A:668-700) | V 수준(스크립트와 config가 ro) | V/VK와 1:1 대조 가능 | $5–7 [INFERENCE] | **먼저** |
| ⑥ **놓친 선택지**: 병렬만 떼어낸 별도 arm | ② 또는 ④ 필요 | — | ⑤ 결과가 나온 뒤 | — | 나중 |

## 5. 우선순위 재제안

**먼저**
1. 사전등록을 개정합니다. 새 arm의 N=1, 승인 규칙, 채점 tree, `EVAL-STATUS` 매핑, 비용 항목을 정합니다. R은 그대로 둡니다.
2. ⑤를 구현합니다. 1단계 칸은 천장이므로, 누락이 나온 웹 chain 2단계·앱 chain·웹 L에서 잽니다.
3. 채점 tree를 "integration worktree = 유일한 run-state worktree"로 고정합니다.

**잘라낼 것**
- daemon, heartbeat·mailbox 흡수
- Codex worker
- 라우터의 조합 선택
- 모든 스킬의 arm 평가
- #409 기간 중 runner·YAML 삭제
- glob 단위 write_scope sandbox

**합칠 것**
- Evidence hook과 V gate: 검증 명령은 harness가 고정하고 재실행합니다.
- ledger와 `.agent-flow/runs/<id>`: chain 규칙을 그대로 적용받습니다.
- integration worktree, 채점 checkout, runner-state worktree를 하나로 합칩니다.

## 6. 미검증 항목

- `integrity.py`, `claude_usage.py`, `sandbox.py`, `completion.py`의 원문은 보지 못했습니다. docstring과 호출부만 보고 판단했습니다(F4, F7).
- 실험 브랜치에 Linux provider backend(#422)가 있는지 확인하지 못했습니다.
- `-p` 모드에서의 Bash 최대 timeout, background 프로세스, compact 관련 hook 동작은 확인하지 않았습니다. auto 권한 분류기가 중첩 `claude -p`를 허용하는지도 모릅니다.
- OYG 과제의 포트가 고정인지 확인하지 않았습니다. G가 채점 tree의 hidden check 비율인지도 확인하지 않았습니다. "seed가 채점되면 G≈0"이라는 판단은 이 전제에 기댑니다.
- 비용 모델은 가정에 기댑니다: controller 비중 30–50%, worker bootstrap 60–150k 토큰, poll 횟수.
- 실행한 것: 로컬 `claude --help`(2.1.310, `--session-id`·`--safe-mode`·`--bare` 확인), `/tmp/af468-h`의 계산 스크립트 2개, repo grep/wc. 테스트·빌드는 실행하지 않았습니다.