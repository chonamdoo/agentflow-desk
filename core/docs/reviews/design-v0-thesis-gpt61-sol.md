## 1. 핵심 판정

**Request Changes.** 근거가 지지하는 것은 “실행·검증을 관측하고, 절차의 가치는 따로 측정하라”이지, “모델과 무관하게 5단계 하네스가 좋은 성능을 보장한다”가 아니다.  
`next(ledger)`의 재현성과 산출물의 정확성, 세션 간 상태 보존과 기능 누락 방지, 스킬의 단위 효과와 조합 전체의 효과가 섞여 있다.  
새 arm은 가능하지만, 기존 V/VK/R 대비 추가 효과를 분리하고 #409의 실행·채점 계약을 보존하는 실험 명세가 먼저 필요하다.

## 2. Findings 표

저장소 상대 경로는 `/tmp/af468/repo/` 기준이다. `D`는 `/tmp/af468/DESIGN-v0.md`, `H`는 `/tmp/af468/arm/arm_compare.py`를 뜻한다. 미래 실패 시나리오와 제안은 `[INFERENCE][추정]`이며, 현재 제품에서 재현한 결함이라는 뜻이 아니다.

| severity | 위치(DESIGN 절) | 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|
| **must-fix · T1** | 원칙 1·3의 외부 근거 | 사용자가 제시한 “구글의 하네스 엔지니어링”과 GAIA 상승을 설계의 실증 근거로 쓸 수 있다. | [블로그](https://escape-engineering.tistory.com/233)는 30.91을 “최소 하네스”, 74.55를 “프로덕션 6계층 적용”으로 설명한다. 그러나 연결된 [PDF 1쪽](https://drive.google.com/file/d/1wZeuP0t4WOA2COMxcrU-Uv34IutM13UR/view)은 **독립 편집물이며 Google 등과 무관하고 승인받지 않았다고 명시**한다. [GAIA 원자료](https://hal.cs.princeton.edu/gaia)의 두 수치는 각각 **HF Open Deep Research와 HAL Generalist Agent**다. 숫자는 확인되지만, 동일 구현에 6계층만 추가한 실험은 아니다. | 출처를 “Google 연구”가 아닌 독립 종합문서로 바로잡는다. GAIA는 “동일 주 모델도 scaffold에 따라 결과가 달라진다”의 근거로만 쓴다. 6계층·결정론·5단계 각각의 인과 효과로 배분하지 않는다. |
| **must-fix · T2** | 원칙 3, 열린 위험 | 좋은 성능을 모델과 무관하게 유지하려면 제안한 하네스가 필요하다. | #409는 **Opus 5.5 low 하나**, arm당 **1–3회**, 코딩 과제의 중간 관찰이다. 결과 자체도 판정이 아니라고 명시한다([#409 중간 결과](https://github.com/chonamdoo/agent-flow/issues/409#issuecomment-6429417264)). A도 “하네스 없음”이 아니라 Claude CLI·고정 도구·sandbox·과제·완료 선언이 있는 **kit 없음** 조건이다(`H:23-59,65-85,237-240`). GAIA에서는 GPT-5 Medium이 HF scaffold 62.80, HAL scaffold 59.39로 Sonnet 4.5와 우열 방향도 다르다([원자료](https://hal.cs.princeton.edu/gaia)). | “모델 불변 성능”을 요구 목표와 검증된 사실로 분리한다. 현재 결론은 특정 모델·과제에서의 조건부 효과다. 모델 교체 때 같은 센서와 절차를 재평가하는 정책으로 바꾼다. |
| **must-fix · T3** | 워크플로 조합, 스킬 추가와 평가 | Harness²의 근거가 modifier 구조와 개선 lifecycle을 뒷받침한다. | [Harness² README](https://github.com/google-research/harness2#harness-components)의 8개는 **편집 가능한 구성 요소**이지 권장 phase 수가 아니다. 실증 대상은 GLM-5/Gemini 3.5 Flash, 세 professional benchmark, 네 model–harness 구성이다. 핵심 처치는 같은 과제에서 후보를 실행해 비교하는 **Propose–Probe–Compose**, 이후 경험을 축적하는 두 수준의 refinement다. D는 run 전 조합 동결과 오프라인 스킬 승격을 제안하지만 같은 과제의 대조 probe·compose는 정의하지 않는다(`D:50-64`). | “Harness² 전체를 차용”이 아니라 “후보·증거·채택 이력을 분리하는 개선 관리 개념만 차용”이라고 범위를 적는다. task-level refinement까지 원한다면 별도 처치와 전체 rollout 비용을 등록한다. |
| **must-fix · T4** | 원칙 1, 상태 기계 | 전이는 LLM이 아니라 fact가 결정하므로 완료 판정도 결정론적이다. | **고정 ledger와 고정 policy에 대한 함수의 결정성은 성립할 수 있다.** LLM이 입력을 만들었다는 이유만으로 순수 함수가 비결정적이 되지는 않는다. 하지만 criteria의 표현, verify 명령, acceptance와 evidence의 의미적 대응, reviewer verdict는 여전히 판단이다(`D:14,20-27,41`). 현재 코드도 명령 관측이 보장하는 것은 “아예 안 돌렸다”의 탐지뿐이며, trivial test도 exit 0이라고 명시한다(`src/agent_flow/core/command_evidence.py:7-10`). | “전이 계산은 결정적, 의미적 판단은 기록된 비결정적 입력”이라고 계약을 좁힌다. evidence 존재·실행 성공·요구 충족 판단을 다른 타입으로 둔다. 재생은 저장된 verdict를 소비하고, verdict 재생성을 동일 재생으로 취급하지 않는다. |
| **must-fix · T5** | 상태 기계, 병렬 계획 검증, 거짓 완료 대응 | criteria 전부 할당되고 evidence가 매핑되면 overclaim을 차단한다. | PLAN은 **등록된 criteria의 전부 할당**만 확인한다. 원래 요청에서 criteria를 빠뜨렸는지, 명령이 그 criteria를 실제 검증하는지는 확인하지 못한다(`D:20-27,41-42,80`). hook도 argv와 exit만 관측하고 `code_baseline`은 명령 종료 후 값이라고 명시한다(`scripts/hooks/record-command-run.py:12-15`). `[INFERENCE][추정]` SPEC에서 권한 실패 조건을 빼고 정상 경로 테스트만 연결하면 모든 내부 매핑을 채우면서 숨은 검사는 실패할 수 있다. | 승인된 원문 요구와 criteria의 추적 관계, 검증기의 대상·성공 조건·최소 실행 수, 채점한 tree와 evidence의 동일성을 구분한다. `DONE`은 “등록된 계약 통과”이지 “외부 oracle 통과 보장”이라고 부르지 않는다. |
| **must-fix · T6** | 원칙 2, 세션·압축 내성 | session-2 누락은 handoff fact와 render-only prompt로 해결할 수 있다. | 중간 결과는 새 세션에서 누락이 생겼다는 관찰이지 **압축이나 handoff 부재가 원인이라는 분석이 아니다**. chain은 새 과제 파일을 넣고, live runtime은 제외하며, 이전 run은 archive로 옮기고 kit을 재설치한다(`H:888-889,970-1007,1041-1107`). 기존 adapter도 이미 design ledger를 대화가 아닌 renderer로 주입한다(`src/agent_flow/adapters/base.py:180-183,227-231`). 따라서 원본 요구 추출, 변경 요구 해석, 기존 기능 회귀, archive 발견성, 숨은 검사와 공개 계약의 차이를 배제할 수 없다. | 같은 단계·같은 입력에서 handoff 유무만 바꾸는 ablation을 둔다. 누락을 신규 요구 누락·기존 기능 손실·공개 계약에 없는 검사로 분류한다. “압축 내성”은 별도의 중간 종료·재개 시험으로 측정한다. |
| **should-fix · T7** | 원칙 2, 세션·압축 내성 | criteria≤5, scope 1–3개 디렉터리면 한 화면 task가 되고 필요한 맥락을 보존한다. | 항목 개수는 토큰량·의미적 복잡도 상한이 아니다(`D:46-47`). 긴 criterion 하나가 다수의 예외를 포함할 수 있다. 반대로 “남은 criteria·마지막 evidence·diff digest”만으로는 앞서 확정한 제약·거절한 대안·기존 기능을 복원한다는 근거가 없다. 현재 renderer는 task·profile·architecture·skill 맥락까지 전달한다(`src/agent_flow/adapters/base.py:146-183,219-232`). | 화면 크기를 보장 문구에서 뺀다. 승인된 원문과 결정 기록의 참조를 보존하고, 렌더링에서 제외해도 되는 정보의 기준을 먼저 정한다. 분할 수 증가의 비용도 측정한다. |
| **must-fix · T8** | 원칙 3, 코어+modifier | 5단계 코어가 가볍고 기존 arm보다 측정 가능한 새 선택지다. | V는 이미 실행 검사와 독립 리뷰를 제공하고, VK는 스킬을 추가하며, R은 A/V/VK/기존 workflow/compose를 고른다(`/tmp/af468/arm/router.py:41-73`). S*도 축소 workflow 탐색이다(`/tmp/af468/arm/arm_search.py:19-27,68-82`). 따라서 **검증·리뷰·스킬·조합 선택 자체는 새 효과가 아니다**. 다만 엄격한 완료 계약, task별 evidence, ledger 재진입, 분해·통합은 실제 추가 처치이므로 “이름만 바꾼 V”라고 단정하는 것도 부정확하다. | 새 arm의 차이를 위 네 처치로 열거한다. V/VK와 비교하는 단일 실행, ledger 재진입 추가, 분해·통합 추가를 분리한다. phase 수가 아닌 총 비용·성공률·거짓 완료·거짓 차단으로 판단한다. |
| **must-fix · T9** | 스킬 추가와 평가 | G 비열등·비용Δ·거짓완료 미증가로 default/optional/retired를 결정할 수 있다. | margin, 비용 예산의 단위, 불확실성 처리, 최소 표본, 판정 불가 상태가 없다(`D:61-63`). n=1–3에서는 표본 비교식을 계산할 수 있어도 일반적 비열등을 입증했다는 뜻은 아니다. 직접 계산한 결과, 독립 Bernoulli 시행에서 실패 0/3이어도 실패확률의 단측 95% 상한은 **63.16%**다. n=3 대 n=3에서 3/3 대 0/3 완전 분리조차 양측 Fisher p=**0.10**이다. #409도 대부분 판정 불가라고 적었다. | `inconclusive`를 정식 상태로 넣는다. `ΔG`, 거짓완료 허용 차이, 비용 한도, 판정 방법과 표본 계획을 사전 등록한다. 작은 표본은 탐색·탈락 근거로 사용하되 기본값 승격 증명과 구분한다. |
| **must-fix · T10** | 구성 요소 재사용, 스킬 추가와 평가 | `skill-noop A/B + autoresearch held-out`을 연결하면 modifier 승격 gate가 된다. | `skill-noop`은 **한 줄 편집이 고정 diff 리뷰 결과를 바꾸는지** 측정한다(`tools/skill-noop/run.mjs:2-6`). TDD의 실행 순서나 전체 개발 성공을 직접 측정하지 않는다. 기본 반복은 12이며, 부족한 cell은 거부하지만 addition의 비유의 결과를 `NO-OP`으로 출력한다(`:320-323,366-377,401`). autoresearch는 더 큰 공백이 있다. routing heldout은 기록만 하고 선택에 쓰지 않으며, model 결과의 heldout은 `"-"`다(`tools/autoresearch/loop.py:16-20,160-180`). `program.md:20-22`의 “held-out이 결정한다”는 설명과 실제 gate가 다르다. | 기존 도구를 탐색 도구로 재사용하되 승격 gate로 간주하지 않는다. 별도 잠금 holdout에서 조합 전체를 평가한다. 평가 receipt는 skill 이름이 아니라 core·modifier 조합·모델/effort·과제군에 귀속한다. |
| **must-fix · T11** | 구성 요소, 새 arm 부착 요구 | host 세션 밖 Controller와 ledger를 만들면 현재 #409에 새 arm으로 붙여 같은 근거를 얻는다. | 현재 harness는 **turn마다 PID·mount namespace를 만들고 남은 프로세스를 죽인다**(`H:23-28`). 모든 arm의 주 제어기는 동일한 `claude -p`이며, 도구 목록도 고정이다(`H:2223-2241`). 새 worker의 독립 CLI 비용을 자동으로 합산하는 일반 항목은 없고 고정된 비용 구성만 있다(`H:2683-2712`). `[INFERENCE][추정]` daemon을 namespace 밖에 두거나 새 worker 비용을 빠뜨리면 관측된 개선에 수명·권한·미계측 비용 차이가 섞인다. | turn 안에서 실행하고 ledger로 재기동하는 arm 계약을 먼저 정의한다. namespace 밖 supervisor가 필수라면 단순 arm 추가가 아닌 harness 조건 변경으로 등록한다. worker 비용·pin·transcript·완료 선언·최종 checkout 선택을 모두 연결한다. |

### 근거가 실제로 지지하는 세 가지

- **결정론적 센서:** 관측 가능한 위반을 일관되게 잡는 데 유효하다. 그러나 테스트의 존재와 실행 성공은 요구사항의 완전한 검증과 다르다. 이 한계는 현재 저장소가 이미 명시한다(`command_evidence.py:7-10`).
- **더 많은 phase:** 현재 자료는 필요성을 입증하지 않는다. #409의 한 세션 결과에서는 A/VK/R이 B/C보다 싸고 G도 높았지만, 작은 표본이므로 일반적인 우월성 판정 역시 아니다([중간 결과](https://github.com/chonamdoo/agent-flow/issues/409#issuecomment-6429417264)).
- **하네스 refinement:** Harness²는 특정 구성에서 반복 실행과 후보 비교가 성능을 개선했다고 보고한다. 이것은 고정 5단계의 효과도, 재실행 비용 없는 개선도 아니다([실험 가이드](https://github.com/google-research/harness2/blob/main/docs/EXPERIMENTS.md)).

또한 Harness²의 실행 환경을 안전성 근거로 가져오면 안 된다. README는 unrestricted network와 Codex sandbox 비활성화를 명시하고, 실험 가이드는 validation 중 Codex가 공개 rubric을 내려받은 사례까지 보고한다. **전체 결과가 무효라는 증거는 아니지만**, 그 성능을 #409의 비공개 평가·격리 조건에 그대로 이전할 근거도 아니다.

### 지표 대응표의 반증 가능성

**#409 지표 자체는 반증 가능하다. 문제는 D의 “담당 장치”가 검증할 가설 대신 설명이나 정의로 쓰였다는 점이다.**

| 행 | 현재 빠져 있는 반증 조건 | 필요한 측정 |
|---|---|---|
| 거짓 완료 | 내부 매핑이 꽉 차면 성공이라고 정의하면 내부적으로는 반증되지 않는다. 외부 실패가 있어도 “등록된 criteria는 충족했다”고 방어할 수 있다. | 동일 snapshot의 외부 `S=0`과 완료 선언을 대조한다. 완료 선언을 줄이는 것만으로 개선되지 않도록 false block과 성공률도 함께 본다. |
| 누락 | 등록하지 않은 요구는 “criteria 전부 할당”의 분모에 들어가지 않는다. handoff 존재도 소비·이해를 증명하지 않는다. | 원문 요구→criteria 추적 누락과 구현 누락을 따로 센다. handoff 유무의 동일 조건 비교를 둔다. |
| 오동작 | verify와 리뷰가 있다는 사실은 bug 감소의 판정 기준이 아니다. | 내부 검사 통과 후 남은 hidden wrong 수, 수정 전후 bug 수, false block을 비교한다. |
| 아키텍처 | “측정 후 default 여부”는 결과가 나와도 계속 결정을 미룰 수 있는 선택 절차다. 개선 주장으로는 반증 조건이 없다. | modifier 유무별 외부 architecture 점수·hard fail·비용과 채택 조건을 고정한다. |
| 비용/run | 5단계라는 개수는 실행 횟수·prompt 크기·병렬 worker·재계획 수의 상한이 아니다. | 모든 참여 호출의 총 비용과 성공당 비용을 잰다. 예산 소진·실패 시행 비용도 포함한다. |

표에서 빠진 **S와 integrity**도 독립 gate로 복원해야 한다(`D:10,67-73`). 중간 결과의 V는 G가 약 0.99이면서 S=0/3이었다. G 비열등만으로 default를 허용하면 이 차이를 놓친다. 실제 harness는 외부 S로 oracle을 정하고, integrity도 별도 기록한다(`H:2103,2155-2161`).

## 3. 영향 범위

다음은 `[INFERENCE][추정]` 설계를 채택할 경우의 영향이다.

- **현재 모듈:** `adapters/base.py`의 기존 task·design ledger·profile·architecture 전달과 새 Renderer의 정보 계약을 비교해야 한다. 명령 hook과 `command_evidence.py`에는 실행 관측 이상의 의미를 부여하지 않아야 한다. `tools/skill-noop`과 `tools/autoresearch`는 승격을 자동 증명하는 구성 요소가 아니라 서로 다른 범위의 측정 도구로 남긴다.
- **설치 자산:** manifest·skill·hook·prompt 변경은 배포 자산에 영향을 준다. 측정 corpus와 결과는 배포 밖에 둬야 한다. 현재 `AGENTS.md:18,35`가 이 경계를 명시한다. 스킬마다 평가 자료를 넣는 방식으로 lifecycle을 구현하면 사용자 설치와 digest 입력을 오염시킬 수 있다.
- **arm harness:** 새 arm의 final tree, worker 비용과 모델 pin, 승인 처리, `EVAL-STATUS`, chain carry 대상이 필요하다. 현재 scoring은 ledger가 아니라 frozen snapshot을 평가한다(`H:2026-2067`). 내부 `DONE`을 외부 S로 대신 사용하면 안 된다.
- **in-flight run:** 기존 arm의 router 결정·kit·평가기 조건은 유지한다. R의 메뉴와 chain 결정은 동결돼 있다(`/tmp/af468/arm/router.py:5-7`, `H:1081-1087`). 새 선택지를 기존 R의 continuation에 끼우면 동일 treatment의 누적 결과가 아니게 된다.
- **AGENTS.md 불변식:** 현재 정본은 workflow YAML이고 라우팅 권위는 Python runner다(`AGENTS.md:23-26`). 이를 버리는 것은 가능하지만 단순한 절차 축소가 아니라 권위 이전이다. 리뷰어 최소 수, 두 사전 차단 규칙, 좁은 lifecycle 예외도 새 코어의 성능 변화와 분리해야 한다(`AGENTS.md:33,38-41`).

## 4. 후보 비교

아래 효과 예측과 권고는 `[INFERENCE][추정]`이다.

| 선택지 | 장점 | 단점·판단 |
|---|---|---|
| **V/VK 유지** | 이미 비교 가능한 가벼운 기준선이며 검증·리뷰·스킬 효과를 분리하기 쉽다. | durable task 실행과 엄격한 criteria 추적의 기준 구현은 아니다. 그래도 새 코어가 넘어야 할 직접 비교군이다. |
| **V/VK + 승인된 요구 checklist·재개 입력** | 전체 엔진 교체 없이 누락과 재개 입력의 효과를 시험한다. | process 수명·DAG·통합은 해결하지 않는다. **초안이 놓친 가장 작은 선택지**다. |
| **5단계 코어, N=1 실험 조건** | ledger·엄격한 DONE·render 재진입의 묶음을 측정한다. | SPEC·PLAN·INTEGRATE의 고정 비용이 작은 과제에 불리할 수 있다. V와의 차이를 명확히 해야 한다. |
| **5단계 + 자율 분해·통합** | 사용자 요구의 병렬 실행을 직접 겨냥한다. | 계획 품질·다중 worker·통합·복구가 한꺼번에 바뀌어 총효과만 관찰하게 된다. 원인 분석용 하위 조건이 필요하다. |
| **R/S 구성 공간 확장** | 기존 router·축소 탐색과 비교 자산을 활용한다. | 현재 S의 표현 범위로 새 실행 엔진을 동일시할 수는 없다. 메뉴 변화 자체도 처치다. |
| **별도 refinement loop** | 실행 코어와 독립적으로 후보의 가치를 평가할 수 있다. | probe 비용·선택 편향·holdout 고갈을 관리해야 한다. durability나 완료 신뢰성의 대체재가 아니다. |

추천 비교는 “새 코어 대 C” 하나가 아니다. **V/VK 대비 추가 제어의 가치**, **재개 입력의 가치**, **분해·통합의 가치**를 각각 확인해야 한다. 비용이 큰 C를 이기는 것만으로 더 싼 VK보다 나은 선택이라는 결론은 나오지 않는다.

## 5. 우선순위 재제안

### 먼저

1. **근거 장부를 바로잡는다.** Google 독립 편집물, GAIA scaffold 비교, Harness² refinement, #409 단일 모델 관찰을 다른 근거로 기록한다. 각각이 지지하지 않는 주장도 함께 적는다.
2. **완료 의미를 고정한다.** 내부 계약 충족, 외부 S, 완료 선언을 구별한다. 기준 원문과 검증기 선택에 들어가는 LLM 판단을 숨기지 않는다.
3. **새 arm의 가설을 사전 등록한다.** 비교군, task strata, G margin, S·integrity 조건, false complete/false block, 총 비용, 판정 불가 조건을 정한다. 소수 시행의 잠정 keep을 default 승격으로 번역하지 않는다.
4. **harness 적합성을 성능보다 먼저 확인한다.** 같은 sandbox·도구·모델·승인 규칙 안에서 동작하는지, 모든 worker 비용과 최종 tree가 잡히는지 확인하는 별도 계약이 필요하다.

### 잘라낼 것

- 모델과 무관한 좋은 성능, evidence 매핑에 의한 거짓 완료 차단, handoff에 의한 누락 해결이라는 보장 문구.
- phase 수를 비용의 대리값으로 쓰는 주장.
- `skill-noop`의 `NO-OP`이나 autoresearch의 keep을 모집단 비열등 판정으로 승격하는 연결.
- “스킬 하나 = arm 하나”라는 일반화. 스킬의 효과는 core와 다른 modifier에 조건부이며, 개별 효과가 조합 효과를 보장하지 않는다.

### 합칠 것

- skill lifecycle은 기존 개선 런북의 **development/held-out 구분**과 합친다. 이미 “선택에 본 사례는 development이며 독립 개선 주장에는 보지 않은 held-out이 필요하다”고 정해져 있다(`maintainer/improvement-history/README.md:129-137`).
- 지표 대응표는 장치 목록이 아니라 **가설·반례·관측값·채택 조건** 표로 바꾼다.
- 재개 시험과 누락 시험은 연결하되 동일시하지 않는다. 프로세스가 재개됐다는 사실과 사용자의 요구를 끝냈다는 사실을 각각 판정한다.

최소 반례 집합도 정상·경계·실패·남용으로 나눠야 한다. 다음은 모두 `[INFERENCE][추정]` 시험 제안이다.

- **정상:** 승인된 전체 요구, 올바른 검사, 같은 tree의 evidence가 있으면 완료된다.
- **경계:** criterion 하나가 매우 길거나 여러 task에 걸친 제약이어도 단순 개수 제한 때문에 의미가 사라지지 않는다.
- **입력 실패:** SPEC 생성에서 요구 하나를 누락했을 때 내부 할당률 100%를 완전성으로 보고하지 않는다.
- **재개 실패:** handoff 직전 강제 종료, 마지막 기록 유실, 새 과제 파일로 인한 spec 변경을 구별한다.
- **증거 실패:** 테스트 후 코드 변경, 검사 0개 실행, exit 미수신, 잘못된 reviewer 출력이 성공으로 합쳐지지 않는다.
- **남용:** 테스트 약화, criteria 축소, 성공 코드로 포장한 실패, rubric 접근이 내부 DONE을 정당화하지 않는다.
- **지표 회피:** 항상 blocked를 반환해 false complete만 낮추는 arm이 우수하다고 판정되지 않는다.

## 6. 미검증 항목

- 파일·설치·git 상태를 변경하지 않았고 빌드·테스트·native CLI·장애 주입은 실행하지 않았다. 실행한 계산은 소표본의 이항 상한과 완전 분리 Fisher 확률뿐이다.
- #409의 비공개 평가기와 각 누락의 원문 대응은 확보하지 못했다. 따라서 session-2 누락을 압축, spec drift, hidden check 어느 하나의 탓으로 확정하지 않는다.
- GAIA 점수는 1차 leaderboard에서 확인했지만 두 scaffold의 모든 설정과 trace를 대조하지 않았다. 특정 센서나 phase가 43.64포인트를 만들었다는 인과 분해는 미검증이다.
- Harness² 성능 수치는 README의 보고이며 이번 검토에서 재현하지 않았다. 문서에 보고된 rubric 접근을 모든 논문 실험의 오염으로 일반화하지 않는다.
- 새 `next`·Renderer·registry는 초안이다. 순수성, 의미적 coverage 판정, 전체 실행 비용, 재개 시 정보 충분성이 구현됐거나 검증됐다는 증거는 없다. **현재 승인 가능한 것은 비교 가설이지 기본값 채택이 아니다.**