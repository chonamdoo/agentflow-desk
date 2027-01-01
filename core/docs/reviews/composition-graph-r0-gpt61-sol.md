# §10 조립형 그래프 제안 r0 적대적 리뷰 — GPT-6.1-sol (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/composition-graph.md` r0. 처분은 r1 끝 처분표.

**r0는 수정 후 재리뷰가 필요합니다.** 정적 그래프·닫힌 코어 kind·고정된 DONE 계약은 채택할 수 있지만, 기본 그래프와 validator가 모순되고 증거 전달·장애 복구·플러그인 격리 의미가 아직 닫히지 않았습니다.

파일만 읽었습니다. 참조 코드는 실행·import하지 않았습니다. 아래의 확정된 문서 모순과 달리, 구현 선택에 따라 달라지는 공격 경로는 `[추정]`으로 표시했습니다.

1. **high / §3.3·§5 V08 / invocation별 증거 창을 그대로 적용하면 정상적인 전진도 막힌다.**

   **주장:** `spec`이 `spec.baselined`를 기록하고 `plan`으로 전진하면, 그 사실은 이미 `plan.node.entered` 이전에 있다. 그런데 `plan.requires`는 현 invocation 안의 adoption 또는 produces로만 충족된다. baseline·plan 같은 비receipt fact를 전달·adopt하는 규칙은 없다. `verify → review → spec_check → done`도 같은 문제를 가진다. 정적 V08의 “앞선 노드가 produce했다”와 런타임의 “현재 창 안에 있다”가 서로 다른 계약이다.

   **근거:** [제안:64](docs/design/proposals/composition-graph.md:64), [제안:199](docs/design/proposals/composition-graph.md:199), [V08:261](docs/design/proposals/composition-graph.md:261). r2 G23은 **receipt 캐시와 adoption**을 분리했으며 모든 선행 fact를 새 노드의 창에서 감추라는 결정은 아니다([r2:180](docs/design/proposals/stage1-gaps-recommendation.md:180)).

   **대안:** 노드 입력을 선행 fact의 seq로 명시적으로 바인딩한다. 일반 fact의 유효성, receipt의 재채택, 재진입에 따른 무효화를 분리하고, V08도 같은 입력 바인딩 규칙으로 검사한다. DONE은 모든 증거의 대상 sha·plan/spec revision·scope를 함께 확인한다.

2. **high / §2.4·§2.6 / 기본 `core-v2`가 자체 V07을 통과하지 못한다.**

   **주장:** `fan_out → integrate → conflict → fan_out` 순환에서 `conflict`는 rework key지만, 목적지 `fan_out`은 `collector: true`가 아니다. 정의상 이 엣지는 rework가 되지 않는다. 따라서 기본 그래프부터 “모든 순환에 rework 엣지 필요”를 위반한다. 이를 예외 처리하면 통합 충돌 재작업이 collector 상한을 우회한다.

   **근거:** [엣지 분류:112](docs/design/proposals/composition-graph.md:112), [기본 그래프:133](docs/design/proposals/composition-graph.md:133), [conflict route:143](docs/design/proposals/composition-graph.md:143), [V07:260](docs/design/proposals/composition-graph.md:260). 원문 guard는 실제로 상한을 검사하는 진입만 순환을 끊는 것으로 인정한다([원문 guard:429](references/v1@b421c977/tests/test_phase_workflow.py:429)).

   **대안:** conflict 재시도의 상한 소유자를 task 또는 fan_out으로 명시하고, 카운터·attempt 소비·gen 변경을 한 계약으로 정의한다. 기본 그래프가 수정 없는 validator를 통과하는 것을 채택 조건으로 둔다.

3. **high / §2.4·§5 V07·§7.6 / PR 이벤트 예외가 원문과 달라 정상 수리 루프를 거부한다.**

   **주장:** `ci_watch.comments → ci_fix`만 event이고, `ci_fix.exited → ci_watch`는 forward다. 그러므로 “event 엣지만으로 이루어진 순환”이라는 예외 조건은 정상적인 PR 수리 루프에도 성립하지 않는다. 모든 반환 엣지를 event로 바꾸는 것도 현재의 도출 규칙과 모순이다.

   **근거:** [제안:112](docs/design/proposals/composition-graph.md:112), [제안:352](docs/design/proposals/composition-graph.md:352). v1 실제 흐름은 이벤트로 수리 노드에 들어가고 `default`로 돌아온다([full-feature.yaml:762](references/v1@b421c977/workflows/full-feature.yaml:762), [반환:786](references/v1@b421c977/workflows/full-feature.yaml:786)). 원문 guard는 **지정된 이벤트 출발 엣지만 제거한 뒤** 남은 순환을 검사한다([원문 guard:438](references/v1@b421c977/tests/test_phase_workflow.py:438), [반례:513](references/v1@b421c977/tests/test_phase_workflow.py:513)).

   **대안:** rework 상한 엣지와 허용된 이벤트 엣지를 제거한 잔여 그래프가 DAG인지 검사한다. 모든 단순 순환을 열거할 필요도 없다. 이벤트 예외와 별도로 CI repair 상한·run fuel의 적용 여부를 명시한다.

4. **high / §3.1·§7.1 / 전이를 세 레코드로 기록하면서 부분 기록 복구를 정의하지 않았다.**

   **주장:** `node.exited` append 직후 제어기가 죽고 `edge.taken`·다음 `node.entered`가 없다면, projection에는 활성 invocation이 없다. 제시된 해석기는 `wait`를 반환한다. 역으로 일부 기록을 재실행하면 중복 진입·round 중복 소비가 가능하다. hash chain과 레코드별 CAS만으로는 이 전이의 원자성이 생기지 않는다.

   **근거:** [레코드 정의:189](docs/design/proposals/composition-graph.md:189), [전이 효과:328](docs/design/proposals/composition-graph.md:328). 정본의 저장 계약은 append 단위 CAS이며([정본:181](docs/design/agent-flow-v2-design.md:181)), 장애 뒤 같은 결정을 재생해야 한다([정본:381](docs/design/agent-flow-v2-design.md:381)).

   **대안:** 전이를 단일 `transition.committed` 레코드로 기록하거나, transition id와 부분 기록 완료 규칙을 정의한다. 각 append 사이 kill을 검증한다. spawn으로 이어지는 복구에서는 INV-4의 기존 token 폐기·pgid 종료 확인·reserve CAS를 그대로 선행 조건으로 둔다.

5. **high / §4.2·§5 V18·§7.4 / argv 검사로 플러그인의 모델 호출 금지를 보장할 수 없다.**

   **주장:** `[추정]` T2의 `uv run my-check`가 내부에서 provider CLI를 spawn하거나 HTTP로 모델 API를 호출하면, V18의 “argv가 provider CLI인가” 검사를 통과한다. 그 호출은 `agent_step|review` 밖에서 발생하므로 비용 선기록도 없다. lockfile과 receipt 스키마는 이 행위를 금지하지 않는다.

   **근거:** [T2 계약:224](docs/design/proposals/composition-graph.md:224), [V18:271](docs/design/proposals/composition-graph.md:271), [비용 제외 단정:346](docs/design/proposals/composition-graph.md:346). 정본의 기본 네트워크는 `inherit`다([정본:371](docs/design/agent-flow-v2-design.md:371)). 모든 제어기 spawn 모델 호출의 비용 기록은 [AGENTS.md:29](AGENTS.md:29)의 계약이다.

   **대안:** T2에 자격증명·provider state를 주지 않고 네트워크를 차단하는 실행 계약을 둔다. 모델 호출이 필요한 확장은 제어기 broker를 통해 비용을 먼저 기록하게 한다. 강제할 수 없다면 “두 kind만 모델을 호출한다”는 보장과 비용 완전성 주장을 철회해야 한다. 명령별 사전 차단표를 추가하는 해결은 피한다.

6. **high / §4.2·§11 / verify sandbox를 그대로 쓰면 제3자 플러그인의 읽기·유출 경계가 없다.**

   **주장:** `[추정]` 악성 T2 노드는 verify profile의 `/` 읽기 권한으로 사용자 자격증명 파일을 읽고, `network: inherit`에서 외부로 보낼 수 있다. HOME 쓰기 비허용과 tree/security digest bracket은 읽기·유출을 검출하지 못한다. “sandbox 안”과 “lockfile로 provisioning”을 신뢰 등급의 충분조건처럼 취급하면 안 된다.

   **근거:** [플러그인 sandbox:224](docs/design/proposals/composition-graph.md:224), [공격면 통제:443](docs/design/proposals/composition-graph.md:443). 재사용하는 profile은 `/` read를 허용한다([r2:91](docs/design/proposals/stage1-gaps-recommendation.md:91)). 정본 I4는 worker로의 비밀 전파 방지를 요구한다([정본:30](docs/design/agent-flow-v2-design.md:30)).

   **대안:** T2 전용으로 checkout·필수 toolchain·scratch만 보이는 파일시스템과 네트워크 정책을 정의한다. 설치 출처·digest 무결성과 실행 권한을 별도 축으로 표시한다. 현재 profile을 유지하려면 T2를 명시적으로 신뢰한 프로젝트 코드로 제한하고 잔여 위험을 적는다.

7. **high / §6.1·D-G6 / 미측정 `core-stage1`의 자동 default는 원칙 6의 직접적인 예외다.**

   **주장:** “유일한 내장”이라고 이름을 설명해도, 실제 `start`가 옵션 없이 선택하는 것은 제품 기본값이다. L1이 그래프를 쓰지 않는다는 사실은 ledger 제품의 이 조합이 측정됐다는 근거가 아니다.

   **근거:** [자동 선택·측정 면제:283](docs/design/proposals/composition-graph.md:283), [D-G6:464](docs/design/proposals/composition-graph.md:464). 이는 [정본 원칙 6:52](docs/design/agent-flow-v2-design.md:52), [AGENTS.md:30](AGENTS.md:30)과 충돌한다.

   **대안:** 측정 전에는 내장 그래프도 명시적 선택이 필요한 experimental/candidate로 제공한다. bootstrap 예외가 필요하면 원칙 6의 **계약 변경**으로 심의하고 원장·정본에 기록한다. 단어의 의미를 바꿔 유지로 처리하지 않는다.

8. **high / §2.1·§4.1·§6.2 / 측정 식별자가 실제 실행 조합을 충분히 식별하지 않는다.**

   **주장:** 측정 단위를 전개 그래프 digest 하나로 정하지만, node type digest는 별도 map이며 policy는 CLI·profile과 합쳐진다. `[추정]` 전개본에 node type 내용이 포함되지 않으면 동일 그래프 digest 아래에서 판정기 구현을 교체할 수 있다. 또한 같은 그래프로 `integrity=block → warn`이나 attempt 상한을 바꿔도 측정 상태를 그대로 사용할 수 있다. 실행 pin과 측정된 treatment의 동일성은 다른 문제다.

   **근거:** [pin 구조:54](docs/design/proposals/composition-graph.md:54), [policy 병합:215](docs/design/proposals/composition-graph.md:215), [측정 단위:295](docs/design/proposals/composition-graph.md:295). 정본은 조합·스킬의 사전등록 측정을 요구한다([정본:52](docs/design/agent-flow-v2-design.md:52)).

   **대안:** 측정 manifest에 전이적 정의 closure와 측정 대상 policy/profile 조건을 넣는다. 그 manifest digest에만 default 자격을 부여한다. 허용 가능한 설정 변화는 사전등록된 범위로 명시한다.

9. **high / §2.5·§7.6·§8 / DONE 이전 CI 수리와 DONE 이후 push의 실행 순서가 닫히지 않는다.**

   **주장:** 새 run에서 `ci_watch`를 DONE 전에 두면, push가 DONE 이후라 해당 sha의 PR check가 아직 없다. DONE 뒤에 두면 “DONE 뒤 레코드는 상태를 바꾸지 않는다”와 충돌하고, 수정된 sha의 재검증·재완료를 표현할 수 없다. 기존 PR을 보는 경우에도 최초 push와 이후 수정 push의 주체·권한·완료 증거 갱신 규칙이 빠져 있다.

   **근거:** [DONE 이후 push:120](docs/design/proposals/composition-graph.md:120), [ci_watch 의미:352](docs/design/proposals/composition-graph.md:352), [v1 PR 루프 이관:369](docs/design/proposals/composition-graph.md:369). 정본도 push를 DONE 뒤로 둔다([정본:251](docs/design/agent-flow-v2-design.md:251)).

   **대안:** 로컬 완료와 PR lifecycle의 경계를 먼저 결정한다. 정본 경계를 유지한다면 PR 수리는 이전 완료물을 입력으로 받는 별도 run으로 처리하는 것이 단순하다. 한 run에 넣으려면 publish·수정·재검증 상태와 관련 계약을 먼저 개정한다.

10. **medium / §2.3·§5 V13 / 닫힌 문법만으로 술어의 전역성과 결정성이 완성되지는 않는다.**

    **주장:** `fact(evidence.ci).conclusion`을 평가할 때 아직 fact가 없거나, 스키마상 선택 필드가 없을 때의 값·비교 결과가 없다. `count()`는 `since=run`을 지원하지만 `fact()`에는 그 문법이 없다. `and/or` 우선순위도 명시되지 않았다. 따라서 “로드 시 타입 검사하므로 런타임 평가 오류가 없다”는 결론은 성립하지 않는다. `[추정]` 진입점별 예외 처리 차이는 #38 판정 불일치로 이어질 수 있다.

    **근거:** [문법·창·오류 부재 주장:98](docs/design/proposals/composition-graph.md:98), [V13:266](docs/design/proposals/composition-graph.md:266). #38은 같은 함수를 호출하는 것뿐 아니라 같은 route·gate 판정을 요구한다([대응표:201](docs/regression-ledger/v2-mapping.md:201)).

    **대안:** missing 값, 필드 부재, 연산자 우선순위, count의 scope/window, schema별 필드 접근을 명세한다. 초기에는 `exists`와 명시적 입력 fact의 enum 비교만 허용하는 편이 작다.

11. **medium / §5 V04 / 정상적인 trailing default를 오류로 규정했다.**

    **주장:** V04는 마지막 엣지가 무조건 default여야 한다면서, 곧이어 “`when` 있는 엣지 뒤에 `when` 없는 엣지가 또 오면 오류”라고 한다. 그대로 구현하면 §2.3의 대표 예시부터 거부한다.

    **근거:** [정상 예시:89](docs/design/proposals/composition-graph.md:89), [V04:257](docs/design/proposals/composition-graph.md:257).

    **대안:** “무조건 엣지가 마지막이 아니거나, 무조건 엣지 뒤에 다른 엣지가 있으면 오류”로 고친다. 이는 중복 YAML 키 검사와 별개의 순서 검사다.

12. **high / §8.4 / 지원 범위 밖 정의를 v1 runner로 보내는 자동 fallback은 검증 실패의 출구가 된다.**

    **주장:** “범위 밖 키가 있으면 `v1_only`로 표시해 v1 runner로 보낸다”는 규칙은, 거부해야 할 v2 정의와 명시적으로 선택한 legacy workflow를 구별하지 않는다. `[추정]` custom 정의의 미지원 키 하나가 marker gate·옛 cursor·옛 완료 의미를 가진 실행 경로로 전환시키면, v2의 고정 DONE 계약과 자기 신고 증거 금지를 우회한다. B/C/D 보존은 이런 자동 전환을 요구하지 않는다.

    **근거:** [자동 fallback:388](docs/design/proposals/composition-graph.md:388), [원래의 미지 키 거부:382](docs/design/proposals/composition-graph.md:382), [AGENTS.md:24](AGENTS.md:24). #224 원문 guard는 잘못된 pin에서 fallback과 기존 증거 변경을 모두 거부한다([원문 guard:171](references/v1@b421c977/tests/test_workflow_pin.py:171)).

    **대안:** legacy 실행은 별도 명시적 엔진 선택과 고정된 arm 정의에만 허용한다. v2 loader의 schema·capability·pin 오류는 엔진 전환 없이 종료한다. invalid pin 승인 거부는 모든 승인 진입점에서 유지한다([승인 guard:433](references/v1@b421c977/tests/test_t6_run_pin.py:433)).

13. **medium / §9·D-G1·§10 / 1단계에 범용 해석기가 필수라는 논거가 과도하다.**

    **주장:** invocation id와 순수 전이 함수는 선형 상태 기계에도 넣을 수 있다. #38·#178·#224가 요구하는 것은 공통 판정·cap 차단·pin 보존이며 임의 그래프 해석기가 아니다. 제안은 `when`을 5단계로 제외하면서도 문법·V13 구현을 1단계에 요구한다. “7노드라 if 사다리보다 길지 않다”는 비용 주장은 근거가 없다.

    **근거:** [1단계 범위·논거:400](docs/design/proposals/composition-graph.md:400). 대응표는 1단계 계약과 5단계 임의 그래프 검증을 명시적으로 나눈다([#38·#178:201](docs/regression-ledger/v2-mapping.md:201), [#287:209](docs/regression-ledger/v2-mapping.md:209)). 정본 1단계는 이미 격리·증거·복구 구현을 포함한다([정본:524](docs/design/agent-flow-v2-design.md:524)).

    **대안:** 1단계에는 invocation id·공통 `next()`·전이 기록 복구·내장 전이표만 둔다. 사용자 그래프, 술어, 전개, registry 검사는 5단계에 추가한다. 이 방식도 처음부터 ledger schema에 필요한 식별자를 넣을 수 있다.

추가로, `candidate`는 K8에서 harness principal만 허용하지만 V15·§6.3은 `--allow-candidate`를 허용합니다([K8:23](docs/design/proposals/composition-graph.md:23), [V15:268](docs/design/proposals/composition-graph.md:268)). 하나로 결정해야 합니다. 이것만으로 default 승격 우회가 증명되지는 않으므로 위 high 항목과는 구분합니다.

사전 차단 2규칙·lifecycle 4동사·메모리 엔진 비도입은 제안에서 명시적으로 유지합니다. 별도의 직접 위반은 확인하지 못했습니다. #300의 중복·비문자열·merge 키 거부 방향도 적절합니다. 다만 node type·subgraph·manifest까지 같은 원문 로더를 적용해야 하며, 원문 guard의 파일 기준 줄 진단과 배포 YAML 검사를 유지해야 합니다([원문 guard:63](references/v1@b421c977/tests/test_yaml_keys.py:63), [배포 검사:94](references/v1@b421c977/tests/test_yaml_keys.py:94)).

| 제안 절 | 판정 | 조건·이유 |
|---|---|---|
| §0 핵심 결정 | 수정 후 채택 | K6·K7·K8·K9의 모순 해소 |
| §1 요구와 제약 | 채택 | 고정 gate·측정·pin 경계 유지 |
| §2 그래프 모델 | 수정 후 채택 | 증거 입력·conflict 상한·event 예외 수정 |
| §3 상태·재진입 | 수정 후 채택 | 입력 바인딩과 부분 전이 복구 정의 |
| §4 확장 API | 수정 후 채택 | T2 읽기·네트워크·간접 모델 호출 경계 필요 |
| §5 Validator | 수정 후 채택 | V04 수정, V07·V08 실행 의미 정합성 확보 |
| §6 측정·승격 | 수정 후 채택 | 미측정 default 예외 제거, treatment closure 식별 |
| §7 실행 의미론 | 수정 후 채택 | crash 복구와 PR lifecycle 결정 |
| §8 마이그레이션 | 수정 후 채택 | 자동 v1 fallback 제거, 명시적 legacy 실행으로 제한 |
| §9 롤아웃 영향 | 기각 | “1단계 범용 해석기 필수” 대신 내장 전이표부터 |
| §10 대안 비교 | 수정 후 채택 | invocation을 갖춘 선형 실행기를 대안에 포함 |
| §11 공격면·잔여 | 수정 후 채택 | sandbox의 읽기·유출과 간접 호출을 잔여로 명시 |
| §12 결정 필요 항목 | 수정 후 채택 | D-G1·D-G6 재작성, PR lifecycle 결정 추가 |
| §13 회귀 원장 대조 | 수정 후 채택 | #178·#287·#406의 무조건 “유지” 판정 보류 |
| §14 정본 반영 범위 | 수정 후 채택 | 실행 의미 확정 후 관련 정본·대응표 함께 개정 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/composition-graph.md (설계 §10 개정 제안 r0 — LangGraph식 자유 조립 워크플로).
근거: docs/design/agent-flow-v2-design.md(정본 v2.3), docs/design/proposals/stage1-gaps-recommendation.md(r2 결정), docs/regression-ledger/v2-mapping.md(특히 비고 `graph-invariant` 행), /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·guard·workflows/*.yaml; 읽기 전용, 실행·import 금지).
사용자 목표: 프로덕트 수준 하네스, 레고/LangGraph처럼 노드·엣지·서브그래프를 자유롭게 조립.

## 공격할 것
1. INV-1·INV-2(next는 ledger+pin된 정의만으로 결정적), INV-4·INV-5, 원칙 1(gate 입력은 고정된 것만)·원칙 6(default는 측정 통과만) 위반 또는 우회 경로. 구체 시나리오로.
2. 회귀 계약: #224(정의 pin·실행 중 교체 금지·무효 pin 승인 금지), #287·#178(도달성·완료·루프 상한), #38(진입점 판정 동일), #300(중복 키), profile 필수 gate 생략 불가(r2) 등.
3. AGENTS.md "하지 않을 것"(사전 차단 2규칙, lifecycle 면제 4동사, 자기 신고 증거, 실행 파일 4등급, 메모리 엔진)과 충돌.
4. 플러그인 노드·사용자 정의 노드의 공급망·sandbox·신뢰 등급 구멍.
5. 1단계 범위 영향(next()가 그래프 해석기여야 하는 최소 범위)이 현실적인가.
6. 빠진 결정·과도한 복잡도(더 단순한 대안).

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치(§ 또는 제안 절) / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 `[추정]`. 마지막에 절별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
