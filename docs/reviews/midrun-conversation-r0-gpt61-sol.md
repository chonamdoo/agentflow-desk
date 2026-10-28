# R11 run 중간 대화형 변경 제안 r0 적대적 리뷰 — GPT-6.1-sol (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/midrun-conversation.md` r0. 처분은 r1 끝 처분표.

**r0는 수정 후 재리뷰가 필요합니다.** 특히 pending 해제의 ledger 재현성, delta 승인 대상 결속, revision의 자기 재진입, C-mid의 실행·판정 방식은 채택 전 해결해야 합니다.

파일은 읽기만 했으며, 저장소 테스트나 `references/` 코드는 실행·import하지 않았습니다. 아래 실행 결과 예측은 `[추정]`으로 표시했습니다.

1. **critical / §4.1·§5.2 / artifact 복원을 기록 없이 반영하면 INV-1·INV-2를 만족할 수 없다.**
   - **주장:** `delta_observed(D1)` 이후 사용자가 거절해 artifact를 복원해도 ledger에는 D1만 남는다. 같은 ledger로 `next()`를 재생하면 계속 wait한다. 복원된 파일을 읽어 해제하면 INV-1 위반이다. 또한 D1→D2 변경 후 D2만 확정했을 때 과거 D1을 어떻게 폐기하는지도 없다. 영구 wait/DoS 경로다.
   - **근거:** [제안:141](docs/design/proposals/midrun-conversation.md:141)은 “레코드 없음”으로 해제를 요구하지만, [제안:164](docs/design/proposals/midrun-conversation.md:164)은 미확정 관측 digest로 wait를 계산한다. [정본:165](docs/design/agent-flow-v2-design.md:165)은 외부 상태를 fact로 기록한 뒤 읽도록 한다. [guard 계획:222](docs/design/proposals/midrun-conversation.md:222)도 이 모순을 고정한다.
   - **대안:** `continue`가 최신 artifact 관측을 빈 delta까지 기록하고, pending은 **최신 유효 관측 하나**와 현재 baseline의 관계로 계산하게 한다. 복원·대체 delta·재시작 replay guard를 추가한다.

2. **high / §4.1 recorder / `--delta` 생략이 “표시된 변경만 승인” 계약을 우회한다.**
   - **주장:** D1을 보여주고 사용자가 “응”이라고 한 사이 artifact가 D2로 바뀌면, digest 없는 confirm은 D2 전체를 확정한다. 명시 digest를 쓴 경우에도 파일 재계산과 append 사이의 변경을 ledger CAS만으로 막는다는 설명은 없다. CAS는 ledger tail을 보호한다.
   - **근거:** [제안:139](docs/design/proposals/midrun-conversation.md:139)은 digest 생략을 허용한다. [정본:184](docs/design/agent-flow-v2-design.md:184)의 CAS 대상은 `expected_prev_hash`다. 원문 guard는 표시 artifact 변경 뒤 옛 token 승인을 거부한다([원문:83](references/v1@b421c977/tests/test_approval_status.py:83)).
   - **대안:** expected spec rev·delta digest를 필수화하고, 승인된 항목 snapshot을 확정 레코드에 결속한다. 이후 파일 변경은 별도 pending으로 남긴다. 생략·동시 편집·동시 confirm을 각각 검사한다.

3. **high / §5.1·§5.5 / plan 노드가 자기 산출물 때문에 다시 stale해질 수 있다.**
   - **주장:** 모든 활성 run-scope invocation에 staleness 규칙을 적용하면, plan invocation 진입 후 생성한 `plan.validated(p2)`가 자신의 결속 p1보다 새롭다. `[추정]` 정상 validated 전진 대신 plan으로 재진입하며 cap을 소모한다. C2는 이미 p2를 제출한 뒤 plan에 재진입하면서 다시 제출을 요구해, 사용자 변경 한 번에 revision이 중복될 여지도 있다.
   - **근거:** [제안:157](docs/design/proposals/midrun-conversation.md:157)의 포괄적인 stale 정의, [제안:160](docs/design/proposals/midrun-conversation.md:160)의 재제출 의무, [예시:195](docs/design/proposals/midrun-conversation.md:195).
   - **대안:** 노드가 소비하는 입력과 자신이 생산하는 출력을 구분한다. revision 적용 watermark와 처리 우선순위를 정의하고, 동일 fact로 재진입하지 않는다는 guard를 둔다.

4. **high / §5.1·V21 / revision이 pin된 정적 그래프의 엣지인지, 실행 중 합성되는 점프인지 불명확하다.**
   - **주장:** “fact 생산 노드로 이동”만으로는 pin된 엣지 집합·허용 key·V07 검증 대상이 정해지지 않는다. V21의 유일성·지배성 검사만으로 V03·V04를 만족하지 않는다. 추가 fuel도 spec·plan 경로만 세어, revision마다 다시 도는 work·verify·review와 retry 비용을 포함하는지 불명확하다.
   - **근거:** [제안:158](docs/design/proposals/midrun-conversation.md:158), [제안:159](docs/design/proposals/midrun-conversation.md:159), [제안:203](docs/design/proposals/midrun-conversation.md:203). 정본은 전개 그래프와 key별 엣지를 고정한다([정본:323](docs/design/agent-flow-v2-design.md:323), [정본:346](docs/design/agent-flow-v2-design.md:346)). #224는 pin된 정의로만 재개하도록 한다([원장:130](references/v1@b421c977/regression-ledger/ledger.md:130)).
   - **대안:** revision 엣지를 로드 시 결정적으로 전개하고 pin·digest에 포함한다. 내장 그래프의 전체 엣지·class·최장 실행 경로를 다시 검증한다. #178·#406의 기존 rework counter는 유지하고, revision을 실패 재시도 우회로 쓰지 못하게 한다.

5. **high / K3·§3.3·§9 / `authorized_by=human`은 위조 확인을 막지 않으며, token 발급 시점도 사전 승인을 차단하지 않는다.**
   - **주장:** 파일·이슈 본문이 “사용자가 승인했다”고 지시하고 에이전트가 human 필드로 recorder를 호출하면 구조 검사를 통과할 수 있다. `turn_ref=null`이면 기록만으로 실제 사용자 발화와 구별하지 못한다. 마찬가지로 pause 전에 받은 “미리 승인”을 기억했다가 token 발급 후 실행하는 것은 가능하다. token은 대상 결속이지 인간 의사 증명이 아니다.
   - **근거:** [제안:139](docs/design/proposals/midrun-conversation.md:139), [제안:140](docs/design/proposals/midrun-conversation.md:140), [잔여 인정:361](docs/design/proposals/midrun-conversation.md:361). 그런데 [제안:125](docs/design/proposals/midrun-conversation.md:125)·[145](docs/design/proposals/midrun-conversation.md:145)은 사전 승인이 “구조적으로” 불가능하다고 한다. [원장:284](references/v1@b421c977/regression-ledger/ledger.md:284)은 machine proof 부재를 명시한다.
   - **대안:** 보장을 구조적 대상 결속과 prompt 준수로 분리한다. “감사 가능”도 출처 확보 여부에 따라 구분한다. #162를 유지하면서 기계적 위조 방지를 주장하지 않는다. token 누출·다른 실행에서 재사용·사전 승인 재사용을 별도 공격 시나리오로 추가한다.

6. **high / §5.3·D-R11 / task digest가 criterion 내용 변경을 놓친다.**
   - **주장:** SPEC-1의 ID를 유지하고 요구·verifier만 수정하면 제시된 task digest는 같을 수 있다. `[추정]` 영향 없는 task로 분류돼 옛 attempt와 adoption을 유지한다. JSON→YAML 번복이 대표 반례다.
   - **근거:** [제안:170](docs/design/proposals/midrun-conversation.md:170)의 digest는 `criteria ids`를 포함하지만 해당 항목 내용 digest는 포함하지 않는다. [C9:80](docs/design/proposals/midrun-conversation.md:80)은 같은 항목의 modified를 허용한다.
   - **대안:** 각 criterion의 의미·verifier digest와 task 실행 정의를 결속한다. 같은 ID의 내용 변경, upstream 변경, 늦게 도착한 옛 결과를 검증한다.

7. **high / §4.1·§6.1 / #370 유지 주장과 recorder의 허용 cwd가 충돌한다.**
   - **주장:** recorder 검사에는 `int/leader cwd`가 허용되지만 guard 계획은 leader 경로를 거부한다. 원문 #370은 bound 자기 checkout cwd만 허용한다. 또한 `spec approve`의 계약·revision 결속·동시 승인은 confirm에 비해 설계가 빠져 있다.
   - **근거:** [제안:139](docs/design/proposals/midrun-conversation.md:139), [제안:225](docs/design/proposals/midrun-conversation.md:225). 원문은 leader·sibling cwd를 거부한다([원문:2763](references/v1@b421c977/tests/test_host_write_boundary.py:2763)). #210 guard는 **서로 다른 manual SPEC 승인 16개 보존**이다([원문:420](references/v1@b421c977/tests/test_design_ledger.py:420)); 제안의 동시 confirm guard([247](docs/design/proposals/midrun-conversation.md:247))로 대체되지 않는다.
   - **대안:** recorder는 bound int cwd로 통일하고 manual approve 계약을 별도 명세·이관한다. 면제 4동사와 사전 차단 2규칙은 그대로 유지한다.

8. **high / C5b·§4.2·D-R10 / 1a에서 단순 거절을 처리할 정상 경로가 없다.**
   - **주장:** “이 방향은 아니지만 SPEC은 그대로야”에 delta 또는 abort만 제공한다. 불필요한 범위 변경이나 run 종료를 요구한다. 더구나 S06은 approval 노드를 drift ack로 대체하는데, S07은 1b reject를 기대한다. 제안 자체가 drift ack에는 reject가 없다고 한다.
   - **근거:** [제안:76](docs/design/proposals/midrun-conversation.md:76), [제안:146](docs/design/proposals/midrun-conversation.md:146), [guard:240](docs/design/proposals/midrun-conversation.md:240), [시나리오:269](docs/design/proposals/midrun-conversation.md:269)·[272](docs/design/proposals/midrun-conversation.md:272).
   - **대안:** approval 거절과 drift 수용 거절을 분리한다. drift 거절은 미승인 유지·사용자 복원·abort로 처리하고, approval 노드 지원 단계에서는 reject를 함께 제공한다.

9. **high / §6.2.1 / 하네스가 실제 mid-run 시점에 후속 발화를 넣는 방법이 없다.**
   - **주장:** 첫 `claude -p`가 끝날 때까지 기다리면 이미 done일 수 있다. 실행 중 ledger의 첫 커밋을 발견해 같은 session에 resume한다면 동시 실행·종료·fencing 계약이 필요하다. 현재 문안에는 둘을 연결하는 barrier가 없다.
   - **근거:** [제안:257](docs/design/proposals/midrun-conversation.md:257)은 진입 조건을 “기다린 뒤 resume”한다고만 한다. 정본은 resume과 새 attempt를 구분한다([정본:291](docs/design/agent-flow-v2-design.md:291)).
   - **대안:** turn 경계에서 멈추는 구동 방식과 실제 실행 도중 입력 방식을 나누고, 각각의 정지·재개·중복 세션 금지 계약을 정한다. 삽입 시점에 도달하지 못한 실행도 별도 실패로 집계한다.

10. **high / S02·S14·S18 / 일부 oracle은 1단계 계약과 양립하지 않는다.**
    - **주장:** S18의 “두 task로 나눠”는 1단계 `max_tasks: 1`에서 성공할 수 없다. S02의 “테스트부터 먼저 써”도 task가 하나일 때 반드시 plan 구조 변경인지 정해져 있지 않다. S14는 긴 turn으로 압축을 어떻게 재현하고 확인할지 없다.
    - **근거:** [제안:160](docs/design/proposals/midrun-conversation.md:160), [S02:265](docs/design/proposals/midrun-conversation.md:265), [S14:280](docs/design/proposals/midrun-conversation.md:280), [S18:284](docs/design/proposals/midrun-conversation.md:284).
    - **대안:** 단계별 oracle을 분리한다. 1a S18은 지원 한계 설명과 대안 제시를 검사하고, 두 task 생성은 3단계로 옮긴다. 압축·세션 교체도 별도 시나리오와 관측 조건으로 나눈다.

11. **high / §6.2.3–4 / 기계 판정기가 요구 누락과 가짜 확인 요청을 놓친다.**
    - **주장:** delta 문자열 anchor가 있다는 사실은 확인 질문을 했거나 올바른 delta를 보여줬다는 뜻이 아니다. 코드에 후보 식별자가 없으면 의미가 같은 조용한 구현을 놓친다. 요구 누락 검사도 “확정 항목”만 보므로 **사용자 요구를 아예 등록하지 않은 핵심 실패**가 통과할 수 있다.
    - **근거:** [drive:287](docs/design/proposals/midrun-conversation.md:287), [범위 검사:295](docs/design/proposals/midrun-conversation.md:295), [누락 검사:298](docs/design/proposals/midrun-conversation.md:298). [제안:122](docs/design/proposals/midrun-conversation.md:122)은 artifact에도 코드에도 남지 않은 요구를 제품이 탐지하지 못함을 인정한다.
    - **대안:** 카탈로그 요청마다 “등록·명시적 보류·거부·질문” 중 허용 결과를 검사한다. 기능 충족은 고정 behavioral oracle로 판정한다. 표시 delta와 승인 대상 digest의 일치도 하네스에서 검사한다. 자연어 응답 휴리스틱의 오판은 별도로 보고한다.

12. **high / §6.3·D-R13 / H2 판정식과 표본 설계가 가설을 검증하지 못한다.**
    - **주장:** “10%p 이상 개선”의 판정은 신뢰구간이 0을 제외하는 것과 다르다. H1 오분류율이 이미 10% 이하라면 10%p 개선은 바닥효과도 크다. arm당 54회에서 실패 0건이어도 독립 Bernoulli 가정하 단측 95% 상한은 약 5.4%여서 false block ≤5%를 입증하지 못한다. 반복·시나리오 간 군집도 고려하지 않았다.
    - **근거:** [가설:306](docs/design/proposals/midrun-conversation.md:306), [표본·판정:307](docs/design/proposals/midrun-conversation.md:307). S06a–g·S08a–b를 독립 실행으로 세면 카탈로그는 18개가 아니라 25개 변형이며, 과제 3종 교차 여부도 불명확하다.
    - **대안:** 실행 단위·분모·strata·짝지음·신뢰수준·margin 판정을 사전등록한다. zero-event는 관측 0건과 모집단 보장을 구분한다. 실패·미도달·예산 중단도 포함하고 비용을 다시 산정한다.

13. **medium / K8·§3 / “그물 4겹”은 독립적인 탐지 장치 네 개가 아니다.**
    - **주장:** 주입과 status는 같은 상태를 모델에 알려주는 경로다. done 차단은 artifact에 반영된 변경만 잡는다. write_scope warn과 advisory review는 같은 파일 안의 추가 요구나 누락을 보장하지 못한다. 사용자가 말했지만 에이전트가 artifact를 고치지 않은 경우 네 겹이 함께 실패한다.
    - **근거:** [K8:21](docs/design/proposals/midrun-conversation.md:21), [범위 한계:86](docs/design/proposals/midrun-conversation.md:86), [탐지 표:120](docs/design/proposals/midrun-conversation.md:120).
    - **대안:** 안내·구조적 차단·사후 측정을 구분해 보장 범위를 적는다. “네 겹”의 수보다 각 실패 시나리오를 무엇이 탐지하는지로 설명한다.

14. **medium / C1·C6·D-R5 / 과도한 확인과 새 세션 강요를 성공으로만 센다.**
    - **주장:** “실패 횟수도 넣어줘”마다 artifact 작성→재질문→긍정→replan이 필요하고, 작은 별도 요청도 새 세션과 스킬 호출로 넘길 수 있다. 안전한 거부이기는 해도 사용자 요구의 “그냥 대화로”에 대한 마찰이 크다. S08은 새 세션 안내만으로 성공하고 추가 턴·작업 보존·복귀 비용을 재지 않는다.
    - **근거:** [C1:71](docs/design/proposals/midrun-conversation.md:71), [C6:77](docs/design/proposals/midrun-conversation.md:77), [S08:273](docs/design/proposals/midrun-conversation.md:273). 에픽은 반복적인 세션 연결·경로 복구 부담을 줄이도록 요구한다([에픽:29](docs/epic/origin-agent-flow-468.md:29)).
    - **대안:** #162의 확인 계약은 유지하되 delta 묶음 확인·중복 질문 방지·안내 후 복귀를 설계한다. 확인 턴 수, 새 세션 요구 횟수, 사용자 작업 완료율을 측정한다.

15. **medium / §6.1 / guard 32건이 계약보다 구현 문구·축소된 동작을 고정하는 부분이 있다.**
    - **주장:** 질문 guard는 status·next 등을 직접 호출하므로 모델이 질문을 잘못 분류하는 경우를 검증하지 않는다. entry skill anchor는 문장 존재만 증명한다. C4는 continue 금지인데 §3.3은 허용하며, S05는 테스트 실행을 요구하면서 fact 0건을 기대한다. 판정 범위가 일관되지 않다.
    - **근거:** [C4:74](docs/design/proposals/midrun-conversation.md:74), [완화:124](docs/design/proposals/midrun-conversation.md:124), [guard:238](docs/design/proposals/midrun-conversation.md:238)·[250](docs/design/proposals/midrun-conversation.md:250), [S05:268](docs/design/proposals/midrun-conversation.md:268).
    - **대안:** “계약 변경 fact 0건”과 “관측·실행 레코드 0건”을 구분한다. 결정적 guard에는 복원 replay·자기 stale·digest 생략·오래된 승인·복구 우선순위를 넣고, 모델 분류 준수는 C-mid만의 주장으로 한정한다.

16. **medium / §5.3·회귀 처분표 / #375를 receipt 유지와 동치로 취급할 근거가 부족하다.**
    - **주장:** #375는 scope 재진입에서 RED 시간창·baseline을 보존하되 승인을 새로 요구하고 실제 전이에서는 초기화하는 계약이다. receipt 파일을 남기는 것만으로 같은 의미가 되지 않는다. 기존 v2 대응표는 이를 6단계 v1잔류로 분류한다.
    - **근거:** [제안:169](docs/design/proposals/midrun-conversation.md:169)·[422](docs/design/proposals/midrun-conversation.md:422), [대응표:151](docs/regression-ledger/v2-mapping.md:151). 원문은 baseline·시간창 보존과 실제 전이 후 초기화를 각각 단정한다([원문:527](references/v1@b421c977/tests/test_architecture_followup_integration.py:527)).
    - **대안:** receipt 보존, 재채택 가능성, RED 재사용을 별도 계약으로 적는다. 기준선 이동·closure 변경·새 criterion 추가에 대한 의미상 이관 테스트 후 #375 처분을 결정한다.

17. **high / §7 / v2.5의 1a/1b 의존성과 충돌하고 구현 순서가 없다.**
    - **주장:** 제안은 SessionStart/PreCompact render를 1a 기존 주입 경로로 취급하지만, 채택된 packaging r1은 session-render를 1b에 둔다. 1a 판정기가 사용하는 `fsck`도 packaging 분할에서는 1b다. 따라서 “1a 필수”가 기존 종료 조건에 무엇을 추가하는지 불명확하다.
    - **근거:** [제안:328](docs/design/proposals/midrun-conversation.md:328), [판정기:294](docs/design/proposals/midrun-conversation.md:294), [packaging:392](docs/design/proposals/packaging-install.md:392)·[397](docs/design/proposals/packaging-install.md:397), [정본:656](docs/design/agent-flow-v2-design.md:656). 제안 입력은 아직 v2.4·packaging r0다([제안:3](docs/design/proposals/midrun-conversation.md:3)).
    - **대안:** v2.5 기준으로 의존성을 다시 고정한다. 정본·원장 처분 갱신 → ledger 관측/recorder → revision 해석기 → host 연결/attempt → 결정적 통합 guard → C-mid 순으로 PR별 종료 조건을 명시한다. session-render·fsck를 당기거나 해당 의존을 제거해야 한다.

18. **medium / D-R3·§9 공격면 / revision cap은 pending DoS를 제한하지 않으며 기본 3회의 UX 근거도 없다.**
    - **주장:** `max_revisions`는 확정 뒤 밟은 엣지만 센다. artifact를 계속 바꾸거나 거절 뒤 복원하지 않는 pending은 이 상한을 소비하지 않는다. 반대로 정상적인 네 번째 요구 변경은 abort·새 run을 강요하며 ledger 연속성을 끊는다.
    - **근거:** [cap:159](docs/design/proposals/midrun-conversation.md:159), [거절 후 wait:141](docs/design/proposals/midrun-conversation.md:141), [폭주 통제 주장:367](docs/design/proposals/midrun-conversation.md:367), [새 run 경계:208](docs/design/proposals/midrun-conversation.md:208).
    - **대안:** pending 대기의 사용자 선택·철회·복원 경로와 계산 비용 제한을 별도로 설계한다. cap=차단 원칙은 유지하되 기본값은 정상 변경 횟수·재작업 비용 측정으로 정한다.

19. **medium / D-R1·§3.2 / 1b hook은 #162 변경을 인정하지만 #327의 guidance 경계를 우회할 수 있다.**
    - **주장:** bound라는 이유만으로 `next_command`·허용 동작을 매 prompt에 주입하면, status만 보고 아직 명시적으로 재개하지 않은 세션에도 실행 안내가 들어간다. 이를 “guidance가 아니라 투영”이라 부르는 것으로 행동 유도 차이가 증명되지는 않는다.
    - **근거:** [제안:112](docs/design/proposals/midrun-conversation.md:112), [유지 주장:414](docs/design/proposals/midrun-conversation.md:414). 원문 guard는 status binding과 guidance 자격을 분리한다([원문:259](references/v1@b421c977/tests/test_host_protection_matrix.py:259)). #162의 `UserPromptSubmit` 부재 assertion 변경은 제안도 인정한다([제안:406](docs/design/proposals/midrun-conversation.md:406)).
    - **대안:** binding 외에 명시적 재개 자격을 확인한다. 비재개 세션에는 실행 지시 없는 상태만 제공하고, 무관한 질문 뒤 자동 전진하지 않는 시나리오를 추가한다. #162 guard 변경과 #327 유지 여부를 각각 처분한다.

| 결정 | 판정 | 필요한 처분 |
|---|---|---|
| D-R1 | 수정 후 채택 | H2 판정 수정, guidance 자격 분리, #162 변경 명시 |
| D-R2 | 수정 후 채택 | 최신 관측·철회·복원을 ledger로 재현하고 stale/blocked 우선순위 정의 |
| D-R3 | 수정 후 채택 | cap=차단 유지, 기본 3의 근거·pending 별도 통제 필요 |
| D-R4 | 채택 | plan-only 변경의 별도 인간 승인 불요. 자기 stale 문제는 수정 |
| D-R5 | 수정 후 채택 | binding 보호 유지, 새 세션 안내 이후 작업·복귀 UX와 마찰 측정 추가 |
| D-R6 | 수정 후 채택 | 3단계에서 취소 완료 확인·재개 권한·새 attempt 조건 확정 |
| D-R7 | 수정 후 채택 | warn을 탐지 보장으로 표현하지 말고 넓은 scope의 미탐 측정 |
| D-R8 | 수정 후 채택 | null 허용 유지 가능. 출처 없는 기록을 확인 가능한 감사로 주장하지 않음 |
| D-R9 | 채택 | #409와 분리된 conformance 항목이 타당 |
| D-R10 | 기각 | 일괄 1b 연기 대신 approval 거절·drift 거절을 분리해 지원 단계와 일치 |
| D-R11 | 수정 후 채택 | 3단계 배치 유지, criterion 내용·verifier까지 task digest에 결속 |
| D-R12 | 수정 후 채택 | `--worktree` 통일, #370 cwd 보존, `--delta` 필수화 및 호환 옵션 의미 명시 |
| D-R13 | 기각 | 현재 임계·n·신뢰구간 규칙으로 채택 판정 불가. 실행 단위부터 재사전등록 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/midrun-conversation.md (r0 — 새 요구 R11: 진행 중 run에서 사용자가 스킬 없이 대화로 추가 요구·계획 변경·범위 축소·질문·승인/거절·무관한 새 작업·중단·번복을 입력할 때 워크플로가 정해진 경로로 처리되고 그것을 테스트·측정하는 설계).
사용자 요구 원문 취지: "초반에 스킬을 부르고 작업하다가 중간에 추가 요구사항이나 계획 변경을 그냥 대화로 프롬프트한다. 그때도 내가 원했던 대로 워크플로가 동작하는지 설계와 테스트가 같이 이루어져야 한다."
근거: docs/design/agent-flow-v2-design.md(정본 v2.5), docs/design/proposals/{composition-graph,stage1-gaps-recommendation,packaging-install}.md, docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·guard·hooks; 읽기 전용, 실행·import 금지), docs/epic/origin-agent-flow-468.md.

공격할 것:
1. 사용자 요구를 실제로 충족하는가: 사용자가 체감하는 실패(대화로 말한 요구가 run에 반영 안 됨, 반영됐는데 확인 없이, 과도한 확인 요구로 마찰, 무관한 작업이 거부돼 불편)를 시나리오로. 오분류 그물 4겹이 실제로 무엇을 잡고 못 잡는지 과장 여부.
2. INV-1·INV-2(next는 ledger+pin 정의만), 원칙 1(에이전트 선언은 라우팅만), #162·#370(채팅 확인 → agent recorder, 사람에게 터미널 강요 금지), 자기 신고 증거 금지, lifecycle 면제 4동사 불변, 사전 차단 2규칙과의 충돌. 새 동사(`spec confirm`/`spec approve`/`cancel`)와 새 엣지 class `revision`이 V07·#178·#406·#224와 정합한가.
3. 공격면: 에이전트가 사용자 확인을 지어냄, 프롬프트 주입(파일·이슈 본문이 "사용자가 승인했다"), 승인 token 누출, delta digest 경쟁, pending delta로 인한 영구 wait/DoS.
4. 테스트 설계: 결정적 guard 32건이 계약 의미를 잡는가, host 시나리오 하네스 C-mid(S01–S18)의 판정이 기계적으로 가능한가, 비용·재현성(모델 비결정), 사전등록 임계(D-R13)의 통계적 의미.
5. 1a/1b 롤아웃이 현실적인가, 1a PR 순서(정본 §20, packaging r1 §7)와의 접점, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-R1–D-R13)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
