**1. 핵심 판정**

**Request Changes — 조사 기록으로는 유효하지만, 구현 착수용 실행 계약은 아직 부족합니다.**
가장 큰 공백은 제어기 교체 자체보다 **전이 권위, 부모 제어 권한, 이전 attempt의 쓰기 차단, 실행 버전 고정**입니다.
먼저 기존 runner 위에서 두 CLI의 동일한 장애 시험을 통과시키고, 그 결과로 Temporal 도입 범위를 결정해야 합니다.

**2. Findings 표**

기준 커밋은 `b421c9771eabb24482b78865cba163c17a382318`로 확인했습니다. 아래 `[INFERENCE]`는 관찰한 코드에서 도출한 미래 설계 위험이며, 실행 재현 결과가 아닙니다.

| severity | 위치 | 이슈의 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|
| **high · F1** | §5 제어기 후보 판단, 부록 D Temporal 조합 | 동일 phase 전이를 Temporal과 runner가 각자 결정하지 않는다. | **결정 주체뿐 아니라 commit 주체도 정해야 합니다.** 현재 runner는 journal 기록, artifact 무효화, cursor 저장, 중단된 전이 복구까지 소유합니다. [runner.py:1391](/private/tmp/af468/repo/src/agent_flow/runner.py:1391), [runner.py:1615](/private/tmp/af468/repo/src/agent_flow/runner.py:1615). 기존 author 프롬프트도 `next_command` 실행을 지시합니다. [base.py:205](/private/tmp/af468/repo/src/agent_flow/adapters/base.py:205). **[INFERENCE]** runner를 Activity로 감싸면 local commit 성공 뒤 Activity 응답이 유실되어 두 상태 저장소의 복구 판단이 갈릴 수 있습니다. | phase route·cursor·task 배정·attempt·취소·완료별로 단일 writer를 지정합니다. Temporal이 phase 권위를 가져가면 runner는 검증·계산만 수행해야 합니다. runner가 child run 권위를 유지한다면 Temporal은 child 실행 단위만 조율하고, 중복 명령은 `command_id`로 조회·조정해야 합니다. |
| **high · F2** | §5 실행 식별·연결, M1·M4·M5 | 부모 세션이 여러 workspace의 작업자 권한을 번갈아 주장하지 않는다. | 원칙은 맞지만 **부모의 조회·배정·취소 통로가 없습니다.** 현재 `status` 출력도 host binding을 만듭니다. 이를 검증하는 테스트도 있습니다. [host_write_boundary.py:530](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:530), [test_host_write_boundary.py:238](/private/tmp/af468/repo/tests/test_host_write_boundary.py:238). bound 세션의 다른 run 연결은 거부되고, 자기 `abort` 특권과 foreign checkout 제한도 좁습니다. [host_write_boundary.py:587](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:587), [cli.py:2715](/private/tmp/af468/repo/src/agent_flow/cli.py:2715). **[INFERENCE]** 부모가 기존 host 명령을 그대로 사용하면 첫 child 조회 뒤 다음 child 제어가 막힐 수 있습니다. | worker host-session과 controller identity를 분리합니다. 부모는 run별 권한이 제한된 control API로 관찰·시작·취소합니다. lifecycle 예외 확대나 세션 ID 바꿔치기로 해결하지 않습니다. |
| **high · F3** | §2 stale 검사, §5 attempt·늦은 응답, M3 | 이전 attempt 응답을 현재 완료로 채택하지 않으며, 살아 있는 이전 writer를 처리한다. | 현재 binding에는 `attempt`나 fencing epoch가 없습니다. 유효성은 checkout·runtime·run 조합으로 판단합니다. [host_write_boundary.py:611](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:611), [host_write_boundary.py:1435](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:1435). artifact는 phase별 고정 경로이고 stale 검사는 mtime을 사용합니다. [runner.py:2488](/private/tmp/af468/repo/src/agent_flow/runner.py:2488), [runner.py:2753](/private/tmp/af468/repo/src/agent_flow/runner.py:2753). **[INFERENCE]** 이전 worker가 새 attempt 이후 파일을 쓰면 결과 거부만으로 파일 오염을 막을 수 없습니다. | 쓰기 권한 차단과 결과 채택 차단을 별도로 정의합니다. attempt별 immutable artifact와 `(task, attempt, plan_revision, workspace_generation, digest)`를 검증합니다. 쓰기 fencing을 강제하지 못하면 새 attempt에 새 공간을 주고, 이전 실행의 종료·격리가 확인되기 전 공간을 재사용하지 않습니다. |
| **high · F4** | §5 기존 workflow/kit 호환, M1·M8, §11 | 기존 실행은 고정된 workflow/kit과 계속 호환된다. | **workflow pin과 실행 환경 전체의 pin은 다릅니다.** runner는 pinned workflow를 읽지만 profile은 현재 kit/config에서 다시 해석합니다. [runner.py:486](/private/tmp/af468/repo/src/agent_flow/runner.py:486), [runner.py:494](/private/tmp/af468/repo/src/agent_flow/runner.py:494). CLI의 kit freshness 호출은 경고 경로입니다. [cli.py:904](/private/tmp/af468/repo/src/agent_flow/cli.py:904). 기존 테스트가 보장하는 것은 YAML 정의와 이전 evidence 보존입니다. [test_workflow_pin.py:75](/private/tmp/af468/repo/tests/test_workflow_pin.py:75). **[INFERENCE]** 같은 YAML로 재개해도 Python·profile·hook 변경으로 판단이 달라질 수 있습니다. | M1에서 runtime·workflow·profile·skill·hook·adapter 버전의 고정 범위를 명시합니다. 구 runtime 병행 보존 또는 불호환 재개 차단 중 정책을 선택합니다. 호환 계약은 M8까지 미루지 않습니다. |
| **high · F5** | §5 plan revision, M5→M6 | 수정·추가는 새 revision으로 기록하고 오래된 결과를 거부한다. | **이미 채택된 결과와 그 결과를 사용한 downstream 작업**의 무효화 규칙이 없습니다. 현재 선형 전이는 되돌아가는 구간의 artifact와 phase 승인을 무효화합니다. [runner.py:1348](/private/tmp/af468/repo/src/agent_flow/runner.py:1348), [runner.py:1768](/private/tmp/af468/repo/src/agent_flow/runner.py:1768). SPEC 변경에는 사용자 확인, 활성 workflow/pin에는 교체 금지 계약이 있습니다. [SKILL.md:35](/private/tmp/af468/repo/skills/agent-flow/SKILL.md:35), [SKILL.md:45](/private/tmp/af468/repo/skills/agent-flow/SKILL.md:45). **[INFERENCE]** replan이 acceptance criteria를 줄이거나 dependency를 바꿔도 기존 승인이 남을 수 있습니다. | dispatch 재배치, SPEC 변경, workflow 교체를 구분합니다. revision CAS, dependency 결과 digest, downstream 무효화, 승인 재사용 조건을 M1에서 정합니다. M5는 수동 replan도 검증하고, M6에는 LLM의 계획 제안 생성만 남깁니다. |
| **high · F6** | §2 adapter, M2·M3, §11 | 두 CLI의 `start/poll/resume/cancel/collect`를 조사하고 한 실행기로 내구성 PoC를 수행한다. | 현재 `Adapter` 계약은 `execute(...)->bool`입니다. [base.py:98](/private/tmp/af468/repo/src/agent_flow/adapters/base.py:98). reviewer는 Codex `--ephemeral`, Claude `--no-session-persistence`, 쓰기 금지로 실행됩니다. [multi_review.py:299](/private/tmp/af468/repo/src/agent_flow/multi_review.py:299), [multi_review.py:319](/private/tmp/af468/repo/src/agent_flow/multi_review.py:319), [multi_review.py:506](/private/tmp/af468/repo/src/agent_flow/multi_review.py:506). **[INFERENCE]** 둘째 CLI는 시작만 검증하고 첫째 CLI의 복구 성공을 공통 계약으로 일반화할 수 있습니다. | conversation resume, 살아 있는 process 재연결, 새 attempt 재실행, 결과 재수집을 별도 capability로 정의합니다. M2→M3 순서는 유지하되, M3 종료 전 crash·unknown·cancel 시험을 두 CLI 모두 수행합니다. |
| **medium · F7** | §2, §5 제어기 비교, 부록 D | runner 확장과 Temporal을 비교하며 Temporal의 장점으로 “전체 프로세스 내구성”을 제시한다. | 현재 lease는 TTL 임대가 아니라 `flock`입니다. journal 복구는 마지막 유효 전이를 마무리하며, 코드도 meta를 정본으로 설명합니다. [worktree_isolation.py:571](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:571), [runner.py:322](/private/tmp/af468/repo/src/agent_flow/runner.py:322), [runner.py:1571](/private/tmp/af468/repo/src/agent_flow/runner.py:1571). Temporal history는 workflow 상태를 복구하지만 CLI 내부 상태까지 자동 복구하는 계약은 아닙니다. [Temporal Event History](https://docs.temporal.io/encyclopedia/event-history). | 기능 이름 대신 controller crash·worker crash·재부팅·host loss·partition별 복구 범위를 비교합니다. “전체 프로세스 내구성”을 “workflow 실행 상태의 내구성”으로 좁히고, CLI 재실행·재접속 보장은 별도로 표시합니다. |
| **medium · F8** | §5 완료 범위, M5·M6 | 기존 workflow를 선택하되 자동 분해가 merge 권한을 만들지 않는다. | 계획 필드에는 child의 완료 방식과 publication owner가 없습니다. 현재 `development`는 `local-handoff`이고, `default`는 별도 merge 승인과 runner 소유 cleanup을 포함합니다. [development.yaml:3](/private/tmp/af468/repo/src/agent_flow/workflows/development.yaml:3), [default.yaml:676](/private/tmp/af468/repo/src/agent_flow/workflows/default.yaml:676), [default.yaml:700](/private/tmp/af468/repo/src/agent_flow/workflows/default.yaml:700). **[INFERENCE]** 부모 workflow를 child에 복제하면 각 child가 publication까지 수행하거나, child handoff를 부모 완료로 오인할 수 있습니다. | 계획에 `completion_disposition`, integration owner, publication owner를 넣습니다. 초기 child는 local-handoff로 제한하고 통합 run만 publication을 소유합니다. 기존 workflow의 phase를 임의로 생략하지 않습니다. |
| **medium · F9** | §5 workspace provider, M1·M8, 부록 D | workspace와 worker adapter를 분리해 교체 가능하게 만든다. | 현재 workspace 인가는 단순 경로가 아니라 linked worktree 등록과 Git common dir에 결합돼 있습니다. [host_write_boundary.py:1140](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:1140), [worktree_isolation.py:1259](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:1259), [worktree_isolation.py:1284](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:1284). **[INFERENCE]** clone/VM을 경로 공급자로만 추가하면 기존 소유권 검증을 통과하지 못하거나 우회하게 됩니다. | provider 계약에 allocation identity, 소유권 증명, runtime 위치, 인가·폐기 주체를 포함합니다. 공간 교체보다 먼저 신뢰 모델을 정하고 설치된 hook까지 포함한 연결 실험을 수행합니다. |
| **medium · F10** | M0, §11 독립 리뷰 | 실제 Claude/Codex 두 CLI의 독립 리뷰를 완료한다. | 요구 자체는 맞지만 **기존 multi-review 성공과 다른 종료 조건**입니다. 현재 충분성 검사는 subprocess 수이고, 단일 provider의 여러 angle도 승인될 수 있습니다. [multi_review.py:192](/private/tmp/af468/repo/src/agent_flow/multi_review.py:192), [test_reviewer_launch_policy.py:449](/private/tmp/af468/repo/tests/test_reviewer_launch_policy.py:449). **[INFERENCE]** 기존 승인 evidence를 재사용하면 M0의 두 종류 CLI 조건을 충족했다고 오인할 수 있습니다. | M0 전용 기록에 `providers={claude,codex}`, 동일 issue/base digest, CLI 버전, 실제 요청 성공, 독립 결과, 상충 지적의 처분을 요구합니다. 기존 runtime review 정책을 자동 변경하지 않습니다. |
| **high · F11** | §1 독립 run 격리, M4, §10 | 한 run의 실패·취소가 다른 독립 run을 오염시키지 않는다. | 정상 실패 외에 **공용 상태 손상**이 빠져 있습니다. checkout survey는 여러 active run을 읽고, 복수 claim·소유권 불일치·JSON 손상에서 예외를 냅니다. [host_write_boundary.py:1095](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:1095), [host_write_boundary.py:1341](/private/tmp/af468/repo/src/agent_flow/core/host_write_boundary.py:1341). shell guard는 판정기 오류를 exit 2 차단으로 바꾸지 않습니다. [guard-host-worktree.sh:49](/private/tmp/af468/repo/scripts/hooks/guard-host-worktree.sh:49). **[INFERENCE]** A의 상태 손상이 B의 보호 판정까지 실패시킬 수 있습니다. | M4에 registry·active marker·binding 손상을 넣습니다. 특정 run의 신뢰 실패가 다른 run의 보호를 제거하지 않도록 장애 범위를 정의합니다. shell 해석 불확실성과 저장된 상태의 손상을 구별합니다. |
| **medium · F12** | M0–M6 결과물, §10 측정, §11 완료 기준 | 미지원 기능과 장애 처리 한계를 기록하고 측정 결과로 채택한다. | 완료 기준은 “명시”, “기록”, “검증” 중심입니다. 필수 capability의 최저선, 허용되지 않는 결과, 비교 표본과 채택 기준이 없습니다. [ISSUE-468.md:237](/tmp/af468/ISSUE-468.md:237). **[INFERENCE]** 핵심 재개·취소가 동작하지 않아도 한계를 기록한 조사 완료와 제품 계약 충족이 섞일 수 있습니다. | 조사 완료와 운영 모드 승인 기준을 분리합니다. 필수 기능 미지원은 해당 모드 비활성화로 연결합니다. 거짓 완료·무권한 전이·stale 결과 채택은 허용하지 않고, 복구 시간·비용·개입량은 실험 전에 판정 기준을 정합니다. |

현재 runner를 과소평가하는 반박도 피해야 합니다. journal에는 파일·부모 디렉터리 `fsync`가 있고, 전이에는 source attempt 검사가 있습니다. 독립 run의 lock 분리, 중단 전이 복구, 반복 복구의 멱등성을 다루는 테스트도 존재합니다. [runner.py:1403](/private/tmp/af468/repo/src/agent_flow/runner.py:1403), [runner.py:1512](/private/tmp/af468/repo/src/agent_flow/runner.py:1512), [test_run_cursor_and_transitions.py:259](/private/tmp/af468/repo/tests/test_run_cursor_and_transitions.py:259). 이는 **기존 복구 자산**이며 새 엔진 도입의 비교 기준이어야 합니다.

**3. 영향 범위**

**[INFERENCE]** 각 후보가 실제 구현으로 이어질 때 필요한 변경 범위입니다.

| 후보 방향 | 현재 모듈·계약 | 설치 자산·in-flight run·불변식 |
|---|---|---|
| runner 확장 | `runner.py`의 task/attempt 관리, `Adapter`와 worker 실행 계약 분리, binding·CLI control 경계 추가 | 기존 YAML·gate·승인 경로를 보존하기 쉽습니다. 새 메타데이터와 구 run의 호환 정책은 필요합니다. runner 라우팅 권위는 유지할 수 있습니다. |
| Temporal + 검증 로직 | phase 권위를 이전할지, child run 바깥 조율만 맡길지 먼저 선택해야 합니다. local meta와 history의 관계, 중복 명령 처리도 필요합니다. | launcher·설치 Python·host 진입 경로에 engine 선택이 들어갑니다. 기존 run은 시작 당시 엔진으로 끝나야 합니다. 권위 이전을 선택하면 `AGENTS.md`와 YAML의 runner 권위 설명도 함께 바뀝니다. |
| Deep Agents + LangGraph | 계획 생성만 연결하면 입력 adapter 중심입니다. graph가 실행까지 소유하면 route·gate·승인·evidence 계약을 다시 연결해야 합니다. | graph checkpoint와 Agent Flow cursor를 동시에 완료 정본으로 둘 수 없습니다. 구 run과 새 graph 실행의 저장·설치 경로를 구분해야 합니다. |
| Agno / Mastra | team/workflow 상태와 Agent Flow의 run 상태 사이에 명령·결과 변환이 필요합니다. | framework storage를 도입해도 기존 hook·SPEC·review evidence는 자동 이전되지 않습니다. framework·storage 버전도 복구 호환 범위에 포함해야 합니다. |
| Hermes / Prime / Hive + 외부 제어기 | worker 역할로 제한하면 실행 adapter에 집중할 수 있습니다. 위임·종료 판단까지 맡기면 외부 제어기와 권위가 겹칩니다. | 자체 세션·설정·메모리 수명과 Agent Flow의 run 수명을 분리해야 합니다. host session을 controller identity로 재사용해서는 안 됩니다. |
| 위 구조 + 별도 개선 루프 | 제어 상태를 바꾸지 않고 실험 결과와 다음 실행의 설정 선택만 연결하는 경계가 가능합니다. | 채택된 skill·prompt·hook 변경은 설치 자산과 실행 버전에 영향을 줍니다. 실행 중인 run을 개선 결과에 따라 자동 갱신하면 F4 문제가 생깁니다. |

공통으로 보존할 불변식은 명확합니다. YAML은 phase 정의의 단일 원본이고 runner는 현재 라우팅 권위입니다. 사전 차단은 두 규칙이며 lifecycle 면제와 자기 `abort` 특권은 좁게 유지해야 합니다. 새 checkout 선택 옵션도 검사를 거쳐야 합니다. [AGENTS.md:23](/private/tmp/af468/repo/AGENTS.md:23), [AGENTS.md:38](/private/tmp/af468/repo/AGENTS.md:38), [test_worktree_isolation.py:2184](/private/tmp/af468/repo/tests/test_worktree_isolation.py:2184).

설치 영향은 Python 코드에 그치지 않습니다. `bind-host-worktree.py`, `guard-host-worktree.sh`, `worktree-tripwire.py`, 명령 실행 증거 hook, Claude/Codex/OMP의 entry skill을 함께 봐야 합니다. 현재 entry는 활성 run 발견만으로 다른 작업을 진행하지 않도록 합니다. [SKILL.md:15](/private/tmp/af468/repo/skills/agent-flow/SKILL.md:15), [SKILL.md:21](/private/tmp/af468/repo/skills/agent-flow/SKILL.md:21).

주석 정책을 유지하더라도 child 성공값 하나로 기존 phase evidence를 대체할 수 없습니다. 검사 owner가 다르면 의무를 열린 상태로 남기는 계약이 이미 있습니다. [comment-authoring-discipline/SKILL.md:73](/private/tmp/af468/repo/skills/comment-authoring-discipline/SKILL.md:73).

**4. 후보 비교**

아래 장단점과 채택 판단은 **[INFERENCE]**입니다. 외부 기능은 확인한 공식 자료 범위만 사용했습니다.

| 옵션 | 장점 | 위험·판단 |
|---|---|---|
| **현재 runner 확장** | 기존 route·gate·승인·pin과 회귀 테스트를 직접 비교할 수 있습니다. | 원격 worker 감시와 durable dispatch를 계속 직접 구현할 비용이 있습니다. 그래도 현재 요구의 어떤 부분이 실제로 부족한지 측정하기 위한 기준 구현으로 가장 적합합니다. |
| **Temporal + Agent Flow** | workflow history 기반 복구와 장기 조율을 활용할 수 있습니다. [공식 history 설명](https://docs.temporal.io/encyclopedia/event-history). | CLI의 살아 있는 프로세스, 파일 쓰기 권한, 결과 수집은 별도입니다. Activity 취소 전달도 heartbeat에 의존합니다. [공식 Activity 실패·취소 설명](https://docs.temporal.io/encyclopedia/detecting-activity-failures). 실행 계약 없이 엔진부터 바꾸면 F1·F3을 다른 저장소로 옮기는 데 그칩니다. |
| **Deep Agents + LangGraph + workspace/runtime** | 계획·위임을 제공하는 harness와 graph runtime을 활용하는 후보입니다. [Deep Agents 공식 저장소](https://github.com/langchain-ai/deepagents). | Claude/Codex CLI를 공통 worker로 유지하려는 목표와 별도로, agent 내부 구현까지 교체하는 선택입니다. 계획 제안자로만 시험하면 변경 범위를 줄일 수 있습니다. |
| **Agno / Mastra** | team과 workflow를 함께 평가할 수 있습니다. | 같은 묶음으로 점수화하면 안 됩니다. Agno 문서는 checkpoint별 저장 단위를 구분하고 `tools`를 미지원으로 표시합니다. [Agno Team](https://docs.agno.com/reference/teams/team). Mastra는 store에 따라 fencing 보장이 달라집니다. [Mastra durable agents](https://github.com/mastra-ai/mastra/blob/main/docs/src/content/en/docs/harness/durable-agents.mdx). 버전·storage·복구 단위를 고정한 별도 후보로 비교해야 합니다. |
| **Hermes / Prime / Hive + 외부 제어기** | 지속 세션·위임을 worker 내부 구현으로 활용할 가능성이 있습니다. | 세 제품의 복구 보장을 하나로 취급할 근거는 부족합니다. Prime의 terminal detach 생존과 Hive의 queen·worker·tracker 구조는 문서로 확인했지만, 이것이 Agent Flow의 승인·DAG 완료 계약과 같지는 않습니다. [Prime](https://github.com/PrimeIntellect-ai/prime-agent), [Hive architecture](https://github.com/aden-hive/hive/blob/main/docs/architecture/README.md). Hermes의 세부 복구 계약은 이번 리뷰에서 검증하지 못했습니다. |
| **별도 Harness² 방식 개선 루프** | 실행 엔진 선택과 분리해 평가할 수 있습니다. | Slice A의 control/state 실패를 해결하는 대체재는 아닙니다. 이번 구현의 필수 경로에서 빼고, 실행별 버전 고정과 평가 산출물 형식만 먼저 합의하는 편이 적절합니다. |

이슈가 더 분명히 비교해야 할 옵션은 두 가지입니다.

- **runner + 작은 worker supervisor:** runner가 phase 권위를 유지하고 supervisor는 process handle·heartbeat·취소·결과 수집만 담당합니다. **[INFERENCE]** Temporal 없이 공통 worker 계약을 검증하면서도, 나중에 supervisor의 배정 저장소를 바꿀 여지를 남깁니다.
- **정적 계획으로 시작하는 제한된 병렬 실행:** 사람이 확인한 작은 DAG와 local-handoff child만 지원합니다. **[INFERENCE]** 자율 replan·원격 VM·메모리를 동시에 도입하지 않고도 독립 run과 fan-in의 핵심 위험을 검증할 수 있습니다.

CLI transport도 별도 선택 축입니다. Claude는 특정 session ID의 `--resume`, Codex는 `exec resume <SESSION_ID>`를 문서화합니다. Codex app-server에는 `thread/read`, `turn/interrupt`도 있습니다. [Claude 문서](https://code.claude.com/docs/en/headless), [Codex non-interactive](https://developers.openai.com/codex/noninteractive), [Codex app-server](https://developers.openai.com/codex/app-server). 따라서 “CLI가 재개를 못 한다”는 결론은 틀립니다. 다만 이 기능들이 **중단된 외부 효과의 안전한 재실행**까지 보장한다고 읽어서는 안 됩니다.

**5. 우선순위 재제안**

다음은 **[INFERENCE] 설계 제안**입니다.

1. **M0는 채택 판단을 막는 gate로 유지합니다.** 인증 실패를 성공으로 계산하지 않는 조건도 유지합니다. 다만 인증 문제 때문에 M1의 읽기 전용 계약 조사까지 막을 필요는 없습니다. 두 CLI 결과와 미해결 상충 지적을 남겨야 M0를 닫을 수 있습니다. 이번 보고서만으로 M0 전체 완료를 선언하면 안 됩니다.

2. **M1에 실행 계약의 어려운 부분을 모읍니다.** 권위별 writer, controller identity, attempt fencing, command 중복 처리, artifact identity, child 완료 방식, replan·승인 무효화, 버전 고정 범위를 먼저 결정합니다. M6의 계획 변경 계약과 M8의 호환 계약을 여기로 앞당깁니다.

3. **M2→M3 순서는 유지하되 하나의 검증 묶음으로 운영합니다.** M2에서 두 CLI의 capability와 transport 차이를 찾고, M3에서 동일한 실패 시나리오를 두 CLI에 적용합니다. `cancel_requested`와 종료 확인, conversation resume와 새 attempt를 구분해야 합니다. 미지원 기능은 기록만 하지 말고 배치 제한으로 연결합니다.

4. **M4는 정상 동시 실행보다 장애 범위에 집중합니다.** A가 취소되어도 B가 진행하는지뿐 아니라 A의 metadata 손상·hook timeout·잘못된 binding이 B의 보호를 약화시키는지 확인합니다. 활성 run 발견 시 새 독립 요청을 처리하는 entry 규칙도 이 단계 전에 준비해야 합니다.

5. **M5는 작은 정적 DAG로 검증합니다.** dependency의 결과 digest, fan-in의 정확한 입력 집합, child 재시도, 이미 사용한 결과의 무효화, 통합 결과의 별도 검증을 시험합니다. 단순히 child 수만 세어 합류해서는 안 됩니다.

6. **M6에는 계획 제안의 품질만 추가합니다.** 실행·권한 계약은 이미 있어야 합니다. LLM이 낸 계획은 동일 validator를 통과하고, SPEC 변경과 publication 권한 확대는 기존 승인 절차를 따라야 합니다.

7. **M7과 주석 정책 변경은 Slice A에서 잘라냅니다.** 상태·artifact·memory의 경계 정의는 남기되 메모리 엔진과 개선 루프의 가치 평가는 별도 작업으로 둡니다. M8은 마지막 채택·배포 판정으로 유지하되 설치·호환 실험은 M2부터 수행합니다.

§10에는 다음 control/state 반례를 명시적으로 추가해야 합니다. 기존 zombie writer·늦은 응답 시나리오를 반복하는 대신 **관찰할 결과**를 적어야 합니다.

- 같은 revision을 읽은 두 controller가 서로 다른 계획을 동시에 게시한다. 하나만 채택되어야 합니다.
- worker 시작은 성공했지만 handle 저장 전에 controller가 죽는다. 동일 시작 요청의 재전송이 중복 writer를 만들지 않아야 합니다.
- runner cursor는 전진했지만 Temporal Activity 응답은 유실된다. 재시도는 이미 적용된 명령을 식별해야 합니다.
- `collect`와 `cancel`이 동시에 도착한다. 결과 보존과 완료 승인은 구분되어야 합니다.
- dependency 결과가 교체됐는데 downstream의 완료·승인이 남아 있다. 영향받는 증거가 무효화되어야 합니다.
- 부모의 child 상태 조회가 writer binding을 만든다. control 경로는 worker 권한을 획득하지 않아야 합니다.
- 구 hook과 새 binding schema, 구 runner와 새 profile이 섞인다. 조용히 재해석하지 않고 정해진 호환 정책을 따라야 합니다.
- 한 run의 registry 손상이나 저장소 접근 실패가 다른 run에 전파된다. 보호 판정과 복구 경로가 어떻게 유지되는지 확인해야 합니다.

**6. 미검증/불확실 항목**

- 파일 수정·커밋·설치·GitHub 쓰기는 하지 않았습니다. 테스트 코드는 읽었지만 테스트, 두 native CLI 요청, 장애 주입은 실행하지 않았습니다.
- 공식 CLI 문서에서 확인한 기능이 이슈 조사 당시 설치 버전과 같은지는 확인하지 못했습니다. M2에서 바이너리 버전과 실제 응답을 고정해야 합니다.
- Temporal의 운영 비용, 원격 연결 장애 복구 시간, 서버·저장소 손실 조건은 측정하지 않았습니다.
- 외부 후보의 기본 설정만으로 임의 CLI 복구·파일 격리·Agent Flow 완료 계약을 충족한다는 근거는 확보하지 못했습니다.
- F1–F12의 미래 실패 경로는 설계 반례입니다. 현재 제품에서 모두 재현된 버그라는 뜻은 아닙니다.